const { invoke, convertFileSrc } = window.__TAURI__.core, { listen } = window.__TAURI__.event;
// The labels creators choose from on the Workshop. 
const only = (...names) => names.map(n => [n, [n]]), sizes = (kind, ...list) => [kind, list.map(x => `${kind} ${x}`)];
const FILTERS = {
  Type: only('Scene', 'Video', 'Web'), 'Age rating': only('Everyone', 'Questionable', 'Mature'),
  Genre: only('Abstract', 'Animal', 'Anime', 'Cartoon', 'CGI', 'Cyberpunk', 'Fantasy', 'Game', 'Girls', 'Guys', 'Landscape', 'Medieval', 'Memes', 'MMD', 'Music', 'Nature', 'Pixel art', 'Relaxing', 'Retro', 'Sci-Fi', 'Sports', 'Technology', 'Television', 'Vehicle', 'Unspecified'),
  Resolution: [['4K (3840 × 2160)', ['3840 x 2160']], ['2560 × 1440', ['2560 x 1440']], ['1920 × 1080', ['1920 x 1080']], ['Smaller', ['1280 x 720', '1366 x 768', 'Standard Definition']], ['Fits any screen', ['Dynamic resolution']],
    sizes('Ultrawide', 'Standard Definition', '2560 x 1080', '3440 x 1440'), sizes('Portrait', 'Standard Definition', '720 x 1280', '1080 x 1920', '1440 x 2560', '2160 x 3840'),
    ['Two or three screens', [...sizes('Dual', 'Standard Definition', '3840 x 1080', '5120 x 1440', '7680 x 2160')[1], ...sizes('Triple', 'Standard Definition', '4096 x 768', '5760 x 1080', '7680 x 1440', '11520 x 2160')[1]]], ['Other', ['Other resolution']]],
  // These must all be present, rather than any of them.
  Features: only('Audio responsive', 'Customizable', 'Puppet Warp', 'Media Integration', '3D', 'HDR', 'Approved'),
};
// What is unticked in each group, and which features everything shown must have.
const GROUPS = ['Type', 'Age rating', 'Resolution', 'Genre'], off = Object.fromEntries(GROUPS.map(g => [g, new Set()])), must = new Set();
// Only wallpapers for everyone are shown until someone asks for more.
const ADULT = ['Questionable', 'Mature']; ADULT.forEach(n => off['Age rating'].add(n));
const usual = () => !off['Age rating'].has('Everyone') && ADULT.every(n => off['Age rating'].has(n));
const filtering = () => must.size > 0 || !usual() || GROUPS.some(g => g !== 'Age rating' && off[g].size);
const clearFilters = keepAge => { must.clear(); GROUPS.forEach(g => { if (g !== 'Age rating' || !keepAge) off[g].clear(); }); if (!keepAge) ADULT.forEach(n => off['Age rating'].add(n)); S.rows = {}; };
const filterTags = (groups = GROUPS) => ({ tags: [...must], excluded: groups.flatMap(g => FILTERS[g].filter(([n]) => off[g].has(n)).flatMap(([, t]) => t)) });
const passes = w => { const tags = [...(w.tags || []), ...(S.subs.find(s => s.id === w.id)?.tags || []), kindOf(w).replace(/^./, c => c.toUpperCase())], { tags: need, excluded } = filterTags(GROUPS.filter(g => g !== 'Age rating')); return need.every(t => tags.includes(t)) && !excluded.some(t => tags.includes(t)); };
let filterTimer;
function filters() {
  const box = $('#filters'), label = () => { const b = $('#filter'); b.replaceChildren(...with_('list', filtering() ? 'Filter results (filtered)' : 'Filter results')); b.classList.toggle('on', filtering()); reset.disabled = !filtering(); };
  const changed = () => { S.rows = {}; label(); clearTimeout(filterTimer); if (S.view === 'library') library(); else if (S.view === 'workshop') filterTimer = setTimeout(() => search(1), 300); };
  const open = box.children.length ? new Set([...box.querySelectorAll('details[open]')].map(d => d.dataset.group)) : new Set(['Type', 'Genre']);
  const reset = el('button', { className: 'primary', onclick: () => { clearFilters(); filters(); changed(); } }, 'Reset filters');
  const tick = (n, on, set) => el('label', {}, el('input', { type: 'checkbox', checked: on, onchange: e => { set(e.target.checked); changed(); } }), n);
  box.replaceChildren(reset, el('fieldset', {}, el('legend', {}, 'Show only'), ...FILTERS.Features.map(([n]) => tick(n, must.has(n), on => on ? must.add(n) : must.delete(n)))),
    ...GROUPS.map(g => { const all = on => { off[g].clear(); if (!on) FILTERS[g].forEach(([n]) => off[g].add(n)); filters(); changed(); };
      const d = el('details', { open: open.has(g) }, el('summary', {}, g === 'Age rating' ? 'Age rating (Workshop)' : g), el('div', { className: 'both' }, el('button', { onclick: () => all(true) }, 'All'), el('button', { onclick: () => all(false) }, 'None')), ...FILTERS[g].map(([n]) => tick(n, !off[g].has(n), on => on ? off[g].delete(n) : off[g].add(n)))); d.dataset.group = g; return d; }));
  label();
}
const $ = s => document.querySelector(s);
const S = { view: 'library', lib: [], subs: [], config: null, displays: [], linked: undefined, /* undefined until macOS answers */ owns: false, sel: null, items: [], page: 1, end: false, target: '', busy: {}, error: '' };
let showFilters = localStorage.filters === 'on';
// The rows on the Discover page. The last few follow the genres you have most of.
const rows = () => {
  const count = {}; for (const w of S.subs) for (const t of w.tags || []) if (FILTERS.Genre.some(([n]) => n === t) && t !== 'Unspecified') count[t] = (count[t] || 0) + 1;
  const mine = Object.keys(count).sort((a, b) => count[b] - count[a]);
  return [['Recently approved', 'recent', 'Approved'], ['Popular right now', 'trend'], ['Top rated', 'top'], ['Newest', 'recent'], ...[...new Set([...mine, 'Landscape', 'Sci-Fi', 'Relaxing', 'Pixel art'])].slice(0, 4).map(g => [`Popular in ${g}`, 'trend', g])];
};
const SORTS = { library: [['name', 'Name'], ['type', 'Type'], ['favorite', 'Favorites first']], workshop: [['trend', 'Popular this week'], ['top', 'Top rated'], ['recent', 'Newest'], ['subscribed', 'Most subscribed']] };

// Titles and descriptions come from strangers, so everything is set as text, never as HTML.
function el(tag, props = {}, ...kids) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) k in e ? e[k] = v : e.setAttribute(k, v);
  // The part of a slider that is filled in.
  if (props.type === 'range') { const fill = () => e.style.setProperty('--f', `${(e.value - e.min) / (e.max - e.min || 1) * 100}%`); fill(); e.addEventListener('input', fill); }
  e.append(...kids.filter(k => k != null)); return e;
}
// Symbols drawn for Driftpane, on a 24 by 24 grid.
const ICONS = { image: 'M3 5h18v14H3zM6 16l4-5 3 3 2-2 3 4', compass: 'M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18M15.5 8.5l-2 5-5 2 2-5z', bag: 'M5 8h14l-1 12H6zM9 8a3 3 0 0 1 6 0', screen: 'M3 4h18v12H3zM8 20h8M12 16v4', gear: 'M12 8.5a3.5 3.5 0 1 0 0 7 3.5 3.5 0 0 0 0-7M12 3v3M12 18v3M3 12h3M18 12h3M5.6 5.6l2.2 2.2M16.2 16.2l2.2 2.2M18.4 5.6l-2.2 2.2M7.8 16.2l-2.2 2.2',
  list: 'M9 6h12M9 12h12M9 18h12M3 6l1 1 2-2M3 12l1 1 2-2M3 18l1 1 2-2', up: 'M6 15l6-6 6 6', folder: 'M3 6h6l2 2h10v11H3z', save: 'M4 4h13l3 3v13H4zM8 4v5h7V4M8 20v-6h8v6', plus: 'M12 5v14M5 12h14', pencil: 'M4 20l1-4L16 5l3 3L8 19zM14 7l3 3', open: 'M12 15V4M8 8l4-4 4 4M4 14v6h16v-6', next: 'M6 5l9 7-9 7zM18 5v14',
  palette: 'M12 3a9 9 0 1 0 0 18c2 0 2-2 1-3s0-3 2-3h3c2 0 3-1 3-3 0-5-4-9-9-9M8 10h.01M12 7.5h.01M16 10h.01', play: 'M7 5l11 7-11 7z', flip: 'M4 8h15M15 4l4 4-4 4M20 16H5M9 12l-4 4 4 4', circles: 'M12 4a4.5 4.5 0 1 0 0 9 4.5 4.5 0 0 0 0-9M8 11a4.5 4.5 0 1 0 0 9 4.5 4.5 0 0 0 0-9M16 11a4.5 4.5 0 1 0 0 9 4.5 4.5 0 0 0 0-9', reset: 'M20 12a8 8 0 1 1-2.5-5.8M20 3v5h-5', cup: 'M7 4h10v5a5 5 0 0 1-10 0zM7 6H4c0 3 1 5 3.5 5M17 6h3c0 3-1 5-3.5 5M12 14v4M8 20h8', medal: 'M12 3a6 6 0 1 0 0 12 6 6 0 0 0 0-12M8.5 14L7 21l5-2.5L17 21l-1.5-7', note: 'M9 18V5l11-2v13M9 18a3 3 0 1 1-6 0 3 3 0 0 1 6 0M20 16a3 3 0 1 1-6 0 3 3 0 0 1 6 0' };
