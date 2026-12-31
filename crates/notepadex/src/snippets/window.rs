//! Settings > Snippets...: the user's snippets, and those of the Zed
//! extensions to look at and to copy. What is changed is kept at once.

use super::own::{self, Own};
use super::{Snippets, TITLE};
use crate::app::App;
use egui::{RichText, TextEdit, Ui};
use nex_core::snippet::Template;

const WIDTH: f32 = 780.0;
const LIST_W: f32 = 250.0;
const LIST_H: f32 = 400.0;
/// Seconds without a change until the file is written.
const PAUSE: f64 = 0.5;

#[derive(Clone, Copy, PartialEq)]
enum Selected {
    Own(usize),
    /// Of the extension `.0`, its snippet `.1`.
    Extension(usize, usize),
}

#[derive(Default)]
pub struct Window {
    open: bool,
    search: String,
    selected: Option<Selected>,
    /// Scroll to it, and put the caret in its first field.
    reveal: bool,
    /// What "Delete" took, until something else is deleted.
    deleted: Option<Own>,
    /// When the snippets last changed, if the file does not have it yet.
    changed: Option<f64>,
    /// The languages to choose from: how a snippet has it, and its name.
    languages: Vec<(String, String)>,
    /// The language of the document the window was opened over.
    language: Option<String>,
    /// The text selected in it.
    text: String,
    problem: Option<String>,
}

impl Window {
    /// The list is another one.
    pub fn replaced(&mut self) {
        self.selected = None;
        self.deleted = None;
        self.changed = None;
    }
}

enum Do {
    New,
    Copy(usize, usize),
    Duplicate(usize),
    Delete(usize),
    Restore,
    #[cfg(not(target_arch = "wasm32"))]
    Import,
    Close,
}

pub fn open(app: &mut App) {
    super::load(app);
    let index = app.active.min(app.tabs.len() - 1);
    let doc_index = crate::views::document_index(app, index);
    let language = crate::lsp::language_of(app, doc_index);
    let text = app.tabs[doc_index].doc.selected_text();
    let mut languages: Vec<(String, String)> = nex_core::lang::LANGUAGES
        .iter()
        .map(|l| (key(l), l.short_name.to_string()))
        .collect();
    let ext = app.extensions.store.languages();
    languages.extend(ext.map(|l| (l.name.to_lowercase(), l.name.clone())));
    let users = app.udl.langs.iter().skip(1);
    languages.extend(users.map(|l| (l.name.clone(), l.name.clone())));
    languages.sort_by_cached_key(|l| l.1.to_lowercase());
    languages.dedup_by_key(|l| l.1.to_lowercase());
    let w = &mut app.snippets.window;
    w.open = true;
    w.languages = languages;
    w.language = (language.name != "normal").then(|| key(language));
    w.text = text;
    w.problem = None;
    if w.selected.is_none() && !app.snippets.own.is_empty() {
        w.selected = Some(Selected::Own(0));
    }
}

/// How `snippets.json` has a language: as VS Code calls it, if that is one
/// language here.
fn key(l: &nex_core::lang::Language) -> String {
    let same = nex_core::lang::LANGUAGES
        .iter()
        .filter(|o| o.lsp_id == l.lsp_id);
    match l.lsp_id {
        "" => l.short_name.to_string(),
        id if same.count() == 1 || l.short_name.eq_ignore_ascii_case(id) => id.to_string(),
        _ => l.name.to_string(),
    }
}

/// Every frame.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    show(app, ctx);
    let Some(at) = app.snippets.window.changed else {
        return;
    };
    let left = at + PAUSE - ctx.input(|i| i.time);
    if left <= 0.0 || !app.snippets.window.open {
        save(app);
    } else {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
    }
}

/// The program ends: what was typed last is kept too.
#[cfg(not(target_arch = "wasm32"))]
pub fn on_exit(app: &mut App) {
    if app.snippets.window.changed.is_some() {
        save(app);
    }
}

fn save(app: &mut App) {
    app.snippets.window.changed = None;
    if let Err(e) = own::save(&app.snippets.own) {
        app.dialogs
            .message(TITLE, format!("The snippets were not saved: {e}"));
    }
}

