//! Puppets: a flat mesh over a picture, bent by bones that follow recorded movements.
//! 3D models use the same skeleton.
use super::model::{self, Mat};
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;

/// Position, angles and scale of one bone relative to its parent.
type Key = [f32; 9];
struct Bone { parent: Option<usize>, rest: Key, /** Takes a point from the resting picture into the bone's own space. */ back: Mat }
struct Movement { id: i64, fps: f32, length: usize, mode: String, /** Keys per bone, one more than `length`. */ keys: Vec<Vec<Key>> }
pub struct Vertex { pub at: [f32; 2], pub uv: [f32; 2], bones: [u32; 4], weights: [f32; 4] }
/// A movement being played, as set up in the scene.
struct Play { movement: usize, rate: f32, blend: f32, additive: bool }
pub struct Skeleton { bones: Vec<Bone>, movements: Vec<Movement>, plays: Vec<Play> }
pub struct Puppet { pub vertices: Vec<Vertex>, pub indices: Vec<u16>, skeleton: Skeleton }

pub struct Bytes<'a> { pub b: &'a [u8], pub at: usize }
impl Bytes<'_> {
    pub fn take(&mut self, n: usize) -> Result<&[u8]> { let s = self.b.get(self.at..self.at.checked_add(n).context("too long")?).context("The puppet file ends early")?; self.at += n; Ok(s) }
    pub fn u32(&mut self) -> Result<u32> { Ok(u32::from_le_bytes(self.take(4)?.try_into()?)) }
    pub fn f32(&mut self) -> Result<f32> { Ok(f32::from_bits(self.u32()?)) }
    pub fn text(&mut self) -> Result<String> { let n = self.b.get(self.at..).and_then(|b| b.iter().position(|c| *c == 0)).context("Unfinished text in the puppet file")?; let s = String::from_utf8_lossy(self.take(n)?).into(); self.at += 1; Ok(s) }
    fn peek(&self, at: usize) -> Option<u32> { Some(u32::from_le_bytes(self.b.get(at..at + 4)?.try_into().ok()?)) }
    /// Moves just past a section's nine-byte name, such as "MDLS0003".
    fn section(&mut self, name: &[u8; 4]) -> bool {
        match self.b.get(self.at..).and_then(|b| b.windows(9).position(|w| w.starts_with(name) && w[4..8].iter().all(u8::is_ascii_digit) && w[8] == 0)) { Some(p) => { self.at += p + 9; true } None => false }
    }
}

/// Bytes per vertex for each combination of contents.
fn stride(flags: u32) -> usize { 12 + [(2, 12), (4, 16), (0x80_0000, 16), (0x100_0000, 16), (8, 8)].iter().map(|(f, n)| if flags & f != 0 { *n } else { 0 }).sum::<usize>() }

pub struct Found { pub at: usize, pub step: usize, pub count: usize, /** Size of the triangle list, in bytes. */ pub faces: usize, pub flags: u32, /** Bytes per triangle corner. */ pub wide: usize }
/// The gap before a mesh grew between versions, so take the first place where everything fits together.
pub fn find_mesh(data: &[u8], start: usize, flags: u32, need: u32) -> Result<Found> {
    let r = Bytes { b: data, at: 0 };
    (0..64).step_by(4).find_map(|gap| {
        let at = start + gap;
        let size = r.peek(at)? as usize;
        [r.peek(at.checked_sub(4)?), Some(flags)].into_iter().flatten().filter(|f| f & need == need && *f < 0x1000_0000).find_map(|f| {
            let step = stride(f);
            if size == 0 || size % step != 0 { return None }
            let (count, wide) = (size / step, if size / step > 65536 { 4 } else { 2 });
            let faces = r.peek((at + 4).checked_add(size)?)? as usize;
            let body = data.get(at + 8 + size..(at + 8 + size).checked_add(faces)?)?;
            (faces > 0 && faces % (3 * wide) == 0 && body.chunks_exact(wide).all(|i| i.iter().rev().fold(0usize, |n, b| n << 8 | *b as usize) < count)).then_some(Found { at: at + 4, step, count, faces, flags: f, wide })
        })
    }).context("No mesh was found in the file")
}

impl Puppet {
    pub fn read(data: &[u8], layers: &[Value]) -> Result<Self> {
        ensure!(data.starts_with(b"MDLV"), "This is not a puppet file");
        let mut r = Bytes { b: data, at: 9 };
        let flags = r.u32()?; r.take(8)?; r.text()?;
        let Found { at, step, count, faces, .. } = find_mesh(data, r.at, flags, 0x180_0008)?;
        let mut vertices = Vec::with_capacity(count);
        for i in 0..count {
            r.at = at + i * step;
            let p = [r.f32()?, r.f32()?];
            r.at = at + (i + 1) * step - 40;
            let bones = [r.u32()?, r.u32()?, r.u32()?, r.u32()?];
            let weights = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
            vertices.push(Vertex { at: p, uv: [r.f32()?, r.f32()?], bones, weights });
        }
        r.at = at + count * step + 4;
        ensure!(count <= 65536, "This puppet is too detailed");
        let indices = r.take(faces)?.chunks_exact(2).map(|i| u16::from_le_bytes([i[0], i[1]])).collect();
        Ok(Puppet { vertices, indices, skeleton: Skeleton::read(data, r.at, layers)? })
    }

