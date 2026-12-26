// The web app's sessions in IndexedDB, called from platform/web_store.rs.
//
// Every tab of the browser has a session of its own, at a place of its own:
// a random name that the tab keeps in its sessionStorage, so a reload finds
// it again. The tab holds a Web Lock on the name for as long as it is open:
// nobody else takes that session.
//
// `session` holds a record for each place, { json, keys, blank }: the
// session's JSON, where the text of a document is the key of its record in
// `texts` (UTF-8 bytes), all those keys, and whether it has no document worth
// keeping. Only the texts that changed are written again, in one transaction
// with the session: what is stored is always whole.
//
// A new tab goes on with the sessions of tabs that were closed. Theirs are
// deleted in the transaction that stores their documents as this tab's own.

const LOCK = "notepadex-session:";
// In the sessionStorage: this tab's place.
const PLACE = "notepadex:place";
// In the localStorage: tabs that were closed (or left), by place. A tab the
// browser put to sleep has no lock and no mark.
const LEFT = "notepadex:left:";
// In the localStorage: sessions of visits without IndexedDB, by place, and
// the one of earlier versions.
const FALLBACK = "notepadex.session.v1.";
const OLDEST = "notepadex.session.v1";
// The place of what earlier versions stored, which had one session for all
// tabs (web_fs.js has it too).
const EARLIER = "earlier";
// In the localStorage: which documents are in the cloud (crate::cloud), of
// earlier versions and by place.
const OLD_LINKS = "notepadex.links.v1";
const linksOf = (name) => `notepadex.links-${name}.v1`;

let database = null;
let place = null;
// Places whose documents are here now, and not stored here yet.
let taken = [];

// A browser that never answers must not keep the app from starting.
const PATIENCE = 5000;

function db() {
  database ??= new Promise((resolve, reject) => {
    const open = indexedDB.open("notepadex-session", 2);
    const timer = setTimeout(() => reject(new Error("IndexedDB does not answer")), PATIENCE);
    open.onupgradeneeded = (event) => {
      if (event.oldVersion < 1) {
        open.result.createObjectStore("session");
        open.result.createObjectStore("texts");
        return;
      }
      const sessions = open.transaction.objectStore("session");
      const json = sessions.get("current");
      const keys = open.transaction.objectStore("texts").getAllKeys();
      keys.onsuccess = () => {
        if (json.result !== undefined) sessions.put({ json: json.result, keys: keys.result, blank: false }, EARLIER);
        sessions.delete("current");
      };
    };
    open.onsuccess = () => {
      clearTimeout(timer);
      open.result.onclose = () => (database = null);
      open.result.onversionchange = () => {
        open.result.close();
        database = null;
      };
      resolve(open.result);
    };
    open.onerror = () => {
      clearTimeout(timer);
      reject(open.error);
    };
  }).catch((err) => {
    database = null;
    throw err;
  });
  return database;
}

// Safari drops the connection of an app that was in the background: then
// the work is done again with a new one.
async function connected(work) {
  try {
    return await work(await db());
  } catch (err) {
    if (!err || !["InvalidStateError", "UnknownError"].includes(err.name)) throw err;
    database = null;
    return work(await db());
  }
}

// ----- whose session is whose --------------------------------------------------

// Takes the lock of place `name` until the page is gone; false when another
// tab has it for longer than `wait` milliseconds.
function hold(name, wait) {
  if (!navigator.locks) return Promise.resolve(true);
  return new Promise((resolve) => {
    const held = (lock) => {
      resolve(lock !== null);
      return lock && new Promise(() => {});
    };
    const how = wait ? { signal: AbortSignal.timeout(wait) } : { ifAvailable: true };
    navigator.locks.request(LOCK + name, how, held).catch(() => resolve(false));
  });
}

// The places of the open tabs; null when this browser cannot tell.
async function openPlaces() {
  if (!navigator.locks) return null;
  const { held } = await navigator.locks.query();
  return held.filter((l) => l.name.startsWith(LOCK)).map((l) => l.name.slice(LOCK.length));
}

function kept(storage, key) {
  try {
    return window[storage].getItem(key);
  } catch (err) {
    return null;
  }
}

