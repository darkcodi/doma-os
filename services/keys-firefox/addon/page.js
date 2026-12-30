// In every frame of every page. It describes a field that somebody clicks, and fills it when Doma says so. It never looks through
// a page by itself, and what a field is for is decided in Rust.
"use strict";

const TYPES = ["text", "email", "tel", "password", "url", "number"];
let now = null; // The field with the list.
let open = false;

const say = (message) => browser.runtime.sendMessage(message);
const inner = (element) => element?.openOrClosedShadowRoot;

function* inputs(root) {
  const all = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT);
  for (let node = all.currentNode; node; node = all.nextNode()) {
    if (node.localName === "input" && TYPES.includes(node.type)) yield node;
    if (inner(node)) yield* inputs(inner(node));
  }
}

// The field itself, also in a closed shadow root, where an event only names the element around it.
function target(event) {
  let element = event.composedPath()[0];
  while (inner(element)?.activeElement) element = inner(element).activeElement;
  return element?.localName === "input" && TYPES.includes(element.type) ? element : null;
}

// Whether somebody can see it: large enough, not transparent, and nothing over its middle.
function seen(field) {
  const box = field.getBoundingClientRect();
  if (box.width < 20 || box.height < 8) return false;
  if (!field.checkVisibility({ opacityProperty: true, visibilityProperty: true })) return false;
  const root = field.getRootNode();
  const [x, y] = [box.x + box.width / 2, box.y + box.height / 2];
  return field.contains(root.elementFromPoint(x, y));
}

const about = (field) => ({
  type: field.type,
  autocomplete: field.autocomplete,
  name: field.name.slice(0, 80),
  id: field.id.slice(0, 80),
  label: (field.labels?.[0]?.innerText ?? field.ariaLabel ?? field.placeholder ?? "").slice(0, 80),
  filled: field.value !== "",
  seen: seen(field),
});

// The fields that belong together: those of a form, or all that somebody can see.
function together(field) {
  const all = field.form ? [...field.form.elements].filter((one) => TYPES.includes(one.type)) : [...inputs(document)];
  return (all.includes(field) ? all : [field, ...all]).filter((one) => one === field || seen(one)).slice(0, 30);
}

function ask(field) {
  const box = field.getBoundingClientRect();
  const fields = together(field);
  now = { field, fields };
  watch(field);
  say({
    ask: "field",
    at: fields.indexOf(field),
    fields: fields.map(about),
    // Inside of Firefox's window, in dots of the screen. Firefox doesn't know where its window is.
    place: [mozInnerScreenX + box.x, mozInnerScreenY + box.y, box.width, box.height].map((one) => one * devicePixelRatio),
  });
}

addEventListener("click", (event) => {
  const field = event.isTrusted && target(event);
  if (field) ask(field);
}, true);

addEventListener("keydown", (event) => {
  if (!event.isTrusted) return;
  const field = target(event);
  if (open && ["ArrowDown", "ArrowUp", "Enter", "Escape"].includes(event.key)) {
    event.preventDefault();
    event.stopImmediatePropagation();
    say({ ask: "key", key: event.key });
  } else if (field && event.key === "ArrowDown") ask(field);
  else if (field?.type === "password" && event.key === "Enter") sent(field);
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
  if (message.do === "open") open = message.open;
  if (message.do === "fill" && now) {
    open = false;
    for (const [at, value] of message.values) put(now.fields[at], value);
  }
});

// Where somebody signs in. A frame without a form has only a button and the Enter key.
const watched = new WeakSet();
function watch(field) {
  const root = field.getRootNode();
  if (watched.has(root)) return;
  watched.add(root);
  root.addEventListener("submit", (event) => sent(event.target.elements?.[0] ?? field), true);
  root.addEventListener("click", (event) => {
    if (event.isTrusted && event.target.closest?.("button, input[type=submit], [role=button]")) sent(field);
  }, true);
}

function sent(field) {
  const fields = together(field);
  const filled = fields.filter((one) => one.value);
  if (!filled.length) return;
  say({ ask: "sent", fields: fields.map(about), values: fields.map((one) => one.value.slice(0, 1000)) });
}
