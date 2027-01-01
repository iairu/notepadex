//! The look of VS Code's settings editor: the search over everything, the
//! groups in the list at the left, and all settings in one list, sorted by
//! their ids, each with its control under what it does.

use std::sync::OnceLock;

use egui::{pos2, vec2, Align2, Rect, Sense, Stroke, Ui, UiBuilder};

use super::controls::{self, One};
use super::items::{self, Control};
use super::{
    crumbs, error_of, font, line_colour, link, list, muted, nav_row, search_field, Act, Go, Kind,
    Line, Nav, State, Style,
};
use crate::app::App;
use crate::dialog;
use crate::native_lang::name;

const SIDEBAR: f32 = 210.0;
const COMMON: &str = "Commonly Used";

/// The groups and what is in them, in VS Code's order.
pub const GROUPS: &[(&str, &[&str])] = &[
    (
        "Text Editor",
        &[
            "Background Image",
            "Cursor",
            "Diff Editor",
            "Find",
            "Font",
            "Formatting",
            "Minimap",
            "Suggestions",
            "Files",
            "Vim",
        ],
    ),
    (
        "Workbench",
        &[
            "Appearance",
            "Breadcrumbs",
            "Editor Management",
            "Settings Editor",
            "Zen Mode",
        ],
    ),
    ("Window", &["Graphics", "New Window"]),
    ("Chat", &["Appearance", "Context", "Models", "Tools"]),
    (
        "Features",
        &[
            "Accessibility Signals",
            "Outline",
            "Search",
            "Terminal",
            "Testing",
        ],
    ),
    (
        "Application",
        &[
            "Backup",
            "Keyboard",
            "Profiles",
            "Settings Sync",
            "Update",
            "Other",
        ],
    ),
    ("Security", &["Lock", "Passwords"]),
    (
        "Extensions",
        &[
            "Daily Notes",
            "Dictation",
            "Git",
            "Grammar and Style",
            "HEX-Editor",
            "Integrations",
            "Live Share",
            "Log Viewer",
            "Markdown",
            "MCP Server",
            "PDF",
            "Print",
            "Quick Note",
            "Spell Check",
            "To-Do List",
            "Web Clipper",
        ],
    ),
    (items::UNSORTED, &[]),
];

/// What VS Code has under Commonly Used, and the look of this window.
pub const COMMONLY_USED: &[&str] = &[
    "files.autoSave",
    "editor.fontSize",
    "editor.fontFamily",
    "editor.tabSize",
    "editor.renderWhitespace",
    "editor.cursorStyle",
    "editor.insertSpaces",
    "editor.wordWrap",
    "workbench.settings.editor",
];

/// A group, a group in it (or none) and the settings there.
type Part = (&'static str, &'static str, Vec<usize>);

fn parts() -> &'static [Part] {
    static PARTS: OnceLock<Vec<Part>> = OnceLock::new();
    PARTS.get_or_init(|| {
        let all = items::all();
        let place = |id: &&str| all.iter().position(|i| i.code_id == *id);
        let mut out = vec![(
            COMMON,
            "",
            COMMONLY_USED.iter().filter_map(place).collect::<Vec<_>>(),
        )];
        for (group, subs) in GROUPS {
            for sub in std::iter::once(&"").chain(*subs) {
                let here = |i: &items::Item| match i.code_group.split_once('/') {
                    Some((a, b)) => a == *group && b == *sub,
                    None => i.code_group == *group && sub.is_empty(),
                };
                let mut list: Vec<usize> = (0..all.len()).filter(|n| here(&all[*n])).collect();
                list.sort_by_key(|n| all[*n].code_id.to_lowercase());
                out.push((*group, *sub, list));
            }
        }
        out
    })
}

