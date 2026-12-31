//! Getting Zed's Zeta 2.1 onto the user's Ollama: the settings window's
//! part for it.
//!
//! The model does not come with NotepadEX. Only a click on Download, which
//! shows once "Zed's Zeta" is chosen, has Ollama fetch it. Zed publishes
//! it (Apache 2.0) in a form Ollama does not read, so what is fetched is a
//! conversion others made of it. That could be exchanged for another file:
//! NotepadEX knows the checksum of the right one, and does not use another.

use super::{net, AiComplete, Source};
use crate::app::App;
use egui::RichText;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const MODEL: &str = "hf.co/mradermacher/zeta-2.1-GGUF:Q4_K_M";
const SHA256: &str = "f031e71d3a467f23457964f7168b9158189a91231efc28cc8b91e6ea473dd71b";
const TITLE: &str = "Zeta 2.1";
const SIZE: &str = "5.1 GB";
const GET_OLLAMA: &str = "https://ollama.com/download";

/// What the server says of the model.
#[derive(Debug, Clone, PartialEq)]
pub enum There {
    Yes,
    No,
    /// Another file under its name.
    Another,
    /// The server does not answer, and why.
    NoServer(String),
}

struct Download {
    percent: Arc<AtomicU32>,
    cancel: Arc<AtomicBool>,
    result: Receiver<Result<There, String>>,
}

impl Drop for Download {
    fn drop(&mut self) {
        self.cancel.store(true, Relaxed);
    }
}

#[derive(Default)]
pub struct Zeta {
    pub there: Option<There>,
    /// What the server says, and what went wrong before it was asked.
    looking: Option<Receiver<(There, Option<String>)>>,
    download: Option<Download>,
}

/// Whether the model on the server is made of the right file: `/api/show`
/// gives the Modelfile, which names it by its checksum.
fn is_right(show: &Value) -> bool {
    let file = show["modelfile"].as_str().unwrap_or_default();
    let mut from = file.lines().filter_map(|l| l.strip_prefix("FROM "));
    from.next()
        .is_some_and(|f| f.trim().trim_end_matches('"').ends_with(SHA256))
}

fn look(url: &str) -> There {
    let body = json!({ "model": MODEL }).to_string();
    match net::fetch(&format!("{url}/api/show"), Some(body), 15_000) {
        Ok(t) => match is_right(&serde_json::from_str(&t).unwrap_or_default()) {
            true => There::Yes,
            false => There::Another,
        },
        Err(e) if e.starts_with("Ollama answered 404") => There::No,
        Err(e) => There::NoServer(e),
    }
}

fn delete(url: &str) -> Result<(), String> {
    ureq::AgentBuilder::new()
        .try_proxy_from_env(false)
        .timeout(Duration::from_secs(30))
        .build()
        .delete(&format!("{url}/api/delete"))
        .set("Content-Type", "application/json")
        .send_string(&json!({ "model": MODEL }).to_string())
        .map(|_| ())
        .map_err(|e| format!("The model cannot be deleted: {e}"))
}

impl Zeta {
    /// Asks the server whether it has the model.
    pub fn look(&mut self, ctx: &egui::Context, url: &str) {
        self.ask(ctx, url, |_| Ok(()));
    }

    fn delete(&mut self, ctx: &egui::Context, url: &str) {
        self.there = None;
        self.ask(ctx, url, delete);
    }

    fn ask(&mut self, ctx: &egui::Context, url: &str, first: fn(&str) -> Result<(), String>) {
        let (send, result) = channel();
        let (ctx, url) = (ctx.clone(), url.to_string());
        std::thread::spawn(move || {
            let error = first(&url).err();
            let _ = send.send((look(&url), error));
            ctx.request_repaint();
        });
        self.looking = Some(result);
    }

