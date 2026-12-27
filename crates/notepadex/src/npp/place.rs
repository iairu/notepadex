//! Where the windows of plugins are: their panels in NotepadEX's docks
//! (crate::dock) or floating in frames of their own, and what they put over
//! the editor.
//!
//! NotepadEX draws its whole window itself, so a window of a plugin covers
//! whatever is drawn below it, menus and dialogs included. Those are cut out
//! of it ([`Cut`]): they are seen, and clicked, through the hole.

use super::late::Once;
use super::panels;
use super::win::{self, call, from_wide, hinstance, wide, with_app, DockData, DWS_ADDINFO, HMENU};
use super::{link, wire};
use crate::app::App;
use crate::dock::Place;
use crate::panels::Panel as Docked;
use egui::Rect;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    ClientToScreen, CombineRgn, CreateRectRgn, DeleteObject, InvalidateRect, RedrawWindow,
    ScreenToClient, SetWindowRgn, RDW_ALLCHILDREN, RDW_ERASE, RDW_FRAME, RDW_INVALIDATE,
    RDW_NOCHILDREN, RDW_UPDATENOW, RGN_DIFF,
};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// The notifications of dockingResource.h, from the main window to a panel.
/// Those that say where it is have the container in the high word.
pub const DMN_CLOSE: u32 = 1051;
const DMN_DOCK: u32 = 1052;
const DMN_FLOAT: u32 = 1053;
const DMN_SWITCHIN: u32 = 1054;
const DMN_SWITCHOFF: u32 = 1055;

const PANEL_CLASS: &str = "NotepadEXPluginPanel";
const PANE_CLASS: &str = "NotepadEXPluginPane";

/// The entries that dock a floating panel, in its window's menu (Windows
/// keeps the low four bits for itself).
const DOCK_ENTRIES: [(usize, &str, Place); 4] = [
    (0x110, "Dock Left", Place::Left),
    (0x120, "Dock Right", Place::Right),
    (0x130, "Dock Top", Place::Top),
    (0x140, "Dock Bottom", Place::Bottom),
];

/// x, y, width, height in physical pixels.
type Area = [i32; 4];

/// Where a panel's window is.
#[derive(Clone, Copy, PartialEq, Debug)]
enum At {
    /// Closed.
    Closed,
    /// Open, behind another panel of its dock.
    Behind,
    /// In a dock.
    Docked(Area),
    Floating,
}

/// A plugin panel (`NPPM_DMMREGASDCKDLG`).
pub struct Panel {
    pub client: HWND,
    /// Its number for the docking manager.
    pub number: u16,
    pub name: String,
    pub module: String,
    /// The window it is docked in: a child of the main window. It takes the
    /// holes, which a window of another process may not.
    pane: HWND,
    /// The frame it floats in; null until it first does.
    frame: HWND,
    at: At,
    cut: Cut,
    /// Where the plugin keeps its name and its addition to the caption,
    /// read again for `NPPM_DMMUPDATEDISPINFO` as Notepad++ does.
    info: *const u16,
    /// The dock it goes back to from its frame.
    side: Place,
}

/// The holes in a window: what NotepadEX draws over it, in the window's
/// coordinates.
#[derive(Default, PartialEq, Clone, Debug)]
pub struct Cut {
    size: [i32; 2],
    holes: Vec<Area>,
}

impl Cut {
    fn new(area: Area, above: &[Area]) -> Cut {
        let [x, y, w, h] = area;
        let holes = above.iter().filter_map(|a| {
            let (left, top) = (a[0].max(x), a[1].max(y));
            let (right, bottom) = ((a[0] + a[2]).min(x + w), (a[1] + a[3]).min(y + h));
            (left < right && top < bottom).then_some([
                left - x,
                top - y,
                right - left,
                bottom - top,
            ])
        });
        Cut {
            holes: holes.collect(),
            size: [w, h],
        }
    }

    /// Whether a window with this cut has to be told of `new`.
    fn differs(&self, new: &Cut) -> bool {
        self != new && !(self.holes.is_empty() && new.holes.is_empty())
    }

