// The folders and files the user opens in the web app, called from
// platform/web_fs.rs.
//
// Each tab of the browser keeps the handles of its own documents: another
// tab may mean another file by the same name. `place` is the tab's name in
// web_store.js.
//
// Chrome, Edge and the other Chromium browsers hand over handles (the File
// System Access API): folders are read and written in place, and the handles
// are kept in IndexedDB for the next visit. Other browsers hand over the
// files of a folder as they are at that moment: those can only be read.

// What the user opened: path -> { folder, handle } or, read only,
// { folder: true, files: Map(path -> File), dirs: Map(path -> Map(name -> folder?)) }.
const mounts = new Map();
// Handles of folders met on the way, by path.
const folders = new Map();
// Handed over, waiting for their path (fsBind): id -> { folder, handle | files }.
const offered = new Map();
let nextOffer = 1;
// Changes are carried out one after the other; reading waits for those
// begun before it.
let changes = Promise.resolve();
let picked = null;
let answer = null;
let dropped = null;
let database = null;
let place = "";
// The last save of a document at each path: { who, size, modified }.
const saved = new Map();
// A larger file that another program changed is not handed over.
const MAX_CHANGED = 16 * 1024 * 1024;
const DAY = 24 * 60 * 60 * 1000;

const isGone = (err) => err && err.name === "NotFoundError";
const reason = (err) => String((err && err.message) || err);
const parentOf = (path) => path.slice(0, path.lastIndexOf("/"));
const nameOf = (path) => path.slice(path.lastIndexOf("/") + 1);

// 1: folders and files are written in place; 2: folders can be read; 0:
// neither.
export function fsSupport() {
  if (typeof window.showDirectoryPicker === "function") return 1;
  return "webkitdirectory" in HTMLInputElement.prototype && !matchMedia("(pointer: coarse)").matches ? 2 : 0;
}

// ----- the handles of the last visit -------------------------------------------

function db() {
  database ??= new Promise((resolve, reject) => {
    const open = indexedDB.open("notepadex-files", 2);
    open.onupgradeneeded = (event) => {
      const handles = open.result.createObjectStore("handles", { keyPath: ["place", "path"] });
      if (event.oldVersion < 1) return;
      // earlier versions had one list for all tabs
      const old = open.transaction.objectStore("mounts").getAll();
      old.onsuccess = () => {
        for (const row of old.result) handles.put({ ...row, place: "earlier" });
        open.result.deleteObjectStore("mounts");
      };
    };
    open.onsuccess = () => {
      open.result.onversionchange = () => {
        open.result.close();
        database = null;
      };
      resolve(open.result);
    };
    open.onerror = () => reject(open.error);
  });
  return database;
}

async function stored(mode, work) {
  const tx = (await db()).transaction("handles", mode);
  const request = work(tx.objectStore("handles"));
  return new Promise((resolve, reject) => {
    tx.oncomplete = () => resolve(request && request.result);
    tx.onerror = tx.onabort = () => reject(tx.error);
  });
}

// Starts up. `onPicked(kind, path, name, id, ready, open)` gets what the
// user opened; `onAnswer(op, ok, text, size, modified, bytes)` the end of
// each operation of fsRun. `taken` are the places of closed tabs whose
// documents are here now, `places` all that are in use (each list separated
// by NUL).
export function fsInit(onPicked, onAnswer, own, taken, places) {
  place = own;
  picked = onPicked;
  answer = onAnswer;
  // a drop's handles can only be asked for while it happens
  document.addEventListener(
    "drop",
    (event) => {
      const items = Array.from((event.dataTransfer && event.dataTransfer.items) || []).filter((i) => i.kind === "file");
      dropped = null;
      if (!items.length) return;
      if (fsSupport() === 1 && items[0].getAsFileSystemHandle) {
        dropped = { handles: items.map((i) => i.getAsFileSystemHandle()) };
      } else if (items[0].webkitGetAsEntry) {
        const entries = items.map((i) => i.webkitGetAsEntry()).filter((e) => e && e.isDirectory);
        if (entries.length) dropped = { entries };
      }
    },
    true,
  );
  restore(new Set(taken.split("\0")), new Set(places.split("\0"))).catch((err) => {
    console.warn("NotepadEX: the folders of the last visit are not available", err);
    picked("restored", "", "", 0, false, false);
  });
}

