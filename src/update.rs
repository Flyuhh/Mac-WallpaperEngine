//! New versions of Driftpane, from its releases on GitHub.
use anyhow::{bail, ensure, Context, Result};
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{io::{BufRead, BufReader, Read, Write}, os::{fd::AsRawFd, unix::{ffi::OsStrExt, net::{UnixListener, UnixStream}}}, path::{Path, PathBuf}, process::Command, time::{Duration, Instant}};

const LATEST: &str = "https://api.github.com/repos/Flyuhh/Mac-WallpaperEngine/releases/latest";
const FILES: &str = "https://github.com/Flyuhh/Mac-WallpaperEngine/releases/download/";
const LARGEST: u64 = 500 << 20;

#[derive(Clone, Serialize)]
pub struct Update { pub version: String, pub size: u64, #[serde(skip)] url: String, #[serde(skip)] sum: String }

/// Reads GitHub's answer: the newest release, if it is newer than `now` and has a disk image for this Mac.
fn pick(release: &Value, now: &Version) -> Option<Update> {
    let version = Version::parse(release["tag_name"].as_str()?.trim_start_matches('v')).ok()?;
    if version <= *now || release["draft"] == true || release["prerelease"] == true { return None }
    release["assets"].as_array()?.iter().find_map(|a| {
        let (url, sum, size) = (a["browser_download_url"].as_str()?, a["digest"].as_str()?.strip_prefix("sha256:")?, a["size"].as_u64()?);
        (url.starts_with(FILES) && url.ends_with("-apple-silicon.dmg") && size <= LARGEST).then(|| Update { version: version.to_string(), size, url: url.into(), sum: sum.to_lowercase() })
    })
}
pub async fn check(http: &reqwest::Client, now: &Version) -> Result<Option<Update>> {
    let r = http.get(LATEST).header("accept", "application/vnd.github+json").timeout(std::time::Duration::from_secs(20)).send().await?;
    // There is nothing to find before the first release.
    if r.status() == reqwest::StatusCode::NOT_FOUND { return Ok(None) }
    Ok(pick(&r.error_for_status()?.json().await?, now))
}
/// Downloads the disk image into `dir`, in place of any older one, and makes sure that it arrived unchanged.
pub async fn fetch(http: &reqwest::Client, u: &Update, dir: &Path, progress: impl Fn(u64, u64)) -> Result<PathBuf> {
    let file = dir.join(format!("Driftpane-{}.dmg", u.version));
    if std::fs::read(&file).is_ok_and(|b| sum(&b) == u.sum) { return Ok(file) }
    let mut r = http.get(&u.url).send().await?.error_for_status()?;
    let mut all = Vec::with_capacity(u.size as usize);
    while let Some(part) = r.chunk().await? {
        all.extend_from_slice(&part);
        ensure!(all.len() as u64 <= u.size, "The download is larger than it should be");
        progress(all.len() as u64, u.size);
    }
    if sum(&all) != u.sum { bail!("The download was damaged. Try again") }
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&file, &all)).context("The update could not be saved")?;
    Ok(file)
}
fn sum(b: &[u8]) -> String { Sha256::digest(b).iter().map(|b| format!("{b:02x}")).collect() }

/// The app that is running, if it is somewhere it can be replaced: not on a disk image, and not a copy macOS made for safety.
pub fn installed() -> Result<PathBuf> {
    let exe = std::env::current_exe()?.canonicalize()?;
    let app = exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).context("Driftpane isn't running as an app")?;
    ensure!(!app.starts_with("/Volumes") && !app.to_string_lossy().contains("/AppTranslocation/"), "Driftpane isn't in the Applications folder");
    Ok(app.into())
}
fn run(tool: &str, args: &[&std::ffi::OsStr]) -> Result<String> {
    let o = Command::new(tool).args(args).output()?;
    ensure!(o.status.success(), "{}: {}", tool.rsplit('/').next().unwrap_or(tool), String::from_utf8_lossy(&o.stderr).trim());
    Ok(String::from_utf8_lossy(&o.stdout).trim().into())
}
macro_rules! run { ($tool:expr, $($a:expr),+) => { run($tool, &[$(AsRef::<std::ffi::OsStr>::as_ref($a)),+]) } }

/// Where the other copy waits: first the new one, and after the swap the old one. It has to be on the same disk.
fn aside(app: &Path) -> PathBuf { app.with_file_name(format!(".{}.update", app.file_name().unwrap_or_default().to_string_lossy())) }

