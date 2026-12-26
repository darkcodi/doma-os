/* What is in Doma's windows. Each entry: size, icon, title, body(d, f), where d is what the window remembers. */
const pending = () => S.pending || (S.pending = PENDING.map(c => ({ ...c, on: 1 })));

/* ---------- Explorer ---------- */
/* A path starts with ~ (Home) or is / (Doma, the computer itself) */
const upper = p => (p === '~' ? '/' : p.slice(0, p.lastIndexOf('/')) || '/'), base = p => p.split('/').pop();
const temporary = p => { if (p[0] === '/') return false; for (; p !== '~'; p = upper(p)) if (KEPT.includes(p)) return false; return true; };
const repo = p => { if (p[0] === '/') return ''; for (; p !== '~'; p = upper(p)) if (REPO[p]) return REPO[p]; return ''; };
const items = p => (FS[p] || FS_OTHER).map(([n, k, size, date]) => ({ n, k, size, date, p: p + '/' + n, temp: temporary(p + '/' + n), repo: repo(p + '/' + n), type: KINDS[k][0], icon: (p === '~' && PLACES[n]) || KINDS[k][1] }));
const folderIcon = p => (p === '/' ? 'computer' : p === '~' ? 'home' : p.split('/').length === 2 && PLACES[base(p)] || 'folder');
const weight = s => parseFloat(s) * ({ KB: 1e3, MB: 1e6, GB: 1e9 }[s.split(' ')[1]] || 1e-3), DAYS = ['Today', 'Yesterday'], MONTHS = ['June', 'August', 'October', 'November', 'December'];
const place = p => (p === '/' ? 'Doma' : '/home/ana' + p.slice(1)), nameOf = p => (p === '/' ? 'Doma' : p === '~' ? 'Home' : base(p));
const age = s => { const [a, b = ''] = s.split(' '); return DAYS.includes(a) ? 1e4 - DAYS.indexOf(a) * 10 + (parseFloat(b.replace(':', '.')) || 0) / 10 : MONTHS.indexOf(b) * 31 + +a; };
const COLUMNS = [['Name', 176, '', i => (i.k === 'folder' ? '0' : '1') + i.n.toLowerCase()], ['Size', 64, 'right', i => (i.k === 'folder' ? 0 : weight(i.size))], ['Type', 66, '', i => i.type], ['Changed', 100, '', i => age(i.date)], ['After restart', 88, '', i => (i.temp ? 0 : 1)], ['Repository', 80, '', i => i.repo || '~']];
const sorted = d => { const [c, dir] = d.by || [0, 1], key = COLUMNS[c][3]; return items(d.path).sort((a, b) => { const x = key(a), y = key(b); return (x < y ? -1 : x > y ? 1 : 0) * dir || (COLUMNS[0][3](a) < COLUMNS[0][3](b) ? -1 : 1); }); };
const badge = (i, size) => (i.temp ? CLOCK(size) : '');
/* Icon 16 and name, as they stand in every list. An encrypted item has a green name. */
const label = (i, d, tag, cls = '') => { const s = d.sel === i.p, w = Math.max(46, i.n.length * 6 + 14); return S.naming === i.p && front().d === d ? `<input class="naming" data-in="name" value="${esc(i.n)}" spellcheck="false" style="width:${w}px${tag === 'span' ? `;margin:0 ${(92 - w) / 2}px` : ''}">` : `<${tag} class="${cls}${s ? ' dots' : ''}${tag === 'b' && i.repo === 'Encrypted' ? ' secret' : ''}">${i.n}</${tag}>`; };
const small = (i, d, w) => `<div class="name${d.sel === i.p ? ' sel' : ''}" style="width:${w}px"${act('pick:' + i.p)} data-item="${i.p}" data-twice="go:${i.p}">${icon(i.icon, 16, d.sel === i.p ? 'tinted' : '', badge(i, 16))}${label(i, d, 'b', 'cut')}</div>`;
const cell = (i, d) => `<div class="cell${d.sel === i.p ? ' sel' : ''}" data-item="${i.p}" data-do="pick:${i.p}" data-twice="go:${i.p}">${icon(i.icon, 32, d.sel === i.p ? 'tinted' : '', badge(i, 32))}${label(i, d, 'span', 'lbl')}</div>`;
const listed = (i, d) => `<div class="line18">${small(i, d, COLUMNS[0][1])}${[i.k === 'folder' ? '' : i.size, i.type, i.date, i.temp ? 'Erased' : 'Kept', i.repo].map((t, k) => `<span class="${COLUMNS[k + 1][2]}${k === 3 && !i.temp ? ' soft' : ''}" style="width:${COLUMNS[k + 1][1]}px">${t}</span>`).join('')}</div>`;
function pane(d, l) {
  const s = l.find(i => i.p === d.sel), t = l.filter(i => i.temp).length, name = nameOf(d.path), date = s && s.date.replace(/^(Today|Yesterday)/, w => w.toLowerCase());
  const about = !s ? `<p>Select an item to see more about it.</p><br><p>${l.length} items, ${t === l.length ? 'all' : t || 'none'} of them temporary.</p>`
    : `<p><b>${s.n}</b></p><p>${s.type}, ${s.size}</p><p>Changed ${date}</p><br>` + (s.temp ? `<div class="row">${icon('badge-clock', 32, 'clock')}<p class="grow">Temporary. It will be erased at the next restart.</p></div><p style="margin-top:7px"><a data-do="keep:${s.p}">Keep after restart</a></p>` : `<p>Kept after a restart.</p>${s.repo ? `<p>${s.repo} in the repository.</p>` : ''}`);
  return `<div class="pane"><div class="top">${icon(folderIcon(d.path), 32)}<h2 class="cut">${name}</h2><div class="fade"></div></div><div class="grow about">${about}</div><div class="also"${d.brief ? ' style="display:none"' : ''}><p>See also</p>${[['Downloads', 'go:~/Downloads'], ['Projects', 'go:~/Projects'], ['Trash', 'nothing']].map(([n, go]) => `<p><a data-do="${go}">${n}</a></p>`).join('')}</div></div>`;
}
function folders(d) {
  const sub = p => (FS[p] || []).filter(i => i[1] === 'folder').map(([n]) => { const q = p + '/' + n, o = d.path.startsWith(q + '/') || d.path === q; return [folderIcon(q), n, (FS[q] || []).some(i => i[1] === 'folder') ? +o : null, o ? sub(q) : [], d.path === q, 'go:' + q, temporary(q)]; });
  return `<div class="folders"><div class="cap"><span class="grow">Folders</span><div data-do="folders" class="shut">${SIGN.shut}</div></div><div class="grow tree" style="overflow:hidden;padding:1px 0 0 1px">${tree([['computer', 'Doma', 1, [['home', 'Home', 1, sub('~'), d.path === '~', 'go:~'], ['trash', 'Trash', null]], d.path === '/', 'go:/']], null)}</div></div><div class="split"></div>`;
}
const WIN = {};
/* What scrolls when there is too much of it. A click beside the items selects nothing. */
const roll = (body, cls) => `<div class="scroll grow" data-scroll data-auto><div class="view ${cls}" data-do="pick:">${body}</div>${vbar}</div>`;
const VIEWS = [['icons', 'Large icons'], ['small', 'Small icons'], ['list', 'List'], ['details', 'Details']];
WIN.explorer = {
  size: [752, 440], icon: f => folderIcon(f.d.path || '~'), title: f => nameOf(f.d.path || '~'),
  body(d, f) {
    d.path = d.path || '~'; const l = sorted(d), t = l.filter(i => i.temp).length, off = !d.sel, v = d.view || 'icons';
    const list = v === 'details' ? `<div class="grow col">${head(COLUMNS.map(([n, w, c], i) => [n, w, c, 'sort:' + i]), d.by || [0, 1])}${roll(l.map(i => listed(i, d)).join(''), 'rows')}</div>`
      : roll(l.map(i => (v === 'icons' ? cell(i, d) : small(i, d, 168))).join(''), 'cells ' + v);
    return menubar(f, ['File', 'Edit', 'View', 'Tools', 'Help'], 1)
      + `<div class="band line tools">${grip}${tool('back', 'Back', { drop: 1, off: !(d.back || []).length && !d.been, go: 'back' })}${tool('forward', '', { tip: 'Forward', off: !(d.ahead || []).length, go: 'forward' })}${tool('up', '', { tip: 'Up', off: d.path === '/', go: 'up' })}${stroke}${tool('search', 'Search', { go: 'nothing' })}${tool('folders', 'Folders', { on: d.tree, go: 'folders' })}${stroke}${tool('copy', '', { tip: 'Copy to', off })}${tool('move', '', { tip: 'Move to', off })}${tool('delete', '', { tip: 'Move to Trash', off })}${tool('undo', '', { tip: 'Undo', off: 1 })}${stroke}${tool('views', '', { tip: 'Views', drop: 1, go: 'views' })}</div>`
      + `<div class="band line address">${grip}<span style="line-height:20px;margin-right:6px">Address</span>${field(place(d.path), { icon: folderIcon(d.path), drop: 1 })}${stroke}<div class="tool" style="margin-top:0">${icon('go')}<span>Go</span></div></div>`
      + `<div class="sunken grow row">${d.tree ? folders(d) : pane(d, l)}${list}</div>`
      + `<div class="status"><span class="grow">${l.length} items${t ? ` (${t} temporary)` : ''}</span><span style="width:104px">1.2 TB free</span><span class="last" style="width:136px">${icon('computer')}This computer</span><span class="corner">${SIGN.corner}</span></div>`;
  }
};
const here = f => f.d, go = (d, p) => { (d.back = d.back || []).push(d.path); d.ahead = []; d.path = p; d.sel = null; };
const isFolder = p => p === '~' || p === '/' || (FS[upper(p)] || FS_OTHER).some(q => q[0] === base(p) && q[1] === 'folder');
const step = (d, from, to) => { const p = (d[from] || []).pop(); if (p) { (d[to] = d[to] || []).push(d.path); d.path = p; d.sel = null; } };
/* The new name of a file goes everywhere the old one was */
function named(yes) {
  const p = S.naming, v = $('.naming').value.trim(), q = upper(p) + '/' + v, move = k => (k === p || k.startsWith(p + '/') ? q + k.slice(p.length) : k); S.naming = null; if (!yes || !v || q === p) return;
  const r = (FS[upper(p)] || FS_OTHER).find(i => i[0] === base(p)); r[0] = v; KEPT.forEach((k, i) => KEPT[i] = move(k)); [FS, REPO, DEPTH].forEach(o => Object.keys(o).forEach(k => { if (move(k) !== k) { o[move(k)] = o[k]; delete o[k]; } })); S.frames.forEach(f => { if (f.d.sel) f.d.sel = move(f.d.sel); if (f.d.path) f.d.path = move(f.d.path); });
}
Object.assign(DO, {
  pick(p, el, f) { here(f).sel = p || null; }, sort(c, el, f) { const d = here(f), by = d.by || [0, 1]; d.by = [+c, by[0] === +c ? -by[1] : 1]; }, folders(a, el, f) { f = f || front(); here(f).tree = !here(f).tree; },
  go(p, el, f) { if (p === '//Home') p = '~'; if (!f || f.type !== 'explorer') f = S.frames.filter(q => q.type === 'explorer').pop(); if (!f) { DO.launch('explorer'); f = front(); f.d.path = '~'; } raise(f); f.min = 0; const d = here(f); d.path = d.path || '~'; if (isFolder(p) && p !== d.path) go(d, p); },
  window(p) { const [w, h] = WIN.explorer.size, f = front(); open(f.x + 24, f.y + 24, w, h, { type: 'explorer', d: { path: isFolder(p) ? p : upper(p), view: f.d.view, tree: f.d.tree } }); },
  back(a, el, f) { here(f).been = 0; step(here(f), 'back', 'ahead'); }, forward(a, el, f) { step(here(f), 'ahead', 'back'); }, up(a, el, f) { const d = here(f); if (d.path !== '/') go(d, upper(d.path)); },
  view(v) { here(front()).view = v; }, views(a, el, f) { const r = el.getBoundingClientRect(); openMenu(MENU.of(f, 'View').slice(0, 4), r.left, r.bottom, {}); }, rename(p) { if (p[0] === '~') S.naming = p; },
  keep(p) { const i = KEPT.indexOf(p); i < 0 ? KEPT.push(p) : KEPT.splice(i, 1); change(`${base(p)} is ${i < 0 ? '' : 'no longer '}kept after restart`, `${base(p)} is ${i < 0 ? 'no longer ' : ''}kept after restart`); },
  repo(a) { const [p, v] = a.split('|'); if (v) REPO[p] = v; else delete REPO[p]; if (v && !KEPT.includes(p)) KEPT.push(p); change(`${base(p)} ${!v ? 'no longer in the repository' : v === 'Encrypted' ? 'included, encrypted' : 'included in the repository'}`); }
});
function change(t, undoes) { const l = pending(), i = l.findIndex(c => c.t === undoes); if (i >= 0) l.splice(i, 1); else l.push({ t, on: 1, where: 'desktop', when: 'Today 14:05', icon: 'folder' }); }

