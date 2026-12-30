//! Dialogs on a screen that is narrower than they are, such as a phone held
//! upright that shows the web app.
//!
//! - A dialog drawn from a Notepad++ template has a fixed place for each of
//!   its controls. [`arrange`] gives them other places: what does not fit
//!   beside each other goes below each other, and fields get shorter.
//! - A window or message box of NotepadEX's own asks [`width`] how wide it
//!   can be, and its contents wrap.
//! - [`fit`] looks at what is left: a window that is still larger than the
//!   screen is drawn smaller as a whole, also one that View > Interface Zoom
//!   made too large.
//!
//! A dialog that has the room, or a window of its own, stays as it is.

use crate::dialog::{key, DialogState, DLU_X};
use egui::{vec2, Context, Rect, Vec2};
use nex_rc::{Control, ControlKind, Dialog};

/// Left free beside a window of the main window, both sides together.
const BESIDE: f32 = 12.0;
/// The same beside the contents: with the frame and its margins.
const BESIDE_CONTENTS: f32 = 46.0;

/// The width for a window's contents that are `wanted` wide: no more than
/// the screen has.
pub fn width(ctx: &Context, wanted: f32) -> f32 {
    if crate::os_window::native(ctx) && ctx.viewport_id() != egui::ViewportId::ROOT {
        return wanted;
    }
    wanted.min((ctx.content_rect().width() - BESIDE_CONTENTS).max(140.0))
}

/// Whether the program is on a screen as narrow as a phone's, and dialogs
/// are drawn inside it.
pub fn phone(ctx: &Context) -> bool {
    ctx.content_rect().width() < 640.0 && !crate::os_window::native(ctx)
}

/// The width of an input field that is `wanted` wide where there is room:
/// on a phone it leaves some for its name and a button.
pub fn field(ctx: &Context, wanted: f32) -> f32 {
    if phone(ctx) {
        wanted.min((ctx.content_rect().width() - 200.0).max(110.0))
    } else {
        wanted
    }
}

/// Controls beside each other, on a phone in as many lines as it takes.
pub fn row<R>(ui: &mut egui::Ui, controls: impl FnOnce(&mut egui::Ui) -> R) -> R {
    if phone(ui.ctx()) {
        ui.horizontal_wrapped(controls).inner
    } else {
        ui.horizontal(controls).inner
    }
}

/// A list that a grid holds: on a phone a long choice is cut off, instead
/// of making the list wider.
pub fn combo<'a>(ctx: &Context, combo: egui::ComboBox<'a>) -> egui::ComboBox<'a> {
    if phone(ctx) {
        combo.truncate()
    } else {
        combo
    }
}

/// A path in a grid: on a phone, cut off at the width of a field.
pub fn path(ui: &mut egui::Ui, text: String) {
    if phone(ui.ctx()) {
        let room = field(ui.ctx(), f32::INFINITY);
        ui.vertical(|ui| {
            ui.set_max_width(room);
            ui.add(egui::Label::new(&text).truncate())
                .on_hover_text(&text);
        });
    } else {
        ui.label(text);
    }
}

/// A faint line of text in a grid, which would make it as wide as the text:
/// on a phone it goes on in the next line.
pub fn weak(ui: &mut egui::Ui, text: impl Into<String> + AsRef<str>) {
    let text = egui::RichText::new(text).weak();
    if phone(ui.ctx()) {
        let room = field(ui.ctx(), f32::INFINITY);
        ui.vertical(|ui| {
            ui.set_max_width(room);
            ui.add(egui::Label::new(text).wrap());
        });
    } else {
        ui.label(text);
    }
}

/// Two parts of a window beside each other, or on a phone one below the
/// other.
pub fn beside<R>(ui: &mut egui::Ui, parts: impl FnOnce(&mut egui::Ui) -> R) -> R {
    if phone(ui.ctx()) {
        ui.vertical(parts).inner
    } else {
        ui.horizontal_top(parts).inner
    }
}

/// The size a window opens with, or may not go below.
pub fn size(ctx: &Context, wanted: impl Into<Vec2>) -> Vec2 {
    let wanted = wanted.into();
    let room = ctx.content_rect().height() - 80.0;
    vec2(width(ctx, wanted.x), wanted.y.min(room.max(120.0)))
}

