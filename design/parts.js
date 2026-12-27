/* The parts everything is made of: icons, controls, windows, menus, the bar. They return HTML.
   windows.js says what is in the windows, scenes.js says which are open. */
const W = 1440, H = 900, BAR = 40;
const $ = (s, e = document) => e.querySelector(s), $$ = (s, e = document) => [...e.querySelectorAll(s)];
const esc = s => String(s).replace(/[&<>"]/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));
const set = (n) => (n === 16 ? typeof I16 !== 'undefined' && I16 : typeof I32 !== 'undefined' && I32) || {};

/* An icon of 16, 24, 32 or 48. What nobody has drawn yet is a red box. */
function icon(name, size = 16, cls = '', on = '') {
  /* The shadow of the logo would be cut off at the edge, so it is left out. At 16 the houses are drawn for the pixels. */
  const svg = name === 'doma' && size !== 16 ? (LOGO[size] || LOGO[32]).replace(/<g opacity=".2">.*?<\/g>/, '') : set(size === 16 ? 16 : 32)[name] || (EXTRA[name] || {})[size === 16 ? 16 : 32];
  return `<i class="ic ${svg ? '' : 'missing '}${cls}" style="width:${size}px;height:${size}px">${svg || name[0]}${on}</i>`;
}
const CLOCK = size => icon('badge-clock', size, 'badge').replace('<i ', '<i title="Temporary. It will be erased at the next restart." ');
/* A small sign, pixel by pixel: one string for each row, one letter for each color */
const INKS = { '#': '#000', g: '#808080', d: '#404040', w: '#fff', f: '#D4D0C8', n: '#0A246A', c: 'currentColor', b: '#7F93B5', k: '#303030', e: '#E3ECF7', r: '#C8372D', R: '#8E1F17', l: '#FFE9A0', y: '#F0B429', Y: '#9A6A08', t: '#E0A868' };
function px(rows, w = Math.max(...rows.map(r => r.length)), dx = 0, dy = 0) {
  const by = {}; rows.forEach((r, y) => [...r].forEach((c, x) => { if (INKS[c]) (by[c] = by[c] || []).push(`M${x + dx} ${y + dy}h1v1h-1z`); }));
  const h = rows.length + dy; return `<svg class="px" width="${w}" height="${h}" viewBox="0 0 ${w} ${h}" shape-rendering="crispEdges">${Object.keys(by).map(c => `<path fill="${INKS[c]}" d="${by[c].join('')}"/>`).join('')}</svg>`;
}
const SIGN = {
  min: px(['######', '######'], 16, 4, 9), max: px(['#########', '#########', '#.......#', '#.......#', '#.......#', '#.......#', '#.......#', '#.......#', '#########'], 16, 3, 2),
  restore: px(['..######', '..######', '..#....#', '######.#', '######.#', '#....###', '#....#..', '#....#..', '######..'], 16, 3, 2),
  close: px(['##....##', '.##..##.', '..####..', '...##...', '..####..', '.##..##.', '##....##'], 16, 4, 3),
  up: px(['...#', '..###', '.#####', '#######'], 7), down: px(['#######', '.#####', '..###', '...#'], 7), drop: px(['#####', '.###', '..#'], 5),
  sub: px(['c', 'cc', 'ccc', 'cccc', 'ccc', 'cc', 'c'], 4), check: px(['......c', '.....cc', 'c...ccc', 'cc.ccc', 'ccccc', '.ccc', '..c'], 7), dot: px(['.cccc', 'cccccc', 'cccccc', 'cccccc', 'cccccc', '.cccc'], 6),
  asc: px(['...gw', '..g.w', '..g..w', '.g...w', '.g....w', 'g.....w', 'wwwwwwww'], 8), desc: px(['gggggggw', 'g.....w', '.g....w', '.g...w', '..g..w', '..g.w', '...gw'], 8),
  plus: px(['ggggggggg', 'gwwwwwwwg', 'gwww#wwwg', 'gwww#wwwg', 'gw#####wg', 'gwww#wwwg', 'gwww#wwwg', 'gwwwwwwwg', 'ggggggggg']), minus: px(['ggggggggg', 'gwwwwwwwg', 'gwwwwwwwg', 'gwwwwwwwg', 'gw#####wg', 'gwwwwwwwg', 'gwwwwwwwg', 'gwwwwwwwg', 'ggggggggg']),
  corner: px(['............w', '...........wg', '..........wgg', '.........wgg.', '........wgg.w', '.......wgg.wg', '......wgg.wgg', '.....wgg.wgg.', '....wgg.wgg.w', '...wgg.wgg.wg', '..wgg.wgg.wgg', '.wgg.wgg.wgg.', '.............'].map(r => r), 13),
  shut: px(['#....#', '.#..#.', '..##..', '..##..', '.#..#.', '#....#']), here: px(['n', 'nn', 'nnn', 'nnnn', 'nnn', 'nn', 'n'], 4)
};
const ROUND = ['....gggg', '..ggddddgg', '.gddwwwwddw', '.gdwwwwwwfw', 'gdwwwwwwwwfw', 'gdwwwwwwwwfw', 'gdwwwwwwwwfw', 'gdwwwwwwwwfw', '.gdwwwwwwfw', '.gffwwwwffw', '..wwffffww', '....wwww'];
const ROUND_ON = ROUND.map((r, y) => [...r].map((c, x) => (y > 3 && y < 8 && x > 3 && x < 8 && !((y === 4 || y === 7) && (x === 4 || x === 7)) ? '#' : c)).join(''));

/* ---------- Controls. `go` is what a click does: "name:argument" of an entry in DO ---------- */
const act = go => go ? ` data-do="${go}"` : '';
const line = '<div class="hl"></div>', stroke = '<div class="vl"></div>', grip = '<div class="grip"></div>';
const btn = (t, go = '', o = {}) => `<div class="btn${o.def ? ' def' : ''}${o.off ? ' off' : ''}${o.focus ? ' focus dots' : ''}"${o.w ? ` style="width:${o.w}px"` : ''}${o.off ? '' : act(go)}>${t}</div>`;
const field = (t, o = {}) => `<div class="field${o.off ? ' off' : ''}" style="${o.w ? `width:${o.w}px` : 'flex:1'}${o.off ? ';background:var(--face)' : ''}"${act(o.go)}>${o.icon ? icon(o.icon) : ''}${o.key ? `<input data-in="${o.key}" value="${esc(t)}"${o.pass ? ' type="password"' : ''} spellcheck="false">` : `<span class="cut">${t}</span>`}${o.drop ? `<div class="drop">${SIGN.down}</div>` : ''}</div>`;
const combo = (t, w, go) => field(t, { w, drop: 1, go });
const check = (t, on, go = '', off = 0) => `<div class="check${off ? ' off' : ''}"${act(off ? '' : go)}><i>${on ? SIGN.check : ''}</i><span>${t}</span></div>`;
const radio = (t, on, go = '') => `<div class="radio"${act(go)}><i>${px(on ? ROUND_ON : ROUND, 12)}</i><span>${t}</span></div>`;
const group = (t, body, css = '') => `<div class="group" style="${css}"><h4>${t}</h4>${body}</div>`;
const tabs = (l, on, go) => `<div class="tabs">${l.map((t, i) => `<div class="tab${i === on ? ' on' : ''}"${act(go + ':' + i)}>${t}</div>`).join('')}</div>`;
const status = (l, corner = 1) => `<div class="status">${l.map((t, i) => `<span class="${i ? '' : 'grow'}${i === l.length - 1 ? ' last' : ''}"${i ? ' style="min-width:92px"' : ''}>${t}</span>`).join('')}${corner ? `<span class="corner">${SIGN.corner}</span>` : ''}</div>`;
const vbar = `<div class="vbar"><i class="up">${SIGN.up}</i><i class="thumb"></i><i class="down">${SIGN.down}</i></div>`;
const scroll = (body, css = '', cls = '') => `<div class="scroll ${cls}" style="${css}" data-scroll><div class="view">${body}</div>${vbar}</div>`;
const head = (cols, by) => `<div class="head">${cols.map(([t, w, cls, go], i) => `<span class="${cls || ''}" style="width:${w}px"${act(go)}>${t}${by && by[0] === i ? SIGN[by[1] > 0 ? 'asc' : 'desc'] : ''}</span>`).join('')}<span class="fill"></span></div>`;
const tool = (ic, t = '', o = {}) => `<div class="tool${o.off ? ' off' : ''}${o.on ? ' on' : ''}" title="${o.tip || t}"${o.off ? '' : act(o.go)}>${icon(ic)}${t ? `<span>${t}</span>` : ''}${o.drop ? SIGN.drop : ''}</div>`;
const menubar = (f, names, gripped) => (gripped ? `<div class="band">${grip}` : '') + `<div class="menubar${gripped ? ' grow' : ''}">${names.map(n => `<span class="${S.menu && S.menu.from === f.n + n ? 'open' : ''}" data-bar="${f.n}:${n}">${n}</span>`).join('')}</div>` + (gripped ? `<div class="emblem">${icon('doma')}</div></div>` : '');
/* The tree: [icon, name, open (1), closed (0) or nothing below it (null), children, chosen, go] */
const tree = (nodes, trunk = '') => nodes.map(([ic, n, open, below = [], on, go, badge], i) => {
  const end = i === nodes.length - 1, root = trunk === null;
  return `<div class="line18">${root ? '' : trunk + `<span class="tw ${end ? 'e' : 't'}" style="padding:0">${open == null ? '' : open ? SIGN.minus : SIGN.plus}</span>`}<div class="name${on ? ' sel' : ''}"${act(go)}>${icon(ic, 16, '', badge ? CLOCK(16) : '')}<b>${n}</b></div></div>` + (open ? tree(below, root ? '' : trunk + `<span class="tw ${end ? '' : 'v'}" style="padding:0"></span>`) : '');
}).join('');
const message = (ic, text, more, btns) => `<div class="row" style="padding:14px 14px 0 12px;gap:14px;flex:1">${icon(ic, 32)}<div class="grow" style="padding-top:2px;line-height:16px"><div>${text}</div><div style="margin-top:8px">${more}</div></div></div><div class="btns" style="padding:0 12px 12px;justify-content:center">${btns.join('')}</div>`;

/* ---------- Windows. Each one stands alone: a type, what it remembers (d), and where it is ---------- */
const S = { frames: [], menu: null, balloon: 0, n: 0 };
const open = (x, y, w, h, what, o = {}) => { const f = { n: 'w' + ++S.n, x, y, w, h, d: {}, ...(typeof what === 'string' ? { type: what } : what), ...o }; S.frames.push(f); return f; };
const shown = () => S.frames.filter(f => !f.min), front = () => shown().pop(), frameOf = n => S.frames.find(f => f.n === n);
function frame(f, isFront) {
  const def = WIN[f.type], b = (k, go, c = '') => `<div class="tb ${c}"${go ? ` data-do="${go}:${f.n}"` : ''}>${SIGN[k]}</div>`;
  const tbs = def.bare ? '' : (def.dialog ? '' : b('min', 'min') + (def.fixed ? b('max', '', 'off') : b(f.max ? 'restore' : 'max', 'max'))) + b('close', 'close', def.dialog ? '' : 'close');
  return `<div class="win${isFront ? ' front' : ''}${f.max ? ' max' : ''}" data-win="${f.n}" style="${f.max ? `left:0;top:0;width:${W}px;height:${H - BAR}px` : `left:${f.x}px;top:${f.y}px;width:${f.w}px;height:${f.h}px`}"><div class="title"${def.dialog || def.fixed ? '' : ` data-twice="max:${f.n}"`}>${def.icon ? icon(def.icon(f)) : ''}<span class="cut">${def.title(f)}</span><div class="tbs">${tbs}</div></div><div class="inside">${def.body(f.d, f)}</div></div>`;
}

/* ---------- Menus: { t text, k keys, go, on checked, off, bold, icon, sub [...] } or '-' ---------- */
const SEP = '<div class="sep"><div class="hl"></div></div>';
const rows = (l, o = {}) => l.map((m, i) => m === '-' ? SEP : `<div class="mi${m.off ? ' off' : ''}${m.bold ? ' bold' : ''}${o.hot === i ? ' hot' : ''}"${m.off ? '' : m.sub ? ` data-sub="${i}"` : act(m.go || 'nothing')}><i>${m.icon ? icon(m.icon, o.size || 16) : m.on ? SIGN.check : m.dot ? SIGN.dot : ''}</i><span>${m.t}</span>${m.k ? `<u>${m.k}</u>` : m.sub || o.size ? '' : '<u></u>'}<em>${m.sub ? SIGN.sub : ''}</em></div>`).join('');
/* "Doma" and the version, reading upwards */
const stripe = h => `<div class="stripe"><svg width="22" height="${h}" viewBox="0 0 22 ${h}"><text transform="translate(16 ${h - 7}) rotate(-90)" fill="#fff" font-family="Interface" font-size="16"><tspan font-weight="700" stroke="#fff" stroke-width=".35">Doma</tspan><tspan dx="5" fill="#A6CAF0">1.0</tspan></text></svg></div>`;
function menus() {
  const m = S.menu; if (!m) return ''; const main = m.items === 'main', l = main ? MENU.main() : m.items;
  let h = main ? `<div class="menu main" data-menu style="left:2px;bottom:26px">${stripe(l.reduce((s, i) => s + (i === '-' ? 9 : 32), 0))}<div>${rows(l, { size: 32, hot: m.sub ?? m.hot })}</div></div>` : `<div class="menu" data-menu style="left:${m.x}px;top:${m.y}px${m.w ? `;min-width:${m.w}px` : ''}">${rows(l, { hot: m.sub ?? m.hot })}</div>`;
  if (m.sub != null) h += `<div class="menu apps" data-submenu>${rows(l[m.sub].sub, { hot: m.subhot })}</div>`;
  return h;
}
function openMenu(items, x, y, o = {}) { S.menu = { items, x, y, ...o }; }

/* ---------- The bar ---------- */
function bar() {
  const f = front(), l = shown(), of = l.slice().reverse().find(q => !WIN[q.type].dialog), gap = n => `<div style="width:${n}px;flex:none"></div>`;
  const wins = S.frames.filter(q => !WIN[q.type].dialog).sort((a, b) => a.n.slice(1) - b.n.slice(1)).map(q => `<div class="wbtn${q === of ? ' on' : ''}" data-do="show:${q.n}" data-button="${q.n}">${icon(WIN[q.type].icon(q), 24)}<span class="cut">${WIN[q.type].title(q)}</span></div>`).join('');
  const n = pending().length, T = (k, go, tip) => `<div data-do="${go}" title="${tip}" data-tray="${k}">${icon('tray-' + k)}</div>`;
  return `<div class="bar"><div class="start${S.menu && S.menu.items === 'main' ? ' on' : ''}" data-do="main">${icon('doma', 24)}<span>Doma</span></div>${gap(3)}${stroke}${gap(2)}${grip}${gap(3)}
    ${[['show-desktop', 'desktop'], ['explorer', 'launch:explorer'], ['browser', 'launch:browser'], ['terminal', 'launch:terminal']].map(([i, go]) => `<div class="quick" data-do="${go}">${icon(i, 24)}</div>`).join('')}${gap(3)}${stroke}${gap(2)}${grip}${gap(4)}
    <div class="wbtns grow">${wins}</div>${gap(3)}
    <div class="tray">${n ? `<div class="count" data-do="launch:changes" title="${n} changes are not committed" data-tray="changes">${count(n)}</div>` : ''}${T('wifi', 'set:wifi', 'Wi-Fi')}${T('bluetooth', 'set:bluetooth', 'Bluetooth')}${T('volume', 'nothing', 'Volume')}${T('moon', 'set:displays', 'Night light')}<span class="time">14:05\n24 Dec</span></div></div>`;
}
/* A page on which a pencil has just written the number of changes. The number is bold and stands free */
const DIGITS = [' nnn nn nnnn nnnn nnnn nnnn nn nnn ', '  nn  nnn   nn   nn   nn   nn  nnnn', ' nnn nn nn   nn  nn  nn  nn   nnnnn', ' nnn nn nn   nn  nn    nnnn nn nnn ', '   nn  nnn n nnn  nnnnnnn   nn   nn', 'nnnnnnn   nnnn    nn   nnnn nn nnn ', ' nnn nn   nnnn nn nnnn nnnn nn nnn ', 'nnnnn   nn   nn  nn   nn  nn   nn  ', ' nnn nn nnnn nn nnn nn nnnn nn nnn ', ' nnn nn nnnn nn nnnn   nnnn nn nnn '];
const PAGE = ['', '', '.bbbbbbbb', '.bwwwwwwbk', '.bwwwwwwbkk', ...Array(8).fill('.bwwwwwwwwek'), '.bwwwwwwwwek', '.kkkkkkkkkkk', ''].map(r => r.padEnd(16, '.'));
const PENCIL = ['.....##.', '....#rR#', '...#lyR#', '..#lyY#.', '.#lyY#..', '.#tY#...', '.#t#....', '.##.....'];
function count(n) {
  const a = PAGE.map(r => [...r]), put = (art, x, y) => art.forEach((r, j) => [...r].forEach((c, i) => { if (INKS[c]) a[y + j][x + i] = c; }));
  put(DIGITS[Math.min(n, 9)].match(/.{5}/g), 3, 5); put(PENCIL, 7, 7); return `<i class="ic" style="width:16px;height:16px">${px(a.map(r => r.join('')), 16)}</i>`;
}
/* The tail is a triangle on whole pixels, open at the top where it meets the balloon */
const TAIL = `<svg width="14" height="14" viewBox="0 0 14 14" shape-rendering="crispEdges"><path d="${Array.from({ length: 13 }, (_, i) => `M${i + 1} ${i}h${13 - i}v1h${i - 13}z`).join('')}" fill="#FFFFE1"/><path d="${Array.from({ length: 13 }, (_, i) => `M${i} ${i}h1v1h-1zM13 ${i}h1v1h-1z`).join('')}M13 13h1v1h-1z"/></svg>`;
const balloon = n => `<div class="balloon" data-do="launch:changes">${icon('info')}<div><b>${n === 1 ? '1 change is' : n + ' changes are'} not committed</b><span>Click here to look at ${n === 1 ? 'it' : 'them'}, then commit and push.</span></div>${TAIL}</div>`;
const desk = () => [['computer', 'Doma', 'launch:about'], ['home', 'Home', 'go:~'], ['projects', 'Projects', 'go:~/Projects'], ['trash', 'Trash', 'nothing']].map(([i, t, go], k) => `<div class="desk" style="left:4px;top:${12 + k * 75}px" data-twice="${go}">${icon(i, 32)}<span class="lbl">${t}</span></div>`).join('');

/* ---------- Drawing it all, and what needs measuring ---------- */
function draw() {
  const l = shown(), f = front(), sc = $$('[data-scroll] > .view').map(v => v.scrollTop), s = $('#screen');
  s.innerHTML = S.signin ? frame(f, true) : (S.plain ? '' : desk()) + l.map(q => frame(q, q === f)).join('') + bar() + (S.balloon && pending().length ? balloon(pending().length) : '') + menus();
  $$('[data-scroll]', s).forEach((e, i) => { const v = $('.view', e); v.scrollTop = sc.length === $$('[data-scroll]').length ? sc[i] : 0; thumb(e); });
  const b = $('.balloon', s), t = $('.count', s); if (b && t) { const x = Math.round(t.getBoundingClientRect().left - s.getBoundingClientRect().left) + 8, y = H - BAR - 10; b.style.right = '6px'; b.style.top = y - b.offsetHeight + 'px'; const a = $(':scope > svg', b); a.style.left = x - b.offsetLeft - 14 + 'px'; a.style.top = b.offsetHeight - 2 + 'px'; }
  const r = $('.naming', s); if (r && document.activeElement !== r) { r.focus(); r.setSelectionRange(0, (r.value.lastIndexOf('.') + 1 || r.value.length + 1) - 1); }
  const m = $('[data-menu]', s), u = $('[data-submenu]', s); if (m && S.menu.items !== 'main') { m.style.left = Math.min(S.menu.x, W - m.offsetWidth - 2) + 'px'; if (S.menu.y + m.offsetHeight > H - 2) m.style.top = Math.max(2, (S.menu.above ?? S.menu.y) - m.offsetHeight) + 'px'; }
  if (u) { const r = $$('.mi', m)[S.menu.items === 'main' ? S.menu.sub : S.menu.items.filter((q, i) => q !== '-' && i < S.menu.sub).length].getBoundingClientRect(), o = s.getBoundingClientRect(); u.style.left = r.right - o.left + 'px'; u.style.top = Math.min(r.top - o.top - 3, H - 2 - u.offsetHeight) + 'px'; }
}
function thumb(e) {
  const v = $('.view', e), b = $('.vbar', e), t = $('.thumb', e), room = b.clientHeight - 32, all = v.scrollHeight, k = v.clientHeight / all; b.classList.toggle('full', k >= 1); if (e.dataset.auto != null) b.style.display = k >= 1 ? 'none' : '';
  const h = Math.max(12, Math.round(room * k)); t.style.height = h + 'px'; t.style.top = 16 + (k >= 1 ? 0 : Math.round((room - h) * v.scrollTop / (all - v.clientHeight))) + 'px';
}

/* ---------- What a click does ---------- */
const DO = {
  nothing() { }, main() { S.menu = S.menu ? null : { items: 'main' }; }, desktop() { const l = shown(); l.length ? l.forEach(f => f.min = 1) : S.frames.forEach(f => f.min = 0); }, min(n) { frameOf(n).min = 1; }, max(n) { const f = frameOf(n); f.max = !f.max; f.min = 0; },
  close(n) { S.frames.splice(S.frames.indexOf(frameOf(n)), 1); }, show(n) { const f = frameOf(n); if (f === front()) f.min = 1; else { f.min = 0; raise(f); } },
  launch(t) { if (t === 'changes') S.balloon = 0; const f = S.frames.filter(q => q.type === t).pop(); if (f) { f.min = 0; return raise(f); } if (WIN[t]) { const [w, h] = WIN[t].size; open(110 + 24 * (S.n % 6), 60 + 24 * (S.n % 6), w, h, t); } }
};
const raise = f => { S.frames.splice(S.frames.indexOf(f), 1); S.frames.push(f); };
let drag = null, dirty = 0;
addEventListener('pointerdown', e => {
  if (e.button || !e.target.closest) return; const w = e.target.closest('.win'), f = w && frameOf(w.dataset.win);
  if (f && e.target.closest('.title') && !e.target.closest('.tbs') && !f.max) drag = { f, w, x: e.clientX - f.x, y: e.clientY - f.y };
  if (f && f !== front()) { raise(f); w.style.zIndex = 600; $$('.win').forEach(q => q.classList.toggle('front', q === w)); dirty = 1; }
  const v = e.target.closest('.vbar'); if (v) { const s = v.parentNode, i = e.target.closest('i'), y = e.offsetY, t = $('.thumb', v); if (i && i.className === 'thumb') drag = { bar: s, y: e.clientY, from: $('.view', s).scrollTop }; else { $('.view', s).scrollTop += i ? (i.className === 'up' ? -36 : 36) : (y < t.offsetTop ? -1 : 1) * $('.view', s).clientHeight * .9; thumb(s); } }
  if (S.naming && !e.target.closest('.naming')) { named(1); dirty = 1; }
  if (S.menu && !e.target.closest('.menu') && !e.target.closest('[data-bar], .start')) { S.menu = null; dirty = 1; $$('.menu').forEach(m => m.remove()); }
});
addEventListener('pointermove', e => {
  if (!drag) return; if (drag.bar) { const v = $('.view', drag.bar), b = $('.vbar', drag.bar); v.scrollTop = drag.from + (e.clientY - drag.y) * v.scrollHeight / (b.clientHeight - 32); return thumb(drag.bar); }
  drag.f.x = e.clientX - drag.x; drag.f.y = Math.max(0, Math.min(H - BAR - 20, e.clientY - drag.y)); drag.w.style.left = drag.f.x + 'px'; drag.w.style.top = drag.f.y + 'px';
});
addEventListener('pointerup', () => { drag = null; });
addEventListener('click', e => {
  const t = e.target; if (t.matches('input, textarea')) return; const w = t.closest('.win'), f = w && frameOf(w.dataset.win), b = t.closest('[data-bar]'), s = t.closest('[data-sub]'), d = t.closest('[data-do]');
  if (!b && !s && !d && !dirty && !t.closest('.menu')) return;
  dirty = 0;
  if (b) { const [n, name] = b.dataset.bar.split(':'), r = b.getBoundingClientRect(); S.menu && S.menu.from === n + name ? S.menu = null : openMenu(MENU.of(frameOf(n), name), r.left, r.bottom, { from: n + name }); }
  else if (s) S.menu.sub = +s.dataset.sub;
  else { if (t.closest('.menu')) S.menu = null; if (d) { const [k, ...a] = d.dataset.do.split(':'); DO[k] && DO[k](a.join(':'), d, f); } }
  draw();
});
addEventListener('dblclick', e => { const d = e.target.closest('[data-twice]'); if (d) { const [k, ...a] = d.dataset.twice.split(':'), w = d.closest('.win'); DO[k](a.join(':'), d, w && frameOf(w.dataset.win)); draw(); } });
addEventListener('pointerover', e => { const s = e.target.closest && e.target.closest('.menu .mi'); if (!s || !S.menu || s.closest('[data-submenu]')) return; const i = s.dataset.sub == null ? null : +s.dataset.sub; if (i !== null && S.menu.sub !== i) { S.menu.sub = i; S.menu.subhot = null; draw(); } });
addEventListener('keydown', e => {
  const f = front(), d = f && f.type === 'explorer' && f.d; if (S.naming) { if (e.key === 'Enter' || e.key === 'Escape') { named(e.key === 'Enter'); draw(); } return; } if (!d || e.target.matches('input')) return;
  const k = { F2: 'rename', Enter: e.altKey ? 'props' : 'go', Backspace: 'up' }[e.key]; if (!k || k !== 'up' && !d.sel) return; e.preventDefault(); DO[k](d.sel, null, f); draw();
});
addEventListener('contextmenu', e => { e.preventDefault(); const q = e.target.closest('.title, .wbtn'); if (q) { const f = frameOf(q.dataset.button || q.closest('.win').dataset.win); if (!WIN[f.type].dialog) { openMenu(MENU.system(f), e.clientX, e.clientY); draw(); } return; } const i = e.target.closest('[data-item]'); if (!i) return; const f = frameOf(i.closest('.win').dataset.win); raise(f); f.d.sel = i.dataset.item; openMenu(MENU.item(f.d), e.clientX, e.clientY); draw(); });
addEventListener('wheel', e => { const s = e.target.closest && e.target.closest('[data-scroll]'); if (s) { $('.view', s).scrollTop += e.deltaY; thumb(s); } });
addEventListener('input', e => { const k = e.target.dataset.in; if (k) { const f = frameOf(e.target.closest('.win').dataset.win); f.d[k] = e.target.value; WIN[f.type].typed && WIN[f.type].typed(e.target); } });
