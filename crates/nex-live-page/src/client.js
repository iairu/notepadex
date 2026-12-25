// Put into every page of NotepadEX's live preview: updates the page when
// its files change. A style sheet is exchanged where it is, and so is the
// text of a page without scripts; other changes load the page again.
(() => {
  "use strict";
  const me = document.currentScript;
  if (!me) return;
  const base = new URL(".", me.src);
  const own = decodeURIComponent(me.dataset.page);
  const since = me.dataset.notepadex;
  // the page is as its author wrote it again
  me.remove();

  const NEW = "notepadex-live";
  const changed = new Set();
  let timer = 0;
  let reloading = false;
  let updating = Promise.resolve();

  const reload = () => {
    if (reloading) return;
    reloading = true;
    location.reload();
  };

  /** The file an address leads to; "" when it is of another server. */
  const fileOf = (address) => {
    try {
      const url = new URL(address, document.baseURI);
      return url.origin === location.origin ? decodeURIComponent(url.pathname).slice(1) : "";
    } catch {
      return "";
    }
  };
  // (Windows does not tell a from A)
  const same = (a, b) => a.toLowerCase() === b.toLowerCase();

  // ----- style sheets -----

  /** Style sheets that stay until the one after them is loaded. */
  const leaving = new Map();

  const styles = (name) => {
    let found = false;
    for (const link of document.querySelectorAll("link[rel~=stylesheet i][href]")) {
      if (leaving.has(link) || !same(fileOf(link.href), name)) continue;
      found = true;
      const url = new URL(link.href);
      url.searchParams.set(NEW, Date.now().toString(36) + Math.random().toString(36).slice(2, 6));
      const next = link.cloneNode();
      next.href = url.pathname + url.search;
      // the old one goes when the new one is there, so nothing flashes
      next.onload = next.onerror = () => {
        link.remove();
        leaving.delete(link);
      };
      leaving.set(link, next);
      link.after(next);
    }
    return found;
  };

  // ----- the page itself -----

  /** Whether scripts may have made the page what it is. */
  const scripted = (doc) =>
    [...doc.scripts].some((s) => !s.type || /^(module|importmap|(text|application)\/(java|ecma|jsx?|babel).*)$/i.test(s.type));

  const pathOf = (address) => {
    try {
      const url = new URL(address, document.baseURI);
      return url.pathname + url.search;
    } catch {
      return "";
    }
  };
  /** The address before `styles` changed it. */
  const withoutMark = (address) => address.replace(new RegExp(`[?&]${NEW}=\\w+$`), "");

  const update = (now, next) => {
    if (now.nodeType !== next.nodeType || now.nodeName !== next.nodeName || now.namespaceURI !== next.namespaceURI) {
      now.replaceWith(document.importNode(next, true));
      return;
    }
    if (now.nodeType !== Node.ELEMENT_NODE) {
      if (now.data !== next.data) now.data = next.data;
      return;
    }
    // (what is in it is text here and elements there)
    if (now.localName === "noscript") return;
    if (now.localName === "template") {
      if (now.innerHTML !== next.innerHTML) now.innerHTML = next.innerHTML;
    }
    for (const { name } of [...now.attributes]) {
      if (!next.hasAttribute(name)) now.removeAttribute(name);
    }
    for (const { name, value } of [...next.attributes]) {
      const had = now.getAttribute(name);
      if (had === value) continue;
      if (now.localName === "link" && name === "href" && had && withoutMark(had) === pathOf(value)) continue;
      try {
        now.setAttribute(name, value);
      } catch {
        // a tag that is being typed: <p "
      }
    }
    children(now, next);
  };

  /** Keeps what is equal at the start and at the end. */
  const children = (now, next) => {
    const old = [...now.childNodes].filter((n) => !leaving.has(n));
    const all = [...next.childNodes];
    let from = 0;
    while (from < old.length && from < all.length && old[from].isEqualNode(all[from])) from++;
    let a = old.length;
    let b = all.length;
    while (a > from && b > from && old[a - 1].isEqualNode(all[b - 1])) {
      a--;
      b--;
    }
    const end = old[a] ?? null;
    for (let i = from; i < Math.max(a, b); i++) {
      if (i >= b) old[i].remove();
      else if (i >= a) now.insertBefore(document.importNode(all[i], true), end);
      else update(old[i], all[i]);
    }
  };

  const page = async () => {
    if (scripted(document)) return reload();
    let html;
    try {
      const answer = await fetch(location.href, { cache: "no-store" });
      if (!answer.ok) return;
      html = await answer.text();
    } catch {
      return;
    }
    const next = new DOMParser().parseFromString(html, "text/html");
    next.querySelector("script[data-notepadex]")?.remove();
    if (scripted(next) || next.compatMode !== document.compatMode) return reload();
    update(document.documentElement, next.documentElement);
    for (const [link, after] of leaving) {
      if (after.isConnected) continue;
      link.remove();
      leaving.delete(link);
    }
  };

  // ----- what changed -----

  const used = (name) =>
    performance.getEntriesByType("resource").some((e) => same(fileOf(e.name), name));

  const flush = () => {
    const names = [...changed];
    changed.clear();
    let again = false;
    let text = false;
    for (const name of names) {
      if (same(name, own)) text = true;
      else if (/\.css$/i.test(name)) again ||= !styles(name) && used(name);
      // another page of the folder, unless it is in a frame
      else if (/\.(x|s)?html?$/i.test(name)) again ||= used(name);
      else again = true;
    }
    if (again) reload();
    else if (text) updating = updating.then(page);
  };

  /** Loading a page again waits for a pause in the typing. */
  const quick = (name) => (same(name, own) ? !scripted(document) : /\.css$/i.test(name));

  const events = new EventSource(new URL("events?since=" + since, base));
  events.onmessage = (e) => {
    changed.add(decodeURIComponent(e.data));
    clearTimeout(timer);
    timer = setTimeout(flush, [...changed].every(quick) ? 30 : 300);
  };
  addEventListener("pagehide", () => events.close());
  // back from the history, without a connection
  addEventListener("pageshow", (e) => e.persisted && reload());
})();
