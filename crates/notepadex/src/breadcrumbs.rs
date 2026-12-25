//! Beyond Notepad++: the breadcrumbs, as in Zed. A bar above each view's
//! editor shows where the caret is: the file's path (from its Folder as
//! Workspace root when it is in one) and the items of the outline around
//! the caret (`impl Display for Point › fn fmt`). A click on an item goes
//! to it; a click on the path opens the document's outline in the command
//! palette (`@`). View > Breadcrumbs shows or hides the bar.
//!
//! The outline comes from the syntax tree (zedex's `outline.scm` queries,
//! [`nex_syntax::outline`]), as in Zed; a language without one uses its
//! language server's document symbols. The Function List and the
//! palette's `@` use the same outline.

use crate::app::App;
use crate::scroll_menu::ResponseExt as _;
use crate::syntax::Ask;
use egui::{Color32, Rect, Sense, Ui};

pub const CMD_BREADCRUMBS: i32 = 900_600;
pub const TITLE: &str = "Breadcrumbs";

pub fn handles(id: i32) -> bool {
    id == CMD_BREADCRUMBS
}

/// Height of the bar, in points.
pub const HEIGHT: f32 = 22.0;

/// The bar's state, and the palette's `@` when it shows the syntax tree's
/// outline.
pub struct Breadcrumbs {
    /// View > Breadcrumbs.
    pub show: bool,
    /// The palette lists this outline (tab and revision): its rows go to
    /// these places (tab, start and end of the name, in chars).
    palette_for: Option<(u64, u64)>,
    targets: Vec<(u64, usize, usize)>,
}

impl Default for Breadcrumbs {
    fn default() -> Self {
        Breadcrumbs {
            show: true,
            palette_for: None,
            targets: Vec::new(),
        }
    }
}

/// An item of a document's outline, in chars of the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub depth: usize,
    /// As it reads in the document (`pub fn main`) for the syntax tree's
    /// outline; the name for a language server's.
    pub text: String,
    /// Where the name is in `text` (bytes).
    pub names: Vec<std::ops::Range<usize>>,
    /// The whole item.
    pub start: usize,
    pub end: usize,
    /// Its name: where the caret goes.
    pub name_start: usize,
    pub name_end: usize,
}

impl Entry {
    /// The name alone (`Display for Point`: from the first name to the
    /// last), for the Function List.
    pub fn name(&self) -> String {
        let (Some(first), Some(last)) = (self.names.first(), self.names.last()) else {
            return self.text.clone();
        };
        self.text
            .get(first.start..last.end)
            .unwrap_or(&self.text)
            .to_string()
    }
}

/// Where an outline comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    SyntaxTree,
    LanguageServer,
}

/// The outline of tab `index`'s document: from the syntax tree when its
/// language has an outline query, else from its language server when it
/// has answered for the text as it is. `None` when neither has one.
pub fn outline(app: &mut App, index: usize) -> Option<(Source, Vec<Entry>)> {
    let doc_index = crate::views::document_index(app, index);
    // the text behind a diagram is not read for it
    if crate::diagram::shows(app, doc_index) {
        return None;
    }
    let language = crate::lsp::language_of(app, doc_index);
    let tab = &app.tabs[doc_index];
    if let Some(items) = app.syntax.outline(tab.id, language, &tab.doc, Ask::Now) {
        let entries = items.iter().map(|i| entry(&tab.doc, i)).collect();
        return Some((Source::SyntaxTree, entries));
    }
    server_outline(app, doc_index).map(|e| (Source::LanguageServer, e))
}

/// An item of the syntax tree's outline of `doc`.
fn entry(doc: &nex_core::Document, i: &nex_syntax::OutlineItem) -> Entry {
    let c = |b: usize| doc.offset_to_char(b);
    Entry {
        depth: i.depth,
        text: i.text.clone(),
        names: i.name_ranges.clone(),
        start: c(i.range.start),
        end: c(i.range.end),
        name_start: c(i.name_range.start),
        name_end: c(i.name_range.end),
    }
}

/// The items of tab `index`'s outline around char `caret`, outermost
/// first. The bar asks for them every frame, so only these few are made
/// into entries, not the whole outline.
fn crumbs(app: &mut App, index: usize, caret: usize) -> Vec<Entry> {
    let doc_index = crate::views::document_index(app, index);
    // the text behind a diagram is not read for it
    if crate::diagram::shows(app, doc_index) {
        return Vec::new();
    }
    let language = crate::lsp::language_of(app, doc_index);
    let tab = &app.tabs[doc_index];
    let busy = app.pace.busy(tab.id, &tab.doc);
    if let Some(items) = app
        .syntax
        .outline(tab.id, language, &tab.doc, Ask::drawing(busy))
    {
        let at = tab.doc.char_to_offset(caret);
        return nex_syntax::outline::symbols_containing(&items, at)
            .into_iter()
            .map(|i| entry(&tab.doc, i))
            .collect();
    }
    let entries = server_outline(app, doc_index).unwrap_or_default();
    containing(&entries, caret).into_iter().cloned().collect()
}

