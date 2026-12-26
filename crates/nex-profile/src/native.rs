//! Compiled programs, looked at from the outside.

pub mod perf;
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub mod sample;
pub mod symbols;
pub mod unwind;
#[cfg(windows)]
pub mod windows;

/// Programs whose own time says nothing: compilers and what runs others,
/// and the runtimes that are recorded from the inside.
pub fn is_tool(name: &str) -> bool {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let name = name.to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    const TOOLS: &[&str] = &[
        "cargo",
        "rustc",
        "rustup",
        "rustdoc",
        "clippy-driver",
        "sccache",
        "go",
        "compile",
        "link",
        "asm",
        "cgo",
        "vet",
        "buildid",
        "cc",
        "c++",
        "gcc",
        "g++",
        "clang",
        "clang++",
        "cl",
        "ld",
        "lld",
        "ld.lld",
        "lld-link",
        "rust-lld",
        "mold",
        "collect2",
        "as",
        "ar",
        "cc1",
        "cc1plus",
        "make",
        "gmake",
        "ninja",
        "cmake",
        "ctest",
        "msbuild",
        "vctip",
        "mspdbsrv",
        "zig",
        "sh",
        "bash",
        "dash",
        "zsh",
        "fish",
        "cmd",
        "powershell",
        "pwsh",
        "conhost",
        "openconsole",
        "env",
        "perf",
        "perf-exec",
        "node",
        "npm",
        "npx",
        "deno",
        "bun",
        "ruby",
        "bundle",
        "java",
        "javac",
        "mvn",
        "gradle",
        "git",
        "uv",
        "dotnet",
    ];
    // python3.13, cc1plus of a cross compiler, `node` renames its threads
    TOOLS.contains(&name) || name.starts_with("python") || name.starts_with("build-script-")
}

#[cfg(test)]
mod tests {
    #[test]
    fn tools_are_known() {
        for t in [
            "rustc",
            "/usr/bin/python3.13",
            r"C:\Go\bin\go.exe",
            "build-script-build",
        ] {
            assert!(super::is_tool(t), "{t}");
        }
        for t in ["app", "goose", r"C:\p\app.exe", "calc-1f2e"] {
            assert!(!super::is_tool(t), "{t}");
        }
    }
}
