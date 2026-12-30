//! Makes and changes scenes kept in plain folders, in the same files that the original's editor writes.
use super::{assets::{Assets, Package}, shader};
use crate::steam::safe_join;
use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::path::Path;

/// Wraps an ordinary picture in a .tex file, keeping it compressed. Gives its size too.
fn texture(picture: &Path) -> Result<(Vec<u8>, u32, u32)> { wrap(image::ImageReader::open(picture)?.with_guessed_format()?.decode().context("This picture can't be read")?, true) }
/// `clamp` stops the edges from repeating.
pub fn wrap(img: image::DynamicImage, clamp: bool) -> Result<(Vec<u8>, u32, u32)> {
    let img = if img.width().max(img.height()) > 8192 { img.resize(8192, 8192, image::imageops::FilterType::Triangle) } else { img };
    let (w, h, mut png) = (img.width(), img.height(), std::io::Cursor::new(vec![]));
    img.to_rgba8().write_to(&mut png, image::ImageFormat::Png)?;
    let png = png.into_inner();
    let mut out = b"TEXV0005\0TEXI0001\0".to_vec();
    let put = |out: &mut Vec<u8>, list: &[u32]| out.extend(list.iter().flat_map(|n| n.to_le_bytes()));
    // Format 0 is plain RGBA, flag 2 is for clamped edges, and 13 says that a PNG is inside.
    put(&mut out, &[0, if clamp { 2 } else { 0 }, w, h, w, h, 0]);
    out.extend(b"TEXB0003\0"); put(&mut out, &[1, 13, 1, w, h, 0, 0, png.len() as u32]); out.extend(png);
    Ok((out, w, h))
}

fn write(path: &Path, v: &Value) -> Result<()> {
    if let Some(p) = path.parent() { std::fs::create_dir_all(p)? }
    // Written aside first, so that a crash can't leave half a file.
    let aside = path.with_extension("json.new");
    std::fs::write(&aside, serde_json::to_vec_pretty(v)?)?; Ok(std::fs::rename(aside, path)?)
}

/// Copies a picture into a scene and gives the layer that shows it.
pub fn add_picture(dir: &Path, picture: &Path, screen: [f32; 2]) -> Result<Value> {
    let (tex, w, h) = texture(picture)?;
    let title = picture.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let base: String = title.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).take(40).collect();
    let name = (1..).map(|n| if n == 1 { format!("picture_{base}") } else { format!("picture_{base}_{n}") }).find(|n| !dir.join(format!("models/{n}.json")).exists()).unwrap();
    std::fs::create_dir_all(dir.join("materials"))?; std::fs::write(dir.join(format!("materials/{name}.tex")), tex)?;
    write(&dir.join(format!("materials/{name}.json")), &json!({ "passes": [{ "blending": "translucent", "cullmode": "nocull", "depthtest": "disabled", "depthwrite": "disabled", "shader": "genericimage2", "textures": [name] }] }))?;
    write(&dir.join(format!("models/{name}.json")), &json!({ "autosize": true, "material": format!("materials/{name}.json") }))?;
    // Pictures bigger than the scene are made to fit inside it.
    let scale = (screen[0] / w as f32).min(screen[1] / h as f32).min(1.);
    Ok(json!({ "name": title, "image": format!("models/{name}.json"), "origin": format!("{} {} 0", screen[0] / 2., screen[1] / 2.), "scale": format!("{scale} {scale} 1"), "angles": "0 0 0", "size": format!("{w} {h}"), "alpha": 1.0, "color": "1 1 1", "visible": true, "parallaxDepth": "1 1", "effects": [] }))
}

/// Starts a scene as large as one picture.
pub fn create(dir: &Path, picture: &Path) -> Result<()> {
    let (w, h) = image::ImageReader::open(picture)?.with_guessed_format()?.into_dimensions().context("This picture can't be read")?;
    let k = (8192. / w.max(h) as f32).min(1.); let (w, h) = ((w as f32 * k).round().max(1.), (h as f32 * k).round().max(1.));
    std::fs::create_dir_all(dir)?;
    let made = (|| { let mut layer = add_picture(dir, picture, [w, h])?; layer["id"] = json!(1); layer["scale"] = json!("1 1 1");
        write(&dir.join("scene.json"), &json!({ "camera": { "center": "0 0 -1", "eye": "0 0 0", "up": "0 1 0" },
            "general": { "ambientcolor": "0.3 0.3 0.3", "skylightcolor": "0.3 0.3 0.3", "clearcolor": "0 0 0", "bloom": false, "bloomstrength": 2.0, "bloomthreshold": 0.65, "cameraparallax": false, "cameraparallaxamount": 0.5, "cameraparallaxdelay": 0.1, "cameraparallaxmouseinfluence": 0.5, "camerashake": false, "camerashakeamplitude": 0.5, "camerashakeroughness": 1.0, "camerashakespeed": 3.0, "orthogonalprojection": { "width": w as u32, "height": h as u32 } },
            "objects": [layer], "version": 1 }))?;
        write(&dir.join("project.json"), &json!({ "title": picture.file_stem().unwrap_or_default().to_string_lossy(), "type": "scene", "file": "scene.json", "tags": [], "general": { "properties": {} } })) })();
    if made.is_err() { let _ = std::fs::remove_dir_all(dir); }
    made
}

