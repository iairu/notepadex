//! End-to-end encryption in the Cloud Sync window: turning it on and off,
//! the password, and what it is doing. The engine does the work
//! (`nex-sync`'s `engine/encryption.rs`).

use super::icons::{self, Icon};
use super::Cloud;
use crate::encryption::wipe;
use nex_sync::host::{Command, Password};
use nex_sync::{Encryption, HeldFile, Provider, Status, Wrong, MIN_PASSWORD_CHARS};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Form {
    TurnOn,
    ChangePassword,
    TurnOff,
}

/// What is typed in the window.
#[derive(Default)]
pub(super) struct Ui {
    form: Option<Form>,
    password: String,
    confirm: String,
    /// "I have saved the password".
    saved: bool,
    /// The engine has not answered yet.
    busy: bool,
    error: Option<String>,
}

impl Ui {
    fn open(&mut self, form: Option<Form>) {
        self.clear();
        self.form = form;
    }

    fn clear(&mut self) {
        wipe(&mut self.password);
        wipe(&mut self.confirm);
        *self = Ui::default();
    }

    /// The answer of the engine.
    pub fn answered(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => self.clear(),
            Err(e) => {
                self.busy = false;
                self.error = Some(e);
            }
        }
    }
}

/// What to tell the user when the encryption went from one state to
/// another.
pub(super) fn news(before: Encryption, now: Encryption) -> Option<&'static str> {
    use Encryption::*;
    match (before, now) {
        (Locked, Locked) | (KeyGone { .. }, KeyGone { .. }) => None,
        (_, Locked) => {
            Some("Cloud sync is encrypted and waits for its password: Settings > Cloud Sync...")
        }
        (_, KeyGone { .. }) => Some(
            "Cloud sync has stopped: the encryption key is gone from the cloud. See Settings > \
             Cloud Sync...",
        ),
        (TurningOn(_), On) => Some("Everything in the cloud is encrypted now"),
        (TurningOff(_), Off) => Some("The files in the cloud are no longer encrypted"),
        _ => None,
    }
}

/// The same for files that the cloud leaves out or has old versions of.
pub(super) fn old_files_news(before: &Status, now: &Status) -> Option<String> {
    if now.held.iter().all(|h| before.held.contains(h)) {
        let news = now.record_behind && !before.record_behind;
        return news.then(|| {
            "The cloud gives out old data about your changes. See Settings > Cloud Sync...".into()
        });
    }
    let files = match &now.held[..] {
        [one] => format!(
            "The cloud does not have the newest version of \"{}\"",
            one.name
        ),
        many => format!(
            "The cloud does not have the newest versions of {} files",
            many.len()
        ),
    };
    Some(format!(
        "{files}. Nothing was changed here: see Settings > Cloud Sync..."
    ))
}

/// Seconds to the next round while encryption keeps documents from being
/// synced.
pub(super) fn pause(state: Encryption) -> Option<f64> {
    match state {
        Encryption::Off | Encryption::On => None,
        Encryption::TurningOn(_) | Encryption::TurningOff(_) => Some(1.0),
        Encryption::Locked | Encryption::KeyGone { .. } => Some(super::POLL),
    }
}

/// How syncing goes, for the top of the window; `None` when encryption does
/// not hold it up.
pub(super) fn status_line(state: Encryption) -> Option<(Icon, String)> {
    let files = |n: usize| match n {
        1 => "1 file".to_owned(),
        n => crate::said!("{n} files"),
    };
    Some(match state {
        Encryption::Off | Encryption::On => return None,
        Encryption::Locked => (
            Icon::Lock,
            "Nothing is synced until you enter the encryption password. See below.".into(),
        ),
        Encryption::TurningOn(n) => (
            Icon::Sync,
            format!(
                "Encrypting what is in the cloud, {} to go. Syncing goes on afterwards.",
                files(n)
            ),
        ),
        Encryption::TurningOff(n) => (
            Icon::Sync,
            format!(
                "Decrypting what is in the cloud, {} to go. Syncing goes on afterwards.",
                files(n)
            ),
        ),
        Encryption::KeyGone { .. } => (
            Icon::Warning,
            "Nothing is synced: the encryption key is gone from the cloud. See below.".into(),
        ),
    })
}

