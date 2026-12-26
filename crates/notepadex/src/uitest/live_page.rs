//! View > Live Preview in Browser: the browser gets what is in the editor.

use super::driver::Ui;
use super::{isolated, work_dir};
use std::io::{Read, Write};
use std::time::{Duration, Instant};

fn shows(ui: &Ui, text: &str) -> bool {
    ui.seen()
        .iter()
        .any(|s| s.label.contains(text) || s.value.contains(text))
}

fn click(ui: &mut Ui, text: &str) {
    let at = ui.seen().into_iter().find(|s| s.label == text);
    ui.click_at(at.expect(text).rect.center());
    ui.settle();
}

/// The headers and the body of an answer.
fn get(at: &str, path: &str, cookie: &str) -> (String, String) {
    let mut s = std::net::TcpStream::connect(at).unwrap();
    write!(
        s,
        "GET {path} HTTP/1.1\r\nHost: {at}\r\nCookie: {cookie}\r\n\r\n"
    )
    .unwrap();
    let mut all = String::new();
    s.read_to_string(&mut all).unwrap();
    let (head, body) = all.split_once("\r\n\r\n").unwrap();
    (head.to_owned(), body.to_owned())
}

/// Opens a link as a browser does: its server, the path and the cookie.
fn follow(link: &str) -> (String, String, String) {
    let (at, path) = link
        .strip_prefix("http://")
        .unwrap()
        .split_once('/')
        .unwrap();
    let (head, _) = get(at, &format!("/{path}"), "");
    let after = |name: &str| {
        let rest = head.split(name).nth(1).expect(name);
        rest.split(['\r', ';']).next().unwrap().to_owned()
    };
    (at.to_owned(), after("Location: "), after("Set-Cookie: "))
}

#[test]
fn a_page_is_shown_as_it_is_typed() {
    isolated("live_page::a_page_is_shown_as_it_is_typed", || {
        let dir = work_dir().join("site");
        std::fs::create_dir_all(dir.join("pages")).unwrap();
        let page = dir.join("pages/my page.html");
        std::fs::write(
            &page,
            "<!DOCTYPE html>\n<link rel=stylesheet href=../style.css>\n<p>Hello</p>\n",
        )
        .unwrap();
        std::fs::write(dir.join("style.css"), "p { color: red }\n").unwrap();
        let command = crate::live_page::CMD_LIVE_PAGE;
        let mut ui = Ui::sized(true, &[], egui::vec2(1000.0, 760.0));
        let run = |ui: &mut Ui| {
            let ctx = ui.h.ctx.clone();
            ui.app().run_command(&ctx, command);
            ui.settle();
        };
        // not saved yet: no server
        run(&mut ui);
        assert!(shows(&ui, "Save the page first"), "{:?}", ui.seen());
        assert!(!ui.app().live_page.is_on());
        click(&mut ui, "OK");

        ui.app().open_path(&page);
        ui.settle();
        super::take_outside();
        run(&mut ui);
        assert!(ui.app().live_page.is_on() && ui.app().command_checked(command));
        let opened = super::take_outside();
        let link = opened.iter().find_map(|o| o.find("http").map(|n| &o[n..]));
        let (at, path, cookie) = follow(link.expect("the browser opens"));
        assert!(at.starts_with("127.0.0.1:"), "{at}");
        assert_eq!(path, "/my%20page.html");
        assert!(get(&at, &path, &cookie).1.contains("<p>Hello</p>"));
        assert!(get(&at, &path, "").0.contains(" 403 "));

        // typed, not saved
        let doc = ui.app().doc();
        let end = doc.len_chars();
        doc.set_caret(end, false);
        doc.insert("<p>Typed ž</p>");
        ui.settle();
        assert!(get(&at, &path, &cookie).1.contains("<p>Typed ž</p>"));
        assert!(!std::fs::read_to_string(&page).unwrap().contains("Typed"));

        // the style sheet is in the folder above
        assert!(get(&at, "/style.css", &cookie).0.contains(" 404 "));
        let end = Instant::now() + Duration::from_secs(10);
        while !shows(&ui, "Not in this folder: /style.css") {
            assert!(Instant::now() < end, "{:?}", ui.seen());
            ui.frame();
        }
        ui.shot("live-preview");
        // no device of the network is let in unasked
        assert!(!shows(&ui, "Scan this"));

        click(
            &mut ui,
            "Let phones and other devices on my network open it",
        );
        assert!(shows(&ui, "Scan this"), "{:?}", ui.seen());
        ui.shot("live-preview-phone");
        click(&mut ui, "Copy Link for Devices");
        let (other, path, theirs) = follow(&ui.clipboard.clone());
        assert_ne!(other, at);
        assert!(get(&other, &path, &theirs).1.contains("<p>Typed ž</p>"));
        assert!(get(&other, &path, &cookie).0.contains(" 403 "));
        click(
            &mut ui,
            "Let phones and other devices on my network open it",
        );
        assert!(std::net::TcpStream::connect(&other).is_err());

        click(&mut ui, "Stop Preview");
        assert!(!ui.app().live_page.is_on());
        assert!(std::net::TcpStream::connect(&at).is_err());
        // on again: the page in the browser goes on
        run(&mut ui);
        assert!(get(&at, &path, &cookie).1.contains("<p>Typed ž</p>"));
    });
}
