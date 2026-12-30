//! Wallpapers on disk: Workshop downloads plus folders the user imports.
use crate::steam::safe_join;
use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind { Video, Web, Scene, Application, Unknown }

#[derive(Clone, Serialize)]
pub struct Wallpaper {
    pub id: String, pub title: String, pub kind: Kind, pub dir: PathBuf, pub entry: PathBuf, pub preview: Option<PathBuf>,
    pub description: String, pub tags: Vec<String>, pub rating: String, pub properties: Map<String, Value>, pub supported: bool, /** The wallpaper asks to hear what is playing. */ pub audio: bool,
}

pub fn load(dir: &Path) -> Result<Wallpaper> {
    let raw = std::fs::read_to_string(dir.join("project.json")).context("No project.json in this folder")?;
    let v: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).context("project.json is not valid")?;
    let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    let file = s("file");
    let kind = match s("type").to_lowercase().as_str() {
        "video" => Kind::Video, "web" => Kind::Web, "scene" => Kind::Scene, "application" => Kind::Application,
        // Presets and very old items omit the type, so fall back to the file name.
        _ => match file.rsplit('.').next().unwrap_or("").to_lowercase().as_str() {
            "mp4" | "webm" | "mov" | "m4v" => Kind::Video, "html" | "htm" => Kind::Web, "json" | "pkg" => Kind::Scene, "exe" => Kind::Application, _ => Kind::Unknown },
    };
    let entry = if file.is_empty() { dir.to_path_buf() } else { safe_join(dir, &file)? };
    let preview = Some(s("preview")).filter(|p| !p.is_empty()).and_then(|p| safe_join(dir, &p).ok()).filter(|p| p.exists());
    let title = s("title");
    Ok(Wallpaper {
        id: dir.file_name().unwrap_or_default().to_string_lossy().into(), title: if title.is_empty() { "Untitled".into() } else { title },
        supported: matches!(kind, Kind::Video | Kind::Web | Kind::Scene), kind, dir: dir.into(), entry, preview, description: s("description"),
        audio: v["general"]["supportsaudioprocessing"] == true, tags: v["tags"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(String::from)).collect(),
        rating: s("contentrating"), properties: v["general"]["properties"].as_object().cloned().unwrap_or_default(),
    })
}

pub fn scan(root: &Path) -> Vec<Wallpaper> {
    let mut v: Vec<_> = std::fs::read_dir(root).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.is_dir() && p.extension().map_or(true, |e| e != "partial")).filter_map(|p| load(&p).ok()).collect();
    v.sort_by_key(|w| w.title.to_lowercase());
    v
}

/// Copies a video, HTML page or wallpaper folder into the library.
pub fn import(root: &Path, src: &Path) -> Result<Wallpaper> {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis();
    let dest = root.join(format!("local-{stamp}"));
    if src.is_dir() { load(src)?; copy_dir(src, &dest)?; return load(&dest) }
    let kind = match src.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase().as_str() {
        "mp4" | "webm" | "mov" | "m4v" => "video", "html" | "htm" => "web", e => bail!("Can't import .{e} files") };
    let name = src.file_name().context("Not a file")?.to_string_lossy().to_string();
    std::fs::create_dir_all(&dest)?;
    std::fs::copy(src, dest.join(&name))?;
    let project = serde_json::json!({ "title": src.file_stem().unwrap_or_default().to_string_lossy(), "type": kind, "file": name });
    std::fs::write(dest.join("project.json"), serde_json::to_vec_pretty(&project)?)?;
    load(&dest)
}

pub fn copy_dir(a: &Path, b: &Path) -> Result<()> {
    std::fs::create_dir_all(b)?;
    for e in std::fs::read_dir(a)? {
        let (e, t) = { let e = e?; let t = e.file_type()?; (e, t) };
        if t.is_dir() { copy_dir(&e.path(), &b.join(e.file_name()))? } else if t.is_file() { std::fs::copy(e.path(), b.join(e.file_name()))?; }
    }
    Ok(())
}
