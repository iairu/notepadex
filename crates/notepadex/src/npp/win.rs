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
use super::{NppPlugins, ID_DYNAMIC, ID_DYNAMIC_LAST, ID_FIRST, ID_LAST};
use crate::app::App;
use std::cell::Cell;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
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

/// The notifications of Docking.h: `DMN_CLOSE` tells a panel it was closed.
pub const DMN_FIRST: u32 = 1050;
pub const DMN_CLOSE: u32 = DMN_FIRST + 1;

// ----- a loaded plugin -----------------------------------------------------

pub struct Plugin {
    /// "NppJSONViewer.dll".
    pub module: String,
    /// What getName says: the name of its submenu.
    pub name: String,
    pub path: PathBuf,
    #[allow(dead_code)]
    lib: HMODULE,
    be_notified: BeNotified,
    message_proc: MessageProc,
    funcs: *mut FuncItem,
    count: usize,
    /// Its submenu in the Plugins menu.
    pub menu: HMENU,
}

impl Plugin {
    fn funcs(&self) -> &[FuncItem] {
        if self.funcs.is_null() {
            return &[];
        }
        // SAFETY: getFuncsArray gave `count` items that live as long as the
        // DLL does (it is never unloaded).
        unsafe { std::slice::from_raw_parts(self.funcs, self.count) }
    }

    fn funcs_mut(&mut self) -> &mut [FuncItem] {
        if self.funcs.is_null() {
            return &mut [];
        }
        // SAFETY: as in `funcs`.
        unsafe { std::slice::from_raw_parts_mut(self.funcs, self.count) }
    }
}

/// A plugin panel (`NPPM_DMMREGASDCKDLG`), shown in a floating frame of
/// its own.
pub struct Panel {
    pub client: HWND,
    pub frame: HWND,
    pub name: String,
    pub module: String,
    #[allow(dead_code)]
    pub dlg_id: i32,
    pub visible: bool,
}

/// A toolbar button a plugin added (`NPPM_ADDTOOLBARICON_FORDARKMODE`).
#[allow(dead_code)]
pub struct ToolbarIcon {
    pub cmd: i32,
    pub bitmap: *mut c_void,
    pub icon: *mut c_void,
    pub icon_dark: *mut c_void,
}