async function restore(taken, places) {
  if (fsSupport() === 1) {
    const all = await stored("readonly", (s) => s.getAll());
    const rank = (m) => (m.place === place ? 0 : taken.has(m.place) ? 1 : 2);
    all.sort((a, b) => rank(a) - rank(b) || a.used - b.used);
    for (const m of all) {
      if (rank(m) === 1) {
        // this tab's from now on, unless it has another one by that name
        const mine = all.some((o) => o !== m && o.path === m.path && rank(o) < 2 && all.indexOf(o) < all.indexOf(m));
        await stored("readwrite", (s) => {
          s.delete([m.place, m.path]);
          if (!mine) s.put({ ...m, place });
        });
      } else if (rank(m) === 2) {
        // of another tab: a folder to choose from the recent ones
        if (!places.has(m.place) && Date.now() - m.used > DAY) {
          await stored("readwrite", (s) => s.delete([m.place, m.path]));
        }
        if (!m.folder) continue;
        m.open = false;
      }
      let ready = false;
      try {
        ready = (await m.handle.queryPermission({ mode: "readwrite" })) === "granted";
      } catch (err) {
        continue;
      }
      if (mounts.has(m.path)) continue;
      mounts.set(m.path, { folder: m.folder, handle: m.handle, used: m.used });
      picked("stored", m.path, m.folder ? "folder" : "file", 0, ready, m.open === true);
    }
  }
  picked("restored", "", "", 0, false, false);
}

// Which folders are open, and which of the others to keep (each list
// separated by NUL). The rest is forgotten.
export function fsRemember(open, keep) {
  const opened = new Set(open.split("\0"));
  const kept = new Set(keep.split("\0"));
  const now = Date.now();
  for (const [path, m] of mounts) {
    if (!m.handle) continue;
    const wanted = opened.has(path) || kept.has(path);
    if (wanted) {
      const row = { place, path, folder: m.folder, handle: m.handle, open: opened.has(path), used: (m.used ??= now) };
      stored("readwrite", (s) => s.put(row)).catch((err) => console.warn("NotepadEX: not remembered:", path, err));
    } else {
      stored("readwrite", (s) => s.delete([place, path])).catch(() => {});
    }
  }
}

// ----- opening -------------------------------------------------------------------

function offer(kind, what, name, path) {
  const id = nextOffer++;
  offered.set(id, what);
  picked(kind, path || "", name, id, true, false);
}

// The path `handle` has already: opened before, or in an open folder.
async function knownAs(handle) {
  for (const [path, m] of mounts) {
    if (m.handle && m.handle.kind === handle.kind && (await m.handle.isSameEntry(handle))) return path;
  }
  if (handle.kind === "file") {
    for (const [path, m] of mounts) {
      if (!m.handle || !m.folder) continue;
      const parts = await m.handle.resolve(handle).catch(() => null);
      if (parts && (await m.handle.queryPermission({ mode: "readwrite" })) === "granted") {
        return [path, ...parts].join("/");
      }
    }
  }
  return null;
}

async function offerHandle(kind, handle) {
  offer(kind, { folder: handle.kind === "directory", handle }, handle.name, await knownAs(handle));
}

function notPicked(err) {
  // AbortError: the user closed the picker
  picked("nothing", "", err && err.name !== "AbortError" ? reason(err) : "", 0, false, false);
}

// The files of a folder, as they are now.
function offerFiles(list) {
  const files = new Map();
  let root = "";
  for (const [path, file] of list) {
    root = path.slice(0, path.indexOf("/"));
    files.set(path.slice(root.length + 1), file);
  }
  offer("folder", { folder: true, files }, root, null);
}

