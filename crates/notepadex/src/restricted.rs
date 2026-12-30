//! Restricted Mode: a project's own code (its tasks, tests, formatters and
//! what is debugged), and the terminals and notebooks opened in it, open the
//! project and the installed tools, not the rest of the user's files, and
//! connect to no site the user did not allow. The system keeps it to that
//! ([`nex_fence::Limits`]).
//!
//! * It holds in folders that are not trusted (crate::trust), or in all, or
//!   only where the user says so: Run > Restricted Mode. A choice about a
//!   folder counts for those inside too, until one has its own.
//! * Where the system cannot do it, code of a folder that is just not
//!   trusted runs without, as the user started it by hand. Where the user
//!   chose Restricted Mode, it does not run then.
//! * The same for the sites, where the system can do the one and not the
//!   other. When the code asks for a site, a notice offers to allow it
//!   (crate::connections).
//! * What the project's files say never opens anything: not a task's
//!   folder, program or variables.
//! * The choices are in `restricted.json` in this computer's settings
//!   folder, never in a synced one.
//!
//! A terminal that is shared with others (crate::collab) has limits of its
//! own ([`limits_shared`]), whatever was chosen here: the shared folder, and
//! sites that are kept apart from those of the project's code.
//!
//! What runs on servers, in WSL and in dev containers is kept to the same, by
//! a program that NotepadEX brings there ([`there`], [`limits_there`]).
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

#[cfg(not(target_arch = "wasm32"))]
pub mod there;

use crate::app::App;
use nex_core::ssh::Server;
#[cfg(not(target_arch = "wasm32"))]
use nex_fence::there::OnServer;
use nex_fence::there::Support;
use nex_fence::{Folder, Limits};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use web_time::Instant;

pub const CMD_RESTRICTED: i32 = 928_130;
pub const TITLE: &str = "Restricted Mode...";

/// Said of what runs restricted.
pub const ABOUT: &str =
    "Runs restricted: it opens the project and installed tools, not your other files, and asks before it connects to a site.";
/// And when it failed.
pub const HINT: &str =
    "It ran restricted, without your other files and without sites you did not allow. If it needs them, see Run > Restricted Mode.";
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
    /// Whether it may connect to any site.
    any_site: Option<bool>,
    /// The sites it may connect to, each as [`nex_fence::site`] gives it.
    sites: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Choices {
    when: When,
    /// Whether it is also about terminals and notebooks.
    typed: bool,
    folders: BTreeMap<PathBuf, Choice>,
    /// The sites of terminals shared with others, by the shared folder.
    shared: BTreeMap<String, SharedSites>,
}

/// The sites that others reach from a shared terminal.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SharedSites {
    pub any: bool,
    /// Each as [`nex_fence::site`] gives it.
    pub list: Vec<String>,
}

/// What the ids ([`nex_fence::Sites::id`]) of shared terminals start with;
/// the shared folder follows, if there is one.
const SHARED: &str = "shared-terminal:";

impl Default for Choices {
    fn default() -> Choices {
        Choices {
            when: When::default(),
            typed: true,
            folders: BTreeMap::new(),
            shared: BTreeMap::new(),
        }
    }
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

    /// The sites of [`nex_fence::Sites::id`], `None` for any.
    fn sites_of(&self, id: &str) -> Option<Vec<String>> {
        match id.strip_prefix(SHARED) {
            Some(folder) => {
                let s = self.shared.get(folder).cloned().unwrap_or_default();
                (!s.any).then_some(s.list)
            }
            None => self.sites(Path::new(id)),
        }
    }

