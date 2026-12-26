//! Find in Files from its dialog: results come in while it searches, Stop
//! keeps them, and the Search results window shows any number of lines.

use super::driver::Ui;
use crate::resources::cmd::IDM_SEARCH_FINDINFILES;
use egui::accesskit::Role;
use std::time::{Duration, Instant};

fn shows(ui: &Ui, text: &str) -> bool {
    ui.seen()
        .iter()
        .any(|s| s.label.contains(text) || s.value.contains(text))
}

fn press(ui: &mut Ui, button: &str) {
    let at = ui
        .seen()
        .into_iter()
        .find(|s| s.role == Role::Button && s.label == button && s.enabled)
        .unwrap_or_else(|| panic!("no button {button:?}"));
    ui.click_at(at.rect.center());
}

fn wait(ui: &mut Ui, what: &str, done: impl Fn(&mut Ui) -> bool) {
    let started = Instant::now();
    while !done(ui) {
        assert!(started.elapsed() < Duration::from_secs(60), "no {what}");
        std::thread::sleep(Duration::from_millis(5));
        ui.frame();
    }
}

fn open(ui: &mut Ui) {
    let ctx = ui.h.ctx.clone();
    ui.app().run_command(&ctx, IDM_SEARCH_FINDINFILES);
}

/// Hits listed so far by the latest search.
fn hits(ui: &mut Ui) -> usize {
    let main = &ui.app().find_results.main;
    main.searches.first().map_or(0, |s| s.hits())
}

#[test]
fn streams_and_stops() {
    super::isolated("find_files::streams_and_stops", || {
        let dir = std::env::temp_dir().join(format!("nex-ui-find-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let text = "a needle\n".repeat(20) + &"nothing here\n".repeat(4000);
        for i in 0..1500 {
            std::fs::write(dir.join(format!("{i:04}.txt")), &text).unwrap();
        }
        let mut ui = Ui::sized(true, &[], egui::vec2(1200.0, 800.0));
        open(&mut ui);
        let find = &mut ui.app().dialogs.find;
        // (a look-behind takes its time: Stop comes before the end)
        find.set_text("IDFINDWHAT", "(?<=a )needle");
        find.set_text("radio:IDNORMAL", "IDREGEXP");
        find.set_text("IDD_FINDINFILES_DIR_COMBO", dir.display().to_string());
        ui.settle();
        press(&mut ui, "Find All");
        wait(&mut ui, "first hits", |ui| hits(ui) > 0);
        ui.settle();
        assert!(crate::find_ops::is_searching(ui.app()), "over too soon");
        assert!(shows(&ui, "Searching: "));
        assert!(shows(&ui, " searched so far)"));
        press(&mut ui, "Stop");
        ui.settle();
        assert!(!crate::find_ops::is_searching(ui.app()));
        let found = hits(&mut ui);
        assert!(found > 0 && found < 1500 * 20, "{found}");
        assert!(shows(&ui, " searched, stopped)"));
        std::thread::sleep(Duration::from_millis(200));
        ui.settle();
        assert_eq!(hits(&mut ui), found, "nothing comes after Stop");

        // and to the end: the lines out of view cost nothing
        open(&mut ui);
        ui.settle();
        press(&mut ui, "Find All");
        wait(&mut ui, "end", |ui| {
            !crate::find_ops::is_searching(ui.app())
        });
        ui.settle();
        assert_eq!(hits(&mut ui), 1500 * 20);
        assert!(shows(&ui, "(30000 hits in 1500 files of 1500 searched)"));
        assert!(!shows(&ui, "1499.txt"), "far below");
        std::fs::remove_dir_all(&dir).unwrap();
    });
}

/// With the folder in the workspace, files that cannot match are not read,
/// and what another program writes is found all the same.
#[test]
fn an_indexed_folder() {
    super::isolated("find_files::an_indexed_folder", || {
        let dir = super::work_dir();
        for i in 0..200 {
            let text = if i % 50 == 0 {
                "a needle\n"
            } else {
                "a haystack\n"
            };
            std::fs::write(dir.join(format!("{i:04}.txt")), text).unwrap();
        }
        let mut ui = Ui::sized(true, &[], egui::vec2(1200.0, 800.0));
        crate::file_finder::add_folder(ui.app(), dir.clone());
        wait(&mut ui, "indexed", |ui| {
            crate::file_finder::index(ui.app()).is_some_and(|i| i.files() == 200)
        });
        let mut search = |expected: usize| {
            open(&mut ui);
            let find = &mut ui.app().dialogs.find;
            find.set_text("IDFINDWHAT", "needle");
            find.set_text("IDD_FINDINFILES_DIR_COMBO", dir.display().to_string());
            ui.settle();
            press(&mut ui, "Find All");
            wait(&mut ui, "end", |ui| {
                !crate::find_ops::is_searching(ui.app())
            });
            ui.settle();
            let last = &ui.app().find_results.main.searches[0];
            assert_eq!((last.hits(), last.searched), (expected, 200));
        };
        search(4);
        // the same size as before
        std::fs::write(dir.join("0007.txt"), "my needles\n").unwrap();
        search(5);
    });
}

/// Wrapped lines out of view cost nothing either, and the list is scrolled
/// to any of them, the last too.
#[test]
fn a_long_wrapped_list() {
    super::isolated("find_files::a_long_wrapped_list", || {
        let dir = super::work_dir();
        for i in 0..200 {
            let line =
                |n: usize| format!("a needle {} end{i}-{n}\n", "and more words ".repeat(n % 40));
            let text: String = (0..500).map(line).collect();
            std::fs::write(dir.join(format!("{i:04}.txt")), text).unwrap();
        }
        let mut ui = Ui::sized(true, &[], egui::vec2(1200.0, 800.0));
        ui.app().find_results.main.wrap = true;
        open(&mut ui);
        let find = &mut ui.app().dialogs.find;
        find.set_text("IDFINDWHAT", "needle");
        find.set_text("IDD_FINDINFILES_DIR_COMBO", dir.display().to_string());
        ui.settle();
        press(&mut ui, "Find All");
        wait(&mut ui, "end", |ui| {
            !crate::find_ops::is_searching(ui.app())
        });
        ui.app().dialogs.find_open = false;
        ui.settle();
        assert_eq!(hits(&mut ui), 100_000);
        assert!(shows(&ui, "(100000 hits in 200 files of 200 searched)"));
        assert!(shows(&ui, "end0-0"));
        assert!(!shows(&ui, "end0-400"));
        // a line further with each turn of the wheel: none is passed over
        let numbers = |ui: &Ui| -> Vec<usize> {
            let seen = ui.seen();
            let texts = seen.iter().flat_map(|s| [&s.label, &s.value]);
            let mut n: Vec<usize> = texts
                .filter_map(|t| t.rsplit_once("end0-")?.1.trim().parse().ok())
                .collect();
            n.sort_unstable();
            n.dedup();
            n
        };
        let at = ui
            .seen()
            .into_iter()
            .find(|s| s.label.contains("end0-0") || s.value.contains("end0-0"))
            .unwrap()
            .rect
            .center();
        ui.hover(at);
        let mut last = *numbers(&ui).last().unwrap();
        for _ in 0..30 {
            ui.wheel(-60.0);
            let now = numbers(&ui);
            assert!(now[0] <= last + 1, "{now:?} after {last}");
            assert!(now.windows(2).all(|w| w[1] == w[0] + 1), "{now:?}");
            last = *now.last().unwrap();
        }
        assert!(last > 40, "{last}");
        ui.wheel(-1e9);
        assert!(shows(&ui, "end199-499"), "the last line");
    });
}
