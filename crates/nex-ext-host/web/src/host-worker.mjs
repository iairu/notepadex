// The worker that runs the code of one extension.

import { bindgen } from "./bindgen.mjs";
import { Extension } from "./host.mjs";
import { connect } from "./port.mjs";

connect((port) => {
  let extension;
  port.onmessage = async ({ init, call, name, args, settings }) => {
    if (init) {
      const { id, wasm, units, parts } = init;
      // made before, and kept by the app; or made now with jco
      const transpile = async (component) => {
        if (parts) return parts;
        const modules = await port.ask("modules");
        const made = (await bindgen((m) => WebAssembly.compile(modules[m])))(component);
        port.ask("parts", made).catch(() => {});
        return made;
      };
      extension = new Extension({ id, wasm, units, transpile, broker: (op, ...a) => port.ask(op, ...a) });
      return;
    }
    let result;
    try {
      result = await extension.call(name, args, settings);
    } catch (err) {
      result = { crash: String(err?.message ?? err) };
    }
    // (numbers of 64 bits have no JSON)
    const text = JSON.stringify(result, (_, v) => (typeof v === "bigint" ? Number(v) : ArrayBuffer.isView(v) ? [...v] : v));
    port.post({ done: call, text });
  };
  port.post({ ready: true });
});
