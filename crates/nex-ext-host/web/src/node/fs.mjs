// Node's `fs` over a Disk.

import { Buffer } from "./buffer.mjs";
import { Readable, Writable } from "./stream.mjs";
import EventEmitter from "events";
import { DiskError, normal } from "../disk.mjs";

const TEXTS = {
  ENOENT: [-2, "no such file or directory"],
  EEXIST: [-17, "file already exists"],
  EISDIR: [-21, "illegal operation on a directory"],
  ENOTDIR: [-20, "not a directory"],
  ENOTEMPTY: [-39, "directory not empty"],
  EROFS: [-30, "read-only file system"],
  ENOSPC: [-28, "no space left on device"],
  EINVAL: [-22, "invalid argument"],
  EBADF: [-9, "bad file descriptor"],
  EPERM: [-1, "operation not permitted"],
};

function problem(code, call, path) {
  const [errno, text] = TEXTS[code] ?? [-5, "i/o error"];
  const at = path === undefined ? "" : ` '${path}'`;
  return Object.assign(new Error(`${code}: ${text}, ${call}${at}`), { errno, code, syscall: call, path });
}

const constants = {
  F_OK: 0, R_OK: 4, W_OK: 2, X_OK: 1, COPYFILE_EXCL: 1, COPYFILE_FICLONE: 2, COPYFILE_FICLONE_FORCE: 4,
  O_RDONLY: 0, O_WRONLY: 1, O_RDWR: 2, O_CREAT: 64, O_EXCL: 128, O_TRUNC: 512, O_APPEND: 1024,
  O_SYNC: 1052672, O_NOFOLLOW: 131072, O_DIRECTORY: 65536, S_IFMT: 61440, S_IFREG: 32768, S_IFDIR: 16384, S_IFLNK: 40960,
};

class Kind {
  isFile() {
    return !this.folder;
  }
  isDirectory() {
    return this.folder;
  }
  isSymbolicLink() {
    return false;
  }
  isFIFO() {
    return false;
  }
  isSocket() {
    return false;
  }
  isBlockDevice() {
    return false;
  }
  isCharacterDevice() {
    return false;
  }
}

class Stats extends Kind {
  constructor({ folder, size, time }, ino, big) {
    super();
    Object.defineProperty(this, "folder", { value: folder });
    const n = big ? (v) => BigInt(Math.floor(v)) : (v) => v;
    Object.assign(this, {
      dev: n(1), ino: n(ino), mode: n(folder ? 0o40755 : 0o100644), nlink: n(1), uid: n(1000), gid: n(1000), rdev: n(0),
      size: n(size), blksize: n(4096), blocks: n(Math.ceil(size / 512)),
      atimeMs: n(time), mtimeMs: n(time), ctimeMs: n(time), birthtimeMs: n(time),
    });
    this.atime = this.mtime = this.ctime = this.birthtime = new Date(time);
  }
}

class Dirent extends Kind {
  constructor(name, parentPath, folder) {
    super();
    this.name = name;
    this.parentPath = this.path = parentPath;
    Object.defineProperty(this, "folder", { value: folder });
  }
}

class FSWatcher extends EventEmitter {
  close() {
    this.emit("close");
  }
  ref() {
    return this;
  }
  unref() {
    return this;
  }
}

