//! What is open to a fenced program: the system, the tools installed for
//! the user, its own files and the project.

use crate::{Access, Folder, Kind, Needs, Rules, Setup};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use Access::{Read, Write};

/// In the home folder, for every program: tools, their settings without
/// passwords, and what they download and share between projects.
const TOOLS: &[(&str, Access)] = &[
    // settings
    (".gitconfig", Read),
    (".gitignore", Read),
    (".gitignore_global", Read),
    (".config/git/config", Read),
    (".config/git/ignore", Read),
    (".config/git/attributes", Read),
    (".editorconfig", Read),
    (".clang-format", Read),
    (".clang-tidy", Read),
    (".clangd", Read),
    (".config/clangd", Read),
    (".config/rust-analyzer", Read),
    (".config/ruff", Read),
    (".config/yamllint", Read),
    (".config/go", Read),
    (".config/fish", Read),
    (".tool-versions", Read),
    (".CFUserTextEncoding", Read),
    // Rust (not credentials.toml)
    (".cargo/bin", Read),
    (".cargo/env", Read),
    (".cargo/config", Read),
    (".cargo/config.toml", Read),
    (".cargo/registry", Write),
    (".cargo/git", Write),
    (".cargo/.package-cache", Write),
    (".cargo/.package-cache-mutate", Write),
    (".cargo/.global-cache", Write),
    (".rustup", Read),
    // Go
    ("go/bin", Read),
    ("go/pkg", Write),
    ("sdk", Read),
    // Node.js (not .npmrc)
    (".nvm", Read),
    (".fnm", Read),
    (".volta", Read),
    (".npm", Write),
    (".npm-global", Read),
    (".node-gyp", Write),
    (".node", Read),
    (".bun", Read),
    (".bun/install/cache", Write),
    (".deno", Read),
    (".yarn", Write),
    (".pnpm-store", Write),
    (".local/share/fnm", Read),
    (".local/share/pnpm", Read),
    // Python
    (".pyenv", Read),
    (".conda", Read),
    ("miniconda3", Read),
    ("anaconda3", Read),
    ("miniforge3", Read),
    (".local/lib", Read),
    (".local/share/uv", Read),
    (".local/share/uv/python", Write),
    (".local/share/uv/tools", Write),
    (".local/share/virtualenvs", Read),
    (".local/pipx", Read),
    (".local/share/pipx", Read),
    // Ruby, PHP, Perl, Lua
    (".rbenv", Read),
    (".rvm", Read),
    (".gem/ruby", Read),
    (".local/share/gem", Read),
    (".composer/vendor", Read),
    (".config/composer/vendor", Read),
    (".luarocks", Read),
    // Java, Kotlin, Scala (not .m2/settings.xml, .gradle/gradle.properties)
    (".sdkman", Read),
    (".jdks", Read),
    (".jenv", Read),
    (".m2/repository", Write),
    (".m2/wrapper", Write),
    (".gradle/caches", Write),
    (".gradle/daemon", Write),
    (".gradle/native", Write),
    (".gradle/wrapper", Write),
    (".gradle/jdks", Write),
    (".gradle/notifications", Write),
    (".gradle/workers", Write),
    (".ivy2", Write),
    (".sbt", Write),
    (".konan", Write),
    // .NET (not NuGet.Config)
    (".dotnet", Write),
    (".nuget/packages", Write),
    (".templateengine", Write),
    (".local/share/NuGet", Write),
    // others
    (".asdf", Read),
    (".local/share/mise", Read),
    (".local/share/rtx", Read),
    (".local/bin", Read),
    (".ghcup", Read),
    (".cabal", Write),
    (".stack", Write),
    (".opam", Read),
    (".elan", Read),
    (".juliaup", Read),
    (".julia", Write),
    (".mix", Read),
    (".hex/packages", Write),
    (".pub-cache", Write),
    (".flutter", Read),
    (".zvm", Read),
    (".nix-profile", Read),
    (".nix-defexpr", Read),
    (".local/state/nix", Read),
    (".linuxbrew", Read),
    ("scoop", Read),
    // caches: Linux, macOS, Windows
    (".cache", Write),
    ("Library/Caches", Write),
    ("Library/pnpm", Read),
    ("Library/Python", Read),
    ("Library/Java", Read),
    ("AppData/Roaming/npm", Read),
    ("AppData/Roaming/Python", Read),
    ("AppData/Roaming/nvm", Read),
    ("AppData/Roaming/fnm", Read),
    ("AppData/Roaming/uv/python", Write),
    ("AppData/Roaming/uv/tools", Write),
    ("AppData/Local/fnm", Read),
    ("AppData/Local/nvm", Read),
    ("AppData/Local/Volta", Read),
    ("AppData/Local/Python", Read),
    ("AppData/Local/Programs/Python", Read),
    ("AppData/Local/Programs/nodejs", Read),
    ("AppData/Local/mise", Read),
    ("AppData/Local/npm-cache", Write),
    ("AppData/Local/pnpm-cache", Write),
    ("AppData/Local/pnpm", Write),
    ("AppData/Local/Yarn", Write),
    ("AppData/Local/deno", Write),
    ("AppData/Local/node-gyp", Write),
    ("AppData/Local/Microsoft/TypeScript", Write),
    ("AppData/Local/ms-playwright", Write),
    ("AppData/Local/pip", Write),
    ("AppData/Local/uv", Write),
    ("AppData/Local/go-build", Write),
    ("AppData/Local/NuGet", Write),
    ("AppData/Local/clangd", Write),
];

