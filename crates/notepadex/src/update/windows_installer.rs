//! Windows Installer with a window of NotepadEX's own (`rfd::working`). Its
//! own window for updates has a bar that stands still while it looks for
//! programs that use the files, which can take a while.
//!
//! msi.dll is loaded only here, so that no start of NotepadEX waits for it.

use rfd::working::{self, Working};
use std::ffi::{c_void, CStr};
use std::os::windows::ffi::OsStrExt as _;
use std::path::Path;
use windows_sys::core::PCWSTR;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};

// msi.h
const UI_NONE: u32 = 2;
/// Windows still asks for permission.
const UI_UAC_ONLY: u32 = 0x200;
const ACTION_START: u32 = 0x0800_0000;
const ACTION_DATA: u32 = 0x0900_0000;
const PROGRESS: u32 = 0x0A00_0000;
/// As msiexec's `/l*v`.
const LOG_ALL: u32 = 0x1FDF;
const ID_CANCEL: i32 = 2;

const ASKING: &str = "Waiting for your permission.";
const CHECKING: &str = "Checking whether other programs use the files of NotepadEX.";
const REPLACING: &str = "Replacing the files of NotepadEX.";

type SetInternalUi = unsafe extern "system" fn(u32, *mut HWND) -> u32;
type Handler = unsafe extern "system" fn(*mut c_void, u32, u32) -> i32;
type SetExternalUi =
    unsafe extern "system" fn(Option<Handler>, u32, *mut c_void, *mut c_void) -> u32;
type EnableLog = unsafe extern "system" fn(u32, PCWSTR, u32) -> u32;
type InstallProduct = unsafe extern "system" fn(PCWSTR, PCWSTR) -> u32;
type RecordGetString = unsafe extern "system" fn(u32, u32, *mut u16, *mut u32) -> u32;

struct Msi {
    set_internal_ui: SetInternalUi,
    set_external_ui: SetExternalUi,
    enable_log: EnableLog,
    install_product: InstallProduct,
    record_get_string: RecordGetString,
}

impl Msi {
    fn load() -> Option<Msi> {
        let name: Vec<u16> = "msi.dll".encode_utf16().chain([0]).collect();
        // SAFETY: the functions have these types (msi.h, msiquery.h), and
        // the library is never let go.
        unsafe {
            let library = LoadLibraryExW(
                name.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            if library.is_null() {
                return None;
            }
            let get = |name: &CStr| GetProcAddress(library, name.as_ptr().cast());
            type Any = unsafe extern "system" fn() -> isize;
            Some(Msi {
                set_internal_ui: std::mem::transmute::<Any, SetInternalUi>(get(
                    c"MsiSetInternalUI",
                )?),
                set_external_ui: std::mem::transmute::<Any, SetExternalUi>(get(
                    c"MsiSetExternalUIRecord",
                )?),
                enable_log: std::mem::transmute::<Any, EnableLog>(get(c"MsiEnableLogW")?),
                install_product: std::mem::transmute::<Any, InstallProduct>(get(
                    c"MsiInstallProductW",
                )?),
                record_get_string: std::mem::transmute::<Any, RecordGetString>(get(
                    c"MsiRecordGetStringW",
                )?),
            })
        }
    }
}

struct Heard<'a> {
    msi: &'a Msi,
    working: &'a Working,
    /// It has begun: the user gave the permission.
    began: std::cell::Cell<bool>,
}

/// Windows Installer says what it does, on the thread that called it.
unsafe extern "system" fn heard(context: *mut c_void, message: u32, record: u32) -> i32 {
    // SAFETY: the Heard of `install`, which outlives the installation.
    let heard = unsafe { &*(context as *const Heard) };
    if message & 0xFF00_0000 == ACTION_START {
        let mut name = [0u16; 64];
        let mut len = name.len() as u32;
        // SAFETY: `len` is the size of the buffer.
        // (the first field is the name of the action)
        let got = unsafe { (heard.msi.record_get_string)(record, 1, name.as_mut_ptr(), &mut len) };
        if got == 0 {
            let name = String::from_utf16_lossy(&name[..(len as usize).min(name.len())]);
            if name == "RemoveExistingProducts" {
                heard.working.step(REPLACING);
            } else if !heard.began.replace(true) {
                heard.working.step(CHECKING);
            }
        }
    }
    if heard.working.cancelled() {
        ID_CANCEL
    } else {
        0
    }
}

/// Installs `package` and shows how that goes. The result is one of Windows
/// Installer's error codes, as msiexec ends with, or None when it did not
/// begin: then msiexec can do it.
pub fn install(package: &Path, properties: &str, log: &Path, heading: &str) -> Option<u32> {
    let msi = Msi::load()?;
    let wide = |s: &std::ffi::OsStr| -> Vec<u16> { s.encode_wide().chain([0]).collect() };
    let (package, log) = (wide(package.as_os_str()), wide(log.as_os_str()));
    let properties = wide(properties.as_ref());
    let work = |working: &Working| {
        let heard_by = Heard {
            msi: &msi,
            working,
            began: Default::default(),
        };
        // the question of Windows belongs to our window
        let mut window = working.window()? as HWND;
        // SAFETY: every string ends with a nul, and all of it outlives the
        // installation, after which nobody listens any more.
        let error = unsafe {
            (msi.set_internal_ui)(UI_NONE | UI_UAC_ONLY, &mut window);
            let filter = [ACTION_START, ACTION_DATA, PROGRESS]
                .iter()
                .fold(0, |all, m| all | 1 << (m >> 24));
            let context = (&raw const heard_by).cast_mut().cast();
            (msi.set_external_ui)(Some(heard), filter, context, std::ptr::null_mut());
            (msi.enable_log)(LOG_ALL, log.as_ptr(), 0);
            let error = (msi.install_product)(package.as_ptr(), properties.as_ptr());
            (msi.set_external_ui)(None, 0, std::ptr::null_mut(), std::ptr::null_mut());
            (msi.enable_log)(0, std::ptr::null(), 0);
            error
        };
        // The user said no, another installation is running, this computer's
        // rules do not allow it: msiexec would get the same answer.
        let answered = matches!(error, 0 | 1602 | 1618 | 1625);
        (answered || heard_by.began.get()).then_some(error)
    };
    working::show("Update NotepadEX", heading, ASKING, work)
        .ok()
        .flatten()
}