/// What stays readable at the service after its files were deleted.
fn leftovers(provider: Provider) -> &'static str {
    match provider {
        Provider::Dropbox => {
            " Dropbox keeps deleted files for some time: remove them for good under Deleted \
             files on its website."
        }
        Provider::OneDrive => {
            " OneDrive keeps deleted files in its recycle bin: empty it on its website."
        }
        Provider::GoogleDrive => "",
    }
}

/// The End-to-End Encryption part of the window.
pub(super) fn ui(ui: &mut egui::Ui, cloud: &mut Cloud) {
    let state = cloud.status.encryption;
    let unencrypted = cloud.status.unencrypted;
    let provider = cloud.provider;
    let on = state == Encryption::On;
    let form = &mut cloud.encryption;
    let mut command = None;

    icons::head(ui, Icon::Lock, "End-to-End Encryption", |ui| {
        if form.form.is_some() {
            return;
        }
        match state {
            Encryption::Off => {
                if ui.button("Turn On...").clicked() {
                    form.open(Some(Form::TurnOn));
                }
            }
            Encryption::On => {
                if ui.button("Turn Off...").clicked() {
                    form.open(Some(Form::TurnOff));
                }
                if ui.button("Change Password...").clicked() {
                    form.open(Some(Form::ChangePassword));
                }
            }
            _ => {}
        }
    });

    match state {
        Encryption::Off if form.form.is_none() => {
            ui.label(format!(
                "Off: {provider} can read your files. Turned on, they are encrypted on this \
                 device with a password that only you know."
            ));
        }
        Encryption::On if form.form.is_none() => {
            let fine = icons::fine(ui);
            icons::line(
                ui,
                Icon::Check,
                fine,
                format!("On: {provider} cannot read your files or their names."),
            );
        }
        Encryption::TurningOn(_) | Encryption::TurningOff(_) => {
            ui.label("You can go on working, and close NotepadEX: it continues at the next start.");
        }
        Encryption::Locked => {
            ui.label(format!(
                "The files in {provider} are encrypted. Enter the password you chose when you \
                 turned encryption on:"
            ));
            if password(ui, "Password", &mut form.password) | buttons(ui, form, "Unlock", false) {
                command = Some(Command::Unlock {
                    password: Password(form.password.clone()),
                });
            }
            ui.label(
                "Forgot it? On a device that still syncs, Change Password sets a new one \
                 without the old one.",
            );
        }
        Encryption::KeyGone { files_left } => {
            ui.label(
                "Encryption was turned off on another device, or the key was deleted from the \
                 cloud. If you did not do either, do not sync without encryption: someone may \
                 want to read your files.",
            );
            ui.horizontal(|ui| {
                if files_left
                    && ui
                        .add(icons::button(Icon::Lock, "Put the Key Back"))
                        .on_hover_text("There are still encrypted files in the cloud")
                        .clicked()
                {
                    command = Some(Command::RestoreKey);
                }
                if ui.button("Sync Without Encryption").clicked() {
                    command = Some(Command::StopEncryption);
                }
            });
        }
        _ => {}
    }

    match form.form {
        Some(Form::TurnOn) if state == Encryption::Off => {
            ui.label(format!(
                "Documents, sessions, settings and synced folders are encrypted on this device \
                 before they are sent, names included. {provider} still sees how many files \
                 there are, how large they are and when they change."
            ));
            let warn = ui.visuals().warn_fg_color;
            icons::line(
                ui,
                Icon::Warning,
                warn,
                egui::RichText::new(
                    "If you lose the password, and have no device left that syncs, you lose \
                     everything in the cloud. Nobody can reset the password. Files on your \
                     devices stay as they are.",
                )
                .strong(),
            );
            icons::line(
                ui,
                Icon::Warning,
                warn,
                "Update NotepadEX on all your devices first. Older versions cannot read \
                 encrypted files: they close synced tabs without unsaved text and stop syncing \
                 folders, whose files stay.",
            );
            ui.label(format!(
                "The readable files are deleted from {provider} once all of them are \
                 encrypted.{}",
                leftovers(provider)
            ));
            ui.add_space(4.0);
            let enter = two_passwords(ui, form);
            ui.checkbox(&mut form.saved, "I have saved the password in a safe place");
            if (buttons(ui, form, "Turn On", true) | enter) && form.saved && fits(form) {
                command = Some(Command::Encrypt {
                    password: Password(form.password.clone()),
                });
            }
        }
        Some(Form::ChangePassword) if on => {
            ui.label(
                "The new password is for devices that you unlock from now on. Devices that sync \
                 already are not asked again.",
            );
            let enter = two_passwords(ui, form);
            if (buttons(ui, form, "Change Password", true) | enter) && fits(form) {
                command = Some(Command::ChangePassword {
                    password: Password(form.password.clone()),
                });
            }
        }
        Some(Form::TurnOff) if on => {
            ui.label(format!(
                "Everything in the cloud is decrypted, and {provider} can read it again. Your \
                 other devices ask before they sync without encryption."
            ));
            if buttons(ui, form, "Turn Off", true) {
                command = Some(Command::Decrypt);
            }
        }
        // The encryption changed while the form was open.
        Some(_) => form.open(None),
        None => {}
    }
    if let Some(e) = &form.error {
        let red = ui.visuals().error_fg_color;
        icons::line(ui, Icon::Warning, red, egui::RichText::new(e).color(red));
    }

    if on && unencrypted > 0 {
        let warn = ui.visuals().warn_fg_color;
        let files = match unencrypted {
            1 => "1 file".to_owned(),
            n => crate::said!("{n} files"),
        };
        icons::line(
            ui,
            Icon::Warning,
            warn,
            format!(
                "{files} in {provider} can still be read: a device with an older version of \
                 NotepadEX puts them there. Update that device, then encrypt them."
            ),
        );
        if ui
            .add(icons::button(Icon::Lock, "Encrypt Them"))
            .on_hover_text(
                "What differs from the encrypted files opens as documents of its own or, in \
                 synced folders, becomes conflicted copies.",
            )
            .clicked()
        {
            command = Some(Command::EncryptRest);
        }
    }

    if on {
        if let Some(picked) = old_files_ui(ui, &cloud.status, provider) {
            command = Some(picked);
        }
    }

    if let Some(command) = command {
        let answered = !matches!(
            command,
            Command::StopEncryption
                | Command::EncryptRest
                | Command::KeepHeld
                | Command::AcceptHeld
        );
        let form = &mut cloud.encryption;
        form.error = None;
        form.busy = answered;
        cloud.send(command);
        cloud.next_sync = 0.0;
    }
}

