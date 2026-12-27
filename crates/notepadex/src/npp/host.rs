//! The `NPPM_*` messages plugins send to the main window, answered as
//! `Notepad_plus::process` (NppBigSwitch.cpp) answers them.

use super::msgs::*;
use super::win::{
    self, from_wide, to_wide, wide, CommunicationInfo, DockData, SessionInfo, ShortcutKey,
    ToolbarIcon,
};
use super::wire::{self, Reader, Writer};
use super::{buffer_id, tab_of_buffer, StatusText, ID_DYNAMIC_LAST};
use crate::app::App;
use crate::resources::cmd;
use std::path::Path;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CheckMenuItem, MF_BYCOMMAND, MF_CHECKED, MF_UNCHECKED,
};

/// `enum winVer`: WV_WIN10.
const WV_WIN10: isize = 14;
const TRUE: isize = 1;
const FALSE: isize = 0;

/// The index of the focused view: 0 main, 1 second.
fn current_view(app: &App) -> usize {
    app.tabs
        .get(app.active.min(app.tabs.len().saturating_sub(1)))
        .is_some_and(|t| t.split.is_sub()) as usize
}

fn active(app: &App) -> usize {
    app.active.min(app.tabs.len().saturating_sub(1))
}

/// The tab at `index` of view `view`.
fn tab_at(app: &App, view: usize, index: usize) -> Option<usize> {
    let range = crate::views::tabs_of(app, view == 1);
    let i = range.start + index;
    (i < range.end).then_some(i)
}

/// View and index of tab `i`.
fn position_of(app: &App, i: usize) -> (usize, usize) {
    let view = app.tabs[i].split.is_sub() as usize;
    (view, i - crate::views::tabs_of(app, view == 1).start)
}

fn path_string(app: &App, i: usize) -> String {
    let t = &app.tabs[i];
    match &t.doc.path {
        Some(p) => p.display().to_string(),
        // an untitled document is known by its name
        None => t.untitled.clone(),
    }
}

/// Notepad++'s `UniMode` of an encoding.
fn uni_mode(e: nex_core::Encoding) -> isize {
    use nex_core::Encoding::*;
    match e {
        Ansi | CodePage(_) => 0,
        Utf8Bom => 1,
        Utf16BeBom => 2,
        Utf16LeBom => 3,
        Utf8 => 4,
    }
}

fn encoding_of(mode: isize) -> Option<nex_core::Encoding> {
    use nex_core::Encoding::*;
    Some(match mode {
        0 => Ansi,
        1 => Utf8Bom,
        2 => Utf16BeBom,
        3 => Utf16LeBom,
        4 => Utf8,
        _ => return None,
    })
}

fn eol_format(e: nex_core::Eol) -> isize {
    match e {
        nex_core::Eol::Windows => 0,
        nex_core::Eol::Mac => 1,
        nex_core::Eol::Unix => 2,
    }
}

fn language_by_type(t: isize) -> Option<&'static nex_core::Language> {
    nex_core::lang::LANGUAGES
        .iter()
        .find(|l| l.lang_type as isize == t)
}

/// Writes a size-checked string: the length when `p` is null, else TRUE
/// or FALSE (the NPPM_GETPLUGINSCONFIGDIR family).
unsafe fn string_or_len(w: WPARAM, l: LPARAM, s: &str) -> LRESULT {
    if l == 0 {
        return s.encode_utf16().count() as isize;
    }
    if s.encode_utf16().count() >= w {
        return FALSE;
    }
    to_wide(l, w, s) as isize
}

/// Writes a string and gives its length (NPPM_GETLANGUAGENAME).
unsafe fn string_len(l: LPARAM, s: &str) -> LRESULT {
    if l != 0 {
        to_wide(l, 0, s);
    }
    s.encode_utf16().count() as isize
}

fn ctx(app: &App) -> Option<egui::Context> {
    app.npp.ctx.clone()
}

fn repaint(app: &App) {
    if let Some(c) = &app.npp.ctx {
        c.request_repaint();
    }
}

/// Runs a menu command of NotepadEX now (NPPM_MENUCOMMAND, WM_COMMAND).
pub fn command(app: &mut App, id: i32) {
    let Some(ctx) = ctx(app) else { return };
    // the bytes are held as ANSI while a plugin edits them: it may ask for
    // that itself
    let i = crate::views::document_index(app, active(app));
    let raw = app
        .npp
        .docs
        .get(&app.tabs[i].id)
        .is_some_and(|d| d.raw.is_some());
    if id == cmd::IDM_FORMAT_ANSI && raw {
        return;
    }
    app.run_command(&ctx, id);
    // the plugin may read the file next
    crate::saving::wait_all(app);
    crate::views::normalize(app);
    repaint(app);
}