/// Copies a scene to a new folder with its package unpacked, so that it can be changed.
pub fn copy(from: &Path, dir: &Path) -> Result<()> {
    let made = (|| {
        crate::library::copy_dir(from, dir)?;
        for n in ["scene.pkg", "gifscene.pkg"] {
            let p = dir.join(n); if !p.exists() { continue }
            for (name, data) in Package::parse(std::fs::read(&p)?)?.all() { let to = safe_join(dir, name)?; if let Some(d) = to.parent() { std::fs::create_dir_all(d)? } std::fs::write(to, data)? }
            std::fs::remove_file(p)?;
        }
        if !dir.join("scene.json").exists() { bail!("This scene's layers can't be edited") }
        let mut project = project(dir)?;
        project["title"] = json!(format!("{} (copy)", project["title"].as_str().unwrap_or("Untitled"))); project["file"] = json!("scene.json");
        // The copy is no longer the Workshop's item.
        if let Some(p) = project.as_object_mut() { p.remove("workshopid"); p.remove("workshopurl"); }
        write(&dir.join("project.json"), &project)
    })();
    if made.is_err() { let _ = std::fs::remove_dir_all(dir); }
    made
}

fn project(dir: &Path) -> Result<Value> { Ok(serde_json::from_str(std::fs::read_to_string(dir.join("project.json"))?.trim_start_matches('\u{feff}'))?) }
pub fn read(dir: &Path) -> Result<Value> { Assets::open(dir, None)?.json("scene.json") }

pub fn save(dir: &Path, title: &str, scene: &Value) -> Result<()> {
    if !scene["objects"].is_array() || !scene["general"].is_object() { bail!("That is not a scene") }
    let title = title.trim(); if title.is_empty() || title.chars().count() > 120 { bail!("Give the wallpaper a title of up to 120 characters") }
    let mut p = project(dir)?; p["title"] = json!(title); p["preview"] = json!("preview.png");
    write(&dir.join("scene.json"), scene)?; write(&dir.join("project.json"), &p)
}