/// Passwords and keys, and the data of browsers, in the home folder. They
/// stay closed when a folder around them is opened, the whole home folder
/// included.
pub(crate) const SECRETS: &[&str] = &[
    ".ssh",
    ".gnupg",
    ".aws",
    ".azure",
    ".kube",
    ".docker",
    ".netrc",
    "_netrc",
    ".npmrc",
    ".yarnrc.yml",
    ".pypirc",
    ".git-credentials",
    ".password-store",
    ".pgpass",
    ".my.cnf",
    ".vault-token",
    ".terraform.d",
    ".cargo/credentials",
    ".cargo/credentials.toml",
    ".gem/credentials",
    ".m2/settings.xml",
    ".m2/settings-security.xml",
    ".gradle/gradle.properties",
    ".config/gh",
    ".config/git/credentials",
    ".config/gcloud",
    ".config/op",
    ".config/rclone",
    ".config/google-chrome",
    ".config/chromium",
    ".config/BraveSoftware",
    ".config/microsoft-edge",
    ".config/vivaldi",
    ".mozilla",
    ".thunderbird",
    ".local/share/keyrings",
    ".local/share/kwalletd",
    // the program that keeps up the fence on a server (there.rs)
    crate::there::FOLDER,
    ".cache/mozilla",
    ".cache/thunderbird",
    ".cache/google-chrome",
    ".cache/chromium",
    ".cache/BraveSoftware",
    ".cache/microsoft-edge",
    ".cache/vivaldi",
    ".cache/huggingface/token",
    ".cache/huggingface/stored_tokens",
    ".cache/keyring",
    "snap",
    ".var/app",
    "Library/Keychains",
    "Library/Cookies",
    "Library/Mail",
    "Library/Messages",
    "Library/Safari",
    "Library/Caches/Google",
    "Library/Caches/Firefox",
    "Library/Caches/com.apple.Safari",
    "Library/Application Support/Google",
    "Library/Application Support/Firefox",
    "Library/Application Support/BraveSoftware",
    "Library/Application Support/Microsoft Edge",
    "AppData/Roaming/Microsoft",
    "AppData/Roaming/Mozilla",
    "AppData/Roaming/GitHub CLI",
    "AppData/Roaming/gcloud",
    "AppData/Roaming/NuGet",
    "AppData/Local/Google",
    "AppData/Local/Mozilla",
    "AppData/Local/BraveSoftware",
    "AppData/Local/Microsoft/Credentials",
    "AppData/Local/Microsoft/Edge",
    "AppData/Local/Microsoft/Vault",
];

