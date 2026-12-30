//! Fitting in with the rest of the Mac: starting at login, and stepping aside for chosen apps.
use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
use objc2_app_kit::{NSApplicationActivationPolicy, NSRunningApplication, NSWorkspace};
use objc2_core_audio::*;
use objc2_foundation::{NSAppleEventDescriptor, NSAppleEventManager, NSError, NSFileManager, NSString, NSURL};
use serde::{Deserialize, Serialize};
use std::{ffi::{c_char, c_void}, ptr::NonNull};

/// The app name in a rule that stands for every app but this one.
const ANY: &str = "*";

#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(from = "Saved")]
pub struct Rule { /** The app's bundle identifier, or `*` for any other app. */ pub app: String, pub name: String, /** "open", "front" or "sound". */ pub when: String, /** "pause", "mute" or "stop". */ pub act: String }
/// Rules as any version saved them: the first ones had a yes or no for each choice.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Saved { app: String, name: String, when: String, act: String, front: bool, mute: bool }
impl From<Saved> for Rule {
    fn from(s: Saved) -> Self {
        let or = |new: String, old: &str| if new.is_empty() { old.into() } else { new };
        Rule { app: s.app, name: s.name, when: or(s.when, if s.front { "front" } else { "open" }), act: or(s.act, if s.mute { "mute" } else { "pause" }) }
    }
}
/// What the rules ask of wallpapers right now.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Want { pub pause: bool, pub mute: bool, pub stop: bool }
#[derive(Serialize)]
pub struct Program { pub app: String, pub name: String }

/// Every ordinary app that is open, and which one is in front.
pub fn programs() -> (Vec<Program>, Option<String>) {
    let w = NSWorkspace::sharedWorkspace();
    let mut v: Vec<Program> = w.runningApplications().iter().filter(|a| a.activationPolicy() == NSApplicationActivationPolicy::Regular)
        .filter_map(|a| Some(Program { app: a.bundleIdentifier()?.to_string(), name: a.localizedName()?.to_string() })).filter(|p| p.app != "app.driftpane.client").collect();
    v.sort_by_key(|p| p.name.to_lowercase()); v.dedup_by(|a, b| a.app == b.app);
    (v, w.frontmostApplication().and_then(|a| a.bundleIdentifier()).map(|s| s.to_string()))
}
/// A process that is playing sound, and the app macOS says it works for.
#[derive(Debug)]
pub struct Noise { app: String, parent: Option<String> }
impl Noise {
    /// The app to credit: the closest open one whose name begins this one's, as in com.foo.app.helper, or else the one it works for.
    fn owner<'a>(&'a self, open: &'a [Program]) -> &'a str {
        open.iter().map(|p| p.app.as_str()).filter(|a| self.app.strip_prefix(a).is_some_and(|r| r.is_empty() || r.starts_with('.'))).max_by_key(|a| a.len()).or(self.parent.as_deref()).unwrap_or(&self.app)
    }
}
fn wanted(rules: &[Rule], open: &[Program], front: Option<&str>, sound: &[Noise]) -> Want {
    let on = |r: &&Rule| match r.when.as_str() { "front" => front == Some(&r.app), "sound" => sound.iter().any(|n| r.app == ANY || n.owner(open) == r.app), _ => open.iter().any(|p| p.app == r.app) };
    let any = |act| rules.iter().filter(on).any(|r| r.act == act);
    Want { pause: any("pause"), mute: any("mute"), stop: any("stop") }
}
pub fn now(rules: &[Rule]) -> Want {
    if rules.is_empty() { return Want::default() }
    let (open, front) = programs();
    wanted(rules, &open, front.as_deref(), &if rules.iter().any(|r| r.when == "sound") { sounding() } else { vec![] })
}

