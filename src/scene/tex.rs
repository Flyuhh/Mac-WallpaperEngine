//! Decoder for the engine's .tex texture container.
use super::assets::Reader;
use anyhow::{bail, Context, Result};

const MAX_SIDE: usize = 16384;

pub enum Pixels { Rgba(Vec<u8>), Video(Vec<u8>) }
pub struct Image { pub width: usize, pub height: usize, pub pixels: Pixels }
#[derive(Clone, Debug, PartialEq)]
pub struct Frame { pub image: usize, pub seconds: f32, pub rect: [f32; 6] }
pub struct Texture {
    pub format: u32,
    pub images: Vec<Image>, pub frames: Vec<Frame>, pub nearest: bool, pub clamp: bool,
    /// Visible size; the stored image can be padded up to a power of two.
    pub width: usize, pub height: usize,
}

fn magic(r: &mut Reader, want: &str) -> Result<u32> {
    let s = r.cstr()?;
    s.strip_prefix(want).and_then(|v| v.parse().ok()).with_context(|| format!("Expected {want}, found {s:?}"))
}

pub fn decode(data: &[u8]) -> Result<Texture> {
    let r = &mut Reader::new(data);
    magic(r, "TEXV")?; magic(r, "TEXI")?;
    let (format, flags) = (r.u32()?, r.u32()?);
    r.take(8)?;
    let (width, height) = (r.u32()? as usize, r.u32()? as usize);
    r.u32()?;
    let version = magic(r, "TEXB")?;
    let count = r.u32()?;
    let encoded = if version >= 3 { r.u32()? as i32 } else { -1 };
    let video = version >= 4 && r.u32()? == 1;
    let mut images = Vec::new();
    for _ in 0..count {
        let mips = r.u32()?;
        for level in 0..mips {
            if video { r.take(8)?; r.cstr()?; r.u32()?; }
            let (w, h) = (r.u32()? as usize, r.u32()? as usize);
            if w > MAX_SIDE || h > MAX_SIDE { bail!("Texture is too large ({w}x{h})") }
            let (lz4, full) = if version >= 2 { (r.u32()? == 1, r.u32()? as usize) } else { (false, 0) };
            let size = r.u32()? as usize;
            let raw = r.take(size)?;
            if level > 0 { continue } // The GPU regenerates smaller levels.
            if lz4 && full > MAX_SIDE * MAX_SIDE * 4 { bail!("Texture data is too large") }
            let bytes = if lz4 { lz4_flex::block::decompress(raw, full).context("Texture compression is damaged")? } else { raw.to_vec() };
            images.push(if video || bytes.get(4..8) == Some(b"ftyp") { Image { width: w, height: h, pixels: Pixels::Video(bytes) } }
                else if encoded != -1 {
                    let i = image::load_from_memory(&bytes)?.to_rgba8();
                    Image { width: i.width() as usize, height: i.height() as usize, pixels: Pixels::Rgba(i.into_raw()) }
                } else { Image { width: w, height: h, pixels: Pixels::Rgba(unpack(format, w, h, &bytes)?) } });
        }
    }
    let mut frames = Vec::new();
    if flags & 4 != 0 {
        let v = magic(r, "TEXS")?;
        let n = r.u32()?;
        if v >= 3 { r.take(8)?; }
        for _ in 0..n {
            let (image, seconds) = (r.u32()? as usize, r.f32()?);
            let mut rect = [0f32; 6];
            for x in &mut rect { *x = if v == 1 { r.u32()? as i32 as f32 } else { r.f32()? } }
            if image >= images.len() { bail!("Animation frame refers to a missing image") }
            frames.push(Frame { image, seconds, rect });
        }
    }
    if images.is_empty() { bail!("Texture has no images") }
    Ok(Texture { format, images, frames, nearest: flags & 1 != 0, clamp: flags & 2 != 0, width, height })
}

fn unpack(format: u32, w: usize, h: usize, b: &[u8]) -> Result<Vec<u8>> {
    let px = w * h;
    let need = |n: usize| b.get(..n).context("Texture data is truncated");
    Ok(match format {
        0 => need(px * 4)?.to_vec(),
        4 | 6 | 7 => {
            let f = match format { 4 => texpresso::Format::Bc3, 6 => texpresso::Format::Bc2, _ => texpresso::Format::Bc1 };
            let mut out = vec![0; px * 4];
            f.decompress(need(f.compressed_size(w, h))?, w, h, &mut out);
            out
        }
        // Two-channel textures hold luminance and alpha; single-channel ones are masks.
        8 => need(px * 2)?.chunks_exact(2).flat_map(|p| [p[0], p[1], 0, 255]).collect(),
        9 => need(px)?.iter().flat_map(|p| [*p, *p, *p, 255]).collect(),
        f => bail!("Unsupported texture format {f}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::assets::Package;
    fn u(v: &mut Vec<u8>, xs: &[u32]) { for x in xs { v.extend(x.to_le_bytes()) } }
    #[test] fn decodes_lz4_rgba() {
        let px = [10u8, 20, 30, 255].repeat(16);
        let c = lz4_flex::block::compress(&px);
        let mut t = b"TEXV0005\0TEXI0001\0".to_vec();
        u(&mut t, &[0, 2, 4, 4, 3, 3, 0]);
        t.extend(b"TEXB0003\0"); u(&mut t, &[1, u32::MAX, 1, 4, 4, 1, 64, c.len() as u32]); t.extend(&c);
        let d = decode(&t).unwrap();
        assert_eq!((d.width, d.height, d.clamp, d.images[0].width), (3, 3, true, 4));
        assert!(matches!(&d.images[0].pixels, Pixels::Rgba(p) if *p == px));
        assert!(decode(&t[..t.len() - 4]).is_err());
    }
    #[test] fn reads_package_and_rejects_bad_ranges() {
        let mut p = Vec::new();
        u(&mut p, &[8]); p.extend(b"PKGV0001"); u(&mut p, &[1, 10]); p.extend(b"Scene.json"); u(&mut p, &[0, 2]); p.extend(b"{}");
        assert_eq!(Package::parse(p.clone()).unwrap().get("scene.json").unwrap(), b"{}");
        p.pop();
        assert!(Package::parse(p).is_err());
    }
}