fn server_outline(app: &App, index: usize) -> Option<Vec<Entry>> {
    let symbols = crate::lsp_features::outline_symbols(app, index)?;
    let doc = &app.tabs[index].doc;
    Some(
        symbols
            .iter()
            .map(|s| {
                let at = |p| crate::lsp::from_lsp(doc, p);
                Entry {
                    depth: s.depth as usize,
                    text: s.name.clone(),
                    names: std::iter::once(0..s.name.len()).collect(),
                    start: at(s.range.start),
                    end: at(s.range.end),
                    name_start: at(s.selection.start),
                    name_end: at(s.selection.end),
                }
            })
            .collect(),
    )
}

/// The items around char `pos`, outermost first, one per depth (as zedex's
/// `symbols_containing`: an item that ends or starts right at `pos` counts
/// as around it).
pub fn containing(entries: &[Entry], pos: usize) -> Vec<&Entry> {
    let start = pos.saturating_sub(1);
    let end = pos + 1;
    let mut out: Vec<&Entry> = Vec::new();
    for e in entries {
        if e.end < start || e.start > end {
            continue;
        }
        if out.last().is_some_and(|prev| e.depth <= prev.depth) {
            continue;
        }
        out.push(e);
    }
    out
}

/// The path the bar starts with: from the Folder as Workspace root the
/// file is in (with the root's name), else the whole path; the tab's name
/// for a new document.
pub fn path_label(
    folders: &[std::path::PathBuf],
    path: Option<&std::path::Path>,
    name: &str,
) -> String {
    let Some(path) = path else {
        return name.to_string();
    };
    let root = folders
        .iter()
        .filter(|f| path.starts_with(f))
        .max_by_key(|f| f.components().count());
    match root {
        Some(root) => {
            let rel = path.strip_prefix(root).unwrap_or(path);
            let base = root
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| root.display().to_string());
            let mut s = base;
            for c in rel.components() {
                s.push('/');
                s.push_str(&c.as_os_str().to_string_lossy());
            }
            s
        }
        None => path.display().to_string(),
    }
}

/// What a click on the bar asks for.
enum Click {
    Outline,
    Go(usize, usize),
    CopyPath(String),
    Hide,
}

