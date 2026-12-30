//! View > CSV Table View: a CSV file edited as a spreadsheet.

use super::driver::{Seen, Ui};
use crate::csv_view::CMD_TABLE_VIEW;
use egui::accesskit::Role;
use egui::{pos2, Event, Key, Modifiers, PointerButton, Pos2};

const CTRL: Modifiers = Modifiers {
    alt: false,
    ctrl: true,
    shift: false,
    mac_cmd: false,
    command: true,
};
const NONE: Modifiers = Modifiers::NONE;
const SHIFT: Modifiers = Modifiers::SHIFT;
const TEXT: &str = "item,price,n\npen,1.50,10\nink,4,2\n\"cap, red\",2.25,4\n";

fn open(dark: bool, text: &str) -> Ui {
    let file = super::work_dir().join("prices.csv");
    std::fs::write(&file, text).unwrap();
    let mut ui = Ui::sized(dark, &[file], egui::vec2(1500.0, 800.0));
    let ctx = ui.h.ctx.clone();
    ui.app().run_command(&ctx, CMD_TABLE_VIEW);
    ui.settle();
    ui
}

/// Texts have what they say as their value, buttons as their label.
fn is(s: &Seen, text: &str) -> bool {
    s.label == text || (s.role == Role::Label && s.value == text)
}

fn seen(ui: &Ui, label: &str) -> Seen {
    let found = ui.seen().into_iter().find(|s| is(s, label));
    found.unwrap_or_else(|| {
        ui.shot(&format!("missing-{}", label.replace(' ', "-")));
        panic!("no {label:?}")
    })
}

/// The middle of a cell: `B3`.
fn at(ui: &Ui, cell: &str) -> Pos2 {
    let (col, row) = cell.split_at(1);
    let find = |name: String, new: &str| {
        let all = ui.seen();
        let found = all.iter().find(|s| is(s, &name));
        found.map_or_else(|| seen(ui, new).rect, |s| s.rect)
    };
    let x = find(format!("Column {col}"), "New Column").center().x;
    let y = find(format!("Row {row}"), "New Row").center().y;
    pos2(x - 12.0, y)
}

fn click(ui: &mut Ui, cell: &str) {
    let at = at(ui, cell);
    ui.click_at(at);
}

fn button(ui: &mut Ui, pos: Pos2, pressed: bool, modifiers: Modifiers) {
    ui.h.event(Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers,
    });
    ui.settle();
}

fn drag(ui: &mut Ui, from: &str, to: &str) {
    let (from, to) = (at(ui, from), at(ui, to));
    ui.hover(from);
    button(ui, from, true, NONE);
    ui.hover(to);
    button(ui, to, false, NONE);
}

fn double_click(ui: &mut Ui, cell: &str) {
    let pos = at(ui, cell);
    ui.hover(pos);
    for pressed in [true, false, true, false] {
        ui.h.input_mut().events.push(Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: NONE,
        });
    }
    ui.settle();
}

fn send(ui: &mut Ui, e: Event) {
    ui.h.event(e);
    ui.settle();
}

/// An entry of the menu that a button, or a right click on a cell, opens.
fn choose(ui: &mut Ui, menu: &str, entry: &str) {
    let press = |ui: &mut Ui, name: &str| {
        let all = ui.seen();
        let b = all
            .iter()
            // the menu is drawn over the toolbar
            .rfind(|s| s.role == Role::Button && s.label.starts_with(name) && s.enabled)
            .unwrap_or_else(|| {
                ui.shot("missing");
                panic!("no button {name:?}")
            });
        ui.click_at(b.rect.center());
    };
    if menu.len() == 2 {
        let at = at(ui, menu);
        ui.press_at(at, PointerButton::Secondary);
    } else {
        press(ui, menu);
    }
    press(ui, entry);
}

fn name(ui: &Ui, cell: &str) -> bool {
    ui.seen()
        .iter()
        .any(|s| s.role == Role::Label && is(s, cell))
}

