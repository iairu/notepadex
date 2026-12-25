//! Reminders of tasks: notifications, snoozing, and what is due today.

use super::driver::Ui;
use crate::notices::{self, Answer};
use crate::todo::{date, CMD_DUE};
use egui::vec2;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// The clock is set to `clock` today, or as many days later.
fn set_clock(days: i64, clock: &str) {
    let now = crate::platform::clock_secs();
    let start = now.div_euclid(86_400) + days;
    let at = start * 86_400 + i64::from(date::parse_clock(clock).unwrap()) * 60;
    date::LATER.store(at - now, Ordering::Relaxed);
}

/// Frames for `seconds` of the clock.
fn wait(ui: &mut Ui, seconds: u32) {
    for _ in 0..seconds * 10 {
        ui.frame();
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn told() -> Vec<String> {
    let mut all = super::take_outside();
    all.retain(|o| o.starts_with("notify"));
    all
}

fn shows(ui: &Ui, text: &str) -> bool {
    ui.seen().iter().any(|s| s.label.contains(text))
}

fn click(ui: &mut Ui, label: &str) {
    let seen = ui.seen();
    let at = seen.iter().rev().find(|s| s.label == label);
    let at = at.unwrap_or_else(|| panic!("no {label}: {seen:?}"));
    ui.click_at(at.rect.center());
    ui.frame();
}

/// The tasks file, which is not open.
fn tasks_file() -> std::path::PathBuf {
    let file = crate::notes::notes_root().join("Tasks.md");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    file
}

fn start(dark: bool) -> Ui {
    let mut ui = Ui::sized(dark, &[], vec2(1100.0, 700.0));
    ui.app().todo.reminders.on = true;
    ui
}

#[test]
fn a_day() {
    super::isolated("reminders::a_day", || {
        set_clock(0, "09:00");
        let day = |n: i64| date::iso(date::today() + n);
        let file = tasks_file();
        let text = format!(
            "# Tasks\n\n- [ ] Call Mia ⏰ 10:00 📅 {today}\n- [ ] Water the plants 📅 {today}\n\
             - [ ] Pay rent 📅 {late}\n- [ ] Next week 📅 {later}\n\
             - [ ] Stand-up 🔁 every day ⏰ 10:30 📅 {today}\n",
            today = day(0),
            late = day(-3),
            later = day(7)
        );
        std::fs::write(&file, &text).unwrap();
        let mut ui = start(false);
        wait(&mut ui, 2);
        // the start: what is due today
        assert!(shows(&ui, "Call Mia") && shows(&ui, "Water the plants"));
        assert!(shows(&ui, "Overdue (1)") && !shows(&ui, "Next week"));
        ui.shot("due_today");
        assert!(told().is_empty(), "nothing is due yet");
        // ticked in the list: the file, which is not open, has it
        click(&mut ui, "Done: Water the plants");
        wait(&mut ui, 2);
        assert!(!shows(&ui, "Water the plants"));
        let now = std::fs::read_to_string(&file).unwrap();
        assert!(now.contains("- [x] Water the plants"), "{now}");
        click(&mut ui, "Hide Until Tomorrow");
        assert!(!shows(&ui, "Call Mia"));

        // 10:00: a notification, once
        set_clock(0, "10:00");
        wait(&mut ui, 2);
        assert_eq!(
            told(),
            ["notify Call Mia: Due Today 10:00 · NotepadEX/Tasks.md"]
        );
        let ctx = ui.h.ctx.clone();
        notices::answer(&ctx, 1, Answer::Button("snooze".into()));
        wait(&mut ui, 2);
        assert!(told().is_empty());
        set_clock(0, "10:10");
        wait(&mut ui, 2);
        assert_eq!(told().len(), 1, "10 minutes later");
        // it went away by itself: the window has it
        notices::answer(&ctx, 2, Answer::Missed);
        wait(&mut ui, 1);
        assert!(shows(&ui, "Call Mia") && !shows(&ui, "Stand-up"));
        ui.shot("reminder_missed");
        click(&mut ui, "Done: Call Mia");
        wait(&mut ui, 2);
        assert!(!shows(&ui, "Call Mia"));

        // Done on the notification: the next day's is there
        set_clock(0, "10:30");
        wait(&mut ui, 2);
        assert_eq!(told().len(), 1);
        notices::answer(&ctx, 3, Answer::Button("done".into()));
        wait(&mut ui, 2);
        let now = std::fs::read_to_string(&file).unwrap();
        assert!(now.contains("- [x] Call Mia"), "{now}");
        let next = format!("- [ ] Stand-up 🔁 every day ⏰ 10:30 📅 {}", day(1));
        assert!(now.contains(&next), "{now}");

        // the next day, without a start
        set_clock(1, "08:00");
        wait(&mut ui, 3);
        assert!(shows(&ui, "Stand-up"));
        assert!(told().is_empty());
        set_clock(1, "10:31");
        wait(&mut ui, 2);
        assert_eq!(told().len(), 1);
        // a click on it goes to the task
        notices::answer(&ctx, 4, Answer::Open);
        wait(&mut ui, 1);
        let doc = &ui.app().tab().doc;
        // (tabs have real paths: on Windows the temporary folder may have a
        // short name)
        let real = |p: &std::path::Path| nex_core::fs::canonicalize(p).unwrap();
        assert_eq!(doc.path.as_deref().map(real), Some(real(&file)));
        assert!(doc
            .line_text(doc.line_of(doc.sel.caret))
            .contains("] Stand-up"));
    });
}

#[test]
fn typed_and_missed() {
    super::isolated("reminders::typed_and_missed", || {
        set_clock(0, "09:00");
        // left by NotepadEX that was closed at 8:00
        let today = date::today();
        let since = today * date::DAY + 8 * 60;
        let config = crate::app::local_config_dir();
        std::fs::create_dir_all(&config).unwrap();
        let book = format!("{{\"since\":{since}}}");
        std::fs::write(config.join("reminders.json"), book).unwrap();
        let text = format!(
            "- [ ] Before ⏰ 07:00 📅 {0}\n- [ ] Meanwhile ⏰ 08:30 📅 {0}\n",
            date::iso(today)
        );
        std::fs::write(tasks_file(), text).unwrap();
        let mut ui = start(true);
        wait(&mut ui, 2);
        let all = told();
        assert_eq!(all.len(), 1, "{all:?}");
        assert!(all[0].contains("Meanwhile"));
        ui.shot("due_today_dark");

        // a task in a document that was never saved
        let line = format!("- [ ] Tea ⏰ 09:05 📅 {}", date::iso(today));
        ui.type_text(&line);
        wait(&mut ui, 4);
        assert!(shows(&ui, "Tea"), "listed as typed: {:?}", ui.text());
        set_clock(0, "09:05");
        wait(&mut ui, 2);
        let all = told();
        assert_eq!(all.len(), 1, "{all:?}");
        assert!(all[0].contains("Tea"));
        // ticked by hand: its reminder goes
        ui.app().pending_commands.push(crate::todo::CMD_TICK);
        wait(&mut ui, 4);
        assert!(!shows(&ui, "Tea"));
        assert!(ui.text().starts_with("- [x] Tea"));

        // turned off: nothing comes, the command still lists
        ui.app().todo.settings().remind = false;
        ui.app().todo.settings().today = false;
        click(&mut ui, "Hide Until Tomorrow");
        ui.app()
            .doc()
            .insert(&format!("\n- [ ] Off ⏰ 09:07 📅 {}", date::iso(today)));
        set_clock(0, "09:08");
        wait(&mut ui, 4);
        assert!(told().is_empty());
        ui.app().pending_commands.push(CMD_DUE);
        wait(&mut ui, 4);
        assert!(shows(&ui, "Off"));
    });
}
