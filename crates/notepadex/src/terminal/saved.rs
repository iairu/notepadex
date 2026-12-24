//! Terminals come back with the session: the tabs and split panes, each
//! with its shell, its folder and the last of its text. The programs that
//! ran in them do not. Kept on this computer only (never in the synced
//! session), in `terminal/sessions/<session>.json` of the settings folder.

use super::desktop::{new_pane, Tab};
use super::layout::Node;
use super::screen::Screen;
use super::session::Size;
use crate::app::App;
use crate::shells::{Kind, Shell};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

/// The rows of each terminal that are kept.
const ROWS: usize = 500;
/// Written under the text that came back.
const RESTORED: &str = "(restored)";
/// Seconds between two writes while the text changes.
const EVERY: f64 = 10.0;
/// Files of sessions not opened for this long go.
const OLD: std::time::Duration = std::time::Duration::from_secs(60 * 24 * 3600);

/// What the terminals looked like when last written: whether the panel is
/// open, the tab, the tabs, and how much each has written.
type Print = (bool, usize, Vec<Tab>, Vec<(u64, u64)>);

#[derive(Default)]
pub struct Store {
    /// The file was read.
    loaded: bool,
    /// The terminals of the last session, until the panel is shown.
    waiting: Option<Value>,
    written: Option<Print>,
    next: f64,
    writer: Option<JoinHandle<()>>,
}

fn dir() -> PathBuf {
    crate::app::local_config_dir()
        .join("terminal")
        .join("sessions")
}

fn file(app: &App) -> PathBuf {
    dir().join(format!("{}.json", app.session.id))
}

fn wanted(app: &App) -> bool {
    app.session.persist
        && crate::file_prefs::remember_session(app)
        && crate::settings_json::terminal().restore
}

fn shell_value(s: &Shell) -> Value {
    match &s.kind {
        Kind::Program(argv) => json!({ "name": s.name, "argv": argv }),
        Kind::Wsl(d) => json!({ "name": s.name, "wsl": d.as_deref().unwrap_or("") }),
        Kind::External(_) => Value::Null,
    }
}

fn shell_from(v: &Value) -> Option<Shell> {
    let kind = if let Some(argv) = v["argv"].as_array() {
        let argv: Vec<String> = argv
            .iter()
            .filter_map(|a| a.as_str().map(str::to_owned))
            .collect();
        if argv.is_empty() {
            return None;
        }
        Kind::Program(argv)
    } else {
        let d = v["wsl"].as_str()?;
        Kind::Wsl((!d.is_empty()).then(|| d.to_owned()))
    };
    Some(Shell {
        name: v["name"].as_str()?.to_owned(),
        kind,
        default: false,
    })
}

/// A terminal to be written: its id, shell, folder and screen.
type Kept = (u64, Shell, Option<PathBuf>, Arc<Mutex<Screen>>);

fn keep(app: &App) -> (Print, Vec<Kept>) {
    let t = &app.terminal;
    let mut seen = Vec::new();
    let mut kept = Vec::new();
    for (id, p) in &t.panes {
        seen.push((*id, p.session.screen().revision));
        // a dev container's shell goes with the container, and its command
        // has the container's environment in it
        let shell = p
            .shell
            .as_ref()
            .filter(|s| !super::desktop::in_container(s));
        if let Some(shell) = shell {
            kept.push((*id, shell.clone(), p.session.cwd(), p.session.shared()));
        }
    }
    ((t.open, t.tab, t.tabs.clone(), seen), kept)
}

fn write(path: &Path, print: &Print, kept: Vec<Kept>) {
    let (open, tab, tabs, _) = print;
    if tabs.is_empty() {
        let _ = std::fs::remove_file(path);
        return;
    }
    let panes: serde_json::Map<String, Value> = kept
        .into_iter()
        .map(|(id, shell, cwd, screen)| {
            let text = screen.lock().ok().and_then(|mut s| s.saved(ROWS));
            let v = json!({
                "shell": shell_value(&shell),
                "cwd": cwd.map(|d| d.to_string_lossy().into_owned()),
                "text": text,
            });
            (id.to_string(), v)
        })
        .collect();
    let tabs: Vec<Value> = tabs
        .iter()
        .map(|t| json!({ "tree": t.tree.to_value(), "active": t.active }))
        .collect();
    let v = json!({ "open": open, "tab": tab, "tabs": tabs, "panes": panes });
    let _ = put(path, v.to_string().as_bytes());
}

/// Writes the file whole or not at all, for this user's eyes only: the
/// output of commands is in it.
fn put(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let part = path.with_extension("part");
    let _ = std::fs::remove_file(&part);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut f = o.open(&part)?;
    f.write_all(bytes)?;
    drop(f);
    std::fs::rename(&part, path)
}

/// The panes and tabs of a file, for what of it can still be read.
#[allow(clippy::type_complexity)]
fn read(v: &Value) -> Option<(Vec<(u64, Shell, Option<PathBuf>, Option<String>)>, Vec<Tab>)> {
    let mut tabs = Vec::new();
    let mut panes = Vec::new();
    for t in v["tabs"].as_array()? {
        let Some(mut tree) = Node::from_value(&t["tree"]) else {
            continue;
        };
        let mut gone = false;
        for id in tree.panes() {
            let p = &v["panes"][id.to_string()];
            let new = panes.iter().all(|x: &(u64, _, _, _)| x.0 != id);
            match shell_from(&p["shell"]).filter(|_| new) {
                Some(shell) => panes.push((
                    id,
                    shell,
                    p["cwd"].as_str().map(PathBuf::from),
                    p["text"].as_str().map(str::to_owned),
                )),
                None => match tree.clone().without(id) {
                    Some(rest) => tree = rest,
                    None => gone = true,
                },
            }
        }
        if gone {
            continue;
        }
        let ids = tree.panes();
        let active = t["active"].as_u64().filter(|a| ids.contains(a));
        tabs.push(Tab {
            active: active.unwrap_or(ids[0]),
            tree,
        });
    }
    (!tabs.is_empty()).then_some((panes, tabs))
}

