//! Draws a scene: image layers, their effect chains, particles and pointer parallax.
//! Every texture and framebuffer keeps v = 0 at the top; only the final blit flips to the screen.
use super::particles::{self, Child, Knot, Particle, When, Route};
use crate::audio::Levels;
use super::{model::{self, Camera, Mat}, puppet::Puppet};
use super::{script::{Change, Scripts}, assets::Assets, shader::{self, Program}, tex::{self, Frame, Pixels}, text, video::Clip};
use anyhow::{anyhow, bail, Result};
use glow::HasContext;
use serde_json::{Map, Value};
use std::{collections::{HashSet, BTreeMap, HashMap}, path::Path, time::Instant};

const IDENTITY: Mat = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.];
const VERT: &str = "#version 410 core\nin vec3 a_Position; in vec2 a_TexCoord; out vec2 uv; uniform mat4 m; uniform vec4 r; void main(){uv=r.xy+a_TexCoord*r.zw; gl_Position=m*vec4(a_Position,1.);}";
const FRAG: &str = "#version 410 core\nin vec2 uv; out vec4 o; uniform sampler2D t; uniform vec4 c; uniform int k; uniform sampler2D n; uniform sampler2D b; uniform vec3 f; void main(){o=texture(t,uv)*c; if(f.x>0.){vec2 at=gl_FragCoord.xy*f.xy; if(f.z!=0.){vec4 q=texture(n,uv); vec3 d=f.z<0.?vec3(q.rg,1.):vec3(q.a,q.g,q.r); at+=(d.xy*2.-1.)*abs(f.z)*d.z*c.a;} o.rgb*=texture(b,at).rgb;} if(k==1)o.rgb=mix(vec3(1.),o.rgb,o.a); if(k==2)o.rgb*=o.a; if(k==4&&o.a>0.)o.rgb/=o.a;}";

const LIGHTS: usize = 16;
/// Lighting for models and pictures: the same surface model as the engine's (GGX highlights, Fresnel, soft falloff).
const LIT_VERT: &str = "#version 410 core
in vec3 a_Position; in vec2 a_TexCoord; in vec3 a_Normal; in vec4 a_Tangent; out vec2 uv; out vec3 at, nn, tt; out float hand; uniform mat4 m, w; uniform vec4 r;
void main(){ uv=r.xy+a_TexCoord*r.zw; at=(w*vec4(a_Position,1.)).xyz; mat3 q=mat3(w); mat3 c=mat3(cross(q[1],q[2]),cross(q[2],q[0]),cross(q[0],q[1])); float d=dot(q[0],c[0])<0.?-1.:1.;
 nn=c*a_Normal*d; tt=q*a_Tangent.xyz; hand=a_Tangent.w; gl_Position=m*vec4(a_Position,1.); }";
const LIT_FRAG: &str = "#version 410 core
in vec2 uv; in vec3 at, nn, tt; in float hand; out vec4 o; uniform sampler2D t, n, b; uniform vec4 c, r; uniform mat4 m; uniform int k; uniform vec3 f;
uniform vec3 low, high, tint, glow; uniform vec2 surface; uniform ivec4 maps; uniform int count; uniform vec4 where_[16], light[16], aim[16], tail[16];
uniform int first[16]; uniform mat4 sees[24]; uniform sampler2DArrayShadow dark; uniform sampler2DArray gaps; uniform bool soft; uniform mat4 view; uniform vec3 mirror; uniform sampler2D behind, nook;
uniform ivec2 foggy; uniform vec4 haze[2]; uniform vec3 mist[2];
const float PI=3.14159265;
float side(float x,float a){ float g=(a+1.)*(a+1.)/8.; return x/(x*(1.-g)+g); }
// Even spots over a disc, turned per dot so that few of them still look smooth.
vec2 spot(int i,int of,float turn){ float a=float(i)*2.39996323+turn; return sqrt((float(i)+.5)/float(of))*vec2(cos(a),sin(a)); }
// Where light i looks for what is in front of a point: x and y in its shadow picture, which picture, and the depth. Nowhere is −1.
vec4 look(int i,float kind,vec3 p){ int l=first[i]; if(kind!=1.&&kind!=3.){ vec3 d=p-where_[i].xyz, a=abs(d); l+=a.x>=a.y&&a.x>=a.z?(d.x>0.?0:1):a.y>=a.z?(d.y>0.?2:3):(d.z>0.?4:5); }
 vec4 q=sees[l]*vec4(p,1.); if(q.w<=0.) return vec4(-1.); vec3 s=q.xyz/q.w*.5+.5; if(kind!=1.&&kind!=3.) s.xy=clamp(s.xy,0.,1.); if(any(lessThan(s.xy,vec2(0.)))||any(greaterThan(s.xy,vec2(1.)))) return vec4(-1.); return vec4(s.xy,float(l),min(s.z,1.)); }
// A shadow that blurs more, the further away what casts it is. Looks around the point, along the surface it is on.
float softly(int i,float kind,vec3 N,vec3 L,float cell){ float turn=6.2831853*fract(52.9829189*fract(dot(gl_FragCoord.xy,vec2(.06711056,.00583715)))), px=2.*cell/float(textureSize(dark,0).x);
 vec3 X=normalize(cross(L,abs(L.y)<.9?vec3(0.,1.,0.):vec3(1.,0.,0.))), Y=cross(L,X), from=at+N*px*2.; float lean=max(dot(L,N),.1), most=cell*.03, sum=0., hits=0.;
 for(int j=0;j<16;j++){ vec2 e=spot(j,16,turn)*most; vec3 o=X*e.x+Y*e.y; vec4 s=look(i,kind,from+o-L*dot(o,N)/lean); if(s.z<0.) continue; float z=texture(gaps,s.xyz).r;
  if(z<s.w){ vec4 w=inverse(sees[int(s.z)])*vec4(vec3(s.xy,z)*2.-1.,1.); sum+=distance(w.xyz/w.w,at); hits+=1.; } }
 if(hits==0.) return 1.; float gap=sum/hits, wide=clamp(kind==3.?.05*gap:.04*cell*gap/max(cell-gap,cell*.05),px,most), all=0.;
 for(int j=0;j<32;j++){ vec2 e=spot(j,32,turn)*wide; vec3 o=X*e.x+Y*e.y; vec4 s=look(i,kind,from+o-L*dot(o,N)/lean); all+=s.z<0.?1.:texture(dark,s); } return all/32.; }
// How much of light i reaches this point: 0 in full shadow.
float open_(int i,float kind,vec3 N,vec3 L){ int l=first[i]; if(l<0) return 1.; vec3 d=at-where_[i].xyz; float cell=kind==3.?1./length(vec3(sees[l][0].x,sees[l][1].x,sees[l][2].x)):length(d); if(soft) return softly(i,kind,N,L,cell);
 if(kind!=1.&&kind!=3.){ vec3 a=abs(d); l+=a.x>=a.y&&a.x>=a.z?(d.x>0.?0:1):a.y>=a.z?(d.y>0.?2:3):(d.z>0.?4:5); }
 float px=1./float(textureSize(dark,0).x); vec4 q=sees[l]*vec4(at+N*cell*px*4.,1.); if(q.w<=0.) return 1.; vec3 s=q.xyz/q.w*.5+.5; if(kind!=1.&&kind!=3.) s.xy=clamp(s.xy,0.,1.); s.z=min(s.z,1.); if(any(lessThan(s,vec3(0.)))||any(greaterThan(s,vec3(1.)))) return 1.;
 float sum=0.; for(int x=-1;x<=1;x++) for(int y=-1;y<=1;y++) sum+=texture(dark,vec4(s.xy+vec2(x,y)*px,float(l),s.z)); return sum/9.; }
void paint(){ vec4 p=texture(t,uv)*c; if((k&1)==0&&mirror.x<=0.){ o=p; return; }
 vec4 parts=texture(b,uv); float metal=maps.y>0?parts.x:surface.x, rough=max(maps.z>0?parts.y:surface.y,0.03);
 vec3 N=normalize(nn);
 if(maps.x>0){ vec4 s=texture(n,uv); vec2 d=(maps.x==1?s.rg:s.ag)*2.-1.; if(maps.x==3)d.y+=0.035; vec3 T=normalize(tt-N*dot(N,tt)); N=normalize(T*d.x+cross(N,T)*hand*d.y+N*sqrt(clamp(1.-dot(d,d),0.,1.))); }
 vec3 V=(k&2)!=0?normalize(f-at):vec3(0.,0.,1.); vec3 base=mix(vec3(0.04),p.rgb,metal), sum=vec3(0.); float nv=max(dot(N,V),0.001);
 for(int i=0;i<count;i++){ vec3 L=where_[i].xyz-at; float kind=where_[i].w, reach=1.;
  if(kind==3.) L=-aim[i].xyz; else { if(kind==2.){ vec3 e=tail[i].xyz-where_[i].xyz; L+=e*clamp(dot(at-where_[i].xyz,e)/max(dot(e,e),1e-6),0.,1.); }
   float far=length(L); reach=pow(clamp(1.-far/max(light[i].w,1e-4),0.,1.)+1e-6,max(tail[i].w,0.01)); if(far>=light[i].w) continue; }
  L=normalize(L); if(kind==1.) reach*=smoothstep(aim[i].w,tail[i].x,dot(-L,aim[i].xyz));
  float nl=max(dot(N,L),0.); if(nl<=0.) continue; if((k&32)==0) reach*=open_(i,kind,N,L); if(reach<=0.) continue; vec3 H=normalize(V+L); float a=rough*rough; a*=a; float nh=max(dot(N,H),0.), dd=nh*nh*(a-1.)+1.;
  vec3 F=base+(1.-base)*pow(max(1.-max(dot(H,V),0.),0.001),5.); vec3 shine=a/(PI*dd*dd)*side(nv,rough)*side(max(nl,0.001),rough)*F/max(4.*nv*nl,0.001);
  sum+=((1.-metal)*(1.-F)*p.rgb/PI+shine*tint)*light[i].rgb*reach*nl; }
 vec3 all=(k&4)!=0?mix(low,high,N.y*.5+.5):high; if((k&64)!=0) all*=texture(nook,gl_FragCoord.xy*.5/vec2(textureSize(nook,0))).r; if(maps.w>0) sum=max(sum,glow*p.rgb*parts.a);
 o=(k&1)==0?p:vec4(sum+all*p.rgb,p.a);
 // Shiny surfaces pick up the picture behind them, shifted the way the surface leans and blurred by its roughness.
 if(mirror.x>0.){ float much=mirror.x*(mirror.y>0.?parts.z:1.), face=clamp(abs(dot(N,V)),0.,1.); vec4 q=view*vec4(at,1.); vec2 s=q.xy/q.w*.5+.5, size=vec2(textureSize(behind,0)); vec3 n2=normalize(mat3(view)*N);
  s+=n2.xy*vec2(.15,.15*size.x/size.y)*pow(face,4.)*10.; vec2 edge=smoothstep(vec2(1.3),vec2(1.),s)*smoothstep(vec2(-.3),vec2(0.),s);
  vec3 seen=textureLod(behind,clamp(s,0.,1.),rough*mirror.z).rgb*edge.x*edge.y*(1.-face)*much; o.rgb+=clamp(pow(max(seen,vec3(.001)),vec3(2.-metal)),0.,1.); } }
// Fog by height, then by distance. Glowing surfaces that add light fade out instead of taking the fog's colour.
void main(){ paint(); if((k&16)!=0) return; vec2 reach=vec2(distance(f,at),at.y);
 for(int i=1;i>=0;i--) if(foggy[i]!=0){ float go=clamp((reach[i]-haze[i].x)/haze[i].y,0.,1.); o.rgb=mix(o.rgb,(k&8)!=0?vec3(0.):mist[i],mix(haze[i].z,haze[i].w,go*go)); } }";

/// Finds corners and creases that light from all around hardly reaches.
struct Nook { id: glow::Program, at: HashMap<String, glow::UniformLocation>, /** How far away everything is. */ depth: (glow::Framebuffer, glow::Texture), /** The result, before and after smoothing. */ steps: [Target; 2] }
// k: 0 looks around every point, 1 smooths the result without crossing edges.
const NOOK_FRAG: &str = "#version 410 core
in vec2 uv; out vec4 o; uniform sampler2D t, d; uniform mat4 view, back; uniform int k, count;
vec3 at(vec2 u,float z){ vec4 p=back*vec4(vec3(u,z)*2.-1.,1.); return p.xyz/p.w; }
// Depths belong to the middle of their pixel; read anywhere else, slopes would come out wrong.
vec3 see(vec2 u){ ivec2 s=textureSize(d,0), p=clamp(ivec2(u*vec2(s)),ivec2(0),s-1); return vec3((vec2(p)+.5)/vec2(s),texelFetch(d,p,0).r); }
vec3 spot(vec2 u){ vec3 p=see(u); return at(p.xy,p.z); }
vec3 near(vec2 c,vec3 P,vec2 e){ vec3 a=spot(c+e)-P, b=P-spot(c-e); if(any(lessThan(c-e,vec2(0.)))) return a; if(any(greaterThan(c+e,vec2(1.)))) return b; return dot(a,a)<dot(b,b)?a:b; }
void main(){ vec3 here=see(uv+.25/vec2(textureSize(d,0))); float z=here.z; o=vec4(1.); if(z>=1.) return; vec2 c0=here.xy, e=1./vec2(textureSize(d,0)); vec3 P=at(c0,z), N=normalize(cross(near(c0,P,vec2(e.x,0.)),near(c0,P,vec2(0.,e.y))));
 if(dot(at(c0,0.)-P,N)<0.) N=-N; float r=.05*distance(P,at(c0+vec2(0.,1.),z));
 if(k==1){ vec2 g=1./vec2(textureSize(t,0)); float sum=0., all=0.; for(int x=-2;x<2;x++) for(int y=-2;y<2;y++){ vec2 u=uv+(vec2(x,y)+.5)*g; float w=max(1e-4,1.-abs(dot(spot(u)-P,N))/(r*.2)); sum+=texture(t,u).r*w; all+=w; } o=vec4(sum/all); return; }
 ivec2 c=ivec2(gl_FragCoord.xy)&3; float turn=fract(float(c.x*4+c.y)*.4375+.03125), hits=0.; vec3 X=normalize(cross(N,abs(N.y)<.9?vec3(0.,1.,0.):vec3(1.,0.,0.))), Y=cross(N,X);
 for(int i=0;i<count;i++){ float a=(float(i)+turn)*2.39996323+turn*6.2831853, q=(float(i)+.5)/float(count), far=fract(float(i)*.618034+turn); vec3 way=(X*cos(a)+Y*sin(a))*sqrt(q)+N*sqrt(1.-q);
  vec4 s=view*vec4(P+N*r*.03+way*r*mix(.05,1.,far*far),1.); vec3 b=s.xyz/s.w*.5+.5; if(any(lessThan(b,vec3(0.)))||any(greaterThan(b,vec3(1.)))) continue;
  vec3 q2=see(b.xy); float w=q2.z; vec3 h=at(q2.xy,w)-P; float l=length(h); if(w<b.z) hits+=smoothstep(.06,.2,dot(h,N)/max(l,1e-9))*smoothstep(.02,.06,dot(h,N)/r)*(1.-smoothstep(r,r*2.,l)); }
 o=vec4(1.-hits/float(count)); }";
impl Nook {
    unsafe fn new(gl: &glow::Context, frame: &Target) -> Result<Self> {
        let (id, uniforms) = super::shader::link(gl, BLOOM_VERT, NOOK_FRAG)?;
        let half = || surface(gl, (frame.w / 2).max(1), (frame.h / 2).max(1), "r8");
        let steps = [half()?, half()?];
        let (fbo, tex) = (gl.create_framebuffer().map_err(|e| anyhow!(e))?, gl.create_texture().map_err(|e| anyhow!(e))?);
        gl.bind_texture(glow::TEXTURE_2D, Some(tex));
        gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::DEPTH_COMPONENT24 as i32, frame.w, frame.h, 0, glow::DEPTH_COMPONENT, glow::FLOAT, glow::PixelUnpackData::Slice(None));
        for (k, v) in [(glow::TEXTURE_MIN_FILTER, glow::NEAREST), (glow::TEXTURE_MAG_FILTER, glow::NEAREST), (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE), (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE)] { gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32) }
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo)); gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::DEPTH_ATTACHMENT, glow::TEXTURE_2D, Some(tex), 0);
        gl.draw_buffer(glow::NONE); gl.read_buffer(glow::NONE);
        Ok(Nook { id, at: uniforms.into_iter().map(|(n, _, l)| (n, l)).collect(), depth: (fbo, tex), steps })
    }
    /// Draws the models' distances, then looks around every point. Leaves the result where the lighting shader reads it.
    unsafe fn draw(&self, gl: &glow::Context, outline: &shader_simple::Simple, models: &[(Mat, &Vec<Part>)], view: &Mat, size: [i32; 2], count: i32, flat: glow::VertexArray) {
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.depth.0)); gl.viewport(0, 0, size[0], size[1]);
        gl.enable(glow::DEPTH_TEST); gl.depth_mask(true); gl.depth_func(glow::LEQUAL); gl.clear(glow::DEPTH_BUFFER_BIT); gl.disable(glow::BLEND);
        gl.use_program(Some(outline.id)); gl.uniform_4_f32(Some(&outline.c), 0., 0., 0., 2.);
        for (m, parts) in models { gl.uniform_matrix_4_f32_slice(Some(&outline.m), false, &model::mul(view, m)); for p in parts.iter().filter(|p| p.blend.is_none() && p.hides && p.tests) { gl.bind_vertex_array(Some(p.shape)); gl.draw_elements(glow::TRIANGLES, p.corners, glow::UNSIGNED_INT, 0); } }
        gl.disable(glow::DEPTH_TEST); gl.bind_vertex_array(Some(flat)); gl.use_program(Some(self.id));
        gl.uniform_matrix_4_f32_slice(self.at.get("view"), false, view); gl.uniform_matrix_4_f32_slice(self.at.get("back"), false, &model::invert(view));
        gl.uniform_1_i32(self.at.get("t"), 0); gl.uniform_1_i32(self.at.get("d"), 1); gl.uniform_1_i32(self.at.get("count"), count);
        gl.active_texture(glow::TEXTURE1); gl.bind_texture(glow::TEXTURE_2D, Some(self.depth.1)); gl.active_texture(glow::TEXTURE0);
        for k in 0..2 { bind(gl, &self.steps[k]); gl.bind_texture(glow::TEXTURE_2D, Some(self.steps[1 - k].tex)); gl.uniform_1_i32(self.at.get("k"), k as i32); gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4); }
        gl.active_texture(glow::TEXTURE14); gl.bind_texture(glow::TEXTURE_2D, Some(self.steps[1].tex)); gl.active_texture(glow::TEXTURE0); gl.enable(glow::BLEND);
    }
}

