// Service worker of the NotepadEX web app (scope /app/ only).
//
// It keeps a copy of the app on the device, so the app opens without a
// connection once it has been loaded, which "Add to Home Screen" on an
// iPhone relies on. build-app.sh fills in the build stamp and the file list.

const BUILD = "__BUILD__";
const ASSETS = __ASSETS__;
const CACHE = `notepadex-app-${BUILD}`;

self.addEventListener("install", (event) => {
  event.waitUntil(
    caches
      .open(CACHE)
      // The page has just loaded most of these: the browser only asks whether
      // its copies are still right.
      .then((cache) => cache.addAll(ASSETS.map((url) => new Request(url, { cache: "no-cache" }))))
      .then(() => self.skipWaiting()),
  );
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((names) =>
        Promise.all(
          names
            .filter((name) => name.startsWith("notepadex-app-") && name !== CACHE)
            .map((name) => caches.delete(name)),
        ),
      )
      .then(() => self.clients.claim()),
  );
});

self.addEventListener("fetch", (event) => {
  const request = event.request;
  if (request.method !== "GET") return;
  const url = new URL(request.url);
  if (url.origin !== self.location.origin) return;

  // The page itself: the newest when online, the stored copy when not.
  if (request.mode === "navigate") {
    event.respondWith(
      fetch(request).catch(() => caches.match("./", { cacheName: CACHE })),
    );
    return;
  }
  // The fonts of Arabic, Hebrew and the Indic scripts, and the grammars of
  // C#, Swift, SQL and the other less common languages, and the language
  // servers are fetched when a document needs them, and what runs the code of
  // extensions when one is first used. So is the Help Book in the language of
  // the interface. They are kept from then on.
  if (/\/(fonts|grammars|lsp|ext|help)\//.test(url.pathname)) {
    event.respondWith(
      caches.open(CACHE).then((cache) =>
        cache.match(request).then(
          (hit) =>
            hit ||
            fetch(request).then((response) => {
              if (response.ok) cache.put(request, response.clone());
              return response;
            }),
        ),
      ),
    );
    return;
  }
  // Everything else is stamped with its build, so a stored copy is right.
  event.respondWith(
    caches.match(request, { cacheName: CACHE }).then((hit) => hit || fetch(request)),
  );
});
