//! Compiles engine shaders by HLSL's rules, which their authors rely on, then emits desktop GLSL.
use anyhow::{anyhow, bail, Result};
use glslang::{Compiler, CompilerOptions, ShaderInput, ShaderMessage, ShaderSource, ShaderStage, SourceLanguage, SpirvVersion, Target, VulkanVersion};
use spirv_cross2::{compile::{glsl::GlslVersion, CompilableTarget}, targets::Glsl, Module};
use std::collections::{BTreeMap, HashMap};

const PRELUDE: &str = "#define GLSL 0
#define HLSL 1
#define vec2 float2
#define vec3 float3
#define vec4 float4
#define ivec2 int2
#define ivec3 int3
#define ivec4 int4
#define mat2 float2x2
#define mat3 float3x3
#define mat4 float4x4
#define mix lerp
#define fract frac
#define mod(x, y) ((x) - (y) * floor((x) / (y)))
#define inversesqrt rsqrt
#define dFdx ddx
#define dFdy ddy
#define CAST2(x) ((float2)(x))
#define CAST3(x) ((float3)(x))
#define CAST4(x) ((float4)(x))
#define CAST3X3(x) ((float3x3)(x))
#define texSample2D(t, uv) t.Sample(t##_smp, (uv).xy)
#define texSample2DLod(t, uv, l) t.SampleLevel(t##_smp, (uv).xy, l)
#define texture2D texSample2D
#define texture2DLod texSample2DLod
";

/// Evaluates `#if` blocks up front, so declarations can be collected from live code only.
pub fn preprocess(src: &str, defs: &BTreeMap<String, i64>) -> String {
    let mut vals: HashMap<String, String> = defs.iter().map(|(k, v)| (k.clone(), v.to_string())).collect();
    vals.insert("HLSL".into(), "1".into()); vals.insert("GLSL".into(), "0".into());
    let mut stack: Vec<(bool, bool, bool)> = vec![]; // parent live, some branch taken, this branch live
    let mut out = String::new();
    for line in src.replace("\\\r\n", " ").replace("\\\n", " ").lines() {
        let live = stack.last().map_or(true, |s| s.2);
        let t = line.trim_start();
        let Some(d) = t.strip_prefix('#') else { if live { out += line; out.push('\n') } continue };
        let d = d.trim_start();
        let (word, rest) = d.split_at(d.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(d.len()));
        let rest = rest.split("//").next().unwrap_or("").trim();
        let name = rest.split(|c: char| !(c.is_alphanumeric() || c == '_')).next().unwrap_or("").to_string();
        match word {
            "if" | "ifdef" | "ifndef" => { let v = live && match word { "ifdef" => vals.contains_key(&name), "ifndef" => !vals.contains_key(&name), _ => eval(rest, &vals) != 0 }; stack.push((live, v, v)) }
            "elif" => if let Some(s) = stack.last().copied() { let v = s.0 && !s.1 && eval(rest, &vals) != 0; *stack.last_mut().unwrap() = (s.0, s.1 || v, v) },
            "else" => if let Some(s) = stack.last_mut() { s.2 = s.0 && !s.1; s.1 = true },
            "endif" => { stack.pop(); }
            "define" if live => { if !rest[name.len()..].starts_with('(') { vals.insert(name.clone(), rest[name.len()..].trim().into()); } out += line; out.push('\n') }
            "undef" if live => { vals.remove(&name); out += line; out.push('\n') }
            _ => {}
        }
    }
    out
}

