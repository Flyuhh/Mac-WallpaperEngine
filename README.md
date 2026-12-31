# Driftpane

An animated wallpaper client for macOS, written in Rust. It links to your Steam account, shows the Wallpaper Engine items you're subscribed to, browses the Steam Workshop, and plays wallpapers behind your desktop icons.

Driftpane is an independent project. It isn't affiliated with or endorsed by Valve or the makers of Wallpaper Engine. Downloading Workshop items requires a Steam account that owns Wallpaper Engine.

## Build and run

Needs Rust (`brew install rust`) and Apple's Command Line Tools.

    scripts/bundle.sh
    open dist/Driftpane.app

The app is signed only for local use. After a rebuild, macOS may ask again before letting it read its saved Steam sign-in. Closing the window also removes Driftpane from the Dock and leaves wallpapers running; reopen or quit it from the menu bar icon.

## Releases

Change `version` in `Cargo.toml` and push to `main`. GitHub then builds the app and adds it to Releases as a disk image (`.dmg`), tagged `v` plus that version; a version that's already released is skipped. Versions with a dash, such as `0.2.0-beta.1`, are marked as pre-releases.

Driftpane looks for a newer release when it starts and offers to download it; the **Update** button at the top right does the same at any time. The download is checked against the checksum GitHub lists, then opened for you to drag to Applications.

To install, open the disk image and drag Driftpane to Applications. Release builds are for Macs with Apple silicon and aren't notarized by Apple, so macOS blocks the first launch. To allow it, open System Settings → Privacy & Security and choose **Open Anyway**.

## Linking Steam

Choose **Link Steam** and scan the code with the Steam mobile app. Your password is never entered in Driftpane. The sign-in token is kept in the macOS Keychain, and **Unlink** deletes it. Sign-in and downloads use the same network protocol as the Steam client, which Valve doesn't document for third-party apps, so a Steam change could break them.

## What works

| Type | Support |
| --- | --- |
| Video | MP4, MOV and M4V through AVPlayer; WebM through WebKit |
| Web | Yes, with live user properties, pointer movement and clicks on the bare desktop. They can react to sound (see below) |
| Scene | Image layers, shader effects, particles, animated and video textures, normal, add, multiply and screen blending, pointer parallax, sound, text, user properties |
| Application | No, these are Windows programs |

Playlists rotate through library wallpapers on a timer, in order or shuffled. **Next** is also in the menu bar.

Scene text uses the wallpaper's own fonts. Scripts react to the pointer and to clicks on the bare desktop. Scripts and keyframes can change a layer's position, scale, rotation, colour, opacity, visibility and text, and effect settings. They run in an embedded engine with no file or network access, and need the shared scene effect files. Sound follows the mute and volume settings.

Wallpapers can move with the sound your Mac is playing. This is off by default: turn on "Audio recording" in Settings → General and allow it when macOS asks. Sound is only measured while a wallpaper that uses it is showing, and is never saved or sent. It needs macOS 14.2 or later, as does the app.

Each wallpaper can have its own speed, fit, direction and colors, and named presets of its settings. Playlists can be saved under names too.

The editor makes a scene from a picture, or changes a copy of a downloaded one: add pictures and text, move, resize, turn and reorder layers, add the engine's effects and change their settings. It can't paint masks, make particles, puppets or timelines, or publish to the Workshop. 
Settings follows Wallpaper Engine's layout. **Performance** decides what happens while another app is in front, maximized, full screen or playing sound, on battery power and while the display sleeps, and sets the quality: frames per second, post-processing, anti-aliasing, texture resolution, shadows, soft shadows, ambient occlusion and reflections. **General** has startup, crash protection, hotkeys, fades between wallpapers, themes, sound, song display, the screen saver and a reset. "Maximized" and "full screen" are told apart by window positions and the menu bar, so no extra permission is needed. Ambient occlusion darkens the surrounding light where 3D models meet; pictures and see-through parts don't take part. Volumetric lighting has no switch because the scene renderer doesn't draw it.

Settings also has a screen saver (off by default; it covers the screen but doesn't lock the Mac), opening at login, and rules that pause, mute or stop wallpapers while another app is open, in front or playing sound.

Scenes made for HDR can glow brighter than white on HDR displays: set Post-processing to "Ultra (HDR displays)" in Settings. How far that glow spreads is an estimate.

Not supported in scenes yet: album covers and a few rare particle behaviours (hitting 3D models, ring-shaped vortices, emitters that react to sound). Some settings of path particles are best guesses, because the engine's files don't show what they mean. Unsupported parts are skipped or drawn without them, and the rest still plays.

Wallpapers can show the current song from Apple Music or Spotify (off by default, in Settings). It appears from the next time the song changes, is paused or is resumed.

Scenes often use shared shaders that ship with Wallpaper Engine. Driftpane downloads those from your own copy the first time you download a scene, or from Settings.

## Layout

- `src/steam.rs`: sign-in, ownership, subscriptions, content download
- `src/workshop.rs`: browsing without an account
- `src/library.rs`: installed and imported wallpapers
- `src/player.rs`: desktop windows, video and web playback
- `src/scene/`: package, texture and shader readers, and the scene renderer; `hlsl.rs` translates engine shaders to OpenGL, `script.rs` and `host.js` run scripts
- `src/app.rs`: commands and saved settings
- `ui/`: the window

Run the tests with `cargo test`, and add `-- --include-ignored` for the one that uses the network. Wallpapers and settings live in `~/Library/Application Support/app.driftpane.client`.