#[test]
fn typing_and_keys() {
    super::isolated("csv_table::typing_and_keys", || {
        let mut ui = open(false, TEXT);
        // typed over a cell, Tab along, Enter back under the first
        click(&mut ui, "A3");
        ui.type_text("ball");
        ui.key(NONE, Key::Tab);
        ui.type_text("5");
        ui.key(NONE, Key::Enter);
        assert_eq!(
            ui.text(),
            "item,price,n\npen,1.50,10\nball,5,2\n\"cap, red\",2.25,4\n"
        );
        assert!(name(&ui, "A4"));
        // Escape leaves the cell; F2 and a double click go on in its text
        ui.type_text("zzz");
        ui.key(NONE, Key::Escape);
        ui.key(NONE, Key::F2);
        ui.type_text("dish");
        ui.key(NONE, Key::Enter);
        double_click(&mut ui, "C2");
        ui.type_text("5");
        // the click elsewhere keeps what was typed
        click(&mut ui, "B2");
        assert_eq!(
            ui.text(),
            "item,price,n\npen,1.50,105\nball,5,2\n\"cap, reddish\",2.25,4\n"
        );
        // the caret of the text follows
        let doc = ui.app().doc();
        assert_eq!(doc.slice(0, doc.sel.caret), "item,price,n\npen,");
        // past the end: a new row and a new column
        ui.key(CTRL, Key::End);
        ui.key(NONE, Key::ArrowDown);
        ui.type_text("7");
        ui.key(NONE, Key::ArrowRight);
        ui.type_text("x");
        ui.key(NONE, Key::Enter);
        assert!(ui.text().ends_with(",4\n,,7,x\n"), "{:?}", ui.text());
        // each was one step, and the menus' Undo has them
        ui.key(CTRL, Key::Z);
        ui.key(CTRL, Key::Z);
        assert!(ui.text().ends_with("2.25,4\n"));
        // Delete empties the selection, not the text of the editor
        ui.key(CTRL, Key::Home);
        ui.key(NONE, Key::ArrowDown);
        ui.key(SHIFT, Key::ArrowDown);
        ui.key(NONE, Key::Delete);
        assert_eq!(
            ui.text(),
            "item,price,n\n,1.50,105\n,5,2\n\"cap, reddish\",2.25,4\n"
        );
        ui.key(CTRL, Key::Z);
        assert!(ui.text().contains("\npen,1.50,105\nball,"));
        // the header is a row like the others
        double_click(&mut ui, "C1");
        ui.type_text("umber");
        ui.key(NONE, Key::Enter);
        assert!(ui.text().starts_with("item,price,number\n"));
    });
}

#[test]
fn blocks_are_copied_and_pasted() {
    super::isolated("csv_table::blocks_are_copied_and_pasted", || {
        let mut ui = open(true, TEXT);
        drag(&mut ui, "B2", "C4");
        assert!(seen(
            &ui,
            "Sum: 23.75   Average: 3.95833333333333   Min: 1.5   Max: 10   Count: 6"
        )
        .rect
        .is_positive());
        ui.shot("selection-dark");
        send(&mut ui, Event::Copy);
        assert_eq!(ui.clipboard, "1.50\t10\n4\t2\n2.25\t4");
        // from another spreadsheet, over the end of the table
        click(&mut ui, "C4");
        send(&mut ui, Event::Paste("1\t\"a\"\"b\"\r\n2\tc,d\r\n".into()));
        assert_eq!(
            ui.text(),
            "item,price,n\npen,1.50,10\nink,4,2\n\"cap, red\",2.25,1,\"a\"\"b\"\n,,2,\"c,d\"\n"
        );
        ui.key(CTRL, Key::Z);
        assert_eq!(ui.text(), TEXT);
        // one value into every selected cell
        drag(&mut ui, "C2", "C4");
        send(&mut ui, Event::Paste("0".into()));
        assert_eq!(
            ui.text(),
            "item,price,n\npen,1.50,0\nink,4,0\n\"cap, red\",2.25,0\n"
        );
        // the toolbar's buttons are the table's while it is in use
        choose(&mut ui, "Copy", "Paste");
        assert_eq!(ui.clipboard, "0\n0\n0");
        assert!(ui.text().ends_with("ink,4,0\n\"cap, red\",2.25,0\n"));
        // cut from here to there
        click(&mut ui, "A2");
        send(&mut ui, Event::Cut);
        click(&mut ui, "A3");
        choose(&mut ui, "A3", "Paste");
        assert_eq!(
            ui.text(),
            "item,price,n\n,1.50,0\npen,4,0\n\"cap, red\",2.25,0\n"
        );
    });
}