fn eval(s: &str, vals: &HashMap<String, String>) -> i64 {
    let (mut toks, c): (Vec<String>, Vec<char>) = (vec![], s.chars().collect());
    let mut i = 0;
    while i < c.len() {
        let st = i;
        if c[i].is_whitespace() { i += 1; continue }
        if c[i].is_alphanumeric() || c[i] == '_' { while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') { i += 1 } }
        else { i += 1; if i < c.len() && ["&&", "||", "==", "!=", "<=", ">="].contains(&format!("{}{}", c[i - 1], c[i]).as_str()) { i += 1 } }
        toks.push(c[st..i].iter().collect());
    }
    struct P<'a> { t: Vec<String>, i: usize, v: &'a HashMap<String, String>, depth: usize }
    impl P<'_> {
        fn peek(&self) -> &str { self.t.get(self.i).map_or("", |s| s) }
        fn unary(&mut self) -> i64 {
            self.depth += 1; if self.depth > 64 { return 0 }
            let t = self.peek().to_string(); self.i += 1;
            let r = match t.as_str() {
                "" => 0, "!" => (self.unary() == 0) as i64, "-" => -self.unary(), "+" => self.unary(),
                "(" => { let v = self.binary(0); self.i += 1; v }
                "defined" => { let p = self.peek() == "("; if p { self.i += 1 } let n = self.peek().to_string(); self.i += 1; if p { self.i += 1 } self.v.contains_key(&n) as i64 }
                n => { let mut n = n.to_string(); for _ in 0..8 { match self.v.get(&n) { Some(x) => n = x.trim_matches(|c| c == '(' || c == ')').to_string(), None => break } } n.parse::<f64>().map_or(0, |f| f as i64) }
            };
            self.depth -= 1; r
        }
        fn binary(&mut self, min: u8) -> i64 {
            let mut a = self.unary();
            loop {
                let op = self.peek().to_string();
                let p = match op.as_str() { "||" => 1, "&&" => 2, "==" | "!=" => 3, "<" | ">" | "<=" | ">=" => 4, "+" | "-" => 5, "*" | "/" | "%" => 6, _ => return a };
                if p <= min { return a }
                self.i += 1; let b = self.binary(p);
                a = match op.as_str() { "||" => (a != 0 || b != 0) as i64, "&&" => (a != 0 && b != 0) as i64, "==" => (a == b) as i64, "!=" => (a != b) as i64, "<" => (a < b) as i64, ">" => (a > b) as i64, "<=" => (a <= b) as i64, ">=" => (a >= b) as i64,
                    "+" => a.wrapping_add(b), "-" => a.wrapping_sub(b), "*" => a.wrapping_mul(b), "/" => a.checked_div(b).unwrap_or(0), _ => a.checked_rem(b).unwrap_or(0) };
            }
        }
    }
    P { t: toks, i: 0, v: vals, depth: 0 }.binary(0)
}

#[derive(Clone, Debug, PartialEq)]
struct Var { ty: String, name: String, array: String, count: u32 }
fn width(ty: &str) -> u32 { ty.chars().last().and_then(|c| c.to_digit(10)).unwrap_or(1) }

/// Splits out inputs, outputs and uniforms; what remains is ordinary HLSL-compatible code.
fn split(src: &str) -> (String, Vec<Var>, Vec<Var>) {
    let (mut body, mut varying, mut attribute, mut depth) = (String::new(), vec![], vec![], 0i32);
    let mut head = String::new(); // Helpers may use a texture or setting before the line that declares it.
    for line in src.lines() {
        let code = line.split("//").next().unwrap_or("");
        let t = code.trim();
        let words: Vec<&str> = t.split_whitespace().filter(|w| !["lowp", "mediump", "highp", "flat"].contains(w)).collect();
        let parse = |from: usize| -> Vec<Var> {
            let Some(ty) = words.get(from) else { return vec![] };
            words[from + 1..].join(" ").trim_end_matches(';').split(',').map(|n| { let n = n.trim().trim_end_matches(';').trim(); let (name, arr) = n.split_once('[').map_or((n, String::new()), |(a, b)| (a.trim(), format!("[{b}")));
                Var { ty: ty.to_string(), name: name.into(), count: arr.trim_matches(|c| c == '[' || c == ']').trim().parse().unwrap_or(1), array: arr } }).collect()
        };
        if depth == 0 { match words.first().copied() {
            Some("varying") => { for v in parse(1) { if !varying.contains(&v) { varying.push(v) } } continue }
            Some("attribute") => { attribute.extend(parse(1)); continue }
            Some("precision") => continue,
            Some("uniform") if words.get(1).is_some_and(|w| w.starts_with("sampler2D")) => { for v in parse(1) { head += &format!("Texture2D {0}; SamplerState {0}_smp;\n", v.name) } continue }
            Some("uniform") => { let to = if t.contains('[') { &mut body } else { &mut head }; *to += t; to.push('\n'); continue }
            // HLSL treats plain globals as constants to be supplied from outside unless they are static.
            Some(w) if !t.starts_with('#') && w != "static" && w != "struct" && t.ends_with(';') && (w == "const" || !t.split('=').next().unwrap_or("").contains('(')) && words.len() > 1 => { body += "static "; }
            Some("const") => body += "static ",
            _ => {}
        } }
        if !t.starts_with('#') { depth += code.matches('{').count() as i32 - code.matches('}').count() as i32 }
        body += code; body.push('\n');
    }
    (head + &body, varying, attribute)
}