function forget(...keys) {
  try {
    for (const key of keys) localStorage.removeItem(key);
  } catch (err) {
    // nothing was kept there either
  }
}

function age(json) {
  try {
    return JSON.parse(json).updated_ms || 0;
  } catch (err) {
    return 0;
  }
}

// Every stored session: place -> { json, keys, blank, at }. Those of the
// localStorage have their texts in the JSON, and no `keys`.
async function allStored(usable) {
  const all = new Map();
  if (usable) {
    await connected(
      (db) =>
        new Promise((resolve, reject) => {
          const tx = db.transaction("session", "readonly");
          const names = tx.objectStore("session").getAllKeys();
          const records = tx.objectStore("session").getAll();
          tx.oncomplete = () => {
            names.result.forEach((n, i) => all.set(n, { ...records.result[i], at: age(records.result[i].json) }));
            resolve();
          };
          tx.onabort = () => reject(tx.error);
        }),
    );
  }
  const newest = Math.max(0, ...Array.from(all.values(), (r) => r.at));
  let names = [];
  try {
    names = Object.keys(localStorage).filter((k) => k.startsWith(FALLBACK));
  } catch (err) {
    // no storage at all
  }
  const local = names.map((k) => [k.slice(FALLBACK.length), kept("localStorage", k)]);
  const oldest = kept("localStorage", OLDEST);
  // (an old copy of what is in IndexedDB otherwise)
  if (oldest !== null && age(oldest) > newest) local.push([EARLIER, oldest]);
  for (const [name, json] of local) {
    const at = age(json);
    if (json !== null && !(all.has(name) && all.get(name).at >= at)) all.set(name, { json, blank: false, at });
  }
  return all;
}

// The texts with these keys, in the same order.
function textsOf(keys) {
  return connected(
    (db) =>
      new Promise((resolve, reject) => {
        const tx = db.transaction("texts", "readonly");
        const found = keys.map((key) => tx.objectStore("texts").get(key));
        tx.oncomplete = () => resolve(found.map((r) => r.result));
        tx.onabort = () => reject(tx.error);
      }),
  );
}

// How long to wait for the lock of the page this one replaces. A copy of an
// open tab has the same place, and never gets it.
function patience() {
  const [how] = performance.getEntriesByType("navigation");
  return how && how.type === "reload" ? 10000 : 1000;
}

// Leaves `name` to a later tab.
function leave(name) {
  try {
    localStorage.setItem(LEFT + name, String(Date.now()));
  } catch (err) {
    // then it is taken over once no other tab is open
  }
}

async function newPlace() {
  const name = Array.from(crypto.getRandomValues(new Uint32Array(4)), (n) => n.toString(36)).join("");
  await hold(name, 0);
  return name;
}

function leaves() {
  addEventListener("pagehide", () => leave(place));
  addEventListener("pageshow", (event) => {
    if (!event.persisted) return;
    forget(LEFT + place);
    hold(place, 0);
  });
}