/// The current word, or the selection (`getSelectedTextToWChar`).
fn current_word(app: &mut App) -> String {
    let doc = &app.tab().doc;
    if !doc.sel.is_empty() {
        return doc.selected_text();
    }
    let (a, b) = doc.word_at(doc.sel.caret);
    doc.slice(a, b)
}

/// Answers an `NPPM_*` message.
///
/// # Safety
/// The pointers in `w` and `l` are what the message expects.
pub unsafe fn nppm(app: &mut App, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let r = nppm_inner(app, msg, w, l);
    repaint(app);
    r
}

unsafe fn nppm_inner(app: &mut App, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let wi = w as isize;
    match msg {
        // ----- views and documents ----------------------------------------
        NPPM_GETCURRENTSCINTILLA => {
            if let Some(p) = (l as *mut i32).as_mut() {
                *p = current_view(app) as i32;
            }
            TRUE
        }
        NPPM_GETCURRENTVIEW => current_view(app) as isize,
        NPPM_GETCURRENTLANGTYPE => {
            if let Some(p) = (l as *mut i32).as_mut() {
                *p = crate::lsp::language_of(app, active(app)).lang_type as i32;
            }
            TRUE
        }
        NPPM_SETCURRENTLANGTYPE => {
            if let Some(lang) = language_by_type(l) {
                let id = app.tab().id;
                app.lsp.chosen.insert(id, lang);
            }
            TRUE
        }
        NPPM_GETNBOPENFILES => {
            let main = crate::views::tabs_of(app, false).len();
            let sub = crate::views::tabs_of(app, true).len();
            (match l as u32 {
                PRIMARY_VIEW => main,
                SECOND_VIEW => sub,
                _ => main + sub,
            }) as isize
        }
        NPPM_GETOPENFILENAMES_DEPRECATED
        | NPPM_GETOPENFILENAMESPRIMARY_DEPRECATED
        | NPPM_GETOPENFILENAMESSECOND_DEPRECATED => {
            let range = match msg {
                NPPM_GETOPENFILENAMESPRIMARY_DEPRECATED => crate::views::tabs_of(app, false),
                NPPM_GETOPENFILENAMESSECOND_DEPRECATED => crate::views::tabs_of(app, true),
                _ => 0..app.tabs.len(),
            };
            let names = w as *mut *mut u16;
            let mut n = 0;
            for i in range.take(l.max(0) as usize) {
                if names.is_null() {
                    break;
                }
                to_wide(*names.add(n) as isize, 0, &path_string(app, i));
                n += 1;
            }
            n as isize
        }
        NPPM_GETCURRENTDOCINDEX => {
            let view = l as usize;
            match crate::views::shown(app, view == 1) {
                Some(i) => position_of(app, i).1 as isize,
                None => -1,
            }
        }
        NPPM_ACTIVATEDOC => {
            if let Some(i) = tab_at(app, w, l.max(0) as usize) {
                app.activate(i);
                crate::views::normalize(app);
            }
            TRUE
        }
        NPPM_GETCURRENTBUFFERID => buffer_id(app, active(app)) as isize,
        NPPM_GETBUFFERIDFROMPOS => match tab_at(app, l as usize, w) {
            Some(i) => buffer_id(app, i) as isize,
            None => 0,
        },
        NPPM_GETPOSFROMBUFFERID => {
            let found: Vec<usize> = (0..app.tabs.len())
                .filter(|i| buffer_id(app, *i) == w)
                .collect();
            let pick = found
                .iter()
                .find(|i| app.tabs[**i].split.is_sub() as isize == l)
                .or(found.first());
            match pick {
                Some(i) => {
                    let (view, index) = position_of(app, *i);
                    ((view << 30) | index) as isize
                }
                None => -1,
            }
        }
        NPPM_GETFULLPATHFROMBUFFERID => match tab_of_buffer(app, w) {
            Some(i) => string_len(l, &path_string(app, i)),
            None => -1,
        },
        NPPM_SWITCHTOFILE => {
            let path = from_wide(l as *const u16);
            let found = app.tabs.iter().position(|t| {
                t.doc.path.as_deref().is_some_and(|p| same_path(p, &path)) || t.untitled == path
            });
            match found {
                Some(i) => {
                    app.activate(i);
                    crate::views::normalize(app);
                    TRUE
                }
                None => FALSE,
            }
        }
        NPPM_DOOPEN => {
            let path = from_wide(l as *const u16);
            let before = app.tabs.len();
            crate::opening::open_now(app, Path::new(&path));
            crate::views::normalize(app);
            (app.tabs.len() >= before
                && app
                    .tab()
                    .doc
                    .path
                    .as_deref()
                    .is_some_and(|p| same_path(p, &path))) as isize
        }
        NPPM_RELOADFILE => {
            let path = from_wide(l as *const u16);
            match app
                .tabs
                .iter()
                .position(|t| t.doc.path.as_deref().is_some_and(|p| same_path(p, &path)))
            {
                Some(i) => reload(app, i) as isize,
                None => FALSE,
            }
        }
        NPPM_RELOADBUFFERID => match tab_of_buffer(app, w) {
            Some(i) => reload(app, i) as isize,
            None => FALSE,
        },
        NPPM_SAVECURRENTFILE => {
            let i = active(app);
            if !app.tabs[i].doc.is_dirty() {
                return FALSE;
            }
            app.save_tab(i, false) as isize
        }
        NPPM_SAVECURRENTFILEAS => {
            let path = from_wide(l as *const u16);
            crate::saving::wait_all(app);
            let i = active(app);
            if path.is_empty() {
                return FALSE;
            }
            if w != 0 {
                // a copy: the document keeps its file
                return app.tabs[i].doc.write_to(Path::new(&path)).is_ok() as isize;
            }
            let ok = app.tabs[i].doc.save_as(Path::new(&path)).is_ok();
            if ok {
                let id = app.tabs[i].id;
                app.watch.synced(id, path.into());
            }
            ok as isize
        }
        NPPM_SAVEFILE => {
            let path = from_wide(l as *const u16);
            match app
                .tabs
                .iter()
                .position(|t| t.doc.path.as_deref().is_some_and(|p| same_path(p, &path)))
            {
                Some(i) => app.save_tab(i, false) as isize,
                None => FALSE,
            }
        }
        NPPM_SAVEALLFILES => {
            let dirty: Vec<usize> = (0..app.tabs.len())
                .filter(|i| app.tabs[*i].doc.is_dirty())
                .collect();
            let mut any = false;
            for i in dirty {
                any |= app.save_tab(i, false);
            }
            any as isize
        }
        NPPM_MAKECURRENTBUFFERDIRTY => {
            app.doc().mark_dirty();
            TRUE
        }
        NPPM_GETBUFFERLANGTYPE => match tab_of_buffer(app, w) {
            Some(i) => crate::lsp::language_of(app, i).lang_type as isize,
            None => -1,
        },
        NPPM_SETBUFFERLANGTYPE => match (tab_of_buffer(app, w), language_by_type(l)) {
            (Some(i), Some(lang)) => {
                let id = app.tabs[i].id;
                app.lsp.chosen.insert(id, lang);
                TRUE
            }
            _ => FALSE,
        },
        NPPM_GETBUFFERENCODING => match tab_of_buffer(app, w) {
            Some(i) => uni_mode(app.tabs[i].doc.encoding),
            None => -1,
        },
        NPPM_SETBUFFERENCODING => match (tab_of_buffer(app, w), encoding_of(l)) {
            (Some(i), Some(e)) => {
                app.tabs[i].doc.encoding = e;
                TRUE
            }
            _ => FALSE,
        },
        NPPM_GETBUFFERFORMAT => match tab_of_buffer(app, w) {
            Some(i) => eol_format(app.tabs[i].doc.eol),
            None => -1,
        },
        NPPM_SETBUFFERFORMAT => match tab_of_buffer(app, w) {
            Some(i) => {
                let eol = match l {
                    0 => nex_core::Eol::Windows,
                    1 => nex_core::Eol::Mac,
                    2 => nex_core::Eol::Unix,
                    _ => return FALSE,
                };
                app.tabs[i].doc.convert_eol(eol);
                TRUE
            }
            None => FALSE,
        },
        NPPM_ENCODESCI | NPPM_DECODESCI => {
            let Some(i) = Some(w)
                .filter(|w| *w <= 1)
                .and_then(|w| crate::views::shown(app, w == 1))
            else {
                return -1;
            };
            // a save on its way knows the document by its text
            crate::saving::wait_all(app);
            let i = crate::views::document_index(app, i);
            let old = app.tabs[i].doc.encoding;
            let id = app.tabs[i].id;
            let data = app.npp.docs.entry(id).or_default();
            if msg == NPPM_DECODESCI {
                data.decode(&mut app.tabs[i].doc);
                return uni_mode(old);
            }
            data.encode(&mut app.tabs[i].doc);
            uni_mode(app.tabs[i].doc.encoding)
        }
        NPPM_SETUNTITLEDNAME => match tab_of_buffer(app, w) {
            Some(i) if app.tabs[i].doc.path.is_none() => {
                app.tabs[i].untitled = from_wide(l as *const u16);
                TRUE
            }
            _ => FALSE,
        },
        NPPM_GETTABCOLORID => {
            let i = if l == -1 {
                Some(active(app))
            } else {
                tab_at(app, w, l.max(0) as usize)
            };
            match i.and_then(|i| app.tabs[i].colour) {
                Some(c) => c as isize,
                None => -1,
            }
        }

        // ----- the current document's names (RUNCOMMAND_USER) -------------------
        NPPM_GETFULLCURRENTPATH
        | NPPM_GETCURRENTDIRECTORY
        | NPPM_GETFILENAME
        | NPPM_GETNAMEPART
        | NPPM_GETEXTPART => {
            let full = path_string(app, active(app));
            let p = Path::new(&full);
            let s = match msg {
                NPPM_GETFULLCURRENTPATH => full.clone(),
                NPPM_GETCURRENTDIRECTORY => {
                    if app.tab().doc.path.is_some() {
                        p.parent()
                            .map(|d| d.display().to_string())
                            .unwrap_or_default()
                    } else {
                        String::new()
                    }
                }
                NPPM_GETFILENAME => p
                    .file_name()
                    .map(|f| f.to_string_lossy().into_owned())
                    .unwrap_or(full.clone()),
                NPPM_GETNAMEPART => p
                    .file_stem()
                    .map(|f| f.to_string_lossy().into_owned())
                    .unwrap_or(full.clone()),
                _ => p
                    .extension()
                    .map(|e| format!(".{}", e.to_string_lossy()))
                    .unwrap_or_default(),
            };
            to_wide(l, w, &s) as isize
        }
        NPPM_GETCURRENTWORD | NPPM_GETCURRENTLINESTR | NPPM_GETFILENAMEATCURSOR => {
            let s = match msg {
                NPPM_GETCURRENTWORD => current_word(app),
                NPPM_GETCURRENTLINESTR => {
                    let doc = &app.tab().doc;
                    doc.line_text(doc.line_of(doc.sel.caret))
                }
                _ => {
                    // the run of path characters around the caret
                    let doc = &app.tab().doc;
                    let line = doc.line_of(doc.sel.caret);
                    let text: Vec<char> = doc.line_text(line).chars().collect();
                    let at = doc.sel.caret - doc.line_start(line);
                    let ok = |c: char| !c.is_whitespace() && !"\"<>|*?".contains(c);
                    let mut a = at.min(text.len());
                    while a > 0 && ok(text[a - 1]) {
                        a -= 1;
                    }
                    let mut b = at.min(text.len());
                    while b < text.len() && ok(text[b]) {
                        b += 1;
                    }
                    text[a..b].iter().collect()
                }
            };
            to_wide(l, w, &s) as isize
        }
        NPPM_GETCURRENTLINE => {
            let doc = &app.tab().doc;
            doc.line_of(doc.sel.caret) as isize
        }
        NPPM_GETCURRENTCOLUMN => {
            let width = crate::lang_prefs::active_tab_width(app);
            let doc = &app.tab().doc;
            let line = doc.line_of(doc.sel.caret);
            crate::editor::char_col_of(
                &doc.line_text(line),
                doc.sel.caret - doc.line_start(line),
                width,
            ) as isize
        }
        NPPM_GETNPPDIRECTORY | NPPM_GETNPPFULLFILEPATH => {
            let exe = std::env::current_exe().unwrap_or_default();
            let s = if msg == NPPM_GETNPPDIRECTORY {
                exe.parent()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default()
            } else {
                exe.display().to_string()
            };
            to_wide(l, w, &s) as isize
        }

        // ----- folders and versions -------------------------------------------------
        NPPM_GETPLUGINSCONFIGDIR => string_or_len(w, l, &super::config_dir().display().to_string()),
        NPPM_GETPLUGINHOMEPATH => {
            let dir = app
                .npp
                .host
                .as_ref()
                .and_then(|h| {
                    h.plugins
                        .first()
                        .and_then(|p| p.path.parent()?.parent().map(|d| d.to_path_buf()))
                })
                .unwrap_or_else(super::user_plugin_dir);
            string_or_len(w, l, &dir.display().to_string())
        }
        NPPM_GETNPPSETTINGSDIRPATH => {
            string_or_len(w, l, &crate::app::config_dir().display().to_string())
        }
        NPPM_GETSETTINGSONCLOUDPATH => {
            let cloud = crate::prefs::cloud_dir(&crate::app::local_config_dir());
            let s = cloud.map(|p| p.display().to_string()).unwrap_or_default();
            if l == 0 {
                return s.encode_utf16().count() as isize;
            }
            to_wide(l, w, &s);
            s.encode_utf16().count() as isize
        }
        NPPM_GETCURRENTCMDLINE => {
            let line: Vec<String> = std::env::args().skip(1).collect();
            string_or_len(w, l, &line.join(" "))
        }
        NPPM_GETNATIVELANGFILENAME => {
            // English: no nativeLang.xml
            if l != 0 && w > 0 {
                *(l as *mut u8) = 0;
            }
            0
        }
        NPPM_GETNPPVERSION => {
            let (major, minor) = super::NPP_VERSION;
            ((major << 16) | minor) as isize
        }
        NPPM_GETWINDOWSVERSION => WV_WIN10,
        NPPM_GETAPPDATAPLUGINSALLOWED => TRUE,
        NPPM_GETCURRENTNATIVELANGENCODING => 65001,

        // ----- menus, commands and shortcuts -------------------------------------------
        NPPM_GETMENUHANDLE => match &app.npp.host {
            Some(_) if w as u32 == NPPMAINMENU => super::menubar::main_menu(app) as isize,
            Some(h) => h.plugins_menu as isize,
            None => 0,
        },
        NPPM_INTERNAL_GETMENU => super::menubar::main_menu(app) as isize,
        NPPM_SETMENUITEMCHECK => {
            if let Some(h) = &app.npp.host {
                let flag = if l != 0 { MF_CHECKED } else { MF_UNCHECKED };
                CheckMenuItem(h.plugins_menu, w as u32, MF_BYCOMMAND | flag);
            }
            TRUE
        }
        NPPM_MENUCOMMAND => {
            command(app, l as i32);
            TRUE
        }
        NPPM_ALLOCATECMDID | NPPM_ALLOCATEMARKER | NPPM_ALLOCATEINDICATOR => {
            let Some(out) = (l as *mut i32).as_mut() else {
                return FALSE;
            };
            let Some(h) = app.npp.host.as_mut() else {
                return FALSE;
            };
            let n = w as i32;
            let (next, limit) = match msg {
                NPPM_ALLOCATECMDID => (&mut h.next_dynamic, ID_DYNAMIC_LAST + 1),
                NPPM_ALLOCATEMARKER => (&mut h.next_marker, 16),
                _ => (&mut h.next_indicator, 21),
            };
            if n <= 0 || *next + n > limit {
                return FALSE;
            }
            *out = *next;
            *next += n;
            TRUE
        }
        NPPM_GETSHORTCUTBYCMDID => {
            let Some(out) = (l as *mut ShortcutKey).as_mut() else {
                return FALSE;
            };
            match crate::shortcuts::key_of(app, w as i32) {
                Some(s) => {
                    *out = ShortcutKey {
                        ctrl: s.modifiers.ctrl || s.modifiers.command,
                        alt: s.modifiers.alt,
                        shift: s.modifiers.shift,
                        key: crate::shortcuts::vk_of_key(s.logical_key).unwrap_or(0),
                    };
                    TRUE
                }
                None => FALSE,
            }
        }
        NPPM_REMOVESHORTCUTBYCMDID => {
            crate::shortcuts::set_key(app, w as i32, None);
            TRUE
        }
        NPPM_ADDTOOLBARICON_DEPRECATED | NPPM_ADDTOOLBARICON_FORDARKMODE => {
            if let Some(h) = app.npp.host.as_mut() {
                let icons = l as *const *mut std::ffi::c_void;
                if !icons.is_null() {
                    let dark = msg == NPPM_ADDTOOLBARICON_FORDARKMODE;
                    h.toolbar.push(ToolbarIcon {
                        cmd: w as i32,
                        bitmap: *icons,
                        icon: *icons.add(1),
                        icon_dark: if dark {
                            *icons.add(2)
                        } else {
                            std::ptr::null_mut()
                        },
                        images: [None, None],
                    });
                }
            }
            TRUE
        }
        NPPM_MSGTOPLUGIN => {
            let module = from_wide(w as *const u16);
            let info = l as *mut CommunicationInfo;
            if info.is_null() {
                return FALSE;
            }
            win::message_to(app, &module, NPPM_MSGTOPLUGIN, w, l) as isize
        }
        NPPM_GETNBUSERLANG => {
            let n = app.udl.langs.len().saturating_sub(1);
            if let Some(p) = (l as *mut i32).as_mut() {
                *p = cmd::IDM_LANG_USER + 1;
            }
            n as isize
        }
        NPPM_GETCURRENTMACROSTATUS => {
            if app.macros.recording {
                1
            } else {
                0
            }
        }
        NPPM_GETBOOKMARKID => super::sci::MARK_BOOKMARK as isize,

        // ----- the window -------------------------------------------------------------------
        NPPM_SETSTATUSBAR => {
            let part = w;
            if part > 5 || l == 0 {
                return FALSE;
            }
            let i = active(app);
            let doc = &app.tabs[i].doc;
            app.npp.status[part] = Some(StatusText {
                text: from_wide(l as *const u16),
                buffer: buffer_id(app, i),
                revision: doc.revision(),
                caret: doc.sel.caret,
            });
            TRUE
        }
        NPPM_ISDARKMODEENABLED => app.theme.is_dark() as isize,
        NPPM_GETDARKMODECOLORS => {
            if w != 12 * 4 {
                return FALSE;
            }
            let Some(out) = (l as *mut [u32; 12]).as_mut() else {
                return FALSE;
            };
            let t = &app.theme;
            let c = super::colorref;
            *out = [
                c(t.bg),
                c(t.ctrl_bg),
                c(t.hot_bg),
                c(t.dialog_bg),
                c(t.error),
                c(t.text),
                c(t.dim_text),
                c(t.disabled_text),
                c(t.link),
                c(t.edge),
                c(t.hot_edge),
                c(t.line),
            ];
            TRUE
        }
        NPPM_DARKMODESUBCLASSANDTHEME => 0,
        NPPM_GETEDITORDEFAULTFOREGROUNDCOLOR => super::colorref(app.theme.editor.fg) as isize,
        NPPM_GETEDITORDEFAULTBACKGROUNDCOLOR => super::colorref(app.theme.editor.bg) as isize,
        NPPM_GETTOOLBARICONSETCHOICE => 0,
        NPPM_ISAUTOINDENTON => TRUE,
        NPPM_GETEXTERNALLEXERAUTOINDENTMODE => {
            if let Some(p) = (l as *mut i32).as_mut() {
                *p = 0;
            }
            TRUE
        }
        NPPM_HIDETABBAR | NPPM_HIDETOOLBAR | NPPM_HIDEMENU | NPPM_HIDESTATUSBAR => FALSE,
        // NPPM_ALLOCATECMDID and the rest are there
        NPPM_ALLOCATESUPPORTED_DEPRECATED => TRUE,
        NPPM_ISTABBARHIDDEN | NPPM_ISTOOLBARHIDDEN | NPPM_ISMENUHIDDEN | NPPM_ISSTATUSBARHIDDEN => {
            FALSE
        }
        NPPM_SHOWDOCLIST
        | NPPM_ISDOCLISTSHOWN
        | NPPM_DOCLISTDISABLEEXTCOLUMN
        | NPPM_DOCLISTDISABLEPATHCOLUMN => FALSE,
        NPPM_SETSMOOTHFONT
        | NPPM_SETEDITORBORDEREDGE
        | NPPM_SETLINENUMBERWIDTHMODE
        | NPPM_SETEXTERNALLEXERAUTOINDENTMODE
        | NPPM_ADDSCNMODIFIEDFLAGS
        | NPPM_DISABLEAUTOUPDATE => TRUE,
        NPPM_GETLINENUMBERWIDTHMODE => 0,
        NPPM_LAUNCHFINDINFILESDLG => {
            command(app, cmd::IDM_SEARCH_FINDINFILES);
            TRUE
        }
        NPPM_TRIGGERTABBARCONTEXTMENU => TRUE,
        NPPM_LOADSESSION => {
            let path = from_wide(l as *const u16);
            match std::fs::read_to_string(&path) {
                Ok(xml) => (crate::file_ops::open_session(app, &xml) > 0) as isize,
                Err(_) => FALSE,
            }
        }
        NPPM_SAVECURRENTSESSION => {
            let path = from_wide(l as *const u16);
            let xml = crate::session::to_npp_xml(app);
            if !path.is_empty() && nex_core::safe_write::write(&path, xml).is_ok() {
                l
            } else {
                0
            }
        }
        NPPM_SAVESESSION => {
            let Some(info) = (l as *const SessionInfo).as_ref() else {
                return 0;
            };
            let path = from_wide(info.path);
            let files: Vec<String> = if info.files.is_null() {
                Vec::new()
            } else {
                (0..info.nb_file.max(0) as usize)
                    .map(|n| from_wide(*info.files.add(n)))
                    .collect()
            };
            if save_session(app, &path, files) {
                info.path as isize
            } else {
                0
            }
        }
        NPPM_GETNBSESSIONFILES | NPPM_GETSESSIONFILES => {
            let path = from_wide(l as *const u16);
            let files = session_files(&path);
            if msg == NPPM_GETNBSESSIONFILES {
                if let Some(p) = (w as *mut i32).as_mut() {
                    *p = files.is_some() as i32;
                }
                return files.map_or(0, |f| f.len() as isize);
            }
            let Some(files) = files else { return FALSE };
            let names = w as *mut *mut u16;
            if names.is_null() {
                return FALSE;
            }
            for (n, f) in files.iter().enumerate() {
                to_wide(*names.add(n) as isize, 0, f);
            }
            TRUE
        }
        NPPM_GETLANGUAGENAME | NPPM_GETLANGUAGEDESC => match language_by_type(wi) {
            Some(lang) => string_len(
                l,
                if msg == NPPM_GETLANGUAGENAME {
                    lang.short_name
                } else {
                    lang.long_name
                },
            ),
            None => 0,
        },
        NPPM_CREATESCINTILLAHANDLE => super::win::create_sci(app, l as HWND) as isize,
        NPPM_DESTROYSCINTILLAHANDLE_DEPRECATED => TRUE,
        NPPM_CREATELEXER => 0,

        // ----- plugin panels ------------------------------------------------------------------
        NPPM_MODELESSDIALOG => {
            if let Some(h) = app.npp.host.as_mut() {
                let hwnd = l as HWND;
                if w as u32 == MODELESSDIALOGADD {
                    h.modeless.push(hwnd);
                } else {
                    h.modeless.retain(|x| *x != hwnd);
                }
                super::win::dialog_keys_for(hwnd, w as u32 == MODELESSDIALOGADD);
            }
            l
        }
        NPPM_DMMREGASDCKDLG => {
            let Some(data) = (l as *const DockData).as_ref() else {
                return FALSE;
            };
            super::place::add(app, data);
            TRUE
        }
        NPPM_DMMSHOW | NPPM_DMMHIDE => {
            super::place::show(app, l as HWND, msg == NPPM_DMMSHOW);
            TRUE
        }
        NPPM_DMMUPDATEDISPINFO => {
            super::place::update_info(app, l as HWND);
            TRUE
        }
        NPPM_DMMVIEWOTHERTAB => {
            let name = from_wide(l as *const u16);
            let host = app.npp.host.as_ref();
            let panel = host.and_then(|h| h.panels.iter().find(|p| p.name == name));
            if let Some(client) = panel.map(|p| p.client) {
                super::place::show(app, client, true);
            }
            TRUE
        }
        NPPM_DMMGETPLUGINHWNDBYNAME => {
            if l == 0 {
                return 0;
            }
            let module = from_wide(l as *const u16);
            let name = (w != 0).then(|| from_wide(w as *const u16));
            app.npp
                .host
                .as_ref()
                .and_then(|h| {
                    h.panels.iter().find(|p| {
                        p.module.eq_ignore_ascii_case(&module)
                            && name.as_ref().is_none_or(|n| *n == p.name)
                    })
                })
                .map_or(0, |p| p.client as isize)
        }
        _ => {
            *app.npp.unanswered.entry(msg).or_default() += 1;
            0
        }
    }
}

