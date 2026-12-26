//! Whole sessions over real connections on this computer.

use nex_collab::wire::{Answer, Ask, DocInfo, Query, ScreenInfo, Tile};
use nex_collab::{Cue, Event, Invite, Options, Relay, Session, State, Through};
use nex_core::Document;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Side {
    /// Lets in everybody who wants to join.
    open: bool,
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
        if self.open {
            for (id, _) in self.session.knocks().to_vec() {
                self.session.admit(id, true);
            }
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
    host_at(None, text, can_edit)
}

fn host_at(relay: Option<Relay>, text: &str, can_edit: bool) -> Side {
    let options = Options {
        name: "Ann".into(),
        can_edit,
        internet: false,
        relay,
        lifetime: Duration::from_secs(600),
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
        open: true,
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
        open: true,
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
    until(&mut [&mut a, &mut e], "Eve joins", same);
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
    /// What went over it.
    seen: Arc<Mutex<Vec<u8>>>,
    open: Arc<Mutex<(bool, Vec<TcpStream>)>>,
}

impl Wire {
    fn to(port: u16) -> Wire {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let wire = Wire {
            port: l.local_addr().unwrap().port(),
            seen: Arc::default(),
            open: Arc::new(Mutex::new((true, vec![]))),
        };
        let open = wire.open.clone();
        let seen = wire.seen.clone();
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
                    let seen = seen.clone();
                    std::thread::spawn(move || {
                        let mut buf = [0u8; 4096];
                        while let Ok(n @ 1..) = from.read(&mut buf) {
                            seen.lock().unwrap().extend(&buf[..n]);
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
    until(&mut [&mut a, &mut b], "Bob joins", same);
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

/// A folder with a file to share and one that is not for others.
fn project(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("nex-shared-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(dir.join(".env"), "PASSWORD=main").unwrap();
    dir
}

/// Does what the app of the one who shares does with what is asked.
fn serve(a: &mut Side, dir: &std::path::Path) {
    let asked: Vec<_> = a
        .events
        .extract_if(.., |e| matches!(e, Event::Asked(..)))
        .collect();
    for e in asked {
        let Event::Asked(who, n, ask) = e else {
            continue;
        };
        match ask {
            Ask::Open(path) => {
                let found = a.session.folder().unwrap().files().find_text(&path);
                let answer = match found {
                    Ok(file) => {
                        assert_eq!(file, dir.join(&path));
                        let doc = Document::load(&file).unwrap();
                        let info = DocInfo {
                            name: "main.rs".into(),
                            eol: "lf".into(),
                            language: None,
                        };
                        let id = a.session.share_at(info, &doc, Some(path)).unwrap();
                        a.doc = Some((id, doc));
                        Answer::Opened(id)
                    }
                    Err(why) => Answer::Failed(why),
                };
                a.session.answer(who, n, answer);
            }
            Ask::Search(q) => a.session.search(who, n, &q, Default::default()),
            Ask::Save(id) => a.session.answer(who, n, Answer::Saved(id)),
            _ => {}
        }
    }
}

/// What came back for the question `n`.
fn answers(s: &Side, n: u32) -> Vec<Answer> {
    s.events
        .iter()
        .filter_map(|e| match e {
            Event::Answered(m, a) if *m == n => Some(a.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_folder_is_browsed_opened_and_searched() {
    let dir = project("folder");
    let mut a = host("alone\n", true);
    a.session.share_folder(&dir).unwrap();
    let mut b = guest(invite(&a), "Bob");
    let mut c = guest(invite(&a), "Cleo");
    let listed = |s: &Side| s.session.project.as_ref().map(|p| p.files.clone());
    until(&mut [&mut a, &mut b, &mut c], "the files are listed", |s| {
        s[1..]
            .iter()
            .all(|s| listed(s).is_some_and(|f| f == ["src/main.rs"]) && s.doc.is_some())
    });
    let asks = |what: Ask, a: &mut Side, b: &mut Side, c: &mut Side| {
        let n = b.session.ask(what).unwrap();
        let start = Instant::now();
        loop {
            for s in [&mut *a, &mut *b, &mut *c] {
                s.turn();
            }
            serve(a, &dir);
            let got = answers(b, n);
            if got.last().is_some_and(|l| !matches!(l, Answer::Found(_))) {
                return got;
            }
            assert!(start.elapsed() < Duration::from_secs(30), "no answer");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    // nothing but what is listed
    for no in [".env", "../x", "src/../.env", "/etc/passwd", "src"] {
        let got = asks(Ask::Open(no.into()), &mut a, &mut b, &mut c);
        assert!(matches!(&got[..], [Answer::Failed(_)]), "{no}: {got:?}");
    }
    let query = |text: &str| {
        Ask::Search(Query {
            text: text.into(),
            ..Default::default()
        })
    };
    let got = asks(query("MAIN"), &mut a, &mut b, &mut c);
    let [Answer::Found(f), Answer::Searched(false)] = &got[..] else {
        panic!("{got:?}");
    };
    assert_eq!(
        (f.len(), f[0].path.as_str(), f[0].line),
        (1, "src/main.rs", 0)
    );

    // it opens for the one who asked only, and is edited by all
    let opened = |s: &Side| {
        s.events
            .iter()
            .filter(|e| matches!(e, Event::Opened(_)))
            .count()
    };
    let got = asks(Ask::Open("src/main.rs".into()), &mut a, &mut b, &mut c);
    let Answer::Opened(id) = got[0] else {
        panic!("{got:?}");
    };
    assert_eq!((opened(&b), opened(&c)), (1, 1));
    assert_eq!(b.session.path(id), Some("src/main.rs"));
    let text = b.session.docs[&id].text();
    let doc = Document::from_bytes(text.as_bytes());
    b.session.docs.get_mut(&id).unwrap().attach(&doc);
    b.doc = Some((id, doc));
    b.doc().type_text("// Bob\n");
    until(&mut [&mut a, &mut b, &mut c], "the edit arrives", |s| {
        s[0].text() == "// Bob\nfn main() {}\n"
    });
    let got = asks(Ask::Save(id), &mut a, &mut b, &mut c);
    assert_eq!(got, [Answer::Saved(id)]);

    // somebody who comes later has it too, without it opening
    let mut d = guest(invite(&a), "Dan");
    until(&mut [&mut a, &mut d], "Dan joins", |s| {
        s[1].session.docs.len() == 2 && s[1].session.project.is_some()
    });
    assert_eq!(opened(&d), 1);
    assert_eq!(d.session.at_path("src/main.rs"), Some(id));

    // a new file shows up
    std::fs::write(dir.join("new.txt"), "x").unwrap();
    until(&mut [&mut a, &mut b, &mut c], "the new file", |s| {
        listed(s[1]).is_some_and(|f| f.len() == 2)
    });
    // no longer shared: nothing can be asked for
    a.session.unshare_folder();
    until(&mut [&mut a, &mut b, &mut c], "it is taken back", |s| {
        s[1].session.project.is_none()
    });
    assert_eq!(b.session.ask(query("x")), None);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn viewers_save_nothing() {
    let dir = project("viewer");
    let mut a = host("alone\n", false);
    a.session.share_folder(&dir).unwrap();
    let mut b = guest(invite(&a), "Bob");
    until(&mut [&mut a, &mut b], "Bob sees it", |s| {
        s[1].session.project.is_some()
    });
    let n = b.session.ask(Ask::Save(1)).unwrap();
    until(&mut [&mut a, &mut b], "it is refused", |s| {
        matches!(&answers(s[1], n)[..], [Answer::Failed(_)])
    });
    assert!(!a.events.iter().any(|e| matches!(e, Event::Asked(..))));
    std::fs::remove_dir_all(dir).unwrap();
}

/// Whether it is over for somebody, for a reason with these words.
fn sent_away(s: &Side, why: &str) -> bool {
    matches!(&s.session.state, State::Ended(w) if w.contains(why))
}

#[test]
fn nobody_gets_in_unasked() {
    let mut a = host("secret\n", true);
    a.open = false;
    let mut b = guest(invite(&a), "Bob");
    until(&mut [&mut a, &mut b], "Ann is asked", |s| {
        s[0].session.knocks().len() == 1 && s[1].session.is_waiting()
    });
    assert_eq!(a.session.knocks()[0].1, "Bob");
    // what is written meanwhile does not reach Bob either
    a.doc().type_text("more ");
    for _ in 0..40 {
        a.turn();
        b.turn();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(b.session.state, State::Connecting);
    assert!(b.session.docs.is_empty() && b.session.people.is_empty());
    assert!(a.session.people.is_empty());

    a.session.admit(a.session.knocks()[0].0, false);
    until(&mut [&mut a, &mut b], "Bob is declined", |s| {
        sent_away(s[1], "did not let you in")
    });
    assert!(b.session.docs.is_empty());

    // somebody who gives up is not asked for any more
    let mut c = guest(invite(&a), "Cleo");
    until(&mut [&mut a, &mut c], "Cleo waits", |s| {
        s[0].session.knocks().len() == 1
    });
    c.session.leave();
    until(&mut [&mut a], "Cleo gave up", |s| {
        s[0].session.knocks().is_empty()
    });

    let mut d = guest(invite(&a), "Dan");
    until(&mut [&mut a, &mut d], "Dan waits", |s| {
        s[0].session.knocks().len() == 1
    });
    a.session.admit(a.session.knocks()[0].0, true);
    until(&mut [&mut a, &mut d], "Dan is let in", |s| {
        s[1].text() == "more secret\n" && s[0].session.people.len() == 1
    });
}

#[test]
fn invitations_expire() {
    let options = Options {
        name: "Ann".into(),
        can_edit: true,
        internet: false,
        relay: None,
        lifetime: Duration::from_millis(1500),
    };
    let mut a = host("one\n", true);
    a.session = Session::host(&options, Arc::new(|| {})).unwrap();
    a.doc = None;
    let old = invite(&a);
    let mut b = guest(old.clone(), "Bob");
    until(&mut [&mut a, &mut b], "Bob joins", |s| {
        s[1].session.state == State::Live
    });
    std::thread::sleep(Duration::from_millis(1600));
    assert!(a.session.invitation_expired());
    let mut c = guest(old.clone(), "Cleo");
    until(&mut [&mut a, &mut b, &mut c], "Cleo is too late", |s| {
        sent_away(s[2], "expired")
    });
    assert_eq!(b.session.state, State::Live, "who is here stays");

    // the next one that is copied is a new one, and the old stays closed
    a.session.extend_invitation();
    let new = invite(&a);
    assert!(new != old && !a.session.invitation_expired());
    let mut d = guest(old, "Dan");
    until(&mut [&mut a, &mut b, &mut d], "Dan has the old one", |s| {
        sent_away(s[2], "no longer valid")
    });
    a.session.extend_invitation();
    let mut e = guest(invite(&a), "Eve");
    until(&mut [&mut a, &mut b, &mut e], "Eve joins", |s| {
        s[2].session.state == State::Live
    });
}

/// A NotepadEX from before folders could be shared gets nothing it does
/// not know.
#[test]
fn an_older_version_still_joins() {
    use nex_collab::secure::{connect, Wire};
    use nex_collab::wire::{decode, encode, ToHub, ToPeer};
    let dir = project("older");
    let mut a = host("alone\n", true);
    a.session.share_folder(&dir).unwrap();
    let doc = Document::from_bytes(b"in the folder");
    let info = DocInfo {
        name: "main.rs".into(),
        eol: "lf".into(),
        language: None,
    };
    let quiet = a.session.share_at(info, &doc, Some("src/main.rs".into()));
    let i = invite(&a);
    let stream = TcpStream::connect(i.addresses[0]).unwrap();
    let (mut from, mut to) = connect(Wire::Tcp(stream), &i.secret).unwrap();
    to.send(&encode(&ToHub::Hello {
        protocol: 1,
        name: "Old".into(),
        resume: None,
    }))
    .unwrap();
    // let in like everybody else
    until(&mut [&mut a], "the old one is let in", |s| {
        s[0].session.knocks().is_empty()
            && s[0].events.iter().any(|e| matches!(e, Event::Joined(_)))
    });
    let mut next = || decode::<ToPeer>(&from.receive().unwrap()).unwrap();
    assert!(matches!(next(), ToPeer::Welcome { docs, .. } if docs == [1]));
    assert!(matches!(next(), ToPeer::Opened(d) if d.id == 1));
    // what comes next is the end: nothing of the folder before it
    std::fs::write(dir.join("new.txt"), "x").unwrap();
    std::thread::sleep(Duration::from_millis(500));
    a.session.unshare(quiet.unwrap());
    a.session.leave();
    let rest: Vec<ToPeer> = std::iter::from_fn(|| Some(next()))
        .take_while(|m| !matches!(m, ToPeer::Ended(_)))
        .collect();
    assert!(
        rest.iter()
            // (where the carets are in what it has may still be on the way)
            .all(|m| matches!(
                m,
                ToPeer::Closed(_) | ToPeer::Ping | ToPeer::Cursor(_, Some(1), _)
            )),
        "{rest:?}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

// ----- through a relay ------------------------------------------------------

/// Runs a relay on this computer.
fn relay() -> (tokio::runtime::Runtime, u16) {
    relay_at(0)
}

fn relay_at(port: u16) -> (tokio::runtime::Runtime, u16) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let start = Instant::now();
    let listener = loop {
        match rt.block_on(tokio::net::TcpListener::bind(("127.0.0.1", port))) {
            Ok(l) => break l,
            Err(e) => assert!(start.elapsed() < Duration::from_secs(10), "{e}"),
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let port = listener.local_addr().unwrap().port();
    rt.spawn(nex_relay::serve(listener, nex_relay::Limits::default()));
    (rt, port)
}

fn address(port: u16) -> Option<Relay> {
    Some(Relay::parse(&format!("ws://127.0.0.1:{port}")).unwrap())
}

/// The invitation for somebody who reaches the relay only: nothing listens
/// at the address it has.
fn far(host: &Side) -> Invite {
    let i = Invite::parse(&host.session.invite().unwrap().to_string()).unwrap();
    Invite {
        addresses: vec![("127.0.0.1".parse().unwrap(), 1)],
        ..i
    }
}

fn at_the_relay(host: &mut Side) {
    until(&mut [host], "the relay takes the session", |s| {
        s[0].session.through() == Through::Open
    });
}

#[test]
fn people_meet_through_the_relay() {
    let (_rt, port) = relay();
    let to_relay = Wire::to(port);
    let big = "The secret plan. ".repeat(100_000);
    let mut a = host_at(address(to_relay.port), &big, true);
    at_the_relay(&mut a);
    let mut b = guest(far(&a), "Bob");
    let mut c = guest(invite(&a), "Cleo");
    until(&mut [&mut a, &mut b, &mut c], "both join", |s| {
        same(s) && s[0].session.people.len() == 2
    });
    assert!(b.session.relay().is_some());
    // who can connect directly does
    assert!(c.session.relay().is_none());
    a.doc().type_text("From Ann. ");
    b.doc().type_text("From Bob. ");
    until(&mut [&mut a, &mut b, &mut c], "all have it", |s| {
        same(s) && s[0].text().contains("From Ann. ") && s[0].text().contains("From Bob. ")
    });
    // the relay, and whoever listens there, reads none of it
    let seen = to_relay.seen.lock().unwrap().clone();
    assert!(seen.len() > big.len());
    // (short words would turn up by chance in that much)
    for word in ["secret plan", "From Bob", "a.txt"] {
        let there = seen.windows(word.len()).any(|w| w == word.as_bytes());
        assert!(!there, "{word}");
    }
    // somebody who was removed cannot come back
    let old = far(&a);
    let bob = b.session.me;
    a.session.remove(bob);
    until(&mut [&mut a, &mut b, &mut c], "Bob is out", |s| {
        s[1].session.is_over()
    });
    let mut d = guest(old, "Bob");
    until(
        &mut [&mut a, &mut c, &mut d],
        "and stays out",
        |s| matches!(&s[2].session.state, State::Ended(w) if w.contains("no longer valid")),
    );
    // the goodbye arrives
    let mut e = guest(far(&a), "Eve");
    until(&mut [&mut a, &mut c, &mut e], "Eve joins", same);
    a.session.leave();
    until(
        &mut [&mut e],
        "the session ends",
        |s| matches!(&s[0].session.state, State::Ended(w) if w.contains("ended")),
    );
}

#[test]
fn the_relay_may_start_again() {
    let (rt, port) = relay();
    let mut a = host_at(address(port), "one\n", true);
    at_the_relay(&mut a);
    let mut b = guest(far(&a), "Bob");
    until(&mut [&mut a, &mut b], "Bob joins", same);
    rt.shutdown_timeout(Duration::from_secs(1));
    until(&mut [&mut a, &mut b], "it is noticed", |s| {
        s[1].session.state == State::Reconnecting
            && matches!(s[0].session.through(), Through::Closed(_))
    });
    b.doc().type_text("offline ");
    let _again = relay_at(port);
    until(&mut [&mut a, &mut b], "both are back", |s| {
        s.iter().all(|s| s.text() == "offline one\n")
    });
}

#[test]
fn a_session_that_is_not_there() {
    let (_rt, port) = relay();
    let mut a = host_at(address(port), "one\n", true);
    at_the_relay(&mut a);
    let old = far(&a);
    a.session.leave();
    let mut b = guest(old.clone(), "Bob");
    until(
        &mut [&mut b],
        "nobody is there",
        |s| matches!(&s[0].session.state, State::Ended(w) if w.contains("Nobody answers")),
    );
    // nor the relay
    let nowhere = Invite {
        meeting: old.meeting.map(|m| nex_collab::Meeting {
            relay: address(1).unwrap(),
            ..m
        }),
        ..old
    };
    let mut c = guest(nowhere, "Cleo");
    until(
        &mut [&mut c],
        "no relay is there",
        |s| matches!(&s[0].session.state, State::Ended(w) if w.contains("cannot be used")),
    );
}

/// The squares that somebody was sent, as they are now.
fn squares(side: &Side, whose: u16, screen: u32) -> std::collections::BTreeMap<u16, Vec<u8>> {
    let mut all = std::collections::BTreeMap::new();
    for e in &side.events {
        if let Event::Tiles(w, s, tiles) = e {
            if (*w, *s) == (whose, screen) {
                all.extend(tiles.iter().map(|t| (t.at, t.data.clone())));
            }
        }
    }
    all
}

fn tile(at: u16, byte: u8, len: usize) -> Tile {
    let data = vec![byte; len];
    Tile { at, data }
}

#[test]
fn a_screen_reaches_those_who_look() {
    let mut a = host("x", true);
    let i = invite(&a);
    let (mut b, mut c) = (guest(i.clone(), "Bob"), guest(i, "Cid"));
    until(&mut [&mut a, &mut b, &mut c], "all in", |s| {
        s.iter().all(|s| s.session.people.len() == 2)
    });
    let bob = b.session.me;
    let cues = Arc::new(Mutex::new(Vec::new()));
    let told = cues.clone();
    let line = b.session.voice();
    line.cues(Some(Box::new(move |c| told.lock().unwrap().push(c))));
    let info = ScreenInfo {
        id: 7,
        width: 1000,
        height: 500,
    };
    line.set_screen(Some(info));
    let shown = |s: &Side| s.session.people[&bob].screen == Some(info);
    until(&mut [&mut a, &mut b, &mut c], "it is told", |s| {
        shown(s[0]) && shown(s[2])
    });
    assert_eq!(b.session.people[&8].screen, None);
    // nobody looks yet, but the hub has it from now on
    line.show(7, vec![tile(0, 1, 100), tile(31, 1, 100), tile(32, 1, 100)]);
    until(&mut [&mut a, &mut b, &mut c], "it took them", |_| {
        cues.lock().unwrap().contains(&Cue::Took)
    });
    assert_eq!(cues.lock().unwrap()[0], Cue::Wanted(false));

    c.session.see(Some(bob));
    until(&mut [&mut a, &mut b, &mut c], "the first look", |s| {
        // (32 squares, so there is no 33rd)
        squares(s[2], bob, 7).keys().eq([0, 31].iter())
    });
    assert_eq!(cues.lock().unwrap().last(), Some(&Cue::Wanted(true)));

    // Cid shows nothing of it for a while: what changes meanwhile is
    // skipped, and does not pile up
    for n in 2..200u8 {
        line.show(7, vec![tile(3, n, 40_000)]);
    }
    until(&mut [&mut a, &mut b, &mut c], "all taken", |_| {
        let cues = cues.lock().unwrap();
        cues.iter().filter(|c| **c == Cue::Took).count() == 199
    });
    let some = |s: &Side| {
        let tiles = s.events.iter().filter(|e| matches!(e, Event::Tiles(..)));
        tiles.count()
    };
    assert!(some(&c) < 10, "{}", some(&c));
    for _ in 0..some(&c) {
        c.session.seen();
    }
    until(&mut [&mut a, &mut b, &mut c], "the last one", |s| {
        squares(s[2], bob, 7)[&3][0] == 199
    });
    assert!(!a.events.iter().any(|e| matches!(e, Event::Tiles(..))));

    // too large, too many
    line.show(7, vec![tile(4, 1, 1 << 20)]);
    line.show(6, vec![tile(5, 1, 10)]);
    // the one who shares looks, too
    a.session.see(Some(bob));
    until(&mut [&mut a, &mut b, &mut c], "the host sees", |s| {
        squares(s[0], bob, 7).keys().eq([0, 3, 31].iter())
    });
    line.set_screen(None);
    until(&mut [&mut a, &mut b, &mut c], "it is over", |s| {
        s[0].session.people[&bob].screen.is_none() && s[2].session.people[&bob].screen.is_none()
    });
    let over = Event::Screened(bob, false);
    assert!(a.events.contains(&over) && c.events.contains(&over));
}

#[test]
fn a_screen_is_there_after_a_lost_connection() {
    let mut a = host("x", true);
    let mut through = invite(&a);
    let wire = Wire::to(a.session.port().unwrap());
    through.addresses[0].1 = wire.port;
    let mut b = guest(through, "Bob");
    until(&mut [&mut a, &mut b], "in", |s| {
        s.iter().all(|s| s.session.people.len() == 1)
    });
    let info = ScreenInfo {
        id: 1,
        width: 300,
        height: 300,
    };
    let bob = b.session.me;
    b.session.voice().set_screen(Some(info));
    until(&mut [&mut a, &mut b], "shown", |s| {
        s[0].session.people[&bob].screen.is_some()
    });
    wire.cut();
    until(&mut [&mut a, &mut b], "gone", |s| {
        s[0].session.people[&bob].screen.is_none()
    });
    wire.mend();
    until(&mut [&mut a, &mut b], "back", |s| {
        s[0].session.people[&bob].screen == Some(info)
    });
}
