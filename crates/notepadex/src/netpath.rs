//! The Network Path Warning (IDD_NETWORKPATHWARNINGBOX) and
//! `serverWhiteList.xml`.
//!
//! Opening a file on a network share (`\\server\share\...`) makes Windows
//! sign in to that server with the user's credentials, which can leak them
//! to a server of an attacker. So, as Notepad++ does, NotepadEX asks before
//! it opens such a path on its own: the files of a session (the last one at
//! startup, or File > Load Session), the files of a Project Panel workspace
//! and `file://` links of the editor. The pictures a document names are left
//! out until the user wants to see them (doc_sources), and then asked about
//! here. A file the user opens with File > Open
//! or on the command line is opened without asking.
//!
//! The answers are kept in `serverWhiteList.xml` of the settings folder,
//! in Notepad++'s format:
//!
//! ```xml
//! <NotepadPlus>
//!     <NetworkPathsAlwaysAction value="?" />   <!-- ? ask, ! skip, * load -->
//!     <ServerAllowed name="fileserver" />
//! </NotepadPlus>
//! ```

use crate::app::App;
use crate::dialog::DialogEvents;
use std::cell::RefCell;
use std::collections::VecDeque;

pub const DIALOG: &str = "IDD_NETWORKPATHWARNINGBOX";
pub const FILE: &str = "serverWhiteList.xml";
/// Where the "?" button leads.
const MANUAL: &str = "https://www.notepadex.com/docs/files/sessions-and-backup/#network-paths";

const MESSAGE: &str = "Network Path Warning:\n\n$STR_REPLACE$\n\nLoading this file will cause Windows to automatically authenticate to its server, potentially exposing your Windows login information.\n\nLoad anyway?";

// ----- paths -------------------------------------------------------------------

/// In any case, and whatever characters are there.
fn starts(s: &str, prefix: &str) -> bool {
    let start = s.get(..prefix.len());
    start.is_some_and(|s| s.eq_ignore_ascii_case(prefix))
}

/// A UNC path: `\\server\share\...`, `\\?\UNC\server\...`, or any two
/// leading separators (`//`, `\/`, `/\`), as Windows reads them.
pub fn is_unc_path(path: &str) -> bool {
    let b = path.as_bytes();
    let sep = |c: u8| c == b'\\' || c == b'/';
    // \\?\ and //?/: only \\?\UNC\ is a network path
    if b.len() >= 4 && sep(b[0]) && sep(b[1]) && b[2] == b'?' && sep(b[3]) {
        let rest = &path[4..];
        return starts(rest, "UNC") && rest.as_bytes().get(3).is_some_and(|c| sep(*c));
    }
    b.len() >= 2 && sep(b[0]) && sep(b[1])
}

/// A `file://` link to a file on another computer. `file:///C:/x`,
/// `file://localhost/x` and the like stay on this one.
pub fn is_unc_file_url(url: &str) -> bool {
    if !starts(url, "file://") {
        return false;
    }
    let rest = &url[7..];
    let host_end = rest.find(['/', '\\']).unwrap_or(rest.len());
    let mut host = &rest[..host_end];
    if host.is_empty() {
        // file:///C:/x is local; file:////server/share is not
        let path = &rest[1.min(rest.len())..];
        if !path.starts_with(['/', '\\']) {
            return false;
        }
        let path = &path[1..];
        let end = path.find(['/', '\\']).unwrap_or(path.len());
        host = &path[..end];
        if host.is_empty() {
            return false;
        }
    }
    let h = host.as_bytes();
    !(host == "."
        || host.eq_ignore_ascii_case("localhost")
        || host == "127.0.0.1"
        || host == "::1"
        || host == "[::1]"
        || (h.len() == 2 && h[0].is_ascii_alphabetic() && (h[1] == b':' || h[1] == b'|')))
}

/// A `file://` link to a file of a WSL distro: `file://wsl.localhost/...`,
/// `file://wsl$/...` or `file:////wsl.localhost/...`.
pub fn wsl_file_url(url: &str) -> bool {
    if !starts(url, "file://") {
        return false;
    }
    let rest = url[7..].trim_start_matches(['/', '\\']);
    let rest = rest.replace("%24", "$");
    nex_core::wsl::split_str(&format!("//{rest}")).is_some()
}