/// Programs and settings in what [`TOOLS`] opens for writing, which run
/// later, outside the fence. A project's code only reads them.
const RUN_LATER: &[&str] = &[
    // debug adapters and extensions that NotepadEX copied to a server
    ".cache/notepadex",
    ".cabal/bin",
    ".cabal/config",
    ".dotnet/tools",
    ".julia/config",
    ".local/share/uv/python",
    ".local/share/uv/tools",
    ".pub-cache/bin",
    ".sbt",
    ".stack/config.yaml",
    ".stack/programs",
    ".yarn/bin",
    "AppData/Roaming/uv/python",
    "AppData/Roaming/uv/tools",
    "AppData/Local/pnpm",
];

/// Caches a tool stops without when it cannot make them. Where the folder
/// around them holds something closed, nothing new can be made in it.
const MADE_BEFORE: &[&str] = &["go-build", "uv", "pip", "node-gyp", "typescript", "clangd"];

/// The same on Windows, where nothing new can be made beside them. (npx
/// fails without npm's folder.)
const MADE_ON_WINDOWS: &[&str] = &[
    "Roaming/npm",
    "Local/npm-cache",
    "Local/node-gyp",
    "Local/Microsoft/TypeScript",
    "Local/pip",
    "Local/uv",
    "Local/go-build",
    "Local/NuGet",
];

/// Variables that name a tool's folder, when it is not the usual one.
pub(crate) const TOOL_VARIABLES: &[(&str, Access)] = &[
    ("RUSTUP_HOME", Read),
    ("CARGO_TARGET_DIR", Write),
    ("GOROOT", Read),
    ("GOCACHE", Write),
    ("GOMODCACHE", Write),
    ("NVM_DIR", Read),
    ("NVM_HOME", Read),
    ("NVM_SYMLINK", Read),
    ("VOLTA_HOME", Read),
    ("FNM_DIR", Read),
    ("npm_config_cache", Write),
    ("PNPM_HOME", Read),
    ("PYENV_ROOT", Read),
    ("UV_CACHE_DIR", Write),
    ("PIP_CACHE_DIR", Write),
    ("VIRTUAL_ENV", Read),
    ("CONDA_PREFIX", Read),
    ("JAVA_HOME", Read),
    ("GRADLE_USER_HOME", Read),
    ("DOTNET_ROOT", Read),
    ("NUGET_PACKAGES", Write),
    ("ANDROID_HOME", Read),
    ("SCOOP", Read),
    // certificates of a company's network
    ("SSL_CERT_FILE", Read),
    ("SSL_CERT_DIR", Read),
    ("NODE_EXTRA_CA_CERTS", Read),
    ("GIT_SSL_CAINFO", Read),
    ("CURL_CA_BUNDLE", Read),
    ("REQUESTS_CA_BUNDLE", Read),
];

/// Whether variable `name` names a tool's folder.
pub fn is_tool(name: &str) -> bool {
    TOOL_VARIABLES.iter().any(|(n, _)| *n == name)
}

/// Names of commands that only start others: what follows them is the
/// program.
const RUNNERS: &[&str] = &[
    "npx",
    "npm",
    "node",
    "bun",
    "bunx",
    "deno",
    "pnpm",
    "yarn",
    "uv",
    "uvx",
    "pipx",
    "python",
    "python3",
    "py",
    "ruby",
    "java",
    "dotnet",
    "sh",
    "bash",
    "zsh",
    "fish",
    "cmd",
    "powershell",
    "pwsh",
    "env",
    "docker",
    "podman",
    "ssh",
    "wsl",
    "sudo",
];

pub(crate) fn home() -> Option<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
    let home = PathBuf::from(home);
    (home.is_absolute() && home.parent().is_some()).then_some(home)
}

