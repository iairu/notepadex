//! Notifications of the system, with buttons: toasts on Windows, and what
//! the desktop shows on Linux (`org.freedesktop.Notifications`). Elsewhere
//! there are none: [`Answer::Missed`] comes back at once, and whoever asked
//! shows it in the window.
//!
//! [`show`] returns at once. What the user does with a notification is
//! picked up with [`answers`], which a repaint is asked for.

use std::sync::{Mutex, MutexGuard};

#[cfg_attr(not(any(windows, target_os = "linux", test)), allow(dead_code))]
pub struct Notice {
    pub id: u64,
    pub title: String,
    pub text: String,
    /// The buttons: what [`Answer::Button`] says, and what is on them.
    pub buttons: Vec<(&'static str, String)>,
}

#[cfg_attr(not(any(windows, target_os = "linux", test)), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// The notification itself was clicked.
    Open,
    Button(String),
    /// The user closed it.
    Closed,
    /// It went away by itself, or could not be shown.
    Missed,
}

static ANSWERS: Mutex<Vec<(u64, Answer)>> = Mutex::new(Vec::new());

fn queue() -> MutexGuard<'static, Vec<(u64, Answer)>> {
    ANSWERS.lock().unwrap_or_else(|e| e.into_inner())
}

/// What was done with the notifications since the last call.
pub fn answers() -> Vec<(u64, Answer)> {
    std::mem::take(&mut *queue())
}

pub fn answer(ctx: &egui::Context, id: u64, answer: Answer) {
    queue().push((id, answer));
    ctx.request_repaint();
}

#[cfg(any(windows, target_os = "linux"))]
enum Task {
    Show(Notice),
    Hide(u64),
}

/// Hands `task` to the thread that talks to the system, which may take its
/// time.
#[cfg(any(windows, target_os = "linux"))]
fn send(ctx: &egui::Context, task: Task) {
    use std::sync::mpsc::Sender;
    static THREAD: Mutex<Option<Sender<Task>>> = Mutex::new(None);
    let mut thread = THREAD.lock().unwrap_or_else(|e| e.into_inner());
    let sender = thread.get_or_insert_with(|| {
        let (tx, rx) = std::sync::mpsc::channel::<Task>();
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new()
            .name("notifications".into())
            .spawn(move || {
                let mut system = None;
                for task in rx {
                    if system.is_none() {
                        system = system::System::new(&ctx);
                    }
                    match task {
                        Task::Show(n) => {
                            if !system.as_mut().is_some_and(|s| s.show(&n)) {
                                answer(&ctx, n.id, Answer::Missed);
                            }
                        }
                        Task::Hide(id) => {
                            if let Some(s) = &mut system {
                                s.hide(id);
                            }
                        }
                    }
                }
            });
        tx
    });
    if let Err(e) = sender.send(task) {
        if let Task::Show(n) = e.0 {
            answer(ctx, n.id, Answer::Missed);
        }
    }
}

pub fn show(ctx: &egui::Context, notice: Notice) {
    #[cfg(not(target_arch = "wasm32"))]
    if crate::outside::kept_in("notify", &format!("{}: {}", notice.title, notice.text)) {
        return;
    }
    #[cfg(any(windows, target_os = "linux"))]
    send(ctx, Task::Show(notice));
    #[cfg(not(any(windows, target_os = "linux")))]
    answer(ctx, notice.id, Answer::Missed);
}

/// Takes a notification away that is of no use any more.
pub fn hide(ctx: &egui::Context, id: u64) {
    #[cfg(not(target_arch = "wasm32"))]
    if crate::outside::kept_in("take back", "a notification") {
        return;
    }
    #[cfg(any(windows, target_os = "linux"))]
    send(ctx, Task::Hide(id));
    #[cfg(not(any(windows, target_os = "linux")))]
    let _ = (ctx, id);
}

/// Text in XML (a toast), or in the markup of a Linux desktop.
#[cfg(any(windows, target_os = "linux", test))]
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // characters XML cannot have
            c if c < ' ' && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

/// The toast as Windows wants it. As a "reminder" it stays on the screen
/// until something is done with it, which Windows only does for one with
/// buttons.
#[cfg(any(windows, test))]
#[cfg_attr(not(windows), allow(dead_code))]
fn toast_xml(n: &Notice) -> String {
    let scenario = if n.buttons.is_empty() {
        ""
    } else {
        " scenario=\"reminder\""
    };
    let buttons: String = n
        .buttons
        .iter()
        .map(|(key, text)| {
            format!(
                "<action content=\"{}\" arguments=\"{key}\" activationType=\"foreground\"/>",
                escape(text)
            )
        })
        .collect();
    format!(
        "<toast{scenario} launch=\"open\"><visual><binding template=\"ToastGeneric\">\
         <text>{}</text><text>{}</text></binding></visual>\
         <actions>{buttons}</actions></toast>",
        escape(&n.title),
        escape(&n.text)
    )
}

