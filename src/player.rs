//! Desktop windows that sit below the icons. Everything here runs on the main thread.
use crate::{desk::Cover, look::{Colors, Look, PLAIN}, library::{Kind, Wallpaper}, scene::render::{Quality, Scene}};
use anyhow::{anyhow, bail, Result};
use objc2::{rc::Retained, AnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_av_foundation::*;
use objc2_avf_audio::AVAudioPlayer;
use objc2_foundation::*;
use objc2_quartz_core::CALayer;
use objc2_web_kit::*;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;

/// kCGDesktopWindowLevel: above the system wallpaper, below the desktop icons.
const DESKTOP_LEVEL: isize = -2147483623;
const BELOW: NSWindowCollectionBehavior = NSWindowCollectionBehavior::CanJoinAllSpaces.union(NSWindowCollectionBehavior::Stationary).union(NSWindowCollectionBehavior::IgnoresCycle);

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Playback { pub volume: f32, pub muted: bool, pub rate: f32, pub fit: String, /** Only in settings saved by older versions. */ #[serde(skip_serializing)] pub pause_hidden: Option<bool>, /** Lets wallpapers hear what the Mac is playing; macOS asks first. */ pub react: bool, /** Tells wallpapers what Apple Music or Spotify is playing. */ pub song: bool, /** What to do while certain apps are open. */ pub rules: Vec<crate::desk::Rule>, /** Minutes without input before wallpapers cover the screen; 0 for never. */ pub saver: u32, /** Frames a second for scenes. */ pub fps: u32, /** Whether scenes may glow. */ pub glow: bool, /** Whether scenes made for HDR may go brighter than white. */ pub hdr: bool, /** What to do while another app is in front: "run", "mute", "pause" or "stop". */ pub focused: String,
    /** The same while a window fills a display, where "pause" is for that display and "all" for every one. */ pub maximized: String, pub fullscreen: String,
    /** While another app plays sound, on battery power, and while the display sleeps. */ pub sounding: String, #[serde(deserialize_with = "choice")] pub battery: String, pub asleep: String,
    /** Samples per dot for smooth edges. */ pub samples: i32, /** Large textures at half their size. */ pub half: bool, /** "off", "low", "medium", "high" or "ultra". */ pub shadows: String, /** Shadows blur with distance. */ pub soft: bool, /** Directions to look in for corners that light hardly reaches; 0 for none. */ pub around: i32, pub mirrors: bool,
    /** How strongly wallpapers react to sound, where 50 is as it is, and the level from 0 to 100 below which they don't. */ pub gain: f32, pub floor: f32, /** Players whose songs aren't shown: "music" or "spotify". */ pub blocked: Vec<String>,
    /** Fades from one wallpaper to the next. */ pub fade: bool, /** Stays out of the way after crashing while opening a wallpaper. */ pub guard: bool, /** Lets Safari's developer tools look into web wallpapers. */ pub inspect: bool, /** What single wallpapers do differently. */ pub looks: HashMap<String, Look> }
impl Default for Playback { fn default() -> Self { Self { volume: 0.5, muted: true, rate: 1.0, fit: "cover".into(), pause_hidden: None, react: false, song: false, rules: vec![], saver: 0, fps: 30, glow: true, hdr: false, focused: "run".into(), maximized: "pause".into(), fullscreen: "pause".into(), sounding: "run".into(), battery: "run".into(), asleep: "stop".into(), samples: 2, half: false, shadows: "medium".into(), soft: false, around: 0, mirrors: true, gain: 50., floor: 0., blocked: vec![], fade: false, guard: true, inspect: false, looks: HashMap::new() } } }

/// Older versions saved a yes or no where there is a choice now.
fn choice<'a, D: serde::Deserializer<'a>>(d: D) -> Result<String, D::Error> { Ok(match <Value as serde::Deserialize>::deserialize(d)? { Value::String(s) => s, Value::Bool(true) => "pause".into(), _ => "run".into() }) }
impl Playback {
    /// Carries over choices from older versions.
    pub fn settle(&mut self) { if self.pause_hidden.take() == Some(false) { (self.maximized, self.fullscreen) = ("run".into(), "run".into()) } }
    /// What to do about a window that covers a display.
    fn asks(&self, c: &Cover) -> &str { match c { Cover::Full => &self.fullscreen, Cover::Most => &self.maximized, Cover::None => "run" } }
    /// Whether a display's wallpaper keeps going behind the windows in front of it. Several smaller windows that hide it together count as a maximized one.
    fn plays(&self, cover: Option<&Cover>, visible: bool) -> bool {
        let act = match cover { Some(c) if !matches!(c, Cover::None) => self.asks(c), _ if visible => "run", _ => &self.maximized };
        ["run", "mute"].contains(&act)
    }
    pub fn quality(&self) -> Quality {
        Quality { hdr: self.hdr, samples: if [2, 4, 8].contains(&self.samples) { self.samples } else { 0 }, half: self.half, mirrors: self.mirrors, soft: self.soft, around: self.around.clamp(0, 48), shade: match self.shadows.as_str() { "off" => 0, "low" => 512, "high" => 2048, "ultra" => 4096, _ => 1024 } }
    }
    /// The sound levels wallpapers get to see.
    fn heard(&self, l: crate::audio::Levels) -> crate::audio::Levels { l.map(|side| side.map(|v| if v * 100. < self.floor { 0. } else { (v * self.gain.clamp(0., 100.) / 50.).min(1.) })) }
}

#[derive(Clone, Serialize)]
pub struct Display { pub id: String, pub name: String, /** Where it stands: from the left, and down from the top. */ pub x: f64, pub y: f64, pub width: f64, pub height: f64, pub main: bool }

enum Content {
    Video { player: Retained<AVQueuePlayer>, layer: Retained<AVPlayerLayer>, _loop: Retained<AVPlayerLooper> },
    Web { view: Retained<WKWebView>, video: bool },
    Scene { context: Retained<NSOpenGLContext>, view: Retained<NSView>, scene: Box<Scene>, sounds: Vec<(Retained<AVAudioPlayer>, f32)> },
}
struct Surface { /** The wallpaper's id. */ id: String, window: Retained<NSWindow>, content: Content, running: bool, frame: NSRect, listens: bool, /** The last song details this page was given. */ told: Option<(u64, u64, bool)> }

#[derive(Default)]
pub struct Stage { surfaces: HashMap<String, Surface>, /** Wallpapers on their way out, and when they started to fade. */ leaving: Vec<(Surface, Option<std::time::Instant>)>, pub paused: bool, /** Paused, or silenced, because of a rule about another app. */ held: bool, hushed: bool, /** Paused for a reason that doesn't stop the screen saver. */ rest: bool, /** Taken out of memory because of such a rule. */ gone: bool, /** Since when wallpapers have covered the screen. */ over: Option<std::time::Instant>, down: bool, on_desktop: bool, at: (f64, f64) }

pub fn screens(mtm: MainThreadMarker) -> Vec<(String, Retained<NSScreen>)> {
    NSScreen::screens(mtm).iter().map(|s| {
        let n = s.deviceDescription().objectForKey(ns_string!("NSScreenNumber")).and_then(|o| o.downcast::<NSNumber>().ok()).map_or(0, |n| n.unsignedIntValue());
        (n.to_string(), s)
    }).collect()
}
pub fn displays(mtm: MainThreadMarker) -> Vec<Display> {
    screens(mtm).into_iter().enumerate().map(|(i, (id, s))| Display { id, name: s.localizedName().to_string(), x: s.frame().origin.x, y: -s.frame().origin.y - s.frame().size.height, width: s.frame().size.width, height: s.frame().size.height, main: i == 0 }).collect()
}

fn url(p: &std::path::Path) -> Retained<NSURL> { NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy())) }

