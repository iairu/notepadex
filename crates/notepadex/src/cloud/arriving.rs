//! What arrives from the other devices, made ready for the tabs.
//!
//! A document that arrives is decoded and compared with the tab it is for,
//! and maybe merged with it. For a long one that takes a while, so another
//! thread does it ([`take`]) and the window only puts the result into the
//! tab. Until then nothing that arrived later is looked at, and nothing is
//! sent: the engine counts on the tabs having what it said, in that order.

use super::*;
use std::path::PathBuf;
use std::sync::Arc;

/// What arrived and is not applied yet.
pub(super) enum Incoming {
    Event(Event),
    Action(Arc<Action>),
}

impl Incoming {
    /// Whether it changes the document `id`.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub fn updates(&self, id: &str) -> bool {
        let is_it = |a: &Action| matches!(a, Action::Update { id: of, .. } if of == id);
        match self {
            Incoming::Event(Event::Actions(actions)) => actions.iter().any(is_it),
            Incoming::Event(_) => false,
            Incoming::Action(action) => is_it(action),
        }
    }
}

/// Whether the action is for a document that is encrypted, because NotepadEX
/// is locked, or follows one that was put off for that.
pub(super) fn is_sealed(app: &App, cloud: &Cloud, action: &Action) -> bool {
    let (Action::Open { id, .. }
    | Action::Update { id, .. }
    | Action::Rename { id, .. }
    | Action::Close { id }) = action
    else {
        return false;
    };
    let link = cloud.links.iter().find(|l| l.doc == *id);
    let path = link
        .and_then(|l| l.path.as_deref())
        .map(std::path::Path::new);
    let is_it = |t: &crate::app::Tab| {
        cloud.tab_of(id) == Some(t.id)
            || cloud.restored.get(&t.id) == Some(id)
            || path.is_some() && t.doc.path.as_deref() == path
    };
    app.tabs.iter().any(|t| t.doc.is_sealed() && is_it(t))
}

/// A text and the encoding it came in.
type Decoded = (String, Encoding);

/// How a document of this device goes together with the cloud's version.
pub(super) struct Fit {
    /// What the document has from now on, unless it stays as it is.
    take: Option<Decoded>,
    /// It has something the cloud does not: it has to be sent.
    push: bool,
}

/// Brings the content `local` of a document of this device together with
/// the version the cloud holds for it. `seen` is the hash both last agreed
/// on, `base` that content if it was kept. `None` when both changed the
/// same lines and neither may replace the other.
fn fit(
    provider: Provider,
    local: &[u8],
    bytes: &[u8],
    seen: &str,
    base: Option<&[u8]>,
) -> Option<Fit> {
    let hash = provider.content_hash(local);
    let remote = provider.content_hash(bytes);
    let (take, push) = if hash == remote {
        (None, false)
    } else if hash == seen {
        (Some(decode(bytes)), false)
    } else if remote == seen {
        (None, true)
    } else {
        let base = base.filter(|b| provider.content_hash(b) == seen)?;
        (Some(decode(&merge_text(base, local, bytes)?)), true)
    };
    Some(Fit { take, push })
}

/// What becomes of a tab whose document changed on another device.
pub(super) enum Arrival {
    /// It gets the content that arrived.
    Taken(Decoded),
    /// It had changes the engine does not know: it gets both, if that is
    /// not what it has.
    Merged(Option<Decoded>),
    /// It had such changes in the same lines, and keeps them alone. The
    /// other version is a document of its own.
    Kept(Box<Document>),
}

/// Brings the content of [`Action::Update`] together with `now`, that of
/// the tab. `over` is what the engine thinks the tab has; `unsent` says
/// that the user typed since the tab was last reported.
fn arrive(now: &[u8], bytes: &[u8], over: Option<&[u8]>, unsent: bool) -> Arrival {
    // As this program writes it, which may differ from what arrived.
    let written = |b: &[u8]| Document::from_bytes(b).to_bytes();
    let over = over.map(written);
    let known = match &over {
        // (A report may still be under way to the engine.)
        Some(over) => over == now,
        None => !unsent,
    };
    if known {
        return Arrival::Taken(decode(bytes));
    }
    let theirs = written(bytes);
    match over.and_then(|over| merge_text(&over, now, &theirs)) {
        Some(merged) if merged == theirs => Arrival::Taken(decode(bytes)),
        Some(merged) => Arrival::Merged((merged != now).then(|| decode(&merged))),
        None => Arrival::Kept(Box::new(Document::from_bytes(bytes))),
    }
}