/// The glow around the brightest parts of a whole scene. Scenes made for HDR screens carry separate values for
/// ordinary ones. On an HDR screen the picture itself stops at white, as in the original, and only the glow goes past it.
struct Bloom { id: glow::Program, at: HashMap<String, glow::UniformLocation>, /** Smaller and smaller copies of the picture. */ steps: Vec<Target>, strength: f32, threshold: f32, tint: [f32; 3], /** For HDR: how softly the glow starts, and how far it spreads. */ wide: Option<[f32; 2]> }
const BLOOM_VERT: &str = "#version 410 core\nin vec3 a_Position; in vec2 a_TexCoord; out vec2 uv; void main(){ uv=a_TexCoord; gl_Position=vec4(a_Position,1.); }";
// k: 0 picks out what is bright, 1 blurs along d, 2 averages four neighbours, 3 picks out what is bright with a soft start, 4 is white.
const BLOOM_FRAG: &str = "#version 410 core
in vec2 uv; out vec4 o; uniform sampler2D t; uniform int k; uniform vec2 d; uniform vec4 c; uniform vec3 tint;
vec3 four(){ return (texture(t,uv+d).rgb+texture(t,uv-d).rgb+texture(t,uv+vec2(d.x,-d.y)).rgb+texture(t,uv+vec2(-d.x,d.y)).rgb)*.25; }
void main(){ vec3 p; if(k==1){ float w[7]=float[7](.171834,.156756,.119007,.075189,.039533,.017298,.006299); p=texture(t,uv).rgb*w[0]; for(int i=1;i<7;i++) p+=(texture(t,uv+d*float(i)).rgb+texture(t,uv-d*float(i)).rgb)*w[i]; }
 else { p=four(); float top=max(p.r,max(p.g,p.b));
  if(k==4) p=vec3(1.);
  if(k==3){ float soft=clamp(top-c.x+c.y,0.,2.*c.y); soft=soft*soft/(4.*c.y+1e-5); p*=max(soft,top-c.x)/max(top,1e-5)*c.w*tint; }
  if(k==0){ p*=clamp(top-c.x,0.,1.); p=max(p*2.-dot(p,vec3(.2989,.587,.114)),0.)*c.w*tint; }
 }
 o=vec4(p,1.); }";
impl Bloom {
    fn read(gl: &glow::Context, g: &Value, props: &Map<String, Value>, w: i32, h: i32, hdr: bool) -> Result<Option<Self>> {
        let get = |k: &str, d: f32| num(&resolve(&g[k], props), d);
        let on = |k: &str| matches!(resolve(&g[k], props), Value::Bool(true));
        let (strength, threshold) = if hdr { (get("bloomhdrstrength", 2.), get("bloomhdrthreshold", 1.)) } else { (get("bloomstrength", 2.), get("bloomthreshold", 0.65)) };
        if !on("bloom") || strength <= 0. { return Ok(None) }
        let (id, uniforms) = super::shader::link(gl, BLOOM_VERT, BLOOM_FRAG)?;
        let wide = hdr.then(|| [get("bloomhdrfeather", 0.1).clamp(0., 10.), get("bloomhdrscatter", 1.).clamp(0., 10.)]);
        // Each HDR step is half the size of the one before, down to a few dots.
        let steps = if hdr { (1..=get("bloomhdriterations", 8.).clamp(1., 12.) as i32).map(|i| (w >> i, h >> i)).filter(|(w, h)| *w > 1 && *h > 1).map(|(w, h)| surface(gl, w, h, HDR)).collect::<Result<_>>()? } else { vec![target(gl, (w / 4).max(1), (h / 4).max(1))?, target(gl, (w / 8).max(1), (h / 8).max(1))?, target(gl, (w / 8).max(1), (h / 8).max(1))?] };
        Ok(Some(Bloom { id, at: uniforms.into_iter().map(|(n, _, l)| (n, l)).collect(), steps, strength, threshold, tint: vec3(&resolve(&g["bloomtint"], props), 1.), wide }))
    }
    /// Adds the glow to a finished picture. Expects the square to be bound and blending to be off.
    unsafe fn draw(&self, gl: &glow::Context, frame: &Target, glows: bool) {
        gl.use_program(Some(self.id)); gl.active_texture(glow::TEXTURE0);
        gl.uniform_3_f32(self.at.get("tint"), self.tint[0], self.tint[1], self.tint[2]);
        let pass = |from: &Target, to: &Target, k: i32, d: [f32; 2]| {
            bind(gl, to); gl.bind_texture(glow::TEXTURE_2D, Some(from.tex));
            gl.uniform_1_i32(self.at.get("k"), k); gl.uniform_2_f32(self.at.get("d"), d[0], d[1]); gl.uniform_4_f32(self.at.get("c"), self.threshold, self.wide.map_or(0., |w| w[0]), 0., self.strength);
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
        };
        let (dx, dy, s) = (1. / frame.w as f32, 1. / frame.h as f32, &self.steps);
        gl.disable(glow::BLEND); gl.blend_func(glow::ONE, glow::ONE);
        if let Some([_, spread]) = self.wide {
            let dot = |t: &Target| [0.5 / t.w as f32, 0.5 / t.h as f32];
            if glows && !s.is_empty() {
                pass(frame, &s[0], 3, dot(frame));
                for i in 1..s.len() { pass(&s[i - 1], &s[i], 2, dot(&s[i - 1])) }
                // Every size takes a share of the wider glow beneath it, so the total can't run away.
                let share = spread / (1. + spread);
                gl.enable(glow::BLEND); gl.blend_color(share, share, share, share); gl.blend_func(glow::CONSTANT_ALPHA, glow::ONE_MINUS_CONSTANT_ALPHA);
                for i in (1..s.len()).rev() { pass(&s[i], &s[i - 1], 2, dot(&s[i])) }
            }
            if s.is_empty() { return }
            gl.enable(glow::BLEND); gl.blend_func(glow::ONE, glow::ONE);
            gl.blend_equation(glow::MIN); pass(&s[0], frame, 4, [0.; 2]); gl.blend_equation(glow::FUNC_ADD);
            if glows { pass(&s[0], frame, 2, dot(&s[0])) }
            return
        }
        pass(frame, &s[0], 0, [dx, dy]);
        pass(&s[0], &s[1], 1, [dx * 8., 0.]); pass(&s[1], &s[2], 1, [0., dy * 8.]);
        gl.enable(glow::BLEND); pass(&s[2], frame, 2, [0.; 2]);
    }
}

/// Makes the whole view tremble. The strength is a judgement by eye: the original's own numbers aren't documented.
struct Shake { size: f32, speed: f32, rough: f32 }
impl Shake {
    /// How far the view has moved, where the screen runs from −1 to 1, and the zoom that keeps its edges out of sight.
    fn at(&self, t: f32) -> ([f32; 2], f32) {
        let (reach, t) = ((self.size * 0.02).min(0.1), t * self.speed);
        // Slow swings, with quicker and smaller ones on top as it gets rougher.
        let wave = |a: f32| { let (mut sum, mut all) = (0., 0.); for (k, f) in [(1., 0.37), (0.5 * self.rough, 1.13), (0.25 * self.rough, 2.71)] { sum += k * (t * f + a * (1. + f)).sin(); all += k } sum / all };
        ([wave(0.) * reach, wave(2.4) * reach], 1. + reach)
    }
}

/// Fog that thickens with distance from the viewer or with height, in scenes with a real camera.
#[derive(Clone, Copy, Default)]
struct Fog { on: bool, start: f32, end: f32, thin: f32, thick: f32, color: [f32; 3] }
impl Fog {
    fn read(g: &Value, props: &Map<String, Value>, kind: &str) -> Self {
        let get = |k: &str| resolve(&g[format!("fog{kind}{k}")], props);
        let on = match get("") { Value::Bool(b) => b, v => num(&v, 0.) != 0. };
        Fog { on, start: num(&get("start"), 0.), end: num(&get("end"), 1000.), thin: num(&get("startdensity"), 0.).clamp(0., 1.), thick: num(&get("enddensity"), 1.).clamp(0., 1.), color: vec3(&get("color"), 1.) }
    }
    /// From start to end, never zero so that it can be divided by. Height fog may thicken downwards.
    fn span(&self) -> f32 { let d = self.end - self.start; if d.abs() < 1e-4 { 1e-4 } else { d } }
    fn at(&self, x: f32) -> f32 { if !self.on { return 0. } let k = ((x - self.start) / self.span()).clamp(0., 1.); self.thin + (self.thick - self.thin) * k * k }
}
/// How much of something at this place still shows through all the fog.
fn clear_of(fog: &[Fog; 2], eye: [f32; 3], p: [f32; 3]) -> f32 { let d = (0..3).map(|i| (p[i] - eye[i]).powi(2)).sum::<f32>().sqrt(); (1. - fog[0].at(d)) * (1. - fog[1].at(p[1])) }

/// How a surface answers to light, taken from its material.
struct Finish { /** Whether the scene's fog reaches it. */ fog: bool, /** Whether shadows fall on it. */ shaded: bool, lit: bool, normal: Option<Tex>, parts: Option<Tex>, maps: [i32; 4], metal: f32, rough: f32, glow: [f32; 3], tint: [f32; 3], /** How strongly it reflects, and whether a picture says where. */ mirror: [f32; 2] }
/// One piece of a 3D model with a single material.
struct Part { /** Distance from the middle to the farthest corner. */ reach: f32, /** Kept for models that move, to work out new positions. */ mesh: Option<model::Mesh>, shape: glow::VertexArray, buffers: [glow::Buffer; 2], corners: i32, tex: Tex, color: [f32; 4], blend: Option<Blend>, hides: bool, tests: bool, finish: Finish }
struct Light { id: i64, kind: f32, power: f32, radius: f32, falloff: f32, cone: [f32; 2], length: f32, casts: bool }
struct Lit { simple: shader_simple::Simple, at: HashMap<String, glow::UniformLocation>, /** Draws only depth, as seen by a light. */ outline: shader_simple::Simple, dark: (glow::Framebuffer, glow::Texture), /** Layers in the shadow texture. */ room: i32, nook: Option<Nook> }
const VIEWS: usize = 24;
/// Makes space for this many shadow views; one tiny empty view when there are none.
unsafe fn shade_room(gl: &glow::Context, tex: glow::Texture, views: i32, shade: i32) {
    let (size, views) = if views == 0 { (1, 1) } else { (shade, views) };
    gl.active_texture(glow::TEXTURE3); gl.bind_texture(glow::TEXTURE_2D_ARRAY, Some(tex));
    gl.tex_image_3d(glow::TEXTURE_2D_ARRAY, 0, glow::DEPTH_COMPONENT24 as i32, size, size, views, 0, glow::DEPTH_COMPONENT, glow::FLOAT, glow::PixelUnpackData::Slice(None));
    for (k, v) in [(glow::TEXTURE_MIN_FILTER, glow::LINEAR), (glow::TEXTURE_MAG_FILTER, glow::LINEAR), (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE), (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE), (glow::TEXTURE_COMPARE_MODE, glow::COMPARE_REF_TO_TEXTURE), (glow::TEXTURE_COMPARE_FUNC, glow::LEQUAL)] { gl.tex_parameter_i32(glow::TEXTURE_2D_ARRAY, k, v as i32) }
    gl.active_texture(glow::TEXTURE0);
}

#[derive(Clone)]
struct Tex { format: u32, id: glow::Texture, w: f32, h: f32, frames: Vec<Frame>, pages: Vec<glow::Texture>, page_size: [f32; 2] }
#[derive(Clone, Copy)]
struct Target { fbo: glow::Framebuffer, tex: glow::Texture, w: i32, h: i32 }
/// A surface for a copy of the picture so far, made the first time a layer needs it.
struct Spare { made: std::cell::OnceCell<Target>, like: Target, format: &'static str }
impl Spare {
    /// Making it changes which framebuffer and texture are bound, so ask for it before binding anything.
    fn get(&self, gl: &glow::Context) -> Target {
        // The frame has the same size and format, so this can only fail when memory runs out. Then layers read the frame itself.
        *self.made.get_or_init(|| surface(gl, self.like.w, self.like.h, self.format).unwrap_or(self.like))
    }
}
enum Input { Tex(Tex), Previous, Named(String), /** Another layer's finished image. */ Layer(i64) }
struct Pass { program: Program, values: HashMap<String, Vec<f32>>, inputs: Vec<(usize, Input)>, target: Option<String> }
/// One stage of an effect: a shader, or an exchange between two of its buffers.
enum Step { Draw(Pass), Copy(String, String), Swap(String, String) }
struct Effect { index: usize, on: bool, passes: Vec<Step>, fbos: HashMap<String, Target> }
enum Source { Tex(Tex), Below, Particles(Box<Particles>), Model(Vec<Part>, super::puppet::Skeleton) }
struct Layer { id: i64, hidden: bool, /** Whether it keeps light from what lies behind it. */ casts: bool, source: Source, origin: [f32; 3], scale: [f32; 3], angle: f32, size: [f32; 2], color: [f32; 4], depth: [f32; 2], blend: Blend, effects: Vec<Effect>, buffers: Option<[Target; 2]>, clock: Option<(String, f32, bool)>, /** Shifts the centre by this share of the size, for edge-aligned layers. */ anchor: [f32; 2], style: text::Style, puppet: Option<Box<Puppet>>, finish: Option<Box<Finish>> }
/// An object's own settings, before its parents are applied.
struct Node { origin: [f32; 3], scale: [f32; 3], angle: f32, /** Turns about x and y, which only matter in depth. */ tilt: [f32; 2], visible: bool, color: [f32; 3], bright: f32, alpha: f32, parent: Option<i64> }
fn node_of(o: &Value, props: &Map<String, Value>) -> Node {
    let at = |k: &str| resolve(&o[k], props);
    let turn = vec3(&at("angles"), 0.);
    Node { tilt: [turn[0], turn[1]], origin: vec3(&at("origin"), 0.), scale: vec3(&at("scale"), 1.), angle: turn[2], visible: at("visible") != Value::Bool(false),
        color: vec3(&at("color"), 1.), bright: num(&at("brightness"), 1.), alpha: num(&at("alpha"), 1.), parent: o["parent"].as_i64() }
}
fn world(nodes: &HashMap<i64, Node>, id: i64) -> ([f32; 3], [f32; 3], f32, bool) {
    let Some(n) = nodes.get(&id) else { return ([0.; 3], [1.; 3], 0., true) };
    let (mut origin, mut scale, mut angle, mut shown, mut up) = (n.origin, n.scale, n.angle, n.visible, n.parent);
    for _ in 0..32 {
        let Some(p) = up.and_then(|i| nodes.get(&i)) else { break };
        let (x, y, (sn, cs)) = (origin[0] * p.scale[0], origin[1] * p.scale[1], p.angle.sin_cos());
        origin = [p.origin[0] + x * cs - y * sn, p.origin[1] + x * sn + y * cs, 0.];
        for i in 0..3 { scale[i] *= p.scale[i] } angle += p.angle; shown &= p.visible; up = p.parent;
    }
    (origin, scale, angle, shown)
}
/// Where an object ends up in space, for models, lights and scenes with a real camera.
fn stand(nodes: &HashMap<i64, Node>, id: i64) -> Mat {
    let (mut m, mut up) = (IDENTITY, Some(id));
    for _ in 0..32 { let Some(n) = up.and_then(|i| nodes.get(&i)) else { break }; m = model::mul(&model::place(n.origin, [n.tilt[0], n.tilt[1], n.angle], n.scale), &m); up = n.parent; }
    m
}
impl Layer {
    fn full(&self, screen: [f32; 2]) -> bool { matches!(self.source, Source::Below) || self.size == screen }
    /// Where a picture lies in the scene. In flat scenes its centre is given, because parallax moves it.
    fn lies(&self, nodes: &HashMap<i64, Node>, deep: bool, [x, y]: [f32; 2]) -> Mat {
        if deep { return model::mul(&stand(nodes, self.id), &[self.size[0] / 2., 0., 0., 0., 0., -self.size[1] / 2., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.]) }
        let ((sn, cs), hw, hh) = (self.angle.sin_cos(), self.size[0] * self.scale[0] / 2., self.size[1] * self.scale[1] / 2.);
        [cs * hw, sn * hw, 0., 0., sn * hh, -cs * hh, 0., 0., 0., 0., 1., 0., x, y, self.origin[2], 1.]
    }
    fn covers(&self, p: [f32; 2]) -> bool {
        if self.hidden || matches!(self.source, Source::Particles(_) | Source::Model(..)) { return false }
        let (x, y, (sn, cs)) = (p[0] - self.origin[0], p[1] - self.origin[1], self.angle.sin_cos());
        (x * cs + y * sn).abs() <= (self.size[0] * self.scale[0] / 2.).abs() && (y * cs - x * sn).abs() <= (self.size[1] * self.scale[1] / 2.).abs()
    }
    fn settle(&mut self, nodes: &HashMap<i64, Node>) {
        let Some(n) = nodes.get(&self.id) else { return };
        let (o, s, a, shown) = world(nodes, self.id);
        self.origin = o; self.scale = s; self.angle = a; self.hidden = !shown;
        for i in 0..2 { self.origin[i] += self.anchor[i] * self.size[i] * s[i] }
        if !matches!(self.source, Source::Particles(_) | Source::Model(..)) { self.color = [n.color[0] * n.bright, n.color[1] * n.bright, n.color[2] * n.bright, n.alpha]; }
    }
}

/// Blend modes that the GPU can apply directly. `Mix` is any other, computed from a copy of the picture so far.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Blend { Normal, Add, Multiply, Screen, Mix(i64) }
fn blend_of(material: &Value, mode: &Value) -> Blend {
    match mode.as_i64().unwrap_or(0) { 2 => Blend::Multiply, 7 => Blend::Screen, 31 => Blend::Add, n @ 1..=32 => Blend::Mix(n), _ if material == "additive" => Blend::Add, _ => Blend::Normal }
}

/// How one particle system is drawn.
struct Look { fog: bool, tex: Tex, /** Drops and glass bend what is behind them: the normal map and how strongly. */ refract: Option<(Option<Tex>, f32)>, trail: Option<[f32; 3]>, frames: Playback, blend: Blend, /** Joined into a ribbon, with this many extra places between particles. */ rope: Option<usize>, /** Nearer particles look bigger, even in a flat scene. */ depth: bool, shown: bool }
type Particles = super::particles::System<Look>;
#[derive(Clone, Copy, PartialEq)]
enum Playback { Shared, Life(f32), Fixed }

pub struct Sound { pub data: Vec<u8>, pub volume: f32, pub repeat: bool }
/// How carefully scenes are drawn.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Quality { /** Lets scenes made for it go brighter than white. */ pub hdr: bool, /** Samples per dot for smooth edges; 0 or 1 for none. */ pub samples: i32, /** Large textures at half their size. */ pub half: bool, /** Width of a shadow picture; 0 for no shadows. */ pub shade: i32, /** Shadows blur with distance. */ pub soft: bool, /** Directions to look in for corners that light hardly reaches; 0 for none. */ pub around: i32, pub mirrors: bool }
impl Default for Quality { fn default() -> Self { Self { hdr: false, samples: 0, half: false, shade: 1024, soft: false, around: 0, mirrors: true } } }
pub struct Scene { /** When it was paused. */ held: Option<std::time::Instant>, quality: Quality, /** Where layers are drawn first when edges are smoothed. */ multi: Option<Target>, shake: Option<Shake>, /** Presses (true) and releases on the bare desktop, waiting for the next frame. */ pub buttons: Vec<bool>, /** What the Mac is playing right now. */ pub sound: Levels, /** The current song, and whether wallpapers may know it. */ pub song: (crate::media::Song, bool), told: Option<(u64, u64, bool)>, /** Kept only when scripts can add layers. */ kit: Option<Box<(Assets, Map<String, Value>)>>, loaded: HashMap<(String, bool), Tex>, camera: Camera, lights: Vec<Light>, lit: Option<Lit>, /** The light that is everywhere: from above, and from below. */ fog: [Fog; 2], bloom: Option<Bloom>, /** Whether to draw the scene's glow. */ pub glows: bool, /** Whether to mirror the picture, and how to change its colours. */ pub flip: bool, pub colors: crate::look::Colors, last_pass: (shader_simple::Simple, [glow::UniformLocation; 2]), /** Where the finished picture goes: the window, unless a test wants it. */ screen: Option<glow::Framebuffer>, ambient: [[f32; 3]; 2], cursor: [f32; 2], scripts: Option<Scripts>, dynamic: bool, nodes: HashMap<i64, Node>, /** Path layers. */ paths: HashMap<i64, Route>, /** The path and the picture that each particle layer is tied to. */ ties: HashMap<i64, [Option<i64>; 2]>, /** Solid places on those pictures, from −1 to 1. */ solid: HashMap<i64, Vec<[f32; 2]>>, feeds: HashSet<i64>, outputs: HashMap<i64, (glow::Texture, f32, f32)>, clips: Vec<(glow::Texture, Clip)>, pub sounds: Vec<Sound>, gl: glow::Context, simple: shader_simple::Simple, mixers: HashMap<i64, shader_simple::Simple>, w: f32, h: f32, clear: [f32; 4], layers: Vec<Layer>, blank: glow::Texture, /** The corner list for squares, and a second one refilled for each puppet. */ flat: glow::VertexArray, bent: (glow::VertexArray, glow::Buffer, glow::Buffer), frame: Target, copy: Spare, start: Instant, last: f32, parallax: f32, easing: f32, smooth: [f32; 2], pub skipped: Vec<String> }
mod shader_simple { pub struct Simple { pub id: glow::Program, pub m: glow::UniformLocation, pub r: glow::UniformLocation, pub c: glow::UniformLocation, pub k: glow::UniformLocation, pub f: glow::UniformLocation } }

const FEED: &str = "_rt_imageLayerComposite_";
fn feed_id(s: &str) -> Option<i64> { s.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok() }

fn floats(v: &Value) -> Vec<f32> {
    match v { Value::Number(n) => vec![n.as_f64().unwrap_or(0.) as f32], Value::Bool(b) => vec![*b as u8 as f32],
        Value::String(s) => s.split(|c: char| c == ',' || c.is_whitespace()).filter_map(|x| x.parse().ok()).collect(), Value::Array(a) => a.iter().flat_map(floats).collect(), _ => vec![] }
}
pub(super) fn vec3(v: &Value, d: f32) -> [f32; 3] { let f = floats(v); match f.len() { 0 => [d; 3], 1 => [f[0]; 3], _ => [f[0], f[1], f.get(2).copied().unwrap_or(d)] } }
pub(super) fn num(v: &Value, d: f32) -> f32 { floats(v).first().copied().unwrap_or(d) }

/// Values can be plain, or wrapped with a link to one of the wallpaper's user properties.
fn resolve(v: &Value, props: &Map<String, Value>) -> Value {
    let Some(o) = v.as_object().filter(|o| o.contains_key("value")) else { return v.clone() };
    let get = |n: &str| props.get(n).map(|p| p.get("value").unwrap_or(p).clone());
    match o.get("user") {
        Some(Value::String(n)) => get(n).unwrap_or_else(|| o["value"].clone()),
        Some(u) if u["name"].is_string() => match get(u["name"].as_str().unwrap_or("")) {
            Some(x) if !u["condition"].is_null() => Value::Bool(x == u["condition"] || x.as_str() == u["condition"].as_str() && x.is_string() || x.to_string().trim_matches('"') == u["condition"].to_string().trim_matches('"')),
            Some(x) => x, None => o["value"].clone() },
        _ => o["value"].clone(),
    }
}
/// Whether a picture is turned, or moves with the pointer far enough for one of its edges to be seen.
fn slanted_or_loose(at: [f32; 3], size: [f32; 2], scale: [f32; 3], angle: f32, travel: [f32; 2], scene: [f32; 2]) -> bool {
    let covers = (0..2).all(|i| { let half = (size[i] * scale[i] / 2.).abs(); at[i] - half + travel[i] <= 0. && at[i] + half - travel[i] >= scene[i] });
    angle != 0. || travel != [0.; 2] && !covers
}
fn crop(fit: &str, sx: f32, sy: f32) -> (f32, f32) { match fit { "stretch" => (1., 1.), "contain" => (sx.min(sy) / sx, sx.min(sy) / sy), _ => (sx.max(sy) / sx, sx.max(sy) / sy) } }
/// A unit quad (−1..1) placed in scene pixels, where y points up; output has the top row first.
fn place(x: f32, y: f32, hw: f32, hh: f32, angle: f32, w: f32, h: f32) -> Mat {
    let (s, c) = angle.sin_cos();
    let model = [c * hw, s * hw, 0., 0., s * hh, -c * hh, 0., 0., 0., 0., 1., 0., x, y, 0., 1.];
    model::mul(&[2. / w, 0., 0., 0., 0., -2. / h, 0., 0., 0., 0., 1., 0., -1., 1., 0., 1.], &model)
}

unsafe fn simple_program(gl: &glow::Context, frag: &str) -> Result<shader_simple::Simple> {
    let (id, _) = shader::link(gl, VERT, frag)?;
    let loc = |n| gl.get_uniform_location(id, n).ok_or_else(|| anyhow!("missing uniform {n}"));
    let simple = shader_simple::Simple { id, m: loc("m")?, r: loc("r")?, c: loc("c")?, k: loc("k")?, f: loc("f")? };
    gl.use_program(Some(id)); gl.uniform_1_i32(Some(&loc("n")?), 1); gl.uniform_1_i32(Some(&loc("b")?), 2);
    Ok(simple)
}

impl Scene {
    /// Prepares a blend mode using the formulas in the engine's own files.
    fn mixer(&mut self, a: &Assets, blend: Blend) -> Blend {
        let Blend::Mix(n) = blend else { return blend };
        if self.mixers.contains_key(&n) { return blend }
        let made = a.read("shaders/common_blending.h").and_then(|t| {
            let head = format!("{}#define BLENDMODE {n}\n{}\n", shader::PRELUDE, String::from_utf8_lossy(&t));
            let body = FRAG.trim_start_matches("#version 410 core\n").trim_end().strip_suffix('}').unwrap_or_default();
            unsafe { simple_program(&self.gl, &format!("{head}{body} if(k==3)o=vec4(ApplyBlending({n},texelFetch(b,ivec2(gl_FragCoord.xy),0).rgb,o.rgb,o.a),1.);}}")) }
        });
        match made { Ok(p) => { self.mixers.insert(n, p); blend } Err(e) => { self.skipped.push(format!("blend mode {n}: {e:#}")); Blend::Normal } }
    }

