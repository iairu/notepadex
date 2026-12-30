//! What can be read: every text on the screen is measured against what is
//! behind it. 4.5:1 is what it needs (WCAG's level AA), 7:1 in high contrast
//! (level AAA). Only the colours of code are left to the theme otherwise. The
//! tests list all that has less, so a new colour that is
//! hard to read says so here, wherever it was set.

use super::driver::Ui;
use super::{isolated, work_dir, Problems};
use crate::contrast::{HIGH, OFF, ON, RADIOS, USUAL};
use crate::panels::Panel;
use crate::system_prefs::{pretend_contrast, Contrast};
use egui::accesskit::Role;
use egui::epaint::{ClippedShape, Shape, TextShape};
use egui::{pos2, vec2, Color32, Key, Modifiers, Rect};
use std::collections::{BTreeMap, BTreeSet};

fn texts(shape: &Shape, out: &mut Vec<TextShape>) {
    match shape {
        Shape::Text(t) => out.push(t.clone()),
        Shape::Vec(all) => all.iter().for_each(|s| texts(s, out)),
        _ => {}
    }
}

/// What hides all that was drawn before it.
fn covers(shape: &Shape, out: &mut Vec<Rect>) {
    match shape {
        Shape::Rect(r) if r.fill.a() == 255 => out.push(r.rect),
        Shape::Vec(all) => all.iter().for_each(|s| covers(s, out)),
        _ => {}
    }
}

fn without_text(shape: Shape) -> Shape {
    match shape {
        Shape::Text(_) => Shape::Noop,
        Shape::Vec(all) => Shape::Vec(all.into_iter().map(without_text).collect()),
        s => s,
    }
}

/// The parts of a text that have a colour of their own: what they say, where
/// they are, and the colour.
fn parts(t: &TextShape) -> Vec<(String, Rect, Color32)> {
    let mut out: Vec<(usize, String, Rect)> = Vec::new();
    let sections = &t.galley.job.sections;
    let (mut byte, mut section) = (0, 0);
    for row in &t.galley.rows {
        for (i, g) in row.glyphs.iter().enumerate() {
            let (left, top) = (t.pos.x + row.pos.x + g.pos.x, t.pos.y + row.pos.y);
            let rect = Rect::from_min_size(pos2(left, top), vec2(g.advance_width, row.size.y));
            while sections
                .get(section)
                .is_some_and(|s| s.byte_range.end.0 <= byte)
            {
                section += 1;
            }
            byte += g.chr.len_utf8();
            match out.last_mut() {
                // (a part goes on in the same row only)
                Some((of, text, all)) if i > 0 && *of == section => {
                    text.push(g.chr);
                    *all = all.union(rect);
                }
                _ => out.push((section, g.chr.to_string(), rect)),
            }
        }
        byte += usize::from(row.ends_with_newline);
    }
    out.into_iter()
        .filter_map(|(section, text, rect)| {
            let own = sections.get(section)?.format.color;
            let color = t.override_text_color.unwrap_or(own);
            let color = if color == Color32::PLACEHOLDER {
                t.fallback_color
            } else {
                color
            };
            Some((text.trim().to_string(), rect, color))
        })
        .collect()
}

