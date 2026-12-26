//! What NotepadEX and its Windows installer tell each other through the
//! registry (installer/NotepadEX.wxs).

use windows_sys::Win32::System::Registry::{
    RegGetValueW, RegSetKeyValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_SZ,
    RRF_RT_REG_SZ,
};

const KEY: &str = r"Software\NotepadEX";
/// "winget" when winget ran the installer: its manifest says so
/// (packaging/winget).
const INSTALLED_BY: &str = "InstalledBy";
/// Whether NotepadEX updates itself, "on" or "off". The install wizard
/// writes its answer as "setup-on" or "setup-off", until NotepadEX has
/// taken it over.
const UPDATES: &str = "AutomaticUpdates";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn read(root: HKEY, name: &str) -> Option<String> {
    let (key, name) = (wide(KEY), wide(name));
    let mut buf = [0u16; 64];
    let mut bytes = size_of_val(&buf) as u32;
    // SAFETY: both names end with a nul, and `bytes` is the buffer's size.
    let error = unsafe {
        RegGetValueW(
            root,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    (error == 0).then(|| String::from_utf16_lossy(&buf[..len]))
}

/// winget installed the program in Program Files.
pub fn by_winget() -> bool {
    read(HKEY_LOCAL_MACHINE, INSTALLED_BY).is_some_and(|by| by == "winget")
}

/// The answer of a wizard that ran since NotepadEX was used last.
pub fn answer() -> Option<bool> {
    match read(HKEY_CURRENT_USER, UPDATES)?.as_str() {
        "setup-on" => Some(true),
        "setup-off" => Some(false),
        _ => None,
    }
}

/// The tick a later wizard starts with.
pub fn tell(on: bool) {
    let (key, name) = (wide(KEY), wide(UPDATES));
    let value = wide(if on { "on" } else { "off" });
    // SAFETY: every string ends with a nul, and the size is the value's.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            REG_SZ,
            value.as_ptr().cast(),
            (value.len() * 2) as u32,
        );
    }
}
