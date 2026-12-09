// The app's service worker: the file a browser wants before it will treat this page as an app (ADR-0163).
//
// Chrome's installability check wants a worker whose scope covers the page and a `fetch` handler on it. Without one,
// "Add to home screen" makes a bookmark shortcut and the launcher draws a tile of its own — the 32-pixel favicon scaled
// up — while the manifest's icon list is read by no one.
//
// It caches nothing and never calls `respondWith`, so every request the page makes is the network's: a cache would be a
// second copy of an app a deploy cannot move, and a session list served from one is a list that lies about what the
// machine is running (ADR-0017). The `fetch` listener below is the whole of what the check reads.
//
// This file is served at `/sw.js` from `web/public`, unhashed and unmoved, because the URL is the contract: a worker's
// scope is its own directory, and the scope has to be the app's root. Vite copies `public/` into `web/dist` verbatim.

// A worker that took over on install has nothing to migrate — there is no old state to replace — so a new one takes
// over at once rather than waiting for every tab of the old one to close.
self.addEventListener("install", () => {
  self.skipWaiting();
});

// The page that registered this worker is served by it from the moment it claims its clients, which is what makes the
// first page load after an install as installable as the second.
self.addEventListener("activate", (event) => {
  event.waitUntil(self.clients.claim());
});

// The listener the installability check reads. It handles no request: no `respondWith`, so the browser answers every
// one itself.
self.addEventListener("fetch", () => {});