/* ---------- Properties ---------- */
const itemOf = p => items(upper(p)).find(i => i.p === p);
WIN.props = {
  size: [412, 444], dialog: 1, title: f => base(f.d.p) + ' Properties',
  body(d, f) {
    const i = itemOf(d.p), own = { keep: !i.temp, repo: !!i.repo, enc: i.repo === 'Encrypted' }, a = d.a || (d.a = { ...own }), new_ = Object.keys(a).some(k => a[k] !== own[k]), [size, contains] = DEPTH[i.p] || (i.k === 'folder' ? ['', i.size] : [i.size]);
    const facts = l => `<div class="facts">${l.filter(q => q[1]).map(([k, v]) => `<span>${k}:</span><span class="cut">${v}</span>`).join('')}</div>`, inherited = !i.temp && !KEPT.includes(i.p);
    const ask = (k, t, more, off) => `<div class="attr">${check(t, a[k], 'attr:' + k, off)}<p>${more}</p></div>`;
    const general = () => `<div class="row" style="gap:14px;align-items:center;margin-bottom:11px">${icon(i.icon, 32, '', badge(i, 32))}${field(i.n)}</div>${line}
      ${facts([['Type', i.type], ['Location', place(upper(i.p))], ['Size', size], ['Contains', contains]])}${line}${facts([['Changed', i.date]])}${line}
      <div class="row grow" style="margin-top:9px"><span style="width:76px;line-height:16px;flex:none">Attributes:</span><div class="col grow" style="gap:8px">${ask('keep', 'Keep after restart', 'Without this, it is erased when the computer restarts.', a.repo || inherited)}${ask('repo', 'Include in repository', 'Your commits have it, your other computers get it, and it is always kept.')}${ask('enc', 'Encrypt contents', 'Only your own computers can read it.')}</div></div>`;
    const l = i.repo ? EARLIER : [], none = !l.length, s = d.at || 0;
    const earlier = () => `<div class="row" style="gap:14px;margin-bottom:12px">${icon(i.icon, 32, '', badge(i, 32))}<p class="grow" style="line-height:16px">${none ? 'Only what is included in your repository has earlier versions.' : 'Restore replaces the file you have now. The one you have now stays in History.'}</p></div>
      <p style="line-height:16px;margin-bottom:3px">Versions:</p><div class="sunken grow col">${head([['Date', 126], ['Size', 42, 'right'], ['Computer', 66], ['Committed with', 126]])}<div style="padding-top:1px">${l.map((v, k) => `<div class="line18" data-do="which:${k}"><div class="name${k === s ? ' sel' : ''}" style="width:126px"><b class="cut${k === s ? ' dots' : ''}">${v.day} ${v.time}</b></div><span class="right" style="width:42px">${EARLIER_SIZE[k]}</span><span style="width:66px">${v.on}</span><span class="cut" style="width:126px">${v.msg}</span></div>`).join('')}</div></div>
      <div class="btns" style="margin-top:10px">${btn('View', 'nothing', { off: none })}${btn('Copy…', 'nothing', { off: none })}${btn('Restore', 'nothing', { off: none })}</div>`;
    return `<div class="col grow" style="padding:7px 6px 7px">${tabs(['General', 'Earlier versions'], d.tab || 0, 'tab')}<div class="sheet grow col">${d.tab ? earlier() : general()}</div><div class="btns" style="margin-top:7px">${btn('OK', 'apply:close', { def: 1 })}${btn('Cancel', 'close:' + f.n)}${btn('Apply', 'apply', { off: !new_ })}</div></div>`;
  }
};
const EARLIER = [0, 3, 4, 5].map(i => VERSIONS[i]), EARLIER_SIZE = ['3 KB', '3 KB', '2 KB', '1 KB'];
Object.assign(DO, {
  props(p) { const f = front(), [w, h] = WIN.props.size, q = S.frames.find(x => x.type === 'props' && x.d.p === p); if (q) return raise(q); open(Math.min(f.x + 120, W - w - 8), Math.min(f.y + 60, H - BAR - h - 8), w, h, { type: 'props', d: { p } }); }, earlier(p) { DO.props(p); front().d.tab = 1; },
  which(i, el, f) { here(f).at = +i; }, attr(k, el, f) { const a = here(f).a; a[k] = !a[k]; if (k === 'enc' && a.enc) a.repo = true; if (!a.repo) a.enc = false; if (a.repo) a.keep = true; },
  apply(close, el, f) { const d = here(f), i = itemOf(d.p), a = d.a, v = a.enc ? 'Encrypted' : a.repo ? 'Included' : ''; if (v !== i.repo) DO.repo(d.p + '|' + v); if (a.keep !== !itemOf(d.p).temp) DO.keep(d.p); d.a = null; if (close) DO.close(f.n); }
});

