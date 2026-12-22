//! Whole sessions over real connections on this computer.

use nex_collab::wire::DocInfo;
use nex_collab::{Event, Invite, Options, Session, State};
use nex_core::Document;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Side {
    session: Session,
    doc: Option<(u32, Document)>,
    events: Vec<Event>,
}

impl Side {
    fn turn(&mut self) {
        for e in self.session.poll() {
            if let Event::Opened(id) = e {
                let shared = self.session.docs.get_mut(&id).unwrap();
                let doc = Document::from_bytes(shared.text().as_bytes());
                shared.attach(&doc);
                self.doc = Some((id, doc));
            }
            self.events.push(e);
        }
        if let Some((id, doc)) = &mut self.doc {
            self.session.sync(*id, doc).unwrap();
            let at = |p| doc.char_to_offset(p);
            let sel = (at(doc.sel.anchor), at(doc.sel.caret));
            self.session.set_cursor(Some((*id, vec![sel])));
        }
    }

    fn doc(&mut self) -> &mut Document {
        &mut self.doc.as_mut().unwrap().1
    }

    fn text(&self) -> String {
        self.doc.as_ref().map_or(String::new(), |d| d.1.text())
    }
}

fn host(text: &str, can_edit: bool) -> Side {
    let options = Options {
        name: "Ann".into(),
        can_edit,
        internet: false,
    };
    let mut session = Session::host(&options, Arc::new(|| {})).unwrap();
    let doc = Document::from_bytes(text.as_bytes());
    let info = DocInfo {
        name: "/home/ann/a.txt".into(),
        eol: "lf".into(),
        language: None,
    };
    let id = session.share(info, &doc).unwrap();
    Side {
        session,
        doc: Some((id, doc)),
        events: vec![],
    }
}

/// The invitation, for this computer only.
fn invite(host: &Side) -> Invite {
    let i = host.session.invite().unwrap();
    Invite {
        addresses: vec![("127.0.0.1".parse().unwrap(), host.session.port().unwrap())],
        ..Invite::parse(&i.to_string()).unwrap()
    }
}

fn guest(invite: Invite, name: &str) -> Side {
    Side {
        session: Session::join(invite, name, Arc::new(|| {})),
        doc: None,
        events: vec![],
    }
}

