//! Which language server each Notepad++ language uses.
//!
//! The choices follow zedex: its built-in adapters (`crates/languages`:
//! clangd, gopls, rust-analyzer, pyright/basedpyright, vtsls and
//! typescript-language-server, the vscode-langservers for CSS, HTML and
//! JSON, yaml-language-server, bash-language-server) and the servers its
//! language extensions launch (`docs/src/languages/*.md`: jdtls,
//! phpactor/intelephense, ruby-lsp/solargraph, sourcekit-lsp,
//! lua-language-server, haskell-language-server, erlang_ls/elp, ocamllsp,
//! nimlangserver, taplo/tombi, lemminx, texlab, the R languageserver,
//! PowerShell Editor Services, the Godot GDScript server). Languages zedex
//! has no server for get the community's standard one where there is one.
//!
//! A language lists its servers in order of preference; the first one that
//! is installed (or configured in `lsp.json`) is started.

/// How NotepadEX can install a server by itself. Which version, and the
/// checksums it must have, is in `pins.json` ([`crate::pins`]); what is named
/// here is where `examples/pins.rs` looks for the next one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Install {
    /// `npm ci` in `<data>/lsp-servers/<id>`, with the versions and
    /// checksums of [`crate::pins`]; the command is then found in
    /// `node_modules/.bin`.
    Npm(&'static [&'static str]),
    /// `go install <module>@<version>`, like the ones below into the server's
    /// own folder in `<data>/lsp-servers`.
    Go(&'static str),
    /// `cargo install --locked <crate>`.
    Cargo(&'static str),
    /// `dotnet tool update <tool>` (which also installs).
    Dotnet(&'static str),
    /// `pip install <packages>` in a Python environment of its own.
    Pip(&'static [&'static str]),
    /// `gem install <gem>`.
    Gem(&'static str),
    /// `nix build <package>`, linked to `result` in the server's folder.
    Nix(&'static str),
    /// A release download from GitHub, as zedex fetches rust-analyzer and
    /// clangd: unpacked to `<data>/lsp-servers/<id>`.
    GitHub(&'static Download),
    /// A download from a fixed address (Eclipse JDT LS).
    Url(&'static Download),
    /// Part of NotepadEX ([`crate::builtin`]).
    BuiltIn,
    /// Installed by hand (a toolchain component or a download); `hint`
    /// says how.
    Manual,
}

/// A server program to download and unpack.
#[derive(Debug, PartialEq, Eq)]
pub struct Download {
    /// `owner/name` of the GitHub repository. For [`Install::Url`] it is
    /// where `${version}` in the address comes from, or empty.
    pub repo: &'static str,
    /// Platform (`linux-x64`, `linux-arm64`, `macos-x64`, `macos-arm64`,
    /// `windows-x64`, `windows-arm64`, or `any`) and the release asset's
    /// name, `*` matching anything (or the address, for a URL). Archives
    /// (.zip, .tar.gz, .tar.xz, .gz) are unpacked; anything else is the
    /// program itself.
    pub assets: &'static [(&'static str, &'static str)],
    /// The program's file name in the archive (without `.exe`); a final
    /// `*` matches the rest of the name, and `${script}` is `bat` on
    /// Windows and `sh` elsewhere.
    pub bin: &'static str,
    /// The oldest and the newest Java it runs on, when it is written in
    /// it: NotepadEX downloads a Java runtime with it when the machine has
    /// none of these.
    pub java: Option<(u32, u32)>,
}

impl Install {
    /// Installs that only download into NotepadEX's own folder: they need
    /// nothing else installed.
    pub fn downloads(self) -> bool {
        matches!(self, Install::Npm(_) | Install::GitHub(_) | Install::Url(_))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct ServerSpec {
    /// Key in `lsp.json` and the name shown in the status bar.
    pub id: &'static str,
    /// The program to run (found on `PATH` or in the install directories).
    pub command: &'static str,
    pub args: &'static [&'static str],
    /// Notepad++ language names (`nex_core::lang`) it serves.
    pub languages: &'static [&'static str],
    /// Files or directories marking a project root, nearest wins.
    pub root_markers: &'static [&'static str],
    pub install: Install,
    /// How to install it by hand.
    pub hint: &'static str,
    /// Servers that are not started but listen on a port (Godot's editor
    /// serves GDScript on 6005).
    pub tcp_port: Option<u16>,
    /// Runs beside the language's main server (a linter such as ESLint or
    /// Ruff) instead of competing with it.
    pub addon: bool,
    /// Only started in a project that has one of `root_markers`.
    pub requires_marker: bool,
    /// Default `initializationOptions` and settings (JSON), filled in as
    /// [`crate::config::Vars`] says; `args` are too.
    pub initialization_options: Option<&'static str>,
    pub settings: Option<&'static str>,
}

const GIT: &[&str] = &[".git"];

/// Whether server `id` finds the project of each file by itself, so that
/// one server does for all the projects of an opened folder.
pub(crate) fn finds_projects(id: &str) -> bool {
    matches!(
        id,
        "vtsls"
            | "typescript-language-server"
            | "gopls"
            | "clangd"
            | "vscode-css-language-server"
            | "vscode-html-language-server"
            | "vscode-json-language-server"
            | "yaml-language-server"
            | "bash-language-server"
            | crate::builtin::ID
    )
}

macro_rules! server {
    ($id:literal, $cmd:literal, [$($arg:literal),*], [$($lang:literal),+], $roots:expr, $install:expr, $hint:literal) => {
        ServerSpec {
            id: $id,
            command: $cmd,
            args: &[$($arg),*],
            languages: &[$($lang),+],
            root_markers: $roots,
            install: $install,
            hint: $hint,
            tcp_port: None,
            addon: false,
            requires_marker: false,
            initialization_options: None,
            settings: None,
        }
    };
    ($id:literal, $cmd:literal, [$($arg:literal),*], [$($lang:literal),+], $roots:expr, $install:expr, $hint:literal,
     { $($field:ident: $value:expr),+ $(,)? }) => {
        ServerSpec {
            $($field: $value,)+
            ..server!($id, $cmd, [$($arg),*], [$($lang),+], $roots, $install, $hint)
        }
    };
}

use Install::*;

const ESLINT_CONFIGS: &[&str] = &[
    "eslint.config.js",
    "eslint.config.mjs",
    "eslint.config.cjs",
    "eslint.config.ts",
    "eslint.config.mts",
    "eslint.config.cts",
    ".eslintrc",
    ".eslintrc.js",
    ".eslintrc.cjs",
    ".eslintrc.yaml",
    ".eslintrc.yml",
    ".eslintrc.json",
];
const TAILWIND_CONFIGS: &[&str] = &[
    "tailwind.config.js",
    "tailwind.config.cjs",
    "tailwind.config.mjs",
    "tailwind.config.ts",
];

/// zedex's ESLint settings (`languages/src/eslint.rs`).
const ESLINT_SETTINGS: &str = r#"{
  "validate": "on", "rulesCustomizations": [], "run": "onType", "nodePath": null,
  "workingDirectory": {"mode": "auto"},
  "workspaceFolder": {"uri": "${rootUri}", "name": "${rootName}"},
  "problems": {}, "codeActionOnSave": {"enable": true},
  "codeAction": {"disableRuleComment": {"enable": true, "location": "separateLine"},
                 "showDocumentation": {"enable": true}},
  "experimental": {}, "format": false, "quiet": false, "onIgnoredFiles": "off"
}"#;

/// zedex's TypeScript settings (`languages/src/vtsls.rs`), but for code
/// lenses, which vtsls computes for every function when on, and with the
/// imports of a renamed file updated without asking
/// (`update_imports_on_rename` in lsp.json decides).
const VTSLS_SETTINGS: &str = r#"{
  "typescript": {"suggest": {"completeFunctionCalls": true},
    "updateImportsOnFileMove": {"enabled": "always"},
    "inlayHints": {"parameterNames": {"enabled": "all", "suppressWhenArgumentMatchesName": false},
      "parameterTypes": {"enabled": true}, "variableTypes": {"enabled": true, "suppressWhenTypeMatchesName": false},
      "propertyDeclarationTypes": {"enabled": true}, "functionLikeReturnTypes": {"enabled": true},
      "enumMemberValues": {"enabled": true}},
    "tsserver": {"maxTsServerMemory": 8192}},
  "javascript": {"suggest": {"completeFunctionCalls": true},
    "updateImportsOnFileMove": {"enabled": "always"},
    "inlayHints": {"parameterNames": {"enabled": "all", "suppressWhenArgumentMatchesName": false},
      "parameterTypes": {"enabled": true}, "variableTypes": {"enabled": true, "suppressWhenTypeMatchesName": false},
      "propertyDeclarationTypes": {"enabled": true}, "functionLikeReturnTypes": {"enabled": true},
      "enumMemberValues": {"enabled": true}}},
  "vtsls": {"autoUseWorkspaceTsdk": true,
    "experimental": {"completion": {"enableServerSideFuzzyMatch": true, "entriesLimit": 5000}}}
}"#;
/// zedex's (`languages/src/typescript.rs`). TypeScript 7 no longer has the
/// `tsserver.js` these servers talk to, so the TypeScript 6 installed with
/// them stands in for a project's own version 7.
const TS_OPTIONS: &str = r#"{
  "hostInfo": "NotepadEX", "tsserver": {"path": "${tsserver}", "fallbackPath": "${tsserver}"},
  "preferences": {"includeInlayParameterNameHints": "all",
    "includeInlayParameterNameHintsWhenArgumentMatchesName": true,
    "includeInlayFunctionParameterTypeHints": true, "includeInlayVariableTypeHints": true,
    "includeInlayVariableTypeHintsWhenTypeMatchesName": true,
    "includeInlayPropertyDeclarationTypeHints": true,
    "includeInlayFunctionLikeReturnTypeHints": true, "includeInlayEnumMemberValueHints": true}
}"#;
const GOPLS_OPTIONS: &str = r#"{
  "usePlaceholders": false, "semanticTokens": true, "codelenses": {"test": true},
  "hints": {"assignVariableTypes": true, "compositeLiteralFields": true, "compositeLiteralTypes": true,
    "constantValues": true, "functionTypeParameters": true, "parameterNames": true, "rangeVariableTypes": true}
}"#;
const FORMATTER: &str = r#"{"provideFormatter": true}"#;
/// The files VS Code also checks against a schema of the JSON Schema Store.
const JSON_SETTINGS: &str = r#"{"json": {"validate": {"enable": true}, "format": {"enable": true}, "schemas": [
  {"fileMatch": ["package.json"], "url": "https://www.schemastore.org/package.json"},
  {"fileMatch": ["tsconfig.json", "tsconfig.*.json"], "url": "https://www.schemastore.org/tsconfig.json"},
  {"fileMatch": ["jsconfig.json"], "url": "https://www.schemastore.org/jsconfig.json"},
  {"fileMatch": [".eslintrc.json"], "url": "https://www.schemastore.org/eslintrc.json"},
  {"fileMatch": [".prettierrc", ".prettierrc.json"], "url": "https://www.schemastore.org/prettierrc.json"},
  {"fileMatch": ["composer.json"], "url": "https://getcomposer.org/schema.json"}
]}}"#;
const CSS_SETTINGS: &str = r#"{"css": {"validate": true, "lint": {}}, "less": {"validate": true, "lint": {}},
  "scss": {"validate": true, "lint": {}}}"#;