/// The plugins and the windows they see.
pub struct Host {
    pub npp: HWND,
    pub sci: [HWND; 2],
    pub plugins: Vec<Plugin>,
    /// The Plugins menu: a submenu per plugin.
    pub plugins_menu: HMENU,
    /// A menu bar holding the Plugins menu (`NPPM_GETMENUHANDLE`).
    pub main_menu: HMENU,
    /// Command id to (plugin, entry).
    pub commands: Vec<(i32, usize, usize)>,
    pub next_dynamic: i32,
    pub next_marker: i32,
    pub next_indicator: i32,
    /// DLLs that would not load, and why.
    pub failures: Vec<(PathBuf, String)>,
    pub panels: Vec<Panel>,
    pub toolbar: Vec<ToolbarIcon>,
    /// `NPPM_MODELESSDIALOG`.
    pub modeless: Vec<HWND>,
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

/// Runs `f`, a call into a plugin, with the App reachable by the messages
/// the plugin sends meanwhile. `f` must not touch `app` itself.
pub fn call<R>(app: &mut App, f: impl FnOnce() -> R) -> R {
    let p = app as *mut App;
    let prev = CALLING.with(|c| c.replace(p));
    let r = f();
    CALLING.with(|c| c.set(prev));
    r
}

/// Runs `f` with the App, if it can be reached now.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    let calling = CALLING.with(|c| c.replace(std::ptr::null_mut()));
    if !calling.is_null() {
        // SAFETY: `call` put it there from a `&mut App` that is not used
        // until the call returns; taking it out makes sure only this
        // message uses it (a call into a plugin from `f` puts it back).
        let r = f(unsafe { &mut *calling });
        CALLING.with(|c| c.set(calling));
        return Some(r);
    }
    let boxed = BOXED.with(|b| b.get());
    if boxed.is_null() || IN_UI.with(|f| f.get()) || ACTIVE.with(|a| a.get()) {
        return None;
    }
    ACTIVE.with(|a| a.set(true));
    // SAFETY: eframe is not running the App (IN_UI is false) and no other
    // message is using it (ACTIVE), so this is the only reference.
    let r = f(unsafe { &mut *boxed });
    ACTIVE.with(|a| a.set(false));
    Some(r)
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

fn hinstance() -> HMODULE {
    // SAFETY: the module of the program itself.
    unsafe { GetModuleHandleW(std::ptr::null()) }
}

/// Whether the main window answers `msg` for plugins.
fn is_npp_message(msg: u32) -> bool {
    (NPPMSG..NPPMSG + 200).contains(&msg) || (RUNCOMMAND_USER..RUNCOMMAND_USER + 100).contains(&msg)
}

/// The window procedure of the main window, before winit's.
unsafe extern "system" fn main_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if is_npp_message(msg) {
        return with_app(|app| super::host::nppm(app, msg, w, l)).unwrap_or(0);
    }
    // a menu command (lParam 0: not from a control), as plugins send them
    if msg == WM_COMMAND && l == 0 && (w >> 16) & 0xFFFF <= 1 {
        let id = (w & 0xFFFF) as i32;
        if with_app(|app| super::host::command(app, id)).is_some() {
            return 0;
        }
    }
    let old = OLD_PROC.load(std::sync::atomic::Ordering::Relaxed);
    // SAFETY: `old` is the window procedure the window had.
    let old: WNDPROC = std::mem::transmute::<isize, WNDPROC>(old);
    CallWindowProcW(old, hwnd, msg, w, l)
}

