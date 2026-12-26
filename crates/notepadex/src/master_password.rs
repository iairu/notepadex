//! Beyond Notepad++: the master password (Preferences > Backup > Master
//! Password...).
//!
//! It encrypts what NotepadEX keeps for itself (unsaved text, passwords, API
//! keys...) where the system has no credential store, and in a settings
//! folder that goes from computer to computer. [`crate::vault`] has the keys;
//! here are the windows: the one before the main window, which asks for the
//! password at each start, and the one that sets, changes and removes it.
//!
//! Who does not enter it can go on without: the last session stays closed,
//! and unsaved text is not stored in that run. Desktop only.

use crate::app::App;
use crate::encryption::wipe;
use crate::platform::Launch;
use crate::vault::{self, Master};
use eframe::egui;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};

pub const CMD_MASTER_PASSWORD: i32 = 905_510;
pub const PALETTE_ENTRY: &str = "Password Protection: Master Password";
/// The button on Preferences > Backup.
pub const BUTTON: &str = "IDC_MASTERPASSWORD_BUTTON";

const TITLE: &str = "Master Password";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Set,
    Unlock,
    Change,
    Remove,
    Forgotten,
}

/// What the user did in the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Done {
    /// The work of a page has succeeded.
    Page(Page),
    /// Without the password, or no change.
    Later,
    Quit,
}

struct Form {
    page: Page,
    current: String,
    new: String,
    again: String,
    error: Option<String>,
    /// Scrypt takes a second or more.
    work: Option<Receiver<Result<(), String>>>,
    /// The window before the main one.
    at_start: bool,
    focus: bool,
    /// When NotepadEX locks, on the pages that set or change the password.
    lock: Option<crate::away::Settings>,
}

impl Drop for Form {
    fn drop(&mut self) {
        self.wipe();
    }
}

impl Form {
    fn new(page: Page, at_start: bool) -> Form {
        Form {
            page,
            current: String::new(),
            new: String::new(),
            again: String::new(),
            error: None,
            work: None,
            at_start,
            focus: true,
            lock: None,
        }
    }

    /// The page for what there is now.
    fn now(at_start: bool) -> Form {
        let page = match vault::master() {
            Master::NotSet => Page::Set,
            Master::Open => Page::Change,
            Master::Locked | Master::Damaged => Page::Unlock,
        };
        let mut form = Form::new(page, at_start);
        if vault::master() == Master::Damaged {
            form.error = Some("The file with the keys is damaged, and so is its copy.".into());
        }
        form
    }

    fn wipe(&mut self) {
        for s in [&mut self.current, &mut self.new, &mut self.again] {
            wipe(s);
        }
    }

    fn go(&mut self, page: Page) {
        self.wipe();
        self.page = page;
        self.error = None;
        self.focus = true;
    }

