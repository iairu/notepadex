# Zed extensions in the web app

The desktop program runs an extension's `extension.wasm` with wasmtime (`../src`), and what the extension installs as programs of the computer. This folder does both in a browser. `node build.mjs <folder>` writes the files that `website/build-app.sh` puts in `app/ext/`; the app loads them when an extension with code is first used. `npm test` runs the tests.

| File | What it does |
|---|---|
| `src/page.mjs` | Loaded by the app: starts the sandbox, and does for it what needs the network, storage or the app |
| `src/frame.js` | The sandbox: a hidden frame that starts the workers below |
| `src/host-worker.mjs`, `host.mjs`, `wasi.mjs`, `bindgen.mjs` | Run `extension.wasm`, turned into core WebAssembly and JavaScript by [jco](https://github.com/bytecodealliance/jco) |
| `src/npm.mjs`, `archive.mjs` | `npm install`, without install scripts |
| `src/node-worker.mjs`, `src/node/` | A stand-in for Node.js, for language servers and context servers |
| `src/evaluate.mjs` | The one place that makes functions of the text of an extension or a package |
| `src/disk.mjs`, `units.mjs` | The extension's files, in memory and kept in IndexedDB |

On the Rust side are `crates/notepadex/src/ext_host_web.rs` and `ext_tools/web.rs`, and `crates/nex-lsp/src/web.rs` for the language servers.

## What an extension can reach

The frame is sandboxed without `allow-same-origin`, so it belongs to no site: the code in it cannot reach the page of the app, its storage or the files you opened. Its Content-Security-Policy has no `connect-src`, so it cannot use the network either. `eval`, which the app itself does not allow, is only allowed there.

Everything else is a question to `page.mjs` over a message port. It knows a short list of them: get an address, install a package, read a text file of a folder the extension was told of, keep a file of its own. The first two ask the user, with the same questions and the same kept answers as on the desktop (`crates/nex-ext/src/permissions.rs`, `crates/notepadex/src/ext_permissions.rs`), and so does starting a program. Packages come only from registry.npmjs.org and must match the checksum it lists. The answer to one request is at most 100 MB, the files of one extension at most 400 MB.

## A call that has to wait

The functions an extension calls, such as "download this file", return their result at once, which JavaScript cannot do with something that takes time. So the call is run more than once: when an answer is missing, the call is given up, its changes to the files are undone, the question is asked, and the call starts again with the answers so far.

## What does not work

- Programs for one system. GitHub does not let web pages read its release files, and a browser could not run them. The error says that it "needs the desktop program".
- Debug adapters.
- Grammars. The web app loads its own into its own memory (`crates/nex-syntax/wasm`), which would give the code of an extension all of it.
- In the stand-in for Node.js: other programs (`child_process`), worker threads, sockets and native modules. An HTTP request works where the site lets web pages read its answers.
