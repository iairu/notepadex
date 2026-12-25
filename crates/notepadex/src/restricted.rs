//! Restricted Mode: a project's own code (its tasks, tests, formatters and
//! what is debugged) opens the project and the installed tools, not the
//! rest of the user's files. The system keeps it to that
//! ([`nex_fence::Limits`]).
//!
//! * It holds in folders that are not trusted (crate::trust), or in all, or
//!   only where the user says so: Run > Restricted Mode. A choice about a
//!   folder counts for those inside too, until one has its own.
//! * Where the system cannot do it, code of a folder that is just not
//!   trusted runs without, as the user started it by hand. Where the user
//!   chose Restricted Mode, it does not run then.
//! * What the project's files say never opens anything: not a task's
//!   folder, program or variables.
//! * The choices are in `restricted.json` in this computer's settings
//!   folder, never in a synced one.
//!
//! Terminals and notebooks are not restricted, nor is what runs on servers,
//! in WSL and in dev containers.
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

use crate::app::App;
use nex_fence::{Folder, Limits};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const CMD_RESTRICTED: i32 = 928_130;
pub const TITLE: &str = "Restricted Mode...";

/// Said of what runs restricted.
pub const ABOUT: &str =
    "Runs restricted: it opens the project and installed tools, not your other files.";
/// And when it failed.
pub const HINT: &str =
    "It ran restricted, without your other files. If it needs them, see Run > Restricted Mode.";
pub const HINT_AFTER: &str = " (it ran restricted: see Run > Restricted Mode)";

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    (!crate::platform::IS_WEB)
        .then(|| {
            (
                "Restricted Mode: What This Project's Code May Open".to_string(),
                CMD_RESTRICTED,
            )
        })
        .into_iter()
}

// ----- the choices ----------------------------------------------------------

/// Where code runs restricted when nothing was chosen for its folder.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum When {
    #[default]
    Untrusted,
    Always,
    Never,
}

impl When {
    const ALL: [(When, &'static str, &'static str); 3] = [
        (When::Untrusted, "untrusted", "In folders I do not trust"),
        (When::Always, "always", "In every folder"),
        (When::Never, "never", "Only in folders I choose"),
    ];
}

/// What was chosen for a folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Choice {
    restricted: Option<bool>,
    /// What else its code may open.
    open: Vec<Folder>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Choices {
    when: When,
    folders: BTreeMap<PathBuf, Choice>,
}

/// Why a folder's code runs restricted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Why {
    NotTrusted,
    /// The user wants it so.
    Chosen,
}

impl Choices {
    /// Whether the code of `folder` runs restricted.
    fn about(&self, folder: &Path, trusted: bool) -> Option<Why> {
        let own = folder
            .ancestors()
            .find_map(|a| self.folders.get(a)?.restricted);
        match (own, self.when) {
            (Some(false), _) => None,
            (Some(true), _) | (None, When::Always) => Some(Why::Chosen),
            (None, When::Untrusted) => (!trusted).then_some(Why::NotTrusted),
            (None, When::Never) => None,
        }
    }

    /// What the user opened to the code of `folder`.
    fn open(&self, folder: &Path) -> Vec<Folder> {
        let choices = folder.ancestors().filter_map(|a| self.folders.get(a));
        choices.flat_map(|c| c.open.iter().cloned()).collect()
    }
}

fn parse(text: &str) -> Choices {
    let v: Value = serde_json::from_str(text).unwrap_or_default();
    let when = When::ALL.iter().find(|w| v["when"] == w.1);
    let folders = v["folders"].as_object().into_iter().flatten();
    let open = |v: &Value| -> Vec<Folder> {
        let list = v["open"].as_array().into_iter().flatten();
        list.filter_map(|f| {
            Some(Folder {
                path: PathBuf::from(f["path"].as_str()?),
                write: f["write"] == true,
            })
        })
        .collect()
    };
    Choices {
        when: when.map(|w| w.0).unwrap_or_default(),
        folders: folders
            .map(|(k, v)| {
                let choice = Choice {
                    restricted: v["restricted"].as_bool(),
                    open: open(v),
                };
                (PathBuf::from(k), choice)
            })
            .collect(),
    }
}

