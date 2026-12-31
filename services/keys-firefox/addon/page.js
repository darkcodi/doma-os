// In every frame of every page. It describes a field that somebody clicks, and fills it when Doma says so. What a field is for is decided
// in Rust, and what somebody has typed leaves the page only if Rust says that they sign in here.
"use strict";

const TYPES = ["text", "email", "tel", "password", "url", "number"];
// The last field that somebody used: `field`, the `fields` around it, and the number of the two.
let now = null;
let forms = 0;
// Tells this page from the next one in the same tab.
const own = crypto.randomUUID();

const say = (message) => browser.runtime.sendMessage(message).catch(() => {});
const inner = (element) => element?.openOrClosedShadowRoot;
// Everything that a page types or gets is Base64, so that no copy with other signs stays anywhere.
const pack = (text) => new TextEncoder().encode(text).toBase64();
const unpack = (text) => new TextDecoder().decode(Uint8Array.fromBase64(text));

function* inputs(root) {
  const all = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT);
  for (let node = all.currentNode; node; node = all.nextNode()) {
    if (node.localName === "input" && TYPES.includes(node.type)) yield node;
    if (inner(node)) yield* inputs(inner(node));
  }
}

const asField = (element) => (element?.localName === "input" && TYPES.includes(element.type) ? element : null);

// Fields for a password. One stays that while the page shows what is in it, after a click on an eye or on "Show".
const secret = new WeakSet();
function isPassword(field) {
  if (field.type === "password") secret.add(field);
  return secret.has(field);
}

// The field itself, also in a closed shadow root, where an event only names the element around it.
function innermost(element) {
  while (inner(element)?.activeElement) element = inner(element).activeElement;
  return asField(element);
}

const target = (event) => innermost(event.composedPath()[0]);

function shows(field) {
  const box = field.getBoundingClientRect();
  return box.width >= 20 && box.height >= 8 && field.checkVisibility({ opacityProperty: true, visibilityProperty: true });
}

// Whether somebody can see it, and nothing is over its middle. Or it is further up or down on the page, where they get by scrolling.
function seen(field) {
  if (!shows(field)) return false;
  const box = field.getBoundingClientRect();
  const [x, y] = [box.x + box.width / 2, box.y + box.height / 2];
  const isAside = y < 0 || y >= innerHeight;
  if (isAside && x >= 0 && x < innerWidth) return y + scrollY >= 0 && y + scrollY < document.scrollingElement?.scrollHeight;
  return field.contains(field.getRootNode().elementFromPoint(x, y));
}

// Half a letter at the end would make the whole message unreadable for the service.
const short = (text) => text.slice(0, 80).toWellFormed();

const about = (field) => ({
  type: isPassword(field) ? "password" : field.type,
  autocomplete: short(field.autocomplete),
  name: short(field.name),
  id: short(field.id),
  label: short(field.labels?.[0]?.innerText ?? field.ariaLabel ?? field.placeholder ?? ""),
  most: field.maxLength,
  filled: field.value !== "",
  seen: seen(field),
});

// The fields that belong together: those of a form, or all that somebody can see.
function together(field) {
  const all = field.form ? [...field.form.elements].filter(asField) : [...inputs(document)];
  return (all.includes(field) ? all : [field, ...all]).filter((one) => one === field || seen(one)).slice(0, 30);
}

// Inside of Firefox's window, in dots of the screen. Firefox doesn't know where its window is. If it says nothing at all about places, so that
// nobody can be told apart by it, the list opens at the pointer.
function placeOf(field) {
  if (mozInnerScreenY === 0 && !matchMedia("(display-mode: fullscreen)").matches) return [0, 0, 0, 0];
  const box = field.getBoundingClientRect();
  return [mozInnerScreenX + box.x, mozInnerScreenY + box.y, box.width, box.height].map((one) => one * devicePixelRatio);
}

function ask(field, more) {
  const fields = together(field);
  now = { form: ++forms, field, fields, box: field.getBoundingClientRect(), shows: !more.quiet };
  // Of a page that waits for a passkey, see `passkeys.js`.
  const passkey = typeof passkeyThatWaits === "function" ? passkeyThatWaits() : {};
  say({ ask: "field", form: now.form, at: fields.indexOf(field), fields: fields.map(about), place: placeOf(field), ...passkey, ...more });
}

