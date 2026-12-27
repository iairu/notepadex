//! The Windows side of Notepad++ plugins: loading the DLLs, the window
//! handles they talk to, the Plugins menu, notifications, and the way from
//! a window procedure back to the [`App`].
//!
//! Plugins send messages synchronously, from inside a call NotepadEX made
//! into them (a menu command, a notification) or from their own windows
//! between two frames. In the first case the App is borrowed by the frame
//! that made the call: [`call`] hands it on for the duration of the call.
//! In the second case eframe is not running the App, and the App's box
//! (registered by [`register`]) is used. Anything else (a message while the
//! frame runs a native file dialog, say) gets no answer.

use super::msgs::*;
use super::wire::{Reader, Writer};
use super::{
    guard, ink, ink_window, limit, link, menubar, own, own_window, place, wire, NppPlugins,
    ID_DYNAMIC, ID_DYNAMIC_LAST, ID_FIRST, ID_LAST,
};
use crate::app::App;
use crate::scroll_menu::UiExt as _;
use std::cell::Cell;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{CreateRectRgn, InvalidateRect, SetWindowRgn};
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
};
use windows_sys::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_BAR_CLASSES, ICC_COOL_CLASSES, ICC_USEREX_CLASSES, ICC_WIN95_CLASSES,
    INITCOMMONCONTROLSEX,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[allow(clippy::upper_case_acronyms)]
pub type HMENU = *mut c_void;

// ----- the plugin interface (PluginInterface.h) --------------------------

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NppData {
    pub npp: HWND,
    pub sci_main: HWND,
    pub sci_second: HWND,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ShortcutKey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: u8,
}

pub const MENU_ITEM_SIZE: usize = 64;

#[repr(C)]
pub struct FuncItem {
    pub name: [u16; MENU_ITEM_SIZE],
    pub func: Option<unsafe extern "C" fn()>,
    pub cmd_id: i32,
    pub init_check: bool,
    pub shortcut: *mut ShortcutKey,
}

#[repr(C)]
pub struct NotifyHeader {
    pub hwnd_from: *mut c_void,
    pub id_from: usize,
    pub code: u32,
}

/// `SCNotification` of Scintilla.h.
#[repr(C)]
pub struct ScNotification {
    pub nmhdr: NotifyHeader,
    pub position: isize,
    pub ch: i32,
    pub modifiers: i32,
    pub modification_type: i32,
    pub text: *const u8,
    pub length: isize,
    pub lines_added: isize,
    pub message: i32,
    pub w_param: usize,
    pub l_param: isize,
    pub line: isize,
    pub fold_level_now: i32,
    pub fold_level_prev: i32,
    pub margin: i32,
    pub list_type: i32,
    pub x: i32,
    pub y: i32,
    pub token: i32,
    pub annotation_lines_added: isize,
    pub updated: i32,
    pub list_completion_method: i32,
    pub character_source: i32,
}

impl ScNotification {
    pub fn new(from: HWND, id: usize, code: u32) -> ScNotification {
        // SAFETY: every field is an integer or a pointer, for which zero is
        // a valid value.
        let mut n: ScNotification = unsafe { std::mem::zeroed() };
        n.nmhdr = NotifyHeader {
            hwnd_from: from,
            id_from: id,
            code,
        };
        n
    }
}

/// `DockedWidgetData` (tTbData) of Docking.h.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DockData {
    pub client: HWND,
    pub name: *const u16,
    pub dlg_id: i32,
    pub mask: u32,
    pub icon_tab: *mut c_void,
    pub add_info: *const u16,
    pub rc_float: RECT,
    pub prev_cont: i32,
    pub module_name: *const u16,
}

/// `CommunicationInfo` of NPPM_MSGTOPLUGIN.
#[repr(C)]
pub struct CommunicationInfo {
    pub internal_msg: i32,
    pub src_module_name: *const u16,
    pub info: *mut c_void,
}

type SetInfo = unsafe extern "C" fn(NppData);
type GetName = unsafe extern "C" fn() -> *const u16;
type GetFuncsArray = unsafe extern "C" fn(*mut i32) -> *mut FuncItem;
type BeNotified = unsafe extern "C" fn(*mut ScNotification);
type MessageProc = unsafe extern "C" fn(u32, WPARAM, LPARAM) -> LRESULT;
type IsUnicode = unsafe extern "C" fn() -> i32;

// ----- a loaded plugin -----------------------------------------------------

/// A plugin DLL in this process.
pub struct Loaded {
    /// What getName says.
    pub name: String,
    pub be_notified: BeNotified,
    pub message_proc: MessageProc,
    funcs: *mut FuncItem,
    count: usize,
}

/// A menu entry of a plugin.
#[derive(Clone, Debug)]
pub struct Item {
    pub name: String,
    /// False for a separator.
    pub command: bool,
    pub checked: bool,
    pub shortcut: Option<ShortcutKey>,
}

impl Loaded {
    /// Loads one plugin DLL, as `PluginsManager::loadPluginFromPath` does.
    pub fn new(data: NppData, path: &Path) -> Result<Loaded, String> {
        let bytes = std::fs::read(path).unwrap_or_default();
        if !is_x64(&bytes) {
            return Err("Cannot load 32-bit plugin.".into());
        }
        if ink::may_paint(&bytes) {
            ink_window::expect();
        }
        drop(bytes);
        // it may load others from there by their names
        if let Some(folder) = path.parent() {
            nex_foreign::also_from(folder);
        }
        let wpath = wide(&path.to_string_lossy());
        // SAFETY: loading and calling into the plugin is what this is for;
        // the exports are checked for before they are called.
        unsafe {
            let lib = LoadLibraryExW(
                wpath.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
            );
            if lib.is_null() {
                return Err(format!(
                    "Load Library has failed ({})",
                    std::io::Error::last_os_error()
                ));
            }
            let get = |name: &str| {
                let n = std::ffi::CString::new(name).unwrap_or_default();
                GetProcAddress(lib, n.as_ptr() as *const u8)
            };
            let is_unicode: Option<IsUnicode> = get("isUnicode").map(|f| std::mem::transmute(f));
            if !is_unicode.is_some_and(|f| f() != 0) {
                return Err(
                    "This ANSI plugin is not compatible with your Unicode Notepad++.".into(),
                );
            }
            let set_info: SetInfo =
                std::mem::transmute(get("setInfo").ok_or("Missing \"setInfo\" function")?);
            let get_name: GetName =
                std::mem::transmute(get("getName").ok_or("Missing \"getName\" function")?);
            let be_notified: BeNotified =
                std::mem::transmute(get("beNotified").ok_or("Missing \"beNotified\" function")?);
            let message_proc: MessageProc =
                std::mem::transmute(get("messageProc").ok_or("Missing \"messageProc\" function")?);
            let get_funcs: GetFuncsArray = std::mem::transmute(
                get("getFuncsArray").ok_or("Missing \"getFuncsArray\" function")?,
            );
            let name = from_wide(get_name());
            set_info(data);
            let mut count = 0i32;
            let funcs = get_funcs(&mut count);
            if funcs.is_null() || count <= 0 {
                return Err(
                    "Missing \"FuncItems\" array, or the nb of Function Item is not set correctly"
                        .into(),
                );
            }
            Ok(Loaded {
                name,
                be_notified,
                message_proc,
                funcs,
                count: count as usize,
            })
        }
    }

    fn funcs(&self) -> &[FuncItem] {
        // SAFETY: getFuncsArray gave `count` items that live as long as the
        // DLL does (it is never unloaded).
        unsafe { std::slice::from_raw_parts(self.funcs, self.count) }
    }

    pub fn items(&self) -> Vec<Item> {
        self.funcs()
            .iter()
            .map(|f| Item {
                name: item_name(&f.name),
                command: f.func.is_some(),
                checked: f.init_check,
                // SAFETY: null, or a shortcut the plugin keeps.
                shortcut: unsafe { f.shortcut.as_ref() }.copied(),
            })
            .collect()
    }

    /// Tells the plugin the commands of its entries, from `first` on.
    pub fn set_ids(&mut self, first: i32) {
        // SAFETY: as in `funcs`.
        let funcs = unsafe { std::slice::from_raw_parts_mut(self.funcs, self.count) };
        for (f, id) in funcs.iter_mut().zip(first..=ID_LAST) {
            f.cmd_id = id;
        }
    }

    pub fn command(&self, entry: usize) -> Option<unsafe extern "C" fn()> {
        self.funcs().get(entry)?.func
    }
}

/// Where a plugin runs.
enum Body {
    /// In NotepadEX.
    Inside(Loaded),
    /// In a process of its own, by its id.
    Apart(u32),
}

pub struct Plugin {
    /// "NppJSONViewer.dll".
    pub module: String,
    /// Its number for [`guard`].
    pub index: usize,
    /// What getName says: the name of its submenu.
    pub name: String,
    pub path: PathBuf,
    body: Body,
    items: Vec<Item>,
    /// Its submenu in the Plugins menu.
    pub menu: HMENU,
}