    /// # Safety
    /// `hwnd` is a window.
    unsafe fn apply(&self, hwnd: HWND) {
        if self.holes.is_empty() {
            SetWindowRgn(hwnd, std::ptr::null_mut(), 1);
            return;
        }
        let region = CreateRectRgn(0, 0, self.size[0], self.size[1]);
        for [x, y, w, h] in &self.holes {
            let hole = CreateRectRgn(*x, *y, x + w, y + h);
            CombineRgn(region, region, hole, RGN_DIFF);
            DeleteObject(hole);
        }
        // the window has the region from now on
        SetWindowRgn(hwnd, region, 1);
    }
}

/// The windows of plugins over the editor, and the editors they are over.
#[derive(Default)]
pub struct Cover {
    /// Where each Scintilla window is, once its view was shown.
    views: [Option<Area>; 2],
    /// The other windows plugins made in the main window, with their holes.
    windows: Vec<(HWND, Cut)>,
}

impl Cover {
    /// Where view `view` is, while it is shown.
    pub fn place(&self, view: usize) -> Option<Area> {
        self.views[view]
    }
}

pub fn register_classes() {
    win::register_class(PANEL_CLASS, frame_proc);
    win::register_class(PANE_CLASS, pane_proc);
}

/// Whether `hwnd` is a window a panel is in.
fn is_pane(hwnd: HWND) -> bool {
    class_of(hwnd) == PANE_CLASS
}

fn class_of(hwnd: HWND) -> String {
    let mut name = [0u16; 64];
    // SAFETY: the buffer is as long as it says.
    let n = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32) };
    String::from_utf16_lossy(&name[..n.max(0) as usize])
}

/// Makes the only child of a frame or a pane as large as that. The panel of
/// a plugin in another process does so itself: this would wait for it.
unsafe fn fill(hwnd: HWND) {
    let child = GetWindow(hwnd, GW_CHILD);
    if !child.is_null() && !link::fit(child) {
        fit_here(child);
    }
}

/// Makes a panel as large as the window it is in, in the panel's process.
///
/// # Safety
/// `client` is a panel's window.
pub unsafe fn fit_here(client: HWND) {
    let mut r: RECT = std::mem::zeroed();
    if GetClientRect(GetParent(client), &mut r) != 0 {
        MoveWindow(client, 0, 0, r.right, r.bottom, 1);
    }
}

unsafe extern "system" fn pane_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_SIZE {
        crate::crash::always("plugin window", || fill(hwnd));
        return 0;
    }
    DefWindowProcW(hwnd, msg, w, l)
}

/// The window procedure of a floating panel's frame.
unsafe extern "system" fn frame_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    crate::crash::always("plugin window", || frame_message(hwnd, msg, w, l)).unwrap_or(0)
}