/// Something about an effect that can be changed. `pass` says which of its steps it belongs to.
#[derive(Serialize)]
pub struct Setting { pub pass: usize, pub key: String, pub label: String, pub kind: &'static str, pub value: Value, pub min: f64, pub max: f64 }
#[derive(Serialize)]
pub struct EffectInfo { pub file: String, pub name: String, pub group: String, pub settings: Vec<Setting> }

/// Turns "ui_editor_effect_water_waves_title" into "Water waves".
fn words(s: &str) -> String {
    let s = ["ui_editor_effect_", "ui_editor_properties_", "ui_editor_"].iter().find_map(|p| s.strip_prefix(p)).unwrap_or(s);
    let s = s.strip_suffix("_title").unwrap_or(s).replace('_', " ");
    let mut c = s.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// Every effect that came with the user's own copy of the engine.
pub fn effects(engine: &Path) -> Vec<EffectInfo> {
    let Ok(assets) = Assets::open(engine, Some(engine)) else { return vec![] };
    let mut out: Vec<EffectInfo> = std::fs::read_dir(engine.join("effects")).into_iter().flatten().flatten().filter_map(|d| {
        let folder = d.file_name().to_string_lossy().to_string();
        if folder.starts_with('_') { return None }
        let file = format!("effects/{folder}/effect.json");
        let e = assets.json(&file).ok()?;
        let mut settings: Vec<Setting> = vec![];
        for (pass, p) in e["passes"].as_array()?.iter().enumerate() {
            let Some(m) = p["material"].as_str().and_then(|m| assets.json(m).ok()) else { continue };
            let m = &m["passes"][0];
            let given: Map<String, Value> = m["constantshadervalues"].as_object().into_iter().flatten().map(|(k, v)| (k.to_lowercase(), v.clone())).collect();
            let Some(name) = m["shader"].as_str() else { continue };
            for end in ["frag", "vert"] {
                let Ok(src) = assets.read(&format!("shaders/{name}.{end}")) else { continue };
                for s in shader::choices(&String::from_utf8_lossy(&src)) {
                    let Some(key) = s["material"].as_str().map(str::to_lowercase) else { continue };
                    let Some(value) = given.get(&key).cloned().or_else(|| Some(s["default"].clone()).filter(|d| !d.is_null())) else { continue };
                    if settings.iter().any(|x| x.key == key && x.pass == pass) || s["hidden"] == true { continue }
                    let (kind, min, max) = if s["type"] == "color" { ("color", 0., 1.) } else if s["direction"] == true { ("angle", 0., std::f64::consts::TAU) }
                        else if key == "scale" && value.as_str().is_some_and(|v| v.split_whitespace().count() == 2) { ("pair", s["range"][0].as_f64().unwrap_or(0.), s["range"][1].as_f64().unwrap_or(2.)) }
                        else if value.is_number() { ("number", s["range"][0].as_f64().unwrap_or(0.), s["range"][1].as_f64().unwrap_or_else(|| value.as_f64().unwrap_or(1.).abs().max(1.) * 2.)) } else { continue };
                    settings.push(Setting { pass, label: words(s["label"].as_str().unwrap_or(&key)), key, kind, value, min, max });
                }
            }
        }
        Some(EffectInfo { name: words(e["name"].as_str().unwrap_or(&folder)), group: words(e["group"].as_str().unwrap_or("Other")), file, settings })
    }).collect();
    out.sort_by(|a, b| a.name.cmp(&b.name)); out
}

/// What a scene looks like a moment after it opens, as a PNG `width` pixels wide.
#[allow(deprecated)]
pub fn still(dir: &Path, scene: Option<&Value>, engine: &Path, props: &Map<String, Value>, width: u32) -> Result<(Vec<u8>, Vec<String>)> {
    use objc2::AnyThread;
    use objc2_app_kit::{NSOpenGLContext, NSOpenGLPixelFormat};
    objc2::rc::autoreleasepool(|_| {
        let attrs: [u32; 8] = [99, 0x4100, 8, 24, 11, 8, 73, 0];
        let format = unsafe { NSOpenGLPixelFormat::initWithAttributes(NSOpenGLPixelFormat::alloc(), std::ptr::NonNull::from(&attrs[0])) }.context("This Mac has no OpenGL 4.1 support")?;
        let context = NSOpenGLContext::initWithFormat_shareContext(NSOpenGLContext::alloc(), &format, None).context("Could not start OpenGL")?;
        context.makeCurrentContext();
        let made = (|| {
            let mut s = super::render::Scene::load_with(crate::player::gl()?, dir, scene, Some(engine), props, Default::default())?;
            let (w, h, px) = s.still(width as i32)?;
            let mut png = std::io::Cursor::new(vec![]);
            image::RgbaImage::from_raw(w, h, px).context("Empty picture")?.write_to(&mut png, image::ImageFormat::Png)?;
            Ok((png.into_inner(), s.skipped.clone()))
        })();
        NSOpenGLContext::clearCurrentContext(); made
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn folder(name: &str) -> std::path::PathBuf { let d = std::env::temp_dir().join(format!("driftpane-edit-{}-{name}", std::process::id())); let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap(); d }
    fn picture(dir: &Path, w: u32, h: u32) -> std::path::PathBuf { let p = dir.join("My cat!.png"); image::RgbaImage::from_fn(w, h, |x, _| if x < w / 2 { image::Rgba([255, 0, 0, 255]) } else { image::Rgba([0, 0, 255, 255]) }).save(&p).unwrap(); p }
    #[test] fn a_picture_becomes_a_scene() {
        let d = folder("new"); let p = picture(&d, 64, 32); let s = d.join("scene");
        create(&s, &p).unwrap();
        let t = crate::scene::tex::decode(&std::fs::read(s.join("materials/picture_my_cat_.tex")).unwrap()).unwrap();
        assert_eq!((t.width, t.height, t.clamp), (64, 32, true));
        let layer = add_picture(&s, &p, [16., 16.]).unwrap();
        assert_eq!((layer["image"].as_str(), layer["scale"].as_str()), (Some("models/picture_my_cat__2.json"), Some("0.25 0.25 1")));
        let mut scene = read(&s).unwrap(); scene["objects"].as_array_mut().unwrap().push(layer);
        save(&s, " Two cats ", &scene).unwrap();
        assert_eq!((crate::library::load(&s).unwrap().title.as_str(), read(&s).unwrap()["objects"].as_array().unwrap().len()), ("Two cats", 2));
        assert!(save(&s, "", &scene).is_err() && save(&s, "x", &json!({})).is_err());
        let c = d.join("copy"); copy(&s, &c).unwrap(); assert_eq!(crate::library::load(&c).unwrap().title, "Two cats (copy)");
        // Something that is no picture leaves nothing behind.
        std::fs::write(d.join("bad.png"), "no").unwrap(); assert!(create(&d.join("bad"), &d.join("bad.png")).is_err() && !d.join("bad").exists());
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test] fn labels_read_well() { assert_eq!((words("ui_editor_effect_water_waves_title"), words("ui_editor_properties_speed"), words("p0")), ("Water waves".into(), "Speed".into(), "P0".into())) }
    #[test] #[ignore = "draws with the engine's files"] fn made_scenes_draw() {
        let engine = std::env::var("DP_ENGINE").unwrap(); let d = folder("made"); let s = d.join("s"); create(&s, &picture(&d, 1280, 720)).unwrap();
        let mut v = read(&s).unwrap(); v["general"]["camerashake"] = json!(true); v["general"]["cameraparallax"] = json!(true);
        v["objects"].as_array_mut().unwrap().push(json!({ "id": 2, "name": "Text", "text": { "value": "Hello" }, "font": "systemfont_arial", "pointsize": 18, "horizontalalign": "center", "verticalalign": "center", "origin": "320 540 0", "scale": "1 1 1", "angles": "0 0 0.7854", "color": "1 1 0", "alpha": 1, "visible": true, "parallaxDepth": "1 1" }));
        let (png, bad) = still(&s, Some(&v), engine.as_ref(), &Map::new(), 960).unwrap(); assert!(bad.is_empty(), "{bad:?}");
        // The text sits above the middle, so its yellow must be in the top half.
        let i = image::load_from_memory(&png).unwrap().to_rgba8(); let yellow = |rows: std::ops::Range<u32>| rows.flat_map(|y| (0..960).map(move |x| (x, y))).filter(|(x, y)| { let p = i.get_pixel(*x, *y); p[0] > 200 && p[1] > 200 }).count();
        assert!(yellow(0..270) > 100 && yellow(270..540) == 0);
        std::fs::write(format!("{}/made.png", std::env::var("DP_OUT").unwrap()), png).unwrap(); std::fs::remove_dir_all(d).unwrap();
    }
    /// Copies downloaded scenes and checks that the copies still draw the same; the originals aren't touched.
    #[test] #[ignore = "needs downloaded wallpapers"] fn copies_draw() {
        let engine = std::env::var("DP_ENGINE").unwrap(); let out = std::env::var("DP_OUT").unwrap();
        for dir in std::env::var("DP_ITEM").unwrap().split(',') {
            let w = crate::library::load(dir.as_ref()).unwrap(); if w.kind != crate::library::Kind::Scene { continue }
            let to = folder(&format!("copy-{}", w.id)); copy(&w.dir, &to).unwrap();
            let scene = read(&to).unwrap();
            for (n, d, s) in [("a", &w.dir, None), ("b", &to, Some(&scene))] { let (png, bad) = still(d, s, engine.as_ref(), &w.properties, 960).unwrap(); std::fs::create_dir_all(format!("{out}/{n}")).unwrap(); std::fs::write(format!("{out}/{n}/{}.png", w.id), png).unwrap(); println!("{} {n}: {} layers, {} not drawn", w.id, scene["objects"].as_array().unwrap().len(), bad.len()) }
            std::fs::remove_dir_all(to).unwrap();
        }
    }
    #[test] #[ignore = "needs the engine's files"] fn effects_draw() {
        let engine = std::env::var("DP_ENGINE").unwrap(); let engine = Path::new(&engine);
        let list = effects(engine); let d = folder("fx"); let s = d.join("s"); create(&s, &picture(&d, 640, 360)).unwrap();
        for e in &list {
            let mut v = read(&s).unwrap(); v["objects"][0]["effects"] = json!([{ "file": e.file, "visible": true, "passes": [] }]);
            let t = std::time::Instant::now();
            match still(&s, Some(&v), engine, &Map::new(), 640) { Ok((png, bad)) => { println!("{:24} {:2} settings {:4} ms {}", e.name, e.settings.len(), t.elapsed().as_millis(), bad.join("; ").chars().take(160).collect::<String>()); if let Ok(o) = std::env::var("DP_OUT") { std::fs::write(format!("{o}/{}.png", e.file.split('/').nth(1).unwrap()), png).unwrap() } } Err(x) => println!("{}: {x:#}", e.name) }
        }
        std::fs::remove_dir_all(d).unwrap();
    }
}