/// Draws the window. Returns the page of Preferences to draw as it is in
/// Notepad++'s look, and where.
pub fn show(
    ui: &mut Ui,
    rect: Rect,
    app: &App,
    st: &mut State,
    acts: &mut Vec<Act>,
) -> Option<(usize, Rect)> {
    let inner = rect.shrink2(vec2(20.0_f32.min(rect.width() * 0.03), 12.0));
    let field = Rect::from_min_size(inner.min, vec2(inner.width(), 28.0));
    search_field(ui, field, st, "Search settings");
    let found = st.found(app).to_vec();
    if st.searching() {
        let text = match found.len() {
            1 => crate::native_lang::ui("1 Setting Found").into_owned(),
            n => crate::said!("{n} Settings Found"),
        };
        crate::a11y::announce_change(ui.ctx(), "settings-found", &text);
        let g = ui.painter().layout_no_wrap(text, font(0.95), muted(ui));
        let r = Rect::from_min_size(
            pos2(
                field.right() - 28.0 - g.size().x,
                field.center().y - g.size().y / 2.0,
            ),
            g.size(),
        );
        let badge = r.expand2(vec2(6.0, 2.0));
        ui.painter()
            .rect_filled(badge, 3.0, ui.visuals().widgets.inactive.weak_bg_fill);
        ui.painter().galley(r.min, g, muted(ui));
    }

    // whose settings they are
    let tabs = Rect::from_min_size(
        pos2(inner.left(), field.bottom() + 8.0),
        vec2(inner.width(), 30.0),
    );
    let accent = dialog::accent(ui.visuals());
    let user = ui.painter().text(
        tabs.left_center() + vec2(4.0, 0.0),
        Align2::LEFT_CENTER,
        name("User"),
        font(1.05),
        ui.visuals().strong_text_color(),
    );
    crate::a11y::label(ui, ui.scope_id().with("user"), user, &name("User"));
    let edge = Stroke::new(1.0, line_colour(ui));
    ui.painter().hline(tabs.x_range(), tabs.bottom(), edge);
    ui.painter().hline(
        user.expand2(vec2(4.0, 0.0)).x_range(),
        tabs.bottom(),
        Stroke::new(1.5, accent),
    );
    if !crate::platform::IS_WEB && link(ui, tabs.right_center(), "Open Settings (JSON)").clicked() {
        acts.push(Act::Json);
    }

    let body = Rect::from_min_max(pos2(inner.left(), tabs.bottom() + 6.0), rect.max);
    if let Some(page) = st.sub {
        let (head, body) = body.split_top_bottom_at_y(body.top() + 36.0);
        crumbs(ui, head, st, page);
        return Some((page, body));
    }
    let parts: Vec<(&str, &str, Vec<usize>)> = parts()
        .iter()
        .filter(|(group, ..)| *group != COMMON || !st.searching())
        .map(|(group, sub, list)| {
            let list = list.iter().filter(|n| found.contains(n));
            (*group, *sub, list.copied().collect())
        })
        .collect();
    let some = |group: &str| {
        parts
            .iter()
            .any(|(g, _, list)| *g == group && !list.is_empty())
    };
    let side = if body.width() < 560.0 { 0.0 } else { SIDEBAR };
    let (left, right) = body.split_left_right_at_x(body.left() + side);

    let width = (right.width() - 24.0).min(900.0);
    let mut lines = Vec::new();
    let mut last = "";
    for (group, sub, settings) in &parts {
        if *group != last && some(group) {
            last = group;
            lines.push(Line {
                kind: Kind::Heading(group, "", 0),
                height: 48.0,
            });
        }
        if settings.is_empty() {
            continue;
        }
        if !sub.is_empty() {
            lines.push(Line {
                kind: Kind::Heading(group, sub, 1),
                height: 40.0,
            });
        }
        for n in settings {
            let r = Rect::from_min_size(rect.min, vec2(width, 0.0));
            let twice = *group == COMMON;
            lines.push(Line {
                kind: Kind::Setting { item: *n, twice },
                height: row(ui, r, *n, twice, app, st, None),
            });
        }
    }
    if side > 0.0 {
        contents(ui, left, st, &parts);
    }
    list(ui, right, "settings", st, &lines, |ui, r, line, st| {
        let r = Rect::from_min_size(r.min, vec2(width, r.height()));
        match line.kind {
            Kind::Heading(group, sub, depth) => {
                let (title, size) = if depth == 0 {
                    (group, 1.9)
                } else {
                    (sub, 1.45)
                };
                let shown = items::section_name(title);
                let at = ui.painter().text(
                    pos2(r.left() + INDENT, r.bottom() - 8.0),
                    Align2::LEFT_BOTTOM,
                    &*shown,
                    font(size),
                    ui.visuals().strong_text_color(),
                );
                crate::a11y::label(ui, ui.scope_id().with(("heading", group, sub)), at, &shown);
            }
            Kind::Setting { item, twice } => {
                row(ui, r, item, twice, app, st, Some(acts));
            }
        }
    });
    None
}