export function fsPickFolder() {
  if (fsSupport() === 1) {
    window
      .showDirectoryPicker({ id: "notepadex", mode: "readwrite" })
      .then((h) => offerHandle("folder", h))
      .catch(notPicked);
    return;
  }
  const input = document.createElement("input");
  input.type = "file";
  input.webkitdirectory = true;
  input.style.display = "none";
  document.body.appendChild(input);
  input.onchange = () => {
    const files = Array.from(input.files || []);
    input.remove();
    if (files.length) offerFiles(files.map((f) => [f.webkitRelativePath, f]));
    else notPicked(null);
  };
  input.oncancel = () => {
    input.remove();
    notPicked(null);
  };
  input.click();
}

// File > Open, with handles.
export function fsPickFiles() {
  window
    .showOpenFilePicker({ id: "notepadex", multiple: true })
    .then(async (handles) => {
      for (const h of handles) await offerHandle("file", h);
    })
    .catch(notPicked);
}

// File > Save As: `near` is the path of the document, or empty.
export function fsPickSave(name, near) {
  const options = { id: "notepadex", suggestedName: name };
  const start = near && (folders.get(parentOf(near)) || (mounts.get(parentOf(near)) || mounts.get(near) || {}).handle);
  if (start) options.startIn = start;
  window
    .showSaveFilePicker(options)
    .then((h) => offerHandle("save", h))
    .catch(notPicked);
}

// File > Save a Copy As: written, and not opened.
export function fsSaveCopy(name, bytes, done) {
  window
    .showSaveFilePicker({ id: "notepadex", suggestedName: name })
    .then(async (h) => {
      await put(h, bytes);
      done("");
    })
    .catch((err) => done(err && err.name === "AbortError" ? "" : reason(err)));
}

// Takes the folders and files of the last drop; false when the page has to
// read the files itself.
export function fsTakeDrop() {
  const drop = dropped;
  dropped = null;
  if (!drop) return false;
  (async () => {
    for (const h of drop.handles || []) {
      const handle = await h;
      if (!handle) continue;
      await offerHandle(handle.kind === "directory" ? "folder" : "file", handle);
    }
    for (const entry of drop.entries || []) {
      const list = [];
      await walkEntry(entry, entry.name, list);
      if (list.length) offerFiles(list);
    }
  })().catch(notPicked);
  return true;
}

async function walkEntry(entry, path, out) {
  if (entry.isFile) {
    out.push([path, await new Promise((resolve, reject) => entry.file(resolve, reject))]);
    return;
  }
  const reader = entry.createReader();
  for (;;) {
    const some = await new Promise((resolve, reject) => reader.readEntries(resolve, reject));
    if (!some.length) return;
    for (const e of some) await walkEntry(e, `${path}/${e.name}`, out);
  }
}

// Gives what was handed over as `id` its path.
export function fsBind(id, path) {
  const what = offered.get(id);
  offered.delete(id);
  if (!what) return;
  if (what.files) {
    const files = new Map();
    const dirs = new Map([[path, new Map()]]);
    for (const [rel, file] of what.files) {
      const parts = rel.split("/");
      let dir = path;
      parts.forEach((part, i) => {
        const isDir = i < parts.length - 1;
        dirs.get(dir).set(part, isDir);
        dir += "/" + part;
        if (isDir && !dirs.has(dir)) dirs.set(dir, new Map());
      });
      files.set(dir, file);
    }
    mounts.set(path, { folder: true, files, dirs });
  } else {
    mounts.set(path, { folder: what.folder, handle: what.handle, used: Date.now() });
  }
}

export function fsDrop(id) {
  offered.delete(id);
}

// Asks the user for access to a folder or file of the last visit.
export function fsUnlock(path) {
  const m = mounts.get(path);
  const ask = m && m.handle ? m.handle.requestPermission({ mode: "readwrite" }) : Promise.resolve("denied");
  ask
    .then((state) => picked("access", path, "", 0, state === "granted", false))
    .catch((err) => picked("access", path, reason(err), 0, false, false));
}

// ----- reading and writing ---------------------------------------------------------

