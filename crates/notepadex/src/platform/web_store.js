// The web app's session in IndexedDB, called from platform/web_store.rs.
//
// `session` holds one record, "current": the session's JSON, where the text
// of a document is the key of its record in `texts` (UTF-8 bytes). Only the
// texts that changed are written again, in one transaction with the
// session: what is stored is always whole.

let database = null;

// A browser that never answers must not keep the app from starting.
const PATIENCE = 5000;

function db() {
  database ??= new Promise((resolve, reject) => {
    const open = indexedDB.open("notepadex-session", 1);
    const timer = setTimeout(() => reject(new Error("IndexedDB does not answer")), PATIENCE);
    open.onupgradeneeded = () => {
      open.result.createObjectStore("session");
      open.result.createObjectStore("texts");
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

// The stored session as [json, keys, texts], or null when there is none.
// Rejects when this browser has no IndexedDB to offer.
export function storeLoad() {
  return connected(
    (db) =>
      new Promise((resolve, reject) => {
        const tx = db.transaction(["session", "texts"], "readonly");
        const json = tx.objectStore("session").get("current");
        const keys = tx.objectStore("texts").getAllKeys();
        const texts = tx.objectStore("texts").getAll();
        tx.oncomplete = () => resolve(json.result === undefined ? null : [json.result, keys.result, texts.result]);
        tx.onabort = () => reject(tx.error);
      }),
  );
}

// Stores the session. `keys` and `texts` are the texts to write, `held` the
// keys of those that are stored already; every other text is removed.
// Resolves to false, with nothing changed, when one of `held` is gone:
// another tab of the browser has stored its own session since.
function write(db, json, held, keys, texts) {
  return new Promise((resolve, reject) => {
    const tx = db.transaction(["session", "texts"], "readwrite");
    let gone = false;
    tx.oncomplete = () => resolve(true);
    tx.onabort = () => (gone ? resolve(false) : reject(tx.error));
    const store = tx.objectStore("texts");
    const there = store.getAllKeys();
    there.onsuccess = () => {
      const present = new Set(there.result);
      if (held.some((key) => !present.has(key))) {
        gone = true;
        tx.abort();
        return;
      }
      const wanted = new Set([...held, ...keys]);
      for (const key of present) if (!wanted.has(key)) store.delete(key);
    };
    keys.forEach((key, i) => store.put(texts[i], key));
    tx.objectStore("session").put(json, "current");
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
export function storeSave(json, held, keys, texts, done) {
  connected((db) => write(db, json, held, keys, texts)).then(
    (ok) => {
      if (ok) keep();
      done(ok ? 0 : 1);
    },
    (err) => {
      console.error("NotepadEX: the session could not be stored", err);
      done(2);
    },
  );
}
