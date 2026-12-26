//! Hybrid laptops on Wayland: the NVIDIA card stays asleep.
//!
//! OpenGL on Wayland begins with EGL, and libglvnd, which finds the driver
//! for it, asks each one that is installed, NVIDIA's first. That wakes the
//! card up, which takes one to several seconds, although the window is then
//! drawn by the other one. So while it sleeps its driver is left out. A card
//! that the screen is drawn with never sleeps: then nothing is changed.

use std::ffi::{c_char, c_int, c_void, CStr, OsString};
use std::path::{Path, PathBuf};

/// Where the list of drivers is given instead of being looked for.
const LIST: &str = "__EGL_VENDOR_LIBRARY_FILENAMES";
/// Somebody chose the card or the driver: that is kept.
const CHOSEN: &[&str] = &[
    LIST,
    "__EGL_VENDOR_LIBRARY_DIRS",
    "__GLX_VENDOR_LIBRARY_NAME",
    "__NV_PRIME_RENDER_OFFLOAD",
    "__NV_PRIME_RENDER_OFFLOAD_PROVIDER",
    "DRI_PRIME",
];
/// Where libglvnd looks, in its order.
const FOLDERS: &[&str] = &["/etc/glvnd/egl_vendor.d", "/usr/share/glvnd/egl_vendor.d"];

pub fn let_sleep() {
    if std::env::var_os("WAYLAND_DISPLAY").is_none_or(|d| d.is_empty())
        || CHOSEN.iter().any(|name| std::env::var_os(name).is_some())
        || !nvidia_sleeps(Path::new("/sys/bus/pci/devices"))
    {
        return;
    }
    let Some(others) = others(FOLDERS.iter().map(Path::new)) else {
        return;
    };
    // Only for the time that EGL reads it: what is started from NotepadEX,
    // in its terminal for example, can use the NVIDIA card.
    std::env::set_var(LIST, others);
    let read = read_list();
    std::env::remove_var(LIST);
    if read {
        crate::startup::mark("the NVIDIA card is left asleep");
    }
}

/// Whether there are an NVIDIA card that sleeps, no other NVIDIA card that
/// is awake, and a card of another maker. (Reading these files does not wake
/// anything up.)
fn nvidia_sleeps(devices: &Path) -> bool {
    let read = |file: PathBuf| std::fs::read_to_string(file).unwrap_or_default();
    let (mut asleep, mut other) = (false, false);
    for device in std::fs::read_dir(devices).into_iter().flatten().flatten() {
        let device = device.path();
        // display controllers
        if !read(device.join("class")).starts_with("0x03") {
            continue;
        }
        if read(device.join("vendor")).trim() != "0x10de" {
            other = true;
        } else if read(device.join("power/runtime_status")).trim() == "suspended" {
            asleep = true;
        } else {
            return false;
        }
    }
    asleep && other
}

/// The descriptions of the drivers that are not NVIDIA's, as [`LIST`] has
/// them. `None` where NVIDIA has none, or nobody else.
fn others<'a>(folders: impl Iterator<Item = &'a Path>) -> Option<OsString> {
    let mut nvidia = false;
    let mut list: Vec<PathBuf> = Vec::new();
    for folder in folders {
        let mut files: Vec<PathBuf> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|f| f.path())
            .filter(|f| f.extension().is_some_and(|e| e == "json"))
            .collect();
        files.sort();
        for file in files {
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            if text.contains("nvidia") {
                nvidia = true;
            } else {
                list.push(file);
            }
        }
    }
    if !nvidia || list.is_empty() {
        return None;
    }
    std::env::join_paths(list).ok()
}

/// Has libglvnd read the list, which it does once in a program.
fn read_list() -> bool {
    type QueryString = unsafe extern "C" fn(*mut c_void, c_int) -> *const c_char;
    const EXTENSIONS: c_int = 0x3055;
    const LIBRARY: &CStr = c"libEGL.so.1";
    // SAFETY: the library that the window is drawn with is opened a little
    // earlier, and never closed. The function is one of EGL, with its type;
    // it may be asked without a display (EGL_EXT_client_extensions).
    unsafe {
        let library = libc::dlopen(LIBRARY.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        if library.is_null() {
            return false;
        }
        let query = libc::dlsym(library, c"eglQueryString".as_ptr());
        if query.is_null() {
            return false;
        }
        let query = std::mem::transmute::<*mut c_void, QueryString>(query);
        !query(std::ptr::null_mut(), EXTENSIONS).is_null()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let dir = std::env::temp_dir().join(format!("nex-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Folder(dir)
        }

        fn write(&self, file: &str, text: &str) {
            let file = self.0.join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }

        fn card(&self, place: &str, vendor: &str, status: &str) {
            self.write(&format!("{place}/class"), "0x030000\n");
            self.write(&format!("{place}/vendor"), &format!("{vendor}\n"));
            self.write(
                &format!("{place}/power/runtime_status"),
                &format!("{status}\n"),
            );
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn only_a_sleeping_nvidia_card_beside_another_is_left_out() {
        let pci = Folder::new("pci");
        assert!(!nvidia_sleeps(&pci.0));
        assert!(!nvidia_sleeps(&pci.0.join("no such")));
        // its sound is not a graphics card
        pci.write("01:00.1/class", "0x040300\n");
        pci.write("01:00.1/vendor", "0x10de\n");
        pci.card("01:00.0", "0x10de", "suspended");
        assert!(!nvidia_sleeps(&pci.0), "it is the only one");
        pci.card("00:02.0", "0x8086", "active");
        assert!(nvidia_sleeps(&pci.0));
        pci.card("01:00.0", "0x10de", "active");
        assert!(!nvidia_sleeps(&pci.0), "it may draw the screen");
        pci.card("01:00.0", "0x10de", "suspended");
        pci.card("02:00.0", "0x10de", "active");
        assert!(!nvidia_sleeps(&pci.0), "one of two is awake");
    }

    #[test]
    fn the_other_drivers_are_kept_in_their_order() {
        let (etc, usr) = (Folder::new("egl-etc"), Folder::new("egl-usr"));
        let list = || others([etc.0.as_path(), usr.0.as_path()].into_iter());
        let icd = |library: &str| format!(r#"{{"ICD": {{"library_path": "{library}"}}}}"#);
        assert_eq!(list(), None);
        usr.write("50_mesa.json", &icd("libEGL_mesa.so.0"));
        assert_eq!(list(), None, "nothing to leave out");
        usr.write("10_nvidia.json", &icd("libEGL_nvidia.so.0"));
        etc.write("90_other.json", &icd("libEGL_other.so.0"));
        etc.write("README", "no driver");
        let wanted =
            std::env::join_paths([etc.0.join("90_other.json"), usr.0.join("50_mesa.json")]);
        assert_eq!(list(), Some(wanted.unwrap()));
    }
}
