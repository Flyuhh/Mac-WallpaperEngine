//! 3D models: the meshes in a model file, and the small amount of matrix maths needed to place them.
use super::puppet::{blend, find_mesh, Bytes, Skeleton};
use anyhow::{ensure, Result};

pub type Mat = [f32; 16];
/// Position, normal, tangent (with its handedness) and picture coordinates of every corner.
pub const FLOATS: usize = 12;
pub struct Mesh { pub material: String, pub vertices: Vec<f32>, pub indices: Vec<u32>, /** The bones each corner follows, for models that move. */ pub follows: Vec<([u32; 4], [f32; 4])> }
impl Mesh {
    /// The corners at this moment.
    pub fn pose(&self, skin: &[Mat]) -> Vec<f32> {
        let mut out = self.vertices.clone();
        for (v, (bones, weights)) in out.chunks_exact_mut(FLOATS).zip(&self.follows) {
            let m = blend(skin, *bones, *weights);
            let turn = |p: &[f32]| -> [f32; 3] { std::array::from_fn(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2]) };
            let (p, n, t) = (turn(&v[..3]), turn(&v[3..6]), turn(&v[6..9]));
            for i in 0..3 { v[i] = p[i] + m[12 + i]; v[3 + i] = n[i]; v[6 + i] = t[i]; }
        }
        out
    }
}

pub fn read(data: &[u8], layers: &[serde_json::Value]) -> Result<(Vec<Mesh>, Skeleton)> {
    ensure!(data.starts_with(b"MDLV"), "This is not a model file");
    let mut r = Bytes { b: data, at: 9 };
    let flags = r.u32()?; r.u32()?;
    let count = r.u32()?.clamp(1, 1024);
    let mut out = vec![];
    for i in 0..count {
        // Later meshes follow after a gap that differs between versions; each starts with its material's name.
        if i > 0 { let Some(p) = data.get(r.at..).and_then(|b| b.windows(10).position(|w| w == b"materials/")) else { break }; r.at += p }
        let material = r.text()?;
        let m = find_mesh(data, r.at, flags, 8)?;
        let has = |f: u32| m.flags & f != 0;
        let (mut vertices, mut follows) = (Vec::with_capacity(m.count * FLOATS), vec![]);
        let bends = has(0x80_0000) && has(0x100_0000);
        for v in 0..m.count {
            r.at = m.at + v * m.step;
            for _ in 0..3 { vertices.push(r.f32()?) }
            for (flag, rest) in [(2, &[0f32, 0., 1.][..]), (4, &[1., 0., 0., 1.][..])] { for d in rest { vertices.push(if has(flag) { r.f32()? } else { *d }) } }
            if bends { r.at = m.at + (v + 1) * m.step - 40; follows.push(([r.u32()?, r.u32()?, r.u32()?, r.u32()?], [r.f32()?, r.f32()?, r.f32()?, r.f32()?])) }
            r.at = m.at + (v + 1) * m.step - 8;
            for _ in 0..2 { vertices.push(r.f32()?) }
        }
        r.at = m.at + m.count * m.step + 4;
        let indices = r.take(m.faces)?.chunks_exact(m.wide).map(|i| i.iter().rev().fold(0u32, |n, b| n << 8 | *b as u32)).collect();
        out.push(Mesh { material, vertices, indices, follows });
    }
    let skeleton = Skeleton::read(data, r.at, layers)?;
    Ok((out, skeleton))
}

