// WASI preview 2 for the code of an extension: its folder on a Disk, the
// clock and random numbers. No network, no programs.

import { DiskError, normal } from "./disk.mjs";

const CODES = {
  ENOENT: "no-entry",
  EEXIST: "exist",
  EISDIR: "is-directory",
  ENOTDIR: "not-directory",
  ENOTEMPTY: "not-empty",
  EROFS: "read-only",
  ENOSPC: "insufficient-space",
  EINVAL: "invalid",
};

/** What the generated code takes for the error of a result. */
export const failure = (payload) => ({ payload });

const guarded = (work) => {
  try {
    return work();
  } catch (err) {
    if (err instanceof DiskError) throw failure(CODES[err.code] ?? "io");
    throw err;
  }
};

const instant = (ms) => ({
  seconds: BigInt(Math.floor(ms / 1000)),
  nanoseconds: Math.floor((ms % 1000) * 1e6),
});

class IoError {
  constructor(text = "the stream failed") {
    this.text = text;
  }
  toDebugString() {
    return this.text;
  }
}

class InputStream {
  constructor(bytes = new Uint8Array(0), from = 0) {
    this.bytes = bytes;
    this.at = from;
  }
  read(most) {
    if (this.at >= this.bytes.length) throw failure({ tag: "closed" });
    const end = Math.min(this.bytes.length, this.at + Number(most));
    const part = this.bytes.slice(this.at, end);
    this.at = end;
    return part;
  }
  blockingRead(most) {
    return this.read(most);
  }
  skip(most) {
    return BigInt(this.read(most).length);
  }
  blockingSkip(most) {
    return this.skip(most);
  }
  subscribe() {
    return new Pollable();
  }
}

class OutputStream {
  constructor(sink = () => {}) {
    this.sink = sink;
  }
  checkWrite() {
    return 1n << 20n;
  }
  write(bytes) {
    guarded(() => this.sink(bytes));
  }
  blockingWriteAndFlush(bytes) {
    this.write(bytes);
  }
  flush() {}
  blockingFlush() {}
  subscribe() {
    return new Pollable();
  }
}

class Pollable {
  ready() {
    return true;
  }
  block() {}
}

class TerminalInput {}
class TerminalOutput {}

/**
 * The interfaces for one instance: `home` is its folder on `disk`, `print`
 * gets what it writes to the console.
 */