    /// What is wrong with the fields.
    fn mistake(&self) -> Option<&'static str> {
        let new = matches!(self.page, Page::Set | Page::Change);
        let current = matches!(self.page, Page::Unlock | Page::Change | Page::Remove);
        if current && self.current.is_empty() {
            Some("Enter the password.")
        } else if new && self.new.is_empty() {
            Some("The password cannot be empty.")
        } else if new && self.new != self.again {
            Some("The passwords do not match.")
        } else {
            None
        }
    }

    fn start(&mut self, ctx: &egui::Context) {
        self.error = self.mistake().map(Into::into);
        if self.error.is_some() || self.work.is_some() {
            return;
        }
        let (page, ctx) = (self.page, ctx.clone());
        let (mut current, mut new) = (self.current.clone(), self.new.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        let work = move || {
            let result = match page {
                Page::Set => vault::set_master(&new),
                Page::Unlock => vault::unlock(&current),
                Page::Change => vault::change_master(&current, &new),
                Page::Remove => vault::remove_master(&current),
                Page::Forgotten => vault::forget_master(),
            };
            wipe(&mut current);
            wipe(&mut new);
            if result.is_ok() {
                after(page);
            }
            let _ = tx.send(result);
            ctx.request_repaint();
        };
        let started = std::thread::Builder::new()
            .name("master password".into())
            .spawn(work);
        match started {
            Ok(_) => self.work = Some(rx),
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    /// Whether the work has ended well.
    fn finished(&mut self) -> bool {
        let Some(work) = &self.work else { return false };
        let result = match work.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err("It did not work.".into()),
        };
        self.work = None;
        self.focus = true;
        if let Err(e) = &result {
            self.error = Some(e.clone());
            wipe(&mut self.current);
        }
        result.is_ok()
    }

    fn text(&self) -> &'static str {
        match self.page {
            Page::Set => {
                "NotepadEX asks for this password each time it starts, and encrypts what it keeps \
                 for you: unsaved text, documents closed without saving, API keys and other saved \
                 passwords. This also works without a system keyring and in a portable settings \
                 folder.\n\nIf you forget the password, nobody can open what is encrypted with it."
            }
            Page::Unlock if self.at_start => {
                "Enter your master password to open your last session and your saved passwords."
            }
            Page::Unlock => {
                "Unsaved text and saved passwords are encrypted. Until you enter the master \
                 password, NotepadEX cannot store them."
            }
            Page::Change => {
                "A master password is set. You can change it here. Copies of the settings folder \
                 made before still open with the old one."
            }
            Page::Remove => {
                "NotepadEX will no longer ask for a password. The keys go to the system's keyring. \
                 Without one, and in a portable settings folder, new unsaved text is stored \
                 unencrypted."
            }
            Page::Forgotten => {
                "NotepadEX cannot recover the password. You can start over without it: unsaved text, \
                 documents closed without saving and saved passwords that are encrypted with it \
                 cannot be opened any more. Your own files are not affected."
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui) -> Option<Done> {
        if self.finished() {
            return Some(Done::Page(self.page));
        }
        ui.heading(match self.page {
            Page::Remove => "Remove Master Password",
            Page::Forgotten => "Forgot the Master Password",
            _ => TITLE,
        });
        ui.add_space(8.0);
        ui.add(egui::Label::new(self.text()).wrap());
        ui.add_space(10.0);
        let busy = self.work.is_some();
        let mut go = false;
        ui.add_enabled_ui(!busy, |ui| self.fields(ui, &mut go));
        ui.add_space(4.0);
        if busy {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("This takes a few seconds...");
            });
        } else if let Some(e) = &self.error {
            let colour = ui.visuals().error_fg_color;
            ui.add(egui::Label::new(egui::RichText::new(e).color(colour)).wrap());
        } else {
            // the window keeps its height
            ui.label("");
        }
        ui.add_space(8.0);
        let done = ui.add_enabled_ui(!busy, |ui| self.buttons(ui, &mut go));
        if go {
            self.start(ui.ctx());
        }
        done.inner
    }

    fn fields(&mut self, ui: &mut egui::Ui, go: &mut bool) {
        let page = self.page;
        let focus = std::mem::take(&mut self.focus);
        let new = matches!(page, Page::Set | Page::Change);
        let mut rows: Vec<(&str, &mut String)> = Vec::new();
        if matches!(page, Page::Unlock | Page::Change | Page::Remove) {
            let label = match page {
                Page::Change => "Current password",
                _ => "Password",
            };
            rows.push((label, &mut self.current));
        }
        if new {
            rows.push(("New password", &mut self.new));
            rows.push(("Repeat it", &mut self.again));
        }
        egui::Grid::new("nex_master_password")
            .num_columns(2)
            .spacing([10.0, 6.0])
            .show(ui, |ui| {
                for (i, (label, value)) in rows.into_iter().enumerate() {
                    let label = ui.label(label);
                    let field = egui::TextEdit::singleline(value)
                        .password(true)
                        .desired_width(crate::narrow::field(ui.ctx(), 260.0));
                    let field = ui.add(field).labelled_by(label.id);
                    if focus && i == 0 {
                        field.request_focus();
                    }
                    if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        *go = true;
                    }
                    ui.end_row();
                }
            });
        if new {
            ui.add_space(4.0);
            ui.weak("Several words are easier to remember than symbols, and as safe.");
            if let Some(lock) = &mut self.lock {
                ui.add_space(8.0);
                lock.ui(ui);
                ui.add_space(4.0);
            }
        }
        if page == Page::Unlock && ui.link("Forgot the password?").clicked() {
            self.go(Page::Forgotten);
        }
        if page == Page::Change && ui.link("Remove the master password").clicked() {
            self.go(Page::Remove);
        }
    }

    fn buttons(&mut self, ui: &mut egui::Ui, go: &mut bool) -> Option<Done> {
        let mut done = None;
        let back = match self.page {
            Page::Forgotten => Some(Page::Unlock),
            Page::Remove => Some(Page::Change),
            _ => None,
        };
        let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
        ui.horizontal(|ui| {
            let does = match self.page {
                Page::Set => "Set Password",
                Page::Unlock => "Unlock",
                Page::Change => "Change Password",
                Page::Remove => "Remove Password",
                Page::Forgotten => "Start Over Without It",
            };
            *go |= ui.button(does).clicked();
            if let Some(page) = back {
                if ui.button("Back").clicked() || escape {
                    self.go(page);
                }
            } else if self.at_start {
                let later = ui.button("Continue Without It").on_hover_text(
                    "The last session stays closed until you enter the password at a later start. \
                     Unsaved text is not stored meanwhile.",
                );
                if later.clicked() {
                    done = Some(Done::Later);
                }
                if ui.button("Quit").clicked() || escape {
                    done = Some(Done::Quit);
                }
            } else if ui.button("Cancel").clicked() || escape {
                done = Some(Done::Later);
            }
        });
        done
    }
}

