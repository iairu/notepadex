//! The Search by Meaning panel: the question, what is indexed, and the
//! passages found.

use super::desktop::Semantic;
use super::embed::{Embedder, Host, BUILT_IN, HOSTED, SUGGESTED};
use super::folder::Hit;
use crate::app::App;
use crate::motion::UiExt as _;
use crate::offline::{self, Offline};
use crate::resources::cmd;
use crate::theme::Theme;
use egui::{FontId, RichText, Sense, Ui};
use std::path::{Path, PathBuf};

/// The lines of a passage that a result shows.
const SHOWN: usize = 4;

/// What a click asks for, done once the panel is drawn.
enum Act {
    Ask,
    Open(PathBuf, usize),
    Build(PathBuf),
    Delete(PathBuf),
    Rebuild,
    Choose(Host, String),
    /// Of the model inside NotepadEX.
    BuiltIn(offline::Ask),
    Download(String),
    StopDownload,
    Refresh,
    /// The settings in the menu changed.
    Store,
    Command(i32),
}

fn name_of(dir: &Path) -> String {
    dir.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| dir.display().to_string())
}

fn small(text: impl Into<String> + AsRef<str>, t: &Theme) -> egui::Label {
    egui::Label::new(RichText::new(text).size(11.5).color(t.dim_text)).wrap()
}

pub fn panel_ui(app: &mut App, ui: &mut Ui) {
    let t = app.theme;
    let ctx = ui.ctx().clone();
    let mut acts = Vec::new();
    let s = &mut app.semantic;
    let off = &app.offline;
    let embedder = s.embedder();
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            question_row(ui, s, embedder.as_ref(), &mut acts);
            let ready = setup(ui, s, off, embedder.as_ref(), &t, &mut acts);
            if ready {
                results(ui, s, &t, &mut acts);
            }
        });
    for a in acts {
        let s = &mut app.semantic;
        match a {
            Act::Ask => s.ask(&ctx),
            Act::Open(path, line) => open(app, &path, line),
            Act::Build(dir) => s.build(&ctx, &dir),
            Act::Delete(dir) => s.delete(&dir),
            Act::Rebuild => s.rebuild(&ctx),
            Act::Choose(p, m) => s.choose(p, &m),
            Act::BuiltIn(ask) => app.offline.act(&ctx, ask),
            Act::Download(m) => s.download(&ctx, &m),
            Act::StopDownload => {
                if let Some(p) = &s.pull {
                    p.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
            Act::Refresh => s.refresh_models(&ctx),
            Act::Store => s.settings_changed(),
            Act::Command(id) => app.pending_commands.push(id),
        }
    }
}

/// Opens a passage's file with the caret on its first line.
fn open(app: &mut App, path: &Path, line: usize) {
    app.open_path(path);
    let tab = app.tab();
    if tab.doc.path.as_deref() == Some(path) {
        let at = tab
            .doc
            .line_start(line.min(tab.doc.len_lines().saturating_sub(1)));
        tab.doc.set_caret(at, false);
        tab.view.reveal_caret = true;
        tab.view.focus = true;
    }
}

fn question_row(ui: &mut Ui, s: &mut Semantic, e: Option<&Embedder>, acts: &mut Vec<Act>) {
    let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
    let layout = egui::Layout::right_to_left(egui::Align::Center);
    ui.allocate_ui_with_layout(size, layout, |ui| {
        ui.menu_button("☰", |ui| menu(ui, s, e, acts))
            .response
            .on_hover_text("The model, what is searched, and the index");
        if s.searching() {
            ui.busy();
        }
        let r = ui
            .add(
                egui::TextEdit::singleline(&mut s.query)
                    .hint_text("Ask: where are passwords checked?")
                    .desired_width(ui.available_width()),
            )
            .on_hover_text("Describe what you look for, then press Enter");
        if std::mem::take(&mut s.focus) {
            r.request_focus();
        }
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            acts.push(Act::Ask);
            r.request_focus();
        }
    });
}

