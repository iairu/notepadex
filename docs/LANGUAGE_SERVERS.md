# Language servers

NotepadEX starts a language server for the file in the active tab and shows what it reports: wavy underlines for errors and warnings, a tooltip when the mouse rests on code (the diagnostic and the server's hover text), a completion list while typing or on Ctrl+Space, and Ctrl+click (or the command palette's "Go to Definition") to jump to a definition.

The servers are the ones zedex uses (its built-in adapters and its language extensions); languages zedex has no server for use the community's standard one. The first server in the list that is installed is started, one per server and project root. The status bar shows the language and the server, or how to install one. Servers marked "yes" can be installed from the command palette (Ctrl+Shift+P, "Language Server: Install for This Language") through npm, go, cargo, dotnet, pip or gem.

Language servers that enabled zedex extensions declare are started too, by running a program of the server's name.

`lsp.json` in the settings folder (command palette, "Language Server: Settings") turns servers off, changes their command line, passes settings and adds servers for other languages:

```json
{
  "servers": {
    "pyright": { "enabled": false },
    "rust-analyzer": { "settings": { "rust-analyzer": { "checkOnSave": true } } },
    "my-tcl": { "command": "/opt/tcl-ls", "args": ["--stdio"], "languages": ["tcl"] }
  },
  "languages": { "python": ["pylsp"] }
}
```