/// The width a template dialog has to be arranged in, in dialog units, when
/// it is too wide for the main window as it is.
pub fn dialog_width(ctx: &Context, dlg: &Dialog) -> Option<i32> {
    let room = ctx.content_rect().width() - BESIDE;
    (crate::dialog::size_px(dlg).x > room).then(|| (room.max(160.0) / DLU_X) as i32)
}

/// The space at the edges of a dialog, and between two controls.
pub const EDGE: i32 = 6;
const GAP: i32 = 4;
/// Height of a closed combo box. The template says how tall its list is.
const COMBO_H: i32 = 13;
/// Height of a line of text.
const LINE_H: i32 = 9;

/// Marks a control that [`arrange`] found hidden: it has no place.
const HIDDEN: i32 = -1;

/// Whether [`arrange`] gave the control a place.
pub fn placed(c: &Control) -> bool {
    c.w != HIDDEN
}

#[derive(Clone, Debug)]
struct Item {
    /// Its place among the controls of the dialog.
    i: usize,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    /// The narrowest it can be on a line with others.
    least: i32,
    /// The width of its text, where it has one; its width otherwise.
    natural: i32,
    /// A field: as wide as there is room for.
    field: bool,
    /// Text that can go on in a second line.
    wraps: bool,
    /// How many lines its text has before any is wrapped.
    lines: i32,
    /// Text in the middle of its place.
    centred: bool,
    button: bool,
    group: bool,
    /// What a group box holds.
    inside: Vec<Item>,
}

impl Item {
    /// Where it ends as it is seen: a text may be shorter than its place.
    fn right(&self) -> i32 {
        if self.wraps && !self.centred && self.lines == 1 {
            self.x + self.w.min(self.natural)
        } else {
            self.x + self.w
        }
    }
    /// A button, or a check box without a name, which belongs to one.
    fn of_buttons(&self) -> bool {
        self.button || self.wraps && self.natural < 20
    }
    /// Whether the two are on one line in the template.
    fn beside(&self, o: &Item) -> bool {
        let mid = |i: &Item| i.y + i.h.min(COMBO_H) / 2;
        !self.group && !o.group && (mid(self) - mid(o)).abs() <= 6
    }
    fn bottom(&self) -> i32 {
        self.y + self.h
    }
    fn holds(&self, o: &Item) -> bool {
        let (x, y) = (o.x + o.w / 2, o.y + o.h / 2);
        (self.x..self.x + self.w).contains(&x)
            && (self.y..self.bottom()).contains(&y)
            && self.w * self.h > o.w * o.h
    }
}

/// `dlg` with its controls arranged in `width` dialog units, and as tall as
/// they need. Those that `visible` leaves out get no place ([`placed`]).
pub fn arrange(
    ctx: &Context,
    dlg: &Dialog,
    state: &DialogState,
    visible: &dyn Fn(&Control) -> bool,
    width: i32,
) -> Dialog {
    arrange_measured(dlg, state, visible, width, &|text| {
        let font = crate::dialog::font();
        ctx.fonts_mut(|f| {
            f.layout_no_wrap(text.to_string(), font, egui::Color32::BLACK)
                .size()
                .x
        })
    })
}

fn arrange_measured(
    dlg: &Dialog,
    state: &DialogState,
    visible: &dyn Fn(&Control) -> bool,
    width: i32,
    measure: &dyn Fn(&str) -> f32,
) -> Dialog {
    let mut out = dlg.clone();
    let mut items = Vec::new();
    for (i, c) in dlg.controls.iter().enumerate() {
        if visible(c) && crate::dialog::shown(state, c) {
            items.push(item(dlg, state, i, c, measure));
        } else {
            out.controls[i].w = HIDDEN;
        }
    }
    let top = items.iter().map(|i| i.y).min().unwrap_or(0).max(2);
    let mut items = nest(items);
    let bottom = place(&mut items, EDGE, top, width - 2 * EDGE);
    write(&items, &mut out);
    out.w = width;
    out.h = bottom + EDGE;
    out
}

/// The text of a control as it is shown.
fn text_of(dlg: &Dialog, state: &DialogState, c: &Control) -> String {
    let k = key(c);
    let own = match c.kind {
        ControlKind::Text | ControlKind::Icon => state.texts.get(&k),
        ControlKind::PushButton | ControlKind::DefPushButton => {
            state.texts.get(&format!("{k}#label"))
        }
        _ => None,
    };
    match own {
        Some(t) => t.clone(),
        None => nex_rc::strip_mnemonic(&crate::native_lang::control(&dlg.name, c.id, &c.text)),
    }
}

