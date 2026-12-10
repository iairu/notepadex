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

/// How NotepadEX can install a server by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Install {
    /// `npm install --prefix <data>/lsp/<id> <packages>`; the command is
    /// then found in `node_modules/.bin`.
    Npm(&'static [&'static str]),
    /// `go install <module>@latest` (to `$GOPATH/bin`).
    Go(&'static str),
    /// `cargo install --locked <crate>`.
    Cargo(&'static str),
    /// `dotnet tool install --global <tool>`.
    Dotnet(&'static str),
    /// `pip install --user <package>` (scripts go to the user scripts dir).
    Pip(&'static str),
    /// `gem install --user-install <gem>`.
    Gem(&'static str),
    /// Installed by hand (a toolchain component or a download); `hint`
    /// says how.
    Manual,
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
    /// Default `initializationOptions` and settings (JSON), with
    /// `${rootUri}`, `${rootName}` and `${rootPath}` filled in.
    pub initialization_options: Option<&'static str>,
    pub settings: Option<&'static str>,
}

const GIT: &[&str] = &[".git"];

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
}

use Install::*;

#[rustfmt::skip]
pub static SERVERS: &[ServerSpec] = &[
    // ---- zedex built-in adapters ----------------------------------------
    server!("clangd", "clangd", [], ["c", "cpp", "objc"],
        &["compile_commands.json", "compile_flags.txt", ".clangd", "CMakeLists.txt", ".git"],
        Manual, "Install clangd from LLVM (https://clangd.llvm.org/installation) or your package manager."),
    server!("rust-analyzer", "rust-analyzer", [], ["rust"], &["Cargo.toml", ".git"],
        Manual, "Run `rustup component add rust-analyzer`."),
    server!("gopls", "gopls", [], ["go"], &["go.work", "go.mod", ".git"],
        Go("golang.org/x/tools/gopls"), "Run `go install golang.org/x/tools/gopls@latest`."),
    server!("basedpyright", "basedpyright-langserver", ["--stdio"], ["python"],
        &["pyproject.toml", "setup.py", "setup.cfg", "requirements.txt", "pyrightconfig.json", ".git"],
        Npm(&["basedpyright"]), "Run `npm install -g basedpyright` or `pip install basedpyright`."),
    server!("pyright", "pyright-langserver", ["--stdio"], ["python"],
        &["pyproject.toml", "setup.py", "setup.cfg", "requirements.txt", "pyrightconfig.json", ".git"],
        Npm(&["pyright"]), "Run `npm install -g pyright`."),
    server!("pylsp", "pylsp", [], ["python"], &["pyproject.toml", "setup.py", ".git"],
        Pip("python-lsp-server"), "Run `pip install python-lsp-server`."),
    server!("vtsls", "vtsls", ["--stdio"], ["javascript.js", "typescript", "javascript"],
        &["tsconfig.json", "jsconfig.json", "package.json", ".git"],
        Npm(&["@vtsls/language-server", "typescript"]), "Run `npm install -g @vtsls/language-server typescript`."),
    server!("typescript-language-server", "typescript-language-server", ["--stdio"],
        ["javascript.js", "typescript", "javascript"], &["tsconfig.json", "jsconfig.json", "package.json", ".git"],
        Npm(&["typescript-language-server", "typescript"]), "Run `npm install -g typescript-language-server typescript`."),
    server!("vscode-css-language-server", "vscode-css-language-server", ["--stdio"], ["css"], &["package.json", ".git"],
        Npm(&["vscode-langservers-extracted"]), "Run `npm install -g vscode-langservers-extracted`."),
    server!("vscode-html-language-server", "vscode-html-language-server", ["--stdio"], ["html", "asp", "jsp"], GIT,
        Npm(&["vscode-langservers-extracted"]), "Run `npm install -g vscode-langservers-extracted`."),
    server!("vscode-json-language-server", "vscode-json-language-server", ["--stdio"], ["json", "json5"], &["package.json", ".git"],
        Npm(&["vscode-langservers-extracted"]), "Run `npm install -g vscode-langservers-extracted`."),
    server!("yaml-language-server", "yaml-language-server", ["--stdio"], ["yaml"], GIT,
        Npm(&["yaml-language-server"]), "Run `npm install -g yaml-language-server`."),
    server!("bash-language-server", "bash-language-server", ["start"], ["bash"], GIT,
        Npm(&["bash-language-server"]), "Run `npm install -g bash-language-server`."),
    // ---- zedex language extensions --------------------------------------
    server!("jdtls", "jdtls", [], ["java"], &["pom.xml", "build.gradle", "build.gradle.kts", "settings.gradle", ".git"],
        Manual, "Install Eclipse JDT LS (https://github.com/eclipse-jdtls/eclipse.jdt.ls) so `jdtls` is on PATH (needs Java 21+)."),
    server!("phpactor", "phpactor", ["language-server"], ["php"], &["composer.json", ".git"],
        Manual, "Install phpactor (https://phpactor.readthedocs.io/en/master/usage/standalone.html)."),
    server!("intelephense", "intelephense", ["--stdio"], ["php"], &["composer.json", ".git"],
        Npm(&["intelephense"]), "Run `npm install -g intelephense`."),
    server!("ruby-lsp", "ruby-lsp", [], ["ruby"], &["Gemfile", ".git"],
        Gem("ruby-lsp"), "Run `gem install ruby-lsp`."),
    server!("solargraph", "solargraph", ["stdio"], ["ruby"], &["Gemfile", ".git"],
        Gem("solargraph"), "Run `gem install solargraph`."),
    server!("sourcekit-lsp", "sourcekit-lsp", [], ["swift"], &["Package.swift", ".git"],
        Manual, "sourcekit-lsp ships with the Swift toolchain (https://www.swift.org/install/)."),
    server!("lua-language-server", "lua-language-server", [], ["lua"], &[".luarc.json", ".luarc.jsonc", ".git"],
        Manual, "Install LuaLS (https://luals.github.io/#install)."),
    server!("haskell-language-server", "haskell-language-server-wrapper", ["--lsp"], ["haskell"],
        &["stack.yaml", "cabal.project", "package.yaml", "hie.yaml", ".git"],
        Manual, "Install HLS with ghcup: `ghcup install hls`."),
    server!("elp", "elp", ["server"], ["erlang"], &["rebar.config", "erlang.mk", ".git"],
        Manual, "Install the Erlang Language Platform (https://whatsapp.github.io/erlang-language-platform/)."),
    server!("erlang_ls", "erlang_ls", [], ["erlang"], &["rebar.config", "erlang.mk", ".git"],
        Manual, "Install erlang_ls (https://erlang-ls.github.io/)."),
    server!("ocamllsp", "ocamllsp", [], ["caml"], &["dune-project", "dune-workspace", ".git"],
        Manual, "Run `opam install ocaml-lsp-server`."),
    server!("nimlangserver", "nimlangserver", [], ["nim"], &["*.nimble", ".git"],
        Manual, "Run `nimble install nimlangserver`."),
    server!("taplo", "taplo", ["lsp", "stdio"], ["toml"], GIT,
        Cargo("taplo-cli"), "Run `cargo install --locked taplo-cli` or `npm install -g @taplo/cli`."),
    server!("tombi", "tombi", ["lsp"], ["toml"], GIT,
        Manual, "Install Tombi (https://tombi-toml.github.io/tombi/docs/installation)."),
    server!("lemminx", "lemminx", [], ["xml"], GIT,
        Manual, "Download LemMinX (https://github.com/eclipse/lemminx/releases) as `lemminx` on PATH."),
    server!("texlab", "texlab", [], ["latex", "tex"], &[".latexmkrc", "Tectonic.toml", ".git"],
        Cargo("texlab"), "Run `cargo install --locked texlab`."),
    server!("r-languageserver", "R", ["--slave", "-e", "languageserver::run()"], ["r"], &["DESCRIPTION", ".Rproj.user", ".git"],
        Manual, "In R run `install.packages(\"languageserver\")`."),
    server!("powershell-editor-services", "powershell-editor-services", [], ["powershell"], GIT,
        Manual, "Install PowerShell Editor Services (https://github.com/PowerShell/PowerShellEditorServices) and set its start command in lsp.json."),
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
    server!("omnisharp", "csharp-ls", [], ["cs"], &["*.sln", "*.csproj", ".git"],
        Dotnet("csharp-ls"), "Run `dotnet tool install --global csharp-ls`."),
    server!("perlnavigator", "perlnavigator", ["--stdio"], ["perl"], GIT,
        Npm(&["perlnavigator-server"]), "Run `npm install -g perlnavigator-server`."),
    server!("fortls", "fortls", [], ["fortran", "fortran77"], &[".fortls", ".git"],
        Pip("fortls"), "Run `pip install fortls`."),
    server!("serve-d", "serve-d", [], ["d"], &["dub.json", "dub.sdl", ".git"],
        Manual, "Install serve-d (https://github.com/Pure-D/serve-d)."),
    server!("sqls", "sqls", [], ["sql", "mssql"], GIT,
        Go("github.com/sqls-server/sqls"), "Run `go install github.com/sqls-server/sqls@latest`."),
    server!("cmake-language-server", "cmake-language-server", [], ["cmake"], &["CMakeLists.txt", ".git"],
        Pip("cmake-language-server"), "Run `pip install cmake-language-server`."),
    server!("autotools-language-server", "autotools-language-server", [], ["makefile"], GIT,
        Pip("autotools-language-server"), "Run `pip install autotools-language-server`."),
    server!("asm-lsp", "asm-lsp", [], ["asm", "mmixal"], &[".asm-lsp.toml", ".git"],
        Cargo("asm-lsp"), "Run `cargo install --locked asm-lsp`."),
    server!("vhdl_ls", "vhdl_ls", [], ["vhdl"], &["vhdl_ls.toml", ".git"],
        Cargo("vhdl_ls"), "Run `cargo install --locked vhdl_ls`."),
    server!("verible", "verible-verilog-ls", [], ["verilog"], &["verible_filelist", ".git"],
        Manual, "Install Verible (https://github.com/chipsalliance/verible/releases)."),
    server!("ada_language_server", "ada_language_server", [], ["ada"], &["alire.toml", "*.gpr", ".git"],
        Manual, "Install the Ada Language Server (https://github.com/AdaCore/ada_language_server)."),
    server!("pasls", "pasls", [], ["pascal"], &["*.lpi", ".git"],
        Manual, "Install pascal-language-server (https://github.com/genericptr/pascal-language-server)."),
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
];

/// The servers `language` (a `nex_core::lang` name) can use, best first.
pub fn for_language(language: &str) -> impl Iterator<Item = &'static ServerSpec> + '_ {
    SERVERS
        .iter()
        .filter(move |s| s.languages.contains(&language))
}

pub fn by_id(id: &str) -> Option<&'static ServerSpec> {
    SERVERS.iter().find(|s| s.id == id)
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
        _ => language.lsp_id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nex_core::lang::LANGUAGES;

    #[test]
    fn every_server_names_real_languages() {
        let mut ids = std::collections::HashSet::new();
        for s in SERVERS {
            assert!(ids.insert(s.id), "duplicate server id {}", s.id);
            for l in s.languages {
                assert!(
                    nex_core::lang::by_name(l).is_some(),
                    "{}: unknown language {l}",
                    s.id
                );
            }
        }
    }

    #[test]
    fn programming_languages_have_servers() {
        // Notepad++ languages that are data or markup without any language
        // server anywhere.
        const NONE: &[&str] = &[
            "normal",
            "nfo",
            "diff",
            "ini",
            "props",
            "registry",
            "errorlist",
            "escseq",
            "searchResult",
            "ihex",
            "srec",
            "tehex",
            "txt2tags",
            "nncrontab",
            "rc",
            "actionscript",
            "asn1",
            "avs",
            "baanc",
            "blitzbasic",
            "csound",
            "escript",
            "freebasic",
            "gui4cli",
            "hollywood",
            "inno",
            "kix",
            "oscript",
            "purebasic",
            "rebol",
            "smalltalk",
            "spice",
            "visualprolog",
            "fcST",
            "tcl",
            "vb",
            "batch",
            "autoit",
            "postscript",
            "sas",
            "nsis",
        ];
        for l in LANGUAGES {
            let has = for_language(l.name).next().is_some();
            assert_eq!(has, !NONE.contains(&l.name), "{}", l.name);
        }
    }
}