/// Current values in the shape web wallpapers expect: { name: { value } }.
fn values(w: &Wallpaper, custom: &Map<String, Value>) -> Value {
    Value::Object(w.properties.iter().map(|(k, d)| {
        let mut d = d.clone();
        if let (Some(o), Some(v)) = (d.as_object_mut(), custom.get(k)) { o.insert("value".into(), v.clone()); }
        (k.clone(), d)
    }).collect())
}
fn apply_js(v: &Value) -> String { format!("window.__dp&&window.__dp.props({v});") }
const BRIDGE: &str = r#"(()=>{const audio=[];let last=null,now=new Array(128).fill(0);
window.wallpaperRegisterAudioListener=f=>audio.push(f);
const ears={status:[],properties:[],thumbnail:[],timeline:[],playback:[]};let song={enabled:false,state:0,title:'',artist:'',position:0,duration:0};
window.wallpaperMediaIntegration={PLAYBACK_STOPPED:0,PLAYBACK_PLAYING:1,PLAYBACK_PAUSED:2,playback:{STOPPED:0,PLAYING:1,PAUSED:2}};
const part={status:s=>({enabled:s.enabled}),properties:s=>({title:s.title,artist:s.artist,albumTitle:s.albumTitle||'',albumArtist:s.albumArtist||'',subTitle:'',genres:s.genres||'',contentType:'music'}),thumbnail:s=>({thumbnail:'',hasThumbnail:false,primaryColor:'#ffffff',secondaryColor:'#808080',tertiaryColor:'#404040',textColor:'#000000',highContrastColor:'#000000'}),playback:s=>({state:s.state}),timeline:s=>({position:s.position,duration:s.duration})};
const tell=(k,f)=>{try{f(part[k](song))}catch(e){console.error(e)}};
for(const [n,k] of [['Status','status'],['Properties','properties'],['Thumbnail','thumbnail'],['Timeline','timeline'],['Playback','playback']])window['wallpaperRegisterMedia'+n+'Listener']=f=>{ears[k].push(f);setTimeout(()=>tell(k,f),0)};
const send=()=>{const l=window.wallpaperPropertyListener;if(!l)return;if(l.applyGeneralProperties)l.applyGeneralProperties({fps:60});if(last&&l.applyUserProperties)l.applyUserProperties(last)};
window.__dp={audio(a){now=a},look(f,m){const s=document.documentElement.style;s.filter=f;s.transform=m?'scaleX(-1)':'none'},song(s){const was=song;song=s;const say=k=>ears[k].forEach(f=>tell(k,f));if(was.enabled!==s.enabled)say('status');if(was.title!==s.title||was.artist!==s.artist||was.albumTitle!==s.albumTitle){say('properties');say('thumbnail')}if(was.state!==s.state)say('playback');say('timeline')},props(p){last=p;send()},pause(p){const l=window.wallpaperPropertyListener;if(l&&l.setPaused)l.setPaused(p);document.querySelectorAll('video,audio').forEach(m=>p?m.pause():m.play().catch(()=>{}))},
mouse(x,y,k){const t=document.elementFromPoint(x,y)||document,o={bubbles:true,cancelable:true,view:window,clientX:x,clientY:y,screenX:x,screenY:y,button:0,buttons:k==1?1:0};const go=(p,n)=>{t.dispatchEvent(new PointerEvent('pointer'+p,{...o,pointerId:1,isPrimary:true,pointerType:'mouse'}));t.dispatchEvent(new MouseEvent('mouse'+p,o))};if(k==0)go('move');if(k==1)go('down');if(k==2){go('up');t.dispatchEvent(new MouseEvent('click',o))}},
media(v,m,r,f){document.querySelectorAll('video,audio').forEach(e=>{e.volume=v;e.muted=m;e.playbackRate=r;if(f&&e.dataset.dp)e.style.objectFit=f})}};
addEventListener('load',()=>{send();setInterval(()=>audio.forEach(f=>f(now)),33)})})();"#;