fn show(app: &mut App, ctx: &egui::Context) {
    if !app.snippets.window.open {
        return;
    }
    let mut state = std::mem::take(&mut app.snippets);
    let (mut open, mut todo) = (true, None);
    let before = state.own.clone();
    let store = &app.extensions.store;
    crate::os_window::simple(ctx, "snippets", TITLE, WIDTH, &mut open, |ui| {
        window(store, &mut state, ui, &mut todo)
    });
    state.window.reveal = false;
    if let Some(t) = todo {
        act(store, &mut state, t);
        ctx.request_repaint();
    }
    if state.own != before {
        state.window.changed = Some(ctx.input(|i| i.time));
        state.revision += 1;
    }
    state.window.open &= open;
    app.snippets = state;
}

fn act(store: &nex_ext::Store, state: &mut Snippets, t: Do) {
    let own = &mut state.own;
    let w = &mut state.window;
    w.problem = None;
    let mut add = |own: &mut Vec<Own>, s: Own| {
        own.push(s);
        w.selected = Some(Selected::Own(own.len() - 1));
        w.reveal = true;
        w.search.clear();
    };
    match t {
        Do::New => {
            // the text selected in the document is what it is made of
            let mut body = w.text.replace("\r\n", "\n");
            body = body.replace('\\', "\\\\").replace('$', "\\$");
            add(
                own,
                Own {
                    languages: w.language.clone().into_iter().collect(),
                    body,
                    ..Default::default()
                },
            );
        }
        Do::Copy(e, i) => {
            if let Some(s) = store.extensions.get(e).and_then(|e| e.snippets.get(i)) {
                add(
                    own,
                    Own {
                        name: s.name.clone(),
                        word: s.prefixes.join(", "),
                        languages: s.language.clone().into_iter().collect(),
                        body: s.body.clone(),
                        description: s.description.clone().unwrap_or_default(),
                        ..Default::default()
                    },
                );
            }
        }
        Do::Duplicate(i) => {
            let s = own[i].clone();
            add(own, s);
        }
        Do::Delete(i) => {
            w.deleted = Some(own.remove(i));
            w.selected = own.len().checked_sub(1).map(|l| Selected::Own(i.min(l)));
        }
        Do::Restore => {
            if let Some(s) = w.deleted.take() {
                add(own, s);
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        Do::Import => import(state),
        Do::Close => w.open = false,
    }
}

/// Adds the snippets of a file of VS Code or Zed, which is for the language
/// it is named after unless it says another.
#[cfg(not(target_arch = "wasm32"))]
fn import(state: &mut Snippets) {
    let Some(path) = rfd::FileDialog::new()
        .set_title("Import Snippets")
        .add_filter("Snippets (VS Code, Zed)", &["json", "code-snippets"])
        .pick_file()
    else {
        return;
    };
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let known = nex_core::lang::LANGUAGES.iter().find(|l| {
        let is = |n: &str| n.eq_ignore_ascii_case(&stem);
        is(l.lsp_id) || is(l.short_name) || is(l.name)
    });
    let language = known.map(key);
    let read = std::fs::read_to_string(&path).map_err(|e| e.to_string());
    match read.and_then(|t| own::parse(&t, language.as_deref())) {
        Ok(new) if new.is_empty() => {
            state.window.problem = Some("The file has no snippets.".into());
        }
        Ok(new) => {
            // the same file again brings nothing twice
            let new: Vec<Own> = new.into_iter().filter(|s| !state.own.contains(s)).collect();
            let first = new.first().cloned();
            state.own.extend(new);
            own::sort(&mut state.own);
            let at = first.and_then(|f| state.own.iter().position(|s| *s == f));
            state.window.selected = at.map(Selected::Own).or(state.window.selected);
            state.window.reveal = true;
        }
        Err(e) => state.window.problem = Some(format!("The file cannot be read: {e}")),
    }
}

fn window(store: &nex_ext::Store, state: &mut Snippets, ui: &mut Ui, todo: &mut Option<Do>) {
    // the selection may be of an extension that is gone
    let there = match state.window.selected {
        Some(Selected::Own(i)) => i < state.own.len(),
        Some(Selected::Extension(e, i)) => {
            let e = store.extensions.get(e).filter(|e| e.enabled);
            e.is_some_and(|e| i < e.snippets.len())
        }
        None => true,
    };
    if !there {
        state.window.selected = None;
    }
    crate::narrow::beside(ui, |ui| {
        ui.vertical(|ui| {
            ui.set_width(if crate::narrow::phone(ui.ctx()) {
                ui.available_width()
            } else {
                LIST_W
            });
            list(store, state, ui);
        });
        ui.add_space(8.0);
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(LIST_H + 28.0);
            match state.window.selected {
                Some(Selected::Own(i)) => fields(state, i, ui),
                Some(Selected::Extension(e, i)) => {
                    let e = (e, &store.extensions[e]);
                    look(e.1, i, ui, || *todo = Some(Do::Copy(e.0, i)));
                }
                None => {
                    ui.label(
                        "Type a short word and press Tab, and it becomes a whole block of \
                         text. Tab then goes from one place to fill in to the next.",
                    );
                    ui.add_space(8.0);
                    ui.label(
                        "Press New to make a snippet. It starts with the text selected in the \
                         document, if there is any.",
                    );
                }
            }
        });
    });
    if let Some(p) = &state.window.problem {
        ui.colored_label(ui.visuals().error_fg_color, p);
    }
    ui.separator();
    ui.horizontal(|ui| {
        if ui.button("New").clicked() {
            *todo = Some(Do::New);
        }
        let own = match state.window.selected {
            Some(Selected::Own(i)) => Some(i),
            _ => None,
        };
        let button = |ui: &mut Ui, text| ui.add_enabled(own.is_some(), egui::Button::new(text));
        if button(ui, "Duplicate").clicked() {
            *todo = own.map(Do::Duplicate);
        }
        if button(ui, "Delete").clicked() {
            *todo = own.map(Do::Delete);
        }
        if state.window.deleted.is_some() && ui.button("Undo Delete").clicked() {
            *todo = Some(Do::Restore);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if ui
            .button("Import...")
            .on_hover_text("Add the snippets of a file of VS Code or Zed")
            .clicked()
        {
            *todo = Some(Do::Import);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Close").clicked() {
                *todo = Some(Do::Close);
            }
        });
    });
}