unsafe fn frame_message(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_SIZE => {
            fill(hwnd);
            remember_float(hwnd);
            0
        }
        WM_MOVE => {
            remember_float(hwnd);
            0
        }
        WM_CLOSE => {
            with_app(|app| {
                if let Some(n) = floating(app, hwnd) {
                    app.panels.close(Docked::Npp(n));
                }
            });
            redraw();
            0
        }
        // moved over a place to dock, that lights up; let go there, it
        // docks, as Notepad++'s frames do
        WM_MOVING => {
            let mut p: POINT = std::mem::zeroed();
            GetCursorPos(&mut p);
            with_app(|app| {
                let (Some(n), Some(ctx)) = (floating(app, hwnd), app.npp.ctx.clone()) else {
                    return;
                };
                let Some(npp) = app.npp.host.as_ref().map(|h| h.npp) else {
                    return;
                };
                ScreenToClient(npp, &mut p);
                let k = ctx.pixels_per_point();
                let p = egui::pos2(p.x as f32 / k, p.y as f32 / k);
                let key = Docked::Npp(n).key();
                app.panels.dock.window_over(&key, ctx.content_rect(), p);
            });
            redraw();
            1
        }
        WM_EXITSIZEMOVE => {
            with_app(|app| {
                if let Some(n) = floating(app, hwnd) {
                    app.panels.dock.window_dropped(&Docked::Npp(n).key());
                }
            });
            redraw();
            0
        }
        // a double click on the caption docks it where it was
        WM_NCLBUTTONDBLCLK if w as u32 == HTCAPTION => {
            dock_frame(hwnd, None);
            0
        }
        WM_SYSCOMMAND => match DOCK_ENTRIES.iter().find(|e| e.0 == w & 0xFFF0) {
            Some(e) => {
                dock_frame(hwnd, Some(e.2));
                0
            }
            None => DefWindowProcW(hwnd, msg, w, l),
        },
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

/// The number of the panel in floating frame `hwnd`.
fn floating(app: &App, hwnd: HWND) -> Option<u16> {
    let h = app.npp.host.as_ref()?;
    h.panels.iter().find(|p| p.frame == hwnd).map(|p| p.number)
}

fn dock_frame(hwnd: HWND, side: Option<Place>) {
    with_app(|app| {
        let host = app.npp.host.as_ref();
        let panel = host.and_then(|h| h.panels.iter().find(|p| p.frame == hwnd));
        if let Some((n, last)) = panel.map(|p| (p.number, p.side)) {
            let key = Docked::Npp(n).key();
            app.panels.dock.set_place(&key, side.unwrap_or(last));
        }
    });
    redraw();
}

/// Draws a frame of NotepadEX soon: Windows runs the messages while a
/// window is moved, and asks for this one among them.
fn redraw() {
    with_app(|app| {
        if let Some(h) = &app.npp.host {
            // SAFETY: the main window.
            unsafe { InvalidateRect(h.npp, std::ptr::null(), 0) };
        }
        if let Some(ctx) = &app.npp.ctx {
            ctx.request_repaint();
        }
    });
}

/// Keeps where floating panel frame `hwnd` is, for config.xml: it opens
/// there at the next launch. A minimized frame is not kept.
unsafe fn remember_float(hwnd: HWND) {
    if IsIconic(hwnd) != 0 || IsWindowVisible(hwnd) == 0 {
        return;
    }
    let mut r: RECT = std::mem::zeroed();
    if GetWindowRect(hwnd, &mut r) == 0 {
        return;
    }
    let rect = [r.left, r.top, r.right - r.left, r.bottom - r.top];
    with_app(|app| {
        let host = app.npp.host.as_ref();
        let panel = host.and_then(|h| h.panels.iter().find(|p| p.frame == hwnd));
        if let Some(name) = panel.map(|p| p.name.clone()) {
            app.npp.docking.floats.insert(name, rect);
        }
    });
}

/// Tells a panel what happened to it.
///
/// # Safety
/// `client` is a panel's window.
unsafe fn tell(npp: HWND, client: HWND, code: u32) {
    // the message points at memory, which its process must have
    match link::owner(client) {
        Some(pid) => {
            let q = wire::Writer::default().number(client as isize);
            let q = q.number(code as isize);
            link::note(pid, link::kind::DOCKED, q.0, Once::No);
        }
        None => tell_here(npp, client, code),
    }
}

/// The same, in the panel's own process. `npp` is what the plugin knows as
/// the main window: it looks at who tells it.
///
/// # Safety
/// `client` is a panel's window.
pub unsafe fn tell_here(npp: HWND, client: HWND, code: u32) {
    let mut nm = win::NotifyHeader {
        hwnd_from: npp,
        id_from: 0,
        code,
    };
    SendMessageW(client, WM_NOTIFY, 0, &mut nm as *mut _ as isize);
}

/// `NPPM_DMMREGASDCKDLG`: takes a plugin's panel. It is shown at once, as in
/// Notepad++: some plugins (CSV Lint, MarkdownPanel) do not ask for it after
/// this.
///
/// # Safety
/// The plugin gave its panel's data.
pub unsafe fn add(app: &mut App, data: &DockData) {
    let Some(h) = app.npp.host.as_mut() else {
        return;
    };
    let info = match data.mask & DWS_ADDINFO {
        0 => std::ptr::null(),
        _ => data.add_info,
    };
    if let Some(p) = h.panels.iter_mut().find(|p| p.client == data.client) {
        // told again what it is, by a plugin in a process of its own
        panels::set_info(p.number, &from_wide(info));
        return;
    }
    let name = from_wide(data.name);
    let module = from_wide(data.module_name);
    let place = panels::place_of(data.mask);
    let number = panels::intern(&module, &name, place, data.dlg_id, |n| {
        h.panels.iter().any(|p| p.number == n)
    });
    panels::set_info(number, &from_wide(info));
    let pane = win::window(
        PANE_CLASS,
        WS_CHILD | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
        h.npp,
    );
    ShowWindow(data.client, SW_HIDE);
    let style = GetWindowLongPtrW(data.client, GWL_STYLE);
    let top = (WS_POPUP | WS_CAPTION | WS_THICKFRAME) as isize;
    SetWindowLongPtrW(
        data.client,
        GWL_STYLE,
        (style & !top) | (WS_CHILD | WS_CLIPSIBLINGS) as isize,
    );
    SetParent(data.client, pane);
    // the size it will have docked, before it is first shown: plugins
    // measure their panel when they show it (ComparePlus' NavBar divides by
    // its height)
    let mut r: RECT = std::mem::zeroed();
    GetClientRect(h.npp, &mut r);
    let (w, height) = (r.right.max(400), r.bottom.max(300));
    let (pw, ph) = match place {
        Place::Top | Place::Bottom => (w, (height / 4).max(150)),
        Place::Float => (320, 480),
        _ => ((w / 5).max(200), height * 3 / 4),
    };
    MoveWindow(pane, 0, 0, pw, ph, 0);
    MoveWindow(data.client, 0, 0, pw, ph, 0);
    win::dialog_keys_for(data.client, true);
    h.panels.push(Panel {
        client: data.client,
        number,
        name,
        module,
        pane,
        frame: std::ptr::null_mut(),
        at: At::Closed,
        cut: Cut::default(),
        info,
        side: match place {
            Place::Float => Place::Left,
            p => p,
        },
    });
    show(app, data.client, true);
}

/// `NPPM_DMMSHOW` and `NPPM_DMMHIDE`.
pub fn show(app: &mut App, client: HWND, show: bool) {
    let host = app.npp.host.as_mut();
    let Some(p) = host.and_then(|h| h.panels.iter_mut().find(|p| p.client == client)) else {
        return;
    };
    let panel = Docked::Npp(p.number);
    if show {
        app.panels.show(panel);
        // seen by the plugin at once: it may look at it, or give it the
        // keyboard. The next frame puts it where it goes.
        // SAFETY: the panel's window, inside a hidden one.
        call(app, None, || unsafe { ShowWindow(client, SW_SHOWNA) });
        return;
    }
    // the plugin knows: it is not told that its panel is closed
    p.at = At::Closed;
    p.cut = Cut::default();
    let (pane, frame) = (p.pane, p.frame);
    app.panels.close(panel);
    // SAFETY: windows of the panel.
    unsafe {
        ShowWindow(client, SW_HIDE);
        ShowWindow(pane, SW_HIDE);
        if !frame.is_null() {
            ShowWindow(frame, SW_HIDE);
        }
    }
}

/// `NPPM_DMMUPDATEDISPINFO`: the plugin changed what the caption says.
///
/// # Safety
/// What the panel was registered with is still there, as Notepad++ expects.
pub unsafe fn update_info(app: &mut App, client: HWND) {
    let host = app.npp.host.as_ref();
    let Some(p) = host.and_then(|h| h.panels.iter().find(|p| p.client == client)) else {
        return;
    };
    // (a plugin in another process sends its text with NPPM_DMMREGASDCKDLG)
    if link::owner(client).is_none() {
        panels::set_info(p.number, &from_wide(p.info));
    }
    if !p.frame.is_null() {
        SetWindowTextW(p.frame, wide(&panels::caption(p.number)).as_ptr());
    }
}

/// The plugin of `module` is gone with its windows: so are its panels.
pub fn remove(app: &mut App, module: &str) {
    let Some(h) = app.npp.host.as_mut() else {
        return;
    };
    let (gone, stay) = std::mem::take(&mut h.panels)
        .into_iter()
        .partition(|p| p.module.eq_ignore_ascii_case(module));
    h.panels = stay;
    for p in gone {
        app.panels.close(Docked::Npp(p.number));
        // SAFETY: the host's windows around the panel.
        unsafe {
            DestroyWindow(p.pane);
            if !p.frame.is_null() {
                DestroyWindow(p.frame);
            }
        }
    }
}

/// Opens the panels that were open at the last exit, by the menu entries
/// that open them, as Notepad++ does.
pub fn reopen(app: &mut App) {
    let Some(value) = app.npp.docking.reopen.take() else {
        return;
    };
    if !crate::prefs::plugin_panels_kept(app) {
        return;
    }
    let ctx = app.npp.ctx.clone().unwrap_or_default();
    for (module, entry) in panels::parse_open(&value) {
        // some plugins open theirs themselves
        let open = app.panels.open.iter().any(|p| match p {
            Docked::Npp(n) => panels::def(*n)
                .is_some_and(|d| d.entry == entry && d.module.eq_ignore_ascii_case(&module)),
            _ => false,
        });
        let host = app.npp.host.as_ref().filter(|_| !open);
        if let Some(id) = host.and_then(|h| h.entry(&module, entry)) {
            win::run(app, &ctx, id);
        }
    }
}

/// A change to the windows of a panel.
enum Op {
    Hide(HWND),
    Dock {
        client: HWND,
        pane: HWND,
        frame: HWND,
        area: Area,
        /// It was not in a dock before.
        enter: bool,
    },
    Float {
        client: HWND,
        pane: HWND,
        frame: HWND,
    },
    /// Dragged by the caption it had in its dock.
    Move(HWND, [i32; 2]),
    Cut(HWND, Cut),
    Tell(HWND, u32),
}

/// Puts the windows of plugins where they go. `bodies` is the room of the
/// panels that were drawn in docks.
pub fn sync(app: &mut App, ctx: &egui::Context, bodies: Vec<(u16, Rect)>) {
    let Some(npp) = app.npp.host.as_ref().map(|h| h.npp) else {
        return;
    };
    let k = ctx.pixels_per_point();
    let area = |r: Rect| -> Area {
        let (x, y) = ((r.left() * k).round() as i32, (r.top() * k).round() as i32);
        let (right, bottom) = (
            (r.right() * k).round() as i32,
            (r.bottom() * k).round() as i32,
        );
        [x, y, (right - x).max(1), (bottom - y).max(1)]
    };
    let above: Vec<Area> = above(app, ctx).into_iter().map(area).collect();
    let dragged = app
        .panels
        .dock
        .dragged()
        .map(|(key, r)| (key.to_owned(), r));
    let open = std::mem::take(&mut app.panels.open);
    let mut ops: Vec<(u16, Op)> = Vec::new();
    let mut numbers = Vec::new();
    if let Some(h) = app.npp.host.as_mut() {
        for p in &mut h.panels {
            let n = p.number;
            let mut op = |op| ops.push((n, op));
            numbers.push((
                n,
                h.plugins.iter().find(|m| m.is(&p.module)).map(|m| m.index),
            ));
            let panel = Docked::Npp(n);
            let place = app.panels.dock.place(&panel.key(), panel.default_place());
            let body = bodies.iter().find(|b| b.0 == n).map(|b| area(b.1));
            let at = match (place, body) {
                _ if !open.contains(&panel) => At::Closed,
                (Place::Float, _) => At::Floating,
                (_, Some(area)) => At::Docked(area),
                _ => At::Behind,
            };
            let was = std::mem::replace(&mut p.at, at);
            let shown = |at| matches!(at, At::Docked(_) | At::Floating);
            match at {
                At::Closed | At::Behind => {
                    if was != at {
                        let frame = (was == At::Floating).then_some(p.frame);
                        op(Op::Hide(frame.unwrap_or(p.pane)));
                        p.cut = Cut::default();
                    }
                    if at == At::Closed && was != at {
                        op(Op::Hide(p.client));
                        op(Op::Tell(p.client, DMN_CLOSE));
                    } else if at == At::Behind && shown(was) {
                        op(Op::Tell(p.client, DMN_SWITCHOFF));
                    }
                }
                At::Docked(area) => {
                    p.side = place;
                    let enter = !matches!(was, At::Docked(_));
                    let cut = Cut::new(area, &above);
                    if was != at {
                        op(Op::Dock {
                            client: p.client,
                            pane: p.pane,
                            frame: p.frame,
                            area,
                            enter,
                        });
                    }
                    if p.cut.differs(&cut) {
                        op(Op::Cut(p.pane, cut.clone()));
                    }
                    p.cut = cut;
                    if matches!(was, At::Floating | At::Closed) {
                        let side = (place.index() as u32) << 16;
                        op(Op::Tell(p.client, DMN_DOCK | side));
                    }
                }
                At::Floating => {
                    if was != at {
                        if p.frame.is_null() {
                            p.frame = new_frame(npp, n, app.npp.docking.floats.get(&p.name));
                        }
                        op(Op::Float {
                            client: p.client,
                            pane: p.pane,
                            frame: p.frame,
                        });
                        // the first floating container of Notepad++
                        op(Op::Tell(p.client, DMN_FLOAT | 4 << 16));
                    }
                    if let Some((_, r)) = dragged.as_ref().filter(|d| d.0 == panel.key()) {
                        let [x, y, ..] = area(*r);
                        op(Op::Move(p.frame, [x, y]));
                    }
                }
            }
            if shown(at) && !shown(was) {
                op(Op::Tell(p.client, DMN_SWITCHIN));
            }
        }
    }
    app.panels.open = open;
    // those Zen Mode put away are open the next time too
    let all = [&app.panels.open[..], &app.zen.panels.open[..]].concat();
    app.npp.open_panels = panels::open_value(&all);
    // The windows are changed once the panels are no longer borrowed, with
    // the App reachable: a panel answers WM_SIZE by asking the editor
    // (ComparePlus divides by SCI_GETLINECOUNT, which must not be 0).
    for (n, op) in ops {
        let index = numbers.iter().find(|x| x.0 == n).and_then(|x| x.1);
        // SAFETY: the panels' windows, and the host's around them.
        call(app, index, || unsafe { apply(npp, op) });
    }
    covers(app, npp, &above);
    keyboard(app, ctx, npp);
    paint(app);
}

/// # Safety
/// The windows are a panel's.
unsafe fn apply(npp: HWND, op: Op) {
    match op {
        Op::Hide(w) => {
            // the keyboard does not stay in a window that is not seen
            let focus = GetFocus();
            if !focus.is_null() && (focus == w || IsChild(w, focus) != 0) {
                SetFocus(npp);
            }
            ShowWindow(w, SW_HIDE);
        }
        Op::Dock {
            client,
            pane,
            frame,
            area: [x, y, w, h],
            enter,
        } => {
            if GetParent(client) != pane {
                SetParent(client, pane);
            }
            // painted later: the panel in it may be another process's, which
            // painting now would wait for
            MoveWindow(pane, x, y, w, h, 0);
            let all = RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN;
            RedrawWindow(pane, std::ptr::null(), std::ptr::null_mut(), all);
            fill(pane);
            if enter {
                ShowWindow(client, SW_SHOWNA);
                ShowWindow(pane, SW_SHOWNA);
                if !frame.is_null() {
                    ShowWindow(frame, SW_HIDE);
                }
            }
        }
        Op::Float {
            client,
            pane,
            frame,
        } => {
            SetParent(client, frame);
            fill(frame);
            ShowWindow(client, SW_SHOWNA);
            ShowWindow(frame, SW_SHOWNA);
            ShowWindow(pane, SW_HIDE);
        }
        Op::Move(frame, [x, y]) => {
            let mut p = POINT { x, y };
            ClientToScreen(npp, &mut p);
            let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
            SetWindowPos(frame, std::ptr::null_mut(), p.x, p.y, 0, 0, flags);
        }
        Op::Cut(w, cut) => cut.apply(w),
        Op::Tell(client, code) => tell(npp, client, code),
    }
}

/// The frame panel `number` floats in, where the user left it last time.
fn new_frame(npp: HWND, number: u16, last: Option<&Area>) -> HWND {
    let class = wide(PANEL_CLASS);
    let title = wide(&panels::caption(number));
    let [x, y, w, h] = last
        .copied()
        .filter(|r| r[2] >= 80 && r[3] >= 60)
        .unwrap_or([CW_USEDEFAULT, CW_USEDEFAULT, 320, 480]);
    // SAFETY: a window of a class this program registered.
    unsafe {
        let frame = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            x,
            y,
            w,
            h,
            npp,
            std::ptr::null_mut(),
            hinstance(),
            std::ptr::null(),
        );
        let menu: HMENU = GetSystemMenu(frame, 0);
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        for (id, label, _) in DOCK_ENTRIES {
            AppendMenuW(menu, MF_STRING, id, wide(label).as_ptr());
        }
        frame
    }
}