fn menu(ui: &mut Ui, s: &mut Semantic, e: Option<&Embedder>, acts: &mut Vec<Act>) {
    ui.set_min_width(230.0);
    ui.label(RichText::new("Model").strong());
    let chosen = |h: Host, m: &str| e.is_some_and(|e| e.host == h && e.model == m);
    let ready = offline::is_ready(&BUILT_IN);
    let title = match ready {
        true => format!("{} (built in)", BUILT_IN.title),
        false => format!("{} (built in, not downloaded)", BUILT_IN.title),
    };
    let on = chosen(Host::BuiltIn, BUILT_IN.id);
    // (chosen without being there, the panel offers the download)
    if ui
        .radio(on, title)
        .on_hover_text(format!(
            "Runs inside NotepadEX, without Ollama: {}, downloaded only if you want it",
            offline::size(&BUILT_IN)
        ))
        .clicked()
    {
        acts.push(Act::Choose(Host::BuiltIn, BUILT_IN.id.to_string()));
        ui.close();
    }
    match &s.models {
        Some(Ok(models)) => {
            for m in models {
                let name = m.trim_end_matches(":latest");
                let on = chosen(Host::OLLAMA, m) || chosen(Host::OLLAMA, name);
                if ui
                    .radio(on, name)
                    .on_hover_text(format!("On your Ollama server, {}", s.url))
                    .clicked()
                {
                    acts.push(Act::Choose(Host::OLLAMA, m.clone()));
                    ui.close();
                }
            }
        }
        Some(Err(_)) => {
            ui.weak("Ollama does not answer");
        }
        None => {}
    }
    crate::agent::secrets::look(ui.ctx());
    for (p, m) in HOSTED {
        let host = Host::At(*p);
        if !p.ready() && !chosen(host, m) {
            continue;
        }
        if ui
            .radio(chosen(host, m), format!("{m} ({})", p.title()))
            .on_hover_text(format!(
                "Sends the text of the indexed files to {}, who bills for it",
                p.title()
            ))
            .clicked()
        {
            acts.push(Act::Choose(host, m.to_string()));
            ui.close();
        }
    }
    if ui.button("Look for Models Again").clicked() {
        acts.push(Act::Refresh);
        ui.close();
    }
    if ready
        && ui
            .button("Delete the Built-in Model")
            .on_hover_text("From this computer. The indexes stay.")
            .clicked()
    {
        acts.push(Act::BuiltIn(offline::Ask::Delete(&BUILT_IN)));
        ui.close();
    }
    ui.separator();
    let settings = s.settings();
    let mut changed = ui
        .checkbox(&mut settings.notes, "Search the notes folder too")
        .changed();
    changed |= ui
        .checkbox(&mut settings.agent, "Let the agent search by meaning")
        .on_hover_text(
            "Gives the Agent Panel's model the tool semantic_search. What it finds goes to that model, as the files it reads do.",
        )
        .changed();
    if changed {
        acts.push(Act::Store);
    }
    ui.separator();
    let used = s.in_use();
    if ui
        .add_enabled(!used.is_empty(), egui::Button::new("Build the Index Again"))
        .clicked()
    {
        acts.push(Act::Rebuild);
        ui.close();
    }
    for f in used {
        if ui
            .button(format!("Delete the Index of {}", name_of(&f.dir)))
            .on_hover_text(
                "Deletes the index only. The folder is not searched until you build it again.",
            )
            .clicked()
        {
            acts.push(Act::Delete(f.dir.clone()));
            ui.close();
        }
    }
}

/// What is missing before a search, and the state of the indexes. Whether
/// there is something to search.
fn setup(
    ui: &mut Ui,
    s: &mut Semantic,
    off: &Offline,
    e: Option<&Embedder>,
    t: &Theme,
    acts: &mut Vec<Act>,
) -> bool {
    if let Some(p) = &s.pull {
        ui.add_space(4.0);
        ui.add(small(crate::said!("Downloading {}…", p.model), t));
        ui.add(egui::ProgressBar::new(p.part()).show_percentage());
        if ui.button("Stop").clicked() {
            acts.push(Act::StopDownload);
        }
        return false;
    }
    if let Some(e) = &s.pull_error {
        ui.add(egui::Label::new(RichText::new(e).color(t.error)).wrap());
    }
    let there = |e: &&Embedder| e.host != Host::BuiltIn || offline::is_ready(&BUILT_IN);
    let Some(e) = e.filter(there) else {
        no_model(ui, s, off, t, acts);
        return false;
    };
    if s.scope.is_empty() {
        ui.add_space(8.0);
        ui.add(small(
            "There is nothing to search yet. Open the folder of a project or of your notes.",
            t,
        ));
        ui.add_space(4.0);
        if ui.button("Open Folder as Workspace…").clicked() {
            acts.push(Act::Command(cmd::IDM_FILE_OPENFOLDERASWORKSPACE));
        }
        return false;
    }
    let mut ready = false;
    let (mut files, mut passages) = (0, 0);
    let mut errors: Vec<String> = Vec::new();
    for dir in s.scope.clone() {
        let Some(f) = s.folder(&dir) else {
            ask_consent(ui, &dir, e, t, acts);
            continue;
        };
        ready = true;
        let st = f.status();
        files += st.files;
        passages += st.passages;
        if st.running && st.todo > 0 {
            let part = st.done as f32 / st.todo as f32;
            ui.add(
                egui::ProgressBar::new(part)
                    .desired_height(16.0)
                    .text(crate::said!(
                        "{}: {} of {} files",
                        name_of(&dir),
                        st.done,
                        st.todo
                    )),
            );
        }
        if st.cut {
            errors.push(format!(
                "{} is too large: only a part of it is indexed. Open a folder inside it instead.",
                name_of(&dir)
            ));
        }
        errors.extend(st.error);
    }
    if ready {
        let place = match e.leaves() {
            None => crate::native_lang::ui("on this computer").into_owned(),
            Some(to) => format!("text goes to {to}"),
        };
        ui.add(small(
            format!(
                "{passages} passages of {files} files · {}, {place}",
                e.model.trim_end_matches(":latest")
            ),
            t,
        ));
    }
    errors.dedup();
    for e in errors {
        ui.add(egui::Label::new(RichText::new(e).size(11.5).color(t.error)).wrap());
    }
    ready
}

