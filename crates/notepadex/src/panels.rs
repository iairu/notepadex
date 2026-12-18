//! The docked panels of the View menu and toolbar: Folder as Workspace and
//! Document List on the left, Document Map and Function List on the
//! right, as Notepad++ docks them by default. Panels on the same side
//! share the dock and are switched with tabs at its bottom.

use crate::app::App;
use crate::dock::Place;
use crate::resources::cmd;
use egui::{pos2, vec2, Align2, Color32, FontId, Rect, Sense, Stroke, Ui};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    FolderAsWorkspace,
    DocumentList,
    DocumentMap,
    FunctionList,
    /// View > Project Panel 1 to 3 (0 to 2).
    Project(u8),
    /// Edit > Character Panel.
    Characters,
    /// Edit > Clipboard History.
    ClipboardHistory,
    /// Beyond Notepad++: View > Git > Git Panel.
    Git,
    /// Beyond Notepad++: View > Markdown Preview.
    MarkdownPreview,
    /// Beyond Notepad++: View > Backlinks (crate::wiki).
    Backlinks,
    /// Beyond Notepad++: View > CSV Table View.
    TableView,
}

impl Panel {
    pub fn title(self) -> &'static str {
        match self {
            Panel::FolderAsWorkspace => "Folder as Workspace",
            Panel::DocumentList => "Document List",
            Panel::DocumentMap => "Document Map",
            Panel::FunctionList => "Function List",
            Panel::Project(0) => "Project Panel 1",
            Panel::Project(1) => "Project Panel 2",
            Panel::Project(_) => "Project Panel 3",
            Panel::Characters => "ASCII Codes Insertion Panel",
            Panel::ClipboardHistory => "Clipboard History",
            Panel::Git => "Git",
            Panel::MarkdownPreview => crate::markdown::TITLE,
            Panel::Backlinks => crate::wiki::TITLE,
            Panel::TableView => crate::csv_view::TITLE,
        }
    }

    pub fn command(self) -> i32 {
        match self {
            Panel::FolderAsWorkspace => cmd::IDM_VIEW_FILEBROWSER,
            Panel::DocumentList => cmd::IDM_VIEW_DOCLIST,
            Panel::DocumentMap => cmd::IDM_VIEW_DOC_MAP,
            Panel::FunctionList => cmd::IDM_VIEW_FUNC_LIST,
            Panel::Project(n) => cmd::IDM_VIEW_PROJECT_PANEL_1 + n as i32,
            Panel::Characters => cmd::IDM_EDIT_CHAR_PANEL,
            Panel::ClipboardHistory => cmd::IDM_EDIT_CLIPBOARDHISTORY_PANEL,
            Panel::Git => crate::git::CMD_GIT_PANEL,
            Panel::MarkdownPreview => crate::markdown::CMD_MARKDOWN_PREVIEW,
            Panel::Backlinks => crate::wiki::CMD_BACKLINKS,
            Panel::TableView => crate::csv_view::CMD_TABLE_VIEW,
        }
    }

    pub fn from_command(id: i32) -> Option<Panel> {
        [
            Panel::FolderAsWorkspace,
            Panel::DocumentList,
            Panel::DocumentMap,
            Panel::FunctionList,
            Panel::Project(0),
            Panel::Project(1),
            Panel::Project(2),
            Panel::Characters,
            Panel::ClipboardHistory,
            Panel::Git,
            Panel::MarkdownPreview,
            Panel::Backlinks,
            Panel::TableView,
        ]
        .into_iter()
        .find(|p| p.command() == id)
    }

    /// Where the panel docks until it is moved: Notepad++'s left and
    /// right docks.
    pub fn default_place(self) -> Place {
        if matches!(
            self,
            Panel::FolderAsWorkspace | Panel::DocumentList | Panel::Project(_) | Panel::Git
        ) {
            Place::Left
        } else if self == Panel::TableView {
            // wide rather than tall
            Place::Bottom
        } else {
            Place::Right
        }
    }

    /// Its name in the docking manager (and config.xml).
    pub fn key(self) -> String {
        match self {
            Panel::Project(n) => format!("project{}", n + 1),
            p => format!("{p:?}").to_ascii_lowercase(),
        }
    }
}

#[derive(Debug, Default)]
pub struct Panels {
    /// Open panels in the order they were opened.
    pub open: Vec<Panel>,
    /// The panel shown in each dock (left, right, top, bottom).
    shown: [Option<Panel>; 4],
    /// Where every pane is docked, or floats.
    pub dock: crate::dock::Docking,
    /// Root folders of Folder as Workspace.
    pub folders: Vec<PathBuf>,
    /// Function List: the filter text.
    filter: String,
    /// Function List: sorted by name instead of by position.
    sorted: bool,
    /// Folder as Workspace: the file operation asking its question.
    pub fs_edit: Option<crate::folder_ops::Edit>,
    /// Folder as Workspace: the watcher of the folders and what it read.
    pub watch: crate::folder_watch::FolderWatch,
}

impl Panels {
    pub fn is_open(&self, p: Panel) -> bool {
        self.open.contains(&p)
    }