/// Draws the bar of tab `index` (the focused view's or the other's) at the
/// top of `ui`, and does what is clicked.
pub fn bar(app: &mut App, ui: &mut Ui, index: usize) {
    let doc_index = crate::views::document_index(app, index);
    let t = app.theme;
    let (label, full_path) = {
        let tab = &app.tabs[doc_index];
        (
            path_label(&app.panels.folders, tab.doc.path.as_deref(), &tab.name()),
            tab.doc.path.as_ref().map(|p| p.display().to_string()),
        )
    };
    // the caret of the view drawn (the other view keeps its own)
    let caret = if doc_index != index {
        app.tabs[index]
            .split
            .saved_sel
            .map(|s| s.caret)
            .unwrap_or(app.tabs[doc_index].doc.sel.caret)
    } else {
        app.tabs[index].doc.sel.caret
    };
    let crumbs = crumbs(app, index, caret);

    let width = ui.available_width();
    // no gap below the bar: the editor starts right under it (a gap would
    // show the dark panel behind as a black line)
    let spacing = ui.spacing().item_spacing.y;
    ui.spacing_mut().item_spacing.y = 0.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, HEIGHT), Sense::hover());
    ui.spacing_mut().item_spacing.y = spacing;
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, t.bg);
    painter.line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        egui::Stroke::new(1.0, t.line),
    );
    let font = egui::FontId::proportional(12.5);
    let mono = egui::FontId::monospace(12.0);
    let sep = "  ›  ";
    let galley = |text: &str, font: &egui::FontId, color: Color32| {
        ui.fonts_mut(|f| f.layout_no_wrap(text.to_string(), font.clone(), color))
    };
    // the crumbs as laid out text: the path, then each item with its name
    // in the text colour and the rest dimmed
    let item_job = |e: &Entry| {
        let mut job = egui::text::LayoutJob::default();
        let mut at = 0;
        let add = |job: &mut egui::text::LayoutJob, s: &str, c: Color32| {
            if !s.is_empty() {
                job.append(s, 0.0, egui::TextFormat::simple(mono.clone(), c));
            }
        };
        for r in &e.names {
            let r = r.start.min(e.text.len())..r.end.min(e.text.len());
            add(&mut job, e.text.get(at..r.start).unwrap_or(""), t.dim_text);
            add(&mut job, e.text.get(r.clone()).unwrap_or(""), t.text);
            at = r.end;
        }
        add(&mut job, e.text.get(at..).unwrap_or(""), t.dim_text);
        job
    };
    let path_g = galley(&label, &font, t.dim_text);
    let sep_g = galley(sep, &font, t.disabled_text);
    let mut items: Vec<_> = crumbs
        .iter()
        .map(|e| ui.fonts_mut(|f| f.layout_job(item_job(e))))
        .collect();
    // too wide: the outer items go first, then the path is cut
    let pad = 8.0;
    let total = |items: &[std::sync::Arc<egui::Galley>], path_w: f32| {
        path_w
            + items
                .iter()
                .map(|g| g.size().x + sep_g.size().x)
                .sum::<f32>()
            + pad * 2.0
    };
    let mut skipped = 0;
    while items.len() > 1 && total(&items, path_g.size().x) > rect.width() {
        items.remove(0);
        skipped += 1;
    }
    let mut x = rect.left() + pad;
    let y = rect.center().y;
    let mut click = None;
    // a name can be shorter than the least a long path is cut to
    let full = path_g.size().x;
    let path_w = (rect.width() - total(&items, 0.0)).clamp(full.min(24.0), full);
    let path_rect =
        Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(path_w, rect.height()));
    let resp = ui.interact(
        path_rect,
        ui.scope_id().with(("crumb_path", index)),
        Sense::click(),
    );
    crate::a11y::button(&resp, &label);
    if resp.hovered() {
        painter.rect_filled(path_rect, 2.0, t.hot_bg);
    }
    painter.with_clip_rect(path_rect).galley(
        egui::pos2(x, y - path_g.size().y / 2.0),
        path_g.clone(),
        t.dim_text,
    );
    let resp = resp.on_hover_text(match &full_path {
        Some(p) => format!("{p}\nClick to go to a symbol in the document"),
        None => "Click to go to a symbol in the document".to_string(),
    });
    if resp.clicked() {
        click = Some(Click::Outline);
    }
    resp.scroll_context_menu(|ui| {
        if let Some(p) = &full_path {
            if ui.button("Copy Path").clicked() {
                click = Some(Click::CopyPath(p.clone()));
            }
            if ui.button("Copy Relative Path").clicked() {
                click = Some(Click::CopyPath(label.clone()));
            }
            ui.separator();
        }
        if ui.button("Go to Symbol in Document…").clicked() {
            click = Some(Click::Outline);
        }
        if ui.button("Hide Breadcrumbs").clicked() {
            click = Some(Click::Hide);
        }
    });
    x += path_w;
    for (i, g) in items.into_iter().enumerate() {
        let e = &crumbs[i + skipped];
        let sep_text = if i == 0 && skipped > 0 {
            "  › …  ›  "
        } else {
            sep
        };
        let sg = if sep_text == sep {
            sep_g.clone()
        } else {
            galley(sep_text, &font, t.disabled_text)
        };
        painter.galley(egui::pos2(x, y - sg.size().y / 2.0), sg.clone(), t.dim_text);
        x += sg.size().x;
        let r = Rect::from_min_size(
            egui::pos2(x - 2.0, rect.top() + 2.0),
            egui::vec2(g.size().x + 4.0, rect.height() - 4.0),
        );
        let resp = ui.interact(r, ui.scope_id().with(("crumb", index, i)), Sense::click());
        crate::a11y::button(&resp, &e.text);
        if resp.hovered() {
            painter.rect_filled(r, 2.0, t.hot_bg);
        }
        painter.galley(egui::pos2(x, y - g.size().y / 2.0), g.clone(), t.text);
        x += g.size().x;
        let line = app.tabs[doc_index].doc.line_of(e.name_start) + 1;
        if resp
            .on_hover_text(format!("{}\nLine {line}", e.text))
            .clicked()
        {
            click = Some(Click::Go(e.name_start, e.name_end));
        }
    }
    match click {
        Some(Click::Outline) => {
            if index != app.active {
                app.activate(index);
            }
            app.palette.show("@");
        }
        Some(Click::Go(a, b)) => {
            if index != app.active {
                app.activate(index);
            }
            let i = crate::views::document_index(app, app.active);
            go(app, i, a, b);
        }
        Some(Click::CopyPath(p)) => ui.ctx().copy_text(p),
        Some(Click::Hide) => app.breadcrumbs.show = false,
        None => {}
    }
    crate::agent::change_bar(app, ui, rect, doc_index);
}

/// Selects the name `a..b` of tab `index` and shows it.
fn go(app: &mut App, index: usize, a: usize, b: usize) {
    let tab = &mut app.tabs[index];
    let len = tab.doc.len_chars();
    tab.doc.select(a.min(len), b.min(len));
    tab.view.reveal_caret = true;
    tab.view.desired_col = None;
    tab.view.focus = true;
}

