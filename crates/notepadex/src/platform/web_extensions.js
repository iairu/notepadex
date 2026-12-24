// The installed extensions of the web app in IndexedDB, called from
// platform/web_extensions.rs: the archive of each, by its id.

let database = null;

function db() {
  database ??= new Promise((resolve, reject) => {
    const open = indexedDB.open("notepadex-extensions", 1);
    const timer = setTimeout(() => reject(new Error("IndexedDB does not answer")), 5000);
    open.onupgradeneeded = () => open.result.createObjectStore("archives");
    open.onsuccess = () => {
      clearTimeout(timer);
      open.result.onclose = () => (database = null);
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

async function archives(mode, work) {
  const tx = (await db()).transaction("archives", mode);
  const request = work(tx.objectStore("archives"));
  return new Promise((resolve, reject) => {
    tx.oncomplete = () => resolve(request.result);
    tx.onerror = tx.onabort = () => reject(tx.error);
  });
}

/** Every archive, as a list of Uint8Array. */
export function extLoad() {
  return archives("readonly", (s) => s.getAll());
}

/** `done(why)`: why it was not stored, or an empty text. */
export function extPut(id, bytes, done) {
  archives("readwrite", (s) => s.put(bytes, id)).then(
    () => done(""),
    (err) => done(String((err && err.message) || err)),
  );
}

export function extRemove(id) {
  archives("readwrite", (s) => s.delete(id)).catch((err) =>
    console.warn("NotepadEX: the extension is still stored:", id, err),
  );
}
