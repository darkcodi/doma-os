/* Deskbar, Search, keys, sign in, scenes. */
const launch = a => { if (a === 'files') return openFolder('~'); if (a === 'blender' || a === 'firefox') return openWin(a); if (APP[a]) return openWin(a); if (APPS[a]) ask({ icon: a, title: appName(a), text: `<b>${appName(a)} would open here.</b>`, more: 'This picture of Doma only has windows for Firefox and Blender.', btns: [['OK', 0, 1]] }); };
Object.assign(ACT, { launch, open: a => openWin(a), folder: p => openFolder(p) });
const DATE = ['Thu 24 Dec', '14:05'];

/* ---------- Deskbar ---------- */
function drawDeskbar() {
  const f = frontWin(), n = pend().length, bs = Object.values(S.build), bz = bs.find(b => b.st === 'building'), ok = bs.find(b => b.st === 'built'), order = [], by = {};
  WM.groups.slice().sort((a, b) => parseInt(a.gid.slice(1)) - parseInt(b.gid.slice(1))).filter(g => !g.dialog).forEach(g => g.tabs.forEach(id => { const w = WM.wins[id], k = APP[w.app].name; if (!by[k]) { by[k] = []; order.push(k); } by[k].push([w, g]); }));
  let i = 0; const rows = order.map(k => { const l = by[k], one = l.length === 1; return (one ? '' : `<div class="db-w head">${icon(APP[l[0][0].app].icon, 16)}<span>${k}</span></div>`) + l.map(([w, g]) => { const a = APP[w.app]; return `<div class="db-w${one ? '' : ' sub'}${f === w ? ' front' : ''}${g.min ? ' min' : ''}" data-id="deskbar.window.${i++}" data-do="showWin:${w.id}">${one ? icon(a.icon, 16) : ''}<span class="ell">${esc(a.title(w))}</span></div>`; }).join(''); }).join('');
  const pg = [0, 1, 2, 3].map(k => `<div class="ws${k === WM.ws ? ' on' : ''}" data-id="deskbar.workspace.${k + 1}" data-do="ws:${k}" title="Workspace ${k + 1}">${WM.groups.filter(g => g.ws === k && !g.min).map(g => `<i class="${f && groupOf(f.id) === g ? 'f' : ''}" style="left:${(g.x / innerWidth * 100).toFixed(0)}%;top:${(g.y / innerHeight * 100).toFixed(0)}%;width:${(g.w / innerWidth * 100).toFixed(0)}%;height:${(g.h / innerHeight * 100).toFixed(0)}%"></i>`).join('')}</div>`).join('');
  const T = (id, g, on, t) => `<span class="g${on ? '' : ' off'}" data-id="tray.${id}" data-do="trayG:${id}" title="${t}">${glyph(g)}</span>`;
  const v = S.visit != null, ch = v ? `<div class="s">Looking at</div><div class="ell"><b>${esc(S.versions[S.visit].msg)}</b></div>` : `<div class="l">${n ? `<span class="ct">${n}</span><span>${n === 1 ? 'change' : 'changes'}</span>` : '<span class="soft">No changes</span>'}${S.remote.length ? `<span class="soft" style="margin-left:auto" title="New from thinkpad">+${S.remote.length} new</span>` : ''}</div>` + (bz ? `<div class="s">Building ${bz.n}</div>${bar(bz.p)}` : ok ? `<div class="s"><span class="yes">${ok.n} is built</span></div>` : '');
  swap($('#deskbar'), `<div class="db-menu${menuState && menuState.db ? ' open' : ''}" data-id="deskbar.menu" data-do="dbMenu" role="button">${icon('doma', 20)}<span>Doma</span></div>
    <div class="db-tray">${T('wifi', 'wifi', !S.set.wifiOff, 'Wi-Fi')}${T('bluetooth', 'bt', !S.set.btOff, 'Bluetooth')}${T('volume', 'volume', 1, 'Volume')}${S.light ? T('night-light', E().nightlight !== 'off' ? 'moon' : 'sun', 1, 'Brightness') + T('battery', 'battery', 1, 'Battery') : T('night-light', 'moon', E().nightlight !== 'off', 'Night light')}<span class="db-clock" data-id="deskbar.clock" data-do="clock">${DATE[1]}</span></div>
    <div class="db-ch${v ? ' visit' : ''}" data-id="deskbar.changes" data-pending-count="${n}" data-do="changes" role="button" title="Your changes">${ch}</div><div class="pager">${pg}</div>${rows ? `<div class="db-apps">${rows}</div>` : ''}`);
}
ACT.dbMenu = (a, el) => {
  if (menuState && menuState.db) return closeMenu(); const r = $('#deskbar').getBoundingClientRect(), it = k => ({ t: appName(k), icon: k, id: 'deskbar.menu.' + k, do: () => launch(k) });
  openMenu([it('files'), it('software'), it('settings'), it('history'), it('updates'), it('share'), '-', ...myApps().map(it), it('terminal'), it('editor'), '-', { t: 'About Doma', icon: 'doma', id: 'deskbar.menu.about', do: () => launch('about') }, { t: 'Lock', icon: 'lock', id: 'deskbar.menu.lock', do: () => showCover('lock') }, { t: 'Restart…', icon: 'restart', id: 'deskbar.menu.restart', do: () => restartAsk('Restart') }, { t: 'Shut down…', icon: 'shutdown', id: 'deskbar.menu.shut-down', do: () => restartAsk('Shut down') }], innerWidth - 1, 28, { icons: 1, right: 1, w: 163, off: () => { menuState.db = 0; setTimeout(drawDeskbar); } });
  menuState.db = 1; menuState.anchor = el; drawDeskbar();
};
function restartAsk(what) { const t = kids('~').filter(i => lasting(i.p)[0] === 'temporary').map(i => i.n); if (!t.length) return fade(() => showCover('greeter'), 700); ask({ icon: 'warn', title: what, h: 178, text: '<b>These have new files and will be gone:</b>', more: `${t.join(', ')}<br><br>To keep one, right-click it in Files and choose Keep after reboot.`, btns: [['Show in Files', () => launch('files')], [what, () => fade(() => showCover('greeter'), 700)], ['Cancel', 0, 1]] }); }
ACT.changes = () => { openWin('changes', { x: innerWidth - 164 - 448 - 108, y: 58 }); }; ACT.showWin = id => { const w = WM.wins[id]; if (frontWin() === w) { groupOf(id).min = true; render(); } else raise(id); };
ACT.ws = k => { WM.ws = +k; closeMenu(); render(); };
const level = (k, name, v) => ({ html: `<div style="padding:6px 10px 8px;width:196px"><div style="display:flex"><span class="grow">${name}</span><span class="soft num" id="${k}">${v}%</span></div><div class="slider" data-key="${k}" style="--v:${v}%;margin-top:5px"><i></i></div></div>` });
ACT.trayG = (k, el) => {
  const r = el.getBoundingClientRect(), o = { right: 0 }; if (menuState && menuState.tg === k) return closeMenu();
  if (k === 'wifi') openMenu([{ t: 'Wi-Fi', on: !S.set.wifiOff, do: () => ACT.tgl('wifiOff') }, '-', ...['Atelier', 'Atelier Guests', 'Harbor Cafe'].map(n => ({ t: n, on: !S.set.wifiOff && (S.set.net ?? 'Atelier') === n, do: () => n === (S.set.known ?? 'Atelier') || n === 'Harbor Cafe' ? ACT.netGo(n) : (S.set.netSel = n, ACT.settings('wifi')) })), '-', { t: 'Wi-Fi settings…', do: () => ACT.settings('wifi') }], r.left, r.bottom + 4, o);
  if (k === 'bluetooth') openMenu([{ t: 'Bluetooth', on: !S.set.btOff, do: () => ACT.tgl('btOff') }, '-', ...S.bt.map((d, i) => ({ t: d[1], on: d[2], do: () => { S.set.bt = i; ACT.btDo(''); } })), '-', { t: 'Bluetooth settings…', do: () => ACT.settings('bluetooth') }], r.left, r.bottom + 4, o);
  if (k === 'battery') openMenu([{ head: '82%, 3:10 hours left' }], r.left, r.bottom + 4, o);
  if (k === 'night-light') openMenu([...(S.light ? [level('light', 'Brightness', S.light), '-', { head: 'Night light' }] : []), ...['off', 'warm', 'warmer'].map(n => ({ t: NIGHT[n], on: E().nightlight === n, do: () => setKey('nightlight', n) })), '-', { t: 'Display settings…', do: () => ACT.settings('displays') }], r.left, r.bottom + 4, o);
  if (k === 'volume') openMenu([level('vol', 'Volume', S.vol), '-', { t: 'Studio speaker', on: 1 }, { t: 'Built-in sound' }], r.left, r.bottom + 4, o);
  menuState.tg = k; menuState.anchor = el;
};
ACT.slide = (k, p) => { if (k === 'light') p = Math.max(5, p); S[k] = p; const v = $('#' + k); if (v) v.textContent = p + '%'; };
ACT.clock = (a, el) => { if (menuState && menuState.tg === 'c') return closeMenu(); const r = el.getBoundingClientRect(); let d = '<div style="display:grid;grid-template-columns:repeat(7,24px);text-align:center;row-gap:2px">' + 'MTWTFSS'.split('').map(x => `<span class="soft">${x}</span>`).join('') + '<span></span>'; for (let i = 1; i < 32; i++) d += `<span class="num" style="line-height:20px;${i === 24 ? 'background:var(--select);color:#fff' : ''}">${i}</span>`; openMenu([{ html: `<div style="padding:8px 10px 10px"><b>Thursday, 24 December 2026</b><div style="height:8px"></div>${d}</div></div>` }], r.right, r.bottom + 4, { right: 1 }); menuState.tg = 'c'; menuState.anchor = el; };