/// The groups at the left: the one in sight is marked, and unfolded.
fn contents(
    ui: &mut Ui,
    rect: Rect,
    st: &mut State,
    parts: &[(&'static str, &'static str, Vec<usize>)],
) {
    let searching = st.searching();
    let mut ui = ui.new_child(UiBuilder::new().max_rect(rect).id_salt("groups"));
    ui.set_clip_rect(rect.intersect(ui.clip_rect()));
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(&mut ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.set_width(rect.width() - 16.0);
            let mut last = "";
            for (group, ..) in parts {
                if *group == last {
                    continue;
                }
                last = group;
                let of = |(g, ..): &&(&str, &str, Vec<usize>)| g == group;
                let count: usize = parts.iter().filter(of).map(|p| p.2.len()).sum();
                if count == 0 {
                    continue;
                }
                let named = |text: &str, n: usize| match searching {
                    true => format!("{} ({n})", items::section_name(text)),
                    false => items::section_name(text).into_owned(),
                };
                let subs: Vec<_> = parts
                    .iter()
                    .filter(of)
                    .filter(|p| !p.1.is_empty() && !p.2.is_empty())
                    .collect();
                let here = st.at.filter(|(g, _)| g == group);
                let open = here.is_some() || st.unfolded.contains(group);
                let (clicked, arrow) = nav_row(
                    ui,
                    Nav {
                        text: &named(group, count),
                        indent: 0.0,
                        on: here.is_some_and(|(_, sub)| sub.is_empty()),
                        open: (!subs.is_empty()).then_some(open),
                        strong: false,
                    },
                );
                if arrow && here.is_none() {
                    if open {
                        st.fold(group);
                    } else {
                        st.unfold(group);
                    }
                } else if clicked {
                    st.go = Some(Go::Heading(group, ""));
                }
                if !open {
                    continue;
                }
                for (_, sub, settings) in subs {
                    let row = Nav {
                        text: &named(sub, settings.len()),
                        indent: 14.0,
                        on: here.is_some_and(|(_, s)| s == *sub),
                        open: None,
                        strong: false,
                    };
                    if nav_row(ui, row).0 {
                        st.go = Some(Go::Heading(group, sub));
                    }
                }
            }
        });
}

/// Room for the gear at the left of a setting.
const INDENT: f32 = 26.0;