fn rename(src: &str) -> String {
    let (mut out, mut word) = (String::new(), String::new());
    for c in src.chars().chain(['\n']) {
        if c.is_alphanumeric() || c == '_' { word.push(c); continue }
        // Legal names in the authors' shaders that mean something else to the compiler.
        out += match word.as_str() { "sample" => "sample_v", "main" => "engine_main", "texture" => "texture_v", "point" => "point_v", "line" => "line_v", "triangle" => "triangle_v", w => w };
        word.clear(); out.push(c);
    }
    out
}

pub fn translate(vert: &str, frag: &str, defs: &BTreeMap<String, i64>) -> Result<(String, String)> {
    let combos: String = defs.iter().map(|(k, v)| format!("#define {k} {v}\n")).collect();
    let (vb, vv, attrs) = split(&preprocess(vert, defs));
    let (fb, fv, _) = split(&preprocess(frag, defs));
    let mut loc = 0;
    let mut io = String::new();
    let mut unique: Vec<Var> = vec![];
    for v in &vv { if !unique.iter().any(|u| u.name == v.name) { io += &format!("[[vk::location({loc})]] {} {}{} : TEXCOORD{loc};\n", v.ty, v.name, v.array); loc += v.count.max(1); unique.push(v.clone()) } }
    let statics = |vars: &[Var]| vars.iter().map(|v| format!("static {} {}{};\n", v.ty, v.name, v.array)).collect::<String>();
    let mut extra = 2;
    let inputs: Vec<(Var, u32)> = attrs.iter().map(|a| (a.clone(), match a.name.as_str() { "a_Position" => 0, "a_TexCoord" => 1, _ => { extra += 1; extra - 1 } })).collect();
    // Without the engine's matrix the shader would not undo the scaling, so it is only applied together.
    let sized = vb.matches("g_ModelViewProjectionMatrix").count() > 1 && attrs.iter().any(|a| a.name == "a_Position" && a.ty == "vec3");
    let half = if sized { "uniform float3 dp_Half;\n" } else { "" };
    let v = format!("{PRELUDE}{combos}{half}static float4 gl_Position;\n{}{}{}struct Out {{ float4 pos : SV_Position;\n{io}}};\nstruct In {{\n{}}};\nOut main(In i) {{\n{}engine_main();\nOut o; o.pos = gl_Position;\n{}return o; }}\n",
        statics(&unique), attrs.iter().map(|a| format!("static {} {};\n", a.ty, a.name)).collect::<String>(), rename(&vb),
        inputs.iter().map(|(a, l)| format!("[[vk::location({l})]] {} {} : ATTR{l};\n", a.ty, a.name)).collect::<String>(),
        attrs.iter().map(|a| if sized && a.name == "a_Position" { "a_Position = i.a_Position * dp_Half;\n".into() } else { format!("{0} = i.{0};\n", a.name) }).collect::<String>(), unique.iter().map(|v| format!("o.{0} = {0};\n", v.name)).collect::<String>());
    let copies: String = fv.iter().map(|f| match unique.iter().find(|u| u.name == f.name) {
        None => format!("{0} = ({1})0;\n", f.name, f.ty),
        Some(u) if f.array.is_empty() && width(&f.ty) > width(&u.ty) => format!("{0} = {1}(i.{0}{2});\n", f.name, f.ty, ", 0".repeat((width(&f.ty) - width(&u.ty)) as usize)),
        Some(_) if f.array.is_empty() => format!("{0} = ({1})i.{0};\n", f.name, f.ty),
        Some(_) => format!("{0} = i.{0};\n", f.name),
    }).collect();
    let f = format!("{PRELUDE}{combos}static float4 gl_FragColor;\nstatic float4 gl_FragCoord;\n{}{}struct In {{ float4 pos : SV_Position;\n{io}}};\nfloat4 main(In i) : SV_Target0 {{\ngl_FragCoord = i.pos;\n{copies}engine_main();\nreturn gl_FragColor; }}\n", statics(&fv), rename(&fb));
    Ok((emit(&v, ShaderStage::Vertex)?, emit(&f, ShaderStage::Fragment)?))
}