/* ---------- Search ---------- */
const PREFS = [['Bluetooth', 'bluetooth', ''], ['Wi-Fi', 'wifi', ''], ['Displays', 'displays', ''], ['Night light', 'displays', 'Displays'], ['Wallpaper', 'appearance', 'Appearance'], ['Shortcuts', 'shortcuts', ''], ['Services', 'services', ''], ['Printing', 'services', 'Services'], ['Storage', 'storage', ''], ['Computers', 'computers', ''], ['Get changes by itself', 'computers', 'Computers'], ['Git', 'git', ''], ['Enable sign-in from other computers', 'services', 'Services'], ['Temporary files stay', 'storage', 'Storage']];
function results(q) {
  const t = q.trim().toLowerCase(), o = []; if (!t) { [...myApps(), 'files', 'terminal', 'software', 'settings'].slice(0, 6).forEach(a => o.push([a, appName(a), '', 'App', () => launch(a)])); return o; }
  if (/^[\d\s.,+\-*/()x×÷^%]+$/.test(t) && /[+\-*/x×÷^]/.test(t)) try { const v = Function('"use strict";return (' + t.replace(/[x×]/g, '*').replace(/÷/g, '/').replace(/,/g, '.').replace(/\^/g, '**') + ')')(); if (isFinite(v)) o.push(['sum', String(+v.toFixed(8)), q.trim() + ' =', 'Copy', () => copyText(String(+v.toFixed(8)))]); } catch (_) { }
  const hit = s => { s = s.toLowerCase(); return s.startsWith(t) ? 2 : s.split(/[\s.\-/]+/).some(w => w.startsWith(t)) ? 1 : 0; }, add = (r, x) => { const h = hit(x[1]); if (h) o.push([...x, r + h * .1]); };
  [...myApps(), ...Object.keys(SYS)].forEach(a => add(9, [a, appName(a), '', 'App', () => launch(a)]));
  Object.values(WM.wins).filter(w => !APP[w.app].dialog).forEach(w => { const d = APP[w.app]; if (hit(d.title(w)) || hit(d.name)) o.push([d.icon, d.title(w), d.name === d.title(w) ? '' : d.name, 'Open window', () => raise(w.id), 8]); });
  PREFS.forEach(p => add(7, [p[1], p[0], 'Settings' + (p[2] ? ', ' + p[2] : ''), 'Setting', () => ACT.settings(p[1])]));
  Object.keys(FS).forEach(d => kids(d).forEach(i => add(6, [i.k, i.n, d === '~' ? 'Home' : d.slice(2), i.k === 'folder' ? 'Folder' : 'File', () => openItem(i.p), lasting(i.p)[0] === 'temporary'])));
  const fw = S.before && WM.wins[S.before]; if (fw && APP[fw.app].menus) APP[fw.app].menus(fw).forEach(m => m[1].forEach(x => { if (x.t && !x.off) add(5, [APP[fw.app].icon, x.t.replace('…', ''), `${APP[fw.app].name}, ${m[0]}`, 'Command', () => x.do && x.do()]); }));
  Object.keys(APPS).filter(a => !E()['app:' + a]).forEach(a => add(3, [a, appName(a), 'not installed', 'In Software', () => { S.soft.sel = a; S.soft.q = appName(a); openWin('software'); render(); }]));
  return o.sort((a, b) => (b[b.length - 1] || 0) - (a[a.length - 1] || 0)).slice(0, 9);
}
let sr = null;
function openSearch(q = '') { closeMenu(); if (!sr) { sr = { i: 0 }; const w = frontWin(); S.before = w && w.id; const d = document.createElement('div'); d.id = 'search'; d.dataset.id = 'search'; layer.appendChild(d); sr.el = d; } sr.q = q; drawSearch(); const f = $('input', sr.el); f.focus(); f.setSelectionRange(q.length, q.length); }
function closeSearch() { if (!sr) return false; sr.el.remove(); sr = null; return true; }
function drawSearch() {
  const l = sr.l = results(sr.q); sr.i = Math.max(0, Math.min(sr.i, l.length - 1)); const t = sr.q.trim(), mk = s => { const i = s.toLowerCase().indexOf(t.toLowerCase()); return t && i >= 0 ? esc(s.slice(0, i)) + '<mark>' + esc(s.slice(i, i + t.length)) + '</mark>' + esc(s.slice(i + t.length)) : esc(s); };
  swap(sr.el, `<div class="in"><svg width="18" height="18" viewBox="0 0 18 18" fill="none" stroke="#625d54" stroke-width="2"><circle cx="7.500" cy="7.500" r="5"/><path d="M11.500 11.500l5 5" stroke-width="3"/></svg><input data-id="search.input" data-in="search" value="${esc(sr.q)}" placeholder="Search" spellcheck="false" autocomplete="off"></div><div class="res">${l.map((r, i) => `<div class="r${i === sr.i ? ' hot' : ''}" data-id="search.result.${i}" data-do="pick:${i}">${icon(r[0], 20, r[5] === true)}<span>${r[0] === 'sum' ? `<b style="font-size:15px">${r[1]}</b>` : mk(r[1])}</span><span class="w">${esc(r[2])}</span><span class="kd">${r[3]}</span></div>`).join('') || '<div class="r soft">Nothing found</div>'}</div><div class="hint"><span><kbd>Return</kbd> ${(l[sr.i] || [])[0] === 'sum' ? 'copies' : 'opens'}</span><span><kbd>Esc</kbd> closes</span><span style="margin-left:auto">Apps, windows, commands, settings, files and sums</span></div>`);
}
INPUT.search = v => { sr.q = v; sr.i = 0; drawSearch(); }; ACT.pick = i => { const r = sr.l[i]; closeSearch(); r && r[4](); };
document.addEventListener('pointermove', e => { const r = sr && e.target.closest('#search .r[data-do]'); if (r) { const i = +r.dataset.do.slice(5); if (i !== sr.i) { sr.i = i; drawSearch(); } } });
document.addEventListener('pointerdown', e => { if (sr && !e.target.closest('#search')) closeSearch(); });