/// Once a frame: the palette's `@` lists the syntax tree's outline of the
/// active document, when its language has one (as Zed's outline picker
/// does); otherwise the language server's symbols (crate::lsp_features).
pub fn frame(app: &mut App) {
    let wants = app.palette.open && app.palette.query.starts_with('@');
    if !wants || app.tabs.is_empty() {
        app.breadcrumbs.palette_for = None;
        return;
    }
    let index = app.active.min(app.tabs.len() - 1);
    let doc_index = crate::views::document_index(app, index);
    let key = (app.tabs[doc_index].id, app.tabs[doc_index].doc.revision());
    if app.breadcrumbs.palette_for == Some(key) {
        return;
    }
    let Some((Source::SyntaxTree, entries)) = outline(app, index) else {
        app.breadcrumbs.palette_for = None;
        return;
    };
    let doc = &app.tabs[doc_index].doc;
    // as Zed's outline picker: it opens on the item the caret is in
    if app.breadcrumbs.palette_for.is_none() && app.palette.query == "@" {
        if let Some(inner) = containing(&entries, doc.sel.caret).last() {
            if let Some(i) = entries.iter().position(|e| e == *inner) {
                app.palette.selected = i;
                app.palette.reveal = true;
            }
        }
    }
    app.palette.symbols = Some(
        entries
            .iter()
            .map(|e| crate::palette::SymbolEntry {
                label: format!("{}{}", "  ".repeat(e.depth), e.text),
                detail: format!("line {}", doc.line_of(e.name_start) + 1),
            })
            .collect(),
    );
    app.breadcrumbs.targets = entries
        .iter()
        .map(|e| (key.0, e.name_start, e.name_end))
        .collect();
    app.breadcrumbs.palette_for = Some(key);
}

/// Whether the palette's `@` shows the syntax tree's outline (and the
/// language server should leave it alone).
pub fn palette_is_local(app: &App) -> bool {
    app.breadcrumbs.palette_for.is_some()
}

/// The palette's `@` row `i` was chosen; false when the rows are the
/// language server's.
pub fn go_to_palette_symbol(app: &mut App, i: usize) -> bool {
    if app.breadcrumbs.palette_for.is_none() {
        return false;
    }
    let Some(&(tab, a, b)) = app.breadcrumbs.targets.get(i) else {
        return true;
    };
    if let Some(index) = app.tabs.iter().position(|t| t.id == tab) {
        if crate::views::document_index(app, app.active) != index {
            app.activate(index);
        }
        go(app, index, a, b);
    }
    app.breadcrumbs.palette_for = None;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn e(depth: usize, start: usize, end: usize) -> Entry {
        Entry {
            depth,
            text: format!("{depth}:{start}"),
            names: Vec::new(),
            start,
            end,
            name_start: start,
            name_end: start,
        }
    }

    #[test]
    fn crumbs_are_one_item_per_depth_around_the_caret() {
        // impl 0..100 { fn a 10..40 { let 20..30 } fn b 50..90 }
        let all = [e(0, 0, 100), e(1, 10, 40), e(2, 20, 30), e(1, 50, 90)];
        let at = |pos| {
            containing(&all, pos)
                .into_iter()
                .map(|e| (e.depth, e.start))
                .collect::<Vec<_>>()
        };
        assert_eq!(at(25), [(0, 0), (1, 10), (2, 20)]);
        assert_eq!(at(45), [(0, 0)]);
        assert_eq!(at(60), [(0, 0), (1, 50)]);
        // right after an item's end still counts, as in zedex
        assert_eq!(at(41), [(0, 0), (1, 10)]);
        assert!(at(200).is_empty());
    }

    #[test]
    fn names_join_the_bold_parts() {
        let e = Entry {
            depth: 0,
            text: "impl Display for Point".into(),
            names: vec![5..12, 16..22],
            start: 0,
            end: 1,
            name_start: 0,
            name_end: 0,
        };
        assert_eq!(e.name(), "Display for Point");
    }

    #[test]
    fn the_path_starts_at_the_workspace_root() {
        let root = PathBuf::from("/home/me/project");
        let file = Path::new("/home/me/project/src/main.rs");
        assert_eq!(
            path_label(std::slice::from_ref(&root), Some(file), "main.rs"),
            "project/src/main.rs"
        );
        // the innermost root wins
        let inner = PathBuf::from("/home/me/project/src");
        assert_eq!(
            path_label(&[root.clone(), inner], Some(file), "main.rs"),
            "src/main.rs"
        );
        assert_eq!(
            path_label(&[], Some(file), "main.rs"),
            file.display().to_string()
        );
        assert_eq!(path_label(&[root], None, "new 1"), "new 1");
    }
}