const YAML_SETTINGS: &str = r#"{"yaml": {"validate": true, "hover": true, "completion": true, "format": {"enable": true},
  "schemaStore": {"enable": true, "url": "https://www.schemastore.org/api/json/catalog.json"}}}"#;
const TAILWIND_SETTINGS: &str = r#"{"tailwindCSS": {"emmetCompletions": true, "validate": true,
  "includeLanguages": {"html": "html", "css": "css", "php": "html", "javascript": "javascript", "typescript": "javascript"}}}"#;
/// Version 2 answers TypeScript questions itself with `hybridMode` off;
/// version 3 leaves them to a second server through the editor.
const VUE_OPTIONS: &str = r#"{"typescript": {"tsdk": "${tsdk}"}, "vue": {"hybridMode": false}}"#;

const ASTRO_OPTIONS: &str = r#"{"typescript": {"tsdk": "${tsdk}"}}"#;

/// The server stops on a document when it gets no settings.
const PRISMA_SETTINGS: &str = r#"{"prisma": {"enableDiagnostics": true}}"#;

macro_rules! download {
    ($repo:literal, $bin:literal, [$(($plat:literal, $asset:literal)),+ $(,)?]) => {
        &Download { repo: $repo, bin: $bin, assets: &[$(($plat, $asset)),+], java: None }
    };
}

