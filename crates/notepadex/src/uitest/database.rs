//! View > Database: the rows of a table, changed in the grid.

use super::driver::{Seen, Ui};
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use nex_db::{Config, Connection, Event, Limit, Value};
use std::path::Path;
use std::time::{Duration, Instant};

/// Runs statements on the file, past the program; the rows of the last.
fn sql(path: &Path, statements: &[&str]) -> Vec<Vec<Value>> {
    let config = Config {
        path: path.display().to_string(),
        ..Default::default()
    };
    crate::database::start_process();
    let mut c = Connection::open(config, || Ok(String::new()), || {});
    let list = statements.iter().map(|s| s.to_string()).collect();
    c.run(list, Limit::rows(100));
    let mut rows = Vec::new();
    loop {
        match c.poll() {
            Some(Event::Statement { result, .. }) => rows = result.unwrap().remove(0).rows,
            Some(Event::Done { .. }) => return rows,
            Some(Event::Failed(e)) => panic!("{e}"),
            _ => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}

fn find(ui: &Ui, text: &str) -> Option<Seen> {
    let mut all = ui.seen().into_iter();
    all.find(|s| s.label.trim() == text || s.value.trim() == text)
}

/// Waits for the text, and until it stays in its place: a grid that just got
/// its rows moves them once more when it knows how wide its columns are.
fn wait(ui: &mut Ui, text: &str) -> Seen {
    let started = Instant::now();
    loop {
        if let Some(s) = find(ui, text) {
            ui.frame();
            if find(ui, text).is_some_and(|again| again.rect == s.rect) {
                return s;
            }
        }
        if started.elapsed() > Duration::from_secs(20) {
            ui.shot("missing");
            panic!("no {text:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
        ui.settle();
    }
}

fn press(ui: &mut Ui, button: &str) {
    let at = ui
        .seen()
        .into_iter()
        .find(|s| s.role == Role::Button && s.label == button && s.enabled)
        .unwrap_or_else(|| panic!("no button {button:?}"));
    ui.click_at(at.rect.center());
}

fn double_click(ui: &mut Ui, text: &str) {
    let at = wait(ui, text).rect.center();
    double_click_at(ui, at);
}

fn double_click_at(ui: &mut Ui, pos: egui::Pos2) {
    ui.hover(pos);
    // in one frame: frames are too far apart here for a double click
    for pressed in [true, false, true, false] {
        ui.h.input_mut().events.push(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    ui.settle();
}

fn menu(ui: &mut Ui, cell: &str, entry: &str) {
    let at = wait(ui, cell).rect.center();
    ui.press_at(at, egui::PointerButton::Secondary);
    press(ui, entry);
}

fn replace(ui: &mut Ui, text: &str) {
    ui.key(Modifiers::COMMAND, Key::A);
    ui.type_text(text);
}

#[test]
fn rows_are_changed() {
    super::isolated("database::rows_are_changed", || {
        let path = std::env::temp_dir().join(format!("nex-ui-rows-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        nex_db::create_sqlite(&path).unwrap();
        sql(
            &path,
            &[
                "create table people (id integer primary key, name text not null, city text, age int)",
                "insert into people values (1, 'Ada', 'London', 36), (2, 'Bob', 'Oslo', 41), (3, 'Cleo', 'Cairo', 39)",
                "create view elders as select * from people where age > 38",
            ],
        );
        let read = || {
            sql(
                &path,
                &["select id, name, city, age from people order by id"],
            )
        };
        let before = read();
        let files = [path.clone()];
        let mut ui = Ui::sized(false, &files, egui::vec2(1300.0, 800.0));
        double_click(&mut ui, "people");
        wait(&mut ui, "Cleo");

        // typed in a cell, then in the next one
        double_click(&mut ui, "Ada");
        replace(&mut ui, "Ada L.");
        ui.key(Modifiers::NONE, Key::Tab);
        replace(&mut ui, "Paris");
        ui.key(Modifiers::NONE, Key::Enter);
        // Escape leaves the cell as it was
        double_click(&mut ui, "Oslo");
        replace(&mut ui, "Bergen");
        ui.key(Modifiers::NONE, Key::Escape);
        assert!(find(&ui, "Oslo").is_some() && find(&ui, "Bergen").is_none());
        menu(&mut ui, "41", "Set to NULL");
        menu(&mut ui, "Cleo", "Delete Row");
        press(&mut ui, "Add Row");
        // a new row's name, left to its default so far
        let row = wait(&mut ui, "new").rect.center().y;
        let name = wait(&mut ui, "Bob").rect.center().x;
        double_click_at(&mut ui, egui::pos2(name, row));
        ui.type_text("Dan");
        ui.key(Modifiers::NONE, Key::Enter);
        ui.shot("grid");
        // nothing is written yet, and nothing reads the table again
        assert_eq!(read(), before);
        let refresh = |ui: &Ui| ui.seen().into_iter().find(|s| s.label == "Refresh");
        assert!(!refresh(&ui).unwrap().enabled);

        // someone deletes a row meanwhile: none of the changes is made
        press(&mut ui, "Commit Changes (4)...");
        ui.shot("review");
        let shown = "DELETE FROM \"main\".\"people\" WHERE \"id\" = 3;\n\
                     UPDATE \"main\".\"people\" SET \"name\" = 'Ada L.', \"city\" = 'Paris' WHERE \"id\" = 1;\n\
                     UPDATE \"main\".\"people\" SET \"age\" = NULL WHERE \"id\" = 2;\n\
                     INSERT INTO \"main\".\"people\" (\"name\") VALUES ('Dan');";
        assert!(ui.seen().iter().any(|s| s.value.trim() == shown));
        sql(&path, &["delete from people where id = 2"]);
        press(&mut ui, "Commit");
        let started = Instant::now();
        while !ui.seen().iter().any(|s| {
            s.label.contains("The row was not found") || s.value.contains("The row was not found")
        }) {
            assert!(started.elapsed() < Duration::from_secs(20));
            ui.settle();
        }
        ui.shot("refused");
        assert_eq!(read(), [before[0].clone(), before[2].clone()]);
        // and it is back: now all of them are
        sql(&path, &["insert into people values (2, 'Bob', 'Oslo', 41)"]);
        press(&mut ui, "Commit");
        let started = Instant::now();
        while find(&ui, "new").is_some() {
            assert!(started.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(20));
            ui.settle();
        }
        let t = |s: &str| Value::Text(s.into());
        assert_eq!(
            read(),
            [
                vec![Value::Int(1), t("Ada L."), t("Paris"), Value::Int(36)],
                vec![Value::Int(2), t("Bob"), t("Oslo"), Value::Null],
                vec![Value::Int(3), t("Dan"), Value::Null, Value::Null],
            ]
        );
        assert!(refresh(&ui).unwrap().enabled);

        // discarded, after a question
        double_click(&mut ui, "Paris");
        replace(&mut ui, "Rome");
        ui.key(Modifiers::NONE, Key::Enter);
        press(&mut ui, "Discard...");
        press(&mut ui, "Discard");
        assert!(find(&ui, "Paris").is_some() && find(&ui, "Rome").is_none());

        // a view only shows its rows
        double_click(&mut ui, "elders");
        ui.settle();
        let add = ui.seen().into_iter().find(|s| s.label == "Add Row");
        assert!(!add.is_some_and(|a| a.enabled));
        drop(ui);
        let _ = std::fs::remove_file(&path);
    });
}

fn type_in_document(ui: &mut Ui, text: &str) {
    ui.app().tab().view.focus = true;
    ui.settle();
    for c in text.chars() {
        ui.type_text(&c.to_string());
    }
}

fn listed(ui: &mut Ui) -> Vec<String> {
    let list = ui.app().tab().view.lsp.completion.clone();
    list.map_or(Vec::new(), |l| {
        l.entries.into_iter().map(|e| e.label).collect()
    })
}

/// A SQL document on a connected database offers its tables and columns,
/// and its statement has a plan.
#[test]
fn names_and_plans_in_a_document() {
    super::isolated("database::names_and_plans_in_a_document", || {
        let dir = super::work_dir();
        let path = dir.join("shop.db");
        let _ = std::fs::remove_file(&path);
        nex_db::create_sqlite(&path).unwrap();
        sql(
            &path,
            &[
                "create table customers (id integer primary key, name text not null, city text)",
                "create table orders (id integer primary key, customer_id integer, total real, \"Paid On\" text)",
                "create view big_orders as select * from orders where total > 100",
            ],
        );
        let doc = dir.join("query.sql");
        std::fs::write(&doc, "").unwrap();
        let files = [path.clone(), doc];
        let mut ui = Ui::sized(false, &files, egui::vec2(1300.0, 800.0));
        wait(&mut ui, "customers");
        assert!(ui.app().tab().name().contains("query.sql"));

        type_in_document(&mut ui, "SELECT * FROM cu");
        assert_eq!(listed(&mut ui)[0], "customers");
        ui.key(Modifiers::NONE, Key::Enter);
        type_in_document(&mut ui, " c JOIN ord");
        assert_eq!(listed(&mut ui)[..2], ["orders", "big_orders"]);
        ui.key(Modifiers::NONE, Key::Enter);
        // the columns come with the dot, and only they
        type_in_document(&mut ui, " o ON o.");
        ui.shot("columns");
        assert_eq!(
            listed(&mut ui),
            ["id", "customer_id", "total", "\"Paid On\""]
        );
        type_in_document(&mut ui, "cu");
        assert_eq!(listed(&mut ui), ["customer_id"]);
        ui.key(Modifiers::NONE, Key::Enter);
        type_in_document(&mut ui, " = c.i");
        assert_eq!(listed(&mut ui), ["id"]);
        ui.key(Modifiers::NONE, Key::Enter);
        // a name in quotes gets one closing quote, typed already or not
        type_in_document(&mut ui, " WHERE \"Pa");
        assert_eq!(listed(&mut ui), ["\"Paid On\""]);
        ui.key(Modifiers::NONE, Key::Enter);
        let query =
            "SELECT * FROM customers c JOIN orders o ON o.customer_id = c.id WHERE \"Paid On\"";
        assert_eq!(ui.text(), query);

        let ctx = ui.h.ctx.clone();
        ui.app().run_command(&ctx, crate::database::CMD_DB_EXPLAIN);
        wait(&mut ui, "Plan 1");
        ui.shot("plan");
        let seen = ui.seen();
        assert!(seen
            .iter()
            .any(|s| s.label.starts_with("SCAN o\nReads the whole table")));
        assert!(seen.iter().any(|s| s.label.starts_with("SEARCH c")));
        // a run's results leave it there
        ui.app().run_command(&ctx, crate::database::CMD_DB_RUN);
        wait(&mut ui, "Result 1");
        assert!(find(&ui, "Plan 1").is_some());
        // SQLite cannot measure: Messages says so
        ui.app().run_command(&ctx, crate::database::CMD_DB_MEASURE);
        let started = Instant::now();
        while !ui
            .seen()
            .iter()
            .any(|s| s.label.contains("does not measure") || s.value.contains("does not measure"))
        {
            assert!(started.elapsed() < Duration::from_secs(20));
            ui.settle();
        }
        assert_eq!(ui.text(), query);
    });
}

/// Where the system refuses the locked-down process, a database is read only
/// once the user says so.
#[test]
fn without_the_process() {
    super::isolated("database::without_the_process", || {
        // a program that never shuts itself in
        nex_db::start_with(&["--list"]);
        let path = std::env::temp_dir().join(format!("nex-ui-refused-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        nex_db::create_sqlite(&path).unwrap();
        let files = [path.clone()];
        let mut ui = Ui::sized(false, &files, egui::vec2(1300.0, 800.0));
        let at = wait(&mut ui, "Open Without Protection").rect.center();
        assert!(find(&ui, "No tables").is_none());
        ui.shot("refused");
        ui.click_at(at);
        wait(&mut ui, "No tables");
        assert!(find(&ui, "Open Without Protection").is_none());
        let _ = std::fs::remove_file(&path);
    });
}
