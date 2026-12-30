//! View > Live Markdown Editing: a note typed, formatted and clicked in.

use super::driver::Ui;
use egui::accesskit::Role;
use egui::{pos2, vec2, Key, Modifiers, Pos2};

const NOTE: &str = include_str!("live_markdown.md");

fn open(dark: bool, name: &str, text: &str) -> Ui {
    let f = super::work_dir().join(name);
    std::fs::write(&f, text).unwrap();
    let mut ui = Ui::sized(dark, &[f], vec2(1100.0, 900.0));
    ui.app().live_markdown.set_all(true);
    ui.settle();
    ui
}

/// The caret at `|` in `text`, which is what the document has.
fn put(ui: &mut Ui, text: &str) {
    let at = text.chars().position(|c| c == '|').unwrap();
    let text = text.replacen('|', "", 1);
    let app = ui.app();
    let doc = &mut app.tab().doc;
    let n = doc.len_chars();
    doc.replace_range(0, n, &text);
    doc.set_caret(at, false);
    ui.settle();
}

/// (A new line ends as in the document, on Windows in \r\n.)
fn check(ui: &mut Ui, want: &str) {
    let mut text: Vec<char> = ui.text().chars().collect();
    let caret = ui.app().doc().sel.caret;
    text.insert(caret, '|');
    let text: String = text.into_iter().collect();
    assert_eq!(text.replace("\r\n", "\n"), want);
}

/// Where the caret is drawn.
fn caret(ui: &mut Ui) -> egui::Rect {
    ui.app()
        .tab()
        .view
        .caret_rect
        .expect("the caret is on screen")
}

#[test]
fn pictures_of_a_note() {
    super::isolated("live_markdown::pictures_of_a_note", || {
        for dark in [false, true] {
            let name = if dark { "dark" } else { "light" };
            let mut ui = open(dark, "note.md", NOTE);
            ui.settle();
            ui.shot(&format!("live-{name}"));
            // the source of a formula, a heading and a table
            for (n, what) in ["## Tasks", "\\frac", "| Fast"].into_iter().enumerate() {
                let text = ui.text();
                let at = text[..text.find(what).unwrap()].chars().count() + 4;
                let app = ui.app();
                app.tab().doc.set_caret(at, false);
                app.tab().view.reveal_caret = true;
                ui.settle();
                ui.shot(&format!("live-{name}-{n}"));
            }
        }
    });
}

#[test]
fn typing_goes_on_with_a_list() {
    super::isolated("live_markdown::typing_goes_on_with_a_list", || {
        let mut ui = open(false, "list.md", "");
        let none = Modifiers::NONE;
        put(&mut ui, "- [x] one|");
        ui.key(none, Key::Enter);
        ui.type_text("two");
        check(&mut ui, "- [x] one\n- [ ] two|");
        ui.key(none, Key::Tab);
        check(&mut ui, "- [x] one\n  - [ ] two|");
        ui.key(Modifiers::SHIFT, Key::Tab);
        ui.key(none, Key::Enter);
        ui.key(none, Key::Enter);
        check(&mut ui, "- [x] one\n- [ ] two\n|");
        // the keys of a Markdown editor
        put(&mut ui, "a wo|rd");
        ui.key(Modifiers::CTRL, Key::B);
        check(&mut ui, "a **wo|rd**");
        ui.key(Modifiers::CTRL, Key::I);
        check(&mut ui, "a ***wo|rd***");
        ui.key(Modifiers::CTRL, Key::Num2);
        check(&mut ui, "## a ***wo|rd***");
        // off, they are Notepad++'s again
        ui.app().live_markdown.set_all(false);
        ui.settle();
        put(&mut ui, "a wo|rd");
        ui.key(Modifiers::CTRL, Key::B);
        check(&mut ui, "a wo|rd");
    });
}

#[test]
fn the_bar_and_the_menus_format() {
    super::isolated("live_markdown::the_bar_and_the_menus_format", || {
        let mut ui = open(false, "bar.md", "");
        let press = |ui: &mut Ui, name: &str| {
            let at = |ui: &Ui| ui.seen().into_iter().find(|s| s.label == name);
            let s = at(ui).unwrap_or_else(|| panic!("no {name}"));
            ui.click_at(s.rect.center());
            ui.settle();
        };
        put(&mut ui, "some wo|rds");
        press(&mut ui, "Bold");
        check(&mut ui, "some **wo|rds**");
        press(&mut ui, "Bold");
        press(&mut ui, "Task List");
        check(&mut ui, "- [ ] some wo|rds");
        // the editor has the keyboard again
        ui.type_text("x");
        check(&mut ui, "- [ ] some wox|rds");
        for id in [crate::live_markdown::CMD_BAR, crate::live_markdown::CMD_BAR] {
            let shown = ui.seen().iter().any(|s| s.label == "Task List");
            assert_eq!(shown, ui.app().live_markdown.bar);
            let ctx = ui.h.ctx.clone();
            ui.app().run_command(&ctx, id);
            ui.settle();
        }
    });
}

