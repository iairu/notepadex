# The parts of the web app

The web app is the whole desktop program compiled to WebAssembly. In one file, a browser had to download all of it before the editor could appear. So the build takes the file apart: `notepadex_bg.wasm` keeps what the app needs to start, and `parts/<id>/<n>.wasm` have the rest. They load in the background as soon as the editor is there.

Nothing in the Rust code has to know about this. There is no list of tools to keep up to date either.

## How the build does it

`website/build-app.sh` does these steps after compiling:

1. `nex-split instrument` makes a copy of the app in which every function notes that it ran.
2. `website/parts-profile.mjs` opens that copy in Chrome a few times (a first visit, a second one, light colours, a phone), types a little and opens a menu. What ran is what the start needs.
3. `nex-split split` writes the app and the parts. Functions that did not run go to a part, together with the other functions of the same tool. Fixed data (language tables, fonts, themes, dictionaries) goes along when only functions of the parts can reach it.
4. `website/parts-check.mjs` starts the result in Chrome and fails the build when the app or a part doesn't load.

In step 2 the pages are also closed, because a page that is being closed can't load a part any more, and that is when unsaved text is stored.

Without Chrome, as on Vercel's build machine, the app stays in one piece and works as before. Chrome is looked for on the `PATH` and where it is usually installed. The production website takes the web app of the release, which GitHub Actions builds with Chrome.

## Why it is safe

- **Functions.** The app keeps a small stub for each moved function that something outside its part calls. The stub loads the part first if it isn't there yet.
- **Data.** The linker writes down every address that the code and the data contain (`--emit-relocs`). A piece of data moves only when nothing that stays in the app refers to it, directly or through other data. Data that the program can write to never moves.
- **Versions.** The id in the path is a hash of the app and its parts. An app that is still open after an update can't get a part of the new version.

## When a tool is used before its part is there

The app's code can't wait for a download in the middle of a function. `loadPart` in `crates/notepadex/src/platform/parts.js` therefore fetches the part with a synchronous request, and the page stands still until it has it. This can happen only in the first seconds of a visit, while the parts are still coming in. If the connection is gone, a message lets the user try again.

Parts stay below 8 MB because Chrome compiles no more than that while a page waits.

## Without a connection

The workers for long texts (`static/app/work.js`) run the same program. The page hands them the start and the parts it has compiled, and a worker starts a part when it needs it.

The service worker stores the app when all parts have been loaded. After that it works offline, with every tool.

## Keep the start small

`build-app.sh` prints the size of the start and of each part, with the tools in it. It also lists the largest data that the app keeps, and the function that uses each piece. If the start grows, look for these:

- Code that runs at the start but could wait. Reading a table, parsing a file or making a regular expression on first use is enough.
- A list of `include_bytes!` or `include_str!` that code of the start goes through, for example to show the names. All the files in it then stay in the app. Give each file a function that returns it, as `NATIVE_LANGS` in `crates/notepadex/build.rs` does.
- A function of the start into which the compiler has put another one that uses a large file. `#[inline(never)]` on the inner one keeps them apart.

## Read a call stack

The functions have no names in the finished app, because the names would take about a tenth of the download. Set `NEX_SPLIT_NAMES=1` when you run `build-app.sh` to keep them.