/// Puts the content another device sent into a document.
fn put(doc: &mut Document, (text, encoding): &Decoded) {
    let was_clean = !doc.is_dirty();
    doc.set_text(text);
    doc.encoding = *encoding;
    // Without a file the cloud is where the document is saved; with one,
    // the text now differs from the file and the tab says so.
    if was_clean && doc.path.is_none() {
        doc.mark_clean();
    }
}

/// [`put`] for content that is not decoded yet.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(super) fn apply(doc: &mut Document, bytes: &[u8]) {
    put(doc, &decode(bytes));
}

/// What an action is made ready for. When that is something else by the
/// time it is ready, it is done again.
#[derive(Clone, PartialEq)]
enum Target {
    /// A tab, with the text it had.
    Tab(u64, Key),
    /// A file that is not open yet.
    File(PathBuf),
    /// A tab of its own.
    New,
}

/// An action made ready.
enum Ready {
    Update(Arrival),
    /// For [`Action::Open`], with the hash of what arrived.
    Open(Opened, String),
    Conflict(Box<Document>),
}

enum Opened {
    /// It is the tab it was made ready for.
    Tab(Fit),
    /// The file, loaded, and whether it has to be sent.
    File(Box<Document>, bool),
    /// None of them: a tab of its own.
    Own(Box<Document>),
}

/// An action that is made ready in the background.
pub(super) struct Preparing {
    target: Target,
    ready: Making<Ready>,
}

type Job = Box<dyn FnOnce() -> Ready + Send>;

/// What there is to do for an action.
enum Plan {
    Nothing,
    /// The window does it, in no time.
    Apply,
    Make {
        target: Target,
        /// About how many bytes there are to go through.
        size: usize,
        job: Job,
    },
}