    /// Where every corner of the mesh is at this moment, in pixels from the picture's centre with y up.
    pub fn pose(&self, time: f32) -> Vec<[f32; 2]> {
        let skin = self.skeleton.skin(time);
        self.vertices.iter().map(|v| { let m = blend(&skin, v.bones, v.weights); [m[0] * v.at[0] + m[4] * v.at[1] + m[12], m[1] * v.at[0] + m[5] * v.at[1] + m[13]] }).collect()
    }
}

/// The movement of one corner that follows up to four bones.
pub fn blend(skin: &[Mat], bones: [u32; 4], weights: [f32; 4]) -> Mat {
    let (mut o, mut total) = ([0f32; 16], 0.);
    for (b, w) in bones.iter().zip(weights) { let Some(m) = skin.get(*b as usize).filter(|_| w > 0.) else { continue }; for i in 0..16 { o[i] += m[i] * w } total += w; }
    if total > 0. { o.map(|v| v / total) } else { model::place([0.; 3], [0.; 3], [1.; 3]) }
}

impl Skeleton {
    /// Looks for bones and movements after `from`; files without any give an empty skeleton.
    pub fn read(data: &[u8], from: usize, layers: &[Value]) -> Result<Self> {
        let mut r = Bytes { b: data, at: from };
        let (mut bones, mut movements): (Vec<Bone>, Vec<Movement>) = (vec![], vec![]);
        if r.section(b"MDLS") {
            r.u32()?;
            let n = r.u32()? as usize & 0xffff;
            let mut worlds: Vec<Mat> = vec![];
            for i in 0..n {
                r.text()?; r.u32()?;
                let parent = Some(r.u32()? as usize).filter(|p| *p < i);
                if r.u32()? != 64 { bail!("Unknown bone layout in the puppet file") }
                let mut m = [0f32; 16]; for v in &mut m { *v = r.f32()? }
                r.text()?;
                let world = parent.map_or(m, |p| model::mul(&worlds[p], &m));
                worlds.push(world);
                bones.push(Bone { parent, rest: rest(&m), back: model::undo(&world) });
            }
        }
        if r.section(b"MDLA") {
            let end = (r.u32()? as usize).min(data.len());
            let n = r.u32()?;
            for _ in 0..n.min(256) {
                // Newer versions put extra data between movements; skip ahead to the next one.
                let Some(m) = (r.at..end.min(r.at.saturating_add(65536))).find_map(|at| { let mut t = Bytes { b: &data[..end], at }; Self::movement(&mut t, bones.len()).ok().map(|m| (m, t.at)) }) else { break };
                movements.push(m.0); r.at = m.1;
            }
        }
        let number = |v: &Value, d: f32| v.as_f64().map_or(d, |v| v as f32);
        let plays = layers.iter().filter(|l| l["visible"] != false).filter_map(|l| Some(Play { movement: movements.iter().position(|m| Some(m.id) == l["animation"].as_i64())?, rate: number(&l["rate"], 1.), blend: number(&l["blend"], 1.), additive: l["additive"] == true })).collect();
        Ok(Skeleton { bones, movements, plays })
    }

    fn movement(r: &mut Bytes, bones: usize) -> Result<Movement> {
        let (id, zero) = (r.u32()? as i64, r.u32()?);
        ensure!(zero == 0 && id > 0, "not a movement");
        r.text()?;
        let mode = r.text()?;
        ensure!(["loop", "mirror", "single"].contains(&mode.as_str()), "not a movement");
        let (fps, length, _, n) = (r.f32()?, r.u32()? as usize, r.u32()?, r.u32()? as usize);
        ensure!(fps > 0. && fps < 1000. && n == bones && length < 1_000_000, "not a movement");
        let mut keys = vec![];
        for _ in 0..n {
            r.u32()?;
            let size = r.u32()? as usize;
            ensure!(size == (length + 1) * 36, "not a movement");
            keys.push(r.take(size)?.chunks_exact(36).map(|k| std::array::from_fn(|i| f32::from_le_bytes([k[i * 4], k[i * 4 + 1], k[i * 4 + 2], k[i * 4 + 3]]))).collect());
        }
        Ok(Movement { id, fps, length, mode, keys })
    }