/// Files that are missing in the cloud, or old there, and what to do about
/// them.
fn old_files_ui(ui: &mut egui::Ui, status: &Status, provider: Provider) -> Option<Command> {
    /// More are only counted.
    const SHOWN: usize = 8;
    let warn = ui.visuals().warn_fg_color;
    if status.record_behind {
        icons::line(
            ui,
            Icon::Warning,
            warn,
            format!(
                "{provider} keeps returning an old list of the changes your devices made. \
                 NotepadEX goes by what this device remembers. If this does not stop, \
                 {provider} or someone with access to your account may be holding files back."
            ),
        );
    }
    let held = &status.held;
    if held.is_empty() {
        return None;
    }
    let files = match held.len() {
        1 => "1 file".to_owned(),
        n => crate::said!("{n} files"),
    };
    icons::line(
        ui,
        Icon::Warning,
        warn,
        egui::RichText::new(format!(
            "{provider} does not have the newest version of {files}. Nothing was changed on \
             this device."
        ))
        .strong(),
    );
    let what = |file: &HeldFile| match file.wrong {
        Wrong::Missing => "missing",
        Wrong::Old => "an old version",
        Wrong::Back => "deleted, but back again",
    };
    for file in held.iter().take(SHOWN) {
        ui.add(egui::Label::new(format!("    \u{2022} {}: {}", file.name, what(file))).truncate());
    }
    if held.len() > SHOWN {
        ui.label(crate::said!("    and {} more", held.len() - SHOWN));
    }
    ui.label(format!(
        "None of your devices recorded such a change. You may have restored or deleted files on \
         the website of {provider}, or a device has a version of NotepadEX that does not record \
         its changes yet. If neither is so, someone may have tampered with your files there."
    ));
    let mut command = None;
    ui.horizontal(|ui| {
        let here = held.iter().filter(|f| f.here).count();
        let keep = icons::button(Icon::Sync, "Keep This Device's Files");
        if ui
            .add_enabled(here > 0, keep)
            .on_hover_text(
                "Sends the versions of this device to the cloud, and deletes there again what \
                 was deleted.",
            )
            .on_disabled_hover_text(
                "This device does not have these files. Look on your other devices.",
            )
            .clicked()
        {
            command = Some(Command::KeepHeld);
        }
        if ui
            .button("Use What Is in the Cloud")
            .on_hover_text(
                "Files that are missing in the cloud are closed or deleted on your devices too, \
                 and old versions replace the newer ones. Older Versions of a synced folder \
                 still has them.",
            )
            .clicked()
        {
            command = Some(Command::AcceptHeld);
        }
    });
    let elsewhere = held.iter().filter(|f| !f.here).count();
    if elsewhere > 0 && elsewhere < held.len() {
        ui.label(match elsewhere {
            1 => "One of them is not on this device: another one may have it.".to_owned(),
            n => format!("{n} of them are not on this device: another one may have them."),
        });
    }
    command
}