#[test]
fn rows_and_columns() {
    super::isolated("csv_table::rows_and_columns", || {
        let mut ui = open(false, TEXT);
        drag(&mut ui, "A2", "A3");
        choose(&mut ui, "Insert", "Insert 2 Rows Below");
        assert_eq!(
            ui.text(),
            "item,price,n\npen,1.50,10\nink,4,2\n,,\n,,\n\"cap, red\",2.25,4\n"
        );
        choose(&mut ui, "Delete", "Delete 2 Rows");
        assert_eq!(ui.text(), TEXT);
        // a whole column by its letter
        let b = seen(&ui, "Column B").rect;
        ui.click_at(pos2(b.left() + 20.0, b.center().y));
        choose(&mut ui, "B3", "Insert Column Left");
        assert_eq!(
            ui.text(),
            "item,,price,n\npen,,1.50,10\nink,,4,2\n\"cap, red\",,2.25,4\n"
        );
        choose(&mut ui, "Delete", "Delete Column");
        assert_eq!(ui.text(), TEXT);
        // a sorted table: the new row stays beside the one it was added to
        let sort = seen(&ui, "Sort by column B").rect.center();
        ui.click_at(sort);
        // pen 1.5, cap 2.25, ink 4
        let third = seen(&ui, "ink").rect.center().y;
        assert!(seen(&ui, "cap, red").rect.center().y < third);
        let ink = seen(&ui, "ink").rect.center();
        ui.click_at(ink);
        choose(&mut ui, "Insert", "Insert Row Above");
        assert_eq!(
            ui.text(),
            "item,price,n\npen,1.50,10\n,,\nink,4,2\n\"cap, red\",2.25,4\n"
        );
        ui.type_text("new");
        ui.key(NONE, Key::Enter);
        let y = |ui: &Ui, t: &str| seen(ui, t).rect.center().y;
        assert!(y(&ui, "cap, red") < y(&ui, "new") && y(&ui, "new") < y(&ui, "ink"));
        // no rows left at all
        ui.key(CTRL, Key::A);
        choose(&mut ui, "Delete", "Delete 5 Rows");
        assert_eq!(ui.text(), "");
        ui.shot("empty");
    });
}