// Finds this tab's session, or those of closed tabs: [usable, place, places
// that are in use or stored, sessions], each session as [place, json, keys,
// texts], this tab's own first. `usable`: IndexedDB can be used.
export async function storeLoad() {
  let usable = true;
  try {
    await db();
  } catch (err) {
    console.warn("NotepadEX: IndexedDB is not available", err);
    usable = false;
  }
  const own = kept("sessionStorage", PLACE);
  if (own && (await hold(own, patience()))) place = own;
  let all;
  try {
    all = await allStored(usable);
  } catch (err) {
    console.warn("NotepadEX: IndexedDB cannot be read", err);
    usable = false;
    all = await allStored(false);
  }
  if (place && !usable && !all.has(place)) {
    // what cannot be read now stays where it is
    leave(place);
    place = null;
  }
  const open = await openPlaces().catch(() => null);
  let mine = [];
  if (place && all.has(place)) {
    mine = [place];
  } else {
    const alone = open !== null && !open.some((name) => name !== place);
    const free = [...all.keys()].filter((name) => {
      if (open && open.includes(name)) return false;
      // (without locks: not written to for ten minutes)
      const idle = open === null && Date.now() - all.get(name).at > 600000;
      return alone || idle || kept("localStorage", LEFT + name) !== null || name === EARLIER;
    });
    // the newest first, those without a document last
    free.sort((a, b) => all.get(a).blank - all.get(b).blank || all.get(b).at - all.get(a).at);
    for (const name of free) if (await hold(name, 0)) mine.push(name);
    place ??= mine[0] || (await newPlace());
  }
  const sessions = [];
  for (const name of mine) {
    const { json, keys } = all.get(name);
    try {
      sessions.push([name, json, keys || null, keys ? await textsOf(keys) : null]);
    } catch (err) {
      console.warn("NotepadEX: a session cannot be read", err);
      // nothing is stored over it
      leave(name);
      if (name === place) place = await newPlace();
    }
  }
  try {
    sessionStorage.setItem(PLACE, place);
    const links = place === EARLIER ? kept("localStorage", OLD_LINKS) : null;
    if (links !== null) {
      localStorage.setItem(linksOf(place), links);
      localStorage.removeItem(OLD_LINKS);
    }
  } catch (err) {
    // a reload counts as a new tab then
  }
  forget(LEFT + place);
  leaves();
  return [usable, place, [...new Set([...all.keys(), ...(open || []), place])], sessions];
}

// The documents of `name` are in this tab: its session goes once they are
// stored here.
export function storeTake(name) {
  if (name !== place) taken.push(name);
}

function settled(gone) {
  taken = taken.filter((name) => !gone.includes(name));
  for (const name of gone) forget(FALLBACK + name, LEFT + name, linksOf(name));
}

// ----- storing ------------------------------------------------------------------

// Stores the session. `keys` and `texts` are the texts to write, `held` the
// keys of those that are stored already; the other texts of this place, and
// the sessions in `gone`, are removed. Resolves to false, with nothing
// changed, when one of `held` is gone: it was all removed since.
function write(db, json, blank, held, keys, texts, gone) {
  return new Promise((resolve, reject) => {
    const tx = db.transaction(["session", "texts"], "readwrite");
    let lost = false;
    tx.oncomplete = () => resolve(true);
    tx.onabort = () => (lost ? resolve(false) : reject(tx.error));
    const store = tx.objectStore("texts");
    const sessions = tx.objectStore("session");
    const wanted = new Set([...held, ...keys]);
    for (const key of held) {
      const there = store.getKey(key);
      there.onsuccess = () => {
        if (there.result !== undefined || lost) return;
        lost = true;
        tx.abort();
      };
    }
    for (const name of [place, ...gone]) {
      const old = sessions.get(name);
      old.onsuccess = () => {
        if (lost) return;
        for (const key of (old.result && old.result.keys) || []) if (!wanted.has(key)) store.delete(key);
        if (name === place) sessions.put({ json, keys: [...wanted], blank }, place);
        else sessions.delete(name);
      };
    }
    keys.forEach((key, i) => store.put(texts[i], key));
  });
}

let asked = false;

// Asks the browser not to clear the storage when the disk gets full. Firefox
// would show a question about it, the others decide on their own.
function keep() {
  if (asked) return;
  asked = true;
  if (/firefox/i.test(navigator.userAgent) || !navigator.storage || !navigator.storage.persist) return;
  navigator.storage.persist().catch(() => {});
}

// `done(0)`: stored; `done(1)`: every text is needed again; `done(2)`: failed.
export function storeSave(json, blank, held, keys, texts, done) {
  const gone = [...taken];
  connected((db) => write(db, json, blank, held, keys, texts, gone)).then(
    (ok) => {
      if (ok) {
        keep();
        settled(gone);
        // the copy of a visit without IndexedDB, or of an earlier version
        forget(FALLBACK + place, OLDEST);
      }
      done(ok ? 0 : 1);
    },
    (err) => {
      console.error("NotepadEX: the session could not be stored", err);
      done(2);
    },
  );
}

// Without IndexedDB: stores the session, with its texts, in the localStorage.
export function storeLocally(json) {
  try {
    localStorage.setItem(FALLBACK + place, json);
  } catch (err) {
    return false;
  }
  return true;
}