/// A password field; true when Enter was pressed in it.
fn password(ui: &mut egui::Ui, label: &str, value: &mut String) -> bool {
    ui.horizontal(|ui| {
        let label = ui.add_sized([110.0, 20.0], egui::Label::new(label));
        let r = ui
            .add(
                egui::TextEdit::singleline(value)
                    .password(true)
                    .desired_width(crate::narrow::field(ui.ctx(), 240.0)),
            )
            .labelled_by(label.id);
        r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !value.is_empty()
    })
    .inner
}

fn two_passwords(ui: &mut egui::Ui, form: &mut Ui) -> bool {
    password(ui, "Password", &mut form.password);
    password(ui, "Repeat password", &mut form.confirm)
}

/// The new password can be taken; otherwise the form says why not.
fn fits(form: &mut Ui) -> bool {
    let error = if form.password.chars().count() < MIN_PASSWORD_CHARS {
        format!(
            "The password needs at least {MIN_PASSWORD_CHARS} characters. A few random words \
             make a good one."
        )
    } else if form.password != form.confirm {
        "The passwords do not match.".into()
    } else {
        return true;
    };
    form.error = Some(error);
    false
}

/// The buttons that end a form; true when it was accepted.
fn buttons(ui: &mut egui::Ui, form: &mut Ui, accept: &str, cancel: bool) -> bool {
    let mut accepted = false;
    ui.horizontal(|ui| {
        let ready = !form.busy
            && match form.form {
                Some(Form::TurnOn) => form.saved && !form.password.is_empty(),
                Some(Form::TurnOff) => true,
                Some(Form::ChangePassword) | None => !form.password.is_empty(),
            };
        accepted = ui.add_enabled(ready, egui::Button::new(accept)).clicked();
        if cancel
            && ui
                .add_enabled(!form.busy, egui::Button::new("Cancel"))
                .clicked()
        {
            form.open(None);
        }
        if form.busy {
            ui.spinner();
        }
    });
    accepted
}
