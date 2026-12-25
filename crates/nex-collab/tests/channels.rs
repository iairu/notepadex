//! Channels over real connections on this computer.

use nex_collab::channel::{Channel, Live, News};
use nex_collab::wire::{CallInfo, Posting};
use nex_collab::Relay;
use nex_core::Document;
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The voices that somebody got: from whom, and the packet.
type Heard = Arc<Mutex<Vec<(u16, Vec<u8>)>>>;

struct Member {
    live: Live,
    /// The notes in the editor.
    doc: Option<Document>,
    news: Vec<News>,
    /// Lets in everybody who asks.
    kind: bool,
}

const HOUR: Duration = Duration::from_secs(3600);

impl Member {
    fn enter(channel: Channel, name: &str) -> Member {
        Member {
            live: Live::enter(channel, name, Arc::new(|| {})),
            doc: None,
            news: vec![],
            kind: true,
        }
    }

    fn turn(&mut self) {
        let news = self.live.poll();
        if news.contains(&News::Notes) {
            self.doc = None;
        }
        self.news.extend(news);
        for a in self.live.applicants().to_vec() {
            if self.kind {
                self.live.admit(a.id, true);
            }
        }
        if let Some(id) = self.live.notes() {
            let session = self.live.session_mut().as_mut().unwrap();
            let doc = self.doc.get_or_insert_with(|| {
                let shared = session.docs.get_mut(&id).unwrap();
                let doc = Document::from_bytes(shared.text().as_bytes());
                shared.attach(&doc);
                doc
            });
            session.sync(id, doc).unwrap();
        }
        let news = self.live.settle(self.doc.as_mut());
        self.news.extend(news);
    }

    fn write(&mut self, line: &str) {
        let d = self.doc.as_mut().unwrap();
        d.set_caret(d.len_chars(), false);
        d.type_text(&format!("{line}\n"));
    }

    fn text(&self) -> String {
        self.doc.as_ref().map(|d| d.text()).unwrap_or_default()
    }

    fn out(&self) -> Option<&str> {
        self.news.iter().find_map(|n| match n {
            News::Out(why) => Some(why.as_str()),
            _ => None,
        })
    }

    fn people(&self) -> usize {
        self.live.session().map_or(0, |s| s.people.len())
    }
}

fn until(all: &mut [&mut Member], what: &str, done: impl Fn(&[&mut Member]) -> bool) {
    let start = Instant::now();
    loop {
        all.iter_mut().for_each(|m| m.turn());
        if done(all) {
            return;
        }
        if start.elapsed() > Duration::from_secs(50) {
            for m in all {
                eprintln!(
                    "in {} hub {} people {} {:?} {:?}",
                    m.live.is_in(),
                    m.live.is_hub(),
                    m.people(),
                    m.text(),
                    m.news
                );
            }
            panic!("{what}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn together(all: &[&mut Member]) -> bool {
    all.iter().all(|m| {
        m.live.is_in()
            && m.doc.is_some()
            && m.people() == all.len() - 1
            && m.text() == all[0].text()
    }) && all.iter().filter(|m| m.live.is_hub()).count() == 1
}

/// What somebody gets whom this member invites.
fn invited(by: &mut Member) -> Channel {
    let c = Channel::parse(&by.live.invite(HOUR)).unwrap();
    assert!(c.is_asking() && !c.is_own() && c.can_enter());
    c
}

fn removed(m: &Member) -> bool {
    m.out().is_some_and(|why| why.contains("removed"))
}

fn relay() -> Relay {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            nex_relay::serve(listener, nex_relay::Limits::default()).await;
        })
    });
    Relay::parse(&format!("ws://127.0.0.1:{port}")).unwrap()
}

