// The files an extension sees: its own folder, which it can write to, in
// memory. Paths are absolute, with "/". The program that runs an npm package
// has the files of the project here too, which nobody writes to.

const encoder = new TextEncoder();
const decoder = new TextDecoder();

/** A failure of a file operation, with the code of POSIX. */
export class DiskError extends Error {
  constructor(code, path) {
    super(`${code}: ${path}`);
    this.code = code;
    this.path = path;
  }
}

/** `path` without "." and ".."; it cannot climb out of "/". */
export function normal(path) {
  const parts = [];
  for (const part of path.split("/")) {
    if (part === "" || part === ".") continue;
    if (part === "..") parts.pop();
    else parts.push(part);
  }
  return "/" + parts.join("/");
}

const parentOf = (path) => path.slice(0, path.lastIndexOf("/")) || "/";
const nameOf = (path) => path.slice(path.lastIndexOf("/") + 1);

/** All files of one disk together. */
export const MOST_BYTES = 400 * 1024 * 1024;

export class Disk {
  constructor() {
    /** Path -> { bytes } or { text }, and the time it was written. */
    this.files = new Map();
    /** Path -> the names in it. */
    this.folders = new Map([["/", new Set()]]);
    /** The folder that can be written to; everything when undefined. */
    this.writable = undefined;
    this.size = 0;
    /** While a call runs that may have to be taken back: how to. */
    this.undo = null;
  }

  // ----- taking back

  begin() {
    this.undo = [];
  }

  commit() {
    this.undo = null;
  }

  rollback() {
    const undo = this.undo ?? [];
    this.undo = null;
    while (undo.length) undo.pop()();
  }

  // ----- the inner operations, each of which can be taken back

  #put(path, file) {
    const old = this.files.get(path);
    const size = (f) => (f ? (f.bytes ?? f.text).length : 0);
    const grown = this.size + size(file) - size(old);
    if (file && grown > MOST_BYTES) throw new DiskError("ENOSPC", path);
    this.size = grown;
    if (file) this.files.set(path, file);
    else this.files.delete(path);
    this.undo?.push(() => this.#put(path, old));
  }

  #link(path, there) {
    const names = this.folders.get(parentOf(path));
    if (!names || names.has(nameOf(path)) === there) return;
    if (there) names.add(nameOf(path));
    else names.delete(nameOf(path));
    this.undo?.push(() => this.#link(path, !there));
  }

  #folder(path, names) {
    const old = this.folders.get(path);
    if (names) this.folders.set(path, names);
    else this.folders.delete(path);
    this.undo?.push(() => this.#folder(path, old));
  }