fn emit(src: &str, stage: ShaderStage) -> Result<String> {
    let c = Compiler::acquire().ok_or_else(|| anyhow!("The shader compiler did not start"))?;
    let text = ShaderSource::from(src.to_string());
    let opts = CompilerOptions { source_language: SourceLanguage::HLSL, target: Target::Vulkan { version: VulkanVersion::Vulkan1_0, spirv_version: SpirvVersion::SPIRV1_0 }, version_profile: None, messages: ShaderMessage::DEFAULT };
    let input = ShaderInput::new(&text, stage, &opts, None::<&[(&str, Option<&str>)]>, None).map_err(|e| anyhow!("{e}"))?;
    let words = { let mut b = glslang::Shader::new(c, input); b.entry_point("main"); b.source_entry_point("main"); b.parse() }.and_then(|s| s.compile()).map_err(|e| {
        let log = e.to_string();
        let at = log.lines().find_map(|l| l.split(':').nth(2)?.trim().parse::<usize>().ok()).and_then(|n| src.lines().nth(n.saturating_sub(1))).unwrap_or("").trim();
        anyhow!("{} | near: {}", log.lines().take(3).collect::<Vec<_>>().join(" / "), at.chars().take(140).collect::<String>())
    })?;
    if words.is_empty() { bail!("The shader compiled to nothing") }
    let mut s = spirv_cross2::Compiler::<Glsl>::new(Module::from_words(&words))?;
    let ready = s.create_dummy_sampler_for_combined_images()?;
    s.build_combined_image_samplers(ready)?;
    let pairs: Vec<_> = s.combined_image_samplers()?.map(|c| (c.combined_id, c.image_id)).collect();
    for (joined, image) in pairs { if let Some(n) = s.name(image)?.map(|n| n.to_string()) { s.set_name(joined, format!("dps_{n}"))?; } }
    let mut o = Glsl::options();
    o.version = GlslVersion::Glsl410;
    o.emit_uniform_buffer_as_plain_uniforms = true;
    let out = tidy(&s.compile(&o)?.to_string(), matches!(stage, ShaderStage::Vertex));
    // An empty body means the entry point was lost, which would otherwise draw nothing without an error.
    let body = out.split("void main()").nth(1).unwrap_or("");
    if !body.contains('=') { bail!("The translated shader has no body") }
    Ok(out)
}

/// macOS links the two stages by name, so both sides of each varying get the same one, and each stage's uniform block gets its own.
fn tidy(src: &str, vertex: bool) -> String {
    let (from, dir, block) = if vertex { ("_entryPointOutput_", " out ", "dpu_vert") } else { ("i_", " in ", "dpu_frag") };
    let mut names: HashMap<String, String> = HashMap::new();
    let mut text = String::new();
    for l in src.lines() {
        let mut l = l.to_string();
        if let Some((head, rest)) = l.clone().split_once(')') {
            if head.starts_with("layout(location") && format!("{rest} ").contains(dir) {
                if let Some(n) = rest.trim_end_matches(';').split_whitespace().last().map(|n| n.split('[').next().unwrap_or(n)) {
                    if let Some(short) = n.strip_prefix(from) { names.insert(n.into(), format!("dpv_{short}")); l = rest.trim_start().to_string(); }
                }
            }
        }
        if let Some(n) = l.strip_prefix("uniform _Global ") { names.insert(n.trim_end_matches(';').into(), block.into()); names.insert("_Global".into(), format!("{block}_t")); }
        text += &l; text.push('\n');
    }
    let (mut out, mut word) = (String::new(), String::new());
    for c in text.chars() {
        if c.is_alphanumeric() || c == '_' { word.push(c); continue }
        out += names.get(&word).map_or(word.as_str(), |n| n);
        word.clear(); out.push(c);
    }
    out
}