#[test]
fn a_channel_goes_on_without_the_one_who_opened_it() {
    let channel = Channel::new("Team", None, "Ann");
    let mut a = Member::enter(channel, "Ann");
    until(&mut [&mut a], "Ann opens it", |m| m[0].live.is_hub());
    a.write("from Ann");
    let mut b = Member::enter(invited(&mut a), "Bob");
    let mut c = Member::enter(invited(&mut a), "Cleo");
    until(&mut [&mut a, &mut b, &mut c], "all are there", |m| {
        together(m) && m[1].text() == "from Ann\n"
    });
    b.write("from Bob");
    c.live.set_call(Some(CallInfo::default()));
    until(&mut [&mut a, &mut b, &mut c], "Bob writes", |m| {
        together(m) && m[0].text() == "from Ann\nfrom Bob\n"
    });

    // the one who opened it leaves
    let kept_a = a.live.leave();
    until(&mut [&mut b, &mut c], "the others go on", |m| {
        together(m) && m[0].text() == "from Ann\nfrom Bob\n"
    });
    // who was in the call still is
    let id = c.live.session().unwrap().me;
    until(&mut [&mut b, &mut c], "Cleo calls", |m| {
        let s = m[0].live.session().unwrap();
        s.people.get(&id).is_some_and(|p| p.call.is_some())
    });
    c.write("without Ann");
    until(&mut [&mut b, &mut c], "Cleo writes", |m| {
        together(m) && m[0].text().contains("without")
    });
    b.live.leave();
    let kept_c = c.live.leave();

    // Ann is there alone, and has not heard of that
    let mut a = Member::enter(kept_a, "Ann");
    until(&mut [&mut a], "Ann is back", |m| {
        m[0].live.is_hub() && m[0].doc.is_some()
    });
    assert_eq!(a.text(), "from Ann\nfrom Bob\n");
    a.doc.as_mut().unwrap().set_caret(0, false);
    a.doc.as_mut().unwrap().type_text("Ann alone\n");
    let mut c = Member::enter(kept_c, "Cleo");
    until(&mut [&mut a, &mut c], "both have everything", |m| {
        together(m) && m[1].text() == "Ann alone\nfrom Ann\nfrom Bob\nwithout Ann\n"
    });
}

