//! The panels of Edit > Character Panel (ASCII Codes Insertion Panel),
//! Edit > Clipboard History and View > Project Panel 1 to 3.

use crate::app::App;
use crate::scroll_menu::{ResponseExt as _, UiExt as _};
use egui::{vec2, Align2, FontId, Sense, Stroke, Ui};
use nex_core::Document;
use std::path::{Path, PathBuf};

// ----- ASCII Codes Insertion Panel --------------------------------------------

const CONTROL_NAMES: [&str; 32] = [
    "NULL", "SOH", "STX", "ETX", "EOT", "ENQ", "ACK", "BEL", "BS", "TAB", "LF", "VT", "FF", "CR",
    "SO", "SI", "DLE", "DC1", "DC2", "DC3", "DC4", "NAK", "SYN", "ETB", "CAN", "EM", "SUB", "ESC",
    "FS", "GS", "RS", "US",
];

/// HTML entity names of the Windows-1252 characters (Notepad++'s panel).
fn html_name(c: char) -> &'static str {
    match c {
        '"' => "&quot;",
        '&' => "&amp;",
        '<' => "&lt;",
        '>' => "&gt;",
        '€' => "&euro;",
        '‚' => "&sbquo;",
        'ƒ' => "&fnof;",
        '„' => "&bdquo;",
        '…' => "&hellip;",
        '†' => "&dagger;",
        '‡' => "&Dagger;",
        'ˆ' => "&circ;",
        '‰' => "&permil;",
        'Š' => "&Scaron;",
        '‹' => "&lsaquo;",
        'Œ' => "&OElig;",
        'Ž' => "&Zcaron;",
        '‘' => "&lsquo;",
        '’' => "&rsquo;",
        '“' => "&ldquo;",
        '”' => "&rdquo;",
        '•' => "&bull;",
        '–' => "&ndash;",
        '—' => "&mdash;",
        '˜' => "&tilde;",
        '™' => "&trade;",
        'š' => "&scaron;",
        '›' => "&rsaquo;",
        'œ' => "&oelig;",
        'ž' => "&zcaron;",
        'Ÿ' => "&Yuml;",
        '\u{A0}'..='\u{FF}' => LATIN1[(c as u32 - 0xA0) as usize],
        _ => "",
    }
}

#[rustfmt::skip]
const LATIN1: [&str; 96] = [
    "&nbsp;", "&iexcl;", "&cent;", "&pound;", "&curren;", "&yen;", "&brvbar;", "&sect;", "&uml;", "&copy;", "&ordf;", "&laquo;", "&not;", "&shy;", "&reg;", "&macr;",
    "&deg;", "&plusmn;", "&sup2;", "&sup3;", "&acute;", "&micro;", "&para;", "&middot;", "&cedil;", "&sup1;", "&ordm;", "&raquo;", "&frac14;", "&frac12;", "&frac34;", "&iquest;",
    "&Agrave;", "&Aacute;", "&Acirc;", "&Atilde;", "&Auml;", "&Aring;", "&AElig;", "&Ccedil;", "&Egrave;", "&Eacute;", "&Ecirc;", "&Euml;", "&Igrave;", "&Iacute;", "&Icirc;", "&Iuml;",
    "&ETH;", "&Ntilde;", "&Ograve;", "&Oacute;", "&Ocirc;", "&Otilde;", "&Ouml;", "&times;", "&Oslash;", "&Ugrave;", "&Uacute;", "&Ucirc;", "&Uuml;", "&Yacute;", "&THORN;", "&szlig;",
    "&agrave;", "&aacute;", "&acirc;", "&atilde;", "&auml;", "&aring;", "&aelig;", "&ccedil;", "&egrave;", "&eacute;", "&ecirc;", "&euml;", "&igrave;", "&iacute;", "&icirc;", "&iuml;",
    "&eth;", "&ntilde;", "&ograve;", "&oacute;", "&ocirc;", "&otilde;", "&ouml;", "&divide;", "&oslash;", "&ugrave;", "&uacute;", "&ucirc;", "&uuml;", "&yacute;", "&thorn;", "&yuml;",
];

