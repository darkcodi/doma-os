/* Windows, stacks, workspaces, menus, scroll bars. */
const $ = (s, r = document) => r.querySelector(s), $$ = (s, r = document) => [...r.querySelectorAll(s)];
const stage = $('#stage'), layer = $('#layer');
const WM = { wins: {}, groups: [], ws: 0, n: 0 };
const APP = {}, ACT = {};
const topGroup = () => [...WM.groups].reverse().find(g => g.ws === WM.ws && !g.min);
const inPreview = () => { const g = topGroup(); return !!g && !WM.out && WM.wins[g.active].app === 'preview'; };
const front = () => { const g = topGroup(); return g && WM.out && WM.wins[g.active].app === 'preview' ? undefined : g; };   // WM.out: you left the preview, it has no focus
const groupOf = id => WM.groups.find(g => g.tabs.includes(id));
const frontWin = () => { const g = front(); return g && WM.wins[g.active]; };
const deskW = () => innerWidth, deskH = () => innerHeight;

function openWin(app, o = {}) {
  const def = APP[app], id = o.id || app;
  if (WM.wins[id]) { if (o.data) Object.assign(WM.wins[id].data, o.data); raise(id); return WM.wins[id]; }
  const w = WM.wins[id] = { id, app, data: o.data || {}, el: null };
  const sz = typeof def.size === 'function' ? def.size(w) : def.size, W = Math.min(o.w || sz[0], deskW() - 20), H = Math.min(o.h || sz[1], deskH() - 60), off = (WM.n++ % 6) * 24;
  let x = o.x ?? (def.dialog ? Math.round((deskW() - W) / 2) : Math.min(90 + off, deskW() - W - 180)), y = o.y ?? (def.dialog ? Math.round((deskH() - H) * .4) : 70 + off);
  x = Math.max(4, Math.min(x, deskW() - W - 4)); y = Math.max(26, Math.min(y, deskH() - H - 8));
  if (o.stackOn && groupOf(o.stackOn)) { const g = groupOf(o.stackOn); g.tabs.push(id); if (!o.behind) g.active = id; }
  else WM.groups.push({ gid: 'g' + (++WM.n) + id, x, y, w: W, h: H, tabs: [id], active: id, ws: WM.ws, min: false, off: 0, dialog: def.dialog });
  WM.out = false; render(); if (def.opened) def.opened(w); return w;
}
function closeWin(id) {
  const g = groupOf(id); if (!g) return; const w = WM.wins[id], def = APP[w.app]; if (def.closing && def.closing(w) === false) return;
  if (def.place) def.place(w, g); w.el && w.el.remove(); delete WM.wins[id];
  const i = g.tabs.indexOf(id); g.tabs.splice(i, 1);
  if (!g.tabs.length) { WM.groups.splice(WM.groups.indexOf(g), 1); g.el && g.el.remove(); } else if (g.active === id) g.active = g.tabs[Math.max(0, i - 1)];
  render();
}
function raise(id, noRender) {
  const g = groupOf(id); if (!g) return; WM.out = false; g.active = id; g.min = false; if (g.ws !== WM.ws) WM.ws = g.ws;
  WM.groups.splice(WM.groups.indexOf(g), 1); WM.groups.push(g);
  const dl = WM.groups.filter(q => q.dialog && q.ws === g.ws && q !== g); if (!g.dialog) dl.forEach(d => { WM.groups.splice(WM.groups.indexOf(d), 1); WM.groups.push(d); });
  if (!noRender) render();
}
const closeTop = pred => { const g = [...WM.groups].reverse().find(q => q.ws === WM.ws && !q.min && pred(q)); if (g) { closeWin(g.active); return true; } };

