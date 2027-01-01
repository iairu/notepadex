//! File > Program Connections: which sites external agents, MCP servers and
//! language servers connected to, and the code of projects in Restricted
//! Mode, from the log that crate nex-fence keeps. When one that is limited
//! to some sites (File > Program Access, Run > Restricted Mode) asks for
//! another one, a notice offers to allow it.

use crate::app::App;
use nex_fence::{Connection, Outcome};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

pub const CMD_SHOW: i32 = 928_121;
pub const TITLE: &str = "Program Connections...";

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [(
        "Program Connections: Where Agents and Servers Connect".into(),
        CMD_SHOW,
    )]
    .into_iter()
}

/// How often the log is read while the window is open.
const RECHECK: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct Connections {
    started: bool,
    open: bool,
    /// Every connection by itself, not one line for each site.
    each: bool,
    filter: String,
    rows: Vec<Row>,
    /// What `rows` was made of.
    read: Option<Instant>,
    /// Refused ones the user has not seen yet, the oldest first.
    notices: Vec<Connection>,
    /// Those that were shown: a program tries again and again.
    shown: BTreeSet<(String, String, u16)>,
}

/// A line of the table: one connection, or all of a program to a site that
/// went the same way.
#[derive(Debug, Clone, PartialEq)]
struct Row {
    last: Connection,
    count: usize,
    sent: u64,
    received: u64,
}

pub fn run(app: &mut App, ctx: &egui::Context) {
    app.connections.open = true;
    app.connections.read = None;
    ctx.request_repaint();
}

/// The site of a connection, as it is allowed: with the port when that is
/// not the usual one, and always for this computer.
pub fn site_of(c: &Connection) -> Option<String> {
    let host = if c.host.contains(':') {
        format!("[{}]", c.host)
    } else {
        c.host.clone()
    };
    if matches!(c.port, 80 | 443) && c.host != "localhost" {
        nex_fence::site(&host)
    } else {
        nex_fence::site(&format!("{host}:{}", c.port))
    }
}

/// `all` has the newest first, and so have the rows.
fn rows(all: Vec<Connection>, each: bool, filter: &str) -> Vec<Row> {
    let filter = filter.trim().to_lowercase();
    let mut rows: Vec<Row> = Vec::new();
    let mut at = std::collections::HashMap::new();
    for c in all {
        if !filter.is_empty()
            && !c.name.to_lowercase().contains(&filter)
            && !c.host.contains(&filter)
        {
            continue;
        }
        let (sent, received) = c.traffic.unwrap_or_default();
        let way = match c.outcome {
            Outcome::Connected => 0,
            Outcome::Refused => 1,
            Outcome::Failed(_) => 2,
        };
        let key = (c.key.clone(), c.host.clone(), c.port, way);
        if let Some(i) = at.get(&key).filter(|_| !each) {
            let row: &mut Row = &mut rows[*i];
            row.count += 1;
            row.sent += sent;
            row.received += received;
            continue;
        }
        at.insert(key, rows.len());
        rows.push(Row {
            last: c,
            count: 1,
            sent,
            received,
        });
    }
    rows
}

fn size(bytes: u64) -> String {
    match bytes {
        0..=999 => format!("{bytes} B"),
        1000..=999_999 => format!("{} KB", bytes / 1000),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

/// Whether program `key` is limited and may not connect there now.
fn is_closed(c: &Connection) -> bool {
    c.outcome == Outcome::Refused
        && nex_fence::allowed_sites(&c.key)
            .is_some_and(|s| site_of(c).is_some_and(|site| !s.contains(&site)))
}

/// The project whose code it is (crate::restricted).
fn project_of(c: &Connection) -> Option<&str> {
    c.key
        .strip_prefix(nex_fence::Kind::Code.key())?
        .strip_prefix(':')
}

fn allow(app: &mut App, ctx: &egui::Context, c: &Connection) {
    if let (Some(project), Some(site)) = (project_of(c), site_of(c)) {
        crate::restricted::allow_site(app, ctx, project, site.clone());
        app.notify(ctx, format!("{} may connect to {site} now", c.name));
        return;
    }
    let mut s = nex_fence::settings();
    let (Some(list), Some(site)) = (s.sites.get_mut(&c.key), site_of(c)) else {
        return;
    };
    if !list.contains(&site) {
        list.push(site.clone());
        crate::fence::keep(app, ctx, s);
    }
    app.notify(ctx, format!("{} may connect to {site} now", c.name));
}

/// Every frame.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if !app.connections.started {
        app.connections.started = true;
        let ctx = ctx.clone();
        nex_fence::on_refusal(move || ctx.request_repaint());
    }
    for c in nex_fence::refusals() {
        let of = &mut app.connections;
        if of.shown.insert((c.key.clone(), c.host.clone(), c.port)) {
            of.notices.push(c);
        }
    }
    notice(app, ctx);
    window(app, ctx);
}

