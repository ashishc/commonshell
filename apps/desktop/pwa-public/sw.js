// The phone web app's service worker.
//
// - The app opens fast and offline: built files (hashed names, so they never
//   change) are served from the cache, and the page itself from the network
//   when it can be reached, else from the cache.
// - Web push from the Mac shows a notification, unless the app is on screen
//   (it shows the session already). Tapping one opens its session, or the
//   assistant on its card.

// v2: v1 could hold the page under an asset's name (see below).
// v3: drops the cached page that loaded the analytics script.
const CACHE = "commonshell-v3";

self.addEventListener("install", (event) => {
  event.waitUntil(caches.open(CACHE).then((c) => c.addAll(["/", "/theme.js", "/manifest.webmanifest", "/icon-192.png"])));
  self.skipWaiting();
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) => Promise.all(keys.filter((k) => k !== CACHE).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  );
});

self.addEventListener("fetch", (event) => {
  const req = event.request;
  const url = new URL(req.url);
  if (req.method !== "GET" || url.origin !== self.location.origin) return;
  if (req.mode === "navigate") {
    event.respondWith(
      fetch(req)
        .then((res) => {
          const copy = res.clone();
          void caches.open(CACHE).then((c) => c.put("/", copy));
          return res;
        })
        .catch(() => caches.match("/").then((r) => r ?? Response.error())),
    );
    return;
  }
  event.respondWith(
    caches.match(req).then(
      (hit) =>
        hit ??
        fetch(req).then((res) => {
          // A file from an older build answers with the page itself (the host's
          // fallback), not a 404: never keep that under the file's name.
          const page = (res.headers.get("content-type") ?? "").startsWith("text/html");
          if (res.ok && !page && (url.pathname.startsWith("/assets/") || /\.(png|webmanifest|wasm)$/.test(url.pathname))) {
            const copy = res.clone();
            void caches.open(CACHE).then((c) => c.put(req, copy));
          }
          return res;
        }),
    ),
  );
});

self.addEventListener("push", (event) => {
  let data = {};
  try {
    data = event.data ? event.data.json() : {};
  } catch {
    data = { body: event.data ? event.data.text() : "" };
  }
  event.waitUntil(
    self.clients.matchAll({ type: "window", includeUncontrolled: true }).then((windows) => {
      if (windows.some((w) => w.visibilityState === "visible" && w.focused)) return;
      return self.registration.showNotification(data.title || "Commonshell", {
        body: data.body || "",
        icon: "/icon-192.png",
        badge: "/icon-192.png",
        tag: data.card ? `card-${data.card}` : data.id ? `session-${data.id}` : undefined,
        data: { id: data.id || null, card: data.card || null },
      });
    }),
  );
});

self.addEventListener("notificationclick", (event) => {
  event.notification.close();
  const { id, card } = event.notification.data || {};
  const target = card ? `/#assistant=${encodeURIComponent(card)}` : id ? `/#session=${encodeURIComponent(id)}` : "/";
  event.waitUntil(
    self.clients.matchAll({ type: "window", includeUncontrolled: true }).then((windows) => {
      const open = windows[0];
      if (open) return open.focus().then((w) => (target !== "/" ? w.navigate(target) : w));
      return self.clients.openWindow(target);
    }),
  );
});
