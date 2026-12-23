//! A running plugin: on a thread of its own with wasmtime on the desktop
//! (nex_ext_host::plugin), in the browser's own WebAssembly in the web app.

/// What a plugin did.
pub enum Step {
    /// It was loaded.
    Ready,
    /// The event it was sent is dealt with.
    Done,
    /// It stopped for good, and why.
    Failed(String),
}

/// Answers a call of the plugin: JSON for JSON.
pub type Answer<'a> = &'a mut dyn FnMut(&[u8]) -> Vec<u8>;

#[cfg(not(target_arch = "wasm32"))]
pub use native::Runtime;
#[cfg(target_arch = "wasm32")]
pub use web::Runtime;

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::*;
    use nex_ext_host::plugin::{Limits, Message, Running};
    use std::time::{Duration, Instant};

    /// How long a frame waits for a plugin that is at work, so that a
    /// command that takes several calls is done in one frame.
    const BUDGET: Duration = Duration::from_millis(5);

    pub struct Runtime(Running);

    impl Runtime {
        pub fn start(name: &str, wasm: Vec<u8>, ctx: &egui::Context) -> Result<Runtime, String> {
            let ctx = ctx.clone();
            Running::start(name, wasm, Limits::default(), move || ctx.request_repaint())
                .map(Runtime)
                .map_err(|e| e.to_string())
        }

        /// Hands the plugin an event; the next only after [`Step::Done`].
        pub fn send(&mut self, event: Vec<u8>) {
            self.0.send(event);
        }

        /// Answers the plugin's calls, waiting a little for more when it
        /// is at `work`. Returns what it did.
        pub fn pump(&mut self, ctx: &egui::Context, work: bool, answer: Answer) -> Option<Step> {
            let until = Instant::now() + BUDGET;
            loop {
                let left = until.saturating_duration_since(Instant::now());
                let wait = if work { left } else { Duration::ZERO };
                match self.0.next(wait)? {
                    Message::Ready => return Some(Step::Ready),
                    Message::Done => return Some(Step::Done),
                    Message::Failed(why) => return Some(Step::Failed(why)),
                    Message::Call(json, to) => to.send(answer(&json)),
                }
                if Instant::now() >= until {
                    // the rest in the next frame
                    ctx.request_repaint();
                    return None;
                }
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod web {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen(module = "/src/platform/web.js")]
    extern "C" {
        #[wasm_bindgen(js_name = pluginStart)]
        fn plugin_start(wasm: &[u8], call: &JsValue, done: &JsValue);
        #[wasm_bindgen(js_name = pluginEvent)]
        fn plugin_event(instance: &JsValue, json: &[u8]) -> Option<String>;
    }

    type Host = dyn FnMut(&[u8]) -> Vec<u8>;

    thread_local! {
        /// Who answers the calls of the plugin that runs now. The browser
        /// calls back while [`Runtime::pump`] is on the stack.
        static ANSWER: Cell<Option<*mut Host>> =
            const { Cell::new(None) };
        /// The `nex.call` of every plugin.
        static CALL: JsValue = Closure::<dyn FnMut(Vec<u8>) -> Vec<u8>>::new(|json: Vec<u8>| {
            // taken out while it runs: a call from within a call finds none
            let Some(answer) = ANSWER.take() else {
                return br#"{"error":"called outside an event"}"#.to_vec();
            };
            // SAFETY: set by `pump` below, which is on the stack: it clears
            // ANSWER before the closure it points to goes
            let reply = unsafe { (*answer)(&json) };
            ANSWER.set(Some(answer));
            reply
        })
        .into_js_value();
    }

    type Started = Rc<RefCell<Option<Result<JsValue, String>>>>;

    pub struct Runtime {
        started: Started,
        instance: Option<JsValue>,
        event: Option<Vec<u8>>,
    }

    impl Runtime {
        pub fn start(_name: &str, wasm: Vec<u8>, ctx: &egui::Context) -> Result<Runtime, String> {
            let started = Started::default();
            let (to, ctx) = (started.clone(), ctx.clone());
            let done = Closure::once_into_js(move |instance: JsValue, error: Option<String>| {
                *to.borrow_mut() = Some(match error {
                    Some(e) => Err(e),
                    None => Ok(instance),
                });
                ctx.request_repaint();
            });
            CALL.with(|call| plugin_start(&wasm, call, &done));
            Ok(Runtime {
                started,
                instance: None,
                event: None,
            })
        }

        pub fn send(&mut self, event: Vec<u8>) {
            self.event = Some(event);
        }

        pub fn pump(&mut self, _ctx: &egui::Context, _work: bool, answer: Answer) -> Option<Step> {
            if let Some(started) = self.started.borrow_mut().take() {
                return Some(match started {
                    Ok(i) => {
                        self.instance = Some(i);
                        Step::Ready
                    }
                    Err(e) => Step::Failed(e),
                });
            }
            let instance = self.instance.as_ref()?;
            let event = self.event.take()?;
            // SAFETY: only the lifetime changes; ANSWER is cleared before
            // `answer` goes out of scope, and nothing here unwinds (the web
            // app is built with panic=abort)
            let answer = unsafe {
                std::mem::transmute::<
                    *mut (dyn FnMut(&[u8]) -> Vec<u8> + '_),
                    *mut (dyn FnMut(&[u8]) -> Vec<u8> + 'static),
                >(answer)
            };
            ANSWER.set(Some(answer));
            let error = plugin_event(instance, &event);
            ANSWER.set(None);
            Some(match error {
                Some(e) => Step::Failed(e),
                None => Step::Done,
            })
        }
    }
}
