// Runs a program of an npm package, such as a language server, and speaks
// with it over its standard input and output.

import { Disk, unpack } from "../disk.mjs";
import { Buffer } from "./buffer.mjs";
import { makeBuiltins } from "./builtins.mjs";
import { Loader } from "./loader.mjs";
import { makeProcess, timers } from "./process.mjs";

/**
 * `init`: `units` (the files of the extension, disk.mjs), `home` (its
 * folder), `argv`, `env`, `cwd`, `files` ([path, text] of the project).
 * `write(fd, bytes)` gets the output, `fetch(url, init)` is the app's, `ended(why)`
 * is called once when the program stops. Resolves to `{ stdin, disk, process }`.
 */
export async function startProgram({ units, home, argv, env, cwd, files = [] }, { write, fetch, ended }) {
  const disk = new Disk();
  for (const u of units) unpack(disk, home, u);
  for (const [path, text] of files) disk.place(path, text, 1);
  for (const dir of [home, "/tmp", "/home/user", cwd, "/dev"]) disk.makeFolder(dir, true);
  disk.place("/dev/null", "");
  disk.writable = [home, "/tmp", "/home/user"];

  const process = makeProcess({
    argv,
    env: { HOME: "/home/user", PATH: "/usr/bin", LANG: "en_US.UTF-8", TMPDIR: "/tmp", NO_COLOR: "1", ...env },
    cwd,
    out: write,
    exit: (code) => ended(code ? `the program ended with code ${code}` : ""),
  });
  let loader;
  const builtins = makeBuiltins({ disk, process, fetch, loader: () => loader });

  // What modules find without asking. They are arguments of each module, and
  // on the global object for code that is made while it runs.
  const names = { process, Buffer, global: globalThis, fetch, ...timers, importScripts: undefined, WorkerGlobalScope: undefined };
  for (const [name, value] of Object.entries(names)) {
    Object.defineProperty(globalThis, name, { value, writable: true, configurable: true });
  }
  loader = new Loader(disk, builtins, { names: Object.keys(names), values: Object.values(names) });

  const failed = (err) => {
    if (process.exiting) return true;
    const name = "uncaughtException";
    if (process.listenerCount(name)) {
      try {
        process.emit(name, err, name);
        return true;
      } catch (again) {
        err = again;
      }
    }
    write(2, Buffer.from(`${err?.stack ?? err}\n`));
    return false;
  };
  const rejected = (err) => {
    if (process.exiting) return;
    if (process.listenerCount("unhandledRejection")) process.emit("unhandledRejection", err, Promise.resolve());
    // (Node would end here; a server that missed one answer is still good)
    else failed(err);
  };
  await Loader.ready;
  const run = async () => {
    try {
      await loader.start(argv[1]);
    } catch (err) {
      if (!failed(err)) ended(String(err?.message ?? err));
    }
  };
  return { stdin: process.stdin, disk, process, run, failed, rejected, loader };
}

/** Cuts what a language server writes into messages. */
export function messages(receive) {
  let rest = Buffer.alloc(0);
  return (chunk) => {
    rest = rest.length ? Buffer.concat([rest, chunk]) : Buffer.from(chunk);
    for (;;) {
      const start = rest.indexOf("Content-Length:");
      if (start < 0) {
        // (something printed; the header may have begun)
        rest = rest.subarray(Math.max(0, rest.length - 16));
        return;
      }
      const end = rest.indexOf("\r\n\r\n", start);
      if (end < 0) return;
      const length = parseInt(rest.toString("latin1", start + 15, end), 10);
      if (!(length >= 0)) {
        rest = rest.subarray(end);
        continue;
      }
      if (rest.length < end + 4 + length) return;
      const text = rest.toString("utf8", end + 4, end + 4 + length);
      rest = rest.subarray(end + 4 + length);
      receive(text);
    }
  };
}

/** `text` as a language server reads it. */
export function framed(text) {
  const body = Buffer.from(text);
  return Buffer.concat([Buffer.from(`Content-Length: ${body.length}\r\n\r\n`), body]);
}