/* ---------- keys ---------- */
let alone = false;
document.addEventListener('pointerdown', e => { if (inPreview() && !e.target.closest('.group')) { WM.out = true; render(); } }, true);
const combo = e => { const m = []; if (e.metaKey || e.getModifierState('OS')) m.push('Super'); if (e.ctrlKey) m.push('Ctrl'); if (e.altKey) m.push('Alt'); if (e.shiftKey) m.push('Shift'); if (/^(Meta|OS|Control|Alt|Shift)$/.test(e.key)) return ''; let k = e.code && e.code.startsWith('Key') ? e.code.slice(3) : e.key === ' ' ? 'Space' : e.key === 'Enter' ? 'Return' : e.key.length === 1 ? e.key.toUpperCase() : e.key; return [...m, k].join('+'); };
const covered = () => !!$('#cover');
addEventListener('keydown', e => {
  if (inPreview() && !covered()) { if (e.ctrlKey && e.altKey) { WM.out = true; render(); } e.preventDefault(); return; }
  const typing = document.activeElement && document.activeElement.isContentEditable; const isSuper = e.key === 'Meta' || e.key === 'OS'; if (isSuper) { alone = !e.repeat || alone; e.preventDefault(); return; } alone = false;
  const a = document.activeElement, id = a && a.dataset && a.dataset.id;
  if (id === 'settings.shortcut.keys' && (e.metaKey || e.altKey || (e.ctrlKey && !/^[acvx]$/i.test(e.key)))) { const c = combo(e); if (c) { e.preventDefault(); e.stopPropagation(); S.cut.keys = c; render(); } return; }
  if (covered()) { if (e.key === 'Enter' && a && a.tagName === 'INPUT') { const b = $('#cover .btn.def'); b && b.click(); } return; }
  if (e.ctrlKey && e.code === 'Space') { e.preventDefault(); sr ? closeSearch() : openSearch(); return; }
  if (menuState) { if (e.key === 'Escape') { closeMenu(); e.preventDefault(); return; } return menuKey(e); }
  if (sr) { if (e.key === 'Escape') { closeSearch(); e.preventDefault(); } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { sr.i += e.key === 'ArrowDown' ? 1 : -1; if (sr.i >= sr.l.length) sr.i = 0; if (sr.i < 0) sr.i = sr.l.length - 1; drawSearch(); e.preventDefault(); } else if (e.key === 'Enter') { e.preventDefault(); ACT.pick(sr.i); } return; }
  const f = front();
  if (e.key === 'Escape') { if (f && f.dialog) closeWin(f.active); return; }
  if (e.key === 'Enter' && !(f && WM.wins[f.active].app === 'terminal' && id !== 'tray.message')) { if (f && f.dialog) { const b = $('.frame.shown .btn.def', f.el); if (b && !b.disabled) { e.preventDefault(); b.click(); } } else if (id === 'tray.message') { const b = $('[data-id="tray.commit"]'); b && !b.disabled && b.click(); } return; }
  if (e.key === ' ' && a && a.classList.contains('ck-row')) { e.preventDefault(); a.click(); return; }
  if (e.metaKey || e.altKey) { const c = combo(e), m = E(), t = m['cut:' + c] || (e.altKey && !e.metaKey && m['cut:' + c.replace('Alt', 'Super')]); if (t) { e.preventDefault(); launch(t); } else if (/^(Super|Alt)\+[1-4]$/.test(c)) { e.preventDefault(); ACT.ws(c.slice(-1) - 1); } else if ((c === 'Super+Q' || c === 'Alt+W') && f) { e.preventDefault(); closeWin(f.active); } else if (e.altKey && f && !f.dialog) { const w = WM.wins[f.active], d = APP[w.app], hit = d.menus && d.menus(w).flatMap(q => q[1]).find(q => q.k === c && !q.off && q.do); if (hit) { e.preventDefault(); hit.do(); } } return; }
  if (f && WM.wins[f.active].app === 'terminal' && !e.ctrlKey && !/INPUT/.test(a.tagName) && !typing && termKey(e)) e.preventDefault();
}, true);
addEventListener('keyup', e => { if ((e.key === 'Meta' || e.key === 'OS') && alone && !covered()) { sr ? closeSearch() : openSearch(); } if (e.key === 'Meta' || e.key === 'OS') alone = false; });

