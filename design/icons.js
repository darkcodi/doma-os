/* Workshop icon family.
   Rules: 32-unit grid, 2:1 isometric projection, light from the top left (top lightest, left face middle,
   right face darkest), flat fills only, one dark warm outline outside the shape, one light edge line inside.
   "loose" icons (things that will not survive) get a dashed outline and pale paint. */
(function () {
  const INK = '#2b2620', K = .9, J = .45;
  const n = v => +v.toFixed(2);
  const at = (ox, oy) => (x, y, z = 0) => [n(ox + (x - y) * K), n(oy + (x + y) * J - z)];
  const d = pts => 'M' + pts.map(p => p.join(' ')).join('L');
  const pg = (pts, fill, a = '') => `<path d="${d(pts)}Z" fill="${fill}" ${a}/>`;
  const ln = (pts, c, w = 1, a = '') => `<path d="${d(pts)}" fill="none" stroke="${c}" stroke-width="${w}" stroke-linecap="round" stroke-linejoin="round" ${a}/>`;
  const box = (p, x, y, z, w, dd, h, [t, l, r]) =>
    pg([p(x, y, z + h), p(x + w, y, z + h), p(x + w, y + dd, z + h), p(x, y + dd, z + h)], t) +
    pg([p(x, y + dd, z + h), p(x + w, y + dd, z + h), p(x + w, y + dd, z), p(x, y + dd, z)], l) +
    pg([p(x + w, y + dd, z + h), p(x + w, y, z + h), p(x + w, y, z), p(x + w, y + dd, z)], r);
  const edge = (p, x, y, z, w, dd, h, o = .7) => ln([p(x, y + dd, z + h), p(x + w, y + dd, z + h), p(x + w, y, z + h)], '#fff', .8, `opacity="${o}"`);
  const face = (which, o, inner) => `<g transform="matrix(${which === 'L' ? '.9 .45 0 1' : which === 'R' ? '.9 -.45 0 1' : '.9 .45 -.9 .45'} ${o[0]} ${o[1]})">${inner}</g>`;
  const O = s => ({ s });              // outlined part
  const shade = s => ({ sh: s });      // ground shadow, only at 32 and up
  const r = (x, y, w, h, f, a = '') => `<rect x="${x}" y="${y}" width="${w}" height="${h}" fill="${f}" ${a}/>`;
  const I = {};

  /* ---------- folders and files ---------- */
  const folder = (back, front, side, paper, hi) => {
    const p = at(8.2, 19.4);
    return [
      shade(pg([p(21, 0), p(21, 4), p(26, 1), p(25, -3)], '#000')),
      O(pg([p(0, 0), p(21, 0), p(21, 0, 16), p(10, 0, 16), p(8.6, 0, 18.4), p(1.4, 0, 18.4), p(0, 0, 16.6)], back)),
      pg([p(2, 1.4, 4), p(19.6, 1.4, 4), p(19.6, 1.4, 15), p(2, 1.4, 15)], paper),
      ln([p(2, 1.4, 15), p(19.6, 1.4, 15)], '#fff', .8),
      O(pg([p(21, 0), p(21, 3), p(21, 6.4, 12.4), p(21, 0, 14)], side) + pg([p(0, 3), p(21, 3), p(21, 6.4, 12.4), p(0, 6.4, 12.4)], front)),
      ln([p(.6, 6.3, 11.9), p(20.4, 6.3, 11.9)], hi, 1),
      ln([p(.5, 6, 11.5), p(.5, 3.2, 1)], hi, .8, 'opacity=".7"')
    ];
  };
  I.folder = () => folder('#d2973a', '#f0be5c', '#a87124', '#f7f3e6', '#ffe6ab');
  I.folderloose = () => folder('#e3dccb', '#f7f3e8', '#cdc4ae', '#fff', '#fff');

  const sheet = (inner, band) => {
    const p = at(9, 21.6), o = p(0, 0, 20);
    return [
      shade(pg([p(15, 0), p(15, 1.6), p(20, 0), p(20, -2.4)], '#000')),
      O(pg([p(0, 0), p(15, 0), p(15, 0, 15.4), p(10.6, 0, 20), p(0, 0, 20)], '#fdfcf8') + pg([p(15, 0), p(15, -1.4), p(15, -1.4, 15), p(15, 0, 15.4)], '#b9b4a6')),
      band ? face('L', o, r(0, 0, 3, 20, band)) : '',
      pg([p(10.6, 0, 20), p(10.6, 0, 15.4), p(15, 0, 15.4)], '#cfcabd'),
      ln([p(10.6, 0, 19.6), p(10.6, 0, 15.4), p(14.6, 0, 15.4)], '#77715f', .6),
      face('L', o, inner)
    ];
  };
  const lines = (x, y, c, k) => Array.from({ length: k }, (_, i) => r(x, y + i * 2.4, [9, 8, 9.6, 6, 9, 7][i], 1.1, c)).join('');
  I.text = () => sheet(lines(2.4, 6, '#8a94a0', 5) + r(2.4, 3, 5, 1.4, '#4a5563'));
  I.image = () => sheet(r(1.8, 6, 11.4, 9, '#7fb0d0') + `<path d="M1.8 15V12.4L5 9.6l3 2.6 2-1.6 3.2 2.6V15z" fill="#4f8a55"/><circle cx="10.4" cy="8.2" r="1.3" fill="#ffd45a"/>` + r(1.8, 6, 11.4, 9, 'none', 'stroke="#3b372f" stroke-width=".7"'));
  I.video = () => sheet(r(1.8, 5.6, 11.4, 9.6, '#38342d') + [0, 1, 2, 3].map(i => r(2.6 + i * 2.7, 6.2, 1.6, 1.3, '#e8e3d6') + r(2.6 + i * 2.7, 13.3, 1.6, 1.3, '#e8e3d6')).join('') + r(2.6, 8.4, 9.8, 4, '#c9623c'));
  I.audio = () => sheet(`<path d="M5 14.6V7.4l6-1.4v7" fill="none" stroke="#2f5c8f" stroke-width="1.3"/><ellipse cx="3.9" cy="14.7" rx="1.8" ry="1.4" fill="#2f5c8f"/><ellipse cx="9.9" cy="13.2" rx="1.8" ry="1.4" fill="#2f5c8f"/>`);
  I.table = () => sheet(r(2, 5.4, 11, 10.6, '#e7f0e2') + r(2, 5.4, 11, 2.2, '#4f8a55') + [1, 2, 3].map(i => r(2, 7.4 + i * 2.2, 11, .6, '#7d9b79')).join('') + r(5.4, 5.4, .6, 10.6, '#7d9b79') + r(9.2, 5.4, .6, 10.6, '#7d9b79'));
  I.pdf = () => sheet(r(0, 3, 9, 3.6, '#b8402a') + lines(2.4, 9, '#8a94a0', 4));
  I.toml = () => sheet(`<path d="M5 5.4H3.2v10H5M10 5.4h1.8v10H10" fill="none" stroke="#2f5c8f" stroke-width="1.3"/>` + r(5.6, 7.6, 3.8, 1.2, '#c9623c') + r(5.6, 10, 3, 1.2, '#8a94a0') + r(5.6, 12.4, 3.8, 1.2, '#8a94a0'));
  I.key = () => sheet(`<circle cx="5" cy="9" r="2.4" fill="none" stroke="#a87124" stroke-width="1.6"/><path d="M6.8 10.6l5 4.2M9.6 13l-1.3 1.6M11.4 14.4l-1 1.4" stroke="#a87124" stroke-width="1.5" fill="none"/>`);
  I.model = () => { const q = at(16, 15); return sheet('').concat([O(box(at(15.6, 18.6), 0, 0, 0, 6.6, 6.6, 7, ['#ffc98a', '#ee8a34', '#b75d17'])), edge(at(15.6, 18.6), 0, 0, 0, 6.6, 6.6, 7)]); };
  I.archive = () => { const p = at(16, 14); const c = ['#e8c795', '#cfa063', '#a57a42']; return [shade(pg([p(13, 0), p(13, 13), p(19, 9), p(18, -4)], '#000')), O(box(p, 0, 0, 0, 13, 13, 10, c)), face('T', p(0, 0, 10), r(5, 0, 3, 13, '#f4e6c8')), face('L', p(0, 13, 10), r(5, 0, 3, 4, '#e8d3a9')), edge(p, 0, 0, 0, 13, 13, 10, .6)]; };

  /* ---------- places ---------- */
  I.home = () => {
    const p = at(14.6, 17.4), w = 14, dd = 12;
    return [
      shade(pg([p(w, 0), p(w, dd), p(20, 8), p(20, -3)], '#000')),
      O(box(p, 2.4, 1.6, 10, 2.8, 2.6, 7.4, ['#d98a6c', '#b35a3c', '#87402a'])),
      O(pg([p(0, dd), p(w, dd), p(w, dd, 9), p(0, dd, 9)], '#fbf6e9') + pg([p(w, 0), p(w, dd), p(w, dd, 9), p(w, dd / 2, 16), p(w, 0, 9)], '#d9d1bd')),
      face('L', p(0, dd, 9), r(2.2, 2.6, 4, 4, '#5d86a6') + r(8, 2.6, 4, 4, '#5d86a6') + r(2.2, 2.6, 4, .9, '#9cc0d8') + r(8, 2.6, 4, .9, '#9cc0d8')),
      face('R', p(w, dd, 9), r(4, 2, 4.2, 7, '#7a4a2a') + r(4, 2, 1, 7, '#a06a42')),
      O(pg([p(-1.2, dd + 1.4, 7.6), p(w + 1.2, dd + 1.4, 7.6), p(w + 1.2, dd / 2, 17), p(-1.2, dd / 2, 17)], '#cc4a30') + pg([p(w + 1.2, dd + 1.4, 7.6), p(w + 1.2, dd / 2, 17), p(w + 1.2, dd / 2, 15.2), p(w + 1.2, dd + 1.4, 5.9)], '#8d2c1a') + pg([p(w + 1.2, dd / 2, 17), p(w + 1.2, -1.4, 7.6), p(w + 1.2, -1.4, 5.9), p(w + 1.2, dd / 2, 15.2)], '#8d2c1a')),
      ln([p(-.8, dd / 2, 16.7), p(w + .8, dd / 2, 16.7)], '#f59a80', 1), ln([p(-1, 9.6, 12.4), p(w + 1, 9.6, 12.4)], '#a83a22', .7)
    ];
  };
  I.disk = () => {
    const p = at(14.4, 11.4), c = ['#e6e3da', '#b9b4a8', '#87827559'.slice(0, 7)];
    return [shade(pg([p(17, 0), p(17, 13), p(22, 9), p(21, -4)], '#000')), O(box(p, 0, 0, 0, 17, 13, 6.4, c)),
      face('T', p(0, 0, 6.4), `<circle cx="7.4" cy="6.5" r="5.3" fill="#8e96a0"/><circle cx="7.4" cy="6.5" r="4.6" fill="#c9d1d9"/><path d="M7.4 6.5L3 4.9A4.6 4.6 0 0 1 7 1.9z" fill="#fff"/><circle cx="7.4" cy="6.5" r="1.5" fill="#6d747c"/>` + `<path d="M14.8 11.4L9.6 8" stroke="#4d4a43" stroke-width="1.4"/><circle cx="14.6" cy="11" r="1.3" fill="#6b675d"/>`),
      face('L', p(0, 13, 6.4), r(1.8, 3.2, 3, 1.4, '#58b052')), edge(p, 0, 0, 0, 17, 13, 6.4)];
  };
  I.trash = () => [
    shade('<path d="M23 28l7-3-1.4-4L25 19z" fill="#000"/>'),
    O('<path d="M6.6 7.6L9 26.8c.3 1.7 3.4 3 7 3s6.700-1.300 7-3L25.400 7.600z" fill="#a9b0b4"/><ellipse cx="16" cy="7.200" rx="9.600" ry="4.300" fill="#dfe4e6"/>'),
    '<path d="M16 11.500v18.200c3.600 0 6.700-1.300 7-3L25.400 7.600C24 10 20.400 11.500 16 11.500z" fill="#7c8489"/>',
    '<ellipse cx="16" cy="7.200" rx="8" ry="3.200" fill="#3f4347"/><path d="M8.600 8.400c1.400 1.300 4.200 2 7.400 2s6-.7 7.400-2" fill="none" stroke="#6a7075" stroke-width=".9"/>',
    '<path d="M10 13l1.500 13.600M13.400 14l.6 14.200" stroke="#7c8489" stroke-width="1.100" fill="none"/><path d="M11 13.400l1.400 13.500M14.400 14.200l.5 14" stroke="#e8ecee" stroke-width=".7" fill="none"/><path d="M18.600 14l-.6 14.200M22 13l-1.500 13.600" stroke="#5a6166" stroke-width="1.100" fill="none"/>'
  ];

  /* ---------- machines ---------- */
  const crt = scr => {
    const p = at(11.6, 17), c = ['#f0ece0', '#d8d2c2', '#a59e8c'];
    return [shade(pg([p(16, 0), p(16, 9), p(22, 6), p(21, -3)], '#000')),
      O(box(p, 2, 1, 0, 13, 8, 2.6, ['#c9c3b3', '#b0a997', '#857e6d'])), O(box(p, 0, 0, 2.6, 17, 9, 13, c)),
      face('L', p(0, 9, 15.6), r(1.7, 1.7, 13.6, 9.4, '#4a463d') + r(2.5, 2.5, 12, 7.8, scr[0]) + scr[1] + r(12.6, 11.700, 2, .7, '#58b052')), edge(p, 0, 0, 2.6, 17, 9, 13)];
  };
  I.terminal = () => crt(['#1c2422', '<path d="M4.200 4.200l2.200 1.800-2.200 1.800" stroke="#7ddc7a" stroke-width="1.200" fill="none"/>' + r(7.600, 7.400, 3.400, 1.100, '#7ddc7a')]);
  I.display = () => {
    const p = at(7.200, 19), scr = r(1.200, 1.200, 18.600, 11, '#27476b') + r(1.200, 1.200, 18.600, 4, '#4f86b8') + '<path d="M1.200 12.200L12 1.200h5L6.400 12.200z" fill="#fff" opacity=".16"/>';
    return [shade(pg([p(16, 0), p(16, 8), p(23, 5), p(22, -3)], '#000')), O(box(p, 6, 0, 0, 9, 8, 1.400, ['#d8d3c7', '#aaa598', '#7e796d'])), O(box(p, 9, 2, 1.400, 3, 2, 4, ['#aaa', '#8d887c', '#6a665c'])),
      O(box(p, 0, 2.400, 4.600, 21, 2, 13.600, ['#efece4', '#c5c0b4', '#8a8578'])), face('L', p(0, 4.400, 18.200), scr), edge(p, 0, 2.400, 4.600, 21, 2, 13.600)];
  };
  I.laptop = () => {
    const p = at(11, 16.500), c = ['#d5d1c7', '#a39e92', '#78736a'];
    return [shade(pg([p(17, 0), p(17, 12), p(22, 9), p(21, -3)], '#000')), O(box(p, 0, 0, 0, 17, 11.400, 1.800, c)),
      face('T', p(0, 0, 1.800), r(1.600, 2.200, 13.800, 4.800, '#5b574e') + [0, 1, 2].map(i => r(1.600, 3.400 + i * 1.600, 13.800, .4, '#8a8578')).join('') + r(6, 8, 5, 2.400, '#b9b4a8')),
      O(pg([p(0, 0, 1.800), p(17, 0, 1.800), p(17, -3, 14), p(0, -3, 14)], '#3f3c36') + pg([p(17, 0, 1.800), p(17, -1, 1.800), p(17, -4, 14), p(17, -3, 14)], '#26241f')),
      pg([p(1.200, -.4, 3.200), p(15.800, -.4, 3.200), p(15.800, -2.800, 12.900), p(1.200, -2.800, 12.900)], '#3f74a6'), pg([p(1.200, -1.600, 8.500), p(8, -2.800, 12.900), p(1.200, -2.800, 12.900)], '#8ab6d8')];
  };
  I.computers = () => I.laptop();

  /* ---------- Doma's apps ---------- */
  I.files = () => {
    const p = at(16.600, 18.400), c = ['#dbe3e8', '#9fb0bc', '#6d7f8c'];
    return [shade(pg([p(12, 0), p(12, 11), p(18, 7), p(17, -4)], '#000')), O(box(p, 0, 0, 0, 12, 11, 17, c)), edge(p, 0, 0, 0, 12, 11, 17),
      face('L', p(0, 11, 17), r(1.200, 1.300, 9.600, 6.200, '#b7c5cf', 'stroke="#52626d" stroke-width=".7"') + r(4, 3.600, 4, 1.300, '#3d4a53') + r(1.200, 9.200, 9.600, 6.400, '#33404a')),
      O(box(p, 1.200, 11, 1.400, 9.600, 5, 5.200, ['#4a5a65', '#b7c5cf', '#7d8f9c'])),
      pg([p(2, 12.200, 6), p(10, 12.200, 6), p(10, 12.200, 9.400), p(6, 12.200, 9.400), p(5.400, 12.200, 10.200), p(2, 12.200, 10.200)], '#f0be5c', 'stroke="#7a5418" stroke-width=".6"'),
      pg([p(2, 14, 6), p(10, 14, 6), p(10, 14, 8.600), p(2, 14, 8.600)], '#ffdf9a', 'stroke="#7a5418" stroke-width=".6"'),
      pg([p(1.200, 16, 6.600), p(10.800, 16, 6.600), p(10.800, 16, 1.400), p(1.200, 16, 1.400)], '#b7c5cf'), face('L', p(1.200, 16, 6.600), r(2.800, 1.600, 4, 1.300, '#3d4a53')),
      ln([p(1.200, 16, 6.500), p(10.800, 16, 6.500)], '#fff', .8)];
  };
  I.settings = () => {
    const p = at(14, 13), c = ['#e9e5db', '#c3bdaf', '#8d8778'], kn = (u, v, col) => { const q = [p(u, v, 7.400)]; return O(box(p, u, v, 7, 2.800, 2, 2.200, col)); };
    return [shade(pg([p(17, 0), p(17, 13), p(23, 9), p(22, -4)], '#000')), O(box(p, 0, 0, 0, 17, 13, 7, c)), edge(p, 0, 0, 0, 17, 13, 7),
      face('T', p(0, 0, 7), [2.600, 6.900, 11.200].map(x => r(x + .9, 1.600, 1.100, 9.800, '#6f6a5e')).join('')),
      kn(2.600, 7, ['#ff9d84', '#d2492f', '#8f2c19']), kn(6.900, 2.600, ['#ffe28a', '#f0b429', '#a97a10']), kn(11.200, 5.400, ['#9cc4e6', '#3f79b0', '#265075']),
      face('L', p(0, 13, 7), r(2, 3, 8, 1.200, '#8d8778') + r(13, 2.600, 2, 2, '#58b052'))];
  };
  I.software = () => {
    const p = at(16, 17.200), A = '#dcb478', B = '#c3955a', C = '#946a38', w = 12;
    return [shade(pg([p(w, 0), p(w, w), p(18, 8), p(17, -4)], '#000')),
      O(pg([p(0, 0, 9), p(w, 0, 9), p(w, 0, 0), p(0, 0, 0)], '#8a6334') + pg([p(0, 0, 9), p(0, w, 9), p(0, w, 0), p(0, 0, 0)], '#a87b44') + pg([p(0, 0, 9), p(w, 0, 9), p(w + 1, -3.400, 11.500), p(1, -3.400, 11.500)], B) + pg([p(0, 0, 9), p(0, w, 9), p(-3.400, w + .5, 11.500), p(-3.400, 1, 11.500)], A)),
      O(box(p, 1.600, 1.600, 7, 5, 5, 7, ['#a8cdec', '#4a86bf', '#2b5a86'])), O(box(p, 6.400, 4, 6, 4.600, 4.600, 5.600, ['#ff9f86', '#d44e34', '#932f1b'])), O(box(p, 1.600, 6.600, 5, 4.400, 4.400, 6, ['#ffe594', '#f2b930', '#ab7d12'])),
      O(pg([p(0, w, 9), p(w, w, 9), p(w, w, 0), p(0, w, 0)], A) + pg([p(w, w, 9), p(w, 0, 9), p(w, 0, 0), p(w, w, 0)], C)),
      face('L', p(0, w, 9), r(3, 3.200, 6, 3.600, '#f6ecd6') + r(4, 4.400, 4, .9, '#8a6334')), ln([p(0, w, 8.700), p(w, w, 8.700), p(w, 0, 8.700)], '#fff', .8, 'opacity=".65"')];
  };
  const arrowUp = (cx, cy, c1, c2) => O(`<path d="M${cx} ${cy}l6.400 7h-3.600v6.400h-5.600V${cy + 7}h-3.600z" fill="${c1}"/>`);
  I.updates = () => {
    const p = at(15, 12.600), c = ['#e6e3da', '#bcb7aa', '#8a8578'];
    return [shade(pg([p(14, 0), p(14, 14), p(20, 10), p(19, -4)], '#000')), O(box(p, 0, 0, 0, 14, 14, 9, c)), face('T', p(0, 0, 9), r(5.200, 0, 3.600, 14, '#f7f5ef')), face('L', p(0, 14, 9), r(5.200, 0, 3.600, 9, '#d6d1c5')), edge(p, 0, 0, 0, 14, 14, 9),
      O('<path d="M21.600 12.600l7 7.600h-4v8.200h-6v-8.200h-4z" fill="#5aa84f"/>'), '<path d="M21.600 14l-5 5.500M19.300 20.200v7.500" stroke="#c4ebb9" stroke-width="1" fill="none"/><path d="M24.200 20.500v7.500" stroke="#2f7327" stroke-width="1"/>'];
  };
  I.history = () => {
    const p = at(9, 15.500), o = p(7.700, 3, 2.700), ob = p(7.700, 0, 2.700);
    const ticks = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11].map(i => { const a = i * Math.PI / 6; return `<path d="M${n(Math.sin(a) * 6.600)} ${n(-Math.cos(a) * 6.600)}L${n(Math.sin(a) * 7.600)} ${n(-Math.cos(a) * 7.600)}" stroke="#4a463d" stroke-width="${i % 3 ? .6 : 1.200}"/>`; }).join('');
    return [shade(pg([p(17, 2), p(14, 4), p(20, 3), p(21, -1)], '#000')),
      O(face('L', p(8.600, -1, 1), '<circle r="10.800" fill="#8a6a3a"/>') + face('L', p(8.600, 2, 1), '<circle r="10.800" fill="#d9a552"/>')),
      face('L', p(8.600, 2, 1), '<circle r="9" fill="#7c5a28"/><circle r="8.500" fill="#fffdf6"/><path d="M-8.500 0A8.500 8.500 0 0 1 4 -7.500" fill="none" stroke="#d8d2c0" stroke-width="1.200"/>' + ticks + '<path d="M0 0L-4.200-2.600M0 0V-5.800" stroke="#2b2620" stroke-width="1.300" stroke-linecap="round"/><path d="M0 0L4.500 3" stroke="#cc4a30" stroke-width=".8"/><circle r="1.100" fill="#2b2620"/>')];
  };
  I.share = () => {
    const p = at(13.600, 15.600), c = ['#e8c795', '#cfa063', '#a57a42'];
    return [shade(pg([p(12, 0), p(12, 12), p(17, 9), p(16, -3)], '#000')), O(box(p, 0, 0, 0, 12, 12, 8.600, c)), face('T', p(0, 0, 8.600), r(4.500, 0, 3, 12, '#f4e6c8')), face('L', p(0, 12, 8.600), r(4.500, 0, 3, 3.600, '#e8d3a9')), edge(p, 0, 0, 0, 12, 12, 8.600, .6),
      O('<path d="M13 14.500C13 8.500 16.500 6 21 6V2l8.600 7L21 16v-4.200c-3 0-5.200.8-8 2.700z" fill="#3f79b0"/>'), '<path d="M14.200 12.500C15 9 17.500 7.200 21.800 7.200V4.300l5.500 4.500" stroke="#a9cdec" stroke-width="1" fill="none"/>'];
  };
  /* An outline in the plane of a front, from y0 to y1 deep. Colors: front, roof, wall on the right. */
  const prism = (p, out, y0, y1, [f, s, r]) => out.map((q, i) => { const e = out[(i + 1) % out.length], nx = e[1] - q[1], nz = q[0] - e[0]; return nx + .9 * nz > .01 ? pg([p(q[0], y1, q[1]), p(e[0], y1, e[1]), p(e[0], y0, e[1]), p(q[0], y0, q[1])], Math.abs(nz) < .01 ? r : s) : ''; }).join('') + pg(out.map(([x, z]) => p(x, y1, z)), f);
  const gable = (x, w, h, k) => [[x, 0], [x + w, 0], [x + w, h], [x + w / 2, h + k], [x, h]];
  const STREET = [['#4a84bd', '#33659a', '#254d7a', '#a9cdec'], ['#ffc81f', '#dda40f', '#b78304', '#ffeeb0'], ['#d9553a', '#b8402a', '#93301e', '#f5b3a2']];
  I.doma = size => {          /* the logo: дома, three houses on one street. Small, they have no windows */
    if (size < 28) {
      const p = at(9.600, 15.200), d = 5;
      return [[0, 7.700, 9, 5.200], [7.700, 8.600, 13.800, 5.800], [16.300, 7.700, 9, 5.200]].map(([x, w, h, k], i) => O(prism(p, gable(x, w, h, k), 0, d, STREET[i])));
    }
    const p = at(10.200, 15.400), d = 6.400, out = [shade(pg([p(22.200, 0), p(22.200, d), p(27, 3), p(26, -3)], '#000'))];
    [[0, 7.200, 9.200, 4.200], [7.200, 7.800, 13.200, 4.600], [15, 7.200, 9.800, 4.200]].forEach(([x, w, h, k], i) => {
      const panes = z => r(x + 1.500, -z, 1.700, 2.400, '#fff3c4') + r(x + w - 3.200, -z, 1.700, 2.400, '#fff3c4');
      out.push(O(prism(p, gable(x, w, h, k), 0, d, STREET[i])), ln([p(x + .5, d, .6), p(x + .5, d, h - .1), p(x + w / 2, d, h + k - .6)], STREET[i][3], .8),
        face('L', p(0, d), r(x + w / 2 - 1.200, -4, 2.400, 4, INK) + panes(h - .600) + (i === 1 ? panes(h - 4.600) : '')));
    });
    return out;
  };
  I.about = I.doma;
  I.editor = () => sheet(lines(2.400, 5, '#8a94a0', 5)).concat([O('<path d="M29.400 9.800L17.800 24.600l-4.200 2.600 1-4.800L26.200 7.600c1.500-1.500 4.600.7 3.200 2.200z" fill="#f2b930"/>'), '<path d="M26.400 7.500c1.500-1.300 4.400.8 3 2.300l-1.500 1.900-3.100-2.200z" fill="#d2492f"/><path d="M14.600 22.400l3.200 2.200-4.200 2.600z" fill="#f3dfbd"/><path d="M14.300 24.800l1.100 1.200-1.800 1.200z" fill="#2b2620"/><path d="M25 9.700L15.300 22" stroke="#ffe9a8" stroke-width="1.100"/>']);
  I.viewer = () => { const p = at(5.600, 17); return [shade(pg([p(20, 0), p(20, 2), p(24, 1), p(24, -2)], '#000')), O(box(p, 0, 0, 0, 21, 2, 14.500, ['#e2b56e', '#b9803a', '#7f5420'])), face('L', p(0, 2, 14.500), r(2, 2, 17, 10.500, '#f7f3e8') + r(3.400, 3.400, 14.200, 7.700, '#7fb0d0') + '<path d="M3.400 11.100V9l4-3 3.600 3 2.600-1.800 4 2.600v1.300z" fill="#4f8a55"/><circle cx="14" cy="5.600" r="1.200" fill="#ffd45a"/>'), edge(p, 0, 0, 0, 21, 2, 14.500)]; };
  I.appearance = I.viewer;

  /* ---------- well-known apps, as stand-ins ---------- */
  I.firefox = () => [shade('<path d="M22 27c4 0 8-2 8-4s-3-4-6-5z" fill="#000"/>'), O('<circle cx="15.500" cy="16" r="12.600" fill="#3f79b0"/>'),
    '<path d="M4.500 11.500C7 6 12 3.800 17 4.400c3 .4 5.600 1.800 7.500 3.900-4.500-1.300-6 .8-9.500 1.600-4 .9-7 .2-10.500 1.600z" fill="#8fc3e8"/><path d="M8 14c3-1 5 .5 7 0s3 1.500 2 3.500-4 1.500-4.500 4-2.500 1.500-3.500-1S6.500 15 8 14zM20 10.500c1.500-1 4 0 5 1.500s-.5 3-2.500 2.500-4-3-2.500-4z" fill="#79b069"/>',
    O('<path d="M27.800 12.500c2 7-2.300 15.800-10.300 16.600C10 29.800 4 25 3 18.500c2 3.500 5.500 6 10 5.700 6-.4 9.500-4 10-9 .2-2-.3-4-1.300-5.800 3 .2 5.300 1.500 6.100 3.100z" fill="#f07c2a"/>'), '<path d="M26.800 13.500c1.300 6-2.500 13-9.500 14" stroke="#ffc58a" stroke-width="1.100" fill="none"/><path d="M5 21.500c3 3.500 7 4.500 11 3.500" stroke="#b34d12" stroke-width="1" fill="none"/>'];
  I.blender = () => { const p = at(16, 10.400), q = at(16, 11.500); return [O(box(p, -1.500, -1.500, -5, 17, 17, 1.400, ['#5a646c', '#3f474d', '#2b3136'])), face('T', p(-1.500, -1.500, -3.600), [1, 2, 3].map(i => r(i * 4.250 - .2, 0, .4, 17, '#8a959d') + r(0, i * 4.250 - .2, 17, .4, '#8a959d')).join('')),
    shade(pg([q(12, 2, -2.500), q(12, 11, -2.500), q(15, 8, -2.500), q(15, 0, -2.500)], '#000')), O(box(q, 1.600, 1.600, -2.500, 9.800, 9.800, 10.400, ['#ffc27a', '#f08a2c', '#b45a12'])), edge(q, 1.600, 1.600, -2.500, 9.800, 9.800, 10.400, .85),
    O('<circle cx="24" cy="21" r="5" fill="#3f79b0"/>'), '<path d="M20.500 21.200A3.700 3.700 0 0 1 24.300 17.300" stroke="#b9dcf5" stroke-width="1.300" fill="none" stroke-linecap="round"/>']; };
  I.gimp = () => { const p = at(6, 16); return [shade(pg([p(20, 0), p(20, 2), p(24, 1), p(24, -2)], '#000')), O(box(p, 0, 0, 0, 20, 1.600, 14, ['#fff', '#fbf8ef', '#c4bdac'])), face('L', p(0, 1.600, 14), '<path d="M3 10c2-6 5-7 8-4s4 3 6-1" stroke="#5aa84f" stroke-width="2.200" fill="none"/><circle cx="5" cy="4.500" r="1.800" fill="#d2492f"/><circle cx="14" cy="9.500" r="1.800" fill="#3f79b0"/>'), O('<path d="M29 4.500L19.500 19l-2.300-1.700L27.300 3.300c.8-1 2.400.2 1.700 1.200z" fill="#c3955a"/><path d="M19.500 19c-1 3-3.500 4.200-6 3.600 1.500-1 1.700-3.800 3.700-5.300z" fill="#6b4a2a"/>')]; };
  I.inkscape = () => sheet('<path d="M2 14C4 5 9 16 13 6" stroke="#3f79b0" stroke-width="1.200" fill="none"/><rect x="1" y="13" width="2.200" height="2.200" fill="#2b2620"/><rect x="11.800" y="5" width="2.200" height="2.200" fill="#2b2620"/>').concat([O('<path d="M28.500 6.500l2 2-8.500 11-6.500 4 2.600-7.200z" fill="#6d7f8c"/>'), '<path d="M15.500 23.500l5-6" stroke="#fff" stroke-width=".8"/><path d="M27.700 7.500L18.800 17" stroke="#cfdbe3" stroke-width="1"/>']);
  I.libreoffice = () => { const p = at(12, 21.600), q = at(8, 22.600); return [O(pg([p(0, 0), p(15, 0), p(15, 0, 19), p(0, 0, 19)], '#dbe3e8')), face('L', p(0, 0, 19), r(0, 0, 15, 3, '#4f8a55')), O(pg([q(0, 0), q(15, 0), q(15, 0, 19), q(0, 0, 19)], '#fff')), face('L', q(0, 0, 19), r(0, 0, 15, 3, '#3f79b0') + lines(2.400, 5.500, '#8a94a0', 5))]; };
  I.vlc = () => { const p = at(12, 15), c = ['#5b574e', '#3a362f', '#26231d']; return [shade(pg([p(17, 0), p(17, 7), p(22, 4), p(21, -3)], '#000')), O(box(p, 0, 0, 0, 17, 7, 11, c)), face('L', p(0, 7, 11), '<path d="M6.400 3.200l5.600 3-5.600 3z" fill="#f08a2c"/>'), O(pg([p(0, 7, 11.500), p(17, 7, 14.500), p(17, 7, 17.500), p(0, 7, 14.500)], '#f7f3e8')), [0, 1, 2, 3].map(i => pg([p(1 + i * 4.200, 7, 11.700 + i * .74), p(3 + i * 4.200, 7, 12 + i * .74), p(4.600 + i * 4.200, 7, 15.300 + i * .74), p(2.600 + i * 4.200, 7, 15 + i * .74)], '#2b2620')).join('')]; };
  I.audacity = () => { const p = at(13, 16.500), c = ['#8f7a62', '#6b563f', '#46372a']; return [shade(pg([p(12, 0), p(12, 10), p(18, 6), p(17, -4)], '#000')), O(box(p, 0, 0, 0, 13, 10, 15, c)), edge(p, 0, 0, 0, 13, 10, 15, .4), face('L', p(0, 10, 15), '<circle cx="6.500" cy="4" r="2.300" fill="#2b2620"/><circle cx="6.500" cy="4" r="1" fill="#8a959d"/><circle cx="6.500" cy="10" r="4.200" fill="#2b2620"/><circle cx="6.500" cy="10" r="3.300" fill="#4a463d"/><circle cx="6.500" cy="10" r="1.500" fill="#8a959d"/>')]; };
  I.obs = () => { const p = at(12, 15), c = ['#6d7f8c', '#46545e', '#2c363d']; return [shade(pg([p(16, 0), p(16, 8), p(22, 5), p(21, -3)], '#000')), O(box(p, 0, 0, 0, 16, 8, 10, c)), O(box(p, 3, 2, 10, 7, 4, 2.600, c)), edge(p, 0, 0, 0, 16, 8, 10, .5), O(face('L', p(8, 11, 5), '<circle r="4.800" fill="#26231d"/>')), face('L', p(8, 11, 5), '<circle r="3.400" fill="#3f79b0"/><path d="M-2.200-.6A2.300 2.300 0 0 1 .6-2.200" stroke="#cfe6f7" stroke-width="1" fill="none"/>'), face('L', p(0, 8, 10), r(13, 1.400, 1.700, 1.700, '#d2492f'))]; };
  I.thunderbird = () => { const p = at(6.500, 16.500); return [shade(pg([p(20, 0), p(20, 2), p(24, 1), p(24, -2)], '#000')), O(box(p, 0, 0, 0, 21, 2, 13.500, ['#fff', '#fbf8ef', '#c4bdac'])), face('L', p(0, 2, 13.500), '<path d="M0 13.500L8.500 6h4L21 13.500z" fill="#e8e2d2"/><path d="M0 0l10.500 8.200L21 0z" fill="#8fb7d9" stroke="#2f5c8f" stroke-width=".8"/>')]; };
  I.signal = () => [shade('<path d="M20 28l9-3 1-5-5-3z" fill="#000"/>'), O('<path d="M15.800 4C8.600 4 3 8.300 3 14c0 3.300 1.900 6 4.800 7.900L6.600 28l6-4.300c1 .2 2.100.3 3.200.3 7.200 0 12.800-4.300 12.800-10S23 4 15.800 4z" fill="#4a86bf"/>'), '<path d="M4.500 13C5 9 9.500 5.500 15.500 5.500" stroke="#c4e0f5" stroke-width="1.200" fill="none"/><circle cx="10" cy="14" r="1.700" fill="#fff"/><circle cx="16" cy="14" r="1.700" fill="#fff"/><circle cx="22" cy="14" r="1.700" fill="#fff"/>'];
  I.steam = () => [shade('<path d="M24 27l6-3-2-6z" fill="#000"/>'), O('<path d="M8.500 9.500c2-1 4 .8 7.500.8s5.500-1.800 7.500-.8c3.500 1.700 5.500 9 5 13-.4 3.300-3.800 3.200-5.500.8l-2-2.800h-10l-2 2.800C7.300 25.700 3.900 25.800 3.500 22.500c-.5-4 1.500-11.300 5-13z" fill="#5b574e"/>'), '<path d="M5 18c.4-3.500 2-6.500 4-7.200 1.800-.4 4 .8 7 .8" stroke="#b9b4a8" stroke-width="1" fill="none"/><path d="M9.700 13v5.400M7 15.700h5.400" stroke="#d8d3c7" stroke-width="1.800"/><circle cx="21" cy="14" r="1.300" fill="#f2b930"/><circle cx="23.800" cy="16.400" r="1.300" fill="#d2492f"/><circle cx="18.800" cy="17" r="1.300" fill="#5aa84f"/>'];

  /* ---------- settings pages ---------- */
  I.wifi = () => { const p = at(14, 19); return [shade(pg([p(16, 0), p(16, 10), p(20, 7), p(20, -3)], '#000')), O(box(p, 1.500, 1, 4, 1.300, 1.300, 11, ['#777', '#5b574e', '#3a362f'])), O(box(p, 13, 1, 4, 1.300, 1.300, 11, ['#777', '#5b574e', '#3a362f'])), O(box(p, 0, 0, 0, 16, 10, 4, ['#efece4', '#c5c0b4', '#8a8578'])), edge(p, 0, 0, 0, 16, 10, 4), face('L', p(0, 10, 4), r(2, 1.400, 1.600, 1.200, '#58b052') + r(5, 1.400, 1.600, 1.200, '#58b052') + r(8, 1.400, 1.600, 1.200, '#f0b429')), '<path d="M16.500 10.500a5 5 0 0 1 6 0M14 7a9.500 9.500 0 0 1 11 0M12 3.500a13.500 13.500 0 0 1 15 0" stroke="#2f5c8f" stroke-width="1.500" fill="none" stroke-linecap="round"/>']; };
  I.bluetooth = () => { const p = at(9.500, 18), c = ['#8fc0e8', '#3f79b0', '#265075']; return [shade(pg([p(14, 0), p(14, 4), p(20, 2), p(19, -3)], '#000')), O(box(p, 0, 0, 0, 14, 4, 17, c)), edge(p, 0, 0, 0, 14, 4, 17), face('L', p(0, 4, 17), '<path d="M4 5.500l6 6L7 14.500v-12l3 3-6 6" stroke="#fff" stroke-width="1.500" fill="none" stroke-linejoin="round" stroke-linecap="round"/>')]; };
  I.displays = I.display;
  I.shortcuts = () => { const p = at(16, 13), t = (x, y) => p(x, y, 8.500); return [shade(pg([p(15, 0), p(15, 15), p(20, 11), p(19, -4)], '#000')),
    O(pg([p(0, 15), p(15, 15), p(15, 15, 2), p(12.500, 12.500, 8.500), p(2, 12.500, 8.500), p(0, 15, 2)], '#c5c0b4') + pg([p(15, 15), p(15, 0), p(15, 0, 2), p(12.500, 2, 8.500), p(12.500, 12.500, 8.500), p(15, 15, 2)], '#8a8578') + pg([t(2, 2), t(12.500, 2), t(12.500, 12.500), t(2, 12.500)], '#f7f5ef')),
    ln([t(2, 12.500), t(12.500, 12.500), t(12.500, 2)], '#fff', 1), face('T', t(2, 2), '<path d="M3 5.200h4.500M5.250 3v4.500" stroke="#2f5c8f" stroke-width="1.500" fill="none"/>')]; };
  I.services = () => { const teeth = []; for (let i = 0; i < 9; i++) { const a = i * 2 * Math.PI / 9, h = Math.PI / 9; [[-.62, 7.600], [-.38, 10.200], [.38, 10.200], [.62, 7.600]].forEach(([k, R]) => teeth.push([n(Math.sin(a + k * h) * R), n(-Math.cos(a + k * h) * R)])); }
    const g = f => `<path d="${d(teeth)}Z" fill="${f}"/>`, p = at(16, 16); return [shade('<path d="M22 28l7-3-1-5-4-1z" fill="#000"/>'), O(face('L', p(1, -2, 0), g('#6d7f8c')) + face('L', p(1, 1, 0), g('#b7c5cf'))), face('L', p(1, 1, 0), '<circle r="6" fill="none" stroke="#dbe6ed" stroke-width="1"/><circle r="3.100" fill="#3d4a53"/><path d="M-3.100 0A3.100 3.100 0 0 0 0 3.100" stroke="#dbe6ed" stroke-width=".9" fill="none"/>')]; };
  I.storage = I.disk;
  I.git = () => { const p = at(8, 18); return [shade(pg([p(17, 0), p(17, 3), p(21, 2), p(21, -2)], '#000')), O(box(p, 0, 0, 0, 17, 2.600, 17, ['#fff', '#fbf8ef', '#c4bdac'])), edge(p, 0, 0, 0, 17, 2.600, 17), face('L', p(0, 2.600, 17), '<path d="M4.500 4v9M4.500 11c0-3 7.500-1.500 7.500-5" stroke="#4a463d" stroke-width="1.300" fill="none"/><circle cx="4.500" cy="3.600" r="2" fill="#d2492f"/><circle cx="4.500" cy="13.200" r="2" fill="#3f79b0"/><circle cx="12" cy="5" r="2" fill="#f0b429"/>')]; };
  I.window = () => { const p = at(5.600, 19.800); return [shade(pg([p(20, 0), p(20, 2), p(24, 1), p(24, -2)], '#000')),      /* someone else's desktop: a purple frame with a yellow tab */
    O(pg([p(0, 2, 18.500), p(9, 2, 18.500), p(9, 2, 14.500), p(0, 2, 14.500)], '#ffca1c')), O(box(p, 0, 0, 0, 21, 2, 14.500, ['#c983ae', '#8f2f6b', '#5e1a43'])), pg([p(0, 2, 18.500), p(9, 2, 18.500), p(9, 2, 14.900), p(0, 2, 14.900)], '#ffca1c'),
    face('L', p(0, 2, 14.500), r(2, 2, 17, 10.500, '#8fae70') + '<path d="M2 12.500V9.500l5-2.500 5 3 7-3v5.500z" fill="#6c8a52"/>' + r(4, 4, 7, 5, '#fdfcf8', 'stroke="#3b372f" stroke-width=".7"') + r(4, 2.900, 3.500, 1.300, '#ffca1c')), edge(p, 0, 0, 0, 21, 2, 14.500, .5)]; };
  const plate = c => { const p = at(9, 17); return [shade(pg([p(16, 0), p(16, 3), p(21, 2), p(21, -2)], '#000')), O(box(p, 0, 0, 0, 16, 2.600, 16, c)), edge(p, 0, 0, 0, 16, 2.600, 16), p(0, 2.600, 16)]; };
  I.restart = () => { const q = plate(['#c4ebb9', '#5aa84f', '#2f7327']), o = q.pop(); return q.concat(face('L', o, '<path d="M12.200 9.600A4.600 4.600 0 1 1 10.900 4.600" stroke="#fff" stroke-width="2" fill="none"/><path d="M12.900 2.300v4.600H8.300z" fill="#fff"/>')); };
  I.shutdown = () => { const q = plate(['#ffb09c', '#d2492f', '#8f2c19']), o = q.pop(); return q.concat(face('L', o, '<path d="M5 4.700a4.700 4.700 0 1 0 6 0M8 2.300v5.600" stroke="#fff" stroke-width="2" fill="none"/>')); };
  I.sum = () => { const p = at(17, 13.500); return [O(box(p, 0, 0, 0, 13, 16, 4, ['#e9e5db', '#b9b4a8', '#87827a'])), edge(p, 0, 0, 0, 13, 16, 4), face('T', p(0, 0, 4), r(1.500, 1.500, 10, 3.600, '#bcd6b4') + [0, 1, 2].map(i => [0, 1, 2].map(j => r(1.500 + i * 3.600, 6.600 + j * 3, 2.600, 2, j === 0 && i === 2 ? '#d2492f' : '#6f6a5e')).join('')).join(''))]; };
  I.usb = () => { const p = at(12, 13); return [O(box(p, 13, 2, .8, 6, 5, 2.600, ['#dfe4e6', '#a9b0b4', '#7c8489'])), O(box(p, 0, 0, 0, 13, 9, 4.200, ['#7eb0dc', '#3f79b0', '#265075'])), edge(p, 0, 0, 0, 13, 9, 4.200)]; };
  I.warn = () => [shade('<path d="M24 28l6-3-5-7z" fill="#000"/>'), O('<path d="M15.500 3.500L28 26.500H3z" fill="#ffc81f"/>'), '<path d="M15.500 5.500L5 25" stroke="#fff0b3" stroke-width="1.200" fill="none"/><path d="M15.500 11v8" stroke="#2b2620" stroke-width="2.600" stroke-linecap="round"/><circle cx="15.500" cy="23" r="1.500" fill="#2b2620"/>'];
  I.lock = () => { const p = at(13, 18.500); return [shade(pg([p(12, 0), p(12, 7), p(17, 4), p(16, -3)], '#000')), O('<path d="M9.200 15V10a6.300 6.300 0 0 1 12.600 0v8h-3v-8a3.300 3.300 0 0 0-6.600 0v5z" fill="#b9c2c8"/>'), O(box(p, 0, 0, 0, 12.500, 7, 10, ['#ffe28a', '#f2b930', '#ab7d12'])), edge(p, 0, 0, 0, 12.500, 7, 10), face('L', p(0, 7, 10), '<circle cx="6.200" cy="4" r="1.500" fill="#4a3608"/><path d="M6.200 4v3.400" stroke="#4a3608" stroke-width="1.400"/>')]; };

  /* tray and control glyphs: flat, one colour, 14 units */
  const G = {
    wifi: '<path d="M1.300 5.200a8.100 8.100 0 0 1 11.400 0M3.400 7.600a5.100 5.100 0 0 1 7.200 0M5.400 9.800a2.300 2.300 0 0 1 3.200 0" /><circle cx="7" cy="11.700" r=".7" fill="currentColor" stroke="none"/>',
    volume: '<path d="M1.500 5.200v3.600h2.300L7 11.500v-9L3.800 5.200z" fill="currentColor" stroke-linejoin="round"/><path d="M9 5a3 3 0 0 1 0 4M10.800 3.200a5.500 5.500 0 0 1 0 7.600"/>',
    moon: '<path d="M10.800 8.800A5 5 0 0 1 5.200 2.700a4.900 4.900 0 1 0 5.600 6.100z" fill="currentColor" stroke-linejoin="round"/>',
    sun: '<circle cx="7" cy="7" r="2.500" fill="currentColor"/><path d="M7 1.200v1.400M7 11.400v1.400M1.200 7h1.400M11.400 7h1.400M2.900 2.900l1 1M10.100 10.100l1 1M11.100 2.900l-1 1M3.900 10.100l-1 1"/>',
    battery: '<rect x="1.500" y="3.500" width="10" height="7" rx=".6" stroke-width="1"/><path d="M12 5.500h1.500v3H12z" fill="currentColor" stroke="none"/><rect x="3" y="5" width="5.500" height="4" fill="currentColor" stroke="none"/>',
    bt: '<path d="M4 4.200l6 5.600L7 12.500v-11l3 2.700-6 5.600" stroke-linejoin="round"/>',
    branch: '<circle cx="4" cy="3" r="1.500"/><circle cx="4" cy="11" r="1.500"/><circle cx="10" cy="4.500" r="1.500"/><path d="M4 4.500v5M10 6c0 2.500-6 1-6 3.500"/>',
    bolt: '<path d="M7.800 1.200L3 7.800h3.400L5.800 12.800 11 6H7.400z" fill="currentColor" stroke-linejoin="round" stroke-width=".6"/>',
    check: '<path d="M2.500 7.500l3 3 6-7" stroke-width="1.700"/>'
  };
  window.glyph = (name, size = 14) => `<svg class="glyph" width="${size}" height="${size}" viewBox="0 0 14 14" fill="none" stroke="currentColor" stroke-width="1.200" stroke-linecap="round">${G[name]}</svg>`;

  /* ---------- 16 pixels: folders and files are drawn pixel by pixel ----------
     Every column drops one pixel per four, which is the same slant as the large ones, but nothing gets blurred. */
  const INKS = { K: '#2b2620', T: '#d2973a', B: '#c08632', P: '#fffdf4', H: '#ffe6ab', F: '#f0be5c', S: '#c58f3c', D: '#dca548', W: '#ffffff', G: '#d5d0c2', E: '#a39d8e', L: '#8792a0', l: '#4a5563', N: '#2f5c8f', R: '#c0432c', A: '#a87124', O: '#ee8a34', o: '#b75d17', C: '#ffc98a', V: '#4f8a55', v: '#a9c8a4', Y: '#ffd45a', U: '#7fb0d0', M: '#38342d' };
  const PALE = { T: '#e6dfcd', B: '#ddd5c0', P: '#ffffff', H: '#ffffff', F: '#fbf8ee', S: '#e0d8c4', D: '#f1ecdd', G: '#e8e4d8', E: '#c9c3b3' };
  const FOLDER = ['..KKKKK.......', '..KTTTTKKKKKK.', '..KTTTTTTTTTBK', '..KPPPPPPPPPBK', 'KKKKKKKKKKKPBK', 'KHHHHHHHHHHKBK', 'KHFFFFFFFFFSKK', '.KFFFFFFFFFSKK', '.KFFFFFFFFFFSK', '.KFFFFFFFFFFSK', '..KDDDDDDDDDSK', '..KKKKKKKKKKKK'];
  const SHEET = ['KKKKKKKK...', 'KWWWWWWKK..', 'KWWWWWWKGK.', 'KWWWWWWKKKK', 'KWWWWWWWWGK', 'KWWWWWWWWGK', 'KWWWWWWWWGK', 'KWWWWWWWWGK', 'KWWWWWWWWGK', 'KWWWWWWWWGK', 'KWWWWWWWWGK', 'KGGGGGGGGGK', 'KKKKKKKKKKK'];
  const MARKS = {                       // laid over the sheet from row 2, column 1
    text: ['.lll', '', '.LLLLLL', '', '.LLLLLL', '', '.LLLLLL', '', '.LLLL'],
    image: ['', '', 'UUUUUUUU', 'UUUUUYYU', 'UUVUUYYU', 'UVVVUUVU', 'VVVVVVVV', 'VVVVVVVV'],
    video: ['', '', 'MWMWMWMW', 'MMMMMMMM', 'RRRRRRRR', 'RRRRRRRR', 'MMMMMMMM', 'MWMWMWMW'],
    audio: ['', '', '...NNNN', '...NNNN', '...N..N', '...N..N', '.NNN.NN', '.NNN.NN'],
    table: ['', '', 'VVVVVVVV', 'vWWvWWvW', 'vvvvvvvv', 'vWWvWWvW', 'vvvvvvvv', 'vWWvWWvW'],
    pdf: ['RRRRR', 'RRRRR', '', '.LLLLLL', '', '.LLLLLL', '', '.LLLL'],
    toml: ['', '', '.NN..NN', '.N....N', '.N.RR.N', '.N....N', '.N.LL.N', '.NN..NN'],
    key: ['', '.AAA', '.A.A', '.AAA', '...AA', '....AA', '...A.AA', '......A'],
    model: ['', '...CC', '.CCCCCC', '.OCCCCo', '.OOOooo', '.OOOooo', '.OOOooo', '...Oo']
  };
  const pixels = (art, x0, y0, loose) => {
    let o = '';
    for (let x = 0; x < art[0].length; x++) for (let y = 0; y < art.length;) {
      const c = art[y][x] || '.'; if (c === '.') { y++; continue; }
      const X = x + x0, Y = y => y + y0 + (x >> 2); let k = 1;
      if (c === 'K' && loose) { if ((x + y) % 4 !== 3) o += `<rect x="${X}" y="${Y(y)}" width="1" height="1" fill="#6b6454"/>`; else o += `<rect x="${X}" y="${Y(y)}" width="1" height="1" fill="#fff"/>`; y++; continue; }
      while (art[y + k] && art[y + k][x] === c) k++;
      o += `<rect x="${X}" y="${Y(y)}" width="1" height="${k}" fill="${loose && PALE[c] || INKS[c]}"/>`; y += k;
    }
    return o;
  };
  const tiny = (name, loose) => {
    if (/^folder/.test(name)) return pixels(FOLDER, 1, 0, loose);
    if (!MARKS[name]) return '';
    const art = SHEET.map(q => q.split('')); MARKS[name].forEach((q, i) => [...q].forEach((c, j) => { if (c !== '.' && art[i + 2][j + 1] !== 'K') art[i + 2][j + 1] = c; }));
    return pixels(art, 2, 0, loose);
  };

  const cache = {};
  window.icon = (name, size = 32, loose = false) => {
    const key = name + size + loose; if (cache[key]) return cache[key];
    if (loose && name === 'folder') name = 'folderloose';
    const sw = size <= 16 ? 2.900 : size <= 24 ? 2.500 : size < 48 ? 2.100 : 1.700;
    const px = size === 16 && tiny(name, loose);
    if (px) return cache[key] = `<svg class="ic${loose ? ' loose' : ''}" width="16" height="16" viewBox="0 0 16 16" shape-rendering="crispEdges" aria-hidden="true">${px}</svg>`;
    const parts = (I[name] || I.text)(size);
    const body = parts.map(q => typeof q === 'string' ? q : q.sh !== undefined ? (size >= 28 && !loose ? `<g opacity=".2">${q.sh}</g>` : '')
      : `<g stroke="${loose ? '#5d5748' : INK}" stroke-width="${sw}" stroke-linejoin="round" ${loose ? 'stroke-dasharray="2.600 1.900"' : ''}>${q.s}</g>${q.s}`).join('');
    return cache[key] = `<svg class="ic${loose ? ' loose' : ''}" width="${size}" height="${size}" viewBox="0 0 32 32" aria-hidden="true">${body}</svg>`;
  };
  window.iconNames = Object.keys(I);
  window.iso = { at, pg, box, ln, face };
})();