/// Takes the new app out of the disk image, and makes sure that it is whole and is the version that was offered.
fn unpack(image: &Path, app: &Path, id: &str, version: &str) -> Result<()> {
    let (mount, new) = (image.with_extension("mount"), aside(app));
    let _ = run!("/usr/bin/hdiutil", "detach", "-force", &mount);
    if new.exists() { std::fs::remove_dir_all(&new)? }
    std::fs::create_dir_all(&mount)?;
    run!("/usr/bin/hdiutil", "attach", "-nobrowse", "-readonly", "-noautoopen", "-mountpoint", &mount, image)?;
    let copied = run!("/usr/bin/ditto", &mount.join("Driftpane.app"), &new);
    let _ = run!("/usr/bin/hdiutil", "detach", "-force", &mount);
    let checked = copied.and_then(|_| {
        run!("/usr/bin/codesign", "--verify", "--deep", "--strict", &new)?;
        let plist = new.join("Contents/Info.plist");
        for (key, want) in [("CFBundleIdentifier", id), ("CFBundleShortVersionString", version)] {
            let is = run!("/usr/bin/plutil", "-extract", key, "raw", "-o", "-", &plist)?;
            ensure!(is == want, "The update is {is}, not {want}");
        }
        Ok(())
    });
    if checked.is_err() { let _ = std::fs::remove_dir_all(&new); }
    checked
}
/// Exchanges the app and the copy next to it in one step, so there is a whole app in its place at any moment.
fn swap(app: &Path) -> Result<()> {
    let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes());
    let (a, b) = (c(&aside(app))?, c(app)?);
    // SAFETY: both are valid C strings for the length of the call.
    if unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) } != 0 { return Err(std::io::Error::last_os_error()).context("The app could not be replaced") }
    Ok(())
}

/// What the old version gives the new one: the Steam sign-in, which macOS would otherwise ask about, and its place in the Keychain.
#[derive(Serialize, Deserialize)]
pub struct Handover { pub secret: Option<Vec<u8>>, pub place: u32 }