#[rustfmt::skip]
pub static SERVERS: &[ServerSpec] = &[
    // ---- zedex built-in adapters ----------------------------------------
    server!("clangd", "clangd", [], ["c", "cpp", "objc"],
        &["compile_commands.json", "compile_flags.txt", ".clangd", "CMakeLists.txt", ".git"],
        GitHub(download!("clangd/clangd", "clangd", [
            ("linux-x64", "clangd-linux-*.zip"), ("macos-x64", "clangd-mac-*.zip"),
            ("macos-arm64", "clangd-mac-*.zip"), ("windows-x64", "clangd-windows-*.zip"),
        ])),
        "Install clangd from LLVM (https://clangd.llvm.org/installation) or your package manager."),
    server!("rust-analyzer", "rust-analyzer", [], ["rust"], &["Cargo.toml", ".git"],
        GitHub(download!("rust-lang/rust-analyzer", "rust-analyzer", [
            ("linux-x64", "rust-analyzer-x86_64-unknown-linux-gnu.gz"),
            ("linux-arm64", "rust-analyzer-aarch64-unknown-linux-gnu.gz"),
            ("macos-x64", "rust-analyzer-x86_64-apple-darwin.gz"),
            ("macos-arm64", "rust-analyzer-aarch64-apple-darwin.gz"),
            ("windows-x64", "rust-analyzer-x86_64-pc-windows-msvc.zip"),
            ("windows-arm64", "rust-analyzer-aarch64-pc-windows-msvc.zip"),
        ])),
        "Run `rustup component add rust-analyzer`."),
    server!("gopls", "gopls", [], ["go"], &["go.work", "go.mod", ".git"],
        Go("golang.org/x/tools/gopls"), "Run `go install golang.org/x/tools/gopls@latest`.",
        { initialization_options: Some(GOPLS_OPTIONS) }),
    server!("basedpyright", "basedpyright-langserver", ["--stdio"], ["python"],
        &["pyproject.toml", "setup.py", "setup.cfg", "requirements.txt", "pyrightconfig.json", ".git"],
        Npm(&["basedpyright"]), "Run `npm install -g basedpyright` or `pip install basedpyright`."),
    server!("pyright", "pyright-langserver", ["--stdio"], ["python"],
        &["pyproject.toml", "setup.py", "setup.cfg", "requirements.txt", "pyrightconfig.json", ".git"],
        Npm(&["pyright"]), "Run `npm install -g pyright`."),
    server!("pylsp", "pylsp", [], ["python"], &["pyproject.toml", "setup.py", ".git"],
        Pip(&["python-lsp-server[all]"]), "Run `pip install 'python-lsp-server[all]'`."),
    server!("vtsls", "vtsls", ["--stdio"], ["javascript.js", "typescript", "javascript"],
        &["tsconfig.json", "jsconfig.json", "package.json", ".git"],
        Npm(&["@vtsls/language-server"]), "Run `npm install -g @vtsls/language-server`.",
        { settings: Some(VTSLS_SETTINGS) }),
    server!("typescript-language-server", "typescript-language-server", ["--stdio"],
        ["javascript.js", "typescript", "javascript"], &["tsconfig.json", "jsconfig.json", "package.json", ".git"],
        Npm(&["typescript-language-server", "typescript@^6"]), "Run `npm install -g typescript-language-server typescript@6`.",
        { initialization_options: Some(TS_OPTIONS) }),
    server!("vscode-css-language-server", "vscode-css-language-server", ["--stdio"], ["css", "scss", "less"], &["package.json", ".git"],
        Npm(&["vscode-langservers-extracted"]), "Run `npm install -g vscode-langservers-extracted`.",
        { initialization_options: Some(FORMATTER), settings: Some(CSS_SETTINGS) }),
    server!("vscode-html-language-server", "vscode-html-language-server", ["--stdio"], ["html", "asp", "jsp"], GIT,
        Npm(&["vscode-langservers-extracted"]), "Run `npm install -g vscode-langservers-extracted`.",
        { initialization_options: Some(FORMATTER) }),
    server!("vscode-json-language-server", "vscode-json-language-server", ["--stdio"], ["json", "json5"], &["package.json", ".git"],
        Npm(&["vscode-langservers-extracted"]), "Run `npm install -g vscode-langservers-extracted`.",
        { initialization_options: Some(FORMATTER), settings: Some(JSON_SETTINGS) }),
    server!("yaml-language-server", "yaml-language-server", ["--stdio"], ["yaml"], GIT,
        Npm(&["yaml-language-server"]), "Run `npm install -g yaml-language-server`.",
        { settings: Some(YAML_SETTINGS) }),
    server!("bash-language-server", "bash-language-server", ["start"], ["bash"], GIT,
        Npm(&["bash-language-server"]), "Run `npm install -g bash-language-server`."),
    // ---- zedex language extensions --------------------------------------
    server!("jdtls", "jdtls", [], ["java"], &["pom.xml", "build.gradle", "build.gradle.kts", "settings.gradle", ".git"],
        Url(&Download { repo: "", java: Some((25, u32::MAX)), bin: "org.eclipse.equinox.launcher_*.jar", assets: &[
            ("any", "https://download.eclipse.org/jdtls/milestones/"),
        ]}),
        "Install Eclipse JDT LS (https://github.com/eclipse-jdtls/eclipse.jdt.ls) as `jdtls` on PATH; it needs Java 25 or newer."),
    server!("phpactor", "phpactor", ["language-server"], ["php"], &["composer.json", ".git"],
        Manual, "Install phpactor (https://phpactor.readthedocs.io/en/master/usage/standalone.html)."),
    server!("intelephense", "intelephense", ["--stdio"], ["php"], &["composer.json", ".git"],
        Npm(&["intelephense"]), "Run `npm install -g intelephense`.",
        { initialization_options: Some(r#"{"storagePath": "${dataDir}"}"#) }),
    server!("ruby-lsp", "ruby-lsp", [], ["ruby"], &["Gemfile", ".git"],
        Gem("ruby-lsp"), "Run `gem install ruby-lsp`."),
    server!("solargraph", "solargraph", ["stdio"], ["ruby"], &["Gemfile", ".git"],
        Gem("solargraph"), "Run `gem install solargraph`."),
    server!("sourcekit-lsp", "sourcekit-lsp", [], ["swift"], &["Package.swift", ".git"],
        Manual, "sourcekit-lsp ships with the Swift toolchain (https://www.swift.org/install/)."),
    server!("lua-language-server", "lua-language-server", [], ["lua"], &[".luarc.json", ".luarc.jsonc", ".git"],
        GitHub(download!("LuaLS/lua-language-server", "lua-language-server", [
            ("linux-x64", "lua-language-server-*-linux-x64.tar.gz"),
            ("linux-arm64", "lua-language-server-*-linux-arm64.tar.gz"),
            ("macos-x64", "lua-language-server-*-darwin-x64.tar.gz"),
            ("macos-arm64", "lua-language-server-*-darwin-arm64.tar.gz"),
            ("windows-x64", "lua-language-server-*-win32-x64.zip"),
        ])),
        "Install LuaLS (https://luals.github.io/#install)."),
    server!("haskell-language-server", "haskell-language-server-wrapper", ["--lsp"], ["haskell"],
        &["stack.yaml", "cabal.project", "package.yaml", "hie.yaml", ".git"],
        Manual, "Install HLS with ghcup: `ghcup install hls`."),
    server!("elp", "elp", ["server"], ["erlang"], &["rebar.config", "erlang.mk", ".git"],
        GitHub(download!("WhatsApp/erlang-language-platform", "elp", [
            ("linux-x64", "elp-linux-x86_64-unknown-linux-gnu-otp-*.tar.gz"),
            ("linux-arm64", "elp-linux-aarch64-unknown-linux-gnu-otp-*.tar.gz"),
            ("macos-x64", "elp-macos-x86_64-apple-darwin-otp-*.tar.gz"),
            ("macos-arm64", "elp-macos-aarch64-apple-darwin-otp-*.tar.gz"),
            ("windows-x64", "elp-windows-x86_64-pc-windows-msvc-otp-*.tar.gz"),
        ])), "Install the Erlang Language Platform (https://whatsapp.github.io/erlang-language-platform/)."),
    server!("erlang_ls", "erlang_ls", [], ["erlang"], &["rebar.config", "erlang.mk", ".git"],
        Manual, "Install erlang_ls (https://erlang-ls.github.io/)."),
    server!("ocamllsp", "ocamllsp", [], ["caml"], &["dune-project", "dune-workspace", ".git"],
        Manual, "Run `opam install ocaml-lsp-server`."),
    server!("nimlangserver", "nimlangserver", [], ["nim"], &["*.nimble", ".git"],
        GitHub(download!("nim-lang/langserver", "nimlangserver", [
            ("linux-x64", "nimlangserver-*-linux-amd64.tar.gz"), ("linux-arm64", "nimlangserver-*-linux-arm64.tar.gz"),
            ("macos-x64", "nimlangserver-*-macos-amd64.zip"), ("macos-arm64", "nimlangserver-*-macos-arm64.zip"),
            ("windows-x64", "nimlangserver-*-windows-amd64.zip"),
        ])), "Run `nimble install nimlangserver`."),
    server!("taplo", "taplo", ["lsp", "stdio"], ["toml"], GIT,
        GitHub(download!("tamasfe/taplo", "taplo", [
            ("linux-x64", "taplo-linux-x86_64.gz"), ("linux-arm64", "taplo-linux-aarch64.gz"),
            ("macos-x64", "taplo-darwin-x86_64.gz"), ("macos-arm64", "taplo-darwin-aarch64.gz"),
            ("windows-x64", "taplo-windows-x86_64.zip"),
        ])),
        "Run `cargo install --locked taplo-cli` or `npm install -g @taplo/cli`."),
    server!("tombi", "tombi", ["lsp"], ["toml"], GIT,
        Npm(&["tombi"]), "Run `npm install -g tombi`."),
    server!("lemminx", "lemminx", [], ["xml"], GIT,
        GitHub(download!("redhat-developer/vscode-xml", "lemminx*", [
            ("linux-x64", "lemminx-linux.zip"), ("macos-x64", "lemminx-osx-x86_64.zip"),
            ("macos-arm64", "lemminx-osx-aarch_64.zip"), ("windows-x64", "lemminx-win32.zip"),
        ])),
        "Download LemMinX (https://github.com/eclipse/lemminx/releases) as `lemminx` on PATH."),
    server!("texlab", "texlab", [], ["latex", "tex"], &[".latexmkrc", "Tectonic.toml", ".git"],
        GitHub(download!("latex-lsp/texlab", "texlab", [
            ("linux-x64", "texlab-x86_64-linux.tar.gz"), ("linux-arm64", "texlab-aarch64-linux.tar.gz"),
            ("macos-x64", "texlab-x86_64-macos.tar.gz"), ("macos-arm64", "texlab-aarch64-macos.tar.gz"),
            ("windows-x64", "texlab-x86_64-windows.zip"), ("windows-arm64", "texlab-aarch64-windows.zip"),
        ])),
        "Run `cargo install --locked texlab`."),
    server!("r-languageserver", "R", ["--slave", "-e", "languageserver::run()"], ["r"], &["DESCRIPTION", ".Rproj.user", ".git"],
        Manual, "In R run `install.packages(\"languageserver\")`."),
    server!("powershell-editor-services", "powershell-editor-services",
        ["-Stdio", "-HostName", "NotepadEX", "-HostProfileId", "NotepadEX", "-HostVersion", "1.0.0",
         "-BundledModulesPath", "${serverDir}", "-LogPath", "${dataDir}", "-LogLevel", "Warning",
         "-SessionDetailsPath", "${dataDir}/session.json"],
        ["powershell"], GIT,
        GitHub(download!("PowerShell/PowerShellEditorServices", "Start-EditorServices.ps1",
            [("any", "PowerShellEditorServices.zip")])),
        "Install PowerShell Editor Services (https://github.com/PowerShell/PowerShellEditorServices) and set its start command in lsp.json."),
    ServerSpec {
        id: "godot",
        command: "",
        args: &[],
        languages: &["gdscript"],
        root_markers: &["project.godot", ".git"],
        install: Manual,
        hint: "Open the project in the Godot editor: it serves GDScript on port 6005.",
        tcp_port: Some(6005),
        addon: false,
        requires_marker: false,
        initialization_options: None,
        settings: None,
    },
    // ---- other languages Notepad++ supports -----------------------------
    server!("csharp-ls", "csharp-ls", [], ["cs"], &["*.sln", "*.csproj", ".git"],
        Dotnet("csharp-ls"), "It needs the .NET SDK: run `dotnet tool install --global csharp-ls`."),
    server!("perlnavigator", "perlnavigator", ["--stdio"], ["perl"], GIT,
        Npm(&["perlnavigator-server"]), "Run `npm install -g perlnavigator-server`."),
    server!("fortls", "fortls", [], ["fortran", "fortran77"], &[".fortls", ".git"],
        Pip(&["fortls"]), "Run `pip install fortls`."),
    server!("serve-d", "serve-d", [], ["d"], &["dub.json", "dub.sdl", ".git"],
        GitHub(download!("Pure-D/serve-d", "serve-d", [
            ("linux-x64", "serve-d_*-linux-x86_64.tar.xz"), ("macos-x64", "serve-d_*-osx-x86_64.tar.xz"),
            ("macos-arm64", "serve-d_*-osx-*.tar.xz"), ("windows-x64", "serve-d_*-windows-x86_64.zip"),
        ])),
        "Install serve-d (https://github.com/Pure-D/serve-d)."),
    server!("sqls", "sqls", [], ["sql", "mssql"], GIT,
        Go("github.com/sqls-server/sqls"), "Run `go install github.com/sqls-server/sqls@latest`."),
    // Neither works with the version 2 of pygls that pip would pick, and
    // autotools-language-server 0.1 no longer reads makefiles.
    server!("neocmakelsp", "neocmakelsp", ["stdio"], ["cmake"], &["CMakeLists.txt", ".git"],
        GitHub(download!("neocmakelsp/neocmakelsp", "neocmakelsp", [
            ("linux-x64", "neocmakelsp-x86_64-unknown-linux-gnu.tar.gz"),
            ("linux-arm64", "neocmakelsp-aarch64-unknown-linux-gnu.tar.gz"),
            ("macos-x64", "neocmakelsp-universal-apple-darwin.tar.gz"),
            ("macos-arm64", "neocmakelsp-universal-apple-darwin.tar.gz"),
            ("windows-x64", "neocmakelsp-x86_64-pc-windows-msvc.zip"),
            ("windows-arm64", "neocmakelsp-aarch64-pc-windows-msvc.zip"),
        ])),
        "Install neocmakelsp (https://github.com/neocmakelsp/neocmakelsp)."),
    server!("cmake-language-server", "cmake-language-server", [], ["cmake"], &["CMakeLists.txt", ".git"],
        Manual, "Run `pip install cmake-language-server 'pygls<2'` with Python 3.13 or older."),
    server!("autotools-language-server", "autotools-language-server", [], ["makefile"], GIT,
        Pip(&["autotools-language-server<0.1", "lsp-tree-sitter<0.1", "tree-sitter<0.26", "pygls<2"]),
        "Run `pip install 'autotools-language-server<0.1' 'lsp-tree-sitter<0.1' 'tree-sitter<0.26' 'pygls<2'`."),
    server!("asm-lsp", "asm-lsp", [], ["asm", "mmixal"], &[".asm-lsp.toml", ".git"],
        Cargo("asm-lsp"), "Run `cargo install --locked asm-lsp`."),
    server!("vhdl_ls", "vhdl_ls", [], ["vhdl"], &["vhdl_ls.toml", ".git"],
        GitHub(download!("VHDL-LS/rust_hdl", "vhdl_ls", [
            ("linux-x64", "vhdl_ls-x86_64-unknown-linux-gnu.zip"),
            ("macos-arm64", "vhdl_ls-aarch64-apple-darwin.zip"),
            ("windows-x64", "vhdl_ls-x86_64-pc-windows-msvc.zip"),
        ])),
        "Run `cargo install --locked vhdl_ls`."),
    server!("verible", "verible-verilog-ls", [], ["verilog"], &["verible_filelist", ".git"],
        GitHub(download!("chipsalliance/verible", "verible-verilog-ls", [
            ("linux-x64", "verible-*-linux-static-x86_64.tar.gz"),
            ("linux-arm64", "verible-*-linux-static-arm64.tar.gz"),
            ("macos-x64", "verible-*-macOS.tar.gz"), ("macos-arm64", "verible-*-macOS.tar.gz"),
            ("windows-x64", "verible-*-win64.zip"),
        ])),
        "Install Verible (https://github.com/chipsalliance/verible/releases)."),
    server!("ada_language_server", "ada_language_server", [], ["ada"], &["alire.toml", "*.gpr", ".git"],
        GitHub(download!("AdaCore/ada_language_server", "ada_language_server", [
            ("linux-x64", "als-*-linux-x64.tar.gz"), ("linux-arm64", "als-*-linux-arm64.tar.gz"),
            ("macos-x64", "als-*-darwin-x64.tar.gz"), ("macos-arm64", "als-*-darwin-arm64.tar.gz"),
            ("windows-x64", "als-*-win32-x64.tar.gz"),
        ])), "Install the Ada Language Server (https://github.com/AdaCore/ada_language_server)."),
    server!("pasls", "pasls", [], ["pascal"], &["*.lpi", ".git"],
        Manual, "Install pascal-language-server (https://github.com/genericptr/pascal-language-server) and set FPCDIR to the Free Pascal sources."),
    server!("matlab-language-server", "matlab-language-server", ["--stdio"], ["matlab"], GIT,
        Manual, "Install the MATLAB language server (https://github.com/mathworks/MATLAB-language-server)."),
    server!("coffeesense", "coffeesense-language-server", ["--stdio"], ["coffeescript"], &["package.json", ".git"],
        Npm(&["coffeesense-language-server"]), "Run `npm install -g coffeesense-language-server`."),
    server!("raku-navigator", "raku-navigator", ["--stdio"], ["raku"], GIT,
        Manual, "Install RakuNavigator (https://github.com/bscan/RakuNavigator)."),
    server!("forth-lsp", "forth-lsp", [], ["forth"], GIT,
        Cargo("forth-lsp"), "Run `cargo install --locked forth-lsp`."),
    server!("racket-langserver", "racket", ["-l", "racket-langserver"], ["scheme", "lisp"], GIT,
        Manual, "Run `raco pkg install racket-langserver`."),
    server!("cobol-lsp", "cobol-language-support", [], ["cobol"], GIT,
        Manual, "Install the Eclipse Che4z COBOL language server and set its start command in lsp.json."),
    // ---- languages without a server anywhere: NotepadEX's own engine --
    server!("built-in", "", [],
        ["actionscript", "asn1", "autoit", "avs", "baanc", "batch", "blitzbasic", "csound", "diff",
         "errorlist", "escript", "escseq", "fcST", "freebasic", "gui4cli", "hollywood", "ihex", "ini",
         "inno", "kix", "nncrontab", "nsis", "oscript", "postscript", "props", "purebasic", "rc",
         "rebol", "registry", "sas", "smalltalk", "spice", "srec", "tcl", "tehex", "txt2tags", "vb",
         "visualprolog"],
        GIT, BuiltIn, "It is part of NotepadEX."),
    // ---- add-ons: run beside the main server, as zedex runs them ------
    ServerSpec {
        addon: true,
        requires_marker: true,
        settings: Some(ESLINT_SETTINGS),
        ..server!("eslint", "vscode-eslint-language-server", ["--stdio"],
            ["javascript.js", "javascript", "typescript"], ESLINT_CONFIGS,
            Npm(&["vscode-langservers-extracted"]), "Run `npm install -g vscode-langservers-extracted`.")
    },
    ServerSpec {
        addon: true,
        requires_marker: true,
        settings: Some(TAILWIND_SETTINGS),
        ..server!("tailwindcss-language-server", "tailwindcss-language-server", ["--stdio"],
            ["html", "css", "javascript.js", "javascript", "typescript", "php"], TAILWIND_CONFIGS,
            Npm(&["@tailwindcss/language-server"]), "Run `npm install -g @tailwindcss/language-server`.")
    },
    ServerSpec {
        addon: true,
        ..server!("ruff", "ruff", ["server"], ["python"],
            &["pyproject.toml", "ruff.toml", ".ruff.toml", ".git"],
            GitHub(download!("astral-sh/ruff", "ruff", [
                ("linux-x64", "ruff-x86_64-unknown-linux-gnu.tar.gz"),
                ("linux-arm64", "ruff-aarch64-unknown-linux-gnu.tar.gz"),
                ("macos-x64", "ruff-x86_64-apple-darwin.tar.gz"),
                ("macos-arm64", "ruff-aarch64-apple-darwin.tar.gz"),
                ("windows-x64", "ruff-x86_64-pc-windows-msvc.zip"),
                ("windows-arm64", "ruff-aarch64-pc-windows-msvc.zip"),
            ])),
            "Run `pip install ruff`.")
    },
    ServerSpec {
        addon: true,
        requires_marker: true,
        ..server!("biome", "biome", ["lsp-proxy"], ["javascript.js", "javascript", "typescript", "json", "css"],
            &["biome.json", "biome.jsonc"],
            GitHub(download!("biomejs/biome", "biome*", [
                ("linux-x64", "biome-linux-x64"), ("linux-arm64", "biome-linux-arm64"),
                ("macos-x64", "biome-darwin-x64"), ("macos-arm64", "biome-darwin-arm64"),
                ("windows-x64", "biome-win32-x64.exe"), ("windows-arm64", "biome-win32-arm64.exe"),
            ])),
            "Run `npm install -g @biomejs/biome`.")
    },
    // ---- languages beyond Notepad++, with the server ids that zedex
    // ---- extensions use
    server!("zls", "zls", [], ["zig"], &["build.zig", "build.zig.zon", ".git"],
        GitHub(download!("zigtools/zls", "zls", [
            ("linux-x64", "zls-x86_64-linux.tar.xz"), ("linux-arm64", "zls-aarch64-linux.tar.xz"),
            ("macos-x64", "zls-x86_64-macos.tar.xz"), ("macos-arm64", "zls-aarch64-macos.tar.xz"),
            ("windows-x64", "zls-x86_64-windows.zip"),
        ])),
        "Install ZLS (https://github.com/zigtools/zls)."),
    server!("tinymist", "tinymist", [], ["typst"], &["typst.toml", ".git"],
        GitHub(download!("Myriad-Dreamin/tinymist", "tinymist*", [
            ("linux-x64", "tinymist-linux-x64"), ("linux-arm64", "tinymist-linux-arm64"),
            ("macos-x64", "tinymist-darwin-x64"), ("macos-arm64", "tinymist-darwin-arm64"),
            ("windows-x64", "tinymist-win32-x64.exe"),
        ])),
        "Install Tinymist (https://github.com/Myriad-Dreamin/tinymist)."),
    ServerSpec {
        // most Markdown is no wiki: only where its settings are
        requires_marker: true,
        ..server!("marksman", "marksman", ["server"], ["markdown"], &[".marksman.toml"],
            GitHub(download!("artempyanykh/marksman", "marksman*", [
                ("linux-x64", "marksman-linux-x64"), ("linux-arm64", "marksman-linux-arm64"),
                ("macos-x64", "marksman-macos"), ("macos-arm64", "marksman-macos"),
                ("windows-x64", "marksman.exe"),
            ])),
            "Install Marksman (https://github.com/artempyanykh/marksman).")
    },
    server!("clojure-lsp", "clojure-lsp", [], ["clojure"], &["deps.edn", "project.clj", "bb.edn", ".git"],
        GitHub(download!("clojure-lsp/clojure-lsp", "clojure-lsp", [
            ("linux-x64", "clojure-lsp-native-linux-amd64.zip"),
            ("linux-arm64", "clojure-lsp-native-linux-aarch64.zip"),
            ("macos-x64", "clojure-lsp-native-macos-amd64.zip"),
            ("macos-arm64", "clojure-lsp-native-macos-aarch64.zip"),
            ("windows-x64", "clojure-lsp-native-windows-amd64.zip"),
        ])),
        "Install clojure-lsp (https://clojure-lsp.io/installation/)."),
    server!("gleam", "gleam", ["lsp"], ["gleam"], &["gleam.toml", ".git"],
        GitHub(download!("gleam-lang/gleam", "gleam", [
            ("linux-x64", "gleam-v*-x86_64-unknown-linux-musl.tar.gz"),
            ("linux-arm64", "gleam-v*-aarch64-unknown-linux-musl.tar.gz"),
            ("macos-x64", "gleam-v*-x86_64-apple-darwin.tar.gz"),
            ("macos-arm64", "gleam-v*-aarch64-apple-darwin.tar.gz"),
            ("windows-x64", "gleam-v*-x86_64-pc-windows-msvc.zip"),
        ])),
        "Install Gleam (https://gleam.run/getting-started/installing/)."),
    server!("kotlin-language-server", "kotlin-language-server", [], ["kotlin"],
        &["settings.gradle.kts", "settings.gradle", "build.gradle.kts", "pom.xml", ".git"],
        GitHub(&Download { repo: "fwcd/kotlin-language-server", java: Some((17, 21)), bin: "kotlin-language-server",
            assets: &[("any", "server.zip")] }),
        "Install the Kotlin language server (https://github.com/fwcd/kotlin-language-server); it needs Java 17 to 21."),
    server!("nil", "nil", [], ["nix"], &["flake.nix", ".git"],
        Nix("nixpkgs#nil"), "Install nil (https://github.com/oxalica/nil), for example with `nix profile install nixpkgs#nil`."),
    server!("dockerfile-language-server", "docker-langserver", ["--stdio"], ["dockerfile"], GIT,
        Npm(&["dockerfile-language-server-nodejs"]), "Run `npm install -g dockerfile-language-server-nodejs`."),
    server!("svelte-language-server", "svelteserver", ["--stdio"], ["svelte"], &["svelte.config.js", "package.json", ".git"],
        Npm(&["svelte-language-server", "typescript@^6"]), "Run `npm install -g svelte-language-server`."),
    server!("vue-language-server", "vue-language-server", ["--stdio"], ["vue"], &["package.json", ".git"],
        Npm(&["@vue/language-server@^2", "typescript@^5"]), "Run `npm install -g @vue/language-server@2 typescript@5`.",
        { initialization_options: Some(VUE_OPTIONS) }),
    server!("prisma-language-server", "prisma-language-server", ["--stdio"], ["prisma"], &["package.json", ".git"],
        Npm(&["@prisma/language-server"]), "Run `npm install -g @prisma/language-server`.",
        { settings: Some(PRISMA_SETTINGS) }),
    server!("elm-language-server", "elm-language-server", ["--stdio"], ["elm"], &["elm.json", ".git"],
        Npm(&["@elm-tooling/elm-language-server", "elm@0.19.1-6", "elm-test", "elm-format"]), "Run `npm install -g @elm-tooling/elm-language-server`."),
    server!("graphql", "graphql-lsp", ["server", "-m", "stream"], ["graphql"],
        &[".graphqlrc", ".graphqlrc.yml", ".graphqlrc.json", "graphql.config.js", "package.json", ".git"],
        Npm(&["graphql-language-service-cli"]), "Run `npm install -g graphql-language-service-cli`."),
    server!("terraform-ls", "terraform-ls", ["serve"], ["terraform"], &[".terraform", ".git"],
        Url(download!("hashicorp/terraform-ls", "terraform-ls", [
            ("linux-x64", "https://releases.hashicorp.com/terraform-ls/${version}/terraform-ls_${version}_linux_amd64.zip"),
            ("linux-arm64", "https://releases.hashicorp.com/terraform-ls/${version}/terraform-ls_${version}_linux_arm64.zip"),
            ("macos-x64", "https://releases.hashicorp.com/terraform-ls/${version}/terraform-ls_${version}_darwin_amd64.zip"),
            ("macos-arm64", "https://releases.hashicorp.com/terraform-ls/${version}/terraform-ls_${version}_darwin_arm64.zip"),
            ("windows-x64", "https://releases.hashicorp.com/terraform-ls/${version}/terraform-ls_${version}_windows_amd64.zip"),
            ("windows-arm64", "https://releases.hashicorp.com/terraform-ls/${version}/terraform-ls_${version}_windows_arm64.zip"),
        ])), "Install terraform-ls (https://github.com/hashicorp/terraform-ls)."),
    server!("dart", "dart", ["language-server", "--protocol=lsp"], ["dart"], &["pubspec.yaml", ".git"],
        Manual, "The Dart language server comes with the Dart SDK (https://dart.dev/get-dart)."),
    server!("elixir-ls", "elixir-ls", [], ["elixir"], &["mix.exs", ".git"],
        GitHub(download!("elixir-lsp/elixir-ls", "language_server.${script}", [("any", "elixir-ls-v*.zip")])),
        "Install ElixirLS (https://github.com/elixir-lsp/elixir-ls)."),
    server!("astro-ls", "astro-ls", ["--stdio"], ["astro"], &["astro.config.mjs", "astro.config.ts", "package.json", ".git"],
        Npm(&["@astrojs/language-server", "typescript@^5"]), "Run `npm install -g @astrojs/language-server typescript@5`.",
        { initialization_options: Some(ASTRO_OPTIONS) }),
    server!("solidity-language-server", "nomicfoundation-solidity-language-server", ["--stdio"], ["solidity"],
        &["hardhat.config.ts", "hardhat.config.js", "foundry.toml", "package.json", ".git"],
        Npm(&["@nomicfoundation/solidity-language-server"]), "Run `npm install -g @nomicfoundation/solidity-language-server`."),
    server!("fish-lsp", "fish-lsp", ["start"], ["fish"], &["config.fish", ".git"],
        Npm(&["fish-lsp"]), "Run `npm install -g fish-lsp`."),
    server!("protols", "protols", [], ["proto"], &["protols.toml", ".git"],
        Cargo("protols"), "Run `cargo install protols`."),
    server!("fsautocomplete", "fsautocomplete", ["--adaptive-lsp-server-enabled"], ["fsharp"], &["*.sln", "*.fsproj", ".git"],
        Dotnet("fsautocomplete"), "Run `dotnet tool install -g fsautocomplete`."),
    server!("esbonio", "esbonio", [], ["rst"], &["conf.py", "pyproject.toml", ".git"],
        Pip(&["esbonio"]), "Run `pip install esbonio`."),
    server!("metals", "metals", [], ["scala"], &["build.sbt", "build.sc", "project.scala", ".git"],
        Manual, "Run `cs install metals` (https://scalameta.org/metals/)."),
    server!("julia-language-server", "julia", ["--startup-file=no", "-e", "using LanguageServer; runserver()"], ["julia"], &["Project.toml", ".git"],
        Manual, "In Julia run `using Pkg; Pkg.add(\"LanguageServer\")`."),
    server!("groovy-language-server", "groovy-language-server", [], ["groovy"], &["build.gradle", "pom.xml", ".git"],
        Manual, "Install groovy-language-server (https://github.com/GroovyLanguageServer/groovy-language-server)."),
    server!("wgsl-analyzer", "wgsl-analyzer", [], ["wgsl"], GIT,
        Manual, "Install wgsl-analyzer (https://github.com/wgsl-analyzer/wgsl-analyzer)."),
    server!("glsl_analyzer", "glsl_analyzer", [], ["glsl"], GIT,
        Manual, "Install glsl_analyzer (https://github.com/nolanderc/glsl_analyzer)."),
    server!("ols", "ols", [], ["odin"], &["ols.json", ".git"],
        Manual, "Install ols (https://github.com/DanielGavin/ols)."),
    server!("starpls", "starpls", ["server"], ["starlark"], &["MODULE.bazel", "WORKSPACE", ".git"],
        Manual, "Install starpls (https://github.com/withered-magic/starpls)."),
    server!("bicep-langserver", "bicep-langserver", ["--stdio"], ["bicep"], &["bicepconfig.json", ".git"],
        Manual, "Install the Bicep language server (https://github.com/Azure/bicep)."),
];

/// The debug adapters the Test Explorer downloads, by the name of their
/// folder.
pub static DEBUGGERS: &[(&str, Download)] = &[
    (
        "js-debug",
        Download {
            repo: "microsoft/vscode-js-debug",
            assets: &[("any", "js-debug-dap-v*.tar.gz")],
            bin: "dapDebugServer.js",
            java: None,
        },
    ),
    (
        "codelldb",
        Download {
            repo: "vadimcn/codelldb",
            assets: &[
                ("linux-x64", "codelldb-linux-x64.vsix"),
                ("linux-arm64", "codelldb-linux-arm64.vsix"),
                ("macos-x64", "codelldb-darwin-x64.vsix"),
                ("macos-arm64", "codelldb-darwin-arm64.vsix"),
                ("windows-x64", "codelldb-win32-x64.vsix"),
            ],
            bin: "codelldb",
            java: None,
        },
    ),
    // its releases have no build for macOS
    (
        "netcoredbg",
        Download {
            repo: "Samsung/netcoredbg",
            assets: &[
                ("linux-x64", "netcoredbg-linux-amd64.tar.gz"),
                ("linux-arm64", "netcoredbg-linux-arm64.tar.gz"),
                ("windows-x64", "netcoredbg-win64.zip"),
            ],
            bin: "netcoredbg",
            java: None,
        },
    ),
    (
        "php-debug",
        Download {
            repo: "xdebug/vscode-php-debug",
            assets: &[("any", "php-debug-*.vsix")],
            bin: "phpDebug.js",
            java: None,
        },
    ),
];

/// Prettier, installed as zedex installs its npm servers.
pub static PRETTIER: ServerSpec = ServerSpec {
    id: "prettier",
    command: "prettier",
    args: &[],
    languages: &[],
    root_markers: &[],
    install: Install::Npm(&["prettier"]),
    hint: "Install Prettier with `npm install -g prettier`.",
    tcp_port: None,
    addon: false,
    requires_marker: false,
    initialization_options: None,
    settings: None,
};

pub fn debugger(id: &str) -> Option<&'static Download> {
    DEBUGGERS.iter().find(|(d, _)| *d == id).map(|(_, d)| d)
}

/// The servers that the web app runs, and the script of each: a web worker,
/// `lsp/<script>.js` beside the app, built from `web/src/<script>.mjs`.
pub static WEB_WORKERS: &[(&str, &str)] = &[
    ("typescript-language-server", "typescript"),
    ("vscode-json-language-server", "json"),
    ("vscode-css-language-server", "css"),
    ("vscode-html-language-server", "html"),
    ("nex-toml", "toml"),
    ("yaml-language-server", "yaml"),
    ("basedpyright", "python"),
    ("ruff", "ruff"),
    ("bash-language-server", "bash"),
    ("dockerfile-language-server", "dockerfile"),
    ("graphql", "graphql"),
    ("prisma-language-server", "prisma"),
    ("elm-language-server", "elm"),
    ("vue-language-server", "vue"),
    ("svelte-language-server", "svelte"),
    ("astro-ls", "astro"),
    ("nex-markdown", "markdown"),
    ("nex-xml", "xml"),
    ("nex-syntax", "syntax"),
    ("nex-code", "code"),
];

/// The script of server `id` in the web app, if it runs there.
pub fn web_worker(id: &str) -> Option<&'static str> {
    WEB_WORKERS.iter().find(|w| w.0 == id).map(|w| w.1)
}

const TOML_SETTINGS: &str = r#"{"toml": {"schemas": [
  {"fileMatch": ["Cargo.toml"], "url": "https://www.schemastore.org/cargo.json"},
  {"fileMatch": ["pyproject.toml"], "url": "https://www.schemastore.org/pyproject.json"},
  {"fileMatch": ["rustfmt.toml", ".rustfmt.toml"], "url": "https://www.schemastore.org/rustfmt.json"},
  {"fileMatch": ["ruff.toml", ".ruff.toml"], "url": "https://www.schemastore.org/ruff.json"},
  {"fileMatch": ["netlify.toml"], "url": "https://www.schemastore.org/netlify.json"}
]}}"#;