/* ---------- Your changes ---------- */
/* What is not committed comes first. What waits elsewhere has a box only while there is something in it. */
WIN.changes = {
  size: [448, 330], icon: () => 'changes', title: () => 'Your changes',
  body(d) {
    const l = pending(), n = l.filter(c => c.on).length, un = S.unpushed || [], cols = [['Change', 222], ['Where', 104], ['When', 86]];
    const row = (c, i) => `<div class="line18" data-do="skip:${i}"><div class="name" style="width:222px;padding-left:4px"><div class="check"><i>${c.on ? SIGN.check : ''}</i></div>${icon(c.icon || 'settings')}<b class="cut">${c.t}</b></div><span style="width:104px">${c.where}</span><span style="width:86px">${c.when}</span></div>`;
    return `<div class="band line tools">${grip}${tool('get', 'Get changes', { go: 'nothing' })}${tool('push', 'Push', { off: !un.length, go: 'push' })}${stroke}${tool('diff', 'Show diff', { go: 'nothing' })}</div>
      <div class="col grow" style="padding:8px 8px 8px"><p style="line-height:16px;margin:0 0 4px 2px"><b>Not committed</b></p><div class="sunken grow col">${head(cols)}<div style="padding-top:1px">${l.map(row).join('') || '<div style="padding:3px 6px">Nothing. Your profile is as you last committed it</div>'}</div></div>
        <div class="row" style="margin-top:8px;gap:8px"><span style="line-height:22px;padding-left:2px">Message</span><div class="grow row" style="padding-top:1px">${field(d.msg || '', { key: 'msg' })}</div>${btn('Commit', 'commit', { w: 80, def: 1, off: !n || !(d.msg || '').trim() })}</div>
        ${un.length ? `<div style="height:14px"></div>${group('Not pushed', `<div class="row"><span class="grow cut" style="line-height:22px">${esc(un[un.length - 1])}</span>${btn('Push', 'push', { w: 80 })}</div>`, 'padding:12px 10px 8px 12px')}` : ''}</div>
      ${status(['Everything is active.' + (un.length ? '' : S.pushed ? ' Pushed just now.' : ' Nothing to push.'), 'Checked 20 minutes ago'])}`;
  },
  typed(el) { const b = $('.btn.def', el.closest('.win')); b.classList.toggle('off', !el.value.trim()); el.value.trim() ? b.dataset.do = 'commit' : delete b.dataset.do; }
};
Object.assign(DO, {
  skip(i) { pending()[i].on = !pending()[i].on; }, push() { S.unpushed = []; S.pushed = 1; },
  commit(a, el, f) { const d = here(f); if (!(d.msg || '').trim()) return; (S.unpushed = S.unpushed || []).push(d.msg); VERSIONS.unshift({ icon: 'software', msg: d.msg, day: 'Today', time: '14:05', on: 'desktop', did: pending().filter(c => c.on).map(c => c.t), go: '' }); S.pending = pending().filter(c => !c.on); d.msg = ''; S.balloon = 0; }
});