#[cfg(windows)]
mod system {
    use super::{answer, toast_xml, Answer, Notice};
    use std::collections::HashMap;
    use windows::core::{IInspectable, Interface, HSTRING};
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Foundation::TypedEventHandler;
    use windows::UI::Notifications::{
        NotificationSetting, ToastActivatedEventArgs, ToastDismissalReason,
        ToastDismissedEventArgs, ToastFailedEventArgs, ToastNotification, ToastNotificationManager,
        ToastNotifier,
    };
    use windows_sys::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};

    /// Whose notifications they are, for Windows.
    const APP: &str = "NotepadEX.NotepadEX";

    pub struct System {
        ctx: egui::Context,
        notifier: ToastNotifier,
        /// Those on the screen: a toast that is let go tells nothing.
        shown: HashMap<u64, ToastNotification>,
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    /// The name and the picture above the toasts. A program that is not
    /// from the Store has none until it says so in the registry.
    fn register() {
        let icon = crate::app::local_config_dir().join("notification-icon.png");
        if !icon.is_file() {
            let ico = include_bytes!("../../../docs/brand/logo/notepadex.ico");
            if let Some(img) = crate::app::load_icon(ico, 64) {
                let _ = img.save(&icon);
            }
        }
        let key = wide(&format!("Software\\Classes\\AppUserModelId\\{APP}"));
        for (name, value) in [
            ("DisplayName", "NotepadEX".to_string()),
            ("IconUri", icon.display().to_string()),
        ] {
            let (name, value) = (wide(name), wide(&value));
            // SAFETY: every string ends with a nul, and the size is the
            // value's.
            unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    key.as_ptr(),
                    name.as_ptr(),
                    REG_SZ,
                    value.as_ptr().cast(),
                    (value.len() * 2) as u32,
                );
            }
        }
    }

    impl System {
        pub fn new(ctx: &egui::Context) -> Option<System> {
            register();
            let notifier =
                ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP)).ok()?;
            Some(System {
                ctx: ctx.clone(),
                notifier,
                shown: HashMap::new(),
            })
        }

        pub fn show(&mut self, n: &Notice) -> bool {
            // turned off in the settings of Windows
            if self
                .notifier
                .Setting()
                .is_ok_and(|s| s != NotificationSetting::Enabled)
            {
                return false;
            }
            match self.toast(n) {
                Ok(toast) => {
                    self.shown.insert(n.id, toast);
                    true
                }
                Err(_) => false,
            }
        }

        fn toast(&self, n: &Notice) -> windows::core::Result<ToastNotification> {
            let xml = XmlDocument::new()?;
            xml.LoadXml(&HSTRING::from(toast_xml(n)))?;
            let toast = ToastNotification::CreateToastNotification(&xml)?;
            let id = n.id;
            let ctx = self.ctx.clone();
            toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(
                move |_, args| {
                    let what = args
                        .as_ref()
                        .and_then(|a| a.cast::<ToastActivatedEventArgs>().ok())
                        .and_then(|a| a.Arguments().ok())
                        .map(|a| a.to_string_lossy())
                        .unwrap_or_default();
                    let what = match what.as_str() {
                        "" | "open" => Answer::Open,
                        key => Answer::Button(key.to_string()),
                    };
                    answer(&ctx, id, what);
                    Ok(())
                },
            ))?;
            let ctx = self.ctx.clone();
            toast.Dismissed(&TypedEventHandler::<
                ToastNotification,
                ToastDismissedEventArgs,
            >::new(move |_, args| {
                let why = args.as_ref().and_then(|a| a.Reason().ok());
                if why == Some(ToastDismissalReason::UserCanceled) {
                    answer(&ctx, id, Answer::Closed);
                } else if why == Some(ToastDismissalReason::TimedOut) {
                    answer(&ctx, id, Answer::Missed);
                }
                Ok(())
            }))?;
            let ctx = self.ctx.clone();
            toast.Failed(
                &TypedEventHandler::<ToastNotification, ToastFailedEventArgs>::new(move |_, _| {
                    answer(&ctx, id, Answer::Missed);
                    Ok(())
                }),
            )?;
            self.notifier.Show(&toast)?;
            Ok(toast)
        }

        pub fn hide(&mut self, id: u64) {
            if let Some(toast) = self.shown.remove(&id) {
                let _ = self.notifier.Hide(&toast);
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod system {
    use super::{answer, escape, Answer, Notice};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, MutexGuard};
    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::Value;

    /// The desktop's number of a notification, and ours.
    #[derive(Clone, Default)]
    struct Shown(Arc<Mutex<HashMap<u32, u64>>>);

    impl Shown {
        fn get(&self) -> MutexGuard<'_, HashMap<u32, u64>> {
            self.0.lock().unwrap_or_else(|e| e.into_inner())
        }
    }

    pub struct System {
        ctx: egui::Context,
        desktop: Proxy<'static>,
        shown: Shown,
        buttons: bool,
        markup: bool,
    }

    impl System {
        pub fn new(ctx: &egui::Context) -> Option<System> {
            let connection = Connection::session().ok()?;
            let desktop = Proxy::new(
                &connection,
                "org.freedesktop.Notifications",
                "/org/freedesktop/Notifications",
                "org.freedesktop.Notifications",
            )
            .ok()?;
            let can: Vec<String> = desktop.call("GetCapabilities", &()).ok()?;
            let shown = Shown::default();
            let signals = desktop.receive_all_signals().ok()?;
            let (c, s) = (ctx.clone(), shown.clone());
            std::thread::Builder::new()
                .name("notification answers".into())
                .spawn(move || {
                    for m in signals {
                        let header = m.header();
                        let what = header.member().map(|n| n.to_string()).unwrap_or_default();
                        let body = m.body();
                        let (id, what) = match what.as_str() {
                            "ActionInvoked" => match body.deserialize::<(u32, String)>() {
                                Ok((id, key)) if key == "default" => (id, Answer::Open),
                                Ok((id, key)) => (id, Answer::Button(key)),
                                Err(_) => continue,
                            },
                            // 1: its time was over, 2: closed by the user,
                            // 3: by [`System::hide`]
                            "NotificationClosed" => match body.deserialize::<(u32, u32)>() {
                                Ok((id, 2)) => (id, Answer::Closed),
                                Ok((id, _)) => (id, Answer::Missed),
                                Err(_) => continue,
                            },
                            _ => continue,
                        };
                        // (waits until `show` has noted the number)
                        let ours = s.get().remove(&id);
                        if let Some(id) = ours {
                            answer(&c, id, what);
                        }
                    }
                })
                .ok()?;
            Some(System {
                ctx: ctx.clone(),
                desktop,
                shown,
                buttons: can.iter().any(|c| c == "actions"),
                markup: can.iter().any(|c| c == "body-markup"),
            })
        }

        pub fn show(&mut self, n: &Notice) -> bool {
            let text = if self.markup {
                escape(&n.text)
            } else {
                n.text.clone()
            };
            let mut actions = Vec::new();
            if self.buttons {
                actions.extend(["default", "Open"]);
                for (key, text) in &n.buttons {
                    actions.extend([key, text.as_str()]);
                }
            }
            let hints = HashMap::from([("desktop-entry", Value::from("notepadex"))]);
            // it stays until something is done with it
            let ms = 0i32;
            let mut shown = self.shown.get();
            let id: u32 = match self.desktop.call(
                "Notify",
                &(
                    "NotepadEX",
                    0u32,
                    "notepadex",
                    n.title.as_str(),
                    text.as_str(),
                    actions,
                    hints,
                    ms,
                ),
            ) {
                Ok(id) => id,
                Err(_) => return false,
            };
            if self.buttons || n.buttons.is_empty() {
                shown.insert(id, n.id);
            } else {
                // this desktop has no buttons: they are in the window
                drop(shown);
                answer(&self.ctx, n.id, Answer::Missed);
            }
            true
        }

        pub fn hide(&mut self, id: u64) {
            let theirs = {
                let mut shown = self.shown.get();
                let theirs = shown.iter().find(|(_, ours)| **ours == id).map(|(t, _)| *t);
                theirs.inspect(|t| {
                    shown.remove(t);
                })
            };
            if let Some(t) = theirs {
                let _ = self.desktop.call::<_, _, ()>("CloseNotification", &(t,));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toasts_are_xml_whatever_the_task_says() {
        let n = Notice {
            id: 1,
            title: "Say \"a < b\" & c\u{1}".into(),
            text: "15:00".into(),
            buttons: vec![("done", "Done".into()), ("snooze", "Snooze 10 min".into())],
        };
        let xml = toast_xml(&n);
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let texts: Vec<&str> = doc
            .descendants()
            .filter(|n| n.has_tag_name("text"))
            .filter_map(|n| n.text())
            .collect();
        assert_eq!(texts, ["Say \"a < b\" & c", "15:00"]);
        assert_eq!(doc.root_element().attribute("scenario"), Some("reminder"));
        let keys: Vec<_> = doc
            .descendants()
            .filter_map(|n| n.attribute("arguments"))
            .collect();
        assert_eq!(keys, ["done", "snooze"]);
    }
}
