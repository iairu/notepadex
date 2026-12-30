//! The font of a Markdown document, chosen in the formatting bar of Live
//! Markdown Editing (crate::doc_font).

use super::driver::Ui;
use super::Problems;
use crate::installed_fonts::{self, Kind};
use egui::{pos2, vec2, Key, Modifiers, Role};
use std::time::Duration;

const NOTE: &str = include_str!("live_markdown.md");

fn open(dark: bool, files: &[(&str, &str)]) -> Ui {
    let files: Vec<_> = files
        .iter()
        .map(|(name, text)| {
            let f = super::work_dir().join(name);
            std::fs::write(&f, text).unwrap();
            f
        })
        .collect();
    let mut ui = Ui::sized(dark, &files, vec2(1100.0, 900.0));
    ui.app().live_markdown.set_all(true);
    ui.app().activate(0);
    ui.settle();
    ui
}

fn wait(ui: &mut Ui, what: &str, done: impl Fn(&mut Ui) -> bool) {
    for _ in 0..600 {
        ui.settle();
        if done(ui) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("{what}");
}

/// An installed font whose letters are not all as wide.
fn a_font(ui: &mut Ui) -> Option<String> {
    installed_fonts::refresh(None);
    wait(ui, "the fonts are not found", |_| {
        installed_fonts::list(None).is_some_and(|l| l.sorted_out)
    });
    let list = installed_fonts::list(None).unwrap();
    let of = |kind: Kind| list.families.iter().find(|f| f.kind == Some(kind));
    let preferred = ["Liberation Serif", "Georgia", "Times New Roman"];
    let known = preferred.iter().find_map(|n| list.get(n));
    let found = known.or_else(|| of(Kind::Serif)).or_else(|| of(Kind::Sans));
    if found.is_none() {
        println!("no proportional font is installed: nothing to test");
    }
    found.map(|f| f.name.clone())
}

fn ready(ui: &mut Ui, font: &str) {
    let font = font.to_string();
    wait(ui, "the document does not take the font", |ui| {
        ui.app().editor_font.document(&font).is_some()
            && ui
                .app()
                .tab()
                .view
                .live_md
                .as_ref()
                .is_some_and(|l| l.face.is_some())
    });
}

/// Gives the open document a font of its own. False: there is none to give.
pub fn choose_any(ui: &mut Ui) -> bool {
    let Some(font) = a_font(ui) else { return false };
    crate::doc_font::choose(ui.app(), 0, &font);
    ready(ui, &font);
    true
}

#[test]
fn chosen_in_the_bar() {
    super::isolated("document_font::chosen_in_the_bar", || {
        for dark in [false, true] {
            let mode = if dark { "dark" } else { "light" };
            let mut ui = open(dark, &[("note.md", NOTE), ("other.md", "other words\n")]);
            let Some(font) = a_font(&mut ui) else { return };
            let list = |ui: &Ui| {
                let mut seen = ui.seen().into_iter();
                seen.find(|s| s.role == Role::ComboBox).map(|s| s.rect)
            };
            let pick = |ui: &mut Ui, name: &str| {
                let at = list(ui).expect("the list of fonts is in the bar");
                ui.click_at(at.center());
                ui.type_text(name);
                ui.settle();
            };
            pick(&mut ui, &font);
            std::thread::sleep(Duration::from_millis(400));
            ui.settle();
            ui.shot(&format!("document-font-list-{mode}"));
            ui.key(Modifiers::NONE, Key::Enter);
            ready(&mut ui, &font);
            assert_eq!(ui.app().live_markdown.fonts.recent, [font.clone()]);
            ui.shot(&format!("document-font-{mode}"));
            // the keyboard is the editor's again
            ui.key(Modifiers::CTRL, Key::Home);
            ui.type_text("x");
            assert!(ui.text().starts_with("x#"), "{:?}", &ui.text()[..20]);

            // the other document keeps the editor's font
            ui.app().activate(1);
            ui.settle();
            let own = |ui: &mut Ui| {
                let i = ui.app().active;
                crate::doc_font::of(ui.app(), i)
            };
            assert_eq!(own(&mut ui), None);
            assert!(ui.app().tab().view.live_md.as_ref().unwrap().face.is_none());
            // the font chosen lately is at the top of its list
            let at = list(&ui).unwrap();
            ui.click_at(at.center());
            ui.settle();
            std::thread::sleep(Duration::from_millis(400));
            ui.settle();
            ui.shot(&format!("document-font-recent-{mode}"));
            let items: Vec<String> = (ui.seen().into_iter())
                .filter(|s| s.role == Role::ListItem)
                .map(|s| s.label)
                .collect();
            assert!(
                items.iter().position(|i| *i == font) == Some(1),
                "{items:?}"
            );
            ui.key(Modifiers::NONE, Key::Escape);
            ui.type_text("y");
            assert!(ui.text().contains('y'), "the keyboard is not back");

            // and the editor's font again
            ui.app().activate(0);
            ui.settle();
            assert_eq!(own(&mut ui), Some(font.clone()));
            pick(&mut ui, "");
            ui.key(Modifiers::NONE, Key::Home);
            for _ in 0..3 {
                ui.key(Modifiers::NONE, Key::ArrowUp);
            }
            ui.key(Modifiers::NONE, Key::Enter);
            ui.settle();
            assert_eq!(own(&mut ui), None);
            assert!(ui.app().tab().view.live_md.as_ref().unwrap().face.is_none());
        }
    });
}

/// The letters drawn: their char, and where they start and end.
fn letters(ui: &Ui) -> Vec<(char, egui::Rect)> {
    let mut out = Vec::new();
    for s in &ui.h.output().shapes {
        let egui::Shape::Text(t) = &s.shape else {
            continue;
        };
        for row in &t.galley.rows {
            for g in &row.glyphs {
                let r = g
                    .logical_rect()
                    .translate(t.pos.to_vec2() + row.pos.to_vec2());
                out.push((g.chr, r));
            }
        }
    }
    out
}

/// The caret stands before the letter it is before, a click between two
/// letters puts it there, and rows are not longer than the window.
#[test]
fn the_caret_is_where_the_letters_are() {
    super::isolated("document_font::the_caret_is_where_the_letters_are", || {
        carets("caret", false);
    });
}

/// The same where the editor's own font is not monospaced either.
#[test]
fn beside_a_proportional_editor_font() {
    super::isolated("document_font::beside_a_proportional_editor_font", || {
        carets("beside", true);
    });
}

fn carets(name: &str, proportional: bool) {
    let long = "Will iIlL mmmm WWWW. ".repeat(24);
    let text = format!(
        "first\n\n# Wide mmm iiii\n\nAVAVA Tobi **bold mmm** and *italic ll* `code ii` end\n\n\
             - item will illim\n- [ ] task will mm\n> quote ill mm\n\n{long}\n\n\
             | aa | iiii |\n| -- | ---: |\n| WWW mm | **bold** il |\n\n\
             ```\nfn main() {{}}\n```\n\nlast\n"
    );
    let mut ui = open(false, &[(&format!("{name}.md"), &text)]);
    let Some(font) = a_font(&mut ui) else { return };
    if proportional {
        super::proportional::use_font(&mut ui, &font);
    }
    crate::doc_font::choose(ui.app(), 0, &font);
    ready(&mut ui, &font);
    let mut wrong = Problems::default();
    let area = |ui: &mut Ui| ui.app().tab().view.text_rect.unwrap();
    let right = area(&mut ui).right();
    let n = ui.app().doc().len_lines();
    for line in 0..n {
        let start = ui.app().doc().line_start(line);
        let source = ui.app().doc().line_text(line);
        let len = source.chars().count();
        let step = if len > 100 { 7 } else { 1 };
        for off in (0..=len).step_by(step) {
            ui.app().tab().doc.set_caret(start + off, false);
            ui.settle();
            let c = ui.app().tab().view.caret_rect.expect("a caret");
            wrong.check(c.right() <= right, || {
                format!("{line}:{off} right of the text")
            });
            let Some(next) = source.chars().nth(off).filter(|c| *c != ' ') else {
                continue;
            };
            let near = letters(&ui)
                .into_iter()
                .filter(|(ch, r)| *ch == next && c.y_range().contains(r.center().y))
                .map(|(_, r)| r)
                .min_by(|a, b| {
                    let d = |r: &egui::Rect| (r.left() - c.left()).abs();
                    d(a).total_cmp(&d(b))
                });
            // (a marker stands in the middle of its column)
            let marker = "-[]>xX".contains(next);
            let most = if marker { 5.0 } else { 1.1 };
            let off_by = near.map(|r| r.left() - c.left());
            wrong.check(off_by.is_some_and(|d| d.abs() <= most), || {
                format!("{line}:{off} {next:?} in {source:.20?}: {off_by:?}")
            });
            // a click there leaves it where it is
            ui.click_at(pos2(c.left() + 0.5, c.center().y));
            let now = ui.app().doc().sel.caret - start;
            wrong.check(now == off, || {
                format!("{line}:{off} {next:?} in {source:.20?}: clicked at {now}")
            });
        }
    }
    // rendered lines keep inside of the window as well
    ui.app().tab().doc.set_caret(0, false);
    ui.settle();
    for (c, r) in letters(&ui) {
        if c == 'W' || c == 'm' {
            wrong.check(r.right() <= right + 1.0, || format!("{c} at {r:?}"));
        }
    }
    ui.shot(&format!("document-font-{name}-rendered"));
    // the whole text selected: every line shows its source
    ui.key(Modifiers::CTRL, Key::A);
    ui.settle();
    ui.shot(&format!("document-font-{name}-source"));
    wrong.finish();
}

/// A line keeps its place when the caret comes to it, also with code in the
/// editor's font in it.
#[test]
fn a_line_stays_in_place() {
    super::isolated("document_font::a_line_stays_in_place", || {
        let long: String = (0..60).map(|n| format!("zzword{n:02} ")).collect();
        let lines = [
            "first".to_string(),
            long,
            "# zzbig heading".into(),
            "#### zzsmall heading".into(),
            "zzm **zzb** _zzi_ `zzc` ==zzk== zze".into(),
            "- zzitem one".into(),
            "> zzquote".into(),
        ];
        let mut ui = open(false, &[("still.md", &lines.join("\n"))]);
        let Some(font) = a_font(&mut ui) else { return };
        crate::doc_font::choose(ui.app(), 0, &font);
        let mut wrong = Problems::default();
        for (ppp, zoom) in [(1.0, 0.0), (1.25, 0.0), (1.5, 3.0), (2.0, -2.0)] {
            ui.h.set_pixels_per_point(ppp);
            ui.app().zoom = zoom;
            ui.app().tab().doc.set_caret(0, false);
            ready(&mut ui, &font);
            let away = super::live_markdown::baselines(&ui);
            wrong.check(away.len() > 60, || format!("only {} words", away.len()));
            for line in 1..lines.len() {
                let doc = &mut ui.app().tab().doc;
                let at = doc.line_start(line);
                doc.set_caret(at, false);
                ui.settle();
                let on = super::live_markdown::baselines(&ui);
                for (w, y) in &away {
                    if let Some(now) = on.get(w).filter(|n| *n != y) {
                        wrong.add(format!("scale {ppp} zoom {zoom}: {w} {y} -> {now}"));
                    }
                }
            }
        }
        wrong.finish();
    });
}