/* ---------- drawing ---------- */
function layout(g) { Object.assign(g.el.style, { left: g.x + 'px', top: g.y + 'px', width: g.w + 'px', height: g.h + 'px' }); $('.tabs', g.el).style.left = (g.off || 0) + 'px'; }
function render() {
  const f = front();
  WM.groups.forEach((g, i) => {
    if (!g.el) { g.el = document.createElement('div'); g.el.innerHTML = '<div class="tabs"></div>'; stage.appendChild(g.el); g.el._g = g; }
    g.el.className = 'group' + (g === f ? ' front' : '') + (g.min || g.ws !== WM.ws ? ' hidden' : ''); g.el.style.zIndex = 10 + i; layout(g);
    const t = g.tabs.map(id => { const w = WM.wins[id], d = APP[w.app]; return `<div class="tab${id === g.active ? ' top' : ''}${d.loose && d.loose(w) ? ' loose' : ''}" data-id="window.${id}.tab" data-win="${id}" role="tab"><div class="bx" data-id="window.${id}.close" data-do="close:${id}" title="Close" role="button" aria-label="Close"></div><div class="t">${esc(d.title(w))}</div>${d.dialog ? '' : `<div class="zm" data-id="window.${id}.zoom" data-do="zoom:${id}" title="Zoom" role="button" aria-label="Zoom"></div>`}</div>`; }).join('');
    const tb = $('.tabs', g.el); swap(tb, t);
    g.tabs.forEach(id => {
      const w = WM.wins[id], d = APP[w.app];
      if (!w.el) { w.el = document.createElement('div'); w.el.dataset.id = 'window.' + id; w.el.setAttribute('role', 'dialog'); w.el.innerHTML = (d.frame ? d.frame(w) : '') + `<div class="inner"></div>` + (d.dialog ? '' : '<div class="rz e"></div><div class="rz s"></div><div class="rz se"></div>'); }
      if (w.el.parentNode !== g.el) g.el.appendChild(w.el);
      w.el.className = 'frame' + (d.cls ? ' ' + d.cls : '') + (id === g.active ? ' shown' : '');
      paint(w);
    });
  });
  drawDeskbar(); syncBars();
}
function paint(w) {
  const d = APP[w.app], mb = d.menus ? `<div class="menubar">${d.menus(w).map((m, i) => `<div data-menu="${w.id}:${i}" data-id="${w.app}.menu.${m[0].toLowerCase()}">${m[0]}</div>`).join('')}</div>` : '';
  swap($('.inner', w.el), mb + d.html(w));
}
/* redraw by patching, so that a redraw never loses the caret, a scroll position or half a click */
function swap(el, h) { if (el._h === h) return; el._h = h; const t = document.createElement('template'); t.innerHTML = h; patch(el, t.content); }
function patch(a, b) {
  let x = a.firstChild, y = b.firstChild;
  while (y) {
    const ny = y.nextSibling;
    if (!x) a.appendChild(y);
    else {
      const nx = x.nextSibling;
      if (x.nodeName !== y.nodeName || (x.nodeType === 1 && (x.dataset && x.dataset.key) !== (y.dataset && y.dataset.key))) a.replaceChild(y, x);
      else if (x.nodeType !== 1) { if (x.nodeValue !== y.nodeValue) x.nodeValue = y.nodeValue; }
      else if (x.nodeName === 'svg') { if (!x.isEqualNode(y)) a.replaceChild(y, x); }
      else if (!x.classList.contains('sb') && !(x.classList.contains('edit') && y.classList.contains('edit'))) {
        for (const t of [...x.attributes]) if (!y.hasAttribute(t.name) && t.name !== 'data-story-pick') x.removeAttribute(t.name);
        for (const t of y.attributes) if (x.getAttribute(t.name) !== t.value) x.setAttribute(t.name, t.value);
        if (x.nodeName === 'INPUT') { const v = y.getAttribute('value') || ''; if (x.value !== v) x.value = v; } else patch(x, y);
      }
      x = nx;
    }
    y = ny;
  }
  while (x) { const nx = x.nextSibling; a.removeChild(x); x = nx; }
}