/// The lines across the text, from the top to the bottom.
fn rules(ui: &Ui) -> Vec<f32> {
    fn collect(s: &egui::Shape, out: &mut Vec<f32>) {
        match s {
            egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
            egui::Shape::LineSegment { points: [a, b], .. }
                if a.y == b.y && b.x - a.x > 600.0 && a.x > 0.0 =>
            {
                out.push(a.y)
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in &ui.h.output().shapes {
        collect(&s.shape, &mut out);
    }
    out.sort_by(f32::total_cmp);
    out
}

#[test]
fn every_heading_is_underlined() {
    super::isolated("live_markdown::every_heading_is_underlined", || {
        let heads = "# Typography\n\ntext\n\n## Typography\n\ntext\n\n### Typography\n\ntext\n\n\
                     #### Typography\n\ntext\n\n##### Typography\n\ntext\n\n###### Typography\n\ntext\n";
        let mut ui = open(false, "plain.md", "");
        put(&mut ui, &format!("|first\n\n{}", heads.replace('#', "")));
        let without = rules(&ui).len();
        put(&mut ui, &format!("|first\n\n{heads}"));
        ui.shot("live-headings");
        let with = rules(&ui);
        assert_eq!(with.len(), without + 6, "{with:?}");
    });
}

#[test]
fn clicks_land_where_the_text_is() {
    super::isolated("live_markdown::clicks_land_where_the_text_is", || {
        let text = "|first\n\n# A big heading\n\ntext **bold** more\n\n$$\nx^2\n$$\n\nlast";
        let mut ui = open(false, "click.md", "");
        put(&mut ui, text);
        let top = caret(&mut ui);
        let row = top.height();
        let line = |n: f32| pos2(top.left(), top.top() + (n + 0.5) * row);
        // the heading takes two rows; its end is right of the text
        ui.click_at(line(3.0) + vec2(500.0, 0.0));
        let plain = text.replacen('|', "", 1);
        check(&mut ui, &plain.replacen("heading", "heading|", 1));
        let big = caret(&mut ui);
        assert!(big.height() > row * 1.5, "{big:?}");
        // clicked again where the caret stands: it stays, though the `# `
        // is in sight now
        ui.click_at(big.center());
        check(&mut ui, &plain.replacen("heading", "heading|", 1));
        ui.shot("live-heading");
        // the middle of a heading being edited
        ui.key(Modifiers::NONE, Key::Home);
        let (left, mid) = (caret(&mut ui).left(), |a: Pos2, x: f32| pos2(x, a.y));
        let w = (big.left() - left) / 15.0;
        ui.click_at(mid(big.center(), left + 4.1 * w));
        check(&mut ui, &plain.replacen("# A big", "# A |big", 1));
        // a formula: into its source, and out again
        let down = |ui: &mut Ui| ui.key(Modifiers::NONE, Key::ArrowDown);
        for _ in 0..5 {
            down(&mut ui);
        }
        let at = ui.app().doc().sel.caret;
        let doc = ui.app().doc();
        assert_eq!(doc.line_of(at), 7, "a formula's lines are walked through");
        ui.shot("live-formula");
        for _ in 0..3 {
            down(&mut ui);
        }
        let doc = ui.app().doc();
        assert_eq!(doc.line_of(doc.sel.caret), 10);
    });
}

/// Where the words of the editor are drawn, in pixels from the top: the
/// line their letters stand on.
pub(super) fn baselines(ui: &Ui) -> std::collections::BTreeMap<String, i32> {
    let mut out = std::collections::BTreeMap::new();
    let ppp = ui.h.output().pixels_per_point;
    let px = |y: f32| (y * ppp).round() as i32;
    for s in &ui.h.output().shapes {
        let egui::Shape::Text(t) = &s.shape else {
            continue;
        };
        for row in &t.galley.rows {
            let mut word: Option<(String, i32)> = None;
            for g in row.glyphs.iter().map(Some).chain([None]) {
                match g.filter(|g| g.chr.is_ascii_alphanumeric()) {
                    Some(g) => {
                        let y = px(t.pos.y) + px(row.pos.y) + px(g.pos.y);
                        word.get_or_insert((String::new(), y)).0.push(g.chr);
                    }
                    None => {
                        if let Some((w, y)) = word.take().filter(|w| w.0.starts_with("zz")) {
                            out.insert(w, y);
                        }
                    }
                }
            }
        }
    }
    out
}

/// A line keeps its place, to the pixel, when the caret comes to it.
#[test]
fn a_line_stays_in_place_when_the_caret_comes() {
    super::isolated(
        "live_markdown::a_line_stays_in_place_when_the_caret_comes",
        || {
            let long: String = (0..90).map(|n| format!("zzword{n:02} ")).collect();
            let lines = [
                "first".to_string(),
                long,
                "# zzbig heading".into(),
                "## zzmiddle heading".into(),
                "#### zzsmall heading".into(),
                "zzm **zzb** _zzi_ `zzc` ==zzk== 🙂 zze".into(),
                "- zzitem one".into(),
                "> zzquote".into(),
                "zzlast".into(),
            ];
            let mut ui = open(false, "still.md", &lines.join("\n"));
            let mut wrong = Vec::new();
            // (live, wrapped, line height, scale of the screen)
            let looks = [
                (true, true, 100, 1.0),
                (true, true, 100, 1.25),
                (true, true, 100, 1.5),
                (true, true, 150, 1.25),
                (true, false, 100, 1.75),
                (false, true, 100, 1.25),
            ];
            for (live, wrap, height, ppp) in looks {
                ui.app().live_markdown.set_all(live);
                ui.app().live_markdown.wrap = wrap;
                ui.app().settings.word_wrap = wrap;
                let mut rows = crate::font_prefs::LINES.iter();
                let row = rows.position(|l| *l == format!("{height}%")).unwrap();
                let page = ui
                    .app()
                    .dialogs
                    .preference_page_mut(crate::font_prefs::PAGE);
                page.selected.insert(crate::font_prefs::LINE.into(), row);
                ui.h.set_pixels_per_point(ppp);
                for zoom in -4..=9 {
                    ui.app().zoom = zoom as f32;
                    ui.app().tab().doc.set_caret(0, false);
                    ui.settle();
                    let away = baselines(&ui);
                    assert!(away.contains_key("zzword00"), "{away:?}");
                    for line in 1..lines.len() {
                        let doc = &mut ui.app().tab().doc;
                        let at = doc.line_start(line);
                        doc.set_caret(at, false);
                        ui.settle();
                        let on = baselines(&ui);
                        for (w, y) in &away {
                            if let Some(now) = on.get(w).filter(|n| *n != y) {
                                wrong.push(format!(
                                    "live {live} wrap {wrap} height {height} scale {ppp} \
                                     zoom {zoom} line {line}: {w} {y} -> {now}"
                                ));
                            }
                        }
                    }
                }
            }
            let some: Vec<_> = wrong.iter().step_by(wrong.len() / 40 + 1).collect();
            assert!(wrong.is_empty(), "{} moved: {some:#?}", wrong.len());
        },
    );
}

/// Tasks, with a list marker and without: they do not fold, and their boxes
/// are ticked in the text and in the preview.
#[test]
fn tasks_are_ticked_and_do_not_fold() {
    super::isolated("live_markdown::tasks_are_ticked_and_do_not_fold", || {
        let text = "# This week\n\n- [ ] Pay the rent\n- [x] Call the bank\n    - [ ] Ask about the card\n        - [x] Find its number\n\n[ ] Water the plants\n[x] Feed the cat\n    [ ] Buy more food\n\n- Garden\n  - Cut the grass\n  - [ ] Plant the bulbs\n\nLast line.\n";
        for (dark, live) in [(false, true), (true, true), (false, false)] {
            let mut ui = open(dark, "tasks.md", text);
            ui.app().live_markdown.set_all(live);
            let ctx = ui.h.ctx.clone();
            ui.app()
                .run_command(&ctx, crate::markdown::CMD_MARKDOWN_PREVIEW);
            let end = ui.app().doc().len_chars();
            ui.app().tab().doc.set_caret(end, false);
            ui.settle();
            let folds = ui.app().tab().view.folds.clone().unwrap().2;
            let headers: Vec<usize> = (0..folds.level.len())
                .filter(|&l| folds.is_header(l))
                .collect();
            assert_eq!(headers, [11]);
            assert_eq!(folds.last_child(11), 13);
            ui.shot(&format!(
                "tasks-{}-{}",
                if live { "live" } else { "source" },
                if dark { "dark" } else { "light" }
            ));
            // the boxes of the preview
            let boxes: Vec<_> = ui
                .seen()
                .into_iter()
                .filter(|s| s.role == egui::accesskit::Role::CheckBox)
                .collect();
            assert_eq!(boxes.len(), 8);
            // and the dots before them: only the items that are no tasks
            let left = boxes[0].rect.left() - 40.0;
            let shapes = &ui.h.output().shapes;
            let dots = shapes.iter().filter(|s| {
                matches!(&s.shape, egui::Shape::Circle(c) if c.center.x > left && c.radius < 5.0)
            });
            assert_eq!(dots.count(), 2);
            // "Water the plants", which has no list marker
            ui.click_at(boxes[4].rect.center());
            ui.settle();
            let want = text.replace("[ ] Water", "[x] Water");
            assert_eq!(ui.text().replace("\r\n", "\n"), want);
        }
    });
}

/// Long code in the cells of a narrow preview is not drawn over other cells.
#[test]
fn cells_of_the_preview_do_not_overlap() {
    super::isolated("live_markdown::cells_of_the_preview_do_not_overlap", || {
        let mut text = String::from("| Command | What it does |\n|---|---|\n");
        for i in 0..8 {
            text += &format!(
                "| `cell{i} -openFoldersAsWorkspace src --diff old.json new.json --monitor` \
                 | cell{i} compares the two files side by side, also with `cell{i} -compare -n120 -c5` \
                 and **cell{i} in bold**<br>and [`cell{i} --as-a-link-that-is-long-too`](https://example.com) after it |\n"
            );
        }
        let f = super::work_dir().join("cells.md");
        std::fs::write(&f, &text).unwrap();
        let mut wrong = super::Problems::default();
        let mut ui = Ui::sized(true, &[f], vec2(1100.0, 900.0));
        let ctx = ui.h.ctx.clone();
        ui.app()
            .run_command(&ctx, crate::markdown::CMD_MARKDOWN_PREVIEW);
        ui.settle();
        ui.shot("preview-cells");
        let all = ui.seen();
        let cells: Vec<_> = all
            .iter()
            .filter(|s| s.role == Role::Label && format!("{}{}", s.label, s.value).contains("cell"))
            .collect();
        wrong.check(cells.len() >= 16, || format!("only {} cells", cells.len()));
        for (i, a) in cells.iter().enumerate() {
            for b in &cells[i + 1..] {
                let both = a.rect.intersect(b.rect);
                wrong.check(both.width() < 1.0 || both.height() < 1.0, || {
                    format!("{a:?} over {b:?}")
                });
            }
        }
        wrong.finish();
    });
}

/// The Markdown Preview has what the live editor shows: highlights, tags,
/// HTML formatting, links to notes and callouts of every kind.
#[test]
fn the_preview_shows_what_live_editing_does() {
    super::isolated(
        "live_markdown::the_preview_shows_what_live_editing_does",
        || {
            let text = include_str!("markdown_rich.md");
            let other = super::work_dir().join("Other note.md");
            std::fs::write(&other, "# Other\n").unwrap();
            for dark in [false, true] {
                let f = super::work_dir().join("rich.md");
                std::fs::write(&f, text).unwrap();
                let mut ui = Ui::sized(dark, &[f], vec2(1300.0, 1250.0));
                ui.app().live_markdown.set_all(true);
                let ctx = ui.h.ctx.clone();
                ui.app()
                    .run_command(&ctx, crate::markdown::CMD_MARKDOWN_PREVIEW);
                let end = ui.app().doc().len_chars();
                ui.app().tab().doc.set_caret(end, false);
                ui.settle();
                ui.shot(if dark {
                    "preview-rich-dark"
                } else {
                    "preview-rich-light"
                });
                let seen = ui.seen();
                // (what the preview has: it is right of the editor)
                let labels: Vec<&str> = seen
                    .iter()
                    .filter(|s| s.rect.left() > 880.0 && s.rect.top() > 105.0)
                    .map(|s| {
                        if s.label.is_empty() {
                            &s.value
                        } else {
                            &s.label
                        }
                    })
                    .map(|s| s.as_str())
                    .collect();
                let mut wrong = Vec::new();
                for want in [
                    "highlighted text",
                    "marked by HTML",
                    "#tag/part",
                    "https://example.com/a",
                    "Good to ",
                    "Tip",
                    "Be careful",
                    "It broke",
                    "Quote",
                    "and its end.",
                ] {
                    if !labels.contains(&want) {
                        wrong.push(want);
                    }
                }
                let source = ["==", "[!", "<u>", "<mark>", "[["];
                wrong.extend(
                    source
                        .iter()
                        .filter(|s| labels.iter().any(|l| l.contains(**s))),
                );
                assert!(wrong.is_empty(), "{wrong:?} in {labels:#?}");
                // the link goes to the note
                let link = seen.iter().find(|s| s.label == "another note").unwrap();
                ui.click_at(link.rect.center());
                ui.settle();
                let path = ui.app().doc().path.clone().unwrap();
                assert!(path.ends_with("Other note.md"), "{path:?}");
            }
        },
    );
}