    pub fn place(&self, p: Panel) -> Place {
        self.dock.place(&p.key(), p.default_place())
    }

    /// Whether the panel can be seen: open, and the one shown in its dock
    /// (floating panels always are).
    fn visible(&self, p: Panel) -> bool {
        let place = self.place(p);
        self.is_open(p) && (place == Place::Float || self.shown[place.index()] == Some(p))
    }

    /// Shows a panel, or hides it when it is the one shown in its dock.
    pub fn toggle(&mut self, p: Panel) {
        if self.visible(p) {
            self.close(p);
        } else {
            if !self.is_open(p) {
                self.open.push(p);
            }
            let place = self.place(p);
            if place != Place::Float {
                self.shown[place.index()] = Some(p);
            }
        }
    }

    pub fn close(&mut self, p: Panel) {
        self.open.retain(|o| *o != p);
        for shown in &mut self.shown {
            if *shown == Some(p) {
                *shown = None;
            }
        }
    }

    /// The panel shown on `side`: the one picked there, else the first
    /// open panel docked there.
    fn shown_on(&self, side: Place) -> Option<Panel> {
        let here = |p: Panel| self.place(p) == side;
        self.shown[side.index()]
            .filter(|p| self.is_open(*p) && here(*p))
            .or_else(|| self.open.iter().copied().find(|p| here(*p)))
    }

    /// Adds a root folder to Folder as Workspace and shows it.
    pub fn add_folder(&mut self, dir: PathBuf) {
        if !self.folders.contains(&dir) {
            self.folders.push(dir);
        }
        if !self.visible(Panel::FolderAsWorkspace) {
            self.toggle(Panel::FolderAsWorkspace);
        }
    }
}

// ---- function list -------------------------------------------------------

/// A function (or class, section, heading) found in a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub line: usize,
}

/// Words that look like calls in C-like code but are statements.
const KEYWORDS: &[&str] = &[
    "if", "for", "while", "switch", "catch", "return", "sizeof", "do", "else", "new", "delete",
    "throw", "case", "foreach", "using", "lock", "fixed", "typeof", "when", "elif", "match",
];

fn ident_end(s: &str) -> usize {
    s.find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(s.len())
}

/// The name after `keyword ` at the start of `line` (after `prefixes`).
fn after_keyword<'a>(line: &'a str, keyword: &str, prefixes: &[&str]) -> Option<&'a str> {
    let mut rest = line.trim_start();
    loop {
        let before = rest;
        for p in prefixes {
            if let Some(r) = rest.strip_prefix(p) {
                if r.starts_with([' ', '\t', '(']) {
                    // "pub(crate)" and the like
                    rest = r.trim_start();
                    if let Some(r) = rest.strip_prefix('(') {
                        rest = r.split_once(')').map(|(_, r)| r).unwrap_or("").trim_start();
                    }
                }
            }
        }
        if rest == before {
            break;
        }
    }
    let r = rest.strip_prefix(keyword)?;
    if !r.starts_with([' ', '\t']) {
        return None;
    }
    let r = r.trim_start().trim_start_matches('*');
    let n = ident_end(r);
    (n > 0).then(|| &r[..n])
}

/// The function name of a C-like definition line: `type name(args) {`.
fn c_like(line: &str) -> Option<&str> {
    let t = line.trim();
    if t.starts_with(['#', '/', '*']) || t.ends_with(';') || !t.contains('(') {
        return None;
    }
    let open = t.find('(')?;
    let head = t[..open].trim_end();
    let start = head
        .rfind(|c: char| !(c.is_alphanumeric() || c == '_' || c == ':' || c == '~'))
        .map(|i| i + 1)
        .unwrap_or(0);
    let name = &head[start..];
    let simple = name.rsplit("::").next().unwrap_or(name);
    // a definition has a return type or a qualified name before the name
    let has_type = start > 0 || name.contains("::");
    if name.is_empty()
        || !has_type
        || KEYWORDS.contains(&simple)
        || name.starts_with(|c: char| c.is_ascii_digit())
        || head[..start]
            .trim_end()
            .ends_with(['=', '.', ',', '(', '!', '&', '|', '+', '-'])
        || head[..start].contains("return")
    {
        return None;
    }
    // the body follows on this line or the next
    let after = t[open..].rsplit(')').next().unwrap_or("");
    let tail = after.trim();
    (tail.is_empty() || tail.starts_with('{') || tail.starts_with("const") || tail.starts_with(':'))
        .then_some(name)
}

