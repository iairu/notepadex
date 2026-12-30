//! What dictation shows: the bar at the bottom of the window, the settings
//! window and the Transcribe Audio File window.

use super::{Punctuation, Settings};
use crate::app::App;
use crate::roles::roles;
use crate::theme::Theme;
use egui::{vec2, RichText, Sense, Ui};
use nex_speech::models::{self, ModelInfo, MODELS};
use nex_speech::write::Format;
use nex_speech::{languages, spoken};
use std::sync::atomic::Ordering::Relaxed;

/// `text`, cut in the middle when it is longer than `max` characters.
fn elide(text: &str, max: usize) -> String {
    let n = text.chars().count();
    if n <= max {
        return text.to_string();
    }
    let half = max / 2;
    let start: String = text.chars().take(half).collect();
    let end: String = text.chars().skip(n - (max - half - 1)).collect();
    format!("{start}…{end}")
}

/// The bar while dictation is on or a file is transcribed.
pub fn bar(app: &mut App, ctx: &egui::Context) {
    let mut settings = false;
    let mut focus = false;
    if app.dictation.session.is_some() || app.dictation.file.is_some() {
        let key = app.shortcut_text(super::CMD_DICTATE);
        let t = app.theme;
        let d = &mut app.dictation;
        egui::Area::new(egui::Id::unique("dictation_bar"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, -40.0))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(t.dialog_bg)
                    .show(ui, |ui| {
                        ui.visuals_mut().override_text_color = Some(t.text);
                        if let Some(s) = &d.session {
                            let stopping = s.stopping();
                            let mut cancel = false;
                            ui.horizontal(|ui| {
                                let open = s.shared.open.load(Relaxed) && !stopping;
                                meter(ui, &t, open, s.shared.level());
                                ui.add_sized([210.0, 18.0], egui::Label::new(state(s)));
                                ui.label(
                                    RichText::new(d.settings.language_name()).color(t.dim_text),
                                );
                                if ui
                                    .small_button("⚙")
                                    .on_hover_text("Dictation Settings")
                                    .clicked()
                                {
                                    settings = true;
                                }
                                let (text, tip) = if stopping {
                                    ("Cancel", "Do not write the rest".to_string())
                                } else {
                                    let key = key.map(|k| format!(" ({k})"));
                                    (
                                        "Stop",
                                        crate::said!("Stop dictation{}", key.unwrap_or_default()),
                                    )
                                };
                                if ui.button(text).on_hover_text(tip).clicked() {
                                    focus = true;
                                    if stopping {
                                        cancel = true;
                                    } else {
                                        s.stop();
                                    }
                                }
                            });
                            if cancel {
                                d.session = None;
                            }
                        }
                        let mut cancel = false;
                        if let Some(f) = &d.file {
                            ui.horizontal(|ui| {
                                let name = elide(&f.name, 40);
                                ui.label(crate::said!("Transcribing {name}"));
                                ui.add(
                                    egui::ProgressBar::new(f.done)
                                        .desired_width(150.0)
                                        .text(format!("{:.0}%", f.done * 100.0)),
                                );
                                cancel = ui
                                    .button("Cancel")
                                    .on_hover_text("Stop, and keep the text so far")
                                    .clicked();
                            });
                        }
                        if cancel {
                            d.file = None;
                        }
                    });
            });
    }
    if focus && !app.tabs.is_empty() {
        let i = app.active.min(app.tabs.len() - 1);
        app.tabs[i].view.focus = true;
    }
    if settings {
        super::open_settings(app, ctx);
    }
}

fn state(s: &super::worker::Session) -> &'static str {
    let waiting = s.shared.waiting.load(Relaxed) > 0;
    let ready = s.shared.ready.load(Relaxed);
    if s.stopping() {
        "Writing the rest…"
    } else if !s.shared.open.load(Relaxed) {
        "Opening the microphone…"
    } else if s.shared.speaking.load(Relaxed) {
        "Listening…"
    } else if !ready {
        "Loading the speech model…"
    } else if waiting {
        "Writing…"
    } else {
        "Speak now"
    }
}

