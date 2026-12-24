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
}

impl Member {
    fn enter(channel: Channel, name: &str) -> Member {
        Member {
            live: Live::enter(channel, name, Arc::new(|| {})),
            doc: None,
            news: vec![],
        }
    }

    fn turn(&mut self) {
        let news = self.live.poll();
        if news.contains(&News::Notes) {
            self.doc = None;
        }
        self.news.extend(news);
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
    all.iter()
        .all(|m| m.live.is_in() && m.people() == all.len() - 1 && m.text() == all[0].text())
        && all.iter().filter(|m| m.live.is_hub()).count() == 1
}

/// What somebody else gets who is invited.
fn invited(c: &Channel) -> Channel {
    Channel::parse(&c.invitation()).unwrap()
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
    let channel = Channel::new("Team", None);
    let mut a = Member::enter(channel.clone(), "Ann");
    until(&mut [&mut a], "Ann opens it", |m| m[0].live.is_hub());
    a.write("from Ann");
    let mut b = Member::enter(invited(&channel), "Bob");
    let mut c = Member::enter(invited(&channel), "Cleo");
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
    let channel = Channel::new("Team", None);
    let mut a = Member::enter(channel.clone(), "Ann");
    until(&mut [&mut a], "Ann opens it", |m| m[0].live.is_hub());
    let mut b = Member::enter(invited(&channel), "Bob");
    let mut c = Member::enter(invited(&channel), "Cleo");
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
    let mut channel = Channel::new("Team", Some(relay()));
    // only over the relay, as if on different networks
    let mut a = Member::enter(channel.clone(), "Ann");
    channel.owner = None;
    let mut b = Member::enter(channel.clone(), "Bob");
    until(&mut [&mut a, &mut b], "they are together", together);
    a.write("one");
    b.write("two");
    until(&mut [&mut a, &mut b], "and have the same notes", |m| {
        together(m) && m[0].text().len() == 8
    });
}

#[test]
fn who_is_removed_stays_out() {
    let channel = Channel::new("Team", Some(relay()));
    let mut b = Member::enter(invited(&channel), "Bob");
    until(&mut [&mut b], "Bob opens it", |m| m[0].live.is_hub());
    let mut a = Member::enter(channel.clone(), "Ann");
    let mut c = Member::enter(invited(&channel), "Cleo");
    until(&mut [&mut a, &mut b, &mut c], "all are there", together);
    // nobody but the one who made it can do that
    let ann = a.live.session().unwrap().me;
    c.live.remove(ann);
    let cleo = c.live.session().unwrap().me;
    a.live.remove(cleo);
    until(&mut [&mut a, &mut b, &mut c], "Cleo is out", |m| {
        m[2].news.iter().any(|n| matches!(n, News::Out(_)))
    });
    until(&mut [&mut a, &mut b], "the others go on", together);
    assert_ne!(a.live.channel.keys, channel.keys);
    assert_eq!(a.live.channel.keys, b.live.channel.keys);
    assert!(a.live.channel.owner.is_some() && b.live.channel.owner.is_none());
    // back with the old keys, Cleo is alone
    let mut c = Member::enter(invited(&channel), "Cleo");
    until(&mut [&mut a, &mut b, &mut c], "Cleo is alone", |m| {
        m[2].live.is_hub()
    });
    assert_eq!((c.people(), a.people()), (0, 1));
    // the one who holds it open can be removed, too
    let bob = b.live.session().unwrap().me;
    a.live.remove(bob);
    until(&mut [&mut a, &mut b], "Bob is out", |m| {
        m[1].news.iter().any(|n| matches!(n, News::Out(_))) && m[0].live.is_hub()
    });
}
