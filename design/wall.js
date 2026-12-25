/* Wallpapers, drawn as SVG. "default" is stepped ground on the same 2:1 grid as the icons. */
(function () {
  const mix = (a, b, t) => '#' + [0, 1, 2].map(i => Math.round(parseInt(a.substr(1 + i * 2, 2), 16) * (1 - t) + parseInt(b.substr(1 + i * 2, 2), 16) * t).toString(16).padStart(2, '0')).join('');
  const svg = (body, defs = '') => 'url("data:image/svg+xml,' + encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1440 900" preserveAspectRatio="xMidYMid slice">${defs ? '<defs>' + defs + '</defs>' : ''}${body}</svg>`) + '")';
  const terrain = (lo, hi, left, right, seed, base) => {
    const W = 52, H = 26, ST = 22, out = [], hgt = (i, j) => {
      const x = (i - j) * W, y = (i + j) * H, u = x / 1440, v = y / 900;
      const f = 3.300 * Math.sin(u * 3.100 + seed) * Math.cos(v * 2.600 - seed * .6) + 2.200 * Math.sin((u + v) * 4.300 + seed * 2) - 4 * u + 1.500 * v + 2.800;
      return Math.max(0, Math.min(8, Math.round(f)));
    };
    for (let s = -4; s < 48; s++) for (let i = -30; i < 60; i++) {
      const j = s - i, x = (i - j) * W, y = (i + j) * H - 60; if (x < -W || x > 1440 + W || y < -260 || y > 1200) continue;
      const h = hgt(i, j), z = h * ST, t = h / 8, top = mix(lo, hi, t), dl = Math.max(0, h - hgt(i, j + 1)) * ST, dr = Math.max(0, h - hgt(i + 1, j)) * ST;
      out.push(`<path d="M${x} ${y - z - .5}l${W + .6} ${H + .3}l${-W - .6} ${H + .3}l${-W - .6} ${-H - .3}z" fill="${top}"/>`);
      if (dl) out.push(`<path d="M${x - W - .4} ${y - z + H}l${W + .6} ${H}v${dl + .6}l${-W - .6} ${-H}z" fill="${mix(top, left, .17)}"/>`);
      if (dr) out.push(`<path d="M${x + W + .4} ${y - z + H}l${-W - .6} ${H}v${dr + .6}l${W + .6} ${-H}z" fill="${mix(top, right, .25)}"/>`);
    }
    return svg(`<rect width="1440" height="900" fill="${base}"/>` + out.join(''));
  };
  const harbor = () => {
    const r = [], P = (d, f, o = 1) => r.push(`<path d="${d}" fill="${f}" opacity="${o}"/>`), R = (x, y, w, h, f, o = 1) => r.push(`<rect x="${x}" y="${y}" width="${w}" height="${h}" fill="${f}" opacity="${o}"/>`);
    R(0, 0, 1440, 560, 'url(#s)'); r.push('<circle cx="560" cy="452" r="62" fill="#fff0cd"/><circle cx="560" cy="452" r="112" fill="#fff0cd" opacity=".20"/>');
    [[120, 150, 330, 9], [60, 164, 520, 7], [760, 110, 360, 8], [880, 126, 420, 6], [300, 250, 240, 6], [1040, 262, 300, 7], [980, 274, 180, 5]].forEach(([x, y, w, h]) => r.push(`<rect x="${x}" y="${y}" width="${w}" height="${h}" rx="${h / 2}" fill="#fff" opacity=".32"/>`));
    P('M0 520V452l90-34 80 26 130-62 120 58 90-20 130 46 160-10 90 24v40z', '#b9a6a0', .75); P('M700 520l120-46 90-52 110 40 120-66 150 58 150-30v96z', '#a4948f', .8);
    P('M0 540v-46l150-22 170 30 160-14 220 40v12z', '#83828a', .85); R(0, 516, 1440, 384, 'url(#w)');
    for (let i = 0; i < 74; i++) { const y = 526 + i * 5.100, k = (i * 37 % 100) / 100, w = 26 + k * 130 + i; R(560 - w / 2 + (k - .5) * (36 + i * 1.500), y, w * .62, 2.200, '#ffe7bd', .5 - i * .0055); }
    for (let i = 0; i < 110; i++) { const y = 530 + (i * 71 % 360), x = (i * 397) % 1440, w = 24 + (i * 29 % 90); R(x, y, w, 1.600 + (y - 520) / 200, i % 3 ? '#2f5363' : '#e9c9b0', i % 3 ? .20 : .17); }
    // breakwater and lighthouse
    P('M900 556l40-20h500v44H912z', '#4b4a54'); P('M940 536h500v7H928z', '#77727a'); for (let i = 0; i < 14; i++) P(`M${905 + i * 39} 580l10-17 20-4 14 21z`, i % 2 ? '#3c3c46' : '#565560');
    P('M1000 536l9-150h38l9 150z', '#f3ece0'); P('M1035 386h12l9 150h-15z', '#cdbfb4'); [[405, 26], [457, 28], [509, 27]].forEach(([y, h]) => { const a = (y - 386) / 150 * 9, b = (y + h - 386) / 150 * 9; P(`M${1009 - a} ${y}h${38 + 2 * a}l${b - a} ${h}h${-38 - 2 * b}z`, '#b84a35'); P(`M${1035 + a * .7} ${y}h${12 + a * .3}l${b - a} ${h}h-14z`, '#8d3427'); });
    R(1001, 380, 54, 7, '#33333d'); R(1013, 356, 30, 24, '#ffe9a8'); R(1013, 356, 3, 24, '#33333d'); R(1026, 356, 3, 24, '#33333d'); R(1040, 356, 3, 24, '#33333d'); P('M1008 356l20-19 20 19z', '#b84a35'); P('M1012 368L640 330v26z', '#fff3cf', .20);
    // moored boats
    const boat = (x, y, s, hull, m) => { r.push(`<g transform="translate(${x} ${y}) scale(${s})"><path d="M-70 0H78L58 26H-52z" fill="${hull}"/><path d="M-70 0H78l-3 5H-66z" fill="#f3ece0"/><path d="M-26 0v-18h48l10 18z" fill="#e6dccd"/><path d="M-18-13h10v7h-10zM-2-13h10v7H-2z" fill="#3a5566"/><path d="M-4-18V${-m}" stroke="#4a4038" stroke-width="3.500"/><path d="M-4 ${-m + 6}L64-2M-4 ${-m + 6}L-62-2" stroke="#4a4038" stroke-width="1"/><path d="M-2-26H52" stroke="#f3ece0" stroke-width="5" stroke-linecap="round"/><path d="M-50 30H58l-8 4H-44zM-36 38h78l-6 3h-66z" fill="#22404e" opacity=".45"/><path d="M-5 32h3v${m * .5}h-3z" fill="#4a4038" opacity=".22"/></g>`); };
    boat(770, 594, .72, '#34586a', 128); boat(318, 610, .86, '#a8452f', 140); boat(1210, 668, 1.250, '#2f4a5a', 150); boat(150, 730, 1.500, '#3b6a63', 156);
    // quay in front
    P('M0 836h1440v64H0z', '#3a3d47'); P('M0 830h1440v10H0z', '#6d6a72'); for (let i = 0; i < 24; i++) R(i * 62 + 8, 846, 2, 54, '#2c2f38', .7);
    [240, 700, 1130].forEach(x => { r.push(`<path d="M${x} 832v-22a13 7 0 0 1 26 0v22z" fill="#25272f"/><ellipse cx="${x + 13}" cy="809" rx="17" ry="6" fill="#4b4d57"/>`); }); P('M253 814C200 800 170 780 128 768', 'none');
    r.push('<path d="M250 813C214 806 178 790 86 770M1143 813c20-20 26-60 14-104" fill="none" stroke="#d9c39a" stroke-width="2.500" opacity=".8"/>');
    return svg(r.join(''), '<linearGradient id="s" x2="0" y2="1"><stop offset="0" stop-color="#7f9fac"/><stop offset=".45" stop-color="#c9b8a6"/><stop offset=".78" stop-color="#efbf94"/><stop offset="1" stop-color="#f3cfa4"/></linearGradient><linearGradient id="w" x2="0" y2="1"><stop offset="0" stop-color="#c8a78f"/><stop offset=".16" stop-color="#8d9596"/><stop offset=".5" stop-color="#53737f"/><stop offset="1" stop-color="#33525f"/></linearGradient>');
  };
  const W = {
    default: terrain('#4a7594', '#7ba0b8', '#2e566f', '#1f4258', 1.100, '#4a7594'),
    harbor: harbor(),
    meadow: terrain('#7f9a62', '#c2c98a', '#4e6e42', '#38563a', 2.700, '#7f9a62'),
    dunes: terrain('#b98f68', '#e6cba2', '#8d6245', '#6d4836', 4.200, '#b98f68')
  };
  window.WALL = W;

  /* the picture inside the 3D app: a small toy, traced once and cached */
  let cached;
  window.render3d = () => {
    if (cached) return cached;
    const w = 460, h = 300, c = document.createElement('canvas'); c.width = w; c.height = h; const g = c.getContext('2d'), im = g.createImageData(w, h);
    const L = (x, y, z) => Math.sqrt(x * x + y * y + z * z), rb = (x, y, z, a, b, d, r) => { const p = Math.abs(x) - a, q = Math.abs(y) - b, s = Math.abs(z) - d; return L(Math.max(p, 0), Math.max(q, 0), Math.max(s, 0)) + Math.min(Math.max(p, q, s), 0) - r; };
    const cap = (x, y, z, a, b, r) => { const bx = b[0] - a[0], by = b[1] - a[1], bz = b[2] - a[2], px = x - a[0], py = y - a[1], pz = z - a[2], t = Math.max(0, Math.min(1, (px * bx + py * by + pz * bz) / (bx * bx + by * by + bz * bz))); return L(px - bx * t, py - by * t, pz - bz * t) - r; };
    let mat = 0; const map = (x, y, z) => { let d = 1e9; const u = (v, m) => { if (v < d) { d = v; mat = m; } };
      u(rb(x, y - 1.050, z, .46, .36, .30, .14), 1); u(rb(x, y - 2.050, z, .40, .26, .30, .13), 2); u(L(x - .20, y - 2.080, z + .43) - .105, 3); u(L(x + .20, y - 2.080, z + .43) - .105, 3);
      u(cap(x, y, z, [0, 2.300, 0], [.10, 2.800, 0], .035), 4); u(L(x - .10, y - 2.880, z) - .12, 5); u(cap(x, y, z, [.62, 1.350, 0], [1.080, 1.750, -.250], .11), 2); u(cap(x, y, z, [-.62, 1.350, 0], [-.95, .75, -.100], .11), 2);
      u(cap(x, y, z, [.26, .60, 0], [.26, .16, 0], .15), 4); u(cap(x, y, z, [-.26, .60, 0], [-.26, .16, 0], .15), 4); u(rb(x - .26, y - .10, z + .10, .13, .04, .22, .07), 5); u(rb(x + .26, y - .10, z + .10, .13, .04, .22, .07), 5); u(rb(x, y - 1.150, z + .43, .20, .13, .02, .02), 6); return d; };
    const col = { 1: [240, 138, 44], 2: [226, 221, 208], 3: [38, 44, 52], 4: [120, 132, 142], 5: [63, 121, 176], 6: [255, 214, 90] };
    const cam = [3.100, 3.100, -4.900], tg = [0.25, 1.250, 0]; let f = tg.map((v, i) => v - cam[i]); const fl = L(...f); f = f.map(v => v / fl); let rt = [f[2], 0, -f[0]]; const rl = L(...rt); rt = rt.map(v => v / rl); const up = [f[1] * rt[2] - f[2] * rt[1], f[2] * rt[0] - f[0] * rt[2], f[0] * rt[1] - f[1] * rt[0]], sun = [-.48, .74, -.47];
    for (let j = 0; j < h; j++) for (let i = 0; i < w; i++) {
      const a = (i - w / 2) / h * .82, b = -(j - h / 2) / h * .82, dl = L(1, a, b), D = [0, 1, 2].map(k => (f[k] + rt[k] * a + up[k] * b) / dl); let t = 0, hit = 0, mn = 9;
      for (let s = 0; s < 70 && t < 14; s++) { const d = map(cam[0] + D[0] * t, cam[1] + D[1] * t, cam[2] + D[2] * t); if (d / t < mn) mn = d / t; if (d < .003) { hit = mat; break; } t += d * .95; }
      let q; const tf = -cam[1] / D[1];
      if (hit && !(tf > 0 && tf < t)) { const x = cam[0] + D[0] * t, y = cam[1] + D[1] * t, z = cam[2] + D[2] * t, e = .004, n0 = [map(x + e, y, z) - map(x - e, y, z), map(x, y + e, z) - map(x, y - e, z), map(x, y, z + e) - map(x, y, z - e)], nl = L(...n0) || 1, N = n0.map(v => v / nl), df = Math.max(0, N[0] * sun[0] + N[1] * sun[1] + N[2] * sun[2]); let sh = 1; for (let s = .06; s < 2.500;) { const d = map(x + sun[0] * s, y + sun[1] * s, z + sun[2] * s); if (d < .004) { sh = .35; break; } s += Math.max(d, .03); } const l = .34 + .16 * N[1] + .66 * df * sh, sp = Math.pow(Math.max(0, df), 22) * 60 * sh; q = col[hit].map(v => v * l + sp); }
      else if (mn < .0042) q = [255, 160, 54];
      else if (tf > 0 && tf < 30) { const x = cam[0] + D[0] * tf, z = cam[2] + D[2] * tf; let sh = 1; for (let s = .02; s < 4;) { const d = map(x + sun[0] * s, sun[1] * s, z + sun[2] * s); if (d < .004) { sh = .62; break; } s += Math.max(d, .03); } const gr = Math.min(Math.abs(x * 2 - Math.round(x * 2)), Math.abs(z * 2 - Math.round(z * 2))) < .012 * tf / 5 ? 16 : 0, k = Math.min(1, tf / 17); q = [70, 73, 79].map(v => (v + gr * (1 - k)) * sh * (1 - k * .2)); if (Math.abs(z) < .010 * tf / 5) q = [150 * sh, 62, 62]; if (Math.abs(x) < .010 * tf / 5) q = [80, 130 * sh, 66]; }
      else q = [58, 60, 65];
      const o = (j * w + i) * 4; im.data[o] = q[0]; im.data[o + 1] = q[1]; im.data[o + 2] = q[2]; im.data[o + 3] = 255;
    }
    g.putImageData(im, 0, 0); return cached = 'url(' + c.toDataURL('image/png') + ')';
  };
})();