/// A red dot while the microphone is open, and how loud it is.
pub fn meter(ui: &mut Ui, t: &Theme, open: bool, level: f32) {
    const BARS: usize = 8;
    let (rect, r) = ui.allocate_exact_size(vec2(66.0, 18.0), Sense::hover());
    r.widget_info(|| {
        let text = if open {
            "Microphone on"
        } else {
            "Microphone off"
        };
        egui::WidgetInfo::labeled(egui::Role::Label, true, text)
    });
    let p = ui.painter();
    let dot = if open { roles().bad } else { t.disabled_text };
    p.circle_filled(rect.left_center() + vec2(6.0, 0.0), 5.0, dot);
    let lit = if open {
        (level * BARS as f32).round() as usize
    } else {
        0
    };
    for i in 0..BARS {
        let height = 4.0 + 12.0 * (i + 1) as f32 / BARS as f32;
        let at = rect.left_center() + vec2(18.0 + i as f32 * 6.0, 0.0);
        let bar = egui::Rect::from_center_size(at, vec2(4.0, height));
        let colour = if i < lit { t.accent } else { t.line };
        p.rect_filled(bar, 1.0, colour);
    }
}

fn megabytes(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.1} GB", bytes as f64 / 1e9)
    } else {
        format!("{:.0} MB", bytes as f64 / 1e6)
    }
}

/// What the model list was asked to do.
enum Ask {
    Use(&'static ModelInfo),
    Download(&'static ModelInfo),
    Cancel,
    Delete(&'static ModelInfo),
}

fn model_list(ui: &mut Ui, t: &Theme, d: &super::Dictation) -> Option<Ask> {
    let mut ask = None;
    let folder = super::models_dir();
    for m in MODELS {
        let ready = m.ready(&folder);
        let chosen = d.settings.model == m.id;
        ui.horizontal(|ui| {
            let title = format!("{} ({})", m.title, megabytes(m.size()));
            let radio = ui.add_enabled(ready, egui::RadioButton::new(ready && chosen, title));
            if radio.clicked() {
                ask = Some(Ask::Use(m));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                match &d.download {
                    Some(now) if now.model.id == m.id => {
                        if ui.button("Cancel").clicked() {
                            ask = Some(Ask::Cancel);
                        }
                        let part = now.have.load(Relaxed) as f32 / m.size() as f32;
                        ui.add(
                            egui::ProgressBar::new(part)
                                .desired_width(130.0)
                                .text(format!("{:.0}%", part * 100.0)),
                        );
                    }
                    other if ready => {
                        // not under dictation that uses it
                        let free = d.session.is_none() && d.file.is_none();
                        let button = ui.add_enabled(free, egui::Button::new("Delete"));
                        if button
                            .on_hover_text("Delete the model from this computer")
                            .clicked()
                        {
                            ask = Some(Ask::Delete(m));
                        }
                        let _ = other;
                    }
                    other => {
                        let button = ui.add_enabled(other.is_none(), egui::Button::new("Download"));
                        if button.on_hover_text("From huggingface.co, once").clicked() {
                            ask = Some(Ask::Download(m));
                        }
                    }
                }
            });
        });
        ui.indent(m.id, |ui| {
            ui.label(RichText::new(m.note).small().color(t.dim_text));
        });
    }
    ask
}

fn language_box(ui: &mut Ui, id: &str, settings: &mut Settings) {
    crate::narrow::combo(ui.ctx(), egui::ComboBox::from_id_salt(id))
        .selected_text(settings.language_name())
        .width(crate::narrow::field(ui.ctx(), 230.0))
        .height(320.0)
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut settings.language, String::new(), "Any language");
            for (code, name) in languages::LANGUAGES {
                ui.selectable_value(&mut settings.language, code.to_string(), *name);
            }
        })
        .response
        .on_hover_text("Choosing the language you speak is quicker and more accurate");
}

fn translate_box(ui: &mut Ui, settings: &mut Settings) {
    let can = models::find(&settings.model).is_none_or(|m| m.translates);
    ui.add_enabled(
        can,
        egui::Checkbox::new(&mut settings.translate, "Translate into English"),
    )
    .on_disabled_hover_text("The chosen model cannot translate");
}

