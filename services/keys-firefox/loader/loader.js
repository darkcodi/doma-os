// Firefox skips this line and runs the rest at each start, with all rights. It is `/etc/firefox/mozilla.cfg`, see `nix/modules/firefox.nix`.
// **Nothing here may throw at the top,** or Firefox shows an error instead of starting.
const fails = (what, why) => globalThis.Components?.utils?.printStderr?.(`Doma: ${what}: ${why}\n`);
// Firefox reads only one such file, and the one from its package would be lost without this.
try {
  const own = Services.dirsvc.get("GreD", Components.interfaces.nsIFile);
  own.append("mozilla.cfg");
  Components.utils.evalInSandbox(Components.utils.readUTF8File(own), globalThis);
} catch (why) {
  fails("the settings from the package of this Firefox are missing", why);
}
// The one add-on that Mozilla hasn't signed. For every other one, Firefox still wants a signature.
async function load() {
  const folder = Components.classes["@mozilla.org/file/local;1"].createInstance(Components.interfaces.nsIFile);
  folder.initWithPath("/etc/firefox/doma/addon");
  // The folder in the store. This Firefox stays with it when an update of Doma brings another one.
  folder.normalize();
  const { AddonManager } = ChromeUtils.importESModule("resource://gre/modules/AddonManager.sys.mjs");
  const { isActive } = await AddonManager.installTemporaryAddon(folder);
  if (!isActive) throw "it is turned off";
  // Only now, or nobody would offer to save passwords.
  Services.prefs.getDefaultBranch("").setBoolPref("signon.rememberSignons", false);
}
function start() {
  Services.obs.removeObserver(start, "profile-after-change");
  let waits = true;
  const ends = () => (waits = false);
  load().catch((why) => fails("Doma Keys isn't in this Firefox", why)).then(ends);
  // A tenth of a second, so that it is there before the first page. Never longer than three.
  const { setTimeout } = ChromeUtils.importESModule("resource://gre/modules/Timer.sys.mjs");
  setTimeout(ends, 3000);
  Services.tm.spinEventLoopUntil("Doma Keys", () => !waits);
}
try {
  Services.obs.addObserver(start, "profile-after-change");
} catch (why) {
  fails("Doma Keys isn't in this Firefox", why);
}
