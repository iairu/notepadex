// The installed extensions of the web app in IndexedDB, called from
// platform/web_extensions.rs: the archive of each, by its id. The versions
// before the last update are in a database of their own, so that a page of an
// older NotepadEX does not take them for installed ones.

const INSTALLED = "notepadex-extensions";
const PREVIOUS = "notepadex-extensions-previous";
const databases = {};

function db(name) {
  databases[name] ??= new Promise((resolve, reject) => {
    const open = indexedDB.open(name, 1);
    const timer = setTimeout(() => reject(new Error("IndexedDB does not answer")), 5000);
    open.onupgradeneeded = () => open.result.createObjectStore("archives");
    open.onsuccess = () => {
      clearTimeout(timer);
      open.result.onclose = () => (databases[name] = null);
      resolve(open.result);
    };
    open.onerror = () => {
      clearTimeout(timer);
      reject(open.error);
    };
  }).catch((err) => {
    databases[name] = null;
    throw err;
  });
  return databases[name];
}

async function archives(name, mode, work) {
  const tx = (await db(name)).transaction("archives", mode);
  const request = work(tx.objectStore("archives"));
  return new Promise((resolve, reject) => {
    tx.oncomplete = () => resolve(request.result);
    tx.onerror = tx.onabort = () => reject(tx.error);
  });
}

const get = (name, id) => archives(name, "readonly", (s) => s.get(id));
const put = (name, id, bytes) => archives(name, "readwrite", (s) => s.put(bytes, id));

// One change after the other: a swap reads what the one before it wrote.
let last = Promise.resolve();
function queue(work) {
  const now = last.then(work);
  last = now.catch(() => {});
  return now;
}

const tell = (promise, done) =>
  promise.then(
    () => done(""),
    (err) => done(String((err && err.message) || err)),
  );

/** Every archive, as a list of Uint8Array. */
export function extLoad(previous) {
  return archives(previous ? PREVIOUS : INSTALLED, "readonly", (s) => s.getAll());
}

/** `done(why)`: why it was not stored, or an empty text. */
export function extPut(id, bytes, keepOld, done) {
  const work = async () => {
    // (first: when the page closes in between, the old version is still there)
    const old = keepOld && (await get(INSTALLED, id));
    if (old) await put(PREVIOUS, id, old);
    await put(INSTALLED, id, bytes);
  };
  tell(queue(work), done);
}

/** Swaps the installed archive and the previous one. */
export function extSwap(id, done) {
  const work = async () => {
    const [now, previous] = await Promise.all([get(INSTALLED, id), get(PREVIOUS, id)]);
    if (!now || !previous) throw new Error("the previous version is not stored");
    await put(INSTALLED, id, previous);
    await put(PREVIOUS, id, now);
  };
  tell(queue(work), done);
}

export function extRemove(id) {
  const remove = (name) => archives(name, "readwrite", (s) => s.delete(id));
  queue(() => Promise.all([remove(INSTALLED), remove(PREVIOUS)])).catch((err) =>
    console.warn("NotepadEX: the extension is still stored:", id, err),
  );
}
