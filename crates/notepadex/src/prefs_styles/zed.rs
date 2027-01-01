//! The look of Zed's settings window: the pages with their sections in the
//! list at the left, and of the page shown each setting with its name and
//! what it does at the left, its control at the right.

use egui::{pos2, vec2, Align2, Rect, Sense, Stroke, Ui, UiBuilder};

use super::controls::{self, One};
use super::{
    crumbs, error_of, font, items, line_colour, link, list, muted, nav_row, search_field, Act, Go,
    Kind, Line, Nav, State, Style,
};
use crate::app::App;
use crate::dialog;
use crate::native_lang::name;

const SIDEBAR: f32 = 226.0;
const PAD: f32 = 28.0;
const HEADER: f32 = 52.0;

/// Draws the window. Returns the page of Preferences to draw as it is in
/// Notepad++'s look, and where.
pub fn show(
    ui: &mut Ui,
    rect: Rect,
    app: &App,
    st: &mut State,
    acts: &mut Vec<Act>,
) -> Option<(usize, Rect)> {
    let side = SIDEBAR.min(rect.width() * 0.38);
    let (left, right) = rect.split_left_right_at_x(rect.left() + side);
    let found = st.found(app).to_vec();
    let all = items::all();
    // the first page with something on it, when this one has nothing
    if !found.iter().any(|n| all[*n].zed_page == st.page) {
        if let Some(n) = found.first() {
            st.page = all[*n].zed_page;
        }
    }
    sidebar(ui, left, st, &found);
    let edge = Stroke::new(1.0, line_colour(ui));
    ui.painter().vline(left.right(), rect.y_range(), edge);

    let pad = PAD.min(right.width() * 0.05);
    let (head, body) = right.split_top_bottom_at_y(right.top() + HEADER);
    let head = head.shrink2(vec2(pad, 0.0));
    if let Some(page) = st.sub {
        crumbs(ui, head, st, page);
        let body = Rect::from_min_max(pos2(body.left() + pad, body.top()), body.max);
        return Some((page, body));
    }
    // whose settings they are
    let user = Rect::from_min_size(pos2(head.left(), head.center().y - 11.0), vec2(46.0, 22.0));
    ui.painter().rect_filled(
        user,
        dialog::RADIUS,
        ui.visuals().widgets.inactive.weak_bg_fill,
    );
    ui.painter().text(
        user.center(),
        Align2::CENTER_CENTER,
        name("User"),
        font(1.0),
        ui.visuals().strong_text_color(),
    );
    crate::a11y::label(ui, ui.scope_id().with("user"), user, &name("User"));
    if !crate::platform::IS_WEB && link(ui, head.right_center(), "Edit in settings.json").clicked()
    {
        acts.push(Act::Json);
    }

    let width = (body.width() - pad - 12.0).min(860.0);
    let mut lines = Vec::new();
    let mut section = "";
    for n in found {
        let i = &all[n];
        if i.zed_page != st.page {
            continue;
        }
        if i.zed_section != section {
            section = i.zed_section;
            let first = lines.is_empty();
            lines.push(Line {
                kind: Kind::Heading(i.zed_page, section, 0),
                height: if first { 34.0 } else { 58.0 },
            });
        }
        let height = row(
            ui,
            Rect::from_min_size(rect.min, vec2(width, 0.0)),
            n,
            app,
            st,
            None,
        );
        lines.push(Line {
            kind: Kind::Setting {
                item: n,
                twice: false,
            },
            height,
        });
    }
    let body = Rect::from_min_max(pos2(body.left() + pad, body.top()), body.max);
    let page = st.page;
    list(ui, body, page, st, &lines, |ui, r, line, st| {
        let r = Rect::from_min_size(r.min, vec2(width, r.height()));
        match line.kind {
            Kind::Heading(_, section, _) => {
                let shown = items::section_name(section);
                let y = r.bottom() - 8.0;
                let at = ui.painter().text(
                    pos2(r.left(), y - 6.0),
                    Align2::LEFT_BOTTOM,
                    &*shown,
                    font(1.05),
                    muted(ui),
                );
                let edge = Stroke::new(1.0, line_colour(ui));
                ui.painter().hline(r.x_range(), y, edge);
                crate::a11y::label(ui, ui.scope_id().with(("heading", section)), at, &shown);
            }
            Kind::Setting { item, .. } => {
                row(ui, r, item, app, st, Some(acts));
            }
        }
    });
    None
}

fn sidebar(ui: &mut Ui, rect: Rect, st: &mut State, found: &[usize]) {
    ui.painter().rect_filled(rect, 0.0, ui.visuals().panel_fill);
    let inner = rect.shrink(10.0);
    let field = Rect::from_min_size(inner.min, vec2(inner.width(), 26.0));
    search_field(ui, field, st, "Search settings...");
    let body = Rect::from_min_max(pos2(rect.left() + 6.0, field.bottom() + 10.0), rect.max);
    let all = items::all();
    // the pages that have something, and their sections
    let mut pages: Vec<(&'static str, Vec<&'static str>)> = Vec::new();
    for n in found {
        let i = &all[*n];
        if pages.last().is_none_or(|(p, _)| *p != i.zed_page) {
            pages.push((i.zed_page, Vec::new()));
        }
        let sections = &mut pages.last_mut().expect("just pushed").1;
        if sections.last() != Some(&i.zed_section) {
            sections.push(i.zed_section);
        }
    }
    let searching = st.searching();
    let mut ui = ui.new_child(UiBuilder::new().max_rect(body).id_salt("pages"));
    ui.set_clip_rect(body.intersect(ui.clip_rect()));
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(&mut ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.set_width(body.width() - 10.0);
            for (page, sections) in pages {
                let shown = page == st.page && st.sub.is_none();
                let open = searching || st.unfolded.contains(&page);
                let at = st.at.filter(|_| shown).map(|(_, s)| s);
                let (clicked, arrow) = nav_row(
                    ui,
                    Nav {
                        text: &items::section_name(page),
                        indent: 0.0,
                        on: shown && (!open || at.is_none()),
                        open: Some(open),
                        strong: true,
                    },
                );
                if arrow || clicked && open && shown {
                    if open {
                        st.fold(page);
                    } else {
                        st.unfold(page);
                    }
                } else if clicked {
                    st.sub = None;
                    st.page = page;
                    st.unfold(page);
                    st.go = Some(Go::Top);
                }
                if !open {
                    continue;
                }
                for section in sections {
                    let row = Nav {
                        text: &items::section_name(section),
                        indent: 14.0,
                        on: at == Some(section),
                        open: None,
                        strong: false,
                    };
                    if nav_row(ui, row).0 {
                        st.sub = None;
                        st.page = page;
                        st.go = Some(Go::Heading(page, section));
                    }
                }
            }
        });
}

