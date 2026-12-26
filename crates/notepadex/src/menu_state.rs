//! Which menu entries are greyed out and which are ticked, for the entries
//! Notepad++ changes with the document: its `checkDocState`,
//! `enableConvertMenuItems` and `checkUnicodeMenuItems`.

use crate::app::{App, Tab};
use crate::resources::cmd::*;
use nex_core::{Encoding, Eol};

fn current(app: &App) -> Option<&Tab> {
    app.tabs.get(app.active.min(app.tabs.len().checked_sub(1)?))
}

/// The document's file exists. A file on a server or a network share is
/// taken to exist, and so is one on a drive that does not answer.
fn has_file(tab: &Tab) -> bool {
    tab.doc.path.as_ref().is_some_and(|p| {
        nex_core::ssh::locate(p).is_some()
            || crate::netpath::is_unc_path(&p.to_string_lossy())
            || crate::drives::facts(p).is_none_or(|f| f.exists)
    })
}

/// Whether the entry can be used now; `None` for an entry that does not
/// depend on the document's file or line endings.
pub fn enabled(app: &App, id: i32) -> Option<bool> {
    let tab = current(app)?;
    Some(match id {
        IDM_FILE_DELETE
        | IDM_FILE_RELOAD
        | IDM_FILE_OPEN_CMD
        | IDM_FILE_OPEN_POWERSHELL
        | IDM_FILE_OPEN_FOLDER
        | IDM_FILE_OPEN_DEFAULT_VIEWER
        | IDM_FILE_CONTAININGFOLDERASWORKSPACE
        | IDM_VIEW_IN_FIREFOX
        | IDM_VIEW_IN_CHROME
        | IDM_VIEW_IN_IE
        | IDM_VIEW_IN_EDGE => has_file(tab),
        IDM_EDIT_TOGGLESYSTEMREADONLY => tab.doc.path.is_some(),
        IDM_FORMAT_TODOS => tab.doc.eol != Eol::Windows,
        IDM_FORMAT_TOUNIX => tab.doc.eol != Eol::Unix,
        IDM_FORMAT_TOMAC => tab.doc.eol != Eol::Mac,
        _ => return None,
    })
}

/// Whether the entry is ticked; `None` for the entries of other modules.
pub fn checked(app: &App, id: i32) -> Option<bool> {
    let tab = current(app)?;
    let encoding = match id {
        IDM_FORMAT_ANSI => Encoding::Ansi,
        IDM_FORMAT_AS_UTF_8 => Encoding::Utf8,
        IDM_FORMAT_UTF_8 => Encoding::Utf8Bom,
        IDM_FORMAT_UTF_16BE => Encoding::Utf16BeBom,
        IDM_FORMAT_UTF_16LE => Encoding::Utf16LeBom,
        IDM_EDIT_TOGGLESYSTEMREADONLY => {
            return Some(tab.doc.path.as_ref().is_some_and(|p| {
                nex_core::ssh::locate(p).is_none()
                    && !crate::netpath::is_unc_path(&p.to_string_lossy())
                    && crate::drives::facts(p).is_some_and(|f| f.read_only)
            }))
        }
        _ => return None,
    };
    Some(tab.doc.encoding == encoding)
}