function mountOf(path) {
  if (mounts.has(path)) return [path, mounts.get(path)];
  for (let p = parentOf(path); p; p = parentOf(p)) {
    if (mounts.has(p)) return [p, mounts.get(p)];
  }
  throw new DOMException("not in an open folder", "NotFoundError");
}

async function dirHandle(path) {
  const [root, m] = mountOf(path);
  if (path === root) return m.handle;
  const known = folders.get(path);
  if (known) return known;
  const h = await (await dirHandle(parentOf(path))).getDirectoryHandle(nameOf(path));
  folders.set(path, h);
  return h;
}

async function fileHandle(path, create) {
  const m = mounts.get(path);
  if (m) return m.handle;
  return (await dirHandle(parentOf(path))).getFileHandle(nameOf(path), { create });
}

async function getFile(path) {
  const [, m] = mountOf(path);
  if (m.files) {
    const file = m.files.get(path);
    if (!file) throw new DOMException("the file is gone", "NotFoundError");
    return file;
  }
  return (await fileHandle(path, false)).getFile();
}

// `check` throws when the file may not be written over (any more).
async function put(handle, data, check) {
  const w = await handle.createWritable();
  try {
    await w.write(data);
    // (what was written shows in the file only once it is closed)
    if (check) await check();
  } catch (err) {
    await w.abort().catch(() => {});
    throw err;
  }
  await w.close();
}

// What is at `name` in `dir`: a handle, or null.
async function entry(dir, name) {
  try {
    return await dir.getFileHandle(name);
  } catch (err) {
    if (err.name !== "TypeMismatchError") {
      if (isGone(err)) return null;
      throw err;
    }
    return dir.getDirectoryHandle(name);
  }
}

async function copyInto(from, dir, name) {
  if (from.kind === "file") {
    await put(await dir.getFileHandle(name, { create: true }), await from.getFile());
    return;
  }
  // (what is there first: a folder copied into itself must not find the copy)
  const inside = [];
  for await (const h of from.values()) inside.push(h);
  const to = await dir.getDirectoryHandle(name, { create: true });
  for (const h of inside) await copyInto(h, to, h.name);
}

function forgetFolders(path) {
  for (const p of folders.keys()) {
    if (p === path || p.startsWith(path + "/")) folders.delete(p);
  }
}

const alreadyThere = (name) => new Error(`"${name}" already exists`);

async function rename(path, to) {
  const from = await dirHandle(parentOf(path));
  const dir = await dirHandle(parentOf(to));
  const [oldName, newName] = [nameOf(path), nameOf(to)];
  const what = await entry(from, oldName);
  if (!what) throw new DOMException("the file is gone", "NotFoundError");
  forgetFolders(path);
  // Windows and macOS take "a.txt" and "A.txt" for the same file: writing
  // one and deleting the other would lose it, so it goes by another name
  const plain = (n) => n.normalize("NFC").toLowerCase();
  if (parentOf(path) === parentOf(to) && plain(oldName) === plain(newName)) {
    let middle = `${newName}.renaming`;
    while (await entry(dir, middle)) middle += "_";
    await copyInto(what, dir, middle);
    await from.removeEntry(oldName, { recursive: true });
    await copyInto(await entry(dir, middle), dir, newName);
    await dir.removeEntry(middle, { recursive: true });
    return;
  }
  if (await entry(dir, newName)) throw alreadyThere(newName);
  if (what.kind === "file" && what.move) {
    try {
      await what.move(dir, newName);
      return;
    } catch (err) {
      // not for the files of a disk in this browser: copied below
      if (!(await entry(from, oldName))) throw err;
    }
  }
  try {
    await copyInto(what, dir, newName);
  } catch (err) {
    // the original is whole: no half copy next to it
    await dir.removeEntry(newName, { recursive: true }).catch(() => {});
    throw err;
  }
  await from.removeEntry(oldName, { recursive: true });
}