/* ---------- Text, terminal ---------- */
const doc = (n, more) => ({
  size: [500, 320], icon: () => 'editor', title: () => n + ' - Text Editor',
  body: (d, f) => menubar(f, ['File', 'Edit', 'Font', 'Help']) + scroll(`<div class="paper">${TEXTS[n]}</div>`, '', 'sunken grow') + status(['Line 1, column 1', 'Plain text'])
});
WIN.script = doc('script.txt'); WIN.notes = doc('studio-notes.txt');
WIN.terminal = {
  size: [520, 320], icon: () => 'terminal', title: () => 'Terminal',
  body: (d, f) => menubar(f, ['Terminal', 'Edit', 'Help']) + scroll(`<pre class="term"><i>~/Projects/film</i> $ ls shots | tail -4\nshot-018   shot-019   shot-020   shot-021\n<i>~/Projects/film</i> $ du -sh ~/Renders\n12G     /home/ana/Renders\n<i>~/Projects/film</i> $ doma status\ndesktop   ${pending().length ? pending().length + ' changes not committed' : 'everything committed'}\n<i>~/Projects/film</i> $ <u></u></pre>`, '', 'sunken black grow')
};

/* ---------- The browser: its inside is its own ---------- */
const st = (d, w = 16) => `<svg width="${w}" height="16" viewBox="0 0 ${w} 16" fill="none" stroke="#5B5B66" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round">${d}</svg>`;
const FF = {
  back: st('<path d="M13.5 8H3M7.5 3.5L3 8l4.500 4.500"/>'), next: st('<path d="M2.500 8H13M8.500 3.500L13 8l-4.500 4.500" opacity=".4"/>'), load: st('<path d="M13.300 8a5.300 5.300 0 1 1-1.700-3.900M13.500 2v3.200h-3.200"/>'),
  shield: st('<path d="M8 1.800l5 1.700v4c0 3.200-2.100 5.500-5 6.700-2.900-1.200-5-3.500-5-6.700v-4z"/>'), lock: st('<rect x="3.500" y="7" width="9" height="6.500" rx="1.200"/><path d="M5.500 7V5a2.500 2.500 0 0 1 5 0v2"/>'), star: st('<path d="M8 1.900l1.800 3.900 4.200.5-3.100 2.900.8 4.200L8 11.300l-3.700 2.100.8-4.200L2 6.300l4.200-.5z"/>'),
  me: st('<circle cx="8" cy="8" r="6.200"/><circle cx="8" cy="6.300" r="2.200"/><path d="M3.900 12.500c1-1.800 2.500-2.500 4.100-2.500s3.100.7 4.100 2.500"/>'), parts: st('<path d="M6 3.600a1.600 1.600 0 0 1 3.200 0V5H12a1 1 0 0 1 1 1v2.400h-1.200a1.600 1.600 0 0 0 0 3.200H13V13a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1h2z"/>'),
  menu: st('<path d="M2.500 4h11M2.500 8h11M2.500 12h11"/>'), more: st('<path d="M8 3v10M3 8h10"/>'), x: st('<path d="M4.500 4.500l7 7M11.500 4.500l-7 7"/>'), all: st('<path d="M4 6l4 4 4-4"/>')
};
const MARK = (a, b) => `<svg width="16" height="16" viewBox="0 0 16 16"><rect x="1" y="1" width="14" height="14" rx="3" fill="${a}"/>${b}</svg>`;
const HARBOR = MARK('#B84A35', '<path d="M6.500 13l.8-8h1.400l.8 8z" fill="#fff"/><path d="M6 5h4L8 2.700z" fill="#FFE9A8"/>'), TIDE = MARK('#34586A', '<path d="M3 7.500c1.700-1.600 3.300-1.600 5 0s3.300 1.600 5 0M3 11c1.700-1.600 3.300-1.600 5 0s3.300 1.600 5 0" fill="none" stroke="#fff" stroke-width="1.400"/>');
WIN.browser = {
  size: [880, 600], icon: () => 'browser', title: () => 'The Harbor Museum - Firefox',
  body: (d, f) => `<div class="ff"><div class="strip"><div class="ft on">${HARBOR}<span class="cut">The Harbor Museum</span>${FF.x}</div><div class="ft">${TIDE}<span class="cut">Tide tables, December</span></div><div class="ib">${FF.more}</div><span class="grow"></span><div class="ib">${FF.all}</div></div>
    <div class="nav"><div class="ib">${FF.back}</div><div class="ib">${FF.next}</div><div class="ib">${FF.load}</div><span class="grow"></span><div class="url">${FF.shield}${FF.lock}<span class="grow"><b>harbor-museum.example</b>/visit</span>${FF.star}</div><span class="grow"></span><div class="ib">${FF.me}</div><div class="ib">${FF.parts}</div><div class="ib">${FF.menu}</div></div>
    <div class="page"><div class="site${f.max ? ' wide' : ''}"><div class="mast"><b>The Harbor Museum</b><div><span>Visit</span><span>Boats</span><span>Drawings</span><span>Shop</span></div></div><div class="hero"></div><div class="cols"><div><h1>Eleven boats, one lighthouse and a very long pier</h1><p>The museum is the harbor itself. Walk along the quay, step on board, and climb the lighthouse when the lamp is lit at dusk.</p><p>In winter, the workshop is open too. You can watch the last sailmaker on this coast repair a mainsail by hand.</p></div><dl><dt>Open in winter</dt><dd>Wednesday to Sunday, 10 to 16</dd><dt>Lighthouse</dt><dd>At dusk, about 15:20</dd><dt>Tickets</dt><dd>8 at the door, free under 16</dd></dl></div></div></div></div>`
};

