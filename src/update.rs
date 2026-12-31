//! New versions of Driftpane, from its releases on GitHub.
use anyhow::{bail, ensure, Context, Result};
use semver::Version;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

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