/// The refusals are those of the process. A test with two apps in one says
/// whose they are.
#[cfg(all(test, unix))]
pub fn test_hand_over(from: &mut App, to: &mut App) {
    to.connections.notices.append(&mut from.connections.notices);
}

fn notice(app: &mut App, ctx: &egui::Context) {
    // (it may have been allowed meanwhile)
    app.connections.notices.retain(is_closed);
    let Some(c) = app.connections.notices.first().cloned() else {
        return;
    };
    let more = app.connections.notices.len() - 1;
    let id = egui::Id::unique("connection_notice");
    let mut open = !crate::os_window::escaped(ctx, id);
    let (mut yes, mut no, mut show) = (false, false, false);
    crate::tab_order::by_itself(ctx, id);
    egui::Window::new(format!("{} was not let out", c.name))
        .id(id)
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        // where it takes no click or key meant for the text
        .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -40.0))
        .show(ctx, |ui| {
            ui.set_max_width(crate::narrow::width(ui.ctx(), 420.0));
            let site = site_of(&c).unwrap_or_default();
            ui.label(format!(
                "{} tried to connect to {site}, which is not one of its sites.",
                c.name
            ));
            if more > 0 {
                ui.weak(format!("{more} more after this one"));
            }
            ui.add_space(8.0);
            crate::narrow::row(ui, |ui| {
                no = ui.button("Keep Blocked").clicked();
                yes = ui.button("Allow").clicked();
                show = ui.button(TITLE).clicked();
            });
        });
    if yes {
        allow(app, ctx, &c);
    }
    if show {
        app.connections.notices.clear();
        run(app, ctx);
    } else if yes || no || !open {
        app.connections.notices.remove(0);
    }
}

fn window(app: &mut App, ctx: &egui::Context) {
    if !app.connections.open {
        return;
    }
    let of = &mut app.connections;
    if of.read.is_none_or(|t| t.elapsed() > RECHECK) {
        of.read = Some(Instant::now());
        of.rows = rows(nex_fence::log(), of.each, &of.filter);
    }
    let settings = nex_fence::settings();
    let mut open = true;
    let (mut permit, mut clear, mut access) = (None, false, false);
    crate::os_window::simple(
        ctx,
        "program-connections",
        "Program Connections",
        760.0,
        &mut open,
        |ui| {
            ui.label("Where external agents, MCP servers and language servers connected to, and the code of projects in Restricted Mode. The log has the names of sites, not what was sent, and stays on this computer.");
            if !settings.log {
                ui.weak("The log is turned off in Program Access. Only programs that are limited to some sites are in it.");
            }
            ui.add_space(6.0);
            crate::narrow::row(ui, |ui| {
                let filter = egui::TextEdit::singleline(&mut of.filter)
                    .hint_text("Program or site")
                    .desired_width(crate::narrow::field(ui.ctx(), 220.0));
                let filter = ui.add(filter);
                crate::a11y::rename(&filter, "Show only this program or site");
                let each = ui.checkbox(&mut of.each, "Every connection");
                if filter.changed() || each.changed() {
                    of.read = None;
                    ui.ctx().request_repaint();
                }
                let mut buttons = |ui: &mut egui::Ui| {
                    clear = ui.button("Clear Log").clicked();
                    access = ui.button(crate::fence::TITLE).clicked();
                };
                if crate::narrow::phone(ui.ctx()) {
                    ui.end_row();
                    buttons(ui);
                } else {
                    let right = egui::Layout::right_to_left(egui::Align::Center);
                    ui.with_layout(right, buttons);
                }
            });
            ui.add_space(6.0);
            if of.rows.is_empty() {
                ui.weak(if of.filter.trim().is_empty() {
                    "No connections yet."
                } else {
                    "Nothing fits."
                });
            } else {
                table(ui, &of.rows, &mut permit);
            }
            ui.add_space(6.0);
            ui.weak("A program that may connect to any site can also do so in ways that are not listed. The system holds one that is limited to its sites.");
        },
    );
    of.open = open;
    if open {
        ctx.request_repaint_after(RECHECK);
    }
    if let Some(c) = permit {
        allow(app, ctx, &c);
    }
    if clear {
        app.connections.read = None;
        if let Err(e) = nex_fence::clear_log() {
            app.notify(ctx, format!("The log cannot be cleared: {e}"));
        }
    }
    if access {
        crate::fence::run(app, ctx);
    }
}

