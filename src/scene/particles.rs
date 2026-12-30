//! How particles are born, move and die, including the ones that set off others. Knows nothing about drawing.

use std::collections::{HashMap, VecDeque};
use std::f32::consts::{PI, TAU};
use serde_json::Value;
use super::render::{num, vec3};

type V3 = [f32; 3];
/// The most particles one system may have alive, and the most copies of a system events may start.
const MOST: usize = 4000;
const BURSTS: usize = 200;

pub struct Particle { pub pick: f32, pub p: V3, pub v: V3, pub age: f32, pub life: f32, pub size: f32, pub color: V3, pub alpha: f32, pub angle: f32, pub spin: f32, /** What remapping changed for this moment: colour, opacity, size and pace. */ now: (Option<V3>, f32, f32, f32), id: u32, pub burst: u32, /** How far along it sits between two control points, and where that was. */ tie: Option<(f32, V3)>, /** How far along its path it was born. */ way: f32, /** Where it has been, newest first, for trails. */ pub past: VecDeque<V3> }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum When { Always, Born, Alive, Dead }
/// One running copy of a system: the main one, or one started by another particle.
struct Burst { id: u32, at: V3, age: f32, debt: Vec<f32>, sent: usize, /** The particle it belongs to. */ owner: Option<u32>, color: V3, lasting: bool, alive: usize, /** For each emitter that works in bursts: whether it is on, for how much longer, and how many it sent. */ turns: Vec<(bool, f32, usize)> }
pub struct Child<L> { /** The first control point that follows this system's particles. */ pub lead: Option<usize>, /** Starts over whenever this system's emitter does. */ pub again: bool, pub when: When, pub chance: f32, pub offset: V3, pub system: System<L> }
pub struct Point { pub offset: V3, pub mouse: bool, pub world: bool }
pub struct System<L> {
    /** Whatever the drawing side needs. */ pub look: L, pub live: Vec<Particle>, pub children: Vec<Child<L>>, pub over: Value, /** Seconds of history to keep for trails. */ pub trail: f32,
    /** The path layer it is tied to, as this layer sees it. */ route: Option<Route>, /** Places on the picture it is tied to, as this layer sees them. */ spots: Vec<V3>,
    pub scale: V3, /** The size of the scene, for particles that bounce off its sides. */ pub room: [f32; 2], max: usize, count: f32, copies: usize, emitters: Vec<Value>, init: Vec<Value>, ops: Vec<Value>, points: Vec<Point>, world: bool, bursts: Vec<Burst>, /** Where each control point was, and how fast it is moving. */ pace: Vec<(Option<V3>, V3)>, seed: u32, next: u32, clock: f32,
}
/// A line that particles are born on, follow or are pushed along, as short straight pieces.
#[derive(Clone, Default, Debug)]
pub struct Route { points: Vec<V3>, /** How far along each point is. */ far: Vec<f32>, closed: bool }
impl Route {
    /// Reads a path layer: points joined by lines or, where they have handles, by curves.
    pub fn read(v: &Value) -> Option<Self> {
        let list = v["points"].as_array().filter(|l| l.len() > 1)?;
        let closed = v["closed"] == true;
        let mut points = vec![];
        for i in 0..if closed { list.len() } else { list.len() - 1 } {
            let (a, b) = (&list[i], &list[(i + 1) % list.len()]);
            let (p, q) = (vec3(&a["position"], 0.), vec3(&b["position"], 0.));
            let (c, d) = (add(p, vec3(&a["outgoing"], 0.)), add(q, vec3(&b["incoming"], 0.)));
            if i == 0 { points.push(p) }
            for n in 1..=24 { let t = n as f32 / 24.; let u = 1. - t; points.push(std::array::from_fn(|i| u * u * u * p[i] + 3. * u * u * t * c[i] + 3. * u * t * t * d[i] + t * t * t * q[i])) }
        }
        Some(Self::through(points, closed))
    }
    fn through(points: Vec<V3>, closed: bool) -> Self { let mut sum = 0.; let far = (0..points.len()).map(|i| { if i > 0 { sum += len(sub(points[i], points[i - 1])) } sum }).collect(); Route { points, far, closed } }
    /// The same line as another layer sees it.
    pub fn seen(&self, m: &[f32; 16]) -> Self { Self::through(self.points.iter().map(|p| std::array::from_fn(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r])).collect(), self.closed) }
    fn long(&self) -> f32 { self.far.last().copied().unwrap_or(0.) }
    /// The place this share of the way along, and which way the line runs there.
    fn at(&self, k: f32) -> (V3, V3) {
        let d = k.clamp(0., 1.) * self.long();
        let i = self.far.partition_point(|f| *f < d).clamp(1, self.points.len() - 1);
        let (a, b, l) = (self.points[i - 1], self.points[i], self.far[i] - self.far[i - 1]);
        let step = sub(b, a); (add(a, times(step, if l > 0. { (d - self.far[i - 1]) / l } else { 0. })), unit(step))
    }
    /// The closest place on part of the line, and which way it runs there.
    fn near(&self, p: V3, from: f32, to: f32) -> (V3, V3) {
        let mut best = (f32::MAX, self.at(from));
        for i in 1..self.points.len() {
            let (a, l) = (self.points[i - 1], (self.far[i] - self.far[i - 1]).max(1e-6)); let way = unit(sub(self.points[i], a));
            let (lo, hi) = (from * self.long() - self.far[i - 1], to * self.long() - self.far[i - 1]); if hi < 0. || lo > l { continue }
            let along = sub(p, a); let along = (along[0] * way[0] + along[1] * way[1] + along[2] * way[2]).clamp(lo.max(0.), hi.min(l));
            let q = add(a, times(way, along)); let d = len(sub(p, q)); if d < best.0 { best = (d, (q, way)) }
        }
        best.1
    }
}
/// Where something that has run `k` lengths of its path is now, from 0 to 1, or nothing once it has left the end.
/// The numbers are inferred: only 2 appears in the engine's own files, so the order is that of its settings list.
fn lap(k: f32, end: i64, closed: bool) -> (f32, bool) {
    match if end == 0 { if closed { 2 } else { 1 } } else { end } { 2 => (k.rem_euclid(1.), false), 3 => { let m = k.rem_euclid(2.); (if m > 1. { 2. - m } else { m }, false) } 1 => (k.clamp(0., 1.), false), _ => (k.clamp(0., 1.), k >= 1.) }
}
/// What happened during a step, for the systems that wait for it.
struct Event { id: u32, at: V3, color: V3 }

