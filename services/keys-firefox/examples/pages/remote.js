// The trial asks, and this page answers. No program controls this Firefox, so nobody could look into a page otherwise.
"use strict";
if (window === top) (async () => {
  const own = `${location.pathname} ${Math.random()}`;
  for (;;) {
    const { js } = await (await fetch(`/next?${encodeURIComponent(own)}`)).json();
    let said;
    try {
      said = { value: (await new Function(`return (async () => { ${js}\n })()`)()) ?? null };
    } catch (problem) {
      said = { error: String(problem) };
    }
    await fetch("/said", { method: "POST", body: JSON.stringify(said) });
  }
})();
// Where the middle of a field is, inside of the page.
function middle(field) {
  let { x, y, width, height } = field.getBoundingClientRect();
  for (let frame = field.ownerDocument.defaultView; frame !== top; frame = frame.parent) {
    const around = frame.frameElement.getBoundingClientRect();
    x += around.x;
    y += around.y;
  }
  return [x + width / 2, y + height / 2];
}