    #[cfg(test)] pub fn load(gl: glow::Context, dir: &Path, engine: Option<&Path>, props: &Map<String, Value>) -> Result<Self> { Self::load_with(gl, dir, None, engine, props, Quality::default()) }
    /// Whether a scene is made for HDR screens and has a glow to show on them.
    pub fn is_hdr(dir: &Path, engine: Option<&Path>, props: &Map<String, Value>) -> bool {
        Assets::open(dir, engine).and_then(|a| a.json("scene.json")).is_ok_and(|s| ["hdr", "bloom"].iter().all(|k| resolve(&s["general"][*k], props) == true))
    }
    /// Can take a scene that is still being edited in place of the one in the folder.
    pub fn load_with(gl: glow::Context, dir: &Path, scene: Option<&Value>, engine: Option<&Path>, props: &Map<String, Value>, quality: Quality) -> Result<Self> {
        let hdr = quality.hdr;
        let assets = Assets::open(dir, engine)?;
        let root = match scene { Some(s) => s.clone(), None => assets.json("scene.json").or_else(|_| assets.json("gifscene.json"))? };
        let g = &root["general"];
        let mut objects = root["objects"].as_array().cloned().unwrap_or_default();
        for (i, o) in objects.iter_mut().enumerate() { if o["id"].as_i64().is_none() { if let Some(m) = o.as_object_mut() { m.insert("id".into(), (-(i as i64) - 2).into()); } } }
        let proj = &g["orthogonalprojection"];
        let (w, h) = (num(&proj["width"], 1920.).clamp(16., 8192.), num(&proj["height"], 1080.).clamp(16., 8192.));
        let set = |k: &str, d: f32| { let v = resolve(&g[k], props); if v.is_null() { d } else { num(&v, d) } };
        let camera = if proj.is_object() || proj["auto"] == true || root["camera"]["eye"].is_null() { Camera::flat(w, h) } else {
            let c = &root["camera"];
            Camera::deep(vec3(&resolve(&c["eye"], props), 0.), vec3(&resolve(&c["center"], props), 0.), vec3(&resolve(&c["up"], props), 0.), set("fov", 50.) / set("zoom", 1.).max(0.01), w / h, set("nearz", 0.1), set("farz", 10000.))
        };
        let ambient = [vec3(&resolve(&g["ambientcolor"], props), 0.3), vec3(&resolve(&g["skylightcolor"], props), 0.3)];
        let fog = if camera.deep { [Fog::read(g, props, "distance"), Fog::read(g, props, "height")] } else { Default::default() };
        let cc = vec3(&resolve(&g["clearcolor"], props), 0.);
        unsafe {
            let simple = simple_program(&gl, FRAG)?;
            let vao = gl.create_vertex_array().map_err(|e| anyhow!(e))?;
            gl.bind_vertex_array(Some(vao));
            let vbo = gl.create_buffer().map_err(|e| anyhow!(e))?;
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            let quad: [f32; 20] = [-1., -1., 0., 0., 0., 1., -1., 0., 1., 0., -1., 1., 0., 0., 1., 1., 1., 0., 1., 1.];
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &quad.iter().flat_map(|f| f.to_ne_bytes()).collect::<Vec<_>>(), glow::STATIC_DRAW);
            gl.enable_vertex_attrib_array(0); gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, 20, 0);
            gl.enable_vertex_attrib_array(1); gl.vertex_attrib_pointer_f32(1, 2, glow::FLOAT, false, 20, 12);
            let bloom = Bloom::read(&gl, g, props, w as i32, h as i32, hdr)?;
            // Without a glow nothing should pass white.
            let hdr = bloom.as_ref().is_some_and(|b| b.wide.is_some());
            let format = if hdr { HDR } else { "" };
            let frame = surface(&gl, w as i32, h as i32, format)?;
            let copy = Spare { made: Default::default(), like: frame, format };
            let (multi, color) = smooth(&gl, &frame, quality.samples, if hdr { glow::RGBA16F } else { glow::RGBA8 }).unzip();
            let parallax = if resolve(&g["cameraparallax"], props).as_bool().unwrap_or(false) { num(&resolve(&g["cameraparallaxamount"], props), 0.5) * num(&resolve(&g["cameraparallaxmouseinfluence"], props), 0.5) } else { 0. };
            let last_pass = {
                let (id, _) = super::shader::link(&gl, VERT, "#version 410 core\nin vec2 uv; out vec4 o; uniform sampler2D t; uniform mat3 turn; uniform vec3 add; void main(){ o=vec4(turn*texture(t,uv).rgb+add,1.); }")?;
                let of = |n: &str| gl.get_uniform_location(id, n).ok_or_else(|| anyhow!("missing uniform {n}"));
                (shader_simple::Simple { id, m: of("m")?, r: of("r")?, c: of("m")?, k: of("m")?, f: of("m")? }, [of("turn")?, of("add")?])
            };
            // How long the view takes to catch up with the pointer.
            let easing = 1. / set("cameraparallaxdelay", 0.1).clamp(0.02, 20.);
            let blank = upload(&gl, 1, 1, &[0; 4], false, false)?;
            let bent = (gl.create_vertex_array().map_err(|e| anyhow!(e))?, gl.create_buffer().map_err(|e| anyhow!(e))?, gl.create_buffer().map_err(|e| anyhow!(e))?);
            gl.bind_vertex_array(Some(bent.0)); gl.bind_buffer(glow::ARRAY_BUFFER, Some(bent.1)); gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(bent.2));
            gl.enable_vertex_attrib_array(0); gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 16, 0);
            gl.enable_vertex_attrib_array(1); gl.vertex_attrib_pointer_f32(1, 2, glow::FLOAT, false, 16, 8);
            gl.bind_vertex_array(Some(vao));
            let shake = (resolve(&g["camerashake"], props) == true).then(|| Shake { size: set("camerashakeamplitude", 0.5).clamp(0., 10.), speed: set("camerashakespeed", 3.).clamp(0., 50.), rough: set("camerashakeroughness", 1.).clamp(0., 10.) });
            let mut s = Scene { held: None, quality, multi, shake, buttons: vec![], sound: crate::audio::SILENCE, song: Default::default(), told: None, kit: None, loaded: HashMap::new(), camera, lights: vec![], lit: None, ambient, fog, flip: false, colors: crate::look::PLAIN, last_pass, screen: None, bloom, glows: std::env::var_os("DP_PLAIN").is_none(), easing, cursor: [0.; 2], scripts: None, dynamic: false, nodes: HashMap::new(), paths: HashMap::new(), ties: HashMap::new(), solid: HashMap::new(), blank, flat: vao, bent, feeds: HashSet::new(), outputs: HashMap::new(), clips: vec![], sounds: vec![], gl, simple, mixers: HashMap::new(), w, h, clear: [cc[0], cc[1], cc[2], 1.], layers: vec![], frame, copy, start: Instant::now(), last: 0., parallax, smooth: [0.; 2], skipped: vec![] };
            for o in &objects {
                s.nodes.insert(o["id"].as_i64().unwrap_or(-1), node_of(o, props)); s.connect(o);
            }
            match Scripts::new(&assets, &objects, props, [w, h], |v| resolve(v, props)) {
                Ok(Some((x, problems))) => { s.scripts = Some(x); s.dynamic = true; s.skipped.extend(problems) }
                Ok(None) => {} Err(e) => s.skipped.push(format!("{e:#}")),
            }
            for o in &objects { let text = o.to_string(); s.feeds.extend(text.split(FEED).skip(1).filter_map(feed_id)); }
            for o in &objects {
                let name = o["name"].as_str().unwrap_or("layer").to_string();
                match s.layer(&assets, o, props) { Ok(Some(l)) => s.layers.push(l), Ok(None) => {}, Err(e) => s.skipped.push(format!("{name}: {e:#}")) }
            }
            if s.scripts.as_ref().is_some_and(|x| x.builds) { s.kit = Some(Box::new((assets, props.clone()))) }
            if !s.jagged() {
                if let Some(m) = s.multi.take() { s.gl.delete_framebuffer(m.fbo) }
                if let Some(c) = color { s.gl.delete_renderbuffer(c) }
            }
            Ok(s)
        }
    }

    /// Whether smoothing could show: anything but still, upright pictures may have slanted or moving edges.
    fn jagged(&self) -> bool {
        self.camera.deep || self.lit.is_some() || self.dynamic || self.scripts.is_some() || self.kit.is_some() || !self.ties.is_empty() || !self.paths.is_empty()
            || self.layers.iter().any(|l| {
                let travel = [0, 1].map(|i| (l.depth[i] * self.parallax * [self.w, self.h][i] * 0.05).abs());
                l.puppet.is_some() || !matches!(l.source, Source::Tex(_) | Source::Below) || slanted_or_loose(l.origin, l.size, l.scale, l.angle, travel, [self.w, self.h])
            })
    }

    /// Reads a particle system and the ones its particles set off. Also gives how many seconds it should already have run.
    fn particles(&mut self, a: &Assets, file: &str, over: &Value, when: When, copies: usize, level: usize) -> Result<(Particles, f32)> {
        let def = a.json(file)?;
        let mat = a.json(def["material"].as_str().unwrap_or_default())?;
        let pass = &mat["passes"][0];
        let tex = self.picture(a, pass["textures"][0].as_str().unwrap_or("util/white"))?;
        let refract = if pass["combos"]["REFRACT"] == 1 {
            let normal = pass["textures"][1].as_str().map(|n| self.texture(a, n)).transpose()?;
            Some((normal, num(&pass["constantshadervalues"]["ui_editor_properties_refract_amount"], 0.05)))
        } else { None };
        let how = def["renderer"].as_array().cloned().unwrap_or_default();
        let find = |n: &str| how.iter().find(|r| r["name"] == n);
        let trail = find("spritetrail").map(|r| [num(&r["length"], 0.05), num(&r["minlength"], 0.), num(&r["maxlength"], 10.)]);
        let rope = find("rope").or(find("ropetrail")).map(|r| num(&r["subdivision"], 3.).clamp(0., 8.) as usize);
        let frames = match def["animationmode"].as_str() { Some("randomframe") => Playback::Fixed, Some("sequence") => Playback::Life(num(&def["sequencemultiplier"], 1.)), _ => Playback::Shared };
        let look = Look { fog: pass["combos"]["FOG"] != 0, tex, refract, trail, frames, blend: blend_of(&pass["blending"], &Value::Null), rope, depth: def["flags"].as_i64().unwrap_or(0) & 4 != 0, shown: !how.is_empty() };
        let mut p = Particles::new(&def, over.clone(), look, when, copies);
        p.room = [self.w, self.h];
        for c in def["children"].as_array().into_iter().flatten().filter(|_| level < 4) {
            let Some(file) = c["name"].as_str() else { continue };
            let when = match c["type"].as_str() { Some("eventspawn") => When::Born, Some("eventfollow") => When::Alive, Some("eventdeath") => When::Dead, _ => When::Always };
            let copies = if when == When::Always { copies } else { num(&c["maxcount"], 20.).max(1.) as usize };
            match self.particles(a, file, over, when, copies, level + 1) {
                Ok((mut system, _)) => { system.scale = vec3(&c["scale"], 1.); let flags = c["flags"].as_i64().unwrap_or(0); p.adopt(Child { lead: (flags & 1 != 0).then(|| c["controlpointstartindex"].as_u64().unwrap_or(0) as usize), again: flags & 2 != 0, when, chance: num(&c["probability"], 1.), offset: vec3(&c["origin"], 0.), system }) }
                Err(e) => self.skipped.push(format!("{file}: {e:#}")),
            }
        }
        Ok((p, num(&def["starttime"], 0.).clamp(0., 20.)))
    }

    fn layer(&mut self, a: &Assets, o: &Value, props: &Map<String, Value>) -> Result<Option<Layer>> {
        let at = |o: &Value, k: &str| resolve(&o[k], props);
        // A hidden layer still has to be drawn when another layer uses its image.
        let id = o["id"].as_i64().unwrap_or(-1);
        let feeds = self.feeds.contains(&id);
        let (mut origin, mut scale, mut angle, shown) = world(&self.nodes, id);
        let hidden = !shown;
        // Scripts may reveal any layer later, so those scenes load all of them.
        // So does one whose shape particles are born from.
        let shape = self.ties.values().any(|t| t[1] == Some(id));
        if hidden && !feeds && !shape && !self.dynamic { return Ok(None) }
        let mut anchor = [0.; 2];
        let pd = floats(&at(o, "parallaxDepth"));
        let depth = [pd.first().copied().unwrap_or(1.), pd.get(1).or(pd.first()).copied().unwrap_or(1.)];
        if let Some(file) = o["particle"].as_str() {
            let mut over = o["instanceoverride"].clone();
            if let Some(m) = over.as_object_mut() { m.remove("id"); for v in m.values_mut() { *v = resolve(v, props) } }
            let (mut p, warm) = self.particles(a, file, &over, When::Always, 1, 0)?;
            // Scenes ask for particles that are already in the air when they open.
            for _ in 0..(warm * 15.) as usize { p.step(1. / 15., None, origin) }
            return Ok(Some(Layer { id, hidden, casts: false, source: Source::Particles(Box::new(p)), origin, scale, angle, size: [0.; 2], color: [1.; 4], depth, blend: Blend::Normal, effects: vec![], buffers: None, clock: None, anchor, style: Default::default(), puppet: None, finish: None }));
        }
        let Some(file) = o["image"].as_str() else {
            if let Some(list) = o["sound"].as_array() {
                let repeat = o["playbackmode"].as_str().unwrap_or("loop") != "single";
                if let Some(f) = list.iter().find_map(|f| f.as_str()) { self.sounds.push(Sound { data: a.read(f)?, volume: num(&at(o, "volume"), 1.), repeat }) }
                return Ok(None);
            }
            if !o["text"].is_null() {
                // If its script can't run, the most common one is a clock, so that is drawn natively.
                let script = o["text"]["script"].as_str().unwrap_or("");
                let scripted = self.dynamic;
                let is_clock = !self.scripts.as_ref().is_some_and(|s| s.drives(id, "text")) && script.contains("getHours") && script.contains("getMinutes");
                let words = if is_clock { text::clock() } else { at(o, "text").as_str().unwrap_or("").to_string() };
                if words.trim().is_empty() && !scripted { return Ok(None) }
                let points = num(&at(o, "pointsize"), 32.);
                let name = o["font"].as_str().unwrap_or("systemfont_arial");
                let side = match at(o, "horizontalalign").as_str() { Some("left") => -1., Some("right") => 1., _ => 0. };
                let style = text::Style::new(name, a.read(name).ok(), side, (o["limitwidth"] == true).then(|| num(&at(o, "maxwidth"), 500.)));
                let (tex, size) = self.words(if words.is_empty() { " " } else { &words }, points, &style)?;
                match at(o, "verticalalign").as_str() { Some("top") => anchor[1] = -0.5, Some("bottom") => anchor[1] = 0.5, _ => {} }
                match o["horizontalalign"].as_str() { Some("left") => anchor[0] = 0.5, Some("right") => anchor[0] = -0.5, _ => {} }
                for i in 0..2 { origin[i] += anchor[i] * size[i] * scale[i] }
                let c = vec3(&at(o, "color"), 1.);
                return Ok(Some(Layer { id, hidden, casts: at(o, "castshadow") == true, source: Source::Tex(tex), origin, scale, angle, size, color: [c[0], c[1], c[2], num(&at(o, "alpha"), 1.)], depth, blend: self.mixer(a, blend_of(&Value::Null, &at(o, "colorBlendMode"))), effects: vec![], buffers: None, clock: (is_clock || scripted).then_some((words, points, is_clock)), anchor, style, puppet: None, finish: None }));
            }
            if let Some(kind) = o["light"].as_str() {
                let kind = match kind { "lspot" => 1., "ltube" => 2., "ldirectional" => 3., _ => 0. };
                let cone = [num(&at(o, "outercone"), 45.), num(&at(o, "innercone"), 30.)].map(|d| (d.to_radians() / 2.).cos());
                self.lights.push(Light { id, kind, power: num(&at(o, "intensity"), 1.), radius: num(&at(o, "radius"), 100.), falloff: num(&at(o, "exponent"), 2.), cone, length: num(&at(o, "length"), 0.), casts: at(o, "castshadow") == true });
                self.prepare_light()?;
                return Ok(None);
            }
            let Some(file) = o["model"].as_str() else { return Ok(None) };
            let mut parts = vec![];
            let plays: Vec<Value> = o["animationlayers"].as_array().into_iter().flatten().map(|l| Value::Object(l.as_object().into_iter().flatten().map(|(k, v)| (k.clone(), resolve(v, props))).collect())).collect();
            let (meshes, bones) = model::read(&a.read(file)?, &plays)?;
            for m in meshes {
                let mat = a.json(&m.material)?;
                let pass = &mat["passes"][0];
                let tex = self.texture(a, pass["textures"][0].as_str().unwrap_or("util/white"))?;
                let finish = self.finish(a, pass, true, props)?;
                let value = |k: &str| resolve(&pass["constantshadervalues"][k], props);
                let c = vec3(&value("color"), 1.);
                let bytes = |v: Vec<[u8; 4]>| v.concat();
                let (shape, buffers) = unsafe {
                    let gl = &self.gl;
                    let shape = gl.create_vertex_array().map_err(|e| anyhow!(e))?;
                    let made = [gl.create_buffer().map_err(|e| anyhow!(e))?, gl.create_buffer().map_err(|e| anyhow!(e))?];
                    gl.bind_vertex_array(Some(shape));
                    gl.bind_buffer(glow::ARRAY_BUFFER, Some(made[0])); gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes(m.vertices.iter().map(|v| v.to_ne_bytes()).collect()), glow::STATIC_DRAW);
                    gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(made[1])); gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, &bytes(m.indices.iter().map(|v| v.to_ne_bytes()).collect()), glow::STATIC_DRAW);
                    for (slot, n, from) in [(0, 3, 0), (2, 3, 12), (3, 4, 24), (1, 2, 40)] { gl.enable_vertex_attrib_array(slot); gl.vertex_attrib_pointer_f32(slot, n, glow::FLOAT, false, model::FLOATS as i32 * 4, from) }
                    gl.bind_vertex_array(Some(self.flat));
                    (shape, made)
                };
                let blend = match pass["blending"].as_str() { None | Some("normal" | "disabled") => None, _ => Some(blend_of(&pass["blending"], &Value::Null)) };
                parts.push(Part { reach: m.vertices.chunks_exact(model::FLOATS).map(|v| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()).fold(0., f32::max), corners: m.indices.len() as i32, mesh: (bones.moves() && !m.follows.is_empty()).then_some(m), shape, buffers, tex, color: [c[0], c[1], c[2], num(&value("alpha"), 1.)], blend, hides: pass["depthwrite"] != "disabled", tests: pass["depthtest"] != "disabled", finish });
            }
            self.prepare_light()?;
            return Ok(Some(Layer { id, hidden, casts: at(o, "castshadow") != false, source: Source::Model(parts, bones), origin, scale, angle, size: [0.; 2], color: [1.; 4], depth, blend: Blend::Normal, effects: vec![], buffers: None, clock: None, anchor, style: Default::default(), puppet: None, finish: None }));
        };
        let model = a.json(file)?;
        let full = model["fullscreen"] == true;
        let mat = model["material"].as_str().map(|m| a.json(m)).transpose()?.unwrap_or_default();
        let pass = &mat["passes"][0];
        let below = file.contains("composelayer") || file.contains("fullscreenlayer") || file.contains("projectlayer");
        let source = if below { Source::Below } else { Source::Tex(match pass["textures"][0].as_str() { Some(t) => self.picture(a, t)?, None => self.picture(a, "util/white")? }) };
        let natural = match &source { Source::Tex(t) => [t.w, t.h], _ => [self.w, self.h] };
        let sz = floats(&at(o, "size"));
        let size = if full { origin = [self.w / 2., self.h / 2., 0.]; scale = [1.; 3]; angle = 0.;
            if let Some(n) = self.nodes.get_mut(&id) { n.origin = origin; n.scale = scale; n.angle = 0.; n.parent = None; }
            [self.w, self.h] } else if sz.len() > 1 { [sz[0], sz[1]] } else { [num(&model["width"], natural[0]), num(&model["height"], natural[1])] };
        let align = o["alignment"].as_str().unwrap_or("center");
        if align.contains("left") { anchor[0] = 0.5 } if align.contains("right") { anchor[0] = -0.5 }
        if align.contains("top") { anchor[1] = -0.5 } if align.contains("bottom") { anchor[1] = 0.5 }
        for i in 0..2 { origin[i] += anchor[i] * size[i] * scale[i] }
        let (c, b) = (vec3(&at(o, "color"), 1.), num(&at(o, "brightness"), 1.));
        let mut layer = Layer { id, hidden, casts: !below && at(o, "castshadow") == true, source, origin, scale, angle, size, color: [c[0] * b, c[1] * b, c[2] * b, num(&at(o, "alpha"), 1.)], depth, blend: self.mixer(a, blend_of(&pass["blending"], &at(o, "colorBlendMode"))), effects: vec![], buffers: None, clock: None, anchor, style: Default::default(), puppet: None, finish: None };
        if let Some(f) = model["puppet"].as_str() {
            // The playback settings can be linked to the wallpaper's own properties.
            let plays: Vec<Value> = o["animationlayers"].as_array().into_iter().flatten().map(|l| Value::Object(l.as_object().into_iter().flatten().map(|(k, v)| (k.clone(), resolve(v, props))).collect())).collect();
            match a.read(f).and_then(|b| Puppet::read(&b, &plays)) { Ok(p) => layer.puppet = Some(Box::new(p)), Err(e) => self.skipped.push(format!("{}: puppet: {e:#}", o["name"].as_str().unwrap_or("layer"))) }
        }
        let (bw, bh) = ((size[0].abs() as i32).clamp(1, 4096), (size[1].abs() as i32).clamp(1, 4096));
        for (index, e) in o["effects"].as_array().into_iter().flatten().enumerate() {
            let on = at(e, "visible") != Value::Bool(false);
            if !on && !self.dynamic { continue }
            match self.effect(a, e, bw, bh, props) { Ok(x) => layer.effects.push(Effect { index, on, ..x }), Err(_) if !on => {} Err(err) => self.skipped.push(format!("{}: effect {err:#}", o["name"].as_str().unwrap_or("layer"))) }
        }
        // A capture layer with nothing to change would only redraw what is already there.
        if below && layer.effects.is_empty() && !feeds { return Ok(None) }
        if !below && (pass["combos"]["LIGHTING"] == 1 || pass["combos"]["REFLECTION"] == 1 || self.fog.iter().any(|f| f.on)) {
            self.prepare_light()?;
            layer.finish = Some(Box::new(self.finish(a, pass, false, props)?));
        }
        if feeds || !layer.effects.is_empty() || layer.finish.is_some() { layer.buffers = Some([target(&self.gl, bw, bh)?, target(&self.gl, bw, bh)?]) }
        Ok(Some(layer))
    }

    /// Remembers paths, and which layers particles are tied to.
    fn connect(&mut self, o: &Value) {
        let id = o["id"].as_i64().unwrap_or(-1);
        if let Some(r) = Route::read(&o["path"]) { self.paths.insert(id, r); }
        let to = |kind: &str| o["dependencies"].as_array().into_iter().flatten().find(|d| d["type"] == kind).and_then(|d| d["id"].as_i64());
        let ties = [to("path"), to("emitterimage")]; if ties.iter().any(|t| t.is_some()) { self.ties.insert(id, ties); }
    }
    /// Tells particles where the path and picture they are tied to are now, because layers can move.
    fn tie(&mut self, t: f32) {
        let screen = [self.w, self.h];
        for i in 0..self.layers.len() {
            let Some([path, image]) = self.ties.get(&self.layers[i].id).copied() else { continue };
            let Source::Particles(p) = &self.layers[i].source else { continue };
            let from = model::undo(&stand(&self.nodes, self.layers[i].id));
            let route = path.and_then(|id| self.paths.get(&id).map(|r| r.seen(&model::mul(&from, &stand(&self.nodes, id)))));
            let mut spots = vec![];
            if let Some(l) = image.filter(|_| p.wants_spots()).and_then(|id| self.layers.iter().find(|l| l.id == id)) {
                if !self.solid.contains_key(&l.id) { let found = unsafe { solid(&self.gl, &self.simple, self.flat, self.bent, l, t) }.unwrap_or_default(); self.solid.insert(l.id, found); }
                let m = model::mul(&from, &l.lies(&self.nodes, self.camera.deep && !l.full(screen), [l.origin[0], l.origin[1]]));
                spots = self.solid[&l.id].iter().map(|q| std::array::from_fn(|r| m[r] * q[0] + m[4 + r] * q[1] + m[12 + r])).collect();
            }
            if let Source::Particles(p) = &mut self.layers[i].source { p.tie(route, spots) }
        }
    }

    /// Lighting needs its own shader and a depth buffer, made the first time something asks for them.
    fn prepare_light(&mut self) -> Result<()> {
        if self.lit.is_some() { return Ok(()) }
        unsafe {
            let gl = &self.gl;
            let (id, uniforms) = shader::link(gl, LIT_VERT, LIT_FRAG)?;
            let at: HashMap<String, glow::UniformLocation> = uniforms.into_iter().map(|(n, _, l)| (n.trim_end_matches("[0]").to_string(), l)).collect();
            let loc = |n: &str| at.get(n).copied().ok_or_else(|| anyhow!("missing uniform {n}"));
            gl.use_program(Some(id)); gl.uniform_1_i32(Some(&loc("n")?), 1); gl.uniform_1_i32(Some(&loc("b")?), 2);
            for n in ["w", "low", "high", "tint", "glow", "surface", "maps", "count", "where_", "light", "aim", "tail", "first", "sees", "view", "mirror", "foggy", "haze", "mist"] { loc(n)?; }
            gl.uniform_1_i32(Some(&loc("nook")?), 14); gl.uniform_1_i32(Some(&loc("dark")?), 3); gl.uniform_1_i32(Some(&loc("gaps")?), 15); gl.uniform_1_i32(Some(&loc("soft")?), self.quality.soft as i32);
            // Soft shadows also read the plain distances, from a slot that no effect uses.
            let plain = gl.create_sampler().map_err(|e| anyhow!(e))?; gl.bind_sampler(15, Some(plain));
            for (k, v) in [(glow::TEXTURE_MIN_FILTER, glow::NEAREST), (glow::TEXTURE_MAG_FILTER, glow::NEAREST), (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE), (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE), (glow::TEXTURE_COMPARE_MODE, glow::NONE)] { gl.sampler_parameter_i32(plain, k, v as i32) } gl.uniform_1_i32(Some(&loc("behind")?), 4);
            // Pictures cast a shadow where they are at least half solid; an opacity above 1 means solid all over.
            let (o, _) = shader::link(gl, VERT, "#version 410 core\nin vec2 uv; uniform sampler2D t; uniform vec4 c; void main(){ if(c.a<=1.&&texture(t,uv).a*c.a<.5) discard; }")?;
            let of = |n: &str| gl.get_uniform_location(o, n).ok_or_else(|| anyhow!("missing uniform {n}"));
            // It has no use for the last two, so they repeat another.
            let outline = shader_simple::Simple { id: o, m: of("m")?, r: of("r")?, c: of("c")?, k: of("m")?, f: of("m")? };
            let nook = if self.quality.around > 0 { Some(Nook::new(gl, &self.frame)?) } else { None };
            let dark = (gl.create_framebuffer().map_err(|e| anyhow!(e))?, gl.create_texture().map_err(|e| anyhow!(e))?);
            shade_room(gl, dark.1, 0, 1);
            let simple = shader_simple::Simple { id, m: loc("m")?, r: loc("r")?, c: loc("c")?, k: loc("k")?, f: loc("f")? };
            let depth = gl.create_renderbuffer().map_err(|e| anyhow!(e))?;
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(depth));
            // Depth has to match the colours, sample for sample.
            match &self.multi { Some(_) => gl.renderbuffer_storage_multisample(glow::RENDERBUFFER, self.quality.samples, glow::DEPTH_COMPONENT24, self.frame.w, self.frame.h), None => gl.renderbuffer_storage(glow::RENDERBUFFER, glow::DEPTH_COMPONENT24, self.frame.w, self.frame.h) }
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.multi.as_ref().unwrap_or(&self.frame).fbo));
            gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, glow::DEPTH_ATTACHMENT, glow::RENDERBUFFER, Some(depth));
            if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE { bail!("Could not create a depth buffer") }
            self.lit = Some(Lit { simple, at, outline, dark, room: 0, nook });
        }
        Ok(())
    }

    fn finish(&mut self, a: &Assets, pass: &Value, solid: bool, props: &Map<String, Value>) -> Result<Finish> {
        let value = |k: &str| resolve(&pass["constantshadervalues"][k], props);
        let has = |k: &str| pass["combos"][k] == 1;
        let normal = pass["textures"][1].as_str().map(|n| self.texture(a, n)).transpose()?;
        let parts = pass["textures"][2].as_str().map(|n| self.texture(a, n)).transpose()?;
        // Two-channel maps keep x and y in red and green; compressed ones in opacity and green.
        let kind = normal.as_ref().map_or(0, |t| match t.format { 8 => 1, 4..=7 => 3, _ => 2 });
        let normal_map = normal.is_some();
        let on = |k: &str| (parts.is_some() && has(k)) as i32;
        let mirror = if self.quality.mirrors && has("REFLECTION") && (solid || normal_map) { [num(&value("reflectivity"), 1.), on("REFLECTION_MAP") as f32] } else { [0.; 2] };
        let maps = [kind, on("METALLIC_MAP"), on("ROUGHNESS_MAP"), on("EMISSIVE_MAP")];
        let bright = num(&value("emissivebrightness"), 1.);
        Ok(Finish { fog: pass["combos"]["FOG"] != 0, shaded: pass["shader"].as_str().is_none_or(|n| !n.starts_with("billboard")) || has("RECEIVESHADOWS"), lit: if solid { pass["combos"]["LIGHTING"] != 0 } else { has("LIGHTING") }, normal, parts, maps, metal: num(&value("metallic"), 0.), rough: num(&value("roughness"), 0.7), glow: vec3(&value("emissivecolor"), 1.).map(|v| v * bright), tint: if solid { [1.; 3] } else { vec3(&value("speculartint"), 1.) },
            mirror })
    }

    fn effect(&mut self, a: &Assets, e: &Value, w: i32, h: i32, props: &Map<String, Value>) -> Result<Effect> {
        let def = a.json(e["file"].as_str().unwrap_or_default())?;
        let mut fbos = HashMap::new();
        for f in def["fbos"].as_array().into_iter().flatten() {
            let s = num(&f["scale"], 1.).max(1.);
            fbos.insert(f["name"].as_str().unwrap_or_default().to_string(), surface(&self.gl, ((w as f32 / s) as i32).max(1), ((h as f32 / s) as i32).max(1), f["format"].as_str().unwrap_or_default())?);
        }
        let mut passes = vec![];
        let mut i = 0; // The scene's own settings are listed per shader, so exchanges are not counted.
        for p in def["passes"].as_array().into_iter().flatten() {
            let Some(mat) = p["material"].as_str() else {
                let (from, to) = (p["source"].as_str().unwrap_or_default().to_string(), p["target"].as_str().unwrap_or_default().to_string());
                passes.push(match p["command"].as_str() { Some("copy") => Step::Copy(from, to), Some("swap") => Step::Swap(from, to), _ => bail!("{} uses an unsupported command", e["file"]) });
                continue;
            };
            let mat = a.json(mat)?;
            let (base, over) = (&mat["passes"][0], &e["passes"][i]);
            i += 1;
            let mut names: BTreeMap<usize, String> = BTreeMap::new();
            let mut combos = BTreeMap::new();
            let mut constants: HashMap<String, Value> = HashMap::new();
            for src in [base, over] {
                for (n, t) in src["textures"].as_array().into_iter().flatten().enumerate() { if let Some(t) = t.as_str() { names.insert(n, t.into()); } }
                for (k, v) in src["combos"].as_object().into_iter().flatten() { combos.insert(k.clone(), v.as_i64().unwrap_or(0)); }
                for (k, v) in src["constantshadervalues"].as_object().into_iter().flatten() { constants.insert(k.to_lowercase(), resolve(v, props)); }
            }
            let mut inputs: Vec<(usize, Input)> = vec![];
            for b in p["bind"].as_array().into_iter().flatten() {
                let n = b["name"].as_str().unwrap_or("previous");
                inputs.push((b["index"].as_u64().unwrap_or(0) as usize, if n == "previous" || n == "prev" { Input::Previous } else { Input::Named(n.into()) }));
            }
            if !inputs.iter().any(|(s, _)| *s == 0) { inputs.push((0, Input::Previous)) }
            for (n, t) in &names { if inputs.iter().any(|(s, _)| s == n) { continue } inputs.push((*n, if let Some(id) = t.strip_prefix(FEED).and_then(feed_id) { Input::Layer(id) } else if t.starts_with("_rt_") {
                // Scenes add a suffix of their own to the buffer names an effect declares.
                match fbos.keys().filter(|k| t.starts_with(k.as_str())).max_by_key(|k| k.len()) { Some(k) => Input::Named(k.clone()), None => Input::Previous }
            } else { Input::Tex(self.texture(a, t)?) })) }
            let bound: Vec<usize> = inputs.iter().map(|(s, _)| *s).collect();
            let name = base["shader"].as_str().unwrap_or_default();
            for (n, t) in shader::sources(a, name, &combos, &bound)?.3.textures { if !bound.contains(&n) { if let Ok(t) = self.texture(a, &t) { inputs.push((n, Input::Tex(t))) } } }
            for (n, i) in &inputs { if let Input::Tex(t) = i { if t.format != 0 { combos.insert(format!("TEX{n}FORMAT"), t.format as i64); } } }
            let program = shader::build(&self.gl, a, name, &combos, &bound)?;
            let mut values: HashMap<String, Vec<f32>> = program.meta.defaults.iter().map(|(k, v)| (k.clone(), floats(v))).collect();
            for (k, v) in constants { values.insert(program.meta.materials.get(&k).cloned().unwrap_or(k), floats(&v)); }
            passes.push(Step::Draw(Pass { program, values, inputs, target: p["target"].as_str().map(Into::into) }));
        }
        Ok(Effect { index: 0, on: true, passes, fbos })
    }

    fn words(&self, s: &str, points: f32, style: &text::Style) -> Result<(Tex, [f32; 2])> {
        let b = text::draw(s, points, style)?;
        let id = upload(&self.gl, b.w as i32, b.h as i32, &b.px, false, true)?;
        let (w, h) = (b.w as f32, b.h as f32);
        Ok((Tex { format: 0, id, w, h, frames: vec![], pages: vec![id], page_size: [w, h] }, [w, h]))
    }

    /// Pauses, or goes on from the very same moment.
    pub fn run(&mut self, on: bool) {
        for (_, c) in &self.clips { c.run(on) }
        if !on { self.held.get_or_insert_with(std::time::Instant::now); } else if let Some(h) = self.held.take() { self.start += h.elapsed() }
    }
    /// How far its animations are, and a way to start there.
    pub fn moment(&self) -> f32 { self.last }
    pub fn skip(&mut self, to: f32, rate: f32) { self.start -= std::time::Duration::from_secs_f32((to / rate.max(0.01)).clamp(0., 1e6)); self.last = to }

    /// A texture as effect shaders read it: two-channel images stay raw and are described by their format.
    fn texture(&mut self, a: &Assets, name: &str) -> Result<Tex> { self.open(a, name, false) }
    /// A texture for drawing directly, where two channels mean brightness and opacity.
    fn picture(&mut self, a: &Assets, name: &str) -> Result<Tex> { self.open(a, name, true) }

    /// Scripts often make dozens of layers from one image, so each is decoded once.
    fn open(&mut self, a: &Assets, name: &str, spread: bool) -> Result<Tex> {
        let key = (name.to_string(), spread);
        if let Some(t) = self.loaded.get(&key) { return Ok(t.clone()) }
        let t = self.read(a, name, spread)?;
        self.loaded.insert(key, t.clone());
        Ok(t)
    }
    fn read(&mut self, a: &Assets, name: &str, spread: bool) -> Result<Tex> {
        if name == "util/white" || name == "util/black" {
            let v = if name.ends_with("white") { 255 } else { 0 };
            let id = upload(&self.gl, 1, 1, &[v, v, v, 255], false, false)?;
            return Ok(Tex { format: 0, id, w: 1., h: 1., frames: vec![], pages: vec![id], page_size: [1.; 2] });
        }
        // Some of the engine's own textures only come as ordinary pictures.
        let file = a.read(&format!("materials/{name}.tex")).or_else(|e| { let png = a.read(&format!("materials/{name}.png")).map_err(|_| e)?;
            let clamp = a.json(&format!("materials/{name}.tex-json")).is_ok_and(|j| j["clampuvs"] == true);
            Ok::<_, anyhow::Error>(super::edit::wrap(image::load_from_memory(&png)?, clamp)?.0) })?;
        let t = tex::decode(&file)?;
        let mut pages = vec![];
        for i in &t.images {
            let wide; let px = match &i.pixels { Pixels::Rgba(px) if spread && (t.format == 8 || t.format == 9) => { wide = px.chunks_exact(4).flat_map(|p| if t.format == 8 { [p[0], p[0], p[0], p[1]] } else { [255, 255, 255, p[0]] }).collect::<Vec<u8>>(); &wide } Pixels::Rgba(px) => px, Pixels::Video(data) => {
                let id = upload(&self.gl, 1, 1, &[0, 0, 0, 255], false, true)?;
                self.clips.push((id, Clip::open(data)?));
                let (w, h) = (t.width.max(1) as f32, t.height.max(1) as f32);
                return Ok(Tex { format: 0, id, w, h, frames: vec![], pages: vec![id], page_size: [w, h] });
            } };
            // Cut off power-of-two padding so coordinates always run 0..1 over the visible image.
            let (w, h) = if t.frames.is_empty() { (t.width.clamp(1, i.width), t.height.clamp(1, i.height)) } else { (i.width, i.height) };
            let cut; let px = if (w, h) == (i.width, i.height) { px } else { cut = px.chunks_exact(i.width * 4).take(h).flat_map(|r| &r[..w * 4]).copied().collect::<Vec<_>>(); &cut };
            let small = (self.quality.half && w.max(h) > 1024 && !t.nearest).then(|| halve(w, h, px));
            let (w, h, px) = small.as_ref().map_or((w, h, &px[..]), |(w, h, px)| (*w, *h, &px[..]));
            pages.push(upload(&self.gl, w as i32, h as i32, px, t.nearest, t.clamp)?);
        }
        let (w, h) = t.frames.first().map_or((t.width as f32, t.height as f32), |f| (f.rect[2].abs().max(f.rect[3].abs()), f.rect[5].abs().max(f.rect[4].abs())));
        Ok(Tex { format: t.format, id: pages[0], w: w.max(1.), h: h.max(1.), frames: t.frames, pages, page_size: [t.images[0].width as f32, t.images[0].height as f32] })
    }

    fn reword(&mut self, i: usize, now: String, points: f32, native: bool) {
        if let Ok((tex, size)) = self.words(if now.is_empty() { " " } else { &now }, points, &self.layers[i].style.clone()) {
            let l = &mut self.layers[i];
            if let Source::Tex(old) = &l.source { unsafe { self.gl.delete_texture(old.id) } }
            l.source = Source::Tex(tex); l.size = size; l.clock = Some((now, points, native));
            l.settle(&self.nodes);
        }
    }

    /// Applies what scripts and keyframes changed this frame.
    fn animate(&mut self, t: f32, dt: f32) {
        let Some(scripts) = &self.scripts else { return };
        let hits: Vec<i64> = self.layers.iter().filter(|l| l.covers(self.cursor)).map(|l| l.id).collect();
        let buttons = std::mem::take(&mut self.buttons);
        let mut moved = false;
        let now = Some((self.song.0.turn, self.song.0.at() as u64, self.song.1));
        if self.told != now { self.told = now; scripts.tell(&self.song.0.json(self.song.1)) }
        for c in scripts.frame(t, dt, day(), self.cursor, &hits, &buttons, &self.sound) { match c {
            Change::Problem(p) => { eprintln!("{p}"); self.skipped.push(p) }
            Change::Add(id, mut o) => {
                let Some(kit) = self.kit.take() else { continue };
                o["id"] = id.into();
                self.nodes.insert(id, node_of(&o, &kit.1)); self.connect(&o);
                match self.layer(&kit.0, &o, &kit.1) { Ok(Some(l)) => self.layers.push(l), Ok(None) => {} Err(e) => self.skipped.push(format!("layer made by a script: {e:#}")) }
                self.kit = Some(kit); moved = true;
            }
            Change::Remove(id) => {
                self.nodes.remove(&id);
                if let Some(i) = self.layers.iter().position(|l| l.id == id) {
                    let l = self.layers.remove(i);
                    if let Source::Model(parts, _) = &l.source { for p in parts { unsafe { self.gl.delete_vertex_array(p.shape); for b in p.buffers { self.gl.delete_buffer(b) } } } }
                    for t in l.buffers.iter().flatten() { unsafe { self.gl.delete_framebuffer(t.fbo); self.gl.delete_texture(t.tex) } }
                }
            }
            Change::Order(id, above) => if let Some(i) = self.layers.iter().position(|l| l.id == id) {
                let l = self.layers.remove(i);
                let to = above.iter().find_map(|a| self.layers.iter().position(|l| l.id == *a)).unwrap_or(self.layers.len());
                self.layers.insert(to, l);
            },
            Change::Effect(id, i, on) => for l in self.layers.iter_mut().filter(|l| l.id == id) { for e in l.effects.iter_mut().filter(|e| e.index == i) { e.on = on } },
            Change::Constant(id, i, pass, key, v) => for l in self.layers.iter_mut().filter(|l| l.id == id) { for e in l.effects.iter_mut().filter(|e| e.index == i) {
                if let Some(Step::Draw(p)) = e.passes.iter_mut().filter(|s| matches!(s, Step::Draw(_))).nth(pass) { let name = p.program.meta.materials.get(&key).unwrap_or(&key).clone(); p.values.insert(name, v.clone()); }
            } },
            Change::Layer(id, key, v) => {
                if key == "text" || key == "pointsize" {
                    let Some(i) = self.layers.iter().position(|l| l.id == id) else { continue };
                    let Some((shown, points, native)) = self.layers[i].clock.clone() else { continue };
                    let (now, size) = if key == "text" { (v.as_str().unwrap_or("").chars().take(2000).collect(), points) } else { (shown.clone(), num(&v, points)) };
                    if now != shown || size != points { self.reword(i, now, size, native) }
                    continue;
                }
                if let Some(k) = key.strip_prefix("instanceoverride.") { for l in self.layers.iter_mut().filter(|l| l.id == id) { if let Source::Particles(p) = &mut l.source { p.set(k, &v) } } continue }
                if key == "intensity" || key == "radius" { for l in self.lights.iter_mut().filter(|l| l.id == id) { if key == "radius" { l.radius = num(&v, l.radius) } else { l.power = num(&v, l.power) } } continue }
                let Some(n) = self.nodes.get_mut(&id) else { continue };
                match key.as_str() { "origin" => n.origin = vec3(&v, 0.), "scale" => n.scale = vec3(&v, 1.), "angles" => { let a = vec3(&v, 0.); n.angle = a[2]; n.tilt = [a[0], a[1]]; }, "color" => n.color = vec3(&v, 1.),
                    "alpha" => n.alpha = num(&v, 1.), "brightness" => n.bright = num(&v, 1.), "visible" => n.visible = v != Value::Bool(false), _ => continue }
                moved = true;
            }
        } }
        if moved { for l in &mut self.layers { l.settle(&self.nodes) } }
    }

    /// `pointer` is −1..1 from the screen centre, y up.
    /// Draws the whole scene once it has run for a moment, and gives its size and colours.
    pub fn still(&mut self, width: i32) -> Result<(u32, u32, Vec<u8>)> {
        let height = ((width as f32 * self.h / self.w).round() as i32).clamp(1, 4096);
        let to = target(&self.gl, width, height)?;
        self.screen = Some(to.fbo); self.start -= std::time::Duration::from_millis(900);
        for _ in 0..3 { self.start -= std::time::Duration::from_millis(33); self.draw(width, height, [0.; 2], "stretch", 1.) }
        Ok((width as u32, height as u32, self.pixels(&to)))
    }
    /// The colours a window of this size shows right now, top row first.
    pub fn shot(&mut self, width: i32, height: i32, fit: &str) -> Result<Vec<u8>> {
        let (to, was) = (target(&self.gl, width, height)?, self.screen);
        // Time stands still, so that the picture is the last one shown.
        let rate = self.last / self.start.elapsed().as_secs_f32().max(0.001);
        let at = [if self.flip { -self.smooth[0] } else { self.smooth[0] }, self.smooth[1]];
        self.screen = Some(to.fbo); self.draw(width, height, at, fit, rate); self.screen = was;
        let px = self.pixels(&to);
        unsafe { self.gl.delete_framebuffer(to.fbo); self.gl.delete_texture(to.tex) }
        Ok(px)
    }
    fn pixels(&self, of: &Target) -> Vec<u8> {
        let (row, h) = (of.w as usize * 4, of.h as usize);
        let mut px = vec![0u8; row * h];
        unsafe { bind(&self.gl, of); self.gl.read_pixels(0, 0, of.w, of.h, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut px))); }
        for p in px.chunks_exact_mut(4) { p[3] = 255 }
        // OpenGL gives the bottom row first. Turned over in place: a second list would leave megabytes behind as it grows.
        let (top, rest) = px.split_at_mut(h / 2 * row);
        for (a, b) in top.chunks_exact_mut(row).zip(rest.chunks_exact_mut(row).rev()) { a.swap_with_slice(b) }
        px
    }

    pub fn draw(&mut self, width: i32, height: i32, pointer: [f32; 2], fit: &str, rate: f32) {
        let t = self.start.elapsed().as_secs_f32() * rate;
        let pointer = [if self.flip { -pointer[0] } else { pointer[0] }, pointer[1]];
        let dt = (t - self.last).clamp(0., 0.1); self.last = t;
        for i in 0..2 { self.smooth[i] += (pointer[i] - self.smooth[i]) * (dt * self.easing).min(1.) }
        // The screen can show less than the whole scene, so undo that crop to find the point under the cursor.
        let (sx, sy) = (width as f32 / self.w, height as f32 / self.h);
        let (kx, ky) = crop(fit, sx, sy);
        self.cursor = [(0.5 + pointer[0] / kx / 2.) * self.w, (0.5 + pointer[1] / ky / 2.) * self.h];
        self.animate(t, dt);
        for i in 0..self.layers.len() {
            let Some((shown, points, true)) = &self.layers[i].clock else { continue };
            let (now, points) = (text::clock(), *points);
            if now != *shown { self.reword(i, now, points, true) }
        }
        if !self.ties.is_empty() { self.tie(t) }
        let (w, h, gl) = (self.w, self.h, &self.gl);
        unsafe {
            for (id, c) in &self.clips {
                let Some((vw, vh, px)) = c.frame() else { continue };
                gl.bind_texture(glow::TEXTURE_2D, Some(*id));
                gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA8 as i32, vw as i32, vh as i32, 0, glow::BGRA, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(Some(&px)));
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
            }
            gl.disable(glow::DEPTH_TEST); gl.disable(glow::CULL_FACE); gl.enable(glow::BLEND);
            // Moving models take their pose first, because lights need to see it too.
            for l in self.layers.iter().filter(|l| !l.hidden) { if let Source::Model(parts, bones) = &l.source { if bones.moves() {
                let skin = bones.skin(t);
                for p in parts { if let Some(mesh) = &p.mesh { gl.bind_buffer(glow::ARRAY_BUFFER, Some(p.buffers[0])); gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &mesh.pose(&skin).iter().flat_map(|v| v.to_ne_bytes()).collect::<Vec<_>>(), glow::STREAM_DRAW); } }
            } } }
            let views = match &mut self.lit { Some(lit) => { let pull = [0, 1].map(|i| -self.smooth[i] * self.parallax * [w, h][i] * 0.05); shadows(gl, self.quality.shade, lit, &self.lights, &self.nodes, &self.layers, self.camera.deep, [w, h], pull, t, self.flat, self.bent) }, None => (vec![], vec![]) };
            if let Some((lit, nook)) = self.lit.as_ref().and_then(|l| Some((l, l.nook.as_ref()?))) {
                let models: Vec<_> = self.layers.iter().filter(|l| !l.hidden).filter_map(|l| if let Source::Model(p, _) = &l.source {
                    let mut at = stand(&self.nodes, l.id);
                    if !self.camera.deep { for i in 0..2 { at[12 + i] -= self.smooth[i] * l.depth[i] * self.parallax * [w, h][i] * 0.05 } }
                    Some((at, p)) } else { None }).collect();
                nook.draw(gl, &lit.outline, &models, &self.camera.view, [self.frame.w, self.frame.h], self.quality.around, self.flat);
            }
            let canvas = self.multi.as_ref().unwrap_or(&self.frame);
            bind(gl, canvas);
            gl.depth_mask(true);
            gl.clear_color(self.clear[0], self.clear[1], self.clear[2], 1.); gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
            gl.depth_func(glow::LEQUAL); gl.depth_mask(false);
            if let Some(lit) = &self.lit { shine(gl, lit, &self.lights, &self.nodes, self.ambient, &self.camera, &views, &self.fog) }
            let outputs = &mut self.outputs;
            for l in &mut self.layers {
                let shift = [0, 1].map(|i| -self.smooth[i] * l.depth[i] * self.parallax * [w, h][i] * 0.05);
                let (x, y) = (l.origin[0] + shift[0], l.origin[1] + shift[1]);
                let blend = |b: Blend| {
                    match b { Blend::Add => gl.blend_func(glow::SRC_ALPHA, glow::ONE), Blend::Multiply => gl.blend_func(glow::DST_COLOR, glow::ZERO), Blend::Screen => gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_COLOR), Blend::Mix(_) => gl.blend_func(glow::ONE, glow::ZERO),
                        Blend::Normal => gl.blend_func_separate(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA, glow::ONE, glow::ONE_MINUS_SRC_ALPHA) }
                    gl.use_program(Some(self.simple.id));
                    gl.uniform_1_i32(Some(&self.simple.k), match b { Blend::Multiply => 1, Blend::Screen => 2, _ => 0 });
                };
                if l.hidden && !self.feeds.contains(&l.id) { continue }
                if let (Source::Model(parts, _), Some(lit)) = (&l.source, &self.lit) {
                    let mut at = stand(&self.nodes, l.id);
                    if !self.camera.deep { at[12] += shift[0]; at[13] += shift[1] }
                    let m = model::mul(&self.camera.view, &at);
                    if parts.iter().any(|p| p.finish.mirror[0] > 0.) { behind(gl, canvas, &self.copy.get(gl)) }
                    for p in parts {
                        match p.blend { Some(b) => blend(b), None => gl.disable(glow::BLEND) }
                        if p.tests { gl.enable(glow::DEPTH_TEST) }
                        gl.depth_mask(p.tests && p.hides);
                        surface_of(gl, lit, &p.finish, &at, if self.camera.deep { 6 } else { 4 } | if lit.nook.is_some() { 64 } else { 0 } | if matches!(p.blend, Some(Blend::Add)) { 8 } else { 0 });
                        gl.active_texture(glow::TEXTURE0); gl.bind_texture(glow::TEXTURE_2D, Some(frame_of(&p.tex, t).0));
                        gl.uniform_matrix_4_f32_slice(Some(&lit.simple.m), false, &m); gl.uniform_4_f32(Some(&lit.simple.r), 0., 0., 1., 1.); gl.uniform_4_f32(Some(&lit.simple.c), p.color[0], p.color[1], p.color[2], p.color[3]);
                        gl.bind_vertex_array(Some(p.shape)); gl.draw_elements(glow::TRIANGLES, p.corners, glow::UNSIGNED_INT, 0);
                        gl.depth_mask(false); gl.disable(glow::DEPTH_TEST); gl.enable(glow::BLEND);
                    }
                    if parts.iter().any(|p| p.finish.mirror[0] > 0.) { sharp(gl, &self.copy.get(gl)) }
                    gl.bind_vertex_array(Some(self.flat)); blend(Blend::Normal);
                    continue;
                }
                if let Source::Particles(p) = &mut l.source {
                    let (sn, cs) = l.angle.sin_cos();
                    // The pointer as this layer sees it: moved, turned and sized the same way.
                    let mouse = (!self.camera.deep).then(|| { let (dx, dy) = (self.cursor[0] - x, self.cursor[1] - y); let k = l.scale.map(|k| if k.abs() < 1e-4 { 1. } else { k }); [(dx * cs + dy * sn) / k[0], (dy * cs - dx * sn) / k[1], 0.] });
                    p.step(dt, mouse, l.origin);
                    // With a real camera, particles hang in space and always face the viewer.
                    let deep = self.camera.deep.then(|| stand(&self.nodes, l.id));
                    for p in p.all().into_iter().filter(|p| p.look.shown) {
                        let look = &p.look;
                        blend(look.blend);
                        if let Some((normal, amount)) = &look.refract {
                            let copy = self.copy.get(gl);
                            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(canvas.fbo)); gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(copy.fbo));
                            gl.blit_framebuffer(0, 0, canvas.w, canvas.h, 0, 0, copy.w, copy.h, glow::COLOR_BUFFER_BIT, glow::NEAREST);
                            bind(gl, canvas);
                            gl.active_texture(glow::TEXTURE1); gl.bind_texture(glow::TEXTURE_2D, normal.as_ref().map(|n| n.id));
                            gl.active_texture(glow::TEXTURE2); gl.bind_texture(glow::TEXTURE_2D, Some(copy.tex));
                            gl.uniform_3_f32(Some(&self.simple.f), 1. / canvas.w as f32, 1. / canvas.h as f32, normal.as_ref().map_or(0., |n| if n.format == 8 { -amount } else { *amount }));
                        }
                        if deep.is_some() { gl.enable(glow::DEPTH_TEST) }
                        let speed = num(&p.over["speed"], 1.);
                        // Where a point lands in a flat scene, and how much its depth enlarges it; nothing if it is behind the viewer.
                        let far = h / 2. / 25f32.to_radians().tan();
                        let flat = |q: [f32; 3]| { let (px, py) = (q[0] * l.scale[0], q[1] * l.scale[1]); let (sx, sy) = (x + px * cs - py * sn, y + px * sn + py * cs); if !look.depth { return Some(([sx, sy], 1.)) } let z = far - q[2] * l.scale[2]; (z > far * 0.02).then(|| { let k = far / z; ([w / 2. + (sx - w / 2.) * k, h / 2. + (sy - h / 2.) * k], k) }) };
                        if let (Some(extra), None) = (look.rope, &deep) {
                            let mut lines: Vec<Vec<Knot>> = vec![];
                            let knot = |q: &Particle, at: [f32; 3], fade: f32| flat(at).map(|(at, k)| { let mut color = p.color(q); color[3] *= fade; Knot { at, size: p.size(q) * l.scale[0].abs() * k, color } });
                            if p.trail > 0. { for q in &p.live { let n = q.past.len().max(2) as f32 - 1.; lines.push(q.past.iter().enumerate().filter_map(|(i, at)| knot(q, *at, 1. - i as f32 / n)).collect()) } }
                            else { for r in p.ropes() { lines.push(particles::smooth(&r.iter().filter_map(|q| knot(q, q.p, 1.)).collect::<Vec<_>>(), extra)) } }
                            let (tex, rect) = frame_of(&look.tex, t);
                            for line in lines { ribbon(gl, &self.simple, self.flat, self.bent, &line, tex, rect, w, h) }
                        } else { for q in &p.live {
                            let (tex, rect) = match look.frames { Playback::Shared => frame_of(&look.tex, t), Playback::Life(k) => frame_at(&look.tex, (q.age / q.life.max(0.001) * k).fract()), Playback::Fixed => frame_at(&look.tex, q.pick) };
                            let Some((at, near)) = flat(q.p) else { continue };
                            let size = p.size(q) * near;
                            let (sx, mut sy) = (size * l.scale[0].abs() / 2., size * l.scale[1].abs() / 2. * look.tex.h / look.tex.w);
                            let mut angle = q.angle + l.angle;
                            if let Some([len, lo, hi]) = look.trail {
                                let (vx, vy) = (q.v[0] * speed, q.v[1] * speed);
                                sy *= (vx.hypot(vy) * len).min(hi).max(lo);
                                angle = vy.atan2(vx) - std::f32::consts::FRAC_PI_2 + l.angle;
                            }
                            let m = match &deep { Some(at) => facing(&self.camera, at, q.p, sx, sy, angle, w / h), None => place(at[0], at[1], sx, sy, angle, w, h) };
                            let mut color = p.color(q);
                            if let (Some(at), true) = (&deep, look.fog && self.fog.iter().any(|f| f.on)) { let c = model::mul(at, &[1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., q.p[0], q.p[1], q.p[2], 1.]); color[3] *= clear_of(&self.fog, self.camera.eye, [c[12], c[13], c[14]]) }
                            quad(gl, &self.simple, tex, rect, &m, color);
                        } }
                        gl.use_program(Some(self.simple.id)); gl.uniform_3_f32(Some(&self.simple.f), 0., 0., 0.); gl.disable(glow::DEPTH_TEST);
                    }
                    blend(Blend::Normal);
                    continue;
                }
                let (hw, hh) = (l.size[0] * l.scale[0] / 2., l.size[1] * l.scale[1] / 2.);
                let deep = self.camera.deep && !l.full([w, h]);
                let stands = l.lies(&self.nodes, deep, [x, y]);
                let m = if deep { model::mul(&self.camera.view, &stands) } else { place(x, y, hw, hh, l.angle, w, h) };
                let (tex, rect) = match &l.source {
                    Source::Tex(t0) => frame_of(t0, t),
                    _ => {
                        let copy = self.copy.get(gl);
                        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(canvas.fbo)); gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(copy.fbo));
                        gl.blit_framebuffer(0, 0, canvas.w, canvas.h, 0, 0, copy.w, copy.h, glow::COLOR_BUFFER_BIT, glow::NEAREST);
                        (copy.tex, [(x - hw) / w, 1. - (y + hh) / h, 2. * hw / w, 2. * hh / h])
                    }
                };
                let mut result = (tex, rect);
                if l.finish.as_ref().is_some_and(|f| f.mirror[0] > 0.) { behind(gl, canvas, &self.copy.get(gl)) }
                if let Some(bufs) = &l.buffers {
                    gl.disable(glow::BLEND);
                    bind(gl, &bufs[0]);
                    let mut cur = 0;
                    let first = match (&l.finish, &self.lit) { (Some(f), Some(lit)) => { surface_of(gl, lit, f, &stands, if self.camera.deep { 2 } else { 0 }); &lit.simple } _ => &self.simple };
                    if let Some(p) = &l.puppet {
                        // Overlapping parts blend with each other first; the second pass turns the result back into an ordinary picture.
                        gl.clear_color(0., 0., 0., 0.); gl.clear(glow::COLOR_BUFFER_BIT);
                        gl.enable(glow::BLEND); blend(Blend::Normal);
                        mesh(gl, first, self.flat, self.bent, p, t, l.size, tex, rect, &IDENTITY, [1.; 4]);
                        gl.disable(glow::BLEND);
                        bind(gl, &bufs[1]); gl.use_program(Some(self.simple.id)); gl.uniform_1_i32(Some(&self.simple.k), 4);
                        quad(gl, &self.simple, bufs[0].tex, [0., 0., 1., 1.], &IDENTITY, [1.; 4]);
                        gl.uniform_1_i32(Some(&self.simple.k), 0);
                        cur = 1;
                    } else { quad(gl, first, tex, rect, &IDENTITY, [1.; 4]); }
                    if l.finish.as_ref().is_some_and(|f| f.mirror[0] > 0.) { sharp(gl, &self.copy.get(gl)) }
                    for Effect { passes, fbos, .. } in l.effects.iter_mut().filter(|e| e.on) { for step in passes.iter() {
                        let p = match step {
                            Step::Draw(p) => p,
                            Step::Copy(a, b) => { if let (Some(a), Some(b)) = (fbos.get(a), fbos.get(b)) {
                                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(a.fbo)); gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(b.fbo));
                                gl.blit_framebuffer(0, 0, a.w, a.h, 0, 0, b.w, b.h, glow::COLOR_BUFFER_BIT, glow::NEAREST);
                            } continue }
                            Step::Swap(a, b) => { if let (Some(x), Some(y)) = (fbos.get(a).copied(), fbos.get(b).copied()) { fbos.insert(a.clone(), y); fbos.insert(b.clone(), x); } continue }
                        };
                        let out = p.target.as_ref().and_then(|n| fbos.get(n)).copied();
                        let into = out.as_ref().unwrap_or(&bufs[1 - cur]);
                        bind(gl, into);
                        // Shaders that move corners don't cover everything, so start from an empty image.
                        if out.is_none() { gl.clear_color(0., 0., 0., 0.); gl.clear(glow::COLOR_BUFFER_BIT); }
                        gl.use_program(Some(p.program.id));
                        let mut res: HashMap<usize, [f32; 4]> = HashMap::new();
                        for (slot, i) in &p.inputs {
                            let (id, tw, th) = match i { Input::Tex(t0) => (frame_of(t0, t).0, t0.w, t0.h), Input::Previous => (bufs[cur].tex, bufs[cur].w as f32, bufs[cur].h as f32),
                                Input::Layer(n) => outputs.get(n).copied().unwrap_or((self.blank, 1., 1.)),
                                Input::Named(n) => fbos.get(n).map_or((bufs[cur].tex, l.size[0], l.size[1]), |f| (f.tex, f.w as f32, f.h as f32)) };
                            gl.active_texture(glow::TEXTURE0 + *slot as u32); gl.bind_texture(glow::TEXTURE_2D, Some(id));
                            res.insert(*slot, [tw, th, tw, th]);
                        }
                        for (name, kind, loc) in &p.program.uniforms { set_uniform(gl, &self.sound, name, *kind, loc, &p.values, &res, t, dt, self.smooth, [w, h], &l.color, p.program.sized.then_some([bufs[0].w as f32 / 2., bufs[0].h as f32 / 2.])) }
                        gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
                        if out.is_none() { cur = 1 - cur }
                    } }
                    gl.enable(glow::BLEND);
                    result = (bufs[cur].tex, [0., 0., 1., 1.]);
                    outputs.insert(l.id, (bufs[cur].tex, bufs[cur].w as f32, bufs[cur].h as f32));
                    if l.hidden { continue }
                }
                let mixer = if let Blend::Mix(n) = l.blend { self.mixers.get(&n) } else { None };
                if let Some(mixer) = mixer {
                    // These modes need to know what is already there.
                    let copy = self.copy.get(gl);
                    gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(canvas.fbo)); gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(copy.fbo));
                    gl.blit_framebuffer(0, 0, canvas.w, canvas.h, 0, 0, copy.w, copy.h, glow::COLOR_BUFFER_BIT, glow::NEAREST);
                    gl.active_texture(glow::TEXTURE2); gl.bind_texture(glow::TEXTURE_2D, Some(copy.tex));
                    gl.use_program(Some(mixer.id)); gl.uniform_1_i32(Some(&mixer.k), 3);
                }
                bind(gl, canvas); blend(l.blend);
                let with = mixer.unwrap_or(&self.simple);
                if deep { gl.enable(glow::DEPTH_TEST) }
                match &l.puppet { Some(p) if l.buffers.is_none() => mesh(gl, with, self.flat, self.bent, p, t, l.size, result.0, result.1, &m, l.color), _ => quad(gl, with, result.0, result.1, &m, l.color) }
                gl.disable(glow::DEPTH_TEST);
                blend(Blend::Normal);
            }
            if let Some(m) = &self.multi {
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(m.fbo)); gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(self.frame.fbo));
                gl.blit_framebuffer(0, 0, m.w, m.h, 0, 0, m.w, m.h, glow::COLOR_BUFFER_BIT, glow::NEAREST);
            }
            if let Some(b) = self.bloom.as_ref().filter(|b| self.glows || b.wide.is_some()) { gl.bind_vertex_array(Some(self.flat)); b.draw(gl, &self.frame, self.glows) }
            gl.bind_framebuffer(glow::FRAMEBUFFER, self.screen); gl.viewport(0, 0, width, height);
            gl.disable(glow::BLEND); gl.clear_color(0., 0., 0., 1.); gl.clear(glow::COLOR_BUFFER_BIT);
            let (sx, sy) = (width as f32 / w, height as f32 / h);
            let (kx, ky) = crop(fit, sx, sy);
            let mut m = IDENTITY; m[0] = if self.flip { -kx } else { kx }; m[5] = -ky;
            if let Some(s) = &self.shake { let ([x, y], zoom) = s.at(t); m[0] *= zoom; m[5] *= zoom; m[12] += x * kx; m[13] += y * ky }
            let ((s, [turn, add]), c) = (&self.last_pass, self.colors);
            gl.use_program(Some(s.id)); gl.active_texture(glow::TEXTURE0); gl.bind_texture(glow::TEXTURE_2D, Some(self.frame.tex));
            gl.uniform_matrix_3_f32_slice(Some(turn), false, &std::array::from_fn::<_, 9, _>(|i| c[i % 3][i / 3])); gl.uniform_3_f32(Some(add), c[0][3], c[1][3], c[2][3]);
            gl.uniform_matrix_4_f32_slice(Some(&s.m), false, &m); gl.uniform_4_f32(Some(&s.r), 0., 0., 1., 1.);
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
        }
    }
}

