//! Tabs dragged with the left mouse button and nothing else.

use super::driver::Ui;
use egui::{pos2, vec2, Event, Key, Modifiers, PointerButton, Pos2};

fn open(names: &[&str]) -> Ui {
    let files: Vec<_> = names
        .iter()
        .map(|n| {
            let f = super::work_dir().join(n);
            std::fs::write(&f, format!("text of {n}")).unwrap();
            f
        })
        .collect();
    Ui::sized(false, &files, vec2(1000.0, 700.0))
}

fn names(ui: &mut Ui) -> Vec<String> {
    ui.app().tabs.iter().map(|t| t.name()).collect()
}

fn views(ui: &mut Ui) -> usize {
    ui.app().views.layout.views().len()
}

fn button(ui: &mut Ui, pos: Pos2, pressed: bool) {
    ui.h.event(Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    });
    ui.settle();
}

/// Takes tab `i` to `to`, still holding it.
fn pull(ui: &mut Ui, i: usize, to: Pos2) {
    let from = ui.app().tab_rects[i].left_center() + vec2(12.0, 0.0);
    ui.hover(from);
    button(ui, from, true);
    for step in 1..=5 {
        ui.hover(from + (to - from) * (step as f32 / 5.0));
    }
}

fn drag(ui: &mut Ui, i: usize, to: Pos2) {
    pull(ui, i, to);
    button(ui, to, false);
}

#[test]
fn along_the_tab_bar() {
    super::isolated("tabs::along_the_tab_bar", || {
        let mut ui = open(&["a.txt", "b.txt", "c.txt"]);
        let last = ui.app().tab_rects[2].center();
        drag(&mut ui, 0, last + vec2(10.0, 0.0));
        assert_eq!(names(&mut ui), ["b.txt", "c.txt", "a.txt"]);
        // past the last tab, on the empty part of the bar: still a tab here
        drag(&mut ui, 0, pos2(900.0, last.y));
        assert_eq!(names(&mut ui), ["c.txt", "a.txt", "b.txt"]);
        assert_eq!(views(&mut ui), 1);
        assert!(super::take_outside().is_empty());
    });
}

#[test]
fn to_an_edge_opens_a_view() {
    super::isolated("tabs::to_an_edge_opens_a_view", || {
        let mut ui = open(&["a.txt", "b.txt"]);
        let area = ui.app().views.area;
        drag(&mut ui, 0, area.right_center() - vec2(20.0, 0.0));
        assert_eq!(views(&mut ui), 2);
        assert_eq!(ui.text(), "text of a.txt");
        assert!(super::take_outside().is_empty());
    });
}

#[test]
fn to_an_edge_of_a_later_view() {
    super::isolated("tabs::to_an_edge_of_a_later_view", || {
        let mut ui = open(&["a.txt", "b.txt", "c.txt"]);
        let area = ui.app().views.area;
        // c below, then b on the right of c, not of a
        drag(&mut ui, 2, area.center_bottom() - vec2(0.0, 20.0));
        drag(&mut ui, 1, pos2(area.right() - 30.0, area.bottom() - 100.0));
        assert_eq!(views(&mut ui), 3);
        let v = ui.app().tab().split.view;
        assert_eq!(ui.text(), "text of b.txt");
        let pane = ui.app().views.panes.iter().find(|p| p.view == v);
        let at = pane.map(|p| p.rect).unwrap();
        assert!(at.left() > area.center().x - 10.0, "{at:?}");
        assert!(at.top() > area.center().y - 10.0, "{at:?}");
    });
}

#[test]
fn to_the_middle_opens_a_window() {
    super::isolated("tabs::to_the_middle_opens_a_window", || {
        let mut ui = open(&["a.txt", "b.txt"]);
        let middle = ui.app().views.area.center();
        drag(&mut ui, 0, middle);
        let asked = super::take_outside();
        assert!(
            asked.len() == 1 && asked[0].starts_with("new window"),
            "{asked:?}"
        );
        assert_eq!(names(&mut ui), ["b.txt"]);
        // the only tab of a window has its own window already
        drag(&mut ui, 0, middle);
        assert!(super::take_outside().is_empty());
        assert_eq!(names(&mut ui), ["b.txt"]);
    });
}

#[test]
fn escape_lets_go() {
    super::isolated("tabs::escape_lets_go", || {
        let mut ui = open(&["a.txt", "b.txt"]);
        let middle = ui.app().views.area.center();
        pull(&mut ui, 0, middle);
        ui.key(Modifiers::NONE, Key::Escape);
        button(&mut ui, middle, false);
        assert!(super::take_outside().is_empty());
        assert_eq!(names(&mut ui), ["a.txt", "b.txt"]);
        assert_eq!(views(&mut ui), 1);
    });
}

/// A tab that comes from another window, dropped at `at`.
fn arrive(ui: &mut Ui, name: &str, at: Pos2) {
    let payload = crate::multiwindow::TabPayload {
        path: None,
        untitled: name.into(),
        text: "from elsewhere".into(),
        encoding: nex_core::Encoding::Utf8,
        eol: nex_core::Eol::Unix,
        dirty: true,
        anchor: 0,
        caret: 0,
        help: None,
    };
    let place = ui.app().arrival(at).map(|(place, _)| place);
    crate::multiwindow::receive_tab(ui.app(), payload, place);
    ui.settle();
    assert_eq!(ui.text(), "from elsewhere");
    assert!(ui.app().doc().is_dirty());
}