/// The server of a network path or `file://` link, as `serverWhiteList.xml`
/// names it.
pub fn server_name(path: &str) -> Option<String> {
    if path.len() < 3 {
        return None;
    }
    let mut p = path.replace('/', "\\");
    if starts(&p, "\\\\?\\") {
        p = if starts(&p, "\\\\?\\UNC\\") {
            format!("\\\\{}", &p[8..])
        } else {
            p[4..].to_string()
        };
    } else if starts(&p, "file:\\\\") {
        p = p[5..].to_string();
    }
    if p.len() < 3 || !p.starts_with("\\\\") {
        return None;
    }
    let end = p[2..].find('\\')? + 2;
    (end > 2).then(|| p[2..end].to_string())
}

// ----- serverWhiteList.xml ------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Always {
    #[default]
    Ask,
    Skip,
    Load,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WhiteList {
    pub always: Always,
    pub servers: Vec<String>,
    /// There is a `serverWhiteList.xml`.
    pub exists: bool,
}

impl WhiteList {
    pub fn parse(xml: &str) -> Option<WhiteList> {
        let doc = roxmltree::Document::parse(xml).ok()?;
        let root = doc.root_element();
        if root.tag_name().name() != "NotepadPlus" {
            return None;
        }
        let always = match root
            .children()
            .find(|n| n.has_tag_name("NetworkPathsAlwaysAction"))?
            .attribute("value")?
        {
            "?" => Always::Ask,
            "!" => Always::Skip,
            "*" => Always::Load,
            _ => return None,
        };
        let servers = root
            .children()
            .filter(|n| n.has_tag_name("ServerAllowed"))
            .filter_map(|n| n.attribute("name"))
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect();
        Some(WhiteList {
            always,
            servers,
            exists: true,
        })
    }

    pub fn to_xml(&self) -> String {
        let value = match self.always {
            Always::Ask => "?",
            Always::Skip => "!",
            Always::Load => "*",
        };
        let mut out = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<NotepadPlus>\n    <NetworkPathsAlwaysAction value=\"{value}\" />\n"
        );
        for s in &self.servers {
            out.push_str(&format!(
                "    <ServerAllowed name=\"{}\" />\n",
                s.replace('&', "&amp;")
                    .replace('"', "&quot;")
                    .replace('<', "&lt;")
            ));
        }
        out.push_str("</NotepadPlus>\n");
        out
    }

    /// NppParameters::isServerAllowed: whether `path` may be opened without
    /// asking.
    pub fn allows(&self, path: &str) -> bool {
        if !self.exists {
            return false;
        }
        match self.always {
            Always::Skip => return false,
            Always::Load => return true,
            Always::Ask => {}
        }
        let Some(server) = server_name(path) else {
            return false;
        };
        self.servers.iter().any(|s| s.eq_ignore_ascii_case(&server))
    }

    fn add_server(&mut self, path: &str) {
        let Some(server) = server_name(path) else {
            return;
        };
        self.exists = true;
        if !self.servers.iter().any(|s| s.eq_ignore_ascii_case(&server)) {
            self.servers.push(server);
        }
    }
}

fn load_white_list() -> WhiteList {
    match crate::app::read_config(FILE) {
        // an invalid file is reset to the safe default
        Some(text) => WhiteList::parse(&text).unwrap_or_else(|| {
            let w = WhiteList {
                exists: true,
                ..Default::default()
            };
            let _ = crate::app::write_config(FILE, &w.to_xml());
            w
        }),
        None => WhiteList::default(),
    }
}

// ----- the queue of questions ------------------------------------------------

/// What asks: the title of the box, as Notepad++'s `NetworkPathWarning`
/// titles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Session,
    Link,
    /// NotepadEX has no toolbarButtonsConf.xml yet; the title is kept for it.
    #[allow(dead_code)]
    ToolbarConf,
    ProjectPanel,
    /// Something a document names (doc_sources).
    Document,
}

impl Origin {
    pub fn title(self) -> &'static str {
        match self {
            Origin::Session => "Notepad++ session loading",
            Origin::Link => "Clickable file:// link",
            Origin::ToolbarConf => "Loading toolbarButtonsConf.xml",
            Origin::ProjectPanel => "Loading Project Panel XML file",
            Origin::Document => "File named in a document",
        }
    }
}

/// Runs with the answer: true to load the path.
type Then = Box<dyn FnOnce(&mut App, &egui::Context, bool)>;

struct Question {
    path: String,
    origin: Origin,
    then: Then,
}