fn until(sides: &mut [&mut Side], what: &str, mut done: impl FnMut(&[&mut Side]) -> bool) {
    let start = Instant::now();
    loop {
        sides.iter_mut().for_each(|s| s.turn());
        if done(sides) {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(30), "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn same(sides: &[&mut Side]) -> bool {
    sides.iter().all(|s| s.text() == sides[0].text())
}

#[test]
fn three_people_edit_at_once() {
    let mut a = host("hello world\n", true);
    let mut b = guest(invite(&a), "Bob");
    until(&mut [&mut a, &mut b], "Bob joins", |s| {
        s[1].text() == "hello world\n"
    });
    assert_eq!(b.session.docs.values().next().unwrap().info.name, "a.txt");
    a.doc().set_caret(5, false);
    a.doc().type_text(",");
    b.doc().set_caret(11, false);
    b.doc().type_text("!");
    // somebody who comes later gets the edits so far
    let mut c = guest(invite(&a), "Cleo");
    until(&mut [&mut a, &mut b, &mut c], "all have it", |s| {
        s.iter().all(|s| s.text() == "hello, world!\n")
    });
    for i in 0..60 {
        for (s, t) in [(&mut a, "a"), (&mut b, "ž"), (&mut c, "語")] {
            let len = s.doc().len_chars();
            if i % 7 == 0 {
                s.doc().set_caret(i * 31 % (len + 1), false);
            }
            if i % 5 == 0 {
                s.doc().delete_back();
            }
            s.doc().type_text(t);
            s.turn();
        }
    }
    until(&mut [&mut a, &mut b, &mut c], "they converge", |s| {
        same(s) && s[0].text().matches('語').count() > 40
    });
    // everybody sees the others' carets where they are
    c.doc().select(3, 1);
    until(&mut [&mut a, &mut b, &mut c], "Cleo's selection", |s| {
        let id = s[2].session.me;
        let (doc, d) = s[0].doc.as_ref().unwrap();
        s[0].session.people.get(&id).is_some_and(|p| {
            p.info.name == "Cleo"
                && s[0].session.selections(p, *doc)
                    == vec![(d.char_to_offset(3), d.char_to_offset(1))]
        })
    });
    assert_eq!(b.session.people.len(), 2);
    // leaving
    b.session.leave();
    until(&mut [&mut a, &mut c], "Bob leaves", |s| {
        s.iter()
            .all(|s| s.events.contains(&Event::Left("Bob".into())))
    });
    // removing somebody makes the old invitation worthless
    let old = invite(&a);
    let id = c.session.me;
    a.session.remove(id);
    until(&mut [&mut a, &mut c], "Cleo is removed", |s| {
        s[1].session.is_over()
    });
    let mut d = guest(old, "Dan");
    until(&mut [&mut a, &mut d], "Dan is refused", |s| {
        s[1].session.is_over()
    });
    let mut e = guest(invite(&a), "Eve");
    until(&mut [&mut a, &mut e], "Eve joins", |s| same(s));
    a.session.leave();
    until(
        &mut [&mut e],
        "the session ends",
        |s| matches!(&s[0].session.state, State::Ended(w) if w.contains("ended")),
    );
}

#[test]
fn viewers_only_watch() {
    let mut a = host("abc\n", false);
    let mut b = guest(invite(&a), "Bob");
    until(&mut [&mut a, &mut b], "Bob joins", |s| {
        s[1].text() == "abc\n"
    });
    b.doc().type_text("nope");
    a.doc().type_text(">");
    until(&mut [&mut a, &mut b], "Bob follows", |s| {
        s.iter().all(|s| s.text() == ">abc\n")
    });
    assert!(!b.session.is_over() && !b.session.can_edit);
}

/// A connection that can be cut.
struct Wire {
    port: u16,
    open: Arc<Mutex<(bool, Vec<TcpStream>)>>,
}

impl Wire {
    fn to(port: u16) -> Wire {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let wire = Wire {
            port: l.local_addr().unwrap().port(),
            open: Arc::new(Mutex::new((true, vec![]))),
        };
        let open = wire.open.clone();
        std::thread::spawn(move || {
            for near in l.incoming().flatten() {
                let mut o = open.lock().unwrap();
                if !o.0 {
                    continue;
                }
                let far = TcpStream::connect(("127.0.0.1", port)).unwrap();
                for (from, to) in [(&near, &far), (&far, &near)] {
                    let mut from = from.try_clone().unwrap();
                    let mut to = to.try_clone().unwrap();
                    std::thread::spawn(move || {
                        let mut buf = [0u8; 4096];
                        while let Ok(n @ 1..) = from.read(&mut buf) {
                            if to.write_all(&buf[..n]).is_err() {
                                break;
                            }
                        }
                        let _ = to.shutdown(Shutdown::Write);
                    });
                }
                o.1.extend([near, far]);
            }
        });
        wire
    }

    fn cut(&self) {
        let mut o = self.open.lock().unwrap();
        o.0 = false;
        for s in o.1.drain(..) {
            let _ = s.shutdown(Shutdown::Both);
        }
    }

    fn mend(&self) {
        self.open.lock().unwrap().0 = true;
    }
}

#[test]
fn a_lost_connection_comes_back_with_what_was_missed() {
    let mut a = host("one\ntwo\n", true);
    let mut through = invite(&a);
    let wire = Wire::to(a.session.port().unwrap());
    through.addresses[0].1 = wire.port;
    let mut b = guest(through, "Bob");
    until(&mut [&mut a, &mut b], "Bob joins", |s| same(s));
    let me = b.session.me;
    b.doc().type_text("before ");
    wire.cut();
    until(&mut [&mut a, &mut b], "it is noticed", |s| {
        s[1].session.state == State::Reconnecting
            && s[0].session.people.values().any(|p| p.info.away)
    });
    // both go on
    b.doc().type_text("offline ");
    let end = a.doc().len_chars();
    a.doc().set_caret(end, false);
    a.doc().type_text("three\n");
    a.turn();
    b.turn();
    assert_ne!(a.text(), b.text());
    wire.mend();
    until(&mut [&mut a, &mut b], "both have everything", |s| {
        s.iter()
            .all(|s| s.text() == "before offline one\ntwo\nthree\n")
    });
    assert_eq!(b.session.me, me);
    assert_eq!(b.session.state, State::Live);
    b.doc().type_text("x");
    until(&mut [&mut a, &mut b], "and go on", |s| {
        same(s) && s[0].text().contains('x')
    });
}