function ico(name) { const s = document.createElementNS('http://www.w3.org/2000/svg', 'svg'), p = document.createElementNS(s.namespaceURI, 'path'); s.setAttribute('viewBox', '0 0 24 24'); s.setAttribute('class', 'ico'); s.setAttribute('aria-hidden', 'true'); p.setAttribute('d', ICONS[name]); s.append(p); return s; }
const with_ = (name, text) => [ico(name), el('span', {}, text)];
const WAITING = 'Checking your Steam sign-in. If macOS asks for Keychain access, answer that prompt.';
let toastTimer;
function toast(t) { const e = $('#toast'); e.textContent = t; e.classList.add('on'); clearTimeout(toastTimer); toastTimer = setTimeout(() => e.classList.remove('on'), 5000); }
const call = async (name, args) => { try { return await invoke(name, args); } catch (e) { toast(String(e)); throw e; } };
const clean = t => (t || '').replace(/\[\/?[a-z0-9*]+(=[^\]]*)?\]/gi, '').trim();
const mb = n => n ? (n / 1048576).toFixed(n < 1e7 ? 1 : 0) + ' MB' : '';
const local = id => S.lib.find(w => w.id === id);
const kindOf = w => w.kind || (w.tags || []).find(t => ['Scene', 'Video', 'Web', 'Application'].includes(t)) || '';
const image = w => w.dir ? (w.preview && convertFileSrc(w.preview)) : w.preview;

async function refresh() {
  const s = await call('snapshot'); S.lib = s.library; S.config = s.config; S.displays = s.displays; S.engine = s.engine; S.held = s.held;
  if (!S.displays.some(d => d.id === S.target)) S.target = '';
  render();
  if (S.held && !S.asked) { S.asked = true; ask('Start your wallpaper?', el('p', {}, 'Driftpane stopped while opening it last time, so it is off for now.'), 'Start wallpaper', () => call('resume'), refresh); }
}
async function loadAccount() {
  S.linked = await call('linked'); render();
  if (!S.linked) return;
  try { const a = await invoke('account'); S.owns = a.owns; S.subs = a.subscriptions; S.error = ''; } catch (e) { S.error = String(e); }
  render();
}

function card(w) {
  const src = image(w), kind = kindOf(w), playing = !S.held && Object.values(S.config.assigned).includes(w.id), p = S.busy[w.id];
  const b = el('button', { className: 'card' + (S.sel?.id === w.id ? ' on' : ''), title: w.title, onclick: () => { S.sel = w; document.querySelectorAll('.card.on').forEach(c => c.classList.remove('on')); b.classList.add('on'); details(); playlist(); }, ondblclick: () => local(w.id) ? apply(w) : download(w) },
    src ? el('img', { src, alt: '', loading: 'lazy' }) : el('div', { className: 'blank' }), el('b', {}, el('span', {}, w.title)),
    el('small', {}, playing ? el('i', {}, 'Playing') : S.view !== 'library' && local(w.id) ? el('i', {}, 'Installed') : null, (w.tags || S.subs.find(s => s.id === w.id)?.tags || []).includes('Approved') ? el('i', { className: 'won', title: 'Approved', 'aria-label': 'Approved' }, ico('cup')) : null, S.config.favorites.includes(w.id) ? el('i', { 'aria-label': 'Favorite' }, '♥') : null),
    el('em', { hidden: !p && !(S.view === 'library' && !local(w.id)), className: p ? '' : 'todo' }, p ? percent(p) : `Not downloaded\n${mb(w.size)}`));
  b.dataset.id = w.id; if (kind) b.title += ` (${kind[0].toUpperCase() + kind.slice(1)})`;
  return b;
}
const percent = p => p.total ? Math.floor(p.done / p.total * 100) + '%' : '…';
const empty = (h, t, ...a) => el('div', { className: 'empty' }, el('h2', {}, h), el('p', {}, t), ...a);

