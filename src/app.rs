//! Commands the window can call, and the state behind them.
use std::sync::atomic::Ordering::Relaxed;
use crate::{library::{self, Wallpaper}, player::{self, Playback, Stage}, steam::{self, Credentials, Item, Page, Poll, QrChallenge, Query, Steam}, update::{self, Update}, workshop};
use objc2::MainThreadMarker;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{cell::RefCell, collections::{BTreeMap, HashMap}, path::PathBuf, sync::{Arc, Mutex}};
use tauri::{AppHandle, Emitter, Manager, State};

type Res<T> = Result<T, String>;
fn msg(e: impl Into<anyhow::Error>) -> String { format!("{:#}", e.into()) }
const KEYCHAIN: &str = "app.driftpane.client";

thread_local! { static STAGE: RefCell<Stage> = RefCell::default(); }

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Playlist { pub items: Vec<String>, pub minutes: u32, pub shuffle: bool, pub on: bool }
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config { pub playlist: Playlist, /** Playlists kept under a name. */ pub playlists: BTreeMap<String, Playlist>, pub assigned: BTreeMap<String, String>, pub properties: HashMap<String, Map<String, Value>>, pub playback: Playback, /** Keyboard shortcuts that work in every app, by what they do. */ pub keys: BTreeMap<String, String>, pub favorites: Vec<String>, /** Named sets of properties, for each wallpaper. */ pub presets: HashMap<String, BTreeMap<String, Map<String, Value>>>, /** Where the Keychain keeps the Steam sign-in; 0 after unlinking. */ pub place: Option<u32> }

pub struct App { data: PathBuf, /** A newer version that has been downloaded. */ update: Mutex<Option<PathBuf>>, config: Mutex<Config>, http: reqwest::Client, steam: tokio::sync::Mutex<Option<Arc<Steam>>>, owns: Mutex<bool>, login: tokio::sync::Mutex<Option<Option<Credentials>>>, busy: Mutex<Vec<String>>, /** Wallpapers wait for an answer, because opening them crashed last time. */ held: std::sync::atomic::AtomicBool, /** The saved wallpapers have had their turn to open. */ begun: std::sync::atomic::AtomicBool }

impl App {
    pub fn new(data: PathBuf) -> anyhow::Result<Self> {
        std::fs::create_dir_all(data.join("library"))?;
        let mut config: Config = std::fs::read(data.join("config.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        config.playback.settle();
        let http = reqwest::Client::builder().user_agent("Driftpane/0.1").connect_timeout(std::time::Duration::from_secs(10)).build()?;
        Ok(Self { data, update: Default::default(), config: Mutex::new(config), http, steam: Default::default(), owns: Mutex::new(false), login: Default::default(), busy: Default::default(), held: Default::default(), begun: Default::default() })
    }
    /// Removes the download once its version is running.
    pub fn tidy(&self) { let _ = std::fs::remove_dir_all(self.data.join("updates")); }
    /// The engine's shared shaders and textures, fetched from the user's own copy on Steam.
    fn engine(&self) -> PathBuf { self.data.join("engine/assets") }
    fn library(&self) -> PathBuf { self.data.join("library") }
    fn find(&self, id: &str) -> Res<Wallpaper> { library::load(&steam::safe_join(&self.library(), id).map_err(msg)?).map_err(msg) }
    fn save(&self, f: impl FnOnce(&mut Config)) -> Res<Config> {
        let mut c = self.config.lock().unwrap();
        f(&mut c);
        let tmp = self.data.join("config.json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&*c).map_err(msg)?).and_then(|_| std::fs::rename(&tmp, self.data.join("config.json"))).map_err(msg)?;
        Ok(c.clone())
    }
    pub fn keys(&self) -> BTreeMap<String, String> { self.config.lock().unwrap().keys.clone() }
    /// A note left while wallpapers open. One from an earlier launch means that it never finished.
    fn note(&self) -> PathBuf { self.data.join("opening") }
    /// Reads the Keychain once per launch, off the main thread: macOS may hold this call open while it asks the user.
    async fn credentials(&self) -> Option<Credentials> {
        let mut login = self.login.lock().await;
        if login.is_none() {
            let old = self.config.lock().unwrap().place.unwrap_or(1);
            let found = if old == 0 { None } else { tokio::task::spawn_blocking(move || crate::vault::read(KEYCHAIN, old)).await.ok().flatten() };
            if let Some((_, new)) = &found { if *new != old { if let Err(e) = self.save(|c| c.place = Some(*new)) { eprintln!("settings: {e}") } } }
            *login = Some(found.and_then(|(b, _)| serde_json::from_slice(&b).ok()));
        }
        login.clone().flatten()
    }
    async fn session(&self) -> Res<Arc<Steam>> {
        let mut s = self.steam.lock().await;
        if let Some(s) = &*s { return Ok(s.clone()) }
        let c = self.credentials().await.ok_or("Link your Steam account first")?;
        let new = Arc::new(Steam::connect(&c, self.http.clone()).await.map_err(msg)?);
        *self.owns.lock().unwrap() = new.owns_engine().await.map_err(msg)?;
        *s = Some(new.clone());
        Ok(new)
    }
}

/// Runs on the main thread, where all window work has to happen.
async fn stage<T: Send + 'static>(app: &AppHandle, f: impl FnOnce(&mut Stage, MainThreadMarker) -> T + Send + 'static) -> Res<T> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || { let m = MainThreadMarker::new().expect("main thread"); let _ = tx.send(STAGE.with(|s| f(&mut s.borrow_mut(), m))); }).map_err(msg)?;
    rx.await.map_err(msg)
}