/// The height of a setting as wide as `r`; with `acts` it is drawn too.
fn row(
    ui: &mut Ui,
    r: Rect,
    n: usize,
    twice: bool,
    app: &App,
    st: &mut State,
    acts: Option<&mut Vec<Act>>,
) -> f32 {
    let i = &items::all()[n];
    let value = i.value(app, &st.kept);
    let left = r.left() + INDENT;
    let wide = r.width() - INDENT - 8.0;
    let size = controls::size(ui, i, value.as_ref(), Style::VsCode, wide);
    let check = matches!(i.control(), Control::Switch);
    let wrap = if check { wide - size.x - 8.0 } else { wide };
    let enabled = i.enabled(app);
    let dim = |c: egui::Color32| {
        if enabled {
            c
        } else {
            c.lerp_to_gamma(ui.visuals().window_fill, 0.4)
        }
    };
    let strong = dim(ui.visuals().strong_text_color());
    let (path, name) = i.code_name();
    let mut job = egui::text::LayoutJob::default();
    let format = |colour| egui::TextFormat::simple(font(1.12), colour);
    if !path.is_empty() {
        job.append(&format!("{path}: "), 0.0, format(dim(muted(ui))));
    }
    job.append(&name, 0.0, format(strong));
    job.wrap.max_width = wide;
    let p = ui.painter();
    let title = p.layout_job(job);
    let what = p.layout(
        i.code_says().into_owned(),
        font(1.0),
        dim(ui
            .visuals()
            .text_color()
            .lerp_to_gamma(ui.visuals().window_fill, 0.12)),
        wrap,
    );
    let wrong = error_of(st, n)
        .map(|e| p.layout(e.to_string(), font(1.0), ui.visuals().error_fg_color, wide));
    let below = wrong.as_ref().map_or(0.0, |e| e.size().y + 4.0);
    let middle = if check {
        what.size().y.max(size.y)
    } else {
        what.size().y + 8.0 + size.y
    };
    let height = 12.0 + title.size().y + 6.0 + middle + below + 14.0;
    let Some(acts) = acts else {
        return height;
    };

    let over = ui.rect_contains_pointer(r);
    let modified = i.modified(app, &st.kept);
    let flash = st.flashes(n, ui.input(|i| i.time));
    if flash > 0.0 && !twice {
        let fill = dialog::accent(ui.visuals()).gamma_multiply(0.3 * flash);
        ui.painter().rect_filled(r, dialog::RADIUS, fill);
    } else if over {
        ui.painter()
            .rect_filled(r, dialog::RADIUS, ui.visuals().faint_bg_color);
    }
    if modified {
        // the bar of a setting that was changed
        let bar = Rect::from_min_max(
            pos2(left - 7.0, r.top() + 12.0),
            pos2(left - 5.0, r.bottom() - 12.0),
        );
        ui.painter()
            .rect_filled(bar, 1.0, dialog::accent(ui.visuals()));
    }
    let title_at = Rect::from_min_size(pos2(left, r.top() + 12.0), title.size());
    let full = match path.as_str() {
        "" => name.clone(),
        path => format!("{path}: {name}"),
    };
    gear(
        ui, r, title_at, n, twice, &full, over, modified, app, st, acts,
    );
    ui.painter().galley(title_at.min, title, strong);
    let mut y = title_at.bottom() + 6.0;
    let what_at = pos2(if check { left + size.x + 8.0 } else { left }, y);
    let what_h = what.size().y;
    crate::a11y::label(
        ui,
        ui.scope_id().with(("what", n, twice)),
        Rect::from_min_size(what_at, what.size()),
        &i.code_says(),
    );
    ui.painter().galley(what_at, what, strong);
    if !check {
        y += what_h + 8.0;
    }
    let one = One {
        n,
        item: i,
        value: value.as_ref(),
        enabled,
        name: &full,
        style: Style::VsCode,
        twice,
    };
    let at = Rect::from_min_size(pos2(left, y), size);
    controls::show(ui, at, &one, app, st, acts);
    if let Some(e) = wrong {
        ui.painter()
            .galley(pos2(left, r.bottom() - 14.0 - e.size().y), e, strong);
    }
    height
}

/// The gear at the left of a setting, and what can be done with it there.
#[allow(clippy::too_many_arguments)]
fn gear(
    ui: &mut Ui,
    r: Rect,
    title: Rect,
    n: usize,
    twice: bool,
    name: &str,
    over: bool,
    modified: bool,
    app: &App,
    st: &State,
    acts: &mut Vec<Act>,
) {
    let c = pos2(r.left() + 9.0, title.center().y);
    let at = Rect::from_center_size(c, vec2(18.0, 18.0));
    let resp = ui.interact(at, ui.scope_id().with(("gear", n, twice)), Sense::click());
    crate::a11y::button(&resp, &crate::said!("More Actions: {name}"));
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    if over || open || resp.has_focus() {
        let colour = if resp.hovered() || open || resp.has_focus() {
            ui.visuals().strong_text_color()
        } else {
            muted(ui)
        };
        let s = Stroke::new(1.4, colour);
        ui.painter().circle_stroke(c, 3.6, s);
        for k in 0..8 {
            let d = egui::Vec2::angled(k as f32 * std::f32::consts::TAU / 8.0);
            ui.painter().line_segment([c + d * 4.0, c + d * 6.2], s);
        }
    }
    let i = &items::all()[n];
    egui::Popup::menu(&resp).show(|ui| {
        dialog::apply_dialog_style(ui);
        ui.spacing_mut().button_padding = vec2(8.0, 4.0);
        ui.set_min_width(170.0);
        if ui
            .add_enabled(modified, egui::Button::new("Reset Setting"))
            .clicked()
        {
            acts.push(Act::Reset(n));
            ui.close();
        }
        let json = i.json(app, &st.kept);
        let id = json.is_some() && !i.key.starts_with('*');
        if ui
            .add_enabled(id, egui::Button::new("Copy Setting ID"))
            .clicked()
        {
            acts.push(Act::Copy(i.key.trim_start_matches("json:").to_string()));
            ui.close();
        }
        if ui
            .add_enabled(json.is_some(), egui::Button::new("Copy Setting as JSON"))
            .clicked()
        {
            acts.push(Act::Copy(json.unwrap_or_default()));
            ui.close();
        }
    });
}
