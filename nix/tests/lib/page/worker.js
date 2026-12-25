// Takes the answer to a notification back to the page.
self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (event) => event.waitUntil(self.clients.claim()));
self.addEventListener("notificationclick", (event) => event.waitUntil(answer(event)));

async function answer(event) {
  event.notification.close();
  for (const page of await self.clients.matchAll()) page.postMessage(event.action || "a click");
}
