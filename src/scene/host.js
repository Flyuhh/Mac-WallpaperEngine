// The objects wallpaper scripts expect. Runs in an embedded engine with no file or network access.
// Vec2, Vec3 and createScriptProperties come from the user's own copy of the engine.
globalThis.__dp = (() => {
  const D = 180 / Math.PI, layers = [], byId = new Map(), entries = [], anims = [], timers = new Map();
  let out = [], ears = [], nextTimer = 1, current = null, made = 0, over = new Set(), presses = [], moved = false, song = null, news = [], fresh = [];
  const nums = v => typeof v === 'number' ? [v, v, v] : typeof v === 'boolean' ? [+v] : v && typeof v === 'object' ? [v.x, v.y, v.z, v.w].filter(n => n !== undefined) : String(v ?? '').trim().split(/[\s,]+/).filter(Boolean).map(Number).filter(n => !isNaN(n));
  const v3 = (v, d = 0) => { const n = nums(v); return new Vec3(n[0] ?? d, n[1] ?? n[0] ?? d, n[2] ?? d); };
  const guess = v => { if (typeof v !== 'string') return v; const n = nums(v), c = v.trim().split(/\s+/).length; return !n.length || n.length !== c ? v : n.length === 1 ? n[0] : n.length === 2 ? new Vec2(n[0], n[1]) : new Vec3(n[0], n[1], n[2]); };
  const still = () => ({ rate: 1, fps: 30, frameCount: 1, duration: 0, name: '', blend: 1, visible: true, play() {}, pause() {}, stop() {}, isPlaying: () => false, getFrame: () => 0, setFrame() {}, join() {}, addEndedCallback() {} });
  // Handles for the keyframes on one object, so scripts can start, stop and rewind them.
  const animation = (at = [], key, name) => {
    const own = anims.filter(a => at.every((n, i) => a.at[i] === n) && (name ? a.spec.options?.name === name : !key || a.at.length > at.length || a.key === key));
    if (!own.length) return still();
    const all = f => { for (const a of own) f(a); }, one = own[0];
    return { ...still(), fps: one.fps, frameCount: one.length, duration: one.length / one.fps, name: one.spec.options?.name || '', get rate() { return one.rate; }, set rate(v) { all(a => { a.rate = +v; }); },
      play() { all(a => { if (a.once && a.frame >= a.length) a.frame = 0; a.playing = true; }); }, pause() { all(a => { a.playing = false; }); }, stop() { all(a => { a.playing = false; a.frame = 0; }); },
      isPlaying: () => one.playing, getFrame: () => one.frame, setFrame(f) { all(a => { a.frame = +f; }); } };
  };
  const VEC = { origin: 0, scale: 1, angles: 0, color: 1 };

  class Layer {
    constructor(d, live) {
      Object.defineProperty(this, '_', { value: { live, given: d, effects: (d.effects || []).map((e, i) => new Effect(d.id, i, e)), parent: d.parent } });
      this.id = d.id; this.name = d.name || ''; this.size = v3(d.size); this.font = d.font; this.perspective = !!d.perspective;
      for (const k in VEC) { const v = v3(d[k], VEC[k]); this._[k] = k === 'angles' ? v.multiply(D) : v; }
      this._.alpha = +(d.alpha ?? 1); this._.visible = d.visible !== false; this._.text = String(d.text ?? ''); this._.pointsize = +(d.pointsize ?? 32); this._.brightness = +(d.brightness ?? 1);
    }
    _set(k, v) {
      if (k in VEC) { v = v3(v, VEC[k]); this._[k] = v; const n = k === 'angles' ? v.multiply(1 / D) : v; v = [n.x, n.y, n.z]; }
      else { v = k === 'text' ? String(v) : k === 'visible' ? !!v : +v; if (this._[k] === v) return; this._[k] = v; }
      if (this._.live) out.push(['l', this.id, k, v]);
    }
    getParent() { return byId.get(this._.parent) ?? null; }
    // Where the layer ends up on the wallpaper, including everything it is attached to; column by column.
    getTransformMatrix() {
      const o = this._.origin, k = this._.scale, r = this._.angles.multiply(1 / D), [a, b, c] = [Math.cos(r.x), Math.cos(r.y), Math.cos(r.z)], [d, e, f] = [Math.sin(r.x), Math.sin(r.y), Math.sin(r.z)];
      const own = [b * c * k.x, b * f * k.x, -e * k.x, 0, (d * e * c - a * f) * k.y, (d * e * f + a * c) * k.y, d * b * k.y, 0, (a * e * c + d * f) * k.z, (a * e * f - d * c) * k.z, a * b * k.z, 0, o.x, o.y, o.z, 1];
      const up = this.getParent()?.getTransformMatrix().m;
      return new Mat4(up ? own.map((_, i) => { const col = i - i % 4; return [0, 1, 2, 3].reduce((t, j) => t + up[j * 4 + i % 4] * own[col + j], 0); }) : own);
    }
    getChildren() { return layers.filter(l => l._.parent === this.id); }
    getEffect(n) { return typeof n === 'number' ? this._.effects[n] : this._.effects.find(e => e.name === n); }
    getEffectCount() { return this._.effects.length; }
    getAnimation(n) { return animation([this.id], null, n); } getTextureAnimation() { return still(); } getAnimationLayer() { return still(); } getAnimationLayerCount() { return 0; } getVideoTexture() { return still(); }
    playSingleAnimation() { return still(); } getBoneCount() { return 0; } getBoneIndex() { return -1; }
    play() {} pause() {} stop() {} isPlaying() { return false; } isObjectValid() { return this._.live; } emitParticles() {} setParent() {}
  }
  for (const k of [...Object.keys(VEC), 'alpha', 'visible', 'text', 'pointsize', 'brightness'])
    Object.defineProperty(Layer.prototype, k, { get() { const v = this._[k]; return k in VEC ? v.copy() : v; }, set(v) { this._set(k, v); } });

  class Effect {
    constructor(layer, i, d) { this.name = d.name || ''; this._ = { layer, i, visible: d.visible !== false }; this._.mats = (d.passes || []).map((p, n) => material(layer, i, n, p)); }
    get visible() { return this._.visible; }
    set visible(v) { v = !!v; if (v !== this._.visible) { this._.visible = v; out.push(['e', this._.layer, this._.i, v]); } }
    getMaterial(i = 0) { return this._.mats[i]; } getMaterialCount() { return this._.mats.length; } getAnimation(n) { return animation([this._.layer, this._.i], null, n); } executeMaterialFunction() {}
    setMaterialProperty(k, v) { for (const m of this._.mats) m[k] = v; } getMaterialProperty(k) { return this._.mats[0]?.[k]; }
  }
  const material = (layer, effect, pass, values) => {
    const m = Object.fromEntries(Object.entries(values).map(([k, v]) => [k.toLowerCase(), guess(v)]));
    const set = (k, v) => { k = String(k).toLowerCase(); m[k] = v; out.push(['c', layer, effect, pass, k, nums(typeof v === 'number' ? { x: v } : v)]); return true; };
    const own = { setValue: set, getValue: k => m[String(k).toLowerCase()], getAnimation: n => animation([layer, effect, pass], null, n) };
    return new Proxy(m, { get: (_, k) => typeof k !== 'string' ? undefined : k in own ? own[k] : m[k.toLowerCase()], set: (_, k, v) => set(k, v) });
  };

  const timer = (f, ms, every) => { const id = nextTimer++; timers.set(id, { f, at: engine.runtime + (ms || 0) / 1000, every: every ? Math.max(ms || 0, 10) / 1000 : 0 }); return () => timers.delete(id); };
  globalThis.engine = {
    runtime: 0, frametime: 0, timeOfDay: 0, canvasSize: new Vec2(1920, 1080), screenResolution: new Vec2(1920, 1080), userProperties: {},
    AUDIO_RESOLUTION_16: 16, AUDIO_RESOLUTION_32: 32, AUDIO_RESOLUTION_64: 64,
    isDesktopDevice: () => true, isMobileDevice: () => false, isTabletDevice: () => false, isWallpaper: () => true, isScreensaver: () => false, isRunningInEditor: () => false,
    isPortrait() { return this.screenResolution.y > this.screenResolution.x; }, isLandscape() { return !this.isPortrait(); },
    registerAudioBuffers: (n = 64) => { n = [16, 32, 64].includes(+n) ? +n : 64; const b = { left: new Float32Array(n), right: new Float32Array(n), average: new Float32Array(n) }; ears.push(b); return b; },
    registerAsset: f => f, setTimeout: (f, ms) => timer(f, ms, false), setInterval: (f, ms) => timer(f, ms, true), openUserShortcut() {},
  };
  globalThis.setTimeout = engine.setTimeout; globalThis.setInterval = engine.setInterval; globalThis.clearTimeout = globalThis.clearInterval = f => { if (typeof f === 'function') f(); };
  globalThis.input = { cursorWorldPosition: new Vec3(0, 0, 0), cursorScreenPosition: new Vec2(0, 0), cursorLeftDown: false };
  globalThis.console = { log() {}, warn() {}, error() {}, info() {} };
  const store = new Map();
  globalThis.localStorage = { LOCATION_GLOBAL: 0, LOCATION_SCREEN: 1, get: k => store.get(k), set: (k, v) => { store.set(k, v); }, delete: k => store.delete(k), remove: k => store.delete(k), clear: () => store.clear() };
  globalThis.thisScene = {
    getLayer: n => typeof n === 'number' ? layers[n] : layers.find(l => l.name === n), getLayerByID: n => byId.get(+n), getLayerCount: () => layers.length, getLayerIndex: l => layers.indexOf(typeof l === 'string' ? thisScene.getLayer(l) : l), enumerateLayers: () => layers.slice(),
    // Takes an asset path or a full description, like the ones stored in a scene.
    createLayer(d) {
      if (made >= 512) throw new Error('too many layers');
      made++;
      const id = -1e6 - nextTimer++, c = typeof d === 'string' ? { [/^particles\//.test(d) ? 'particle' : 'image']: d } : Object.fromEntries(Object.entries(d || {}).map(([k, v]) => [k, v && typeof v === 'object' && 'x' in v ? nums(v) : v]));
      if (c.angles) c.angles = nums(v3(c.angles));
      const l = new Layer({ ...c, id, origin: c.origin?.join?.(' ') ?? c.origin, scale: c.scale?.join?.(' ') ?? c.scale, angles: c.angles?.join?.(' ') ?? c.angles, color: c.color?.join?.(' ') ?? c.color }, true);
      layers.push(l); byId.set(id, l); out.push(['n', id, c]); return l;
    },
    destroyLayer(l) { l = typeof l === 'object' ? l : thisScene.getLayer(l); const i = layers.indexOf(l); if (i < 0 || l.id > -1e6) return false; layers.splice(i, 1); byId.delete(l.id); l._.live = false; made--; out.push(['d', l.id]); return true; },
    sortLayer(l, to) { l = typeof l === 'object' ? l : thisScene.getLayer(l); const i = layers.indexOf(l); if (i < 0) return; layers.splice(i, 1); layers.splice(Math.max(0, +to), 0, l); out.push(['o', l.id, layers.slice(layers.indexOf(l) + 1).map(x => x.id)]); },
    getInitialLayerConfig: () => ({}), getAnimation: n => animation([], null, n),
    getCameraTransforms: () => ({ eye: new Vec3(0, 0, 1), center: new Vec3(0, 0, 0), up: new Vec3(0, 1, 0), zoom: 1 }), setCameraTransforms() {},
  };

  // Keyframes: handles with no height ease in and out, which a cubic over the segment reproduces.
  const sample = (keys, f) => {
    if (!keys?.length) return 0;
    if (f <= keys[0].frame) return keys[0].value;
    for (let i = 1; i < keys.length; i++) if (f <= keys[i].frame) {
      const a = keys[i - 1], b = keys[i], t = (f - a.frame) / Math.max(b.frame - a.frame, 1e-6), u = 1 - t, p = !!a.front?.enabled, q = !!b.back?.enabled, d = b.value - a.value;
      return u * u * u * a.value + 3 * u * u * t * (p ? a.value + (a.front.y || 0) : a.value + d / 3) + 3 * u * t * t * (q ? b.value + (b.back.y || 0) : b.value - d / 3) + t * t * t * b.value;
    }
    return keys[keys.length - 1].value;
  };
  const animate = a => {
    const len = a.length; if (a.playing) a.frame += engine.frametime * a.fps * a.rate;
    let f = a.frame;
    if (a.spec.options?.mode === 'mirror') { f %= len * 2; if (f > len) f = 2 * len - f; } else if (a.once) { f = Math.min(f, len); if (a.frame >= len) { a.frame = len; a.playing = false; } } else f %= len;
    const v = ['c0', 'c1', 'c2', 'c3'].filter(k => a.spec[k]).map((k, i) => sample(a.spec[k], f) + (a.spec.relative ? a.base[i] ?? 0 : 0));
    if (a.key in VEC && a.at.length === 1) out.push(['l', a.at[0], a.key, v]);
    else if (a.key.startsWith('instanceoverride.')) out.push(['l', a.at[0], a.key, v]);
    else if (a.at.length === 1) out.push(['l', a.at[0], a.key, a.key === 'visible' ? v[0] > 0.5 : v[0]]);
    else out.push(['c', ...a.at, a.key.toLowerCase(), v]);
  };
  // The settings a particle layer was given, such as how many particles it sends out.
  const settings = l => l._.settings ??= (() => {
    const was = Object.fromEntries(Object.entries(l._.given || {}).filter(([k]) => k.startsWith('instanceoverride.')).map(([k, v]) => [k, guess(v)]));
    const full = k => k.startsWith('instanceoverride.') ? k : 'instanceoverride.' + k;
    return new Proxy(l, { get: (_, k) => typeof k !== 'string' ? undefined : k in l ? l[k] : was[full(k)] ?? (/controlpoint/.test(k) ? new Vec3(0, 0, 0) : 1), set: (_, k, v) => { k = full(k); was[k] = v; if (l._.live) out.push(['l', l.id, k, nums(typeof v === 'number' ? { x: v } : v)]); return true; } });
  })();
  const target = e => { const l = byId.get(e.at[0]); if (l && e.key.startsWith('instanceoverride.')) return settings(l); return e.at.length === 1 ? l : e.at.length === 2 ? l.getEffect(e.at[1]) : l.getEffect(e.at[1]).getMaterial(e.at[2]); };
  const run = (e, f, ...a) => { try { return f(...a); } catch (x) { if (++e.errors >= 3) e.off = true; if (e.errors === 1) out.push(['x', `${e.key} script: ${x}`]); } };

  return {
    setup(s) {
      engine.canvasSize = new Vec2(s.width, s.height); engine.screenResolution = new Vec2(s.width, s.height);
      engine.userProperties = Object.fromEntries(Object.entries(s.props).map(([k, p]) => [k, p?.type === 'color' ? v3(p.value) : p?.value ?? p]));
      for (const d of s.layers) { const l = new Layer(d, true); layers.push(l); byId.set(d.id, l); }
      for (const a of s.animations) { const o = a.spec.options || {}; anims.push({ ...a, base: nums(a.value), fps: o.fps || 30, length: Math.max(o.length || 1, 1e-6), once: o.mode === 'single', playing: !o.startpaused, frame: 0, rate: 1 }); }
      for (const e of s.scripts) entries.push({ ...e, errors: 0, off: true });
    },
    layer: n => byId.get(entries[n].at[0]), object: n => target(entries[n]),
    begin(n) { current = entries[n].properties; },
    register(n, x) { const e = entries[n]; Object.assign(e, x); e.off = false;
      if (e.settings) for (const k in current) if (k in e.settings) { const v = current[k]; e.settings[k] = e.settings[k] instanceof Vec3 || /^[-\d.]+ [-\d.]+ [-\d.]+$/.test(v) ? v3(v) : v; } },
    start(n) {
      const e = entries[n];
      if (!e.off) {
        const t = target(e), first = e.at.length === 3 ? guess(e.value) : t[e.key];
        if (e.init) { const r = run(e, e.init, first); if (r !== undefined) t[e.key] = r; }
        if (e.applyUserProperties) run(e, e.applyUserProperties, engine.userProperties);
        if (e.resizeScreen) run(e, e.resizeScreen, engine.screenResolution);
      }
    },
    // 64 levels for the left channel, then 64 for the right.
    hear(all) {
      for (const b of ears) { const n = b.left.length, w = 64 / n;
        for (let i = 0; i < n; i++) { let l = 0, r = 0; for (let k = 0; k < w; k++) { l += all[i * w + k]; r += all[64 + i * w + k]; } b.left[i] = l / w; b.right[i] = r / w; b.average[i] = (l + r) / w / 2; } }
    },
    song(text) {
      const s = JSON.parse(text), was = song || {}; song = s;
      if (was.enabled !== s.enabled) news.push(['mediaStatusChanged', () => ({ enabled: s.enabled })]);
      if (was.title !== s.title || was.artist !== s.artist || was.albumTitle !== s.albumTitle) {
        news.push(['mediaPropertiesChanged', () => ({ title: s.title, artist: s.artist, albumTitle: s.albumTitle, albumArtist: s.albumArtist, subTitle: '', genres: s.genres, contentType: 'music' })]);
        // Players don't share their cover pictures, so wallpapers get plain colours to work with.
        news.push(['mediaThumbnailChanged', () => ({ hasThumbnail: false, primaryColor: new Vec3(1, 1, 1), secondaryColor: new Vec3(0.5, 0.5, 0.5), tertiaryColor: new Vec3(0.25, 0.25, 0.25), textColor: new Vec3(0, 0, 0), highContrastColor: new Vec3(0, 0, 0) })]);
      }
      if (was.state !== s.state) news.push(['mediaPlaybackChanged', () => ({ state: s.state })]);
      if (s.duration > 0) news.push(['mediaTimelineChanged', () => ({ position: s.position, duration: s.duration })]);
    },
    frame(t, dt, day, x, y, hits, buttons) {
      fresh = news; news = [];
      over = new Set(JSON.parse(hits)); presses = JSON.parse(buttons); moved = x !== input.cursorWorldPosition.x || y !== input.cursorWorldPosition.y;
      for (const b of presses) input.cursorLeftDown = b;
      engine.runtime = t; engine.frametime = dt; engine.timeOfDay = day;
      input.cursorWorldPosition = new Vec3(x, y, 0); input.cursorScreenPosition = new Vec2(x, engine.canvasSize.y - y);
      for (const [id, m] of [...timers]) if (t >= m.at) { if (m.every) m.at = t + m.every; else timers.delete(id); try { m.f(); } catch {} }
      for (const a of anims) animate(a);
    },
    // Each script is called on its own, so one that never ends can be stopped without losing the others.
    tick(n) {
      const e = entries[n]; if (e.off) return;
      const here = over.has(e.at[0]), tell = f => { if (e[f]) run(e, e[f], { worldPosition: input.cursorWorldPosition.copy(), screenPosition: input.cursorScreenPosition, button: 0 }); };
      if (here !== !!e.over) { e.over = here; tell(here ? 'cursorEnter' : 'cursorLeave'); }
      if (here && moved) tell('cursorMove');
      for (const down of presses) { if (down && here) { e.held = true; tell('cursorDown'); } else if (!down) { if (here || e.held) tell('cursorUp'); if (here && e.held) tell('cursorClick'); e.held = false; } }
      for (const [f, make] of fresh) if (e[f]) run(e, e[f], make());
      if (e.update) { const o = target(e), r = run(e, e.update, o[e.key]); if (r !== undefined) o[e.key] = r; } },
    stop(n) { entries[n].off = true; out.push(['x', `${entries[n].key} script took too long and was stopped`]); },
    collect() { const r = JSON.stringify(out); out = []; return r; },
  };
})();
