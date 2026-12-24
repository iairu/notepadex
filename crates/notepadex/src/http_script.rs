//! Runs the scripts of a request (nex_http::script) beside the interface:
//! on a thread of their own on the desktop, in a worker in the web app.

#[cfg(target_arch = "wasm32")]
use nex_http::script::late;
use nex_http::script::Done;

pub type Outcome = Result<Done, String>;

/// Scripts at work.
pub struct Running {
    #[cfg(not(target_arch = "wasm32"))]
    rx: std::sync::mpsc::Receiver<Outcome>,
    #[cfg(target_arch = "wasm32")]
    worker: wasm_bindgen::JsValue,
    #[cfg(target_arch = "wasm32")]
    said: std::rc::Rc<std::cell::RefCell<Vec<(u32, String)>>>,
    #[cfg(target_arch = "wasm32")]
    until: f64,
    #[cfg(target_arch = "wasm32")]
    _deliver: wasm_bindgen::closure::Closure<dyn FnMut(u32, String)>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Running {
    pub fn start(program: String, ctx: &egui::Context) -> Running {
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        let made = std::thread::Builder::new()
            .name("http-script".into())
            .stack_size(4 * 1024 * 1024)
            .spawn(move || {
                let _ = tx.send(nex_http::script::run(&program));
                ctx.request_repaint();
            });
        // without a thread the channel is closed: poll() says so
        drop(made);
        Running { rx }
    }

    /// The outcome, once.
    pub fn poll(&mut self) -> Option<Outcome> {
        use std::sync::mpsc::TryRecvError;
        match self.rx.try_recv() {
            Ok(o) => Some(o),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("The script could not run.".into())),
        }
    }
}

#[cfg(target_arch = "wasm32")]
impl Running {
    pub fn start(program: String, ctx: &egui::Context) -> Running {
        let said: std::rc::Rc<std::cell::RefCell<Vec<(u32, String)>>> = Default::default();
        let to = said.clone();
        let repaint = ctx.clone();
        let deliver = wasm_bindgen::closure::Closure::<dyn FnMut(u32, String)>::new(
            move |kind: u32, text: String| {
                to.borrow_mut().push((kind, text));
                repaint.request_repaint();
            },
        );
        let worker = crate::platform::run_script(&program, "http-client", true, deliver.as_ref());
        let limit = nex_http::script::TIME_LIMIT;
        ctx.request_repaint_after(limit + std::time::Duration::from_millis(100));
        Running {
            worker,
            said,
            until: js_sys::Date::now() + limit.as_millis() as f64,
            _deliver: deliver,
        }
    }

    /// The outcome, once.
    pub fn poll(&mut self) -> Option<Outcome> {
        // the value is said first
        let first = self.said.borrow().first().cloned();
        match first {
            Some((0, json)) => Some(Done::read(&json)),
            Some((_, error)) => Some(Err(error)),
            None if js_sys::Date::now() > self.until => Some(Err(late())),
            None => None,
        }
    }
}

#[cfg(target_arch = "wasm32")]
impl Drop for Running {
    fn drop(&mut self) {
        crate::platform::stop_script(&self.worker);
    }
}
