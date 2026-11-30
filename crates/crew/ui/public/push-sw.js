// Crew's web notifications, and nothing else (docs/design/web-push.md).
//
// This worker shows what the Mac's daemon pushes and opens the chat a
// notification is about. It has no fetch handler and keeps no cache: every
// page and API request goes to the network as before, so an old copy of the
// app can never be served from here.

self.addEventListener("install", () => {
  // A new copy of this file takes over at once; there is no cache to warm.
  self.skipWaiting();
});

self.addEventListener("activate", (event) => {
  event.waitUntil(self.clients.claim());
});

self.addEventListener("push", (event) => {
  let data = {};
  try {
    data = event.data ? event.data.json() : {};
  } catch {
    data = { body: event.data ? event.data.text() : "" };
  }
  const title = data.title || "Crew";
  event.waitUntil(
    self.registration.showNotification(title, {
      body: data.body || "",
      tag: data.tag || undefined,
      // A newer notice for the same chat replaces the old one, and still rings.
      renotify: !!data.tag,
      icon: "/icons/icon-192.png",
      badge: "/icons/icon-192.png",
      data: { chat: data.chat || "" },
    }),
  );
});

self.addEventListener("notificationclick", (event) => {
  event.notification.close();
  const chat = (event.notification.data && event.notification.data.chat) || "";
  const url = chat ? `/?chat=${encodeURIComponent(chat)}` : "/";
  event.waitUntil(
    (async () => {
      const open = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
      for (const client of open) {
        // The app is open: bring it forward and tell it which chat.
        if ("focus" in client) {
          await client.focus();
          client.postMessage({ type: "crew-open-chat", chat });
          return;
        }
      }
      await self.clients.openWindow(url);
    })(),
  );
});