/// Finds the symbols of `text` for a file named `name` (by extension).
/// A small stand-in for Notepad++'s parser files until the language
/// servers provide document symbols.
pub fn symbols(name: &str, text: &str) -> Vec<Symbol> {
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut out = Vec::new();
    for (line, raw) in text.lines().enumerate() {
        let found: Option<String> = match ext.as_str() {
            "rs" => after_keyword(
                raw,
                "fn",
                &[
                    "pub", "const", "async", "unsafe", "extern", "\"C\"", "default",
                ],
            )
            .or_else(|| after_keyword(raw, "struct", &["pub"]))
            .or_else(|| after_keyword(raw, "enum", &["pub"]))
            .or_else(|| after_keyword(raw, "trait", &["pub"]))
            .map(str::to_string),
            "py" | "pyw" => after_keyword(raw, "def", &["async"])
                .or_else(|| after_keyword(raw, "class", &[]))
                .map(str::to_string),
            "js" | "mjs" | "cjs" | "ts" | "tsx" | "jsx" => {
                after_keyword(raw, "function", &["export", "default", "async"])
                    .or_else(|| after_keyword(raw, "class", &["export", "default"]))
                    .map(str::to_string)
                    .or_else(|| {
                        // const name = (...) => / async function
                        let t = raw.trim_start();
                        let t = t.strip_prefix("export ").unwrap_or(t);
                        let t = ["const ", "let ", "var "]
                            .iter()
                            .find_map(|k| t.strip_prefix(k))?;
                        let n = ident_end(t);
                        let rest = t[n..].trim_start().strip_prefix('=')?.trim_start();
                        let rest = rest.strip_prefix("async").unwrap_or(rest).trim_start();
                        (n > 0
                            && (rest.starts_with('(') && raw.contains("=>")
                                || rest.starts_with("function")))
                        .then(|| t[..n].to_string())
                    })
            }
            "go" => {
                let t = raw.trim_start();
                t.strip_prefix("func ").and_then(|r| {
                    let r = r.trim_start();
                    // methods: func (r *T) Name(
                    let r = if r.starts_with('(') {
                        r.split_once(')')?.1.trim_start()
                    } else {
                        r
                    };
                    let n = ident_end(r);
                    (n > 0).then(|| r[..n].to_string())
                })
            }
            "php" => after_keyword(
                raw,
                "function",
                &[
                    "public",
                    "private",
                    "protected",
                    "static",
                    "abstract",
                    "final",
                ],
            )
            .or_else(|| after_keyword(raw, "class", &["abstract", "final"]))
            .map(str::to_string),
            "c" | "h" | "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" | "java" | "cs" | "kt"
            | "swift" | "m" => {
                after_keyword(raw, "class", &["public", "abstract", "final", "static"])
                    .filter(|_| !raw.trim_end().ends_with(';'))
                    .map(str::to_string)
                    .or_else(|| c_like(raw).map(str::to_string))
            }
            "ini" | "inf" | "cfg" | "toml" | "reg" => {
                let t = raw.trim();
                t.strip_prefix('[')
                    .and_then(|r| r.strip_suffix(']'))
                    .map(|s| s.trim().to_string())
            }
            "md" | "markdown" => {
                let t = raw.trim_start();
                let hashes = t.chars().take_while(|c| *c == '#').count();
                (1..=6).contains(&hashes).then_some(()).and_then(|_| {
                    let rest = &t[hashes..];
                    rest.starts_with(' ')
                        .then(|| format!("{}{}", "  ".repeat(hashes - 1), rest.trim()))
                })
            }
            "sh" | "bash" | "zsh" => {
                let t = raw.trim_start();
                after_keyword(t, "function", &[])
                    .map(str::to_string)
                    .or_else(|| {
                        let n = ident_end(t);
                        (n > 0 && t[n..].trim_start().starts_with("()")).then(|| t[..n].to_string())
                    })
            }
            _ => None,
        };
        if let Some(name) = found {
            out.push(Symbol { name, line });
        }
    }
    out
}

// ---- drawing ---------------------------------------------------------------

impl App {
    /// The left and right docks, around the editor.
    pub fn panels_ui(&mut self, ui: &mut Ui) {
        // a panel just docked is the one shown on its side
        if let Some((key, place)) = self.panels.dock.docked.take() {
            let p = self.panels.open.iter().copied().find(|p| p.key() == key);
            if let (Some(p), true) = (p, place != Place::Float) {
                self.panels.shown[place.index()] = Some(p);
            }
        }
        // the docks of the sides: the panel shown, and tabs at the bottom
        // for the others docked there
        for side in Place::SIDES {
            let Some(shown) = self.panels.shown_on(side) else {
                continue;
            };
            let here: Vec<Panel> = self
                .panels
                .open
                .iter()
                .copied()
                .filter(|p| self.panels.place(*p) == side)
                .collect();
            let size = match (side, shown) {
                (Place::Top | Place::Bottom, Panel::TableView) => 280.0,
                (_, Panel::TableView) => 420.0,
                (Place::Top | Place::Bottom, _) => 200.0,
                (_, Panel::DocumentMap) => 140.0,
                (_, Panel::Characters) => 300.0,
                (_, Panel::MarkdownPreview) => 420.0,
                (_, Panel::Git) => 260.0,
                _ => 220.0,
            };
            let fill = self.theme.bg;
            let mut dock = std::mem::take(&mut self.panels.dock);
            dock.show(ui, side.name(), side, size, fill, |ui, dock| {
                self.panel_body(ui, dock, shown, side, &here);
            });
            dock.moved |= std::mem::take(&mut self.panels.dock.moved);
            self.panels.dock = dock;
        }
        // the floating panels, each a window of its own
        let floating: Vec<Panel> = self
            .panels
            .open
            .iter()
            .copied()
            .filter(|p| self.panels.place(*p) == Place::Float)
            .collect();
        for p in floating {
            let fill = self.theme.bg;
            let mut dock = std::mem::take(&mut self.panels.dock);
            dock.show(ui, &p.key(), Place::Float, 320.0, fill, |ui, dock| {
                self.panel_body(ui, dock, p, Place::Float, &[p]);
            });
            self.panels.dock = dock;
        }
    }