/// Edit > Dictation > Dictation Settings.
pub fn settings(app: &mut App, ctx: &egui::Context) {
    if !app.dictation.window {
        return;
    }
    let mut open = true;
    let mut ask = None;
    let mut look = false;
    let key = app.shortcut_text(super::CMD_DICTATE);
    let t = app.theme;
    let d = &mut app.dictation;
    let before = d.settings.clone();
    if crate::os_window::escaped(ctx, egui::Id::unique("dictation_settings")) {
        open = false;
    }
    egui::Window::new("Dictation Settings")
        .id(egui::Id::unique("dictation_settings"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(470.0)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .frame(egui::Frame::window(&ctx.global_style()).fill(t.dialog_bg))
        .show(ctx, |ui| {
            ui.visuals_mut().override_text_color = Some(t.text);
            ui.set_width(crate::narrow::width(ui.ctx(), 470.0));
            ui.label(RichText::new("Speech model").strong());
            ui.label(
                RichText::new(
                    "Speech is turned into text on this computer. Nothing you say is sent \
                     anywhere: only the model is downloaded, once.",
                )
                .small()
                .color(t.dim_text),
            );
            ui.add_space(4.0);
            ask = model_list(ui, &t, d);
            if let Some(e) = &d.error {
                ui.add(egui::Label::new(RichText::new(e).color(t.error)).wrap());
            }
            ui.separator();
            egui::Grid::new("dictation_grid")
                .num_columns(2)
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Language:");
                    language_box(ui, "dictation_language", &mut d.settings);
                    ui.end_row();

                    ui.label("Microphone:");
                    ui.horizontal(|ui| {
                        look = microphone_box(ui, d);
                    });
                    ui.end_row();

                    ui.label("Punctuation:");
                    crate::narrow::combo(
                        ui.ctx(),
                        egui::ComboBox::from_id_salt("dictation_punctuation"),
                    )
                    .selected_text(d.settings.punctuation.title())
                    .width(crate::narrow::field(ui.ctx(), 230.0))
                    .show_ui(ui, |ui| {
                        for p in Punctuation::ALL {
                            ui.selectable_value(&mut d.settings.punctuation, p, p.title());
                        }
                    });
                    ui.end_row();

                    ui.label("Write after a pause of:");
                    crate::theme::slider(
                        ui,
                        egui::Slider::new(&mut d.settings.pause, 0.3..=3.0)
                            .suffix(" s")
                            .fixed_decimals(1)
                            .step_by(0.1),
                    );
                    ui.end_row();

                    ui.label("Stop after silence of:");
                    crate::narrow::combo(ui.ctx(), egui::ComboBox::from_id_salt("dictation_stop"))
                        .selected_text(silence(d.settings.stop_after))
                        .width(crate::narrow::field(ui.ctx(), 230.0))
                        .show_ui(ui, |ui| {
                            for s in [15, 30, 60, 120, 300, 0] {
                                ui.selectable_value(&mut d.settings.stop_after, s, silence(s));
                            }
                        });
                    ui.end_row();

                    ui.label("Names and words:");
                    ui.add(
                        egui::TextEdit::multiline(&mut d.settings.words)
                            .hint_text("Names and rare words you use, with commas")
                            .desired_rows(2)
                            .desired_width(crate::narrow::field(ui.ctx(), 300.0)),
                    );
                    ui.end_row();

                    ui.label("");
                    translate_box(ui, &mut d.settings);
                    ui.end_row();
                });
            phrases(ui, &t, &d.settings);
            if let Some(key) = &key {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!("{key} starts and stops dictation."))
                        .small()
                        .color(t.dim_text),
                );
            }
        });
    d.window = open;
    if look {
        d.look_for_devices(ctx);
    }
    match ask {
        Some(Ask::Use(m)) => d.settings.model = m.id.into(),
        Some(Ask::Download(m)) => d.start_download(ctx, m),
        Some(Ask::Cancel) => d.download = None,
        Some(Ask::Delete(m)) => {
            // Windows does not delete a file that is open
            d.loaded.unload();
            d.error = m.delete(&super::models_dir()).err().map(|e| e.to_string());
            if d.settings.model == m.id {
                let left = MODELS.iter().find(|m| m.ready(&super::models_dir()));
                d.settings.model = left.map(|m| m.id.to_string()).unwrap_or_default();
            }
        }
        None => {}
    }
    if d.settings != before {
        d.save();
    }
}

fn silence(seconds: u32) -> String {
    match seconds {
        0 => crate::native_lang::ui("Never").into_owned(),
        60 => crate::native_lang::ui("1 minute").into_owned(),
        s if s >= 60 && s % 60 == 0 => crate::said!("{} minutes", s / 60),
        s => crate::said!("{s} seconds"),
    }
}

/// The microphones; true to look for them again.
fn microphone_box(ui: &mut Ui, d: &mut super::Dictation) -> bool {
    let devices = d.devices.as_deref().unwrap_or_default();
    let chosen = &mut d.settings.microphone;
    let name = match chosen.as_str() {
        "" => &crate::native_lang::ui("The system's microphone"),
        id => devices.iter().find(|m| m.id == id).map_or(id, |m| &m.name),
    };
    crate::narrow::combo(
        ui.ctx(),
        egui::ComboBox::from_id_salt("dictation_microphone"),
    )
    .selected_text(elide(name, 34))
    .width(crate::narrow::field(ui.ctx(), 230.0))
    .show_ui(ui, |ui| {
        ui.selectable_value(chosen, String::new(), "The system's microphone");
        for m in devices {
            ui.selectable_value(chosen, m.id.clone(), &m.name);
        }
        if d.looking.is_some() {
            ui.weak("Looking for microphones…");
        }
    });
    ui.small_button("⟳")
        .on_hover_text("Look for microphones again")
        .clicked()
}

