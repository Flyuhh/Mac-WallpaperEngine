<div align="center">

<img src="icons/icon.png" width="110" alt="Driftpane icon">

# Driftpane

**Live wallpapers for your Mac, straight from Wallpaper Engine's Steam Workshop.**<br>
Free and open source. Written in Rust.

**[Download the latest version](https://github.com/Flyuhh/Mac-WallpaperEngine/releases/latest)** · [Watch the video](docs/driftpane.mp4) · [Technical details](#technical-details)

<a href="docs/driftpane.mp4"><img src="docs/preview.gif" width="800" alt="Choosing wallpapers in Driftpane and watching the desktop change. Click to watch the full video."></a>

<sub>Click for the full video (46 seconds, with sound). It's a staged demo made with Driftpane's own interface; the wallpapers in it were drawn for the video.</sub>

</div>

Wallpaper Engine is made for Windows. Driftpane lets you use its wallpapers on a Mac: link your Steam account, and the wallpapers you're subscribed to are there, ready to play behind your desktop icons.

- [How it works with the Workshop](#how-it-works-with-the-workshop)
- [Install](#install)
- [What you can do](#what-you-can-do)
- [What doesn't work](#what-doesnt-work)
- [Privacy](#privacy)
- [Technical details](#technical-details): building, releases, scene support and code layout

## How it works with the Workshop

1. **Link Steam.** Choose **Link Steam** and scan the code with the Steam app on your phone. You never type your password into Driftpane.
2. **Find a wallpaper.** Your subscriptions show up under **Installed**. To find new ones, use **Discover** and **Workshop**.
3. **Double-click it.** Driftpane downloads it if needed. Once it's installed, a double-click puts it on your desktop.

| | Do you need Wallpaper Engine? |
| --- | --- |
| Browse the Workshop | No |
| Use your own pictures and videos | No |
| Download Workshop wallpapers | **Yes**, your Steam account must own [Wallpaper Engine](https://store.steampowered.com/app/431960/Wallpaper_Engine/) |

Many wallpapers also need effect files that come with Wallpaper Engine. Driftpane downloads them from your own copy the first time you download a scene.

## Install

You need a Mac with Apple silicon (M1 or newer) and macOS 14.2 or later.

1. Download the `.dmg` from [Releases](https://github.com/Flyuhh/Mac-WallpaperEngine/releases/latest), open it and drag Driftpane to Applications.
2. Open Driftpane. macOS blocks it the first time, because the app isn't notarized by Apple.
3. To allow it, open **System Settings → Privacy & Security** and choose **Open Anyway**.

Driftpane looks for a new version when it starts. Choose **Update** and it installs the new version and opens again by itself. You can also check with the **Update** button at the top right.

Closing the window keeps your wallpapers running. Open or quit Driftpane from its icon in the menu bar.

## What you can do

- **Play animated wallpapers:** videos, web pages and scenes with particles, effects and movement that follows your pointer.
- **Use every display:** a different wallpaper on each, or the same one on all.
- **Save power:** wallpapers can pause or stop while another app is full screen, on battery power or while the display sleeps.
- **Make them yours:** change speed, colors, fit and each wallpaper's own settings, and save them as presets.
- **Rotate playlists** on a timer, in order or shuffled.
- **React to sound** and show the current song from Apple Music or Spotify. Both are off until you turn them on.
- **Make your own** from a picture, or change a copy of a wallpaper in the editor.
- **And more:** hotkeys, a screen saver, themes, rules for specific apps, and opening at login.

## What doesn't work

- **Application wallpapers.** These are Windows programs.
- **Some details in some scenes.** Parts that aren't supported are skipped, and the rest still plays. [The full list is below](#scenes).
- **Publishing to the Workshop** from Driftpane.

## Privacy

- Your Steam sign-in is kept in the macOS Keychain. **Unlink** deletes it.
- Sound is measured only while a wallpaper that uses it is showing. It's never saved or sent.

Driftpane is an independent project. It isn't affiliated with or endorsed by Valve or the makers of Wallpaper Engine.

---

# Technical details

Everything below is for people who want to build Driftpane, work on it, or know exactly what it supports.

## Build and run

You need Rust (`brew install rust`) and Apple's Command Line Tools.

```bash
sh scripts/bundle.sh
open dist/Driftpane.app
```

The app is signed only for local use. After a rebuild, macOS may ask again before letting it read its saved Steam sign-in.

Run the tests with `cargo test`. Some are skipped by default because they need the network or files that aren't in this repository; `cargo test -- --include-ignored` runs those too, and the ones whose files are missing will fail.

## Releases

Change `version` in `Cargo.toml` and push to `main`. GitHub then builds the app and adds it to Releases as a disk image (`.dmg`), tagged `v` plus that version. A version that's already released is skipped. Versions with a dash, such as `0.2.0-beta.1`, are marked as pre-releases.

The app checks each update against the checksum GitHub lists, swaps itself for the new version and opens it. The old version hands the Steam sign-in to the new one, because macOS would otherwise ask for a password after every update. If the new version doesn't start within 30 seconds, the old one goes back. If the app can't replace itself, it opens the disk image for you to drag to Applications.

## Steam

Sign-in and downloads use the same network protocol as the Steam client. Valve doesn't document it for third-party apps, so a Steam change could break them.

## Wallpaper support

| Type | Support |
| --- | --- |
| Video | MP4, MOV and M4V through AVPlayer; WebM through WebKit |
| Web | Yes, with live user properties, pointer movement and clicks on the bare desktop |
| Scene | Image layers, shader effects, particles, animated and video textures, blending (normal, add, multiply, screen), pointer parallax, sound, text and user properties |
| Application | No |

### Scenes

- **Text** uses the wallpaper's own fonts.
- **Scripts** react to the pointer and to clicks on the bare desktop. They and keyframes can change a layer's position, scale, rotation, color, opacity, visibility and text, and effect settings. Scripts run in an embedded engine with no file or network access, and need the shared effect files.
- **HDR:** scenes made for HDR can glow brighter than white on HDR displays. Set Post-processing to "Ultra (HDR displays)". How far the glow spreads is an estimate.
- **Ambient occlusion** darkens the surrounding light where 3D models meet. Pictures and see-through parts don't take part.
- **Not supported:** volumetric lighting, album covers, and a few rare particle behaviors (hitting 3D models, ring-shaped vortices, emitters that react to sound). Some path particle settings are best guesses, because the engine's files don't show what they mean.

### Sound

Turn on "Audio recording" in Settings → General and allow it when macOS asks. Songs appear from the next time the song changes, is paused or is resumed.

### Performance settings

**Performance** decides what happens while another app is in front, maximized, full screen or playing sound, on battery power and while the display sleeps. It also sets frames per second, post-processing, anti-aliasing, texture resolution, shadows, soft shadows, ambient occlusion and reflections. Driftpane tells "maximized" and "full screen" apart by window positions and the menu bar, so it needs no extra permission.

The screen saver is off by default. It covers the screen but doesn't lock the Mac.

### Editor

The editor makes a scene from a picture, or changes a copy of a downloaded one. It can add pictures and text, move, resize, turn and reorder layers, and add the engine's effects and change their settings. It can't paint masks, or make particles, puppets or timelines.

## Code layout

- `src/steam.rs`: sign-in, ownership, subscriptions, content download
- `src/workshop.rs`: browsing without an account
- `src/library.rs`: installed and imported wallpapers
- `src/player.rs`: desktop windows, video and web playback
- `src/scene/`: package, texture and shader readers, and the scene renderer; `hlsl.rs` translates engine shaders to OpenGL, `script.rs` and `host.js` run scripts
- `src/app.rs`: commands and saved settings
- `ui/`: the window

Wallpapers and settings live in `~/Library/Application Support/app.driftpane.client`.

## License

[MIT](LICENSE)