/// The frame at a share (0..1) of a sprite sheet.
fn frame_at(t: &Tex, share: f32) -> (glow::Texture, [f32; 4]) {
    if t.frames.is_empty() { return (t.id, [0., 0., 1., 1.]) }
    cell(t, &t.frames[((share * t.frames.len() as f32) as usize).min(t.frames.len() - 1)])
}
fn cell(t: &Tex, f: &Frame) -> (glow::Texture, [f32; 4]) { (t.pages[f.image], [f.rect[0] / t.page_size[0], f.rect[1] / t.page_size[1], t.w / t.page_size[0], t.h / t.page_size[1]]) }
fn frame_of(t: &Tex, time: f32) -> (glow::Texture, [f32; 4]) {
    let total: f32 = t.frames.iter().map(|f| f.seconds.max(0.001)).sum();
    if t.frames.is_empty() { return (t.id, [0., 0., 1., 1.]) }
    let mut at = time % total;
    let f = t.frames.iter().find(|f| { at -= f.seconds.max(0.001); at < 0. }).unwrap_or(&t.frames[0]);
    cell(t, f)
}

#[allow(clippy::too_many_arguments)]
unsafe fn set_uniform(gl: &glow::Context, sound: &Levels, name: &str, kind: u32, loc: &glow::UniformLocation, values: &HashMap<String, Vec<f32>>, res: &HashMap<usize, [f32; 4]>, t: f32, dt: f32, ptr: [f32; 2], size: [f32; 2], color: &[f32; 4], half: Option<[f32; 2]>) {
    if kind == glow::SAMPLER_2D { return gl.uniform_1_i32(Some(loc), name.strip_prefix("g_Texture").and_then(|n| n.parse().ok()).unwrap_or(0)) }
    // Engine shaders expect corner positions in pixels with y up, and a matrix that brings them back to −1..1.
    if let Some([x, y]) = half {
        if name == "dp_Half" { return gl.uniform_3_f32(Some(loc), x, -y, 1.) }
        if name == "g_ModelViewProjectionMatrix" { let mut m = IDENTITY; m[0] = 1. / x; m[5] = -1. / y; return gl.uniform_matrix_4_f32_slice(Some(loc), false, &m) }
    }
    // Such as g_AudioSpectrum16Left: 16, 32 or 64 levels for one channel.
    if let Some(s) = name.strip_prefix("g_AudioSpectrum") {
        let n: usize = s.trim_end_matches(char::is_alphabetic).parse().unwrap_or(16);
        return gl.uniform_1_f32_slice(Some(loc), &crate::audio::narrow(&sound[s.ends_with("Right") as usize], n))
    }
    match kind { glow::FLOAT_MAT4 => return gl.uniform_matrix_4_f32_slice(Some(loc), false, &IDENTITY),
        glow::FLOAT_MAT3 => return gl.uniform_matrix_3_f32_slice(Some(loc), false, &[1., 0., 0., 0., 1., 0., 0., 0., 1.]), _ => {} }
    let v: Vec<f32> = match name {
        "g_Time" => vec![t], "g_Frametime" => vec![dt], "g_Daytime" => vec![day()],
        "g_PointerPosition" | "g_PointerPositionLast" | "g_ParallaxPosition" => vec![0.5 + ptr[0] / 2., 0.5 - ptr[1] / 2.],
        "g_Screen" => vec![size[0], size[1], size[0] / size[1]], "g_TexelSize" => vec![1. / size[0], 1. / size[1]], "g_TexelSizeHalf" => vec![0.5 / size[0], 0.5 / size[1]],
        "g_Color4" => color.to_vec(), "g_Color" => color[..3].to_vec(), "g_Alpha" | "g_UserAlpha" | "g_Brightness" => values.get(name).cloned().unwrap_or(vec![1.]),
        n => match n.strip_prefix("g_Texture").and_then(|n| n.strip_suffix("Resolution")).and_then(|n| n.parse::<usize>().ok()) { Some(s) => res.get(&s).copied().unwrap_or([1.; 4]).to_vec(), None => match values.get(n) { Some(v) => v.clone(), None => return } },
    };
    let g = |i: usize| v.get(i).or(if v.len() == 1 { v.first() } else { None }).copied().unwrap_or(0.);
    match kind { glow::FLOAT => gl.uniform_1_f32(Some(loc), g(0)), glow::FLOAT_VEC2 => gl.uniform_2_f32(Some(loc), g(0), g(1)), glow::FLOAT_VEC3 => gl.uniform_3_f32(Some(loc), g(0), g(1), g(2)),
        glow::FLOAT_VEC4 => gl.uniform_4_f32(Some(loc), g(0), g(1), g(2), g(3)), glow::INT | glow::BOOL => gl.uniform_1_i32(Some(loc), g(0) as i32), _ => {} }
}
fn day() -> f32 { (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) % 86400) as f32 / 86400. }

