//! The Notepad++ resources NotepadEX is built from: menus, dialog
//! templates, command identifiers, default shortcuts and toolbar icons.

use nex_rc::{Defines, Dialog, Menu, Resources};
use std::collections::HashMap;
use std::sync::OnceLock;

include!(concat!(env!("OUT_DIR"), "/embedded.rs"));

pub struct Npp {
    pub defines: Defines,
    pub resources: Resources,
    /// Symbolic names of the menu commands, by identifier.
    pub command_names: HashMap<i32, String>,
}

const WINDOWS_IDS: &str = "#define IDOK 1\n#define IDCANCEL 2\n#define IDABORT 3\n#define IDRETRY 4\n#define IDIGNORE 5\n#define IDYES 6\n#define IDNO 7\n#define IDCLOSE 8\n#define IDHELP 9\n#define IDC_STATIC -1\n";

pub fn npp() -> &'static Npp {
    static NPP: OnceLock<Npp> = OnceLock::new();
    NPP.get_or_init(|| {
        let mut defines = Defines::new();
        defines.load(WINDOWS_IDS);
        // resource.h and menuCmdID.h first: the other headers build on them.
        let core = |name: &str| name == "resource.h" || name == "menuCmdID.h";
        for (_, text) in HEADERS.iter().filter(|(n, _)| core(n)) {
            defines.load(text);
        }
        for (_, text) in HEADERS.iter().filter(|(n, _)| !core(n)) {
            defines.load(text);
        }
        let mut resources = Resources::default();
        for (name, text) in SCRIPTS {
            match nex_rc::parse(text, &defines) {
                Ok(r) => resources.extend(r),
                Err(e) => panic!("{name}: {e}"),
            }
        }
        let mut command_names = HashMap::new();
        for name in defines.names().filter(|n| n.starts_with("IDM_")) {
            if let Some(v) = defines.int(name) {
                command_names
                    .entry(v as i32)
                    .or_insert_with(|| name.to_string());
            }
        }
        Npp {
            defines,
            resources,
            command_names,
        }
    })
}

pub fn dialog(name: &str) -> &'static Dialog {
    npp()
        .resources
        .dialog(name)
        .unwrap_or_else(|| panic!("dialog {name} is missing from the resources"))
}

pub fn menu(name: &str) -> &'static Menu {
    npp()
        .resources
        .menu(name)
        .unwrap_or_else(|| panic!("menu {name} is missing from the resources"))
}

pub fn command_id(name: &str) -> Option<i32> {
    npp().defines.int(name).map(|v| v as i32)
}

pub fn icon_bytes(path: &str) -> Option<&'static [u8]> {
    ICONS.iter().find(|(p, _)| *p == path).map(|(_, b)| *b)
}

/// The toolbar bitmaps of "Standard icons" (`.bmp`).
pub fn bitmap_bytes(path: &str) -> Option<&'static [u8]> {
    BITMAPS.iter().find(|(p, _)| *p == path).map(|(_, b)| *b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resources_load() {
        let n = npp();
        assert_eq!(n.resources.dialogs.len(), 70);
        assert_eq!(cmd::IDM_FILE_NEW, 41001);
        assert_eq!(n.command_names[&41001], "IDM_FILE_NEW");
        assert!(dialog("IDD_PREFERENCE_BOX").w == 580);
        for (c, icon, dis) in crate::tables::TOOLBAR {
            if !c.is_empty() {
                assert!(command_id(c).is_some(), "{c}");
                assert!(
                    icon_bytes(icon).is_some() && icon_bytes(dis).is_some(),
                    "{icon}"
                );
            }
        }
        for (c, bmp) in crate::tables::TOOLBAR_STANDARD {
            assert!(command_id(c).is_some(), "{c}");
            assert!(bitmap_bytes(bmp).is_some(), "{bmp}");
        }
        // every Fluent icon also comes filled, and in the dark mode set
        for (c, icon, dis) in crate::tables::TOOLBAR {
            if !c.is_empty() {
                for p in [icon, dis] {
                    for q in [
                        p.replace("/regular/", "/filled/"),
                        p.replace("light/", "dark/"),
                    ] {
                        assert!(icon_bytes(&q).is_some(), "{q}");
                    }
                }
            }
        }
        for (_, c, ..) in crate::tables::KEY_DEFS {
            assert!(command_id(c).is_some(), "{c}");
        }
    }
}