/// What NotepadEX draws over its panels and the editor: menus, dialogs,
/// tooltips, and where a dragged panel would dock.
fn above(app: &App, ctx: &egui::Context) -> Vec<Rect> {
    let mut out: Vec<Rect> = ctx.memory(|m| {
        let layers = m.areas().visible_layer_ids();
        layers
            .into_iter()
            .filter(|l| l.order != egui::Order::Background)
            .filter_map(|l| m.area_rect(l.id))
            .filter(|r| r.is_positive())
            // with the line around it
            .map(|r| r.expand(1.0))
            .collect()
    });
    out.extend(app.panels.dock.shade());
    // in an order that stays, to see what changed
    out.sort_by(|a, b| {
        let key = |r: &Rect| [r.left(), r.top(), r.right(), r.bottom()];
        key(a)
            .partial_cmp(&key(b))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    out
}

/// Where a view's Scintilla window goes: over the text, as plugins expect
/// (ComparePlus' NavBar divides by its height). The window is shown while
/// its view is, but nothing of it is seen: its region is empty.
///
/// A plugin that shows something else in its place hides it, and moves its
/// own window with it.
pub fn place_views(app: &mut App, rects: [Option<Rect>; 2], k: f32) {
    let Some(h) = app.npp.host.as_mut() else {
        return;
    };
    let sci = h.sci;
    let mut places = Vec::new();
    let mut ops = Vec::new();
    for (view, r) in rects.iter().enumerate() {
        // a view not shown keeps the other's size, as Notepad++'s hidden
        // second view does
        let Some(size) = r.or(rects[0]).or(rects[1]) else {
            continue;
        };
        let at = [size.min.x, size.min.y, size.width(), size.height()].map(|v| (v * k) as i32);
        places.push(at);
        let was = std::mem::replace(&mut h.cover.views[view], r.map(|_| at));
        let shown = match (was, r) {
            (None, Some(_)) => Some(true),
            (Some(_), None) => Some(false),
            _ => None,
        };
        if was != h.cover.views[view] || h.cover.views[view].is_none() {
            ops.push((sci[view], at, shown));
        }
    }
    let npp = h.npp;
    // plugins that follow the editor ask where it is now
    call(app, None, || link::place(npp, &places));
    for (hwnd, [x, y, w, h], shown) in ops {
        let show = match shown {
            Some(true) => SWP_SHOWWINDOW,
            Some(false) => SWP_HIDEWINDOW,
            None => 0,
        };
        // SAFETY: a child window of the host.
        unsafe {
            let mut now: RECT = std::mem::zeroed();
            GetWindowRect(hwnd, &mut now);
            let mut corner = POINT { x, y };
            ClientToScreen(GetParent(hwnd), &mut corner);
            let same = (now.left, now.top) == (corner.x, corner.y)
                && (now.right - now.left, now.bottom - now.top) == (w, h);
            if same && show == 0 {
                continue;
            }
            let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW | show;
            // plugins that follow it ask where the editor is now
            call(app, None, || {
                SetWindowPos(hwnd, std::ptr::null_mut(), x, y, w, h, flags)
            });
        }
    }
}

/// Whether a plugin shows something else in place of view `view`.
pub fn is_replaced(app: &App, view: usize) -> bool {
    let Some(h) = app.npp.host.as_ref() else {
        return false;
    };
    // SAFETY: a window of the host.
    view < 2
        && h.cover.views[view].is_some()
        && unsafe { GetWindowLongPtrW(h.sci[view], GWL_STYLE) } as u32 & WS_VISIBLE == 0
}

/// The windows plugins made in the main window: menus and dialogs of
/// NotepadEX are over them.
fn covers(app: &mut App, npp: HWND, above: &[Area]) {
    let Some(h) = app.npp.host.as_mut() else {
        return;
    };
    let mut windows = Vec::new();
    let mut ops = Vec::new();
    // SAFETY: the main window and its children, of this thread.
    unsafe {
        let mut w = GetWindow(npp, GW_CHILD);
        while !w.is_null() {
            let ours = h.sci.contains(&w) || is_pane(w);
            if !ours && IsWindowVisible(w) != 0 {
                let mut r: RECT = std::mem::zeroed();
                GetWindowRect(w, &mut r);
                let mut p = POINT {
                    x: r.left,
                    y: r.top,
                };
                ScreenToClient(npp, &mut p);
                let area = [p.x, p.y, r.right - r.left, r.bottom - r.top];
                let cut = Cut::new(area, above);
                let known = h.cover.windows.iter().find(|c| c.0 == w);
                if known.map_or(!cut.holes.is_empty(), |k| k.1.differs(&cut)) {
                    ops.push((w, cut.clone()));
                }
                windows.push((w, cut));
            }
            w = GetWindow(w, GW_HWNDNEXT);
        }
    }
    h.cover.windows = windows;
    for (w, cut) in ops {
        // SAFETY: as above.
        call(app, None, || unsafe { cut.apply(w) });
    }
}

/// Windows asks for the painting of a child window only once the main window
/// needs none, which is never while something in it moves (an animation, a
/// log that grows): the windows of plugins paint with each frame.
fn paint(app: &mut App) {
    let Some(h) = app.npp.host.as_ref() else {
        return;
    };
    let covers = h.cover.windows.iter().map(|c| c.0);
    let panels = h.panels.iter().filter_map(|p| match p.at {
        At::Docked(_) => Some(p.pane),
        At::Floating => Some(p.frame),
        _ => None,
    });
    let windows: Vec<HWND> = panels.chain(covers).collect();
    for w in windows {
        // SAFETY: the main window's children and the panels' frames.
        call(app, None, || unsafe { paint_now(w) });
    }
}

/// Paints what is out of date in `hwnd` and the windows in it. One of a
/// plugin that runs separately is not waited for: it paints by itself.
///
/// # Safety
/// `hwnd` is a window.
unsafe fn paint_now(hwnd: HWND) {
    if IsWindowVisible(hwnd) == 0
        || GetWindowThreadProcessId(hwnd, std::ptr::null_mut()) != GetCurrentThreadId()
    {
        return;
    }
    let flags = RDW_UPDATENOW | RDW_NOCHILDREN;
    RedrawWindow(hwnd, std::ptr::null(), std::ptr::null_mut(), flags);
    let mut w = GetWindow(hwnd, GW_CHILD);
    while !w.is_null() {
        let next = GetWindow(w, GW_HWNDNEXT);
        paint_now(w);
        w = next;
    }
}

/// While a plugin shows something in place of the editor, that has the
/// keyboard when the editor would: what is typed is not for the text below.
fn keyboard(app: &mut App, ctx: &egui::Context, npp: HWND) {
    let i = app.active.min(app.tabs.len().saturating_sub(1));
    let view = app.tabs[i].split.is_sub() as usize;
    if !is_replaced(app, view) {
        return;
    }
    let editor = egui::Id::unique(("editor", app.tabs[i].id));
    let free = ctx.memory(|m| m.focused().is_none_or(|f| f == editor))
        && !ctx.input(|i| i.pointer.any_down())
        && !egui::Popup::is_any_open(ctx)
        && app.panels.dock.dragged().is_none();
    let Some(h) = app.npp.host.as_ref().filter(|_| free) else {
        return;
    };
    let Some([x, y, w, height]) = h.cover.views[view] else {
        return;
    };
    // A plugin that reads the keys of the editor it is in place of has them
    // there: HexEditor gives the keyboard to that window itself.
    let sci = h.sci[view];
    // SAFETY: windows of the host.
    let reads = unsafe { win::sci_subclassed(sci) };
    // the window over the middle of the view
    let (x, y) = (x + w / 2, y + height / 2);
    // SAFETY: the main window and its children, of this thread.
    unsafe {
        if GetFocus() != npp || GetForegroundWindow() != npp {
            return;
        }
        if reads {
            call(app, None, || SetFocus(sci));
            return;
        }
        for (w, _) in &h.cover.windows {
            let mut r: RECT = std::mem::zeroed();
            GetWindowRect(*w, &mut r);
            let mut p = POINT { x, y };
            ClientToScreen(npp, &mut p);
            if (r.left..r.right).contains(&p.x) && (r.top..r.bottom).contains(&p.y) {
                let w = *w;
                call(app, None, || SetFocus(w));
                return;
            }
        }
    }
}

/// Whether the keyboard is in a panel (and not in what is over the editor).
pub fn in_panel(npp: HWND, mut hwnd: HWND) -> bool {
    while !hwnd.is_null() && hwnd != npp {
        if is_pane(hwnd) || class_of(hwnd) == PANEL_CLASS {
            return true;
        }
        // SAFETY: a window of this thread or one a panel is in.
        hwnd = unsafe { GetParent(hwnd) };
    }
    false
}