/// Whether `path` is on a drive of Windows, as WSL shows it. Its folders are
/// on the `PATH` there, but a program of Windows would run outside the fence.
pub(crate) fn of_windows(path: &Path) -> bool {
    if !cfg!(target_os = "linux") || std::env::var_os("WSL_DISTRO_NAME").is_none() {
        return false;
    }
    let drive = path.strip_prefix("/mnt").ok();
    let drive = drive.and_then(|p| p.components().next());
    drive.is_some_and(|d| d.as_os_str().len() == 1)
}

/// The files an agent keeps for itself in the home folder: its sign-in,
/// settings and sessions. Folders end in `/`.
fn own_files(kind: Kind, id: &str, program: &Path) -> Vec<String> {
    let known: &[&str] = match (kind, id) {
        (Kind::Agent, "claude-code") => &[".claude/", ".claude.json"],
        (Kind::Agent, "gemini") => &[".gemini/"],
        (Kind::Agent, "codex") => &[".codex/"],
        // (it does not start when it cannot make them)
        (Kind::Agent, "opencode") => &[
            ".config/opencode/",
            ".local/share/opencode/",
            ".local/state/opencode/",
        ],
        (Kind::Agent, "antigravity") => &[".gemini/antigravity-cli/"],
        (Kind::Server, "copilot") => &[".config/github-copilot/", "AppData/Local/github-copilot/"],
        _ => &[],
    };
    let mut out: Vec<String> = known.iter().map(|s| s.to_string()).collect();
    if matches!(kind, Kind::Server | Kind::Code | Kind::Plugin) {
        return out;
    }
    // others: the folders named like the program, where there are some
    let stem = program.file_stem().unwrap_or_default().to_string_lossy();
    if stem.is_empty() || stem.starts_with('.') || RUNNERS.contains(&&*stem.to_lowercase()) {
        return out;
    }
    // (an agent of the user's own that is one of the known ones, such as
    // claude-agent-acp)
    let lower = stem.to_lowercase();
    if kind == Kind::Agent && known.is_empty() {
        let one = |id: &str| own_files(kind, id, Path::new("npx"));
        for (part, id) in [
            ("claude", "claude-code"),
            ("gemini", "gemini"),
            ("codex", "codex"),
            ("opencode", "opencode"),
        ] {
            if lower.contains(part) {
                out.extend(one(id));
            }
        }
    }
    for place in [
        ".",
        ".config/",
        ".local/share/",
        ".local/state/",
        "Library/Application Support/",
        "AppData/Roaming/",
        "AppData/Local/",
    ] {
        let own = format!("{place}{stem}");
        if !SECRETS.contains(&own.as_str()) {
            out.push(own);
        }
    }
    out
}

/// The folder a program is installed in: that of `bin/program` holds its
/// libraries too. Nothing as wide as the home folder or `~/.local`.
pub(crate) fn installed_in(bin: &Path, home: Option<&Path>) -> PathBuf {
    let name = bin.file_name().unwrap_or_default().to_string_lossy();
    let up = bin.parent().filter(|up| {
        ["bin", "scripts", "shims", "cmd"].contains(&name.to_lowercase().as_str())
            && !up.ends_with(".local")
            && home.is_none_or(|h| !h.starts_with(up))
    });
    up.unwrap_or(bin).to_path_buf()
}

/// The absolute paths in `text`: all of it, or what follows a `=`.
fn named_paths(text: &str) -> impl Iterator<Item = PathBuf> + '_ {
    std::iter::once(text)
        .chain(text.split_once('=').map(|(_, v)| v))
        .chain(text.split([',', ';']))
        .map(|s| PathBuf::from(s.trim()))
        .filter(|p| p.is_absolute() && p.parent().is_some())
}

/// The repository `folder` is in, above it.
fn repository(folder: &Path) -> Option<PathBuf> {
    let found = folder.ancestors().find(|a| a.join(".git").exists())?;
    Some(found.to_path_buf())
}