/// The character of value `v` in the document's code page (the system's
/// ANSI code page for ANSI and Unicode documents, as in Notepad++).
pub fn char_of(doc: &Document, v: u8) -> Option<char> {
    let cp = match doc.encoding {
        nex_core::Encoding::CodePage(cp) => cp,
        _ => nex_core::ansi_code_page(),
    };
    if v < 0x80 {
        return Some(v as char);
    }
    nex_core::decode_code_page(&[v], cp)
        .chars()
        .next()
        .filter(|c| *c != '\u{FFFD}')
}

/// The cells of row `v`: Value, Hex, Character, HTML Name, HTML Decimal,
/// HTML Hexadecimal.
pub fn ascii_row(doc: &Document, v: u8) -> [String; 6] {
    let c = char_of(doc, v);
    let shown = match (v, c) {
        (0..=31, _) => CONTROL_NAMES[v as usize].to_string(),
        (127, _) => "DEL".to_string(),
        (_, Some(c)) => c.to_string(),
        _ => String::new(),
    };
    let (name, dec, hex) = match c {
        Some(c) if v >= 32 && v != 127 => (
            html_name(c).to_string(),
            format!("&#{};", c as u32),
            format!("&#x{:X};", c as u32),
        ),
        _ => Default::default(),
    };
    [v.to_string(), format!("{v:02X}"), shown, name, dec, hex]
}

// ----- Clipboard History -----------------------------------------------------

/// The texts copied, the latest first.
#[derive(Debug, Default)]
pub struct ClipboardHistory {
    pub entries: Vec<String>,
    selected: Option<usize>,
}

const HISTORY_MAX: usize = 30;

impl ClipboardHistory {
    /// The text copied last.
    pub fn latest(&self) -> Option<String> {
        self.entries.first().cloned()
    }

    pub fn add(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.entries.retain(|e| e != text);
        self.entries.insert(0, text.to_string());
        self.entries.truncate(HISTORY_MAX);
    }
}

/// Takes in what the frame copied to the clipboard.
pub fn watch_clipboard(app: &mut App, ctx: &egui::Context) {
    let copied: Vec<String> = ctx.output(|o| {
        o.commands
            .iter()
            .filter_map(|c| match c {
                egui::OutputCommand::CopyText(t) => Some(t.clone()),
                _ => None,
            })
            .collect()
    });
    for t in copied {
        app.clipboard_history.add(&t);
    }
}

// ----- Project Panel ---------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Project { name: String, children: Vec<Node> },
    Folder { name: String, children: Vec<Node> },
    File { path: PathBuf },
}

impl Node {
    fn label(&self) -> String {
        match self {
            Node::Project { name, .. } | Node::Folder { name, .. } => name.clone(),
            Node::File { path } => path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| path.display().to_string()),
        }
    }

    fn children_mut(&mut self) -> Option<&mut Vec<Node>> {
        match self {
            Node::Project { children, .. } | Node::Folder { children, .. } => Some(children),
            Node::File { .. } => None,
        }
    }
}

/// One of View > Project Panel 1 to 3: a workspace of projects, folders and
/// files, kept in a workspace file.
#[derive(Debug, Default)]
pub struct ProjectPanel {
    pub workspace: Option<PathBuf>,
    pub projects: Vec<Node>,
    pub dirty: bool,
    /// The node selected: indices from the projects down; empty = the
    /// workspace itself.
    selected: Option<Vec<usize>>,
    /// The node being renamed and its new name.
    renaming: Option<(Vec<usize>, String)>,
    loaded: bool,
}

/// Reads a workspace file: `<NotepadPlus><Project name><Folder name><File
/// name>`; file names relative to the workspace file.
pub fn parse_workspace(xml: &str, base: &Path) -> Result<Vec<Node>, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
    fn nodes(parent: roxmltree::Node, base: &Path) -> Vec<Node> {
        parent
            .children()
            .filter(|n| n.is_element())
            .filter_map(|n| {
                let name = n.attribute("name").unwrap_or("").to_string();
                match n.tag_name().name() {
                    "Project" => Some(Node::Project {
                        name,
                        children: nodes(n, base),
                    }),
                    "Folder" => Some(Node::Folder {
                        name,
                        children: nodes(n, base),
                    }),
                    "File" => {
                        let p = PathBuf::from(&name);
                        let path = if p.is_absolute() { p } else { base.join(p) };
                        Some(Node::File { path })
                    }
                    _ => None,
                }
            })
            .collect()
    }
    let root = doc.root_element();
    Ok(nodes(root, base))
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Writes a workspace file, file names relative to `base` when inside it.
pub fn write_workspace(projects: &[Node], base: &Path) -> String {
    fn write(out: &mut String, n: &Node, depth: usize, base: &Path) {
        let pad = "    ".repeat(depth);
        match n {
            Node::Project { name, children } | Node::Folder { name, children } => {
                let tag = if matches!(n, Node::Project { .. }) {
                    "Project"
                } else {
                    "Folder"
                };
                out.push_str(&format!("{pad}<{tag} name=\"{}\">\n", escape(name)));
                for c in children {
                    write(out, c, depth + 1, base);
                }
                out.push_str(&format!("{pad}</{tag}>\n"));
            }
            Node::File { path } => {
                let rel = path.strip_prefix(base).unwrap_or(path);
                out.push_str(&format!(
                    "{pad}<File name=\"{}\" />\n",
                    escape(&rel.display().to_string())
                ));
            }
        }
    }
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<NotepadPlus>\n");
    for p in projects {
        write(&mut out, p, 1, base);
    }
    out.push_str("</NotepadPlus>\n");
    out
}