/// Maps a compiled uniform name back to the engine's, e.g. `_12.g_Time` or a joined texture and sampler.
pub fn plain_name(n: &str) -> String {
    if let Some(r) = n.strip_prefix("dps_") { return r.into() }
    n.rsplit('.').next().unwrap_or(n).trim_end_matches("[0]").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn evaluates_conditions() {
        let d = BTreeMap::from([("A".to_string(), 2), ("B".to_string(), 0)]);
        assert_eq!(preprocess("#if A == 2 && !B\nx\n#elif A\ny\n#else\nz\n#endif\n#ifdef C\nq\n#else\nw\n#endif\n#if defined(A) && (A > 3 || B)\nr\n#endif\n", &d), "x\nw\n");
    }
    #[test] fn accepts_loose_hlsl_typing() {
        let v = "attribute vec3 a_Position;\nattribute vec2 a_TexCoord;\nuniform mat4 g_ModelViewProjectionMatrix;\nvarying vec4 v_TexCoord;\nvoid main() {\n gl_Position = mul(vec4(a_Position, 1.0), g_ModelViewProjectionMatrix);\n v_TexCoord = a_TexCoord.xyxy;\n}\n";
        let f = "varying vec4 v_TexCoord;\nuniform sampler2D g_Texture0;\nuniform float g_Time;\nconst vec3 LUMA = vec3(0.3, 0.6, 0.1);\nvoid main() {\n vec4 sample = texSample2D(g_Texture0, v_TexCoord);\n vec2 p = v_TexCoord;\n vec3 c = dot(sample.rgb, LUMA) + p.x * g_Time;\n gl_FragColor = vec4(mix(0.5, c, 0.5), 1.0);\n}\n";
        let (v, f) = translate(v, f, &BTreeMap::new()).unwrap();
        assert!(v.contains("#version 410") && f.contains("texture(dps_g_Texture0") && f.contains("g_Time") && v.contains("out vec4 dpv_v_TexCoord;") && f.contains("in vec4 dpv_v_TexCoord;"), "{v}\n{f}");
        assert_eq!((plain_name("_12.g_Time"), plain_name("dps_g_Texture1")), ("g_Time".into(), "g_Texture1".into()));
    }
    /// Set DP_ITEM to a wallpaper folder and DP_ENGINE to the engine assets to try every effect it uses.
    #[test] #[ignore = "needs downloaded wallpapers"] fn real_effects() {
        use crate::scene::{assets::Assets, shader};
        let engine = std::env::var("DP_ENGINE").unwrap();
        let (mut good, mut bad) = (0, 0);
        for dir in std::env::var("DP_ITEM").unwrap().split(',') {
            let a = Assets::open(dir.as_ref(), Some(engine.as_ref())).unwrap();
            let scene = a.json("scene.json").unwrap();
            for e in scene["objects"].as_array().unwrap().iter().flat_map(|o| o["effects"].as_array().cloned().unwrap_or_default()) {
                let Ok(def) = a.json(e["file"].as_str().unwrap()) else { bad += 1; println!("MISSING {}", e["file"]); continue };
                for (i, p) in def["passes"].as_array().unwrap().iter().enumerate() {
                    let Some(m) = p["material"].as_str() else { println!("COMMAND {}", p); continue };
                    let base = a.json(m).unwrap()["passes"][0].clone();
                    let mut combos = BTreeMap::new();
                    let mut bound = vec![0];
                    for s in [&base, &e["passes"][i]] {
                        for (k, v) in s["combos"].as_object().into_iter().flatten() { combos.insert(k.clone(), v.as_i64().unwrap_or(0)); }
                        for (n, t) in s["textures"].as_array().into_iter().flatten().enumerate() { if t.is_string() { bound.push(n) } }
                    }
                    let name = base["shader"].as_str().unwrap();
                    match shader::sources(&a, name, &combos, &bound).and_then(|(v, f, d, _)| translate(&v, &f, &d)) { Ok(_) => good += 1, Err(e) => { bad += 1; println!("FAIL {name}: {e:#}") } }
                }
            }
        }
        println!("{good} passes compiled, {bad} failed");
    }
    /// Tries every effect that ships with the engine, using each material's own settings.
    #[test] #[ignore = "needs the engine's files"] fn stock_effects() {
        use crate::scene::{assets::Assets, shader};
        let engine = std::path::PathBuf::from(std::env::var("DP_ENGINE").unwrap());
        let a = Assets::open(std::env::var("DP_ITEM").unwrap().as_ref(), Some(&engine)).unwrap();
        let (mut good, mut bad) = (0, 0);
        let mut dirs: Vec<_> = std::fs::read_dir(engine.join("effects")).unwrap().flatten().map(|d| d.file_name().to_string_lossy().to_string()).collect();
        dirs.sort();
        for e in dirs {
            let Ok(def) = a.json(&format!("effects/{e}/effect.json")) else { println!("UNREADABLE {e}"); continue };
            for p in def["passes"].as_array().into_iter().flatten() {
                let Some(m) = p["material"].as_str() else { println!("COMMAND {e} {}", p["command"]); continue };
                let base = match a.json(m) { Ok(j) => j["passes"][0].clone(), Err(x) => { bad += 1; println!("FAIL {e}: material {m}: {x:#}"); continue } };
                let combos: BTreeMap<String, i64> = base["combos"].as_object().into_iter().flatten().map(|(k, v)| (k.clone(), v.as_i64().unwrap_or(0))).collect();
                let name = base["shader"].as_str().unwrap_or("");
                match shader::sources(&a, name, &combos, &[0]).and_then(|(v, f, d, _)| translate(&v, &f, &d)) { Ok(_) => good += 1, Err(x) => { bad += 1; println!("FAIL {e} / {name}: {x:#}") } }
            }
        }
        println!("{good} passes compiled, {bad} failed");
    }
}