/// Writes a session file: of `files`, or of what is open if there are none.
fn save_session(app: &App, path: &str, files: Vec<String>) -> bool {
    let xml = if files.is_empty() {
        crate::session::to_npp_xml(app)
    } else {
        let tabs = files
            .into_iter()
            .filter(|f| Path::new(f).exists())
            .map(|f| nex_session::TabState {
                lang: Some(nex_core::lang::detect(Path::new(&f)).short_name.to_owned()),
                name: Some(f),
                ..Default::default()
            })
            .collect();
        let session = nex_session::Session {
            tabs,
            ..Default::default()
        };
        nex_session::npp::to_xml(&session, app.settings.word_wrap)
    };
    !path.is_empty() && nex_core::safe_write::write(path, xml).is_ok()
}

/// A question of a plugin in the process `pid` ([`wire::ask`]): the
/// result, and the bytes that go with it.
pub fn asked(app: &mut App, pid: u32, question: &[u8]) -> (isize, Vec<u8>) {
    let done = Reader(question).number() == Some(wire::ask::INK);
    let quiet = !done && app.npp.ink.is_painting(pid);
    app.npp.quiet = quiet;
    let r = answer(app, pid, &mut Reader(question)).unwrap_or_default();
    app.npp.quiet = false;
    if !quiet {
        repaint(app);
    }
    r
}