/// What can be said in the chosen language.
fn phrases(ui: &mut Ui, t: &Theme, settings: &Settings) {
    let language = match settings.language.as_str() {
        _ if settings.translate => "en",
        "" => "en",
        l => l,
    };
    let list: Vec<_> = spoken::phrases(language).collect();
    let title = format!("What you can say ({})", languages::name(language));
    ui.collapsing(title, |ui| {
        if list.is_empty() {
            ui.label("Signs and commands cannot be spoken in this language yet. The model writes the punctuation.");
            return;
        }
        egui::ScrollArea::vertical()
            .max_height(130.0)
            .show(ui, |ui| {
                egui::Grid::new("dictation_phrases")
                    .num_columns(4)
                    .spacing([16.0, 2.0])
                    .show(ui, |ui| {
                        for pair in list.chunks(2) {
                            for (said, written) in pair {
                                ui.label(*said);
                                let written = match written.trim_start_matches('.') {
                                    "\n" => "a new line",
                                    "\n\n" => "a new paragraph",
                                    _ => written.trim(),
                                };
                                ui.label(RichText::new(written).color(t.dim_text));
                            }
                            ui.end_row();
                        }
                    });
                let (undo, stop) = spoken::commands(language);
                ui.label(format!("Take back what was written last: {}", undo.join(", ")));
                ui.label(crate::said!("End dictation: {}", stop.join(", ")));
            });
    });
}

/// The Transcribe Audio File window, once a file was picked.
pub fn transcribe(app: &mut App, ctx: &egui::Context) {
    let Some(job) = &app.dictation.transcribe else {
        return;
    };
    let name = job.path.file_name().unwrap_or_default();
    let name = elide(&name.to_string_lossy(), 60);
    let mut open = true;
    let mut start = false;
    let mut cancel = false;
    let mut settings = false;
    let t = app.theme;
    let model = app.dictation.model();
    let d = &mut app.dictation;
    let before = d.settings.clone();
    if crate::os_window::escaped(ctx, egui::Id::unique("dictation_transcribe")) {
        open = false;
    }
    egui::Window::new("Transcribe Audio File")
        .id(egui::Id::unique("dictation_transcribe"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .frame(egui::Frame::window(&ctx.global_style()).fill(t.dialog_bg))
        .show(ctx, |ui| {
            ui.visuals_mut().override_text_color = Some(t.text);
            egui::Grid::new("dictation_transcribe_grid")
                .num_columns(2)
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    ui.label("File:");
                    ui.label(&name);
                    ui.end_row();

                    ui.label("Speech model:");
                    ui.horizontal(|ui| {
                        ui.label(model.map_or("None yet", |m| m.title));
                        let text = if model.is_some() {
                            "Change..."
                        } else {
                            "Choose..."
                        };
                        settings = ui.button(text).clicked();
                    });
                    ui.end_row();

                    ui.label("Language:");
                    language_box(ui, "dictation_file_language", &mut d.settings);
                    ui.end_row();

                    ui.label("Write as:");
                    crate::narrow::combo(
                        ui.ctx(),
                        egui::ComboBox::from_id_salt("dictation_format"),
                    )
                    .selected_text(d.settings.format.title())
                    .width(crate::narrow::field(ui.ctx(), 230.0))
                    .show_ui(ui, |ui| {
                        for f in Format::ALL {
                            ui.selectable_value(&mut d.settings.format, f, f.title());
                        }
                    });
                    ui.end_row();

                    ui.label("");
                    translate_box(ui, &mut d.settings);
                    ui.end_row();
                });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                start = ui
                    .add_enabled(model.is_some(), egui::Button::new("Transcribe"))
                    .clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
    if d.settings != before {
        d.save();
    }
    if settings {
        super::open_settings(app, ctx);
    }
    if start {
        super::transcribe(app, ctx);
    } else if cancel || !open {
        app.dictation.transcribe = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_names_are_cut() {
        assert_eq!(elide("short.mp3", 20), "short.mp3");
        assert_eq!(elide("a very long name.mp3", 11), "a ver…e.mp3");
    }

    #[test]
    fn sizes_and_times() {
        assert_eq!(megabytes(43_328_456), "43 MB");
        assert_eq!(megabytes(1_087_243_324), "1.1 GB");
        assert_eq!(silence(0), "Never");
        assert_eq!(silence(30), "30 seconds");
        assert_eq!(silence(60), "1 minute");
        assert_eq!(silence(300), "5 minutes");
    }
}