/// Where a `.git` file (of a worktree or a submodule) leads: the folder it
/// names and the one shared by all worktrees.
fn git_folders(repo: &Path) -> Vec<PathBuf> {
    let git = repo.join(".git");
    let Some(dir) = std::fs::read_to_string(&git)
        .ok()
        .and_then(|t| Some(repo.join(t.strip_prefix("gitdir:")?.trim())))
    else {
        return vec![git];
    };
    let common = std::fs::read_to_string(dir.join("commondir"))
        .ok()
        .map(|t| dir.join(t.trim()));
    let mut out = vec![dir];
    out.extend(common);
    // only what is git's own: the file is the project's, and could name
    // any folder
    out.retain(|d| d.join("HEAD").is_file());
    out
}

/// Whether `dir`, which the `.git` file of `repo` names, is the one git made
/// for it. That file is the project's: it could name another repository.
fn made_for(dir: &Path, repo: &Path) -> bool {
    let Some(repo) = crate::rules::real(repo) else {
        return false;
    };
    let same = |p: PathBuf| crate::rules::real(&p).is_some_and(|p| p == repo);
    // a worktree's says where its .git file is
    if let Ok(t) = std::fs::read_to_string(dir.join("gitdir")) {
        return Path::new(t.trim())
            .parent()
            .is_some_and(|p| same(dir.join(p)));
    }
    // a submodule's says where its files are
    let config = std::fs::read_to_string(dir.join("config")).unwrap_or_default();
    config
        .lines()
        .filter_map(|l| l.trim().strip_prefix("worktree")?.trim().strip_prefix('='))
        .any(|w| same(dir.join(w.trim())))
}