/// The height of a setting as wide as `r`; with `acts` it is drawn too.
fn row(
    ui: &mut Ui,
    r: Rect,
    n: usize,
    app: &App,
    st: &mut State,
    acts: Option<&mut Vec<Act>>,
) -> f32 {
    let i = &items::all()[n];
    let value = i.value(app, &st.kept);
    let size = controls::size(ui, i, value.as_ref(), Style::Zed, r.width());
    // a narrow window has the control below
    let below = r.width() < 430.0 && size.x > 60.0;
    let wrap = if below {
        r.width()
    } else {
        (r.width() - size.x - 32.0).min(r.width() * 0.66)
    };
    let enabled = i.enabled(app);
    let dim = |c: egui::Color32| {
        if enabled {
            c
        } else {
            c.lerp_to_gamma(ui.visuals().window_fill, 0.4)
        }
    };
    let strong = dim(ui.visuals().strong_text_color());
    let p = ui.painter();
    let title = p.layout(i.title().into_owned(), font(1.15), strong, wrap - 24.0);
    let what = p.layout(i.zed_says().into_owned(), font(1.0), dim(muted(ui)), wrap);
    let wrong = error_of(st, n)
        .map(|e| p.layout(e.to_string(), font(1.0), ui.visuals().error_fg_color, wrap));
    let mut text = title.size().y + 3.0 + what.size().y;
    if let Some(e) = &wrong {
        text += 3.0 + e.size().y;
    }
    let height = if below {
        text + 6.0 + size.y
    } else {
        text.max(size.y)
    } + 24.0;
    let Some(acts) = acts else {
        return height;
    };

    let flash = st.flashes(n, ui.input(|i| i.time));
    if flash > 0.0 {
        let fill = dialog::accent(ui.visuals()).gamma_multiply(0.3 * flash);
        ui.painter()
            .rect_filled(r.expand2(vec2(8.0, -2.0)), dialog::CARD_RADIUS, fill);
    }
    let top = if below {
        r.top() + 12.0
    } else {
        r.center().y - text / 2.0
    };
    let mut at = pos2(r.left(), top);
    let title_at = Rect::from_min_size(at, title.size());
    let what_at = pos2(at.x, title_at.bottom() + 3.0);
    crate::a11y::label(ui, ui.scope_id().with(("what", n)), title_at, &i.zed_says());
    ui.painter().galley(at, title, strong);
    at = what_at + vec2(0.0, what.size().y + 3.0);
    ui.painter().galley(what_at, what, strong);
    if let Some(e) = wrong {
        ui.painter().galley(at, e, strong);
    }
    if i.modified(app, &st.kept) {
        let b = Rect::from_center_size(
            pos2(title_at.right() + 14.0, title_at.center().y),
            vec2(18.0, 18.0),
        );
        let resp = ui.interact(b, ui.scope_id().with(("reset", n)), Sense::click());
        crate::a11y::button(&resp, &crate::said!("Reset {}", i.title()));
        undo_icon(ui, b, &resp);
        let resp = resp.on_hover_text("Reset to Default");
        if resp.clicked() {
            acts.push(Act::Reset(n));
        }
    }
    let c = if below {
        pos2(r.left(), r.bottom() - 12.0 - size.y)
    } else {
        pos2(r.right() - size.x, r.center().y - size.y / 2.0)
    };
    let one = One {
        n,
        item: i,
        value: value.as_ref(),
        enabled,
        name: &i.title(),
        style: Style::Zed,
        twice: false,
    };
    controls::show(ui, Rect::from_min_size(c, size), &one, app, st, acts);
    let edge = Stroke::new(1.0, line_colour(ui).gamma_multiply(0.6));
    ui.painter().hline(r.x_range(), r.bottom(), edge);
    height
}

/// An arrow that turns back.
fn undo_icon(ui: &Ui, r: Rect, resp: &egui::Response) {
    let colour = if resp.hovered() || resp.has_focus() {
        ui.visuals().strong_text_color()
    } else {
        muted(ui)
    };
    let s = Stroke::new(1.3, colour);
    let c = r.center();
    let points = (0..=16)
        .map(|k| {
            let a = (200.0 + k as f32 / 16.0 * 285.0).to_radians();
            c + 4.5 * vec2(a.cos(), a.sin())
        })
        .collect::<Vec<_>>();
    let tip = points[0];
    ui.painter().line(points, s);
    ui.painter().line_segment([tip, tip + vec2(-1.0, -4.0)], s);
    ui.painter().line_segment([tip, tip + vec2(4.0, -0.5)], s);
}