/// A number from 0 to 1 that always comes out the same for the same input.
fn dice(a: i32, b: i32, c: i32, n: i32) -> f32 {
    let mut h = (a as u32).wrapping_mul(0x8DA6_B343) ^ (b as u32).wrapping_mul(0xD816_3841) ^ (c as u32).wrapping_mul(0xCB1A_B31F) ^ (n as u32).wrapping_mul(0x1656_67B1);
    h ^= h >> 15; h = h.wrapping_mul(0x2C1B_3C6D); h ^= h >> 12; h = h.wrapping_mul(0x297A_2D39); h ^= h >> 15;
    h as f32 / u32::MAX as f32
}
/// Smoothly changing values between −1 and 1.
fn noise(p: V3, n: i32) -> f32 {
    let base = p.map(|x| x.rem_euclid(65536.).floor());
    let f: V3 = std::array::from_fn(|i| { let x = p[i].rem_euclid(65536.) - base[i]; x * x * (3. - 2. * x) });
    let b = base.map(|x| x as i32);
    let mut sum = 0.;
    for k in 0..8 { let o = [k & 1, k >> 1 & 1, k >> 2]; sum += dice(b[0] + o[0], b[1] + o[1], b[2] + o[2], n) * (0..3).map(|i| if o[i] == 1 { f[i] } else { 1. - f[i] }).product::<f32>(); }
    sum * 2. - 1.
}
/// A direction that swirls through space without piling particles up anywhere.
fn swirl(p: V3) -> V3 {
    let e = 0.05;
    let slope = |n: i32, i: usize| { let (mut a, mut b) = (p, p); a[i] += e; b[i] -= e; noise(a, n) - noise(b, n) };
    unit([slope(2, 1) - slope(1, 2), slope(0, 2) - slope(2, 0), slope(1, 0) - slope(0, 1)])
}
fn len(v: V3) -> f32 { (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt() }
fn unit(v: V3) -> V3 { let l = len(v); if l < 1e-6 { [0.; 3] } else { v.map(|x| x / l) } }
fn add(a: V3, b: V3) -> V3 { std::array::from_fn(|i| a[i] + b[i]) }
fn sub(a: V3, b: V3) -> V3 { std::array::from_fn(|i| a[i] - b[i]) }
fn times(a: V3, k: f32) -> V3 { a.map(|x| x * k) }
fn cross(a: V3, b: V3) -> V3 { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
fn mix(a: f32, b: f32, k: f32) -> f32 { a + (b - a) * k }
fn hsv(h: f32, s: f32, v: f32) -> V3 { [0., 2. / 3., 1. / 3.].map(|o| v * (1. - s * (1. - (((h + o).rem_euclid(1.) * 6. - 3.).abs() - 1.).clamp(0., 1.)))) }

fn share(o: &Value, at: f32) -> f32 { let (a, b) = (num(&o["starttime"], 0.), num(&o["endtime"], 1.)); ((at - a) / (b - a).max(0.001)).clamp(0., 1.) }
/// Some motions only work during part of a particle's life; this is how strongly at this moment.
fn strength(o: &Value, at: f32) -> f32 {
    let ramp = |a: &str, b: &str| (!o[a].is_null() || !o[b].is_null()).then(|| { let (a, b) = (num(&o[a], 0.), num(&o[b], 1.)); if b - a < 1e-4 { (at >= b) as u8 as f32 } else { ((at - a) / (b - a)).clamp(0., 1.) } });
    ramp("blendinstart", "blendinend").unwrap_or(1.) * (1. - ramp("blendoutstart", "blendoutend").unwrap_or(0.))
}

/// What happens when a particle is `deep` inside something that faces `way`.
fn hit(q: &mut Particle, o: &Value, way: V3, deep: f32) {
    if deep <= 0. { return }
    let into = (0..3).map(|i| q.v[i] * way[i]).sum::<f32>().min(0.);
    match o["collisionbehavior"].as_str() {
        Some("delete") => { q.age = q.life; return }
        Some("stop") => q.v = [0.; 3],
        Some("slide") => q.v = sub(q.v, times(way, into)),
        _ => q.v = sub(q.v, times(way, into * (1. + num(&o["bouncefactor"], 0.5)))),
    }
    q.p = add(q.p, times(way, deep));
}
/// Turns something known about a particle, such as its age, into a number between 0 and 1.
fn remapped(o: &Value, q: &Particle, clock: f32, point: Option<V3>) -> f32 {
    let get = |k: &str, d: f32| num(&o[k], d);
    let from = match o["input"].as_str() { Some("distancetocontrolpoint") => point.map_or(f32::MAX, |c| len(sub(q.p, c))), Some("particlesystemtime") => clock, _ => q.age / q.life.max(0.001) };
    let (lo, hi) = (get("inputrangemin", 0.), get("inputrangemax", 1.));
    let k = (from - lo) / if (hi - lo).abs() < 1e-6 { 1e-6 } else { hi - lo };
    let x = k * get("transforminputscale", 1.);
    let own = dice(q.id as i32, 3, 3, 80) * 1000.;
    match o["transformfunction"].as_str() {
        Some("sine") => x.sin() * 0.5 + 0.5,
        Some("simplexnoise") => noise([x, own, 0.5], 6) * 0.5 + 0.5,
        Some("fbmnoise") => (noise([x, own, 0.5], 6) * 0.6 + noise([x * 2., own, 0.5], 7) * 0.3 + noise([x * 4., own, 0.5], 8) * 0.1) * 0.5 + 0.5,
        _ => k.clamp(0., 1.),
    }.clamp(0., 1.)
}

impl<L> System<L> {
    pub fn new(def: &Value, over: Value, look: L, when: When, copies: usize) -> Self {
        let list = |k: &str| def[k].as_array().cloned().unwrap_or_default();
        let mut points: Vec<Point> = (0..8).map(|_| Point { offset: [0.; 3], mouse: false, world: false }).collect();
        for (i, c) in list("controlpoint").iter().enumerate() {
            let (n, flags) = (c["id"].as_u64().unwrap_or(i as u64) as usize, c["flags"].as_i64().unwrap_or(0));
            if let Some(p) = points.get_mut(n) { *p = Point { offset: vec3(&c["offset"], 0.), mouse: flags & 1 != 0 || c["locktopointer"] == true, world: flags & 2 != 0 } }
        }
        let trail = list("renderer").iter().find(|r| r["name"] == "ropetrail").map_or(0., |r| num(&r["length"], 0.05).clamp(0.02, 5.));
        let mut s = System { look, live: vec![], children: vec![], over: Value::Null, trail, route: None, spots: vec![], scale: [1.; 3], room: [0.; 2], max: 0, count: num(&def["maxcount"], 100.), copies: copies.min(BURSTS), emitters: list("emitter"), init: list("initializer"), ops: list("operator"), points, world: def["flags"].as_i64().unwrap_or(0) & 1 != 0, bursts: vec![], pace: vec![(None, [0.; 3]); 8], seed: 0x9E37_79B9, next: 0, clock: 0. };
        for (k, v) in over.as_object().into_iter().flatten() { s.set(k, v) }
        s.set("", &Value::Null);
        if when == When::Always { s.open([0.; 3], None, [1.; 3], true) }
        s
    }
    /// Changes one of the settings a wallpaper may give each use of a particle system.
    pub fn set(&mut self, key: &str, v: &Value) {
        if !self.over.is_object() { self.over = serde_json::json!({}) }
        if !key.is_empty() { self.over[key] = v.clone() }
        if let Some(p) = key.strip_prefix("controlpoint").and_then(|n| n.parse::<usize>().ok()).and_then(|n| self.points.get_mut(n)) { p.offset = vec3(v, 0.) }
        self.max = ((self.count * num(&self.over["count"], 1.)).clamp(0., MOST as f32)) as usize;
        for c in &mut self.children { c.system.set(key, v) }
    }
    pub fn adopt(&mut self, c: Child<L>) { self.children.push(c); if self.children.last().unwrap().when == When::Always { for b in 0..self.bursts.len() { let (at, owner, color) = (self.bursts[b].at, self.bursts[b].owner, self.bursts[b].color); let c = self.children.last_mut().unwrap(); c.system.open(add(at, c.offset), owner, color, true) } } }
    pub fn tie(&mut self, route: Option<Route>, spots: Vec<V3>) { for c in &mut self.children { c.system.tie(route.clone(), spots.clone()) } self.route = route; self.spots = spots; }
    /// Whether it, or a system under it, is born from a picture.
    pub fn wants_spots(&self) -> bool { self.emitters.iter().any(|e| e["name"] == "layerimage") || self.children.iter().any(|c| c.system.wants_spots()) }
    /// This system and every one under it, in the order they are drawn.
    pub fn all(&self) -> Vec<&System<L>> { let mut v = vec![self]; for c in &self.children { v.extend(c.system.all()) } v }

    fn open(&mut self, at: V3, owner: Option<u32>, color: V3, lasting: bool) {
        if self.bursts.len() >= self.copies.max(1) { return }
        self.next = self.next.wrapping_add(1);
        self.bursts.push(Burst { id: self.next, at, age: 0., debt: self.emitters.iter().map(|e| num(&e["instantaneous"], 0.)).collect(), sent: 0, owner, color, lasting, alive: 0, turns: vec![(false, 0., 0); self.emitters.len()] });
        for c in self.children.iter_mut().filter(|c| c.when == When::Always) { c.system.open(add(at, c.offset), owner, color, lasting) }
    }
    /// Sends everything out again, as if the running copies had just started.
    fn restart(&mut self) {
        for b in self.bursts.iter_mut().filter(|b| b.sent != usize::MAX) { b.age = 0.; b.sent = 0; b.debt = self.emitters.iter().map(|e| num(&e["instantaneous"], 0.)).collect(); b.turns.fill((false, 0., 0)) }
        for c in self.children.iter_mut().filter(|c| c.when == When::Always) { c.system.restart() }
    }
    /// The particle these copies belong to moved, or is gone.
    fn follow(&mut self, now: &HashMap<u32, (V3, V3)>) {
        for b in &mut self.bursts {
            let Some(owner) = b.owner.filter(|_| b.lasting) else { continue };
            match now.get(&owner) {
                Some((step, color)) => { b.at = add(b.at, *step); b.color = *color; if !self.world { for q in self.live.iter_mut().filter(|q| q.burst == b.id) { q.p = add(q.p, *step) } } }
                None => { b.lasting = false; b.sent = usize::MAX }
            }
        }
        for c in self.children.iter_mut().filter(|c| c.when == When::Always) { c.system.follow(now) }
    }
    fn rand(&mut self) -> f32 { self.seed ^= self.seed << 13; self.seed ^= self.seed >> 17; self.seed ^= self.seed << 5; self.seed as f32 / u32::MAX as f32 }
    fn between(&mut self, a: f32, b: f32) -> f32 { a + (b - a) * self.rand() }
    fn op(&self, name: &str) -> Option<&Value> { self.ops.iter().find(|o| o["name"] == name) }
    /// Where a control point is, or nothing when it follows a pointer that isn't there.
    fn point(points: &[Point], n: usize, at: V3, mouse: Option<V3>, here: V3) -> Option<V3> {
        let p = points.get(n)?;
        if p.mouse { mouse.map(|m| add(m, p.offset)) } else if p.world { Some(sub(p.offset, here)) } else { Some(add(at, p.offset)) }
    }

    /// `mouse` is the pointer as this layer sees it, and `here` is where the layer is in the scene.
    pub fn step(&mut self, dt: f32, mouse: Option<V3>, here: V3) {
        self.clock += dt;
        for (i, (was, pace)) in self.pace.iter_mut().enumerate() {
            let now = Self::point(&self.points, i, [0.; 3], mouse, here);
            *pace = match (now, *was) { (Some(a), Some(b)) if dt > 0. => times(sub(a, b), 1. / dt), _ => [0.; 3] };
            *was = now;
        }
        let (clock, speed) = (self.clock, num(&self.over["speed"], 1.));
        let before: HashMap<u32, V3> = if self.children.iter().any(|c| c.when == When::Alive) { self.live.iter().map(|q| (q.id, q.p)).collect() } else { HashMap::new() };
        let places: HashMap<u32, (V3, V3)> = self.bursts.iter().map(|b| (b.id, (b.at, b.color))).collect();
        for q in &mut self.live { q.age += dt; q.now = (None, 1., 1., q.now.3) }
        // Flocks look at their neighbours as they were at the start of the step.
        let flock: Vec<(u32, V3, V3)> = if self.op("boids").is_some() { self.live.iter().take(400).map(|q| (q.id, q.p, q.v)).collect() } else { vec![] };
        let room = self.room;
        for o in &self.ops {
            let get = |k: &str, d: f32| num(&o[k], d);
            let name = o["name"].as_str().unwrap_or("");
            let target = o["controlpoint"].as_u64().unwrap_or(0) as usize;
            // Each particle keeps its own rhythm.
            let rhythm = |q: &Particle, i: i32, fast: f32| { let r = |n: i32| dice(q.id as i32, i, n, 77); (mix(get("frequencymin", 0.), get("frequencymax", fast), r(0)), mix(get("phasemin", 0.), get("phasemax", TAU), r(1)), r(2)) };
            for q in &mut self.live {
                let k = strength(o, q.age / q.life.max(0.001)); if k <= 0. { continue }
                let home = places.get(&q.burst).copied().unwrap_or_default();
                let mut push = |a: V3| for i in 0..3 { q.v[i] += a[i] * dt * k };
                match name {
                    "movement" => { let (g, d) = (vec3(&o["gravity"], 0.), get("drag", 0.)); for i in 0..3 { q.v[i] += (g[i] - q.v[i] * d) * dt; q.p[i] += q.v[i] * dt * speed * q.now.3 } q.now.3 = 1. }
                    "movementpath" => if let Some(r) = &self.route {
                        let (from, to) = (get("start", 0.), get("end", 1.)); let span = if (to - from).abs() < 1e-4 { 1e-4 } else { to - from };
                        // By distance, by share of the path, or once (or several times) in a lifetime.
                        let pace = mix(get("speedmin", 100.), get("speedmax", 100.), dice(q.id as i32, 0, 1, 79));
                        let run = |age: f32| (q.way - from) / span + match o["travelmode"].as_i64().unwrap_or(0) { 2 => age / q.life.max(0.001) * get("laps", 1.), 1 => age * speed * pace / 100. / span.abs(), _ => age * speed * pace / (r.long() * span.abs()).max(1e-3) };
                        let end = o["endbehavior"].as_i64().unwrap_or(0);
                        let (k, over) = lap(run(q.age), end, r.closed && span.abs() > 0.999);
                        if !over { let (now, way) = r.at(from + span * k); let was = q.p; q.p = add(home.0, now); if q.age > dt * 1.5 && dt > 0. { q.v = times(sub(q.p, was), 1. / dt) } else { q.v = way } }
                        else if end == 4 { q.age = q.life } else { for i in 0..3 { q.p[i] += q.v[i] * dt } }
                    },
                    "forcepath" => if let Some(r) = &self.route {
                        let (from, to) = (get("start", 0.), get("end", 1.));
                        let (c, way) = r.near(sub(q.p, home.0), from.min(to).clamp(0., 1.), from.max(to).clamp(0., 1.));
                        let back = sub(add(home.0, c), q.p); let (d, reach) = (len(back), get("radius", 0.));
                        // The two strengths aren't in the engine's files, so what stands in for them here is a guess.
                        if reach <= 0. || d < reach { push(add(times(way, get("tangentstrength", 500.) * if to < from { -1. } else { 1. }), times(unit(back), get("attraction", 500.) * (d / 20.).min(1.)))); q.v = times(q.v, (1. - get("damping", 0.) * dt * k).max(0.)) }
                    },
                    "angularmovement" => { q.spin += (vec3(&o["force"], 0.)[2] - q.spin * get("drag", 0.)) * dt; q.angle += q.spin * dt }
                    "controlpointattract" => if let Some(c) = Self::point(&self.points, target, home.0, mouse, here) {
                        let way = sub(add(c, vec3(&o["origin"], 0.)), q.p);
                        if len(way) < get("threshold", 512.) { push(times(unit(way), get("scale", 512.))) }
                    },
                    "turbulence" => {
                        let r = |n: i32| dice(q.id as i32, 0, n, 78);
                        let (z, size) = (get("scale", 0.01) * 2., mix(get("speedmin", 500.), get("speedmax", 1000.), r(0)));
                        let mut p = q.p; p[0] += mix(get("phasemin", 0.), get("phasemax", 0.), r(1)) + get("timescale", 1.) * clock;
                        let (way, mask) = (swirl(times(p, z)), if o["mask"].is_null() { [1., 1., 0.] } else { vec3(&o["mask"], 0.) });
                        push(std::array::from_fn(|i| way[i] * size * mask[i]));
                    }
                    "vortex" | "vortex_v2" => if let Some(c) = Self::point(&self.points, target, home.0, mouse, here) {
                        let axis = if o["axis"].is_null() { [0., 0., 1.] } else { unit(vec3(&o["axis"], 0.)) };
                        let out = sub(q.p, add(c, vec3(&o["offset"], 0.)));
                        let (d, a, b) = (len(out), get("distanceinner", 500.), get("distanceouter", 650.));
                        // Keeps circling at the same distance instead of being flung outwards.
                        if name == "vortex_v2" && o["flags"].as_i64().unwrap_or(0) & 2 != 0 && d > 1. {
                            let flat = sub(out, times(axis, axis[0] * out[0] + axis[1] * out[1] + axis[2] * out[2])); let (way, r) = (unit(flat), len(flat).max(1.));
                            let away = q.v[0] * way[0] + q.v[1] * way[1] + q.v[2] * way[2]; let round = len(sub(q.v, times(way, away)));
                            q.v = sub(q.v, times(way, (away + (round * round / r * dt).min(round)) * k));
                        }
                        let mut push = |a: V3| for i in 0..3 { q.v[i] += a[i] * dt * k };
                        push(times(unit(cross(axis, out)), -mix(get("speedinner", 2500.), get("speedouter", 0.), ((d - a) / (b - a).max(0.001)).clamp(0., 1.))));
                    },
                    "capvelocity" => { let (l, m) = (len(q.v), get("maxspeed", 1000.)); if l > m { q.v = times(q.v, mix(1., m / l, k)) } }
                    "oscillateposition" => {
                        let mask = if o["mask"].is_null() { [1., 1., 0.] } else { vec3(&o["mask"], 0.) };
                        for i in 0..3 { let (w, start, r) = rhythm(q, i as i32, 5.); q.p[i] -= mix(get("scalemin", 0.), get("scalemax", 1.), r) * w * (w * clock + start).sin() * dt * mask[i] * k }
                    }
                    "reducemovementnearcontrolpoint" => if let Some(c) = Self::point(&self.points, target, home.0, mouse, here) {
                        let (a, b) = (get("distanceinner", 0.), get("distanceouter", 100.));
                        let slow = mix(get("reductioninner", 1.), get("reductionouter", 0.), ((len(sub(q.p, c)) - a) / (b - a).max(0.001)).clamp(0., 1.));
                        q.v = times(q.v, 1. - (slow * dt * k).clamp(0., 1.));
                    },
                    "maintaindistancetocontrolpoint" => if let Some(c) = Self::point(&self.points, target, home.0, mouse, here) {
                        let (out, pull) = (sub(q.p, c), get("variablestrength", 0.));
                        let way = if len(out) < 1e-4 { let a = dice(q.id as i32, 4, 4, 81) * TAU; [a.cos(), a.sin(), 0.] } else { unit(out) };
                        q.p = add(q.p, times(way, (get("distance", 256.) - len(out)) * k * if pull > 0. { 1. - (-pull * dt).exp() } else { 1. }));
                    },
                    // Keeps its place between two points, however they move apart.
                    "maintaindistancebetweencontrolpoints" => {
                        let end = |n: &str, d: usize| Self::point(&self.points, o[n].as_u64().map_or(d, |x| x as usize), home.0, mouse, here);
                        if let (Some(a), Some(b)) = (end("controlpointstart", 0), end("controlpointend", 1)) {
                            let way = sub(b, a);
                            let far = way.iter().map(|x| x * x).sum::<f32>();
                            let along = q.tie.map_or_else(|| if far < 1e-4 { 0. } else { (0..3).map(|i| (q.p[i] - a[i]) * way[i]).sum::<f32>() / far }, |t| t.0);
                            let at = add(a, times(way, along));
                            if let Some((_, was)) = q.tie { q.p = add(q.p, times(sub(at, was), k)) }
                            q.tie = Some((along, at));
                        }
                    }
                    "boids" => {
                        let near = get("neighborthreshold", 50.);
                        let (mut n, mut mid, mut flow, mut apart) = (0., [0.; 3], [0.; 3], [0.; 3]);
                        for (id, p, v) in &flock { let way = sub(q.p, *p); let d = len(way); if *id != q.id && d < near { n += 1.; mid = add(mid, *p); flow = add(flow, *v); apart = add(apart, times(unit(way), 1. - d / near)) } }
                        if n > 0. {
                            let pull = [(times(sub(times(mid, 1. / n), q.p), 1.), get("cohesionfactor", 1.)), (sub(times(flow, 1. / n), q.v), get("alignmentfactor", 1.)), (times(apart, near), get("separationfactor", 1.))];
                            for (way, much) in pull { let much = (much * dt * k).clamp(0., 1.); q.v = add(q.v, times(way, much)) }
                        }
                    }
                    "collisionplane" => if let Some(c) = Self::point(&self.points, target, home.0, mouse, here) {
                        let way = if o["plane"].is_null() { [0., 1., 0.] } else { unit(vec3(&o["plane"], 0.)) };
                        let above: f32 = (0..3).map(|i| (q.p[i] - c[i]) * way[i]).sum();
                        hit(q, o, way, get("distance", 0.) - above);
                    },
                    "collisionsphere" => if let Some(c) = Self::point(&self.points, target, home.0, mouse, here) {
                        let out = sub(q.p, add(c, vec3(&o["origin"], 0.)));
                        hit(q, o, unit(out), get("radius", 50.) - len(out));
                    },
                    // A flat board seen from the side: it only stops what comes through its top.
                    "collisionquad" => if let Some(c) = Self::point(&self.points, target, home.0, mouse, here) {
                        let (at, size) = (sub(q.p, add(c, vec3(&o["origin"], 0.))), vec3(&o["size"], 100.));
                        if at[0].abs() <= size[0] / 2. && at[1] <= 0. && at[1] > -(q.v[1].abs() * dt * 2. + 1.) && q.v[1] <= 0. { hit(q, o, [0., 1., 0.], -at[1] + 1e-3) }
                    },
                    "collisionbounds" => if room[0] > 0. { for i in 0..2 {
                        let (mut low, mut high) = ([0.; 3], [0.; 3]); low[i] = 1.; high[i] = -1.;
                        hit(q, o, low, -here[i] - q.p[i]); hit(q, o, high, q.p[i] - (room[i] - here[i]));
                    } },
                    "remapvalue" => {
                        let c = o["inputcontrolpoint0"].as_u64().map_or(Some(home.0), |n| Self::point(&self.points, n as usize, home.0, mouse, here));
                        let x = remapped(o, q, clock, c);
                        let one = mix(get("outputrangemin", 0.), get("outputrangemax", 1.), x);
                        let (a, b) = (vec3(&o["outputrangemin"], 0.), vec3(&o["outputrangemax"], 1.));
                        let all: V3 = std::array::from_fn(|i| mix(a[i], b[i], x));
                        let sets = o["operation"] == "remap";
                        let was = |now: f32| if sets { mix(now, one, k) } else { now * mix(1., one, k) };
                        match o["output"].as_str().unwrap_or("size") {
                            "color" => q.now.0 = Some(if sets { all } else { std::array::from_fn(|i| q.color[i] * all[i]) }),
                            "opacity" => q.now.1 = was(q.now.1), "size" => q.now.2 = was(q.now.2), "speed" => q.now.3 = was(q.now.3).max(0.),
                            "velocity" => q.v = std::array::from_fn(|i| if sets { mix(q.v[i], all[i], k) } else { q.v[i] * mix(1., all[i], k) }),
                            _ => {}
                        }
                    }
                    "inheritvaluefromevent" => q.color = home.1,
                    _ => {}
                }
            }
        }
        if self.trail > 0. { for q in &mut self.live { q.past.push_front(q.p); let keep = (self.trail / dt.max(0.001)).ceil() as usize + 1; q.past.truncate(keep.min(400)); } }
        // Deaths and births, which other systems may be waiting for.
        let (mut dead, mut born) = (vec![], vec![]);
        let tint = self.op("colorchange").cloned();
        self.live.retain(|q| { let stays = q.age < q.life; if !stays { dead.push(Event { id: q.id, at: q.p, color: tinted(q, tint.as_ref()) }) } stays });
        for b in &mut self.bursts { b.alive = 0; b.age += dt }
        let mut count: HashMap<u32, usize> = HashMap::new();
        for q in &self.live { *count.entry(q.burst).or_default() += 1 }
        let rate = num(&self.over["rate"], 1.).max(0.);
        let mut again = false;
        for n in 0..self.bursts.len() {
            let (id, age, at, color, lasting) = { let b = &self.bursts[n]; (b.id, b.age, b.at, b.color, b.lasting) };
            let mut alive = count.get(&id).copied().unwrap_or(0);
            for i in 0..self.emitters.len() {
                let e = &self.emitters[i];
                let (wait, last) = (num(&e["delay"], 0.), num(&e["duration"], 0.));
                if age < wait || self.bursts[n].sent == usize::MAX { continue }
                // Some emitters take turns between sending and resting.
                let (mut on, mut most) = (true, usize::MAX);
                if e["flags"].as_i64().unwrap_or(0) & 4 != 0 {
                    most = match num(&e["maxtoemitperperiod"], 0.) { m if m >= 1. => m as usize, _ => usize::MAX };
                    let started = self.bursts[n].turns[i] != (false, 0., 0);
                    self.bursts[n].turns[i].1 -= dt;
                    if self.bursts[n].turns[i].1 <= 0. {
                        let begins = !self.bursts[n].turns[i].0;
                        let (a, b) = if begins { ("minperiodicduration", "maxperiodicduration") } else { ("minperiodicdelay", "maxperiodicdelay") };
                        let (a, b, first) = (num(&e[a], 1.), num(&e[b], 1.), num(&e["instantaneous"], 0.));
                        let long = self.between(a, b).max(0.001);
                        let sent = if begins { 0 } else { self.bursts[n].turns[i].2 };
                        self.bursts[n].turns[i] = (begins, long, sent);
                        if begins && started { again = true; self.bursts[n].debt[i] = first }
                    }
                    on = self.bursts[n].turns[i].0;
                }
                let e = &self.emitters[i];
                if on && (last <= 0. || age < wait + last) { self.bursts[n].debt[i] = (self.bursts[n].debt[i] + num(&e["rate"], 5.) * rate * dt).min(MOST as f32) }
                let e = e.clone();
                // Nothing comes out until there is a path or picture to come out of.
                if (e["name"] == "layerpath" && self.route.is_none()) || (e["name"] == "layerimage" && self.spots.is_empty()) { self.bursts[n].debt[i] = self.bursts[n].debt[i].min(num(&e["instantaneous"], 0.)); continue }
                while self.bursts[n].debt[i] >= 1. {
                    self.bursts[n].debt[i] -= 1.;
                    // Copies that nothing keeps alive stop once they have sent out one full set.
                    if self.bursts[n].turns[i].2 >= most || alive >= self.max || self.live.len() >= MOST || (!lasting && self.bursts[n].sent >= self.max) { continue }
                    let base = e["controlpoint"].as_u64().and_then(|c| Self::point(&self.points, c as usize, at, mouse, here)).unwrap_or(at);
                    let turn = (self.bursts[n].sent, self.bursts[n].turns[i].2);
                    let mut q = self.spawn(&e, base, color, turn, mouse, here); q.burst = id;
                    born.push(Event { id: q.id, at: q.p, color: tinted(&q, tint.as_ref()) });
                    self.live.push(q); alive += 1; self.bursts[n].sent += 1; self.bursts[n].turns[i].2 += 1;
                }
            }
            self.bursts[n].alive = alive;
        }
        let quiet = self.emitters.iter().all(|e| num(&e["rate"], 5.) <= 0.);
        let longest = self.emitters.iter().map(|e| num(&e["delay"], 0.)).fold(0., f32::max);
        let nested = !self.children.is_empty();
        let max = self.max;
        self.bursts.retain(|b| b.lasting || b.alive > 0 || (nested && b.age < 0.1) || (b.sent < max && !(quiet && b.age > longest) && b.age < 30.));
        let now: HashMap<u32, (V3, V3)> = if before.is_empty() { HashMap::new() } else { self.live.iter().map(|q| (q.id, (before.get(&q.id).map_or([0.; 3], |b| sub(q.p, *b)), tinted(q, tint.as_ref())))).collect() };
        let mut seed = self.seed;
        for c in &mut self.children {
            let from = match c.when { When::Always => &[][..], When::Dead => &dead, _ => &born };
            if c.when == When::Alive { c.system.follow(&now) }
            for e in from { seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); if (seed >> 8) as f32 / (1 << 24) as f32 <= c.chance { c.system.open(add(e.at, c.offset), Some(e.id), e.color, c.when == When::Alive) } }
            if again && c.again { c.system.restart() }
            if let Some(first) = c.lead { for (p, q) in c.system.points.iter_mut().skip(first).zip(&self.live) { *p = Point { offset: add(q.p, here), mouse: false, world: true } } }
            c.system.step(dt, mouse, here);
        }
        self.seed = seed.max(1);
    }

    /// `turn` and `recent` are how many came before this one, in all and in this period.
    fn spawn(&mut self, e: &Value, at: V3, inherited: V3, (turn, recent): (usize, usize), mouse: Option<V3>, here: V3) -> Particle {
        let list = |k: &str, d: f32| vec3(&e[k], d);
        let (o, hi, lo, sign) = (list("origin", 0.), list("distancemax", 0.), list("distancemin", 0.), list("sign", 0.));
        let dir = if e["directions"].is_null() { [1., 1., if e["name"] == "sphererandom" { 0. } else { 1. }] } else { list("directions", 1.) };
        let (mut p, mut v) = (o, [0.; 3]);
        let quick = self.between(num(&e["speedmin"], 0.), num(&e["speedmax"], 0.));
        let forced = |x: f32, i: usize| if sign[i] == 0. { x } else { x.abs() * sign[i].signum() };
        let mut way = 0.;
        if e["name"] == "layerimage" { p = [0.; 3] }
        else if let (true, Some(r)) = (e["name"] == "layerpath", &self.route) {
            let r = r.clone(); let k = self.rand().powf(num(&e["exponent"], 1.).max(0.01));
            way = mix(num(&e["start"], 0.), num(&e["end"], 1.), k); let (_, along) = r.at(way);
            p = [0.; 3]; v = times(along, quick);
        } else if e["name"] == "sphererandom" {
            // A ball, or a flat disc when it has no depth.
            let (a, d, z) = (self.between(0., TAU), self.between(lo[0], hi[0]), if dir[2] == 0. { 0. } else { self.between(-1., 1.) });
            let flat = (1. - z * z).sqrt();
            for (i, n) in [a.cos() * flat, a.sin() * flat, z].into_iter().enumerate() { let n = forced(n * dir[i], i); p[i] += n * d; v[i] = n * quick }
        } else {
            for i in 0..3 { let side = if self.rand() < 0.5 { -1. } else { 1. }; p[i] += forced(side * self.between(lo[i], hi[i]) * dir[i], i) }
            if quick != 0. { v = times(unit(sub(p, o)), quick) }
        }
        let pick = self.rand();
        self.next = self.next.wrapping_add(1);
        let mut q = Particle { pick, p, v, age: 0., life: 1., size: 20., color: [1.; 3], alpha: 1., angle: 0., spin: 0., now: (None, 1., 1., 1.), id: self.next, burst: 0, tie: None, way: 0., past: VecDeque::new() };
        q.way = way;
        for n in 0..self.init.len() {
            let n = self.init[n].clone();
            let (a, b, get) = (&n["min"], &n["max"], |k: &str, d: f32| num(&n[k], d));
            // An exponent makes values near the low end more likely.
            let some = |s: &mut Self, lo: f32, hi: f32| { let k = s.rand().powf(get("exponent", 1.).max(0.01)); mix(num(a, lo), num(b, hi), k) };
            match n["name"].as_str().unwrap_or("") {
                "lifetimerandom" => q.life = some(self, 0., 1.), "sizerandom" => q.size = some(self, 0., 20.), "alpharandom" => q.alpha = some(self, 0.05, 1.),
                "velocityrandom" => { let (a, b) = (vec3(a, 0.), vec3(b, 0.)); for i in 0..3 { q.v[i] += self.between(a[i], b[i]) } }
                "turbulentvelocityrandom" => {
                    // Everything released at the same moment heads roughly the same way, and that way drifts over time.
                    let when = self.clock * get("timescale", 1.) + self.between(get("phasemin", 0.), get("phasemax", 0.1));
                    let turn = noise([when, 0.5, 0.5], 5) * get("scale", 1.).clamp(0., 2.) / 2. * PI * 1.6 + get("offset", 0.);
                    let s = self.between(get("speedmin", 100.), get("speedmax", 250.));
                    q.v[0] -= turn.sin() * s; q.v[1] += turn.cos() * s;
                }
                "positionoffsetrandom" => { let (a, d) = (self.between(0., TAU), self.between(0., get("distance", 0.))); q.p[0] += a.cos() * d; q.p[1] += a.sin() * d }
                "colorrandom" => { let (a, b, k) = (vec3(a, 0.), vec3(b, 255.), self.rand()); for i in 0..3 { q.color[i] = mix(a[i], b[i], k) / 255. } }
                "hsvcolorrandom" => {
                    let (lo, hi, steps) = (get("huemin", 0.), get("huemax", 1.), get("huesteps", 0.));
                    let mut k = self.rand(); if steps >= 1. { k = (k * steps).floor() / steps }
                    q.color = hsv(mix(lo, hi, k), self.between(get("saturationmin", 1.), get("saturationmax", 1.)), self.between(get("valuemin", 1.), get("valuemax", 1.)));
                }
                "colorlist" => if let Some(l) = n["colors"].as_array().filter(|l| !l.is_empty()) { q.color = vec3(&l[(self.rand() * l.len() as f32) as usize % l.len()], 1.) },
                // Each new particle takes the next place along a line, for beams.
                "mapsequencebetweencontrolpoints" => {
                    // Stock files leave the count out when it is 32. Some lines start over with each period.
                    let places = get("count", 32.).max(2.) - 1.;
                    let turn = if n["flags"].as_i64().unwrap_or(0) & 16 != 0 { recent } else { turn };
                    let mut k = turn as f32 / places;
                    if n["limitbehavior"] == "mirror" { k %= 2.; if k > 1. { k = 2. - k } } else { k = (turn % (places as usize + 1)) as f32 / places }
                    let end = |name: &str, d: usize| Self::point(&self.points, n[name].as_u64().map_or(d, |x| x as usize), [0.; 3], mouse.map(|m| sub(m, at)), add(here, at)).unwrap_or([0.; 3]);
                    let (a, b) = (end("controlpointstart", 0), end("controlpointend", 1));
                    let way = sub(b, a);
                    let bow = times(cross([0., 0., 1.], way), (k.clamp(0., 1.) * PI).sin() * get("arcamount", 0.));
                    q.p = add(add(q.p, add(a, times(way, k))), bow);
                    q.tie = Some((k, add(at, add(a, times(way, k)))));
                }
                "mapsequencearoundcontrolpoint" => {
                    let axis = if n["axis"].is_null() { [0., 0., 1.] } else { unit(vec3(&n["axis"], 0.)) };
                    let a = turn as f32 / get("count", 10.).max(0.01) * TAU;
                    let (lo, hi) = (vec3(&n["speedmin"], 0.), vec3(&n["speedmax"], 0.));
                    for i in 0..3 { q.v[i] += self.between(lo[i], hi[i]) }
                    for v in [&mut q.p, &mut q.v] { let along = times(axis, axis[0] * v[0] + axis[1] * v[1] + axis[2] * v[2]); let out = sub(*v, along); *v = add(along, add(times(out, a.cos()), times(cross(axis, out), a.sin()))); }
                }
                "remapinitialvalue" => {
                    let c = Self::point(&self.points, n["inputcontrolpoint0"].as_u64().unwrap_or(0) as usize, [0.; 3], mouse.map(|m| sub(m, at)), add(here, at));
                    let x = remapped(&n, &q, self.clock, c);
                    let (a, b) = (vec3(&n["outputrangemin"], 0.), vec3(&n["outputrangemax"], 1.));
                    let all: V3 = std::array::from_fn(|i| mix(a[i], b[i], x));
                    let sets = n["operation"] == "remap";
                    let new = |was: f32, i: usize| if sets { all[i] } else { was * all[i] };
                    match n["output"].as_str().unwrap_or("size") {
                        "color" => q.color = std::array::from_fn(|i| new(q.color[i], i)), "velocity" => q.v = std::array::from_fn(|i| new(q.v[i], i)),
                        "opacity" => q.alpha = new(q.alpha, 0), "size" => q.size = new(q.size, 0), _ => {}
                    }
                }
                "inheritcontrolpointvelocity" => { let much = self.between(num(a, 0.), num(b, 1.)); if let Some((_, pace)) = self.pace.get(n["controlpoint"].as_u64().unwrap_or(0) as usize) { q.v = add(q.v, times(*pace, much)) } }
                "inheritinitialvaluefromevent" => q.color = inherited,
                "rotationrandom" => q.angle = self.between(vec3(a, 0.)[2], if b.is_null() { TAU } else { vec3(b, 0.)[2] }),
                "angularvelocityrandom" => q.spin = self.between(if a.is_null() { -5. } else { vec3(a, 0.)[2] }, if b.is_null() { 5. } else { vec3(b, 0.)[2] }),
                _ => {}
            }
        }
        for i in 0..3 { q.p[i] = q.p[i] * self.scale[i] + at[i]; q.v[i] *= self.scale[i] }
        // Paths and pictures are already measured the way this layer sees them.
        if let (true, Some(r)) = (e["name"] == "layerpath", &self.route) { q.p = add(q.p, r.at(way).0) }
        if e["name"] == "layerimage" && !self.spots.is_empty() { let n = (self.rand() * self.spots.len() as f32) as usize % self.spots.len(); q.p = add(q.p, self.spots[n]) }
        q.size *= self.scale[0].abs() * num(&self.over["size"], 1.); q.life *= num(&self.over["lifetime"], 1.); q.alpha *= num(&self.over["alpha"], 1.);
        if !self.over["colorn"].is_null() { q.color = vec3(&self.over["colorn"], 1.) }
        q
    }

    /// Operators that move a value from one number to another over a particle's life.
    fn ramp(&self, name: &str, at: f32) -> f32 { self.ops.iter().filter(|o| o["name"] == name).map(|o| mix(num(&o["startvalue"], 1.), num(&o["endvalue"], 0.), share(o, at))).product() }
    fn wave(&self, name: &str, q: &Particle, lo: f32, hi: f32) -> f32 {
        self.op(name).map_or(1., |o| {
            let r = |n: i32| dice(q.id as i32, 9, n, 79);
            let (w, start) = (mix(num(&o["frequencymin"], 0.), num(&o["frequencymax"], 10.), r(0)), mix(num(&o["phasemin"], 0.), num(&o["phasemax"], TAU), r(1)));
            mix(1., mix(num(&o["scalemin"], lo), num(&o["scalemax"], hi), (w * q.age + start).cos() * 0.5 + 0.5), strength(o, q.age / q.life.max(0.001)))
        })
    }
    pub fn size(&self, q: &Particle) -> f32 { q.size * q.now.2 * self.ramp("sizechange", q.age / q.life.max(0.001)) * self.wave("oscillatesize", q, 0.8, 1.2) }
    pub fn color(&self, q: &Particle) -> [f32; 4] {
        let at = q.age / q.life.max(0.001);
        let fade = self.op("alphafade").map_or(1., |f| { let (i, o) = (num(&f["fadeintime"], 0.5), num(&f["fadeouttime"], 0.5)); (if i > 0. { (at / i).min(1.) } else { 1. }) * (if o < 1. { ((1. - at) / (1. - o)).clamp(0., 1.) } else { 1. }) });
        let (c, bright) = (tinted(q, self.op("colorchange")), num(&self.over["brightness"], 1.));
        [c[0] * bright, c[1] * bright, c[2] * bright, q.alpha * q.now.1 * fade * self.ramp("alphachange", at) * self.wave("oscillatealpha", q, 0., 1.)]
    }
    /// Particles joined into ropes: one for each running copy, oldest particle first.
    pub fn ropes(&self) -> Vec<Vec<&Particle>> {
        let mut by: HashMap<u32, Vec<&Particle>> = HashMap::new();
        for q in &self.live { by.entry(q.burst).or_default().push(q) }
        let mut v: Vec<(u32, Vec<&Particle>)> = by.into_iter().collect();
        v.sort_by_key(|x| x.0); for x in &mut v { x.1.sort_by_key(|q| q.id) }
        v.into_iter().map(|x| x.1).collect()
    }
}
fn tinted(q: &Particle, o: Option<&Value>) -> V3 {
    let was = q.now.0.unwrap_or(q.color);
    let Some(o) = o else { return was };
    let (a, b, k) = (vec3(&o["startvalue"], 1.), vec3(&o["endvalue"], 0.), share(o, q.age / q.life.max(0.001)));
    std::array::from_fn(|i| was[i] * mix(a[i], b[i], k))
}

/// One place along a ribbon, with its full width and colour.
#[derive(Clone, Copy)]
pub struct Knot { pub at: [f32; 2], pub size: f32, pub color: [f32; 4] }
/// Rounds the corners of a line by adding `extra` places between every two.
pub fn smooth(k: &[Knot], extra: usize) -> Vec<Knot> {
    if k.len() < 2 { return k.to_vec() }
    let mut out = vec![];
    for i in 0..k.len() - 1 {
        let (a, b, c, d) = (k[i.saturating_sub(1)], k[i], k[i + 1], k[(i + 2).min(k.len() - 1)]);
        for n in 0..=extra {
            let t = n as f32 / (extra + 1) as f32;
            let at = std::array::from_fn(|j| 0.5 * (2. * b.at[j] + (c.at[j] - a.at[j]) * t + (2. * a.at[j] - 5. * b.at[j] + 4. * c.at[j] - d.at[j]) * t * t + (3. * b.at[j] - a.at[j] - 3. * c.at[j] + d.at[j]) * t * t * t));
            out.push(Knot { at, size: mix(b.size, c.size, t), color: std::array::from_fn(|j| mix(b.color[j], c.color[j], t)) });
        }
    }
    out.push(k[k.len() - 1]); out
}
/// The two edges of a ribbon at each knot.
pub fn edges(k: &[Knot]) -> Vec<[[f32; 2]; 2]> {
    (0..k.len()).map(|i| {
        let (a, b) = (k[i.saturating_sub(1)].at, k[(i + 1).min(k.len() - 1)].at);
        let (x, y) = (b[0] - a[0], b[1] - a[1]); let l = x.hypot(y).max(1e-6); let (nx, ny, p) = (-y / l * k[i].size / 2., x / l * k[i].size / 2., k[i].at);
        [[p[0] + nx, p[1] + ny], [p[0] - nx, p[1] - ny]]
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn one(rate: f32, now: i32, life: f32) -> Value { json!({ "maxcount": 50, "emitter": [{ "name": "boxrandom", "rate": rate, "instantaneous": now }], "initializer": [{ "name": "lifetimerandom", "min": life, "max": life }, { "name": "velocityrandom", "min": "100 0 0", "max": "100 0 0" }], "operator": [{ "name": "movement" }] }) }
    fn pair(when: When, copies: usize) -> System<()> {
        let mut s = System::new(&one(0., 1, 1.), Value::Null, (), When::Always, 1);
        let mut def = one(0., 3, 0.5); def["initializer"][1] = Value::Null;
        s.adopt(Child { lead: None, again: false, when, chance: 1., offset: [0., 7., 0.], system: System::new(&def, Value::Null, (), when, copies) }); s
    }
    fn run(s: &mut System<()>, secs: f32) { for _ in 0..(secs * 50.).round() as usize { s.step(0.02, None, [0.; 3]) } }
    #[test] fn particles_follow_and_leave_paths() {
        let path = json!({ "closed": false, "points": [{ "position": "0 0 0" }, { "position": "100 0 0" }, { "position": "100 100 0" }] });
        let r = Route::read(&path).unwrap(); assert!((r.long() - 200.).abs() < 0.01 && len(sub(r.at(0.75).0, [100., 50., 0.])) < 0.5);
        assert!(len(sub(r.near([50., 30., 0.], 0., 1.).0, [50., 0., 0.])) < 0.1 && len(sub(r.near([50., 30., 0.], 0.5, 1.).0, [100., 30., 0.])) < 0.1);
        assert!(Route::read(&json!({ "points": [{ "position": "0 0 0" }] })).is_none());
        assert!(lap(1.5, 1, false).0 == 1. && lap(1.5, 2, false).0 == 0.5 && lap(1.25, 3, false).0 == 0.75 && lap(1.5, 4, false).1 && lap(1.5, 0, true).0 == 0.5);
        let make = |ops: Value| { let def = json!({ "maxcount": 1, "emitter": [{ "name": "layerpath", "rate": 0, "instantaneous": 1, "end": 0 }], "initializer": [{ "name": "lifetimerandom", "min": 2, "max": 2 }], "operator": ops }); System::new(&def, Value::Null, (), When::Always, 1) };
        let mut s = make(json!([{ "name": "movementpath", "travelmode": 2 }]));
        s.step(0.01, None, [0.; 3]); assert!(s.live.is_empty(), "nothing before it is connected");
        s.tie(Some(r.clone()), vec![]); for _ in 0..101 { s.step(0.01, None, [0.; 3]) }
        assert!(s.live.len() == 1 && len(sub(s.live[0].p, [100., 0., 0.])) < 3., "{:?}", s.live[0].p);
        let mut s = make(json!([{ "name": "movement" }, { "name": "forcepath", "damping": 2 }])); s.tie(Some(r), vec![]); for _ in 0..60 { s.step(0.01, None, [0.; 3]) }
        assert!(s.live[0].p[0] > 20. && s.live[0].p[1].abs() < 5.);
        let def = json!({ "maxcount": 40, "emitter": [{ "name": "layerimage", "rate": 0, "instantaneous": 40 }], "initializer": [{ "name": "lifetimerandom", "min": 9, "max": 9 }] });
        let mut s = System::new(&def, Value::Null, (), When::Always, 1); s.tie(None, vec![[5., 0., 0.], [9., 1., 0.]]); s.step(0.01, None, [0.; 3]);
        assert!(s.live.len() == 40 && s.live.iter().all(|q| q.p == [5., 0., 0.] || q.p == [9., 1., 0.]));
    }
    #[test] fn a_death_sets_off_others_where_it_happened() {
        let mut s = pair(When::Dead, 20);
        run(&mut s, 0.9); assert!(s.live.len() == 1 && s.children[0].system.live.is_empty());
        run(&mut s, 0.2); let c = &s.children[0].system;
        assert!(s.live.is_empty() && c.live.len() == 3); assert!((c.live[0].p[0] - 100.).abs() < 4. && c.live[0].p[1] == 7.);
        run(&mut s, 1.); assert!(s.children[0].system.live.is_empty() && s.children[0].system.bursts.is_empty(), "finished copies make room for new ones");
    }
    #[test] fn a_birth_sets_off_others_and_followers_move_along() {
        let mut s = pair(When::Born, 20); run(&mut s, 0.4);
        assert!(s.children[0].system.live.iter().all(|q| q.p[0].abs() < 1e-3) && s.children[0].system.live.len() == 3);
        let mut s = pair(When::Alive, 20); run(&mut s, 0.4);
        assert!((s.children[0].system.live[0].p[0] - s.live[0].p[0]).abs() < 1e-2 && s.live[0].p[0] > 30.);
    }
    #[test] fn copies_and_counts_are_limited() {
        let mut s = System::new(&one(500., 0, 0.1), Value::Null, (), When::Always, 1);
        s.adopt(Child { lead: None, again: false, when: When::Born, chance: 1., offset: [0.; 3], system: System::new(&one(1000., 0, 5.), Value::Null, (), When::Born, 4) });
        run(&mut s, 3.); assert!(s.live.len() <= 50 && s.children[0].system.bursts.len() <= 4 && s.children[0].system.live.len() <= 200);
        let mut s = System::new(&one(1e9, 0, 5.), json!({ "count": 1e9 }), (), When::Always, 1); run(&mut s, 0.2); assert!(s.live.len() <= MOST);
    }
    #[test] fn settings_can_change_while_running() {
        let mut s = System::new(&one(10., 0, 100.), Value::Null, (), When::Always, 1);
        s.set("rate", &json!(0)); run(&mut s, 1.); assert!(s.live.is_empty());
        s.set("rate", &json!([2.0])); run(&mut s, 1.); assert!((18..=20).contains(&s.live.len()));
    }
    #[test] fn the_pointer_pushes_particles_away() {
        let def = json!({ "maxcount": 1, "controlpoint": [{ "id": 0 }, { "id": 1, "flags": 1 }], "emitter": [{ "name": "boxrandom", "rate": 0, "instantaneous": 1 }], "initializer": [{ "name": "lifetimerandom", "min": 9, "max": 9 }], "operator": [{ "name": "movement" }, { "name": "controlpointattract", "controlpoint": 1, "scale": -500, "threshold": 64 }] });
        let mut s = System::new(&def, Value::Null, (), When::Always, 1);
        run(&mut s, 0.5); assert_eq!(s.live[0].p, [0.; 3], "no pointer, no push");
        for _ in 0..10 { s.step(0.02, Some([10., 0., 0.]), [0.; 3]) } assert!(s.live[0].p[0] < -5.);
    }
    #[test] fn beams_reach_from_one_point_to_the_other() {
        let def = json!({ "controlpoint": [{ "id": 0 }, { "id": 1, "offset": "90 0 0" }], "emitter": [{ "name": "boxrandom", "rate": 0, "instantaneous": 10 }], "initializer": [{ "name": "lifetimerandom", "min": 9, "max": 9 }, { "name": "mapsequencebetweencontrolpoints", "count": 10 }], "renderer": [{ "name": "rope" }] });
        let mut s = System::new(&def, json!({ "controlpoint1": "180 0 0" }), (), When::Always, 1); run(&mut s, 0.1);
        let r = s.ropes(); assert!(r.len() == 1 && r[0].iter().enumerate().all(|(i, q)| (q.p[0] - 20. * i as f32).abs() < 1e-3));
    }
    fn falling(op: Value) -> System<()> {
        let def = json!({ "maxcount": 1, "emitter": [{ "name": "boxrandom", "rate": 0, "instantaneous": 1 }], "initializer": [{ "name": "lifetimerandom", "min": 9, "max": 9 }, { "name": "velocityrandom", "min": "20 -100 0", "max": "20 -100 0" }], "operator": [{ "name": "movement" }, op] });
        let mut s = System::new(&def, Value::Null, (), When::Always, 1); s.room = [200., 200.]; s
    }
    #[test] fn collisions_bounce_slide_stop_and_delete() {
        let floor = |how: &str| json!({ "name": "collisionplane", "distance": -50, "bouncefactor": 0.5, "collisionbehavior": how });
        let mut s = falling(floor("bounce")); run(&mut s, 0.7); assert!((s.live[0].v[1] - 50.).abs() < 1e-3 && s.live[0].p[1] > -50.);
        let mut s = falling(floor("slide")); run(&mut s, 1.); assert!(s.live[0].v[1].abs() < 1e-3 && s.live[0].v[0] == 20. && (s.live[0].p[1] + 50.).abs() < 0.1);
        let mut s = falling(floor("stop")); run(&mut s, 1.); assert!(s.live[0].v == [0.; 3]);
        let mut s = falling(floor("delete")); run(&mut s, 1.); assert!(s.live.is_empty());
        let mut s = falling(json!({ "name": "collisionsphere", "origin": "0 -100 0", "radius": 60, "collisionbehavior": "slide" })); run(&mut s, 3.);
        let p = s.live[0].p; assert!(p[0] > 0. && len(sub(p, [0., -100., 0.])) > 59.);
        let mut s = falling(json!({ "name": "collisionquad", "origin": "0 -40 0", "size": "100 100", "collisionbehavior": "slide" })); run(&mut s, 1.); assert!((s.live[0].p[1] + 40.).abs() < 0.1);
        let mut s = falling(json!({ "name": "collisionbounds" })); for _ in 0..200 { s.step(0.02, None, [100., 100., 0.]) } assert!(s.live[0].p[1] >= -100.1 && s.live[0].p[0] <= 100.1);
    }
    fn still(count: i32, points: Value, init: Value, op: Value) -> System<()> {
        System::new(&json!({ "maxcount": count, "controlpoint": points, "emitter": [{ "name": "boxrandom", "rate": 0, "instantaneous": count }], "initializer": [{ "name": "lifetimerandom", "min": 99, "max": 99 }, init], "operator": [{ "name": "movement" }, op] }), Value::Null, (), When::Always, 1)
    }
    #[test] fn particles_keep_their_distance_from_a_point() {
        let mut s = still(5, json!([]), json!({}), json!({ "name": "maintaindistancetocontrolpoint", "distance": 80 })); run(&mut s, 0.1);
        assert!(s.live.iter().all(|q| (len(q.p) - 80.).abs() < 1e-2));
        let mut s = still(5, json!([]), json!({}), json!({ "name": "maintaindistancetocontrolpoint", "distance": 80, "variablestrength": 5 })); run(&mut s, 0.1);
        assert!(s.live.iter().all(|q| len(q.p) > 5. && len(q.p) < 60.)); run(&mut s, 3.); assert!(s.live.iter().all(|q| (len(q.p) - 80.).abs() < 0.1));
    }
    #[test] fn beams_stretch_when_their_ends_move() {
        let mut s = still(5, json!([{ "id": 0 }, { "id": 1, "offset": "40 0 0" }]), json!({ "name": "mapsequencebetweencontrolpoints", "count": 5 }), json!({ "name": "maintaindistancebetweencontrolpoints" })); run(&mut s, 0.1);
        s.set("controlpoint1", &json!("0 80 0")); run(&mut s, 0.1);
        assert!(s.live.iter().enumerate().all(|(i, q)| q.p[0].abs() < 1e-2 && (q.p[1] - 20. * i as f32).abs() < 1e-2));
    }
    #[test] fn particles_can_carry_the_points_of_a_nested_system() {
        let mut s = System::new(&one(0., 1, 9.), Value::Null, (), When::Always, 1);
        let c = still(3, json!([]), json!({ "name": "mapsequencebetweencontrolpoints", "count": 3 }), json!({ "name": "maintaindistancebetweencontrolpoints" }));
        s.adopt(Child { lead: Some(1), again: false, when: When::Always, chance: 1., offset: [0.; 3], system: c });
        for _ in 0..50 { s.step(0.02, None, [300., 40., 0.]) }
        let (head, beam) = (s.live[0].p[0], &s.children[0].system.live);
        assert!(head > 90. && beam[0].p[0].abs() < 1e-2 && (beam[1].p[0] - head / 2.).abs() < 0.1 && (beam[2].p[0] - head).abs() < 0.1);
    }
    #[test] fn emitters_can_take_turns() {
        let def = |most: i32| json!({ "maxcount": 500, "emitter": [{ "name": "boxrandom", "rate": 100, "flags": 4, "minperiodicduration": 0.5, "maxperiodicduration": 0.5, "minperiodicdelay": 1, "maxperiodicdelay": 1, "maxtoemitperperiod": most }], "initializer": [{ "name": "lifetimerandom", "min": 99, "max": 99 }] });
        let mut s = System::new(&def(0), Value::Null, (), When::Always, 1); run(&mut s, 0.7); let n = s.live.len(); assert!((45..=55).contains(&n), "{n}");
        run(&mut s, 0.6); assert_eq!(s.live.len(), n); run(&mut s, 0.6); assert!(s.live.len() > n + 20);
        let mut s = System::new(&def(8), Value::Null, (), When::Always, 1);
        s.adopt(Child { lead: None, again: true, when: When::Always, chance: 1., offset: [0.; 3], system: System::new(&one(0., 1, 99.), Value::Null, (), When::Always, 1) });
        run(&mut s, 1.3); assert!(s.live.len() == 8 && s.children[0].system.live.len() == 1); run(&mut s, 0.6); assert!(s.live.len() == 16 && s.children[0].system.live.len() == 2);
    }
    #[test] fn lines_can_start_over_each_period() {
        let def = |flags: i32| json!({ "maxcount": 99, "controlpoint": [{ "id": 0 }, { "id": 1, "offset": "70 0 0" }], "emitter": [{ "name": "boxrandom", "rate": 100, "flags": 4, "minperiodicduration": 0.2, "maxperiodicduration": 0.2, "minperiodicdelay": 0.2, "maxperiodicdelay": 0.2, "maxtoemitperperiod": 5 }], "initializer": [{ "name": "lifetimerandom", "min": 99, "max": 99 }, { "name": "mapsequencebetweencontrolpoints", "count": 8, "flags": flags }] });
        let sixth = |flags: i32| { let mut s = System::new(&def(flags), Value::Null, (), When::Always, 1); run(&mut s, 0.6); s.live[5].p[0] };
        assert!(sixth(16).abs() < 1e-3 && (sixth(0) - 50.).abs() < 1e-3);
    }
    #[test] fn new_particles_can_take_a_points_speed() {
        let def = json!({ "controlpoint": [{ "id": 0 }, { "id": 1, "flags": 1 }], "emitter": [{ "name": "boxrandom", "rate": 50 }], "initializer": [{ "name": "lifetimerandom", "min": 9, "max": 9 }, { "name": "inheritcontrolpointvelocity", "controlpoint": 1, "min": 0.5, "max": 0.5 }] });
        let mut s = System::new(&def, Value::Null, (), When::Always, 1); for i in 0..10 { s.step(0.02, Some([i as f32 * 2., 0., 0.]), [0.; 3]) }
        assert!((s.live.last().unwrap().v[0] - 50.).abs() < 0.1);
    }
    #[test] fn remapping_does_not_pile_up() {
        let mut s = falling(json!({ "name": "remapvalue", "input": "distancetocontrolpoint", "inputrangemax": 1e6, "output": "opacity", "outputrangemin": 0.5 })); run(&mut s, 2.); assert!((s.color(&s.live[0])[3] - 0.5).abs() < 0.01);
        let mut s = falling(json!({ "name": "remapvalue", "operation": "remap", "output": "velocity", "outputrangemin": "0 -7 0", "outputrangemax": "0 -7 0" })); run(&mut s, 0.2); assert_eq!(s.live[0].v, [0., -7., 0.]);
    }
    #[test] fn odd_settings_stay_finite() {
        let ops: Vec<Value> = ["movement", "turbulence", "vortex", "vortex_v2", "capvelocity", "oscillateposition", "oscillatealpha", "oscillatesize", "controlpointattract", "angularmovement", "boids", "collisionplane", "collisionsphere", "collisionquad", "collisionbounds", "remapvalue", "reducemovementnearcontrolpoint", "maintaindistancetocontrolpoint", "maintaindistancebetweencontrolpoints"].iter().map(|n| json!({ "name": n, "controlpoint": 99, "blendinstart": 0.5, "blendinend": 0.5 })).collect();
        let init: Vec<Value> = ["lifetimerandom", "sizerandom", "hsvcolorrandom", "colorlist", "turbulentvelocityrandom", "positionoffsetrandom", "mapsequencebetweencontrolpoints", "mapsequencearoundcontrolpoint", "remapinitialvalue", "inheritcontrolpointvelocity"].iter().map(|n| json!({ "name": n })).collect();
        let mut s = System::new(&json!({ "emitter": [{ "name": "sphererandom", "directions": "1 1 1", "rate": 50, "speedmax": 5 }], "initializer": init, "operator": ops, "renderer": [{ "name": "ropetrail" }] }), Value::Null, (), When::Always, 1);
        run(&mut s, 2.); assert!(!s.live.is_empty());
        for q in &s.live { assert!(q.p.iter().chain(&s.color(q)).all(|x| x.is_finite()) && s.size(q).is_finite()) }
    }
    #[test] fn ribbons_have_their_full_width() {
        let k: Vec<Knot> = [[0., 0.], [10., 0.], [20., 0.]].map(|at| Knot { at, size: 4., color: [1.; 4] }).to_vec();
        let s = smooth(&k, 3); assert!(s.len() == 9 && (s[4].at[0] - 10.).abs() < 1e-4);
        assert!(edges(&s).iter().all(|e| (e[0][1] - 2.).abs() < 1e-4 && (e[1][1] + 2.).abs() < 1e-4));
    }
}
