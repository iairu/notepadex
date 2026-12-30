//! The low-level side of the debugger: the Memory and Disassembly panels,
//! and the menu of a value (pause when it changes, view its memory).
//!
//! Both panels show the program where it is paused and are read again at
//! each stop. The bytes that changed since the stop before are marked.

use super::*;
use crate::hex_view::Options;
use crate::roles::roles;
use crate::theme::Theme;
use egui::{pos2, vec2, Align2, Rect, Role, Sense, Ui, WidgetInfo};
use nex_ext_host::dap::{Access, DataTarget, Instruction, Memory};

const BYTES_PER_ROW: usize = 16;
/// Instructions kept in the list, at most.
const MAX_CODE: usize = 8000;

/// What the panels keep from session to session.
pub(super) struct Panes {
    pub memory_open: bool,
    pub code_open: bool,
    memory_input: String,
    /// What the Memory panel shows, also in the next session.
    memory_at: String,
    code_input: String,
    /// Bytes in a group: 1, 2, 4 or 8.
    group: usize,
    /// The lines of the source files the Disassembly quotes.
    sources: HashMap<PathBuf, Vec<String>>,
}

impl Default for Panes {
    fn default() -> Self {
        Panes {
            memory_open: false,
            code_open: false,
            memory_input: String::new(),
            memory_at: String::new(),
            code_input: String::new(),
            group: 1,
            sources: HashMap::new(),
        }
    }
}

/// The memory a session shows.
#[derive(Default)]
pub(super) struct RunMemory {
    /// The address or expression; empty for none.
    at: String,
    /// How far the first row is from it.
    offset: i64,
    shown: Option<Memory>,
    error: Option<String>,
    /// Read it again.
    stale: bool,
    /// Work the expression out again too.
    moved: bool,
    waiting: bool,
    /// The offset and the length last asked for.
    asked: Option<(i64, usize)>,
    /// The bytes at the stop before.
    before: HashMap<u64, u8>,
    selected: Option<u64>,
    /// The first digit typed for the selected byte.
    digit: Option<u8>,
    /// What is left of the wheel's movement, in rows.
    wheel: f32,
}

impl RunMemory {
    fn go(&mut self, at: String) {
        *self = RunMemory {
            at,
            stale: true,
            moved: true,
            waiting: self.waiting,
            ..Default::default()
        };
    }

    pub fn stopped(&mut self) {
        if let Some(m) = &self.shown {
            let bytes = m.bytes.iter().enumerate();
            self.before = bytes
                .filter_map(|(i, b)| Some((m.address.wrapping_add(i as u64), (*b)?)))
                .collect();
        }
        self.digit = None;
        self.frame_changed();
    }

    /// Another frame: an expression may be of something else there.
    pub fn frame_changed(&mut self) {
        self.stale = true;
        self.moved = true;
    }

    pub fn changed(&mut self) {
        self.stale = true;
    }

