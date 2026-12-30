//! Beyond Notepad++: Convert, on the toolbar of Excalidraw drawings,
//! draw.io diagrams, UMLet diagrams and canvases. It makes one of the
//! others out of the diagram, in a new tab that is not saved yet; the file
//! itself stays as it is. The formats do not have the same shapes, so some
//! are replaced by close ones, and what is left out is named. The crate
//! `nex-redraw` does the work.

use crate::app::App;
use crate::scroll_menu::UiExt as _;
use nex_redraw::{Format, Setting};

const CMD_CONVERT: i32 = 913_660;
const CMD_LAST: i32 = CMD_CONVERT + Format::ALL.len() as i32 - 1;

pub fn handles(id: i32) -> bool {
    (CMD_CONVERT..=CMD_LAST).contains(&id)
}

fn commands() -> impl Iterator<Item = (Format, i32)> {
    Format::ALL.into_iter().zip(CMD_CONVERT..)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    commands().map(|(f, id)| (format!("Diagram: Convert to {}", f.name()), id))
}

/// The entries of the Convert button of a diagram that is a `from`.
/// Returns the command of the one that was clicked.
pub fn menu(ui: &mut egui::Ui, from: Format) -> Option<i32> {
    let mut chosen = None;
    for (to, id) in commands().filter(|(to, _)| *to != from) {
        let label = format!("{} (.{})", to.name(), to.extension());
        if ui.button(label).clicked() {
            chosen = Some(id);
            ui.close();
        }
    }
    chosen
}

/// The Convert button of a toolbar.
pub fn button(ui: &mut egui::Ui, from: Format) -> Option<i32> {
    let r = ui.scroll_menu_button("Convert", |ui| menu(ui, from));
    r.response
        .on_hover_text("Make another kind of diagram of it, in a new tab");
    r.inner.flatten()
}

/// What tab `index` is, and which of its pages is shown.
pub fn source(app: &App, index: usize) -> Option<(Format, usize)> {
    if crate::canvas::is_canvas(app, index) {
        Some((Format::Canvas, 0))
    } else if crate::umlet::is_diagram(app, index) {
        Some((Format::Umlet, 0))
    } else {
        crate::diagram::kind_and_page(app, index)
    }
}

/// The name of a file without its ending.
fn stem(name: &str) -> &str {
    let low = name.to_ascii_lowercase();
    for end in [".drawio.xml", ".excalidraw.json"] {
        if low.ends_with(end) {
            return &name[..name.len() - end.len()];
        }
    }
    match name.rfind('.') {
        Some(i) if i > 0 => &name[..i],
        _ => name,
    }
}

/// `stem.ending`, or with a number where a tab has that name.
fn untitled(app: &App, stem: &str, ending: &str) -> String {
    let taken = |name: &String| app.tabs.iter().any(|t| t.name() == *name);
    let first = format!("{stem}.{ending}");
    std::iter::once(first.clone())
        .chain((2..=app.tabs.len() + 2).map(|n| format!("{stem} {n}.{ending}")))
        .find(|n| !taken(n))
        .unwrap_or(first)
}

/// "a, b and c"
fn list(all: &[String]) -> String {
    match all {
        [] => String::new(),
        [one] => one.clone(),
        [some @ .., last] => crate::said!("{} and {last}", some.join(", ")),
    }
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    let Some((to, _)) = commands().find(|c| c.1 == id) else {
        return;
    };
    if app.tabs.is_empty() {
        return;
    }
    let index = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
    let Some((from, page)) = source(app, index) else {
        app.notify(
            ctx,
            "The document is not an Excalidraw, draw.io or UMLet diagram or a canvas",
        );
        return;
    };
    if from == to {
        app.notify(ctx, format!("The diagram is in the {} format", to.name()));
        return;
    }
    let now = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_millis() as f64);
    let done = nex_redraw::convert(
        &app.tabs[index].doc.text(),
        from,
        to,
        &Setting {
            page,
            fonts: &crate::diagram::measure(app),
            now,
        },
    );
    let done = match done {
        Ok(d) => d,
        Err(e) => {
            app.notify(ctx, format!("The diagram could not be read: {e}"));
            return;
        }
    };
    let name = untitled(app, stem(&app.tabs[index].name()), to.extension());
    let mut doc = nex_core::Document::new();
    doc.set_text(&done.text);
    app.push_tab(doc, name);
    let mut note = format!("Converted to {}, not saved yet", to.name());
    if !done.lost.is_empty() {
        note = format!("{note}. Left out: {}", list(&done.lost));
    }
    app.notify(ctx, note);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_without_their_endings() {
        for (name, is) in [
            ("Plan.drawio", "Plan"),
            ("Plan.drawio.xml", "Plan"),
            ("a.b.Excalidraw.JSON", "a.b"),
            ("new 1.uxf", "new 1"),
            ("ž.canvas", "ž"),
            (".canvas", ".canvas"),
            ("plain", "plain"),
        ] {
            assert_eq!(stem(name), is);
        }
    }

    #[test]
    fn lists_read_well() {
        let v: Vec<String> = ["1 link", "2 lines", "1 picture"].map(String::from).into();
        assert_eq!(list(&v[..1]), "1 link");
        assert_eq!(list(&v), "1 link, 2 lines and 1 picture");
    }
}