impl Stage {
    pub fn show(&mut self, mtm: MainThreadMarker, display: &str, w: &Wallpaper, custom: &Map<String, Value>, p: &Playback, engine: Option<&std::path::Path>) -> Result<()> {
        // The saved choice is shown once the rule lets go.
        if self.gone { return Ok(()) }
        let screen = screens(mtm).into_iter().find(|(id, _)| id == display).map(|(_, s)| s).ok_or_else(|| anyhow!("That display is no longer connected"))?;
        let frame = screen.frame();
        let bounds = NSRect::new(NSPoint::new(0.0, 0.0), frame.size);
        let window = unsafe { NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), frame, NSWindowStyleMask::Borderless, NSBackingStoreType::Buffered, false) };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setLevel(DESKTOP_LEVEL);
        window.setCollectionBehavior(BELOW);
        window.setIgnoresMouseEvents(true);
        window.setHasShadow(false);
        window.setBackgroundColor(Some(&NSColor::blackColor()));
        window.setFrame_display(frame, true);
        let native = w.entry.extension().is_some_and(|e| ["mp4", "mov", "m4v"].iter().any(|x| e.eq_ignore_ascii_case(x)));
        let content = match w.kind {
            Kind::Video if native => unsafe {
                let item = AVPlayerItem::playerItemWithURL(&url(&w.entry), mtm);
                let player = AVQueuePlayer::new(mtm);
                // A wallpaper is no reason to keep the screen on.
                player.setPreventsDisplaySleepDuringVideoPlayback(false);
                let looper = AVPlayerLooper::playerLooperWithPlayer_templateItem(&player, &item);
                let layer = AVPlayerLayer::playerLayerWithPlayer(Some(&player));
                let view = NSView::initWithFrame(NSView::alloc(mtm), bounds);
                // The video sits inside a plain layer, so that it can be mirrored.
                let host = CALayer::layer();
                view.setLayer(Some(&host)); view.setWantsLayer(true); view.setLayerUsesCoreImageFilters(true);
                layer.setFrame(bounds); host.addSublayer(&layer);
                window.setContentView(Some(&view));
                Content::Video { player, layer, _loop: looper }
            },
            Kind::Video | Kind::Web => {
                let video = w.kind == Kind::Video;
                let view = web_view(mtm, bounds, &apply_js(&values(w, custom)));
                window.setContentView(Some(&view));
                let page = if video {
                    // WebKit plays the formats AVPlayer can't, such as WebM.
                    let page = w.dir.join(".driftpane-video.html");
                    let src: String = w.entry.strip_prefix(&w.dir)?.to_string_lossy().bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_./".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
                    std::fs::write(&page, format!("<!doctype html><style>html,body{{margin:0;height:100%;background:#000;overflow:hidden}}video{{width:100%;height:100%;object-fit:cover}}</style><video data-dp=1 src=\"{src}\" autoplay loop muted playsinline></video>"))?;
                    page
                } else { w.entry.clone() };
                unsafe { view.loadFileURL_allowingReadAccessToURL(&url(&page), &url(&w.dir)) };
                Content::Web { view, video }
            }
            Kind::Scene => scene_view(mtm, &window, bounds, w, &values(w, custom), engine, p.quality())?,
            _ => bail!("This wallpaper type can't run on macOS"),
        };
        window.orderFront(None);
        // A new wallpaper can fade in under the old one. The same one with other settings changes at once.
        match self.surfaces.remove(display) {
            Some(old) if p.fade && old.id != w.id && self.over.is_none() => { hush(&old.content); old.window.orderFront(None); self.leaving.push((old, None)) }
            Some(old) => { self.surfaces.insert(display.into(), old); self.remove(display) }
            None => {}
        }
        self.surfaces.insert(display.into(), Surface { id: w.id.clone(), window, content, running: true, frame, listens: w.audio, told: None });
        self.playback(p);
        Ok(())
    }

    pub fn remove(&mut self, display: &str) {
        if let Some(s) = self.surfaces.remove(display) {
            hush(&s.content); s.window.orderOut(None); s.window.close();
        }
    }
    /// Moves every fade along.
    fn dim(&mut self) {
        self.leaving.retain_mut(|(s, since)| {
            let left = 1. - since.get_or_insert_with(std::time::Instant::now).elapsed().as_secs_f64() / 0.6;
            if left > 0. { s.window.setAlphaValue(left) } else { s.window.orderOut(None); s.window.close() }
            left > 0.
        });
    }

    pub fn playback(&mut self, p: &Playback) {
        let p = &Playback { muted: p.muted || self.hushed, ..p.clone() };
        let plain = Look::default();
        for s in self.surfaces.values_mut() {
            let look = p.looks.get(&s.id).unwrap_or(&plain);
            let (rate, fit) = (look.rate.unwrap_or(p.rate), look.fit.as_deref().unwrap_or(&p.fit));
            match &s.content {
                Content::Video { player, layer, .. } => unsafe {
                    layer.setValue_forKeyPath(Some(&NSNumber::new_f64(if look.flip { -1. } else { 1. })), ns_string!("transform.scale.x"));
                    tint(layer, look.colors());
                    player.setVolume(p.volume); player.setMuted(p.muted);
                    if let Some(g) = match fit { "contain" => AVLayerVideoGravityResizeAspect, "stretch" => AVLayerVideoGravityResize, _ => AVLayerVideoGravityResizeAspectFill } { layer.setVideoGravity(g) }
                    if s.running { player.setRate(rate) }
                },
                Content::Web { view, video } => {
                    let fit = if !*video { "" } else if fit == "stretch" { "fill" } else { fit };
                    unsafe { view.setInspectable(p.inspect) }
                    eval(view, &format!("window.__dp&&window.__dp.media({},{},{},{});window.__dp&&window.__dp.look({},{})", p.volume, p.muted, rate, Value::from(fit), Value::from(look.css()), look.flip));
                }
                Content::Scene { sounds, .. } => for (a, v) in sounds { unsafe { a.setVolume(if p.muted { 0.0 } else { v.clamp(0.0, 1.0) * p.volume }) } },
            }
        }
    }

    pub fn properties(&self, display: &str, w: &Wallpaper, custom: &Map<String, Value>) {
        if let Some(Surface { content: Content::Web { view, .. }, .. }) = self.surfaces.get(display) { eval(view, &apply_js(&values(w, custom))) }
    }

    /// Puts wallpapers over everything, or back under the desktop icons, whichever is due.
    fn cover(&mut self, minutes: u32) {
        let was = self.over;
        let able = !self.surfaces.is_empty() && !self.paused && !self.held;
        let idle = crate::saver::idle();
        // Asking what keeps the screen on is only worth it when everything else says yes.
        let on = able && crate::saver::wanted(was.map(|t| t.elapsed().as_secs_f64()), idle, minutes, false) && (was.is_some() || !crate::saver::busy());
        if on { self.raise() } else if was.is_some() {
            self.over = None;
            for s in self.surfaces.values() { s.window.setLevel(DESKTOP_LEVEL); s.window.setIgnoresMouseEvents(true); s.window.setCollectionBehavior(BELOW); s.window.orderFront(None) }
        }
    }
    fn raise(&mut self) {
        self.over.get_or_insert_with(std::time::Instant::now);
        // Also catches wallpapers that a playlist started meanwhile.
        for s in self.surfaces.values().filter(|s| s.window.level() != NSScreenSaverWindowLevel) {
            s.window.setCollectionBehavior(NSWindowCollectionBehavior::CanJoinAllSpaces | NSWindowCollectionBehavior::FullScreenAuxiliary | NSWindowCollectionBehavior::IgnoresCycle);
            s.window.setLevel(NSScreenSaverWindowLevel); s.window.setIgnoresMouseEvents(false); s.window.orderFrontRegardless();
        }
        NSCursor::setHiddenUntilMouseMoves(true);
    }
    /// Covers the screen right away; returns false when there is no wallpaper to show.
    pub fn try_saver(&mut self) -> bool { let able = !self.surfaces.is_empty() && !self.paused && !self.held; if able { self.over = None; self.raise() } able }

    /// Called on a timer: stops work for hidden desktops. Returns true when wallpapers need restoring: the display layout changed, or a rule let go.
    pub fn tick(&mut self, mtm: MainThreadMarker, p: &Playback) -> bool {
        let mut want = crate::desk::now(&p.rules);
        let shapes = screens(mtm);
        let covers = if p.maximized == "run" && p.fullscreen == "run" { HashMap::new() } else { crate::desk::covers(&shapes) };
        let asks = |c: &Cover| p.asks(c);
        let over = |act: &str| covers.values().any(|c| asks(c) == act);
        let asleep = crate::desk::screen_asleep();
        // Looking is only worth it when the answer matters.
        let now = [if p.focused != "run" && crate::desk::other_in_front() { &p.focused } else { "run" }, if p.sounding != "run" && crate::desk::other_sounds() { &p.sounding } else { "run" }, if p.battery != "run" && crate::desk::on_battery() { &p.battery } else { "run" }, if asleep { &p.asleep } else { "run" }];
        want.mute |= now.contains(&"mute") || over("mute");
        // Memory is only worth freeing when no display needs its wallpaper.
        want.stop |= now.contains(&"stop") || !covers.is_empty() && covers.values().all(|c| asks(c) == "stop");
        self.rest = asleep || now.contains(&"pause") || over("all");
        let (changed, hushed, back) = (want.mute != self.hushed, want.mute, self.gone && !want.stop);
        (self.held, self.hushed, self.gone) = (want.pause, want.mute, want.stop);
        if self.gone { for d in self.active() { self.remove(&d) } }
        if back { return true }
        self.cover(p.saver);
        // Wallpapers that started meanwhile need telling as well.
        if changed || hushed { self.playback(p) }
        for (id, s) in &mut self.surfaces {
            let visible = s.window.occlusionState().contains(NSWindowOcclusionState::Visible);
            let run = !self.paused && !self.held && (!self.rest || self.over.is_some()) && (self.over.is_some() || p.plays(covers.get(id), visible));
            if run == s.running { continue }
            s.running = run;
            match &s.content {
                Content::Video { player, .. } => unsafe { if run { player.setRate(p.looks.get(&s.id).and_then(|l| l.rate).unwrap_or(p.rate)) } else { player.pause() } },
                Content::Web { view, .. } => eval(view, &format!("window.__dp&&window.__dp.pause({})", !run)),
                Content::Scene { sounds, scene, .. } => { scene.run(run); for (a, _) in sounds { unsafe { if run { a.play(); } else { a.pause() } } } }
            }
        }
        let now: HashMap<_, _> = shapes.into_iter().map(|(id, s)| (id, s.frame())).collect();
        self.surfaces.iter().any(|(id, s)| now.get(id) != Some(&s.frame))
    }
    /// Draws one frame of every visible scene.
    #[allow(deprecated)]
    pub fn draw(&mut self, p: &Playback) {
        self.dim();
        let sound = p.heard(crate::audio::levels(p.react && self.surfaces.values().any(|s| s.running && s.listens)));
        if p.react { for s in self.surfaces.values().filter(|s| s.running && s.listens) { if let Content::Web { view, video: false } = &s.content {
            eval(view, &format!("window.__dp&&window.__dp.audio([{}])", sound.iter().flatten().map(|v| format!("{v:.3}")).collect::<Vec<_>>().join(",")));
        } } }
        let song = crate::media::current(MainThreadMarker::new().expect("main thread"), p.song, &p.blocked);
        for s in self.surfaces.values_mut().filter(|s| s.running) { if let Content::Web { view, video: false } = &s.content {
            // Once for every change, and once a second while a song plays.
            let now = Some((song.turn, song.at() as u64, p.song));
            if s.told != now { s.told = now; eval(view, &format!("window.__dp&&window.__dp.song({})", song.json(p.song))) }
        } }
        let mouse = NSEvent::mouseLocation();
        for s in self.surfaces.values_mut().filter(|s| s.running) {
            if let Content::Scene { context, view, scene, .. } = &mut s.content {
                let px = view.convertRectToBacking(view.bounds()).size;
                let at = |m: f64, o: f64, l: f64| (((m - o) / l * 2.0 - 1.0) as f32).clamp(-1.0, 1.0);
                let ptr = [at(mouse.x, s.frame.origin.x, s.frame.size.width), at(mouse.y, s.frame.origin.y, s.frame.size.height)];
                context.makeCurrentContext();
                let look = p.looks.get(&s.id);
                scene.glows = p.glow;
                (scene.flip, scene.colors) = look.map_or((false, PLAIN), |l| (l.flip, l.colors()));
                scene.sound = sound;
                scene.song = (song.clone(), p.song);
                scene.draw(px.width as i32, px.height as i32, ptr, look.and_then(|l| l.fit.as_deref()).unwrap_or(&p.fit), look.and_then(|l| l.rate).unwrap_or(p.rate));
                context.flushBuffer();
            }
        }
    }
    /// Scenes need frames and web pages need pointer events, so both keep the fast timer going.
    pub fn needs_frames(&self) -> bool { !self.leaving.is_empty() || self.surfaces.values().any(|s| s.running && matches!(s.content, Content::Scene { .. } | Content::Web { video: false, .. })) }

    /// Passes pointer movement, and clicks that land on the bare desktop, to wallpapers.
    pub fn pointer(&mut self) {
        // Between the slower checks, a touch should bring the desktop back at once.
        if self.over.is_some() { self.cover(0) }
        let (m, down) = (NSEvent::mouseLocation(), NSEvent::pressedMouseButtons() & 1 != 0);
        let pressed = down && !self.down;
        if pressed { self.on_desktop = desktop_at(m) }
        let released = !down && self.down;
        self.down = down;
        if !pressed && !released && self.at == (m.x, m.y) { return }
        self.at = (m.x, m.y);
        for s in self.surfaces.values_mut().filter(|s| s.running) {
            let (x, y) = (m.x - s.frame.origin.x, s.frame.origin.y + s.frame.size.height - m.y);
            if x < 0.0 || y < 0.0 || x > s.frame.size.width || y > s.frame.size.height { continue }
            if let Content::Scene { scene, .. } = &mut s.content { if self.on_desktop && (pressed || released) { scene.buttons.push(pressed) } }
            if let Content::Web { view, video: false } = &s.content {
                let kind = if pressed && self.on_desktop { 1 } else if released && self.on_desktop { 2 } else { 0 };
                eval(view, &format!("window.__dp&&window.__dp.mouse({x},{y},{kind})"));
            }
        }
    }
    pub fn is_scene(&self, display: &str) -> bool { matches!(self.surfaces.get(display), Some(Surface { content: Content::Scene { .. }, .. })) }
    pub fn active(&self) -> Vec<String> { self.surfaces.keys().cloned().collect() }
}