#[test]
fn formulas() {
    super::isolated("csv_table::formulas", || {
        let mut ui = open(false, TEXT);
        // cells are clicked into a formula
        click(&mut ui, "D2");
        ui.type_text("=");
        click(&mut ui, "B2");
        ui.type_text("*");
        click(&mut ui, "C2");
        ui.key(NONE, Key::Enter);
        assert!(ui.text().contains("pen,1.50,10,=B2*C2\n"), "{}", ui.text());
        seen(&ui, "15");
        // filled down, the references go along
        drag(&mut ui, "D2", "D4");
        ui.key(CTRL, Key::D);
        assert!(ui
            .text()
            .contains("ink,4,2,=B3*C3\n\"cap, red\",2.25,4,=B4*C4\n"));
        click(&mut ui, "D1");
        ui.type_text("total");
        ui.key(NONE, Key::Enter);
        // the sum of the column, in a new row
        choose(&mut ui, "Σ Sum", "Sum");
        assert!(ui.text().ends_with(",,,=SUM(D2:D4)\n"), "{}", ui.text());
        seen(&ui, "32");
        ui.shot("formulas-light");
        // copied here: the formula; for others: what it shows
        send(&mut ui, Event::Copy);
        assert_eq!(ui.clipboard, "32");
        click(&mut ui, "C5");
        send(&mut ui, Event::Paste("32".into()));
        assert!(ui.text().ends_with(",,=SUM(C2:C4),=SUM(D2:D4)\n"));
        seen(&ui, "16");
        // a row taken away: the sums get shorter
        click(&mut ui, "A3");
        choose(&mut ui, "Delete", "Delete Row");
        assert!(ui.text().ends_with(",=B3*C3\n,,=SUM(C2:C3),=SUM(D2:D3)\n"));
        // a range dragged into a formula, in the bar above the table
        click(&mut ui, "A4");
        ui.type_text("=MAX(");
        drag(&mut ui, "B2", "C3");
        ui.type_text(")");
        ui.key(NONE, Key::Enter);
        assert!(ui.text().contains("\n=MAX(B2:C3),,"), "{}", ui.text());
        // the results take the place of the formulas
        ui.key(CTRL, Key::A);
        choose(&mut ui, "A4", "Replace Formulas with Results");
        assert_eq!(
            ui.text(),
            "item,price,n,total\npen,1.50,10,15\n\"cap, red\",2.25,4,9\n10,,14,24\n"
        );
        ui.key(CTRL, Key::Z);
        // the sum of an empty cell is of the numbers above
        click(&mut ui, "B4");
        choose(&mut ui, "Σ Sum", "Average");
        assert!(ui.text().contains("=AVERAGE(B2:B3)"));
    });
}

#[test]
fn the_formula_bar() {
    super::isolated("csv_table::the_formula_bar", || {
        let mut ui = open(true, "a;b\n1,5;=A2*2\n");
        seen(&ui, "3");
        click(&mut ui, "B2");
        let bar = ui
            .seen()
            .into_iter()
            .find(|s| s.role == Role::TextInput && s.value == "=A2*2")
            .expect("the formula");
        ui.click_at(bar.rect.right_center() - egui::vec2(10.0, 0.0));
        ui.type_text("+");
        click(&mut ui, "A2");
        ui.shot("formula-bar-dark");
        ui.key(NONE, Key::Enter);
        assert_eq!(ui.text(), "a;b\n1,5;=A2*2+A2\n");
        seen(&ui, "4,5");
        // a mistake says so
        ui.key(NONE, Key::ArrowUp);
        ui.type_text("=A9/0");
        ui.key(NONE, Key::Enter);
        seen(&ui, "#DIV/0!");
        // a read-only document is left alone
        ui.app().tab().view.read_only = true;
        let before = ui.text();
        click(&mut ui, "A2");
        ui.type_text("9");
        ui.key(NONE, Key::Delete);
        send(&mut ui, Event::Paste("x".into()));
        assert_eq!(ui.text(), before);
    });
}

#[test]
fn many_rows() {
    super::isolated("csv_table::many_rows", || {
        let rows: String = (1..50_000).map(|i| format!("{i},a\n")).collect();
        let mut ui = open(false, &format!("n,t\n{rows}"));
        click(&mut ui, "A2");
        ui.key(CTRL, Key::ArrowDown);
        assert!(name(&ui, "A50000"));
        let last = seen(&ui, "49999").rect;
        assert!(last.is_positive() && last.bottom() < 800.0);
        ui.key(NONE, Key::PageUp);
        ui.key(CTRL, Key::Home);
        seen(&ui, "Row 2");
        // the wheel scrolls, the header stays
        let at = at(&ui, "A5");
        ui.hover(at);
        ui.wheel(-400.0);
        seen(&ui, "Row 1");
        assert!(!ui.seen().iter().any(|s| is(s, "Row 2")));
    });
}