/** `cwd()` is where relative paths start. */
export function makeFs(disk, cwd) {
  const inodes = new Map();
  const inode = (path) => {
    if (!inodes.has(path)) inodes.set(path, inodes.size + 1);
    return inodes.get(path);
  };
  const open = new Map();
  let nextFd = 10;
  let nextTemp = 1;

  const full = (path) => {
    let p = path;
    if (p instanceof URL || (p && typeof p === "object" && p.href && p.protocol)) p = decodeURIComponent(p.pathname);
    else if (p instanceof Uint8Array) p = Buffer.from(p).toString();
    if (typeof p !== "string") {
      throw Object.assign(new TypeError(`The "path" argument must be of type string. Received ${p === null ? "null" : typeof p}`), {
        code: "ERR_INVALID_ARG_TYPE",
      });
    }
    return normal(p.startsWith("/") ? p : `${cwd()}/${p}`);
  };
  const on = (call, path, work) => {
    const p = full(path);
    try {
      return work(p);
    } catch (err) {
      throw err instanceof DiskError ? problem(err.code, call, path) : err;
    }
  };
  const encodingOf = (o) => (typeof o === "string" ? o : o?.encoding) ?? null;
  const coded = (bytes, o) => {
    const e = encodingOf(o);
    const b = Buffer.from(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    // (a copy: the caller may change it)
    return e && e !== "buffer" ? b.toString(e) : Buffer.from(b);
  };
  const bytesOf = (data, o) => {
    if (typeof data === "string") return Uint8Array.from(Buffer.from(data, encodingOf(o) ?? "utf8"));
    if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength).slice();
    return Uint8Array.from(Buffer.from(String(data)));
  };
  const handle = (fd, call) => {
    const h = open.get(fd);
    if (!h) throw problem("EBADF", call);
    return h;
  };

  const sync = {
    readFile(path, options) {
      if (typeof path === "number") return coded(disk.read(handle(path, "read").path), options);
      return on("open", path, (p) => {
        const e = encodingOf(options);
        // (most files are read as text, and are texts already)
        if (e === "utf8" || e === "utf-8") return disk.readText(p);
        return coded(disk.read(p), options);
      });
    },
    writeFile(path, data, options) {
      if (typeof path === "number") return void sync.write(path, data);
      if (options?.flag?.startsWith("a")) return sync.appendFile(path, data, options);
      on("open", path, (p) => {
        if (options?.flag?.includes("x") && disk.kind(p)) throw new DiskError("EEXIST", p);
        disk.write(p, bytesOf(data, options));
      });
    },
    appendFile(path, data, options) {
      on("open", path, (p) => {
        const old = disk.kind(p) ? disk.read(p) : new Uint8Array(0);
        const more = bytesOf(data, options);
        const next = new Uint8Array(old.length + more.length);
        next.set(old);
        next.set(more, old.length);
        disk.write(p, next);
      });
    },
    stat(path, options) {
      try {
        return on("stat", path, (p) => new Stats(disk.stat(p), inode(p), options?.bigint));
      } catch (err) {
        if (options?.throwIfNoEntry === false && (err.code === "ENOENT" || err.code === "ENOTDIR")) return undefined;
        throw err;
      }
    },
    fstat: (fd, options) => sync.stat(handle(fd, "fstat").path, options),
    access(path, mode = 0) {
      on("access", path, (p) => {
        disk.stat(p);
        if (mode & constants.W_OK && disk.writable && !disk.writable.some((d) => p === d || p.startsWith(d + "/"))) {
          throw new DiskError("EROFS", p);
        }
      });
    },
    readdir(path, options) {
      return on("scandir", path, (p) => {
        const out = [];
        const add = (dir, before) => {
          for (const name of disk.list(dir)) {
            const at = dir === "/" ? `/${name}` : `${dir}/${name}`;
            const folder = disk.kind(at) === "folder";
            out.push(options?.withFileTypes ? new Dirent(name, before ? `${path}/${before.slice(0, -1)}` : String(path), folder) : before + name);
            if (folder && options?.recursive) add(at, `${before}${name}/`);
          }
        };
        add(p, "");
        return out;
      });
    },
    mkdir(path, options) {
      return on("mkdir", path, (p) => {
        const all = typeof options === "object" && options?.recursive;
        let first;
        if (all) for (let d = p; d !== "/" && !disk.kind(d); d = d.slice(0, d.lastIndexOf("/")) || "/") first = d;
        disk.makeFolder(p, all);
        return first;
      });
    },
    mkdtemp(prefix) {
      const path = `${prefix}${String(nextTemp++).padStart(6, "0")}`;
      sync.mkdir(path, { recursive: true });
      return path;
    },
    rm(path, options) {
      const p = full(path);
      if (!disk.kind(p) && options?.force) return;
      on("rm", path, () => (disk.kind(p) === "folder" ? disk.removeFolder(p, options?.recursive) : disk.removeFile(p)));
    },
    rmdir: (path, options) => on("rmdir", path, (p) => disk.removeFolder(p, options?.recursive)),
    unlink: (path) => on("unlink", path, (p) => disk.removeFile(p)),
    rename(from, to) {
      const b = full(to);
      on("rename", from, (a) => disk.rename(a, b));
    },
    copyFile(from, to, mode = 0) {
      const b = full(to);
      on("copyfile", from, (a) => {
        if (mode & constants.COPYFILE_EXCL && disk.kind(b)) throw new DiskError("EEXIST", b);
        disk.write(b, disk.read(a));
      });
    },
    cp(from, to, options) {
      const [a, b] = [full(from), full(to)];
      if (disk.kind(a) !== "folder") return sync.copyFile(from, to);
      if (!options?.recursive) throw problem("EISDIR", "cp", from);
      disk.makeFolder(b, true);
      for (const name of disk.list(a)) sync.cp(`${a}/${name}`, `${b}/${name}`, options);
    },
    realpath: (path) => on("realpath", path, (p) => (disk.stat(p), p)),
    readlink: (path) => {
      sync.stat(path);
      throw problem("EINVAL", "readlink", path);
    },
    symlink: (_, path) => {
      throw problem("EPERM", "symlink", path);
    },
    link: (_, path) => {
      throw problem("EPERM", "link", path);
    },
    chmod: (path) => void sync.stat(path),
    chown: (path) => void sync.stat(path),
    utimes: (path) => void sync.stat(path),
    lutimes: (path) => void sync.stat(path),
    truncate(path, length = 0) {
      on("open", path, (p) => {
        const next = new Uint8Array(length);
        next.set(disk.read(p).subarray(0, length));
        disk.write(p, next);
      });
    },
    ftruncate: (fd, length) => sync.truncate(handle(fd, "ftruncate").path, length),
    fsync: () => {},
    fdatasync: () => {},
    futimes: () => {},
    fchmod: () => {},
    open(path, flags = "r") {
      return on("open", path, (p) => {
        const f = typeof flags === "number"
          ? { create: flags & 64, only: flags & 128, clear: flags & 512, append: flags & 1024 }
          : { create: /[wa]/.test(flags), only: flags.includes("x"), clear: flags.startsWith("w"), append: flags.startsWith("a") };
        const kind = disk.kind(p);
        if (kind && f.only && f.create) throw new DiskError("EEXIST", p);
        if (!kind && !f.create) disk.stat(p);
        if (!kind || (f.clear && kind === "file")) disk.write(p, new Uint8Array(0));
        open.set(nextFd, { path: p, at: 0, append: f.append });
        return nextFd++;
      });
    },
    close(fd) {
      handle(fd, "close");
      open.delete(fd);
    },
    read(fd, buffer, offset, length, position) {
      const h = handle(fd, "read");
      if (offset !== null && typeof offset === "object") ({ offset, length, position } = offset);
      const from = typeof position === "number" || typeof position === "bigint" ? Number(position) : h.at;
      const start = offset ?? 0;
      const part = disk.read(h.path).subarray(from, from + (length ?? buffer.byteLength - start));
      new Uint8Array(buffer.buffer, buffer.byteOffset, buffer.byteLength).set(part, start);
      if (typeof position !== "number" && typeof position !== "bigint") h.at += part.length;
      return part.length;
    },
    write(fd, data, offset, length, position) {
      // (what goes to the console by number)
      if (fd === 1 || fd === 2) return sync.console(fd, data), data.length;
      const h = handle(fd, "write");
      let bytes = bytesOf(data, typeof length === "string" ? length : undefined);
      let at = typeof data === "string" ? offset : position;
      if (typeof data !== "string") bytes = bytes.subarray(offset ?? 0, (offset ?? 0) + (length ?? bytes.length));
      const old = disk.read(h.path);
      if (h.append) at = old.length;
      const from = typeof at === "number" ? at : h.at;
      const next = new Uint8Array(Math.max(old.length, from + bytes.length));
      next.set(old);
      next.set(bytes, from);
      disk.write(h.path, next);
      if (typeof at !== "number") h.at = from + bytes.length;
      return bytes.length;
    },
    opendir(path) {
      const list = sync.readdir(path, { withFileTypes: true });
      return {
        path,
        readSync: () => list.shift() ?? null,
        read: async () => list.shift() ?? null,
        closeSync() {},
        close: async () => {},
        async *[Symbol.asyncIterator]() {
          yield* list;
        },
      };
    },
    statfs: () => ({ type: 0, bsize: 4096, blocks: 1e6, bfree: 1e6, bavail: 1e6, files: 0, ffree: 1e6 }),
    console() {},
  };
  sync.lstat = sync.stat;
  sync.lchown = sync.chown;

  const fs = { constants, ...constants, Stats, Dirent, FSWatcher };
  const promises = { constants };
  for (const [name, work] of Object.entries(sync)) {
    if (name === "console") continue;
    fs[`${name}Sync`] = work;
    const async = async (...args) => work(...args);
    promises[name] = async;
    fs[name] = (...args) => {
      const done = args.findLast((a) => typeof a === "function");
      if (!done) throw Object.assign(new TypeError('The "cb" argument must be of type function.'), { code: "ERR_INVALID_ARG_TYPE" });
      const rest = args.slice(0, args.lastIndexOf(done));
      async(...rest).then(
        // (read and write also hand back the buffer)
        (v) => queueMicrotask(() => (name === "read" || name === "write" ? done(null, v, rest[1]) : done(null, v))),
        (err) => queueMicrotask(() => done(err)),
      );
    };
  }
  // what tools read in one go is a function of its own in Node too
  for (const f of [fs.realpath, fs.realpathSync]) f.native = f;
  fs.existsSync = (path) => {
    try {
      return disk.kind(full(path)) !== null;
    } catch {
      return false;
    }
  };
  fs.exists = (path, done) => queueMicrotask(() => done(fs.existsSync(path)));
  Object.defineProperty(fs.exists, Symbol.for("nodejs.util.promisify.custom"), {
    value: async (path) => fs.existsSync(path),
  });
  Object.defineProperty(fs.read, Symbol.for("nodejs.util.promisify.custom"), {
    value: async (fd, buffer, ...rest) => ({ bytesRead: sync.read(fd, buffer, ...rest), buffer }),
  });
  fs.readvSync = (fd, buffers) => buffers.reduce((n, b) => n + sync.read(fd, b), 0);

  class FileHandle {
    constructor(fd) {
      this.fd = fd;
    }
    async read(buffer, ...rest) {
      const into = ArrayBuffer.isView(buffer) ? buffer : (buffer?.buffer ?? Buffer.alloc(16384));
      const args = ArrayBuffer.isView(buffer) ? rest : [buffer ?? {}];
      return { bytesRead: sync.read(this.fd, into, ...args), buffer: into };
    }
    async write(data, ...rest) {
      return { bytesWritten: sync.write(this.fd, data, ...rest), buffer: data };
    }
    async close() {
      if (open.has(this.fd)) sync.close(this.fd);
    }
    async [Symbol.asyncDispose]() {
      await this.close();
    }
  }
  for (const [name, call] of [["readFile", "readFile"], ["writeFile", "writeFile"], ["appendFile", "writeFile"]]) {
    FileHandle.prototype[name] = async function (...args) {
      return sync[call](this.fd, ...args);
    };
  }
  FileHandle.prototype.stat = async function (options) {
    return sync.fstat(this.fd, options);
  };
  FileHandle.prototype.truncate = async function (length) {
    sync.ftruncate(this.fd, length);
  };
  FileHandle.prototype.sync = FileHandle.prototype.datasync = async () => {};
  promises.open = async (...args) => new FileHandle(sync.open(...args));
  promises.watch = async function* () {
    // nobody else changes these files
    await new Promise(() => {});
  };
  fs.promises = promises;

  fs.watch = (_path, options, listener) => {
    const w = new FSWatcher();
    const f = typeof options === "function" ? options : listener;
    if (f) w.on("change", f);
    return w;
  };
  fs.watchFile = () => new FSWatcher();
  fs.unwatchFile = () => {};

  // Functions, not classes: graceful-fs calls them on streams of its own
  // and puts another `open` into them.
  const setOf = (options) => (typeof options === "string" ? { encoding: options } : (options ?? {}));
  function opened() {
    if (typeof this.fd === "number") return;
    fs.open(this.path, this.flags, this.mode, (err, fd) => {
      if (err) return void this.destroy(err);
      this.fd = fd;
      this.emit("open", fd);
      this.emit("ready");
    });
  }
  // `work` when the file is open
  const whenOpen = (stream, work) => (typeof stream.fd === "number" ? work() : void stream.once("open", work));
  const closed = (stream) => {
    if (typeof stream.fd === "number" && stream.autoClose && open.has(stream.fd)) sync.close(stream.fd);
    stream.fd = null;
  };
  const closing = {
    value(done) {
      if (done) this.once("close", done);
      if (this instanceof ReadStream) this.destroy();
      else this.end();
    },
    writable: true,
  };

  function ReadStream(path, options) {
    if (!(this instanceof ReadStream)) return new ReadStream(path, options);
    const o = setOf(options);
    Readable.call(this, { encoding: o.encoding, highWaterMark: o.highWaterMark ?? 65536 });
    Object.assign(this, {
      path, fd: o.fd ?? null, flags: o.flags ?? "r", mode: o.mode ?? 0o666, start: o.start ?? 0, end: o.end ?? Infinity,
      autoClose: o.autoClose ?? true, bytesRead: 0, pos: o.start ?? 0,
    });
    this.open();
  }
  ReadStream.prototype = Object.create(Readable.prototype, { constructor: { value: ReadStream }, close: closing });
  ReadStream.prototype.open = opened;
  ReadStream.prototype._read = function (size) {
    whenOpen(this, () => {
      try {
        const part = Buffer.alloc(Math.max(0, Math.min(size, this.end + 1 - this.pos)));
        const n = part.length ? sync.read(this.fd, part, 0, part.length, this.pos) : 0;
        this.pos += n;
        this.bytesRead += n;
        this.push(n ? part.subarray(0, n) : null);
      } catch (err) {
        this.destroy(err);
      }
    });
  };
  ReadStream.prototype._destroy = function (err, done) {
    closed(this);
    done(err);
  };

  function WriteStream(path, options) {
    if (!(this instanceof WriteStream)) return new WriteStream(path, options);
    const o = setOf(options);
    Writable.call(this, { decodeStrings: true, defaultEncoding: o.encoding ?? "utf8" });
    Object.assign(this, {
      path, fd: o.fd ?? null, flags: o.flags ?? "w", mode: o.mode ?? 0o666, autoClose: o.autoClose ?? true, bytesWritten: 0, pos: o.start ?? null,
    });
    this.open();
  }
  WriteStream.prototype = Object.create(Writable.prototype, { constructor: { value: WriteStream }, close: closing });
  WriteStream.prototype.open = opened;
  WriteStream.prototype._write = function (chunk, _encoding, done) {
    whenOpen(this, () => {
      try {
        sync.write(this.fd, chunk, 0, chunk.length, this.pos);
        if (this.pos !== null) this.pos += chunk.length;
        this.bytesWritten += chunk.length;
        done();
      } catch (err) {
        done(err);
      }
    });
  };
  WriteStream.prototype._destroy = ReadStream.prototype._destroy;
  Object.assign(fs, {
    ReadStream, WriteStream, FileReadStream: ReadStream, FileWriteStream: WriteStream,
    createReadStream: (path, options) => new fs.ReadStream(path, options),
    createWriteStream: (path, options) => new fs.WriteStream(path, options),
  });
  /** What is written to the standard streams by their numbers. */
  Object.defineProperty(fs, "onConsole", { set: (f) => (sync.console = f) });
  return fs;
}