fn plan(app: &App, cloud: &Cloud, action: &Arc<Action>) -> Plan {
    let arrived = action.clone();
    match &**action {
        Action::Open {
            id,
            bytes,
            base,
            file,
            ..
        } => {
            if cloud.tab_of(id).is_some() {
                return Plan::Nothing;
            }
            // The document may be a tab that is open already: a file of
            // this device, or a tab the session brought back.
            let link = cloud.links.iter().find(|l| l.doc == *id);
            let path = link
                .and_then(|l| l.path.clone())
                // A new document that is a file of a synced folder here.
                .or_else(|| file.clone().filter(|_| link.is_none()))
                .filter(|_| cfg!(not(target_arch = "wasm32")))
                .map(PathBuf::from);
            // Sure: the session says so, or it is the same file. A guess:
            // an untracked tab of the same name in the browser.
            let sure = app.tabs.iter().find(|t| {
                !cloud.tracked.contains_key(&t.id)
                    && (cloud.restored.get(&t.id) == Some(id)
                        || path
                            .as_ref()
                            .is_some_and(|p| t.doc.path.as_ref() == Some(p)))
            });
            let guess = link
                .filter(|_| sure.is_none() && path.is_none())
                .and_then(|link| {
                    app.tabs.iter().find(|t| {
                        cfg!(target_arch = "wasm32")
                            && !cloud.tracked.contains_key(&t.id)
                            && !cloud.restored.contains_key(&t.id)
                            && t.name() == link.name
                    })
                });
            let is_sure = sure.is_some();
            let tab = sure.or(guess);
            let target = match (tab, &path) {
                (Some(t), _) => Target::Tab(t.id, key(&t.doc)),
                (None, Some(p)) => Target::File(p.clone()),
                (None, None) => Target::New,
            };
            let base_size = base.as_ref().map_or(0, Vec::len);
            let size = bytes.len() + base_size + tab.map_or(0, |t| t.doc.len_bytes());
            let local = tab.map(|t| t.doc.frozen_bytes());
            let seen = link.map(|l| l.hash.clone()).unwrap_or_default();
            let provider = cloud.active.unwrap_or_default();
            let job = move || {
                let Action::Open { bytes, base, .. } = &*arrived else {
                    unreachable!("the action it was made for");
                };
                let hash = provider.content_hash(bytes);
                let own = || Opened::Own(Box::new(Document::from_bytes(bytes)));
                let opened = if let Some(local) = local {
                    let base = base.as_deref().filter(|_| is_sure);
                    match fit(provider, &local.to_bytes(), bytes, &seen, base) {
                        // On a guess the tab never replaces what is in the
                        // cloud.
                        Some(f) if is_sure || !f.push => Opened::Tab(f),
                        // Both versions stay, as two documents.
                        _ => own(),
                    }
                } else {
                    let doc = path
                        .filter(|p| p.is_file())
                        .and_then(|p| Document::load(&p).ok());
                    doc.and_then(|mut doc| {
                        let f = fit(provider, &doc.to_bytes(), bytes, &seen, base.as_deref())?;
                        if let Some(content) = &f.take {
                            put(&mut doc, content);
                        }
                        Some(Opened::File(Box::new(doc), f.push))
                    })
                    // Also when both sides changed.
                    .unwrap_or_else(own)
                };
                Ready::Open(opened, hash)
            };
            Plan::Make {
                target,
                size,
                job: Box::new(job),
            }
        }
        Action::Update {
            id, bytes, over, ..
        } => {
            let tab = cloud.tab_of(id);
            let Some(tab) = tab.and_then(|id| app.tabs.iter().find(|t| t.id == id)) else {
                return Plan::Nothing;
            };
            let state = key(&tab.doc);
            let unsent = cloud.tracked.get(&tab.id).is_some_and(|t| t.sent != state);
            let over_size = over.as_ref().map_or(0, Vec::len);
            let now = tab.doc.frozen_bytes();
            let job = move || {
                let Action::Update { bytes, over, .. } = &*arrived else {
                    unreachable!("the action it was made for");
                };
                Ready::Update(arrive(&now.to_bytes(), bytes, over.as_deref(), unsent))
            };
            Plan::Make {
                target: Target::Tab(tab.id, state),
                size: bytes.len() + over_size + tab.doc.len_bytes(),
                job: Box::new(job),
            }
        }
        Action::Conflict { bytes, .. } => Plan::Make {
            target: Target::New,
            size: bytes.len(),
            job: Box::new(move || {
                let Action::Conflict { bytes, .. } = &*arrived else {
                    unreachable!("the action it was made for");
                };
                Ready::Conflict(Box::new(Document::from_bytes(bytes)))
            }),
        },
        _ => Plan::Apply,
    }
}

/// Applies an action to the tabs. False: it is still made ready in the
/// background, which wakes the window when it is done.
pub(super) fn take(
    app: &mut App,
    cloud: &mut Cloud,
    ctx: &egui::Context,
    action: &Arc<Action>,
) -> bool {
    let mut made = None;
    if let Some(making) = &cloud.making {
        let Some(ready) = making.ready.take() else {
            return false;
        };
        let target = cloud.making.take().map(|m| m.target);
        made = target.zip(ready);
        if made.is_none() {
            // It failed, and would again.
            return true;
        }
    }
    let (target, size, job) = match plan(app, cloud, action) {
        Plan::Nothing => return true,
        Plan::Apply => {
            apply_action(app, cloud, ctx, action);
            return true;
        }
        Plan::Make { target, size, job } => (target, size, job),
    };
    let ready = match made {
        Some((of, ready)) if of == target => ready,
        // (a file is read, which may take long however small it is)
        _ if cfg!(target_arch = "wasm32")
            || (size <= SMALL && !matches!(target, Target::File(_))) =>
        {
            job()
        }
        // for the first time, or the tab was typed in meanwhile
        _ => {
            let ready = Making::start(ctx, job);
            cloud.making = Some(Preparing { target, ready });
            return false;
        }
    };
    let tab = match target {
        Target::Tab(id, _) => app.tabs.iter().position(|t| t.id == id),
        _ => None,
    };
    match (&**action, ready) {
        (Action::Open { id, name, .. }, Ready::Open(opened, hash)) => {
            opened_here(app, cloud, tab, id, name, opened, hash);
        }
        (Action::Update { id, name, .. }, Ready::Update(arrival)) => {
            if let Some(tab) = tab {
                updated(app, cloud, ctx, tab, (id, name), arrival);
            }
        }
        (Action::Conflict { name, .. }, Ready::Conflict(doc)) => {
            open_conflict(app, ctx, name, *doc);
        }
        _ => {}
    }
    true
}