unsafe fn bind(gl: &glow::Context, t: &Target) { gl.bind_framebuffer(glow::FRAMEBUFFER, Some(t.fbo)); gl.viewport(0, 0, t.w, t.h) }
/// The lights that are switched on, in the order the shader knows them by.
fn shining<'a>(lights: &'a [Light], nodes: &HashMap<i64, Node>) -> Vec<&'a Light> { lights.iter().filter(|l| nodes.contains_key(&l.id) && world(nodes, l.id).3).take(LIGHTS).collect() }
/// Draws what each shadow-casting light sees. Gives the views, and each light's first one (−1 for none).
#[allow(clippy::too_many_arguments)]
unsafe fn shadows(gl: &glow::Context, shade: i32, lit: &mut Lit, lights: &[Light], nodes: &HashMap<i64, Node>, layers: &[Layer], deep: bool, screen: [f32; 2], pull: [f32; 2], t: f32, flat: glow::VertexArray, bent: (glow::VertexArray, glow::Buffer, glow::Buffer)) -> (Vec<Mat>, Vec<i32>) {
    let models: Vec<(Mat, &Vec<Part>)> = layers.iter().filter(|l| !l.hidden && l.casts).filter_map(|l| if let Source::Model(p, _) = &l.source { Some((stand(nodes, l.id), p)) } else { None }).collect();
    let pictures: Vec<(Mat, &Layer, &Tex)> = layers.iter().filter(|l| !l.hidden && l.casts && !(deep && l.full(screen))).filter_map(|l| if let Source::Tex(x) = &l.source { Some((l.lies(nodes, deep, [0, 1].map(|i| l.origin[i] + pull[i] * l.depth[i])), l, x)) } else { None }).collect();
    // A ball around everything that casts, for lights that shine on everything at once.
    let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
    for (m, parts) in &models { let grow = (0..3).map(|c| (0..3).map(|r| m[c * 4 + r].powi(2)).sum::<f32>()).fold(0f32, f32::max).sqrt() * parts.iter().fold(0f32, |n, p| n.max(p.reach)); for i in 0..3 { low[i] = low[i].min(m[12 + i] - grow); high[i] = high[i].max(m[12 + i] + grow) } }
    for (m, ..) in &pictures { for i in 0..3 { let grow = m[i].abs() + m[4 + i].abs(); low[i] = low[i].min(m[12 + i] - grow); high[i] = high[i].max(m[12 + i] + grow) } }
    let (mid, size): ([f32; 3], f32) = (std::array::from_fn(|i| (low[i] + high[i]) / 2.), (0..3).map(|i| (high[i] - low[i]).powi(2)).sum::<f32>().sqrt() / 2.);
    let (mut views, mut first): (Vec<Mat>, Vec<i32>) = (vec![], vec![]);
    for l in shining(lights, nodes) {
        let m = stand(nodes, l.id);
        let (at, aim) = ([m[12], m[13], m[14]], model::unit([-m[8], -m[9], -m[10]]));
        let new: Vec<Mat> = if shade == 0 || !l.casts || (models.is_empty() && pictures.is_empty()) { vec![] } else if l.kind == 3. { vec![model::from_afar(mid, size, aim)] }
            else if l.kind == 1. { vec![Camera::deep(at, std::array::from_fn(|i| at[i] + aim[i]), [0., 1., 0.], (l.cone[0].clamp(-1., 1.).acos().to_degrees() * 2. + 2.).min(170.), 1., l.radius * 0.002, l.radius).view] }
            else { model::around(at, l.radius.max(1e-3)).to_vec() };
        if new.is_empty() || views.len() + new.len() > VIEWS { first.push(-1) } else { first.push(views.len() as i32); views.extend(new) }
    }
    if views.len() as i32 > lit.room { shade_room(gl, lit.dark.1, views.len() as i32, shade); lit.room = views.len() as i32; }
    if views.is_empty() { return (views, first) }
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(lit.dark.0)); gl.viewport(0, 0, shade, shade); gl.draw_buffer(glow::NONE); gl.read_buffer(glow::NONE);
    gl.enable(glow::DEPTH_TEST); gl.depth_mask(true); gl.depth_func(glow::LEQUAL); gl.enable(glow::POLYGON_OFFSET_FILL); gl.polygon_offset(1.5, 4.);
    for (n, v) in views.iter().enumerate() {
        gl.framebuffer_texture_layer(glow::FRAMEBUFFER, glow::DEPTH_ATTACHMENT, Some(lit.dark.1), 0, n as i32);
        gl.clear(glow::DEPTH_BUFFER_BIT);
        gl.bind_vertex_array(Some(flat));
        for (m, l, x) in &pictures { let ((tex, rect), m, c) = (frame_of(x, t), model::mul(v, m), [1., 1., 1., l.color[3].min(1.)]); match &l.puppet { Some(p) => mesh(gl, &lit.outline, flat, bent, p, t, l.size, tex, rect, &m, c), None => quad(gl, &lit.outline, tex, rect, &m, c) } }
        gl.use_program(Some(lit.outline.id)); gl.uniform_4_f32(Some(&lit.outline.c), 0., 0., 0., 2.);
        for (m, parts) in &models { gl.uniform_matrix_4_f32_slice(Some(&lit.outline.m), false, &model::mul(v, m)); for p in parts.iter().filter(|p| p.blend.is_none() && p.hides) { gl.bind_vertex_array(Some(p.shape)); gl.draw_elements(glow::TRIANGLES, p.corners, glow::UNSIGNED_INT, 0); } }
    }
    gl.disable(glow::POLYGON_OFFSET_FILL); gl.disable(glow::DEPTH_TEST); gl.bind_vertex_array(Some(flat));
    (views, first)
}
/// Finds where a picture is at least half solid, by drawing it small.
unsafe fn solid(gl: &glow::Context, simple: &shader_simple::Simple, flat: glow::VertexArray, bent: (glow::VertexArray, glow::Buffer, glow::Buffer), l: &Layer, t: f32) -> Result<Vec<[f32; 2]>> {
    const N: i32 = 96;
    let Source::Tex(tex) = &l.source else { return Ok(vec![]) };
    let (small, (id, rect)) = (target(gl, N, N)?, frame_of(tex, t));
    bind(gl, &small); gl.bind_vertex_array(Some(flat)); gl.disable(glow::BLEND); gl.disable(glow::DEPTH_TEST);
    gl.clear_color(0., 0., 0., 0.); gl.clear(glow::COLOR_BUFFER_BIT);
    gl.use_program(Some(simple.id)); gl.uniform_1_i32(Some(&simple.k), 0); gl.uniform_3_f32(Some(&simple.f), 0., 0., 0.);
    match &l.puppet { Some(p) => mesh(gl, simple, flat, bent, p, t, l.size, id, rect, &IDENTITY, [1.; 4]), None => quad(gl, simple, id, rect, &IDENTITY, [1.; 4]) }
    let mut px = vec![0u8; (N * N * 4) as usize];
    gl.read_pixels(0, 0, N, N, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut px)));
    gl.enable(glow::BLEND); gl.delete_framebuffer(small.fbo); gl.delete_texture(small.tex);
    let place = |i: i32| (i as f32 + 0.5) / N as f32 * 2. - 1.;
    Ok(px.chunks_exact(4).enumerate().filter(|(_, p)| p[3] >= 128).map(|(i, _)| [place(i as i32 % N), place(i as i32 / N)]).collect())
}
/// Copies the picture so far, with blurrier versions of it, for surfaces that reflect.
unsafe fn behind(gl: &glow::Context, frame: &Target, copy: &Target) {
    gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(frame.fbo)); gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(copy.fbo));
    gl.blit_framebuffer(0, 0, frame.w, frame.h, 0, 0, copy.w, copy.h, glow::COLOR_BUFFER_BIT, glow::NEAREST);
    gl.active_texture(glow::TEXTURE4); gl.bind_texture(glow::TEXTURE_2D, Some(copy.tex)); gl.generate_mipmap(glow::TEXTURE_2D);
    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR_MIPMAP_LINEAR as i32);
    gl.active_texture(glow::TEXTURE0); bind(gl, frame);
}
/// Goes back to the sharp copy only, because the blurrier versions soon go out of date.
unsafe fn sharp(gl: &glow::Context, copy: &Target) { gl.active_texture(glow::TEXTURE4); gl.bind_texture(glow::TEXTURE_2D, Some(copy.tex)); gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32); gl.active_texture(glow::TEXTURE0); }
/// Tells the lighting shader about every light that is switched on.
unsafe fn shine(gl: &glow::Context, lit: &Lit, lights: &[Light], nodes: &HashMap<i64, Node>, ambient: [[f32; 3]; 2], camera: &Camera, views: &(Vec<Mat>, Vec<i32>), fog: &[Fog; 2]) {
    let eye = camera.eye;
    let mut v: [Vec<f32>; 4] = Default::default();
    let on = shining(lights, nodes);
    for l in &on {
        let (m, c) = (stand(nodes, l.id), nodes[&l.id].color);
        // Lights point along their own z axis, away from the viewer when unturned; tubes lie along x.
        let aim = model::unit([-m[8], -m[9], -m[10]]);
        let along = model::unit([m[0], m[1], m[2]]).map(|a| a * l.length / 2.);
        let start = if l.kind == 2. { [m[12] - along[0], m[13] - along[1], m[14] - along[2]] } else { [m[12], m[13], m[14]] };
        v[0].extend([start[0], start[1], start[2], l.kind]); v[1].extend([c[0] * l.power, c[1] * l.power, c[2] * l.power, l.radius]); v[2].extend([aim[0], aim[1], aim[2], l.cone[0]]);
        v[3].extend(if l.kind == 2. { [m[12] + along[0], m[13] + along[1], m[14] + along[2], l.falloff] } else { [l.cone[1].max(l.cone[0] + 1e-4), 0., 0., l.falloff] });
    }
    gl.use_program(Some(lit.simple.id));
    gl.uniform_1_i32(lit.at.get("count"), on.len() as i32);
    gl.uniform_2_i32(lit.at.get("foggy"), fog[0].on as i32, fog[1].on as i32);
    gl.uniform_4_f32_slice(lit.at.get("haze"), &fog.iter().flat_map(|f| [f.start, f.span(), f.thin, f.thick]).collect::<Vec<_>>()); gl.uniform_3_f32_slice(lit.at.get("mist"), &fog.iter().flat_map(|f| f.color).collect::<Vec<_>>());
    if !views.0.is_empty() { gl.uniform_matrix_4_f32_slice(lit.at.get("sees"), false, &views.0.concat()) }
    if !views.1.is_empty() { gl.uniform_1_i32_slice(lit.at.get("first"), &views.1) }
    gl.uniform_matrix_4_f32_slice(lit.at.get("view"), false, &camera.view);
    gl.active_texture(glow::TEXTURE3); gl.bind_texture(glow::TEXTURE_2D_ARRAY, Some(lit.dark.1)); gl.active_texture(glow::TEXTURE15); gl.bind_texture(glow::TEXTURE_2D_ARRAY, Some(lit.dark.1)); gl.active_texture(glow::TEXTURE0);
    for (n, v) in ["where_", "light", "aim", "tail"].iter().zip(&v) { if !v.is_empty() { gl.uniform_4_f32_slice(lit.at.get(*n), v) } }
    for (n, c) in [("high", ambient[0]), ("low", ambient[1]), ("f", eye)] { gl.uniform_3_f32(lit.at.get(n), c[0], c[1], c[2]) }
}
/// Prepares the lighting shader for one surface. `flags`: 2 = look from the real eye, 4 = light from above and below differs.
unsafe fn surface_of(gl: &glow::Context, lit: &Lit, f: &Finish, at: &Mat, flags: i32) {
    gl.use_program(Some(lit.simple.id));
    for (unit, t) in [(glow::TEXTURE1, &f.normal), (glow::TEXTURE2, &f.parts)] { if let Some(t) = t { gl.active_texture(unit); gl.bind_texture(glow::TEXTURE_2D, Some(t.id)) } }
    gl.uniform_1_i32(Some(&lit.simple.k), flags | f.lit as i32 | if f.fog { 0 } else { 16 } | if f.shaded { 0 } else { 32 }); gl.uniform_matrix_4_f32_slice(lit.at.get("w"), false, at);
    gl.uniform_4_i32(lit.at.get("maps"), f.maps[0], f.maps[1], f.maps[2], f.maps[3]); gl.uniform_2_f32(lit.at.get("surface"), f.metal, f.rough);
    for (n, c) in [("tint", f.tint), ("glow", f.glow)] { gl.uniform_3_f32(lit.at.get(n), c[0], c[1], c[2]) }
    gl.uniform_3_f32(lit.at.get("mirror"), f.mirror[0], f.mirror[1], 8.);
    // Flat pictures have no directions of their own, so they face the viewer.
    gl.vertex_attrib_3_f32(2, 0., 0., 1.); gl.vertex_attrib_4_f32(3, 1., 0., 0., 1.);
}
/// A square at a point in space that is turned towards the camera.
fn facing(c: &Camera, at: &Mat, p: [f32; 3], hw: f32, hh: f32, angle: f32, wide: f32) -> Mat {
    let v = model::mul(&c.view, at);
    let mid: [f32; 4] = std::array::from_fn(|r| v[r] * p[0] + v[4 + r] * p[1] + v[8 + r] * p[2] + v[12 + r]);
    // The lens scales both directions equally apart from the shape of the picture.
    let k = (c.view[1].powi(2) + c.view[5].powi(2) + c.view[9].powi(2)).sqrt();
    let (s, o) = angle.sin_cos();
    [o * hw * k / wide, -s * hw * k, 0., 0., s * hh * k / wide, o * hh * k, 0., 0., 0., 0., 0., 0., mid[0], mid[1], mid[2], mid[3]]
}
/// Draws a strip of picture along a line, its top at the newest end.
#[allow(clippy::too_many_arguments)]
unsafe fn ribbon(gl: &glow::Context, s: &shader_simple::Simple, flat: glow::VertexArray, bent: (glow::VertexArray, glow::Buffer, glow::Buffer), line: &[Knot], tex: glow::Texture, r: [f32; 4], w: f32, h: f32) {
    if line.len() < 2 { return }
    let last = line.len() as f32 - 1.;
    // The oldest place comes first, and gets the end of the picture.
    let corners: Vec<u8> = particles::edges(line).iter().enumerate().flat_map(|(i, e)| { let v = 1. - i as f32 / last; [e[0][0], e[0][1], 0., v, e[1][0], e[1][1], 1., v] }).flat_map(f32::to_ne_bytes).collect();
    gl.bind_vertex_array(Some(bent.0)); gl.bind_buffer(glow::ARRAY_BUFFER, Some(bent.1)); gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &corners, glow::STREAM_DRAW);
    gl.use_program(Some(s.id)); gl.active_texture(glow::TEXTURE0); gl.bind_texture(glow::TEXTURE_2D, Some(tex));
    gl.uniform_matrix_4_f32_slice(Some(&s.m), false, &[2. / w, 0., 0., 0., 0., -2. / h, 0., 0., 0., 0., 1., 0., -1., 1., 0., 1.]); gl.uniform_4_f32(Some(&s.r), r[0], r[1], r[2], r[3]);
    for i in 0..line.len() - 1 { let c: [f32; 4] = std::array::from_fn(|k| (line[i].color[k] + line[i + 1].color[k]) / 2.); if c[3] <= 0. { continue } gl.uniform_4_f32(Some(&s.c), c[0], c[1], c[2], c[3]); gl.draw_arrays(glow::TRIANGLE_STRIP, i as i32 * 2, 4) }
    gl.bind_vertex_array(Some(flat));
}
/// Draws a puppet in place of the square that `quad` would draw for the same picture.
#[allow(clippy::too_many_arguments)]
unsafe fn mesh(gl: &glow::Context, s: &shader_simple::Simple, flat: glow::VertexArray, bent: (glow::VertexArray, glow::Buffer, glow::Buffer), p: &Puppet, t: f32, size: [f32; 2], tex: glow::Texture, r: [f32; 4], m: &Mat, c: [f32; 4]) {
    let corners: Vec<u8> = p.pose(t).iter().zip(&p.vertices).flat_map(|(at, v)| [at[0] * 2. / size[0], -at[1] * 2. / size[1], v.uv[0], v.uv[1]]).flat_map(f32::to_ne_bytes).collect();
    gl.bind_vertex_array(Some(bent.0));
    gl.bind_buffer(glow::ARRAY_BUFFER, Some(bent.1)); gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &corners, glow::STREAM_DRAW);
    gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(bent.2)); gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, &p.indices.iter().flat_map(|i| i.to_ne_bytes()).collect::<Vec<_>>(), glow::STREAM_DRAW);
    gl.use_program(Some(s.id)); gl.active_texture(glow::TEXTURE0); gl.bind_texture(glow::TEXTURE_2D, Some(tex));
    gl.uniform_matrix_4_f32_slice(Some(&s.m), false, m); gl.uniform_4_f32(Some(&s.r), r[0], r[1], r[2], r[3]); gl.uniform_4_f32(Some(&s.c), c[0], c[1], c[2], c[3]);
    gl.draw_elements(glow::TRIANGLES, p.indices.len() as i32, glow::UNSIGNED_SHORT, 0);
    gl.bind_vertex_array(Some(flat));
}
unsafe fn quad(gl: &glow::Context, s: &shader_simple::Simple, tex: glow::Texture, r: [f32; 4], m: &Mat, c: [f32; 4]) {
    gl.use_program(Some(s.id)); gl.active_texture(glow::TEXTURE0); gl.bind_texture(glow::TEXTURE_2D, Some(tex));
    gl.uniform_matrix_4_f32_slice(Some(&s.m), false, m); gl.uniform_4_f32(Some(&s.r), r[0], r[1], r[2], r[3]); gl.uniform_4_f32(Some(&s.c), c[0], c[1], c[2], c[3]);
    gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
}
/// A picture at half its size. Coordinates run from 0 to 1, so nothing else has to know.
fn halve(w: usize, h: usize, px: &[u8]) -> (usize, usize, Vec<u8>) {
    let (sw, sh) = ((w / 2).max(1), (h / 2).max(1)); let mut out = Vec::with_capacity(sw * sh * 4);
    for y in 0..sh { for x in 0..sw { for c in 0..4 {
        let at = |x: usize, y: usize| px[(y.min(h - 1) * w + x.min(w - 1)) * 4 + c] as u32;
        out.push(((at(x * 2, y * 2) + at(x * 2 + 1, y * 2) + at(x * 2, y * 2 + 1) + at(x * 2 + 1, y * 2 + 1) + 2) / 4) as u8);
    } } }
    (sw, sh, out)
}
/// A surface with several samples per dot beside the frame, or nothing when the Mac can't make one.
fn smooth(gl: &glow::Context, frame: &Target, samples: i32, format: u32) -> Option<(Target, glow::Renderbuffer)> { unsafe {
    if samples < 2 { return None }
    let (color, fbo) = (gl.create_renderbuffer().ok()?, gl.create_framebuffer().ok()?);
    while gl.get_error() != glow::NO_ERROR {}
    gl.bind_renderbuffer(glow::RENDERBUFFER, Some(color));
    gl.renderbuffer_storage_multisample(glow::RENDERBUFFER, samples, format, frame.w, frame.h);
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
    gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::RENDERBUFFER, Some(color));
    if gl.get_error() == glow::NO_ERROR && gl.check_framebuffer_status(glow::FRAMEBUFFER) == glow::FRAMEBUFFER_COMPLETE { return Some((Target { fbo, ..*frame }, color)) }
    gl.delete_framebuffer(fbo); gl.delete_renderbuffer(color); None
} }
fn upload(gl: &glow::Context, w: i32, h: i32, px: &[u8], nearest: bool, clamp: bool) -> Result<glow::Texture> { unsafe {
    let id = gl.create_texture().map_err(|e| anyhow!(e))?;
    gl.bind_texture(glow::TEXTURE_2D, Some(id));
    gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA8 as i32, w, h, 0, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(Some(px)));
    gl.generate_mipmap(glow::TEXTURE_2D);
    let wrap = if clamp { glow::CLAMP_TO_EDGE } else { glow::REPEAT } as i32;
    let (min, mag) = if nearest { (glow::NEAREST, glow::NEAREST) } else { (glow::LINEAR_MIPMAP_LINEAR, glow::LINEAR) };
    for (k, v) in [(glow::TEXTURE_WRAP_S, wrap), (glow::TEXTURE_WRAP_T, wrap), (glow::TEXTURE_MIN_FILTER, min as i32), (glow::TEXTURE_MAG_FILTER, mag as i32)] { gl.tex_parameter_i32(glow::TEXTURE_2D, k, v) }
    Ok(id)
} }
/// The name for a surface that can hold brighter than white.
const HDR: &str = "rgba16f";
fn target(gl: &glow::Context, w: i32, h: i32) -> Result<Target> { surface(gl, w, h, "") }
fn surface(gl: &glow::Context, w: i32, h: i32, format: &str) -> Result<Target> { unsafe {
    // Simulations store signed values, which need floating-point buffers.
    let (inner, outer, kind) = match format { "r16f" => (glow::R16F, glow::RED, glow::FLOAT), "rg1616f" => (glow::RG16F, glow::RG, glow::FLOAT), HDR => (glow::RGBA16F, glow::RGBA, glow::FLOAT), "r8" => (glow::R8, glow::RED, glow::UNSIGNED_BYTE), _ => (glow::RGBA8, glow::RGBA, glow::UNSIGNED_BYTE) };
    let tex = gl.create_texture().map_err(|e| anyhow!(e))?;
    gl.bind_texture(glow::TEXTURE_2D, Some(tex));
    gl.tex_image_2d(glow::TEXTURE_2D, 0, inner as i32, w, h, 0, outer, kind, glow::PixelUnpackData::Slice(None));
    for (k, v) in [(glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE), (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE), (glow::TEXTURE_MIN_FILTER, glow::LINEAR), (glow::TEXTURE_MAG_FILTER, glow::LINEAR)] { gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32) }
    let fbo = gl.create_framebuffer().map_err(|e| anyhow!(e))?;
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
    gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(tex), 0);
    if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE { bail!("Could not create a {w}x{h} render target") }
    gl.clear_color(0., 0., 0., 0.); gl.clear(glow::COLOR_BUFFER_BIT);
    Ok(Target { fbo, tex, w, h })
} }