#[test]
fn voices_and_sessions_reach_the_members() {
    let channel = Channel::new("Team", None, "Ann");
    let mut a = Member::enter(channel, "Ann");
    until(&mut [&mut a], "Ann opens it", |m| m[0].live.is_hub());
    let mut b = Member::enter(invited(&mut a), "Bob");
    let mut c = Member::enter(invited(&mut a), "Cleo");
    until(&mut [&mut a, &mut b, &mut c], "all are there", together);
    let heard: Vec<Heard> = [&a, &b, &c]
        .iter()
        .map(|m| {
            let all: Arc<Mutex<Vec<_>>> = Arc::default();
            let to = all.clone();
            m.live.voice().listen(Some(Box::new(move |from, piece| {
                to.lock().unwrap().push((from, piece));
            })));
            all
        })
        .collect();
    a.live.set_call(Some(CallInfo::default()));
    b.live.set_call(Some(CallInfo::default()));
    b.live.post(Some(Posting {
        invitation: "notepadex-share:x".into(),
        about: "a.txt".into(),
    }));
    let bob = b.live.session().unwrap().me;
    until(&mut [&mut a, &mut b, &mut c], "Bob shows", |m| {
        [0, 2].iter().all(|i| {
            let p = &m[*i].live.session().unwrap().people[&bob];
            p.call.is_some() && p.posting.as_ref().is_some_and(|p| p.about == "a.txt")
        })
    });
    let ann = a.live.session().unwrap().me;
    b.live.voice().say(vec![1, 2, 3]);
    a.live.voice().say(vec![4, 5]);
    // Cleo is not in the call
    c.live.voice().say(vec![9]);
    // no turns are needed for voices
    let start = Instant::now();
    while heard[..2].iter().any(|h| h.lock().unwrap().is_empty()) {
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(*heard[0].lock().unwrap(), [(bob, vec![1, 2, 3])]);
    assert_eq!(*heard[1].lock().unwrap(), [(ann, vec![4, 5])]);
    assert!(heard[2].lock().unwrap().is_empty());
}

#[test]
fn two_who_open_it_at_once_find_each_other() {
    let mut a = Member::enter(Channel::new("Team", Some(relay()), "Ann"), "Ann");
    until(&mut [&mut a], "Ann opens it", |m| m[0].live.is_hub());
    let mut b = Member::enter(invited(&mut a), "Bob");
    until(&mut [&mut a, &mut b], "Bob is let in", together);
    let (mut a, mut b) = (a.live.leave(), b.live.leave());
    // only over the relay, as if on different networks
    a.reach.clear();
    b.reach.clear();
    let mut a = Member::enter(a, "Ann");
    let mut b = Member::enter(b, "Bob");
    until(&mut [&mut a, &mut b], "they are together", together);
    a.write("one");
    b.write("two");
    until(&mut [&mut a, &mut b], "and have the same notes", |m| {
        together(m) && m[0].text().len() == 8
    });
}

#[test]
fn who_is_invited_waits_until_a_member_lets_them_in() {
    let channel = Channel::new("Team", None, "Ann");
    let mut a = Member::enter(channel, "Ann");
    until(&mut [&mut a], "Ann opens it", |m| m[0].live.is_hub());
    a.write("secret");
    let mut b = Member::enter(invited(&mut a), "Bob");
    until(&mut [&mut a, &mut b], "Bob is let in", together);
    assert!(b.news.contains(&News::Admitted));
    (a.kind, b.kind) = (false, false);

    // whom Bob invites, he can let in, too
    let mut c = Member::enter(invited(&mut b), "Cleo");
    let mut d = Member::enter(invited(&mut b), "Dan");
    until(&mut [&mut a, &mut b, &mut c, &mut d], "two wait", |m| {
        m[0].live.applicants().len() == 2 && m[1].live.applicants().len() == 2
    });
    // they get nothing, and all see the same code
    for m in [&c, &d] {
        assert!(!m.live.is_in() && m.people() == 0 && m.live.notes().is_none());
        assert!(m.live.applicants().is_empty() && m.live.away().is_empty());
        assert!(m.live.channel.is_asking() && m.news.contains(&News::Waiting));
        let code = m.live.code().unwrap();
        for by in [&a, &b] {
            assert!(by.live.applicants().iter().any(|a| a.code == code));
        }
    }
    let of = |m: &Member, name: &str| {
        let all = m.live.applicants();
        all.iter().find(|a| a.name == name).unwrap().id
    };
    b.live.admit(of(&b, "Cleo"), true);
    b.live.admit(of(&b, "Dan"), false);
    until(&mut [&mut a, &mut b, &mut c, &mut d], "Dan is out", |m| {
        m[3].out() == Some("You were not let into the channel.")
    });
    until(&mut [&mut a, &mut b, &mut c], "Cleo is in", |m| {
        together(m) && m[2].text() == "secret\n" && m[0].live.applicants().is_empty()
    });

    // members come back without a question, with whoever has it open
    let (ann, cleo) = (a.live.leave(), c.live.leave());
    assert!(!cleo.is_asking());
    until(&mut [&mut b], "Bob has it", |m| m[0].live.is_hub());
    let mut c = Member::enter(cleo, "Cleo");
    let mut a = Member::enter(ann, "Ann");
    until(&mut [&mut a, &mut b, &mut c], "all are back", together);
    assert!(!b.news.iter().any(|n| *n == News::Applied("Ann".into())));

    // an invitation that is over, and one that was taken back
    let over = Channel::parse(&a.live.invite(Duration::ZERO)).unwrap();
    let mut e = Member::enter(over, "Eve");
    until(&mut [&mut a, &mut b, &mut c, &mut e], "expired", |m| {
        m[3].out().is_some_and(|why| why.contains("expired"))
    });
    let back = invited(&mut b);
    a.live.void_invitations();
    until(&mut [&mut a, &mut b, &mut c], "all know", |m| {
        m.iter().all(|m| {
            let g = m.live.channel.guard.as_ref().unwrap();
            g.tickets_left().is_none()
        })
    });
    let mut e = Member::enter(back, "Eve");
    until(&mut [&mut a, &mut b, &mut c, &mut e], "void", |m| {
        m[3].out()
            .is_some_and(|why| why.contains("no longer valid"))
    });
}

#[test]
fn who_is_invited_waits_for_somebody_to_be_there() {
    let channel = Channel::new("Team", None, "Ann");
    let mut a = Member::enter(channel, "Ann");
    until(&mut [&mut a], "Ann opens it", |m| m[0].live.is_hub());
    let invitation = invited(&mut a);
    let ann = a.live.leave();
    let mut b = Member::enter(invitation, "Bob");
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        b.turn();
        // Bob cannot open it himself
        assert!(!b.live.is_hub() && b.out().is_none());
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut a = Member::enter(ann, "Ann");
    until(&mut [&mut a, &mut b], "Bob is let in", together);
}

#[test]
fn who_is_removed_stays_out() {
    let mut a = Member::enter(Channel::new("Team", Some(relay()), "Ann"), "Ann");
    until(&mut [&mut a], "Ann opens it", |m| m[0].live.is_hub());
    let mut b = Member::enter(invited(&mut a), "Bob");
    until(&mut [&mut a, &mut b], "Bob is let in", together);
    // Bob lets the others in
    a.kind = false;
    let mut c = Member::enter(invited(&mut b), "Cleo");
    let mut d = Member::enter(invited(&mut b), "Dan");
    until(
        &mut [&mut a, &mut b, &mut c, &mut d],
        "all are there",
        together,
    );
    let old = a.live.invite(HOUR);
    let dan = d.live.leave();
    until(&mut [&mut a, &mut b, &mut c], "Dan is away", together);
    assert_eq!(a.live.away().len(), 1);
    assert_eq!(a.live.away()[0].1, "Dan");
    let secret = |m: &Member| m.live.channel.guard.as_ref().unwrap().secrets().next();
    let before = secret(&a);

    // nobody but the one who made it can do that
    let ann = b.live.session().unwrap().people.keys().next().copied();
    b.live.remove(ann.unwrap());
    let cleo_before = c.live.channel.clone();
    let cleo = c.live.session().unwrap().me;
    a.live.remove(cleo);
    until(&mut [&mut a, &mut b, &mut c], "Cleo is out", |m| {
        removed(m[2])
    });
    assert!(!c.live.channel.can_enter());
    until(&mut [&mut a, &mut b], "the others go on", together);
    assert!(secret(&a) != before && secret(&a) == secret(&b));

    // with what she had before, or an old invitation, Cleo stays out
    let mut c = Member::enter(cleo_before, "Cleo");
    let mut e = Member::enter(Channel::parse(&old).unwrap(), "Cleo");
    until(&mut [&mut a, &mut b, &mut c, &mut e], "out again", |m| {
        removed(m[2]) && m[3].out().is_some_and(|w| w.contains("no longer valid"))
    });
    assert_eq!((a.people(), b.people()), (1, 1));

    // the one who has it open can be removed, too
    let ann = a.live.leave();
    until(&mut [&mut b], "Bob has it", |m| m[0].live.is_hub());
    let mut a = Member::enter(ann, "Ann");
    until(&mut [&mut a, &mut b], "Ann is back", |m| {
        together(m) && m[1].live.is_hub()
    });
    let between = secret(&a);
    let bob = a.live.session().unwrap().people.keys().next().copied();
    a.live.remove(bob.unwrap());
    until(&mut [&mut a, &mut b], "Bob is out", |m| {
        removed(m[1]) && m[0].live.is_hub()
    });
    assert_ne!(secret(&a), between);
    // (what he passes on last does not have the new secret)
    assert_ne!(secret(&b), secret(&a));

    // Dan was away all the time and needs no new invitation, though it was
    // Bob who let him in
    let mut d = Member::enter(dan, "Dan");
    until(&mut [&mut a, &mut d], "Dan is back", together);
    assert_eq!(secret(&d), secret(&a));
    // somebody who is away can be removed
    let dan = d.live.leave();
    until(&mut [&mut a], "Ann is alone", |m| m[0].people() == 0);
    let key = a.live.away()[0].0;
    a.live.remove_member(key);
    assert!(a.live.away().is_empty());
    let mut d = Member::enter(dan, "Dan");
    until(&mut [&mut a, &mut d], "Dan is out", |m| removed(m[1]));
}

/// A channel as an earlier version stored it.
fn earlier(owner: bool) -> Channel {
    let owner = if owner { OWNER } else { "null" };
    let text = format!(
        r#"{{"id": [1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1], "name": "Team",
        "keys": {{"secret": [7,2,7,2,7,2,7,2,7,2,7,2,7,2,7,2], "seal": {SEAL}}},
        "relay": null, "reach": [], "owner": {owner},
        "notes": {{"text": "", "marks": []}}}}"#
    );
    serde_json::from_str(&text).unwrap()
}
const OWNER: &str = "[5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5]";
/// SHA-256 of "NotepadEX channel seal", a zero byte and the owner's bytes.
const SEAL: &str = "[66,164,100,73,138,32,33,181,168,252,133,57,111,57,239,76]";