pub fn restore(app: &AppHandle) {
    let (st, mtm) = (app.state::<App>(), MainThreadMarker::new().expect("main thread"));
    st.held.store(false, Relaxed); st.begun.store(true, Relaxed);
    let c = st.config.lock().unwrap().clone();
    let live: Vec<_> = player::displays(mtm).into_iter().map(|d| d.id).collect();
    STAGE.with(|s| {
        let mut s = s.borrow_mut();
        for id in s.active() { if !live.contains(&id) { s.remove(&id) } }
        for (d, id) in c.assigned.iter().filter(|(d, _)| live.contains(d)) {
            if let Ok(w) = st.find(id) { if let Err(e) = s.show(mtm, d, &w, c.properties.get(id).unwrap_or(&Map::new()), &c.playback, Some(&st.engine())) { eprintln!("restore {id}: {e:#}") } }
        }
        s.sweep();
    });
}
/// Shows the saved wallpapers at launch, unless the last launch crashed while doing so. With a window they wait until it has drawn.
pub fn start(app: &AppHandle, window: bool) {
    let st = app.state::<App>();
    if st.config.lock().unwrap().playback.guard && st.note().exists() {
        st.begun.store(true, Relaxed);
        let _ = std::fs::remove_file(st.note());
        // The window asks what to do as soon as it is ready.
        st.held.store(!st.config.lock().unwrap().assigned.is_empty(), Relaxed);
        return
    }
    if !window { return begin(app) }
    // In case the window never says that it is ready.
    let h = app.clone();
    tauri::async_runtime::spawn(async move { tokio::time::sleep(std::time::Duration::from_secs(3)).await; let _ = begun(&h).await; });
}
/// True only the first time.
fn first(done: &std::sync::atomic::AtomicBool) -> bool { !done.swap(true, Relaxed) }
/// Opens the saved wallpapers, unless that has happened already or they are held back.
fn begin(app: &AppHandle) { if first(&app.state::<App>().begun) { opening(app); restore(app) } }
/// Makes sure that the saved wallpapers have had their turn, so that a change made now isn't undone by them later.
async fn begun(app: &AppHandle) -> Res<()> {
    if app.state::<App>().begun.load(Relaxed) { return Ok(()) }
    let (h, (tx, rx)) = (app.clone(), tokio::sync::oneshot::channel());
    app.run_on_main_thread(move || { begin(&h); let _ = tx.send(()); }).map_err(msg)?;
    rx.await.map_err(msg)
}
/// The window has drawn its first page.
#[tauri::command]
pub async fn ready(app: AppHandle) -> Res<()> { begun(&app).await }
/// Opens the wallpapers that were held back.
#[tauri::command]
pub async fn resume(app: AppHandle) -> Res<()> { let h = app.clone(); app.run_on_main_thread(move || { opening(&h); restore(&h); let _ = h.emit("displays", ()); }).map_err(msg) }
/// A window may go once it is closed and nothing is being downloaded for it.
fn may_rest(visible: bool, busy: &[String]) -> bool { !visible && busy.is_empty() }
/// Lets go of the closed window and its memory. Opening Driftpane makes a new one.
#[tauri::command]
pub async fn rest(app: AppHandle) -> Res<()> {
    let h = app.clone();
    app.run_on_main_thread(move || if let Some(w) = h.get_webview_window("main") {
        if may_rest(w.is_visible().unwrap_or(true), &h.state::<App>().busy.lock().unwrap()) { let _ = w.destroy(); }
    }).map_err(msg)
}
/// Leaves the note for a few seconds, which is when a wallpaper that can't run would crash.
fn opening(app: &AppHandle) {
    let note = app.state::<App>().note();
    if std::fs::write(&note, "").is_ok() { tauri::async_runtime::spawn(async move { tokio::time::sleep(std::time::Duration::from_secs(5)).await; let _ = std::fs::remove_file(note); }); }
}
/// Quitting normally is no crash, however soon it comes.
pub fn finish(app: &AppHandle) { let _ = std::fs::remove_file(app.state::<App>().note()); }