/// Whether any other app is playing sound.
pub fn other_sounds() -> bool { !sounding().is_empty() }
/// How much of a display one window hides.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cover { None, /** All but the menu bar and Dock. */ Most, /** Everything, menu bar included. */ Full }
/// The part of a window that matters here: its layer, its app, and x, y, width and height with y down from the top.
type Pane = (f64, f64, [f64; 4]);
/// Looks at window positions only, never at names or contents, so macOS has nothing to ask.
pub fn covers(screens: &[(String, Retained<objc2_app_kit::NSScreen>)]) -> std::collections::HashMap<String, Cover> {
    let Some(top) = screens.first().map(|(_, s)| s.frame().size.height) else { return Default::default() };
    let panes = crate::player::windows(); let me = std::process::id() as f64;
    let down = |f: objc2_foundation::NSRect| [f.origin.x, top - f.origin.y - f.size.height, f.size.width, f.size.height];
    screens.iter().map(|(id, s)| (id.clone(), cover(down(s.frame()), down(s.visibleFrame()), &panes, me))).collect()
}
fn cover(whole: [f64; 4], free: [f64; 4], panes: &[Pane], me: f64) -> Cover {
    let shared = |a: [f64; 4], b: [f64; 4]| (0..2).map(|i| ((a[i] + a[i + 2]).min(b[i] + b[i + 2]) - a[i].max(b[i])).max(0.)).product::<f64>();
    if !panes.iter().any(|(layer, app, at)| *layer == 0. && *app != me && shared(*at, free) >= free[2] * free[3] * 0.95) { return Cover::None }
    // The menu bar goes away with a full-screen app, so its strip at the top tells the two apart.
    let bar = panes.iter().any(|(layer, app, at)| *layer == 24. && *app != me && at[1] == whole[1] && shared(*at, whole) >= whole[2] * 10.);
    if bar { Cover::Most } else { Cover::Full }
}
/// Whether an app other than Driftpane is in front. Finder is in front when the desktop itself is.
pub fn other_in_front() -> bool { programs().1.is_some_and(|f| f != "com.apple.finder" && f != "app.driftpane.client") }
#[link(name = "IOKit", kind = "framework")]
extern "C" { fn IOPSCopyPowerSourcesInfo() -> *mut objc2::runtime::AnyObject; fn IOPSGetProvidingPowerSourceType(blob: *const objc2::runtime::AnyObject) -> *const NSString; }
#[link(name = "CoreGraphics", kind = "framework")]
extern "C" { fn CGMainDisplayID() -> u32; fn CGDisplayIsAsleep(d: u32) -> u32; }
pub fn on_battery() -> bool { unsafe { let Some(blob) = Retained::from_raw(IOPSCopyPowerSourcesInfo()) else { return false }; IOPSGetProvidingPowerSourceType(&*blob).as_ref().is_some_and(|s| s.to_string() == "Battery Power") } }
pub fn screen_asleep() -> bool { unsafe { CGDisplayIsAsleep(CGMainDisplayID()) != 0 } }

/// Reads one Core Audio property. This only looks; nothing is recorded, so macOS has nothing to ask.
fn read<T: Copy>(of: AudioObjectID, what: u32, zero: T) -> Option<T> {
    let (mut v, mut size, mut at) = (zero, std::mem::size_of::<T>() as u32, address(what));
    (unsafe { AudioObjectGetPropertyData(of, NonNull::from(&mut at), 0, std::ptr::null(), NonNull::from(&mut size), NonNull::from(&mut v).cast()) } == 0).then_some(v)
}
fn address(what: u32) -> AudioObjectPropertyAddress { AudioObjectPropertyAddress { mSelector: what, mScope: kAudioObjectPropertyScopeGlobal, mElement: 0 } }
/// Every process known to the sound system. Empty before macOS 14.2, which can't tell.
fn listeners() -> Vec<AudioObjectID> {
    let (system, mut at, mut size) = (kAudioObjectSystemObject as AudioObjectID, address(kAudioHardwarePropertyProcessObjectList), 0u32);
    unsafe {
        if AudioObjectGetPropertyDataSize(system, NonNull::from(&mut at), 0, std::ptr::null(), NonNull::from(&mut size)) != 0 || size == 0 { return vec![] }
        let mut v = vec![0; size as usize / 4];
        if AudioObjectGetPropertyData(system, NonNull::from(&mut at), 0, std::ptr::null(), NonNull::from(&mut size), NonNull::from(&mut v[0]).cast()) != 0 { return vec![] }
        v.truncate(size as usize / 4); v
    }
}
extern "C" { fn dlsym(lib: *mut c_void, name: *const c_char) -> *const c_void; }
/// The process this one works for, as Activity Monitor and privacy settings see it. Web engines need this: their names never mention the app.
fn responsible(pid: i32) -> i32 {
    // Not in Apple's headers, so it is looked up (-2 searches everything loaded) rather than relied on.
    let f = unsafe { dlsym(-2isize as *mut c_void, c"responsibility_get_pid_responsible_for_pid".as_ptr()) };
    if f.is_null() { return pid }
    match unsafe { std::mem::transmute::<*const c_void, extern "C" fn(i32) -> i32>(f)(pid) } { p if p > 0 => p, _ => pid }
}
/// Everything playing sound now, except this app and the web pages it shows.
fn sounding() -> Vec<Noise> {
    let me = std::process::id() as i32;
    listeners().into_iter().filter(|o| read(*o, kAudioProcessPropertyIsRunningOutput, 0u32) == Some(1)).filter_map(|o| {
        let pid = read(o, kAudioProcessPropertyPID, 0i32)?;
        let app = read(o, kAudioProcessPropertyBundleID, std::ptr::null_mut::<NSString>()).and_then(|s| unsafe { Retained::from_raw(s) }).map_or(String::new(), |s| s.to_string());
        let up = responsible(pid);
        if pid == me || up == me || app.starts_with("com.apple.WebKit") && up == responsible(me) { return None }
        let parent = if up == pid { None } else { NSRunningApplication::runningApplicationWithProcessIdentifier(up).and_then(|a| a.bundleIdentifier()).map(|s| s.to_string()) };
        Some(Noise { app, parent })
    }).collect()
}