/// The snippets by name, the user's first.
fn list(store: &nex_ext::Store, state: &mut Snippets, ui: &mut Ui) {
    let Snippets { own, window: w, .. } = state;
    let field = TextEdit::singleline(&mut w.search)
        .hint_text("Search the snippets")
        .desired_width(f32::INFINITY);
    let field = ui.add(field);
    crate::a11y::rename(&field, "Search the snippets");
    let needle = w.search.to_lowercase();
    let mut rows: Vec<(Selected, String, String)> = Vec::new();
    let mut add = |at, name: &str, word: String, language: &str| {
        let all = format!("{name} {word} {language}").to_lowercase();
        if needle.split_whitespace().all(|n| all.contains(n)) {
            rows.push((at, name.to_string(), word));
        }
    };
    for (i, s) in own.iter().enumerate() {
        let words: Vec<&str> = s.words().collect();
        add(
            Selected::Own(i),
            s.title(),
            words.join(", "),
            &s.languages.join(" "),
        );
    }
    for (e, ext) in store.extensions.iter().enumerate().filter(|e| e.1.enabled) {
        for (i, s) in ext.snippets.iter().enumerate() {
            let language = s.language.as_deref().unwrap_or_default();
            add(
                Selected::Extension(e, i),
                &s.name,
                s.prefixes.join(", "),
                language,
            );
        }
    }
    // a heading over those of each extension
    let mut lines: Vec<Result<usize, String>> = Vec::new();
    let mut under = None;
    for (n, (at, ..)) in rows.iter().enumerate() {
        if let Selected::Extension(e, _) = at {
            if under != Some(*e) {
                under = Some(*e);
                let name = &store.extensions[*e].manifest.name;
                lines.push(Err(format!("From the extension {name}")));
            }
        }
        lines.push(Ok(n));
    }
    let row_h = ui.spacing().interact_size.y;
    let mut area = egui::ScrollArea::vertical()
        .id_salt("snippets_list")
        .max_height(LIST_H)
        .min_scrolled_height(LIST_H)
        .auto_shrink(false);
    if w.reveal {
        let here = |l: &Result<usize, String>| matches!(l, Ok(n) if Some(rows[*n].0) == w.selected);
        if let Some(line) = lines.iter().position(here) {
            let y = line as f32 * (row_h + ui.spacing().item_spacing.y);
            area = area.vertical_scroll_offset((y - LIST_H / 2.0).max(0.0));
        }
    }
    area.show_rows(ui, row_h, lines.len().max(1), |ui, shown| {
        if lines.is_empty() {
            ui.weak(match needle.is_empty() {
                true => "No snippets yet",
                false => "No matching snippets",
            });
            return;
        }
        for line in &lines[shown] {
            let n = match line {
                Ok(n) => *n,
                Err(heading) => {
                    ui.add(egui::Label::new(RichText::new(heading).strong()).truncate());
                    continue;
                }
            };
            let (at, name, word) = &rows[n];
            let button = egui::Button::selectable(w.selected == Some(*at), name)
                .truncate()
                .shortcut_text(word)
                .min_size(egui::vec2(ui.available_width(), row_h));
            if ui.push_id(n, |ui| ui.add(button)).inner.clicked() {
                w.selected = Some(*at);
            }
        }
    });
}

