/* Fake data, the profile as a flat map, and the words Doma uses for every change. */
const APPS = {
  firefox: { n: 'Firefox', d: 'Web browser', long: 'Browse the web, with tabs, reader view and add-ons.', size: '312 MB', by: 'Mozilla' },
  blender: { n: 'Blender', d: '3D modelling, animation and rendering', long: 'Model, animate and render in 3D. Edit video, draw in 2D and add effects, all in one app.', size: '1.4 GB', by: 'Blender Foundation' },
  gimp: { n: 'GIMP', d: 'Photo and image editor', long: 'Retouch photos, compose images and paint.', size: '420 MB', by: 'The GIMP Team' },
  inkscape: { n: 'Inkscape', d: 'Vector drawing', long: 'Draw logos, diagrams and illustrations that stay sharp at any size.', size: '380 MB', by: 'Inkscape Project' },
  libreoffice: { n: 'LibreOffice', d: 'Documents, tables and slides', long: 'Write letters, calculate tables and prepare slides.', size: '1.1 GB', by: 'The Document Foundation' },
  thunderbird: { n: 'Thunderbird', d: 'Mail and calendar', long: 'All your mail accounts and calendars in one window.', size: '290 MB', by: 'MZLA' },
  vlc: { n: 'VLC', d: 'Plays almost any film or sound file', long: 'Plays files, discs and streams without looking for extra parts.', size: '210 MB', by: 'VideoLAN' },
  audacity: { n: 'Audacity', d: 'Record and edit sound', long: 'Record a voice, cut it and clean it up on several tracks.', size: '96 MB', by: 'Audacity Team' },
  obs: { n: 'OBS Studio', d: 'Record or stream your screen', long: 'Mix windows, cameras and sound into one recording or stream.', size: '340 MB', by: 'OBS Project' },
  signal: { n: 'Signal', d: 'Private messages and calls', long: 'Messages and calls that only you and the other side can read.', size: '260 MB', by: 'Signal Foundation' },
  steam: { n: 'Steam', d: 'Games and their community', long: 'Buy, install and play games.', size: '780 MB', by: 'Valve' }
};
const SYS = { files: 'Files', software: 'Software', settings: 'Settings', history: 'History', updates: 'Updates', share: 'Share', terminal: 'Terminal', editor: 'Text Editor' };
const appName = a => (APPS[a] || {}).n || SYS[a] || a;
const NIGHT = { off: 'Off', warm: 'Warm', warmer: 'Warmer' };

const FS = {
  '~': [['Desktop', 'folder', '4 items', 'Today 13:20'], ['Documents', 'folder', '31 items', 'Yesterday'], ['Downloads', 'folder', '12 items', 'Today 09:41'], ['Music', 'folder', '208 items', '2 December'], ['Pictures', 'folder', '640 items', 'Yesterday'], ['Projects', 'folder', '9 items', 'Today 13:52'], ['Videos', 'folder', '17 items', '9 December'],
    ['studio-notes.txt', 'text', '3 KB', 'Today 11:06'], ['recovery-codes.txt', 'key', '1 KB', '4 November'], ['Builds', 'folder', '5 items', 'Today 10:15'], ['Renders', 'folder', '88 items', 'Today 12:30'], ['Scratch', 'folder', '7 items', 'Today 13:58'], ['shopping.txt', 'text', '1 KB', 'Yesterday']],
  '~/Projects': [['blueprints', 'folder', '6 items', '18 December'], ['film', 'folder', '24 items', 'Today 13:52'], ['sketches', 'folder', '41 items', 'Yesterday'], ['blocks.blend', 'model', '6.2 MB', 'Today 12:44'], ['budget.ods', 'table', '48 KB', '11 December'], ['contract.pdf', 'pdf', '310 KB', '3 December'], ['logo.png', 'image', '120 KB', '28 November'], ['voice-over.flac', 'audio', '9.1 MB', 'Yesterday'], ['shots.toml', 'toml', '1 KB', 'Today 11:30']],
  '~/Scratch': [['test-render', 'folder', '120 items', 'Today 13:58'], ['old-export.zip', 'archive', '81 MB', 'Today 11:12'], ['walk-01.mp4', 'video', '34 MB', 'Today 12:51'], ['walk-02.mp4', 'video', '36 MB', 'Today 13:40'], ['frame.png', 'image', '2.1 MB', 'Today 13:41'], ['ideas.txt', 'text', '2 KB', 'Today 10:02'], ['numbers.ods', 'table', '18 KB', 'Today 09:20']],
  '~/Pictures': [['harbor.jpg', 'image', '3.4 MB', '6 October'], ['meadow.jpg', 'image', '2.9 MB', '2 June'], ['family.jpg', 'image', '5.0 MB', '24 August'], ['Screenshots', 'folder', '64 items', 'Today 09:12'], ['Camera', 'folder', '512 items', '20 December'], ['poster.png', 'image', '1.8 MB', '1 December']],
  '~/Documents': [['Letters', 'folder', '11 items', '12 December'], ['Taxes', 'folder', '16 items', '30 November'], ['invoice-114.pdf', 'pdf', '92 KB', 'Yesterday'], ['plan-2027.ods', 'table', '61 KB', '20 December'], ['reading-list.txt', 'text', '2 KB', '8 December']],
  '~/.ssh': [['id_doma', 'key', '1 KB', '30 November'], ['id_studio', 'key', '1 KB', '4 May'], ['known_hosts', 'text', '3 KB', '12 December']],
  '~/Projects/film': [['shots', 'folder', '212 items', 'Today 13:52'], ['script.txt', 'text', '14 KB', 'Yesterday'], ['storyboard.pdf', 'pdf', '8.8 MB', '17 December'], ['robot.blend', 'model', '11 MB', 'Today 12:44'], ['trailer.mp4', 'video', '48 MB', '19 December'], ['.env', 'key', '1 KB', '2 December']]
};
const FS_NEW = JSON.stringify(FS);            // Reset puts every file back
const DEFAULT_FS = [['notes.txt', 'text', '2 KB', 'Yesterday'], ['sketch.png', 'image', '640 KB', '18 December'], ['archive', 'folder', '3 items', '2 December']];
const LOCK = '2026-12-14';