fn config_key(n: usize) -> String {
    format!("projectPanel{}.txt", n + 1)
}

/// A workspace file opened as a document (Preferences > MISC. >
/// Workspace file ext.): Notepad++ shows it in Project Panel 1.
pub fn open_workspace(app: &mut crate::app::App, path: &Path) {
    let p = &mut app.project_panels[0];
    p.loaded = true;
    p.open(path, 0);
    let _ = crate::app::write_config(&config_key(0), &path.display().to_string());
    if !app.panels.is_open(crate::panels::Panel::Project(0)) {
        app.panels.toggle(crate::panels::Panel::Project(0));
    }
}

impl ProjectPanel {
    fn load(&mut self, n: usize) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        if let Some(path) = crate::app::read_config(&config_key(n)) {
            let path = PathBuf::from(path.trim());
            if !path.as_os_str().is_empty() {
                self.open(&path, n);
            }
        }
    }

    /// Opens workspace `path` in Project Panel `n` (from 0).
    fn open(&mut self, path: &Path, n: usize) {
        let base = path.parent().unwrap_or(Path::new("")).to_path_buf();
        let text = read_file(path);
        self.projects = text
            .and_then(|t| parse_workspace(&t, &base).ok())
            .unwrap_or_default();
        hold_network_files(&mut self.projects, n, path);
        self.workspace = Some(path.to_path_buf());
        self.dirty = false;
        self.selected = None;
    }

    fn save_to(&mut self, path: &Path, n: usize, keep: bool) -> bool {
        let base = path.parent().unwrap_or(Path::new("")).to_path_buf();
        let text = write_workspace(&self.projects, &base);
        if write_file(path, &text).is_err() {
            return false;
        }
        if keep {
            self.workspace = Some(path.to_path_buf());
            self.dirty = false;
            let _ = crate::app::write_config(&config_key(n), &path.display().to_string());
        }
        true
    }

    fn node_mut(&mut self, at: &[usize]) -> Option<&mut Node> {
        let (first, rest) = at.split_first()?;
        let mut node = self.projects.get_mut(*first)?;
        for i in rest {
            node = node.children_mut()?.get_mut(*i)?;
        }
        Some(node)
    }

    /// The children list that holds node `at`.
    fn siblings_mut(&mut self, at: &[usize]) -> Option<&mut Vec<Node>> {
        match at.split_last() {
            Some((_, [])) => Some(&mut self.projects),
            Some((_, parent)) => self.node_mut(parent)?.children_mut(),
            None => None,
        }
    }

    /// Adds `node` into the selected project or folder (or its parent when
    /// a file is selected); returns where it went.
    fn add_child(&mut self, node: Node) -> Option<Vec<usize>> {
        let mut at = self.selected.clone()?;
        if at.is_empty() {
            return None;
        }
        if matches!(self.node_mut(&at)?, Node::File { .. }) {
            at.pop();
        }
        let children = self.node_mut(&at)?.children_mut()?;
        children.push(node);
        at.push(children.len() - 1);
        self.dirty = true;
        Some(at)
    }
}

