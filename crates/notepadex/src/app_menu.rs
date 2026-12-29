//! Settings > Add to Applications Menu... (Linux): the launcher entry of an
//! AppImage, or of a program unpacked from the .tar.gz, which no package put
//! into the menu. It is `notepadex.desktop` with its icons, in `/usr/share`
//! for every user, which asks for an administrator, or in `~/.local/share`.
//!
//! The entry names the file NotepadEX runs from. An update keeps that name.
//! An entry without [`MARK`] came with a package or from
//! `packaging/linux/install.sh`, and is left alone.

use crate::app::App;
use egui::{RichText, Ui};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, TryRecvError};

pub const CMD_APP_MENU: i32 = 909_200;
pub const TITLE: &str = "Add to Applications Menu";

const ENTRY: &str = "applications/notepadex.desktop";
const TEMPLATE: &str = include_str!("../../../packaging/linux/notepadex.desktop");
/// The key that tells our entry from a package's; its value is the program.
const MARK: &str = "X-NotepadEX-Program=";

macro_rules! icon {
    ($size:literal) => {
        (
            concat!("icons/hicolor/", $size, "x", $size, "/apps/notepadex.png"),
            include_bytes!(concat!("../../../docs/brand/png/icon-", $size, ".png")),
        )
    };
}

const ICONS: [(&str, &[u8]); 9] = [
    icon!("16"),
    icon!("24"),
    icon!("32"),
    icon!("48"),
    icon!("64"),
    icon!("128"),
    icon!("256"),
    icon!("512"),
    (
        "icons/hicolor/scalable/apps/notepadex.svg",
        include_bytes!("../../../docs/brand/logo/mark.svg"),
    ),
];

/// Run by `sh`, as the administrator for `/usr/share`: `$1` is the folder,
/// then come the length and the name of each file. The files themselves come
/// through the input, so that the administrator opens none of the user's.
const ADD: &str = r#"set -eu
umask 022
data=${1:?}
shift
while [ $# -gt 0 ]; do
  to=$data/${2:?}
  mkdir -p "$(dirname "$to")"
  head -c "$1" > "$to.nex-new"
  if [ "$(wc -c < "$to.nex-new")" -ne "$1" ]; then
    echo "$to could not be written" >&2
    exit 1
  fi
  mv -f "$to.nex-new" "$to"
  shift 2
done
"#;
const REMOVE: &str = r#"set -eu
data=${1:?}
shift
for name; do rm -f "${data:?}/${name:?}"; done
"#;
/// The menus read these caches, where there are any.
const REFRESH: &str = r#"if command -v gtk-update-icon-cache > /dev/null 2>&1; then
  gtk-update-icon-cache -q -t -f "$data/icons/hicolor" > /dev/null 2>&1 || true
fi
if command -v update-desktop-database > /dev/null 2>&1; then
  update-desktop-database -q "$data/applications" > /dev/null 2>&1 || true
fi
"#;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Place {
    Everyone,
    Me,
}

impl Place {
    fn data(self) -> Option<PathBuf> {
        match self {
            Place::Everyone => Some("/usr/share".into()),
            Place::Me => std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .or_else(|| {
                    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share"))
                }),
        }
    }

    /// `/usr/share` needs an administrator, unless NotepadEX runs as one.
    fn asks(self) -> bool {
        // SAFETY: it only returns a number.
        self == Place::Everyone && unsafe { libc::geteuid() } != 0
    }
}

/// What the menu entry in a folder starts.
#[derive(Clone, PartialEq, Eq, Debug)]
enum Found {
    Nothing,
    Ours(PathBuf),
    /// From a package or `install.sh`.
    Other,
}

fn find(data: &Path) -> Found {
    let Ok(bytes) = std::fs::read(data.join(ENTRY)) else {
        return Found::Nothing;
    };
    let text = String::from_utf8_lossy(&bytes);
    match text.lines().find_map(|l| l.strip_prefix(MARK)) {
        Some(program) => Found::Ours(program.replace(r"\\", r"\").into()),
        None => Found::Other,
    }
}

/// The entry that starts `program`.
fn entry(program: &Path) -> Result<String, String> {
    let path = program
        .to_str()
        .filter(|p| p.starts_with('/') && !p.contains(char::is_control))
        .ok_or("the name of its folder has characters that a menu entry cannot have")?;
    // the rules of the Desktop Entry Specification: an argument in quotes,
    // in a value whose backslashes are doubled
    let value = path.replace('\\', r"\\");
    let mut quoted = String::new();
    for c in path.chars() {
        match c {
            '"' | '`' | '$' | '\\' => quoted.extend(['\\', c]),
            '%' => quoted.push_str("%%"),
            _ => quoted.push(c),
        }
    }
    let quoted = quoted.replace('\\', r"\\");
    // GNOME looks for the program before it turns %% into %
    let env = if path.contains('%') { "env " } else { "" };
    let mut out = String::new();
    for line in TEMPLATE.lines() {
        if line.starts_with("Exec=") {
            // TryExec: the menu hides the entry once the program is gone
            out += &format!("TryExec={value}\nExec={env}\"{quoted}\" %F\n");
        } else {
            out += line;
            out.push('\n');
        }
    }
    Ok(out + MARK + &value + "\n")
}

/// `sh` with a script, for a folder.
fn shell(script: &str, data: &Path, ask: bool) -> Command {
    let mut command = if ask {
        let mut c = Command::new("pkexec");
        c.arg("/bin/sh");
        c
    } else {
        Command::new("/bin/sh")
    };
    command.arg("-c").arg(format!("{script}{REFRESH}"));
    command.arg("notepadex").arg(data);
    command
}

fn run(mut command: Command, input: &[u8], ask: bool) -> Result<(), String> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| match ask && e.kind() == std::io::ErrorKind::NotFound {
            true => "pkexec, which asks for the administrator's password, is not installed".into(),
            false => e.to_string(),
        })?;
    // it fails when the password was not given, which the exit code tells
    let _ = child.stdin.take().map(|mut i| i.write_all(input));
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(());
    }
    if ask && matches!(out.status.code(), Some(126 | 127)) {
        return Err("the administrator's password was not given".into());
    }
    let said = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Err(match said.is_empty() {
        true => out.status.to_string(),
        false => said,
    })
}