/// The fields of the user's snippet `i`.
fn fields(state: &mut Snippets, i: usize, ui: &mut Ui) {
    let w = &state.window;
    // whose word it is already
    let taken = {
        let s = &state.own[i];
        let mut others = state.own.iter().enumerate().filter(|(n, o)| {
            *n != i && (o.languages == s.languages) && o.words().any(|w| s.words().any(|x| x == w))
        });
        others.next().map(|(_, o)| o.title().to_string())
    };
    let s = &mut state.own[i];
    egui::Grid::new("snippet_fields")
        .num_columns(2)
        .spacing([10.0, 8.0])
        .show(ui, |ui| {
            let line = |ui: &mut Ui, label: &str, text: &mut String, hint: &str| {
                let l = ui.label(label);
                let field = TextEdit::singleline(text)
                    .id_salt(("snippet", label, i))
                    .hint_text(hint)
                    .desired_width(f32::INFINITY);
                let r = ui.add(field).labelled_by(l.id);
                ui.end_row();
                r
            };
            let word = line(ui, "Short word:", &mut s.word, "What to type before Tab");
            if w.reveal {
                word.request_focus();
            }
            line(ui, "Name:", &mut s.name, "For the lists");
            let l = ui.label("Language:");
            let name = |k: &str| {
                let known = w
                    .languages
                    .iter()
                    .find(|(key, _)| key.eq_ignore_ascii_case(k));
                known.map_or(k.to_string(), |(_, name)| name.clone())
            };
            let shown = match s.languages.is_empty() {
                true => crate::native_lang::ui("All languages").into_owned(),
                false => s
                    .languages
                    .iter()
                    .map(|l| name(l))
                    .collect::<Vec<_>>()
                    .join(", "),
            };
            crate::narrow::combo(ui.ctx(), egui::ComboBox::from_id_salt("snippet_language"))
                .width(crate::narrow::field(ui.ctx(), 220.0))
                .height(320.0)
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(s.languages.is_empty(), "All languages")
                        .clicked()
                    {
                        s.languages.clear();
                    }
                    for (key, name) in &w.languages {
                        let on = s.languages.iter().any(|l| l.eq_ignore_ascii_case(key));
                        if ui.selectable_label(on, name).clicked() {
                            s.languages = vec![key.clone()];
                        }
                    }
                })
                .response
                .labelled_by(l.id);
            ui.end_row();
        });
    ui.add_space(4.0);
    let id = egui::Id::unique(("snippet_text", i));
    let mut insert = None;
    ui.horizontal(|ui| {
        ui.label("Text:");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let end = ui
                .button("Add End")
                .on_hover_text("Where the caret ends up: $0");
            if end.clicked() {
                insert = Some(None);
            }
            let place = ui.button("Add Place").on_hover_text(
                "A place to fill in, of the selected text: ${1:text}\n\
                 The same number again repeats what is typed there",
            );
            if place.clicked() {
                insert = Some(Some(next_number(&s.body)));
            }
        });
    });
    egui::ScrollArea::vertical()
        .id_salt(("snippet_text_scroll", i))
        .max_height(210.0)
        .min_scrolled_height(210.0)
        .auto_shrink(false)
        .show(ui, |ui| {
            let field = TextEdit::multiline(&mut s.body)
                .id(id)
                .code_editor()
                .desired_rows(14)
                .desired_width(f32::INFINITY);
            let field = ui.add(field);
            crate::a11y::rename(&field, "Text");
        });
    // after the field, which gives the keyboard up for the click
    if let Some(place) = insert {
        put(ui, id, &mut s.body, |text| match place {
            Some(n) => format!("${{{n}:{text}}}"),
            None => "$0".into(),
        });
    }
    ui.add_space(4.0);
    let note = match (&taken, s.words().next(), s.body.is_empty()) {
        (Some(o), ..) => format!("\"{o}\" has the same short word; the first by name is used."),
        (_, _, true) => "Without a text it is not used.".into(),
        (_, None, _) => "Without a short word it is only in the command palette.".into(),
        (_, Some(w), _) => format!("Type {w} and press Tab. Tab goes on to the next place."),
    };
    ui.weak(note);
    ui.weak("$1, ${2:text}: places to fill in   ${1|one,two|}: a choice   $0: the end   $TM_FILENAME, $CURRENT_YEAR, $CLIPBOARD: values   \\$: a dollar sign");
}

