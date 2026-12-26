/* What is on this made-up computer. The words are those of Doma's approved design. */

/* Files: name, kind, size, changed. What a path starts from stands in KEPT and REPO. */
const FS = {
  '/': [['Home', 'home', '13 items', 'Today 13:58'], ['Trash', 'trash', '3 items', 'Yesterday']],
  '~': [
    ['Builds', 'folder', '5 items', 'Today 10:15'], ['Desktop', 'folder', '4 items', 'Today 13:20'],
    ['Documents', 'folder', '31 items', 'Yesterday'], ['Downloads', 'folder', '12 items', 'Today 09:41'],
    ['Music', 'folder', '208 items', '2 December'], ['Pictures', 'folder', '640 items', 'Yesterday'],
    ['Projects', 'folder', '9 items', 'Today 13:52'], ['Renders', 'folder', '88 items', 'Today 12:30'],
    ['Scratch', 'folder', '7 items', 'Today 13:58'], ['Videos', 'folder', '17 items', '9 December'],
    ['recovery-codes.txt', 'key', '1 KB', '4 November'], ['shopping.txt', 'text', '1 KB', 'Yesterday'],
    ['studio-notes.txt', 'text', '3 KB', 'Today 08:55']],
  '~/Projects': [
    ['blueprints', 'folder', '6 items', '18 December'], ['film', 'folder', '24 items', 'Today 13:52'],
    ['sketches', 'folder', '41 items', 'Yesterday'], ['blocks.blend', 'model', '6.2 MB', 'Today 12:44'],
    ['budget.ods', 'table', '48 KB', '11 December'], ['contract.pdf', 'pdf', '310 KB', '3 December'],
    ['logo.png', 'image', '120 KB', '28 November'], ['voice-over.flac', 'audio', '9.1 MB', 'Yesterday']],
  '~/Scratch': [
    ['test-render', 'folder', '120 items', 'Today 13:58'], ['frame.png', 'image', '2.1 MB', 'Today 13:41'],
    ['ideas.txt', 'text', '2 KB', 'Today 10:02'], ['numbers.ods', 'table', '18 KB', 'Today 09:20'],
    ['old-export.zip', 'archive', '81 MB', 'Today 11:12'], ['walk-01.mp4', 'video', '34 MB', 'Today 12:51'],
    ['walk-02.mp4', 'video', '36 MB', 'Today 13:40']],
  '~/Pictures': [
    ['Camera', 'folder', '512 items', '20 December'], ['Screenshots', 'folder', '64 items', 'Today 09:12'],
    ['family.jpg', 'image', '5.0 MB', '24 August'], ['harbor.jpg', 'image', '3.4 MB', '6 October'],
    ['meadow.jpg', 'image', '2.9 MB', '2 June'], ['poster.png', 'image', '1.8 MB', '1 December']],
  '~/Documents': [
    ['Letters', 'folder', '11 items', '12 December'], ['Taxes', 'folder', '16 items', '30 November'],
    ['invoice-114.pdf', 'pdf', '92 KB', 'Yesterday'], ['plan-2027.ods', 'table', '61 KB', '20 December'],
    ['reading-list.txt', 'text', '2 KB', '8 December']]
};
const FS_OTHER = [['archive', 'folder', '3 items', '2 December'], ['notes.txt', 'text', '2 KB', 'Yesterday'], ['sketch.png', 'image', '640 KB', '18 December']];
const KEPT = ['Desktop', 'Documents', 'Downloads', 'Music', 'Pictures', 'Projects', 'Videos', 'recovery-codes.txt', 'studio-notes.txt'].map(n => '~/' + n);
const REPO = { '~/Projects': 'Included', '~/studio-notes.txt': 'Included', '~/recovery-codes.txt': 'Encrypted' };

/* What Properties says about a folder: its size with everything below it, and what that is */
const DEPTH = { '~/Scratch': ['401 MB (420,478,976 bytes)', '126 files, 1 folder'] };

/* Kind: the word in the column Type, and the icon */
const KINDS = {
  folder: ['Folder', 'folder'], text: ['Text', 'text'], key: ['Key', 'key-file'], image: ['Picture', 'image'], video: ['Video', 'video'],
  audio: ['Sound', 'audio'], archive: ['Archive', 'archive'], pdf: ['PDF', 'pdf'], table: ['Table', 'sheet'], model: ['3D model', 'app3d'], home: ['Folder', 'home'], trash: ['Trash', 'trash']
};
const PLACES = { Desktop: 'desktop', Documents: 'documents', Downloads: 'downloads', Music: 'music', Pictures: 'pictures', Projects: 'projects', Videos: 'videos' };