/// The window procedure of the two Scintilla windows.
unsafe extern "system" fn sci_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let view = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as usize;
    match msg {
        SCI_GETDIRECTFUNCTION => direct as *const () as isize,
        SCI_GETDIRECTSTATUSFUNCTION => direct_status as *const () as isize,
        SCI_GETDIRECTPOINTER => view as isize + 1,
        2000..=4999 => with_app(|app| super::sci_message(app, view, msg, w, l)).unwrap_or(0),
        // the focus goes to the editor of NotepadEX instead
        WM_SETFOCUS => {
            let parent = GetParent(hwnd);
            with_app(|app| {
                if let Some(i) = crate::views::shown(app, view == 1) {
                    app.activate(i);
                }
            });
            SetFocus(parent);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

/// `SCI_GETDIRECTFUNCTION`: the function plugins call instead of sending
/// messages; `ptr` is what `SCI_GETDIRECTPOINTER` gave (the view + 1).
pub unsafe extern "C" fn direct(ptr: isize, msg: u32, w: usize, l: isize) -> isize {
    let view = (ptr - 1).max(0) as usize;
    with_app(|app| super::sci_message(app, view, msg, w, l)).unwrap_or(0)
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

/// `NPPM_CREATESCINTILLAHANDLE`: a Scintilla window for a plugin, with a
/// document of its own (it is not drawn).
pub fn create_sci(app: &mut App, parent: HWND) -> HWND {
    let Some(host) = app.npp.host.as_ref() else {
        return std::ptr::null_mut();
    };
    let parent = if parent.is_null() { host.npp } else { parent };
    let view = 2 + app.npp.extra.len();
    let class = wide(SCI_CLASS);
    // SAFETY: a hidden child window.
    let h = unsafe {
        let h = CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            WS_CHILD | WS_CLIPSIBLINGS,
            0,
            0,
            0,
            0,
            parent,
            std::ptr::null_mut(),
            hinstance(),
            std::ptr::null(),
        );
        SetWindowLongPtrW(h, GWLP_USERDATA, view as isize);
        h
    };
    let id = u64::MAX - 1 - app.npp.extra.len() as u64;
    app.npp
        .extra
        .push((super::blank_tab(id), Default::default()));
    h
}

/// The window procedure of a floating plugin panel's frame.
unsafe extern "system" fn panel_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_SIZE => {
            let child = GetWindow(hwnd, GW_CHILD);
            if !child.is_null() {
                let mut r: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut r);
                MoveWindow(child, 0, 0, r.right - r.left, r.bottom - r.top, 1);
            }
            0
        }
        WM_CLOSE => {
            ShowWindow(hwnd, SW_HIDE);
            let child = GetWindow(hwnd, GW_CHILD);
            with_app(|app| {
                if let Some(h) = app.npp.host.as_mut() {
                    if let Some(p) = h.panels.iter_mut().find(|p| p.frame == hwnd) {
                        p.visible = false;
                    }
                }
            });
            if !child.is_null() {
                // the plugin unchecks its menu entry
                let mut nm = NotifyHeader {
                    hwnd_from: child,
                    id_from: 0,
                    code: DMN_CLOSE,
                };
                SendMessageW(child, WM_NOTIFY, 0, &mut nm as *mut _ as isize);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

const SCI_CLASS: &str = "Scintilla";
const PANEL_CLASS: &str = "NotepadEXPluginPanel";

fn register_classes() {
    let sci = wide(SCI_CLASS);
    let panel = wide(PANEL_CLASS);
    // SAFETY: plain window class registrations; registering twice fails
    // harmlessly.
    unsafe {
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(sci_proc);
        wc.hInstance = hinstance();
        wc.lpszClassName = sci.as_ptr();
        RegisterClassW(&wc);
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(panel_proc);
        wc.hInstance = hinstance();
        wc.lpszClassName = panel.as_ptr();
        wc.hCursor = LoadCursorW(std::ptr::null_mut(), IDC_ARROW);
        wc.hbrBackground =
            (windows_sys::Win32::Graphics::Gdi::COLOR_BTNFACE + 1) as usize as *mut c_void;
        RegisterClassW(&wc);
    }
}

impl Host {
    /// Makes the windows plugins talk to, on the main window `npp`.
    fn new(npp: HWND) -> Host {
        register_classes();
        let class = wide(SCI_CLASS);
        let sci = [0usize, 1].map(|view| {
            // SAFETY: a hidden child window of the main window.
            unsafe {
                let h = CreateWindowExW(
                    0,
                    class.as_ptr(),
                    std::ptr::null(),
                    WS_CHILD | WS_CLIPSIBLINGS,
                    0,
                    0,
                    0,
                    0,
                    npp,
                    std::ptr::null_mut(),
                    hinstance(),
                    std::ptr::null(),
                );
                SetWindowLongPtrW(h, GWLP_USERDATA, view as isize);
                h
            }
        });
        // SAFETY: the main window's procedure is replaced by one that
        // hands everything it does not answer to the old one.
        unsafe {
            let old = SetWindowLongPtrW(npp, GWLP_WNDPROC, main_proc as *const () as isize);
            OLD_PROC.store(old, std::sync::atomic::Ordering::Relaxed);
        }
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
        }
    }

    pub fn data(&self) -> NppData {
        NppData {
            npp: self.npp,
            sci_main: self.sci[0],
            sci_second: self.sci[1],
        }
    }

    /// Loads one plugin DLL, as `PluginsManager::loadPluginFromPath` does.
    fn load(data: NppData, path: &Path) -> Result<Plugin, String> {
        if !is_x64(path) {
            return Err("Cannot load 32-bit plugin.".into());
        }
        let module = path
            .file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default();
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
            Ok(Plugin {
                module,
                name,
                path: path.to_path_buf(),
                lib,
                be_notified,
                message_proc,
                funcs,
                count: count as usize,
                menu: std::ptr::null_mut(),
            })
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
            let menu = p.menu;
            for (fi, f) in p.funcs_mut().iter_mut().enumerate() {
                if id > ID_LAST {
                    break;
                }
                f.cmd_id = id;
                self.commands.push((id, pi, fi));
                // SAFETY: the name is a wchar_t[64] of the plugin.
                unsafe {
                    if f.func.is_none() {
                        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
                    } else {
                        let mut name = f.name;
                        name[MENU_ITEM_SIZE - 1] = 0;
                        AppendMenuW(menu, MF_STRING, id as usize, name.as_ptr());
                        if f.init_check {
                            CheckMenuItem(menu, id as u32, MF_BYCOMMAND | MF_CHECKED);
                        }
                    }
                    if let Some(k) = f.shortcut.as_ref() {
                        if k.key != 0 && f.func.is_some() {
                            keys.push((id, *k));
                        }
                    }
                }
                id += 1;
            }
        }
        let name = wide("&Plugins");
        // SAFETY: menus owned by the host.
        unsafe {
            AppendMenuW(
                self.main_menu,
                MF_POPUP | MF_STRING,
                self.plugins_menu as usize,
                name.as_ptr(),
            );
        }
        keys
    }

    /// The window of the frame of a panel, made the first time.
    pub fn panel_frame(&mut self, data: &DockData) -> HWND {
        let class = wide(PANEL_CLASS);
        // SAFETY: the plugin gave its panel's data.
        unsafe {
            let name = from_wide(data.name);
            let module = from_wide(data.module_name);
            let title = wide(&name);
            let frame = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                320,
                480,
                self.npp,
                std::ptr::null_mut(),
                hinstance(),
                std::ptr::null(),
            );
            let style = GetWindowLongPtrW(data.client, GWL_STYLE);
            SetWindowLongPtrW(
                data.client,
                GWL_STYLE,
                (style & !(WS_POPUP as isize) & !(WS_CAPTION as isize)) | WS_CHILD as isize,
            );
            SetParent(data.client, frame);
            let mut r: RECT = std::mem::zeroed();
            GetClientRect(frame, &mut r);
            MoveWindow(data.client, 0, 0, r.right, r.bottom, 1);
            self.panels.push(Panel {
                client: data.client,
                frame,
                name,
                module,
                dlg_id: data.dlg_id,
                visible: false,
            });
            frame
        }
    }

    pub fn show_panel(&mut self, client: HWND, show: bool) {
        if let Some(p) = self.panels.iter_mut().find(|p| p.client == client) {
            p.visible = show;
            // SAFETY: windows of the panel.
            unsafe {
                ShowWindow(p.client, if show { SW_SHOW } else { SW_HIDE });
                ShowWindow(p.frame, if show { SW_SHOW } else { SW_HIDE });
            }
        }
    }
}