/// The settings of a server in the web app, where they are not
/// [`ServerSpec::settings`].
static WEB_SETTINGS: &[(&str, &str)] = &[
    // the packages installed on the computer are not there to be imported,
    // and without their types the recommended checks complain about each use
    (
        "basedpyright",
        r#"{"basedpyright": {"analysis": {"typeCheckingMode": "standard", "diagnosticSeverityOverrides":
          {"reportMissingImports": "none", "reportMissingModuleSource": "none"}}}}"#,
    ),
];

/// The settings that `spec` starts with, where NotepadEX runs now.
pub fn settings(spec: &ServerSpec) -> Option<&'static str> {
    if cfg!(target_arch = "wasm32") {
        if let Some((_, json)) = WEB_SETTINGS.iter().find(|(id, _)| *id == spec.id) {
            return Some(json);
        }
    }
    spec.settings
}

/// Servers that only the web app has, in place of programs that a browser
/// cannot run. For TOML, Markdown and XML they do what those do; `nex-code`
/// knows where things are defined by their names, and no types.
#[rustfmt::skip]
static WEB_ONLY: &[ServerSpec] = &[
    server!("nex-toml", "", [], ["toml"], GIT, Manual, "Part of the web app.",
        { settings: Some(TOML_SETTINGS) }),
    server!("nex-markdown", "", [], ["markdown"], GIT, Manual, "Part of the web app."),
    server!("nex-xml", "", [], ["xml"], GIT, Manual, "Part of the web app."),
    ServerSpec {
        // the languages' own parsers, for mistakes
        addon: true,
        ..server!("nex-syntax", "", [], ["php", "ruby", "lua", "go"], GIT, Manual, "Part of the web app.")
    },
    server!("nex-code", "", [],
        ["c", "cpp", "objc", "cs", "java", "go", "rust", "kotlin", "scala", "swift", "php", "ruby", "lua", "dart",
         "elixir", "solidity", "r", "terraform", "zig", "bicep", "groovy", "haskell", "odin", "powershell",
         "starlark", "sql", "mssql", "perl", "raku", "erlang", "caml", "fsharp", "nim", "latex", "tex", "gdscript",
         "fortran", "fortran77", "d", "cmake", "makefile", "asm", "mmixal", "vhdl", "verilog", "ada", "pascal",
         "matlab", "coffeescript", "forth", "scheme", "lisp", "clojure", "cobol", "typst", "gleam", "nix", "fish",
         "proto", "rst", "julia", "glsl", "wgsl"],
        GIT, Manual, "Part of the web app."),
];