/// A plugin as notifications and messages reach it.
#[derive(Clone, Copy)]
enum Target {
    Inside(usize, BeNotified, MessageProc),
    Apart(u32),
}

impl Plugin {
    pub fn is(&self, module: &str) -> bool {
        self.module.eq_ignore_ascii_case(module)
    }

    fn target(&self) -> Target {
        match &self.body {
            Body::Inside(l) => Target::Inside(self.index, l.be_notified, l.message_proc),
            Body::Apart(pid) => Target::Apart(*pid),
        }
    }
}

/// Docking.h: the caption has more than the name.
pub const DWS_ADDINFO: u32 = 0x4;

/// A toolbar button a plugin added (`NPPM_ADDTOOLBARICON_FORDARKMODE`).
#[allow(dead_code)]
pub struct ToolbarIcon {
    pub cmd: i32,
    pub bitmap: *mut c_void,
    pub icon: *mut c_void,
    pub icon_dark: *mut c_void,
    /// The light and the dark picture, of a plugin in another process: its
    /// handles are of no use here.
    pub images: [Option<egui::ColorImage>; 2],
}

/// The plugins and the windows they see.
pub struct Host {
    pub npp: HWND,
    pub sci: [HWND; 2],
    pub plugins: Vec<Plugin>,
    /// The Plugins menu: a submenu per plugin.
    pub plugins_menu: HMENU,
    /// Notepad++'s menu bar (see [`menubar`]).
    pub main_menu: HMENU,
    /// Command id to (plugin, entry).
    pub commands: Vec<(i32, usize, usize)>,
    pub next_dynamic: i32,
    pub next_marker: i32,
    pub next_indicator: i32,
    /// DLLs that would not load, and why.
    pub failures: Vec<(PathBuf, String)>,
    pub panels: Vec<place::Panel>,
    pub toolbar: Vec<ToolbarIcon>,
    /// `NPPM_MODELESSDIALOG`.
    pub modeless: Vec<HWND>,
    /// What plugins put over the editor.
    pub cover: place::Cover,
    pub menu_bar: menubar::MenuBar,
}

// ----- the App from a window procedure ---------------------------------------

thread_local! {
    /// The App, boxed by eframe: it stays where it is until the window
    /// closes.
    static BOXED: Cell<*mut App> = const { Cell::new(std::ptr::null_mut()) };
    /// eframe is running the App (a frame).
    static IN_UI: Cell<bool> = const { Cell::new(false) };
    /// A message is being answered from `BOXED`.
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
    /// The App while NotepadEX is calling into a plugin.
    static CALLING: Cell<*mut App> = const { Cell::new(std::ptr::null_mut()) };
}

/// The App, once eframe boxed it.
pub fn register(app: *mut App) {
    BOXED.with(|b| b.set(app));
}

/// The App is gone (or going): messages get no answer from now on.
pub fn unregister() {
    BOXED.with(|b| b.set(std::ptr::null_mut()));
}

/// eframe runs the App from `begin` to `end`.
pub fn ui_begin() {
    IN_UI.with(|f| f.set(true));
}

pub fn ui_end() {
    IN_UI.with(|f| f.set(false));
}

/// Runs `f`, a call into plugin `index`, with the App reachable by the
/// messages the plugin sends meanwhile. `f` must not touch `app` itself.
pub fn call<R>(app: &mut App, index: Option<usize>, f: impl FnOnce() -> R) -> R {
    let _calling = guard::Calling::new(index);
    // for the report, should it hang
    let plugin = app.npp.host.as_ref().and_then(|h| {
        let p = h.plugins.iter().find(|p| Some(p.index) == index)?;
        Some(format!("plugin {}", p.module))
    });
    let _doing = crate::freeze::doing(plugin.unwrap_or_else(|| "plugin".to_owned()));
    // (also when it panics: nobody may find an App there that is in use)
    struct Before(*mut App);
    impl Drop for Before {
        fn drop(&mut self) {
            CALLING.with(|c| c.set(self.0));
        }
    }
    let p = app as *mut App;
    let _before = Before(CALLING.with(|c| c.replace(p)));
    f()
}

/// Whether the App is there but in use, by a frame or another message: it
/// can be reached a little later.
pub fn is_busy() -> bool {
    CALLING.with(|c| c.get()).is_null()
        && !BOXED.with(|b| b.get()).is_null()
        && (IN_UI.with(|f| f.get()) || ACTIVE.with(|a| a.get()))
}

/// Runs `f` with the App, if it can be reached now.
pub fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    let calling = CALLING.with(|c| c.replace(std::ptr::null_mut()));
    if !calling.is_null() {
        // SAFETY: `call` put it there from a `&mut App` that is not used
        // until the call returns; taking it out makes sure only this
        // message uses it (a call into a plugin from `f` puts it back).
        // A panic must not reach the plugin: it would end the program.
        let r = crate::crash::always("plugin message", || f(unsafe { &mut *calling }));
        CALLING.with(|c| c.set(calling));
        return r;
    }
    let boxed = BOXED.with(|b| b.get());
    if boxed.is_null() || IN_UI.with(|f| f.get()) || ACTIVE.with(|a| a.get()) {
        return None;
    }
    ACTIVE.with(|a| a.set(true));
    // SAFETY: eframe is not running the App (IN_UI is false) and no other
    // message is using it (ACTIVE), so this is the only reference.
    let r = crate::crash::always("plugin message", || f(unsafe { &mut *boxed }));
    ACTIVE.with(|a| a.set(false));
    r
}

// ----- wide strings ------------------------------------------------------------

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The NUL terminated UTF-16 string at `p`.
///
/// # Safety
/// `p` is null or a NUL terminated UTF-16 string.
pub unsafe fn from_wide(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}

/// Copies `s` and a NUL to `p`, if it fits in `size` wchars (0: it is
/// assumed to fit, as Notepad++ does for compatibility). True if copied.
///
/// # Safety
/// `p` has room for `size` wchars, or the string when `size` is 0.
pub unsafe fn to_wide(p: isize, size: usize, s: &str) -> bool {
    let w: Vec<u16> = s.encode_utf16().collect();
    if p == 0 || (size != 0 && w.len() >= size) {
        return false;
    }
    let dst = p as *mut u16;
    std::ptr::copy_nonoverlapping(w.as_ptr(), dst, w.len());
    *dst.add(w.len()) = 0;
    true
}

// ----- windows -----------------------------------------------------------------

static OLD_PROC: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

pub fn hinstance() -> HMODULE {
    // SAFETY: the module of the program itself.
    unsafe { GetModuleHandleW(std::ptr::null()) }
}

/// Whether the main window answers `msg` for plugins.
pub fn is_npp_message(msg: u32) -> bool {
    msg == NPPM_INTERNAL_GETMENU
        || (NPPMSG..NPPMSG + 200).contains(&msg)
        || (RUNCOMMAND_USER..RUNCOMMAND_USER + 100).contains(&msg)
}

/// The window procedure of the main window, before winit's. ([`with_app`]
/// keeps a panic from leaving it.)
pub unsafe extern "system" fn main_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if is_npp_message(msg) {
        return with_app(|app| super::host::nppm(app, msg, w, l)).unwrap_or(0);
    }
    // Windows shuts down, maybe while a plugin shows a dialog
    if msg == WM_ENDSESSION && w != 0 {
        guard::stop();
    }
    // a menu command (lParam 0: not from a control), as plugins send them
    if msg == WM_COMMAND && l == 0 && (w >> 16) & 0xFFFF <= 1 {
        let id = (w & 0xFFFF) as i32;
        if with_app(|app| menubar::arrived(app, id)).is_some() {
            return 0;
        }
    }
    // a click on NotepadEX takes the keyboard back from a plugin's panel
    if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN)
        && windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus() != hwnd
    {
        SetFocus(hwnd);
    }
    let old = OLD_PROC.load(std::sync::atomic::Ordering::Relaxed);
    // SAFETY: `old` is the window procedure the window had.
    let old: WNDPROC = std::mem::transmute::<isize, WNDPROC>(old);
    CallWindowProcW(old, hwnd, msg, w, l)
}

