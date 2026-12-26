//! Pictures of the screen in the web app: the browser asks what to show.

use super::Sender;
use nex_collab::Cue;
use nex_screen::Frame;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;
use wasm_bindgen::prelude::*;
use web_time::Instant;

/// So long the page may be busy with it at once.
const BUSY: Duration = Duration::from_millis(25);

#[wasm_bindgen(module = "/src/platform/web_screen.js")]
extern "C" {
    #[wasm_bindgen(js_name = screenOpen)]
    fn screen_open(tick: &JsValue, ended: &JsValue) -> JsValue;
    #[wasm_bindgen(js_name = screenSize)]
    fn screen_size(screen: &JsValue) -> Option<Vec<u32>>;
    #[wasm_bindgen(js_name = screenLook)]
    fn screen_look(screen: &JsValue, width: u32, height: u32) -> Option<Vec<u8>>;
    #[wasm_bindgen(js_name = screenClose)]
    fn screen_close(screen: &JsValue);
}

/// One to choose from; the browser shows them itself.
#[derive(Clone)]
pub struct Screen {
    pub id: String,
    pub name: String,
}

pub struct Found;

pub fn find(_: &egui::Context) -> Found {
    Found
}

impl Found {
    pub fn look(&mut self) -> Option<Result<Vec<Screen>, String>> {
        None
    }
}

/// The browser's pictures, about ten times a second, also while the page is
/// in the background.
pub struct Source {
    screen: JsValue,
    _tick: Closure<dyn FnMut()>,
    _ended: Closure<dyn FnMut(String)>,
}

impl Source {
    pub fn start(sender: Sender, _: String) -> Result<Source, String> {
        // (a cue may come while the sender works)
        let cues = Rc::new(RefCell::new(VecDeque::<Cue>::new()));
        let tell = cues.clone();
        sender.line.cues(Some(Box::new(move |cue| {
            tell.borrow_mut().push_back(cue);
        })));
        let sender = Rc::new(RefCell::new(sender));
        let page: Rc<RefCell<JsValue>> = Rc::default();
        let (from, work) = (page.clone(), sender.clone());
        let mut next = Instant::now();
        let tick = Closure::<dyn FnMut()>::new(move || {
            let mut s = work.borrow_mut();
            // (a function of its own, so that the borrow ends before the work)
            let waiting = || cues.borrow_mut().pop_front();
            while let Some(cue) = waiting() {
                s.cue(cue);
            }
            if !s.may_look() {
                return;
            }
            let start = Instant::now();
            // (the clock is not exact)
            if start + Duration::from_millis(20) >= next && s.needs_picture() {
                if let Some(f) = picture(&from.borrow()) {
                    s.picture(f);
                }
                next = start + s.pause(start.elapsed());
            }
            s.push(BUSY);
        });
        let ended = Closure::<dyn FnMut(String)>::new(move |why: String| {
            sender.borrow().fail(why);
        });
        let screen = screen_open(tick.as_ref(), ended.as_ref());
        *page.borrow_mut() = screen.clone();
        Ok(Source {
            screen,
            _tick: tick,
            _ended: ended,
        })
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        screen_close(&self.screen);
    }
}

fn picture(screen: &JsValue) -> Option<Frame> {
    let size = screen_size(screen)?;
    let [width, height] = size[..] else {
        return None;
    };
    let (width, height) = nex_screen::fit(width as usize, height as usize);
    let pixels = screen_look(screen, width as u32, height as u32)?;
    (pixels.len() == width * height * 4).then_some(Frame {
        width,
        height,
        pixels,
    })
}
