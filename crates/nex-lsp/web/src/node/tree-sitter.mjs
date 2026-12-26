// Tree-sitter for the servers that parse with it.

import { Parser } from "web-tree-sitter";
import runtime from "web-tree-sitter/web-tree-sitter.wasm";
import { bytes } from "../wasm.mjs";

const init = Parser.init;
Parser.init = async () => init.call(Parser, { wasmBinary: await bytes(runtime) });