function render() {
  document.querySelectorAll('nav>button').forEach(b => b.classList.toggle('on', b.dataset.view === S.view));
  const grid = S.view in SORTS; $('header').hidden = !grid; $('#order').hidden = S.view !== 'library'; $('#filters').hidden = !grid || !showFilters; $('#filter').setAttribute('aria-expanded', showFilters); $('aside').hidden = ['displays', 'settings', 'editor'].includes(S.view); $('#open-editor').hidden = !S.edit; document.body.classList.toggle('wide', $('aside').hidden);
  const acc = $('#account'); acc.replaceChildren();
  if (S.linked) acc.append(el('span', {}, `Steam: ${S.linked}`), S.error ? el('span', {}, S.error) : null || '', el('button', { onclick: async () => { await call('unlink'); S.linked = null; S.subs = []; S.owns = false; render(); } }, 'Unlink'));
  else if (S.linked === undefined) acc.append(el('span', {}, WAITING));
  else acc.append(el('button', { className: 'primary', onclick: link }, 'Link Steam'));
  const aim = S.displays.find(d => d.id === S.target);
  $('#where').replaceChildren(el('b', {}, aim?.name || (S.displays.length > 1 ? 'All displays' : S.displays[0]?.name || '')), el('button', { onclick: () => setView('displays') }, 'Choose display'));
  pages(); ({ library, discover, workshop, displays, settings, editor })[S.view](); details(); playlist();
}
// Asks for one thing in a dialog; an error from `act` keeps it open.
function ask(title, box, word, act, after = details, no = 'Cancel') {
  const d = $('#link'), go = async () => { try { await act(); d.close(); after(); } catch (e) { toast(e instanceof Error ? e.message : String(e)); } };
  d.replaceChildren(el('h2', {}, title), box, el('div', { className: 'row' }, el('button', { onclick: () => d.close() }, no), el('button', { className: 'primary', onclick: go }, word)));
  if (box.tagName === 'INPUT') box.onkeydown = e => { if (e.key === 'Enter') { e.preventDefault(); go(); } };
  d.onclose = null; d.showModal();
}
// --- Updates: U.found is a newer version on GitHub, U.share how much of it has arrived, U.ready whether it can be installed, U.step what is going on after that.
const U = { found: null, share: null, ready: false, run: 0, at: 0 };
function updateButton() {
  const b = $('#update'); b.classList.toggle('new', !!U.found); b.disabled = U.share != null || U.step;
  b.textContent = U.step ? 'Installing…' : U.share != null ? `Downloading ${U.share}%` : U.ready ? 'Restart to update' : U.found ? `Update to ${U.found.version}` : 'Update';
  b.title = U.found ? '' : 'Look for a new version';
}
// Waits for its turn when another dialog is open.
const whenFree = act => { const d = $('#link'); if (d.open) d.addEventListener('close', () => setTimeout(() => whenFree(act)), { once: true }); else act(); };
async function lookForUpdate(asked) {
  U.at = Date.now();
  let found; try { found = await invoke('update_check'); } catch (e) { if (asked) toast(`Could not look for updates: ${e}`); return; }
  if (U.share != null || U.step) return;
  if (found?.version !== U.found?.version) U.ready = false;
  U.found = found; updateButton();
  if (!found) { if (asked) toast('Driftpane is up to date'); return; }
  // Once for every version each time Driftpane runs, even if the window is made anew; the button stays.
  const told = `${U.run} ${found.version}`;
  if (asked || localStorage.told !== told) { localStorage.told = told; whenFree(offerUpdate); }
}
function offerUpdate() { ask('Update available', el('p', {}, `Driftpane ${U.found.version} is out. You have ${U.now}. The download is ${mb(U.found.size)}. Driftpane installs it and opens again by itself.`), 'Update', async () => { getUpdate(); }, () => {}, 'Later'); }
async function getUpdate() {
  if (U.share != null) return; U.share = 0; updateButton();
  try { await invoke('update_get'); U.ready = true; } catch (e) { toast(`The update could not be downloaded: ${e}`); }
  U.share = null; updateButton(); if (!U.ready) return;
  // Restarting would stop these, so it waits for an answer.
  if (S.edit || unsaved() || Object.keys(S.busy).length) whenFree(offerRestart); else installUpdate();
}
function offerRestart() { ask('Ready to update', el('p', {}, 'Driftpane closes for a moment and opens again. Changes you haven’t saved are lost, and wallpaper downloads stop.'), 'Restart now', async () => { installUpdate(); }, () => {}, 'Later'); }
async function installUpdate() {
  if (U.step) return; U.step = true; updateButton();
  // On success Driftpane quits before this returns.
  try { await invoke('update_install'); } catch (e) { U.step = false; updateButton(); whenFree(() => byHand(e)); }
}
// When Driftpane can't replace itself, for instance because it runs from the disk image.
function byHand(e) { ask('Install the update yourself', el('p', {}, `Driftpane couldn’t replace itself: ${e}. It can open the update instead: drag Driftpane onto Applications, choose Replace, then open it again.`), 'Quit and open it', () => call('update_open'), () => {}, 'Later'); }
// --- Editor: changes a scene's own layers. S.edit is the scene that is open, saved or not.
const val = v => v && typeof v === 'object' && 'value' in v ? v.value : v;
const put = (o, k, v) => { if (o[k] && typeof o[k] === 'object' && 'value' in o[k]) o[k].value = v; else o[k] = v; };
const nums = (v, d) => { const n = String(val(v) ?? '').split(/\s+/).filter(Boolean).map(Number); return d.map((x, i) => Number.isFinite(n[i]) ? n[i] : x); };
const short = n => String(+(+n).toFixed(4));
const toHex = v => '#' + nums(v, [1, 1, 1]).map(x => Math.round(Math.min(1, Math.max(0, x)) * 255).toString(16).padStart(2, '0')).join('');
const fromHex = h => [1, 3, 5].map(i => (parseInt(h.slice(i, i + 2), 16) / 255).toFixed(4)).join(' ');
const layerKind = o => o.image ? 'Picture' : o.text != null ? 'Text' : o.particle ? 'Particles' : o.sound ? 'Sound' : o.light ? 'Light' : o.model ? 'Model' : 'Group';
const PICTURES = { filters: [{ name: 'Pictures', extensions: ['png', 'jpg', 'jpeg', 'webp', 'bmp', 'tga'] }] };
const area = s => { const p = s.general.orthogonalprojection; return [+p?.width || 1920, +p?.height || 1080]; };
async function openEditor(args) {
  if (S.edit && S.edit.id !== args.id && S.edit.changed) { toast('Save or close the wallpaper that is open in the editor first'); setView('editor'); return; }
  if (S.edit && S.edit.id === args.id) return setView('editor');
  toast('Opening the editor…');
  const d = await call('edit_open', args); S.edit = { ...d, pick: d.scene.objects.length - 1, back: [], forward: [], changed: false, image: '', skipped: [] };
  // A new scene or copy gets its picture for the library straight away.
  if (d.id !== args.id) await call('edit_save', { id: d.id, title: d.title, scene: d.scene });
  setView('editor'); redraw(); refresh();
}
let stillTimer, stillNow = 0;
function redraw() {
  clearTimeout(stillTimer);
  stillTimer = setTimeout(async () => { const e = S.edit, mine = ++stillNow; if (!e) return;
    try { const r = await invoke('edit_still', { id: e.id, scene: e.scene }); if (mine !== stillNow || S.edit !== e) return; e.image = r.image; e.skipped = r.skipped; e.error = ''; } catch (x) { if (mine !== stillNow || S.edit !== e) return; e.error = String(x); }
    if (S.view === 'editor') stage(); }, 200);
}
// Makes one change that can be undone. `calm` keeps the page as it is, for sliders and typing.
function change(act, calm) { const e = S.edit; e.back.push(JSON.stringify([e.title, e.scene, e.pick])); if (e.back.length > 100) e.back.shift(); e.forward = []; act(e); e.changed = true; redraw(); if (calm) editorBar(); else editor(); }
function step(from, to) { const e = S.edit; if (!e[from].length) return; e[to].push(JSON.stringify([e.title, e.scene, e.pick])); [e.title, e.scene, e.pick] = JSON.parse(e[from].pop()); e.changed = true; redraw(); editor(); }
function editorBar() {
  const e = S.edit, bar = $('#editor-bar'); if (!bar) return;
  const save = async show => { await call('edit_save', { id: e.id, title: e.title, scene: e.scene }); e.changed = false; await refresh(); if (show) await apply({ id: e.id }); toast(show ? 'Saved and showing on your desktop' : 'Saved'); };
  const shut = () => { S.edit = null; S.sel = local(e.id) || S.sel; setView('library'); };
  const close = () => { if (!e.changed) return shut(); const d = $('#link');
    d.replaceChildren(el('h2', {}, 'Close without saving?'), el('p', {}, 'Your changes since the last save will be lost.'), el('div', { className: 'row' }, el('button', { onclick: () => d.close() }, 'Keep editing'), el('button', { className: 'primary', onclick: () => { d.close(); shut(); } }, 'Discard changes'))); d.onclose = null; d.showModal(); };
  bar.replaceChildren(el('input', { type: 'text', value: e.title, maxLength: 120, 'aria-label': 'Title', onchange: x => change(() => { e.title = x.target.value; }, true) }),
    el('button', { disabled: !e.back.length, onclick: () => step('back', 'forward') }, 'Undo'), el('button', { disabled: !e.forward.length, onclick: () => step('forward', 'back') }, 'Redo'), el('span', { className: 'grow' }, e.changed ? 'Not saved' : ''),
    el('button', { onclick: close }, 'Close'), el('button', { onclick: () => save(false) }, 'Save'), el('button', { className: 'primary', onclick: () => save(true) }, 'Save and show'));
}
function stage() {
  const e = S.edit, box = $('#stage'); if (!box || !e) return;
  const o = e.scene.objects[e.pick], [w, h] = area(e.scene), pic = el('img', { src: e.image || 'data:,', alt: 'Preview', draggable: false, hidden: !e.image });
  // Dragging the preview moves the chosen layer.
  pic.onpointerdown = d => { if (!o) return; d.preventDefault(); pic.setPointerCapture(d.pointerId); const from = nums(o.origin, [0, 0, 0]), r = pic.getBoundingClientRect();
    pic.onpointerup = u => { pic.onpointerup = null; const dx = (u.clientX - d.clientX) * w / r.width, dy = (d.clientY - u.clientY) * h / r.height; if (Math.hypot(dx, dy) > w / 400) change(() => put(o, 'origin', [from[0] + dx, from[1] + dy, from[2]].map(short).join(' '))); }; };
  box.replaceChildren(pic, e.image ? '' : el('p', {}, 'Drawing…'), e.error ? el('p', { role: 'alert' }, e.error) : '', e.skipped.length ? el('details', {}, el('summary', {}, `${e.skipped.length} thing${e.skipped.length > 1 ? 's' : ''} can't be drawn`), ...e.skipped.map(x => el('p', {}, x))) : '');
}
function editor() {
  const e = S.edit; if (!e) return setView('library');
  const s = e.scene, list = s.objects, o = list[e.pick], [w, h] = area(s);
  const add = x => change(() => { x.id = Math.max(0, ...list.map(l => +l.id || 0)) + 1; list.push(x); e.pick = list.length - 1; });
  const slider = (label, now, min, max, set) => { const out = el('output', {}, short(now)); return field(label, el('span', { className: 'slide' }, el('input', { type: 'range', min: Math.min(min, now), max: Math.max(max, now), step: 'any', value: now, 'aria-label': label, oninput: x => { out.textContent = String(+(+x.target.value).toFixed(2)); }, onchange: x => change(() => set(+x.target.value), true) }), out)); };
  const number = (label, now, set) => field(label, el('input', { type: 'number', step: 'any', value: short(now), onchange: x => { if (x.target.value !== '' && Number.isFinite(+x.target.value)) change(() => set(+x.target.value), true); } }));
  const tick = (label, now, set) => field(label, el('input', { type: 'checkbox', checked: now, onchange: x => change(() => set(x.target.checked), true) }));
  const color = (label, now, set) => field(label, el('input', { type: 'color', value: toHex(now), onchange: x => change(() => set(fromHex(x.target.value)), true) }));
  const swap = d => change(() => { const j = e.pick + d; [list[e.pick], list[j]] = [list[j], list[e.pick]]; e.pick = j; });
  // The front layer is listed first.
  const layers = el('div', { className: 'layers' }, el('button', { className: e.pick < 0 ? 'on' : '', onclick: () => { e.pick = -1; editor(); } }, 'Scene settings'),
    ...list.map((l, i) => el('button', { className: i === e.pick ? 'on' : '', onclick: () => { e.pick = i; editor(); } }, el('span', {}, l.name || layerKind(l)), el('small', {}, layerKind(l) + (val(l.visible) === false ? ' · hidden' : '')))).reverse());
  const left = el('div', { className: 'side' }, el('div', { className: 'pair' },
      el('button', { onclick: async () => { const p = await window.__TAURI__.dialog.open(PICTURES); if (p) add(await call('edit_picture', { id: e.id, picture: p, width: w, height: h })); } }, 'Add picture'),
      el('button', { onclick: () => add({ name: 'Text', text: { value: 'Text' }, font: 'systemfont_arial', pointsize: Math.max(8, Math.round(h / 40)), horizontalalign: 'center', verticalalign: 'center', origin: `${w / 2} ${h / 2} 0`, scale: '1 1 1', angles: '0 0 0', color: '1 1 1', alpha: 1, visible: true, parallaxDepth: '1 1' }) }, 'Add text')), layers,
    o ? el('div', { className: 'pair' }, el('button', { disabled: e.pick >= list.length - 1, onclick: () => swap(1) }, 'Forward'), el('button', { disabled: e.pick < 1, onclick: () => swap(-1) }, 'Back'),
      el('button', { onclick: () => add(JSON.parse(JSON.stringify(o))) }, 'Duplicate'), el('button', { className: 'danger', onclick: () => change(() => { list.splice(e.pick, 1); e.pick = Math.min(e.pick, list.length - 1); }) }, 'Delete')) : '');
  const right = el('div', { className: 'side' });
  if (o) {
    const at = nums(o.origin, [0, 0, 0]), size = nums(o.scale, [1, 1, 1]), turn = nums(o.angles, [0, 0, 0]);
    right.append(el('h3', {}, layerKind(o)), field('Name', el('input', { type: 'text', maxLength: 80, value: o.name || '', onchange: x => change(() => { o.name = x.target.value; }) })), field('Visible', el('input', { type: 'checkbox', checked: val(o.visible) !== false, onchange: x => change(() => put(o, 'visible', x.target.checked)) })));
    if (o.text != null) right.append(field('Text', el('textarea', { rows: 2, value: val(o.text) ?? '', onchange: x => change(() => put(o, 'text', x.target.value), true) })), number('Text size', +val(o.pointsize) || 32, v => put(o, 'pointsize', Math.min(500, Math.max(1, v)))));
    if (!o.sound) right.append(number('Across', at[0], v => { at[0] = v; put(o, 'origin', at.map(short).join(' ')); }), number('Up', at[1], v => { at[1] = v; put(o, 'origin', at.map(short).join(' ')); }),
      // Sizes are changed together, so that pictures keep their shape.
      number('Size (%)', size[0] * 100, v => { const k = size[0] ? v / 100 / size[0] : 0; size[1] = k ? size[1] * k : v / 100; size[0] = v / 100; put(o, 'scale', size.map(short).join(' ')); }),
      slider('Rotation', Math.round(turn[2] * 180 / Math.PI), -180, 180, v => { turn[2] = v * Math.PI / 180; put(o, 'angles', turn.map(short).join(' ')); }));
    if (o.image || o.text != null) right.append(slider('Opacity', +(val(o.alpha) ?? 1), 0, 1, v => put(o, 'alpha', v)), color('Color', o.color ?? '1 1 1', v => put(o, 'color', v)), slider('Pointer depth', nums(o.parallaxDepth, [1, 1])[0], 0, 4, v => put(o, 'parallaxDepth', `${v} ${v}`)));
    if (o.sound) right.append(slider('Volume', +(val(o.volume) ?? 1), 0, 1, v => put(o, 'volume', v)));
    if (o.image) {
      o.effects ||= [];
      right.append(el('h3', {}, 'Effects'), el('select', { 'aria-label': 'Add an effect', onchange: x => { const file = x.target.value; if (file) change(() => o.effects.push({ file, visible: true, passes: [] })); } }, el('option', { value: '' }, e.effects.length ? 'Add an effect…' : 'Download the scene effects in Settings first'), ...e.effects.map(f => el('option', { value: f.file }, f.name))));
      o.effects.forEach((f, i) => { const info = e.effects.find(x => x.file === f.file), d = el('details', { open: e.open === f, ontoggle: x => { if (x.target.open) e.open = f; } }, el('summary', {}, info?.name || f.name || f.file.split('/').at(-2) || 'Effect'), tick('Visible', val(f.visible) !== false, v => put(f, 'visible', v)));
        for (const c of info?.settings || []) {
          const have = f.passes?.[c.pass]?.constantshadervalues || {}, key = Object.keys(have).find(k => k.toLowerCase() === c.key) || c.key, now = val(have[key]) ?? c.value;
          const set = v => { f.passes ||= []; while (f.passes.length <= c.pass) f.passes.push({}); put(f.passes[c.pass].constantshadervalues ||= {}, key, v); };
          d.append(c.kind === 'color' ? color(c.label, now, set) : c.kind === 'pair' ? slider(c.label, nums(now, [1, 1])[0], c.min, c.max, v => set(`${short(v)} ${short(v)}`)) : slider(c.label, +now || 0, c.min, c.max, set));
        }
        d.append(el('button', { onclick: () => change(() => o.effects.splice(i, 1)) }, 'Remove effect')); right.append(d); });
    }
  } else {
    const g = s.general, n = (k, d) => +(val(g[k]) ?? d);
    right.append(el('h3', {}, 'Scene settings'), color('Background', g.clearcolor ?? '0 0 0', v => put(g, 'clearcolor', v)),
      tick('Glow', val(g.bloom) === true, v => put(g, 'bloom', v)), slider('Glow strength', n('bloomstrength', 2), 0, 5, v => put(g, 'bloomstrength', v)), slider('Glow threshold', n('bloomthreshold', .65), 0, 1, v => put(g, 'bloomthreshold', v)),
      tick('Follow the pointer', val(g.cameraparallax) === true, v => put(g, 'cameraparallax', v)), slider('Follow amount', n('cameraparallaxamount', .5), 0, 2, v => put(g, 'cameraparallaxamount', v)),
      tick('Camera shake', val(g.camerashake) === true, v => put(g, 'camerashake', v)), slider('Shake strength', n('camerashakeamplitude', .5), 0, 3, v => put(g, 'camerashakeamplitude', v)), slider('Shake speed', n('camerashakespeed', 3), 0, 10, v => put(g, 'camerashakespeed', v)));
  }
  $('#content').replaceChildren(el('div', { id: 'editor-bar' }), el('div', { className: 'editor' }, left, el('div', { id: 'stage' }), right)); editorBar(); stage();
}
function savePlaylist(p) {
  const box = el('input', { type: 'text', maxLength: 60, 'aria-label': 'Playlist name', placeholder: 'Name' }); let sure = '';
  ask('Save playlist', box, 'Save', async () => { const name = box.value.trim();
    if (Object.hasOwn(S.config.playlists || {}, name) && sure !== name) { sure = name; throw new Error(`"${name}" already exists. Save again to replace it.`); }
    S.config = await call('save_playlist', { name, playlist: p }); }, render);
}
function loadPlaylist(p) {
  const all = S.config.playlists || {}, d = $('#link');
  d.replaceChildren(el('h2', {}, 'Load playlist'), ...Object.entries(all).map(([n, l]) => el('div', { className: 'row' },
    el('button', { className: 'grow', onclick: async () => { S.config = await call('set_playlist', { playlist: { ...l, on: p.on && l.items.length > 1 } }); d.close(); render(); } }, `${n} (${l.items.length})`),
    el('button', { 'aria-label': `Delete ${n}`, onclick: async () => { S.config = await call('save_playlist', { name: n, playlist: null }); if (Object.keys(S.config.playlists).length) loadPlaylist(p); else { d.close(); render(); } } }, 'Delete'))),
    el('div', { className: 'row' }, el('button', { onclick: () => d.close() }, 'Close')));
  d.onclose = null; if (!d.open) d.showModal();
}
function playlist() {
  const f = $('#playlist'); f.hidden = S.view !== 'library'; if (f.hidden) return;
  const p = S.config.playlist, save = async c => { S.config = await call('set_playlist', { playlist: { ...p, minutes: p.minutes || 30, ...c } }); render(); };
  const chosen = S.sel && local(S.sel.id), can = chosen?.supported && !p.items.includes(chosen.id);
  f.replaceChildren(el('b', {}, 'Playlist'), el('button', { className: 'primary', disabled: !can, title: chosen ? '' : 'Select a wallpaper first', onclick: () => save({ items: [...p.items, chosen.id] }) }, ...with_('plus', 'Add wallpaper')), el('div', { className: 'strip' }, ...(p.items.length ? p.items.map(id => { const w = local(id), src = w && image(w), t = w?.title || 'Missing wallpaper';
    return el('button', { title: `Remove ${t}`, 'aria-label': `Remove ${t} from playlist`, onclick: () => save({ items: p.items.filter(i => i !== id) }) }, src ? el('img', { src, alt: '' }) : t); }) : [el('span', {}, 'Select a wallpaper, then add it here to rotate through several.')])),
    el('label', {}, 'Every ', el('input', { type: 'number', min: 1, max: 1440, value: p.minutes || 30, onchange: e => save({ minutes: Math.min(1440, Math.max(1, Math.round(+e.target.value) || 30)) }) }), ' min'),
    el('label', {}, el('input', { type: 'checkbox', checked: p.shuffle, onchange: e => save({ shuffle: e.target.checked }) }), ' Shuffle'),
    el('button', { disabled: !Object.keys(S.config.playlists || {}).length, onclick: () => loadPlaylist(p) }, ...with_('folder', 'Load')), el('button', { disabled: !p.items.length, onclick: () => savePlaylist(p) }, ...with_('save', 'Save')),
    el('button', { disabled: !p.items.length, onclick: () => call('next') }, ...with_('next', 'Next')), el('button', { className: p.on ? '' : 'primary', disabled: !p.on && p.items.length < 2, onclick: () => save({ on: !p.on }) }, p.on ? 'Stop' : 'Start'));
}
function library() {
  const q = $('#search').value.toLowerCase(), sort = $('#sort').value, fav = w => S.config.favorites.includes(w.id);
  const match = w => w.title.toLowerCase().includes(q) && passes(w);
  const mine = S.lib.filter(match), rest = S.subs.filter(w => !local(w.id) && match(w));
  mine.sort((a, b) => a.title.localeCompare(b.title, undefined, { numeric: true }));
  if (sort === 'type') mine.sort((a, b) => a.kind.localeCompare(b.kind)); if (sort === 'favorite') mine.sort((a, b) => fav(b) - fav(a));
  if (S.down) { mine.reverse(); rest.reverse(); }
  const out = [];
  if (mine.length) out.push(el('h2', { className: 'group' }, `Installed (${mine.length})`), el('div', { className: 'grid' }, ...mine.map(card)));
  if (rest.length) out.push(el('h2', { className: 'group' }, `Subscribed on Steam (${rest.length})`), el('div', { className: 'grid' }, ...rest.map(card)));
  if (!out.length) out.push(q || filtering() ? empty('No matches', 'Try another search or clear the filters.') : empty('Your library is empty', 'Link Steam to see your saved wallpapers, or import a video, HTML page or wallpaper folder.', S.linked ? null : el('button', { className: 'primary', onclick: link }, 'Link Steam')));
  $('#content').replaceChildren(...out);
}
let request = 0;
async function search(page) {
  // Steam puts the best matches first when searching, whatever the order chosen here.
  const sort = $('#sort'); sort.disabled = !!$('#search').value.trim(); sort.title = sort.disabled ? 'Searches show the best matches first' : '';
  const mine = ++request; S.items = []; S.page = page; S.end = false; $('#content').replaceChildren(empty('Loading Workshop…', '')); pages();
  try {
    const f = filterTags();
    const r = await invoke('browse', { query: { text: $('#search').value.trim(), sort: $('#sort').value, tags: f.tags, excluded: ['Application', ...f.excluded], page: S.page } });
    if (mine !== request) return;
    S.items = r.items; S.end = !r.items.length; S.last = r.total ? Math.min(1000, Math.ceil(r.total / 30)) : 0;
    if (S.view === 'workshop') workshop();
  } catch (e) { if (mine === request && S.view === 'workshop') $('#content').replaceChildren(empty('Workshop unavailable', String(e), el('button', { onclick: () => search(page) }, 'Try again'))); }
}
function workshop() {
  pages();
  if (!S.items.length) { if (!S.end) search(S.page || 1); else $('#content').replaceChildren(empty('No matches', 'Try another search or change the filters.')); return; }
  $('#content').replaceChildren(el('div', { className: 'grid' }, ...S.items.map(card)));
}
// Steam only says how many pages there are when signed in.
function pages() {
  const box = $('#pages'); box.hidden = S.view !== 'workshop'; if (box.hidden) return;
  const now = S.page || 1, last = S.last || 0, go = (n, t, label) => el('button', { className: n === now ? 'on' : '', disabled: n < 1 || (last ? n > last : S.end && n > now), 'aria-label': label || `Page ${n}`, 'aria-current': n === now ? 'page' : 'false', onclick: () => { if (n !== now) search(n); } }, t || n);
  const list = [...new Set([1, now - 1, now, now + 1, now + 2, ...(last ? [last] : [])])].filter(n => n >= 1 && (last ? n <= last : n <= now)).sort((a, b) => a - b);
  box.replaceChildren(go(now - 1, '‹', 'Previous page'), ...list.flatMap((n, i) => [i && n - list[i - 1] > 1 ? el('span', {}, '…') : null, go(n)]).filter(Boolean), go(now + 1, '›', 'Next page'));
}
// Asks for one row at a time, so that opening the page doesn't flood Steam.
let round = 0;
async function discover() {
  const box = $('#content'), mine = ++round; S.rows ||= {};
  const parts = rows().map(([title, sort, genre]) => {
    const strip = el('div', { className: 'shelf', tabIndex: -1 }, el('p', {}, 'Loading…')), key = title;
    return { key, sort, genre, strip, node: el('section', { className: 'row-of' }, el('h2', {}, title, el('button', { onclick: () => { clearFilters(true); if (genre === 'Approved') must.add(genre); else if (genre) FILTERS.Genre.forEach(([n]) => n !== genre && off.Genre.add(n)); filters(); setView('workshop', sort); } }, 'See more')), strip) };
  });
  const fill = (p, items) => p.strip.replaceChildren(...(items.length ? items.map(card) : [el('p', {}, 'Nothing here right now.')]));
  const at = box.scrollTop; box.replaceChildren(...parts.map(p => p.node)); for (const p of parts) if (S.rows[p.key]) fill(p, S.rows[p.key]); box.scrollTop = at;
  for (const p of parts) {
    if (S.rows[p.key]) continue;
    try { const r = await invoke('browse', { query: { text: '', sort: p.sort, tags: p.genre ? [p.genre] : [], excluded: ['Application', ...off['Age rating']], page: 1 } }); S.rows[p.key] = r.items.slice(0, 18); if (mine !== round || S.view !== 'discover') return; fill(p, S.rows[p.key]); }
    catch (e) { if (mine !== round || S.view !== 'discover') return; p.strip.replaceChildren(el('p', {}, String(e)), el('button', { onclick: discover }, 'Try again')); return; }
  }
}
function displays() {
  const all = S.displays, many = all.length > 1, aim = all.find(d => d.id === S.target) || (many ? null : all[0]);
  // Drawn where they stand, to scale.
  const left = Math.min(...all.map(d => d.x)), top = Math.min(...all.map(d => d.y)), wide = Math.max(...all.map(d => d.x + d.width)) - left, high = Math.max(...all.map(d => d.y + d.height)) - top, k = Math.min(620 / wide, 270 / high);
  const screens = el('div', { className: 'screens', style: `width:${wide * k}px;height:${high * k}px` }, ...all.map((d, i) => { const id = S.config.assigned[d.id], w = id && local(id), src = w && image(w);
    return el('button', { className: !aim || aim === d ? 'on' : '', 'aria-pressed': !aim || aim === d, 'aria-label': `${d.name}: ${id ? w?.title || 'Missing wallpaper' : 'macOS wallpaper'}`, title: id ? w?.title || 'Missing wallpaper' : 'macOS wallpaper', style: `left:${(d.x - left) * k}px;top:${(d.y - top) * k}px;width:${d.width * k - 4}px;height:${d.height * k - 4}px`, onclick: () => { S.target = d.id; render(); } },
      src ? el('img', { src, alt: '' }) : el('i', {}, i + 1), el('span', {}, `${d.width}x${d.height}, ${d.name}`)); }));
  const on = (aim ? [aim] : all).filter(d => S.config.assigned[d.id]);
  $('#content').replaceChildren(el('div', { className: 'choose' }, el('h1', {}, 'Choose Display'),
    many ? choice('How displays are used', [['each', 'Wallpaper per display'], ['all', 'Same wallpaper on all displays']], aim ? 'each' : 'all', v => { S.target = v === 'all' ? '' : (all.find(d => d.main) || all[0]).id; render(); }) : null, screens,
    el('div', { className: 'row' }, el('button', { className: 'primary', onclick: () => setView('library') }, 'Change Wallpaper'),
      el('button', { disabled: !on.length, onclick: async () => { for (const d of on) S.config = await call('clear', { display: d.id }); render(); } }, 'Remove Wallpaper'))));
}
// A small window over the page; `list` makes its contents again after every change.
function sheet(title, list) {
  const d = $('#link'), draw = () => { d.replaceChildren(el('h2', {}, title), ...list(draw), el('button', { className: 'primary', onclick: () => d.close() }, 'Done')); };
  d.className = 'wide'; d.onclose = () => { d.className = ''; if (S.view === 'settings') settings(); }; draw(); d.showModal();
}
const ACTS = { pause: 'Pause or resume', next: 'Next in playlist', mute: 'Mute or unmute', open: 'Open Driftpane' };
const keyName = k => k.split('+').map(x => ({ Ctrl: '⌃', Alt: '⌥', Shift: '⇧', Cmd: '⌘' })[x] || x.replace(/^(Key|Digit|Arrow)/, '')).join('');
// Listens to the whole window, because WebKit doesn't focus a button that is clicked.
let recording = () => {};
function record(b, done) {
  recording();
  const stop = () => { removeEventListener('keydown', hear, true); $('#link').removeEventListener('close', stop); recording = () => {}; done(null); };
  const hear = e => {
    if (!$('#link').open || !b.isConnected) return stop();
    e.preventDefault(); e.stopPropagation(); if (e.key === 'Escape') return stop();
    if (/^(Meta|Control|Alt|Shift|CapsLock|Fn)/.test(e.key)) return;
    // Without one of these the shortcut would swallow ordinary typing.
    if (!e.metaKey && !e.ctrlKey && !e.altKey) { b.textContent = 'Add ⌘, ⌃ or ⌥'; return; }
    const key = [e.ctrlKey && 'Ctrl', e.altKey && 'Alt', e.shiftKey && 'Shift', e.metaKey && 'Cmd', e.code].filter(Boolean).join('+');
    stop(); done(key);
  };
  b.textContent = 'Press keys…'; recording = stop; addEventListener('keydown', hear, true); $('#link').addEventListener('close', stop);
}
function hotkeys(draw) {
  return [el('p', {}, 'These work whichever app is in front.'), ...Object.entries(ACTS).map(([what, name]) => {
    const now = S.config.keys?.[what], label = now ? keyName(now) : 'Not set', set = async key => { recording(); try { S.config = await call('set_key', { what, key }); } catch {} draw(); };
    const b = el('button', { onclick: () => record(b, key => { b.textContent = label; if (key) set(key); }) }, label);
    return el('div', { className: 'rule' }, el('b', {}, name), b, el('button', { disabled: !now, 'aria-label': `Clear the shortcut for ${name}`, onclick: () => set(null) }, 'Clear')); })];
}
const THEMES = [['', 'Night sky'], ['system', 'Follow macOS'], ['light', 'Light'], ['dark', 'Dark'], ['ocean', 'Ocean'], ['violet', 'Violet'], ['forest', 'Forest']];
function theme(t) { if (t) document.documentElement.dataset.theme = t; else delete document.documentElement.dataset.theme; localStorage.theme = t; }
theme(localStorage.theme || '');
const LEVELS = {
  Low: { glow: false, hdr: false, samples: 0, half: true, shadows: 'off', soft: false, around: 0, mirrors: false }, Medium: { glow: true, hdr: false, samples: 2, half: false, shadows: 'medium', soft: false, around: 0, mirrors: true },
  High: { glow: true, hdr: false, samples: 4, half: false, shadows: 'high', soft: false, around: 16, mirrors: true }, Ultra: { glow: true, hdr: true, samples: 8, half: false, shadows: 'ultra', soft: true, around: 32, mirrors: true },
};
function settings() {
  S.was ||= JSON.parse(JSON.stringify(S.config.playback));
  const p = { ...S.config.playback, rules: S.config.playback.rules.map(r => ({ ...r })), blocked: [...S.config.playback.blocked] }, save = async () => { S.config = await call('set_playback', { playback: p }); };
  const tip = text => el('i', { className: 'tip', title: text, 'aria-label': text, role: 'img' }, '?');
  const line = (label, input, help) => el('label', { className: 'field' }, el('span', {}, label, help ? tip(help) : ''), input);
  const pick = (label, key, list, help) => line(label, choice(label, list, String(p[key]), async v => { p[key] = typeof p[key] === 'number' ? +v : v; await save(); }), help);
  const check = (label, key, help) => line(label, el('input', { type: 'checkbox', checked: p[key], onchange: e => { p[key] = e.target.checked; save(); } }), help);
  const slide = (label, key, min, max, step, say = v => v, scale = 1) => { const out = el('output', {}, `${say(Math.round(p[key] * scale))}`);
    return line(label, el('span', { className: 'slide' }, el('input', { type: 'range', min, max, step, value: p[key] * scale, 'aria-label': label, oninput: e => { out.textContent = say(e.target.value); }, onchange: e => { p[key] = +e.target.value / scale; save(); } }), out)); };
  const press = (label, word, act, more = {}, help) => line(label, el('button', { onclick: act, ...more }, word), help);
  const group = (title, ...rows) => el('fieldset', {}, el('legend', {}, ...({ Playback: 'play', Quality: 'medal', Audio: 'note', macOS: 'screen', Appearance: 'palette' }[title] ? with_({ Playback: 'play', Quality: 'medal', Audio: 'note', macOS: 'screen', Appearance: 'palette' }[title], title) : [title])), ...rows);
  const RUN = ['run', 'Keep running'], MUTE = ['mute', 'Mute'], PAUSE = ['pause', 'Pause'], STOP = ['stop', 'Stop (free memory)'], EACH = ['pause', 'Pause per display'], ALL = ['all', 'Pause all displays'];
  const level = Object.keys(LEVELS).find(k => Object.entries(LEVELS[k]).every(([a, v]) => p[a] === v));
  const post = p.glow ? p.hdr ? 'hdr' : 'on' : 'off';
  const rules = draw => { call('programs').then(list => $('#programs')?.append(...list.filter(a => !p.rules.some(r => r.app === a.app)).map(a => el('option', { value: a.app }, a.name))));
    return [...p.rules.map((r, i) => el('div', { className: 'rule' }, el('b', {}, r.name),
      choice('When', [['open', 'is open'], ['front', 'is in front'], ['sound', 'is playing sound']].filter(([v]) => r.app !== '*' || v === 'sound'), r.when, v => { p.rules[i].when = v; save(); }), choice('Then', [['pause', 'Pause wallpapers'], ['mute', 'Mute wallpapers'], ['stop', 'Stop (free memory)']], r.act, v => { p.rules[i].act = v; save(); }),
      el('button', { 'aria-label': `Remove the rule for ${r.name}`, onclick: async () => { p.rules.splice(i, 1); await save(); draw(); } }, 'Remove'))),
      p.rules.length ? '' : el('p', {}, 'Pause, mute or stop wallpapers while a certain app is open, in front or playing sound.'),
      el('div', { className: 'rule' }, el('select', { id: 'programs', 'aria-label': 'App', onchange: async e => { const o = e.target.selectedOptions[0]; if (!o.value) return; const any = o.value === '*'; p.rules.push({ app: o.value, name: o.textContent, when: any ? 'sound' : 'open', act: any ? 'mute' : 'pause' }); await save(); draw(); } }, el('option', { value: '' }, 'Add an open app…'), p.rules.some(r => r.app === '*') ? null : el('option', { value: '*' }, 'Any other app')))]; };
  const blocklist = () => [el('p', {}, 'Wallpapers show songs from the ticked players.'), ...[['music', 'Apple Music'], ['spotify', 'Spotify']].map(([k, t]) => field(t, el('input', { type: 'checkbox', checked: !p.blocked.includes(k), onchange: e => { p.blocked = p.blocked.filter(b => b !== k); if (!e.target.checked) p.blocked.push(k); save(); } })))];
  const tabs = {
    Performance: () => [
      group('Playback', pick('Other application focused', 'focused', [RUN, MUTE, PAUSE, STOP]), pick('Other application maximized', 'maximized', [RUN, MUTE, EACH, ALL, STOP], 'When a window fills a display except for the menu bar and Dock.'), pick('Other application fullscreen', 'fullscreen', [RUN, MUTE, EACH, ALL, STOP]),
        pick('Other application playing audio', 'sounding', [RUN, MUTE, PAUSE, STOP], 'Needs macOS 14.2 or later.'), pick('Display asleep', 'asleep', [['pause', 'Pause'], STOP]), pick('On battery power', 'battery', [RUN, PAUSE, STOP]), press('Application rules', p.rules.length ? `Edit (${p.rules.length})` : 'Edit', () => sheet('Application rules', rules))),
      group('Quality', el('div', { className: 'levels', role: 'group', 'aria-label': 'Quality presets' }, ...Object.keys(LEVELS).map(k => el('button', { 'aria-pressed': k === level, className: k === level ? 'on' : '', onclick: async () => { Object.assign(p, LEVELS[k]); await save(); settings(); } }, k))),
        slide('FPS', 'fps', 10, 120, 5), line('Post-processing', choice('Post-processing', [['off', 'Disabled'], ['on', 'Enabled'], ['hdr', 'Ultra (HDR displays)']], post, async v => { p.glow = v !== 'off'; p.hdr = v === 'hdr'; await save(); settings(); }), 'Glow and other finishing effects. Ultra lets scenes made for HDR go brighter than white.'),
        pick('Anti-aliasing', 'samples', [['0', 'Disabled'], ['2', 'MSAA x2'], ['4', 'MSAA x4'], ['8', 'MSAA x8']]), line('Texture resolution', choice('Texture resolution', [['full', 'High Quality'], ['half', 'Half']], p.half ? 'half' : 'full', v => { p.half = v === 'half'; save(); })),
        pick('Shadows', 'shadows', [['off', 'Disabled'], ['low', 'Low'], ['medium', 'Medium'], ['high', 'High'], ['ultra', 'Ultra']]), check('Soft shadows (PCSS)', 'soft', 'Shadows blur more the farther they fall. Uses more of the graphics chip.'), pick('Ambient occlusion (SSAO)', 'around', [['0', 'Disabled'], ['8', 'Low'], ['16', 'High'], ['32', 'Ultra']], 'Darkens corners and creases in 3D scenes that have lights.'), check('Reflections', 'mirrors'))],
    General: () => [
      group('Automatic startup', line('Start with macOS', el('input', { id: 'login', type: 'checkbox', disabled: true, onchange: async e => { try { startup(await call('set_at_login', { on: e.target.checked })); } catch { startup(await call('at_login')); } } })), el('small', { id: 'login-note' }), check('Protect against crashes', 'guard', 'If Driftpane stops while opening a wallpaper, it starts without it next time.')),
      group('Basic setup', press('Hotkeys', 'Edit', () => sheet('Hotkeys', hotkeys)), line('Wallpaper transition', choice('Wallpaper transition', [['none', 'None'], ['fade', 'Fade']], p.fade ? 'fade' : 'none', v => { p.fade = v === 'fade'; save(); }))),
      group('macOS', press('Manage displays', 'Edit', () => setView('displays')), line('Use as a screen saver', el('span', { className: 'saver' }, choice('Use as a screen saver', [['0', 'Off'], ...[2, 5, 10, 20, 30, 60].map(n => [String(n), `After ${n} minutes`])], String(p.saver), v => { p.saver = Number(v); save(); }), el('button', { onclick: () => call('try_saver') }, 'Try it now')), 'Covers the screen but does not lock the Mac.'),
        check('Media integration support', 'song', 'Tells wallpapers what Apple Music or Spotify is playing.'), press('Media blocklist', 'Edit', () => sheet('Media blocklist', blocklist))),
      group('Appearance', line('Theme', choice('Theme', THEMES, localStorage.theme || '', theme))),
      group('Audio', line('Audio output', el('input', { type: 'checkbox', checked: !p.muted, onchange: e => { p.muted = !e.target.checked; save(); } })), slide('Volume', 'volume', 0, 100, 1, v => `${v}%`, 100), check('Audio recording', 'react', 'Lets wallpapers react to what this Mac is playing. macOS asks for permission.'), slide('Recording volume', 'gain', 0, 100, 1), slide('Recording threshold', 'floor', 0, 100, 1)),
      group('Video and scenes', pick('Alignment', 'fit', [['cover', 'Fill screen'], ['contain', 'Fit inside'], ['stretch', 'Stretch']]), slide('Playback rate', 'rate', 25, 200, 5, v => `${v}%`, 100)),
      group('Developers', check('Web inspector', 'inspect', "Lets Safari's Develop menu look into web wallpapers."), press('Data folder', 'Open', () => call('open_data'))),
      group('Reset', press('Reset config', 'Reset', () => ask('Reset every setting?', el('p', {}, 'All settings and hotkeys go back to how they came. Wallpapers, playlists, favorites and your Steam link stay.'), 'Reset', async () => { S.config = await call('reset'); S.was = null; }, settings), { className: 'danger' }))],
    Plugins: () => [
      el('div', { className: 'plugin' }, el('div', {}, el('b', {}, 'Shared scene effects'), el('span', { className: S.engine ? 'good' : '' }, S.engine ? 'Loaded' : 'Not downloaded')), el('div', {}, 'Shaders and textures that scenes use, from your own copy of Wallpaper Engine on Steam.'), el('small', { id: 'engine-path' }),
        el('button', { id: 'engine', disabled: !S.linked, onclick: async e => { e.target.disabled = true; try { await call('engine_assets'); } catch {} refresh(); } }, !S.linked ? 'Link Steam first' : S.engine ? 'Download again' : 'Download')),
      el('div', { className: 'plugin' }, el('div', {}, el('b', {}, 'LED lighting (iCUE and Chroma)'), el('span', {}, 'Not available')), el('div', {}, "The original's plugin is a Windows file, so it can't run on a Mac. Wallpapers play without the lighting."))],
    About: () => [el('div', { className: 'about' }, el('h2', {}, 'Driftpane'), el('p', { id: 'version' }), el('p', {}, 'Plays Wallpaper Engine wallpapers on the Mac, using your own Steam account and your own copy.'), el('p', {}, 'Driftpane is a separate project. It is not made or endorsed by Wallpaper Engine or Valve.')),
      group('This Mac', line('System', el('span', { id: 'system' })), line('Steam', el('span', {}, S.linked ? 'Linked' : 'Not linked')), line('Wallpapers', el('span', {}, `${S.lib.length} downloaded, ${S.subs.length} subscribed`)), press('Data folder', 'Open', () => call('open_data')))],
  };
  if (!tabs[S.tab]) S.tab = 'Performance';
  const leave = async back => { if (back) { try { S.config = await call('set_playback', { playback: { ...S.was, looks: S.config.playback.looks } }); } catch { return; } } S.was = null; setView('library'); };
  const top = $('.panel')?.dataset.tab === S.tab ? $('.panel').scrollTop : 0;
  const panel = el('div', { className: 'panel settings' }, ...tabs[S.tab]()); panel.dataset.tab = S.tab;
  $('#content').replaceChildren(el('div', { className: 'frame' }, el('div', { className: 'tabs', role: 'tablist' }, ...Object.keys(tabs).map(t => el('button', { role: 'tab', 'aria-selected': t === S.tab, className: t === S.tab ? 'on' : '', onclick: () => { S.tab = t; settings(); } }, t))), panel,
    el('div', { className: 'ends' }, el('button', { className: 'primary', onclick: () => leave(false) }, 'OK'), el('button', { title: 'Undo what you changed here, except hotkeys, theme and startup', onclick: () => leave(true) }, 'Cancel'))));
  panel.scrollTop = top;
  if (S.tab === 'General') invoke('at_login').then(startup);
  if (S.tab === 'About' || S.tab === 'Plugins') invoke('about').then(a => { if ($('#version')) $('#version').textContent = `Version ${a.version}`; if ($('#system')) $('#system').textContent = `macOS ${a.system.replace(/^Version /, '')}`; if ($('#engine-path')) $('#engine-path').textContent = a.engine || ''; });
}
const choice = (label, list, now, set) => el('select', { 'aria-label': label, onchange: e => set(e.target.value) }, ...list.map(([v, t]) => el('option', { value: v, selected: v === now }, t)));
function startup(state) { const b = $('#login'); if (!b) return; b.disabled = false; b.checked = state !== 'off'; $('#login-note').textContent = state === 'waiting' ? 'Allow Driftpane under Login Items in System Settings to finish turning this on.' : ''; }
const MARKS = { 'Scheme color': 'palette', 'Playback rate': 'play', Alignment: 'image', Flip: 'flip', 'Image filter': 'circles' };
const field = (label, input) => el('label', { className: 'field' }, el('span', {}, ...(MARKS[label] && S.view !== 'editor' ? with_(MARKS[label], label) : [label])), input);