/* Programs: name, what it is, icon, size, maker, version, more */
const APPS = {
  firefox: ['Firefox', 'Web browser', 'browser', '312 MB', 'Mozilla', '149.0', 'Browse the web, with tabs, reader view and add-ons.'],
  blender: ['Blender', '3D modelling, animation and rendering', 'app3d', '1.4 GB', 'Blender Foundation', '5.1', 'Model, animate and render in 3D. Edit video, draw in 2D and add effects, all in one app.'],
  gimp: ['GIMP', 'Photo and image editor', 'app-photo', '420 MB', 'The GIMP Team', '3.2', 'Retouch photos, compose images and paint.'],
  inkscape: ['Inkscape', 'Vector drawing', 'x-vector', '380 MB', 'Inkscape Project', '1.5', 'Draw logos, diagrams and illustrations that stay sharp at any size.'],
  libreoffice: ['LibreOffice', 'Documents, tables and slides', 'app-office', '1.1 GB', 'The Document Foundation', '4.2', 'Write letters, calculate tables and prepare slides.'],
  thunderbird: ['Thunderbird', 'Mail and calendar', 'x-mail', '290 MB', 'MZLA', '4.2', 'All your mail accounts and calendars in one window.'],
  vlc: ['VLC', 'Plays almost any film or sound file', 'app-film', '210 MB', 'VideoLAN', '4.2', 'Plays files, discs and streams without looking for extra parts.'],
  audacity: ['Audacity', 'Record and edit sound', 'x-wave', '96 MB', 'Audacity Team', '4.2', 'Record a voice, cut it and clean it up on several tracks.'],
  signal: ['Signal', 'Private messages and calls', 'x-chat', '260 MB', 'Signal Foundation', '4.2', 'Messages and calls that only you and the other side can read.'],
  obs: ['OBS Studio', 'Record or stream your screen', 'app-camera', '340 MB', 'OBS Project', '4.2', 'Mix windows, cameras and sound into one recording or stream.'],
  steam: ['Steam', 'Games and their community', 'x-game', '780 MB', 'Valve', '4.2', 'Buy, install and play games.']
};

/* The two changes that nobody has committed yet, and the versions before them */
const PENDING = [{ t: 'Blender installed', where: 'desktop', when: 'Today 13:31', icon: 'software' }, { t: 'Super + B opens Blender', where: 'every computer', when: 'Today 13:33', icon: 'shortcuts' }];
const VERSIONS = [
  { msg: 'Warmer evenings', day: 'Today', time: '09:12', on: 'desktop', did: ['Night light: warm', 'studio-notes.txt changed'], go: '', icon: 'settings' },
  { msg: 'Firefox and printing', day: 'Monday', time: '18:40', on: 'desktop', did: ['Firefox installed on desktop and thinkpad', 'Printing turned on'], go: 'Going there turns night light off.', icon: 'software' },
  { msg: 'System update', day: 'Monday', time: '08:05', on: 'thinkpad', did: ['New versions of Doma and 9 more'], go: 'Going there turns night light off, removes Firefox and turns printing off.', boot: 1, icon: 'updates' },
  { msg: 'Notes for scene 4', day: '19 December', time: '16:30', on: 'thinkpad', did: ['studio-notes.txt changed'], go: 'Going there turns night light off, removes Firefox, turns printing off and puts back an older system.', boot: 1, icon: 'text' },
  { msg: 'Shot list and printer', day: '16 December', time: '10:08', on: 'desktop', did: ['studio-notes.txt changed'], go: 'Going there turns night light off, removes Firefox, turns printing off and puts back an older system.', boot: 1, icon: 'text' },
  { msg: 'Plain blue wallpaper', day: '12 December', time: '21:17', on: 'desktop', did: ['Wallpaper: plain blue', 'Super + E opens Explorer', 'Projects included in the repository'], go: 'Going there turns night light off, removes Firefox, turns printing off and puts back an older system.', boot: 1, icon: 'appearance' },
  { msg: 'Terminal shortcut', day: '30 November', time: '15:33', on: 'desktop', did: ['Super + Return opens Terminal', 'Index files for Search turned on'], go: 'Going there removes the shortcut Super + E, removes Firefox and puts back an older system.', boot: 1, icon: 'shortcuts' },
  { msg: 'Start fresh', day: '30 November', time: '14:02', on: 'desktop', did: ['The desktop as Doma set it up'], go: 'Going there puts back the desktop as Doma set it up.', boot: 1, icon: 'doma' }];

const PAGES = [['wifi', 'Wi-Fi'], ['bluetooth', 'Bluetooth'], ['displays', 'Displays'], ['appearance', 'Appearance'], ['shortcuts', 'Shortcuts'], ['services', 'Services'], ['storage', 'Storage'], ['computers', 'Computers'], ['git', 'Git']];

const TEXTS = {
  'script.txt': '<b>SCENE 4. THE WORKSHOP, NIGHT</b>\n\nA robot no taller than a teapot stands under the desk lamp. It lifts one foot, thinks, and puts it down again.\n\nThe lamp leans closer.\n\n<b>ROBOT</b>\nI had this yesterday.\n\nIt tries once more. One step. Two. On the third it reaches the edge of the paper and looks over.\n\n<b>SCENE 5. THE HARBOR</b>\n\nMorning. The same robot, very small, at the end of a very long pier.',
  'studio-notes.txt': 'Monday: finish shot 18, send the storyboard to Mira.\nRenders go to Renders. They can be made again, so they don’t need to be kept.\n\nPrinter is on the second shelf. Paper is under it.'
};