/* ---------- Settings, on Displays ---------- */
const footer = l => status(l, 0);
const SCREENS = [{ n: 'Studio 27', r: '2560 × 1440', hz: '144 Hz', sc: '100%', x: 93, y: 28, w: 160, h: 90 }, { n: 'Side 24', r: '1920 × 1200', hz: '60 Hz', sc: '100%', x: 253, y: 35, w: 120, h: 75 }];
WIN.settings = {
  size: [640, 424], icon: () => 'settings', title: () => 'Settings',
  body(d) {
    const p = d.page || 'displays', on = d.screen || 0, s = SCREENS[on];
    const plane = `<div class="plane sunken">${SCREENS.map((q, i) => `<div class="mon${i === on ? ' on' : ''}" data-do="screen:${i}" style="left:${q.x}px;top:${q.y}px;width:${q.w}px;height:${q.h}px"><b>${i + 1}</b><span>${q.n}</span></div>`).join('')}</div>`;
    const lab = (t, c) => `<div class="row" style="gap:8px"><span style="width:76px;line-height:20px">${t}</span>${c}</div>`, warm = d.warm ?? 1;
    const page = p === 'displays' ? `${plane}${group(`${on + 1}: ${s.n}`, `<div class="col" style="gap:7px">${lab('Resolution', combo(s.r, 130, 'nothing') + '<span style="line-height:20px">at</span>' + combo(s.hz, 84, 'nothing'))}${lab('Scale', combo(s.sc, 130, 'nothing'))}</div>`)}
      ${group('Night light', `<div class="row" style="gap:16px">${['Off', 'Warm', 'Warmer'].map((t, i) => radio(t, warm === i, 'warm:' + i)).join('')}<span class="grow"></span><span style="line-height:20px;margin-right:-8px">When</span>${combo('From sunset to sunrise', 168, 'nothing')}</div>`, 'padding:14px 12px 10px')}<div class="grow" style="line-height:16px">Drag a screen to where it stands on your desk.<br>These settings are only for this computer.</div>` : `<div class="grow">${PAGES.find(q => q[0] === p)[1]}</div>`;
    return `<div class="row grow" style="padding:8px;gap:12px"><div class="sunken pages">${PAGES.map(([k, n]) => `<div class="pg${k === p ? ' sel' : ''}" data-do="page:${k}">${icon(k, 32, k === p ? 'tinted' : '')}<span class="lbl${k === p ? ' dots' : ''}">${n}</span></div>`).join('')}</div><div class="col grow" style="gap:15px">${page}</div></div>${footer(['Changes take effect at once', pending().length ? `<a data-do="launch:changes">${pending().length} change${pending().length === 1 ? ' is' : 's are'} not committed</a>` : 'Everything is committed'])}`;
  }
};
Object.assign(DO, { page(k, el, f) { here(f).page = k; }, screen(i, el, f) { here(f).screen = +i; }, warm(i, el, f) { here(f).warm = +i; }, set(k) { DO.launch('settings'); here(front()).page = k; } });
addEventListener('pointerdown', e => {         /* a screen is dragged, and snaps to the side of the other one */
  const m = e.target.closest && e.target.closest('.mon'); if (!m) return; const i = $$('.mon').indexOf(m), s = SCREENS[i], o = SCREENS[1 - i], x = e.clientX - s.x, y = e.clientY - s.y;
  const mv = q => { s.x = q.clientX - x; s.y = q.clientY - y; m.style.left = s.x + 'px'; m.style.top = s.y + 'px'; }, up = () => { removeEventListener('pointermove', mv); removeEventListener('pointerup', up); s.x = s.x + s.w / 2 < o.x + o.w / 2 ? o.x - s.w : o.x + o.w; s.y = Math.max(o.y - s.h + 20, Math.min(o.y + o.h - 20, s.y)); const l = Math.min(s.x, o.x), dx = Math.round((466 - s.w - o.w) / 2) - l; s.x += dx; o.x += dx; draw(); };
  addEventListener('pointermove', mv); addEventListener('pointerup', up);
});

