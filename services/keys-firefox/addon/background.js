// Between the pages and the messenger. It says which page a message is from, which only Firefox knows and no page can fake.
// It decides nothing: that is Rust, on the other side of the port.
"use strict";

let port = null;
const waiting = new Map();
let last = 0;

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
  const number = ++last;
  const answered = message.answer ? new Promise((done) => waiting.set(number, done)) : undefined;
  messenger().postMessage({ ...message, number, page });
  return answered;
});

function arrived(message) {
  if (message.do === "rest") {
    // Nothing is open any more, and nothing is on its way: no program runs until somebody signs in again.
    if (message.number === last) {
      port.disconnect();
      port = null;
    }
    return;
  }
  if (message.number) {
    waiting.get(message.number)?.(message);
    waiting.delete(message.number);
  } else if (message.do === "button") {
    browser.action.setBadgeText({ tabId: message.tab, text: message.text });
  } else {
    // Only to the very document that asked, and not to what has taken its place in the tab.
    const { tab, frame, document } = message.page;
    browser.tabs.sendMessage(tab, message, document ? { documentId: document } : { frameId: frame });
  }
}

browser.action.onClicked.addListener((tab) => {
  messenger().postMessage({ ask: "button", number: ++last, page: { tab: tab.id, frame: 0, url: tab.url, top: tab.url } });
});
