//! The Notepad++ resources NotepadEX is built from: menus, dialog
//! templates, command identifiers, default shortcuts and toolbar icons.

use nex_rc::{Defines, Dialog, Menu, MenuItem, Resources};
use std::collections::HashMap;
use std::sync::OnceLock;

include!(concat!(env!("OUT_DIR"), "/embedded.rs"));

pub struct Npp {
    pub defines: Defines,
    pub resources: Resources,
    /// Symbolic names of the menu commands, by identifier.
    pub command_names: HashMap<i32, String>,
}

/// NotepadEX's own commands of the ? menu: About Notepad++ and About Zed,
/// the projects NotepadEX derives from. Defined past the last command of
/// the ? menu (`IDM_ABOUT + 12`), in its range.
pub const IDM_ABOUT_NPP: i32 = cmd::IDM_ABOUT + 50;
pub const IDM_ABOUT_ZED: i32 = cmd::IDM_ABOUT + 51;
const NOTEPADEX_IDS: &str =
    "#define IDM_ABOUT_NPP (IDM_ABOUT + 50)\n#define IDM_ABOUT_ZED (IDM_ABOUT + 51)\n";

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
        defines.load(NOTEPADEX_IDS);
        let mut resources = Resources::default();
        for (name, text) in SCRIPTS {
            match nex_rc::parse(text, &defines) {
                Ok(r) => resources.extend(r),
                Err(e) => panic!("{name}: {e}"),
            }
        }
        rebrand(&mut resources);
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

/// A text of the Notepad++ resources as NotepadEX shows it: the program
/// is NotepadEX, so "Notepad++" becomes "NotepadEX" in every menu, dialog
/// and message. Notepad++ itself is credited in ? > About Notepad++.
pub fn rebrand_text(text: &str) -> String {
    if !text.contains("Notepad++") && !text.contains("notepad++") {
        return text.to_string();
    }
    text
        // the collection is Notepad++'s, not NotepadEX's: no name at all
        .replace(
            "Notepad++ User Defined Languages Collection",
            "User Defined Languages Collection",
        )
        .replace("Notepad++", crate::app::APP_NAME)
        .replace("notepad++.exe", "notepadex.exe")
        .replace("notepad++", "notepadex")
}

/// Rebrands the menus and dialogs, points the About box at NotepadEX's
/// website and adds About Notepad++ and About Zed to the ? menu.
fn rebrand(resources: &mut Resources) {
    fn items(list: &mut Vec<MenuItem>) {
        for item in list.iter_mut() {
            match item {
                MenuItem::Item { text, .. } => *text = rebrand_text(text),
                MenuItem::Popup { text, items: sub } => {
                    *text = rebrand_text(text);
                    items(sub);
                }
                MenuItem::Separator => {}
            }
        }
    }
    for menu in &mut resources.menus {
        items(&mut menu.items);
        if menu.name != "IDR_M30_MENU" {
            continue;
        }
        let help = menu.items.iter_mut().find_map(|i| match i {
            MenuItem::Popup { text, items } if text == "&?" => Some(items),
            _ => None,
        });
        if let Some(help) = help {
            let at = help
                .iter()
                .position(|i| matches!(i, MenuItem::Item { id, .. } if *id == cmd::IDM_ABOUT))
                .map_or(help.len(), |p| p + 1);
            let item = |text: &str, id_name: &str, id: i32| MenuItem::Item {
                text: text.into(),
                id_name: id_name.into(),
                id,
                flags: Vec::new(),
            };
            help.insert(at, item("About Zed", "IDM_ABOUT_ZED", IDM_ABOUT_ZED));
            help.insert(at, item("About Notepad++", "IDM_ABOUT_NPP", IDM_ABOUT_NPP));
        }
    }
    for dlg in &mut resources.dialogs {
        dlg.caption = rebrand_text(&dlg.caption);
        for c in &mut dlg.controls {
            if c.text == "https://notepad-plus-plus.org/" {
                c.text = crate::view_ops::HOME_PAGE.to_string();
            }
            c.text = rebrand_text(&c.text);
        }
    }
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
    fn rebranded() {
        fn walk(items: &[MenuItem], out: &mut Vec<(String, i32)>) {
            for i in items {
                match i {
                    MenuItem::Item { text, id, .. } => out.push((text.clone(), *id)),
                    MenuItem::Popup { text, items } => {
                        out.push((text.clone(), 0));
                        walk(items, out);
                    }
                    MenuItem::Separator => {}
                }
            }
        }
        let n = npp();
        let mut texts = Vec::new();
        for m in &n.resources.menus {
            walk(&m.items, &mut texts);
        }
        for d in &n.resources.dialogs {
            texts.push((d.caption.clone(), 0));
            texts.extend(d.controls.iter().map(|c| (c.text.clone(), 0)));
        }
        for (t, id) in &texts {
            if *id != IDM_ABOUT_NPP {
                assert!(!t.to_lowercase().contains("notepad++"), "{t}");
            }
        }
        let find = |id: i32| texts.iter().find(|(_, i)| *i == id).unwrap().0.clone();
        assert_eq!(find(cmd::IDM_ABOUT), "About NotepadEX");
        assert_eq!(find(IDM_ABOUT_NPP), "About Notepad++");
        assert_eq!(find(IDM_ABOUT_ZED), "About Zed");
        assert_eq!(find(cmd::IDM_HOMESWEETHOME), "NotepadEX Home");
        // the new commands take no identifier of Notepad++
        for id in [IDM_ABOUT_NPP, IDM_ABOUT_ZED] {
            let names: Vec<_> = n
                .defines
                .names()
                .filter(|m| m.starts_with("IDM_") && n.defines.int(m) == Some(id as _))
                .collect();
            assert_eq!(names.len(), 1, "{names:?}");
        }
        let about = dialog("IDD_ABOUTBOX");
        assert!(about
            .controls
            .iter()
            .any(|c| c.text == "https://www.notepadex.com/"));
    }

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