fn table(ui: &mut egui::Ui, rows: &[Row], permit: &mut Option<Connection>) {
    const COLUMNS: [(&str, f32); 6] = [
        ("Program", 150.0),
        ("Site", 230.0),
        ("Result", 120.0),
        ("Last", 85.0),
        ("Sent", 60.0),
        ("Received", 60.0),
    ];
    let height = ui.spacing().interact_size.y;
    let cell = |ui: &mut egui::Ui, width: f32, text: egui::RichText| {
        let size = egui::vec2(width, height);
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        ui.allocate_ui_with_layout(size, layout, |ui| {
            ui.set_min_width(width);
            ui.add(egui::Label::new(text).truncate())
        })
        .inner
    };
    crate::narrow::row(ui, |ui| {
        for (title, width) in COLUMNS {
            cell(ui, width, egui::RichText::new(title).strong());
        }
    });
    let red = ui.visuals().error_fg_color;
    egui::ScrollArea::vertical()
        .id_salt("connections")
        .max_height(360.0)
        .auto_shrink([false, true])
        .show_rows(ui, height, rows.len(), |ui, range| {
            for r in &rows[range] {
                let c = &r.last;
                crate::narrow::row(ui, |ui| {
                    let mut widths = COLUMNS.iter().map(|c| c.1);
                    let mut next =
                        |ui: &mut egui::Ui, text| cell(ui, widths.next().unwrap_or(60.0), text);
                    next(ui, (&c.name).into());
                    let site = match c.port {
                        443 => c.host.clone(),
                        p => format!("{}:{p}", c.host),
                    };
                    next(ui, site.into());
                    let times = match r.count {
                        1 => String::new(),
                        n => format!(", {n} times"),
                    };
                    match &c.outcome {
                        Outcome::Connected => next(ui, crate::said!("Connected{times}").into()),
                        Outcome::Refused => next(
                            ui,
                            egui::RichText::new(crate::said!("Blocked{times}")).color(red),
                        ),
                        Outcome::Failed(why) => {
                            next(ui, crate::said!("No answer{times}").into()).on_hover_text(why)
                        }
                    };
                    next(ui, crate::cloud::ago(c.time * 1000).into());
                    if is_closed(c) {
                        let button = ui.button("Allow");
                        let label = format!("Allow {} to connect to {}", c.name, c.host);
                        crate::a11y::rename(&button, &label);
                        if button.clicked() {
                            *permit = Some(c.clone());
                        }
                    } else if c.outcome == Outcome::Connected {
                        next(ui, size(r.sent).into());
                        next(ui, size(r.received).into());
                    }
                });
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to(host: &str, port: u16, outcome: Outcome) -> Connection {
        Connection {
            time: 1,
            key: "agents:a".into(),
            name: "Agent".into(),
            host: host.into(),
            port,
            outcome,
            traffic: Some((1, 2)),
        }
    }

    #[test]
    fn sites_of_connections() {
        let site = |h, p| site_of(&to(h, p, Outcome::Connected)).unwrap();
        assert_eq!(site("example.com", 443), "example.com");
        assert_eq!(site("example.com", 8080), "example.com:8080");
        assert_eq!(site("localhost", 80), "localhost:80");
        assert_eq!(site("2001:db8::1", 443), "[2001:db8::1]");
    }

    #[test]
    fn connections_to_a_site_are_one_row() {
        let all = vec![
            to("a.com", 443, Outcome::Connected),
            to("a.com", 443, Outcome::Refused),
            to("a.com", 443, Outcome::Connected),
            to("b.com", 443, Outcome::Failed("x".into())),
        ];
        let r = rows(all.clone(), false, "");
        assert_eq!(r.len(), 3);
        assert_eq!((r[0].count, r[0].sent, r[0].received), (2, 2, 4));
        assert_eq!(rows(all.clone(), true, "").len(), 4);
        assert_eq!(rows(all, false, " B.com").len(), 1);
    }
}