fn to_text(c: &Choices) -> String {
    let when = When::ALL.iter().find(|w| w.0 == c.when).map(|w| w.1);
    let folders: serde_json::Map<String, Value> = (c.folders.iter())
        .map(|(k, c)| {
            let open: Vec<Value> = (c.open.iter())
                .map(|f| json!({ "path": f.path.to_string_lossy(), "write": f.write }))
                .collect();
            let v = json!({ "restricted": c.restricted, "open": open });
            (k.to_string_lossy().into_owned(), v)
        })
        .collect();
    serde_json::to_string_pretty(&json!({ "when": when, "folders": folders })).unwrap_or_default()
}

fn file() -> PathBuf {
    #[cfg(not(target_arch = "wasm32"))]
    let dir = crate::app::local_config_dir();
    #[cfg(target_arch = "wasm32")]
    let dir = crate::app::config_dir();
    dir.join("restricted.json")
}

/// The choices, or why the file with them cannot be read: then nothing is
/// known about what the user wants.
fn load() -> Result<Choices, String> {
    match std::fs::read_to_string(file()) {
        Ok(text) => Ok(parse(&text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Choices::default()),
        Err(e) => Err(format!("{}: {e}", file().display())),
    }
}

// ----- for what starts code ----------------------------------------------------

/// What the code of a project may open when it starts now, `None` when it
/// runs without limits, or why it must not run. `places` are the project's
/// folder and, when that is another, the one it runs in; `tools` the
/// variables of the project's toolchains.
pub fn limits(
    app: &App,
    places: &[&Path],
    tools: &[(String, String)],
) -> Result<Option<Limits>, String> {
    let choices = load()?;
    let mut limits = Limits::default();
    let mut why = None;
    let mut trusted = true;
    for (i, place) in places.iter().enumerate() {
        // (what is on a server runs there)
        if !place.is_absolute() || nex_core::ssh::locate(place).is_some() {
            continue;
        }
        let folder = crate::trust::folder_of(app, place);
        let trusts = crate::trust::is_trusted(&folder);
        let key = crate::trust::real(&folder);
        let about = choices.about(&key, trusts);
        if about == Some(Why::NotTrusted) {
            crate::trust::held(&folder, "running its code without limits");
        }
        if about.is_some() {
            trusted &= trusts;
            why = why.filter(|w| *w == Why::Chosen).or(about);
        }
        // the project itself, and another folder when its code runs there
        if i == 0 || about.is_some() {
            limits.folders.extend(choices.open(&key));
            limits.projects.push(folder);
        }
    }
    let Some(why) = why else {
        return Ok(None);
    };
    if let Err(e) = nex_fence::support() {
        return match why {
            Why::NotTrusted => Ok(None),
            Why::Chosen => Err(format!(
                "This project's code runs in Restricted Mode only, which does not work here: {e} See Run > Restricted Mode."
            )),
        };
    }
    // (a project can name any folder as its tools')
    if trusted {
        limits.tools = tools
            .iter()
            .filter(|(k, _)| k == "PATH" || nex_fence::is_tool(k))
            .cloned()
            .collect();
    }
    Ok(Some(limits))
}

/// Whether the code of the project in `place` runs restricted now.
pub fn restricts(app: &App, place: &Path) -> bool {
    if !place.is_absolute() || nex_core::ssh::locate(place).is_some() {
        return false;
    }
    let folder = crate::trust::folder_of(app, place);
    let trusts = crate::trust::is_trusted(&folder);
    let about = load().map(|c| c.about(&crate::trust::real(&folder), trusts));
    match about {
        Ok(None) => false,
        Ok(Some(Why::NotTrusted)) => nex_fence::support().is_ok(),
        _ => true,
    }
}

// ----- the window --------------------------------------------------------------

#[derive(Default)]
pub struct Window {
    open: bool,
    /// The project it is about.
    folder: Option<PathBuf>,
    /// The choices as last read, and when: other windows change them too.
    read: Option<(Instant, Choices)>,
}

pub fn run(app: &mut App, ctx: &egui::Context) {
    if crate::platform::IS_WEB {
        app.notify(ctx, "The web app starts no programs");
        return;
    }
    let folder = crate::trust::active_folder(app);
    app.restricted = Window {
        open: true,
        folder: folder.filter(|f| nex_core::ssh::locate(f).is_none()),
        read: None,
    };
}

/// Changes the choices in the file, with what other windows wrote.
fn change(app: &mut App, ctx: &egui::Context, with: impl FnOnce(&mut Choices)) {
    let path = file();
    let written = load().and_then(|mut c| {
        with(&mut c);
        c.folders
            .retain(|_, c| c.restricted.is_some() || !c.open.is_empty());
        path.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|_| nex_core::safe_write::write(path.clone(), to_text(&c)))
            .map_err(|e| format!("{}: {e}", path.display()))
    });
    if let Err(e) = written {
        app.notify(ctx, e);
    }
    app.restricted.read = None;
}