// Each gives [text, size, modified, bytes].
const reading = {
  async list(path) {
    const [, m] = mountOf(path);
    const names = [];
    if (m.dirs) {
      const dir = m.dirs.get(path);
      if (!dir) throw new DOMException("the folder is gone", "NotFoundError");
      for (const [name, isDir] of dir) names.push((isDir ? "d" : "f") + name);
    } else {
      for await (const h of (await dirHandle(path)).values()) {
        // (Chromium writes next to the file and swaps the two)
        if (!h.name.endsWith(".crswap")) names.push((h.kind === "directory" ? "d" : "f") + h.name);
      }
    }
    return [names.join("\0"), 0, 0, null];
  },
  async read(path) {
    const file = await getFile(path);
    return ["", file.size, file.lastModified, new Uint8Array(await file.arrayBuffer())];
  },
  async stat(path) {
    const file = await getFile(path);
    return ["", file.size, file.lastModified, null];
  },
};

// Another program changed the file that was to be written over.
class Changed extends Error {
  constructor(file) {
    super("another program changed the file");
    this.file = file;
  }
}

const changing = {
  // Saves a document when `held` is given: "who size modified", the document
  // and the file as it knows it ("who" alone: whatever is there is replaced).
  // Fails with Changed when the file is another one by now.
  async write(path, held, bytes) {
    const [who, size, modified] = held.split(" ");
    const check = async () => {
      let file;
      try {
        file = await getFile(path);
      } catch (err) {
        // a file that is gone is written again
        if (isGone(err)) return false;
        throw err;
      }
      const is = (s, m) => file.size === Number(s) && file.lastModified === Number(m);
      if (is(size, modified)) return true;
      // a save that this one had to wait for
      const last = saved.get(path);
      if (last && last.who === who && is(last.size, last.modified)) return true;
      throw new Changed(file);
    };
    const there = size !== undefined && (await check());
    const h = await fileHandle(path, true);
    await put(h, bytes, there ? check : null);
    const file = await h.getFile();
    if (who) saved.set(path, { who, size: file.size, modified: file.lastModified });
    else saved.delete(path);
    return ["", file.size, file.lastModified, null];
  },
  async create(path) {
    const dir = await dirHandle(parentOf(path));
    if (await entry(dir, nameOf(path))) throw alreadyThere(nameOf(path));
    const file = await (await dir.getFileHandle(nameOf(path), { create: true })).getFile();
    return ["", file.size, file.lastModified, null];
  },
  async mkdir(path) {
    await (await dirHandle(parentOf(path))).getDirectoryHandle(nameOf(path), { create: true });
  },
  async remove(path) {
    forgetFolders(path);
    await (await dirHandle(parentOf(path))).removeEntry(nameOf(path), { recursive: true });
  },
  rename,
  async copy(path, to) {
    const dir = await dirHandle(parentOf(to));
    if (await entry(dir, nameOf(to))) throw alreadyThere(nameOf(to));
    const what = await entry(await dirHandle(parentOf(path)), nameOf(path));
    if (!what) throw new DOMException("the file is gone", "NotFoundError");
    await copyInto(what, dir, nameOf(to));
  },
};

// Carries out operation `op`; its end goes to `onAnswer` of fsInit.
export function fsRun(op, kind, path, to, bytes) {
  let work;
  if (changing[kind]) {
    work = changes.then(() => changing[kind](path, to, bytes));
    changes = work.catch(() => {});
  } else {
    work = changes.then(() => reading[kind](path));
  }
  work.then(
    (r) => {
      const [text, size, modified, body] = r || ["", 0, 0, null];
      answer(op, 1, text, size, modified, body);
    },
    async (err) => {
      if (err instanceof Changed) {
        const { size, lastModified } = err.file;
        const there = size <= MAX_CHANGED ? await err.file.arrayBuffer().catch(() => null) : null;
        answer(op, 2, "", size, lastModified, there && new Uint8Array(there));
        return;
      }
      if (kind === "list") forgetFolders(path);
      const state = isGone(err) ? 0 : err && err.name === "NotAllowedError" ? -2 : -1;
      answer(op, state, reason(err), 0, 0, null);
    },
  );
}