fn item(
    dlg: &Dialog,
    state: &DialogState,
    i: usize,
    c: &Control,
    measure: &dyn Fn(&str) -> f32,
) -> Item {
    let mut it = Item {
        i,
        x: c.x,
        y: c.y,
        w: c.w,
        h: c.h,
        least: c.w,
        natural: c.w,
        field: false,
        wraps: false,
        lines: 1,
        centred: false,
        button: false,
        group: c.kind == ControlKind::GroupBox,
        inside: Vec::new(),
    };
    let said = text_of(dlg, state, c);
    let text = |more: f32| {
        let w = measure(&said) + more;
        (w / DLU_X).ceil() as i32 + 1
    };
    match c.kind {
        ControlKind::Text | ControlKind::Icon => {
            it.natural = text(0.0);
            it.wraps = true;
            it.centred = c.has_style("SS_CENTER");
        }
        ControlKind::CheckBox | ControlKind::RadioButton => {
            it.natural = text(24.0);
            it.wraps = true;
        }
        ControlKind::PushButton | ControlKind::DefPushButton => {
            it.natural = text(14.0).min(c.w);
            it.button = true;
        }
        ControlKind::Edit | ControlKind::ComboBox => {
            it.field = true;
            it.natural = c.w;
            it.least = c.w.min(60);
            if c.kind == ControlKind::ComboBox {
                it.h = COMBO_H;
            }
        }
        ControlKind::ListBox => {
            it.field = true;
            it.least = c.w.min(100);
        }
        ControlKind::Custom => match c.class.to_ascii_lowercase().as_str() {
            "syslink" => it.natural = text(0.0),
            "colourpicker" => {}
            "msctls_trackbar32" => {
                it.field = true;
                it.least = c.w.min(60);
            }
            // lists, tabs and areas the program draws itself
            _ => {
                it.field = true;
                it.least = c.w.min(140);
            }
        },
        ControlKind::GroupBox | ControlKind::ScrollBar => {}
    }
    if !it.field && c.kind != ControlKind::GroupBox {
        it.least = it.natural;
    }
    it.lines = said.lines().count().max(1) as i32;
    it
}

/// Puts the controls inside group boxes into them, the innermost one.
fn nest(items: Vec<Item>) -> Vec<Item> {
    let (mut groups, rest): (Vec<Item>, Vec<Item>) = items.into_iter().partition(|i| i.group);
    // the smallest first: a group goes into the next one that holds it
    groups.sort_by_key(|g| g.w * g.h);
    let mut out = Vec::new();
    for it in rest {
        match groups.iter_mut().find(|g| g.holds(&it)) {
            Some(g) => g.inside.push(it),
            None => out.push(it),
        }
    }
    while !groups.is_empty() {
        let g = groups.remove(0);
        match groups.iter_mut().find(|o| o.holds(&g)) {
            Some(o) => o.inside.push(g),
            None => out.push(g),
        }
    }
    out
}

/// The left edge and the width of `items` in the template.
fn extent(items: &[Item]) -> (i32, i32) {
    let left = items.iter().map(|i| i.x).min().unwrap_or(0);
    let right = items.iter().map(Item::right).max().unwrap_or(0);
    (left, right - left)
}

/// Gives `items` places from `y0` down, in `room` units from `x0` on.
/// Returns where they end.
fn place(items: &mut [Item], x0: i32, y0: i32, room: i32) -> i32 {
    let (from, wide) = extent(items);
    if wide > room {
        if let Some((above, buttons)) = button_column(items) {
            // a column of buttons at the right: below what it is beside
            let (a, rest) = items.split_at_mut(above);
            let (b, below) = rest.split_at_mut(buttons);
            let y = place(a, x0, y0, room);
            let y = place_column(b, x0, y + GAP, room);
            if below.is_empty() {
                return y;
            }
            return place(below, x0, y + GAP, room);
        }
        if let Some(n) = gutter(items) {
            let (a, b) = items.split_at_mut(n);
            let y = place(a, x0, y0, room);
            return place(b, x0, y + GAP, room);
        }
    }
    items.sort_by_key(|i| (i.y, i.x));
    let mut y = y0;
    let mut rest = items;
    // where the row before ended, as the template has it
    let mut before: Option<i32> = None;
    while !rest.is_empty() {
        // a row: what is beside each other, or overlaps downwards
        let mut end = rest[0].bottom();
        let mut n = 1;
        while n < rest.len() && rest[n].y < end - 2 {
            end = end.max(rest[n].bottom());
            n += 1;
        }
        let (row, more) = std::mem::take(&mut rest).split_at_mut(n);
        rest = more;
        if let Some(before) = before {
            y += (row[0].y - before).clamp(2, 8);
        }
        before = Some(end);
        y = place_row(row, from, x0, y, room);
    }
    y
}