#[test]
fn channels_of_earlier_versions_go_on_until_they_are_changed() {
    let mut a = Member::enter(earlier(true), "Ann");
    until(&mut [&mut a], "Ann opens it", |m| m[0].live.is_hub());
    let old = a.live.invite(HOUR);
    let bob = Channel::parse(&old).unwrap();
    assert!(bob.is_open_to_all() && !bob.is_own() && a.live.channel.is_own());
    let mut b = Member::enter(bob, "Bob");
    let mut c = Member::enter(earlier(false), "Cleo");
    a.kind = false;
    until(&mut [&mut a, &mut b, &mut c], "all are there", together);
    b.write("from Bob");
    until(&mut [&mut a, &mut b, &mut c], "Bob writes", |m| {
        together(m) && m[0].text() == "from Bob\n"
    });
    let cleo = c.live.session().unwrap().me;
    a.live.remove(cleo);
    until(&mut [&mut a, &mut b, &mut c], "Cleo is out", |m| {
        removed(m[2])
    });
    until(&mut [&mut a, &mut b], "the others go on", together);

    // Ann has people asked for from now on
    let mut ann = a.live.leave();
    ann.close_to_strangers("Ann");
    let mut bob = b.live.leave();
    let mut a = Member::enter(ann, "Ann");
    a.kind = false;
    until(&mut [&mut a], "Ann opens it anew", |m| m[0].live.is_hub());
    let new = invited(&mut a);
    assert!(bob.renew(new) && bob.is_asking());
    // no earlier invitation makes it an open one again
    let before = bob.clone();
    assert!(!bob.renew(Channel::parse(&old).unwrap()) && bob == before);
    let mut b = Member::enter(bob, "Bob");
    until(&mut [&mut a, &mut b], "Bob waits", |m| {
        m[0].live.applicants().len() == 1
    });
    a.kind = true;
    until(&mut [&mut a, &mut b], "Bob is let in", |m| {
        together(m) && m[1].text() == "from Bob\n"
    });
}