  #mayWrite(path) {
    const w = this.writable;
    if (w && !w.some((dir) => path === dir || path.startsWith(dir + "/"))) {
      throw new DiskError("EROFS", path);
    }
  }

  // ----- what programs do

  kind(path) {
    const p = normal(path);
    return this.folders.has(p) ? "folder" : this.files.has(p) ? "file" : null;
  }

  stat(path) {
    const p = normal(path);
    if (this.folders.has(p)) return { folder: true, size: 0, time: 0 };
    const f = this.files.get(p);
    if (!f) throw new DiskError(this.#missing(p), path);
    f.bytes ??= encoder.encode(f.text);
    return { folder: false, size: f.bytes.length, time: f.time };
  }

  // a file in the place of a folder is another error than nothing there
  #missing(path) {
    for (let p = parentOf(path); p !== "/"; p = parentOf(p)) {
      if (this.files.has(p)) return "ENOTDIR";
    }
    return "ENOENT";
  }

  read(path) {
    const p = normal(path);
    const f = this.files.get(p);
    if (!f) throw new DiskError(this.folders.has(p) ? "EISDIR" : this.#missing(p), path);
    f.bytes ??= encoder.encode(f.text);
    return f.bytes;
  }

  readText(path) {
    const f = this.files.get(normal(path));
    return f?.text ?? decoder.decode(this.read(path));
  }

  list(path) {
    const p = normal(path);
    const names = this.folders.get(p);
    if (!names) throw new DiskError(this.files.has(p) ? "ENOTDIR" : this.#missing(p), path);
    return [...names].sort();
  }

  /** `data` is a text or bytes, which are kept as they are. */
  write(path, data, time = Date.now()) {
    const p = normal(path);
    this.#mayWrite(p);
    if (this.folders.has(p)) throw new DiskError("EISDIR", path);
    if (!this.folders.has(parentOf(p))) throw new DiskError(this.#missing(p), path);
    this.#put(p, typeof data === "string" ? { text: data, time } : { bytes: data, time });
    this.#link(p, true);
  }

  makeFolder(path, parents = false) {
    const p = normal(path);
    if (this.folders.has(p)) {
      if (parents) return;
      throw new DiskError("EEXIST", path);
    }
    if (this.files.has(p)) throw new DiskError("EEXIST", path);
    this.#mayWrite(p);
    const parent = parentOf(p);
    if (!this.folders.has(parent)) {
      if (!parents) throw new DiskError(this.#missing(p), path);
      this.makeFolder(parent, true);
    }
    this.#folder(p, new Set());
    this.#link(p, true);
  }

  /** Puts a file there with the folders it needs, whoever may write. */
  place(path, data, time = 0) {
    const w = this.writable;
    this.writable = undefined;
    try {
      this.makeFolder(parentOf(normal(path)), true);
      this.write(path, data, time);
    } finally {
      this.writable = w;
    }
  }

  /** Takes a file away, whoever may write. */
  drop(path) {
    const w = this.writable;
    this.writable = undefined;
    try {
      if (this.kind(path) === "file") this.removeFile(path);
    } finally {
      this.writable = w;
    }
  }

  removeFile(path) {
    const p = normal(path);
    this.#mayWrite(p);
    if (this.folders.has(p)) throw new DiskError("EISDIR", path);
    if (!this.files.has(p)) throw new DiskError(this.#missing(p), path);
    this.#put(p, undefined);
    this.#link(p, false);
  }

  removeFolder(path, all = false) {
    const p = normal(path);
    this.#mayWrite(p);
    const names = this.folders.get(p);
    if (!names) throw new DiskError(this.files.has(p) ? "ENOTDIR" : this.#missing(p), path);
    if (names.size && !all) throw new DiskError("ENOTEMPTY", path);
    for (const name of [...names]) {
      const inner = p === "/" ? `/${name}` : `${p}/${name}`;
      if (this.folders.has(inner)) this.removeFolder(inner, true);
      else this.removeFile(inner);
    }
    if (p === "/") return;
    this.#folder(p, undefined);
    this.#link(p, false);
  }

  rename(from, to) {
    const [a, b] = [normal(from), normal(to)];
    this.#mayWrite(a);
    this.#mayWrite(b);
    if (a === b) return;
    if (b.startsWith(a + "/")) throw new DiskError("EINVAL", to);
    if (this.files.has(a)) {
      const { bytes, text, time } = this.files.get(a);
      this.write(b, text ?? bytes, time);
      this.removeFile(a);
      return;
    }
    if (!this.folders.has(a)) throw new DiskError(this.#missing(a), from);
    if (this.files.has(b)) throw new DiskError("ENOTDIR", to);
    if (this.folders.get(b)?.size) throw new DiskError("ENOTEMPTY", to);
    this.makeFolder(b, true);
    for (const name of this.list(a)) this.rename(`${a}/${name}`, `${b}/${name}`);
    this.removeFolder(a);
  }

  /** The files below `folder`, each as its path from there. */
  *below(folder) {
    const root = normal(folder);
    const queue = [root];
    while (queue.length) {
      const dir = queue.pop();
      for (const name of this.folders.get(dir) ?? []) {
        const path = dir === "/" ? `/${name}` : `${dir}/${name}`;
        if (this.folders.has(path)) queue.push(path);
        else yield path.slice(root === "/" ? 1 : root.length + 1);
      }
    }
  }
}

// ----- how the browser keeps an extension's files ------------------------------
//
// Not one by one: an npm package has thousands. A unit is a file or folder
// right in the extension's folder, or one package in node_modules:
// { unit, names, sizes, bytes }, the bytes of all files in one piece.

export function unitOf(path) {
  const parts = path.split("/");
  if (parts[0] !== "node_modules" || parts.length < 3) return parts[0];
  return parts.slice(0, parts[1].startsWith("@") ? 3 : 2).join("/");
}

/** What is at `unit` now, or null when it is gone. */
export function pack(disk, root, unit) {
  const at = `${root}/${unit}`;
  const kind = disk.kind(at);
  if (!kind) return null;
  const paths = kind === "file" ? [""] : [...disk.below(at)];
  const contents = paths.map((p) => disk.read(p ? `${at}/${p}` : at));
  const bytes = new Uint8Array(contents.reduce((n, c) => n + c.length, 0));
  let from = 0;
  for (const c of contents) {
    bytes.set(c, from);
    from += c.length;
  }
  return { unit, names: paths, sizes: contents.map((c) => c.length), bytes };
}

export function unpack(disk, root, { unit, names, sizes, bytes }) {
  let from = 0;
  names.forEach((name, i) => {
    disk.place(name ? `${root}/${unit}/${name}` : `${root}/${unit}`, bytes.subarray(from, from + sizes[i]));
    from += sizes[i];
  });
}

/** The units that differ from what `stamp` said of them, with their packs. */
export class Keeper {
  constructor(disk, root) {
    this.disk = disk;
    this.root = root;
    this.stamps = new Map();
  }

  #now() {
    const now = new Map();
    for (const path of this.disk.below(this.root)) {
      const unit = unitOf(path);
      const { bytes, text, time } = this.disk.files.get(`${this.root}/${path}`);
      now.set(unit, `${now.get(unit) ?? ""}${path}:${(bytes ?? text).length}:${time};`);
    }
    return now;
  }

  /** What is there is stored already. */
  known() {
    this.stamps = this.#now();
  }

  changed() {
    const now = this.#now();
    const units = new Set([...now.keys(), ...this.stamps.keys()]);
    const out = [];
    for (const unit of units) {
      if (now.get(unit) !== this.stamps.get(unit)) {
        out.push({ unit, pack: pack(this.disk, this.root, unit) });
      }
    }
    this.stamps = now;
    return out;
  }
}
