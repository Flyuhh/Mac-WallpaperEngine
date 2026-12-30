//! Turns the engine's shader dialect (GLSL with HLSL-style helpers) into desktop GLSL and compiles it.
use super::assets::Assets;
use anyhow::{anyhow, bail, Result};
use glow::HasContext;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

pub const PRELUDE: &str = "#version 410 core
#define GLSL 1
#define HLSL 0
#define mul(x, y) ((y) * (x))
#define frac fract
#define lerp mix
#define saturate(x) clamp(x, 0.0, 1.0)
#define atan2 atan
#define fmod(x, y) ((x) - (y) * trunc((x) / (y)))
#define ddx dFdx
#define ddy(x) dFdy(-(x))
#define CAST2(x) vec2(x)
#define CAST3(x) vec3(x)
#define CAST4(x) vec4(x)
#define CAST3X3(x) mat3(x)
#define texSample2D texture
#define texSample2DLod textureLod
#define texture2D texture
#define float2 vec2
#define float3 vec3
#define float4 vec4
#define int2 ivec2
#define float2x2 mat2
#define float3x3 mat3
#define float4x4 mat4
";

/// What a shader's comments declare about its inputs.
#[derive(Default, Debug)]
pub struct Meta { pub combos: BTreeMap<String, i64>, pub materials: HashMap<String, String>, pub defaults: HashMap<String, Value>, pub textures: HashMap<usize, String>, pub texture_combos: HashMap<usize, String> }

pub struct Program { pub sized: bool, pub id: glow::Program, pub uniforms: Vec<(String, u32, glow::UniformLocation)>, pub meta: Meta }

fn expand(assets: &Assets, src: &str, depth: usize) -> Result<String> {
    if depth > 8 { bail!("Shader includes are nested too deeply") }
    let mut out = String::new();
    for line in src.lines() {
        match line.trim().strip_prefix("#include").and_then(|r| r.split('"').nth(1)) {
            Some(name) => { let inc = assets.read(&format!("shaders/{name}"))?; out += &expand(assets, &String::from_utf8_lossy(&inc), depth + 1)? }
            None => { out += line; out.push('\n') }
        }
    }
    Ok(out)
}

/// The notes on a shader's inputs, for an editor to show.
pub fn choices(src: &str) -> Vec<Value> {
    src.lines().filter_map(|l| l.split_once("//")).filter(|(c, n)| c.trim().starts_with("uniform") && !n.contains("[COMBO]")).filter_map(|(_, n)| serde_json::from_str(n[n.find('{')?..].trim()).ok()).collect()
}

pub fn scan(src: &str, m: &mut Meta) {
    for line in src.lines() {
        let Some((code, note)) = line.split_once("//") else { continue };
        let json: Value = match note.find('{').and_then(|i| serde_json::from_str(note[i..].trim()).ok()) { Some(v) => v, None => continue };
        if note.contains("[COMBO]") { if let Some(c) = json["combo"].as_str() { m.combos.insert(c.into(), json["default"].as_i64().unwrap_or(0)); } continue }
        let Some(name) = code.trim().strip_prefix("uniform").and_then(|c| c.trim().trim_end_matches(';').split_whitespace().nth(1)) else { continue };
        if let Some(slot) = name.strip_prefix("g_Texture").and_then(|n| n.parse().ok()) {
            if let Some(d) = json["default"].as_str() { m.textures.insert(slot, d.into()); }
            if let Some(c) = json["combo"].as_str() { m.texture_combos.insert(slot, c.into()); }
        } else {
            if let Some(l) = json["material"].as_str() { m.materials.insert(l.to_lowercase(), name.into()); }
            if !json["default"].is_null() { m.defaults.insert(name.into(), json["default"].clone()); }
        }
    }
}

