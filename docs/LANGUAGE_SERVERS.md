# Language servers

NotepadEX starts a language server for the file in the active tab and shows what it reports: wavy underlines for errors and warnings, a tooltip when the mouse rests on code (the diagnostic and the server's hover text), a completion list while typing (also after the characters the server names, such as `<` or `@`) or on Ctrl+Space, and Ctrl+click to jump to a definition.

The completion list shows the documentation of the selected entry beside it, and an entry from another file or module brings its import along, in the same undo step. Unused code is faded and deprecated names are struck out; the tooltip of a problem also names its rule and the other places it is about.

Everything else the server offers is under **Plugins > Language Server**, where Notepad++ puts what plugins add, and in the command palette as "Language Server: ...":

| Command | What it does |
|---|---|
| Go to Definition, Declaration, Type Definition, Implementation | Jumps there; several places are listed in the Search results panel |
| Find All References | Lists every use in the Search results panel, grouped by file |
| Go to Symbol in Document / in Project | The palette with `@` (the document's outline) or `#` (project symbols) |
| Show Calls To / From, Show Supertypes / Subtypes | Call and type hierarchy, as a tree in the Hierarchy panel (see below) |
| Hierarchy Panel | Shows or hides that panel |
| Rename Symbol... | Renames across the project; files that are not open are opened, unsaved, so the change can be reviewed and undone |
| Code Actions... | Quick fixes, refactors and the line's code lenses |
| Organize Imports | Applied as one undo step |
| Format Document, Format Selection, Format on Save | The same as in Edit > Format: Prettier, else the language server, else a formatter program, or what `"formatter"` in settings.json says |
| Show Parameter Info | Signature help with the current parameter in bold blue; it also opens on `(` and `,` (Edit > Auto-Completion > Function Parameters Hint shows the same tip) |
| Expand Selection, Shrink Selection | Grows the selection by syntax node |
| Open Link at Caret | The server's document links |
| Edit Color at Caret... | A color picker, and the ways the server knows to write the color |
| Show Problems | Every error and warning the servers report for the project, in the Search results panel; the status bar counts them |
| Inlay Hints, Semantic Highlighting, Code Lenses, Linked Editing, Document Colors | Switches (hints and lenses are drawn after the end of their line) |

Without any command: the Function List panel shows the server's outline, folding follows the server's folding ranges, the other occurrences of the symbol under the caret are marked in the Smart Highlighting style, and formatting on type runs where the server asks for it, also after Enter (not in C, C++ and Verilog, as in zedex). With linked editing the two names of an HTML or JSX element change together. Colors in the text are underlined with themselves. When a file or folder is renamed or moved in the Explorer or with File > Rename, the server updates the imports of it: the files it changes are opened, unsaved, like those of Rename Symbol.

The Hierarchy panel starts at the function or type at the caret. Each branch asks the server when it is opened, so a chain of callers can be followed as far as it goes; a function that calls itself is marked "(recursive)" and not opened again. Two buttons switch between callers and callees, or supertypes and subtypes. A double click or Enter goes to the call (for callers) or to the definition, the arrow keys walk the tree, and the context menu lists every call and starts a new tree at an entry. Not every server knows type hierarchies.

The servers are the ones zedex uses (its built-in adapters and its language extensions); languages zedex has no server for use the community's standard one. The first main server in the list that is installed is started, one per server and project (see [Files and folders](#files-and-folders)), and every installed server marked "beside" runs next to it (ESLint, Tailwind CSS and Biome beside the TypeScript server, Ruff beside Pyright); ESLint, Tailwind CSS and Biome only start in projects that have their configuration file. The status bar shows the language and the servers, or where to get one (see [Servers from Zed extensions](#servers-from-zed-extensions)).

In a folder that is not trusted (File > Trusted Folders) no server is started or installed: NotepadEX asks about the folder first, and its own engine serves the file meanwhile. A file that is in no opened folder gets its servers, which run in an empty folder.

A server opens the project, its own files and installed tools, and not the rest of your home folder; for a file by itself, also the folder the file is in, unless that is the home folder or directly in it, such as Downloads. File > Program Access opens more folders, such as a library beside the project, or lets a server out. On Windows this holds for the servers known to work with it, and for all of them after **Set Up** in File > Program Access; on servers, in WSL and in dev containers it needs Linux 5.13 or later. See [What programs may open](AGENT.md#what-programs-may-open). It also limits a server to some sites: see [Where programs may connect](AGENT.md#where-programs-may-connect).

When a file needs a server that is not installed, NotepadEX asks before it installs it: the status bar shows, for example, **Install taplo?**, and a click on it opens the question. (When the status bar is hidden or has no room, the question is a window.) It names the server, its version and where it comes from: **Install** installs it and starts it when it is ready, **Not Now** asks again after the next start of NotepadEX, and **Don't Ask Again** leaves that server out until you install it with "Language Server: Install for This Language". How a server is installed:

- "downloaded": the release for this system is fetched from the server's GitHub releases (or, for Eclipse JDT LS and terraform-ls, from their own sites) and unpacked to `lsp-servers/<server>` in the settings folder. No toolchain is needed. Eclipse JDT LS and the Kotlin server run on Java: when the machine has none that is recent enough, NotepadEX downloads one (Eclipse Temurin) to `lsp-servers/java`.
- "npm": `npm install` into `lsp-servers/<server>`. Without Node.js 22.22 or newer on the machine, NotepadEX first downloads its own copy of a Node.js LTS from nodejs.org to `lsp-servers/node`, and starts npm servers with it.
- "go", "cargo", "dotnet", "pip", "gem": that toolchain installs the server, when it is on the machine. These go to `lsp-servers/<server>` too (pip into a Python environment of the server's own), so your own packages stay as they are.

Every NotepadEX installs fixed versions, listed in [`crates/nex-lsp/pins.json`](../crates/nex-lsp/pins.json), and not whatever is newest that day. What is downloaded must also be the file that was listed:

| Installed with | What is checked |
|---|---|
| Downloads, Node.js, Java, the debug adapters of the Test Explorer | The SHA-256 of the file |
| npm (Prettier too) | The checksum of every package, also of those a server needs; install scripts do not run. A few packages come from a git repository and are fixed by their commit |
| pip | The SHA-256 of every package |
| gem | The version of every gem |
| go, cargo, dotnet, nix | The version (for nix the commit of nixpkgs); these tools check the packages with checksums of their own |

A file that differs is not unpacked or run, and the message says so. Servers installed by an earlier NotepadEX stay as they are; to get the listed version, delete the server's folder in `lsp-servers`. Two things are not fixed to a version: the language server of GitHub Copilot, because GitHub stops serving old ones (it must match the checksum npm lists), and what Zed extensions download, which the extension chooses (files from GitHub releases must match the checksum GitHub lists).

A Zed extension asks before it downloads, sends data or starts a program, its language server included, whatever `"auto_install"` says. **Zed Extensions > Extension Permissions...** lists the answers.

To move to newer versions, run `cargo run -p nex-lsp --example pins -- <date>`, or the workflow "Language servers" with "pins", which takes releases that are at least a week old where the source says when they were made. Then check the servers with the same workflow and commit `pins.json`.

For a Python file the status bar has a list of the project's environments, and for JavaScript, TypeScript, Rust, Go and Java files one of the versions installed on the machine. rust-analyzer and gopls run with the version picked, and Eclipse JDT LS gets the JDK as the default of `java.configuration.runtimes`. The JavaScript servers run on NotepadEX's own Node.js. The choice is kept per project in `python-envs.json` and `toolchains.json` in the settings folder.

`"auto_install"` in `lsp.json` changes the question: `true` installs missing servers without asking, `false` never offers them; the command palette's "Language Server: Install for This Language" still installs on request. A program on `PATH` wins over a downloaded one, unless it does not start: then the next one found is used, and a downloaded one if there is none (rustup, for example, puts a `rust-analyzer` on `PATH` that only prints an error until the component is installed). Linters that run beside the main server are offered as well, ESLint, Tailwind CSS and Biome only in projects that have their configuration file.

A server that crashes is started again, up to three times in three minutes; "Language Server: Restart" always gives it another chance. When the last file of a server closes, or NotepadEX does, the server is asked to shut down and given time to save its caches. The window does not wait for that: it is gone at once. If it does not exit, it is ended together with everything it started.

A server also stops when nobody has used it for 30 minutes: none of its files was on screen, or nobody touched the keyboard or the mouse in NotepadEX. The status bar says "resting" then, and the errors it found stay underlined and listed. It starts again by itself as soon as one of its files is on screen and you do something, and when it has something to do for a file out of sight: formatting it on save, or updating imports after a file was renamed. It then has to read the project again, as after opening the file. `"rest_after"` in `lsp.json` changes the minutes; `0` keeps servers running. NotepadEX's own engine, the servers of the web app and programs NotepadEX only connects to (Godot) do not rest.

Language servers that enabled zedex extensions declare are started too, by running a program of the server's name.

### Several windows

Windows that have the same project open use the same servers: rust-analyzer loads a project once, however many windows show it. The servers run in a background process that all windows share (another `notepadex`, started with `--shared-host`), which also keeps the index of Find in Files and watches the folders. It starts when a window first needs it and ends a moment after the last one.

- When a file has different unsaved text in two windows, the server works with the text of the window you type or ask in. The other window keeps the diagnostics of its own text until you go on there. A rename or quick fix that would change a file with unsaved changes in another window is refused: save it there first.
- Restarting a server, or stopping it in Helper Programs, does so for all windows.
- When a server crashes, all its windows get a new one. When the shared process crashes, the windows start another one, and after three crashes in five minutes each window runs its servers itself.
- A window uses a server of its own when its settings for that server differ, or its `PATH` and other variables for tools, as when it was started from a terminal. Servers in WSL, on other computers and in containers, and rust-analyzer for files outside of any folder, are not shared.

`"share_between_windows": false` in `settings.json` turns this off from the next start on.

### Memory

A server that uses more than half of the computer's memory, together with everything it started, is stopped, and NotepadEX says so. It starts again by itself once. If the same happens within an hour, it stays stopped until "Language Server: Restart". When the computer is almost out of memory, NotepadEX frees [what it can of its own](RECOVERY.md#when-memory-runs-out), and if that is not enough, the largest helper program is stopped.

File > Helper Programs lists the language servers, agents and MCP servers with the memory and processor time they use, stops and restarts them, and changes the limit. The limit is kept in `helpers.json` in this computer's settings folder: `{ "memory_limit_gb": 4 }`, `"automatic"` or `false` for none. It does not apply to agents, whose builds may need more, except when memory runs out. A server on another computer, in a container or in WSL is not measured.

The code is in `crates/nex-helpers`.

### Files and folders

What a server looks at depends on whether the file is in a folder opened with File > Open Folder as Workspace:

- **No folder is open, or the file is outside of it:** the file is checked by itself. The server gets the open files and no folder, so it never searches the folder a file happens to be in, and files share one server per kind. In a Rust file, errors about other files and crates (`mod`, `use`) are left out, since a file on its own always has them; ESLint, Tailwind CSS and Biome do not run.
- **The file is in the open folder:** the whole project is checked, and nothing above the open folder. The packages of one repository share a server. rust-analyzer runs once for the folder and loads the Cargo workspaces that have a file open, so a folder with hundreds of projects does not load them all; a Rust file in no Cargo project is checked by itself.

Opening or closing a folder moves only the files concerned to other servers. A library's source, reached with Go to Definition, goes to the server that is already running.

Folder links that lead back to themselves or to each other are found first (within 1.5 seconds, also in very large folders) and rust-analyzer is told to leave them out, because it would follow them without end; `node_modules` folders are left out for the same reason. Links that only share a folder still work. Your own `linkedProjects` for rust-analyzer in `lsp.json` turns this choice of projects off.

Typing never waits for a server. Servers run with a lower priority than the editor, are asked about diagnostics, hints and colours again only once the typing pauses (a second later at most), and long answers are worked through on another thread. So is the highlighting of documents of 32 KB and more: until the new colours are there, the ones before move along with the text.

`lsp.json` in the settings folder (command palette, "Language Server: Settings") turns servers off, changes their command line, passes settings and adds servers for other languages:

```json
{
  "format_on_save": true,
  "inlay_hints": true,
  "semantic_tokens": false,
  "code_lens": false,
  "linked_edits": true,
  "document_colors": true,
  "update_imports_on_rename": true,
  "auto_install": false,
  "rest_after": 30,
  "servers": {
    "pyright": { "enabled": false },
    "rust-analyzer": { "settings": { "rust-analyzer": { "checkOnSave": true } } },
    "my-tcl": { "command": "/opt/tcl-ls", "args": ["--stdio"], "languages": ["tcl"] }
  },
  "languages": { "python": ["pylsp"] }
}
```

| Language | Servers, best first | Installed by NotepadEX |
|---|---|---|
| Normal text | none known (add one in `lsp.json`) | |
| ActionScript | `built-in` | part of NotepadEX |
| Ada | `ada_language_server` | downloaded |
| Assembly | `asm-lsp` | cargo |
| ASN.1 | `built-in` | part of NotepadEX |
| ASP | `vscode-html-language-server` | npm |
| AutoIt | `built-in` | part of NotepadEX |
| AviSynth | `built-in` | part of NotepadEX |
| BaanC | `built-in` | part of NotepadEX |
| Shell | `bash-language-server` | npm |
| Batch | `built-in` | part of NotepadEX |
| BlitzBasic | `built-in` | part of NotepadEX |
| C | `clangd` | downloaded |
| CAML | `ocamllsp` | no: Run `opam install ocaml-lsp-server`. |
| CMake | `neocmakelsp`, `cmake-language-server` | downloaded |
| COBOL | `cobol-lsp` | no: Install the Eclipse Che4z COBOL language server and set its start command in lsp.json. |
| Csound | `built-in` | part of NotepadEX |
| CoffeeScript | `coffeesense` | npm |
| C++ | `clangd` | downloaded |
| C# | `csharp-ls` | dotnet |
| CSS | `vscode-css-language-server`, `tailwindcss-language-server` (beside), `biome` (beside) | npm |
| D | `serve-d` | downloaded |
| Diff | `built-in` | part of NotepadEX |
| Erlang | `elp`, `erlang_ls` | downloaded |
| ErrorList | `built-in` | part of NotepadEX |
| EscapeSequence (ANSI) | `built-in` | part of NotepadEX |
| ESCRIPT | `built-in` | part of NotepadEX |
| Forth | `forth-lsp` | cargo |
| Fortran free form | `fortls` | pip |
| Fortran fixed form | `fortls` | pip |
| FreeBasic | `built-in` | part of NotepadEX |
| Go | `gopls` | go |
| Gui4Cli | `built-in` | part of NotepadEX |
| Haskell | `haskell-language-server` | no: Install HLS with ghcup: `ghcup install hls`. |
| Hollywood | `built-in` | part of NotepadEX |
| HTML | `vscode-html-language-server`, `tailwindcss-language-server` (beside) | npm |
| ini | `built-in` | part of NotepadEX |
| Inno Setup | `built-in` | part of NotepadEX |
| Intel HEX | `built-in` | part of NotepadEX |
| Java | `jdtls` | downloaded |
| Embedded JS | `vtsls`, `typescript-language-server`, `eslint` (beside), `tailwindcss-language-server` (beside), `biome` (beside) | npm |
| JavaScript | `vtsls`, `typescript-language-server`, `eslint` (beside), `tailwindcss-language-server` (beside), `biome` (beside) | npm |
| json | `vscode-json-language-server`, `biome` (beside) | npm |
| json5 | `vscode-json-language-server` | npm |
| JSP | `vscode-html-language-server` | npm |
| KiXtart | `built-in` | part of NotepadEX |
| Lisp | `racket-langserver` | no: Run `raco pkg install racket-langserver`. |
| LaTeX | `texlab` | downloaded |
| Lua | `lua-language-server` | downloaded |
| Makefile | `autotools-language-server` | pip |
| MATLAB | `matlab-language-server` | no: Install the MATLAB language server (https://github.com/mathworks/MATLAB-language-server). |
| mssql | `sqls` | go |
| MMIXAL | `asm-lsp` | cargo |
| Nim | `nimlangserver` | downloaded |
| Nncrontab | `built-in` | part of NotepadEX |
| NFO | none known (add one in `lsp.json`) | |
| NSIS | `built-in` | part of NotepadEX |
| OScript | `built-in` | part of NotepadEX |
| Objective-C | `clangd` | downloaded |
| Pascal | `pasls` | no: Install pascal-language-server (https://github.com/genericptr/pascal-language-server) and set FPCDIR to the Free Pascal sources. |
| Perl | `perlnavigator` | npm |
| PHP | `phpactor`, `intelephense`, `tailwindcss-language-server` (beside) | npm |
| PostScript | `built-in` | part of NotepadEX |
| PowerShell | `powershell-editor-services` | downloaded |
| Properties file | `built-in` | part of NotepadEX |
| PureBasic | `built-in` | part of NotepadEX |
| Python | `basedpyright`, `pyright`, `pylsp`, `ruff` (beside) | npm |
| GDScript | `godot` | no: Open the project in the Godot editor: it serves GDScript on port 6005. |
| R | `r-languageserver` | no: In R run `install.packages("languageserver")`. |
| Raku | `raku-navigator` | no: Install RakuNavigator (https://github.com/bscan/RakuNavigator). |
| REBOL | `built-in` | part of NotepadEX |
| registry | `built-in` | part of NotepadEX |
| RC | `built-in` | part of NotepadEX |
| Ruby | `ruby-lsp`, `solargraph` | gem |
| Rust | `rust-analyzer` | downloaded |
| SAS | `built-in` | part of NotepadEX |
| Scheme | `racket-langserver` | no: Run `raco pkg install racket-langserver`. |
| Smalltalk | `built-in` | part of NotepadEX |
| Structured Text | `built-in` | part of NotepadEX |
| Spice | `built-in` | part of NotepadEX |
| SQL | `sqls` | go |
| S-Record | `built-in` | part of NotepadEX |
| Swift | `sourcekit-lsp` | no: sourcekit-lsp ships with the Swift toolchain (https://www.swift.org/install/). |
| TCL | `built-in` | part of NotepadEX |
| Tektronix extended HEX | `built-in` | part of NotepadEX |
| TeX | `texlab` | downloaded |
| TOML | `taplo`, `tombi` | downloaded |
| Visual Basic | `built-in` | part of NotepadEX |
| txt2tags | `built-in` | part of NotepadEX |
| TypeScript | `vtsls`, `typescript-language-server`, `eslint` (beside), `tailwindcss-language-server` (beside), `biome` (beside) | npm |
| Verilog | `verible` | downloaded |
| VHDL | `vhdl_ls` | downloaded |
| Visual Prolog | `built-in` | part of NotepadEX |
| XML | `lemminx` | downloaded |
| YAML | `yaml-language-server` | npm |
| HTTP | none known (add one in `lsp.json`) | |
| Astro | `astro-ls` | npm |
| Bicep | `bicep-langserver` | no: Install the Bicep language server (https://github.com/Azure/bicep). |
| Clojure | `clojure-lsp` | downloaded |
| Dart | `dart` | no: The Dart language server comes with the Dart SDK (https://dart.dev/get-dart). |
| Dockerfile | `dockerfile-language-server` | npm |
| Elixir | `elixir-ls` | downloaded |
| Elm | `elm-language-server` | npm |
| F# | `fsautocomplete` | dotnet |
| Fish | `fish-lsp` | npm |
| Gleam | `gleam` | downloaded |
| GLSL | `glsl_analyzer` | no: Install glsl_analyzer (https://github.com/nolanderc/glsl_analyzer). |
| GraphQL | `graphql` | npm |
| Groovy | `groovy-language-server` | no: Install groovy-language-server (https://github.com/GroovyLanguageServer/groovy-language-server). |
| Julia | `julia-language-server` | no: In Julia run `using Pkg; Pkg.add("LanguageServer")`. |
| Kotlin | `kotlin-language-server` | downloaded |
| Less | `vscode-css-language-server` | npm |
| Markdown | `marksman` | downloaded |
| Nix | `nil` | nix |
| Odin | `ols` | no: Install ols (https://github.com/DanielGavin/ols). |
| Prisma | `prisma-language-server` | npm |
| Protocol Buffers | `protols` | cargo |
| reStructuredText | `esbonio` | pip |
| Scala | `metals` | no: Run `cs install metals` (https://scalameta.org/metals/). |
| SCSS | `vscode-css-language-server` | npm |
| Solidity | `solidity-language-server` | npm |
| Starlark | `starpls` | no: Install starpls (https://github.com/withered-magic/starpls). |
| Svelte | `svelte-language-server` | npm |
| Terraform | `terraform-ls` | downloaded |
| Typst | `tinymist` | downloaded |
| Vue | `vue-language-server` | npm |
| WGSL | `wgsl-analyzer` | no: Install wgsl-analyzer (https://github.com/wgsl-analyzer/wgsl-analyzer). |
| Zig | `zls` | downloaded |

86 servers; 125 languages have one, 105 of them installed by NotepadEX.

On Windows, `elp` (Erlang) loads a project only when `rebar3` is on `PATH`.

### Servers from Zed extensions

While the active file has no server, the status bar has a field such as **Get taplo**. A click on it lists the Zed extensions that bring a server for the language, each with an **Install** button; the question **Install taplo?** lists them too. **Browse Zed Extensions...** there, and **Plugins > Language Server > Find in Zed Extensions...** at any time, open the Zed Extensions Manager with the language in its search field. The popup asks Zed's registry for its whole list of extensions with a server, only when you open it, so the registry does not learn which one you need; the manager sends what is in its search field.

When no extension fits, the popup says how to install the server by hand: the command to run, the name of the program that has to be on the `PATH`, what to write in `lsp.json` when it is in another folder, and **Check Again**. That is so for Rust (rust-analyzer) and Go (gopls): these servers are built into Zed, so there are no extensions of them. NotepadEX can install both itself. Files on a server, in WSL or in a dev container need the server there, where Zed extensions do not run, so for these only the way by hand is shown.

## The built-in engine

38 languages have no language server anywhere, or none that can be installed: Batch, AutoIt, Visual Basic, Tcl, NSIS, Inno Setup, Structured Text, SAS, PostScript, FreeBASIC, INI and registry files, patches, Intel HEX and more. `built-in` serves them. It is part of NotepadEX and works offline, on a thread of its own (in the web app, which has no threads, within the app). It speaks the protocol of the other servers, so the same commands apply: completion, hover, parameter hints, go to definition, references, rename, the outline, project symbols and quick fixes.

It reads the text, not the meaning: tables say how a language writes comments, strings, definitions and blocks, and lists hold its built-in names with a line of documentation. What that can tell:

- Definitions in the file, in the files it includes and in other files of the project. Local variables stay in their function.
- Blocks and brackets without an end, open strings, names defined twice, and `goto` or a call to something that is not there. When an included file cannot be found, unknown functions are not reported.
- In data files: checksums of Intel HEX, S-Record and Tektronix HEX (a quick fix corrects them), line counts of a patch, values of a `.reg` file, times of a cron table, and the keys and values of `.editorconfig` and git's own files. In compiler output, Go to Definition opens the file and line of an error.

It does not know types and does not check expressions. A server for one of these languages, from an extension or `lsp.json`, takes its place; `"built-in": { "enabled": false }` under `servers` turns it off. The code is in `crates/nex-lsp/src/builtin`, the names in its `data` folder.

## The web app

A browser cannot start programs, so the web app brings its servers along: web workers built from `crates/nex-lsp/web`, listed in `WEB_WORKERS` (`crates/nex-lsp/src/servers.rs`). Each is fetched when a document of its language is first opened, and so is the WebAssembly of a parser. The built-in engine is part of the app.

The servers see the folder opened as workspace, not only the open files. A worker cannot read files, so it asks the app for them (`crates/nex-lsp/src/web_project.rs` answers, `web/src/project.mjs` asks and keeps them) and hears when files change:

- CSS and HTML share an index of names (`web/src/names.mjs`): custom properties, SCSS and Less variables, mixins, placeholders, animations, classes and ids. Go to Definition, references, hover and completion use it across files, and so does renaming, except for classes and ids. Imports, links and paths lead to the files.
- JavaScript and TypeScript run on the TypeScript compiler's language service, one for each `tsconfig.json` or `jsconfig.json` in use. Types of packages come from `node_modules`, read as they are needed. Without `node_modules`, problems that only say a package is missing are not shown.
- JSON, TOML and YAML also take schemas that are files of the folder (`"$schema": "./schema.json"`).
- Python has basedpyright, in its build for browsers, and Ruff. Packages installed on the computer are not there, so an import that is not found is not reported.
- Vue, Svelte and Astro turn a component into TypeScript (with `@vue/language-core`, `svelte2tsx` and `@astrojs/compiler`), and the TypeScript server reads that (`web/src/components.mjs`).
- Shell, Prisma and Elm run the servers of the desktop program, which were written for Node.js: `web/src/node/` stands in for the parts of it that they use. ShellCheck, shfmt, `elm make` and elm-format are programs and not there. Elm's packages come from `raw.githubusercontent.com`.
- XML is checked against its DTD or XML Schema by libxml2, when that is a file of the folder. Nothing is fetched from the web.
- Markdown, GraphQL and Dockerfile use the language services of Visual Studio Code, GraphiQL and Docker.
- PHP, Ruby, Lua and Go show mistakes in the syntax (`web/src/syntax.mjs`), and Go is formatted by gofmt.

### Languages without their own server

`nex-code` (`web/src/code.mjs`) serves the languages whose servers no browser can run. It reads the documents with a Tree-sitter grammar (`code-grammars.mjs`) or, for languages without one, with expressions (`code-words.mjs`), and offers definitions, references, hover, parameter hints, completion, the outline and project symbols. It goes by names and knows no types: two things of one name are both shown, and only names inside one function are renamed. It reports no mistakes, because the grammars lag behind the languages.

Why these servers do not run in a browser:

| Servers | Reason |
| --- | --- |
| clangd, rust-analyzer | They need threads with shared memory, a compiler's headers or the standard library's source, and have no published build for browsers. |
| jdtls, Kotlin, Groovy, Metals | Java programs |
| csharp-ls, FsAutoComplete, Bicep | .NET programs |
| gopls, dart, sourcekit-lsp, zls, HLS, ocamllsp, elp, ElixirLS, Julia, R, Godot, PowerShell, MATLAB, Racket | They ask the language's own tools, which are programs. |
| phpactor, ruby-lsp, solargraph, pylsp, PerlNavigator, Raku Navigator | They run in PHP, Ruby, Python, Perl or Raku. |
| lua-language-server, nil, texlab, Gleam, terraform-ls, clojure-lsp, protols, vhdl_ls, Verible, asm-lsp, neocmakelsp, serve-d and other native programs | No published build for browsers |
| tinymist | Its build for browsers is 32 MB and comes only inside an extension. |
| Intelephense | Its license does not allow it to be passed on. |
| ESLint, Tailwind CSS | Their settings are JavaScript files, which the page's security policy does not run. |
| Biome | More than 27 MB, for what the other servers do already |

Folders that searches leave out (`node_modules`, `dist`, `target`...) are not looked through, and files over 2 MB are skipped.

Zed extensions bring servers for more languages, such as Intelephense for PHP, when the server is a package of npm that needs only Node.js. The extension's own code installs it, and it runs in the browser on a stand-in for Node.js ([crates/nex-ext-host/web](../crates/nex-ext-host/web/README.md)). Such a server takes the place of `nex-code`; where the web app has a server made for the language, that one stays in use. Servers that are programs for one system, such as those written in Rust or Go, need the desktop program: the web app says so in the Zed Extensions Manager, and its own servers serve the file.

## Checking the servers

`cargo run -p nex-lsp --example check` installs every server NotepadEX can install on the machine, starts each in a small project, asks for the outline, hover text, definitions, completions, problems and formatting it offers, edits the file, and shuts it down. Name servers to check only those; the options are described at the top of `crates/nex-lsp/examples/check/main.rs`. The **Language servers** workflow (Actions, started by hand) does the same on Windows, Linux and macOS, and also for most of the servers that are installed by hand.
