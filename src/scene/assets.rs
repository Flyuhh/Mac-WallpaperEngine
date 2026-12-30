//! Looks files up in a scene package, then the item folder, then the user's own engine assets.
use crate::steam::safe_join;
use anyhow::{bail, Context, Result};
use std::{collections::HashMap, ops::Range, path::{Path, PathBuf}};

pub struct Reader<'a> { pub data: &'a [u8], pub pos: usize }
impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self { Self { data, pos: 0 } }
    pub fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(n).filter(|e| *e <= self.data.len()).context("File is truncated")?;
        let s = &self.data[self.pos..end]; self.pos = end; Ok(s)
    }
    pub fn u32(&mut self) -> Result<u32> { Ok(u32::from_le_bytes(self.take(4)?.try_into()?)) }
    pub fn f32(&mut self) -> Result<f32> { Ok(f32::from_le_bytes(self.take(4)?.try_into()?)) }
    pub fn cstr(&mut self) -> Result<String> {
        let n = self.data[self.pos..].iter().position(|b| *b == 0).context("Unterminated string")?;
        let s = String::from_utf8_lossy(self.take(n)?).into(); self.pos += 1; Ok(s)
    }
    pub fn string(&mut self) -> Result<String> { let n = self.u32()? as usize; Ok(String::from_utf8_lossy(self.take(n)?).into()) }
}

pub struct Package { data: Vec<u8>, files: HashMap<String, Range<usize>> }
impl Package {
    pub fn parse(data: Vec<u8>) -> Result<Self> {
        let mut r = Reader::new(&data);
        if !r.string()?.starts_with("PKGV") { bail!("Not a scene package") }
        let count = r.u32()?;
        let mut list = Vec::new();
        for _ in 0..count { list.push((r.string()?.to_lowercase().replace('\\', "/"), r.u32()? as usize, r.u32()? as usize)) }
        let base = r.pos;
        let mut files = HashMap::new();
        for (name, off, len) in list {
            let start = base + off;
            if start + len > data.len() { bail!("Package entry {name} is out of range") }
            files.insert(name, start..start + len);
        }
        Ok(Self { data, files })
    }
    pub fn all(&self) -> impl Iterator<Item = (&str, &[u8])> { self.files.iter().map(|(n, r)| (n.as_str(), &self.data[r.clone()])) }
    pub fn get(&self, name: &str) -> Option<&[u8]> { self.files.get(&name.to_lowercase()).map(|r| &self.data[r.clone()]) }
}

/// Drops comments and trailing commas, which some of the engine's own files contain.
fn relax(s: &str) -> String {
    let (mut out, mut quoted, mut it) = (String::new(), false, s.chars().peekable());
    while let Some(c) = it.next() {
        if quoted {
            out.push(c);
            if c == '\\' { out.extend(it.next()) } else if c == '"' { quoted = false }
            continue;
        }
        match (c, it.peek()) {
            ('/', Some('/')) => { for n in it.by_ref() { if n == '\n' { break } } continue }
            ('/', Some('*')) => { let mut last = ' '; it.next(); for n in it.by_ref() { if last == '*' && n == '/' { break } last = n } continue }
            ('"', _) => quoted = true,
            (']' | '}', _) => { let n = out.trim_end().len(); if out[..n].ends_with(',') { out.truncate(n - 1) } }
            _ => {}
        }
        out.push(c);
    }
    out
}
#[test] fn relaxes_json() {
    let v: serde_json::Value = serde_json::from_str(&relax("{ // note\n \"a\": \"x//y,}\", /* z */ \"b\": [1, 2, ], }")).unwrap();
    assert_eq!(v, serde_json::json!({"a": "x//y,}", "b": [1, 2]}));
}

pub struct Assets { package: Option<Package>, roots: Vec<PathBuf>, stock: Vec<PathBuf> }
impl Assets {
    pub fn open(dir: &Path, engine: Option<&Path>) -> Result<Self> {
        let package = ["scene.pkg", "gifscene.pkg"].iter().map(|n| dir.join(n)).find(|p| p.exists())
            .map(|p| Package::parse(std::fs::read(p)?)).transpose()?;
        // Each built-in effect keeps its own materials and shaders inside its folder.
        let mut stock: Vec<PathBuf> = engine.and_then(|e| std::fs::read_dir(e.join("effects")).ok()).into_iter().flatten().flatten().map(|d| d.path()).filter(|p| p.is_dir()).collect();
        stock.sort();
        Ok(Self { package, stock, roots: std::iter::once(dir.to_path_buf()).chain(engine.map(Into::into)).collect() })
    }
    pub fn read(&self, name: &str) -> Result<Vec<u8>> {
        if let Some(b) = self.package.as_ref().and_then(|p| p.get(name)) { return Ok(b.to_vec()) }
        for r in self.roots.iter().chain(&self.stock) { if let Ok(b) = std::fs::read(safe_join(r, name)?) { return Ok(b) } }
        bail!("Missing asset {name}")
    }
    pub fn json(&self, name: &str) -> Result<serde_json::Value> {
        let b = self.read(name)?;
        let text = String::from_utf8_lossy(&b);
        let text = text.trim_start_matches('\u{feff}');
        serde_json::from_str(text).or_else(|e| serde_json::from_str(&relax(text)).map_err(|_| e)).with_context(|| format!("{name} is not valid"))
    }
}
