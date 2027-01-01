mod app;
mod audio;
mod desk;
mod media;
mod library;
mod look;
mod player;
mod saver;
mod scene;
mod steam;
mod update;
mod vault;
mod workshop;

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use tauri::{menu::{Menu, MenuItem}, tray::TrayIconBuilder, Emitter, Manager, RunEvent, WindowEvent};

/// Counts every time the window opens or closes, so that an old wait knows it is out of date.
static TURN: AtomicU64 = AtomicU64::new(0);
/// Asks a closed window every minute whether it can go. Hidden, it would hold on to hundreds of megabytes.
fn rest(app: tauri::AppHandle) {
    let turn = TURN.fetch_add(1, Relaxed) + 1;
    tauri::async_runtime::spawn(async move { loop {
        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        let Some(w) = app.get_webview_window("main").filter(|_| TURN.load(Relaxed) == turn) else { return };
        if w.is_visible().unwrap_or(true) { return }
        // The page answers with the command of the same name, unless something in it would be lost.
        let _ = w.emit("rest", ());
    } });
}

/// Opens the main window, making it first if the app has been running without one.
fn show(app: &tauri::AppHandle) {
    TURN.fetch_add(1, Relaxed);
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
    let w = app.get_webview_window("main").map_or_else(|| tauri::WebviewWindowBuilder::from_config(app, &app.config().app.windows[0])?.build(), Ok);
    match w { Ok(w) => { let _ = w.show(); let _ = w.set_focus(); } Err(e) => eprintln!("window: {e:#}") }
}

/// Search boxes don't need word suggestions, and asking macOS for them can stall typing.
fn quiet_typing() {
    use objc2_foundation::{NSString, NSUserDefaults};
    let d = NSUserDefaults::standardUserDefaults();
    for k in ["NSAutomaticTextCompletionEnabled", "NSAutomaticInlinePredictionEnabled", "NSAutomaticSpellingCorrectionEnabled", "WebAutomaticSpellingCorrectionEnabled", "WebContinuousSpellCheckingEnabled"] { d.setBool_forKey(false, &NSString::from_str(k)) }
}

fn main() {
    let updated = app::take_over();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .invoke_handler(tauri::generate_handler![app::snapshot, app::linked, app::apply, app::clear, app::set_playback, app::set_properties, app::set_favorite, app::import,
            app::link_begin, app::link_poll, app::unlink, app::account, app::browse, app::subscribe, app::download, app::engine_assets, app::set_playlist, app::next, app::remove, app::programs, app::at_login, app::set_at_login, app::try_saver, app::set_preset, app::set_look, app::set_key, app::resume, app::ready, app::rest, app::reset, app::about, app::update_check, app::update_get, app::update_install, app::update_open, app::open_data, app::open_page, app::save_playlist, app::creator, app::edit_open, app::edit_picture, app::edit_still, app::edit_save])
        .setup(move |a| {
            quiet_typing();
            a.manage(app::App::new(a.path().app_data_dir()?)?);
            if updated { a.state::<app::App>().tidy() }
            // At login only wallpapers and the menu bar item appear, with no window or Dock icon until asked for.
            let hidden = desk::opened_at_login();
            if hidden { a.set_activation_policy(tauri::ActivationPolicy::Accessory) } else { show(a.handle()) }
            let item = |id, t| MenuItem::with_id(a, id, t, true, None::<&str>);
            let menu = Menu::with_items(a, &[&item("open", "Open Driftpane")?, &item("pause", "Pause or Resume Wallpapers")?, &item("next", "Next in Playlist")?, &item("quit", "Quit Driftpane")?])?;
            TrayIconBuilder::new().icon(a.default_window_icon().expect("bundled icon").clone()).tooltip("Driftpane").menu(&menu)
                .on_menu_event(|a, e| match e.id().as_ref() { "open" => show(a), "pause" => { app::toggle_pause(); } "next" => app::advance(a), "quit" => a.exit(0), _ => {} }).build(a)?;
            app::start(a.handle(), !hidden);
            if let Err(e) = app::listen(a.handle(), &a.state::<app::App>().keys()) { eprintln!("shortcuts: {e}") }
            app::start_timer(a.handle().clone());
            Ok(())
        })
        // Closing the window leaves only the menu bar icon, with wallpapers running; quit from its menu.
        .on_window_event(|w, e| if let WindowEvent::CloseRequested { api, .. } = e { api.prevent_close(); let _ = w.hide(); let _ = w.app_handle().set_activation_policy(tauri::ActivationPolicy::Accessory); rest(w.app_handle().clone()); })
        .build(tauri::generate_context!()).expect("could not start Driftpane")
        .run(|a, e| match e { RunEvent::Reopen { .. } => show(a), RunEvent::Exit => app::finish(a),
            // Wallpapers go on without a window. Quitting gives a code, or skips this event.
            RunEvent::ExitRequested { code: None, api, .. } => api.prevent_exit(), _ => {} });
}