#[cfg(test)]
mod tests {
    use super::*; use crate::audio::SILENCE;
    use serde_json::json;
    #[test] fn reads_number_lists() { assert_eq!(floats(&json!("0.0, 1.0")), [0., 1.]); assert_eq!(floats(&json!("1 0.5  2")), [1., 0.5, 2.]); }
    #[test] fn picks_blend_modes() {
        assert_eq!((blend_of(&json!("additive"), &Value::Null), blend_of(&json!("translucent"), &json!(2)), blend_of(&Value::Null, &json!(12))), (Blend::Add, Blend::Multiply, Blend::Mix(12)));
    }
    #[test] fn user_properties_override_values() {
        let p = json!({ "tint": { "value": "1 0 0" }, "mode": { "value": "2" } }); let p = p.as_object().unwrap();
        assert_eq!(floats(&resolve(&json!({ "user": "tint", "value": "0 0 0" }), p)), [1., 0., 0.]);
        assert_eq!(resolve(&json!({ "user": { "name": "mode", "condition": "2" }, "value": false }), p), true);
        assert_eq!(resolve(&json!({ "user": "gone", "value": 3 }), p), 3);
    }
    #[test] fn places_quads_with_the_top_row_first() {
        let m = place(50., 100., 50., 0., 0., 100., 100.);
        assert!(m[12].abs() < 1e-6 && (m[13] + 1.).abs() < 1e-6, "scene top maps to clip -1");
    }

    #[test] fn fog_thickens_between_its_ends() {
        let g = serde_json::json!({ "fogdistance": true, "fogdistancestart": 10, "fogdistanceend": 30, "fogdistanceenddensity": 0.8, "fogheight": { "value": true }, "fogheightstart": 5, "fogheightend": -5, "fogheightcolor": "1 0 0" });
        let f = ["distance", "height"].map(|k| Fog::read(&g, &Map::new(), k));
        assert!(f[0].at(0.) == 0. && (f[0].at(20.) - 0.2).abs() < 1e-5 && (f[0].at(99.) - 0.8).abs() < 1e-5);
        assert!(f[1].at(9.) == 0. && f[1].at(-9.) == 1. && f[1].color == [1., 0., 0.]);
        assert!((clear_of(&f, [0., 6., 0.], [40., 6., 0.]) - 0.2).abs() < 1e-5);
        let none = Fog::read(&serde_json::json!({}), &Map::new(), "distance"); assert!(!none.on && none.at(1e6) == 0.);
        assert!(Fog { on: true, thick: 1., ..Default::default() }.at(1.).is_finite());
    }
    /// Draws wallpapers off screen: DP_ITEM is a comma-separated list of folders, DP_OUT receives a PNG for each.
    #[test] #[ignore = "needs downloaded wallpapers"] #[allow(deprecated)] fn snapshot() {
        use objc2::AnyThread;
        use objc2_app_kit::{NSOpenGLContext, NSOpenGLPixelFormat};
        let (engine, out) = (std::env::var("DP_ENGINE").unwrap(), std::env::var("DP_OUT").unwrap());
        for dir in std::env::var("DP_ITEM").unwrap().split(',') {
            // DP_QUALITY is "samples half shade mirrors soft around", such as "4 0 2048 1 0 0".
            let quality = std::env::var("DP_QUALITY").map_or(Default::default(), |q| { let q: Vec<i32> = q.split(' ').map(|x| x.parse().unwrap()).collect(); Quality { hdr: false, samples: q[0], half: q[1] != 0, shade: q[2], mirrors: q[3] != 0, soft: q[4] != 0, around: q[5] } });
            let id = dir.trim_end_matches("/preview").rsplit('/').next().unwrap();
            let w = crate::library::load(dir.as_ref()).unwrap();
            let attrs: [u32; 8] = [99, 0x4100, 8, 24, 11, 8, 73, 0];
            let format = unsafe { NSOpenGLPixelFormat::initWithAttributes(NSOpenGLPixelFormat::alloc(), std::ptr::NonNull::from(&attrs[0])) }.unwrap();
            let ctx = NSOpenGLContext::initWithFormat_shareContext(NSOpenGLContext::alloc(), &format, None).unwrap();
            ctx.makeCurrentContext();
            let mut s = match Scene::load_with(crate::player::gl().unwrap(), dir.as_ref(), None, Some(engine.as_ref()), &w.properties, quality) { Ok(s) => s, Err(e) => { println!("{id}: LOAD FAILED {e:#}"); continue } };
            for x in &s.skipped { println!("{id}: skipped {}", x.chars().take(330).collect::<String>()) }
            // DP_CLICK is an optional "x y" in −1..1 to click part-way through.
            let at = std::env::var("DP_CLICK").ok().map(|c| { let f = floats(&Value::String(c)); [f[0], f[1]] });
            let (click, at) = (at.is_some(), at.unwrap_or([0.; 2]));
            // DP_SOUND plays a fixed pattern of levels: loud bass falling away towards the treble.
            if std::env::var_os("DP_SOUND").is_some() { s.sound = [std::array::from_fn(|i| 1. - i as f32 / 64.); 2] }
            // DP_SONG pretends that this title is playing.
            if let Ok(title) = std::env::var("DP_SONG") { s.song = (crate::media::Song { title, artist: "The Testers".into(), state: 1, length: 200., turn: 1, ..Default::default() }, true) }
            // DP_AT shifts the clock, to compare different moments of an animation.
            if let Some(at) = std::env::var("DP_AT").ok().and_then(|v| v.parse::<f32>().ok()) { s.start -= std::time::Duration::from_secs_f32(at) }
            // Somewhere to draw to, so that a real error isn't lost among complaints about the missing window.
            let to = target(&s.gl, 1600, 900).unwrap(); s.screen = Some(to.fbo);
            for i in 0..45 { if click && i == 5 { s.buttons.push(true) } if click && i == 7 { s.buttons.push(false) } s.draw(1600, 900, at, "cover", 1.); std::thread::sleep(std::time::Duration::from_millis(30)) }
            // DP_LOOK is how to show it, as JSON; then the picture is what a window would get.
            let window = std::env::var("DP_LOOK").ok().map(|l| { let l: crate::look::Look = serde_json::from_str(&l).unwrap(); let t = target(&s.gl, 1600, 900).unwrap(); (s.flip, s.colors, s.screen) = (l.flip, l.colors(), Some(t.fbo)); s.draw(1600, 900, at, l.fit.as_deref().unwrap_or("cover"), 1.); t });
            let shown = window.as_ref().unwrap_or(&s.frame);
            let (fw, fh) = (shown.w, shown.h);
            let mut px = vec![0u8; (fw * fh * 4) as usize];
            let err = unsafe {
                bind(&s.gl, shown);
                s.gl.read_pixels(0, 0, fw, fh, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut px)));
                s.gl.get_error()
            };
            for p in px.chunks_exact_mut(4) { p[3] = 255 }
            image::RgbaImage::from_raw(fw as u32, fh as u32, px).unwrap().save(format!("{out}/{id}.png")).unwrap();
            println!("{id}: {fw}x{fh}, {} layers, {} skipped, gl error {err}, smoothed {}, copy {}", s.layers.len(), s.skipped.len(), s.multi.is_some(), s.copy.made.get().is_some());
        }
    }

    /// Draws the DP_ITEM scenes for an HDR screen: only the glow may pass white, and it must stay within reason.
    #[test] #[ignore = "needs downloaded wallpapers"] #[allow(deprecated)] fn hdr_glows_past_white() {
        use objc2::AnyThread;
        use objc2_app_kit::{NSOpenGLContext, NSOpenGLPixelFormat};
        let engine = std::env::var("DP_ENGINE").unwrap();
        for dir in std::env::var("DP_ITEM").unwrap().split(',') {
            let w = crate::library::load(dir.as_ref()).unwrap();
            println!("{dir}: made for HDR {}", Scene::is_hdr(dir.as_ref(), Some(engine.as_ref()), &w.properties));
            let attrs: [u32; 8] = [99, 0x4100, 8, 24, 11, 8, 73, 0];
            let format = unsafe { NSOpenGLPixelFormat::initWithAttributes(NSOpenGLPixelFormat::alloc(), std::ptr::NonNull::from(&attrs[0])) }.unwrap();
            let ctx = NSOpenGLContext::initWithFormat_shareContext(NSOpenGLContext::alloc(), &format, None).unwrap();
            ctx.makeCurrentContext();
            let mut s = Scene::load_with(crate::player::gl().unwrap(), dir.as_ref(), None, Some(engine.as_ref()), &w.properties, Quality { hdr: true, samples: 2, ..Default::default() }).unwrap();
            let to = target(&s.gl, 1600, 900).unwrap(); s.screen = Some(to.fbo);
            for glows in [false, true] {
                s.glows = glows; s.start -= std::time::Duration::from_secs(2);
                for _ in 0..30 { s.draw(1600, 900, [0.; 2], "cover", 1.); std::thread::sleep(std::time::Duration::from_millis(20)) }
                let (fw, fh) = (s.frame.w, s.frame.h); let mut px = vec![0u8; (fw * fh * 16) as usize];
                let err = unsafe { bind(&s.gl, &s.frame); s.gl.read_pixels(0, 0, fw, fh, glow::RGBA, glow::FLOAT, glow::PixelPackData::Slice(Some(&mut px))); s.gl.get_error() };
                let v: Vec<f32> = px.chunks_exact(4).enumerate().filter(|(i, _)| i % 4 != 3).map(|(_, b)| f32::from_ne_bytes(b.try_into().unwrap())).collect();
                let (top, past, mean) = (v.iter().cloned().fold(0., f32::max), v.iter().filter(|x| **x > 1.).count() as f32 / v.len() as f32, v.iter().sum::<f32>() / v.len() as f32);
                println!("  glow {glows}: brightest {top:.2}, {:.2}% past white, average {mean:.3}, gl error {err}", past * 100.);
                assert!(v.iter().all(|x| x.is_finite()) && err == 0 && (glows || top <= 1.));
                if let Ok(out) = std::env::var("DP_OUT") { let rgb: Vec<u8> = v.iter().map(|x| (x / 2. * 255.).clamp(0., 255.) as u8).collect(); image::RgbImage::from_raw(fw as u32, fh as u32, rgb).unwrap().save(format!("{out}/hdr-{glows}.png")).unwrap() }
            }
        }
    }

    #[test] fn smoothing_is_kept_where_edges_show() {
        let (mid, scene, one) = ([960., 540., 0.], [1920., 1080.], [1.; 3]);
        let edge = |size, scale, angle, travel| slanted_or_loose(mid, size, scale, angle, travel, scene);
        // Still and upright: small or large makes no difference.
        assert!(!edge([300., 200.], one, 0., [0.; 2]) && !edge(scene, one, 0., [0.; 2]));
        assert!(edge(scene, one, 0.01, [0.; 2]));
        // Moving with the pointer shows an edge, unless enough of the picture lies outside the scene.
        assert!(edge(scene, one, 0., [10., 0.]) && edge(scene, one, 0., [0., 10.]));
        assert!(!edge(scene, [1.1, 1.1, 1.], 0., [10., 10.]) && !edge(scene, [-1.1, 1.1, 1.], 0., [10., 10.]) && edge(scene, [1.1, 1.1, 1.], 0., [200., 0.]));
    }
    #[test] fn halved_pictures_keep_their_colors() {
        let px: Vec<u8> = (0..5 * 2).flat_map(|i| if i % 5 < 2 { [200, 0, 0, 255] } else { [0, 100, 0, 255] }).collect();
        assert_eq!(halve(5, 2, &px), (2, 1, vec![200, 0, 0, 255, 0, 100, 0, 255]));
        assert_eq!(halve(1, 1, &[9, 8, 7, 6]), (1, 1, vec![9, 8, 7, 6]));
    }
    #[test] fn shaking_never_shows_an_edge() {
        let s = Shake { size: 1.5, speed: 3., rough: 2. }; let mut far = 0f32;
        for i in 0..5000 { let ([x, y], zoom) = s.at(i as f32 * 0.05); far = far.max(x.abs()).max(y.abs()); assert!(x.abs() <= zoom - 1. + 1e-5 && y.abs() <= zoom - 1. + 1e-5) }
        assert!(far > 0.015);
        assert_eq!(Shake { size: 0., speed: 3., rough: 1. }.at(4.), ([0., 0.], 1.));
    }

    /// Runs scripts and keyframes against a small scene, without drawing.
    /// Loads and drops the DP_ITEM scenes again and again; memory should level off instead of growing.
    #[test] #[ignore = "needs downloaded wallpapers"] #[allow(deprecated)] fn switching_keeps_memory_level() {
        use objc2::AnyThread;
        use objc2_app_kit::{NSOpenGLContext, NSOpenGLPixelFormat};
        let engine = std::env::var("DP_ENGINE").unwrap();
        let used = || { let o = std::process::Command::new("footprint").arg(std::process::id().to_string()).output().unwrap(); String::from_utf8_lossy(&o.stdout).lines().find_map(|l| l.split("Footprint: ").nth(1).map(|x| x.split('(').next().unwrap().trim().to_string())).unwrap_or_default() };
        for round in 0..8 {
            for dir in std::env::var("DP_ITEM").unwrap().split(',') { objc2::rc::autoreleasepool(|_| {
                let w = crate::library::load(dir.as_ref()).unwrap();
                let attrs: [u32; 8] = [99, 0x4100, 8, 24, 11, 8, 73, 0];
                let format = unsafe { NSOpenGLPixelFormat::initWithAttributes(NSOpenGLPixelFormat::alloc(), std::ptr::NonNull::from(&attrs[0])) }.unwrap();
                let ctx = NSOpenGLContext::initWithFormat_shareContext(NSOpenGLContext::alloc(), &format, None).unwrap();
                ctx.makeCurrentContext();
                let mut s = Scene::load(crate::player::gl().unwrap(), dir.as_ref(), Some(engine.as_ref()), &w.properties).unwrap();
                for _ in 0..10 { s.draw(1600, 900, [0.; 2], "cover", 1.) }
                drop(s);
                if std::env::var_os("DP_CLEAR").is_some() { NSOpenGLContext::clearCurrentContext() }
            }) }
            println!("round {round}: {}", used());
        }
    }
    #[test] #[ignore = "needs the engine's files"] fn scripts_change_layers() {
        let engine = std::env::var("DP_ENGINE").unwrap();
        let a = Assets::open(std::path::Path::new("/nonexistent"), Some(engine.as_ref())).unwrap();
        let objects: Vec<Value> = serde_json::from_value(serde_json::json!([
            { "id": 1, "name": "a", "origin": { "value": "1 2 0", "script": "import * as WEMath from 'WEMath';\nexport var scriptProperties = createScriptProperties().addSlider({name:'k',value:1}).finish();\nexport function update(v) { v.x = WEMath.mix(0, 10, 0.5) * scriptProperties.k; thisScene.getLayer('b').visible = false; return v; }", "scriptproperties": { "k": 3 } } },
            { "id": 2, "name": "b", "alpha": { "value": 1, "animation": { "c0": [{ "frame": 0, "value": 0 }, { "frame": 30, "value": 1 }], "options": { "fps": 30, "length": 30, "mode": "loop" } } } },
            { "id": 3, "name": "c", "alpha": { "value": 1, "script": "export function update() { while (true) {} }" } },
            { "id": 5, "name": "e", "alpha": { "value": 1, "script": "let on = false; export function cursorClick() { on = true; } export function update(v) { return on ? 0.25 : v; }" } },
            { "id": 6, "name": "f", "particle": "x", "instanceoverride": { "id": 9, "rate": { "value": 2, "script": "export function update(v) { return v + 3; }" }, "size": { "value": 1, "animation": { "c0": [{ "frame": 0, "value": 4 }], "options": { "fps": 30, "length": 30 } } } } },
            { "id": 4, "name": "d", "text": { "value": "x", "script": "export function init(v) { return v + '!'; }" } },
        ])).unwrap();
        let (s, problems) = Scripts::new(&a, &objects, &Map::new(), [100., 100.], |v| resolve(v, &Map::new())).unwrap().unwrap();
        assert!(problems.is_empty(), "{problems:?}");
        assert!(s.drives(1, "origin") && s.drives(4, "text"));
        let began = Instant::now();
        let seen: Vec<String> = s.frame(0.5, 0.5, 0., [0.; 2], &[], &[], &SILENCE).into_iter().map(|c| match c { Change::Layer(i, k, v) => format!("{i} {k} {v}"), Change::Problem(p) => format!("problem {p}"), _ => String::new() }).collect();
        println!("{seen:#?}");
        assert!(began.elapsed().as_millis() < 1000, "an endless script must be stopped");
        for want in ["1 origin [15,2,0]", "2 visible false", "4 text \"x!\"", "6 instanceoverride.rate [5]", "6 instanceoverride.size [4]"] { assert!(seen.iter().any(|s| s == want), "{want} missing") }
        assert!(seen.iter().any(|s| s.starts_with("2 alpha 0.5")));
        let clicked = |hits: &[i64]| { s.frame(0.6, 0.1, 0., [0.; 2], hits, &[true], &SILENCE); s.frame(0.7, 0.1, 0., [0.; 2], hits, &[false], &SILENCE).iter().any(|c| matches!(c, Change::Layer(5, k, v) if k == "alpha" && *v == json!(0.25))) };
        assert!(!clicked(&[1]), "a click elsewhere must not count");
        assert!(clicked(&[5]));
    }
}