/// Stops whatever a wallpaper is playing.
fn hush(c: &Content) { match c { Content::Video { player, .. } => unsafe { player.pause() }, Content::Web { view, .. } => { eval(view, "window.__dp&&window.__dp.pause(true)"); unsafe { view.stopLoading() } } Content::Scene { sounds, .. } => for (a, _) in sounds { unsafe { a.stop() } } } }

/// Gives a video layer new colours, or its own back.
unsafe fn tint(layer: &AVPlayerLayer, c: Colors) {
    #[link(name = "CoreImage", kind = "framework")]
    extern "C" {}
    use objc2::{class, msg_send, runtime::AnyObject};
    if c == PLAIN { return layer.setFilters(None) }
    let f: Option<Retained<AnyObject>> = msg_send![class!(CIFilter), filterWithName: ns_string!("CIColorMatrix")];
    let Some(f) = f else { return };
    let vector = |v: [f32; 4]| -> Retained<AnyObject> { msg_send![class!(CIVector), vectorWithX: v[0] as f64, Y: v[1] as f64, Z: v[2] as f64, W: v[3] as f64] };
    let set = |k: &NSString, v: [f32; 4]| { let _: () = msg_send![&f, setValue: &*vector(v), forKey: k]; };
    for (k, r) in [ns_string!("inputRVector"), ns_string!("inputGVector"), ns_string!("inputBVector")].into_iter().zip(c) { set(k, [r[0], r[1], r[2], 0.]) }
    set(ns_string!("inputBiasVector"), [c[0][3], c[1][3], c[2][3], 0.]);
    layer.setFilters(Some(&NSArray::from_retained_slice(&[f])));
}

