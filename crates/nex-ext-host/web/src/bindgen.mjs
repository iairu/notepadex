// Turns a WebAssembly component into core modules and the JavaScript between
// them, with the tool of the Bytecode Alliance (jco), which is itself a
// component.

import { instantiate } from "../node_modules/@bytecodealliance/jco-transpile/vendor/js-component-bindgen-component-instantiation.js";
import { bindgenOptions } from "../node_modules/@bytecodealliance/jco-transpile/dist/bindgen-options.js";
import { Disk } from "./disk.mjs";
import { wasi } from "./wasi.mjs";

/** The tool's core modules: `name` -> bytes or a compiled module. */
export const MODULES = ["", "2", "3", "4"].map((n) => `js-component-bindgen-component.core${n}.wasm`);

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
    return out;
  };
}