/// What else the work of a page needs, still on its thread.
fn after(page: Page) {
    match page {
        // what is stored readable is encrypted now
        Page::Set | Page::Unlock => {
            crate::agent::secrets::master_opened();
            crate::passwords::seal_all();
            crate::collab::channels::seal_stored();
            if let Some(store) = nex_session::store::Store::open_default() {
                store.seal_closed();
            }
        }
        Page::Forgotten => crate::collab::channels::set_aside_forgotten(),
        Page::Change | Page::Remove => {}
    }
}

// ----- before the main window -----------------------------------------------

struct Before {
    form: Form,
    done: Arc<Mutex<Option<Done>>>,
    shown: bool,
    /// The settings, until the first frame makes the look of them.
    stored: Option<crate::config::Values>,
    /// What Windows shows where nothing was drawn yet.
    #[cfg(windows)]
    ground: Option<crate::os_window::Ground>,
}

impl eframe::App for Before {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        if let Some(stored) = self.stored.take() {
            let (theme, _) = crate::boot::look(raw_input.system_theme, &stored);
            theme.apply(ctx);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        #[cfg(windows)]
        if !self.shown {
            self.ground = crate::os_window::Ground::new(_frame, ui.visuals().panel_fill);
        } else {
            // (the first picture is there)
            self.ground = None;
        }
        // the window works: someone who waits here is not a failed start
        if !std::mem::replace(&mut self.shown, true) {
            crate::safe_start::over();
        }
        let mut done = None;
        egui::CentralPanel::default()
            .frame(egui::Frame::central_panel(ui.style()).inner_margin(20.0))
            .show(ui, |ui| {
                done = self.form.ui(ui);
            });
        if done.is_some() {
            *self.done.lock().unwrap_or_else(|e| e.into_inner()) = done;
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

/// Asks for the master password, when there is one that no other window has
/// handed on. False when NotepadEX is to end.
pub fn at_start(
    launch: &mut Launch,
    stored: &crate::config::Values,
    graphics: Option<&str>,
) -> bool {
    if !vault::locked() {
        return true;
    }
    // nobody could answer, or the window may be what failed
    let silent =
        crate::safe_start::scripted() || crate::safe_start::on() || launch.cmdline.quick_print;
    let done = if silent {
        Some(Done::Later)
    } else {
        ask(stored, graphics)
    };
    match done {
        Some(Done::Page(_)) => {}
        // nothing unsaved may be stored, and the stored sessions stay
        Some(Done::Later) => launch.no_session = true,
        Some(Done::Quit) | None => return false,
    }
    if !silent {
        crate::safe_start::begin_again(launch);
    }
    true
}

fn ask(stored: &crate::config::Values, graphics: Option<&str>) -> Option<Done> {
    let done = Arc::new(Mutex::new(None));
    let answer = done.clone();
    let icon = crate::app::load_icon(include_bytes!("../../../docs/brand/logo/notepadex.ico"), 64);
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("NotepadEX")
        .with_app_id("notepadex")
        .with_resizable(false)
        .with_maximize_button(false)
        .with_inner_size([470.0, 262.0]);
    if let Some(icon) = icon {
        viewport = viewport.with_icon(Arc::new(egui::IconData {
            width: icon.width(),
            height: icon.height(),
            rgba: icon.into_raw(),
        }));
    }
    let options = eframe::NativeOptions {
        viewport,
        centered: true,
        dithering: crate::repaint::DITHERING,
        system_font_fallback: false,
        ..Default::default()
    };
    let stored = stored.clone();
    let result = crate::graphics::run(
        options,
        graphics,
        Box::new(move |cc| {
            crate::found_fonts::install(&cc.egui_ctx);
            Ok(Box::new(Before {
                form: Form::now(true),
                done,
                shown: false,
                stored: Some(stored),
                #[cfg(windows)]
                ground: None,
            }))
        }),
    );
    result.ok()?;
    let done = *answer.lock().unwrap_or_else(|e| e.into_inner());
    done
}

// ----- in the main window ---------------------------------------------------

#[derive(Default)]
pub struct State {
    form: Option<Form>,
    /// The question of [`vault::missed`] was answered with no.
    refused: bool,
}

impl State {
    pub fn open(&mut self) {
        self.form = Some(Form::now(false));
    }

    /// The window is open.
    #[cfg(test)]
    pub fn is_open(&self) -> bool {
        self.form.is_some()
    }
}

/// Every frame: the window, when it is open.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let state = &mut app.master_password;
    // another window has set a master password. In a run that went on
    // without it nothing is stored, and nobody is asked again
    if state.form.is_none() && !state.refused && app.session.persist && vault::missed() {
        state.form = Some(Form::now(false));
    }
    let Some(form) = &mut state.form else { return };
    let when = app.away.settings().clone();
    form.lock = Some(when.clone());
    let mut done = None;
    egui::Modal::new(egui::Id::unique("nex_master_password")).show(ctx, |ui| {
        ui.set_width(crate::narrow::width(ui.ctx(), 430.0));
        done = form.ui(ui);
    });
    if let Some(s) = form.lock.take().filter(|s| *s != when) {
        app.away.change(s);
    }
    let Some(done) = done else { return };
    state.form = None;
    let page = match done {
        Done::Page(page) => page,
        Done::Later | Done::Quit => {
            state.refused = vault::missed();
            app.away.wanted = false;
            return;
        }
    };
    state.refused = false;
    // unsaved text is stored anew, with or without the key
    crate::session::store_anew(app);
    let without_session = !app.session.persist;
    app.notify(
        ctx,
        match page {
            Page::Set => "The master password is set: NotepadEX asks for it at each start",
            Page::Change => "The master password is changed",
            Page::Remove => "The master password is removed",
            Page::Forgotten => "NotepadEX goes on without a master password",
            Page::Unlock if without_session => {
                "Unlocked. Start NotepadEX again to open your last session"
            }
            Page::Unlock => "Unlocked",
        },
    );
    // File > Lock NotepadEX asked for it
    if std::mem::take(&mut app.away.wanted) {
        crate::away::run(app, ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mistakes_are_told() {
        let mut form = Form::new(Page::Set, false);
        assert!(form.mistake().unwrap().contains("empty"));
        form.new = "one".into();
        assert!(form.mistake().unwrap().contains("match"));
        form.again = "one".into();
        assert_eq!(form.mistake(), None);
        form.page = Page::Change;
        assert!(form.mistake().unwrap().contains("Enter"));
        form.go(Page::Forgotten);
        assert!(form.new.is_empty());
        assert_eq!(form.mistake(), None);
    }
}