/// The texts with less than `least` to 1 against what is behind them, of the
/// open dialogs alone or of all there is. Greyed out ones are meant to be
/// faint, and what has a colour of `code` is the theme's.
pub fn hard_to_read(
    ui: &Ui,
    within: Rect,
    least: f32,
    dialogs: bool,
    code: &[Color32],
) -> Vec<String> {
    let shapes = ui.h.output().shapes.clone();
    let bare: Vec<ClippedShape> = shapes
        .iter()
        .cloned()
        .map(|mut s| {
            s.shape = without_text(s.shape);
            s
        })
        .collect();
    let bare = ui.draw(bare);
    let ppp = ui.h.output().pixels_per_point;
    let seen = ui.seen();
    let off: Vec<Rect> = seen
        .iter()
        .filter(|s| !s.enabled)
        .map(|s| s.rect.expand(2.0))
        .collect();
    // what lies under a dialog is not its own
    let own: Vec<(Rect, String)> = seen
        .iter()
        .filter(|s| s.dialog.is_some())
        .map(|s| (s.rect.expand(2.0), format!("{}\n{}", s.label, s.value)))
        .collect();
    let mut above: Vec<(usize, Rect)> = Vec::new();
    for (i, s) in shapes.iter().enumerate() {
        let mut all = Vec::new();
        covers(&s.shape, &mut all);
        above.extend(all.iter().map(|r| (i, r.intersect(s.clip_rect))));
    }
    // (what is greyed behind a dialog to answer first is out of use)
    let dimmed = shapes.iter().rposition(|s| {
        let whole = Rect::from_min_size(egui::Pos2::ZERO, ui.size);
        matches!(&s.shape, Shape::Rect(r)
            if (1..255).contains(&r.fill.a()) && r.rect.contains_rect(whole))
    });
    let mut out = BTreeSet::new();
    for (nth, s) in shapes.iter().enumerate() {
        if dimmed.is_some_and(|d| nth < d) {
            continue;
        }
        let mut all = Vec::new();
        texts(&s.shape, &mut all);
        for t in all {
            let whole = t.galley.text().trim();
            let place = t.visual_bounding_rect().intersect(s.clip_rect);
            if whole.is_empty()
                || !place.is_positive()
                || dialogs
                    && (!within.contains_rect(place)
                        || !own.iter().any(|(o, says)| {
                            o.contains(place.center())
                                && (says.lines().any(|l| l.trim() == whole)
                                    || whole.len() > 3 && says.contains(whole))
                        }))
                || off.iter().any(|o| o.contains(place.center()))
            {
                continue;
            }
            for (text, rect, color) in parts(&t) {
                let rect = rect.intersect(s.clip_rect).intersect(within);
                if text.is_empty() || !rect.is_positive() || color.a() == 0 || code.contains(&color)
                {
                    continue;
                }
                // what most of it lies on, where nothing was drawn over it
                let over: Vec<Rect> = above
                    .iter()
                    .filter(|(i, r)| *i > nth && r.intersects(rect))
                    .map(|(_, r)| *r)
                    .collect();
                let mut behind: BTreeMap<[u8; 3], usize> = BTreeMap::new();
                let span = |a: f32, b: f32, max: usize| {
                    (a * ppp).max(0.0) as usize..((b * ppp).ceil() as usize).min(max)
                };
                for y in span(rect.top(), rect.bottom(), bare.size[1]) {
                    for x in span(rect.left(), rect.right(), bare.size[0]) {
                        let at = pos2(x as f32 + 0.5, y as f32 + 0.5) / ppp;
                        if over.iter().any(|r| r.contains(at)) {
                            continue;
                        }
                        let i = y * bare.size[0] + x;
                        let [r, g, b, _] = bare.px[i];
                        *behind.entry([r, g, b]).or_default() += 1;
                    }
                }
                let Some((behind, _)) = behind.into_iter().max_by_key(|(_, n)| *n) else {
                    continue;
                };
                // the colour that is seen, where it is see-through
                let a = f32::from(color.a()) / 255.0 * t.opacity_factor;
                let mix = |c: u8, b: u8| {
                    (f32::from(c) * t.opacity_factor + f32::from(b) * (1.0 - a)).min(255.0) as u8
                };
                let [r, g, b] = behind;
                let ink =
                    Color32::from_rgb(mix(color.r(), r), mix(color.g(), g), mix(color.b(), b));
                let ratio = crate::contrast::ratio(ink, Color32::from_rgb(r, g, b));
                if ratio < least {
                    let text: String = text.chars().take(40).collect();
                    let [ir, ig, ib, _] = ink.to_array();
                    out.insert(format!(
                        "{text:?} {ratio:.1}:1 #{ir:02x}{ig:02x}{ib:02x} on #{r:02x}{g:02x}{b:02x}"
                    ));
                }
            }
        }
    }
    out.into_iter().collect()
}

const PREVIEW: [[u8; 3]; 4] = [
    [0xeb, 0x00, 0x00],
    [0x25, 0xcb, 0x69],
    [0xaa, 0x6e, 0x00],
    [0x99, 0x86, 0xff],
];

const CODE: &str = r#"// a comment, TODO: read it
use std::fmt;

/// Documentation.
#[derive(Debug)]
pub struct Point<T> { x: T, y: f64 }

impl<T> Point<T> {
    pub fn new(x: T) -> Self {
        let text = "a string\n";
        let sum = 1 + 0x2F; // numbers
        if sum > 2 { return Self { x, y: 1.5 }; }
        println!("{text}{}", true);
        todo!()
    }
}
"#;