/// What was clicked in the window.
enum Act {
    When(When),
    /// For a folder: restricted, not, or as the others.
    Folder(PathBuf, Option<bool>),
    Open(PathBuf, Vec<Folder>),
    AddFolder(PathBuf),
    Access,
}

pub fn frame(app: &mut App, ctx: &egui::Context) {
    if !app.restricted.open {
        return;
    }
    let old = |r: &(Instant, Choices)| r.0.elapsed() > Duration::from_secs(1);
    if app.restricted.read.as_ref().is_none_or(old) {
        match load() {
            Ok(c) => app.restricted.read = Some((Instant::now(), c)),
            Err(e) => {
                app.restricted.open = false;
                app.notify(ctx, e);
                return;
            }
        }
    }
    let choices = app.restricted.read.clone().map(|r| r.1).unwrap_or_default();
    let folder = app.restricted.folder.clone();
    let mut open = true;
    let act = crate::os_window::simple(
        ctx,
        "restricted-mode",
        "Restricted Mode",
        560.0,
        &mut open,
        |ui| contents(ui, &choices, folder.as_deref()),
    );
    app.restricted.open = open;
    match act.flatten() {
        None => {}
        Some(Act::When(w)) => change(app, ctx, |c| c.when = w),
        Some(Act::Folder(f, restricted)) => change(app, ctx, |c| {
            c.folders.entry(f).or_default().restricted = restricted;
        }),
        Some(Act::Open(f, list)) => change(app, ctx, |c| {
            c.folders.entry(f).or_default().open = list;
        }),
        Some(Act::AddFolder(f)) => {
            crate::platform::pick_folder_then(app, ctx, |app, ctx, dir| {
                change(app, ctx, |c| {
                    let open = &mut c.folders.entry(f).or_default().open;
                    if !open.iter().any(|o| o.path == dir) {
                        open.push(Folder {
                            path: dir,
                            write: false,
                        });
                    }
                });
            });
        }
        Some(Act::Access) => crate::fence::run(app, ctx),
    }
}

