// Between the pages and the messenger. It says which page a message is from, which only Firefox knows and no page can fake.
// It decides nothing: that is Rust, on the other side of the port.
"use strict";

const version = parseInt(browser.runtime.getManifest().version, 10);
let port = null;
let last = 0;
// The last number after which the service has nothing left to do.
let done = -1;
// Pages that wait for an answer, by the number of their message.
const waiting = new Map();
// How many times it still has to look whether a site took what somebody has just sent.
let looks = 0;

function messenger() {
  if (port) return port;
  port = browser.runtime.connectNative("os.doma.keys");
  port.onMessage.addListener(arrived);
  port.onDisconnect.addListener((gone) => {
    port = null;
    for (const answer of waiting.values()) answer({ error: String(gone.error?.message ?? "gone") });
    waiting.clear();
  });
  return port;
}

function post(message, page) {
  const number = ++last;
  messenger().postMessage({ ...message, number, version, page, "is-driven": navigator.webdriver === true });
  return number;
}

// Once for each start of Firefox, so that Doma Keys can say in its window that this is here.
const begins = () => void post({ ask: "begins" });
browser.runtime.onInstalled.addListener(begins);
browser.runtime.onStartup.addListener(begins);

// A page can give itself an address of a megabyte, and only its start matters.
const short = (address) => address?.slice(0, 2000).toWellFormed();

browser.runtime.onMessage.addListener((message, sender) => {
  const page = {
    tab: sender.tab.id,
    document: sender.documentId,
    frame: sender.frameId,
    origin: sender.origin,
    url: short(sender.url),
    top: short(sender.tab.url),
    private: sender.tab.incognito,
  };
  const number = post(message, page);
  if (message.follows) follow({ form: message.form, own: message.own, page });
  return message.answer ? new Promise((answer) => waiting.set(number, answer)) : undefined;
});

// Nothing is open any more, and nothing is on its way: no program runs until somebody signs in again.
function rest() {
  if (!port || done !== last || waiting.size || looks) return;
  port.disconnect();
  port = null;
}

// After a sign-in, there may be another page. If that one asks for a password again, the site didn't take the one before. Some pages show their
// fields only after a while. As long as it is the same page, `page.js` looks itself.
function follow({ form, own, page }) {
  let said = null;
  for (const seconds of [1, 2, 4, 8, 16, 30]) {
    looks += 1;
    setTimeout(async () => {
      const now = await look(page);
      const ask = now?.origin === page.origin && now.password ? "back" : "gone";
      // Without an answer, the page is still on its way at first. Later on, it is one that this add-on doesn't see, such as a picture.
      if ((now ? now.own !== own : seconds >= 4) && ask !== said) {
        said = ask;
        post({ ask, form }, page);
      }
      looks -= 1;
      rest();
    }, seconds * 1000);
  }
}

// The frame can be gone, and then the page around it says.
async function look({ tab, frame }) {
  const ask = (frameId) => browser.tabs.sendMessage(tab, { do: "look" }, { frameId }).catch(() => null);
  return (await ask(frame)) ?? (frame ? ask(0) : null);
}

function arrived(message) {
  if (message.do === "rest") {
    done = message.number;
    rest();
  } else if (message.number) {
    waiting.get(message.number)?.(message);
    waiting.delete(message.number);
    rest();
  } else if (message.do === "button") {
    // In the colors of what is selected. The usual red would say that something is wrong.
    browser.action.setBadgeBackgroundColor({ tabId: message.tab, color: "#0a246a" });
    browser.action.setBadgeText({ tabId: message.tab, text: message.text });
  } else {
    // Only to the very document that asked, and not to what has taken its place in the tab.
    const { tab, frame, document } = message.page;
    browser.tabs.sendMessage(tab, message, document ? { documentId: document } : { frameId: frame }).catch(() => {});
  }
}

// Somebody clicks the key in the toolbar. The frame that they work in says which fields it has, and without any, there is still a list.
browser.action.onClicked.addListener(async (tab) => {
  const taken = await browser.tabs.sendMessage(tab.id, { do: "ask" }).catch(() => false);
  if (!taken) post({ ask: "button" }, { tab: tab.id, frame: 0, url: short(tab.url), top: short(tab.url), private: tab.incognito });
});