/* ---------- desktop icons ---------- */
const DI = [['disk', 'Doma', 'cleared'], ['home', 'Home', '~'], ['folder', 'Projects', '~/Projects'], ['trash', 'Trash', 'trash']];
const icons = document.createElement('div'); icons.className = 'dicons'; stage.appendChild(icons);
const drawIcons = () => { icons.innerHTML = DI.filter(d => d[1] !== 'Projects' || !S || !S.bare).map(d => [d, DI.indexOf(d)]).map(([d, i]) => `<div class="dicon" data-id="desktop.item.${d[1]}" data-open="${d[2]}" style="left:${innerWidth - 164 - 98}px;top:${i === 3 ? innerHeight - 88 : 14 + i * 82}px">${icon(d[0], 48)}<span>${d[1]}</span></div>`).join(''); };
addEventListener('resize', drawIcons);
ACT.dopen = p => p === 'trash' ? openWin('trash') : p === 'cleared' ? ACT.settings('storage') : openFolder(p);
stage.addEventListener('pointerdown', e => { $$('.dicon').forEach(d => d.classList.remove('sel')); const d = e.target.closest('.dicon'); if (d) { d.classList.add('sel'); const x = d.offsetLeft, y = d.offsetTop; track(e, (ev, dx, dy) => { if (Math.abs(dx) + Math.abs(dy) > 4) { d.style.left = x + dx + 'px'; d.style.top = y + dy + 'px'; } }); } });
stage.addEventListener('dblclick', e => { const d = e.target.closest('.dicon'); if (d) ACT.dopen(d.dataset.open); });