/* ---------- About ---------- */
WIN.about = {
  size: [480, 396], icon: () => 'doma', title: () => 'About Doma', fixed: 1,
  body: () => `<div class="row grow" style="padding:14px 12px 12px 14px;gap:16px">${icon('doma', 64)}<div class="col grow"><h2>Doma</h2><p style="line-height:16px">Commit, push and share your desktop.</p>
    <div class="facts" style="margin:12px 0 20px"><span>Version</span><span>1.0</span><span>Computer</span><span>desktop, 16 cores, 64 GB</span><span>Graphics</span><span>Radeon, two displays</span></div>
    ${group('Sources', `<div class="row"><div class="grow" style="line-height:16px"><p><b>Doma build</b></p><p>Official releases, darkcodi/doma-os</p></div>${btn('Change…', 'nothing')}</div>
      <div style="line-height:16px;margin-top:8px"><p>Doma 1.0.1 is available</p><p>Fixes the slider for the volume. Checked 2 minutes ago.</p></div><div class="btns" style="margin:8px 0 10px">${btn('Other versions…', 'nothing')}${btn('Check now', 'nothing')}${btn('Update', 'nothing')}</div>${line}
      <div class="row" style="margin-top:10px"><div class="grow" style="line-height:16px"><p><b>System profile</b></p><p>Warmer evenings, 153b1b7</p></div>${btn('Change…', 'nothing')}</div>`)}
    <div class="grow"></div><div class="btns">${btn('Open someone’s desktop…', 'nothing')}${btn('Share…', 'nothing')}</div></div></div>`
};