/// [`Action::Open`]: `tab` is the one it was compared with.
fn opened_here(
    app: &mut App,
    cloud: &mut Cloud,
    tab: Option<usize>,
    id: &DocId,
    name: &str,
    opened: Opened,
    hash: String,
) {
    // Either the tab is this document now, or both versions stay, as two
    // documents.
    if let Some(tab) = tab {
        cloud.restored.remove(&app.tabs[tab].id);
    }
    let (index, push) = match (opened, tab) {
        (Opened::Tab(fit), Some(tab)) => {
            if let Some(content) = &fit.take {
                put(&mut app.tabs[tab].doc, content);
            }
            (tab, fit.push)
        }
        // (a tab that fits was there a moment ago)
        (Opened::Tab(_), None) => return,
        (Opened::File(doc, push), _) => (open_tab(app, *doc, ""), push),
        (Opened::Own(doc), _) => (open_tab(app, *doc, name), false),
    };
    let tab = &app.tabs[index];
    cloud.remember(tab, id, hash);
    cloud.track(tab, id.clone(), key(&tab.doc));
    if push {
        // The tab is newer than the cloud: have it sent.
        if let Some(tracked) = cloud.tracked.get_mut(&tab.id) {
            tracked.sent.1 = u64::MAX;
        }
    }
}