const baseModel = () => ({
  wallpaper: 'default', nightlight: 'warm', 'app:firefox': 'all', 'svc:printing': true, 'svc:ssh': false, 'svc:tailscale': false, 'svc:search-index': true,
  'keep:~/Desktop': true, 'keep:~/Downloads': true, 'keep:~/Music': true, 'keep:~/Pictures': true, 'keep:~/Videos': true, 'keep:~/Documents': true, 'keep:~/Projects': true, 'keep:~/.ssh': true,
  'file:~/studio-notes.txt': 'include', 'file:~/recovery-codes.txt': 'encrypted', 'file:~/Projects': 'include', 'file:~/Projects/contract.pdf': 'encrypted',
  'cut:Super+Return': 'terminal', 'cut:Super+E': 'files', lock: LOCK, 'days:versions': 7, 'days:cleared': 7
});
const without = (m, ...ks) => { m = { ...m }; ks.forEach(k => delete m[k]); return m; };
function firstVersions() {
  const a = baseModel(), b = { ...a, nightlight: 'off' }, c = without({ ...b, 'svc:printing': false }, 'app:firefox'), d = { ...c, lock: '2026-11-30' }, e = without({ ...d, wallpaper: 'meadow' }, 'cut:Super+E', 'file:~/Projects'), f = without({ ...e, 'svc:search-index': false }, 'cut:Super+Return');
  return [
    { m: a, msg: 'Warmer evenings', day: 'Today', time: '09:12', on: 'desktop', pushed: true }, { m: b, msg: 'Firefox and printing', day: 'Monday', time: '18:40', on: 'desktop', pushed: true },
    { m: c, msg: 'System update', day: 'Monday', time: '08:05', on: 'thinkpad', pushed: true, boot: true }, { m: d, msg: 'Plain blue wallpaper', day: '12 Dec', time: '21:17', on: 'desktop', pushed: true },
    { m: e, msg: 'Terminal shortcut', day: '30 Nov', time: '15:33', on: 'desktop', pushed: true }, { m: f, msg: 'Start fresh', day: '30 Nov', time: '14:02', on: 'desktop', pushed: true }];
}

const base = p => p.split('/').pop();
const keys = c => c.split('+').join(' + ');
const OPENS = { terminal: 'Terminal', files: 'Files', search: 'Search', settings: 'Settings', software: 'Software', history: 'History' };
const where = v => v === 'all' ? 'desktop and thinkpad' : v;
const SVC = { printing: 'Printing', ssh: 'Sign-in from other computers', tailscale: 'Private network', 'search-index': 'Index files for Search' };
const eq = (a, b) => (a === b) || (!a && !b);
const changed = (a, b) => [...new Set([...Object.keys(a), ...Object.keys(b)])].filter(k => !eq(a[k], b[k]));