/* ---------- sign in, lock, welcome ---------- */
function fade(fn, ms = 260) { const f = $('#fade'); f.classList.add('on'); setTimeout(() => { fn(); setTimeout(() => f.classList.remove('on'), 80); }, ms); }
function hideCover() { const c = $('#cover'); c && c.remove(); }
function showCover(k) {
  hideCover(); closeMenu(); closeSearch(); const c = document.createElement('div'); c.id = 'cover'; document.body.appendChild(c); const wl = WALL[E().wallpaper]; c.style.backgroundImage = wl; c._w = E().wallpaper; const lock = k === 'lock', W = 344, H = 134;
  c.innerHTML = `<div class="big" style="top:calc(50% - ${H / 2 + 158}px)"><div class="num" style="font:600 60px/62px var(--font)">14:05</div><div style="font-size:15px;line-height:20px;font-weight:500">Thursday, 24 December</div></div><div class="group front" style="width:${W}px;height:${H}px;margin:${-H / 2 + 20}px 0 0 ${-W / 2}px"><div class="tabs"><div class="tab top" style="padding:0 9px 1px"><div class="t">${lock ? 'Locked' : 'Sign in'}</div></div></div><div class="frame shown"><div class="inner"><div class="alert"><div class="strip">${icon(lock ? 'lock' : 'home', 32)}</div><div class="bd"><div><b style="font-size:14px">Ana</b> <span class="soft">on desktop</span></div><div style="height:9px"></div><input class="fld" type="password" data-id="${lock ? 'lock.password' : 'greeter.password'}" placeholder="Password" autocomplete="off"><div class="grow"></div><div class="foot">${btn(lock ? 'lock.unlock' : 'greeter.sign-in', lock ? 'Unlock' : 'Sign in', 'signIn:' + k, { def: 1 })}</div></div></div></div></div></div><div class="who">${lock ? 'Your windows are still open' : 'Doma 1.0'}</div><div class="corner">${lock ? '' : btn('greeter.restart', 'Restart', 'fakeRestart') + btn('greeter.shut-down', 'Shut down', 'fakeRestart')}</div>`;
  setTimeout(() => { const i = $('#cover input'); i && i.focus(); }, 30);
}
/* Before Doma runs: it is night until the disk is open, and day when you sign in. In here, `doma` opens it. */
function showUnlock(wrong, open) {
  hideCover(); closeMenu(); closeSearch(); const c = document.createElement('div'); c.id = 'cover'; c.className = 'unlock'; document.body.appendChild(c); c.style.backgroundImage = WALL.default; c._w = E().wallpaper;
  const dusk = f => '#' + [0, 2, 4].map((at, i) => Math.round(parseInt(f.substr(at, 2), 16) * .3 + [20, 34, 56][i] * .7).toString(16).padStart(2, '0')).join('');
  const houses = lit => { let i = 0; return icon('doma', 164).replace(/fill="#fff3c4"/g, () => `fill="${i++ < lit ? '#ffe58a' : '#34424d'}"`); };
  const night = (much, lit) => `<div class="night" style="opacity:${.8 * much}"></div><div class="houses">${houses(lit)}</div><div class="houses" style="opacity:${much}">${houses(0).replace(/#([0-9a-f]{6})\b/g, (_, f) => dusk(f))}</div>`;
  const low = '<div class="who">Keyboard: English (US)</div><div class="who right">desktop</div>', ask = (much, lit, body) => { c.innerHTML = night(much, lit) + `<div class="ask">${body}</div>` + low; };
  if (open != null) return ask(Math.max(0, 1 - open * 1.25), Math.ceil(open * 8), 'Starting Doma');
  ask(1, 0, `Passphrase of the disk<input type="password" data-id="unlock.passphrase" autocomplete="off">${wrong ? '<span>That isn’t the passphrase. Try again.</span>' : ''}`);
  const i = $('input', c); i.onkeydown = e => { e.stopPropagation(); if (e.key !== 'Enter') return; if (i.value !== 'doma') return showUnlock(1); let at = 0; const t = setInterval(() => { if (!c.isConnected) return clearInterval(t); at += .02; if (at < 1) return ask(Math.max(0, 1 - at * 1.25), Math.ceil(at * 8), 'Starting Doma'); clearInterval(t); showCover('greeter'); }, 60); };
  i.oninput = () => { const s = $('.ask span', c); s && s.remove(); }; setTimeout(() => i.focus(), 30);
}
ACT.signIn = () => fade(hideCover, 240); ACT.fakeRestart = () => fade(() => showCover('greeter'), 900);
APP.welcome = { dialog: 1, size: [560, 222], title: () => 'Welcome to Doma', html: () => { const o = (id, ic, t, d, b) => `<div style="display:flex;gap:13px;align-items:center;padding:10px 0">${icon(ic, 40)}<div class="grow"><b>${t}</b><div class="soft">${d}</div></div>${b}</div>`; return `<div class="alert"><div class="strip" style="width:62px">${icon('doma', 64).replace('class="ic"', 'class="ic" style="left:16px"')}</div><div class="bd" style="padding:18px 18px 12px 36px"><div style="font:700 18px/22px var(--font)">Hello, Ana</div><p style="margin:3px 0 8px">This computer has no profile yet. How do you want to begin?</p><div class="sep"></div>${o('sf', 'software', 'Start fresh', 'A plain desktop. You add what you need.', btn('welcome.start-fresh', 'Start fresh', 'fresh', { st: 'width:118px' }))}<div class="sep"></div>${o('op', 'toml', 'Open a profile', 'From your repository, a file or a link.', btn('welcome.open-profile', 'Open a profile…', 'openProfile', { st: 'width:118px' }))}</div></div>`; }, closing: () => S.welcomed ? true : false };
ACT.fresh = () => { S.welcomed = 1; closeWin('welcome'); }; ACT.openProfile = () => openWin('source', { data: { k: 'profile' } });