const NOTE: &str = "# Title\n\nSome *text* with **bold**, `code`, a [link](https://example.com) \
and ==marked==. #tag\n\n- [ ] a task 📅 2020-01-01\n- [x] done\n\n> [!warning] Careful\n> of this\n\n\
| a | b |\n|---|---|\n| 1 | 2 |\n\n```rust\nfn main() { let x = \"text\"; }\n```\n";

fn open(dark: bool, contrast: Contrast) -> Ui {
    pretend_contrast(contrast);
    let dir = work_dir();
    let file = |name: &str, text: &str| {
        std::fs::write(dir.join(name), text).unwrap();
        dir.join(name)
    };
    let files = [
        file(
            "data.json",
            "{\"name\": \"text\", \"n\": [1, true, null]}\n",
        ),
        file(
            "page.html",
            "<!-- a --><p class=\"b\">text &amp; more</p>\n",
        ),
        file("note.md", NOTE),
        file("code.rs", CODE),
    ];
    let ui = Ui::sized(dark, &files, vec2(1100.0, 700.0));
    assert_eq!(crate::roles::high(), contrast != Contrast::Usual);
    ui
}

/// The window, its menus and panels: every text below `least`.
fn everything(dark: bool, contrast: Contrast, least: f32) {
    let mut problems = Problems::default();
    let mut ui = open(dark, contrast);
    let mut code = Vec::new();
    if contrast == Contrast::Usual {
        // the colours of code are those of the theme that was chosen
        let theme = ui.app().theme.editor;
        let def = ui.app().extensions.store.theme().unwrap();
        let of = |c: &nex_ext::Rgba| Color32::from_rgb(c.r, c.g, c.b);
        code.extend(def.syntax.values().map(of));
        code.extend([theme.fg, theme.margin_fg]);
        code.extend(crate::roles::roles().brackets);
        // in Markdown Preview (egui_extras' CodeTheme)
        code.extend(PREVIEW.map(|[r, g, b]| Color32::from_rgb(r, g, b)));
    }
    let [r, g, b, _] = ui.app().theme.text_selection().to_array();
    let chosen = (contrast == Contrast::Usual).then(|| format!("on #{r:02x}{g:02x}{b:02x}"));
    let mut look = |ui: &Ui, what: &str| {
        let window = Rect::from_min_size(egui::Pos2::ZERO, ui.size);
        for t in hard_to_read(ui, window, least, false, &code) {
            // (Theme::text_selection has 4:1)
            if chosen.as_ref().is_some_and(|c| t.ends_with(c)) {
                continue;
            }
            problems.add(format!("{what}: {t}"));
        }
    };
    let name = |what: &str| {
        let high = if contrast == Contrast::Usual {
            ""
        } else {
            "high-"
        };
        format!("{high}{}-{what}", if dark { "dark" } else { "light" })
    };
    let ctx = ui.h.ctx.clone();
    for i in 0..ui.app().tabs.len() {
        ui.app().activate(i);
        ui.settle();
        let tab = ui.app().tab().name();
        look(&ui, &tab);
        // some of it selected, and its other places marked
        ui.app().doc().set_caret(3, false);
        ui.app().doc().set_caret(60, true);
        ui.settle();
        look(&ui, &format!("{tab}, selected"));
        if tab == "code.rs" {
            ui.shot(&name("window"));
        }
        ui.app().doc().set_caret(0, false);
    }
    for title in ["File", "Edit", "Search", "View", "Run"] {
        let list = super::menus::open(&mut ui, &[title.to_string()]);
        ui.hover(list[1].rect.center());
        look(&ui, &format!("the menu {title}"));
        ui.key(Modifiers::NONE, Key::Escape);
    }
    let panels = [
        Panel::FolderAsWorkspace,
        Panel::DocumentList,
        Panel::FunctionList,
        Panel::Project(0),
        Panel::Characters,
        Panel::ClipboardHistory,
        Panel::Git,
        Panel::GitHub,
        Panel::MarkdownPreview,
        Panel::Backlinks,
        Panel::Graph,
        Panel::Tags,
        Panel::Properties,
        Panel::Todo,
        Panel::DataTree,
        Panel::Database,
        Panel::Semantic,
        Panel::Tests,
        Panel::Profiler,
        Panel::ScriptConsole,
        Panel::Http,
        Panel::Help,
        Panel::Agent,
        Panel::SharedProject,
    ];
    for p in panels {
        // each with a document that it has something to say about
        let about = match p {
            Panel::DataTree => "data.json",
            Panel::FunctionList => "code.rs",
            _ => "note.md",
        };
        let at = ui.app().tabs.iter().position(|t| t.name() == about);
        ui.app().activate(at.unwrap());
        ui.app().run_command(&ctx, p.command());
        ui.settle();
        look(&ui, p.title());
        if matches!(p, Panel::MarkdownPreview | Panel::Git | Panel::Todo) {
            ui.shot(&name(p.title()));
        }
        ui.app().panels.close(p);
        ui.settle();
    }
    problems.finish();
}