    /// A panel in its dock or window: the caption, the panel, and the tabs
    /// of the other panels docked with it.
    fn panel_body(
        &mut self,
        ui: &mut Ui,
        dock: &mut crate::dock::Docking,
        shown: Panel,
        place: Place,
        here: &[Panel],
    ) {
        let t = self.theme;
        let caption = dock.caption(ui, &shown.key(), shown.title(), place, &t);
        if caption.close {
            self.panels.close(shown);
            return;
        }
        let tabs_h = if here.len() > 1 { 24.0 } else { 0.0 };
        let body = Rect::from_min_max(
            ui.cursor().min,
            pos2(ui.max_rect().right(), ui.max_rect().bottom() - tabs_h),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            ui.set_clip_rect(body.intersect(ui.clip_rect()));
            match shown {
                Panel::DocumentList => self.document_list_ui(ui),
                Panel::FolderAsWorkspace => self.folder_ui(ui),
                Panel::DocumentMap => self.document_map_ui(ui),
                Panel::FunctionList => self.function_list_ui(ui),
                Panel::Project(n) => self.project_panel_ui(ui, n as usize),
                Panel::Characters => self.char_panel_ui(ui),
                Panel::ClipboardHistory => self.clipboard_history_ui(ui),
                Panel::Git => {
                    egui::Frame::new()
                        .inner_margin(egui::Margin::symmetric(6, 0))
                        .show(ui, |ui| crate::git::panel_ui(self, ui));
                }
                Panel::MarkdownPreview => crate::markdown::panel_ui(self, ui),
                Panel::Backlinks => crate::wiki::panel_ui(self, ui),
                Panel::TableView => crate::csv_view::panel_ui(self, ui),
            }
        });
        if place == Place::Float {
            // a window takes the room its panel asks for
            ui.allocate_rect(body, Sense::hover());
        }
        if here.len() > 1 {
            let strip = Rect::from_min_max(
                pos2(ui.max_rect().left(), ui.max_rect().bottom() - tabs_h),
                ui.max_rect().right_bottom(),
            );
            ui.painter()
                .hline(strip.x_range(), strip.top(), Stroke::new(1.0, t.line));
            let mut x = strip.left() + 2.0;
            for &p in here {
                let font = FontId::proportional(11.5);
                let g = ui.painter().layout_no_wrap(p.title().into(), font, t.text);
                let r = Rect::from_min_size(
                    pos2(x, strip.top()),
                    vec2(g.size().x + 12.0, tabs_h - 2.0),
                );
                let resp = ui.interact(
                    r,
                    ui.scope_id().with(("dock_tab", p.title())),
                    Sense::click(),
                );
                crate::a11y::tab(&resp, p.title(), p == shown);
                let fill = if p == shown {
                    t.ctrl_bg
                } else if resp.hovered() {
                    t.hot_bg
                } else {
                    t.bg
                };
                ui.painter().rect_filled(r, 0.0, fill);
                ui.painter().galley(r.min + vec2(6.0, 4.0), g, t.text);
                if resp.clicked() {
                    self.panels.shown[place.index()] = Some(p);
                }
                x = r.right() + 1.0;
            }
        }
    }

    fn document_list_ui(&mut self, ui: &mut Ui) {
        let t = self.theme;
        let mut activate = None;
        // header: Name | Ext.
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
        let ext_w = 48.0;
        let font = FontId::proportional(12.0);
        ui.painter().text(
            head.left_center() + vec2(22.0, 0.0),
            Align2::LEFT_CENTER,
            "Name",
            font.clone(),
            t.dim_text,
        );
        ui.painter().text(
            pos2(head.right() - ext_w, head.center().y),
            Align2::LEFT_CENTER,
            "Ext.",
            font.clone(),
            t.dim_text,
        );
        ui.painter()
            .hline(head.x_range(), head.bottom(), Stroke::new(1.0, t.line));
        egui::ScrollArea::vertical()
            .id_salt("doclist")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (i, tab) in self.tabs.iter().enumerate() {
                    let (r, resp) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::click());
                    crate::a11y::item(&resp, &tab.name(), i == self.active);
                    if i == self.active {
                        ui.painter().rect_filled(r, 0.0, t.selection);
                    } else if resp.hovered() {
                        ui.painter().rect_filled(r, 0.0, t.hot_bg);
                    }
                    // saved / unsaved, as on the tabs
                    let icon =
                        Rect::from_center_size(r.left_center() + vec2(11.0, 0.0), vec2(10.0, 10.0));
                    let colour = if tab.doc.is_dirty() {
                        Color32::from_rgb(0xD0, 0x30, 0x30)
                    } else {
                        Color32::from_rgb(0x3A, 0x7B, 0xD5)
                    };
                    // the file's icon of the extension icon theme, if any
                    let themed = crate::file_icons::file(
                        ui.ctx(),
                        self.extensions.store.icon_theme(),
                        Path::new(&tab.name()),
                    );
                    if let Some(tex) = themed {
                        crate::file_icons::paint(ui, &tex, icon);
                        if tab.doc.is_dirty() {
                            ui.painter().circle_filled(icon.right_bottom(), 3.0, colour);
                        }
                    } else {
                        ui.painter().rect_filled(icon, 1.5, colour);
                    }
                    let name = tab.name();
                    let (stem, ext) = match name.rsplit_once('.') {
                        Some((s, e)) if !s.is_empty() && tab.doc.path.is_some() => {
                            (s.to_string(), format!(".{e}"))
                        }
                        _ => (name.clone(), String::new()),
                    };
                    let clip = Rect::from_min_max(r.min, pos2(r.right() - ext_w - 4.0, r.bottom()));
                    ui.painter().with_clip_rect(clip).text(
                        r.left_center() + vec2(22.0, 0.0),
                        Align2::LEFT_CENTER,
                        stem,
                        font.clone(),
                        t.text,
                    );
                    ui.painter().text(
                        pos2(r.right() - ext_w, r.center().y),
                        Align2::LEFT_CENTER,
                        ext,
                        font.clone(),
                        t.text,
                    );
                    if resp.on_hover_text(tab.full_name()).clicked() {
                        activate = Some(i);
                    }
                }
            });
        if let Some(i) = activate {
            self.activate(i);
        }
    }

    fn folder_ui(&mut self, ui: &mut Ui) {
        if self.panels.folders.is_empty() {
            ui.add_space(8.0);
            ui.vertical_centered(|ui| {
                ui.label("No folder in the workspace.");
                if !crate::platform::IS_WEB && ui.button("Add Folder...").clicked() {
                    self.pending_commands
                        .push(cmd::IDM_FILE_OPENFOLDERASWORKSPACE);
                }
            });
            return;
        }
        let ctx = ui.ctx().clone();
        if self.panels.watch.sync(&ctx, &self.panels.folders) {
            // the git colours follow files changed by other programs too
            self.git.poll_now(ctx.input(|i| i.time));
        }
        let mut open = None;
        let mut remove = None;
        let mut action = None;
        let mut dropped = None;
        let git = crate::folder_ops::git_colours(self);
        // Preferences > MISC. > "Allow loading symlinks in Folder as
        // Workspace panel"
        let links = self
            .dialogs
            .preference_page("MISC.")
            .checked("IDC_CHECK_ALOOWSIMLINKFAW");
        let icons = self.extensions.store.icon_theme();
        egui::ScrollArea::both()
            .id_salt("folders")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (i, root) in self.panels.folders.iter().enumerate() {
                    let name = root
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| root.display().to_string());
                    let mut tree = Tree {
                        open: &mut open,
                        action: &mut action,
                        dropped: &mut dropped,
                        watch: &mut self.panels.watch,
                        links,
                        git: &git,
                        icons,
                    };
                    let resp = egui::CollapsingHeader::new(name)
                        .id_salt(("root", root))
                        .default_open(true)
                        .show(ui, |ui| folder_tree(ui, root, &mut tree))
                        .header_response;
                    drop_target(ui, &resp, root, &mut dropped);
                    resp.on_hover_text(root.display().to_string())
                        .context_menu(|ui| {
                            if ui.button("Remove").clicked() {
                                remove = Some(i);
                                ui.close();
                            }
                            if !crate::platform::IS_WEB {
                                ui.separator();
                                crate::folder_ops::context_menu(ui, root, true, &mut action);
                            }
                        });
                }
            });
        if let Some(i) = remove {
            self.panels.folders.remove(i);
        }
        if let Some(path) = open {
            self.open_path(&path);
        }
        if let Some(d) = dropped {
            crate::folder_ops::drop(self, &ctx, d);
        }
        if let Some(a) = action {
            crate::folder_ops::start(self, &ctx, a);
        }
        crate::folder_ops::dialog_ui(self, &ctx);
    }

    fn document_map_ui(&mut self, ui: &mut Ui) {
        let t = self.theme;
        let area = ui.available_rect_before_wrap();
        let resp = ui.allocate_rect(area, Sense::click_and_drag());
        let painter = ui.painter_at(area);
        painter.rect_filled(area, 0.0, self.settings.colors.bg);
        // MISC. > "Peek on document map": the document of the tab under
        // the pointer
        let peeked = self
            .switcher
            .peek_map
            .and_then(|id| self.tabs.iter().position(|t| t.id == id));
        let tab = &self.tabs[peeked.unwrap_or(self.active.min(self.tabs.len() - 1))];
        let doc = &tab.doc;
        let lines = doc.len_lines();
        let (vis_a, vis_b) = tab.view.visible_lines;
        // two pixels per line; a long document scrolls with the view
        let line_h = 2.0;
        let fits = (area.height() / line_h) as usize;
        let top = if lines <= fits {
            0
        } else {
            let mid = (vis_a + vis_b) / 2;
            mid.saturating_sub(fits / 2).min(lines - fits)
        };
        let ink = self.settings.colors.fg.gamma_multiply(0.55);
        let cell = 1.2;
        let mut mesh = egui::Mesh::default();
        for line in top..(top + fits).min(lines) {
            let y = area.top() + (line - top) as f32 * line_h;
            let text = doc.line_text(line);
            let mut col = 0usize;
            let mut run: Option<usize> = None;
            for c in text.chars().chain(std::iter::once(' ')) {
                let w = if c == '\t' {
                    self.settings.tab_width - col % self.settings.tab_width.max(1)
                } else {
                    1
                };
                if c.is_whitespace() {
                    if let Some(s) = run.take() {
                        let r = Rect::from_min_max(
                            pos2(area.left() + 2.0 + s as f32 * cell, y),
                            pos2(area.left() + 2.0 + col as f32 * cell, y + line_h - 0.6),
                        );
                        if r.left() < area.right() {
                            mesh.add_colored_rect(r.intersect(area), ink);
                        }
                    }
                } else if run.is_none() {
                    run = Some(col);
                }
                col += w;
            }
        }
        painter.add(mesh);
        // the part shown in the editor
        let zone = Rect::from_min_max(
            pos2(
                area.left(),
                area.top() + vis_a.saturating_sub(top) as f32 * line_h,
            ),
            pos2(
                area.right(),
                area.top() + (vis_b.saturating_sub(top)) as f32 * line_h,
            ),
        );
        painter.rect_filled(zone, 0.0, t.accent.gamma_multiply(0.18));
        painter.rect_stroke(
            zone,
            0.0,
            Stroke::new(1.0, t.accent.gamma_multiply(0.6)),
            egui::StrokeKind::Inside,
        );
        if peeked.is_some() {
            return;
        }
        if let Some(p) = resp
            .interact_pointer_pos()
            .filter(|_| resp.clicked() || resp.dragged())
        {
            let line = top + ((p.y - area.top()) / line_h).max(0.0) as usize;
            let half = (vis_b - vis_a) / 2;
            let index = self.active.min(self.tabs.len() - 1);
            let view = &mut self.tabs[index].view;
            view.scroll_to_line = Some(line.saturating_sub(half).min(lines.saturating_sub(1)));
        }
    }

    fn function_list_ui(&mut self, ui: &mut Ui) {
        let t = self.theme;
        let index = self.active.min(self.tabs.len() - 1);
        let (name, text, caret_line) = {
            let tab = &self.tabs[index];
            (
                tab.name(),
                tab.doc.text(),
                tab.doc.line_of(tab.doc.sel.caret),
            )
        };
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.panels.filter)
                    .hint_text("Search")
                    .desired_width((ui.available_width() - 44.0).max(20.0)),
            );
            let sort = if self.panels.sorted { "↕" } else { "A↓" };
            if ui
                .button(sort)
                .on_hover_text(if self.panels.sorted {
                    "Order of appearance"
                } else {
                    "Sort"
                })
                .clicked()
            {
                self.panels.sorted = !self.panels.sorted;
            }
        });
        // the outline of the syntax tree (zedex's outline queries) or of
        // the language server, else the function list's own patterns
        let mut list = match crate::breadcrumbs::outline(self, index) {
            Some((_, outline)) => {
                let doc = &self.tabs[index].doc;
                outline
                    .iter()
                    .map(|e| Symbol {
                        name: format!("{}{}", "  ".repeat(e.depth), e.name()),
                        line: doc.line_of(e.name_start),
                    })
                    .collect()
            }
            None => symbols(&name, &text),
        };
        let filter = self.panels.filter.to_lowercase();
        list.retain(|s| filter.is_empty() || s.name.to_lowercase().contains(&filter));
        // the function the caret is in: the last one above it
        // (the first of several on that line: a server's outline nests a
        // struct's fields on its line)
        let current = list
            .iter()
            .filter(|s| s.line <= caret_line)
            .map(|s| s.line)
            .max()
            .and_then(|l| list.iter().find(|s| s.line == l).cloned());
        if self.panels.sorted {
            list.sort_by_key(|s| s.name.trim_start().to_lowercase());
        }
        let mut go = None;
        egui::ScrollArea::vertical()
            .id_salt("funclist")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if list.is_empty() {
                    ui.weak("No functions found");
                }
                for s in &list {
                    let selected = current.as_ref() == Some(s);
                    let resp = ui.add(egui::Button::selectable(selected, s.name.as_str()).fill(
                        if selected {
                            t.selection
                        } else {
                            Color32::TRANSPARENT
                        },
                    ));
                    if resp.on_hover_text(format!("Line {}", s.line + 1)).clicked() {
                        go = Some(s.line);
                    }
                }
            });
        if let Some(line) = go {
            let tab = &mut self.tabs[index];
            let pos = tab.doc.line_start(line);
            tab.doc.set_caret(pos, false);
            tab.view.reveal_caret = true;
            tab.view.desired_col = None;
            tab.view.focus = true;
        }
    }
}