addEventListener("click", (event) => {
  const field = event.isTrusted && target(event);
  if (field) ask(field, {});
}, true);

addEventListener("keydown", (event) => {
  const field = event.isTrusted && target(event);
  if (!field) return;
  if (event.key === "ArrowDown") ask(field, { "by-key": true });
  else if (event.key === "Enter") sent(field.getRootNode());
  // Somebody types without a click before. No list is in their way, but the login can be saved.
  else if (isPassword(field) && !now?.fields.includes(field)) ask(field, { quiet: true });
}, true);

// A list that is open belongs to a place that isn't there any more.
function away() {
  if (!now?.shows) return;
  now.shows = false;
  say({ ask: "away", form: now.form });
}

addEventListener("scroll", () => {
  const [box, was] = [now?.shows && now.field.getBoundingClientRect(), now?.box];
  if (box && Math.hypot(box.x - was.x, box.y - was.y) > 4) away();
}, { capture: true, passive: true });
addEventListener("blur", (event) => {
  if (now?.shows && target(event) === now.field) away();
}, true);

function put(field, value) {
  if (!field?.isConnected || !seen(field)) return;
  field.focus();
  // Past what a framework has put over `value`, so that it notices the change.
  field.value = value;
  const how = { bubbles: true, composed: true };
  field.dispatchEvent(new InputEvent("input", { ...how, inputType: "insertReplacementText", data: value }));
  field.dispatchEvent(new Event("change", how));
}

browser.runtime.onMessage.addListener((message) => {
  if (message.do === "fill" && now?.form === message.form) {
    now.shows = false;
    for (const [at, value] of message.values) put(now.fields[at], unpack(value));
  } else if (message.do === "watch" && now?.form === message.form) {
    watch(now.field);
  } else if (message.do === "look") {
    return Promise.resolve({ own, origin: location.origin, password: asksForPassword() });
  } else if (message.do === "ask" && isInUse()) {
    const field = innermost(document.activeElement) ?? [...inputs(document)].find((one) => isPassword(one) && seen(one));
    if (!field) return;
    ask(field, { ask: "button", place: [0, 0, 0, 0] });
    return Promise.resolve(true);
  }
});

// The frame that has the keyboard, and the page itself if none has it.
function isInUse() {
  const isFurtherIn = ["iframe", "frame"].includes(document.activeElement?.localName);
  return document.hasFocus() ? !isFurtherIn : window === top && !isFurtherIn;
}

const asksForPassword = () => [...inputs(document)].some((one) => isPassword(one) && shows(one));

// Where somebody signs in, by the document or shadow root.
const watched = new WeakMap();
function watch(field) {
  const root = field.getRootNode();
  const known = watched.has(root);
  watched.set(root, { field, at: -1000 });
  if (known) return;
  root.addEventListener("submit", () => sent(root), true);
  // A page without a form has only a button and the Enter key.
  root.addEventListener("click", (event) => {
    if (event.isTrusted && event.target.closest?.("button, input[type=submit], input[type=button], [role=button]")) sent(root);
  }, true);
}

function sent(root) {
  const signing = watched.get(root);
  // One click is also a `submit`.
  if (!signing?.field.isConnected || performance.now() - signing.at < 500) return;
  const fields = together(signing.field);
  if (!fields.some((one) => one.value)) return;
  signing.at = performance.now();
  const form = ++forms;
  // Without a password, it is only the name, and the next page asks for the rest.
  const follows = fields.some((one) => isPassword(one) && one.value);
  say({ ask: "sent", form, own, follows, fields: fields.map(about), values: fields.map((one) => pack(one.value.slice(0, 1000))) });
  if (!follows) return;
  // Whether the site takes it: no field for a password is there any more, and none comes back. Another page is up to `background.js`.
  let taken = false;
  for (const seconds of [1, 2, 4, 8, 16, 30]) setTimeout(() => {
    if (taken === asksForPassword()) {
      taken = !taken;
      say({ ask: taken ? "gone" : "back", form });
    }
  }, seconds * 1000);
}