pub fn mul(a: &Mat, b: &Mat) -> Mat { let mut o = [0.; 16]; for c in 0..4 { for r in 0..4 { o[c * 4 + r] = (0..4).map(|k| a[k * 4 + r] * b[c * 4 + k]).sum(); } } o }
/// Scale, then turn about x, y and z, then move.
pub fn place(at: [f32; 3], turn: [f32; 3], k: [f32; 3]) -> Mat {
    let ([d, e, f], [a, b, c]) = (turn.map(f32::sin), turn.map(f32::cos));
    [b * c * k[0], b * f * k[0], -e * k[0], 0., (d * e * c - a * f) * k[1], (d * e * f + a * c) * k[1], d * b * k[1], 0., (a * e * c + d * f) * k[2], (a * e * f - d * c) * k[2], a * b * k[2], 0., at[0], at[1], at[2], 1.]
}
/// The opposite of a move, turn and scale; nothing can undo a flattened one, so that gives no change.
pub fn undo(m: &Mat) -> Mat {
    let (x, y, z) = ([m[0], m[1], m[2]], [m[4], m[5], m[6]], [m[8], m[9], m[10]]);
    let d = dot(x, cross(y, z));
    if d.abs() < 1e-12 { return place([0.; 3], [0.; 3], [1.; 3]) }
    let r = [cross(y, z), cross(z, x), cross(x, y)].map(|v| v.map(|n| n / d));
    let at = [m[12], m[13], m[14]];
    [r[0][0], r[1][0], r[2][0], 0., r[0][1], r[1][1], r[2][1], 0., r[0][2], r[1][2], r[2][2], 0., -dot(r[0], at), -dot(r[1], at), -dot(r[2], at), 1.]
}
/// Undoes any matrix, a camera's lens included.
pub fn invert(m: &Mat) -> Mat {
    let mut a: [[f64; 8]; 4] = std::array::from_fn(|r| std::array::from_fn(|c| if c < 4 { m[c * 4 + r] as f64 } else { (c - 4 == r) as u8 as f64 }));
    for i in 0..4 {
        let top = (i..4).max_by(|x, y| a[*x][i].abs().total_cmp(&a[*y][i].abs())).unwrap(); a.swap(i, top);
        let k = a[i][i]; if k == 0. { return *m }
        for c in 0..8 { a[i][c] /= k }
        for r in 0..4 { if r != i { let k = a[r][i]; for c in 0..8 { a[r][c] -= k * a[i][c] } } }
    }
    std::array::from_fn(|i| a[i % 4][4 + i / 4] as f32)
}
fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] { std::array::from_fn(|i| a[i] - b[i]) }
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 { (0..3).map(|i| a[i] * b[i]).sum() }
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
pub fn unit(v: [f32; 3]) -> [f32; 3] { let n = dot(v, v).sqrt(); if n > 1e-9 { v.map(|x| x / n) } else { [0., 0., -1.] } }

/// What the scene is seen through. Output rows run top to bottom, so y is flipped.
#[derive(Clone)]
pub struct Camera { pub eye: [f32; 3], pub view: Mat, /** False for flat scenes measured in pixels. */ pub deep: bool }
impl Camera {
    pub fn flat(w: f32, h: f32) -> Self { Camera { eye: [w / 2., h / 2., 10000.], view: [2. / w, 0., 0., 0., 0., -2. / h, 0., 0., 0., 0., -1e-4, 0., -1., 1., 0., 1.], deep: false } }
    pub fn deep(eye: [f32; 3], center: [f32; 3], up: [f32; 3], fov: f32, wide: f32, near: f32, far: f32) -> Self {
        let back = unit(sub(eye, center));
        let side = unit(cross(if cross(up, back).iter().all(|v| v.abs() < 1e-6) { [0., 0., 1.] } else { up }, back));
        let over = cross(back, side);
        let look = [side[0], over[0], back[0], 0., side[1], over[1], back[1], 0., side[2], over[2], back[2], 0., -dot(side, eye), -dot(over, eye), -dot(back, eye), 1.];
        let f = 1. / (fov.clamp(1., 170.).to_radians() / 2.).tan();
        let near = near.max(1e-3); let far = far.max(near * 2.);
        let lens = [f / wide, 0., 0., 0., 0., -f, 0., 0., 0., 0., (far + near) / (near - far), -1., 0., 0., 2. * far * near / (near - far), 0.];
        Camera { eye, view: mul(&lens, &look), deep: true }
    }
}

