//! Runs the scripts and keyframes a scene attaches to its values. Scripts come from strangers, so they
//! get no file or network access, limited memory, and are stopped when they take too long.
use super::assets::Assets;
use crate::audio::Levels;
use anyhow::{anyhow, Result};
use rquickjs::{loader::{BuiltinLoader, BuiltinResolver}, CatchResultExt, Context, Ctx, Function, Module, Object, Runtime};
use serde_json::{json, Map, Value};
use std::{cell::Cell, collections::HashSet, rc::Rc, time::{Duration, Instant}};

const HOST: &str = include_str!("host.js");
const MODULES: [&str; 4] = ["WEMath", "WEColor", "WEVector", "quickeffects"];

pub enum Change { Layer(i64, String, Value), Constant(i64, usize, usize, String, Vec<f32>), Effect(i64, usize, bool), Problem(String), /** A layer made by a script, from its description. */ Add(i64, Value), Remove(i64), /** Puts a layer just below the first of these. */ Order(i64, Vec<i64>) }
pub struct Scripts { context: Context, _runtime: Runtime, deadline: Rc<Cell<Instant>>, running: HashSet<(i64, String)>, count: usize, listens: bool, /** Some script makes layers of its own. */ pub builds: bool }

fn host<'js>(c: &Ctx<'js>, f: &str) -> rquickjs::Result<Function<'js>> { c.globals().get::<_, Object>("__dp")?.get(f) }

fn each(c: &Ctx, f: &str, count: usize, deadline: &Cell<Instant>, limit: u64) {
    for n in 0..count as i32 {
        deadline.set(Instant::now() + Duration::from_millis(limit));
        if host(c, f).and_then(|f| f.call::<_, ()>((n,))).catch(c).is_err() {
            deadline.set(Instant::now() + Duration::from_millis(limit));
            let _ = host(c, "stop").and_then(|f| f.call::<_, ()>((n,))).catch(c);
        }
    }
}