macro_rules! read {
    ($($test:ident $dark:literal $contrast:ident $least:ident,)*) => {
        $(#[test]
        fn $test() {
            isolated(concat!("contrast::", stringify!($test)), || {
                everything($dark, Contrast::$contrast, $least);
            });
        })*
    };
}

read! {
    light false Usual USUAL,
    dark true Usual USUAL,
    high_light false High HIGH,
    high_dark true High HIGH,
}

/// Follows the system, unless Preferences say otherwise.
#[test]
fn on_and_off() {
    isolated("contrast::on_and_off", || {
        let mut ui = open(false, Contrast::Usual);
        let page = "Dark Mode";
        let say = |ui: &mut Ui, contrast, radio: &str| {
            pretend_contrast(contrast);
            let page = ui.app().dialogs.preference_page_mut(page);
            let key = format!("radio:{RADIOS}");
            page.texts.insert(key, radio.to_string());
            ui.settle();
            ui.frame();
            ui.settle();
            let t = &ui.app().theme;
            (t.high_contrast, t.is_dark())
        };
        assert_eq!(say(&mut ui, Contrast::Usual, RADIOS), (false, false));
        assert_eq!(say(&mut ui, Contrast::High, RADIOS), (true, false));
        // a contrast theme of Windows is dark or light by itself
        assert_eq!(say(&mut ui, Contrast::Dark, RADIOS), (true, true));
        assert_eq!(say(&mut ui, Contrast::Light, RADIOS), (true, false));
        assert_eq!(say(&mut ui, Contrast::High, OFF), (false, false));
        assert_eq!(say(&mut ui, Contrast::Dark, OFF), (false, false));
        assert_eq!(say(&mut ui, Contrast::Usual, ON), (true, false));
        assert_eq!(say(&mut ui, Contrast::Usual, RADIOS), (false, false));

        // with the mouse, where Preferences has it
        ui.app().dialogs.set_preferences("open=Dark Mode;");
        ui.settle();
        let radios: Vec<_> = ui
            .seen()
            .into_iter()
            .filter(|s| s.role == Role::RadioButton)
            .collect();
        let on = radios.iter().find(|s| s.label == "On").unwrap();
        ui.click_at(on.rect.left_center() + vec2(6.0, 0.0));
        ui.settle();
        assert!(ui.app().theme.high_contrast);
        ui.shot("high-contrast-setting");
    });
}

/// The menus' dialogs in high contrast, light and dark.
fn try_dialogs(title: &str) {
    pretend_contrast(Contrast::High);
    let mut problems = Problems::default();
    let mut seen = BTreeSet::new();
    for e in super::menus::entries_of(title) {
        for dark in [false, true] {
            let Some(ui) = super::menus::open_entry(&e, dark) else {
                break;
            };
            let names = ui.dialogs();
            if names.is_empty() || (!dark && !seen.insert(names.clone())) {
                break;
            }
            let window = Rect::from_min_size(egui::Pos2::ZERO, ui.size);
            for t in hard_to_read(&ui, window, HIGH, true, &[]) {
                problems.add(format!("{} (dark: {dark}): {t}", names.join(", ")));
            }
        }
    }
    println!("{title}: {seen:?}");
    problems.finish();
}

macro_rules! dialogs {
    ($($test:ident $title:literal,)*) => {
        $(#[test]
        #[ignore = "takes minutes: cargo test -p notepadex uitest:: -- --include-ignored"]
        fn $test() {
            isolated(concat!("contrast::", stringify!($test)), || try_dialogs($title));
        })*
    };
}

dialogs! {
    file_dialogs "File",
    edit_dialogs "Edit",
    search_dialogs "Search",
    view_dialogs "View",
    settings_dialogs "Settings",
    tools_dialogs "Tools",
    run_dialogs "Run",
    extensions_dialogs "Zed Extensions",
    help_dialogs "?",
}