/// The lowest number no place has yet.
fn next_number(body: &str) -> u32 {
    let r = Template::parse(body).render(&Default::default());
    let used = |n: &u32| r.stops.iter().any(|s| s.number == *n);
    (1..).find(|n| !used(n)).unwrap_or(1)
}

/// Writes something in place of what is selected in the field `id`.
fn put(ui: &Ui, id: egui::Id, body: &mut String, make: impl FnOnce(&str) -> String) {
    use egui::text::{CCursor, CCursorRange};
    let mut state = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
    let len = body.chars().count();
    let range = state.cursor.char_range();
    let (a, b) = range.map_or((len, len), |r| {
        let (a, b) = (r.primary.index.0, r.secondary.index.0);
        (a.min(b).min(len), a.max(b).min(len))
    });
    let byte = |n: usize| body.char_indices().nth(n).map_or(body.len(), |(i, _)| i);
    let (from, to) = (byte(a), byte(b));
    let new = make(&body[from..to]);
    body.replace_range(from..to, &new);
    // before the brace, to go on with what is in the place
    let inside = new.ends_with('}') as usize;
    let at = CCursor::new(a + new.chars().count() - inside);
    state.cursor.set_char_range(Some(CCursorRange::one(at)));
    state.store(ui.ctx(), id);
    ui.memory_mut(|m| m.request_focus(id));
}

/// A snippet of an extension.
fn look(e: &nex_ext::Extension, i: usize, ui: &mut Ui, copy: impl FnOnce()) {
    let s = &e.snippets[i];
    ui.label(RichText::new(&s.name).strong());
    if let Some(d) = s.description.as_ref().filter(|d| **d != s.name) {
        ui.label(d);
    }
    ui.add_space(4.0);
    ui.label(crate::said!("Short word: {}", s.prefixes.join(", ")));
    let language = s.language.as_deref().unwrap_or("all languages");
    ui.label(crate::said!("Language: {language}"));
    ui.add_space(4.0);
    egui::ScrollArea::vertical()
        .id_salt("snippet_look")
        .max_height(230.0)
        .show(ui, |ui| {
            let mut body = s.body.as_str();
            let field = TextEdit::multiline(&mut body)
                .code_editor()
                .desired_width(f32::INFINITY);
            let field = ui.add(field);
            crate::a11y::rename(&field, "Text");
        });
    ui.add_space(4.0);
    if ui
        .button("Copy to My Snippets")
        .on_hover_text("Yours can be changed, and comes first")
        .clicked()
    {
        copy();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_languages() {
        assert_eq!(next_number("a"), 1);
        assert_eq!(next_number("$1 ${3:x} $0"), 2);
        // what the window writes is what the document's language goes by
        for l in nex_core::lang::LANGUAGES {
            assert!(super::super::fits(&key(l), l, None), "{}", l.name);
        }
    }
}
