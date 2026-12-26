//! External agents that run in WSL (`wsl -d Ubuntu -- claude-agent-acp`)
//! and NotepadEX on Windows name the same file differently: `/mnt/c/x` is
//! `C:\x`, `/home/me/x` is `\\wsl.localhost\Ubuntu\home\me\x`. The agent
//! gets its own names, and those it sends become NotepadEX's.

use super::acp::AgentSpec;
use nex_core::wsl::{self, Distro};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// The distro a command line of `wsl` names; `Some(None)` is the default
/// one, `None` a program of Windows.
fn named(command: &str, args: &[String]) -> Option<Option<String>> {
    let file = command.rsplit(['/', '\\']).next().unwrap_or_default();
    let file = file.to_ascii_lowercase();
    if file.strip_suffix(".exe").unwrap_or(&file) != "wsl" {
        return None;
    }
    let mut args = args.iter();
    while let Some(a) = args.next() {
        match a.as_str() {
            "-d" | "--distribution" => return Some(args.next().cloned()),
            "-u" | "--user" | "--cd" | "--shell-type" | "--distribution-id" => {
                args.next();
            }
            "--system" | "~" => {}
            // (its own command begins)
            _ => break,
        }
    }
    Some(None)
}

/// The default distro. (`wsl.exe` is asked once)
fn default_distro() -> Option<String> {
    #[cfg(not(target_arch = "wasm32"))]
    return wsl::distros().into_iter().next();
    #[cfg(target_arch = "wasm32")]
    None
}

fn distro(spec: &AgentSpec) -> Option<Distro> {
    if !cfg!(windows) {
        return None;
    }
    let name = named(&spec.command, &spec.args)?.or_else(default_distro);
    // (the drives are found without it)
    Some(Distro::new(&name.unwrap_or_default()))
}

/// The path as the agent opens it.
pub fn for_agent(spec: Option<&AgentSpec>, path: &Path) -> String {
    spec.and_then(distro)
        .and_then(|d| wsl::linux_path(&d, path))
        .unwrap_or_else(|| path.display().to_string())
}

/// The path in WSL, for an agent that may run there without its command
/// line saying so (a script that starts it). Empty when there is no need.
pub fn hint(spec: Option<&AgentSpec>, path: &Path) -> String {
    if !cfg!(windows) || spec.and_then(distro).is_some() {
        return String::new();
    }
    in_wsl(path)
        .map(|p| format!("; if you run in WSL: {p}"))
        .unwrap_or_default()
}

fn in_wsl(path: &Path) -> Option<String> {
    let own = wsl::split(path).map(|(d, _)| d);
    wsl::linux_path(&own.unwrap_or_else(|| Distro::new("")), path)
}

/// A path the agent sent, as NotepadEX opens it.
pub fn from_agent(spec: Option<&AgentSpec>, path: &str) -> PathBuf {
    let linux = path.starts_with('/') && !path.starts_with("//");
    if !cfg!(windows) || !linux {
        return PathBuf::from(path);
    }
    let named = spec.and_then(|s| named(&s.command, &s.args)).flatten();
    translated(path, || named.or_else(default_distro))
}

fn translated(path: &str, distro: impl FnOnce() -> Option<String>) -> PathBuf {
    let on_drive = Distro::new("").windows_path(path);
    if wsl::split(&on_drive).is_none() && !on_drive.to_string_lossy().starts_with(r"\\") {
        return on_drive;
    }
    match distro() {
        Some(name) => Distro::new(&name).windows_path(path),
        None => PathBuf::from(path),
    }
}

/// The paths of a tool call the agent tells of, as NotepadEX opens them.
pub fn tool_call(spec: Option<&AgentSpec>, call: &mut Value) {
    if cfg!(windows) {
        each_path(call, &|p| {
            from_agent(spec, p).to_string_lossy().into_owned()
        });
    }
}

fn each_path(call: &mut Value, to: &dyn Fn(&str) -> String) {
    for list in ["locations", "content"] {
        let items = call.get_mut(list).and_then(Value::as_array_mut);
        for item in items.into_iter().flatten() {
            if let Some(Value::String(p)) = item.get_mut("path") {
                *p = to(p);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn of(line: &str) -> Option<Option<String>> {
        let v = super::super::rpc::split_command(line);
        named(&v[0], &v[1..])
    }

    #[test]
    fn agents_in_wsl_are_known_by_their_command() {
        let ubuntu = Some(Some("Ubuntu".to_string()));
        assert_eq!(of("wsl -d Ubuntu -- claude-agent-acp"), ubuntu);
        assert_eq!(
            of("'C:\\Windows\\System32\\WSL.EXE' -u me --distribution Ubuntu gemini --acp"),
            ubuntu
        );
        assert_eq!(of("wsl --cd /src gemini -d x"), Some(None));
        assert_eq!(of("npx -y wsl"), None);
    }

    #[test]
    fn paths_are_translated_both_ways() {
        let from = |p: &str| translated(p, || Some("Ubuntu".into()));
        let drive = Path::new(r"C:\src\my notes.md");
        assert_eq!(in_wsl(drive).as_deref(), Some("/mnt/c/src/my notes.md"));
        assert_eq!(from("/mnt/c/src/my notes.md"), drive);
        let own = Path::new(r"\\wsl.localhost\Ubuntu\home\me\a.md");
        assert_eq!(in_wsl(own).as_deref(), Some("/home/me/a.md"));
        assert_eq!(from("/home/me/a.md"), own);
        assert_eq!(in_wsl(Path::new(r"\\server\share\a.md")), None);
        assert_eq!(translated("/home/a", || None), Path::new("/home/a"));
    }

    #[test]
    fn a_tool_calls_paths_are_found() {
        let mut call = json!({
            "locations": [{ "path": "/a", "line": 3 }],
            "content": [{ "type": "diff", "path": "/b", "newText": "/b" }, { "type": "content" }],
        });
        each_path(&mut call, &|p| format!("X{p}"));
        assert_eq!(call["locations"][0]["path"], "X/a");
        assert_eq!(call["content"][0]["path"], "X/b");
        assert_eq!(call["content"][0]["newText"], "/b");
    }
}