pub(crate) fn rules(
    kind: Kind,
    id: &str,
    program: &Path,
    needs: &Needs,
    setup: &Setup,
    folders: &[Folder],
) -> Rules {
    let mut r = Rules::default();
    let home = home();
    let home = home.as_deref();
    // a plugin works on what it is given, with no tools of the user's
    let with_tools = kind != Kind::Plugin;

    // the system is read; the users' folders and other drives are closed
    if !cfg!(windows) {
        r.open(Path::new("/"), Read);
        for p in [
            "/home",
            "/root",
            "/mnt",
            "/media",
            "/run/media",
            "/run/user",
            "/Users",
            "/Volumes",
        ] {
            r.close(Path::new(p));
        }
        for p in [
            "/dev",
            "/proc",
            "/tmp",
            "/var/tmp",
            // macOS: every user's own temporary files
            "/private/var/folders",
        ] {
            r.open(Path::new(p), Write);
        }
        r.open(&std::env::temp_dir(), Write);
        // (what /etc/resolv.conf leads to in WSL)
        r.open(Path::new("/mnt/wsl/resolv.conf"), Read);
        if let Some(h) = home {
            r.close(h);
        }
    }

    if let Some(h) = home {
        for s in SECRETS {
            r.close(&h.join(s));
        }
        let cache = h.join(".cache");
        if cfg!(target_os = "linux") && with_tools && cache.is_dir() {
            for name in MADE_BEFORE {
                let _ = std::fs::create_dir(cache.join(name));
            }
        }
        if cfg!(windows) && with_tools && h.join("AppData/Local").is_dir() {
            for p in MADE_ON_WINDOWS {
                let _ = std::fs::create_dir_all(h.join("AppData").join(p));
            }
        }
        for (p, access) in TOOLS.iter().filter(|_| with_tools) {
            r.open(&h.join(p), *access);
        }
        r.for_one = true;
        for p in own_files(kind, id, program) {
            let path = h.join(&p);
            // the system's own folders are not made where there are none
            if p.ends_with('/') && (cfg!(windows) || !p.starts_with("AppData")) {
                let _ = std::fs::create_dir_all(&path);
            }
            r.insist(&path, Write);
        }
        r.for_one = false;
        if kind == Kind::Agent && cfg!(target_os = "macos") {
            // where Claude Code keeps its sign-in; what is in there is
            // encrypted, and the system asks before it is told
            r.insist(&h.join("Library/Keychains"), Write);
        }
    }
    // tools in unusual places
    let var = |name: &str| std::env::var_os(name).filter(|v| with_tools && !v.is_empty());
    let wide = |p: &Path| p.parent().is_none() || home.is_some_and(|h| h.starts_with(p));
    let open_tool = |r: &mut Rules, p: &Path, access: Access| {
        if p.is_absolute() && !wide(p) && !of_windows(p) {
            r.open(p, access);
        }
    };
    for (name, access) in TOOL_VARIABLES {
        if let Some(v) = var(name) {
            open_tool(&mut r, Path::new(&v), *access);
        }
    }
    if let Some(v) = var("CARGO_HOME") {
        let at = PathBuf::from(v);
        for (p, access) in TOOLS {
            if let Some(rest) = p.strip_prefix(".cargo/") {
                open_tool(&mut r, &at.join(rest), *access);
            }
        }
    }
    for v in var("GOPATH").iter().flat_map(std::env::split_paths) {
        open_tool(&mut r, &v.join("bin"), Read);
        open_tool(&mut r, &v.join("pkg"), Write);
    }
    let path: OsString = var("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&path) {
        open_tool(&mut r, &installed_in(&dir, home), Read);
    }
    r.for_one = true;
    for (name, value) in &needs.tools {
        if name == "PATH" {
            for dir in std::env::split_paths(value) {
                open_tool(&mut r, &installed_in(&dir, home), Read);
            }
        } else {
            open_tool(&mut r, Path::new(value), Read);
        }
    }
    // the program itself, and what a link to it leads to
    // (which one a project's code is, the project says)
    let programs = match kind {
        Kind::Code => [None, None],
        _ => [Some(program.to_path_buf()), crate::rules::real(program)],
    };
    for p in programs {
        if let Some(dir) = p.as_deref().and_then(Path::parent) {
            open_tool(&mut r, &installed_in(dir, home), Read);
        }
    }

    r.for_one = false;
    r.insist(&setup.data, Write);
    for p in setup.read.iter().filter(|_| with_tools) {
        r.insist(p, Read);
    }
    r.for_one = true;
    for p in &needs.read {
        r.insist(p, Read);
    }
    for text in &needs.named {
        for p in named_paths(text) {
            r.insist(&p, Write);
        }
    }
    for p in &needs.write {
        r.insist(p, Write);
        // a folder of a repository: git reads all of it
        if let Some(repo) = repository(p).filter(|_| with_tools) {
            if !wide(&repo) {
                r.insist(&repo, Read);
                let git = if kind == Kind::Agent { Write } else { Read };
                let mut dirs = git_folders(&repo);
                if kind == Kind::Code
                    && repo.join(".git").is_file()
                    && !dirs.first().is_some_and(|d| made_for(d, &repo))
                {
                    dirs.clear();
                }
                for dir in dirs {
                    r.insist(&dir, git);
                }
            }
        }
    }
    // a tool inside the project (its Python environment, its
    // node_modules/.bin) is as open as the rest of it
    r.merge_tools();
    if let Some(h) = home.filter(|_| kind == Kind::Code) {
        for p in RUN_LATER {
            r.only_read(&h.join(p));
        }
    }
    if kind != Kind::Code && crate::there::HERE.load(Ordering::Relaxed) {
        // debug adapters, which run there without the fence
        if let Some(h) = home {
            r.only_read(&h.join(".cache/notepadex"));
        }
    }
    for f in folders {
        r.insist(&f.path, if f.write { Write } else { Read });
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use Access::Closed;

    #[test]
    fn paths_in_arguments() {
        let root = if cfg!(windows) { "C:\\" } else { "/" };
        let found = |s: &str| -> Vec<PathBuf> { named_paths(s).collect() };
        assert!(found(&format!("{root}notes")).contains(&PathBuf::from(format!("{root}notes"))));
        assert!(found(&format!("--db={root}x.db")).contains(&PathBuf::from(format!("{root}x.db"))));
        assert!(found("--stdio").is_empty());
        // the whole disk is not a folder somebody names
        assert!(found(root).is_empty());
    }

    #[test]
    fn git_folders_of_others() {
        let base = std::env::temp_dir().join(format!("nex-fence-git-{}", std::process::id()));
        let (tree, other) = (base.join("tree"), base.join("other"));
        let dir = base.join("main/.git/worktrees/tree");
        for d in [&tree, &other, &dir] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(tree.join(".git"), format!("gitdir: {}", dir.display())).unwrap();
        std::fs::write(dir.join("gitdir"), tree.join(".git").to_str().unwrap()).unwrap();
        assert!(made_for(&dir, &tree));
        assert!(!made_for(&dir, &other));
        let sub = base.join("main/.git/modules/other");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(
            sub.join("config"),
            "[core]\n\tworktree = ../../../../other\n",
        )
        .unwrap();
        assert!(made_for(&sub, &other));
        assert!(!made_for(&sub, &tree));
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn installation_folders() {
        let home = Path::new("/home/me");
        let of = |p: &str| installed_in(Path::new(p), Some(home));
        assert_eq!(of("/home/me/.nvm/v22/bin"), Path::new("/home/me/.nvm/v22"));
        assert_eq!(of("/home/me/bin"), Path::new("/home/me/bin"));
        assert_eq!(of("/home/me/.local/bin"), Path::new("/home/me/.local/bin"));
    }

    #[test]
    fn own_files_of_programs() {
        let of = |id: &str, p: &str| own_files(Kind::Agent, id, Path::new(p));
        assert!(of("custom:Goose", "goose").contains(&".config/goose".to_string()));
        assert!(of("claude-code", "npx").contains(&".claude/".to_string()));
        let antigravity = of("antigravity", "agy");
        assert!(antigravity.contains(&".gemini/antigravity-cli/".to_string()));
        assert!(!antigravity.contains(&".gemini/".to_string()));
        // made before its first start
        assert!(of("opencode", "opencode").contains(&".local/share/opencode/".to_string()));
        assert_eq!(of("custom:x", "npx"), Vec::<String>::new());
        assert!(of("custom:x", "claude-agent-acp").contains(&".claude/".to_string()));
        assert!(!of("custom:x", "gh").contains(&".config/gh".to_string()));
        // a plugin's program is NotepadEX, whose settings are not its own
        let plugin = own_files(Kind::Plugin, "Some", Path::new("notepadex"));
        assert!(plugin.is_empty());
    }

    #[test]
    fn plugins_open_what_they_are_given() {
        // (the folder for temporary files is open)
        let Some(home) = home() else { return };
        let base = home.join(format!("nex-fence-plugin-{}", std::process::id()));
        for d in [
            "app",
            "plugins/Some",
            "plugins/Config",
            "servers",
            "project",
        ] {
            std::fs::create_dir_all(base.join(d)).unwrap();
        }
        let base = crate::rules::real(&base).unwrap();
        let setup = Setup {
            data: base.join("fence"),
            read: vec![base.join("servers")],
            log: None,
        };
        let needs = Needs {
            read: vec![base.join("plugins")],
            write: vec![base.join("plugins/Config"), base.join("project")],
            ..Default::default()
        };
        let program = base.join("app/notepadex");
        let r = rules(Kind::Plugin, "Some", &program, &needs, &setup, &[]);
        let open: Vec<_> = r.openings().into_iter().map(|o| o.place).collect();
        assert_eq!(r.access(&base.join("app/lib.dll")), Read);
        // (on Windows the account of the program closes what nothing opens)
        let closed = |p: &Path| match cfg!(windows) {
            true => !open.iter().any(|o| p.starts_with(o)),
            false => r.access(p) == Closed,
        };
        assert!(closed(&base.join("servers/x")));
        assert!(closed(&base.join("letter.txt")));
        assert_eq!(r.access(&base.join("plugins/Some/Some.dll")), Read);
        assert_eq!(r.access(&base.join("plugins/Config/Some.ini")), Write);
        assert_eq!(r.access(&base.join("project/a.txt")), Write);
        let home = crate::rules::real(&home).unwrap();
        assert!(!open.iter().any(|p| p.starts_with(home.join(".cargo"))));
        std::fs::remove_dir_all(&base).unwrap();
    }
}