/// Finds a column of three or more buttons at the right of `items`, as the
/// Find dialog has. Sorts them: first what is beside the buttons, then the
/// buttons, then what is below. Returns how many the first two are.
fn button_column(items: &mut [Item]) -> Option<(usize, usize)> {
    let edge = items
        .iter()
        .filter(|i| i.button)
        .map(|i| i.x)
        .filter(|x| items.iter().filter(|i| i.button && i.x == *x).count() >= 3)
        .max()?;
    let is = |i: &Item| i.x >= edge && i.of_buttons();
    let bottom = items.iter().filter(|i| is(i)).map(Item::bottom).max()?;
    let class = |i: &Item| match is(i) {
        true => 1,
        false if i.y < bottom - 2 => 0,
        false => 2,
    };
    if items.iter().any(|i| class(i) == 0 && i.right() > edge + 2) {
        return None;
    }
    let above = items.iter().filter(|i| class(i) == 0).count();
    let buttons = items.iter().filter(|i| is(i)).count();
    items.sort_by_key(class);
    (above > 0).then_some((above, buttons))
}

/// Whether a field in one of two columns has its name, its button or its
/// unit in the other.
fn torn(a: &[Item], b: &[Item]) -> bool {
    a.iter().any(|l| {
        let last = !a.iter().any(|o| o.x > l.x && o.beside(l));
        let next = b.iter().filter(|r| r.beside(l)).min_by_key(|r| r.x);
        last && next.is_some_and(|r| {
            l.wraps && (r.field || r.button) && r.h <= 20 || l.field && l.h <= 20 && r.wraps
        })
    })
}

/// Finds two columns with a gap between them from top to bottom, each with
/// more than a control. Sorts `items` and returns how many are in the first.
fn gutter(items: &mut [Item]) -> Option<usize> {
    items.sort_by_key(|i| i.x);
    let groups = items.iter().all(|i| i.group);
    let least = if groups { 2 } else { 8 };
    let mut end = items.first()?.right();
    let mut found: Option<(usize, i32)> = None;
    for n in 1..items.len() {
        let gap = items[n].x - end;
        end = end.max(items[n].right());
        let (a, b) = items.split_at(n);
        if gap < least || !groups && (n < 2 || b.len() < 2) {
            continue;
        }
        if !torn(a, b) && found.is_none_or(|(_, g)| gap > g) {
            found = Some((n, gap));
        }
    }
    found.map(|(n, _)| n)
}

/// The same for a row of them; `from` is the left edge of all rows in the
/// template.
fn place_row(row: &mut [Item], from: i32, x0: i32, y: i32, room: i32) -> i32 {
    let top = row.iter().map(|i| i.y).min().unwrap_or(0);
    if let [one] = row {
        return place_one(one, from, x0, y, room);
    }
    let (left, wide) = extent(row);
    if wide <= room {
        // as it is, moved as far as it must be
        let dx = x0 + (left - from).min(room - wide) - left;
        for i in row.iter_mut() {
            i.w = i.right() - i.x;
            shift(i, dx, y - top);
        }
        return row.iter().map(Item::bottom).max().unwrap_or(y);
    }
    let one_line = row.iter().map(|i| i.y).max() < row.iter().map(Item::bottom).min();
    if one_line && row.iter().all(|i| !i.group && i.h <= 20) {
        return flow(row, from, x0, y, room);
    }
    // columns: cut where the gap between them is widest
    row.sort_by_key(|i| i.x);
    let mut end = row[0].right();
    let mut cut = None;
    for n in 1..row.len() {
        let gap = row[n].x - end;
        // (rather not between a field and its name)
        let gap = if torn(&row[..n], &row[n..]) {
            gap - 1000
        } else {
            gap
        };
        if row[n].x - end >= -2 && cut.is_none_or(|(_, g)| gap > g) {
            cut = Some((n, gap));
        }
        end = end.max(row[n].right());
    }
    if let Some((n, _)) = cut {
        let (a, b) = row.split_at_mut(n);
        let y = place_column(a, x0, y, room);
        return place_column(b, x0, y + GAP, room);
    }
    // they overlap: line by line
    row.sort_by_key(|i| (i.y, i.x));
    let mut rest = row;
    let mut y = y;
    while !rest.is_empty() {
        let mid = rest[0].y + rest[0].h.min(COMBO_H) / 2;
        let same = |i: &Item| !i.group && (i.y + i.h.min(COMBO_H) / 2 - mid).abs() <= 4;
        let n = rest.iter().take_while(|i| same(i)).count().max(1);
        let (line, more) = std::mem::take(&mut rest).split_at_mut(n);
        rest = more;
        y = match line {
            [one] => place_one(one, from, x0, y, room),
            line => flow(line, from, x0, y, room),
        } + 2;
    }
    y
}

