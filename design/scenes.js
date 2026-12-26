/* The seven pictures. The name stands in the address: index.html#work */
const home = d => ({ type: 'explorer', d: { path: '~', been: 1, sel: '~/Scratch', ...d } }), size = t => WIN[t].size;
const SCENES = {
  work() { open(478, 26, 896, 616, 'browser'); open(206, 562, 520, 260, 'terminal'); open(580, 532, 512, 304, 'script'); open(98, 90, 752, 418, home()); S.balloon = 1; },
  details() {
    open(930, 96, ...size('changes'), { type: 'changes', d: { msg: 'Blender for the robot' } }); open(98, 96, 812, 460, home({ view: 'details', tree: 1, sel: '~/Projects' }));
    openMenu(MENU.item({ sel: '~/Projects' }), 372, 334, { hot: 7 });
  },
  menu() { open(270, 60, ...size('settings'), 'settings'); open(930, 300, ...size('about'), 'about'); S.menu = { items: 'main', sub: 0, subhot: 0 }; },
  max() { open(120, 80, 752, 428, home()); open(478, 26, 896, 616, 'browser', { max: 1 }); },
  history() { open(676, 60, ...size('software'), { type: 'software', d: { sel: 'blender' } }); open(98, 60, ...size('history'), 'history'); open(173, 506, ...size('restart'), 'restart'); },
  properties() { open(98, 74, 752, 440, home({ brief: 1 })); open(1000, 150, ...size('props'), { type: 'props', d: { p: '~/studio-notes.txt', tab: 1, at: 1 } }); open(568, 150, ...size('props'), { type: 'props', d: { p: '~/Scratch' } }); },
  signin() { S.signin = 1; const [w, h] = size('signin'); open((W - w) / 2, (H - h) / 2, w, h, 'signin'); }
};
function start() {
  Object.assign(S, { frames: [], menu: null, balloon: 0, n: 0, signin: 0, naming: null, pending: null, unpushed: [] });
  (SCENES[location.hash.slice(1)] || SCENES.work)(); draw();
}
addEventListener('hashchange', () => location.reload()); start();      // names and rules may have been changed, so everything starts again
Promise.all(['12px Interface', '700 12px Interface'].map(f => document.fonts.load(f))).then(draw);      // texts are measured, so once more with the right letters