/// What the tree of Folder as Workspace reports and reads.
struct Tree<'a> {
    open: &'a mut Option<PathBuf>,
    action: &'a mut Option<crate::folder_ops::Action>,
    dropped: &'a mut Option<crate::folder_ops::Drop>,
    watch: &'a mut crate::folder_watch::FolderWatch,
    links: bool,
    git: &'a std::collections::HashMap<PathBuf, char>,
    icons: Option<&'a nex_ext::IconTheme>,
}

/// One folder of Folder as Workspace: sub-folders first, then files, each
/// by name; read when it is expanded, and again when the disk changes.
fn folder_tree(ui: &mut Ui, dir: &Path, tree: &mut Tree) {
    let links = tree.links;
    let icons = tree.icons;
    let entries: Vec<crate::folder_watch::Entry> = match tree.watch.list(ui.ctx(), dir) {
        Ok(entries) => entries
            .iter()
            .filter(|e| links || !e.link)
            .cloned()
            .collect(),
        Err(_) => {
            ui.weak("(cannot be read)");
            return;
        }
    };
    for crate::folder_watch::Entry {
        dir: is_dir,
        name,
        path,
        ..
    } in entries
    {
        // git: changed files (and the folders holding them) in colour
        let colour = crate::folder_ops::colour_of(tree.git.get(&path));
        let text = |t: String| {
            let mut text = egui::RichText::new(t);
            if let Some(c) = colour {
                text = text.color(c);
            }
            text
        };
        let resp = if is_dir {
            let id = ui.make_persistent_id(("dir", &path));
            // the header's own id (it is made inside a child ui), as it was
            // last frame: whether the folder is open, before it is drawn
            let header_id = ui.ctx().data(|d| d.get_temp::<egui::Id>(id.with("header")));
            let expanded = header_id
                .and_then(|h| egui::collapsing_header::CollapsingState::load(ui.ctx(), h))
                .is_some_and(|s| s.is_open());
            let mut header = egui::CollapsingHeader::new(text(name.clone()))
                .id_salt(("dir", &path))
                .default_open(false);
            if let Some(tex) = crate::file_icons::folder(ui.ctx(), icons, &path, expanded) {
                header = header.icon(move |ui, _openness, resp| {
                    crate::file_icons::paint(ui, &tex, resp.rect);
                });
            }
            // the drag is sensed under the header (where it was last
            // frame), so the header keeps its clicks: egui gives a click to
            // the widget on top only when that one senses clicks
            let drag_id = id.with("dnd");
            let drag = (!crate::platform::IS_WEB)
                .then(|| ui.ctx().data(|d| d.get_temp::<egui::Rect>(drag_id)))
                .flatten()
                .map(|r| ui.interact(r, drag_id, Sense::drag()));
            let resp = header
                .show(ui, |ui| folder_tree(ui, &path, tree))
                .header_response;
            ui.ctx().data_mut(|d| {
                d.insert_temp(drag_id, resp.rect);
                d.insert_temp(id.with("header"), resp.id);
            });
            if let Some(drag) = drag {
                drag_source(ui, &drag, &path, &name);
            }
            // a folder held under a drag opens, to drop deeper
            if !expanded
                && resp
                    .dnd_hover_payload::<crate::folder_ops::Dragged>()
                    .is_some()
            {
                // (the time read first: the context is locked in data_mut)
                let now = ui.input(|i| i.time);
                let held = ui.ctx().data_mut(|d| {
                    now - *d.get_temp_mut_or_insert_with(id.with("dnd_hold"), || now)
                });
                if held > 0.7 {
                    let mut state =
                        egui::collapsing_header::CollapsingState::load_with_default_open(
                            ui.ctx(),
                            resp.id,
                            false,
                        );
                    state.set_open(true);
                    state.store(ui.ctx());
                    ui.ctx().request_repaint();
                } else {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(100));
                }
            } else {
                ui.ctx().data_mut(|d| d.remove::<f64>(id.with("dnd_hold")));
            }
            resp
        } else {
            let resp = match crate::file_icons::file(ui.ctx(), icons, &path) {
                Some(tex) => {
                    ui.horizontal(|ui| {
                        ui.add_space(4.0);
                        let (r, _) = ui.allocate_exact_size(
                            vec2(crate::file_icons::SIZE, crate::file_icons::SIZE),
                            Sense::hover(),
                        );
                        crate::file_icons::paint(ui, &tex, r);
                        ui.add(
                            egui::Label::new(text(name.clone()))
                                .sense(Sense::click_and_drag())
                                .selectable(false)
                                .truncate(),
                        )
                    })
                    .inner
                }
                None => ui.add(
                    egui::Label::new(text(format!("  {name}")))
                        .sense(Sense::click_and_drag())
                        .selectable(false)
                        .truncate(),
                ),
            };
            if resp.double_clicked() {
                *tree.open = Some(path.clone());
            }
            if !crate::platform::IS_WEB {
                drag_source(ui, &resp, &path, &name);
            }
            resp
        };
        if !crate::platform::IS_WEB {
            // on a file: into the folder holding it
            let into = if is_dir {
                path.clone()
            } else {
                path.parent().unwrap_or(&path).to_path_buf()
            };
            drop_target(ui, &resp, &into, tree.dropped);
            resp.context_menu(|ui| crate::folder_ops::context_menu(ui, &path, is_dir, tree.action));
        }
    }
}