fn eval(view: &WKWebView, js: &str) { unsafe { view.evaluateJavaScript_completionHandler(&NSString::from_str(js), None) } }

fn web_view(mtm: MainThreadMarker, frame: NSRect, props: &str) -> Retained<WKWebView> {
    unsafe {
        let cfg = WKWebViewConfiguration::new(mtm);
        // Wallpapers get no cookies or storage shared with anything else.
        cfg.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
        cfg.setMediaTypesRequiringUserActionForPlayback(WKAudiovisualMediaTypes::empty());
        // Lets a page load textures and JSON from its own folder; read access is still limited to that folder.
        cfg.preferences().setValue_forKey(Some(&NSNumber::new_bool(true)), ns_string!("allowFileAccessFromFileURLs"));
        let add = |src: &str, at| cfg.userContentController().addUserScript(&WKUserScript::initWithSource_injectionTime_forMainFrameOnly(WKUserScript::alloc(mtm), &NSString::from_str(src), at, true));
        add(BRIDGE, WKUserScriptInjectionTime::AtDocumentStart);
        add(props, WKUserScriptInjectionTime::AtDocumentEnd);
        WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &cfg)
    }
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" { fn CGWindowListCopyWindowInfo(option: u32, window: u32) -> *mut NSArray<NSDictionary<NSString, objc2::runtime::AnyObject>>; }