fn known() -> impl Iterator<Item = &'static ServerSpec> {
    let web: &[ServerSpec] = if cfg!(target_arch = "wasm32") {
        WEB_ONLY
    } else {
        &[]
    };
    SERVERS.iter().chain(web)
}

/// The servers `language` (a `nex_core::lang` name) can use, best first.
pub fn for_language(language: &str) -> impl Iterator<Item = &'static ServerSpec> + '_ {
    known().filter(move |s| s.languages.contains(&language))
}

/// The language whose servers a file uses: Notepad++ opens Vue components
/// as JavaScript, whose servers cannot read them.
pub fn server_language(language: &'static str, path: &std::path::Path) -> &'static str {
    match (language, path.extension().and_then(|e| e.to_str())) {
        ("javascript.js", Some(e)) if e.eq_ignore_ascii_case("vue") => "vue",
        _ => language,
    }
}

/// The current id of a server that an older lsp.json may name differently.
pub fn current_id(id: &str) -> &str {
    match id {
        "omnisharp" => "csharp-ls",
        _ => id,
    }
}

/// The current name of a language that an older lsp.json names as one of a
/// zedex extension (`ext:kotlin`).
pub fn current_language(name: &str) -> &str {
    name.strip_prefix("ext:")
        .and_then(nex_core::lang::by_zed_name)
        .map_or(name, |l| l.name)
}

pub fn by_id(id: &str) -> Option<&'static ServerSpec> {
    let id = current_id(id);
    known().find(|s| s.id == id)
}