/* ---------- controls as strings ---------- */
const scroll = (key, html, cls = '', st = '', inner = '') => `<div class="scroll ${cls}" data-key="${key}" style="${st}"><div class="sv ${inner}">${html}</div><div class="sb"><div class="a up"></div><div class="trk"><div class="th"></div></div><div class="a dn"></div></div></div>`;
const btn = (id, label, act, o = {}) => `<button class="btn${o.def ? ' def' : ''}${o.sm ? ' sm' : ''}${o.on ? ' on' : ''}" data-id="${id}" data-do="${act}" ${o.dis ? 'disabled' : ''} ${o.st ? `style="${o.st}"` : ''}>${label}</button>`;
const chk = (id, label, on, act, o = {}) => `<div class="ck-row${o.dis ? ' dis' : ''}" role="checkbox" tabindex="0" aria-checked="${!!on}" data-id="${id}" data-do="${o.dis ? '' : act}"><span class="xb"></span><span class="grow">${label}</span></div>`;
const rad = (id, label, on, act) => `<div class="ck-row" role="radio" tabindex="0" aria-checked="${!!on}" data-id="${id}" data-do="${act}"><span class="rb"></span><span class="grow">${label}</span></div>`;
const fld = (id, val, ph = '', o = {}) => `<input class="fld ${o.cls || ''}" data-id="${id}" data-in="${o.act || id}" value="${esc(val)}" placeholder="${esc(ph)}" type="${o.type || 'text'}" spellcheck="false" autocomplete="off" ${o.st ? `style="${o.st}"` : ''}>`;
const mf = (id, label, act, st = '') => `<button class="mf" data-id="${id}" data-do="${act}" style="${st}">${label}</button>`;
const bar = p => `<div class="bar" role="progressbar"><i style="width:${p}%"></i></div>`;
const K = s => s.split('+').map(k => `<kbd>${k}</kbd>`).join('');

/* ---------- scroll bars ---------- */
function syncBar(s) {
  const v = $('.sv', s), b = $('.sb', s), t = $('.trk', b), h = $('.th', b); if (!v || !v.offsetParent) return; const full = v.scrollHeight, see = v.clientHeight;
  b.classList.toggle('none', full <= see + 1); if (full <= see + 1) return; const T = t.clientHeight, H = Math.max(18, T * see / full); h.style.height = H + 'px'; h.style.top = (T - H) * v.scrollTop / (full - see) + 'px';
}
const syncBars = () => $$('.scroll').forEach(syncBar);
document.addEventListener('scroll', e => { const s = e.target.closest && e.target.closest('.scroll'); if (s) syncBar(s); }, true);