/// A folder without an index: what building it does, and the button.
fn ask_consent(ui: &mut Ui, dir: &Path, e: &Embedder, t: &Theme, acts: &mut Vec<Act>) {
    let model = e.model.trim_end_matches(":latest");
    let (what, button) = match e.leaves() {
        None => (
            match e.host {
                Host::BuiltIn => format!(
                    "{} reads its files inside NotepadEX. Nothing leaves this computer.",
                    BUILT_IN.title
                ),
                Host::At(_) => format!(
                    "{model} reads its files in your Ollama. Nothing leaves this computer."
                ),
            },
            crate::native_lang::ui("Build Index").into_owned(),
        ),
        Some(to) => (
            format!(
                "The text of its files will be sent to {to}, for the model {model}. Hidden files, files named in .gitignore and key files are left out."
            ),
            format!("Send Text to {to} and Build Index"),
        ),
    };
    ui.add_space(4.0);
    egui::Frame::new()
        .fill(t.soft_bg)
        .stroke(egui::Stroke::new(1.0, t.edge))
        .corner_radius(4.0)
        .inner_margin(6.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(name_of(dir)).strong())
                .on_hover_text(dir.display().to_string());
            ui.add(small(what, t));
            ui.add_space(2.0);
            if ui.add(egui::Button::new(button).wrap()).clicked() {
                acts.push(Act::Build(dir.to_path_buf()));
            }
        });
    ui.add_space(4.0);
}

/// No embedding model: how to get one.
fn no_model(ui: &mut Ui, s: &Semantic, off: &Offline, t: &Theme, acts: &mut Vec<Act>) {
    ui.add_space(8.0);
    ui.add(small(
        format!(
            "Search by Meaning needs a small AI model on this computer. {} ({}) runs inside NotepadEX. It is downloaded only if you press Download, and works offline from then on.",
            BUILT_IN.title,
            offline::size(&BUILT_IN)
        ),
        t,
    ));
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        if let Some(ask) = off.buttons(ui, &BUILT_IN) {
            acts.push(Act::BuiltIn(ask));
        }
    });
    off.error_line(ui, &BUILT_IN, t);
    ui.add_space(8.0);
    ui.label(RichText::new("Or use Ollama").strong());
    match &s.models {
        None => {
            ui.horizontal(|ui| {
                ui.busy();
                ui.add(small("Looking for embedding models in Ollama…", t));
            });
        }
        Some(Err(e)) => {
            ui.add(small(
                "Ollama is a program that runs models on your computer.",
                t,
            ));
            ui.add(small(e.as_str(), t));
            ui.horizontal_wrapped(|ui| {
                ui.hyperlink_to("Download Ollama", "https://ollama.com/download");
                if ui.button("Try Again").clicked() {
                    acts.push(Act::Refresh);
                }
            });
        }
        Some(Ok(models)) if !models.is_empty() => {
            ui.add(small("Choose one of its models in the ☰ menu.", t));
        }
        Some(Ok(_)) => {
            ui.add(small(
                "Your Ollama has no embedding model yet. Download one:",
                t,
            ));
            ui.add_space(4.0);
            for (m, about) in SUGGESTED {
                ui.horizontal_wrapped(|ui| {
                    if ui.button(crate::said!("Download {m}")).clicked() {
                        acts.push(Act::Download(m.to_string()));
                    }
                    ui.add(small(*about, t));
                });
            }
        }
    }
    crate::agent::secrets::look(ui.ctx());
    if HOSTED.iter().any(|(p, _)| p.ready()) {
        ui.add_space(6.0);
        ui.add(small(
            "A hosted model can be chosen in the ☰ menu. It gets the text of the indexed files.",
            t,
        ));
    }
}

