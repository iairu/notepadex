// The app's side for the tests: answers what an extension asks.

import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { bindgen, MODULES } from "../src/bindgen.mjs";
import { Extension } from "../src/host.mjs";

const vendor = new URL("../node_modules/@bytecodealliance/jco-transpile/vendor/", import.meta.url);

let made;
export const transpiler = () =>
  (made ??= bindgen((name) => {
    if (!MODULES.includes(name)) throw new Error(name);
    return WebAssembly.compile(readFileSync(new URL(name, vendor)));
  }));

/** Loads the extension of `file`; `answers` has a function by question. */
export async function load(file, answers = {}, id = "test", units = []) {
  const asked = [];
  const stored = new Map(units.map((u) => [u.unit, u]));
  const broker = async (op, ...args) => {
    asked.push([op, ...args]);
    if (op === "store") {
      for (const { unit, pack } of args[0]) {
        if (pack) stored.set(unit, pack);
        else stored.delete(unit);
      }
      return;
    }
    if (op === "status" || op === "log") return;
    if (!answers[op]) throw new Error(`nobody answers ${op}`);
    return answers[op](...args);
  };
  const transpile = await transpiler();
  const ext = new Extension({ id, wasm: new Uint8Array(readFileSync(file)), units, transpile, broker });
  return { ext, asked, stored };
}

/** The npm registry, asked for real. */
export const registry = {
  npmAllow: async () => {},
  npmLatest: async (name) => (await registry.npmMeta(name))["dist-tags"].latest,
  npmMeta: async (name) => {
    const r = await fetch(`https://registry.npmjs.org/${name.replace("/", "%2F")}`, {
      headers: { Accept: "application/vnd.npm.install-v1+json" },
    });
    if (!r.ok) throw new Error(`${name}: ${r.status}`);
    return r.json();
  },
  npmTarball: async (url, integrity) => {
    const bytes = new Uint8Array(await (await fetch(url)).arrayBuffer());
    const [kind, sum] = integrity.split(/-(.*)/s);
    if (createHash(kind).update(bytes).digest("base64") !== sum) throw new Error(`${url} is another file`);
    return bytes;
  },
};