| Language | Servers, best first | Installable from NotepadEX |
|---|---|---|
| Normal text | none known (add one in `lsp.json`) | |
| ActionScript | none known (add one in `lsp.json`) | |
| Ada | `ada_language_server` | no: Install the Ada Language Server (https://github.com/AdaCore/ada_language_server). |
| Assembly | `asm-lsp` | yes |
| ASN.1 | none known (add one in `lsp.json`) | |
| ASP | `vscode-html-language-server` | yes |
| AutoIt | none known (add one in `lsp.json`) | |
| AviSynth | none known (add one in `lsp.json`) | |
| BaanC | none known (add one in `lsp.json`) | |
| Shell | `bash-language-server` | yes |
| Batch | none known (add one in `lsp.json`) | |
| BlitzBasic | none known (add one in `lsp.json`) | |
| C | `clangd` | no: Install clangd from LLVM (https://clangd.llvm.org/installation) or your package manager. |
| CAML | `ocamllsp` | no: Run `opam install ocaml-lsp-server`. |
| CMake | `cmake-language-server` | yes |
| COBOL | `cobol-lsp` | no: Install the Eclipse Che4z COBOL language server and set its start command in lsp.json. |
| Csound | none known (add one in `lsp.json`) | |
| CoffeeScript | `coffeesense` | yes |
| C++ | `clangd` | no: Install clangd from LLVM (https://clangd.llvm.org/installation) or your package manager. |
| C# | `omnisharp` | yes |
| CSS | `vscode-css-language-server` | yes |
| D | `serve-d` | no: Install serve-d (https://github.com/Pure-D/serve-d). |
| Diff | none known (add one in `lsp.json`) | |
| Erlang | `elp`, `erlang_ls` | no: Install the Erlang Language Platform (https://whatsapp.github.io/erlang-language-platform/). |
| ErrorList | none known (add one in `lsp.json`) | |
| EscapeSequence (ANSI) | none known (add one in `lsp.json`) | |
| ESCRIPT | none known (add one in `lsp.json`) | |
| Forth | `forth-lsp` | yes |
| Fortran free form | `fortls` | yes |
| Fortran fixed form | `fortls` | yes |
| FreeBasic | none known (add one in `lsp.json`) | |
| Go | `gopls` | yes |
| Gui4Cli | none known (add one in `lsp.json`) | |
| Haskell | `haskell-language-server` | no: Install HLS with ghcup: `ghcup install hls`. |
| Hollywood | none known (add one in `lsp.json`) | |
| HTML | `vscode-html-language-server` | yes |
| ini | none known (add one in `lsp.json`) | |
| Inno Setup | none known (add one in `lsp.json`) | |
| Intel HEX | none known (add one in `lsp.json`) | |
| Java | `jdtls` | no: Install Eclipse JDT LS (https://github.com/eclipse-jdtls/eclipse.jdt.ls) so `jdtls` is on PATH (needs Java 21+). |
| Embedded JS | `vtsls`, `typescript-language-server` | yes |
| JavaScript | `vtsls`, `typescript-language-server` | yes |
| json | `vscode-json-language-server` | yes |
| json5 | `vscode-json-language-server` | yes |
| JSP | `vscode-html-language-server` | yes |
| KiXtart | none known (add one in `lsp.json`) | |
| Lisp | `racket-langserver` | no: Run `raco pkg install racket-langserver`. |
| LaTeX | `texlab` | yes |
| Lua | `lua-language-server` | no: Install LuaLS (https://luals.github.io/#install). |
| Makefile | `autotools-language-server` | yes |
| MATLAB | `matlab-language-server` | no: Install the MATLAB language server (https://github.com/mathworks/MATLAB-language-server). |
| mssql | `sqls` | yes |
| MMIXAL | `asm-lsp` | yes |
| Nim | `nimlangserver` | no: Run `nimble install nimlangserver`. |
| Nncrontab | none known (add one in `lsp.json`) | |
| NFO | none known (add one in `lsp.json`) | |
| NSIS | none known (add one in `lsp.json`) | |
| OScript | none known (add one in `lsp.json`) | |
| Objective-C | `clangd` | no: Install clangd from LLVM (https://clangd.llvm.org/installation) or your package manager. |
| Pascal | `pasls` | no: Install pascal-language-server (https://github.com/genericptr/pascal-language-server). |
| Perl | `perlnavigator` | yes |
| PHP | `phpactor`, `intelephense` | yes |
| PostScript | none known (add one in `lsp.json`) | |
| PowerShell | `powershell-editor-services` | no: Install PowerShell Editor Services (https://github.com/PowerShell/PowerShellEditorServices) and set its start command in lsp.json. |
| Properties file | none known (add one in `lsp.json`) | |
| PureBasic | none known (add one in `lsp.json`) | |
| Python | `basedpyright`, `pyright`, `pylsp` | yes |
| GDScript | `godot` | no: Open the project in the Godot editor: it serves GDScript on port 6005. |
| R | `r-languageserver` | no: In R run `install.packages("languageserver")`. |
| Raku | `raku-navigator` | no: Install RakuNavigator (https://github.com/bscan/RakuNavigator). |
| REBOL | none known (add one in `lsp.json`) | |
| registry | none known (add one in `lsp.json`) | |
| RC | none known (add one in `lsp.json`) | |
| Ruby | `ruby-lsp`, `solargraph` | yes |
| Rust | `rust-analyzer` | no: Run `rustup component add rust-analyzer`. |
| SAS | none known (add one in `lsp.json`) | |
| Scheme | `racket-langserver` | no: Run `raco pkg install racket-langserver`. |
| Smalltalk | none known (add one in `lsp.json`) | |
| Structured Text | none known (add one in `lsp.json`) | |
| Spice | none known (add one in `lsp.json`) | |
| SQL | `sqls` | yes |
| S-Record | none known (add one in `lsp.json`) | |
| Swift | `sourcekit-lsp` | no: sourcekit-lsp ships with the Swift toolchain (https://www.swift.org/install/). |
| TCL | none known (add one in `lsp.json`) | |
| Tektronix extended HEX | none known (add one in `lsp.json`) | |
| TeX | `texlab` | yes |
| TOML | `taplo`, `tombi` | yes |
| Visual Basic | none known (add one in `lsp.json`) | |
| txt2tags | none known (add one in `lsp.json`) | |
| TypeScript | `vtsls`, `typescript-language-server` | yes |
| Verilog | `verible` | no: Install Verible (https://github.com/chipsalliance/verible/releases). |
| VHDL | `vhdl_ls` | yes |
| Visual Prolog | none known (add one in `lsp.json`) | |
| XML | `lemminx` | no: Download LemMinX (https://github.com/eclipse/lemminx/releases) as `lemminx` on PATH. |
| YAML | `yaml-language-server` | yes |