#[test]
fn from_another_window() {
    super::isolated("tabs::from_another_window", || {
        let mut ui = open(&["a.txt", "b.txt"]);
        let area = ui.app().views.area;
        // between the two tabs
        let second = ui.app().tab_rects[1].left_center();
        arrive(&mut ui, "one", second);
        assert_eq!(names(&mut ui), ["a.txt", "one", "b.txt"]);
        // in the middle: a tab like the others
        arrive(&mut ui, "two", area.center());
        assert_eq!(names(&mut ui), ["a.txt", "one", "b.txt", "two"]);
        assert_eq!(views(&mut ui), 1);
        // at an edge: a view of its own
        arrive(&mut ui, "three", area.left_center() + vec2(20.0, 0.0));
        assert_eq!(views(&mut ui), 2);
        // into the view it is dropped on
        let main = ui
            .app()
            .views
            .panes
            .iter()
            .find(|p| p.view == crate::views::MAIN)
            .map(|p| p.rect.center())
            .unwrap();
        arrive(&mut ui, "four", main);
        assert_eq!(views(&mut ui), 2);
        assert_eq!(
            names(&mut ui),
            ["a.txt", "one", "b.txt", "two", "four", "three"]
        );
    });
}

#[test]
fn into_an_untouched_window() {
    super::isolated("tabs::into_an_untouched_window", || {
        let mut ui = open(&[]);
        let area = ui.app().views.area;
        arrive(&mut ui, "one", area.left_center() + vec2(20.0, 0.0));
        assert_eq!(names(&mut ui), ["one"]);
        assert_eq!(views(&mut ui), 1);
    });
}

fn set(ui: &mut Ui, box_id: &str, on: bool) {
    let page = crate::window_prefs::TAB_BAR;
    ui.app()
        .dialogs
        .preference_page_mut(page)
        .set_checked(box_id, on);
    ui.settle();
}

/// The button at the end of a bar whose tabs do not fit.
fn all_tabs(ui: &Ui) -> Option<egui::Rect> {
    let mut seen = ui.seen().into_iter();
    seen.find(|s| s.label == "Show All Tabs").map(|s| s.rect)
}

/// The shown tab is on the screen, all of it, and not under the button.
fn assert_shown(ui: &mut Ui) {
    let active = ui.app().active;
    let tab = ui.app().tab_rects[active];
    let bar = ui.app().single_tab_bar();
    let end = all_tabs(ui).unwrap();
    assert!(bar.expand(0.5).contains_rect(tab), "{active}: {tab} {bar}");
    assert!(!end.shrink(0.5).intersects(tab), "{active}: {tab} {end}");
}

#[test]
fn a_list_of_tabs_that_do_not_fit() {
    super::isolated("tabs::a_list_of_tabs_that_do_not_fit", || {
        let files: Vec<String> = (0..30).map(|i| format!("file-{i:02}.txt")).collect();
        let files: Vec<&str> = files.iter().map(String::as_str).collect();
        let mut ui = open(&files);
        for vertical in [false, true] {
            set(&mut ui, "IDC_CHECK_TAB_VERTICAL", vertical);
            assert_shown(&mut ui);
            for pick in [0, 15, 3] {
                let button = all_tabs(&ui).unwrap();
                ui.click_at(button.center());
                ui.shot(&format!("tab-list-{vertical}-{pick}"));
                let label = format!("{}: file-{pick:02}.txt", pick + 1);
                let entry = ui.seen().into_iter().find(|s| s.label == label);
                ui.click_at(entry.expect(&label).rect.center());
                assert_eq!(ui.app().active, pick);
                assert_shown(&mut ui);
                ui.shot(&format!("tab-bar-{vertical}-{pick}"));
            }
            // by the keyboard, from the first tab back to the last
            ui.app().activate(0);
            ui.settle();
            ui.app().activate(29);
            ui.settle();
            assert_shown(&mut ui);
        }
        // more rows instead
        set(&mut ui, "IDC_CHECK_TAB_VERTICAL", false);
        set(&mut ui, "IDC_CHECK_TAB_MULTILINE", true);
        assert_eq!(all_tabs(&ui), None);
        set(&mut ui, "IDC_CHECK_TAB_MULTILINE", false);
        assert!(all_tabs(&ui).is_some());
        // a tab is dragged along a bar that does not start at the first one
        let active = ui.app().active;
        assert_eq!(active, 29);
        let before = ui.app().tab_rects[27].left_center() + vec2(5.0, 0.0);
        drag(&mut ui, 29, before);
        assert_eq!(ui.app().active, 27);
        assert_eq!(names(&mut ui)[27], "file-29.txt");
        // they fit
        for _ in 0..27 {
            let id = ui.app().tabs[0].id;
            ui.app().remove_tab(id);
        }
        ui.settle();
        assert_eq!(all_tabs(&ui), None);
        let first = ui.app().tab_rects[0];
        assert_eq!(first.left(), ui.app().single_tab_bar().left());
    });
}
