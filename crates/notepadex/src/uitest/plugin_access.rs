//! Notepad++ plugins in File > Program Access (crate::npp::limit). What a
//! limited one can open needs Windows.

use super::driver::Ui;
use super::isolated;
use crate::fence::Plugin;
use nex_fence::{key, Kind};

fn click(ui: &mut Ui, name: &str) {
    let at = ui.seen().into_iter().find(|s| s.label == name);
    let at = at.unwrap_or_else(|| panic!("no {name}: {:?}", ui.seen()));
    ui.click_at(at.rect.center());
    ui.settle();
}

#[test]
fn a_plugin_is_let_out_and_limited_again() {
    let name = "plugin_access::a_plugin_is_let_out_and_limited_again";
    isolated(name, || {
        let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
        nex_fence::configure(nex_fence::Setup {
            data: home.join("fence"),
            read: Vec::new(),
            log: None,
        });
        if let Err(e) = nex_fence::support() {
            eprintln!("not tried: {e}");
            return;
        }
        let mut s = nex_fence::Settings::default();
        s.fenced.insert(Kind::Plugin);
        nex_fence::set(s);
        let mut ui = Ui::sized(false, &[], egui::vec2(1000.0, 760.0));
        let plugin = |name: &str, inside| Plugin {
            name: name.into(),
            inside,
        };
        ui.app().fence.plugins = Some(vec![plugin("JsonTools", false), plugin("HexEditor", true)]);
        let ctx = ui.h.ctx.clone();
        crate::fence::run(ui.app(), &ctx);
        ui.settle();
        ui.shot("plugin-access");
        let of = key(Kind::Plugin, "JsonTools");
        click(&mut ui, "JsonTools (plugin)");
        assert!(nex_fence::settings().outside.contains(&of));
        let file = crate::app::local_config_dir().join("fence.json");
        assert!(std::fs::read_to_string(&file).unwrap().contains(&of));
        click(&mut ui, "JsonTools (plugin)");
        assert!(nex_fence::settings().outside.is_empty());
        // nothing limits one inside NotepadEX: its box does nothing
        click(&mut ui, "HexEditor (plugin, runs inside NotepadEX)");
        assert!(nex_fence::settings().outside.is_empty());
    });
}