/// Loads a shader pair with includes expanded and its final switch values worked out.
pub fn sources(assets: &Assets, name: &str, combos: &BTreeMap<String, i64>, bound: &[usize]) -> Result<(String, String, BTreeMap<String, i64>, Meta)> {
    let load = |ext: &str| -> Result<String> { expand(assets, &String::from_utf8_lossy(&assets.read(&format!("shaders/{name}.{ext}"))?), 0) };
    let (vert, frag) = (load("vert")?, load("frag")?);
    let mut meta = Meta::default();
    scan(&vert, &mut meta); scan(&frag, &mut meta);
    let mut defs = meta.combos.clone();
    for (slot, c) in &meta.texture_combos { defs.insert(c.clone(), bound.contains(slot) as i64); }
    defs.extend(combos.iter().map(|(k, v)| (k.to_uppercase(), *v)));
    Ok((vert, frag, defs, meta))
}

pub fn build(gl: &glow::Context, assets: &Assets, name: &str, combos: &BTreeMap<String, i64>, bound: &[usize]) -> Result<Program> {
    let (vert, frag, defs, meta) = sources(assets, name, combos, bound)?;
    let first = super::hlsl::translate(&vert, &frag, &defs).and_then(|(v, f)| link(gl, &v, &f));
    // A few shaders are written as strict GLSL, so try that before giving up.
    let (id, uniforms) = first.or_else(|e| {
        let head: String = PRELUDE.to_string() + &defs.iter().map(|(k, v)| format!("#define {k} {v}\n")).collect::<String>();
        link(gl, &format!("{head}#define attribute in\n#define varying out\n{vert}"), &format!("{head}#define varying in\nout vec4 dp_FragColor;\n#define gl_FragColor dp_FragColor\n{frag}")).map_err(|_| anyhow!("{name}: {e:#}"))
    })?;
    let sized = uniforms.iter().any(|(n, ..)| n == "dp_Half");
    Ok(Program { sized, id, uniforms, meta })
}

pub fn link(gl: &glow::Context, vert: &str, frag: &str) -> Result<(glow::Program, Vec<(String, u32, glow::UniformLocation)>)> {
    unsafe {
        let id = gl.create_program().map_err(|e| anyhow!(e))?;
        let mut parts = vec![];
        for (kind, src) in [(glow::VERTEX_SHADER, vert), (glow::FRAGMENT_SHADER, frag)] {
            let s = gl.create_shader(kind).map_err(|e| anyhow!(e))?;
            gl.shader_source(s, src); gl.compile_shader(s);
            if !gl.get_shader_compile_status(s) { let log = gl.get_shader_info_log(s); gl.delete_shader(s); gl.delete_program(id); bail!("{log}") }
            gl.attach_shader(id, s); parts.push(s);
        }
        if !vert.contains("layout(location") { gl.bind_attrib_location(id, 0, "a_Position"); gl.bind_attrib_location(id, 1, "a_TexCoord"); gl.bind_attrib_location(id, 2, "a_Normal"); gl.bind_attrib_location(id, 3, "a_Tangent"); }
        gl.link_program(id);
        for s in parts { gl.delete_shader(s) }
        if !gl.get_program_link_status(id) { let log = gl.get_program_info_log(id); gl.delete_program(id);
            if std::env::var_os("DP_DEBUG").is_some() { for (n, t) in [("vert", vert), ("frag", frag)] { for l in t.lines().filter(|l| l.contains("layout") || l.contains("uniform") || l.starts_with("in ") || l.starts_with("out ") || l.starts_with("#")) { eprintln!("{n}: {l}") } } eprintln!("full log: {log}") }
            bail!("{log}") }
        let uniforms = (0..gl.get_active_uniforms(id)).filter_map(|i| { let u = gl.get_active_uniform(id, i)?; let l = gl.get_uniform_location(id, &u.name)?; Some((super::hlsl::plain_name(&u.name), u.utype, l)) }).collect();
        Ok((id, uniforms))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn reads_annotations() {
        let mut m = Meta::default();
        scan("// [COMBO] {\"material\":\"Mask\",\"combo\":\"MASK\",\"default\":1}\nuniform sampler2D g_Texture1; // {\"combo\":\"HASMASK\",\"default\":\"util/white\"}\nuniform float g_Speed; // {\"material\":\"Speed\",\"default\":2}\n", &mut m);
        assert_eq!((m.combos["MASK"], m.textures[&1].as_str(), m.materials["speed"].as_str(), &m.defaults["g_Speed"]), (1, "util/white", "g_Speed", &Value::from(2)));
    }
}