/// What a keyboard shortcut can do.
const ACTS: [&str; 4] = ["pause", "next", "mute", "open"];
pub fn act(app: &AppHandle, what: &str) {
    match what {
        "pause" => { toggle_pause(); }
        "next" => advance(app),
        "mute" => { let st = app.state::<App>(); if let Ok(c) = st.save(|c| c.playback.muted = !c.playback.muted) { STAGE.with(|s| s.borrow_mut().playback(&c.playback)); let _ = app.emit("displays", ()); } }
        _ => crate::show(app),
    }
}
/// Tells macOS about every shortcut. Gives the first problem, such as a shortcut that another app holds.
pub fn listen(app: &AppHandle, keys: &BTreeMap<String, String>) -> Res<()> {
    use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
    let all = app.global_shortcut();
    all.unregister_all().map_err(msg)?;
    let mut first = Ok(());
    for (what, key) in keys.clone() {
        let r = all.on_shortcut(key.as_str(), move |a, _, e| if e.state() == ShortcutState::Pressed { let (a, what) = (a.clone(), what.clone()); let _ = a.clone().run_on_main_thread(move || act(&a, &what)); });
        if let (Err(e), true) = (r, first.is_ok()) { first = Err(format!("macOS did not accept {key}: {e}")) }
    }
    first
}
#[tauri::command]
pub fn set_key(app: AppHandle, st: State<'_, App>, what: String, key: Option<String>) -> Res<Config> {
    if !ACTS.contains(&what.as_str()) { return Err("Unknown shortcut".into()) }
    let before = st.config.lock().unwrap().keys.clone();
    let mut keys = before.clone();
    if let Some(k) = &key { if keys.iter().any(|(w, x)| *w != what && x == k) { return Err("Another action already uses this shortcut".into()) } }
    match key { Some(k) => { keys.insert(what, k); } None => { keys.remove(&what); } }
    if let Err(e) = listen(&app, &keys) { let _ = listen(&app, &before); return Err(e) }
    st.save(|c| c.keys = keys)
}
/// Puts every setting back to how it came. Wallpapers, playlists and favorites stay.
#[tauri::command]
pub async fn reset(app: AppHandle, st: State<'_, App>) -> Res<Config> {
    listen(&app, &BTreeMap::new())?;
    st.save(|c| c.keys.clear())?;
    let looks = st.config.lock().unwrap().playback.looks.clone();
    set_playback(app.clone(), st, Playback { looks, ..Default::default() }).await
}
#[derive(Serialize)]
pub struct About { /** Differs every time Driftpane starts. */ run: u32, version: String, system: String, data: PathBuf, engine: Option<PathBuf> }
#[tauri::command]
pub fn about(app: AppHandle, st: State<'_, App>) -> About {
    let e = st.engine();
    About { run: std::process::id(), version: app.package_info().version.to_string(), system: objc2_foundation::NSProcessInfo::processInfo().operatingSystemVersionString().to_string(), data: st.data.clone(), engine: e.exists().then_some(e) }
}
/// Looks for a newer Driftpane on GitHub.
#[tauri::command]
pub async fn update_check(app: AppHandle, st: State<'_, App>) -> Res<Option<Update>> { update::check(&st.http, &app.package_info().version).await.map_err(msg) }
/// Downloads it, reporting how much has arrived.
#[tauri::command]
pub async fn update_get(app: AppHandle, st: State<'_, App>) -> Res<()> {
    let u = update::check(&st.http, &app.package_info().version).await.map_err(msg)?.ok_or("Driftpane is up to date")?;
    let last = Mutex::new(0);
    let file = update::fetch(&st.http, &u, &st.data.join("updates"), |done, total| { let mut l = last.lock().unwrap(); if done == total || done - *l > total / 100 { *l = done; let _ = app.emit("update", (done, total)); } }).await.map_err(msg)?;
    *st.update.lock().unwrap() = Some(file); Ok(())
}
/// Installs the downloaded version, opens it and quits. Gives an error and changes nothing if that isn't possible.
#[tauri::command]
pub async fn update_install(app: AppHandle, st: State<'_, App>) -> Res<()> {
    let image = st.update.lock().unwrap().clone().ok_or("Download the update first")?;
    let version = image.file_stem().and_then(|n| n.to_str()).and_then(|n| n.strip_prefix("Driftpane-")).ok_or("Download the update first")?.to_string();
    let here = update::installed().map_err(msg)?;
    let login = st.credentials().await;
    let give = update::Handover { secret: login.map(|c| serde_json::to_vec(&c)).transpose().map_err(msg)?, place: st.config.lock().unwrap().place.unwrap_or(1) };
    let (old, id) = (give.place, app.config().identifier.clone());
    let (line, place) = tokio::task::spawn_blocking(move || update::install(&image, &here, &id, &version, &give)).await.map_err(msg)?.map_err(msg)?;
    // The new version has its own copy now, so this one can go.
    if let Some(new) = place { if st.save(|c| c.place = Some(new)).is_ok() && new != old { let _ = crate::vault::erase(KEYCHAIN, old); } }
    // Closes when this process ends, which tells the new version to carry on.
    std::mem::forget(line);
    app.exit(0); Ok(())
}
/// Takes over from an older version, if one has just installed this one.
pub fn take_over() -> bool { update::take_over(|place, secret| crate::vault::claim(KEYCHAIN, place, secret)) }
/// Opens the downloaded disk image and quits, because Finder can't replace an app that is running.
#[tauri::command]
pub fn update_open(app: AppHandle, st: State<'_, App>) -> Res<()> {
    let file = st.update.lock().unwrap().clone().ok_or("Download the update first")?;
    if !std::process::Command::new("/usr/bin/open").arg(file).status().map_err(msg)?.success() { return Err("The update could not be opened".into()) }
    app.exit(0); Ok(())
}
#[tauri::command]
pub fn open_data(st: State<'_, App>) -> Res<()> { std::process::Command::new("/usr/bin/open").arg(&st.data).spawn().map_err(msg)?; Ok(()) }

pub fn start_timer(app: AppHandle) {
    let h = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut next = tokio::time::Instant::now();
        loop {
            let fps = h.state::<App>().config.lock().unwrap().playback.fps.clamp(5, 120);
            // A frame that is already late isn't made up for.
            next = (next + std::time::Duration::from_micros(1_000_000 / fps as u64)).max(tokio::time::Instant::now());
            tokio::time::sleep_until(next).await;
            let (a, (tx, rx)) = (h.clone(), tokio::sync::oneshot::channel());
            // Waiting for each frame keeps a slow scene from flooding the main thread.
            let _ = h.run_on_main_thread(move || { let p = a.state::<App>().config.lock().unwrap().playback.clone(); let live = STAGE.with(|s| { let mut s = s.borrow_mut(); s.draw(&p); s.pointer(); s.needs_frames() }); let _ = tx.send(live); });
            if !rx.await.unwrap_or(false) { tokio::time::sleep(std::time::Duration::from_millis(300)).await }
        }
    });
    tauri::async_runtime::spawn(async move {
        let mut elapsed = 0u32;
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            let list = app.state::<App>().config.lock().unwrap().playlist.clone();
            elapsed = if list.on { elapsed + 1 } else { 0 };
            if list.on && elapsed >= list.minutes.max(1) * 60 { elapsed = 0; let h = app.clone(); let _ = app.run_on_main_thread(move || advance(&h)); }
            let h = app.clone();
            let _ = app.run_on_main_thread(move || {
                let p = h.state::<App>().config.lock().unwrap().playback.clone();
                if STAGE.with(|s| s.borrow_mut().tick(MainThreadMarker::new().expect("main thread"), &p)) { restore(&h); let _ = h.emit("displays", ()); }
            });
        }
    });
}
/// Moves every display to the next playlist entry that still exists and can play.
pub fn advance(app: &AppHandle) {
    let st = app.state::<App>();
    let c = st.config.lock().unwrap().clone();
    let ok: Vec<String> = c.playlist.items.iter().filter(|i| st.find(i).is_ok_and(|w| w.supported)).cloned().collect();
    let now = c.assigned.values().next().and_then(|a| ok.iter().position(|i| i == a));
    let Some(id) = next_index(ok.len(), now, c.playlist.shuffle, std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.subsec_nanos() as usize)).map(|i| ok[i].clone()) else { return };
    let live = player::displays(MainThreadMarker::new().expect("main thread"));
    let _ = st.save(|c| for d in live { c.assigned.insert(d.id, id.clone()); });
    restore(app);
    let _ = app.emit("displays", ());
}
fn next_index(len: usize, now: Option<usize>, shuffle: bool, seed: usize) -> Option<usize> {
    match (len, now) { (0, _) => None, (1, _) => Some(0), (_, None) => Some(if shuffle { seed % len } else { 0 }),
        // Shuffle steps by 1..len, so it never repeats the current wallpaper.
        (_, Some(n)) => Some((n + if shuffle { 1 + seed % (len - 1) } else { 1 }) % len) }
}
#[tauri::command]
pub fn set_playlist(st: State<'_, App>, playlist: Playlist) -> Res<Config> { st.save(|c| c.playlist = playlist) }
/// Keeps a playlist under a name, or forgets the one with that name.
#[tauri::command]
pub fn save_playlist(st: State<'_, App>, name: String, playlist: Option<Playlist>) -> Res<Config> {
    let name = name.trim().to_string();
    if name.is_empty() || name.chars().count() > 60 { return Err("Give the playlist a name of up to 60 characters".into()) }
    st.save(|c| match playlist { Some(p) => { c.playlists.insert(name, Playlist { on: false, ..p }); } None => { c.playlists.remove(&name); } })
}
#[tauri::command]
pub fn next(app: AppHandle) -> Res<()> { let h = app.clone(); app.run_on_main_thread(move || advance(&h)).map_err(msg) }

#[cfg(test)]
mod tests {
    use super::{first, forget, may_rest, next_index, Config};
    #[test] fn only_an_idle_closed_window_goes() {
        assert!(may_rest(false, &[]));
        assert!(!may_rest(true, &[]) && !may_rest(false, &["engine".into()]));
    }
    #[test] fn wallpapers_open_once() {
        let done = Default::default(); assert!(first(&done) && !first(&done) && !first(&done));
        // Held back after a crash: nothing but an answer may open them.
        assert!(!first(&true.into()));
    }
    #[test] fn removed_wallpapers_leave_no_trace() {
        let mut c = Config::default();
        c.assigned.insert("1".into(), "a".into()); c.assigned.insert("2".into(), "b".into()); c.playlist.items = vec!["a".into(), "b".into()]; c.playlist.on = true; c.favorites = vec!["a".into(), "b".into()]; c.properties.insert("a".into(), Default::default()); c.playlists.insert("evening".into(), c.playlist.clone());
        forget(&mut c, "a");
        assert_eq!(c.playlists["evening"].items, ["b"]);
        assert!(c.assigned.len() == 1 && c.playlist.items == ["b"] && !c.playlist.on && c.favorites == ["b"] && c.properties.is_empty());
    }
    /// The window sends key names as the browser spells them.
    #[test] fn shortcuts_from_the_window_are_understood() {
        use tauri_plugin_global_shortcut::Shortcut;
        for k in ["Alt+Cmd+KeyP", "Ctrl+Alt+Shift+Cmd+KeyZ", "Ctrl+Digit1", "Cmd+ArrowRight", "Alt+Space", "Ctrl+F5", "Cmd+Comma", "Cmd+BracketLeft", "Cmd+Minus", "Cmd+Backquote", "Ctrl+Numpad3", "Cmd+Enter"] {
            assert!(k.parse::<Shortcut>().is_ok(), "{k}: {:?}", k.parse::<Shortcut>());
        }
    }
    #[test] fn older_settings_still_load() {
        let load = |s: &str| { let mut p: super::Playback = serde_json::from_str(s).unwrap(); p.settle(); p };
        let p = load(r#"{"pause_hidden":false,"battery":true}"#);
        assert_eq!((p.maximized.as_str(), p.fullscreen.as_str(), p.battery.as_str()), ("run", "run", "pause"));
        let p = load(r#"{"pause_hidden":true,"battery":false}"#);
        assert_eq!((p.maximized.as_str(), p.battery.as_str(), p.quality().samples), ("pause", "run", 2));
        assert_eq!(load(&serde_json::to_string(&load(r#"{"battery":"stop","shadows":"off"}"#)).unwrap()).battery, "stop");
    }
    #[test] fn playlist_order() {
        assert_eq!((next_index(0, None, false, 0), next_index(3, Some(2), false, 0), next_index(3, None, false, 5)), (None, Some(0), Some(0)));
        assert!((0..50).all(|s| next_index(4, Some(2), true, s) != Some(2)));
    }
}

/// Takes a wallpaper out of the library: off every display and list, and its files into the Trash.
#[tauri::command]
pub async fn remove(app: AppHandle, st: State<'_, App>, id: String) -> Res<Config> {
    let w = st.find(&id)?;
    if st.busy.lock().unwrap().contains(&id) { return Err("This wallpaper is still downloading".into()) }
    let on: Vec<String> = st.config.lock().unwrap().assigned.iter().filter(|(_, v)| **v == id).map(|(d, _)| d.clone()).collect();
    stage(&app, move |s, _| for d in on { s.remove(&d) }).await?;
    crate::desk::trash(&w.dir)?;
    st.save(|c| forget(c, &id))
}
fn forget(c: &mut Config, id: &str) { c.assigned.retain(|_, v| v != id); c.playlist.items.retain(|i| i != id); for p in c.playlists.values_mut() { p.items.retain(|i| i != id) } if c.playlist.items.len() < 2 { c.playlist.on = false } c.favorites.retain(|f| f != id); c.properties.remove(id); c.presets.remove(id); c.playback.looks.remove(id); }
#[tauri::command]
pub async fn programs(app: AppHandle) -> Res<Vec<crate::desk::Program>> { stage(&app, |_, _| crate::desk::programs().0).await }
#[tauri::command]
pub async fn try_saver(app: AppHandle) -> Res<()> { if stage(&app, |s, _| s.try_saver()).await? { Ok(()) } else { Err("Set a wallpaper first, and make sure wallpapers aren't paused".into()) } }
/// Changes how one wallpaper is shown, or goes back to the settings for all of them.
#[tauri::command]
pub async fn set_look(app: AppHandle, st: State<'_, App>, id: String, look: Option<crate::look::Look>) -> Res<Config> {
    let c = st.save(|c| match look { Some(l) if l != Default::default() => { c.playback.looks.insert(id, l); } _ => { c.playback.looks.remove(&id); } })?;
    let p = c.playback.clone(); stage(&app, move |s, _| s.playback(&p)).await?;
    Ok(c)
}
/// Opens a wallpaper's Workshop page in the browser.
#[tauri::command]
pub fn open_page(id: String) -> Res<()> { let id: u64 = id.parse().map_err(msg)?; std::process::Command::new("/usr/bin/open").arg(format!("https://steamcommunity.com/sharedfiles/filedetails/?id={id}")).spawn().map_err(msg)?; Ok(()) }
#[tauri::command]
pub fn at_login() -> &'static str { crate::desk::at_login() }
#[tauri::command]
pub fn set_at_login(on: bool) -> Res<&'static str> { crate::desk::set_at_login(on)?; Ok(crate::desk::at_login()) }

pub fn toggle_pause() -> bool { STAGE.with(|s| { let mut s = s.borrow_mut(); s.paused = !s.paused; s.paused }) }

#[derive(Serialize)]
pub struct Snapshot { held: bool, engine: bool, library: Vec<Wallpaper>, config: Config, displays: Vec<player::Display> }
/// Separate from the snapshot so the library appears even while macOS waits for a Keychain answer.
#[tauri::command]
pub async fn linked(st: State<'_, App>) -> Res<Option<String>> { Ok(st.credentials().await.map(|c| c.account)) }
#[tauri::command]
pub async fn snapshot(app: AppHandle, st: State<'_, App>) -> Res<Snapshot> {
    let displays = stage(&app, |_, m| player::displays(m)).await?;
    // Copy the settings out first, so the lock is never held while anything else waits.
    let config = st.config.lock().unwrap().clone();
    Ok(Snapshot { held: st.held.load(Relaxed), engine: st.engine().exists(), library: library::scan(&st.library()), config, displays })
}
#[tauri::command]
pub async fn apply(app: AppHandle, st: State<'_, App>, id: String, displays: Vec<String>) -> Res<Config> {
    begun(&app).await?;
    let w = st.find(&id)?;
    let c = st.config.lock().unwrap().clone();
    let (targets, engine) = (displays.clone(), st.engine());
    if c.playback.guard { opening(&app) }
    stage(&app, move |s, m| { let props = c.properties.get(&w.id).cloned().unwrap_or_default();
        targets.iter().try_for_each(|d| s.show(m, d, &w, &props, &c.playback, Some(&engine))) }).await?.map_err(msg)?;
    st.held.store(false, Relaxed);
    st.save(|c| for d in displays { c.assigned.insert(d, id.clone()); })
}
#[tauri::command]
pub async fn clear(app: AppHandle, st: State<'_, App>, display: String) -> Res<Config> {
    begun(&app).await?;
    let d = display.clone();
    stage(&app, move |s, _| s.remove(&d)).await?;
    st.save(|c| { c.assigned.remove(&display); })
}
#[tauri::command]
pub async fn set_playback(app: AppHandle, st: State<'_, App>, playback: Playback) -> Res<Config> {
    begun(&app).await?;
    let p = playback.clone();
    let before = st.config.lock().unwrap().playback.quality();
    stage(&app, move |s, _| s.playback(&p)).await?;
    let c = st.save(|c| c.playback = playback)?;
    // Textures and drawing surfaces are made for one quality, so scenes start again with another.
    if c.playback.quality() != before {
        let on: Vec<_> = c.assigned.iter().filter_map(|(d, id)| Some((d.clone(), st.find(id).ok()?, c.properties.get(id).cloned().unwrap_or_default()))).collect();
        let (play, engine) = (c.playback.clone(), st.engine());
        stage(&app, move |s, m| on.iter().filter(|(d, ..)| s.is_scene(d)).map(|(d, ..)| d.clone()).collect::<Vec<_>>().iter().try_for_each(|d| { let (_, w, v) = on.iter().find(|x| x.0 == *d).unwrap(); s.show(m, d, w, v, &play, Some(&engine)) })).await?.map_err(msg)?;
    }
    Ok(c)
}
#[tauri::command]
pub async fn set_properties(app: AppHandle, st: State<'_, App>, id: String, values: Map<String, Value>) -> Res<Config> {
    let w = st.find(&id)?;
    let c = st.save(|c| { c.properties.insert(id.clone(), values.clone()); })?;
    let on: Vec<_> = c.assigned.iter().filter(|(_, v)| **v == id).map(|(d, _)| d.clone()).collect();
    let (play, engine) = (c.playback.clone(), st.engine());
    stage(&app, move |s, m| on.iter().try_for_each(|d| if s.is_scene(d) { s.show(m, d, &w, &values, &play, Some(&engine)) } else { s.properties(d, &w, &values); Ok(()) })).await?.map_err(msg)?;
    Ok(c)
}
#[tauri::command]
pub fn set_favorite(st: State<'_, App>, id: String, on: bool) -> Res<Config> { st.save(|c| { c.favorites.retain(|f| *f != id); if on { c.favorites.push(id) } }) }
/// Keeps a named set of properties for a wallpaper, or forgets it when there are no values.
#[tauri::command]
pub fn set_preset(st: State<'_, App>, id: String, name: String, values: Option<Map<String, Value>>) -> Res<Config> {
    let name = name.trim().chars().take(60).collect::<String>(); if name.is_empty() { return Err("Give the preset a name".into()) }
    st.save(|c| { let all = c.presets.entry(id.clone()).or_default(); match values { Some(v) => { all.insert(name, v); } None => { all.remove(&name); } } if all.is_empty() { c.presets.remove(&id); } })
}
#[tauri::command]
pub async fn import(st: State<'_, App>, path: String) -> Res<Wallpaper> {
    let root = st.library();
    tokio::task::spawn_blocking(move || library::import(&root, path.as_ref())).await.map_err(msg)?.map_err(msg)
}

/// The scene that an edit is about. Only wallpapers made or copied on this Mac can be changed.
fn editable(st: &App, id: &str) -> Res<Wallpaper> { let w = st.find(id)?; if id.starts_with("local-") && w.dir.join("scene.json").exists() { Ok(w) } else { Err("Make a copy of this wallpaper to edit it".into()) } }
fn fresh(st: &App) -> std::path::PathBuf { let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis(); st.library().join(format!("local-{n}")) }
#[derive(Serialize)]
pub struct Draft { id: String, title: String, scene: Value, effects: Vec<crate::scene::edit::EffectInfo> }
fn draft(st: &App, dir: &std::path::Path) -> anyhow::Result<Draft> { let w = library::load(dir)?; Ok(Draft { scene: crate::scene::edit::read(dir)?, effects: crate::scene::edit::effects(&st.engine()), id: w.id, title: w.title }) }
/// Opens a scene for editing: a new one from a picture, a copy of a downloaded one, or one made here before.
#[tauri::command]
pub async fn edit_open(app: AppHandle, id: Option<String>, picture: Option<String>) -> Res<Draft> {
    tokio::task::spawn_blocking(move || -> Res<Draft> {
        let st = app.state::<App>();
        let dir = match (id, picture) {
            (Some(id), _) if editable(&st, &id).is_ok() => editable(&st, &id)?.dir,
            (Some(id), _) => { let to = fresh(&st); crate::scene::edit::copy(&st.find(&id)?.dir, &to).map_err(msg)?; to }
            (_, Some(p)) => { let to = fresh(&st); crate::scene::edit::create(&to, p.as_ref()).map_err(msg)?; to }
            _ => return Err("Nothing to edit".into()),
        };
        draft(&st, &dir).map_err(msg)
    }).await.map_err(msg)?
}
#[tauri::command]
pub async fn edit_picture(st: State<'_, App>, id: String, picture: String, width: f32, height: f32) -> Res<Value> {
    let dir = editable(&st, &id)?.dir;
    tokio::task::spawn_blocking(move || crate::scene::edit::add_picture(&dir, picture.as_ref(), [width.max(1.), height.max(1.)])).await.map_err(msg)?.map_err(msg)
}
#[derive(Serialize)]
pub struct Still { image: String, skipped: Vec<String> }
/// Draws a scene as it is being edited.
#[tauri::command]
pub async fn edit_still(st: State<'_, App>, id: String, scene: Value) -> Res<Still> {
    let (w, engine) = (editable(&st, &id)?, st.engine());
    let (png, skipped) = tokio::task::spawn_blocking(move || crate::scene::edit::still(&w.dir, Some(&scene), &engine, &w.properties, 960)).await.map_err(msg)?.map_err(msg)?;
    use base64::Engine;
    Ok(Still { image: format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png)), skipped })
}
#[tauri::command]
pub async fn edit_save(app: AppHandle, st: State<'_, App>, id: String, title: String, scene: Value) -> Res<()> {
    let (w, engine) = (editable(&st, &id)?, st.engine());
    let shown = w.clone();
    tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
        crate::scene::edit::save(&w.dir, &title, &scene)?;
        // The tile shows what the scene looks like now. Failing to draw it is no reason to lose the changes.
        match crate::scene::edit::still(&w.dir, None, &engine, &w.properties, 512) { Ok((png, _)) => std::fs::write(w.dir.join("preview.png"), png)?, Err(e) => eprintln!("preview {}: {e:#}", w.id) }
        Ok(())
    }).await.map_err(msg)?.map_err(msg)?;
    let (c, engine) = (st.config.lock().unwrap().clone(), st.engine());
    let on: Vec<String> = c.assigned.iter().filter(|(_, v)| **v == id).map(|(d, _)| d.clone()).collect();
    stage(&app, move |s, m| on.iter().try_for_each(|d| s.show(m, d, &shown, c.properties.get(&id).unwrap_or(&Map::new()), &c.playback, Some(&engine)))).await?.map_err(msg)
}

#[derive(Serialize)]
pub struct Link { challenge: QrChallenge, svg: String }
fn qr(url: &str) -> Res<String> { Ok(qrcode::QrCode::new(url).map_err(msg)?.render::<qrcode::render::svg::Color>().min_dimensions(220, 220).build()) }
#[tauri::command]
pub async fn link_begin(st: State<'_, App>) -> Res<Link> { let challenge = steam::begin_qr(&st.http).await.map_err(msg)?; Ok(Link { svg: qr(&challenge.url)?, challenge }) }
#[derive(Serialize, Default)]
pub struct LinkState { done: bool, svg: Option<String>, client_id: Option<String> }
#[tauri::command]
pub async fn link_poll(st: State<'_, App>, client_id: String, request_id: String) -> Res<LinkState> {
    match steam::poll_qr(&st.http, &client_id, &request_id).await.map_err(msg)? {
        Poll::Waiting { new_url, new_client_id } => Ok(LinkState { done: false, svg: new_url.map(|u| qr(&u)).transpose()?, client_id: new_client_id }),
        Poll::Done(c) => {
            let old = st.config.lock().unwrap().place.unwrap_or(1);
            let new = crate::vault::write(KEYCHAIN, old, &serde_json::to_vec(&c).map_err(msg)?).map_err(msg)?;
            st.save(|c| c.place = Some(new))?;
            *st.steam.lock().await = None;
            *st.login.lock().await = Some(Some(c));
            Ok(LinkState { done: true, ..Default::default() })
        }
    }
}
#[tauri::command]
pub async fn unlink(st: State<'_, App>) -> Res<()> {
    *st.steam.lock().await = None; *st.owns.lock().unwrap() = false; *st.login.lock().await = Some(None);
    let old = st.config.lock().unwrap().place.unwrap_or(1);
    if old > 0 { crate::vault::erase(KEYCHAIN, old).map_err(msg)? }
    st.save(|c| c.place = Some(0)).map(|_| ())
}
#[derive(Serialize)]
pub struct Account { owns: bool, subscriptions: Vec<Item> }
#[tauri::command]
pub async fn account(st: State<'_, App>) -> Res<Account> {
    let s = st.session().await?;
    let owns = *st.owns.lock().unwrap();
    match s.subscriptions().await { Ok(subscriptions) => Ok(Account { owns, subscriptions }), Err(e) => { *st.steam.lock().await = None; Err(msg(e)) } }
}
#[tauri::command]
pub async fn browse(st: State<'_, App>, query: Query) -> Res<Page> {
    if st.credentials().await.is_some() { if let Ok(s) = st.session().await { if let Ok(p) = s.query(&query).await { return Ok(p) } } }
    workshop::browse(&st.http, &query).await.map_err(msg)
}
/// Who made a wallpaper; only known while signed in.
#[tauri::command]
pub async fn creator(st: State<'_, App>, id: String) -> Res<String> { st.session().await?.name(id.parse().map_err(msg)?).await.map_err(msg) }
#[tauri::command]
pub async fn subscribe(st: State<'_, App>, id: String, on: bool) -> Res<()> { st.session().await?.set_subscribed(id.parse().map_err(msg)?, on).await.map_err(msg) }
#[derive(Clone, Serialize)]
struct Progress { id: String, done: u64, total: u64 }
#[tauri::command]
pub async fn download(app: AppHandle, st: State<'_, App>, id: String) -> Res<Wallpaper> {
    let s = st.session().await?;
    if !*st.owns.lock().unwrap() { return Err("This Steam account doesn't own Wallpaper Engine, so its Workshop items can't be downloaded.".into()) }
    let item = workshop::details(&st.http, &[id.clone()]).await.map_err(msg)?.pop().filter(|i| i.manifest != 0).ok_or("Steam has no downloadable content for this item")?;
    { let mut b = st.busy.lock().unwrap(); if b.contains(&id) { return Err("Already downloading".into()) } b.push(id.clone()); }
    let last = Mutex::new(0u64);
    let r = s.download(steam::APP_ID, item.manifest, &st.library().join(&item.id), None, |done, total| {
        let mut l = last.lock().unwrap();
        if done == total || done - *l > total / 100 { *l = done; let _ = app.emit("progress", Progress { id: id.clone(), done, total }); }
    }).await.map_err(msg);
    st.busy.lock().unwrap().retain(|b| *b != id);
    r?;
    let w = st.find(&id)?;
    // Scenes lean on the engine's shared shaders; without them effects are skipped, so failure here is not fatal.
    // It runs in the background so the wallpaper is usable straight away.
    if w.kind == library::Kind::Scene && !st.engine().exists() {
        let h = app.clone();
        tauri::async_runtime::spawn(async move {
            let st = h.state::<App>();
            { let mut b = st.busy.lock().unwrap(); if b.iter().any(|x| x == "engine") { return } b.push("engine".into()); }
            let r = fetch_engine(&h, &st, &s).await;
            st.busy.lock().unwrap().retain(|x| x != "engine");
            match r { Ok(()) => { let a = h.clone(); let _ = h.run_on_main_thread(move || restore(&a)); } Err(e) => { let _ = h.emit("notice", format!("Effect files couldn't be downloaded: {e}")); } }
        });
    }
    Ok(w)
}
async fn fetch_engine(app: &AppHandle, st: &App, s: &Steam) -> Res<()> {
    let _ = app.emit("notice", "Downloading shared effect files from your copy of Wallpaper Engine…");
    let last = Mutex::new(0u64);
    s.engine_assets(&st.data.join("engine"), |done, total| { let mut l = last.lock().unwrap(); if done == total || done.saturating_sub(*l) > total / 100 { *l = done; let _ = app.emit("engine", (done, total)); } }).await.map_err(msg)?;
    let _ = app.emit("notice", "Effect files are ready");
    Ok(())
}
#[tauri::command]
pub async fn engine_assets(app: AppHandle, st: State<'_, App>) -> Res<()> {
    let s = st.session().await?;
    if !*st.owns.lock().unwrap() { return Err("This Steam account doesn't own Wallpaper Engine.".into()) }
    fetch_engine(&app, &st, &s).await?;
    let h = app.clone();
    app.run_on_main_thread(move || restore(&h)).map_err(msg)
}