/// The six views, each a quarter turn wide, that together see everything around a point.
pub fn around(eye: [f32; 3], reach: f32) -> [Mat; 6] {
    [([1., 0., 0.], [0., 1., 0.]), ([-1., 0., 0.], [0., 1., 0.]), ([0., 1., 0.], [0., 0., 1.]), ([0., -1., 0.], [0., 0., 1.]), ([0., 0., 1.], [0., 1., 0.]), ([0., 0., -1.], [0., 1., 0.])]
        .map(|(to, up): ([f32; 3], _)| Camera::deep(eye, std::array::from_fn(|i| eye[i] + to[i]), up, 90., 1., reach * 0.002, reach).view)
}
/// A view with no perspective that covers a ball from one direction.
pub fn from_afar(mid: [f32; 3], size: f32, aim: [f32; 3]) -> Mat {
    let c = Camera::deep(mid, std::array::from_fn(|i| mid[i] + aim[i]), [0., 1., 0.], 90., 1., 0.1, 1.).view;
    // Undo the lens to keep only the turn: its first two rows are already unscaled at 90 degrees.
    let k = 1. / size.max(1e-6);
    let mut o = [0f32; 16];
    for i in 0..3 { o[i * 4] = c[i * 4] * k; o[i * 4 + 1] = c[i * 4 + 1] * k; o[i * 4 + 2] = aim[i] * k; }
    for r in 0..3 { o[12 + r] = -(0..3).map(|i| o[i * 4 + r] * mid[i]).sum::<f32>(); }
    o[15] = 1.;
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    fn seen(m: &Mat, p: [f32; 3]) -> [f32; 3] { let v: [f32; 4] = std::array::from_fn(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r]); [v[0] / v[3], v[1] / v[3], v[2] / v[3]] }
    #[test] fn cameras_agree_on_up_and_near() {
        for (c, mid) in [(Camera::flat(100., 50.), [50., 25., 0.]), (Camera::deep([0., 0., 5.], [0.; 3], [0., 1., 0.], 50., 2., 0.1, 100.), [0.; 3])] {
            let at = seen(&c.view, mid);
            assert!(at[0].abs() < 1e-5 && at[1].abs() < 1e-5);
            assert!(seen(&c.view, [mid[0], mid[1] + 1., 0.])[1] < 0., "up is towards the first row");
            assert!(seen(&c.view, [mid[0] + 1., mid[1], 0.])[0] > 0.);
            assert!(seen(&c.view, [mid[0], mid[1], 1.])[2] < at[2], "closer things have less depth");
        }
    }
    #[test] fn inverted_lenses_cancel_out() {
        for c in [Camera::flat(1920., 1080.), Camera::deep([3., 80., 800.], [0.; 3], [0., 1., 0.], 50., 1.7, 1., 10000.)] {
            let p = mul(&invert(&c.view), &c.view);
            for i in 0..16 { assert!((p[i] - (i % 5 == 0) as u8 as f32).abs() < 1e-2, "{p:?}") }
        }
    }
    #[test] fn shadow_views_look_the_right_way() {
        let ways = [[1f32, 0., 0.], [-1., 0., 0.], [0., 1., 0.], [0., -1., 0.], [0., 0., 1.], [0., 0., -1.]];
        for (v, to) in around([5., 6., 7.], 100.).iter().zip(ways) {
            let p = |d: f32| seen(v, std::array::from_fn(|i| [5., 6., 7.][i] + to[i] * d));
            assert!(p(20.)[0].abs() < 1e-4 && p(20.)[1].abs() < 1e-4 && p(20.)[2] < p(60.)[2] && p(60.)[2] < 1.);
        }
        let v = from_afar([1., 2., 3.], 10., unit([1., -1., 0.]));
        let mid = seen(&v, [1., 2., 3.]);
        assert!(mid.iter().all(|x| x.abs() < 1e-5));
        assert!(seen(&v, [2., 1., 3.])[2] > 0.01, "farther along the light has more depth");
        assert!((seen(&v, [1., 2., 13.])[0].abs() - 1.).abs() < 1e-4);
    }
    #[test] fn undoes_any_placement() {
        let m = place([3., -2., 5.], [0.3, -0.8, 1.2], [2., 0.5, 3.]);
        let one = mul(&m, &undo(&m));
        for (i, v) in one.iter().enumerate() { assert!((v - if i % 5 == 0 { 1. } else { 0. }).abs() < 1e-5, "{one:?}") }
    }
    /// One triangle on one bone that turns a quarter about x over ten frames.
    #[test] fn moves_with_its_bones() {
        let mut b = b"MDLV0023\0".to_vec();
        fn int(b: &mut Vec<u8>, v: &[u32]) { for v in v { b.extend(v.to_le_bytes()) } }
        fn real(b: &mut Vec<u8>, v: &[f32]) { for v in v { b.extend(v.to_le_bytes()) } }
        let still = place([0., 1., 0.], [0.; 3], [1.; 3]);
        int(&mut b, &[0x180_000f, 1, 1]); b.extend(b"materials/m.json\0"); int(&mut b, &[0, 0, 0, 0, 0, 0, 0, 0x180_000f, 3 * 80]);
        for y in [1f32, 2., 3.] { real(&mut b, &[0., y, 0., 0., 1., 0., 1., 0., 0., 1.]); int(&mut b, &[0; 4]); real(&mut b, &[1., 0., 0., 0., 0.5, 0.5]); }
        int(&mut b, &[6]); for i in [0u16, 1, 2] { b.extend(i.to_le_bytes()) }
        b.extend(b"MDLS0003\0"); int(&mut b, &[0, 1]); b.push(0); int(&mut b, &[1, u32::MAX, 64]); real(&mut b, &still); b.push(0);
        b.extend(b"MDLA0006\0"); let end = b.len(); int(&mut b, &[0, 1, 9, 0]); b.extend(b"nod\0single\0"); real(&mut b, &[10.]); int(&mut b, &[10, 0, 1, 0, 11 * 36]);
        for f in 0..11 { real(&mut b, &[0., 1., 0., f as f32 / 10. * std::f32::consts::FRAC_PI_2, 0., 0., 1., 1., 1.]) }
        let len = b.len() as u32; b[end..end + 4].copy_from_slice(&len.to_le_bytes());
        let (m, bones) = read(&b, &[serde_json::json!({ "animation": 9 })]).unwrap();
        assert!(bones.moves());
        let (first, last) = (m[0].pose(&bones.skin(0.)), m[0].pose(&bones.skin(9.)));
        let near = |a: &[f32], b: [f32; 6]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4);
        assert!(near(&first[24..], [0., 3., 0., 0., 1., 0.]), "{first:?}");
        assert!(near(&last[24..], [0., 1., 2., 0., 0., 1.]), "{last:?}");
    }
    #[test] fn reads_every_mesh() {
        let mut b = b"MDLV0023\0".to_vec();
        for v in [0x0fu32, 1, 2] { b.extend(v.to_le_bytes()) }
        for n in 0..2 {
            b.extend(format!("materials/{n}.json\0").bytes()); b.extend([0u8; 28]); b.extend(0x0fu32.to_le_bytes()); b.extend((3 * 48u32).to_le_bytes());
            for v in 0..3 { for f in [v as f32, n as f32, 0., 0., 0., 1., 1., 0., 0., -1., 0.25, 0.75] { b.extend(f.to_le_bytes()) } }
            b.extend(6u32.to_le_bytes()); for i in [0u16, 1, 2] { b.extend(i.to_le_bytes()) }
            b.extend([0u8; 13]);
        }
        let (m, bones) = read(&b, &[]).unwrap();
        assert!(!bones.moves() && m[0].follows.is_empty());
        assert_eq!(m.len(), 2);
        assert_eq!((m[1].material.as_str(), &m[1].indices[..], &m[1].vertices[24..]), ("materials/1.json", &[0, 1, 2][..], &[2., 1., 0., 0., 0., 1., 1., 0., 0., -1., 0.25, 0.75][..]));
        for n in (0..b.len()).step_by(5) { let _ = read(&b[..n], &[]); }
    }
}