fn answer(app: &mut App, pid: u32, r: &mut Reader) -> Option<(isize, Vec<u8>)> {
    use wire::ask;
    let done = |r: isize| Some((r, Vec::new()));
    match r.number()? {
        ask::NPP => {
            let msg = r.number()? as u32;
            // SAFETY: `answer` makes the memory the message expects.
            wire::answer(false, msg, r.bytes()?, &mut |m, w, l| unsafe {
                nppm_inner(app, m, w, l)
            })
        }
        ask::SCI => {
            let (view, msg) = (r.number()? as usize, r.number()? as u32);
            let packed = r.bytes()?;
            // it is dealing with a typed character, maybe one of a while ago
            let added = r.number() == Some(1);
            let mark = |app: &mut App, on: bool| {
                if let Some(v) = app.npp.views.get_mut(view).filter(|_| added) {
                    v.char_added = on;
                }
            };
            mark(app, true);
            let out = win::watch(app, view, |app| {
                // SAFETY: as above.
                wire::answer(true, msg, packed, &mut |m, w, l| unsafe {
                    super::sci_message(app, view, m, w, l)
                })
            });
            mark(app, false);
            out
        }
        ask::TEXT => {
            let view = r.number()? as usize;
            let known = (r.number()?, r.number()?);
            let doc = match view {
                0 | 1 => {
                    let i = crate::views::shown(app, view == 1);
                    i.map(|i| &app.tabs[crate::views::document_index(app, i)])
                        .or(app.npp.blank.as_deref())
                }
                _ => app.npp.extra.get(view - 2).map(|(t, _)| &**t),
            };
            let Some(tab) = doc else {
                return Some((0, Writer::default().number(-1).number(0).bytes(&[]).0));
            };
            let now = (tab.id as isize, tab.doc.revision() as isize);
            if now == known {
                return done(1);
            }
            let text = match app.npp.docs.get(&tab.id) {
                Some(data) => data.all_bytes(&tab.doc),
                None => tab.doc.text().into_bytes(),
            };
            let out = Writer::default().number(now.0).number(now.1);
            Some((1, out.bytes(&text).0))
        }
        ask::DOCK => {
            let client = r.number()? as HWND;
            // only its own windows
            if super::link::owner(client) != Some(pid) {
                return done(FALSE);
            }
            let (dlg_id, mask) = (r.number()? as i32, r.number()? as u32);
            let [name, module, info] = [r.text()?, r.text()?, r.text()?].map(|s| wide(&s));
            let data = DockData {
                client,
                name: name.as_ptr(),
                dlg_id,
                mask,
                icon_tab: std::ptr::null_mut(),
                add_info: info.as_ptr(),
                rc_float: Default::default(),
                prev_cont: 0,
                module_name: module.as_ptr(),
            };
            // SAFETY: the data NPPM_DMMREGASDCKDLG expects.
            done(unsafe { nppm_inner(app, NPPM_DMMREGASDCKDLG, 0, &raw const data as isize) })
        }
        ask::TOOLBAR => {
            let cmd = r.number()? as i32;
            let mut images = [None, None];
            for i in &mut images {
                let size = [r.number()? as usize, r.number()? as usize];
                let pixels = r.bytes()?;
                if !pixels.is_empty() && size.iter().all(|s| (1..=256).contains(s)) {
                    let fits = pixels.len() == size[0] * size[1] * 4;
                    *i = fits.then(|| egui::ColorImage::from_rgba_unmultiplied(size, pixels));
                }
            }
            app.npp.host.as_mut()?.toolbar.push(ToolbarIcon {
                cmd,
                bitmap: std::ptr::null_mut(),
                icon: std::ptr::null_mut(),
                icon_dark: std::ptr::null_mut(),
                images,
            });
            done(TRUE)
        }
        ask::NEW_VIEW => {
            let hwnd = r.number()? as HWND;
            // only its own windows
            if super::link::owner(hwnd) != Some(pid) {
                return done(0);
            }
            done(win::new_view(app, hwnd) as isize)
        }
        ask::OWN => super::own::answer(&mut app.npp, r).map(|out| (TRUE, out)),
        ask::VIEWS => Some((TRUE, super::ink::write_views(&app.npp.ink.views(pid)).0)),
        ask::INK => {
            let ctx = app.npp.ctx.clone()?;
            app.npp.ink.take(&ctx, pid, r)?;
            done(TRUE)
        }
        ask::SESSION_FILES => {
            let Some(files) = session_files(&r.text()?) else {
                return done(FALSE);
            };
            let out = files.iter().fold(Writer::default(), |w, f| w.text(f));
            Some((TRUE, out.0))
        }
        ask::SAVE_SESSION => {
            let path = r.text()?;
            let files = std::iter::from_fn(|| r.text()).collect();
            done(save_session(app, &path, files) as isize)
        }
        ask::COMMAND => {
            command(app, r.number()? as i32);
            done(0)
        }
        ask::NEEDS_INSIDE => {
            win::needs_inside(app, pid, &r.text()?);
            done(FALSE)
        }
        _ => None,
    }
}

pub(super) fn same_path(a: &Path, b: &str) -> bool {
    let b = Path::new(b);
    a == b
        || a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
        || nex_core::fs::canonicalize(b).is_ok_and(|c| c == a)
}

fn reload(app: &mut App, i: usize) -> bool {
    let Some(path) = app.tabs[i].doc.path.clone() else {
        return false;
    };
    match nex_core::Document::load(&path) {
        Ok(mut doc) => {
            let caret = app.tabs[i].doc.sel.caret;
            doc.goes_on_from(&app.tabs[i].doc);
            app.tabs[i].doc = doc;
            app.tabs[i].doc.set_caret(caret, false);
            let id = app.tabs[i].id;
            app.watch.synced(id, path);
            true
        }
        Err(_) => false,
    }
}

/// The files of a session file, or None if it is not one.
pub(super) fn session_files(path: &str) -> Option<Vec<String>> {
    let xml = std::fs::read_to_string(path).ok()?;
    let doc = roxmltree::Document::parse(&xml).ok()?;
    Some(
        doc.descendants()
            .filter(|n| n.has_tag_name("File"))
            .filter_map(|n| n.attribute("filename").map(str::to_string))
            .collect(),
    )
}