/// A column that comes below the one it was beside. Buttons go beside each
/// other.
fn place_column(items: &mut [Item], x0: i32, y: i32, room: i32) -> i32 {
    if items.len() > 1 && items.iter().all(Item::of_buttons) {
        items.sort_by_key(|i| (i.y, i.x));
        let from = items[0].x;
        return flow_in_order(items, from, x0, y, room);
    }
    place(items, x0, y, room)
}

fn shift(i: &mut Item, dx: i32, dy: i32) {
    i.x += dx;
    i.y += dy;
    for c in &mut i.inside {
        shift(c, dx, dy);
    }
}

/// The lines that the text of `i` takes in `room`.
fn lines_in(i: &Item, room: i32) -> i32 {
    // words do not fill their lines to the end
    let one = if i.natural > room {
        (i.natural * 11 / 10 + room - 1) / room.max(1)
    } else {
        1
    };
    one * i.lines
}

fn place_one(i: &mut Item, from: i32, x0: i32, y: i32, room: i32) -> i32 {
    let indent = i.x - from;
    if i.group {
        let head = i.inside.iter().map(|c| c.y).min().unwrap_or(i.y) - i.y;
        let old = (i.y, i.h);
        (i.x, i.y, i.w) = (x0, y, room);
        if i.inside.is_empty() {
            return y + old.1;
        }
        let top = y + head.clamp(4, 18);
        i.h = place(&mut i.inside, x0 + EDGE, top, room - 2 * EDGE) + EDGE - y;
        return i.bottom();
    }
    i.y = y;
    if i.wraps {
        let indent = indent.clamp(0, 12);
        i.x = x0 + indent;
        let room = room - indent;
        if i.natural > room || i.lines > 1 {
            i.w = room;
            i.h = (lines_in(i, room) * LINE_H).max(LINE_H);
        } else if i.centred {
            (i.x, i.w) = (x0, room + indent);
        } else {
            // (a text that is set later may be longer)
            i.w = i.w.max(i.natural).min(room);
            i.h = i.h.min(COMBO_H);
        }
        return i.bottom();
    }
    i.w = i.w.min(room);
    i.x = x0 + indent.min(room - i.w).max(0);
    i.bottom()
}

/// Places a line of controls beside each other, in as many lines as it
/// takes.
fn flow(row: &mut [Item], from: i32, x0: i32, y: i32, room: i32) -> i32 {
    row.sort_by_key(|i| i.x);
    flow_in_order(row, from, x0, y, room)
}