/* ---------- scenes ---------- */
function reset() {
  closeMenu(); closeSearch(); hideCover(); if (S) clearInterval(S.lt); WM.groups.forEach(g => g.el && g.el.remove()); WM.wins = {}; WM.groups = []; WM.ws = 0; WM.n = 0;
  Object.keys(FS).forEach(k => delete FS[k]); Object.assign(FS, JSON.parse(FS_NEW));
  S = { versions: firstVersions(), work: baseModel(), build: {}, skip: {}, msg: '', remote: [], visit: null, histSel: 0, soft: { q: '', sel: 'firefox' }, busy: {}, lapse: {}, place: {}, set: { page: 'wifi' }, shareOff: {}, vol: 62, trash: [], clip: null, text: '', bt: [['audacity', 'Studio speaker', true, '82%', ''], ['shortcuts', 'Desk keyboard', true, '64%', ''], ['steam', 'Gamepad', false, '90%', 'Last seen Monday']], disp: [{ n: 'Studio 27', x: 118, y: 42, w: 148, h: 88, r: '2560 × 1440', hz: '144 Hz', sc: '100%' }, { n: 'Side 24', x: 266, y: 50, w: 112, h: 72, r: '1920 × 1200', hz: '60 Hz', sc: '100%' }] };
  drawIcons();
}
const cx = v => Math.round(v / 1440 * innerWidth), cy = v => Math.round(v / 900 * innerHeight);
const studio = () => { S.work = { ...S.work, 'app:blender': 'desktop', 'cut:Super+B': 'blender', wallpaper: 'harbor' }; };
const SC = {
  desktop() { openWin('firefox', { x: cx(440), y: cy(44), w: Math.min(724, innerWidth - 270 - cx(440)), h: Math.min(700, cy(520)) }); openFolder('~', { x: cx(36), y: cy(104), w: 616, h: Math.min(384, cy(530) - cy(104) - 30) }); openWin('viewer', { x: Math.max(cx(696), cx(118) + 540), y: cy(606), w: 356, h: Math.min(268, cy(268)) }); openWin('editor', { x: cx(118), y: cy(530), w: 526, h: Math.min(340, cy(340)) }); openWin('terminal', { stackOn: 'editor', behind: 1 }); openWin('editor', { id: 'editor-studionotestxt', data: { file: 'studio-notes.txt' }, stackOn: 'editor', behind: 1 }); render(); },
  files() { const low = innerHeight < 860, y0 = low ? 40 : cy(70); openFolder('~', { x: cx(54), y: y0, w: 640, h: low ? 372 : 396 }); openFolder('~/Projects', { x: Math.min(cx(622), innerWidth - 164 - 632), y: low ? y0 + 372 + 26 : cy(520), w: 616, h: Math.min(286, innerHeight - y0 - 372 - 34) }); raise('files'); const w = WM.wins.files; selectItem(w, '~/Scratch'); const r = $('[data-id="files.item.Scratch"]').getBoundingClientRect(); fileMenu('~/Scratch', r.left + (low ? 250 : 372), low ? r.bottom + 1 : r.top + 12); menuState.hot(3); },
  search() { studio(); S.versions[0].m = { ...S.work }; SC.desktop(); openWin('blender', { x: cx(60), y: cy(130), w: 760, h: Math.min(440, cy(440)) }); refresh(); openSearch('bl'); },
  software() { S.soft.sel = 'blender'; openWin('software', { x: cx(220), y: cy(110) }); openWin('install', { data: { app: 'blender', desktop: 1, thinkpad: 0 }, x: cx(420), y: cy(330) }); },
  keys() { S.light = 80; SC.desktop(); const r = $('[data-id="tray.volume"]').getBoundingClientRect(); openMenu([level('vol', 'Volume', S.vol)], r.left, r.bottom + 4); },
  laptop() { S.light = 80; SC.desktop(); ACT.trayG('night-light', $('[data-id="tray.night-light"]')); },
  tray() { studio(); S.remote = [1, 2]; S.build.blender = { n: 'Blender', st: 'built', p: 100 }; S.msg = 'Set up my animation studio'; S.histSel = 1; openWin('history', { x: Math.max(8, innerWidth - 164 - 448 - 108 - 548 - 16), y: 58 }); ACT.changes(); },
  settings() { S.set.page = 'displays'; openWin('settings', { x: cx(280), y: cy(130) }); },
  preview() { openFolder('~', { x: cx(30), y: cy(84) }); openWin('preview', { x: cx(200), y: cy(150), w: Math.min(940, innerWidth - 380), h: Math.min(620, innerHeight - 180) }); },
  unlock() { showUnlock(); }, greeter() { showCover('greeter'); }, lock() { SC.desktop(); showCover('lock'); },
  sources() { openWin('about', { x: cx(110), y: cy(90) }); openWin('origin', { data: { ...srcNow() }, x: cx(110) + 530, y: cy(90) + 40 }); }, welcome() { S.bare = 1; drawIcons(); openWin('welcome'); },
  thirdparty() { studio(); S.versions[0].m = { ...S.work }; openWin('firefox', { x: cx(36), y: cy(60), w: Math.min(790, cx(790)), h: Math.min(600, cy(600)) }); openWin('blender', { x: cx(372), y: cy(330), w: Math.min(800, cx(800)), h: Math.min(528, cy(528)) }); }
};
function scene(n) { reset(); refresh(); (SC[n] || SC.desktop)(); refresh(); }
const hash = () => (location.hash.match(/scene=([\w-]+)/) || [])[1] || 'desktop';
addEventListener('hashchange', () => scene(hash()));
scene(hash()); document.fonts && document.fonts.ready.then(() => { syncBars(); });
