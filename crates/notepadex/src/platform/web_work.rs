//! The web app's other threads: workers, each with a copy of the program and
//! a memory of its own (website/static/app/work.js). The page hands them
//! pieces of work with a copy of the text they are about, and gets answers.
//!
//! Threads that share the program's memory would need two headers from the
//! site (COOP and COEP). These would break the frames that extensions run in
//! and that printing uses, and the app on servers that do not send them.
//!
//! There are two workers, started when they are first needed: [`SEARCH`]
//! searches and compares texts and is ended when nobody waits for its answer
//! any more, and [`SYNTAX`] keeps the syntax trees of the long documents that
//! are open ([`nex_syntax::far`]). Where no worker starts, the page does all
//! of it itself, as it does for short texts.

use std::cell::RefCell;
use std::sync::mpsc::{channel, Receiver};
use wasm_bindgen::prelude::*;

pub const SEARCH: &str = "search";
pub const SYNTAX: &str = "syntax";

/// What a piece of work is: the first number of its message.
const PARSE: u8 = 0;
/// See [`crate::quick_find::serve`].
pub const FIND: u8 = 1;
/// See [`crate::compare::serve`].
pub const COMPARE: u8 = 2;

#[wasm_bindgen(module = "/src/platform/web_work.js")]
extern "C" {
    #[wasm_bindgen(js_name = canWork)]
    fn can_work() -> bool;
    #[wasm_bindgen(js_name = askWork)]
    fn ask_work(
        crew: &str,
        app: &JsValue,
        kind: u8,
        head: Vec<u8>,
        name: &str,
        text: &JsValue,
        deliver: &JsValue,
    ) -> u32;
    #[wasm_bindgen(js_name = dropWork)]
    fn drop_work(crew: &str, id: u32);
    #[wasm_bindgen(js_name = keepWorker)]
    fn keep_worker(crew: &str, stays: bool);
    #[wasm_bindgen(js_name = serveWork)]
    fn serve_work(take: &JsValue);
    #[wasm_bindgen(js_name = answerWork)]
    fn answer_work(answer: Vec<u8>);
}

/// Why there is no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gone {
    /// The worker broke down over it, or it was given up.
    Lost,
    /// No worker starts here: the page has to do it.
    NoWorker,
}

/// Whether texts can be handed to a worker.
pub fn can() -> bool {
    can_work()
}

/// A text for a worker, which keeps the one it got last: `name` is never that
/// of another text.
pub struct Text {
    pub name: String,
    pub bytes: Box<dyn FnMut() -> Vec<u8>>,
}

/// A piece of work in a worker. Dropped, it is given up.
#[derive(Debug)]
pub struct Ticket {
    crew: &'static str,
    id: u32,
    /// Gives the text when it is the turn of this one.
    _text: Option<Closure<dyn FnMut() -> Vec<u8>>>,
}

impl Drop for Ticket {
    fn drop(&mut self) {
        drop_work(self.crew, self.id);
    }
}

fn ask(
    crew: &'static str,
    kind: u8,
    head: Vec<u8>,
    text: Option<Text>,
    done: impl FnOnce(Result<Vec<u8>, Gone>) + 'static,
) -> Ticket {
    let deliver = Closure::once_into_js(move |why: u32, answer: Option<Vec<u8>>| {
        done(answer.ok_or(match why {
            2 => Gone::NoWorker,
            _ => Gone::Lost,
        }))
    });
    let (name, text) = match text {
        Some(t) => (t.name, Some(Closure::wrap(t.bytes))),
        None => (String::new(), None),
    };
    let none = JsValue::UNDEFINED;
    let bytes = text.as_ref().map_or(&none, |t| t.as_ref());
    let app = wasm_bindgen::module();
    let id = ask_work(crew, &app, kind, head, &name, bytes, &deliver);
    Ticket {
        crew,
        id,
        _text: text,
    }
}

fn bytes_of<T: serde::Serialize>(what: &T) -> Vec<u8> {
    postcard::to_stdvec(what).unwrap_or_default()
}

/// Has the worker for searches do `head`, which `here` does in the page where
/// there are no workers. `then` gets the answer and makes of it what is
/// received here, and `wake` is called; nothing is received when the worker
/// broke down.
pub fn behind<Q, A, T: 'static>(
    kind: u8,
    head: &Q,
    text: Option<Text>,
    here: impl FnOnce() -> A + 'static,
    then: impl FnOnce(A) -> T + 'static,
    wake: impl FnOnce() + 'static,
) -> (Ticket, Receiver<T>)
where
    Q: serde::Serialize,
    A: serde::de::DeserializeOwned + 'static,
{
    let (send, answer) = channel();
    let ticket = ask(SEARCH, kind, bytes_of(head), text, move |got| {
        let found = match got {
            Ok(bytes) => postcard::from_bytes(&bytes).ok(),
            Err(Gone::NoWorker) => Some(here()),
            Err(Gone::Lost) => None,
        };
        if let Some(found) = found {
            let _ = send.send(then(found));
        }
        drop(send);
        wake();
    });
    (ticket, answer)
}

/// The line to the worker with the syntax trees. `wake` is called after each
/// answer.
pub fn syntax_line(wake: impl Fn() + Send + Sync + 'static) -> nex_syntax::far::Line {
    let wake = std::sync::Arc::new(wake);
    nex_syntax::far::Line::new(
        move |head, done| {
            let wake = wake.clone();
            let ticket = ask(SYNTAX, PARSE, head, None, move |got| {
                done(got.ok());
                wake();
            });
            // each answer is wanted: the worker counts on every edit
            std::mem::forget(ticket);
        },
        can,
        |some| keep_worker(SYNTAX, some),
    )
}

thread_local! {
    /// In the worker: the syntax trees.
    static TREES: RefCell<Option<nex_syntax::far::Host>> = const { RefCell::new(None) };
}

/// Works for the page until it ends this copy of the program.
pub fn serve() {
    let take = Closure::<dyn FnMut(u8, Vec<u8>, Option<Vec<u8>>)>::new(
        |kind: u8, head: Vec<u8>, text: Option<Vec<u8>>| match kind {
            PARSE => {
                with_trees(|host| host.take(head));
                // when a grammar has to be fetched the answer comes later
                answer_trees();
            }
            FIND => answer_work(crate::quick_find::serve(&head, text)),
            _ => answer_work(crate::compare::serve(&head)),
        },
    );
    serve_work(&take.into_js_value());
}

fn with_trees<R>(f: impl FnOnce(&mut nex_syntax::far::Host) -> R) -> R {
    TREES.with(|t| {
        let mut t = t.borrow_mut();
        f(t.get_or_insert_with(|| nex_syntax::far::Host::new(answer_trees)))
    })
}

fn answer_trees() {
    if let Some(answer) = with_trees(nex_syntax::far::Host::answer) {
        answer_work(answer);
    }
}