fn flow_in_order(row: &mut [Item], from: i32, x0: i32, y: i32, room: i32) -> i32 {
    let indent = (row[0].x - from).clamp(0, 12);
    let (x0, room) = (x0 + indent, room - indent);
    let mut rest = row;
    let mut y = y;
    while !rest.is_empty() {
        let mut n = 1;
        let mut used = rest[0].least;
        while n < rest.len() {
            // a text stays with the field it names
            let named = rest[n].wraps && rest.get(n + 1).is_some_and(|f| f.field);
            let more = if named {
                rest[n].least + GAP + rest[n + 1].least
            } else {
                rest[n].least
            };
            let alone = named && more > room;
            if used + GAP + more > room && !(alone && used + GAP + rest[n].least <= room) {
                break;
            }
            used += GAP + rest[n].least;
            n += 1;
        }
        let (line, more) = std::mem::take(&mut rest).split_at_mut(n);
        rest = more;
        if let [one] = line {
            let x = one.x;
            y = place_one(one, x, x0, y, room) + 2;
            continue;
        }
        let mut free = room - used;
        let fields = line.iter().filter(|i| i.field).count() as i32;
        for i in line.iter_mut().filter(|i| !i.field) {
            let more = (i.w - i.least).min(if i.button { free } else { 0 }).max(0);
            i.w = i.least + more;
            free -= more;
        }
        let mut left = fields;
        for i in line.iter_mut().filter(|i| i.field) {
            let more = (i.w - i.least).min(free / left.max(1)).max(0);
            i.w = i.least + more;
            free -= more;
            left -= 1;
        }
        // one below the other in the template: at one height here
        let height = line.iter().map(|i| i.h).max().unwrap_or(0);
        let mut x = x0;
        for i in line.iter_mut() {
            (i.x, i.y) = (x, y + (height - i.h) / 2);
            x += i.w + GAP;
        }
        y += height + 2;
    }
    y - 2
}

fn write(items: &[Item], out: &mut Dialog) {
    for i in items {
        let c = &mut out.controls[i.i];
        (c.x, c.y, c.w) = (i.x, i.y, i.w);
        if c.kind != ControlKind::ComboBox {
            c.h = i.h;
        }
        write(&i.inside, out);
    }
}

/// Draws the windows inside the main window that are still larger than it
/// smaller, so that all of each can be seen. Call at the end of the frame.
pub fn fit(ctx: &Context) {
    let screen = ctx.content_rect();
    narrower(ctx, screen.width());
    // (a phone held sideways is wide, but low)
    if !crate::platform::IS_WEB && !phone(ctx) && ctx.zoom_factor() <= 1.0 {
        return;
    }
    let windows: Vec<(egui::LayerId, Rect)> = ctx.memory(|m| {
        let areas = m.areas();
        areas
            .visible_layer_ids()
            .into_iter()
            .filter(|l| l.order == egui::Order::Middle)
            .filter_map(|l| Some((l, m.area_rect(l.id)?)))
            .collect()
    });
    // a window that opens has its size only after a frame or two
    let id = egui::Id::unique("too-large-windows");
    let before: Vec<egui::LayerId> = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
    let mut large = Vec::new();
    for (layer, rect) in windows {
        let k = scale(rect.size(), screen.size());
        if k < 1.0 {
            large.push(layer);
            if !before.contains(&layer) {
                ctx.request_repaint();
                continue;
            }
        }
        let old = ctx.layer_transform_to_global(layer);
        if k < 1.0 {
            let to = egui::emath::TSTransform::from_scaling(k);
            let size = rect.size() * k;
            // where it is, but on the screen
            let min = rect.min.min(screen.max - size).max(screen.min);
            let to = egui::emath::TSTransform::from_translation(min - to * rect.min) * to;
            if old != Some(to) {
                ctx.set_transform_layer(layer, to);
                ctx.request_repaint();
            }
        } else if old.is_some_and(|o| o.scaling != 1.0) {
            ctx.set_transform_layer(layer, egui::emath::TSTransform::IDENTITY);
            ctx.request_repaint();
        }
    }
    if large != before {
        ctx.data_mut(|d| d.insert_temp(id, large));
    }
}

/// The room of a window that is drawn smaller, which is more than the
/// screen: without it, egui cuts the window off at the edge of the screen.
pub fn room(ctx: &Context, window: egui::Id) -> Option<Rect> {
    let layer = egui::LayerId::new(egui::Order::Middle, window);
    let k = ctx.layer_transform_to_global(layer)?.scaling;
    let rect = ctx.memory(|m| m.area_rect(window))?;
    let screen = ctx.content_rect();
    // (as large as the window is and no more, or it would grow into it)
    (k < 1.0).then(|| Rect::from_min_size(screen.min, screen.size().max(rect.size())))
}