fn contents(ui: &mut egui::Ui, choices: &Choices, folder: Option<&Path>) -> Option<Act> {
    let mut act = None;
    ui.label("In Restricted Mode, a project's tasks, tests and formatters, and the programs you debug, open the project and the tools installed on this computer. The rest of your files stays closed to them.");
    ui.add_space(6.0);
    match nex_fence::support() {
        Err(_) if cfg!(windows) => {
            ui.label("Windows needs a user account for this first. Until it is set up, code of folders you do not trust runs without limits.");
            if ui.button("Set Up in Program Access...").clicked() {
                act = Some(Act::Access);
            }
        }
        Err(why) => {
            ui.label("It does not work on this computer. Code of folders you do not trust runs without limits.");
            ui.label(why);
        }
        Ok(()) if !nex_fence::services_closed() => {
            ui.label("On this computer, code that means harm can still ask the desktop's services to start a program without limits: the system does not let NotepadEX close them.");
        }
        Ok(()) => {}
    }
    ui.add_space(10.0);
    ui.strong("Use Restricted Mode");
    for (when, _, label) in When::ALL {
        if ui.radio(choices.when == when, label).clicked() {
            act = Some(Act::When(when));
        }
    }
    if let Some(folder) = folder {
        let key = crate::trust::real(folder);
        let trusted = crate::trust::is_trusted(folder);
        let own = choices.folders.get(&key).cloned().unwrap_or_default();
        ui.add_space(10.0);
        ui.strong("This project");
        let name = key.display().to_string();
        ui.add(egui::Label::new(&name).truncate())
            .on_hover_text(&name);
        let mut on = choices.about(&key, trusted).is_some();
        if ui
            .checkbox(&mut on, "Run this project's code in Restricted Mode")
            .changed()
        {
            act = Some(Act::Folder(key.clone(), Some(on)));
        }
        ui.weak(if trusted {
            "You trust this folder."
        } else {
            "You do not trust this folder (File > Trusted Folders)."
        });
        ui.add_space(6.0);
        ui.label("Its code may also open:");
        let mut list = own.open.clone();
        let mut remove = None;
        egui::ScrollArea::vertical()
            .id_salt("open")
            .max_height(120.0)
            .show(ui, |ui| {
                for (i, f) in list.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        let name = f.path.display().to_string();
                        let button = ui.button("Remove");
                        crate::a11y::rename(&button, &format!("Remove: {name}"));
                        if button.clicked() {
                            remove = Some(i);
                        }
                        let tick = ui.checkbox(&mut f.write, "May change it");
                        crate::a11y::rename(&tick, &format!("May change it: {name}"));
                        ui.add(egui::Label::new(&name).truncate())
                            .on_hover_text(&name);
                    });
                }
            });
        if let Some(i) = remove {
            list.remove(i);
        }
        if list != own.open {
            act = Some(Act::Open(key.clone(), list));
        }
        if ui.button("Allow a Folder...").clicked() {
            act = Some(Act::AddFolder(key));
        }
    }
    let chosen = choices.folders.iter();
    let chosen: Vec<(&PathBuf, bool)> = chosen
        .filter_map(|(f, c)| Some((f, c.restricted?)))
        .collect();
    if !chosen.is_empty() {
        ui.add_space(10.0);
        ui.strong("Folders you chose");
        egui::ScrollArea::vertical()
            .id_salt("chosen")
            .max_height(140.0)
            .show(ui, |ui| {
                for (f, restricted) in chosen {
                    ui.horizontal(|ui| {
                        let name = f.display().to_string();
                        let button = ui.button("Forget").on_hover_text("As in other folders");
                        crate::a11y::rename(&button, &format!("Forget: {name}"));
                        if button.clicked() {
                            act = Some(Act::Folder(f.clone(), None));
                        }
                        let mut on = restricted;
                        let tick = ui.checkbox(&mut on, "Restricted");
                        crate::a11y::rename(&tick, &format!("Restricted: {name}"));
                        if tick.changed() {
                            act = Some(Act::Folder(f.clone(), Some(on)));
                        }
                        ui.add(egui::Label::new(&name).truncate())
                            .on_hover_text(&name);
                    });
                }
            });
    }
    act
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_are_kept() {
        assert_eq!(parse(""), Choices::default());
        let mut c = Choices {
            when: When::Never,
            ..Default::default()
        };
        let choice = Choice {
            restricted: Some(true),
            open: vec![Folder {
                path: "/data".into(),
                write: true,
            }],
        };
        c.folders.insert("/p".into(), choice);
        c.folders.insert("/q".into(), Choice::default());
        assert_eq!(parse(&to_text(&c)), c);
    }

    #[test]
    fn the_closest_choice_counts() {
        let mut c = Choices::default();
        let p = Path::new("/a/b/c");
        assert_eq!(c.about(p, false), Some(Why::NotTrusted));
        assert_eq!(c.about(p, true), None);
        c.when = When::Always;
        assert_eq!(c.about(p, true), Some(Why::Chosen));
        let chosen = |on| Choice {
            restricted: Some(on),
            ..Default::default()
        };
        c.folders.insert("/a".into(), chosen(false));
        assert_eq!(c.about(p, false), None);
        c.folders.insert("/a/b".into(), chosen(true));
        assert_eq!(c.about(p, true), Some(Why::Chosen));
        c.when = When::Never;
        assert_eq!(c.about(Path::new("/other"), false), None);
    }
}