/// `WH_GETMESSAGE` hook: keyboard messages for a plugin's panel or
/// modeless dialog go through `IsDialogMessage` (Tab, Enter, Escape).
unsafe extern "system" fn dialog_keys(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 && w as u32 == PM_REMOVE {
        if let Some(m) = (l as *mut MSG).as_mut() {
            if (WM_KEYFIRST..=WM_KEYLAST).contains(&m.message) {
                crate::crash::always("plugin keys", || dialog_key(m));
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, w, l)
}

unsafe fn dialog_key(m: &mut MSG) {
    let dialogs = with_dialogs(|d| d.to_vec());
    for d in dialogs {
        if (d == m.hwnd || IsChild(d, m.hwnd) != 0) && IsDialogMessageW(d, m) != 0 {
            m.message = WM_NULL;
            break;
        }
    }
    if m.message != WM_NULL && menubar::accelerate(m) {
        m.message = WM_NULL;
    }
}

thread_local! {
    /// Windows whose keys go through `IsDialogMessage`.
    static DIALOGS: std::cell::RefCell<Vec<HWND>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn with_dialogs<R>(f: impl FnOnce(&mut Vec<HWND>) -> R) -> R {
    DIALOGS.with(|d| f(&mut d.borrow_mut()))
}

/// Keys of `hwnd` go through `IsDialogMessage` (or no longer).
pub fn dialog_keys_for(hwnd: HWND, add: bool) {
    with_dialogs(|d| {
        d.retain(|x| *x != hwnd);
        if add {
            d.push(hwnd);
        }
    });
}

/// The view of a Scintilla window. One that a plugin made itself, with
/// `CreateWindowEx` (AnalysePlugin's results), gets a view with a document
/// of its own, never one of the user's.
fn view_of(hwnd: HWND) -> Option<usize> {
    own_window::view_of(hwnd).or_else(|| {
        let view = with_app(|app| new_view(app, hwnd))?;
        own_window::set_view(hwnd, view);
        Some(view)
    })
}

/// Answers a Scintilla message; the window of a plugin's own view is painted
/// again if that changed what it shows.
///
/// # Safety
/// The pointers in `w` and `l` are what the message expects.
unsafe fn sci_message(app: &mut App, view: usize, msg: u32, w: usize, l: isize) -> isize {
    watch(app, view, |app| super::sci_message(app, view, msg, w, l))
}

/// Runs a message for view `view`.
pub fn watch<R>(app: &mut App, view: usize, f: impl FnOnce(&mut App) -> R) -> R {
    let before = own::look(&app.npp, view);
    let r = f(app);
    let changed = before != own::look(&app.npp, view);
    if let Some(hwnd) = app.npp.own_windows.get(&view).filter(|_| changed) {
        // SAFETY: a window that is gone by now is an error.
        unsafe { InvalidateRect(*hwnd, std::ptr::null(), 0) };
    }
    r
}

/// The window procedure of the Scintilla windows.
unsafe extern "system" fn sci_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    crate::crash::always("plugin window", || sci_window_message(hwnd, msg, w, l)).unwrap_or(0)
}

unsafe fn sci_window_message(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let editor = own_window::is_editor(hwnd);
    match msg {
        SCI_GETDIRECTFUNCTION => direct as *const () as isize,
        SCI_GETDIRECTSTATUSFUNCTION => direct_status as *const () as isize,
        SCI_GETDIRECTPOINTER => view_of(hwnd).map_or(0, |view| view as isize + 1),
        2000..=4999 => view_of(hwnd).map_or(0, |view| direct(view as isize + 1, msg, w, l)),
        WM_NCDESTROY => {
            own_window::forget(hwnd);
            DefWindowProcW(hwnd, msg, w, l)
        }
        // a plugin's own window draws itself. (Nothing of the windows of the
        // two editors is seen: see `place_views`.)
        _ if !editor => {
            let ask =
                |q: Writer| with_app(|app| own::answer(&mut app.npp, &mut Reader(&q.0))).flatten();
            own_window::window(hwnd, msg, w, l, view_of, ask)
                .unwrap_or_else(|| DefWindowProcW(hwnd, msg, w, l))
        }
        // only while plugins paint on it
        WM_PAINT => {
            ink_window::paint(hwnd);
            0
        }
        WM_ERASEBKGND => 1,
        // a plugin that shows something in place of the editor gave that the
        // keyboard when the key went down: the character is for it
        WM_CHAR | WM_SYSCHAR => {
            let to = GetFocus();
            if to != hwnd && !to.is_null() && GetParent(hwnd) != to {
                return SendMessageW(to, msg, w, l);
            }
            0
        }
        // the focus goes to the editor of NotepadEX instead
        WM_SETFOCUS => {
            let parent = GetParent(hwnd);
            let there = with_app(|app| {
                let second = own_window::view_of(hwnd) == Some(1);
                let shown = crate::views::shown(app, second);
                if let Some(i) = shown {
                    app.activate(i);
                }
                shown.is_some()
            });
            // unless a plugin shows something else there, and reads the keys
            // of this window for it
            let kept = there.unwrap_or(true)
                && GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_VISIBLE == 0
                && sci_subclassed(hwnd);
            if !kept {
                SetFocus(parent);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

/// Whether a plugin gets the messages of Scintilla window `hwnd` first.
///
/// # Safety
/// `hwnd` is a window of the host.
pub unsafe fn sci_subclassed(hwnd: HWND) -> bool {
    GetWindowLongPtrW(hwnd, GWLP_WNDPROC) as usize != GetClassLongPtrW(hwnd, GCLP_WNDPROC)
}

/// `SCI_GETDIRECTFUNCTION`: the function plugins call instead of sending
/// messages; `ptr` is what `SCI_GETDIRECTPOINTER` gave (the view + 1).
pub unsafe extern "C" fn direct(ptr: isize, msg: u32, w: usize, l: isize) -> isize {
    // 0: a window that had no view yet when its pointer was asked for
    if ptr < 1 {
        return 0;
    }
    with_app(|app| sci_message(app, ptr as usize - 1, msg, w, l)).unwrap_or(0)
}

/// `SCI_GETDIRECTSTATUSFUNCTION`: the same, with the status.
pub unsafe extern "C" fn direct_status(
    ptr: isize,
    msg: u32,
    w: usize,
    l: isize,
    status: *mut i32,
) -> isize {
    let r = direct(ptr, msg, w, l);
    if !status.is_null() {
        *status = 0;
    }
    r
}

/// A Scintilla window for view `view`, hidden.
pub fn sci_window(parent: HWND, view: usize) -> HWND {
    let h = window(SCI_CLASS, WS_CHILD | WS_CLIPSIBLINGS, parent);
    own_window::set_view(h, view);
    h
}

/// A window of class `class`, hidden.
pub fn window(class: &str, style: WINDOW_STYLE, parent: HWND) -> HWND {
    let class = wide(class);
    // SAFETY: a window of a class this program registered.
    unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            style,
            0,
            0,
            0,
            0,
            parent,
            std::ptr::null_mut(),
            hinstance(),
            std::ptr::null(),
        )
    }
}

/// Plugins use the controls that Notepad++'s own toolbar and dialogs set up:
/// NppFTP makes a rebar without asking for it.
pub fn init_controls() {
    let controls = INITCOMMONCONTROLSEX {
        dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_WIN95_CLASSES | ICC_COOL_CLASSES | ICC_BAR_CLASSES | ICC_USEREX_CLASSES,
    };
    // SAFETY: a structure that lives for the call.
    unsafe { InitCommonControlsEx(&raw const controls) };
}

/// Registers a window class; doing so twice fails harmlessly.
pub fn register_class(
    class: &str,
    proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
) {
    let name = wide(class);
    // SAFETY: a plain window class registration.
    unsafe {
        let mut wc: WNDCLASSW = std::mem::zeroed();
        // plugins make windows of it too
        if class == SCI_CLASS {
            wc.style = CS_GLOBALCLASS | CS_DBLCLKS;
        }
        wc.lpfnWndProc = Some(proc);
        wc.hInstance = hinstance();
        wc.lpszClassName = name.as_ptr();
        wc.hCursor = LoadCursorW(std::ptr::null_mut(), IDC_ARROW);
        wc.hbrBackground =
            (windows_sys::Win32::Graphics::Gdi::COLOR_BTNFACE + 1) as usize as *mut c_void;
        RegisterClassW(&wc);
    }
}

/// Keys of panels and modeless dialogs of this thread go through
/// IsDialogMessage, as Notepad++'s message loop does.
pub fn hook_dialog_keys() {
    // SAFETY: a hook on this thread.
    unsafe {
        SetWindowsHookExW(
            WH_GETMESSAGE,
            Some(dialog_keys),
            std::ptr::null_mut(),
            windows_sys::Win32::System::Threading::GetCurrentThreadId(),
        );
    }
}

/// A view for `hwnd`, a Scintilla window of a plugin, with a document of its
/// own.
pub fn new_view(app: &mut App, hwnd: HWND) -> usize {
    let npp = &mut app.npp;
    // that of a window that is gone, or one more: a plugin may make a window
    // each time it shows its panel
    // SAFETY: any handle can be asked about.
    let gone = |h: &HWND| unsafe { IsWindow(*h) == 0 };
    let free = npp.own_windows.iter().find(|(_, h)| gone(h));
    let view = free.map_or(own::FIRST + npp.extra.len(), |(view, _)| *view);
    let index = view - own::FIRST;
    let new = (
        super::blank_tab(u64::MAX - 1 - index as u64),
        Default::default(),
    );
    match npp.extra.get_mut(index) {
        Some(old) => *old = new,
        None => npp.extra.push(new),
    }
    npp.own_windows.insert(view, hwnd);
    view
}

/// `NPPM_CREATESCINTILLAHANDLE`.
pub fn create_sci(app: &mut App, parent: HWND) -> HWND {
    let Some(npp) = app.npp.host.as_ref().map(|h| h.npp) else {
        return std::ptr::null_mut();
    };
    let parent = if parent.is_null() { npp } else { parent };
    let h = window(SCI_CLASS, WS_CHILD | WS_CLIPSIBLINGS, parent);
    if !h.is_null() {
        own_window::set_view(h, new_view(app, h));
    }
    h
}

/// A menu entry's name: up to its NUL (plugins leave whatever was in the
/// buffer after it).
fn item_name(name: &[u16]) -> String {
    let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    String::from_utf16_lossy(&name[..end])
}

pub const SCI_CLASS: &str = "Scintilla";

impl Host {
    /// Makes the windows plugins talk to, on the main window `npp`.
    fn new(npp: HWND) -> Host {
        init_controls();
        register_class(SCI_CLASS, sci_proc);
        place::register_classes();
        let sci = [0, 1].map(|view| sci_window(npp, view));
        // SAFETY: windows of the host; the empty region is theirs.
        for w in sci {
            unsafe {
                let none = CreateRectRgn(0, 0, 0, 0);
                SetWindowRgn(w, none, 0);
            }
        }
        // SAFETY: the main window's procedure is replaced by one that
        // hands everything it does not answer to the old one.
        unsafe {
            let old = SetWindowLongPtrW(npp, GWLP_WNDPROC, main_proc as *const () as isize);
            OLD_PROC.store(old, std::sync::atomic::Ordering::Relaxed);
            // docked panels are child windows the GL drawing keeps off
            let style = GetWindowLongPtrW(npp, GWL_STYLE);
            SetWindowLongPtrW(npp, GWL_STYLE, style | WS_CLIPCHILDREN as isize);
        }
        hook_dialog_keys();
        // SAFETY: menus owned by the host.
        let (plugins_menu, main_menu) = unsafe { (CreatePopupMenu(), CreateMenu()) };
        Host {
            npp,
            sci,
            plugins: Vec::new(),
            plugins_menu,
            main_menu,
            commands: Vec::new(),
            next_dynamic: ID_DYNAMIC,
            next_marker: 1,
            next_indicator: 9,
            failures: Vec::new(),
            panels: Vec::new(),
            toolbar: Vec::new(),
            modeless: Vec::new(),
            cover: Default::default(),
            menu_bar: Default::default(),
        }
    }

    pub fn data(&self) -> NppData {
        NppData {
            npp: self.npp,
            sci_main: self.sci[0],
            sci_second: self.sci[1],
        }
    }

    /// Gives every entry of every plugin its command and builds the menus
    /// (`PluginsManager::setMenu`).
    fn build_menus(&mut self) -> Vec<(i32, ShortcutKey)> {
        let mut keys = Vec::new();
        let mut id = ID_FIRST;
        for (pi, p) in self.plugins.iter_mut().enumerate() {
            // SAFETY: menus owned by the host.
            unsafe {
                p.menu = CreatePopupMenu();
                let name = wide(&p.name);
                AppendMenuW(
                    self.plugins_menu,
                    MF_POPUP | MF_STRING,
                    p.menu as usize,
                    name.as_ptr(),
                );
            }
            if let Body::Inside(l) = &mut p.body {
                l.set_ids(id);
            }
            for (fi, i) in p.items.iter().enumerate() {
                if id > ID_LAST {
                    break;
                }
                self.commands.push((id, pi, fi));
                // SAFETY: a menu owned by the host.
                unsafe {
                    if !i.command {
                        AppendMenuW(p.menu, MF_SEPARATOR, 0, std::ptr::null());
                    } else {
                        AppendMenuW(p.menu, MF_STRING, id as usize, wide(&i.name).as_ptr());
                        if i.checked {
                            CheckMenuItem(p.menu, id as u32, MF_BYCOMMAND | MF_CHECKED);
                        }
                    }
                }
                if let Some(k) = i.shortcut.filter(|k| k.key != 0 && i.command) {
                    keys.push((id, k));
                }
                id += 1;
            }
        }
        keys
    }

    /// The command of entry `entry` of the plugin `module`.
    pub fn entry(&self, module: &str, entry: i32) -> Option<i32> {
        let find =
            |(_, p, f): &&(i32, usize, usize)| *f as i32 == entry && self.plugins[*p].is(module);
        self.commands.iter().find(find).map(|c| c.0)
    }
}

/// The pixels of a toolbar image a plugin gave: an icon (`HICON`) or a
/// bitmap (`HBITMAP`).
///
/// # Safety
/// `handle` is an icon or a bitmap as `is_icon` says, or null.
pub unsafe fn image_of(handle: *mut c_void, is_icon: bool) -> Option<egui::ColorImage> {
    use windows_sys::Win32::Graphics::Gdi::*;
    if handle.is_null() {
        return None;
    }
    let (bitmap, mask) = if is_icon {
        let mut info: ICONINFO = std::mem::zeroed();
        if GetIconInfo(handle, &mut info) == 0 {
            return None;
        }
        (info.hbmColor, info.hbmMask)
    } else {
        (handle as HBITMAP, std::ptr::null_mut())
    };
    let read = |bm: HBITMAP| -> Option<(usize, usize, Vec<u8>)> {
        if bm.is_null() {
            return None;
        }
        let mut b: BITMAP = std::mem::zeroed();
        if GetObjectW(
            bm,
            std::mem::size_of::<BITMAP>() as i32,
            &mut b as *mut _ as *mut c_void,
        ) == 0
        {
            return None;
        }
        let (w, h) = (
            b.bmWidth.max(0) as usize,
            b.bmHeight.unsigned_abs() as usize,
        );
        if w == 0 || h == 0 || w > 256 || h > 256 {
            return None;
        }
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w as i32;
        bi.bmiHeader.biHeight = -(h as i32);
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB;
        let mut px = vec![0u8; w * h * 4];
        let dc = GetDC(std::ptr::null_mut());
        let ok = GetDIBits(
            dc,
            bm,
            0,
            h as u32,
            px.as_mut_ptr() as *mut c_void,
            &mut bi,
            DIB_RGB_COLORS,
        );
        ReleaseDC(std::ptr::null_mut(), dc);
        (ok != 0).then_some((w, h, px))
    };
    let colour = read(bitmap);
    let mask_px = read(mask);
    if is_icon {
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        if !mask.is_null() {
            DeleteObject(mask);
        }
    }
    let (w, h, px) = colour?;
    let has_alpha = px.chunks(4).any(|p| p[3] != 0);
    // bitmaps without alpha: the colour of the first pixel is see through,
    // as LR_LOADTRANSPARENT makes it
    let key = [px[0], px[1], px[2]];
    let mut out = Vec::with_capacity(w * h);
    for (i, p) in px.chunks(4).enumerate() {
        let a = if has_alpha {
            p[3]
        } else if let Some((mw, mh, m)) = &mask_px {
            // a white mask pixel is see through
            let (x, y) = (i % w, i / w);
            if x < *mw && y < *mh && m[(y * mw + x) * 4] != 0 {
                0
            } else {
                255
            }
        } else if [p[0], p[1], p[2]] == key {
            0
        } else {
            255
        };
        out.push(egui::Color32::from_rgba_unmultiplied(p[2], p[1], p[0], a));
    }
    Some(egui::ColorImage::new([w, h], out))
}

/// Textures of the plugins' toolbar buttons, made once (light, dark).
pub fn toolbar_textures(app: &mut App, ctx: &egui::Context) {
    let Some(h) = app.npp.host.as_ref() else {
        return;
    };
    if app.npp.toolbar.len() == h.toolbar.len() {
        return;
    }
    let mut made = Vec::new();
    for (n, t) in h.toolbar.iter().enumerate().skip(app.npp.toolbar.len()) {
        // SAFETY: the handles the plugin gave with NPPM_ADDTOOLBARICON.
        let (light, dark) = unsafe {
            (
                image_of(t.icon, true).or_else(|| image_of(t.bitmap, false)),
                image_of(t.icon_dark, true),
            )
        };
        let (light, dark) = (
            light.or_else(|| t.images[0].clone()),
            dark.or_else(|| t.images[1].clone()),
        );
        let tip = h
            .commands
            .iter()
            .find(|(id, ..)| *id == t.cmd)
            .map(|(_, pi, fi)| h.plugins[*pi].items[*fi].name.replace('&', ""))
            .unwrap_or_default();
        let tex = |img: Option<egui::ColorImage>, which: &str| {
            img.map(|i| {
                crate::textures::kept(
                    ctx,
                    format!("npp-toolbar-{n}-{which}"),
                    i,
                    egui::TextureOptions::LINEAR,
                )
            })
        };
        let light = tex(light, "light");
        let dark = tex(dark, "dark").or_else(|| light.clone());
        if let (Some(light), Some(dark)) = (light, dark) {
            made.push(super::ToolbarButton {
                command: t.cmd,
                tip,
                icons: [light, dark],
            });
        } else {
            let none = crate::textures::kept(
                ctx,
                format!("npp-toolbar-{n}-none"),
                egui::ColorImage::filled([16, 16], egui::Color32::GRAY),
                egui::TextureOptions::LINEAR,
            );
            made.push(super::ToolbarButton {
                command: t.cmd,
                tip,
                icons: [none.clone(), none],
            });
        }
    }
    app.npp.toolbar.extend(made);
}

/// Whether a plugin's menu entry is checked (`SETMENUITEMCHECK`).
pub fn checked(app: &App, id: i32) -> bool {
    app.npp.host.as_ref().is_some_and(|h| {
        // SAFETY: the host's menu.
        unsafe { GetMenuState(h.plugins_menu, id as u32, MF_BYCOMMAND) & MF_CHECKED != 0 }
    })
}

/// Whether a DLL is for x64, as this program is.
fn is_x64(bytes: &[u8]) -> bool {
    let pe = bytes
        .get(0x3C..0x40)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let machine = pe
        .and_then(|o| bytes.get(o + 4..o + 6))
        .map(|b| u16::from_le_bytes([b[0], b[1]]));
    // IMAGE_FILE_MACHINE_AMD64
    machine == Some(0x8664) || cfg!(not(target_arch = "x86_64"))
}

/// The main window of NotepadEX.
fn main_hwnd(frame: &eframe::Frame) -> Option<HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match frame.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
        _ => None,
    }
}

// ----- the App's side ------------------------------------------------------------

/// Loads the plugins: the first frame, when the window exists.
fn load_all(app: &mut App, npp: HWND) {
    if std::env::var_os("NOTEPADEX_NO_PLUGINS").is_some()
        || super::DISABLED.load(std::sync::atomic::Ordering::Relaxed)
    {
        return;
    }
    super::list::apply_removals(&super::user_plugin_dir());
    super::leave_out(app);
    let mut paths = super::installed();
    meet(app, &paths);
    paths.retain(|p| super::left_out(p).is_none());
    if paths.is_empty() {
        return;
    }
    guard::start(&super::user_plugin_dir(), &paths);
    let _ = std::fs::create_dir_all(super::config_dir());
    app.npp.host = Some(Host::new(npp));
    let work = link::workspace(app);
    // the processes start while the other plugins are loaded
    let apart: Vec<Option<Result<u32, String>>> = paths
        .iter()
        .map(|p| super::runs_apart(p).then(|| link::start(npp, p, &work)))
        .collect();
    for (index, (path, apart)) in paths.into_iter().zip(apart).enumerate() {
        let Some(data) = app.npp.host.as_ref().map(|h| h.data()) else {
            return;
        };
        let file = path.file_name().unwrap_or_default().to_string_lossy();
        let _doing = crate::freeze::doing(format!("loading {file}"));
        // setInfo may send messages, which need the App
        let loaded = match apart {
            None => call(app, Some(index), || Loaded::new(data, &path))
                .map(|l| (l.name.clone(), l.items(), Body::Inside(l))),
            Some(started) => call(app, None, || {
                let pid = started?;
                link::hello(pid)?;
                let answer = link::call(pid, link::kind::LOAD, &[]);
                let (name, items) = loaded_apart(answer.as_deref())?;
                Ok((name, items, Body::Apart(pid)))
            }),
        };
        let Some(host) = app.npp.host.as_mut() else {
            return;
        };
        match loaded {
            Ok((name, items, body)) => host.plugins.push(Plugin {
                module: path
                    .file_name()
                    .map(|f| f.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                index,
                name,
                path,
                body,
                items,
                menu: std::ptr::null_mut(),
            }),
            Err(e) => host.failures.push((path, e)),
        }
    }
    let keys = app
        .npp
        .host
        .as_mut()
        .map(|h| h.build_menus())
        .unwrap_or_default();
    let mut first: Vec<(u32, i32)> = Vec::new();
    if let Some(h) = &app.npp.host {
        for (pi, p) in h.plugins.iter().enumerate() {
            let id = h.commands.iter().find(|(_, i, _)| *i == pi).map(|c| c.0);
            if let (Body::Apart(pid), Some(id)) = (&p.body, id) {
                first.push((*pid, id));
            }
        }
    }
    for (pid, id) in first {
        let q = wire::Writer::default().number(id as isize);
        call(app, None, || link::call(pid, link::kind::IDS, &q.0));
    }
    for (id, k) in keys {
        let mods = crate::shortcuts::modifiers(k.ctrl, k.alt, k.shift);
        let Some(key) = crate::shortcuts::key_of_vk(k.key) else {
            continue;
        };
        let s = egui::KeyboardShortcut::new(mods, key);
        // a key NotepadEX already uses stays as it is
        if !app.shortcuts.iter().any(|(o, _)| *o == s) {
            app.bind_shortcut(s, id, crate::shortcuts::label(&s));
        }
    }
    let failures: Vec<String> = app
        .npp
        .host
        .as_ref()
        .map(|h| {
            h.failures
                .iter()
                .map(|(p, e)| format!("{}: {e}", p.display()))
                .collect()
        })
        .unwrap_or_default();
    if !failures.is_empty() {
        app.dialogs.message(
            "Plugin loading failed",
            format!(
                "These plugins could not be loaded:\n\n{}",
                failures.join("\n")
            ),
        );
    }
    notify_npp(app, NPPN_TBMODIFICATION, 0);
    place::reopen(app);
    notify_npp(app, NPPN_READY, 0);
    if let Some(message) = super::PLUGIN_MESSAGE.get() {
        plugin_message(app, message);
    }
    guard::ready();
}

/// Decides which of the plugins that are new are limited, and tells the
/// user of those that are.
fn meet(app: &mut App, dlls: &[std::path::PathBuf]) {
    let root = super::user_plugin_dir();
    let before = limit::met(&root);
    let mut s = nex_fence::settings();
    let can = nex_fence::support().is_ok() && !link::is_admin();
    let new = limit::meet(before.as_ref(), dlls, &s, can, super::runs_apart);
    if before.as_ref() == Some(&new.met) {
        return;
    }
    let Some(ctx) = app.npp.ctx.clone() else {
        return;
    };
    if !new.outside.is_empty() {
        s.outside.extend(new.outside);
        if !crate::fence::keep(app, &ctx, s) {
            // they are new at the next start again
            return;
        }
    }
    let _ = limit::store_met(&root, &new.met);
    if !new.limited.is_empty() {
        app.notify(
            &ctx,
            format!(
                "{} may open your workspace and its own files only. File > Program Access changes this",
                new.limited.join(", ")
            ),
        );
    }
}

/// The name and the menu entries of a plugin that was loaded in a process
/// of its own.
fn loaded_apart(answer: Option<&[u8]>) -> Result<(String, Vec<Item>), String> {
    let mut r = wire::Reader(answer.ok_or(
        "It crashed while it was loaded. If it keeps doing so, try Run Inside in Plugins Admin.",
    )?);
    let read = |r: &mut wire::Reader| {
        if r.number()? == 0 {
            return Some(Err(r.text()?));
        }
        let name = r.text()?;
        let mut items = Vec::new();
        for _ in 0..r.number()? {
            items.push(Item {
                name: r.text()?,
                command: r.number()? != 0,
                checked: r.number()? != 0,
                shortcut: Some(r.number()?).filter(|k| *k >= 0).map(|k| ShortcutKey {
                    key: k as u8,
                    ctrl: k & 1 << 8 != 0,
                    alt: k & 1 << 9 != 0,
                    shift: k & 1 << 10 != 0,
                }),
            });
        }
        Some(Ok((name, items)))
    };
    read(&mut r).unwrap_or_else(|| Err("Its process gave no answer.".into()))
}

/// Plugins whose processes ended: NotepadEX goes on without them.
fn bury(app: &mut App, ctx: &egui::Context) {
    for pid in link::ended() {
        let Some(h) = app.npp.host.as_mut() else {
            return;
        };
        let Some(at) = h
            .plugins
            .iter()
            .position(|p| matches!(p.body, Body::Apart(id) if id == pid))
        else {
            // it failed while it was loaded, which was said already
            continue;
        };
        // the plugin keeps its place: commands are found by it
        let (name, module, menu) = {
            let p = &h.plugins[at];
            (p.name.replace('&', ""), p.module.clone(), p.menu)
        };
        // SAFETY: the host's menus and the main window.
        unsafe {
            for i in 0..GetMenuItemCount(h.plugins_menu) {
                if GetSubMenu(h.plugins_menu, i) == menu {
                    DeleteMenu(h.plugins_menu, i as u32, MF_BYPOSITION);
                    break;
                }
            }
            // a dialog of it may have locked the window
            windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow(h.npp, 1);
        }
        place::remove(app, &module);
        app.npp.ink.forget(pid);
        app.notify(
            ctx,
            format!("The plugin {name} stopped. NotepadEX loads it again at the next start"),
        );
    }
}

/// `-pluginMessage`: idFrom points at the text (UTF-16), as in Notepad++.
pub fn plugin_message(app: &mut App, message: &str) {
    let wide: Vec<u16> = message.encode_utf16().chain(std::iter::once(0)).collect();
    notify_npp(app, NPPN_CMDLINEPLUGINMSG, wide.as_ptr() as usize);
}

fn targets(app: &App) -> Vec<Target> {
    let host = app.npp.host.as_ref();
    host.map_or(Vec::new(), |h| {
        h.plugins.iter().map(Plugin::target).collect()
    })
}

/// Whether NotepadEX waits until every plugin has dealt with a notification,
/// `code` of the main window (`from` 0) or an editor: what comes next depends
/// on it, or is only there meanwhile. The others are told when they come to
/// it, so that a slow one does not hold up typing.
fn is_awaited(from: usize, code: u32) -> bool {
    match from {
        0 => matches!(
            code,
            NPPN_TBMODIFICATION
                | NPPN_READY
                | NPPN_FILEBEFORESAVE
                | NPPN_BEFORESHUTDOWN
                | NPPN_SHUTDOWN
        ),
        // it may keep the entry from being written
        _ => code == SCN_AUTOCSELECTION,
    }
}

/// Tells every plugin `n` (beNotified).
pub fn notify(app: &mut App, n: &mut ScNotification) {
    let from = app.npp.host.as_ref().map_or(0, |h| {
        let from = n.nmhdr.hwnd_from;
        h.sci.iter().position(|s| *s == from).map_or(0, |v| v + 1)
    });
    for t in targets(app) {
        match t {
            // SAFETY: the plugin's beNotified, with a notification that
            // lives for the call.
            Target::Inside(index, f, _) => {
                call(app, Some(index), || unsafe { f(n as *mut ScNotification) })
            }
            Target::Apart(pid) => {
                let wait = is_awaited(from, n.nmhdr.code);
                call(app, None, || link::notify(pid, from as isize, n, wait));
            }
        }
    }
}

/// An `NPPN_*` notification from the main window, about buffer `id`.
pub fn notify_npp(app: &mut App, code: u32, id: usize) {
    let Some(npp) = app.npp.host.as_ref().map(|h| h.npp) else {
        return;
    };
    let mut n = ScNotification::new(npp, id, code);
    notify(app, &mut n);
}

/// An `SCN_*` notification from a Scintilla window.
fn notify_sci(app: &mut App, view: usize, mut n: ScNotification) {
    let Some(sci) = app.npp.host.as_ref().map(|h| h.sci[view.min(1)]) else {
        return;
    };
    n.nmhdr.hwnd_from = sci;
    menubar::notify_parent(app, &mut n);
    notify(app, &mut n);
}

/// What happened to a completion list or a call tip.
pub fn notify_popup(app: &mut App, view: usize, n: &super::popup::Notice) {
    let text = n
        .text
        .as_ref()
        .map(|t| std::ffi::CString::new(t.as_str()).unwrap_or_default());
    let mut scn = ScNotification::new(std::ptr::null_mut(), 0, n.code);
    scn.position = n.position;
    scn.ch = n.ch;
    scn.list_type = n.list_type;
    scn.list_completion_method = n.method as i32;
    scn.w_param = n.list_type as usize;
    if let Some(t) = &text {
        scn.text = t.as_ptr() as *const u8;
        scn.l_param = n.position;
    }
    notify_sci(app, view, scn);
}

/// Calls `messageProc` of every plugin; the first that answers wins. `w`
/// and `l` are numbers.
pub fn relay(app: &mut App, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    for t in targets(app) {
        let r = match t {
            // SAFETY: the plugin's messageProc.
            Target::Inside(index, _, f) => call(app, Some(index), || unsafe { f(msg, w, l) }),
            Target::Apart(pid) => {
                let q = wire::Writer::default().number(msg as isize);
                let q = q.number(w as isize).number(l);
                call(app, None, || link::call(pid, link::kind::MESSAGE, &q.0))
                    .and_then(|r| wire::Reader(&r).number())
                    .unwrap_or(0)
            }
        };
        if r != 0 {
            return r;
        }
    }
    0
}

/// `NPPM_MSGTOPLUGIN`: `messageProc` of the plugin called `module`. What it
/// points at is known to the two plugins only, so it does not reach one in
/// another process.
pub fn message_to(app: &mut App, module: &str, msg: u32, w: WPARAM, l: LPARAM) -> bool {
    let target = app.npp.host.as_ref().and_then(|h| {
        h.plugins
            .iter()
            .find(|p| p.module.eq_ignore_ascii_case(module))
            .map(Plugin::target)
    });
    let (index, f) = match target {
        Some(Target::Inside(index, _, f)) => (index, f),
        Some(Target::Apart(pid)) => {
            needs_inside(app, pid, "");
            return false;
        }
        None => return false,
    };
    // SAFETY: the plugin's messageProc.
    call(app, Some(index), || unsafe { f(msg, w, l) });
    true
}

/// The plugin in process `pid` does something that only works inside
/// NotepadEX: from the next start on it runs there, as does the plugin
/// called `partner` it has a message for. Without that one nothing is
/// missing.
pub fn needs_inside(app: &mut App, pid: u32, partner: &str) {
    let Some(h) = app.npp.host.as_ref() else {
        return;
    };
    let partner = match partner {
        "" => None,
        module => match h.plugins.iter().find(|p| p.is(module)) {
            None => return,
            found => found,
        },
    };
    let own = |p: &&Plugin| matches!(p.body, Body::Apart(id) if id == pid);
    let root = super::user_plugin_dir();
    let mut places = guard::places(&root);
    let mut moved = Vec::new();
    let both: Vec<&Plugin> = h
        .plugins
        .iter()
        .find(own)
        .into_iter()
        .chain(partner)
        .collect();
    // inside it would have no limits: that is for the user to say
    let limited = |p: &&&Plugin| matches!(p.body, Body::Apart(id) if link::is_limited(id));
    if let Some(p) = both.iter().find(limited) {
        let text = format!("{} cannot do everything while it is limited. If you trust it, choose Run Inside in Plugins Admin > Installed", p.name.replace('&', ""));
        if let Some(ctx) = app.npp.ctx.clone() {
            app.notify(&ctx, text);
        }
        return;
    }
    // one alone would gain nothing inside
    if both.iter().any(|p| places.chosen_apart(&p.path)) {
        return;
    }
    for p in both {
        if places.needs_inside(&p.path) {
            moved.push(p.name.replace('&', ""));
        }
    }
    if moved.is_empty() || places.store(&root).is_err() {
        return;
    }
    let Some(ctx) = app.npp.ctx.clone() else {
        return;
    };
    let names = moved.join(", ");
    app.notify(
        &ctx,
        format!("Restart NotepadEX to use all of {names}: it has to run inside NotepadEX"),
    );
}

pub fn run(app: &mut App, _ctx: &egui::Context, id: i32) {
    if (ID_DYNAMIC..=ID_DYNAMIC_LAST).contains(&id) {
        // commands plugins allocated are theirs to answer
        relay(app, WM_COMMAND, id as usize, 0);
        return;
    }
    let entry = app.npp.host.as_ref().and_then(|h| {
        let (_, pi, fi) = h.commands.iter().find(|(c, _, _)| *c == id)?;
        let p = &h.plugins[*pi];
        let f = match &p.body {
            Body::Inside(l) => Some(l.command(*fi)?),
            Body::Apart(_) => None,
        };
        Some((p.target(), *fi, f))
    });
    match entry {
        // SAFETY: the plugin's command.
        Some((Target::Inside(index, ..), _, Some(f))) => {
            call(app, Some(index), || unsafe { f() });
            ink_window::try_again();
            app.npp.ink.again(ink::INSIDE);
        }
        Some((Target::Apart(pid), entry, _)) => {
            let q = wire::Writer::default().number(entry as isize);
            call(app, None, || link::call(pid, link::kind::COMMAND, &q.0));
        }
        _ => {}
    }
}

pub fn frame(app: &mut App, ctx: &egui::Context, frame: &eframe::Frame) {
    if !app.npp.seen.ready {
        // the plugins of a NotepadEX whose window is gone save their
        // settings: the ones here read them after that
        if crate::leaving::others_work() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            super::popups_frame(app, &mut super::tell);
            return;
        }
        app.npp.seen.ready = true;
        if let Some(npp) = main_hwnd(frame) {
            load_all(app, npp);
        }
        app.npp.seen.dark = app.theme.is_dark();
    }
    if app.npp.host.is_none() {
        super::popups_frame(app, &mut super::tell);
        return;
    }
    guard::alive();
    bury(app, ctx);
    changes(app);
    super::popups_frame(app, &mut super::tell);
    toolbar_textures(app, ctx);
    // the Scintilla windows have the size of the views: plugins measure
    // them (ComparePlus' NavBar divides by their height)
    let rects = [false, true]
        .map(|second| crate::views::shown(app, second).and_then(|i| app.tabs[i].view.screen_rect));
    place::place_views(app, rects, ctx.pixels_per_point());
    call(app, None, || link::catch_up(TOLD));
    // what is typed this frame, for SCN_CHARADDED once the editor has it
    let eol = app.tabs[app.active.min(app.tabs.len() - 1)].doc.eol;
    let held = &app.tabs[app.active.min(app.tabs.len() - 1)]
        .view
        .popups
        .held;
    app.npp.typed = ctx.input(|i| {
        let mut typed = Vec::new();
        for e in held.iter().chain(&i.events) {
            match e {
                egui::Event::Text(t) => typed.extend(t.chars()),
                egui::Event::Key {
                    key: egui::Key::Enter,
                    pressed: true,
                    modifiers,
                    ..
                } if !modifiers.ctrl && !modifiers.alt => typed.extend(eol.as_str().chars()),
                _ => {}
            }
        }
        typed
    });
    app.npp.seen.frames += 1;
    script(app, ctx);
}

/// How long a frame waits until the plugins have dealt with what they were
/// told, all of them together. Those that need longer go on while NotepadEX
/// does, and are not waited for until they are done.
const TOLD: std::time::Duration = std::time::Duration::from_millis(10);

/// How long a frame waits for the plugins that paint, all of them together:
/// what they paint is seen with the text it belongs to then.
const PATIENCE: std::time::Duration = std::time::Duration::from_millis(6);

/// Has the plugins paint on the views that changed ([`ink`]), at the end of
/// a frame.
pub fn paint_views(app: &mut App, ctx: &egui::Context) {
    let Some(h) = app.npp.host.as_ref() else {
        return;
    };
    let sci = h.sci;
    let places = [0, 1].map(|view| {
        h.cover
            .place(view)
            .filter(|_| !place::is_replaced(app, view))
    });
    ink::look(app, places);
    let all = targets(app);
    let mut inside = Vec::new();
    let mut apart = Vec::new();
    for t in &all {
        match t {
            Target::Inside(index, f, _) => inside.push((*index, *f)),
            Target::Apart(pid) => apart.push(*pid),
        }
    }
    let ink = &mut app.npp.ink;
    let mut soon = None;
    for pid in apart {
        match ink.due(pid) {
            Some(d) if d.is_zero() => link::paint(pid),
            d => soon = d.into_iter().chain(soon).min(),
        }
    }
    let mut waited = ink.awaited();
    waited.retain(|pid| !link::is_behind(*pid));
    if !waited.is_empty() {
        call(app, None, || link::serve(&waited, PATIENCE));
    }
    if !inside.is_empty() {
        let ink = &mut app.npp.ink;
        let due = ink.due(ink::INSIDE);
        if due.is_some_and(|d| d.is_zero()) {
            let views = ink.views(ink::INSIDE);
            let to = ink_window::Windows { sci, apart: None };
            let mut painted = |view: usize| {
                for (index, f) in &inside {
                    let _calling = guard::Calling::new(Some(*index));
                    let mut n = ScNotification::new(sci[view], 0, SCN_PAINTED);
                    // SAFETY: as in `notify`.
                    unsafe { f(&raw mut n) };
                }
            };
            // SAFETY: the host's windows; plugins find the App by `call`.
            let done = call(app, None, || unsafe {
                ink_window::cycle(&to, views, &mut painted)
            });
            let r = &mut Reader(&done.message.0);
            if app.npp.ink.take(ctx, ink::INSIDE, r).is_none() {
                ink_window::send_anew();
            }
            if let Some(d) = done.again {
                // the view stays as it is, but it was not tried
                app.npp.ink.again_after(ink::INSIDE, d);
                soon = soon.into_iter().chain([d]).min();
            }
        } else {
            soon = soon.into_iter().chain(due).min();
        }
    }
    if let Some(d) = soon {
        ctx.request_repaint_after(d);
    }
}

/// Development hook: NOTEPADEX_PLUGIN_RUN="Plugin>Entry|Plugin>Entry" runs
/// those menu entries, one a frame from the fifth frame on, and
/// NOTEPADEX_PLUGIN_LOG=<file> writes what happened (the documents' text,
/// the messages no one answered) to a file after each.
fn script(app: &mut App, ctx: &egui::Context) {
    let Ok(spec) = std::env::var("NOTEPADEX_PLUGIN_RUN") else {
        return;
    };
    let steps: Vec<&str> = spec.split('|').filter(|s| !s.is_empty()).collect();
    let frame = app.npp.seen.frames as usize;
    if frame >= 5 + steps.len() * 3 {
        return;
    }
    if frame < 5 || !(frame - 5).is_multiple_of(3) {
        ctx.request_repaint();
        return;
    }
    let step = steps[(frame - 5) / 3];
    let (plugin, entry) = step.split_once('>').unwrap_or((step, ""));
    let id = app.npp.host.as_ref().and_then(|h| {
        h.commands.iter().find_map(|(id, pi, fi)| {
            let p = &h.plugins[*pi];
            let name = p.items[*fi].name.replace('&', "");
            let pname = p.name.replace('&', "");
            (pname.eq_ignore_ascii_case(&plugin.replace('&', ""))
                && name.trim().starts_with(&entry.replace('&', "")))
            .then_some(*id)
        })
    });
    let mut log = format!("step {step}: ");
    match id {
        Some(id) => {
            run(app, ctx, id);
            log.push_str(&format!("ran command {id}\n"));
        }
        None if step.starts_with("open:") => {
            crate::opening::open_now(app, Path::new(&step[5..]));
            log.push_str("opened\n");
        }
        None => log.push_str("no such entry\n"),
    }
    if let Ok(path) = std::env::var("NOTEPADEX_PLUGIN_LOG") {
        use std::io::Write as _;
        if let Some(h) = &app.npp.host {
            for p in &h.plugins {
                let entries: Vec<String> = p
                    .items
                    .iter()
                    .map(|i| i.name.clone())
                    .filter(|n| !n.is_empty())
                    .collect();
                log.push_str(&format!(
                    "plugin {} ({}): {}\n",
                    p.name,
                    p.module,
                    entries.join(" | ")
                ));
            }
            for (p, e) in &h.failures {
                log.push_str(&format!("failed {}: {e}\n", p.display()));
            }
            for p in &h.panels {
                let open = app.panels.is_open(crate::panels::Panel::Npp(p.number));
                log.push_str(&format!("panel {} open={open}\n", p.name));
            }
        }
        let mut un: Vec<_> = app.npp.unanswered.iter().collect();
        un.sort();
        log.push_str(&format!("unanswered: {un:?}\n"));
        for t in &app.tabs {
            log.push_str(&format!("--- {} ---\n{}\n", t.name(), t.doc.text()));
        }
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = f.write_all(log.as_bytes());
        }
    }
    ctx.request_repaint();
}

/// What changed since the last frame, told to the plugins.
fn changes(app: &mut App) {
    let buffers: Vec<(usize, Option<PathBuf>, bool, u32)> = (0..app.tabs.len())
        .filter(|i| !app.tabs[*i].split.shadow)
        .map(|i| {
            let t = &app.tabs[i];
            (
                super::buffer_id(app, i),
                t.doc.path.clone(),
                t.doc.is_dirty(),
                crate::lsp::language_of(app, i).lang_type as u32,
            )
        })
        .collect();
    let old = std::mem::take(&mut app.npp.seen.buffers);
    // documents opened and closed
    for b in &buffers {
        if !old.iter().any(|o| o.0 == b.0) && b.1.is_some() {
            notify_npp(app, NPPN_FILEOPENED, b.0);
        }
    }
    for o in &old {
        if !buffers.iter().any(|b| b.0 == o.0) {
            notify_npp(app, NPPN_FILEBEFORECLOSE, o.0);
            notify_npp(app, NPPN_FILECLOSED, o.0);
            app.npp.docs.remove(&((o.0 - 1) as u64));
        }
    }
    let active = super::buffer_id(app, app.active.min(app.tabs.len() - 1));
    let view = app.tabs[app.active.min(app.tabs.len() - 1)].split.is_sub() as usize;
    if active != app.npp.seen.active {
        app.npp.seen.active = active;
        notify_npp(app, NPPN_BUFFERACTIVATED, active);
    } else if let Some(o) = old.iter().find(|o| o.0 == active) {
        if let Some(b) = buffers.iter().find(|b| b.0 == active) {
            if o.3 != b.3 {
                notify_npp(app, NPPN_LANGCHANGED, active);
            }
            if o.2 != b.2 {
                let code = if b.2 {
                    SCN_SAVEPOINTLEFT
                } else {
                    SCN_SAVEPOINTREACHED
                };
                notify_sci(
                    app,
                    view,
                    ScNotification::new(std::ptr::null_mut(), 0, code),
                );
            }
        }
    }
    app.npp.seen.buffers = buffers;
    modified(app);
    // the text or the selection of the active document
    let doc = &app.tabs[app.active.min(app.tabs.len() - 1)].doc;
    let (revision, sel) = (doc.revision(), (doc.sel.anchor, doc.sel.caret));
    let mut updated = 0;
    if revision != app.npp.seen.revision {
        updated |= SC_UPDATE_CONTENT;
    }
    if sel != app.npp.seen.sel {
        updated |= SC_UPDATE_SELECTION;
    }
    app.npp.seen.revision = revision;
    app.npp.seen.sel = sel;
    if updated != 0 {
        let mut n = ScNotification::new(std::ptr::null_mut(), 0, SCN_UPDATEUI);
        n.updated = updated as i32;
        notify_sci(app, view, n);
    }
    let dark = app.theme.is_dark();
    if dark != app.npp.seen.dark {
        app.npp.seen.dark = dark;
        notify_npp(app, NPPN_DARKMODECHANGED, 0);
    }
}

/// `SCN_MODIFIED` for the edits of the documents the views show, and
/// `SCN_CHARADDED` for what was typed into them.
fn modified(app: &mut App) {
    let mut typed = std::mem::take(&mut app.npp.typed);
    // what waits for a chosen entry to be written is not typed yet
    let held = &app.tabs[app.active.min(app.tabs.len() - 1)]
        .view
        .popups
        .held;
    for e in held {
        if let egui::Event::Text(t) = e {
            for c in t.chars() {
                if let Some(at) = typed.iter().rposition(|x| *x == c) {
                    typed.remove(at);
                }
            }
        }
    }
    for view in 0..2 {
        let Some(i) = crate::views::shown(app, view == 1) else {
            continue;
        };
        let h = match (app.tabs[i].split.shadow, app.tabs[i].split.twin) {
            (true, Some(twin)) => app.tabs.iter().position(|t| t.id == twin).unwrap_or(i),
            _ => i,
        };
        let id = app.tabs[h].id;
        let data = app.npp.docs.entry(id).or_default();
        let mods = data.modifications(&mut app.tabs[h].doc);
        if mods.is_empty() {
            continue;
        }
        let how = match app.tabs[h].doc.last_step() {
            nex_core::StepKind::Edit => SC_PERFORMED_USER,
            nex_core::StepKind::Undo => SC_PERFORMED_UNDO,
            nex_core::StepKind::Redo => SC_PERFORMED_REDO,
        };
        let mask = app.npp.views[view].mod_event_mask;
        let mut inserted = Vec::new();
        for m in &mods {
            let kind = if m.inserted {
                SC_MOD_INSERTTEXT
            } else {
                SC_MOD_DELETETEXT
            };
            if m.inserted {
                inserted.extend_from_slice(&m.text);
            }
            if mask & kind == 0 {
                continue;
            }
            let mut n = ScNotification::new(std::ptr::null_mut(), 0, SCN_MODIFIED);
            n.position = m.position as isize;
            n.modification_type = (kind | how) as i32;
            n.text = m.text.as_ptr();
            n.length = m.text.len() as isize;
            n.lines_added = m.lines_added;
            n.line = m.line as isize;
            notify_sci(app, view, n);
        }
        // typed into the active view: the characters the edits brought
        let active_view = app.tabs[app.active.min(app.tabs.len() - 1)].split.is_sub() as usize;
        if view == active_view && !typed.is_empty() {
            let inserted = String::from_utf8_lossy(&inserted);
            for &c in &typed {
                if inserted.contains(c) {
                    let mut n = ScNotification::new(std::ptr::null_mut(), 0, SCN_CHARADDED);
                    n.ch = c as i32;
                    app.npp.views[view].char_added = true;
                    notify_sci(app, view, n);
                    app.npp.views[view].char_added = false;
                }
            }
        }
    }
}

pub fn saving(app: &mut App, index: usize, saved: Option<bool>) {
    if app.npp.host.is_none() || index >= app.tabs.len() {
        return;
    }
    let id = super::buffer_id(app, index);
    match saved {
        None => notify_npp(app, NPPN_FILEBEFORESAVE, id),
        Some(true) => notify_npp(app, NPPN_FILESAVED, id),
        Some(false) => {}
    }
}

pub fn shutdown(app: &mut App) {
    if app.npp.host.is_none() {
        return;
    }
    {
        // some save which of their panels are open by asking Windows what
        // can be seen
        let _seem = crate::os_window::seem_visible();
        notify_npp(app, NPPN_BEFORESHUTDOWN, 0);
        notify_npp(app, NPPN_SHUTDOWN, 0);
    }
    guard::stop();
    call(app, None, link::quit);
    unregister();
}

/// The plugins' submenus, drawn from the Plugins menu (`HMENU`) as it is
/// now: plugins may have checked, renamed or added entries.
pub fn menu(app: &App, ui: &mut egui::Ui, clicked: &mut Option<i32>) {
    let Some(h) = &app.npp.host else { return };
    if h.plugins.is_empty() {
        return;
    }
    ui.separator();
    ui.add_enabled(
        false,
        egui::Button::new(crate::native_lang::npp_plugins_heading()),
    );
    menu_items(app, h.plugins_menu, ui, clicked);
}

/// An entry of a menu of the host.
struct HostItem {
    /// Without its mnemonic and its shortcut; empty for a separator.
    label: String,
    keys: Option<String>,
    info: MENUITEMINFOW,
}

fn host_items(menu: HMENU) -> Vec<HostItem> {
    // SAFETY: reading a menu of the host (or one a plugin added to it).
    let n = unsafe { GetMenuItemCount(menu) };
    let mut out = Vec::new();
    for i in 0..n.max(0) as u32 {
        let mut text = [0u16; 256];
        // SAFETY: as above; the text buffer is as long as cch says.
        let info = unsafe {
            let mut info: MENUITEMINFOW = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<MENUITEMINFOW>() as u32;
            info.fMask = MIIM_FTYPE | MIIM_STATE | MIIM_ID | MIIM_SUBMENU | MIIM_STRING;
            info.dwTypeData = text.as_mut_ptr();
            info.cch = text.len() as u32 - 1;
            if GetMenuItemInfoW(menu, i, 1, &mut info) == 0 {
                continue;
            }
            // the buffer ends with this turn of the loop
            info.dwTypeData = std::ptr::null_mut();
            info
        };
        let len = text.iter().position(|c| *c == 0).unwrap_or(text.len());
        let full = String::from_utf16_lossy(&text[..len]);
        // "Name\tCtrl+Alt+K": the shortcut after a tab
        let (label, keys) = match full.split_once('\t') {
            Some((a, b)) => (a, Some(b.to_string())),
            None => (full.as_str(), None),
        };
        out.push(HostItem {
            label: nex_rc::strip_mnemonic(label),
            keys,
            info,
        });
    }
    out
}

/// The commands of the plugins, for the command palette.
pub fn palette_entries(app: &App) -> Vec<(String, i32)> {
    fn walk(menu: HMENU, path: &str, out: &mut Vec<(String, i32)>) {
        for item in host_items(menu) {
            if item.info.fType & MFT_SEPARATOR != 0 {
                continue;
            }
            let label = format!("{path}: {}", item.label);
            if item.info.hSubMenu.is_null() {
                out.push((label, item.info.wID as i32));
            } else {
                walk(item.info.hSubMenu, &label, out);
            }
        }
    }
    let mut out = Vec::new();
    if let Some(h) = app.npp.host.as_ref().filter(|h| !h.plugins.is_empty()) {
        walk(h.plugins_menu, "Plugins", &mut out);
    }
    out
}

/// The plugin and the name of a command, as the plugin gave them.
pub fn command_name(app: &App, id: i32) -> Option<String> {
    let h = app.npp.host.as_ref()?;
    let (_, pi, fi) = h.commands.iter().find(|(c, ..)| *c == id)?;
    let p = &h.plugins[*pi];
    let name = nex_rc::strip_mnemonic(&p.items[*fi].name);
    Some(format!("Plugins: {}: {name}", p.name))
}

fn menu_items(app: &App, menu: HMENU, ui: &mut egui::Ui, clicked: &mut Option<i32>) {
    for HostItem { label, keys, info } in host_items(menu) {
        if info.fType & MFT_SEPARATOR != 0 {
            ui.separator();
            continue;
        }
        if !info.hSubMenu.is_null() {
            ui.scroll_menu_button(label, |ui| menu_items(app, info.hSubMenu, ui, clicked));
            continue;
        }
        let id = info.wID as i32;
        let checked = info.fState & MFS_CHECKED != 0;
        let enabled = info.fState & (MFS_DISABLED | MFS_GRAYED) == 0;
        let mut button = egui::Button::new(if checked {
            format!("✔ {label}")
        } else {
            label
        });
        if let Some(s) = app.shortcut_text(id).or(keys) {
            button = button.shortcut_text(s);
        }
        if ui.add_enabled(enabled, button).clicked() {
            *clicked = Some(id);
        }
    }
}

impl NppPlugins {
    /// The host's main window, once plugins are loaded.
    #[allow(dead_code)]
    pub fn hwnd(&self) -> Option<HWND> {
        self.host.as_ref().map(|h| h.npp)
    }
}

/// `SetFocus` on the main window (a plugin's dialog gives it back).
#[allow(dead_code)]
pub fn focus_main(app: &App) {
    if let Some(h) = &app.npp.host {
        // SAFETY: the main window.
        unsafe { SetFocus(h.npp) };
    }
}

/// `sessionInfo` of `NPPM_SAVESESSION`.
#[repr(C)]
pub struct SessionInfo {
    pub path: *const u16,
    pub nb_file: i32,
    pub files: *const *const u16,
}