/// Every window on screen: its layer, its process, and x, y, width and height with y down from the top.
/// Reads positions only, never names or contents.
pub fn windows() -> Vec<(f64, f64, [f64; 4])> {
    let Some(list) = (unsafe { Retained::from_raw(CGWindowListCopyWindowInfo(1, 0)) }) else { return vec![] };
    let n = |d: &NSDictionary<NSString, objc2::runtime::AnyObject>, k: &str| d.objectForKey(&NSString::from_str(k)).and_then(|o| o.downcast::<NSNumber>().ok()).map_or(0.0, |n| n.doubleValue());
    list.iter().filter(|w| n(w, "kCGWindowAlpha") > 0.0).filter_map(|w| {
        let b = w.objectForKey(ns_string!("kCGWindowBounds")).and_then(|o| o.downcast::<NSDictionary>().ok())?;
        let b: Retained<NSDictionary<NSString, objc2::runtime::AnyObject>> = unsafe { Retained::cast_unchecked(b) };
        Some((n(&w, "kCGWindowLayer"), n(&w, "kCGWindowOwnerPID"), ["X", "Y", "Width", "Height"].map(|k| n(&b, k))))
    }).collect()
}
/// True when nothing but the desktop is under this point.
fn desktop_at(m: NSPoint) -> bool {
    let mtm = MainThreadMarker::new().expect("main thread");
    let Some(top) = NSScreen::screens(mtm).firstObject().map(|s| s.frame().size.height) else { return false };
    !windows().iter().any(|(layer, _, [x, y, w, h])| { let (x, y) = (m.x - x, top - m.y - y); *layer >= 0.0 && x >= 0.0 && y >= 0.0 && x < *w && y < *h })
}