#[derive(Default)]
struct State {
    white_list: Option<WhiteList>,
    queue: VecDeque<Question>,
    /// The question on screen.
    shown: bool,
    /// The button that answered it.
    answer: Option<String>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn white_list() -> WhiteList {
    with(|s| s.white_list.get_or_insert_with(load_white_list).clone())
}

fn update_white_list(f: impl FnOnce(&mut WhiteList)) {
    let w = with(|s| {
        let w = s.white_list.get_or_insert_with(load_white_list);
        f(w);
        w.exists = true;
        w.clone()
    });
    let _ = crate::app::write_config(FILE, &w.to_xml());
}

/// What to do with a path now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Load,
    Skip,
    Ask,
}

/// Whether `path` (a file path, or a `file://` link with `link`) may be
/// opened at once, must be left out, or needs the user's answer.
pub fn verdict(path: &str, link: bool) -> Verdict {
    let network = if link {
        is_unc_file_url(path)
    } else {
        is_unc_path(path)
    };
    // a WSL distro (\\wsl.localhost\Ubuntu, \\wsl$\Ubuntu) is on this
    // computer: no server to sign in to
    let wsl = if link {
        crate::netpath::wsl_file_url(path)
    } else {
        nex_core::wsl::split_str(path).is_some()
    };
    if !network || wsl {
        return Verdict::Load;
    }
    let w = white_list();
    if w.allows(path) {
        return Verdict::Load;
    }
    match w.always {
        Always::Ask => Verdict::Ask,
        Always::Skip => Verdict::Skip,
        Always::Load => Verdict::Load,
    }
}

/// A clickable link of the editor: a `file://` link to another computer
/// asks first.
pub fn open_link(ctx: &egui::Context, url: &str) {
    match verdict(url, true) {
        Verdict::Load => {
            let _ = crate::platform::open_url(ctx, url);
        }
        Verdict::Skip => {}
        Verdict::Ask => {
            let link = url.to_string();
            ask(url, Origin::Link, move |_, ctx, load| {
                if load {
                    let _ = crate::platform::open_url(ctx, &link);
                }
            });
            ctx.request_repaint();
        }
    }
}

/// Queues the question for `path`; `then` gets the answer.
pub fn ask(
    path: &str,
    origin: Origin,
    then: impl FnOnce(&mut App, &egui::Context, bool) + 'static,
) {
    with(|s| {
        s.queue.push_back(Question {
            path: path.to_string(),
            origin,
            then: Box::new(then),
        })
    });
}

/// The buttons of the box: what happens is done in [`frame`].
pub fn handle(app: &mut App, events: &DialogEvents) -> bool {
    match events.clicked.as_deref() {
        Some(b @ ("IDCANCEL" | "IDYES" | "IDNO" | "IDRETRY")) => {
            with(|s| s.answer = Some(b.to_string()));
            app.dialogs.close_generic(DIALOG);
            true
        }
        Some("IDC_BUTTON_SERVERWHITELIST_NOTE") => {
            with(|s| s.answer = Some("?".into()));
            true
        }
        _ => false,
    }
}

/// The box closed: by a button, or by its title bar (Skip).
pub fn closed() {
    with(|s| {
        if s.answer.is_none() {
            s.answer = Some("IDCANCEL".into());
        }
    });
}

/// Each frame: acts on the answer, then shows the next question.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let answer = with(|s| s.answer.take());
    if answer.as_deref() == Some("?") {
        let _ = crate::platform::open_url(ctx, MANUAL);
    } else if let Some(answer) = answer {
        let Some(q) = with(|s| {
            s.shown = false;
            s.queue.pop_front()
        }) else {
            return;
        };
        let load = match answer.as_str() {
            // Always load from this server
            "IDYES" => {
                update_white_list(|w| w.add_server(&q.path));
                true
            }
            // Always skip network paths
            "IDNO" => {
                update_white_list(|w| w.always = Always::Skip);
                false
            }
            // Always load network paths
            "IDRETRY" => {
                update_white_list(|w| w.always = Always::Load);
                true
            }
            // Skip
            _ => false,
        };
        (q.then)(app, ctx, load);
    }
    // the next question; after "Always ..." the others need no answer
    loop {
        if with(|s| s.shown) {
            return;
        }
        let Some((path, origin, link)) = with(|s| {
            s.queue
                .front()
                .map(|q| (q.path.clone(), q.origin, q.origin == Origin::Link))
        }) else {
            return;
        };
        match verdict(&path, link) {
            Verdict::Ask => {
                with(|s| s.shown = true);
                let st = app.dialogs.open_generic(DIALOG);
                *st = Default::default();
                // the message and title of the chosen translation, if any
                let message = crate::native_lang::control(DIALOG, 1771, MESSAGE);
                st.set_text(
                    "IDC_NETWORKPATHWARNINGTEXT",
                    crate::resources::rebrand_text(&message.replace("$STR_REPLACE$", &path)),
                );
                let title = crate::native_lang::title(origin.title());
                st.set_text(TITLE, crate::resources::rebrand_text(&title));
                ctx.request_repaint();
                return;
            }
            v => {
                let q = with(|s| s.queue.pop_front()).expect("a question");
                (q.then)(app, ctx, v == Verdict::Load);
            }
        }
    }
}

