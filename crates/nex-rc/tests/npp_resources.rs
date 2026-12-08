//! Parses every vendored Notepad++ resource script.

use nex_rc::{parse, Defines, MenuItem};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../resources/npp")
}

fn collect(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            collect(&p, ext, out);
        } else if p.extension().is_some_and(|x| x == ext) {
            out.push(p);
        }
    }
}

fn count(items: &[MenuItem]) -> usize {
    items
        .iter()
        .map(|i| match i {
            MenuItem::Popup { items, .. } => 1 + count(items),
            MenuItem::Item { .. } => 1,
            MenuItem::Separator => 0,
        })
        .sum()
}

#[test]
fn parses_all_notepad_plus_plus_resources() {
    let root = root();
    let mut defs = Defines::new();
    defs.load(nex_rc_test_windows_ids());
    let mut headers = Vec::new();
    collect(&root, "h", &mut headers);
    headers.sort();
    // resource.h and menuCmdID.h first: the other headers build on them.
    for name in ["resource.h", "menuCmdID.h"] {
        defs.load(&std::fs::read_to_string(root.join(name)).unwrap());
    }
    for h in &headers {
        defs.load(&std::fs::read_to_string(h).unwrap());
    }
    let mut scripts = Vec::new();
    collect(&root, "rc", &mut scripts);
    scripts.sort();
    assert_eq!(scripts.len(), 26);
    let mut dialogs = 0;
    let mut main_menu_entries = 0;
    for s in &scripts {
        let text = std::fs::read_to_string(s).unwrap();
        let res = parse(&text, &defs).unwrap_or_else(|e| panic!("{}: {e}", s.display()));
        dialogs += res.dialogs.len();
        if let Some(m) = res.menu("IDR_M30_MENU") {
            main_menu_entries = count(&m.items);
            let tops: Vec<String> = m
                .items
                .iter()
                .filter_map(|i| match i {
                    MenuItem::Popup { text, .. } => Some(nex_rc::strip_mnemonic(text)),
                    _ => None,
                })
                .collect();
            assert_eq!(
                tops,
                [
                    // "Language" is there twice: the full list and the compact
                    // one; Notepad++ drops one of them at startup.
                    "File", "Edit", "Search", "View", "Encoding", "Language", "Language",
                    "Settings", "Tools", "Macro", "Run", "Plugins", "Window", "?", "▼"
                ]
            );
        }
        for d in &res.dialogs {
            assert!(d.w >= 0 && d.h >= 0, "{}", d.name);
        }
    }
    assert_eq!(dialogs, 70);
    assert!(main_menu_entries > 600, "{main_menu_entries}");
}

fn nex_rc_test_windows_ids() -> &'static str {
    "#define IDOK 1\n#define IDCANCEL 2\n#define IDABORT 3\n#define IDRETRY 4\n#define IDIGNORE 5\n#define IDYES 6\n#define IDNO 7\n#define IDCLOSE 8\n#define IDHELP 9\n#define IDC_STATIC -1\n"
}