/// [`Action::Update`] for the tab at `index`.
fn updated(
    app: &mut App,
    cloud: &mut Cloud,
    ctx: &egui::Context,
    index: usize,
    (id, name): (&DocId, &str),
    arrival: Arrival,
) {
    let tab = &mut app.tabs[index];
    match &arrival {
        Arrival::Taken(content) | Arrival::Merged(Some(content)) => put(&mut tab.doc, content),
        Arrival::Merged(None) | Arrival::Kept(_) => {}
    }
    if tab.doc.path.is_none() {
        tab.untitled = name.to_owned();
    }
    tab.view.reveal_caret = false;
    let tab = &*tab;
    cloud.embedded.arrived(tab.id);
    // Whether the cloud has this content is not said here: after the
    // actions comes what both agree on ([`Event::Agreed`]).
    let link = cloud.links.iter().find(|l| l.doc == *id);
    let hash = link.map(|l| l.hash.clone()).unwrap_or_default();
    cloud.remember(tab, id, hash);
    if let Some(tracked) = cloud.tracked.get_mut(&tab.id) {
        let state = key(&tab.doc);
        tracked.name = tab.name();
        if matches!(arrival, Arrival::Taken(_)) {
            tracked.sent = state;
            tracked.changed = None;
            tracked.from_cloud = Some(state);
        } else {
            // Reported in this frame, before the next sync: the engine has
            // the content that arrived.
            tracked.sent.1 = u64::MAX;
            tracked.changed = Some((state, f64::NEG_INFINITY));
        }
    }
    if let Arrival::Kept(theirs) = arrival {
        open_conflict(app, ctx, name, *theirs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [`fit`] and its result put into the document.
    fn merge(doc: &mut Document, bytes: &[u8], seen: &str, base: Option<&[u8]>) -> Option<bool> {
        let fit = fit(Provider::Dropbox, &doc.to_bytes(), bytes, seen, base)?;
        if let Some(content) = &fit.take {
            put(doc, content);
        }
        Some(fit.push)
    }

    #[test]
    fn merging_a_local_document_with_the_cloud() {
        let seen = Provider::Dropbox.content_hash(b"v1");
        // Same content: nothing to do.
        let mut doc = Document::from_bytes(b"v1");
        assert_eq!(merge(&mut doc, b"v1", "", None), Some(false));
        // Only the cloud changed: its version is taken.
        assert_eq!(merge(&mut doc, b"v2", &seen, None), Some(false));
        assert_eq!(doc.text(), "v2");
        // Only this device changed: its version is sent.
        let mut doc = Document::from_bytes(b"mine");
        assert_eq!(merge(&mut doc, b"v1", &seen, None), Some(true));
        assert_eq!(doc.text(), "mine");
        // Both changed, or nothing is known: both are kept.
        assert_eq!(merge(&mut doc, b"theirs", &seen, None), None);
        assert_eq!(merge(&mut doc, b"theirs", "", None), None);
        assert_eq!(doc.text(), "mine");
        // Both changed, other lines: with the common ancestor both changes
        // are kept.
        let base = b"1\n2\n3\n";
        let seen = Provider::Dropbox.content_hash(base);
        let mut doc = Document::from_bytes(b"one\n2\n3\n");
        let theirs = b"1\n2\nthree\n";
        assert_eq!(merge(&mut doc, theirs, "?", Some(base)), None);
        assert_eq!(merge(&mut doc, theirs, &seen, Some(base)), Some(true));
        assert_eq!(doc.text(), "one\n2\nthree\n");
    }

    #[test]
    fn typing_goes_on_while_a_change_arrives() {
        let over = &b"1\n2\n3\n"[..];
        // What the tab has afterwards, and what became of it.
        let after = |now: &[u8], bytes: &[u8], over, unsent| {
            let mut doc = Document::from_bytes(now);
            let how = match arrive(now, bytes, over, unsent) {
                Arrival::Taken(content) => {
                    put(&mut doc, &content);
                    "taken"
                }
                Arrival::Merged(content) => {
                    if let Some(content) = &content {
                        put(&mut doc, content);
                    }
                    "merged"
                }
                Arrival::Kept(theirs) => {
                    assert_eq!(theirs.to_bytes(), bytes);
                    "kept"
                }
            };
            (doc.text(), how)
        };
        let is = |text: &str, how| (text.to_owned(), how);
        // Nothing typed.
        assert_eq!(
            after(over, b"1\n2\nx\n", Some(over), false),
            is("1\n2\nx\n", "taken")
        );
        // Typed in another line since the last report.
        let typed = &b"typed\n2\n3\n"[..];
        assert_eq!(
            after(typed, b"1\n2\nx\n", Some(over), true),
            is("typed\n2\nx\n", "merged")
        );
        // In the same line: the tab stays as it is.
        assert_eq!(
            after(typed, b"y\n2\n3\n", Some(over), true),
            is("typed\n2\n3\n", "kept")
        );
        // A document too large to merge.
        assert_eq!(
            after(typed, b"y\n", None, true),
            is("typed\n2\n3\n", "kept")
        );
        assert_eq!(after(typed, b"y\n", None, false), is("y\n", "taken"));
    }

    #[test]
    fn remote_content_keeps_a_cloud_document_clean() {
        let mut doc = Document::from_bytes(b"a");
        apply(&mut doc, b"ab");
        assert_eq!(doc.text(), "ab");
        assert!(!doc.is_dirty());
        // A file of this device now differs from what is on disk.
        let mut doc = Document::from_bytes(b"a");
        doc.path = Some("a.txt".into());
        apply(&mut doc, "\u{feff}ab".as_bytes());
        assert!(doc.is_dirty());
        assert_eq!(doc.encoding, Encoding::Utf8Bom);
    }

    #[test]
    fn a_held_change_is_known() {
        let update = |id: &str| Action::Update {
            id: id.into(),
            name: "a".into(),
            bytes: Vec::new(),
            over: None,
        };
        let batch = Incoming::Event(Event::Actions(vec![update("1"), update("2")]));
        assert!(batch.updates("2") && !batch.updates("3"));
        assert!(Incoming::Action(Arc::new(update("1"))).updates("1"));
        assert!(!Incoming::Event(Event::Changed).updates("1"));
    }
}