/// Only this user can look inside the folder.
fn meeting() -> PathBuf { std::env::temp_dir().join("app.driftpane.update") }
/// The program at the other end.
fn caller(s: &UnixStream) -> Option<PathBuf> {
    let (mut pid, mut len) = (0i32, size_of::<i32>() as libc::socklen_t);
    // SAFETY: the pointers are to a value of the given size, and to a buffer of the given length.
    unsafe {
        if libc::getsockopt(s.as_raw_fd(), libc::SOL_LOCAL, libc::LOCAL_PEERPID, (&raw mut pid).cast(), &mut len) != 0 { return None }
        let mut b = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        let n = libc::proc_pidpath(pid, b.as_mut_ptr().cast(), b.len() as u32);
        (n > 0).then(|| PathBuf::from(std::ffi::OsStr::from_bytes(&b[..n as usize])))
    }
}
/// Waits for the new version of `app`, gives it `give`, and returns where it saved the sign-in. The connection has to stay
/// open until this version is gone, because that is what the new one waits for.
fn hand_over(door: &UnixListener, app: &Path, give: &Handover, patience: Duration) -> Result<(UnixStream, Option<u32>)> {
    door.set_nonblocking(true)?;
    let end = Instant::now() + patience;
    loop {
        match door.accept() {
            Ok((s, _)) => {
                if !caller(&s).is_some_and(|p| p.starts_with(app.join("Contents/MacOS"))) { continue }
                s.set_nonblocking(false)?; s.set_read_timeout(Some(Duration::from_secs(10)))?;
                let mut line = serde_json::to_vec(give)?; line.push(b'\n');
                (&s).write_all(&line)?;
                let mut answer = String::new();
                let place = BufReader::new(&s).read_line(&mut answer).ok().and_then(|_| serde_json::from_str(&answer).ok()).flatten();
                return Ok((s, place));
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => { ensure!(Instant::now() < end, "The new version didn't start"); std::thread::sleep(Duration::from_millis(50)) }
            Err(e) => return Err(e.into()),
        }
    }
}
/// Puts the downloaded version in place of the running one and opens it. If it doesn't start, everything goes back.
pub fn install(image: &Path, app: &Path, id: &str, version: &str, give: &Handover) -> Result<(UnixStream, Option<u32>)> {
    unpack(image, app, id, version)?;
    let path = meeting(); let _ = std::fs::remove_file(&path);
    let door = UnixListener::bind(&path)?;
    swap(app)?;
    let met = run!("/usr/bin/open", "-n", app).and_then(|_| hand_over(&door, app, give, Duration::from_secs(30)));
    let _ = std::fs::remove_file(&path);
    if met.is_err() { swap(app)? }
    let _ = std::fs::remove_dir_all(aside(app));
    met
}
/// The first thing a new version does: takes over from the old one, if that is waiting, and lets it quit. `save` keeps the
/// sign-in and gives its place. True if there was an old version.
pub fn take_over(save: impl FnOnce(u32, &[u8]) -> Option<u32>) -> bool {
    let Ok(s) = UnixStream::connect(meeting()) else { return false };
    let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
    let (mut r, mut line) = (BufReader::new(&s), String::new());
    if r.read_line(&mut line).is_err() { return false }
    let Ok(h) = serde_json::from_str::<Handover>(&line) else { return false };
    let place = h.secret.and_then(|b| save(h.place, &b));
    let _ = (&s).write_all(format!("{}\n", serde_json::json!(place)).as_bytes());
    // Ends when the old version has quit, so that the two never share the settings or the desktop.
    let _ = r.read(&mut [0]);
    true
}

#[cfg(test)] mod tests {
    use super::*;
    use serde_json::json;
    fn release(tag: &str, url: &str) -> Value { json!({ "tag_name": tag, "draft": false, "prerelease": false, "assets": [{ "browser_download_url": "https://github.com/x/notes.txt", "digest": null, "size": 1 }, { "browser_download_url": url, "digest": "sha256:AB12", "size": 12 }] }) }
    #[test] fn only_newer_releases_are_offered() {
        let (now, url) = (Version::new(0, 1, 9), format!("{FILES}v0.1.10/Driftpane-0.1.10-apple-silicon.dmg"));
        let u = pick(&release("v0.1.10", &url), &now).unwrap();
        assert_eq!((u.version.as_str(), u.size, u.sum.as_str()), ("0.1.10", 12, "ab12"));
        assert!(pick(&release("v0.1.9", &url), &now).is_none() && pick(&release("v0.1.8", &url), &now).is_none());
        assert!(pick(&release("nonsense", &url), &now).is_none() && pick(&json!({ "message": "rate limited" }), &now).is_none());
        // Files from anywhere else are never downloaded.
        assert!(pick(&release("v0.1.10", "https://example.com/Driftpane-0.1.10-apple-silicon.dmg"), &now).is_none());
        let mut early = release("v0.1.10", &url); early["prerelease"] = json!(true); assert!(pick(&early, &now).is_none());
        assert!(pick(&release("v0.2.0", &url), &Version::parse("0.2.0-beta.1").unwrap()).is_some());
    }
    #[test] fn only_the_new_version_gets_the_sign_in() {
        let dir = std::env::temp_dir().join(format!("driftpane-door-{}", std::process::id())); let _ = std::fs::remove_dir_all(&dir); std::fs::create_dir_all(&dir).unwrap();
        let door = UnixListener::bind(dir.join("s")).unwrap(); let give = Handover { secret: Some(b"secret".to_vec()), place: 3 };
        // This test isn't inside the app, so it gets nothing.
        let mut s = UnixStream::connect(dir.join("s")).unwrap();
        assert!(hand_over(&door, Path::new("/Applications/Nothing.app"), &give, Duration::from_millis(200)).is_err());
        let mut b = Vec::new(); s.read_to_end(&mut b).unwrap(); assert!(b.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test] fn the_two_apps_change_places() {
        let dir = std::env::temp_dir().join(format!("driftpane-swap-{}", std::process::id())); let _ = std::fs::remove_dir_all(&dir); let app = dir.join("A.app");
        for (d, t) in [(&app, "old"), (&aside(&app), "new")] { std::fs::create_dir_all(d).unwrap(); std::fs::write(d.join("v"), t).unwrap(); }
        swap(&app).unwrap();
        assert_eq!((std::fs::read(app.join("v")).unwrap(), std::fs::read(aside(&app).join("v")).unwrap()), (b"new".to_vec(), b"old".to_vec()));
        std::fs::remove_dir_all(&dir).unwrap(); assert!(swap(&app).is_err());
    }
    #[test] #[ignore = "downloads the newest release from GitHub"] fn a_release_arrives_whole() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let http = reqwest::Client::builder().user_agent("Driftpane").build().unwrap();
            let u = check(&http, &Version::new(0, 0, 1)).await.unwrap().unwrap();
            let dir = std::env::temp_dir().join("driftpane-update-test");
            let f = fetch(&http, &u, &dir, |_, _| ()).await.unwrap();
            println!("{} {} {}", u.version, u.size, f.display());
            assert_eq!(std::fs::metadata(&f).unwrap().len(), u.size);
            assert!(fetch(&http, &Update { version: "9.9.9".into(), sum: "00".into(), ..u.clone() }, &dir, |_, _| ()).await.is_err() && f.exists());
            assert!(check(&http, &Version::new(99, 0, 0)).await.unwrap().is_none());
            std::fs::remove_dir_all(dir).unwrap();
        });
    }
}