const LABELS = { ui_browse_properties_scheme_color: 'Scheme color' };
const labelOf = (k, p) => clean((LABELS[p.text] || p.text || k).replace(/<[^>]*>/g, ' ').replace(/^ui_/, '').replace(/_/g, ' ')) || k;
function property(w, key, p, values) {
  const now = values[key] ?? p.value, set = async v => { values[key] = v; S.config = await call('set_properties', { id: w.id, values }); }, text = labelOf(key, p);
  switch (p.type) {
    case 'bool': return field(text, el('input', { type: 'checkbox', checked: !!now, onchange: e => set(e.target.checked) }));
    case 'slider': return field(text, el('input', { type: 'range', min: p.min ?? 0, max: p.max ?? 100, step: p.step ?? (p.fraction === false ? 1 : 'any'), value: now, onchange: e => set(+e.target.value) }));
    case 'combo': return field(text, el('select', { onchange: e => set(p.options[e.target.selectedIndex].value) }, ...(p.options || []).map(o => el('option', { selected: String(o.value) === String(now) }, clean(o.label)))));
    case 'color': { const hex = '#' + String(now).split(' ').slice(0, 3).map(x => Math.round(Math.min(1, Math.max(0, +x)) * 255).toString(16).padStart(2, '0')).join('');
      return field(text, el('input', { type: 'color', value: hex, onchange: e => set([1, 3, 5].map(i => (parseInt(e.target.value.substr(i, 2), 16) / 255).toFixed(4)).join(' ')) })); }
    case 'textinput': return field(text, el('input', { type: 'text', spellcheck: false, value: now ?? '', onchange: e => set(e.target.value) }));
    default: return null;
  }
}
// Names are looked up once each, and left out if Steam doesn't say.
const makers = {};
function maker(id) {
  const p = el('p', { className: 'maker' }, '\u00a0'); if (!S.linked || !id || id === '0') { p.hidden = true; return p; }
  // The line keeps its place while the name loads, so the buttons below never move under the pointer.
  (makers[id] ||= invoke('creator', { id }).catch(() => { delete makers[id]; return ''; })).then(n => { if (n) p.textContent = n; });
  return p;
}
// How this one wallpaper is shown, whatever the settings for all of them say.
const PLAIN = { rate: null, fit: null, flip: false, filter: '', brightness: 1, contrast: 1, saturation: 1, hue: 0 };
function look(w) {
  const p = S.config.playback, now = { ...PLAIN, ...p.looks?.[w.id] }, set = async (k, v) => { now[k] = v; S.config = await call('set_look', { id: w.id, look: now }); };
  const slide = (label, k, min, max, step, show) => { const out = el('output', {}, show(now[k] ?? p.rate)); return field(label, el('span', { className: 'slide' }, el('input', { type: 'range', min, max, step, value: now[k] ?? p.rate, 'aria-label': label, oninput: e => { out.textContent = show(+e.target.value); }, onchange: e => set(k, +e.target.value) }), out)); };
  const percent = v => Math.round(v * 100), colored = ['brightness', 'contrast', 'saturation', 'hue'].some(k => now[k] !== PLAIN[k]);
  const colors = el('div', { hidden: !colored && !S.colors }, slide('Brightness', 'brightness', 0, 2, .01, percent), slide('Contrast', 'contrast', 0, 2, .01, percent), slide('Saturation', 'saturation', 0, 2, .01, percent), slide('Hue', 'hue', -180, 180, 1, v => `${v}°`));
  return [slide('Playback rate', 'rate', .1, 2, .05, percent),
    field('Alignment', choice('Alignment', [['', 'Default'], ['cover', 'Cover'], ['contain', 'Fit inside'], ['stretch', 'Stretch']], now.fit || '', v => set('fit', v || null))),
    field('Flip', el('input', { type: 'checkbox', checked: now.flip, onchange: e => set('flip', e.target.checked) })),
    field('Image filter', choice('Image filter', [['', 'None'], ['gray', 'Black and white'], ['sepia', 'Sepia'], ['invert', 'Inverted']], now.filter, v => set('filter', v))),
    field('Show color options', el('input', { type: 'checkbox', checked: colored || !!S.colors, onchange: e => { S.colors = e.target.checked; colors.hidden = !S.colors; } })), colors];
}
// Named sets of a wallpaper's settings, which can also be copied as text for someone else.
function presets(w, values) {
  const all = S.config.presets?.[w.id] || {}, names = Object.keys(all);
  const use = async v => { S.config = await call('set_properties', { id: w.id, values: v }); details(); };
  const pick = el('select', { 'aria-label': 'Saved presets', disabled: !names.length }, ...(names.length ? names.map(n => el('option', { value: n }, n)) : [el('option', {}, 'None saved yet')]));
  return [el('h3', {}, 'Presets'), pick,
    el('div', { className: 'pair' }, el('button', { disabled: !names.length, onclick: () => use({ ...all[pick.value] }) }, 'Load'),
      el('button', { onclick: () => { const box = el('input', { type: 'text', maxLength: 60, 'aria-label': 'Preset name', placeholder: 'Name' }); ask('Save preset', box, 'Save', async () => { S.config = await call('set_preset', { id: w.id, name: box.value, values }); }); } }, 'Save…'),
      el('button', { onclick: async () => { try { await navigator.clipboard.writeText(JSON.stringify(values)); toast('Settings copied. Paste them anywhere to share.'); } catch { toast('Could not copy the settings'); } } }, 'Copy as JSON'),
      el('button', { onclick: () => { const box = el('textarea', { rows: 6, spellcheck: false, 'aria-label': 'Settings as JSON' }); ask('Paste settings', box, 'Use', async () => {
        let got; try { got = JSON.parse(box.value); } catch { throw new Error('That is not valid JSON'); }
        // Only settings that this wallpaper has, and only plain values.
        const good = Object.entries(got && typeof got === 'object' ? got : {}).filter(([k, v]) => Object.hasOwn(w.properties, k) && ['string', 'number', 'boolean'].includes(typeof v));
        if (!good.length) throw new Error('None of these settings belong to this wallpaper');
        S.config = await call('set_properties', { id: w.id, values: Object.fromEntries(good) }); }); } }, 'Paste JSON…'),
      el('button', { disabled: !names.length, onclick: async () => { S.config = await call('set_preset', { id: w.id, name: pick.value, values: null }); details(); } }, 'Delete preset'))];
}
function details() {
  const a = $('#details'); if (a.dataset.id !== S.sel?.id) { a.dataset.id = S.sel?.id || ''; a.scrollTop = 0; } a.replaceChildren(); if (!S.sel) return a.append(el('p', {}, 'Select a wallpaper to see its details.'));
  const w = local(S.sel.id) || S.sel, on = local(w.id), src = image(w), subbed = S.subs.some(s => s.id === w.id);
  const info = { ...S.subs.find(s => s.id === w.id), ...Object.fromEntries(Object.entries(S.sel).filter(([, v]) => v)), ...Object.fromEntries(Object.entries(w).filter(([, v]) => v && v.length !== 0)) }, tags = info.tags || [], size = tags.find(t => / x /.test(t)), fav = S.config.favorites.includes(w.id);
  a.append(el('div', { className: 'hero' }, src ? el('img', { src, alt: '' }) : el('div', { className: 'blank' }), el('h2', {}, w.title)),
    maker(info.creator),
    el('p', { className: 'facts' }, [kindOf(w).replace(/^./, c => c.toUpperCase()), size, mb(info.size)].filter(Boolean).join('  ·  ')),
    el('div', { className: 'tags' }, ...tags.filter(t => t !== size && t.toLowerCase() !== kindOf(w).toLowerCase()).map(t => el('span', {}, t))),
    el('div', { className: 'row rate' }, info.score ? el('span', { role: 'img', 'aria-label': `Rated ${Math.round(info.score * 5)} out of 5` }, '★'.repeat(Math.round(info.score * 5)) + '☆'.repeat(5 - Math.round(info.score * 5))) : null, info.subscriptions ? el('small', {}, info.subscriptions.toLocaleString() + ' subscribers') : null,
      on ? el('button', { 'aria-pressed': fav, 'aria-label': 'Favorite', title: 'Favorite', className: fav ? 'on' : '', onclick: async () => { S.config = await call('set_favorite', { id: w.id, on: !fav }); render(); } }, fav ? '♥' : '♡') : null),
    /^\d+$/.test(w.id) ? el('div', { className: 'row' }, S.linked ? el('button', { className: 'grow', onclick: async () => { await call('subscribe', { id: w.id, on: !subbed }); S.subs = subbed ? S.subs.filter(s => s.id !== w.id) : [...S.subs, info]; S.sel = info; render(); } }, subbed ? '✓ Subscribed' : 'Subscribe') : null, el('button', { onclick: () => call('open_page', { id: w.id }) }, 'Open on Steam')) : '');
  if (on) {
    a.append(el('div', { className: 'row' }, el('button', { className: 'primary', disabled: !w.supported, onclick: () => apply(w) }, w.supported ? 'Set wallpaper' : 'Not supported on macOS')));
    const pl = S.config.playlist, inList = pl.items.includes(w.id);
    if (w.supported) a.append(el('button', { onclick: async () => { S.config = await call('set_playlist', { playlist: { ...pl, minutes: pl.minutes || 30, items: inList ? pl.items.filter(i => i !== w.id) : [...pl.items, w.id] } }); render(); } }, inList ? 'Remove from playlist' : 'Add to playlist'));
  } else {
    const p = S.busy[w.id];
    if (p) a.append(el('p', {}, `Downloading ${mb(p.done)} of ${mb(p.total)}`), el('progress', { max: p.total || 1, value: p.done }));
    else a.append(el('div', { className: 'row' }, el('button', { className: 'primary', onclick: () => download(w) }, S.linked ? 'Download' : 'Link Steam to download')));
  }
  if (on && w.kind === 'scene') a.append(el('button', { onclick: () => openEditor({ id: w.id }) }, w.id.startsWith('local-') ? 'Edit' : 'Edit a copy'));
  if (on) a.append(el('button', { className: 'danger', onclick: () => remove(w) }, 'Remove from library'));
  if (w.description) a.append(el('p', {}, clean(w.description)));
  if (on) { const values = { ...(S.config.properties[w.id] || {}) }, rows = Object.entries(w.properties).sort((x, y) => (x[1].order ?? 0) - (y[1].order ?? 0)).map(([k, p]) => property(w, k, p, values)).filter(Boolean);
    const again = el('button', { onclick: async () => { S.colors = false; await call('set_look', { id: w.id, look: null }); S.config = await call('set_properties', { id: w.id, values: {} }); details(); } }, ...with_('reset', 'Reset'));
    if (w.supported) a.append(el('h3', { className: 'with' }, 'Wallpaper Settings', again), ...look(w), ...(rows.length ? [el('hr'), ...rows, ...presets(w, values)] : [])); }
}
async function apply(w) { S.config = await call('apply', { id: w.id, displays: S.target ? [S.target] : S.displays.map(d => d.id) }); S.held = false; render(); }
function remove(w) {
  const d = $('#link');
  d.replaceChildren(el('h2', {}, `Remove ${w.title}?`), el('p', {}, 'Its files go to the Trash, and it comes off your displays and playlist. Your Steam subscription stays as it is.'),
    el('div', { className: 'row' }, el('button', { onclick: () => d.close() }, 'Cancel'), el('button', { className: 'primary', onclick: async () => { d.close(); S.config = await call('remove', { id: w.id }); S.sel = S.subs.find(s => s.id === w.id) || null; await refresh(); toast(`${w.title} was moved to the Trash`); } }, 'Remove')));
  d.onclose = null; d.showModal();
}
async function download(w) {
  if (!S.linked) return link(); if (S.busy[w.id]) return;
  S.busy[w.id] = { done: 0, total: w.size }; details();
  try { await call('download', { id: w.id }); toast(`${w.title} is in your library`); } catch {} finally { delete S.busy[w.id]; refresh(); }
}
async function link() {
  if (S.linked === undefined) return toast(WAITING);
  const d = $('#link'), l = await call('link_begin'); let { client_id, request_id, interval } = l.challenge, open = true;
  const code = el('div', { className: 'code' }); code.innerHTML = l.svg; // Generated locally by the app.
  d.replaceChildren(el('h2', {}, 'Link your Steam account'), code, el('p', {}, 'In the Steam mobile app, open Steam Guard and scan this code. Your password is never entered here.'), el('button', { onclick: () => d.close() }, 'Cancel'));
  d.onclose = () => open = false; d.showModal();
  while (open) {
    await new Promise(r => setTimeout(r, interval * 1000)); if (!open) return;
    try { const r = await invoke('link_poll', { clientId: client_id, requestId: request_id }); if (r.client_id) client_id = r.client_id; if (r.svg) code.innerHTML = r.svg;
      if (r.done) { d.close(); toast('Steam linked'); return loadAccount(); } } catch (e) { d.close(); return toast(String(e)); }
  }
}
function setView(v, sort) { S.view = v; if (!['settings', 'displays'].includes(v)) S.was = null; if (SORTS[v]) { $('#sort').replaceChildren(...SORTS[v].map(([k, t]) => el('option', { value: k }, t))); if (sort) $('#sort').value = sort; $('#search').value = ''; $('#sort').disabled = false; $('#sort').title = ''; } if (v === 'workshop') { S.items = []; S.page = 1; S.end = false; } render(); }
document.querySelectorAll('nav>button').forEach(b => b.onclick = () => setView(b.dataset.view));
let typing; $('#search').oninput = () => { clearTimeout(typing); if (S.view === 'library') library(); else typing = setTimeout(() => search(1), 450); };
for (const [v, i] of Object.entries({ library: 'image', discover: 'compass', workshop: 'bag', editor: 'pencil', displays: 'screen', settings: 'gear' })) { const b = $(`nav>button[data-view=${v}]`); b.replaceChildren(...with_(i, b.textContent)); }
for (const [q, i] of [['#create', 'pencil'], ['#import', 'open']]) $(q).replaceChildren(...with_(i, $(q).textContent));
$('#order').append(ico('up')); $('#order').onclick = () => { S.down = !S.down; $('#order').classList.toggle('down', S.down); library(); };
filters();
$('#filter').onclick = () => { showFilters = !showFilters; localStorage.filters = showFilters ? 'on' : 'off'; render(); };
$('#sort').onchange = () => S.view === 'library' ? library() : search(1);
$('#create').onclick = async () => { const p = await window.__TAURI__.dialog.open(PICTURES); if (p) openEditor({ picture: p }); };
$('#import').onclick = async () => { const p = await window.__TAURI__.dialog.open({ filters: [{ name: 'Wallpapers', extensions: ['mp4', 'mov', 'm4v', 'webm', 'html', 'htm'] }] }); if (p) { S.sel = await call('import', { path: p }); refresh(); } };
listen('progress', e => { S.busy[e.payload.id] = e.payload; const c = document.querySelector(`.card[data-id="${CSS.escape(e.payload.id)}"] em`); if (c) { c.hidden = false; c.className = ''; c.textContent = percent(e.payload); } if (S.sel?.id === e.payload.id) details(); }); listen('displays', refresh); listen('notice', e => toast(e.payload)); listen('engine', e => { const b = $('#engine'); if (b) b.textContent = `${mb(e.payload[0])} of ${mb(e.payload[1])}`; });
$('#update').onclick = () => U.ready ? (S.edit || unsaved() || Object.keys(S.busy).length ? offerRestart() : installUpdate()) : U.found ? offerUpdate() : lookForUpdate(true);
listen('update', e => { U.share = Math.floor(e.payload[0] / e.payload[1] * 100); updateButton(); });
// The window has been closed for a while. It can go, unless that would lose something.
const unsaved = () => S.was && JSON.stringify(S.was) !== JSON.stringify(S.config.playback);
listen('rest', () => { if (!S.edit && !unsaved() && U.share == null && !U.step && !$('#link').open) invoke('rest'); });
// Driftpane can run for days without its window, so opening it again looks again, at most once an hour.
addEventListener('focus', () => { if (U.now && Date.now() - U.at > 36e5) lookForUpdate(); });
// Runs once the page has been drawn. A hidden window draws nothing, so don't wait for long.
function drawn(act) { let done = false; const go = () => { if (!done) { done = true; act(); } }; requestAnimationFrame(() => requestAnimationFrame(go)); setTimeout(go, 300); }
setView_init(); async function setView_init() { $('#sort').replaceChildren(...SORTS.library.map(([k, t]) => el('option', { value: k }, t))); updateButton(); await refresh(); drawn(() => invoke('ready').catch(() => {})); loadAccount(); const a = await invoke('about'); U.now = a.version; U.run = a.run; $('#version-now').textContent = a.version; lookForUpdate(); }