/* ---------- History ---------- */
/* The first line is what isn't committed yet (-1), then the versions, the newest first */
WIN.history = {
  size: [560, 430], icon: () => 'history', title: () => 'History',
  body(d) {
    const l = pending(), s = d.at ?? 5, v = VERSIONS[s], cols = [['', 24], ['Day', 92], ['Version', 236], ['Made on', 72], ['Going there', 104]], n = l.length, last = VERSIONS.length - 1;
    const row = (x, i) => `<div class="line18" data-do="version:${i}"><span class="rail${i === (n ? -1 : 0) ? ' a' : ''}${i === last ? ' z' : ''}" style="width:24px;padding:0">${i ? `<i${i < 0 ? ' class="now"' : ''}></i>` : SIGN.here}</span><span style="width:92px">${x.day}</span><div class="name${i === s ? ' sel' : ''}" style="width:236px;padding-left:5px">${icon(x.icon, 16, i === s ? 'tinted' : '')}<b class="cut${i === s ? ' dots' : ''}">${esc(x.msg)}</b></div><span style="width:72px">${x.on}</span><span style="width:104px">${i < 0 ? '' : !i ? 'You are here' : x.boot ? 'Needs a restart' : 'Right away'}</span></div>`;
    return `<div class="band line tools">${grip}${tool('back', 'Back', { go: 'nothing' })}${tool('forward', 'Forward', { off: 1 })}${stroke}${tool('diff', 'Show diff', { go: 'nothing' })}</div>
      <div class="sunken" style="margin:4px 8px 0;height:186px;flex:none">${head(cols)}<div style="padding-top:1px">${(n ? row({ day: 'Now', msg: n === 1 ? '1 change is not committed' : n + ' changes are not committed', on: 'desktop', icon: 'changes' }, -1) : '') + VERSIONS.map(row).join('')}</div></div>
      <div class="sunken grow" style="margin:6px 8px 0;padding:7px 10px;line-height:16px;overflow:hidden">${s < 0 ? `<p><b>Not committed</b></p><div style="margin-top:6px">${l.map(c => `<p>${c.t}</p>`).join('')}</div>` : `<p><b>${esc(v.msg)}</b></p><p>${v.day} ${v.time}, made on ${v.on}</p><div style="margin-top:6px">${v.did.slice(0, 3).map(t => `<p>${t}</p>`).join('')}</div><p style="margin-top:6px">${s ? v.go + (v.boot ? ' It needs a restart.' : '') : 'This is the version you are using.'}</p>`}</div>
      <div class="row" style="padding:7px 8px 8px"><span class="grow" style="line-height:22px">Earlier versions stay on the disk for 7 days</span>${btn('Go to this version', s > 0 && v.boot ? 'restart' : 'nothing', { def: 1, off: s < 1, w: 122 })}</div>`;
  }
};
Object.assign(DO, { version(i, el, f) { here(f).at = +i; }, restart() { if (!S.frames.some(f => f.type === 'restart')) open(530, 330, ...WIN.restart.size, 'restart'); } });
WIN.restart = {
  size: [410, 152], title: () => 'Restart', dialog: 1,
  body: (d, f) => message('warning', 'The new kernel starts after a restart.', (l => l.length ? l.slice(0, -1).join(', ') + (l.length > 1 ? ' and ' : '') + l[l.length - 1] + ' are temporary and will be erased.' : 'Everything in Home is kept.')(items('~').filter(i => i.temp).map(i => i.n)), [btn('Restart now', 'close:' + f.n, { w: 95 }), btn('Show in Explorer', 'go:~', { w: 117 }), btn('Later', 'close:' + f.n, { w: 95, def: 1, focus: 1 })])
};

/* ---------- Software ---------- */
WIN.software = {
  size: [730, 546], icon: () => 'software', title: () => 'Software',
  body(d, f) {
    const mine = ['firefox', 'blender'], l = Object.keys(APPS).filter(k => !d.tab || mine.includes(k)), s = l.includes(d.sel) ? d.sel : l[0], [n, what, ic, size, by, ver, long] = APPS[s], has = mine.includes(s);
    return menubar(f, ['File', 'Show', 'Help']) + `<div class="col grow" style="padding:7px 8px 8px"><div class="row" style="gap:8px;margin-bottom:11px"><span style="line-height:20px">Find an app</span>${field(d.q || '', { w: 230, key: 'q' })}<span class="grow right" style="line-height:20px">Well-known apps first. Search finds 112,000 more.</span></div>
      ${tabs(['Everything', 'Installed'], d.tab || 0, 'tab')}<div class="sheet grow row" style="gap:14px">${scroll(l.map(k => `<div class="app${k === s ? ' sel' : ''}" data-do="app:${k}">${icon(APPS[k][2], 32, k === s ? 'tinted' : '')}<div class="grow"><p><span class="lbl${k === s ? ' dots' : ''}">${APPS[k][0]}</span></p><p class="cut">${APPS[k][1]}</p></div>${mine.includes(k) ? '<em>Installed</em>' : ''}</div>`).join(''), 'width:340px', 'sunken')}
      <div class="col grow" style="line-height:16px"><div class="row" style="gap:12px">${icon(ic, 32)}<div class="grow" style="margin-top:-1px"><h3>${n}</h3><p>${what}</p></div></div><div class="btns" style="justify-content:flex-start;margin:12px 0">${btn('Try', 'nothing')}${has ? btn('Remove', 'nothing') + btn('Open', 'nothing', { def: 1 }) : btn('Install', 'nothing', { def: 1 })}</div>
      ${s === 'blender' ? '<div class="shot sunken"><div></div></div>' : ''}<p>${long}</p><div class="facts" style="margin-top:10px"><span>Version</span><span>${ver}</span><span>Size</span><span>${size}</span><span>Made by</span><span>${by}</span></div><div class="grow"></div><p>Try runs it once and throws its settings away.</p></div></div></div>`;
  }
};
Object.assign(DO, { tab(i, el, f) { here(f || front()).tab = +i; }, app(k, el, f) { here(f).sel = k; } });