/* what a change is called, in plain words */
function say(k, from, to) {
  const [t, ...r] = k.split(':'), x = r.join(':');
  if (t === 'app') return !to ? `${appName(x)} removed` : !from ? `${appName(x)} installed on ${where(to)}` : `${appName(x)} now on ${where(to)}`;
  if (t === 'wallpaper') return `Wallpaper: ${to}.jpg`;
  if (t === 'nightlight') return `Night light: ${NIGHT[to].toLowerCase()}`;
  if (t === 'cut') return to ? `${keys(x)} opens ${appName(to)}` : `${keys(x)} opens nothing any more`;
  if (t === 'keep') return to ? `${base(x)} is kept after reboot` : `${base(x)} is no longer kept`;
  if (t === 'file') return to === 'encrypted' ? `${base(x)} included, encrypted` : to ? `${base(x)} included in the repo` : `${base(x)} no longer in the repo`;
  if (t === 'svc') return `${SVC[x]} turned ${to ? 'on' : 'off'}`;
  if (t === 'lock') return 'New versions of Doma and 9 more';
  if (t === 'days') return x === 'versions' ? `Earlier versions stay ${to} days` : `Cleared files stay ${to} days`;
  if (t === 'wifi') return `Password for ${x}, encrypted`;
  if (t === 'only') return to ? `${SCOPES[x].n}: only on desktop` : `${SCOPES[x].n}: same as the others`;
  return k;
}
/* what going from one version to another does */
function going(from, to) {
  const ks = changed(from, to).filter(k => !/^(keep|file|wifi|only):/.test(k)), o = [], cuts = [];
  const gone = ks.filter(k => k.startsWith('app:') && !to[k]).map(k => k.slice(4));
  ks.forEach(k => {
    const [t, x] = [k.split(':')[0], k.split(':').slice(1).join(':')];
    if (t === 'app') o.push(to[k] ? (from[k] ? `changes where ${appName(x)} is` : `brings back ${appName(x)}`) : `removes ${appName(x)}` + (ks.some(q => q.startsWith('cut:') && from[q] === x && !to[q]) ? ' and its shortcut' : ''));
    else if (t === 'cut') { if (!(from[k] && !to[k] && gone.includes(from[k]))) o.push(to[k] ? `adds ${keys(x)} for ${appName(to[k])}` : `removes the shortcut ${keys(x)}`); }
    else if (t === 'wallpaper') o.push(`changes the wallpaper to ${to[k]}.jpg`);
    else if (t === 'nightlight') o.push(to[k] === 'off' ? 'turns night light off' : `sets night light to ${NIGHT[to[k]].toLowerCase()}`);
    else if (t === 'svc') o.push(`turns ${SVC[x].toLowerCase()} ${to[k] ? 'on' : 'off'}`);
    else if (t === 'lock') o.push(to[k] < from[k] ? 'puts back an older system' : 'puts in a newer system');
    else if (t === 'days') o.push(`keeps ${x === 'versions' ? 'earlier versions' : 'cleared files'} for ${to[k]} days`);
  });
  if (!o.length) return 'Going there changes nothing on this computer.';
  return 'Going there ' + (o.length > 1 ? o.slice(0, -1).join(', ') + ' and ' + o[o.length - 1] : o[0]) + '.';
}
const restart = (a, b) => a.lock !== b.lock;

/* "Only on this computer": what the others keep is remembered next to it, so the TOML shows both files */
const SCOPES = { wall: { n: 'Wallpaper', re: /^wallpaper$/ }, cut: { n: 'Shortcuts', re: /^cut:/ }, svc: { n: 'Services', re: /^svc:/ } };
const pick = (m, re) => Object.fromEntries(Object.entries(m).filter(([k]) => re.test(k)));
const shared = m => Object.keys(SCOPES).reduce((o, s) => m['only:' + s] ? { ...Object.fromEntries(Object.entries(o).filter(([k]) => !SCOPES[s].re.test(k))), ...JSON.parse(m['only:' + s]) } : o, m);