/// The table takes the place of the text in its own tab only, and the text
/// comes back at the cell that was selected.
#[test]
fn in_the_tab_of_the_file() {
    super::isolated("csv_table::in_the_tab_of_the_file", || {
        use crate::resources::cmd::*;
        let mut ui = open(false, TEXT);
        let ctx = ui.h.ctx.clone();
        let first = ui.app().active;
        let shows = |ui: &mut Ui, i: usize| crate::csv_view::shows(ui.app(), i);
        assert!(ui.app().command_checked(CMD_TABLE_VIEW));
        // the keyboard is in the cells at once
        ui.key(NONE, Key::ArrowDown);
        ui.key(NONE, Key::ArrowDown);
        ui.key(NONE, Key::ArrowRight);
        assert!(name(&ui, "B3"));
        ui.shot("in-its-tab");
        // another document is not a table, and this one stays one
        ui.app().new_document();
        ui.settle();
        let new = ui.app().active;
        assert!(!shows(&mut ui, new) && shows(&mut ui, first));
        assert!(!ui.app().command_checked(CMD_TABLE_VIEW));
        assert!(!ui.seen().iter().any(|s| is(s, "Column A")));
        ui.app().activate(first);
        ui.settle();
        assert!(name(&ui, "B3"));
        // the memory of the cells is freed out of sight (crate::sleep)
        let id = ui.app().tab().id;
        assert!(crate::csv_view::weight(ui.app(), id) > 0);
        ui.app().activate(new);
        ui.settle();
        crate::csv_view::free(ui.app(), id);
        assert_eq!(crate::csv_view::weight(ui.app(), id), 0);
        ui.app().activate(first);
        ui.settle();
        assert!(name(&ui, "B3"));
        // what is typed in a cell is kept by a command, and by another tab
        ui.type_text("5");
        ui.app().run_command(&ctx, IDM_FILE_SAVE);
        ui.settle();
        let file = super::work_dir().join("prices.csv");
        let saved = std::fs::read_to_string(&file).unwrap();
        assert!(saved.contains("\nink,5,2\n"), "{saved}");
        ui.type_text("6");
        ui.app().activate(new);
        ui.settle();
        assert_eq!(ui.text(), "");
        ui.app().activate(first);
        ui.settle();
        assert!(ui.text().contains("\nink,6,2\n"), "{}", ui.text());
        // a search selects the cell it finds
        let at = ui.text().find("pen").unwrap();
        ui.app().tab().doc.select(at, at + 3);
        ui.settle();
        assert!(name(&ui, "A2"));
        // nothing is deleted from a text that is not seen
        let pivot = seen(&ui, "Pivot Table").rect.center();
        ui.click_at(pivot);
        let before = ui.text();
        ui.app().run_command(&ctx, IDM_EDIT_SELECTALL);
        ui.app().run_command(&ctx, IDM_EDIT_DELETE);
        ui.settle();
        assert_eq!(ui.text(), before);
        ui.shot("pivot-in-its-tab");
        let cells = seen(&ui, "Table").rect.center();
        ui.click_at(cells);
        click(&mut ui, "C4");
        // the text again
        let text = seen(&ui, "Open as Text").rect.center();
        ui.click_at(text);
        assert!(!shows(&mut ui, first));
        let doc = ui.app().doc();
        assert!(doc.slice(0, doc.sel.caret).ends_with("\"cap, red\",2.25,"));
        ui.type_text("1");
        assert!(ui.text().ends_with(",2.25,14\n"), "{}", ui.text());
    });
}