/// Whether a DLL is for x64, as this program is.
fn is_x64(path: &Path) -> bool {
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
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
    if std::env::var_os("NOTEPADEX_NO_PLUGINS").is_some() {
        return;
    }
    let paths = super::find_plugins(&super::plugin_dirs());
    if paths.is_empty() {
        return;
    }
    let _ = std::fs::create_dir_all(super::config_dir());
    app.npp.host = Some(Host::new(npp));
    for path in paths {
        let Some(data) = app.npp.host.as_ref().map(|h| h.data()) else {
            return;
        };
        // setInfo may send messages, which need the App
        let loaded = call(app, || Host::load(data, &path));
        let Some(host) = app.npp.host.as_mut() else {
            return;
        };
        match loaded {
            Ok(p) => host.plugins.push(p),
            Err(e) => host.failures.push((path, e)),
        }
    }
    let keys = app
        .npp
        .host
        .as_mut()
        .map(|h| h.build_menus())
        .unwrap_or_default();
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
    notify_npp(app, NPPN_READY, 0);
}

/// Tells every plugin `n` (beNotified).
pub fn notify(app: &mut App, n: &mut ScNotification) {
    let fns: Vec<BeNotified> = match &app.npp.host {
        Some(h) => h.plugins.iter().map(|p| p.be_notified).collect(),
        None => return,
    };
    for f in fns {
        // SAFETY: the plugin's beNotified, with a notification that lives
        // for the call.
        call(app, || unsafe { f(n as *mut ScNotification) });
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
    notify(app, &mut n);
}

/// Calls `messageProc` of every plugin; the first that answers wins.
pub fn relay(app: &mut App, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let fns: Vec<MessageProc> = match &app.npp.host {
        Some(h) => h.plugins.iter().map(|p| p.message_proc).collect(),
        None => return 0,
    };
    for f in fns {
        // SAFETY: the plugin's messageProc.
        let r = call(app, || unsafe { f(msg, w, l) });
        if r != 0 {
            return r;
        }
    }
    0
}

/// `NPPM_MSGTOPLUGIN`: `messageProc` of the plugin called `module`.
pub fn message_to(app: &mut App, module: &str, msg: u32, w: WPARAM, l: LPARAM) -> bool {
    let f = app.npp.host.as_ref().and_then(|h| {
        h.plugins
            .iter()
            .find(|p| p.module.eq_ignore_ascii_case(module))
            .map(|p| p.message_proc)
    });
    match f {
        Some(f) => {
            // SAFETY: the plugin's messageProc.
            call(app, || unsafe { f(msg, w, l) });
            true
        }
        None => false,
    }
}

pub fn run(app: &mut App, _ctx: &egui::Context, id: i32) {
    if (ID_DYNAMIC..=ID_DYNAMIC_LAST).contains(&id) {
        // commands plugins allocated are theirs to answer
        relay(app, WM_COMMAND, id as usize, 0);
        return;
    }
    let func = app.npp.host.as_ref().and_then(|h| {
        let (_, pi, fi) = h.commands.iter().find(|(c, _, _)| *c == id)?;
        h.plugins[*pi].funcs().get(*fi)?.func
    });
    if let Some(f) = func {
        // SAFETY: the plugin's command.
        call(app, || unsafe { f() });
    }
}

pub fn frame(app: &mut App, ctx: &egui::Context, frame: &eframe::Frame) {
    if !app.npp.seen.ready {
        app.npp.seen.ready = true;
        if let Some(npp) = main_hwnd(frame) {
            load_all(app, npp);
        }
        app.npp.seen.dark = app.theme.is_dark();
    }
    if app.npp.host.is_none() {
        return;
    }
    changes(app);
    // what is typed this frame, for SCN_CHARADDED once the editor has it
    let eol = app.tabs[app.active.min(app.tabs.len() - 1)].doc.eol;
    app.npp.typed = ctx.input(|i| {
        let mut typed = Vec::new();
        for e in &i.events {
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
    if frame < 5 || frame - 5 >= steps.len() * 3 || !(frame - 5).is_multiple_of(3) {
        ctx.request_repaint();
        return;
    }
    let step = steps[(frame - 5) / 3];
    let (plugin, entry) = step.split_once('>').unwrap_or((step, ""));
    let id = app.npp.host.as_ref().and_then(|h| {
        h.commands.iter().find_map(|(id, pi, fi)| {
            let p = &h.plugins[*pi];
            let name = String::from_utf16_lossy(&p.funcs()[*fi].name);
            let name = name.trim_end_matches('\0').replace('&', "");
            (p.name.eq_ignore_ascii_case(plugin) && name.trim().starts_with(entry)).then_some(*id)
        })
    });
    let mut log = format!("step {step}: ");
    match id {
        Some(id) => {
            run(app, ctx, id);
            log.push_str(&format!("ran command {id}\n"));
        }
        None if step.starts_with("open:") => {
            app.open_path(Path::new(&step[5..]));
            log.push_str("opened\n");
        }
        None => log.push_str("no such entry\n"),
    }
    if let Ok(path) = std::env::var("NOTEPADEX_PLUGIN_LOG") {
        use std::io::Write as _;
        if let Some(h) = &app.npp.host {
            for p in &h.plugins {
                log.push_str(&format!("plugin {} ({})\n", p.name, p.module));
            }
            for (p, e) in &h.failures {
                log.push_str(&format!("failed {}: {e}\n", p.display()));
            }
            for p in &h.panels {
                log.push_str(&format!("panel {} visible={}\n", p.name, p.visible));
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
    let view = app.tabs[app.active.min(app.tabs.len() - 1)].split.sub as usize;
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
    let typed = std::mem::take(&mut app.npp.typed);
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
            n.modification_type = (kind | SC_PERFORMED_USER) as i32;
            n.text = m.text.as_ptr();
            n.length = m.text.len() as isize;
            n.lines_added = m.lines_added;
            n.line = m.line as isize;
            notify_sci(app, view, n);
        }
        // typed into the active view: the characters the edits brought
        let active_view = app.tabs[app.active.min(app.tabs.len() - 1)].split.sub as usize;
        if view == active_view && !typed.is_empty() {
            let inserted = String::from_utf8_lossy(&inserted);
            for &c in &typed {
                if inserted.contains(c) {
                    let mut n = ScNotification::new(std::ptr::null_mut(), 0, SCN_CHARADDED);
                    n.ch = c as i32;
                    notify_sci(app, view, n);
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
    notify_npp(app, NPPN_BEFORESHUTDOWN, 0);
    notify_npp(app, NPPN_SHUTDOWN, 0);
    unregister();
}

/// The plugins' submenus, drawn from the Plugins menu (`HMENU`) as it is
/// now: plugins may have checked, renamed or added entries.
pub fn menu(app: &App, ui: &mut egui::Ui, clicked: &mut Option<i32>) {
    let Some(h) = &app.npp.host else { return };
    if h.plugins.is_empty() {
        return;
    }
    menu_items(app, h.plugins_menu, ui, clicked);
}

fn menu_items(app: &App, menu: HMENU, ui: &mut egui::Ui, clicked: &mut Option<i32>) {
    // SAFETY: reading a menu of the host (or one a plugin added to it).
    let n = unsafe { GetMenuItemCount(menu) };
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
            info
        };
        if info.fType & MFT_SEPARATOR != 0 {
            ui.separator();
            continue;
        }
        let len = text.iter().position(|c| *c == 0).unwrap_or(text.len());
        let full = String::from_utf16_lossy(&text[..len]);
        // "Name\tCtrl+Alt+K": the shortcut after a tab
        let (label, keys) = match full.split_once('\t') {
            Some((a, b)) => (a.to_string(), Some(b.to_string())),
            None => (full, None),
        };
        let label = nex_rc::strip_mnemonic(&label);
        if !info.hSubMenu.is_null() {
            ui.menu_button(label, |ui| menu_items(app, info.hSubMenu, ui, clicked));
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

/// Sizes the hidden Scintilla windows like the views, so that plugins that
/// place a window by them (a list, a tooltip) put it over the text.
#[allow(dead_code)]
pub fn place_views(app: &App, rects: [Option<egui::Rect>; 2], pixels_per_point: f32) {
    let Some(h) = &app.npp.host else { return };
    for (view, r) in rects.iter().enumerate() {
        if let Some(r) = r {
            let p = pixels_per_point;
            // SAFETY: a hidden child window of the host.
            unsafe {
                SetWindowPos(
                    h.sci[view],
                    std::ptr::null_mut(),
                    (r.min.x * p) as i32,
                    (r.min.y * p) as i32,
                    (r.width() * p) as i32,
                    (r.height() * p) as i32,
                    SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW,
                );
            }
        }
    }
}