fn add(data: &Path, program: &Path, ask: bool) -> Result<(), String> {
    let entry = entry(program)?;
    let mut command = shell(ADD, data, ask);
    let mut input = Vec::new();
    // the entry last: the menu shows it with its icon
    for (name, bytes) in ICONS.into_iter().chain([(ENTRY, entry.as_bytes())]) {
        command.arg(bytes.len().to_string()).arg(name);
        input.extend_from_slice(bytes);
    }
    run(command, &input, ask)
}

fn remove(data: &Path, ask: bool) -> Result<(), String> {
    let mut command = shell(REMOVE, data, ask);
    command.arg(ENTRY).args(ICONS.map(|(name, _)| name));
    run(command, &[], ask)
}

// ----- the window -----------------------------------------------------------

#[derive(Default)]
pub struct State(Option<Window>);

struct Window {
    program: PathBuf,
    place: Place,
    everyone: Found,
    me: Found,
    working: Option<Receiver<Result<(), String>>>,
    error: Option<String>,
}

impl Window {
    fn look(&mut self) {
        let look = |p: Place| p.data().map_or(Found::Nothing, |d| find(&d));
        self.everyone = look(Place::Everyone);
        self.me = look(Place::Me);
    }

    fn found(&self, place: Place) -> &Found {
        match place {
            Place::Everyone => &self.everyone,
            Place::Me => &self.me,
        }
    }

    fn start(&mut self, ctx: &egui::Context, adds: bool) {
        self.error = None;
        let (place, program) = (self.place, self.program.clone());
        let Some(data) = place.data() else {
            self.error = Some("There is no home folder.".into());
            return;
        };
        if place == Place::Everyone && crate::outside::kept_in("applications menu", ENTRY) {
            return;
        }
        let (send, result) = channel();
        let ctx = ctx.clone();
        // without a thread, the channel closes, which tells it
        let _ = std::thread::Builder::new()
            .name("applications menu".into())
            .spawn(move || {
                let _ = send.send(match adds {
                    true => add(&data, &program, place.asks()),
                    false => remove(&data, place.asks()),
                });
                ctx.request_repaint();
            });
        self.working = Some(result);
    }

    fn poll(&mut self) {
        let Some(working) = &self.working else { return };
        let result = match working.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("it stopped with an error".into()),
            Ok(r) => r,
        };
        self.working = None;
        self.error = result
            .err()
            .map(|e| format!("The menu was not changed: {e}."));
        self.look();
    }
}

pub fn handles(id: i32) -> bool {
    id == CMD_APP_MENU
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [(format!("Settings: {TITLE}..."), CMD_APP_MENU)].into_iter()
}

/// The entry of the Settings menu.
pub fn menu(app: &App, ui: &mut Ui, clicked: &mut Option<i32>) {
    let mut button = egui::Button::new(format!("{TITLE}..."));
    if let Some(s) = app.shortcut_text.get(&CMD_APP_MENU) {
        button = button.shortcut_text(s.as_str());
    }
    if ui.add(button).clicked() {
        *clicked = Some(CMD_APP_MENU);
    }
}

pub fn open(app: &mut App) {
    if app.app_menu.0.is_some() {
        return;
    }
    let mut w = Window {
        program: crate::appimage::program().unwrap_or_default(),
        place: Place::Everyone,
        everyone: Found::Nothing,
        me: Found::Nothing,
        working: None,
        error: None,
    };
    w.look();
    if w.everyone == Found::Nothing && matches!(w.me, Found::Ours(_)) {
        w.place = Place::Me;
    }
    app.app_menu.0 = Some(w);
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut w) = app.app_menu.0.take() else {
        return;
    };
    w.poll();
    let mut open = true;
    let mut close = false;
    crate::os_window::simple(ctx, "app-menu", TITLE, 520.0, &mut open, |ui| {
        close = contents(ui, &mut w);
    });
    if open && !close {
        app.app_menu.0 = Some(w);
    }
}

