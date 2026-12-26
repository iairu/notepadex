// Turns a WebAssembly component into core modules and the JavaScript between
// them, with the tool of the Bytecode Alliance (jco), which is itself a
// component.

import { instantiate } from "../node_modules/@bytecodealliance/jco-transpile/vendor/js-component-bindgen-component-instantiation.js";
import { bindgenOptions } from "../node_modules/@bytecodealliance/jco-transpile/dist/bindgen-options.js";
import { Disk } from "./disk.mjs";
import { MODULES } from "./modules.mjs";
import { wasi } from "./wasi.mjs";

export { MODULES };

/** `load(name)` gives a core module. Resolves to `transpile(component)`. */
export async function bindgen(load) {
  const disk = new Disk();
  disk.makeFolder("/tool");
  const tool = await instantiate(load, wasi(disk, "/tool"));
  const options = bindgenOptions({
    name: "ext",
    instantiation: "sync",
    emitTypescriptDeclarations: false,
    noComponentErrorWrapping: false,
  });
  return (component) => {
    const { files, inputFiles } = tool.generate(component, options);
    const out = Object.fromEntries(files);
    for (const [name, { offset, length }] of inputFiles) {
      out[name] = component.slice(offset, offset + length);
    }
    out.api = apiVersion(component);
    return out;
  };
}

/** The version of Zed's API an extension was built for, six bytes in a section of its own. */
function apiVersion(component) {
  const name = new TextEncoder().encode("zed:api-version");
  for (let i = component.indexOf(name[0]); i >= 0; i = component.indexOf(name[0], i + 1)) {
    if (name.every((b, n) => component[i + n] === b)) return component.slice(i + name.length, i + name.length + 6);
  }
  return new Uint8Array(6);
}