    /// The only place the model comes from the internet.
    fn download(&mut self, ctx: &egui::Context, url: &str) {
        let (send, result) = channel();
        let percent = Arc::new(AtomicU32::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (ctx, url) = (ctx.clone(), url.to_string());
        let (part, stop) = (percent.clone(), cancel.clone());
        std::thread::spawn(move || {
            let drawn = std::cell::Cell::new(Instant::now());
            let progress = |p: f32| {
                part.store((p * 100.0) as u32, Relaxed);
                if drawn.get().elapsed() > Duration::from_millis(100) {
                    drawn.set(Instant::now());
                    ctx.request_repaint();
                }
            };
            let r = crate::semantic::pull(&url, MODEL, &stop, &progress).and_then(|()| {
                let there = look(&url);
                if there == There::Another {
                    delete(&url)?;
                    return Err(format!(
                        "The file is not the {TITLE} that NotepadEX knows, so it was deleted."
                    ));
                }
                Ok(there)
            });
            // (one that was cancelled is not listened to)
            let _ = send.send(r);
            ctx.request_repaint();
        });
        self.download = Some(Download {
            percent,
            cancel,
            result,
        });
    }
}

/// Every frame: what the server said, and a download that ended.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let a = &mut app.ai_complete;
    if let Some(r) = &a.zeta.looking {
        match r.try_recv() {
            Ok((there, error)) => {
                a.zeta.there = Some(there);
                a.zeta.looking = None;
                a.error = error.or(a.error.take());
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => a.zeta.looking = None,
        }
    }
    let Some(d) = &a.zeta.download else {
        return;
    };
    let r = match d.result.try_recv() {
        Ok(r) => r,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => Err("The download stopped.".into()),
    };
    a.zeta.download = None;
    match r {
        Ok(there) => {
            let ready = there == There::Yes;
            a.zeta.there = Some(there);
            a.error = None;
            a.error_told = false;
            if ready {
                app.notify(ctx, crate::said!("{TITLE} is ready"));
            }
        }
        Err(e) => {
            a.zeta.there = Some(There::No);
            a.error = Some(e.clone());
            app.notify(ctx, crate::said!("AI completion: {e}"));
        }
    }
}

/// The settings window's part for Zeta, below the choice of what
/// completes. `url`: the server in use, `agent_url`: the Agent Panel's.
/// Gives whether to ask the server again.
pub fn settings(ui: &mut egui::Ui, a: &mut AiComplete, url: &str, agent_url: &str) -> bool {
    debug_assert!(a.settings.source == Source::Zeta);
    let mut again = false;
    egui::Grid::new("ai_zeta_grid")
        .num_columns(2)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            let label = ui.label("Ollama server:");
            let r = ui
                .add(
                    egui::TextEdit::singleline(&mut a.settings.url)
                        .hint_text(agent_url)
                        .desired_width(260.0),
                )
                .labelled_by(label.id);
            again |= r.lost_focus();
            ui.end_row();

            ui.label("Model:");
            ui.vertical(|ui| again |= model(ui, a, url));
            ui.end_row();

            super::pace_rows(ui, &mut a.settings);
        });
    ui.add_space(4.0);
    ui.separator();
    ui.add_enabled(
        a.settings.enabled,
        egui::Checkbox::new(
            &mut a.settings.predict,
            "Predict the next edit, also elsewhere in the file",
        ),
    );
    ui.checkbox(
        &mut a.settings.related,
        "Send related parts of other files and edits made in them",
    );
    ui.add_space(6.0);
    ui.add(
        egui::Label::new(
            RichText::new(crate::shortcuts::shown(
                "Zeta is Zed's edit prediction model. It runs on your own Ollama: \
                 nothing is sent to Zed, and you need no Zed account. Nothing is \
                 downloaded until you press Download. It needs about 6 GB of memory and \
                 is slow without a graphics card. Tab takes a completion, Ctrl+Right its \
                 next word, Esc drops it. Alt+\\ asks at once. Tab goes to a predicted \
                 edit, and Tab again makes it.",
            ))
            .small()
            .weak(),
        )
        .wrap(),
    );
    again
}

/// Whether the model is there, and what can be done about it.
fn model(ui: &mut egui::Ui, a: &mut AiComplete, url: &str) -> bool {
    let ctx = ui.ctx().clone();
    let title = format!("{TITLE} ({SIZE})");
    if let Some(d) = &a.zeta.download {
        let percent = d.percent.load(Relaxed);
        let cancel = ui.horizontal(|ui| {
            ui.label(title);
            ui.add(
                egui::ProgressBar::new(percent as f32 / 100.0)
                    .desired_width(110.0)
                    .text(format!("{percent}%")),
            );
            ui.button("Cancel").clicked()
        });
        if cancel.inner {
            a.zeta.download = None;
        }
        return false;
    }
    let mut again = false;
    match a.zeta.there.clone() {
        None => {
            ui.label("Asking Ollama…");
        }
        Some(There::NoServer(e)) => {
            ui.add(egui::Label::new(e).wrap());
            ui.horizontal(|ui| {
                if ui.button("Get Ollama").on_hover_text(GET_OLLAMA).clicked() {
                    if let Err(e) = crate::platform::open_url(&ctx, GET_OLLAMA) {
                        a.error = Some(format!("{GET_OLLAMA}: {e}"));
                    }
                }
                again = ui.button("Look Again").clicked();
            });
        }
        Some(There::No) => {
            ui.horizontal(|ui| {
                ui.label(title);
                if ui
                    .button("Download")
                    .on_hover_text(format!("Ollama fetches {SIZE} from huggingface.co, once"))
                    .clicked()
                {
                    a.error = None;
                    a.zeta.download(&ctx, url);
                }
            });
        }
        Some(there) => {
            ui.horizontal(|ui| {
                ui.label(match there {
                    There::Yes => crate::said!("{title} is ready"),
                    _ => format!("{title}: not the file NotepadEX knows"),
                });
                if ui
                    .button("Delete")
                    .on_hover_text("Delete the model from Ollama")
                    .clicked()
                {
                    a.error = None;
                    a.zeta.delete(&ctx, url);
                }
            });
        }
    }
    again
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_known_file_is_right() {
        let show = |from: &str| json!({ "modelfile": format!("# x\n# FROM a\n\nFROM {from}\nTEMPLATE x") });
        assert!(is_right(&show(&format!("/m/blobs/sha256-{SHA256}"))));
        assert!(is_right(&show(&format!("C:\\m\\blobs\\sha256-{SHA256}"))));
        assert!(!is_right(&show("/m/blobs/sha256-00")));
        assert!(!is_right(&json!({ "modelfile": format!("# {SHA256}") })));
        assert!(!is_right(&Value::Null));
        assert_eq!(
            super::super::zeta::Version::of(MODEL),
            Some(super::super::zeta::Version::V2_1)
        );
    }
}