/// A clone in another view has the text beside the table, or a table of its
/// own.
#[test]
fn a_clone_has_the_text_beside_the_table() {
    super::isolated("csv_table::a_clone_has_the_text_beside_the_table", || {
        use crate::resources::cmd::IDM_VIEW_CLONE_TO_ANOTHER_VIEW;
        let mut ui = open(true, TEXT);
        let ctx = ui.h.ctx.clone();
        let table = ui.app().active;
        let table = ui.app().tabs[table].id;
        ui.app().run_command(&ctx, IDM_VIEW_CLONE_TO_ANOTHER_VIEW);
        ui.settle();
        assert!(!ui.app().command_checked(CMD_TABLE_VIEW));
        let on = |ui: &mut Ui| {
            let app = ui.app();
            let i = app.tabs.iter().position(|t| t.id == table).unwrap();
            crate::csv_view::shows(app, i)
        };
        assert!(on(&mut ui));
        // typed in the text, seen in the table
        ui.app().tab().doc.insert("blue ");
        ui.settle();
        seen(&ui, "blue item");
        ui.shot("beside-its-text");
        // and the other way round
        click(&mut ui, "B2");
        ui.type_text("7");
        ui.key(NONE, Key::Enter);
        assert!(ui.text().contains("\npen,7,10\n"), "{}", ui.text());
        // two tables, each with a selection of its own
        ui.app().run_command(&ctx, IDM_VIEW_CLONE_TO_ANOTHER_VIEW);
        ui.settle();
        ui.app().run_command(&ctx, CMD_TABLE_VIEW);
        ui.settle();
        let columns = ui.seen().iter().filter(|s| is(s, "Column A")).count();
        assert_eq!(columns, 2);
        ui.shot("two-tables");
    });
}

/// The bars are there from the start, and are dragged to any row and column.
#[test]
fn scroll_bars() {
    super::isolated("csv_table::scroll_bars", || {
        let line = |i: usize| {
            let cells: Vec<String> = (0..26).map(|c| format!("value {i} {c}")).collect();
            cells.join(",") + "\n"
        };
        let text: String = (0..2000).map(line).collect();
        let mut ui = open(false, &text);
        ui.shot("scroll-bars");
        let corner = |ui: &Ui| {
            let seen = ui.seen();
            let cells = seen
                .iter()
                .filter(|s| s.role == Role::GridCell && s.label.starts_with("value "));
            cells.fold(egui::Rect::NOTHING, |r, s| r.union(s.rect)).max
        };
        let end = corner(&ui);
        let drag = |ui: &mut Ui, from: Pos2, to: Pos2| {
            ui.hover(from);
            button(ui, from, true, NONE);
            ui.hover(to);
            button(ui, to, false, NONE);
        };
        let top = seen(&ui, "Row 2").rect.top();
        let right = pos2(end.x + 6.0, top + 5.0);
        drag(&mut ui, right, pos2(right.x, end.y + 200.0));
        seen(&ui, "Row 2000");
        seen(&ui, "New Row");
        let left = seen(&ui, "Column A").rect.left();
        drag(
            &mut ui,
            pos2(left + 5.0, end.y + 6.0),
            pos2(1499.0, end.y + 6.0),
        );
        seen(&ui, "New Column");
        assert!(!ui.seen().iter().any(|s| is(s, "Column A")));
        ui.shot("scrolled-to-the-end");
        // nothing was selected by that
        assert!(name(&ui, "A1"));
        ui.key(CTRL, Key::Home);
        seen(&ui, "Column A");
        seen(&ui, "Row 2");
    });
}