/* ---------- Signing in ---------- */
WIN.signin = {
  size: [404, 279], title: () => 'Sign in', dialog: 1, bare: 1,
  body: d => `<div class="banner">${icon('doma', 64)}<div><h1>Doma</h1><p>Version 1.0</p></div><div class="fade"></div></div><div class="col grow" style="padding:16px 16px 12px"><div class="ask"><span>Name</span>${field('Ana', { key: 'name' })}<span>Password</span><div class="grow row caret">${field('workshop', { key: 'pw', pass: 1 })}</div><span>Computer</span><span>desktop</span></div><div class="grow"></div>
    ${line}<div class="row" style="margin-top:11px"><div class="lang">EN</div><span class="grow" style="line-height:22px">English (US)</span><div class="btns">${btn('Sign in', 'nothing', { def: 1, w: 80 })}${btn('Restart', 'nothing', { w: 80 })}${btn('Shut down', 'nothing', { w: 80 })}</div></div></div>`
};

/* ---------- Menus ---------- */
const MENU = {
  main: () => [
    { t: 'Apps', icon: 'apps', sub: [['Firefox', 'browser', 'launch:browser'], ['Blender', 'app3d'], ['Terminal', 'terminal', 'launch:terminal'], ['Text Editor', 'editor', 'launch:script'], ['Viewer', 'viewer'], ['Share', 'share']].map(([t, i, go]) => ({ t, icon: i, go })) },
    { t: 'Recent files', icon: 'recent', sub: [['script.txt', 'text'], ['studio-notes.txt', 'text'], ['harbor.jpg', 'image'], ['budget.ods', 'sheet'], ['walk-02.mp4', 'video']].map(([t, i]) => ({ t, icon: i })) }, '-',
    { t: 'Explorer', icon: 'explorer', go: 'launch:explorer' }, { t: 'Software', icon: 'software', go: 'launch:software' }, { t: 'Settings', icon: 'settings', go: 'launch:settings' }, '-',
    { t: 'Search', icon: 'search' }, { t: 'History', icon: 'history', go: 'launch:history' }, { t: 'Updates', icon: 'updates' }, { t: 'About Doma', icon: 'doma', go: 'launch:about' }, '-',
    { t: 'Lock', icon: 'lock' }, { t: 'Shut down…', icon: 'shutdown' }],
  /* What can be done with a file: in the right-click menu, and with its keys in File */
  item(d) {
    const p = d.sel, k = !temporary(p), r = repo(p), up = upper(p), held = k && (!KEPT.includes(p) || !!r);
    if (p[0] === '/') return [{ t: 'Open', bold: 1, go: 'go:' + p }];
    return [{ t: 'Open', bold: 1, go: 'go:' + p }, { t: 'Open in new window', go: 'window:' + p }, { t: 'Open in Terminal', go: 'launch:terminal' }, '-', { t: 'Keep after restart', on: k, off: held, go: 'keep:' + p }, { t: 'Include in repository', on: !!r, off: !!repo(up), go: `repo:${p}|${r ? '' : 'Included'}` }, { t: 'Encrypted', on: r === 'Encrypted', off: !!repo(up), go: `repo:${p}|${r === 'Encrypted' ? 'Included' : 'Encrypted'}` }, { t: 'Earlier versions…', off: !r, go: 'earlier:' + p }, '-', { t: 'Cut' }, { t: 'Copy' }, '-', { t: 'Rename', go: 'rename:' + p }, { t: 'Duplicate' }, { t: 'Move to Trash' }, '-', { t: 'Properties', go: 'props:' + p }];
  },
  system: f => [{ t: 'Restore', off: !f.max && !f.min, go: (f.max ? 'max:' : 'show:') + f.n }, { t: 'Minimize', off: f.min, go: 'min:' + f.n }, { t: 'Maximize', off: f.max || WIN[f.type].fixed, go: 'max:' + f.n }, '-', { t: 'Close', bold: 1, k: 'Alt+W', go: 'close:' + f.n }],
  of(f, name) {
    const d = f.d, close = { t: 'Close', k: 'Alt+W', go: 'close:' + f.n }, files = f.type === 'explorer', none = !d.sel, keys = { Open: 'Alt+O', Cut: 'Alt+X', Copy: 'Alt+C', Rename: 'F2', Duplicate: 'Alt+D', 'Move to Trash': 'Alt+T', Properties: 'Alt+Enter' };
    return { File: files ? [{ t: 'New folder', k: 'Alt+N' }, '-', ...(none ? [{ t: 'Open', k: 'Alt+O', off: 1 }] : MENU.item(d).map(i => (i === '-' ? i : { ...i, bold: 0, k: keys[i.t] }))), '-', close] : [{ t: 'New', k: 'Alt+N' }, { t: 'Open…', k: 'Alt+O' }, { t: 'Save', k: 'Alt+S' }, '-', close],
      Terminal: [{ t: 'Clear', k: 'Alt+K' }, '-', close], Edit: [{ t: 'Undo', k: 'Alt+Z', off: 1 }, '-', { t: 'Cut', k: 'Alt+X', off: none }, { t: 'Copy', k: 'Alt+C', off: none }, { t: 'Paste', k: 'Alt+V', off: 1 }, '-', { t: 'Select all', k: 'Alt+A' }], Font: [{ t: 'Bold' }, { t: 'Italic', k: 'Alt+I' }, { t: 'Underline', k: 'Alt+U' }],
      View: [...VIEWS.map(([v, t]) => ({ t, dot: (d.view || 'icons') === v, go: 'view:' + v })), '-', { t: 'Folders', on: d.tree, go: 'folders' }], Tools: [{ t: 'Cleared away…' }, '-', { t: 'Storage…', go: 'set:storage' }],
      Show: [{ t: 'Everything', dot: !d.tab, go: 'tab:0' }, { t: 'Installed', dot: d.tab, go: 'tab:1' }], Help: [{ t: 'About Doma', go: 'launch:about' }] }[name] || [];
  }
};