    pub fn moves(&self) -> bool { !self.plays.is_empty() }
    /// How far each bone has carried its part of the mesh from the resting position.
    pub fn skin(&self, time: f32) -> Vec<Mat> {
        let mut now: Vec<Key> = self.bones.iter().map(|b| b.rest).collect();
        for p in &self.plays {
            let m = &self.movements[p.movement];
            let len = (m.length as f32).max(1.);
            let mut f = time * m.fps * p.rate;
            f = match m.mode.as_str() { "single" => f.clamp(0., len), "mirror" => { let f = f.rem_euclid(len * 2.); if f > len { 2. * len - f } else { f } } _ => f.rem_euclid(len) };
            for (i, k) in now.iter_mut().enumerate() {
                let (a, b) = (&m.keys[i][(f as usize).min(m.length)], &m.keys[i][(f as usize + 1).min(m.length)]);
                for j in 0..9 {
                    // Angles take the short way round.
                    let mut d = b[j] - a[j];
                    if (3..6).contains(&j) { d = (d + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI }
                    let v = a[j] + d * f.fract();
                    if p.additive { k[j] += (v - self.bones[i].rest[j]) * p.blend } else { k[j] += (v - k[j]) * p.blend }
                }
            }
        }
        let mut worlds: Vec<Mat> = Vec::with_capacity(now.len());
        for (b, k) in self.bones.iter().zip(&now) { let own = model::place([k[0], k[1], k[2]], [k[3], k[4], k[5]], [k[6], k[7], k[8]]); worlds.push(b.parent.map_or(own, |p| model::mul(&worlds[p], &own))) }
        worlds.iter().zip(&self.bones).map(|(w, b)| model::mul(w, &b.back)).collect()
    }
}
/// Takes a matrix apart into position, angles and scale.
fn rest(m: &Mat) -> Key {
    let long = |i: usize| (m[i] * m[i] + m[i + 1] * m[i + 1] + m[i + 2] * m[i + 2]).sqrt().max(1e-9);
    let k = [long(0), long(4), long(8)];
    [m[12], m[13], m[14], (m[6] / k[1]).atan2(m[10] / k[2]), (-m[2] / k[0]).clamp(-1., 1.).asin(), m[1].atan2(m[0]), k[0], k[1], k[2]]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    /// One triangle on two bones; the second bone turns a quarter over ten frames.
    fn sample() -> Vec<u8> {
        let mut b = b"MDLV0013\0".to_vec();
        fn int(b: &mut Vec<u8>, v: &[u32]) { for v in v { b.extend(v.to_le_bytes()) } }
        fn real(b: &mut Vec<u8>, v: &[f32]) { for v in v { b.extend(v.to_le_bytes()) } }
        int(&mut b, &[0x180_0009, 1, 1]); b.extend(b"m.json\0"); int(&mut b, &[0, 3 * 52]);
        for (x, y, bone) in [(0f32, 0f32, 0u32), (10., 0., 1), (20., 0., 1)] { real(&mut b, &[x, y, 0.]); int(&mut b, &[bone, 0, 0, 0]); real(&mut b, &[1., 0., 0., 0., 0.5, 0.5]); }
        int(&mut b, &[6]); for i in [0u16, 1, 2] { b.extend(i.to_le_bytes()) }
        b.extend(b"MDLS0001\0"); int(&mut b, &[0, 2]);
        for (parent, x) in [(u32::MAX, 0f32), (0, 10.)] { b.push(0); int(&mut b, &[1, parent, 64]); real(&mut b, &[1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., x, 0., 0., 1.]); b.push(0); }
        b.extend(b"MDLA0001\0"); let end = b.len(); int(&mut b, &[0, 1, 7, 0]); b.extend(b"turn\0single\0"); real(&mut b, &[10.]); int(&mut b, &[10, 0, 2]);
        for bone in 0..2 { int(&mut b, &[0, 11 * 36]); for f in 0..11 { real(&mut b, &[bone as f32 * 10., 0., 0., 0., 0., bone as f32 * f as f32 / 10. * std::f32::consts::FRAC_PI_2, 1., 1., 1.]) } }
        let len = b.len() as u32; b[end..end + 4].copy_from_slice(&len.to_le_bytes());
        b
    }
    fn near(a: [f32; 2], b: [f32; 2]) -> bool { (a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01 }
    #[test] fn bends_with_its_bones() {
        let p = Puppet::read(&sample(), &[json!({ "animation": 7, "rate": 1.0, "blend": 1.0, "visible": true })]).unwrap();
        let (start, half, end) = (p.pose(0.), p.pose(0.5), p.pose(5.));
        assert!(near(start[2], [20., 0.]) && near(end[0], [0., 0.]) && near(end[1], [10., 0.]) && near(end[2], [10., 10.]), "{end:?}");
        assert!(near(half[2], [10. + 50f32.sqrt(), 50f32.sqrt()]), "{half:?}");
        let still = Puppet::read(&sample(), &[]).unwrap();
        assert!(near(still.pose(5.)[2], [20., 0.]));
    }
    #[test] fn rejects_damaged_files() {
        let b = sample();
        assert!(Puppet::read(b"nope", &[]).is_err());
        for n in (0..b.len()).step_by(7) { let _ = Puppet::read(&b[..n], &[]); }
        assert!(Puppet::read(&b[..60], &[]).is_err());
    }
}