/* ---------- pointer ---------- */
const track = (e, move, up) => { const m = ev => move(ev, ev.clientX - e.clientX, ev.clientY - e.clientY), u = ev => { removeEventListener('pointermove', m); removeEventListener('pointerup', u); removeEventListener('pointercancel', u); up && up(ev, ev.clientX - e.clientX, ev.clientY - e.clientY); }; addEventListener('pointermove', m); addEventListener('pointerup', u); addEventListener('pointercancel', u); };
stage.addEventListener('pointerdown', e => {
  const ge = e.target.closest('.group:not(.fake)'); if (!ge) return; let g = ge._g; const tab = e.target.closest('.group:not(.fake) > .tabs > .tab');
  if (!tab) { if (g !== front()) raise(g.active); }
  const rz = e.target.closest('.rz');
  if (rz && e.button === 0) { const w0 = g.w, h0 = g.h, c = rz.classList; e.preventDefault(); return track(e, (ev, dx, dy) => { if (!c.contains('s')) g.w = Math.max(220, w0 + dx); if (!c.contains('e')) g.h = Math.max(120, h0 + dy); layout(g); syncBars(); }); }
  if (tab && e.button === 0 && !e.target.closest('[data-do]')) {
    const id = tab.dataset.win, wasTop = g.active === id; let out = false, target = null; const sx = g.x, sy = g.y, off0 = g.off || 0; if (wasTop && g !== front()) raise(id); e.preventDefault(); document.activeElement && document.activeElement.blur();
    if (!wasTop) raise(id);
    let moved = false;
    return track(e, (ev, dx, dy) => {
      if (!moved && Math.abs(dx) + Math.abs(dy) < 4) return;
      if (ev.shiftKey && !moved || g._slide) { g._slide = true; moved = true; g.off = Math.max(0, Math.min(g.w - $('.tabs', g.el).offsetWidth, off0 + dx)); return layout(g); }
      if (!moved && !wasTop && g.tabs.length > 1) {           // pull a tab that was not in front out of its stack
        g.tabs.splice(g.tabs.indexOf(id), 1); g.active = g.tabs[0]; const n = { gid: 'g' + (++WM.n), x: g.x + 12, y: g.y + 12, w: g.w, h: g.h, tabs: [id], active: id, ws: WM.ws, min: false, off: 0 }; WM.groups.push(n); g = n; out = true; render();
      }
      moved = true; g.x = Math.max(60 - g.w, Math.min(deskW() - 40, sx + dx)); g.y = Math.max(20, Math.min(deskH() - 12, sy + dy)); layout(g);
      const over = APP[WM.wins[g.active].app].dialog ? null : $$('.tab[data-win]').find(t => { const q = t.closest('.group'); if (!q || q._g === g || q._g.dialog || q.classList.contains('hidden') || q.closest('#cover')) return false; const r = t.getBoundingClientRect(); return ev.clientX >= r.left && ev.clientX <= r.right && ev.clientY >= r.top && ev.clientY <= r.bottom + 2; });
      const tg = over && over.closest('.group')._g; if (tg !== target) { target && target.el.classList.remove('target'); target = tg || null; target && target.el.classList.add('target'); }
    }, () => { g._slide = false; if (target) { target.el.classList.remove('target'); target.tabs.push(...g.tabs); target.active = g.active; WM.groups.splice(WM.groups.indexOf(g), 1); g.tabs.forEach(t => target.el.appendChild(WM.wins[t].el)); g.el.remove(); raise(target.active); } });
  }
});
stage.addEventListener('dblclick', e => { const t = e.target.closest('.tab[data-win]'); if (t && !e.target.closest('[data-do]')) { const g = groupOf(t.dataset.win); g.min = true; render(); } });
ACT.close = id => closeWin(id);
ACT.zoom = id => { const g = groupOf(id); if (g.was) { Object.assign(g, g.was); g.was = null; } else { g.was = { x: g.x, y: g.y, w: g.w, h: g.h }; g.x = 8; g.y = 28; g.w = deskW() - 164 - 18; g.h = deskH() - 38; } raise(id); };
document.addEventListener('pointerdown', e => {          // scroll bars and sliders
  const sb = e.target.closest('.sb'); if (sb) { e.preventDefault(); const v = $('.sv', sb.parentNode), a = e.target.closest('.a'), h = e.target.closest('.th'); if (a) { v.scrollTop += a.classList.contains('dn') ? 40 : -40; const t = setInterval(() => v.scrollTop += a.classList.contains('dn') ? 14 : -14, 50); track(e, () => { }, () => clearInterval(t)); } else if (h) { const s0 = v.scrollTop, T = h.parentNode.clientHeight - h.offsetHeight; track(e, (_, dx, dy) => v.scrollTop = s0 + dy * (v.scrollHeight - v.clientHeight) / T); } else if (e.target.closest('.trk')) v.scrollTop += (e.offsetY > $('.th', sb).offsetTop ? 1 : -1) * v.clientHeight * .9; return; }
  const sl = e.target.closest('.slider'); if (sl) { const r = sl.getBoundingClientRect(), f = ev => { const p = Math.max(0, Math.min(100, Math.round((ev.clientX - r.left) / r.width * 100))); sl.style.setProperty('--v', p + '%'); ACT.slide && ACT.slide(sl.dataset.key, p); }; f(e); track(e, f); }
});

