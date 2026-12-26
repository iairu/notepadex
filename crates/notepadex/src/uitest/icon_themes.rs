//! Icon themes of Zed extensions: their icons, and the icons of NotepadEX
//! in their colours.

use super::driver::Ui;
use crate::icon_palette::{Hue, Role};
use egui::Color32;
use std::path::{Path, PathBuf};

const RED: &str = "#d20f39";
const BLUE: &str = "#1e66f5";
const GREEN: &str = "#40a02b";

/// An extension with a light and a dark icon theme; the dark one's blue is
/// another one, and only the light one has a `default` icon.
fn toy(dir: &Path) {
    let put = |name: &str, text: String| {
        let file = dir.join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    };
    put(
        "extension.toml",
        "id = \"toy-icons\"\nname = \"Toy Icons\"\nversion = \"1.0.0\"\nschema_version = 1\n\
         icon_themes = [\"icon_themes/toy.json\"]\n"
            .into(),
    );
    let square = |c: &str| {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"16\" height=\"16\">\
             <rect width=\"16\" height=\"16\" fill=\"{c}\"/></svg>"
        )
    };
    let mut themes = Vec::new();
    for (name, look, blue) in [
        ("Toy Light", "light", BLUE),
        ("Toy Dark", "dark", "#89b4fa"),
    ] {
        let mut icons = serde_json::Map::new();
        for (i, c) in [RED, blue, GREEN, RED, blue, GREEN].iter().enumerate() {
            let path = format!("icons/{look}/{i}.svg");
            put(&path, square(c));
            icons.insert(format!("t{i}"), serde_json::json!({ "path": path }));
        }
        if look == "light" {
            icons.insert("default".into(), icons["t2"].clone());
        }
        let folder = format!("icons/{look}/folder.svg");
        put(&folder, square(blue));
        themes.push(serde_json::json!({
            "name": name, "appearance": look,
            "directory_icons": {"collapsed": folder, "expanded": folder},
            "chevron_icons": {"collapsed": folder, "expanded": folder},
            "file_suffixes": {"rs": "t0"}, "file_icons": icons,
        }));
    }
    let family = serde_json::json!({"name": "Toy Icons", "author": "me", "themes": themes});
    put("icon_themes/toy.json", family.to_string());
}

/// How many pixels of the window have this colour.
fn count(ui: &Ui, c: &str) -> usize {
    let c = Color32::from_hex(c).unwrap();
    let p = ui.picture();
    let near = |a: u8, b: u8| a.abs_diff(b) <= 2;
    p.px.iter()
        .filter(|p| near(p[0], c.r()) && near(p[1], c.g()) && near(p[2], c.b()))
        .count()
}

fn choose(ui: &mut Ui, title: &str) {
    let all = crate::extensions::palette_themes(ui.app());
    let id = all.iter().find(|(t, _)| t.ends_with(title)).unwrap().1;
    let ctx = ui.h.ctx.clone();
    crate::extensions::run(ui.app(), &ctx, id);
    ui.settle();
}

#[test]
fn every_icon_follows() {
    super::isolated("icon_themes::every_icon_follows", || {
        let work = super::work_dir();
        toy(&work.join("toy"));
        let files: Vec<PathBuf> = ["main.rs", "notes.xyz"]
            .map(|n| {
                let f = work.join(n);
                std::fs::write(&f, "fn main() {}\n").unwrap();
                f
            })
            .into();
        let mut ui = Ui::sized(false, &files, egui::vec2(1100.0, 700.0));
        let ctx = ui.h.ctx.clone();
        let store = &mut ui.app().extensions.store;
        store.install_dir(&work.join("toy"), false).unwrap();
        ui.settle();
        // Material Icon Theme is there from the first start
        let now = ui.app().extensions.store.icon_theme().unwrap();
        assert_eq!(now.name, nex_ext::material::NAME);
        assert!(crate::file_icons::look(&ctx).palette.is_some());
        ui.shot("icon-theme-default");
        choose(&mut ui, "Icon Theme: None (document state icons)");
        let before = [RED, BLUE, GREEN].map(|c| count(&ui, c));

        choose(&mut ui, "Icon Theme: Toy Light");
        let look = crate::file_icons::look(&ctx);
        let palette = look.palette.unwrap();
        let hex = |c: &str| Color32::from_hex(c).unwrap();
        assert_eq!(palette.folder, hex(BLUE));
        assert_eq!(palette.role(Role::Hue(Hue::Red)), hex(RED));
        // the tabs, Open and Folder as Workspace on the toolbar, and its
        // other buttons
        let after = [RED, BLUE, GREEN].map(|c| count(&ui, c));
        assert!(after[0] >= before[0] + 200, "{before:?} {after:?}");
        assert!(after[1] >= before[1] + 300, "{before:?} {after:?}");
        assert!(after[2] >= before[2] + 200, "{before:?} {after:?}");
        ui.shot("icon-theme-toy");

        // a read-only document still says so
        let plain = count(&ui, RED);
        let last = ui.app().active;
        ui.app().tabs[0].view.read_only = true;
        ui.app().tabs[last].view.read_only = true;
        ui.settle();
        assert!(count(&ui, RED) < plain, "no badge over the icon of main.rs");

        choose(&mut ui, "Icon Theme: None (document state icons)");
        assert!(crate::file_icons::look(&ctx).palette.is_none());
        assert_eq!(count(&ui, GREEN), before[2]);
    });
}

/// As the built-in icons, an icon theme follows the mode of the window.
#[test]
fn light_and_dark() {
    super::isolated("icon_themes::light_and_dark", || {
        let work = super::work_dir();
        toy(&work.join("toy"));
        let mut store = nex_ext::Store::open(work.join("store"));
        store.install_dir(&work.join("toy"), false).unwrap();
        let name = |s: &nex_ext::Store| s.icon_theme().unwrap().name.clone();
        store.set_icon_theme(Some("Toy Light")).unwrap();
        assert_eq!(name(&store), "Toy Light");
        store.icons_dark = true;
        assert_eq!(name(&store), "Toy Dark");
        // picked for the other mode on purpose: it stays
        store.set_icon_theme(Some("Toy Light")).unwrap();
        assert_eq!(name(&store), "Toy Light");
        let mut store = nex_ext::Store::open(work.join("store"));
        for dark in [false, true] {
            store.icons_dark = dark;
            assert_eq!(name(&store), "Toy Light");
        }
    });
}