/// Once per frame: reads the terminals of the last session, and writes
/// those of this one now and then.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if !app.terminal.store.loaded {
        app.terminal.store.loaded = true;
        if wanted(app) {
            clean_up();
            let v = std::fs::read_to_string(file(app))
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok());
            if let Some(v) = v {
                app.terminal.open |= v["open"].as_bool().unwrap_or(false);
                app.terminal.store.waiting = Some(v);
            }
        }
        return;
    }
    let store = &app.terminal.store;
    let now = ctx.input(|i| i.time);
    if store.waiting.is_some() || now < store.next {
        return;
    }
    if app.terminal.panes.is_empty() && store.written.is_none() || !wanted(app) {
        return;
    }
    if store.writer.as_ref().is_some_and(|w| !w.is_finished()) {
        return;
    }
    let (print, kept) = keep(app);
    if app.terminal.store.written.as_ref() == Some(&print) {
        return;
    }
    let path = file(app);
    let store = &mut app.terminal.store;
    store.next = now + EVERY;
    store.written = Some(print.clone());
    store.writer = Some(std::thread::spawn(move || write(&path, &print, kept)));
}

/// Files of sessions that are long gone.
fn clean_up() {
    let Ok(list) = std::fs::read_dir(dir()) else {
        return;
    };
    for f in list.flatten() {
        let old = f
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|m| m.elapsed().is_ok_and(|e| e > OLD));
        if old && f.path().extension().is_some_and(|e| e == "json") {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

/// Starts the shells of the last session, when they are first needed.
pub fn bring_back(app: &mut App, ctx: &egui::Context) {
    let Some(v) = app.terminal.store.waiting.take() else {
        return;
    };
    let Some((panes, mut tabs)) = read(&v) else {
        return;
    };
    let mut started = Vec::new();
    for (id, shell, cwd, text) in panes {
        let text = text.filter(|t| !t.is_empty()).map(|t| {
            // where the new shell begins, once however often it comes back
            if t.trim_end_matches("\x1b[m").ends_with(RESTORED) {
                t
            } else {
                format!("{t}\x1b[m\n\x1b[2m{RESTORED}\x1b[m")
            }
        });
        match new_pane(app, ctx, cwd, &shell, Size::default(), text.as_deref()) {
            Ok(p) => started.push((id, p)),
            Err(e) => {
                app.notify(ctx, format!("{} could not start: {e}", shell.name));
                tabs = tabs
                    .into_iter()
                    .filter_map(|t| {
                        let tree = t.tree.without(id)?;
                        let ids = tree.panes();
                        Some(Tab {
                            active: if ids.contains(&t.active) {
                                t.active
                            } else {
                                ids[0]
                            },
                            tree,
                        })
                    })
                    .collect();
            }
        }
    }
    let tab = v["tab"].as_u64().unwrap_or(0) as usize;
    app.terminal.restore(started, tabs, tab);
}

/// The window closes.
pub fn save_now(app: &mut App) {
    if let Some(w) = app.terminal.store.writer.take() {
        let _ = w.join();
    }
    let store = &app.terminal.store;
    // not shown in this run: the file stays as it is
    if !store.loaded || store.waiting.is_some() || !wanted(app) {
        return;
    }
    if app.terminal.panes.is_empty() && store.written.is_none() {
        // the last terminal was closed, or there was none
        let _ = std::fs::remove_file(file(app));
        return;
    }
    let (print, kept) = keep(app);
    write(&file(app), &print, kept);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn written_and_read() {
        let dir = std::env::temp_dir().join(format!("nex-terminals-{}", std::process::id()));
        let path = dir.join("a.json");
        let shell = |n: &str| Shell {
            name: n.into(),
            kind: Kind::Program(vec![format!("/bin/{n}")]),
            default: false,
        };
        let screen = |t: &str| {
            let mut s = Screen::new(5, 20);
            s.feed(t.as_bytes());
            Arc::new(Mutex::new(s))
        };
        let mut tree = Node::Pane(1);
        tree.split(1, 2, true);
        let tabs = vec![Tab { tree, active: 2 }];
        let print: Print = (true, 0, tabs.clone(), Vec::new());
        let wsl = Shell {
            name: "WSL: U".into(),
            kind: Kind::Wsl(Some("U".into())),
            default: false,
        };
        let kept = vec![
            (1, shell("bash"), Some("/tmp".into()), screen("hello")),
            (2, wsl.clone(), None, screen("")),
        ];
        write(&path, &print, kept);
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let (panes, back) = read(&v).unwrap();
        assert_eq!(back, tabs);
        assert_eq!(
            panes[0],
            (
                1,
                shell("bash"),
                Some("/tmp".into()),
                Some("hello".to_string())
            )
        );
        assert_eq!(panes[1].1, wsl);
        // a terminal that cannot be read is left out
        let mut v = v;
        v["panes"]["2"]["shell"] = Value::Null;
        let (panes, back) = read(&v).unwrap();
        assert_eq!(panes.len(), 1);
        assert_eq!(back[0].tree, Node::Pane(1));
        assert_eq!(back[0].active, 1);
        // no terminals: no file
        write(&path, &(true, 0, Vec::new(), Vec::new()), Vec::new());
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