    pub fn read(&mut self, result: Result<Memory, String>) {
        self.waiting = false;
        match result {
            Ok(m) if m.at == self.at => {
                self.shown = Some(m);
                self.error = None;
            }
            // of the address before
            Ok(_) => {}
            Err(e) => {
                self.error = Some(e);
                self.shown = None;
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Part {
    /// Another place: the list begins anew.
    Around,
    Earlier,
    Later,
}

/// The machine code a session shows.
#[derive(Default)]
pub(super) struct RunCode {
    list: BTreeMap<u64, Instruction>,
    want: Option<(String, Part)>,
    waiting: Option<Part>,
    error: Option<String>,
    /// Scroll to this address.
    reveal: Option<u64>,
    /// The address of the program when the list last went there.
    followed: Option<u64>,
    /// Nothing more comes above, or below.
    first: bool,
    last: bool,
    /// The breakpoints on instructions, and whether they are set.
    breakpoints: BTreeMap<u64, Option<bool>>,
}

impl RunCode {
    pub fn stopped(&mut self) {
        self.followed = None;
    }

    pub fn has_breakpoints(&self) -> bool {
        !self.breakpoints.is_empty()
    }

    pub fn verified(&mut self, list: Vec<(u64, bool)>) {
        for (a, ok) in list {
            if let Some(b) = self.breakpoints.get_mut(&a) {
                *b = Some(ok);
            }
        }
    }

    pub fn read(&mut self, result: Result<(u64, Vec<Instruction>), String>) {
        let part = self.waiting.take().unwrap_or(Part::Around);
        match result {
            Ok((address, list)) => {
                if part == Part::Around {
                    self.list.clear();
                    (self.first, self.last) = (false, false);
                    self.reveal = Some(address);
                    self.error = None;
                }
                let had = self.list.len();
                // the place in view stays when rows come above it
                if part == Part::Earlier {
                    self.reveal = self.list.keys().next().copied();
                }
                self.list.extend(list.into_iter().map(|i| (i.address, i)));
                let more = self.list.len() > had;
                self.first |= part == Part::Earlier && !more;
                self.last |= part == Part::Later && !more;
            }
            Err(e) => match part {
                Part::Around => {
                    self.list.clear();
                    self.error = Some(e);
                }
                Part::Earlier => self.first = true,
                Part::Later => self.last = true,
            },
        }
    }
}

// ---- the menu of a value -----------------------------------------------------

/// Where a variable is, to make the expression that reads it.
#[derive(Clone, Default)]
pub(super) struct Place {
    /// The expression of the variable it is in; None in a scope.
    parent: Option<Option<String>>,
    /// The type of that variable.
    kind: String,
    registers: bool,
}

impl Place {
    pub fn scope(name: &str) -> Place {
        Place {
            registers: name.to_lowercase().contains("register"),
            ..Default::default()
        }
    }

    /// Inside a variable that `expression` reads.
    pub fn inside(&self, v: &Variable, expression: Option<String>) -> Place {
        Place {
            parent: Some(expression),
            kind: v.kind.clone().unwrap_or_default(),
            registers: self.registers,
        }
    }

    /// The expression that reads `v`, if it can be known. gdb gives none:
    /// it is made of the names, as gdb lists them.
    pub fn expression(&self, v: &Variable, gdb: bool) -> Option<String> {
        if let Some(e) = &v.evaluate_name {
            return Some(e.clone());
        }
        let name = v.name.as_str();
        if self.registers {
            return Some(format!("${}", name.trim_start_matches('$')));
        }
        let Some(parent) = &self.parent else {
            return Some(name.to_string());
        };
        let parent = parent.as_ref().filter(|_| gdb)?;
        Some(if name.starts_with('[') {
            format!("({parent}){name}")
        } else if !name.is_empty() && name.bytes().all(|b| b.is_ascii_digit()) {
            format!("({parent})[{name}]")
        } else if name == "value" && self.kind.ends_with('*') {
            format!("*({parent})")
        } else if name == "value" && self.kind.ends_with('&') {
            parent.clone()
        } else {
            format!("({parent}).{name}")
        })
    }
}

/// What the menu of a value can do; None for no menu.
pub(super) struct More {
    /// To pause when it changes.
    target: Option<DataTarget>,
    /// Its memory.
    memory: Option<String>,
}

impl More {
    pub fn of(run: &Run, container: Option<i64>, v: &Variable, place: &Place) -> Option<More> {
        let expression = place.expression(v, is_gdb(run));
        Self::with(run, container, v, expression, place.registers)
    }

    pub fn with(
        run: &Run,
        container: Option<i64>,
        v: &Variable,
        expression: Option<String>,
        register: bool,
    ) -> Option<More> {
        let caps = run.caps.filter(|_| run.stopped)?;
        if register && v.value.is_empty() {
            return None; // a group of registers
        }
        let known = expression.is_some() || !is_gdb(run);
        let target = (caps.data_breakpoints && !register && known).then(|| DataTarget {
            container,
            name: v.name.clone(),
            expression: expression.clone(),
        });
        let memory = expression.or(v.memory.clone()).filter(|_| caps.read_memory);
        (target.is_some() || memory.is_some()).then_some(More { target, memory })
    }
}

pub(super) fn is_gdb(run: &Run) -> bool {
    nex_ext_host::dap::is_gdb(&run.session.adapter_id)
}

pub(super) fn more_ui(ui: &mut Ui, more: More, acts: &mut Vec<Act>) {
    ui.menu_button(RichText::new("…").small(), |ui| {
        if let Some(target) = more.target {
            for (text, access) in [
                ("Pause When It Changes", Access::Write),
                ("Pause When It Is Read", Access::Read),
                ("Pause When It Is Read or Changed", Access::ReadWrite),
            ] {
                if ui.button(text).clicked() {
                    acts.push(Act::WatchData(target.clone(), access));
                    ui.close();
                }
            }
        }
        if let Some(at) = more.memory {
            if ui.button("View Memory").clicked() {
                acts.push(Act::ShowMemory(at));
                ui.close();
            }
        }
    })
    .response
    .on_hover_text("Pause when it changes, view its memory");
}

/// The breakpoints on values and instructions, for the Breakpoints list.
pub(super) fn breakpoints_ui(ui: &mut Ui, run: &Run, acts: &mut Vec<Act>) {
    for b in &run.data {
        ui.horizontal(|ui| {
            let dot = if b.verified { "●" } else { "○" };
            ui.colored_label(roles().breakpoint, dot);
            ui.label(RichText::new(&b.name).monospace());
            let what = match b.access {
                Access::Write => "when it changes",
                Access::Read => "when it is read",
                Access::ReadWrite => "when it is read or changed",
            };
            ui.label(RichText::new(what).small().weak());
            if let Some(m) = &b.message {
                ui.label(RichText::new(m).small().color(roles().bad));
            }
            let button = ui.add_enabled(run.stopped, egui::Button::new("✖").small());
            if button.on_hover_text("Remove").clicked() {
                acts.push(Act::UnwatchData(b.key));
            }
        });
    }
    for (a, ok) in &run.code.breakpoints {
        ui.horizontal(|ui| {
            let dot = if *ok == Some(false) { "○" } else { "●" };
            ui.colored_label(roles().breakpoint, dot);
            if ui.link(format!("{a:#x}")).clicked() {
                acts.push(Act::ShowCode(format!("{a:#x}")));
            }
            ui.label(RichText::new("instruction").small().weak());
            if ui.small_button("✖").on_hover_text("Remove").clicked() {
                acts.push(Act::ToggleInstruction(*a));
            }
        });
    }
}

// ---- what the menus and the panels do ----------------------------------------

/// Shows the memory at an address or an expression.
pub(super) fn show_memory(state: &mut State, at: String) {
    state.panes.memory_open = true;
    state.panes.memory_input.clone_from(&at);
    state.panes.memory_at.clone_from(&at);
    if let Some(run) = state.runs.get_mut(state.active) {
        run.memory.go(at);
    }
}

pub(super) fn show_code(state: &mut State, at: String) {
    state.panes.code_open = true;
    if let Some(run) = state.runs.get_mut(state.active) {
        // the program's own place does not take it back
        run.code.followed = run.pointer();
        let shown = nex_ext_host::dap::parse_address(&at);
        match shown.filter(|a| run.code.list.contains_key(a)) {
            Some(a) => run.code.reveal = Some(a),
            None => run.code.want = Some((at, Part::Around)),
        }
    }
}

pub(super) fn toggle_instruction(state: &mut State, address: u64) {
    if let Some(run) = state.runs.get_mut(state.active) {
        let list = &mut run.code.breakpoints;
        if list.remove(&address).is_none() {
            list.insert(address, None);
        }
        let list = list.keys().copied().collect();
        run.send(Command::InstructionBreakpoints(list));
    }
}

/// Why a panel has nothing to show, if so.
fn nothing(run: Option<&Run>, can: impl Fn(&Capabilities) -> bool, what: &str) -> Option<String> {
    match run.filter(|r| !r.ended) {
        None => Some("Start a session in the Debugger first.".into()),
        Some(r) if r.caps.is_some_and(|c| !can(&c)) => Some(format!(
            "The {} debug adapter cannot show {what}.",
            r.session.adapter_id
        )),
        Some(r) if !r.stopped => Some("Shown while the program is paused.".into()),
        _ => None,
    }
}

/// A field for an address; what was entered, once Enter was pressed.
fn address_field(ui: &mut Ui, text: &mut String, hint: &str) -> Option<String> {
    let r = ui.add(
        egui::TextEdit::singleline(text)
            .hint_text(hint)
            .font(egui::TextStyle::Monospace)
            .desired_width(230.0),
    );
    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let go = ui.button("Go").clicked();
    let at = text.trim();
    ((enter || go) && !at.is_empty()).then(|| at.to_string())
}

// ---- the Memory panel --------------------------------------------------------

pub(super) fn memory_ui(app: &mut App, ui: &mut Ui) {
    let theme = app.theme;
    let State {
        panes,
        runs,
        active,
        ..
    } = &mut app.debugger.state;
    let mut run = runs.get_mut(*active);
    ui.horizontal_wrapped(|ui| {
        let hint = "address or expression: 0x7ffe10, &x, $sp";
        if let Some(at) = address_field(ui, &mut panes.memory_input, hint) {
            panes.memory_at.clone_from(&at);
            if let Some(run) = &mut run {
                run.memory.go(at);
            }
        }
        egui::ComboBox::from_id_salt("dap_memory_group")
            .selected_text(format!("{}-bit", panes.group * 8))
            .width(70.0)
            .show_ui(ui, |ui| {
                for g in [1, 2, 4, 8] {
                    ui.selectable_value(&mut panes.group, g, format!("{}-bit", g * 8));
                }
            })
            .response
            .on_hover_text("The size of a number; larger ones are read as little-endian");
        if let Some(run) = &mut run {
            let page = run.memory.asked.map_or(256, |(_, n)| n as i64);
            if ui.button("▲").on_hover_text("Lower addresses").clicked() {
                run.memory.offset -= page;
            }
            if ui.button("▼").on_hover_text("Higher addresses").clicked() {
                run.memory.offset += page;
            }
        }
    });
    if let Some(why) = nothing(run.as_deref(), |c| c.read_memory, "memory") {
        ui.weak(why);
        return;
    }
    let Some(run) = run else {
        return;
    };
    if let Some(e) = &run.not_set {
        ui.colored_label(roles().bad, e);
    }
    if run.memory.at.is_empty() && !panes.memory_at.is_empty() {
        run.memory.go(panes.memory_at.clone());
    }
    if run.memory.at.is_empty() {
        ui.weak("Type an address or an expression above, or choose View Memory in the … menu of a variable.");
        return;
    }
    if let Some(e) = &run.memory.error {
        ui.colored_label(roles().bad, e);
    }
    let writes = run.caps.is_some_and(|c| c.write_memory);
    bytes_ui(ui, run, panes.group, writes, &theme);
}

fn bytes_ui(ui: &mut Ui, run: &mut Run, group: usize, writes: bool, theme: &Theme) {
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let (cw, rh) = ui.fonts_mut(|f| (f.glyph_width(&font, '0'), f.row_height(&font) + 2.0));
    let status = rh + 4.0;
    let rows = ((ui.available_height() - status) / rh)
        .floor()
        .clamp(4.0, 64.0) as usize;
    let size = vec2(ui.available_width(), rows as f32 * rh);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let id = ui.scope_id().with("dap_memory");
    let resp = ui.interact(rect, id, Sense::click());
    let mem = &mut run.memory;

    // the wheel
    if resp.contains_pointer() {
        mem.wheel -= ui.input(|i| i.smooth_scroll_delta().y) / rh;
        let whole = mem.wheel.trunc();
        mem.wheel -= whole;
        mem.offset += whole as i64 * BYTES_PER_ROW as i64;
    }

    let opts = Options {
        columns: BYTES_PER_ROW / group,
        group,
        ..Default::default()
    };
    let address_cols = 18;
    let hex_x = (address_cols + 1) as f32 * cw;
    let text_x = hex_x + (opts.hex_chars() + 1) as f32 * cw;
    let painter = ui.painter_at(rect);
    let mut write = None;
    if let Some(m) = &mem.shown {
        let byte = |a: u64| {
            let i = a.checked_sub(m.address)? as usize;
            m.bytes.get(i).copied().flatten()
        };
        // a click
        if resp.clicked() {
            ui.memory_mut(|x| x.request_focus(id));
            if let Some(p) = resp.interact_pointer_pos() {
                let at = p - rect.min;
                let row = (at.y / rh).max(0.0) as usize;
                let i = if at.x >= text_x {
                    (((at.x - text_x) / cw) as usize).min(BYTES_PER_ROW - 1)
                } else {
                    let col = ((at.x - hex_x) / cw).max(0.0) as usize;
                    opts.swap(opts.hit(col).0)
                };
                mem.selected = Some(m.address.wrapping_add((row * BYTES_PER_ROW + i) as u64));
                mem.digit = None;
            }
        }
        // the keys
        if ui.memory(|x| x.has_focus(id)) {
            let filter = egui::EventFilter {
                horizontal_arrows: true,
                vertical_arrows: true,
                ..Default::default()
            };
            ui.memory_mut(|x| x.set_focus_lock_filter(id, filter));
            let mut by = 0i64;
            for e in ui.input(|i| i.events.clone()) {
                match e {
                    egui::Event::Key {
                        key, pressed: true, ..
                    } => {
                        by += match key {
                            egui::Key::ArrowLeft => -1,
                            egui::Key::ArrowRight => 1,
                            egui::Key::ArrowUp => -(BYTES_PER_ROW as i64),
                            egui::Key::ArrowDown => BYTES_PER_ROW as i64,
                            egui::Key::PageUp => -((rows * BYTES_PER_ROW) as i64),
                            egui::Key::PageDown => (rows * BYTES_PER_ROW) as i64,
                            _ => 0,
                        }
                    }
                    egui::Event::Text(t) if writes && write.is_none() => {
                        let digit = t.chars().next().and_then(|c| c.to_digit(16));
                        let at = mem.selected.filter(|a| byte(*a).is_some());
                        if let (Some(d), Some(a)) = (digit, at) {
                            match mem.digit.take() {
                                None => mem.digit = Some(d as u8),
                                Some(high) => {
                                    write = Some((a, high << 4 | d as u8));
                                    by += 1;
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            if by != 0 {
                mem.digit = None;
                if let Some(a) = mem.selected {
                    let a = a.saturating_add_signed(by);
                    mem.selected = Some(a);
                    // the rows follow
                    let row = (a as i128 - m.address as i128).div_euclid(BYTES_PER_ROW as i128);
                    let last = rows as i128 - 1;
                    let move_by = row.min(0) + (row - last).max(0);
                    if mem.offset == m.offset {
                        mem.offset += move_by as i64 * BYTES_PER_ROW as i64;
                    }
                }
            }
        }
        // the rows
        for row in 0..rows {
            let start = m.address.wrapping_add((row * BYTES_PER_ROW) as u64);
            let y = rect.top() + row as f32 * rh;
            let put = |x: f32, text: String, colour: egui::Color32| {
                painter.text(
                    pos2(rect.left() + x, y),
                    Align2::LEFT_TOP,
                    text,
                    font.clone(),
                    colour,
                );
            };
            put(0.0, format!("{start:016x}"), theme.dim_text);
            let mut said = format!("{start:x}:");
            let mut chars = String::new();
            for i in 0..BYTES_PER_ROW {
                let a = start.wrapping_add(i as u64);
                let b = byte(a);
                let x = hex_x + opts.slot_col(opts.swap(i)) as f32 * cw;
                let tx = text_x + i as f32 * cw;
                let changed = b.is_some() && mem.before.get(&a).is_some_and(|o| Some(*o) != b);
                if mem.selected == Some(a) {
                    for (x, w) in [(x, 2.0), (tx, 1.0)] {
                        let min = pos2(rect.left() + x, y);
                        painter.rect_filled(
                            Rect::from_min_size(min, vec2(w * cw, rh)),
                            0.0,
                            theme.selection,
                        );
                    }
                }
                let digits = match (b, mem.digit) {
                    (_, Some(d)) if mem.selected == Some(a) => format!("{d:X}_"),
                    (Some(b), _) => format!("{b:02X}"),
                    (None, _) => "??".into(),
                };
                let c = match b {
                    Some(b @ 0x20..=0x7e) => b as char,
                    Some(_) => '.',
                    None => ' ',
                };
                let colour = match b {
                    _ if changed => roles().bad,
                    None => theme.disabled_text,
                    Some(0) => theme.dim_text,
                    _ => theme.text,
                };
                said.push(' ');
                said.push_str(&digits);
                chars.push(c);
                put(x, digits, colour);
                put(
                    tx,
                    c.to_string(),
                    if changed { roles().bad } else { theme.text },
                );
            }
            let line = Rect::from_min_size(pos2(rect.left(), y), vec2(rect.width(), rh));
            ui.interact(line, id.with(row), Sense::hover())
                .widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{said}  {chars}")));
        }
        // the numbers at the selected byte
        let text = match mem.selected {
            Some(a) => numbers(a, |i| byte(a.wrapping_add(i))),
            None if writes => {
                "Click a byte to select it, then type two hex digits to change it.".into()
            }
            None => "Click a byte to see it as a number.".into(),
        };
        ui.add(egui::Label::new(RichText::new(text).small()).truncate());
    }
    if let Some((a, b)) = write {
        run.not_set = None;
        run.send(Command::WriteMemory(a, vec![b]));
    }

    // read what is in view
    let mem = &mut run.memory;
    let want = (mem.offset, rows * BYTES_PER_ROW);
    if mem.waiting || !(mem.stale || mem.asked != Some(want)) {
        return;
    }
    let reference = mem.shown.as_ref().map(|m| m.reference.clone());
    let command = Command::Memory {
        at: mem.at.clone(),
        reference: reference.filter(|_| !mem.moved),
        offset: want.0,
        count: want.1,
    };
    mem.asked = Some(want);
    (mem.waiting, mem.stale, mem.moved) = (true, false, false);
    run.send(command);
}

/// The bytes from an address on as whole and floating point numbers.
fn numbers(address: u64, byte: impl Fn(u64) -> Option<u8>) -> String {
    let mut out = format!("{address:#x}");
    let bytes: Vec<u8> = (0..8).map_while(byte).collect();
    if let Some(b) = bytes.first() {
        out += &format!("   8-bit: {b} / {}", *b as i8);
    }
    if let Some(b) = bytes.first_chunk::<2>() {
        let n = u16::from_le_bytes(*b);
        out += &format!("   16-bit: {n} / {}", n as i16);
    }
    if let Some(b) = bytes.first_chunk::<4>() {
        let n = u32::from_le_bytes(*b);
        out += &format!("   32-bit: {n} / {}", n as i32);
        out += &crate::said!("   float: {:?}", f32::from_le_bytes(*b));
    }
    if let Some(b) = bytes.first_chunk::<8>() {
        let n = u64::from_le_bytes(*b);
        out += &format!("   64-bit: {n} / {}", n as i64);
        out += &crate::said!("   double: {:?}", f64::from_le_bytes(*b));
    }
    out
}

// ---- the Disassembly panel ---------------------------------------------------

/// A row of the list.
enum Row<'a> {
    Symbol(&'a str),
    Source(&'a Path, usize),
    Code(&'a Instruction),
}

fn rows(list: &BTreeMap<u64, Instruction>) -> Vec<Row<'_>> {
    let mut out = Vec::new();
    let mut at = None;
    for i in list.values() {
        if let Some(s) = &i.symbol {
            out.push(Row::Symbol(s));
        }
        if let Some(p) = &i.path {
            if at != Some((p, i.line)) {
                out.push(Row::Source(p, i.line));
                at = Some((p, i.line));
            }
        }
        out.push(Row::Code(i));
    }
    out
}

/// A line of a source file of this computer.
fn source_line(sources: &mut HashMap<PathBuf, Vec<String>>, path: &Path, line: usize) -> String {
    let lines = sources.entry(path.to_path_buf()).or_insert_with(|| {
        // a file elsewhere is not fetched for this
        if nex_core::there::locate(path).is_some() {
            return Vec::new();
        }
        let text = std::fs::read(path).unwrap_or_default();
        let text = String::from_utf8_lossy(&text);
        text.lines().map(|l| l.trim().to_string()).collect()
    });
    let text = lines.get(line.wrapping_sub(1));
    text.cloned().unwrap_or_default()
}

pub(super) fn code_ui(app: &mut App, ui: &mut Ui, acts: &mut Vec<Act>) {
    let theme = app.theme;
    let State {
        panes,
        runs,
        active,
        ..
    } = &mut app.debugger.state;
    let run = runs.get_mut(*active);
    let caps = run
        .as_ref()
        .filter(|r| r.stopped)
        .and_then(|r| r.caps)
        .unwrap_or_default();
    let stopped = run.as_ref().is_some_and(|r| r.stopped);
    ui.horizontal_wrapped(|ui| {
        let hint = "address or function: 0x401136, main";
        if let Some(at) = address_field(ui, &mut panes.code_input, hint) {
            acts.push(Act::ShowCode(at));
        }
        let here = ui.add_enabled(stopped, egui::Button::new("Current Instruction"));
        if here.on_hover_text("Where the program is paused").clicked() {
            acts.push(Act::FollowCode);
        }
        for (id, text, on) in [
            (CMD_CONTINUE, "Continue", stopped),
            (
                CMD_STEP_OVER_INSTRUCTION,
                "Step Over Instruction",
                caps.step_instructions,
            ),
            (
                CMD_STEP_INTO_INSTRUCTION,
                "Step Into Instruction",
                caps.step_instructions,
            ),
        ] {
            if ui.add_enabled(on, egui::Button::new(text)).clicked() {
                acts.push(Act::Run(id));
            }
        }
    });
    if let Some(why) = nothing(run.as_deref(), |c| c.disassemble, "machine code") {
        ui.weak(why);
        return;
    }
    let Some(run) = run else {
        return;
    };
    // the list goes where the program is
    let here = run.pointer();
    let code = &mut run.code;
    if here.is_some() && code.followed != here && code.waiting.is_none() {
        code.followed = here;
        if let Some(a) = here {
            if code.list.contains_key(&a) {
                code.reveal = Some(a);
            } else {
                code.want = Some((format!("{a:#x}"), Part::Around));
            }
        }
    }
    if let Some(e) = &code.error {
        ui.colored_label(roles().bad, e);
    } else if here.is_none() && code.list.is_empty() {
        ui.weak("The debug adapter does not say which instruction this is. Type an address above.");
    }
    list_ui(ui, code, here, &mut panes.sources, &caps, &theme, acts);

    if code.waiting.is_some() {
        return;
    }
    if let Some((at, part)) = code.want.take() {
        let (before, after) = match part {
            Part::Around => (60, 200),
            Part::Earlier => (200, 0),
            Part::Later => (0, 200),
        };
        if part == Part::Around {
            // the program may be another by now
            panes.sources.clear();
        }
        code.waiting = Some(part);
        run.send(Command::Disassemble { at, before, after });
    }
}

#[allow(clippy::too_many_arguments)]
fn list_ui(
    ui: &mut Ui,
    code: &mut RunCode,
    here: Option<u64>,
    sources: &mut HashMap<PathBuf, Vec<String>>,
    caps: &Capabilities,
    theme: &Theme,
    acts: &mut Vec<Act>,
) {
    let (Some(first), Some(last)) = (
        code.list.keys().next().copied(),
        code.list.keys().next_back().copied(),
    ) else {
        return;
    };
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let (cw, rh) = ui.fonts_mut(|f| (f.glyph_width(&font, '0'), f.row_height(&font) + 3.0));
    let room = code.list.len() < MAX_CODE && code.want.is_none() && code.waiting.is_none();
    let rows = rows(&code.list);
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut area = egui::ScrollArea::vertical()
        .id_salt("dap_code")
        .auto_shrink([false, false]);
    if let Some(a) = code.reveal.take() {
        let at = rows
            .iter()
            .position(|r| matches!(r, Row::Code(i) if i.address >= a));
        // a third of the way down
        let y = at.unwrap_or(0) as f32 * rh - ui.available_height() / 3.0;
        area = area.vertical_scroll_offset(y.max(0.0));
    }
    let total = rows.len();
    let shown = area.show_rows(ui, rh, total, |ui, range| {
        for row in &rows[range.clone()] {
            let (rect, resp) =
                ui.allocate_exact_size(vec2(ui.available_width(), rh), Sense::click());
            let painter = ui.painter_at(rect);
            let put = |x: f32, text: &str, colour: egui::Color32| {
                painter.text(
                    pos2(rect.left() + x, rect.top() + 1.0),
                    Align2::LEFT_TOP,
                    text,
                    font.clone(),
                    colour,
                );
            };
            let said = match row {
                Row::Symbol(s) => {
                    let text = format!("{s}:");
                    put(2.0 * cw, &text, theme.accent);
                    text
                }
                Row::Source(path, line) => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let text = format!("{name}:{line}  {}", source_line(sources, path, *line));
                    put(2.0 * cw, &text, theme.dim_text);
                    if resp.on_hover_text("Go to this line").clicked() {
                        acts.push(Act::Reveal(path.to_path_buf(), line.saturating_sub(1)));
                    }
                    ui.interact(
                        rect,
                        ui.scope_id().with((path, line, rect.top() as i32)),
                        Sense::hover(),
                    )
                    .widget_info(|| WidgetInfo::labeled(Role::Label, true, text.clone()));
                    continue;
                }
                Row::Code(i) => {
                    if here == Some(i.address) {
                        painter.rect_filled(rect, 0.0, roles().stopped);
                        put(cw * 1.5, "▸", theme.text);
                    }
                    let set = code.breakpoints.get(&i.address);
                    let centre = pos2(rect.left() + cw * 0.7, rect.center().y);
                    match set {
                        Some(Some(false)) => {
                            let line = egui::Stroke::new(1.0, roles().bad);
                            painter.circle_stroke(centre, 4.0, line);
                        }
                        Some(_) => {
                            painter.circle_filled(centre, 4.5, roles().breakpoint);
                        }
                        None => {}
                    }
                    put(4.0 * cw, &format!("{:016x}", i.address), theme.dim_text);
                    // 8 bytes: longer instructions are rare
                    let bytes = match i.bytes.get(..23).filter(|_| i.bytes.len() > 23) {
                        Some(b) => format!("{b}…"),
                        None => i.bytes.clone(),
                    };
                    put(22.0 * cw, &bytes, theme.dim_text);
                    let text = i.text.replace('\t', " ");
                    put(48.0 * cw, &text, theme.text);
                    if caps.instruction_breakpoints
                        && resp
                            .clone()
                            .on_hover_text("Click to set or remove a breakpoint")
                            .clicked()
                    {
                        acts.push(Act::ToggleInstruction(i.address));
                    }
                    let mark = if set.is_some() { "breakpoint, " } else { "" };
                    let now = if here == Some(i.address) {
                        "current, "
                    } else {
                        ""
                    };
                    format!("{now}{mark}{:x}  {bytes}  {text}", i.address)
                }
            };
            resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, said.clone()));
        }
        range
    });
    // more as an end comes into view
    let range = shown.inner;
    if room && range.start == 0 && !code.first {
        code.want = Some((format!("{first:#x}"), Part::Earlier));
    } else if room && range.end >= total && !code.last {
        code.want = Some((format!("{last:#x}"), Part::Later));
    }
}

/// Goes back to where the program is paused.
pub(super) fn follow_code(state: &mut State) {
    if let Some(run) = state.runs.get_mut(state.active) {
        run.code.followed = None;
    }
}