extern "C" { fn dlopen(name: *const std::ffi::c_char, flag: i32) -> *mut std::ffi::c_void; fn dlsym(lib: *mut std::ffi::c_void, name: *const std::ffi::c_char) -> *const std::ffi::c_void; }

#[allow(deprecated)]
fn scene_view(mtm: MainThreadMarker, window: &NSWindow, bounds: NSRect, w: &Wallpaper, props: &Value, engine: Option<&std::path::Path>, quality: Quality) -> Result<Content> {
    unsafe {
        // Core profile 4.1, double buffered, 24-bit colour with alpha, hardware only. HDR needs 64-bit floating-point colour.
        let none = Map::new();
        let attrs: [u32; 10] = [99, 0x4100, 5, 8, 24, 11, 8, 73, 0, 0];
        let deep: [u32; 10] = [99, 0x4100, 5, 8, 64, 11, 16, 58, 73, 0];
        let make = |a: &[u32; 10]| NSOpenGLPixelFormat::initWithAttributes(NSOpenGLPixelFormat::alloc(), std::ptr::NonNull::from(&a[0]));
        let wide = (quality.hdr && Scene::is_hdr(&w.dir, engine, props.as_object().unwrap_or(&none))).then(|| make(&deep)).flatten();
        let hdr = wide.is_some();
        let format = wide.or_else(|| make(&attrs)).ok_or_else(|| anyhow!("This Mac has no OpenGL 4.1 support"))?;
        let context = NSOpenGLContext::initWithFormat_shareContext(NSOpenGLContext::alloc(), &format, None).ok_or_else(|| anyhow!("Could not start OpenGL"))?;
        let view = NSView::initWithFrame(NSView::alloc(mtm), bounds);
        view.setWantsBestResolutionOpenGLSurface(true);
        view.setWantsExtendedDynamicRangeOpenGLSurface(hdr);
        window.setContentView(Some(&view));
        window.orderFront(None);
        context.setView(Some(&view), mtm);
        context.makeCurrentContext();
        let gl = gl()?;
        let scene = Scene::load_with(gl, &w.dir, None, engine, props.as_object().unwrap_or(&none), Quality { hdr, ..quality })?;
        let mut sounds = vec![];
        for s in &scene.sounds {
            match AVAudioPlayer::initWithData_error(AVAudioPlayer::alloc(), &NSData::with_bytes(&s.data)) {
                Ok(a) => { a.setNumberOfLoops(if s.repeat { -1 } else { 0 }); a.setVolume(0.0); a.play(); sounds.push((a, s.volume)) }
                Err(e) => eprintln!("scene {}: sound skipped: {}", w.id, e.localizedDescription()),
            }
        }
        for s in &scene.skipped { eprintln!("scene {}: skipped {s}", w.id) }
        Ok(Content::Scene { context, view, scene: Box::new(scene), sounds })
    }
}

/// Binds OpenGL's functions; a context must already be current.
pub fn gl() -> Result<glow::Context> {
    unsafe {
        let lib = dlopen(c"/System/Library/Frameworks/OpenGL.framework/OpenGL".as_ptr(), 1);
        if lib.is_null() { bail!("Could not load OpenGL") }
        Ok(glow::Context::from_loader_function_cstr(|n| dlsym(lib, n.as_ptr())))
    }
}

#[cfg(test)] mod tests {
    use super::*;
    #[test] fn covered_displays_follow_their_own_setting() {
        let p = |m: &str, f: &str| Playback { maximized: m.into(), fullscreen: f.into(), ..Default::default() };
        assert!(p("pause", "run").plays(Some(&Cover::Full), false) && !p("pause", "run").plays(Some(&Cover::Most), true));
        assert!(!p("run", "pause").plays(Some(&Cover::Full), false) && p("run", "pause").plays(Some(&Cover::Most), false));
        assert!(p("mute", "stop").plays(Some(&Cover::Most), true) && !p("mute", "stop").plays(Some(&Cover::Full), true));
        assert!(p("pause", "pause").plays(Some(&Cover::None), true) && !p("pause", "run").plays(None, false) && p("run", "run").plays(None, false));
    }
}