fn status(found: &Found, program: &Path) -> String {
    match found {
        Found::Nothing => "Not in the menu.".into(),
        Found::Ours(p) if p == program => "In the menu.".into(),
        Found::Ours(p) => format!("In the menu, but it starts {}", p.display()),
        Found::Other => "In the menu already, from a package or an install script.".into(),
    }
}

fn contents(ui: &mut Ui, w: &mut Window) -> bool {
    ui.label("Shows NotepadEX with its icon among the applications of this computer. The entry starts this file:");
    ui.label(RichText::new(w.program.display().to_string()).strong());
    ui.add_space(6.0);
    let idle = w.working.is_none();
    for (place, title) in [
        (Place::Everyone, "For all users"),
        (Place::Me, "Only for me"),
    ] {
        let Some(data) = place.data() else { continue };
        ui.add_enabled_ui(idle, |ui| ui.radio_value(&mut w.place, place, title));
        ui.indent(title, |ui| {
            let mut about = data.join(ENTRY).display().to_string();
            if place.asks() {
                about += "\nAsks for the password of an administrator.";
            }
            ui.label(RichText::new(about).small().weak());
            ui.label(RichText::new(status(w.found(place), &w.program)).small());
        });
    }
    ui.add_space(6.0);
    ui.label(
        RichText::new("Updates keep the entry. After you move or rename the file, add it again.")
            .weak(),
    );
    if let Some(e) = &w.error {
        ui.add_space(4.0);
        ui.colored_label(ui.visuals().error_fg_color, e);
    }
    ui.add_space(10.0);
    let found = w.found(w.place).clone();
    let mut close = false;
    ui.horizontal(|ui| {
        let can_add = match &found {
            Found::Nothing => true,
            Found::Ours(p) => *p != w.program,
            Found::Other => false,
        };
        let ours = matches!(found, Found::Ours(_));
        let add = egui::Button::new("Add to Menu");
        if ui.add_enabled(idle && can_add, add).clicked() {
            w.start(ui.ctx(), true);
        }
        let remove = egui::Button::new("Remove from Menu");
        if ui.add_enabled(idle && ours, remove).clicked() {
            w.start(ui.ctx(), false);
        }
        close = ui.button("Close").clicked();
        if !idle {
            ui.spinner();
        }
    });
    close
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line<'a>(text: &'a str, key: &str) -> &'a str {
        text.lines().find_map(|l| l.strip_prefix(key)).unwrap()
    }

    #[test]
    fn the_entry_names_the_program() {
        let e = entry(Path::new("/home/me/My Apps/NotepadEX.AppImage")).unwrap();
        assert_eq!(
            line(&e, "Exec="),
            "\"/home/me/My Apps/NotepadEX.AppImage\" %F"
        );
        assert_eq!(line(&e, "TryExec="), "/home/me/My Apps/NotepadEX.AppImage");
        assert_eq!(line(&e, "Icon="), "notepadex");
        assert_eq!(line(&e, "StartupWMClass="), "notepadex");
        let e = entry(Path::new(r#"/a$b/50%/c\d"e`"#)).unwrap();
        assert_eq!(line(&e, "Exec="), r#"env "/a\\$b/50%%/c\\\\d\\"e\\`" %F"#);
        assert_eq!(line(&e, "TryExec="), r#"/a$b/50%/c\\d"e`"#);
        assert!(entry(Path::new("/a\nExec=evil")).is_err());
        assert!(entry(Path::new("notepadex")).is_err());
    }

    /// The scripts the administrator runs, in a folder of the test.
    #[test]
    fn adds_and_removes() {
        let data = std::env::temp_dir().join(format!("nex app menu {}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let program = Path::new(r"/opt/a\b $c/NotepadEX.AppImage");
        assert_eq!(find(&data), Found::Nothing);
        for _ in 0..2 {
            add(&data, program, false).unwrap();
            assert_eq!(find(&data), Found::Ours(program.into()));
        }
        for (name, bytes) in ICONS {
            assert_eq!(std::fs::read(data.join(name)).unwrap(), bytes, "{name}");
        }
        let written = std::fs::read_to_string(data.join(ENTRY)).unwrap();
        assert_eq!(written, entry(program).unwrap());
        remove(&data, false).unwrap();
        assert_eq!(find(&data), Found::Nothing);
        assert!(ICONS.iter().all(|(name, _)| !data.join(name).exists()));
        std::fs::write(data.join(ENTRY), TEMPLATE).unwrap();
        assert_eq!(find(&data), Found::Other);
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn a_failure_is_told() {
        let e = add(Path::new("/dev/null"), Path::new("/a"), false).unwrap_err();
        assert!(!e.is_empty());
    }
}