/* the TOML behind it */
function toml(here) {
  const m = shared(here);
  const list = (t, f) => Object.keys(m).filter(k => k.startsWith(t + ':') && m[k] && (!f || f(m[k]))).map(k => k.slice(t.length + 1));
  const L = ['schema = 1', 'name = "Animation studio"', 'build = "1.0"', '', '[appearance]', `wallpaper = { file = "assets/${m.wallpaper}.jpg", fit = "fill" }`];
  if (m.nightlight !== 'off') L.push(`night_light = "${m.nightlight}"`);
  L.push('', '[software]', 'apps = [', ...list('app', v => v === 'all').map(a => `  "${a}",`), ']', '', '[services]', ...['printing', 'ssh', 'tailscale', 'search-index'].filter(s => m['svc:' + s]).map(s => `${s} = true`));
  L.push('', '[storage]', `earlier_versions_days = ${m['days:versions']}`, `cleared_files_days = ${m['days:cleared']}`);
  L.push('', '[files]', ...list('file').map(p => `"${p}" = { include = true${m['file:' + p] === 'encrypted' ? ', encrypted = true' : ''} }`));
  L.push('', '[keep]', 'folders = [', ...list('keep').map(p => `  "${p}",`), ']');
  list('cut').forEach(c => L.push('', '[[shortcut]]', `keys = "${c}"`, `open = "${m['cut:' + c]}"`));
  const out = { 'doma.toml': L }, H = [], sect = (...l) => { if (H.length) H.push(''); H.push(...l); };
  const mine = list('app', v => v === 'desktop'), theirs = list('app', v => v === 'thinkpad'), apps = a => ['[software]', 'apps = [', ...a.map(x => `  "${x}",`), ']'];
  if (here.wallpaper !== m.wallpaper) sect('[appearance]', `wallpaper = { file = "assets/${here.wallpaper}.jpg", fit = "fill" }`);
  if (mine.length) sect(...apps(mine));
  const sv = Object.keys(here).filter(k => /^svc:/.test(k) && !!here[k] !== !!m[k]); if (sv.length) sect('[services]', ...sv.map(k => `${k.slice(4)} = ${!!here[k]}`));
  Object.keys(here).filter(k => /^cut:/.test(k) && here[k] && here[k] !== m[k]).forEach(k => sect('[[shortcut]]', `keys = "${k.slice(4)}"`, `open = "${here[k]}"`));
  out['hosts/desktop/doma.toml'] = H; out['hosts/thinkpad/doma.toml'] = theirs.length ? apps(theirs) : [];
  out['flake.lock'] = [`"updated": "${m.lock}"`];
  out['secrets/'] = list('wifi').map(w => `wifi/${w.toLowerCase().replace(/\s/g, '-')}.age   (encrypted)`);
  return out;
}
function diffLines(a, b) {
  const n = a.length, m = b.length, T = Array.from({ length: n + 1 }, () => new Uint16Array(m + 1));
  for (let i = n - 1; i >= 0; i--) for (let j = m - 1; j >= 0; j--) T[i][j] = a[i] === b[j] ? T[i + 1][j + 1] + 1 : Math.max(T[i + 1][j], T[i][j + 1]);
  const o = []; let i = 0, j = 0;
  while (i < n || j < m) { if (i < n && j < m && a[i] === b[j]) { o.push([' ', a[i++]]); j++; } else if (i < n && (j >= m || T[i + 1][j] >= T[i][j + 1])) o.push(['-', a[i++]]); else o.push(['+', b[j++]]); }
  return o;
}
const esc = s => String(s).replace(/[&<>"]/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));
function diffHtml(a, b) {
  const A = toml(a), B = toml(b); let h = '';
  Object.keys(B).forEach(f => {
    const d = diffLines(A[f], B[f]); if (!d.some(x => x[0] !== ' ')) return;
    const near = d.map((_, i) => d.slice(Math.max(0, i - 3), i + 4).some(x => x[0] !== ' '));
    h += `<div class="f">${f}${A[f].length ? '' : '   (new file)'}</div>`; let gap = false;
    d.forEach((x, i) => { if (!near[i]) { if (!gap && i) h += '<div class="soft">  ...</div>'; gap = true; return; } gap = false; h += `<div class="${x[0] === '+' ? 'add' : x[0] === '-' ? 'del' : ''}">${x[0]} ${esc(x[1]) || ' '}</div>`; });
  });
  return h || '<div class="soft" style="padding:12px">Nothing to show. Everything is committed.</div>';
}