/// The screen has become narrower, as when a phone is turned: windows that
/// are too wide now forget their size and place, which they would keep.
fn narrower(ctx: &Context, now: f32) {
    let id = egui::Id::unique("narrow-screen");
    let before = ctx.data_mut(|d| {
        let before = d.get_temp::<f32>(id);
        d.insert_temp(id, now);
        before
    });
    if before.is_none_or(|b| b <= now) || !phone(ctx) {
        return;
    }
    let too_wide = ctx.memory(|m| {
        m.areas()
            .visible_layer_ids()
            .into_iter()
            .filter_map(|l| m.area_rect(l.id))
            .any(|r| r.width() > now)
    });
    if too_wide {
        ctx.memory_mut(|m| m.reset_areas());
        ctx.request_repaint();
    }
}

/// How much smaller a window has to be drawn.
pub fn scale(window: Vec2, screen: Vec2) -> f32 {
    // (a window may stand out by the width of its frame)
    let k = |w: f32, s: f32| if w > s + 2.0 { s / w } else { 1.0 };
    k(window.x, screen.x).min(k(window.y, screen.y)).max(0.3)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(c: &Control) -> (i32, i32, i32, i32) {
        let h = if c.kind == ControlKind::ComboBox {
            COMBO_H
        } else {
            c.h
        };
        (c.x, c.y, c.x + c.w, c.y + h)
    }

    /// By how much two controls are over each other.
    fn overlap(a: &Control, b: &Control) -> i32 {
        let (a, b) = (rect(a), rect(b));
        (a.2.min(b.2) - a.0.max(b.0)).min(a.3.min(b.3) - a.1.max(b.1))
    }

    /// Not even a tiny screen, or the long texts of a translation, end the
    /// program.
    #[test]
    fn no_room_at_all() {
        let state = DialogState::default();
        for dlg in &crate::resources::npp().resources.dialogs {
            for width in [1, 60, 133, 180, 252] {
                for letter in [0.0, 5.6, 15.0] {
                    let measure = |t: &str| t.chars().count() as f32 * letter;
                    arrange_measured(dlg, &state, &|_| true, width, &measure);
                }
            }
        }
    }

    /// Every Notepad++ dialog and every page of Preferences, as wide as
    /// phones are: all controls are inside, and none is moved over another.
    #[test]
    fn every_template_fits() {
        assert!(crate::resources::npp().resources.dialogs.len() > 50);
        let measure = |t: &str| {
            let n = t.lines().map(|l| l.chars().count()).max().unwrap_or(0);
            n as f32 * 5.6
        };
        let state = DialogState::default();
        let mut wrong = Vec::new();
        for dlg in &crate::resources::npp().resources.dialogs {
            for width in [200, 230, 252, 300] {
                if dlg.w <= width {
                    continue;
                }
                let d = arrange_measured(dlg, &state, &|_| true, width, &measure);
                let of = |dlg: &Dialog, i: usize| format!("{:?}", rect(&dlg.controls[i]));
                let all: Vec<usize> = (0..d.controls.len())
                    .filter(|i| placed(&d.controls[*i]))
                    .collect();
                for &i in &all {
                    let r = rect(&d.controls[i]);
                    if r.0 < 0 || r.1 < 0 || r.2 > d.w || r.3 > d.h {
                        let name = key(&d.controls[i]);
                        wrong.push(format!("{} {width}: {name} {r:?} is outside", dlg.name));
                    }
                }
                for (n, &i) in all.iter().enumerate() {
                    for &j in &all[n + 1..] {
                        let (a, b) = (&d.controls[i], &d.controls[j]);
                        let boxes = [a, b].iter().any(|c| c.kind == ControlKind::GroupBox);
                        let was = overlap(&dlg.controls[i], &dlg.controls[j]);
                        if !boxes && overlap(a, b) > 1 && overlap(a, b) > was {
                            wrong.push(format!(
                                "{} {width}: {} {} is over {} {}",
                                dlg.name,
                                key(a),
                                of(&d, i),
                                key(b),
                                of(&d, j)
                            ));
                        }
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}\n{}", wrong.len(), wrong.join("\n"));
    }

    #[test]
    fn a_window_is_made_smaller_only_when_it_must() {
        let phone = vec2(390.0, 844.0);
        assert_eq!(scale(vec2(380.0, 800.0), phone), 1.0);
        assert_eq!(scale(vec2(780.0, 800.0), phone), 0.5);
        assert_eq!(scale(vec2(300.0, 1688.0), phone), 0.5);
    }
}