/// Changes of two sheets of a workbook outlive a restart, and are in the
/// file once it is saved.
#[test]
fn sheets_of_a_workbook_are_kept() {
    super::isolated("csv_table::sheets_of_a_workbook_are_kept", || {
        use crate::csv_view::excel;
        let file = super::work_dir().join("budget.xlsx");
        let budget = include_bytes!("../../../../website/shots/files/budget.xlsx");
        std::fs::write(&file, budget).unwrap();
        let mut ui = Ui::sized(true, std::slice::from_ref(&file), egui::vec2(1500.0, 800.0));
        ui.settle();
        assert!(ui.text().contains("Travel,2026-01-15,450"), "{}", ui.text());
        let doc = &mut ui.app().tabs[0].doc;
        let at = doc.text().find("Travel").unwrap();
        doc.replace_range(at, at + 6, "Trips");
        excel::show_sheet(ui.app(), 0, 1);
        ui.settle();
        assert!(ui.text().starts_with("Who,What\nAda,"), "{}", ui.text());
        let doc = &mut ui.app().tabs[0].doc;
        doc.replace_range(9, 12, "Eva");
        let session = crate::session::snapshot(ui.app());
        drop(ui);

        let mut ui = Ui::sized(true, &[], egui::vec2(1500.0, 800.0));
        assert!(crate::session::apply(ui.app(), &session));
        ui.settle();
        assert!(ui.text().starts_with("Who,What\nEva,"), "{}", ui.text());
        assert!(ui.app().tabs[0].doc.is_dirty());
        assert_eq!(std::fs::read(&file).unwrap(), budget);
        ui.app().tabs[0].doc.save().unwrap();
        let saved = |sheet: usize| {
            let doc = excel::load(&file).unwrap().unwrap();
            let mut ui = Ui::sized(true, &[], egui::vec2(1500.0, 800.0));
            ui.app().push_opened(doc);
            let last = ui.app().tabs.len() - 1;
            if sheet > 0 {
                excel::show_sheet(ui.app(), last, sheet);
            }
            ui.app().tabs[last].doc.text()
        };
        assert!(saved(0).contains("Trips,2026-01-15,450"));
        assert!(saved(1).starts_with("Who,What\nEva,"));
    });
}

/// A system that refuses the locked-down process: a workbook is opened, and
/// saved, without it only once the user says so.
#[test]
fn workbooks_without_protection_are_asked_about() {
    super::isolated(
        "csv_table::workbooks_without_protection_are_asked_about",
        || {
            use crate::csv_view::excel;
            let file = super::work_dir().join("budget.xlsx");
            let budget = include_bytes!("../../../../website/shots/files/budget.xlsx");
            std::fs::write(&file, budget).unwrap();
            crate::apart::refuse_for_tests();
            let mut ui = Ui::sized(true, &[], egui::vec2(1500.0, 800.0));
            let open = |ui: &mut Ui| {
                ui.app().open_path(&file);
                ui.settle();
                let app = ui.app();
                excel::of(&app.tabs[app.active].doc).is_some()
            };
            let press = |ui: &mut Ui, label: &str| {
                let at = seen(ui, label).rect.center();
                ui.click_at(at);
                ui.settle();
            };
            assert!(!open(&mut ui));
            ui.shot("excel-unprotected");
            press(&mut ui, "Cancel");
            assert!(!ui.seen().iter().any(|s| is(s, "Cancel")));
            assert!(!open(&mut ui));
            press(&mut ui, "Continue Without Protection");
            let active = ui.app().active;
            assert!(excel::of(&ui.app().tabs[active].doc).is_some());
            assert!(ui.text().contains("Travel,2026-01-15,450"));
            assert_eq!(ui.message(), None);
        },
    );
}