/// Whether macOS opened the app at login rather than a person. Only true while the app is finishing its launch.
pub fn opened_at_login() -> bool { NSAppleEventManager::sharedAppleEventManager().currentAppleEvent().is_some_and(|e| at_login_event(&e)) }
fn at_login_event(e: &NSAppleEventDescriptor) -> bool {
    let code = |s: &[u8; 4]| u32::from_be_bytes(*s);
    // kAEOpenApplication, keyAEPropData and keyAELaunchedAsLogInItem.
    let (id, mark): (u32, Option<Retained<NSAppleEventDescriptor>>) = unsafe { (msg_send![e, eventID], msg_send![e, paramDescriptorForKeyword: code(b"prdt")]) };
    id == code(b"oapp") && mark.is_some_and(|d| { let v: u32 = unsafe { msg_send![&d, enumCodeValue] }; v == code(b"lgit") })
}

#[link(name = "ServiceManagement", kind = "framework")]
extern "C" {}
fn service() -> Retained<AnyObject> { unsafe { msg_send![class!(SMAppService), mainAppService] } }
/// Whether macOS opens the app at login: yes, no, or waiting for the user to allow it in System Settings.
pub fn at_login() -> &'static str { let s: isize = unsafe { msg_send![&service(), status] }; match s { 1 => "on", 2 => "waiting", _ => "off" } }
pub fn set_at_login(on: bool) -> Result<(), String> {
    let r: Result<(), Retained<NSError>> = unsafe { if on { msg_send![&service(), registerAndReturnError: _] } else { msg_send![&service(), unregisterAndReturnError: _] } };
    r.map_err(|e| e.localizedDescription().to_string())
}
/// Moves a folder to the Trash, where the user can still get it back.
pub fn trash(p: &std::path::Path) -> Result<(), String> {
    let url = NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy()));
    NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&url, None).map_err(|e| e.localizedDescription().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rule(app: &str, when: &str, act: &str) -> Rule { Rule { app: app.into(), name: String::new(), when: when.into(), act: act.into() } }
    fn open(apps: &[&str]) -> Vec<Program> { apps.iter().map(|a| Program { app: a.to_string(), name: a.to_string() }).collect() }
    fn noise(app: &str, parent: Option<&str>) -> Noise { Noise { app: app.into(), parent: parent.map(Into::into) } }
    #[test] fn rules_follow_open_front_and_sounding_apps() {
        let ask = |rules: &[Rule], front, sound: &[Noise]| { let w = wanted(rules, &open(&["game", "music"]), front, sound); (w.pause, w.mute, w.stop) };
        assert_eq!(ask(&[], None, &[noise("music", None)]), (false, false, false));
        assert_eq!(ask(&[rule("game", "open", "pause")], None, &[]), (true, false, false));
        assert_eq!(ask(&[rule("game", "front", "pause")], Some("music"), &[]), (false, false, false));
        assert_eq!(ask(&[rule("game", "front", "stop"), rule("music", "open", "mute")], Some("game"), &[]), (false, true, true));
        assert_eq!(ask(&[rule("closed", "open", "mute")], None, &[]), (false, false, false));
        let sound = [rule("music", "sound", "mute")];
        assert_eq!(ask(&sound, Some("music"), &[noise("game", None)]), (false, false, false));
        assert_eq!(ask(&sound, None, &[noise("music", None)]), (false, true, false));
        assert_eq!(ask(&[rule(ANY, "sound", "mute")], None, &[noise("anything", None)]), (false, true, false));
        assert_eq!(ask(&[rule(ANY, "sound", "mute"), rule(ANY, "open", "pause")], None, &[]), (false, false, false));
    }
    #[test] fn helpers_count_for_their_app() {
        let open = open(&["com.foo.app", "com.foo.app.beta", "com.apple.Safari"]);
        let owner = |app, parent| noise(app, parent).owner(&open).to_string();
        assert_eq!(owner("com.foo.app.helper", None), "com.foo.app");
        assert_eq!(owner("com.foo.app.helper", Some("com.apple.Terminal")), "com.foo.app");
        assert_eq!(owner("com.foo.app.beta.helper", None), "com.foo.app.beta");
        assert_eq!(owner("com.foo.apple", None), "com.foo.apple");
        assert_eq!(owner("com.apple.WebKit.GPU", Some("com.apple.Safari")), "com.apple.Safari");
        assert_eq!(owner("", Some("com.apple.Terminal")), "com.apple.Terminal");
    }
    #[test] fn old_rules_still_load() {
        let load = |s: &str| serde_json::from_str::<Rule>(s).unwrap();
        assert_eq!(load(r#"{"app":"a","name":"","front":true,"mute":false}"#), rule("a", "front", "pause"));
        assert_eq!(load(r#"{"app":"a","name":"","front":false,"mute":true}"#), rule("a", "open", "mute"));
        assert_eq!(load(r#"{"app":"a"}"#), rule("a", "open", "pause"));
        let new = rule(ANY, "sound", "stop");
        assert_eq!(load(&serde_json::to_string(&new).unwrap()), new);
        let p: crate::player::Playback = serde_json::from_str(r#"{"volume":0.2,"rules":[{"app":"a","name":"A","front":true,"mute":true}]}"#).unwrap();
        assert!(p.volume == 0.2 && p.rules[0].when == "front" && p.rules[0].act == "mute");
    }
    /// Shows what this Mac reports; run with --nocapture to see it.
    #[test] fn sounding_processes_can_be_read() {
        let t = std::time::Instant::now(); let v = sounding(); let took = t.elapsed();
        for o in listeners() { let pid = read(o, kAudioProcessPropertyPID, 0i32).unwrap_or(0); println!("{o} pid {pid} for {} output {:?}", responsible(pid), read(o, kAudioProcessPropertyIsRunningOutput, 0u32)); }
        let t = std::time::Instant::now(); for _ in 0..20 { sounding(); }
        println!("first {took:?}, then {:?} each {v:?}", t.elapsed() / 20);
    }
    #[test] fn login_launches_are_told_apart() {
        let code = |s: &[u8; 4]| u32::from_be_bytes(*s);
        let event = |id| -> Retained<NSAppleEventDescriptor> { let none: Option<&NSAppleEventDescriptor> = None; unsafe { msg_send![class!(NSAppleEventDescriptor), appleEventWithEventClass: code(b"aevt"), eventID: code(id), targetDescriptor: none, returnID: -1i16, transactionID: 0i32] } };
        let mark = |e: &NSAppleEventDescriptor, v| unsafe { let d: Retained<NSAppleEventDescriptor> = msg_send![class!(NSAppleEventDescriptor), descriptorWithEnumCode: code(v)]; let _: () = msg_send![e, setParamDescriptor: &*d, forKeyword: code(b"prdt")]; };
        let (login, plain, service, other) = (event(b"oapp"), event(b"oapp"), event(b"oapp"), event(b"rapp"));
        mark(&login, b"lgit"); mark(&service, b"svit"); mark(&other, b"lgit");
        assert_eq!([&login, &plain, &service, &other].map(|e| at_login_event(e)), [true, false, false, false]);
        assert!(!opened_at_login());
    }
    /// Prints what covers each display right now.
    #[test] #[ignore = "looks at the windows on this Mac"] fn covers_now() {
        // Reading display sizes works from any thread, and nothing is drawn here.
        let mtm = unsafe { objc2::MainThreadMarker::new_unchecked() };
        println!("{:?}", covers(&crate::player::screens(mtm)));
    }
    #[test] fn covering_windows_are_told_apart() {
        let (whole, free, bar) = ([0., 0., 1470., 956.], [0., 33., 1470., 923.], (24., 1., [0., 0., 1470., 33.]));
        let of = |panes: &[Pane]| cover(whole, free, panes, 7.);
        assert_eq!(of(&[bar, (0., 2., [100., 100., 800., 600.])]), Cover::None);
        assert_eq!(of(&[bar, (0., 2., [0., 33., 1470., 923.])]), Cover::Most);
        assert_eq!(of(&[(0., 2., [0., 33., 1470., 923.])]), Cover::Full);
        assert_eq!(of(&[bar, (0., 7., [0., 33., 1470., 923.])]), Cover::None);
        // A window on the display next door hides nothing here.
        assert_eq!(cover([1470., 0., 1920., 1080.], [1470., 25., 1920., 1055.], &[bar, (0., 2., whole)], 7.), Cover::None);
    }
    #[test] fn power_and_screen_can_be_read() { println!("battery {}, asleep {}", on_battery(), screen_asleep()); }
    #[test] fn startup_state_can_be_read() { assert!(["on", "off", "waiting"].contains(&at_login())); }
}