/// Lets a file or folder of the tree be dragged (onto a folder, to move it
/// there), shown by its name under the pointer; `drag` senses the drag.
fn drag_source(ui: &mut Ui, drag: &egui::Response, path: &Path, name: &str) {
    let row = drag;
    drag.dnd_set_drag_payload(crate::folder_ops::Dragged(path.to_path_buf()));
    if drag.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        if let Some(pos) = ui.ctx().pointer_interact_pos() {
            let copy = ui.input(|i| i.modifiers.ctrl || i.modifiers.alt);
            let label = if copy {
                format!("+ {name}")
            } else {
                name.to_string()
            };
            egui::Area::new(row.id.with("dnd_label"))
                .order(egui::Order::Tooltip)
                .fixed_pos(pos + vec2(14.0, 6.0))
                .interactable(false)
                .show(ui.ctx(), |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.label(label);
                    });
                });
        }
    }
}

/// Takes a drag of the tree dropped on `row`, into the folder `into`
/// (Ctrl or Alt held: a copy), and outlines the row while one is over it.
fn drop_target(
    ui: &mut Ui,
    row: &egui::Response,
    into: &Path,
    out: &mut Option<crate::folder_ops::Drop>,
) {
    let Some(dragged) = row.dnd_hover_payload::<crate::folder_ops::Dragged>() else {
        return;
    };
    let from = &dragged.0;
    // nowhere to go: onto itself, into itself, or where it already is
    if into.starts_with(from) || from.parent() == Some(into) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::NoDrop);
        return;
    }
    let colour = ui.visuals().selection.stroke.color;
    ui.painter().rect_stroke(
        row.rect.expand(1.0),
        2.0,
        egui::Stroke::new(1.5, colour),
        egui::StrokeKind::Outside,
    );
    if let Some(dragged) = row.dnd_release_payload::<crate::folder_ops::Dragged>() {
        *out = Some(crate::folder_ops::Drop {
            from: dragged.0.clone(),
            to_dir: into.to_path_buf(),
            copy: ui.input(|i| i.modifiers.ctrl || i.modifiers.alt),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(file: &str, text: &str) -> Vec<String> {
        symbols(file, text).into_iter().map(|s| s.name).collect()
    }

    #[test]
    fn finds_functions() {
        assert_eq!(
            names(
                "a.rs",
                "pub fn one() {}\nfn two<T>(x: T) {}\npub(crate) async fn three() {}\nstruct S;\n// fn no()\nlet f = fun();"
            ),
            ["one", "two", "three", "S"]
        );
        assert_eq!(
            names("a.py", "def f(x):\n  async def g():\nclass C:\nx = def_y"),
            ["f", "g", "C"]
        );
        assert_eq!(
            names("a.c", "int main(int argc, char **argv)\n{\n  if (x) {\n  return foo(1);\n}\nstatic void Cls::run() const {\nint decl(void);"),
            ["main", "Cls::run"]
        );
        assert_eq!(
            names(
                "a.js",
                "function a() {}\nexport const b = (x) => x;\nconst c = 3;\nclass D {}"
            ),
            ["a", "b", "D"]
        );
        assert_eq!(
            names("a.go", "func main() {\nfunc (r *T) Get() int {"),
            ["main", "Get"]
        );
        assert_eq!(names("a.ini", "[core]\nx=1\n[ui]"), ["core", "ui"]);
        assert_eq!(names("a.md", "# Title\ntext\n## Part"), ["Title", "  Part"]);
        assert!(names("a.txt", "fn x() {}").is_empty());
        assert_eq!(symbols("a.rs", "\nfn x() {}")[0].line, 1);
    }

    #[test]
    fn docks() {
        let mut p = Panels::default();
        p.toggle(Panel::DocumentList);
        p.toggle(Panel::FolderAsWorkspace);
        assert_eq!(p.shown[0], Some(Panel::FolderAsWorkspace));
        // the shown panel's command hides it; the other one shows again
        p.toggle(Panel::FolderAsWorkspace);
        assert_eq!(p.shown_on(Place::Left), Some(Panel::DocumentList));
        assert!(!p.is_open(Panel::FolderAsWorkspace));
        p.toggle(Panel::DocumentMap);
        assert_eq!(p.shown_on(Place::Right), Some(Panel::DocumentMap));
        // moved to the bottom, it leaves the right dock
        p.dock.set_place(&Panel::DocumentMap.key(), Place::Bottom);
        assert_eq!(p.shown_on(Place::Right), None);
        assert_eq!(p.shown_on(Place::Bottom), Some(Panel::DocumentMap));
        // floating, it is shown on its own and its command hides it
        p.dock.set_place(&Panel::DocumentList.key(), Place::Float);
        assert!(p.visible(Panel::DocumentList));
        p.toggle(Panel::DocumentList);
        assert!(!p.is_open(Panel::DocumentList));
        assert_eq!(
            Panel::from_command(cmd::IDM_VIEW_FUNC_LIST),
            Some(Panel::FunctionList)
        );
    }
}