/* ---------- menus ---------- */
let menuState = null;
function closeMenu() { if (!menuState) return false; menuState.el.remove(); menuState.off && menuState.off(); menuState = null; return true; }
function openMenu(items, x, y, o = {}) {
  closeMenu(); const el = document.createElement('div'); el.className = 'menu' + (o.icons ? ' icons' : ''); el.dataset.id = o.id || 'menu'; el.setAttribute('role', 'menu');
  el.innerHTML = items.map((m, i) => m === '-' ? '<div class="ms"></div>' : m.head ? `<div class="mh">${m.head}</div>` : m.html ? m.html : `<div class="mi${m.off ? ' off' : ''}" role="menuitem" data-mi="${i}" ${m.id ? `data-id="${m.id}"` : ''} ${m.set ? `data-set="${m.set}"` : ''} ${m.off ? 'aria-disabled="true"' : ''}>${o.icons || o.plain ? '' : `<span class="ck">${m.on ? glyph('check', 13) : ''}</span>`}${m.icon ? icon(m.icon, o.icons ? 20 : 16) : ''}<span>${m.t}</span>${m.k ? `<span class="k">${K(m.k)}</span>` : ''}</div>`).join('');
  layer.appendChild(el); if (o.w) el.style.minWidth = o.w + 'px'; const r = el.getBoundingClientRect(); el.style.left = Math.max(2, Math.min(o.right ? x - r.width : x, innerWidth - r.width - 2)) + 'px'; el.style.top = Math.max(2, (y + r.height > innerHeight - 2 ? Math.max(2, (o.up ?? y) - r.height) : y)) + 'px';
  const hot = i => { $$('.mi', el).forEach(q => q.classList.toggle('hot', q.dataset.mi == i)); menuState.i = i; };
  el.addEventListener('pointermove', e => { const q = e.target.closest('.mi'); hot(q ? q.dataset.mi : -1); });
  el.addEventListener('pointerleave', () => menuState && hot(-1));
  el.addEventListener('click', e => { const q = e.target.closest('.mi'); if (!q) return; const m = items[q.dataset.mi]; if (m.off) return; closeMenu(); m.do && m.do(); });
  menuState = { el, items, i: -1, off: o.off, hot, bar: o.bar }; return el;
}
const menuKey = e => { const it = menuState.items, act = it.map((m, i) => m !== '-' && !m.head && !m.html && !m.off ? i : -1).filter(i => i >= 0); let p = act.indexOf(+menuState.i); if (e.key === 'ArrowDown') menuState.hot(act[(p + 1) % act.length]); else if (e.key === 'ArrowUp') menuState.hot(act[(p - 1 + act.length) % act.length]); else if (e.key === 'Enter' && p >= 0) { const m = it[act[p]]; closeMenu(); m.do && m.do(); } else return; e.preventDefault(); };
function openBar(el) { const [id, i] = el.dataset.menu.split(':'), w = WM.wins[id], r = el.getBoundingClientRect(); openMenu(APP[w.app].menus(w)[i][1], r.left, r.bottom, { bar: id, off: () => el.classList.remove('open') }); el.classList.add('open'); }
document.addEventListener('pointerdown', e => { if (e.target.closest('.menu')) return; const mb = e.target.closest('[data-menu]'), was = menuState && mb && mb.classList.contains('open'); if (menuState && !(menuState.anchor && menuState.anchor.contains(e.target))) closeMenu(); if (mb && !was && e.button === 0) openBar(mb); }, true);
document.addEventListener('pointerover', e => { const mb = e.target.closest && e.target.closest('[data-menu]'); if (mb && menuState && menuState.bar && !mb.classList.contains('open')) openBar(mb); });

/* ---------- actions ---------- */
function run(el, e) { const s = el.dataset.do; if (!s) return; const i = s.indexOf(':'), n = i < 0 ? s : s.slice(0, i), a = i < 0 ? '' : s.slice(i + 1), we = el.closest('.frame'), w = we && WM.wins[(we.dataset.id || '').slice(7)]; ACT[n] ? ACT[n](a, el, e, w) : console.warn('no action', n); }
document.addEventListener('click', e => { const el = e.target.closest('[data-do]'); if (el && !el.disabled) run(el, e); });
document.addEventListener('input', e => { const n = e.target.dataset && e.target.dataset.in; if (n && INPUT[n]) INPUT[n](e.target.value, e.target); });
const INPUT = {};
addEventListener('resize', () => { WM.groups.forEach(g => { g.w = Math.min(g.w, innerWidth - 16); g.x = Math.min(g.x, innerWidth - 80); g.y = Math.min(g.y, innerHeight - 40); }); render(); });