/// Files of a workspace on a network share ask first (Network Path
/// Warning, "Loading Project Panel XML file"), one after the other, as
/// Notepad++ does while it reads the workspace. Until every question is
/// answered the tree shows the other files; then the files the user
/// agreed to come back in their place, and the others are left out.
fn hold_network_files(projects: &mut Vec<Node>, n: usize, workspace: &Path) {
    use crate::netpath::{ask, verdict, Origin, Verdict};
    use std::cell::RefCell;
    use std::rc::Rc;
    fn walk(nodes: &mut Vec<Node>, at: &[usize], asked: &mut Vec<(Vec<usize>, String)>) {
        let mut i = 0;
        while i < nodes.len() {
            let mut here = at.to_vec();
            here.push(i);
            if let Node::File { path } = &nodes[i] {
                let name = path.display().to_string();
                match verdict(&name, false) {
                    Verdict::Load => {}
                    Verdict::Skip => {
                        nodes.remove(i);
                        continue;
                    }
                    Verdict::Ask => asked.push((here, name)),
                }
            } else if let Some(children) = nodes[i].children_mut() {
                walk(children, &here, asked);
            }
            i += 1;
        }
    }
    let mut asked = Vec::new();
    walk(projects, &[], &mut asked);
    if asked.is_empty() {
        return;
    }
    // the whole tree waits for the answers; meanwhile, the tree without
    // the files asked about
    let full = projects.clone();
    let mut paths: Vec<Vec<usize>> = asked.iter().map(|(p, _)| p.clone()).collect();
    remove_paths(projects, &mut paths);
    struct Waiting {
        full: Vec<Node>,
        left: usize,
        skipped: Vec<Vec<usize>>,
    }
    let waiting = Rc::new(RefCell::new(Waiting {
        full,
        left: asked.len(),
        skipped: Vec::new(),
    }));
    for (at, name) in asked {
        let waiting = waiting.clone();
        let workspace = workspace.to_path_buf();
        ask(&name, Origin::ProjectPanel, move |app, _, load| {
            let mut w = waiting.borrow_mut();
            if !load {
                w.skipped.push(at);
            }
            w.left -= 1;
            if w.left > 0 {
                return;
            }
            let p = &mut app.project_panels[n];
            if p.workspace.as_deref() != Some(workspace.as_path()) || p.dirty {
                return;
            }
            let mut tree = std::mem::take(&mut w.full);
            remove_paths(&mut tree, &mut w.skipped);
            p.projects = tree;
            p.selected = None;
        });
    }
}

/// Removes the nodes at `paths` (indices from the projects down).
fn remove_paths(nodes: &mut Vec<Node>, paths: &mut [Vec<usize>]) {
    // the last first, so that the others keep their place
    paths.sort();
    for at in paths.iter().rev() {
        let Some((last, parent)) = at.split_last() else {
            continue;
        };
        if let Some(list) = children_at(nodes, parent) {
            if *last < list.len() {
                list.remove(*last);
            }
        }
    }
}

fn children_at<'a>(nodes: &'a mut Vec<Node>, at: &[usize]) -> Option<&'a mut Vec<Node>> {
    match at.split_first() {
        None => Some(nodes),
        Some((i, rest)) => children_at(nodes.get_mut(*i)?.children_mut()?, rest),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn read_file(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

#[cfg(target_arch = "wasm32")]
fn read_file(path: &Path) -> Option<String> {
    crate::app::read_config(&format!("workspaces/{}", path.display()))
}

#[cfg(not(target_arch = "wasm32"))]
fn write_file(path: &Path, text: &str) -> std::io::Result<()> {
    nex_core::safe_write::write(path, text)
}

#[cfg(target_arch = "wasm32")]
fn write_file(path: &Path, text: &str) -> std::io::Result<()> {
    crate::app::write_config(&format!("workspaces/{}", path.display()), text)
}

/// A workspace file to save to, asked of the user.
fn ask_save_path(title: &str) -> Option<PathBuf> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        rfd::FileDialog::new()
            .set_title(title)
            .add_filter("Workspace", &["workspace", "xml"])
            .add_filter("All types", &["*"])
            .save_file()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = title;
        Some(PathBuf::from("Workspace.workspace"))
    }
}

/// Actions of the panel's menus and tree, done after drawing.
enum Action {
    NewWorkspace,
    OpenWorkspace,
    Reload,
    Save,
    SaveAs(bool),
    AddProject,
    AddFolder,
    AddFiles,
    AddFilesFromDir,
    AddCurrent,
    Rename,
    Remove,
    MoveUp,
    MoveDown,
    Open(PathBuf),
}