fn results(ui: &mut Ui, s: &Semantic, t: &Theme, acts: &mut Vec<Act>) {
    let answer = match &s.answer {
        None => {
            if !s.searching() {
                ui.add_space(8.0);
                ui.add(small(
                    "Ask in your own words. The search finds code and notes that mean the same, also when they use other words.",
                    t,
                ));
            }
            return;
        }
        Some(Err(e)) => {
            ui.add(egui::Label::new(RichText::new(e).color(t.error)).wrap());
            return;
        }
        Some(Ok(a)) => a,
    };
    if let Some(n) = &answer.note {
        ui.add(small(n.as_str(), t));
    }
    if answer.hits.is_empty() {
        ui.add_space(8.0);
        ui.add(small(format!("Nothing found for \"{}\".", s.asked), t));
        return;
    }
    ui.add_space(4.0);
    egui::ScrollArea::vertical()
        .id_salt("semantic_results")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (i, h) in answer.hits.iter().enumerate() {
                if ui.push_id(i, |ui| hit_ui(ui, h, t)).inner {
                    acts.push(Act::Open(h.path.clone(), h.start));
                }
            }
        });
}

/// The first lines of a passage that say something, without the indent
/// they share; a heading is in the title already.
fn excerpt(h: &Hit) -> String {
    let heading = |l: &str| !h.title.is_empty() && crate::todo::scan::heading(l).is_some();
    let lines: Vec<&str> = h
        .text
        .lines()
        .filter(|l| !l.trim().is_empty() && !heading(l))
        .take(SHOWN)
        .collect();
    let indent = lines
        .iter()
        .map(|l| l.len() - l.trim_start_matches([' ', '\t']).len())
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .map(|l| l[indent..].replace('\t', "    "))
        .collect::<Vec<_>>()
        .join("\n")
}

/// One passage; whether it was clicked.
fn hit_ui(ui: &mut Ui, h: &Hit, t: &Theme) -> bool {
    let bg = ui.painter().add(egui::Shape::Noop);
    let r = egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(5, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 1.0;
            let width = ui.available_width();
            let mut job = egui::text::LayoutJob::default();
            let format = |size, c| egui::text::TextFormat::simple(FontId::proportional(size), c);
            job.append(&h.rel, 0.0, format(12.5, t.text));
            job.append(&format!(":{}", h.start + 1), 0.0, format(12.5, t.dim_text));
            job.wrap = egui::text::TextWrapping::truncate_at_width(width);
            ui.add(egui::Label::new(job).selectable(false));
            if !h.title.is_empty() {
                let title = RichText::new(&h.title).size(11.5).color(t.accent);
                ui.add(egui::Label::new(title).truncate().selectable(false));
            }
            for l in excerpt(h).lines() {
                let l = RichText::new(l)
                    .font(FontId::monospace(11.0))
                    .color(t.dim_text);
                ui.add(egui::Label::new(l).truncate().selectable(false));
            }
        });
    let resp = ui
        .interact(r.response.rect, ui.scope_id().with("hit"), Sense::click())
        .on_hover_text(h.path.display().to_string());
    let name = format!("{}, line {}, {}", h.rel, h.start + 1, h.title);
    crate::a11y::item(&resp, &name, false);
    if resp.hovered() || resp.has_focus() {
        ui.painter()
            .set(bg, egui::Shape::rect_filled(r.response.rect, 3.0, t.hot_bg));
    }
    ui.painter().hline(
        r.response.rect.x_range(),
        r.response.rect.bottom(),
        egui::Stroke::new(1.0, t.line),
    );
    resp.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_excerpt_leaves_out_what_the_title_says() {
        let mut h = Hit {
            path: "a.md".into(),
            rel: "a.md".into(),
            start: 0,
            end: 9,
            title: "Heating".into(),
            text: "## Heating\n\n    one\n\t\n      two\n    three\n    four\n    five".into(),
        };
        assert_eq!(excerpt(&h), "one\n  two\nthree\nfour");
        h.title.clear();
        assert!(excerpt(&h).starts_with("## Heating"));
        h.text.clear();
        assert_eq!(excerpt(&h), "");
    }
}