/// Where the box keeps its title.
const TITLE: &str = "#title";

pub fn title(state: &crate::dialog::DialogState) -> Option<String> {
    Some(state.text(TITLE).to_string()).filter(|t| !t.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unc_paths() {
        assert!(is_unc_path(r"\\server\share\a.txt"));
        assert!(is_unc_path("//server/share/a.txt"));
        assert!(is_unc_path(r"\/server\share"));
        assert!(is_unc_path(r"\\?\UNC\server\share\a.txt"));
        assert!(!is_unc_path(r"\\?\C:\a.txt"));
        assert!(!is_unc_path(r"C:\a.txt"));
        assert!(!is_unc_path("/home/a.txt"));
        assert!(!is_unc_path(r"\a.txt"));
        assert_eq!(
            verdict(r"\\wsl.localhost\Ubuntu\home\a.txt", false),
            Verdict::Load
        );
        assert_eq!(verdict(r"\\wsl$\Ubuntu\home\a.txt", false), Verdict::Load);
        assert_eq!(
            verdict("file://wsl.localhost/Ubuntu/a.txt", true),
            Verdict::Load
        );
        assert_eq!(verdict("file://wsl%24/Ubuntu/a.txt", true), Verdict::Load);
        assert!(wsl_file_url("file:////wsl.localhost/Ubuntu/a.txt"));
        assert!(!wsl_file_url("file://server/share/a.txt"));
    }

    #[test]
    fn file_urls() {
        assert!(is_unc_file_url("file://server/share/a.txt"));
        assert!(is_unc_file_url(r"FILE://server\share\a.txt"));
        assert!(is_unc_file_url("file:////server/share/a.txt"));
        assert!(!is_unc_file_url("file:///C:/a.txt"));
        assert!(!is_unc_file_url("file://localhost/C:/a.txt"));
        assert!(!is_unc_file_url("file://127.0.0.1/a"));
        assert!(!is_unc_file_url("file://C:/a.txt"));
        assert!(!is_unc_file_url("file://./a.txt"));
        assert!(!is_unc_file_url("https://server/a"));
        // (the seventh byte is inside a character)
        assert!(!is_unc_file_url("abc日本語") && !wsl_file_url("abc日本語"));
        assert!(!is_unc_path("//?/ab語"));
    }

    #[test]
    fn servers() {
        assert_eq!(server_name(r"\\Srv\share\a").as_deref(), Some("Srv"));
        assert_eq!(server_name("//srv/share").as_deref(), Some("srv"));
        assert_eq!(server_name(r"\\?\UNC\srv\share").as_deref(), Some("srv"));
        assert_eq!(server_name("file://srv/share/a").as_deref(), Some("srv"));
        assert_eq!(server_name(r"\\srv"), None);
        assert_eq!(server_name(r"C:\a"), None);
    }

    #[test]
    fn white_list_round_trip() {
        let mut w = WhiteList::default();
        assert!(!w.allows(r"\\srv\s\a"));
        w.add_server(r"\\Srv\s\a");
        assert!(w.allows(r"\\srv\s\b"));
        assert!(!w.allows(r"\\other\s\b"));
        let back = WhiteList::parse(&w.to_xml()).unwrap();
        assert_eq!(back, w);
        w.always = Always::Skip;
        assert!(!w.allows(r"\\srv\s\b"));
        w.always = Always::Load;
        assert!(w.allows(r"\\other\s\b"));
        assert!(WhiteList::parse(
            "<NotepadPlus><NetworkPathsAlwaysAction value=\"x\"/></NotepadPlus>"
        )
        .is_none());
    }
}