impl Scripts {
    /// Returns nothing when the scene has neither scripts nor keyframes.
    pub fn new(a: &Assets, objects: &[Value], props: &Map<String, Value>, size: [f32; 2], resolve: impl Fn(&Value) -> Value) -> Result<Option<(Self, Vec<String>)>> {
        let (mut scripts, mut sources, mut animations, mut layers) = (vec![], vec![], vec![], vec![]);
        let mut find = |at: Vec<i64>, key: &str, v: &Value| {
            if let Some(s) = v["script"].as_str() {
                let own: Map<String, Value> = v["scriptproperties"].as_object().into_iter().flatten().map(|(k, v)| (k.clone(), resolve(v))).collect();
                scripts.push(json!({ "at": at, "key": key, "value": resolve(v), "properties": own })); sources.push(s.to_string());
            }
            if v["animation"].is_object() { animations.push(json!({ "at": at, "key": key, "value": resolve(v), "spec": v["animation"] })) }
        };
        for o in objects {
            let id = o["id"].as_i64().unwrap_or(-1);
            let mut plain = Map::new();
            for (k, v) in o.as_object().into_iter().flatten() {
                if k == "effects" { continue }
                if k == "instanceoverride" { for (k, v) in v.as_object().into_iter().flatten().filter(|(k, _)| *k != "id") { let k = format!("instanceoverride.{k}"); find(vec![id], &k, v); plain.insert(k, resolve(v)); } continue }
                find(vec![id], k, v); plain.insert(k.clone(), resolve(v));
            }
            let effects: Vec<Value> = o["effects"].as_array().into_iter().flatten().enumerate().map(|(i, e)| {
                find(vec![id, i as i64], "visible", &e["visible"]);
                let passes: Vec<Value> = e["passes"].as_array().into_iter().flatten().enumerate().map(|(n, p)| Value::Object(p["constantshadervalues"].as_object().into_iter().flatten().map(|(k, v)| { find(vec![id, i as i64, n as i64], k, v); (k.clone(), resolve(v)) }).collect())).collect();
                json!({ "name": e["name"], "visible": resolve(&e["visible"]) != Value::Bool(false), "passes": passes })
            }).collect();
            plain.insert("effects".into(), effects.into()); layers.push(Value::Object(plain));
        }
        if scripts.is_empty() && animations.is_empty() { return Ok(None) }
        let base = String::from_utf8(a.read("scripts/jsclasses/baseclasses.js")?)?;
        let runtime = Runtime::new()?;
        runtime.set_memory_limit(64 << 20); runtime.set_max_stack_size(512 << 10);
        let deadline = Rc::new(Cell::new(Instant::now() + Duration::from_secs(2)));
        let d = deadline.clone();
        runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() > d.get())));
        let (mut names, mut loader) = (BuiltinResolver::default(), BuiltinLoader::default());
        for m in MODULES { if let Ok(s) = a.read(&format!("scripts/jsmodules/{}.js", m.to_lowercase())) { names = names.with_module(m); loader = loader.with_module(m, s); } }
        runtime.set_loader(names, loader);
        let context = Context::full(&runtime)?;
        let setup = json!({ "width": size[0], "height": size[1], "props": props, "layers": layers, "scripts": scripts, "animations": animations });
        let (mut problems, mut running) = (vec![], HashSet::new());
        context.with(|c| -> Result<()> {
            let bad = |e: rquickjs::CaughtError| anyhow!("Scripts could not start: {e}");
            c.eval::<(), _>(base).catch(&c).map_err(bad)?;
            c.eval::<(), _>(HOST).catch(&c).map_err(bad)?;
            c.eval::<(), _>(format!("__dp.setup({setup})")).catch(&c).map_err(bad)?;
            for (n, s) in sources.iter().enumerate() {
                deadline.set(Instant::now() + Duration::from_millis(500));
                let uses: String = ["init", "update", "applyUserProperties", "resizeScreen", "cursorEnter", "cursorLeave", "cursorMove", "cursorDown", "cursorUp", "cursorClick", "mediaStatusChanged", "mediaPropertiesChanged", "mediaThumbnailChanged", "mediaPlaybackChanged", "mediaTimelineChanged"].iter().map(|f| format!("{f}: typeof {f} === 'function' ? {f} : undefined, ")).collect();
                let code = format!("const thisLayer = __dp.layer({n}), thisObject = __dp.object({n}); {s}\n;__dp.register({n}, {{ {uses} settings: typeof scriptProperties === 'object' ? scriptProperties : undefined }});");
                let r = host(&c, "begin").and_then(|f| f.call::<_, ()>((n as i32,))).and_then(|_| Module::declare(c.clone(), format!("script{n}"), code)).and_then(|m| m.eval()).and_then(|(_, p)| p.finish::<()>()).catch(&c);
                match r {
                    Ok(()) => { let at = &scripts[n]["at"]; if at.as_array().map_or(0, Vec::len) == 1 { running.insert((at[0].as_i64().unwrap_or(-1), scripts[n]["key"].as_str().unwrap_or("").to_string())); } }
                    Err(e) => problems.push(format!("{} script: {}", scripts[n]["key"].as_str().unwrap_or(""), e.to_string().lines().next().unwrap_or(""))),
                }
            }
            each(&c, "start", sources.len(), &deadline, 200);
            Ok(())
        })?;
        Ok(Some((Self { context, _runtime: runtime, deadline, running, count: sources.len(), listens: sources.iter().any(|s| s.contains("registerAudioBuffers")), builds: sources.iter().any(|s| s.contains("createLayer")) }, problems)))
    }

    pub fn drives(&self, layer: i64, key: &str) -> bool { self.running.contains(&(layer, key.to_string())) }

    /// Passes on details of the current song; scripts hear about whatever changed at the next frame.
    pub fn tell(&self, song: &Value) {
        self.context.with(|c| { self.deadline.set(Instant::now() + Duration::from_millis(100)); let _ = host(&c, "song").and_then(|f| f.call::<_, ()>((song.to_string(),))).catch(&c); });
    }

    /// `hits` are the layers under the cursor; `buttons` are presses (true) and releases since the last frame.
    pub fn frame(&self, t: f32, dt: f32, day: f32, cursor: [f32; 2], hits: &[i64], buttons: &[bool], sound: &Levels) -> Vec<Change> {
        let text: String = self.context.with(|c| {
            self.deadline.set(Instant::now() + Duration::from_millis(100));
            if self.listens { let _ = host(&c, "hear").and_then(|f| f.call::<_, ()>((sound.concat(),))).catch(&c); }
            let _ = host(&c, "frame").and_then(|f| f.call::<_, ()>((t, dt, day, cursor[0], cursor[1], json!(hits).to_string(), json!(buttons).to_string()))).catch(&c);
            each(&c, "tick", self.count, &self.deadline, 100);
            self.deadline.set(Instant::now() + Duration::from_millis(100));
            host(&c, "collect").and_then(|f| f.call(())).catch(&c).unwrap_or_default()
        });
        let list: Vec<Value> = serde_json::from_str(&text).unwrap_or_default();
        list.into_iter().filter_map(|v| {
            let (id, n) = (v[1].as_i64().unwrap_or(-1), |i: usize| v[i].as_u64().unwrap_or(0) as usize);
            Some(match v[0].as_str()? {
                "l" => Change::Layer(id, v[2].as_str()?.into(), v[3].clone()),
                "c" => Change::Constant(id, n(2), n(3), v[4].as_str()?.into(), v[5].as_array()?.iter().map(|x| x.as_f64().unwrap_or(0.) as f32).collect()),
                "n" => Change::Add(id, v[2].clone()), "d" => Change::Remove(id),
                "o" => Change::Order(id, v[2].as_array()?.iter().filter_map(Value::as_i64).collect()),
                "e" => Change::Effect(id, n(2), v[3] == true),
                _ => Change::Problem(v[1].as_str()?.into()),
            })
        }).collect()
    }
}