impl App {
    pub fn project_panel_ui(&mut self, ui: &mut Ui, n: usize) {
        let t = self.theme;
        self.project_panels[n].load(n);
        let mut action = None;
        // the two menus of Notepad++'s panel
        ui.horizontal(|ui| {
            ui.scroll_menu_button("Workspace", |ui| {
                for (label, a) in [
                    ("New Workspace", Action::NewWorkspace),
                    ("Open Workspace...", Action::OpenWorkspace),
                    ("Reload Workspace", Action::Reload),
                    ("Save", Action::Save),
                    ("Save As...", Action::SaveAs(true)),
                    ("Save a Copy As...", Action::SaveAs(false)),
                    ("Add New Project", Action::AddProject),
                ] {
                    if ui.button(label).clicked() {
                        action = Some(a);
                    }
                }
            });
            let sel = self.project_panels[n].selected.clone();
            let node = sel
                .as_deref()
                .filter(|s| !s.is_empty())
                .and_then(|s| self.project_panels[n].node_mut(s).cloned());
            ui.add_enabled_ui(node.is_some(), |ui| {
                ui.scroll_menu_button("Edit", |ui| {
                    let is_file = matches!(node, Some(Node::File { .. }));
                    let mut items = vec![
                        ("Move Up", Action::MoveUp),
                        ("Move Down", Action::MoveDown),
                        ("Rename", Action::Rename),
                    ];
                    if !is_file {
                        items.extend([
                            ("Add Folder", Action::AddFolder),
                            ("Add Files...", Action::AddFiles),
                            ("Add Files from Directory...", Action::AddFilesFromDir),
                            ("Add Current Document", Action::AddCurrent),
                        ]);
                    }
                    items.push(("Remove", Action::Remove));
                    for (label, a) in items {
                        if matches!(a, Action::Rename) && is_file {
                            continue;
                        }
                        if ui.button(label).clicked() {
                            action = Some(a);
                        }
                    }
                });
            });
        });
        ui.painter().hline(
            ui.max_rect().x_range(),
            ui.cursor().top(),
            Stroke::new(1.0, t.line),
        );
        let p = &mut self.project_panels[n];
        let title = match &p.workspace {
            Some(w) => w
                .file_name()
                .map(|f| f.to_string_lossy().to_string())
                .unwrap_or_default(),
            None => crate::native_lang::ui("Workspace").into_owned(),
        };
        let title = if p.dirty { format!("{title} *") } else { title };
        let font = FontId::proportional(12.0);
        egui::ScrollArea::both()
            .id_salt(("project_panel", n))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let resp = row(
                    ui,
                    &title,
                    0,
                    p.selected.as_deref() == Some(&[]),
                    &font,
                    t,
                    "🗂",
                );
                if resp.clicked() {
                    p.selected = Some(Vec::new());
                }
                resp.scroll_context_menu(|ui| {
                    if ui.button("Add New Project").clicked() {
                        action = Some(Action::AddProject);
                    }
                });
                let projects = p.projects.clone();
                for (i, node) in projects.iter().enumerate() {
                    tree(ui, p, node, vec![i], 1, &font, t, &mut action);
                }
            });
        self.project_action(n, action);
    }

    fn project_action(&mut self, n: usize, action: Option<Action>) {
        let Some(action) = action else {
            return;
        };
        match action {
            Action::Open(path) => self.open_path(&path),
            Action::NewWorkspace => {
                let p = &mut self.project_panels[n];
                *p = ProjectPanel {
                    loaded: true,
                    ..Default::default()
                };
                let _ = crate::app::write_config(&config_key(n), "");
            }
            Action::OpenWorkspace => {
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(path) = rfd::FileDialog::new()
                    .set_title("Open Workspace")
                    .add_filter("All types", &["*"])
                    .pick_file()
                {
                    self.project_panels[n].open(&path, n);
                    let _ = crate::app::write_config(&config_key(n), &path.display().to_string());
                }
            }
            Action::Reload => {
                if let Some(w) = self.project_panels[n].workspace.clone() {
                    self.project_panels[n].open(&w, n);
                }
            }
            Action::Save => {
                let path = self.project_panels[n]
                    .workspace
                    .clone()
                    .or_else(|| ask_save_path("Save"));
                if let Some(path) = path {
                    self.project_panels[n].save_to(&path, n, true);
                }
            }
            Action::SaveAs(keep) => {
                if let Some(path) = ask_save_path(if keep { "Save As" } else { "Save a Copy As" }) {
                    self.project_panels[n].save_to(&path, n, keep);
                }
            }
            Action::AddProject => {
                let p = &mut self.project_panels[n];
                p.projects.push(Node::Project {
                    name: format!("Project Name {}", p.projects.len() + 1),
                    children: Vec::new(),
                });
                let at = vec![p.projects.len() - 1];
                p.renaming = Some((at.clone(), String::new()));
                p.selected = Some(at);
                p.dirty = true;
            }
            Action::AddFolder => {
                let p = &mut self.project_panels[n];
                if let Some(at) = p.add_child(Node::Folder {
                    name: "Folder Name".into(),
                    children: Vec::new(),
                }) {
                    p.renaming = Some((at.clone(), String::new()));
                    p.selected = Some(at);
                }
            }
            Action::AddFiles => {
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(files) = rfd::FileDialog::new().set_title("Add Files").pick_files() {
                    let p = &mut self.project_panels[n];
                    for path in files {
                        p.add_child(Node::File { path });
                    }
                }
                #[cfg(target_arch = "wasm32")]
                self.project_action(n, Some(Action::AddCurrent));
            }
            Action::AddFilesFromDir =>
            {
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                    let p = &mut self.project_panels[n];
                    let node = dir_node(&dir);
                    p.add_child(node);
                }
            }
            Action::AddCurrent => {
                if let Some(path) = self.tab().doc.path.clone() {
                    self.project_panels[n].add_child(Node::File { path });
                }
            }
            Action::Rename => {
                let p = &mut self.project_panels[n];
                if let Some(at) = p.selected.clone().filter(|a| !a.is_empty()) {
                    let name = p.node_mut(&at).map(|n| n.label()).unwrap_or_default();
                    p.renaming = Some((at, name));
                }
            }
            Action::Remove => {
                let p = &mut self.project_panels[n];
                if let Some(at) = p.selected.clone().filter(|a| !a.is_empty()) {
                    let i = *at.last().unwrap_or(&0);
                    if let Some(list) = p.siblings_mut(&at) {
                        if i < list.len() {
                            list.remove(i);
                        }
                    }
                    p.selected = None;
                    p.dirty = true;
                }
            }
            Action::MoveUp | Action::MoveDown => {
                let up = matches!(action, Action::MoveUp);
                let p = &mut self.project_panels[n];
                if let Some(mut at) = p.selected.clone().filter(|a| !a.is_empty()) {
                    let i = *at.last().unwrap_or(&0);
                    if let Some(list) = p.siblings_mut(&at) {
                        let j = if up { i.checked_sub(1) } else { Some(i + 1) };
                        if let Some(j) = j.filter(|j| *j < list.len()) {
                            list.swap(i, j);
                            *at.last_mut().unwrap() = j;
                            p.selected = Some(at);
                            p.dirty = true;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn dir_node(dir: &Path) -> Node {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort();
    let (dirs, files): (Vec<_>, Vec<_>) = entries.into_iter().partition(|p| p.is_dir());
    let mut children: Vec<Node> = dirs.iter().map(|d| dir_node(d)).collect();
    children.extend(files.into_iter().map(|path| Node::File { path }));
    Node::Folder {
        name: dir
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default(),
        children,
    }
}

fn row(
    ui: &mut Ui,
    label: &str,
    depth: usize,
    selected: bool,
    font: &FontId,
    t: crate::theme::Theme,
    icon: &str,
) -> egui::Response {
    let (r, resp) =
        ui.allocate_exact_size(vec2(ui.available_width().max(200.0), 20.0), Sense::click());
    crate::a11y::item(&resp, label, selected);
    if selected {
        ui.painter().rect_filled(r, 0.0, t.selection);
    } else if resp.hovered() {
        ui.painter().rect_filled(r, 0.0, t.hot_bg);
    }
    let x = r.left() + 4.0 + depth as f32 * 16.0;
    ui.painter().text(
        egui::pos2(x, r.center().y),
        Align2::LEFT_CENTER,
        icon,
        font.clone(),
        t.text,
    );
    ui.painter().text(
        egui::pos2(x + 20.0, r.center().y),
        Align2::LEFT_CENTER,
        label,
        font.clone(),
        t.text,
    );
    resp
}

#[allow(clippy::too_many_arguments)]
fn tree(
    ui: &mut Ui,
    p: &mut ProjectPanel,
    node: &Node,
    at: Vec<usize>,
    depth: usize,
    font: &FontId,
    t: crate::theme::Theme,
    action: &mut Option<Action>,
) {
    let selected = p.selected.as_deref() == Some(&at[..]);
    if let Some((r_at, name)) = &mut p.renaming {
        if *r_at == at {
            let resp = ui.horizontal(|ui| {
                ui.add_space(4.0 + depth as f32 * 16.0 + 20.0);
                ui.add(egui::TextEdit::singleline(name).desired_width(160.0))
            });
            let resp = resp.inner;
            resp.request_focus();
            let done = ui.input(|i| i.key_pressed(egui::Key::Enter)) || resp.lost_focus();
            let cancel = ui.input(|i| i.key_pressed(egui::Key::Escape));
            if cancel {
                p.renaming = None;
            } else if done {
                let new = name.trim().to_string();
                p.renaming = None;
                if !new.is_empty() {
                    if let Some(Node::Project { name, .. } | Node::Folder { name, .. }) =
                        p.node_mut(&at)
                    {
                        *name = new;
                        p.dirty = true;
                    }
                }
            }
            return;
        }
    }
    let icon = match node {
        Node::Project { .. } => "📁",
        Node::Folder { .. } => "📂",
        Node::File { .. } => "📄",
    };
    let resp = row(ui, &node.label(), depth, selected, font, t, icon);
    if resp.clicked() || resp.secondary_clicked() {
        p.selected = Some(at.clone());
    }
    if let Node::File { path } = node {
        if resp.double_clicked() {
            *action = Some(Action::Open(path.clone()));
        }
        let resp = resp.on_hover_text(path.display().to_string());
        resp.scroll_context_menu(|ui| {
            for (label, a) in [
                ("Open", Action::Open(path.clone())),
                ("Move Up", Action::MoveUp),
                ("Move Down", Action::MoveDown),
                ("Remove", Action::Remove),
            ] {
                if ui.button(label).clicked() {
                    *action = Some(a);
                }
            }
        });
        return;
    }
    if resp.double_clicked() {
        *action = Some(Action::Rename);
    }
    resp.scroll_context_menu(|ui| {
        let items = [
            ("Rename", Action::Rename),
            ("Add Folder", Action::AddFolder),
            ("Add Files...", Action::AddFiles),
            ("Add Files from Directory...", Action::AddFilesFromDir),
            ("Add Current Document", Action::AddCurrent),
            ("Move Up", Action::MoveUp),
            ("Move Down", Action::MoveDown),
            ("Remove", Action::Remove),
        ];
        for (label, a) in items {
            if ui.button(label).clicked() {
                *action = Some(a);
            }
        }
    });
    if let Node::Project { children, .. } | Node::Folder { children, .. } = node {
        for (i, c) in children.iter().enumerate() {
            let mut a = at.clone();
            a.push(i);
            tree(ui, p, c, a, depth + 1, font, t, action);
        }
    }
}

impl App {
    pub fn char_panel_ui(&mut self, ui: &mut Ui) {
        let t = self.theme;
        let font = FontId::proportional(12.0);
        let widths = [44.0, 34.0, 64.0, 80.0, 84.0, 100.0];
        let heads = [
            "Value",
            "Hex",
            "Character",
            "HTML Name",
            "HTML Decimal",
            "HTML Hexadecimal",
        ];
        let mut insert: Option<String> = None;
        let doc_rows: Vec<[String; 6]> = {
            let doc = &self.tab().doc;
            (0..=255u8).map(|v| ascii_row(doc, v)).collect()
        };
        egui::ScrollArea::both()
            .id_salt("ascii_panel")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let total: f32 = widths.iter().sum();
                let (head, _) = ui.allocate_exact_size(vec2(total, 20.0), Sense::hover());
                let mut x = head.left();
                for (h, w) in heads.iter().zip(widths) {
                    ui.painter().text(
                        egui::pos2(x + 4.0, head.center().y),
                        Align2::LEFT_CENTER,
                        crate::native_lang::ui(h),
                        font.clone(),
                        t.dim_text,
                    );
                    x += w;
                }
                ui.painter()
                    .hline(head.x_range(), head.bottom(), Stroke::new(1.0, t.line));
                for (v, cells) in doc_rows.iter().enumerate() {
                    let (r, resp) = ui.allocate_exact_size(vec2(total, 18.0), Sense::click());
                    crate::a11y::item(&resp, &cells.join(", "), false);
                    if resp.hovered() {
                        ui.painter().rect_filled(r, 0.0, t.hot_bg);
                    }
                    let mut x = r.left();
                    let mut column = 0;
                    for (i, (c, w)) in cells.iter().zip(widths).enumerate() {
                        ui.painter().text(
                            egui::pos2(x + 4.0, r.center().y),
                            Align2::LEFT_CENTER,
                            c,
                            font.clone(),
                            t.text,
                        );
                        if resp
                            .interact_pointer_pos()
                            .is_some_and(|p| p.x >= x && p.x < x + w)
                        {
                            column = i;
                        }
                        x += w;
                    }
                    if resp.double_clicked() {
                        // the HTML columns insert their text, the others the character
                        insert = if column >= 3 && !cells[column].is_empty() {
                            Some(cells[column].clone())
                        } else {
                            char_of(
                                &self.tabs[self.active.min(self.tabs.len() - 1)].doc,
                                v as u8,
                            )
                            .map(|c| c.to_string())
                        };
                    }
                }
            });
        if let Some(text) = insert {
            let tab = self.tab();
            tab.doc.insert(&text);
            tab.view.focus = true;
            tab.view.reveal_caret = true;
        }
    }

    pub fn clipboard_history_ui(&mut self, ui: &mut Ui) {
        let t = self.theme;
        let font = FontId::proportional(12.0);
        let mut paste = None;
        egui::ScrollArea::vertical()
            .id_salt("clipboard_history")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let h = &mut self.clipboard_history;
                for (i, e) in h.entries.iter().enumerate() {
                    let (r, resp) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::click());
                    if h.selected == Some(i) {
                        ui.painter().rect_filled(r, 0.0, t.selection);
                    } else if resp.hovered() {
                        ui.painter().rect_filled(r, 0.0, t.hot_bg);
                    }
                    // one line of the text, as Notepad++ shows it
                    let shown: String = e
                        .chars()
                        .map(|c| {
                            if c == '\n' || c == '\r' || c == '\t' {
                                ' '
                            } else {
                                c
                            }
                        })
                        .take(64)
                        .collect();
                    crate::a11y::item(&resp, &shown, h.selected == Some(i));
                    ui.painter().with_clip_rect(r).text(
                        r.left_center() + vec2(4.0, 0.0),
                        Align2::LEFT_CENTER,
                        shown,
                        font.clone(),
                        t.text,
                    );
                    if resp.clicked() {
                        h.selected = Some(i);
                    }
                    if resp.double_clicked() {
                        paste = Some(e.clone());
                    }
                }
            });
        if let Some(text) = paste {
            let tab = self.tab();
            if !tab.view.read_only {
                tab.doc.insert(&text);
                tab.view.focus = true;
                tab.view.reveal_caret = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_rows() {
        let doc = Document::new();
        assert_eq!(ascii_row(&doc, 0)[2], "NULL");
        assert_eq!(
            ascii_row(&doc, 65),
            ["65", "41", "A", "", "&#65;", "&#x41;"].map(String::from)
        );
        assert_eq!(ascii_row(&doc, 38)[3], "&amp;");
        assert_eq!(ascii_row(&doc, 0x80)[2], "€");
        assert_eq!(ascii_row(&doc, 0x80)[4], "&#8364;");
        assert_eq!(ascii_row(&doc, 0xE9)[3], "&eacute;");
    }

    #[test]
    fn workspace_round_trip() {
        let base = Path::new("/w");
        let projects = vec![Node::Project {
            name: "P & Q".into(),
            children: vec![
                Node::Folder {
                    name: "src".into(),
                    children: vec![Node::File {
                        path: PathBuf::from("/w/src/a.rs"),
                    }],
                },
                Node::File {
                    path: PathBuf::from("/elsewhere/b.txt"),
                },
            ],
        }];
        let xml = write_workspace(&projects, base);
        assert!(xml.contains("<File name=\"src/a.rs\" />"));
        assert_eq!(parse_workspace(&xml, base).unwrap(), projects);
    }

    #[test]
    fn clipboard_history_keeps_latest_first() {
        let mut h = ClipboardHistory::default();
        h.add("a");
        h.add("b");
        h.add("a");
        assert_eq!(h.entries, ["a", "b"]);
    }
}
