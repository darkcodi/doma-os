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
// What somebody has just sent, by the frame that it was in, until it is clear whether the site took it.
const forms = new Map();

function messenger() {
  if (port) return port;
  port = browser.runtime.connectNative("os.doma.keys");
  port.onMessage.addListener(arrived);
  port.onDisconnect.addListener((gone) => {
    port = null;
    for (const answer of waiting.values()) answer({ error: String(gone.error?.message ?? "gone") });
    waiting.clear();
    forget();
  });
  return port;
}

function post(message, page) {
  const number = ++last;
  messenger().postMessage({ ...message, number, version, page, "is-driven": navigator.webdriver === true });
  return number;
}

const place = (tab, frame) => `${tab} ${frame}`;

browser.runtime.onMessage.addListener((message, sender) => {
  const page = {
    tab: sender.tab.id,
    document: sender.documentId,
    frame: sender.frameId,
    origin: sender.origin,
    url: sender.url,
    top: sender.tab.url,
    private: sender.tab.incognito,
  };
  const number = post(message, page);
  if (message.ask === "sent") {
    const form = { form: message.form, page };
    forms.set(place(page.tab, page.frame), form);
    browser.webNavigation.onCompleted.addListener(navigated);
    // After that, nobody asks any more.
    setTimeout(() => {
      if (forms.get(place(page.tab, page.frame)) === form) forget(page.tab, page.frame);
    }, 60_000);
  }
  return message.answer ? new Promise((answer) => waiting.set(number, answer)) : undefined;
});

function forget(tab, frame) {
  if (tab === undefined) forms.clear();
  else forms.delete(place(tab, frame));
  if (!forms.size) browser.webNavigation.onCompleted.removeListener(navigated);
  rest();
}

// Nothing is open any more, and nothing is on its way: no program runs until somebody signs in again.
function rest() {
  if (!port || done !== last || waiting.size || forms.size) return;
  port.disconnect();
  port = null;
}

// Another page is there after a sign-in. If it asks for a password again, the site didn't take the one before.
function navigated({ tabId, frameId, documentId }) {
  for (const { form, page } of [...forms.values()]) {
    if (page.tab !== tabId || (frameId !== page.frame && frameId !== 0) || documentId === page.document) continue;
    // Some pages show their fields only after a while.
    for (const wait of [1000, 4000]) setTimeout(async () => {
      const again = await browser.tabs.sendMessage(tabId, { do: "look" }, { frameId }).catch(() => null);
      post({ ask: again?.origin === page.origin && again.password ? "back" : "gone", form }, page);
    }, wait);
    forget(page.tab, page.frame);
  }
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
  if (!taken) post({ ask: "button" }, { tab: tab.id, frame: 0, url: tab.url, top: tab.url, private: tab.incognito });
});