/// How long the window waits in a table of 50 MB. Told, not checked:
/// `cargo test --release -- --ignored --nocapture a_table_of_50_mb`.
#[test]
#[ignore]
fn a_table_of_50_mb() {
    super::isolated("csv_table::a_table_of_50_mb", || {
        let mut text = String::from("id,name,city,price,n,total,date,note\n");
        let mut n = 0u64;
        while text.len() < 50_000_000 {
            n += 1;
            let price = n * 7919 % 100_000;
            let (whole, cents) = (price / 100, price % 100);
            text.push_str(&format!(
                "{n},Name {},City {},{whole}.{cents:02},{},{price},2026-12-{:02},\"note, {n}\"\n",
                n * 31 % 9973,
                n % 503,
                n % 17,
                n % 28 + 1
            ));
        }
        let kb = |what: &str| {
            let all = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
            let line = all.lines().find(|l| l.starts_with(what)).unwrap_or("");
            let kb = line.split_whitespace().nth(1).and_then(|n| n.parse().ok());
            kb.unwrap_or(0u64) / 1024
        };
        let file = super::work_dir().join("big.csv");
        std::fs::write(&file, &text).unwrap();
        drop(text);
        let mut ui = Ui::sized(false, &[file], egui::vec2(1500.0, 800.0));
        println!("{n} rows, {} MB before the table", kb("VmRSS"));
        let time = |ui: &mut Ui, what: &str, f: &mut dyn FnMut(&mut Ui)| {
            let start = std::time::Instant::now();
            f(ui);
            let ms = start.elapsed().as_secs_f64() * 1e3;
            let (now, most) = (kb("VmRSS"), kb("VmHWM"));
            println!("{what:<28}{ms:>9.1} ms {now:>6} MB, {most} MB at most");
        };
        let frames = |ui: &mut Ui| ui.settle();
        time(&mut ui, "open", &mut |ui| {
            let ctx = ui.h.ctx.clone();
            ui.app().run_command(&ctx, CMD_TABLE_VIEW);
            ui.settle();
        });
        click(&mut ui, "D3");
        time(&mut ui, "nothing", &mut |ui| frames(ui));
        for typed in ["12", "15", "18"] {
            ui.type_text(typed);
            time(&mut ui, "change a cell", &mut |ui| ui.key(NONE, Key::Enter));
        }
        time(&mut ui, "undo", &mut |ui| ui.key(CTRL, Key::Z));
        time(&mut ui, "redo", &mut |ui| ui.key(CTRL, Key::Y));
        time(&mut ui, "insert a row", &mut |ui| {
            choose(ui, "Insert", "Insert Row Above")
        });
        time(&mut ui, "sum of the column", &mut |ui| {
            choose(ui, "Σ Sum", "Sum")
        });
        ui.key(CTRL, Key::Home);
        click(&mut ui, "D3");
        ui.type_text("13");
        time(&mut ui, "change a cell with a sum", &mut |ui| {
            ui.key(NONE, Key::Enter)
        });
        time(&mut ui, "select the column", &mut |ui| {
            let s = seen(ui, "Column D").rect.center() - egui::vec2(12.0, 0.0);
            ui.click_at(s);
        });
        click(&mut ui, "D3");
        time(&mut ui, "sort by the column", &mut |ui| {
            let s = seen(ui, "Sort by column D").rect.center();
            ui.click_at(s);
        });
        ui.key(CTRL, Key::Home);
        ui.key(NONE, Key::ArrowDown);
        ui.type_text("14");
        time(&mut ui, "change a cell, sorted", &mut |ui| {
            ui.key(NONE, Key::Enter)
        });
        drop(ui);
        let rows = (2..200_000).map(|r| format!("{r},{},=A{r}*B{r},=D{}+C{r}\n", r % 7, r - 1));
        let file = super::work_dir().join("formulas.csv");
        std::fs::write(
            &file,
            format!("n,price,total,0\n{}", rows.collect::<String>()),
        )
        .unwrap();
        let mut ui = Ui::sized(false, &[file], egui::vec2(1500.0, 800.0));
        time(&mut ui, "open 400,000 formulas", &mut |ui| {
            let ctx = ui.h.ctx.clone();
            ui.app().run_command(&ctx, CMD_TABLE_VIEW);
            ui.settle();
        });
        ui.key(CTRL, Key::Home);
        ui.key(CTRL, Key::ArrowDown);
        ui.type_text("5");
        time(&mut ui, "change one they refer to", &mut |ui| {
            ui.key(NONE, Key::Enter)
        });
        ui.key(CTRL, Key::Home);
        ui.key(NONE, Key::ArrowDown);
        ui.type_text("5");
        time(&mut ui, "change one 200,000 need", &mut |ui| {
            ui.key(NONE, Key::Enter)
        });
    });
}