/// The `languageId` of a document: the language's own, refined by the
/// file extension where servers tell variants apart.
pub fn language_id(language: &nex_core::Language, path: Option<&std::path::Path>) -> &'static str {
    let ext = path
        .and_then(|p| p.extension())
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match (language.name, ext.as_str()) {
        ("typescript", "tsx") => "typescriptreact",
        ("javascript.js", "jsx") => "javascriptreact",
        ("javascript.js", "vue") => "vue",
        ("cpp", "c") => "c",
        ("css", "scss") => "scss",
        ("css", "less") => "less",
        ("json", "jsonc") => "jsonc",
        ("json", _) if comments_allowed(path) => "jsonc",
        _ => language.lsp_id,
    }
}

/// JSON files whose programs allow comments in them, as VS Code opens them.
fn comments_allowed(path: Option<&std::path::Path>) -> bool {
    let name = path
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    matches!(
        name,
        "jsconfig.json"
            | ".eslintrc.json"
            | "devcontainer.json"
            // NotepadEX's own and Zed's
            | "settings.json"
            | "tasks.json"
    ) || (name.starts_with("tsconfig") && name.ends_with(".json"))
        || path
            .and_then(|p| p.parent())
            .is_some_and(|d| d.ends_with(".vscode"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nex_core::lang::LANGUAGES;

    #[test]
    fn servers_limited_without_an_administrator_are_known() {
        for id in nex_fence::WITHOUT_ACCOUNT {
            assert!(SERVERS.iter().any(|s| s.id == *id), "{id}");
        }
    }

    #[test]
    fn web_workers_are_known_servers() {
        for (id, script) in WEB_WORKERS {
            assert!(SERVERS.iter().chain(WEB_ONLY).any(|s| s.id == *id), "{id}");
            let source = format!("{}/web/src/{script}.mjs", env!("CARGO_MANIFEST_DIR"));
            assert!(std::path::Path::new(&source).is_file(), "{source}");
        }
        let settings: serde_json::Value = serde_json::from_str(TOML_SETTINGS).unwrap();
        assert!(settings["toml"]["schemas"].is_array());
        for (id, json) in WEB_SETTINGS {
            assert!(web_worker(id).is_some(), "{id}");
            serde_json::from_str::<serde_json::Value>(json).unwrap_or_else(|e| panic!("{id}: {e}"));
        }
    }

    #[test]
    fn the_web_app_has_a_server_for_every_language() {
        let web = || {
            let all = SERVERS.iter().chain(WEB_ONLY);
            all.filter(|s| s.id == crate::builtin::ID || web_worker(s.id).is_some())
        };
        for l in LANGUAGES {
            let main = |s: &&ServerSpec| !s.addon && s.languages.contains(&l.name);
            assert_eq!(
                SERVERS.iter().any(|s| main(&s)),
                web().any(|s| main(&s)),
                "{}",
                l.name
            );
        }
        // and the one for most of them can read each
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/web/src");
        let read = |file: &str| std::fs::read_to_string(format!("{folder}/{file}")).unwrap();
        let tables = read("code-grammars.mjs") + &read("code-words.mjs");
        for name in WEB_ONLY
            .iter()
            .find(|s| s.id == "nex-code")
            .unwrap()
            .languages
        {
            let id = nex_core::lang::by_name(name).unwrap().lsp_id;
            let key = |k: String| tables.contains(&format!("\n  {k}: {{"));
            assert!(
                key(id.to_owned()) || key(format!("\"{id}\"")),
                "{name}: {id}"
            );
        }
    }

    #[test]
    fn every_server_names_real_languages() {
        let mut ids = std::collections::HashSet::new();
        for s in SERVERS {
            assert!(ids.insert(s.id), "duplicate server id {}", s.id);
            for l in s.languages.iter().filter(|l| !l.starts_with("ext:")) {
                assert!(
                    nex_core::lang::by_name(l).is_some(),
                    "{}: unknown language {l}",
                    s.id
                );
            }
        }
    }

    #[test]
    fn default_settings_are_json() {
        for s in SERVERS {
            for json in [s.initialization_options, s.settings].into_iter().flatten() {
                serde_json::from_str::<serde_json::Value>(json)
                    .unwrap_or_else(|e| panic!("{}: {e}", s.id));
            }
        }
        assert_eq!(by_id("omnisharp").unwrap().id, "csharp-ls");
        assert_eq!(current_language("ext:vue.js"), "vue");
        assert_eq!(current_language("ext:roc"), "ext:roc");
    }

    #[test]
    fn language_ids() {
        let id = |lang: &str, file: &str| {
            language_id(
                nex_core::lang::by_name(lang).unwrap(),
                Some(std::path::Path::new(file)),
            )
        };
        assert_eq!(id("json", "a/tsconfig.build.json"), "jsonc");
        assert_eq!(id("json", ".vscode/settings.json"), "jsonc");
        assert_eq!(id("json", "notepadex/settings.json"), "jsonc");
        assert_eq!(id("json", "package.json"), "json");
        assert_eq!(id("typescript", "x.tsx"), "typescriptreact");
    }

    #[test]
    fn programming_languages_have_servers() {
        // Plain text has nothing to say, and requests (.http) have their
        // own client.
        const NONE: &[&str] = &["normal", "nfo", "searchResult", "http"];
        for l in LANGUAGES {
            let has = for_language(l.name).next().is_some();
            assert_eq!(has, !NONE.contains(&l.name), "{}", l.name);
        }
    }

    #[test]
    fn the_built_in_engine_reads_what_it_is_listed_for() {
        let mut listed = by_id(crate::builtin::ID).unwrap().languages.to_vec();
        let mut read: Vec<_> = crate::builtin::languages().collect();
        listed.sort();
        read.sort();
        assert_eq!(listed, read);
    }
}