export function wasi(disk, home, print = () => {}) {
  class DirectoryEntryStream {
    constructor(entries) {
      this.entries = entries;
    }
    readDirectoryEntry() {
      return this.entries.shift();
    }
  }

  class Descriptor {
    constructor(path) {
      this.path = path;
    }

    // what a program names stays below the folder it was given
    #in(path) {
      const full = normal(`${this.path}/${path}`);
      if (path.startsWith("/") || (full !== home && !full.startsWith(home + "/"))) {
        throw failure("not-permitted");
      }
      return full;
    }

    #stat(path) {
      const s = guarded(() => disk.stat(path));
      const time = instant(s.time);
      return {
        type: s.folder ? "directory" : "regular-file",
        linkCount: 1n,
        size: BigInt(s.size),
        dataAccessTimestamp: time,
        dataModificationTimestamp: time,
        statusChangeTimestamp: time,
      };
    }

    #hash(path) {
      const s = guarded(() => disk.stat(path));
      let hash = 0xcbf29ce484222325n;
      for (const c of path) hash = BigInt.asUintN(64, (hash ^ BigInt(c.codePointAt(0))) * 0x100000001b3n);
      return { lower: hash, upper: BigInt(s.size) };
    }

    #write(bytes, at) {
      const old = disk.read(this.path);
      const start = at ?? old.length;
      const next = new Uint8Array(Math.max(old.length, start + bytes.length));
      next.set(old);
      next.set(bytes, start);
      disk.write(this.path, next);
      return start + bytes.length;
    }

    readViaStream(offset) {
      return new InputStream(guarded(() => disk.read(this.path)), Number(offset));
    }
    writeViaStream(offset) {
      let at = Number(offset);
      return new OutputStream((bytes) => (at = this.#write(bytes, at)));
    }
    appendViaStream() {
      return new OutputStream((bytes) => this.#write(bytes));
    }
    advise() {}
    syncData() {}
    sync() {}
    setTimes() {}
    setTimesAt() {}
    getFlags() {
      return { read: true, write: true, mutateDirectory: true };
    }
    getType() {
      return this.#stat(this.path).type;
    }
    setSize(size) {
      guarded(() => {
        const next = new Uint8Array(Number(size));
        next.set(disk.read(this.path).subarray(0, next.length));
        disk.write(this.path, next);
      });
    }
    read(length, offset) {
      const bytes = guarded(() => disk.read(this.path));
      const from = Number(offset);
      const part = bytes.slice(from, from + Number(length));
      return [part, from + part.length >= bytes.length];
    }
    write(bytes, offset) {
      guarded(() => this.#write(bytes, Number(offset)));
      return BigInt(bytes.length);
    }
    readDirectory() {
      const names = guarded(() => disk.list(this.path));
      return new DirectoryEntryStream(names.map((name) => ({
        name,
        type: disk.kind(`${this.path}/${name}`) === "folder" ? "directory" : "regular-file",
      })));
    }
    createDirectoryAt(path) {
      const full = this.#in(path);
      guarded(() => disk.makeFolder(full));
    }
    stat() {
      return this.#stat(this.path);
    }
    statAt(_flags, path) {
      return this.#stat(this.#in(path));
    }
    openAt(_pathFlags, path, open, _flags) {
      const full = this.#in(path);
      const kind = disk.kind(full);
      if (kind && open.create && open.exclusive) throw failure("exist");
      if (kind === "folder" && (open.create || open.truncate)) throw failure("is-directory");
      if (kind === "file" && open.directory) throw failure("not-directory");
      if (!kind && !open.create) guarded(() => disk.stat(full));
      if (!kind || open.truncate) guarded(() => disk.write(full, new Uint8Array(0)));
      return new Descriptor(full);
    }
    readlinkAt() {
      throw failure("invalid");
    }
    linkAt() {
      throw failure("unsupported");
    }
    symlinkAt() {
      throw failure("unsupported");
    }
    removeDirectoryAt(path) {
      const full = this.#in(path);
      guarded(() => disk.removeFolder(full));
    }
    renameAt(oldPath, to, newPath) {
      const [a, b] = [this.#in(oldPath), to.#in(newPath)];
      guarded(() => {
        if (disk.kind(a) === "file" && disk.kind(b) === "folder") throw new DiskError("EISDIR", b);
        disk.rename(a, b);
      });
    }
    unlinkFileAt(path) {
      const full = this.#in(path);
      guarded(() => disk.removeFile(full));
    }
    isSameObject(other) {
      return this.path === other.path;
    }
    metadataHash() {
      return this.#hash(this.path);
    }
    metadataHashAt(_flags, path) {
      return this.#hash(this.#in(path));
    }
  }

  const decoder = new TextDecoder();
  const console = () => new OutputStream((bytes) => print(decoder.decode(bytes)));
  const random = (length) => {
    const out = new Uint8Array(Number(length));
    for (let i = 0; i < out.length; i += 65536) crypto.getRandomValues(out.subarray(i, i + 65536));
    return out;
  };
  const randomNumber = () => new BigUint64Array(random(8).buffer)[0];

  return {
    "wasi:cli/environment": {
      getEnvironment: () => [["PWD", home], ["RUST_BACKTRACE", "full"]],
      getArguments: () => [],
      initialCwd: () => home,
    },
    "wasi:cli/exit": {
      exit: () => {
        throw new Error("the extension ended itself");
      },
    },
    "wasi:cli/stdin": { getStdin: () => new InputStream() },
    "wasi:cli/stdout": { getStdout: console },
    "wasi:cli/stderr": { getStderr: console },
    "wasi:cli/terminal-input": { TerminalInput },
    "wasi:cli/terminal-output": { TerminalOutput },
    "wasi:cli/terminal-stdin": { getTerminalStdin: () => undefined },
    "wasi:cli/terminal-stdout": { getTerminalStdout: () => undefined },
    "wasi:cli/terminal-stderr": { getTerminalStderr: () => undefined },
    "wasi:clocks/wall-clock": {
      now: () => instant(Date.now()),
      resolution: () => ({ seconds: 0n, nanoseconds: 1e6 }),
    },
    "wasi:clocks/monotonic-clock": {
      now: () => BigInt(Math.round(performance.now() * 1e6)),
      resolution: () => 1_000_000n,
      subscribeInstant: () => new Pollable(),
      subscribeDuration: () => new Pollable(),
    },
    "wasi:filesystem/preopens": {
      getDirectories: () => [[new Descriptor(home), "."], [new Descriptor(home), home]],
    },
    "wasi:filesystem/types": { Descriptor, DirectoryEntryStream, filesystemErrorCode: () => undefined },
    "wasi:io/error": { Error: IoError },
    "wasi:io/poll": { Pollable, poll: (list) => Uint32Array.from(list.keys()) },
    "wasi:io/streams": { InputStream, OutputStream },
    "wasi:random/random": { getRandomBytes: random, getRandomU64: randomNumber },
    "wasi:random/insecure": { getInsecureRandomBytes: random, getInsecureRandomU64: randomNumber },
    "wasi:random/insecure-seed": { insecureSeed: () => [randomNumber(), randomNumber()] },
  };
}