    /// The sites the code of `folder` may connect to, `None` for any.
    fn sites(&self, folder: &Path) -> Option<Vec<String>> {
        let choices = || folder.ancestors().filter_map(|a| self.folders.get(a));
        if choices().find_map(|c| c.any_site) == Some(true) {
            return None;
        }
        let mut sites: Vec<String> = Vec::new();
        for s in choices().flat_map(|c| &c.sites) {
            if !sites.contains(s) {
                sites.push(s.clone());
            }
        }
        Some(sites)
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
    let sites = |v: &Value| -> Vec<String> {
        let list = v["sites"].as_array().into_iter().flatten();
        list.filter_map(|s| nex_fence::site(s.as_str()?)).collect()
    };
    let shared = v["sharedTerminals"].as_object().into_iter().flatten();
    Choices {
        when: when.map(|w| w.0).unwrap_or_default(),
        typed: v["terminalsAndNotebooks"].as_bool().unwrap_or(true),
        folders: folders
            .map(|(k, v)| {
                let choice = Choice {
                    restricted: v["restricted"].as_bool(),
                    open: open(v),
                    any_site: v["anySite"].as_bool(),
                    sites: sites(v),
                };
                (PathBuf::from(k), choice)
            })
            .collect(),
        shared: shared
            .map(|(k, v)| {
                let any = v["anySite"] == true;
                let list = sites(v);
                (k.clone(), SharedSites { any, list })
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
            let v = json!({
                "restricted": c.restricted, "open": open, "anySite": c.any_site, "sites": c.sites,
            });
            (k.to_string_lossy().into_owned(), v)
        })
        .collect();
    let shared: serde_json::Map<String, Value> = (c.shared.iter())
        .map(|(k, s)| (k.clone(), json!({ "anySite": s.any, "sites": s.list })))
        .collect();
    let all = json!({
        "when": when, "terminalsAndNotebooks": c.typed, "folders": folders,
        "sharedTerminals": shared,
    });
    serde_json::to_string_pretty(&all).unwrap_or_default()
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

/// The limits of code that starts now, before it is known what the system it
/// runs on can do.
struct Start {
    limits: Limits,
    why: Why,
    /// The folder whose sites count.
    key: PathBuf,
    trusted: bool,
}

impl Start {
    /// `None` when it runs without limits. `here`: whether a place counts for
    /// where the code runs.
    fn of(
        app: &App,
        choices: &Choices,
        places: &[&Path],
        here: impl Fn(&Path) -> bool,
    ) -> Option<Start> {
        let mut limits = Limits::default();
        let mut why = None;
        let mut of = None;
        let mut trusted = true;
        for (i, place) in places.iter().enumerate() {
            if !here(place) {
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
                of.get_or_insert_with(|| key.clone());
            }
            // the project itself, and another folder when its code runs there
            if i == 0 || about.is_some() {
                limits.folders.extend(choices.open(&key));
                limits.projects.push(folder);
            }
        }
        Some(Start {
            limits,
            why: why?,
            key: of?,
            trusted,
        })
    }

    /// Where files cannot be closed, because of `e`: it runs without limits,
    /// or not at all.
    fn without(&self, e: &str) -> Result<Option<Limits>, String> {
        match self.why {
            Why::NotTrusted => Ok(None),
            Why::Chosen => Err(format!(
                "This project's code runs in Restricted Mode only, which does not work here: {e} See Run > Restricted Mode."
            )),
        }
    }

    /// Whether its sites are limited, where the system `can` do that or not.
    fn limit_sites(&self, can: Result<(), String>) -> Result<bool, String> {
        match (can, self.why) {
            (Ok(()), _) => Ok(true),
            (Err(_), Why::NotTrusted) => Ok(false),
            (Err(e), Why::Chosen) => Err(format!(
                "This project's code may only connect to the sites you allow, which cannot be kept up here: {e} To run it all the same, choose Any site in Run > Restricted Mode."
            )),
        }
    }
}

/// What the code of a project may open when it starts now, `None` when it
/// runs without limits, or why it must not run. `places` are the project's
/// folder and, when that is another, the one it runs in; `tools` the
/// variables of the project's toolchains.
pub fn limits(
    app: &App,
    places: &[&Path],
    tools: &[(String, String)],
) -> Result<Option<Limits>, String> {
    // (what is on a server runs there: limits_there)
    let here = |p: &Path| p.is_absolute() && nex_core::ssh::locate(p).is_none();
    limits_here(app, places, tools, here)
}

fn limits_here(
    app: &App,
    places: &[&Path],
    tools: &[(String, String)],
    here: impl Fn(&Path) -> bool,
) -> Result<Option<Limits>, String> {
    let choices = load()?;
    let Some(mut start) = Start::of(app, &choices, places, here) else {
        return Ok(None);
    };
    if let Err(e) = nex_fence::support() {
        return start.without(&e);
    }
    if let Some(list) = choices.sites(&start.key) {
        if start.limit_sites(nex_fence::code_sites_support())? {
            start.limits.sites = Some(nex_fence::Sites {
                name: name_of(&start.key),
                id: start.key.to_string_lossy().into_owned(),
                list,
            });
        }
    }
    // (a project can name any folder as its tools')
    if start.trusted {
        start.limits.tools = tools
            .iter()
            .filter(|(k, _)| k == "PATH" || nex_fence::is_tool(k))
            .cloned()
            .collect();
    }
    Ok(Some(start.limits))
}

/// The same for code that runs on `server`, a WSL distro or a dev container
/// too. What starts there goes through [`Limits::there`].
#[cfg(not(target_arch = "wasm32"))]
pub fn limits_there(
    app: &App,
    server: &Server,
    places: &[&Path],
) -> Result<Option<Limits>, String> {
    start_there(app, &load()?, server, places, false)
}

/// The same for a terminal or a notebook in `place`, which is on `server`.
#[cfg(not(target_arch = "wasm32"))]
pub fn limits_typed_there(
    app: &App,
    server: &Server,
    place: &Path,
) -> Result<Option<Limits>, String> {
    let choices = load()?;
    if !choices.typed {
        return Ok(None);
    }
    start_there(app, &choices, server, &[place], true)
}

#[cfg(not(target_arch = "wasm32"))]
fn start_there(
    app: &App,
    choices: &Choices,
    server: &Server,
    places: &[&Path],
    typed: bool,
) -> Result<Option<Limits>, String> {
    let on = |p: &Path| nex_core::there::path_on(server, p);
    let Some(mut start) = Start::of(app, choices, places, |p| on(p).is_some()) else {
        return Ok(None);
    };
    if !there::built() {
        return start.without("This build of NotepadEX does not have the program for servers.");
    }
    let named = |p: &PathBuf| on(p).map_or_else(|| p.clone(), PathBuf::from);
    start.limits.projects = start.limits.projects.iter().map(named).collect();
    for f in &mut start.limits.folders {
        f.path = named(&f.path);
    }
    start.limits.server = Some(OnServer {
        must: start.why == Why::Chosen,
        not_at_home: typed,
    });
    there::prepare(server, || {});
    // what is not known yet, the server decides when it starts
    let known = there::support(server).and_then(Result::ok);
    if let Some(known) = &known {
        if known.frees(&start.limits) {
            return Ok(None);
        }
        if let Err(e) = &known.files {
            return start.without(e);
        }
    }
    if let Some(list) = choices.sites(&start.key) {
        if start.limit_sites(known.map_or(Ok(()), |k| k.sites))? {
            let id = start.key.to_string_lossy().into_owned();
            nex_fence::set_code_sites(&id, Some(list.clone()));
            there::follow(server, &id, Some(list.clone()));
            let label = nex_core::there::label(server);
            start.limits.sites = Some(nex_fence::Sites {
                name: format!("{} on {label}", name_of(&start.key)),
                id,
                list,
            });
        }
    }
    Ok(Some(start.limits))
}

/// What an earlier NotepadEX started on `server` with `limits` still runs:
/// it hears of the sites again.
#[cfg(not(target_arch = "wasm32"))]
pub fn still_there(server: &Server, limits: &Limits) {
    there::prepare(server, || {});
    let Some(sites) = &limits.sites else { return };
    // what was chosen in the meantime
    let now = sites_now(&sites.id).unwrap_or_else(|| Some(sites.list.clone()));
    nex_fence::set_code_sites(&sites.id, now.clone());
    there::follow(server, &sites.id, now);
}

/// Whether what started on `server` with `limits` runs without them, as the
/// server cannot keep them up or the project is the home folder there.
#[cfg(not(target_arch = "wasm32"))]
pub fn ran_free(server: &Server, limits: &Limits) -> bool {
    let known = there::support(server).and_then(Result::ok);
    known.is_some_and(|k| k.frees(limits))
}

/// The same for a terminal or a notebook in `place`.
pub fn limits_typed(
    app: &App,
    place: &Path,
    tools: &[(String, String)],
) -> Result<Option<Limits>, String> {
    if !load()?.typed || nex_core::wsl::locate(place).is_some() {
        return Ok(None);
    }
    // the home folder is no project: all of it would be open
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let folder = crate::trust::real(&crate::trust::folder_of(app, place));
    if home.is_some_and(|h| crate::trust::real(Path::new(&h)).starts_with(folder)) {
        return Ok(None);
    }
    // (a kernel of this computer may run a notebook of a server)
    limits_here(app, &[place], tools, Path::is_absolute)
}

/// What the code of a project is called in the log of connections.
fn name_of(folder: &Path) -> String {
    let name = folder.file_name().unwrap_or(folder.as_os_str());
    crate::said!("Code of {}", name.to_string_lossy())
}

/// Has the code of project `id` ([`nex_fence::Sites::id`]) connect to
/// `site` from now on.
pub fn allow_site(app: &mut App, ctx: &egui::Context, id: &str, site: String) {
    change(app, ctx, |c| {
        let sites = match id.strip_prefix(SHARED) {
            Some(folder) => &mut c.shared.entry(folder.into()).or_default().list,
            None => &mut c.folders.entry(id.into()).or_default().sites,
        };
        if !sites.contains(&site) {
            sites.push(site);
        }
    });
}

/// Tells the code that runs which sites it may connect to now.
fn publish(choices: &Choices) {
    for id in nex_fence::code_projects() {
        let sites = choices.sites_of(&id);
        #[cfg(not(target_arch = "wasm32"))]
        there::changed(&id, &sites);
        // (a kept terminal has its fence in a process of its own)
        #[cfg(not(target_arch = "wasm32"))]
        crate::terminal::sites_changed(&id, &sites);
        nex_fence::set_code_sites(&id, sites);
    }
}

/// The sites that the code of project `id` ([`nex_fence::Sites::id`]) may
/// connect to, `None` for any; nothing when that cannot be told now.
pub fn sites_now(id: &str) -> Option<Option<Vec<String>>> {
    Some(load().ok()?.sites_of(id))
}

// ----- shared terminals ----------------------------------------------------------

/// How a shared folder is named in the choices.
fn shared_key(folder: Option<&Path>) -> String {
    let real = |f| crate::trust::real(f).to_string_lossy().into_owned();
    folder.map(real).unwrap_or_default()
}

/// The sites that others reach from a terminal that is limited to `folder`.
pub fn shared_sites(folder: Option<&Path>) -> Result<SharedSites, String> {
    let c = load()?;
    Ok(c.shared
        .get(&shared_key(folder))
        .cloned()
        .unwrap_or_default())
}

/// Changes them, for the terminal that is shared already too.
pub fn set_shared_sites(
    app: &mut App,
    ctx: &egui::Context,
    folder: Option<&Path>,
    sites: SharedSites,
) {
    change(app, ctx, |c| {
        let key = shared_key(folder);
        if sites == SharedSites::default() {
            c.shared.remove(&key);
        } else {
            c.shared.insert(key, sites);
        }
    });
}

/// The limits of a terminal that is shared with others: it opens `folder`,
/// which may be on `server`, or only a home folder of its own without one.
/// `tools` are the variables of the folder's toolchains.
#[cfg(not(target_arch = "wasm32"))]
pub fn limits_shared(
    folder: Option<&Path>,
    server: Option<&Server>,
    tools: &[(String, String)],
) -> Result<Limits, String> {
    let sites = shared_sites(folder)?;
    let key = shared_key(folder);
    let id = format!("{SHARED}{key}");
    let guest = nex_fence::Guest {
        // (without a folder, nothing of an earlier one is to be there)
        id: if folder.is_some() {
            id.clone()
        } else {
            let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
            let now = now.map_or(0, |t| t.as_nanos());
            format!("{id}{}-{now}", std::process::id())
        },
        tty: None,
    };
    let name = match folder.and_then(Path::file_name) {
        Some(n) => format!("Shared terminal of {}", n.to_string_lossy()),
        None => crate::native_lang::ui("Shared terminal").into_owned(),
    };
    let mut limits = Limits {
        projects: folder.map(Path::to_path_buf).into_iter().collect(),
        guest: Some(guest),
        ..Default::default()
    };
    let list = (!sites.any).then_some(sites.list);
    if let Some(server) = server {
        if !there::built() {
            return Err("This build of NotepadEX does not have the program for servers.".into());
        }
        let on = |p: &PathBuf| nex_core::there::path_on(server, p).map(PathBuf::from);
        let there: Option<Vec<PathBuf>> = limits.projects.iter().map(on).collect();
        limits.projects = there.ok_or("The shared folder is not there.")?;
        limits.server = Some(OnServer {
            must: true,
            not_at_home: false,
        });
        there::prepare(server, || {});
        if let Some(list) = &list {
            nex_fence::set_code_sites(&id, Some(list.clone()));
            there::follow(server, &id, Some(list.clone()));
        }
    } else {
        nex_fence::guest_support()?;
        if list.is_some() {
            nex_fence::guest_sites_support()?;
        }
        // (a project can name any folder as its tools')
        if folder.is_some_and(crate::trust::is_trusted) {
            let named = |k: &String| k == "PATH" || nex_fence::is_tool(k);
            limits.tools = tools.iter().filter(|t| named(&t.0)).cloned().collect();
        }
    }
    limits.sites = list.map(|list| nex_fence::Sites { id, name, list });
    Ok(limits)
}

/// Whether the code of the project in `place` runs restricted now.
pub fn restricts(app: &App, place: &Path) -> bool {
    if !place.is_absolute() {
        return false;
    }
    let folder = crate::trust::folder_of(app, place);
    let trusts = crate::trust::is_trusted(&folder);
    let about = load().map(|c| c.about(&crate::trust::real(&folder), trusts));
    match about {
        Ok(None) => false,
        Ok(Some(Why::NotTrusted)) => match nex_core::ssh::locate(place) {
            #[cfg(not(target_arch = "wasm32"))]
            Some((server, _)) => {
                there::built()
                    && !matches!(there::support(&server), Some(Ok(s)) if s.files.is_err())
            }
            _ => nex_fence::support().is_ok(),
        },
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
    /// The sites as they are being typed.
    typed: String,
    /// A folder of the server, as it is being typed.
    path: String,
    /// When the file was looked at for what other windows changed, and its
    /// time then.
    checked: Option<Instant>,
    modified: Option<SystemTime>,
}

/// How often the file is looked at while code may be running.
const RECHECK: Duration = Duration::from_secs(2);

pub fn run(app: &mut App, ctx: &egui::Context) {
    if crate::platform::IS_WEB {
        app.notify(ctx, "The web app starts no programs");
        return;
    }
    let folder = crate::trust::active_folder(app);
    app.restricted = Window {
        open: true,
        folder,
        ..Default::default()
    };
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(server) = app.restricted.folder.as_deref().and_then(server_of) {
        let ctx = ctx.clone();
        there::prepare(&server, move || ctx.request_repaint());
    }
}

/// The server the code of `folder` runs on, when that is not this computer.
fn server_of(folder: &Path) -> Option<Server> {
    nex_core::there::locate(folder).map(|(server, _)| server)
}

/// The system the code of the project runs on.
struct System {
    /// As the window calls it.
    name: String,
    server: Option<Server>,
    /// `None` until it is known.
    can: Option<Support>,
}

fn system_of(folder: Option<&Path>) -> System {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(server) = folder.and_then(server_of) {
        let can = if there::built() {
            there::support(&server).map(|s| s.unwrap_or_else(|e| Support::none(&e)))
        } else {
            Some(Support::none(
                "This build of NotepadEX does not have the program for servers.",
            ))
        };
        return System {
            name: nex_core::there::label(&server),
            server: Some(server),
            can,
        };
    }
    #[cfg(target_arch = "wasm32")]
    let _ = folder;
    System {
        name: "this computer".into(),
        server: None,
        can: Some(Support {
            files: nex_fence::support(),
            sites: nex_fence::code_sites_support(),
            sites_hold: nex_fence::code_sites_hold(),
            services_closed: nex_fence::services_closed(),
            home: String::new(),
        }),
    }
}

/// Changes the choices in the file, with what other windows wrote.
fn change(app: &mut App, ctx: &egui::Context, with: impl FnOnce(&mut Choices)) {
    let path = file();
    let written = load().and_then(|mut c| {
        with(&mut c);
        c.folders.retain(|_, c| *c != Choice::default());
        path.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|_| nex_core::safe_write::write(path.clone(), to_text(&c)))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        publish(&c);
        Ok(())
    });
    if let Err(e) = written {
        app.notify(ctx, e);
    }
    app.restricted.read = None;
}

/// What was clicked in the window.
enum Act {
    When(When),
    Typed(bool),
    /// For a folder: restricted, not, or as the others.
    Folder(PathBuf, Option<bool>),
    Open(PathBuf, Vec<Folder>),
    AddFolder(PathBuf),
    AnySite(PathBuf, bool),
    Sites(PathBuf, Vec<String>),
    Access,
    #[cfg(not(target_arch = "wasm32"))]
    Connections,
}

/// Follows what other windows changed, for code that runs.
fn follow(app: &mut App) {
    let of = &mut app.restricted;
    if of.checked.is_some_and(|t| t.elapsed() < RECHECK) {
        return;
    }
    of.checked = Some(Instant::now());
    if nex_fence::code_projects().is_empty() {
        return;
    }
    let modified = std::fs::metadata(file()).and_then(|m| m.modified()).ok();
    if modified != of.modified {
        of.modified = modified;
        if let Ok(c) = load() {
            publish(&c);
        }
    }
}

pub fn frame(app: &mut App, ctx: &egui::Context) {
    follow(app);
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
    let system = system_of(folder.as_deref());
    let Window { typed, path, .. } = &mut app.restricted;
    let act = crate::os_window::simple(
        ctx,
        "restricted-mode",
        "Restricted Mode",
        560.0,
        &mut open,
        |ui| contents(ui, &choices, folder.as_deref(), &system, typed, path),
    );
    app.restricted.open = open;
    match act.flatten() {
        None => {}
        Some(Act::When(w)) => change(app, ctx, |c| c.when = w),
        Some(Act::Typed(on)) => change(app, ctx, |c| c.typed = on),
        Some(Act::AnySite(f, any)) => change(app, ctx, |c| {
            c.folders.entry(f).or_default().any_site = Some(any);
        }),
        Some(Act::Sites(f, list)) => change(app, ctx, |c| {
            c.folders.entry(f).or_default().sites = list;
        }),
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
        #[cfg(not(target_arch = "wasm32"))]
        Some(Act::Connections) => crate::connections::run(app, ctx),
    }
}

/// What `system` can do of it. True when the user wants to set it up.
fn abilities(ui: &mut egui::Ui, system: &System) -> bool {
    let System { name, server, can } = system;
    let Some(can) = can else {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(format!("Finding out what {name} can do..."));
        });
        return false;
    };
    // (only Windows itself needs the account)
    let account = cfg!(windows) && server.is_none();
    let set_up = "Set Up in Program Access...";
    match &can.files {
        Err(_) if account => {
            ui.label("Windows needs a user account for this first. Until it is set up, code of folders you do not trust runs without limits.");
            return ui.button(set_up).clicked();
        }
        Err(why) => {
            ui.label(format!(
                "It does not work on {name}. Code of folders you do not trust runs without limits."
            ));
            ui.label(why);
            return false;
        }
        Ok(()) if !can.services_closed => {
            ui.label(format!("On {name}, code that means harm can still ask the system's services to start a program without limits: the system does not let NotepadEX close them."));
        }
        Ok(()) => {}
    }
    match &can.sites {
        Err(why) => {
            ui.label(format!("Sites cannot be limited on {name}. Code of folders you do not trust connects to any."));
            ui.label(why);
            return account && ui.button(set_up).clicked();
        }
        Ok(()) if !can.sites_hold => {
            let container = server.as_ref().is_some_and(|s| s.is_container());
            ui.label(format!(
                "On {name}, code that is made to get around the limit on sites can do so. {}",
                if container {
                    "The rules that Docker and Podman give a container do not let NotepadEX prevent it."
                } else {
                    "That takes Linux 6.7 or later to prevent."
                }
            ));
        }
        Ok(()) => {}
    }
    false
}

fn contents(
    ui: &mut egui::Ui,
    choices: &Choices,
    folder: Option<&Path>,
    system: &System,
    typed: &mut String,
    path: &mut String,
) -> Option<Act> {
    let mut act = None;
    ui.label("In Restricted Mode, a project's tasks, tests and formatters, and the programs you debug, open the project and the tools installed on the computer they run on. The rest of your files stays closed to them, and so does every site you did not allow.");
    ui.add_space(6.0);
    if abilities(ui, system) {
        act = Some(Act::Access);
    }
    ui.add_space(10.0);
    ui.strong("Use Restricted Mode");
    for (when, _, label) in When::ALL {
        if ui.radio(choices.when == when, label).clicked() {
            act = Some(Act::When(when));
        }
    }
    let mut on = choices.typed;
    if ui
        .checkbox(&mut on, "For terminals and notebooks too")
        .changed()
    {
        act = Some(Act::Typed(on));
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
                        crate::a11y::rename(&button, &crate::said!("Remove: {name}"));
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
        // (the folder dialog does not show the folders of a server)
        let remote = system.server.as_ref().filter(|s| s.distro().is_none());
        if remote.is_some() {
            ui.horizontal(|ui| {
                let edit = egui::TextEdit::singleline(path)
                    .hint_text("/srv/data")
                    .desired_width(crate::narrow::field(ui.ctx(), 260.0));
                let edit = ui.add(edit);
                crate::a11y::rename(&edit, &crate::said!("Folder on {}", system.name));
                let typed = path.trim();
                let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let ok = typed.starts_with('/') || typed.starts_with("~/");
                let button = ui.add_enabled(ok, egui::Button::new("Allow Folder"));
                if button.clicked() || (enter && ok) {
                    let new = PathBuf::from(typed);
                    if !own.open.iter().any(|f| f.path == new) {
                        let mut list = own.open.clone();
                        list.push(Folder {
                            path: new,
                            write: false,
                        });
                        act = Some(Act::Open(key.clone(), list));
                    }
                    path.clear();
                }
            });
        } else if ui.button("Allow a Folder...").clicked() {
            act = Some(Act::AddFolder(key.clone()));
        }
        ui.add_space(6.0);
        let any = choices.sites(&key).is_none();
        let mut now = any;
        ui.horizontal(|ui| {
            ui.label("It may connect to:");
            let title = |any| if any { "Any site" } else { "Only these sites" };
            let list = egui::ComboBox::from_id_salt("code sites")
                .selected_text(title(any))
                .show_ui(ui, |ui| {
                    for any in [false, true] {
                        ui.selectable_value(&mut now, any, title(any));
                    }
                });
            crate::a11y::rename(&list.response, "Sites of this project's code");
            #[cfg(not(target_arch = "wasm32"))]
            if ui.button(crate::connections::TITLE).clicked() {
                act = Some(Act::Connections);
            }
        });
        if now != any {
            act = Some(Act::AnySite(key, now));
        } else if !any {
            let mut list = own.sites.clone();
            #[cfg(not(target_arch = "wasm32"))]
            crate::fence::sites(ui, "this project's code", &mut list, typed);
            #[cfg(target_arch = "wasm32")]
            let _ = (typed, &mut list);
            if list != own.sites {
                act = Some(Act::Sites(key, list));
            }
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
                        crate::a11y::rename(&button, &crate::said!("Forget: {name}"));
                        if button.clicked() {
                            act = Some(Act::Folder(f.clone(), None));
                        }
                        let mut on = restricted;
                        let tick = ui.checkbox(&mut on, "Restricted");
                        crate::a11y::rename(&tick, &crate::said!("Restricted: {name}"));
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
            typed: false,
            ..Default::default()
        };
        let choice = Choice {
            restricted: Some(true),
            open: vec![Folder {
                path: "/data".into(),
                write: true,
            }],
            any_site: Some(false),
            sites: vec!["*.example.com".into()],
        };
        c.folders.insert("/p".into(), choice);
        c.folders.insert("/q".into(), Choice::default());
        let sites = SharedSites {
            any: false,
            list: vec!["example.org".into()],
        };
        c.shared.insert("/p".into(), sites);
        assert_eq!(parse(&to_text(&c)), c);
    }

    #[test]
    fn sites_add_up() {
        let mut c = Choices::default();
        let p = Path::new("/a/b");
        assert_eq!(c.sites(p), Some(vec![]));
        let of = |any_site, sites: &[&str]| Choice {
            any_site,
            sites: sites.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        };
        c.folders.insert("/a".into(), of(None, &["x.org", "y.org"]));
        c.folders.insert("/a/b".into(), of(None, &["y.org"]));
        assert_eq!(c.sites(p), Some(vec!["y.org".into(), "x.org".into()]));
        c.folders.insert("/a".into(), of(Some(true), &[]));
        assert_eq!(c.sites(p), None);
        c.folders.insert("/a/b".into(), of(Some(false), &[]));
        assert_eq!(c.sites(p), Some(vec![]));
    }

    /// What others may reach is not what the project's code may, and the
    /// other way round.
    #[test]
    fn shared_terminals_have_their_own_sites() {
        let mut c = Choices::default();
        let choice = Choice {
            any_site: Some(true),
            ..Default::default()
        };
        c.folders.insert("/a".into(), choice);
        let id = format!("{SHARED}/a");
        assert_eq!(c.sites_of("/a"), None);
        assert_eq!(c.sites_of(&id), Some(vec![]));
        let any = SharedSites {
            any: true,
            list: Vec::new(),
        };
        c.shared.insert("/a".into(), any);
        assert_eq!(c.sites_of(&id), None);
        assert_eq!(c.sites_of(&format!("{SHARED}/a/b")), Some(vec![]));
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
