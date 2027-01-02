//! Settings > Profiles > Import: a profile file, VS Code's settings or
//! Notepad++'s, shown before anything is taken from them. What is imported
//! is always a new profile; the settings in use stay as they are.

use super::bundle::{self, Bundle};
use super::{npp, vscode, Part};
use crate::app::App;
use egui::Ui;
use std::collections::{BTreeMap, BTreeSet};

/// Settings files, by their name in the folder of the program.
pub type Files = BTreeMap<String, String>;

/// Settings of another program found on this computer.
pub struct Found {
    pub name: String,
    pub files: Files,
    /// The folder they are in.
    pub place: String,
}

/// What they became.
pub struct Imported {
    pub bundle: Bundle,
    /// What came over, in words.
    pub taken: Vec<String>,
    /// What did not: it has no counterpart here.
    pub left: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// An exported profile.
    File,
    VsCode,
    Npp,
}

impl Kind {
    pub fn title(self) -> &'static str {
        match self {
            Kind::File => "Import a Profile",
            Kind::VsCode => "Import from VS Code",
            Kind::Npp => "Import from Notepad++",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Kind::File => "Profile",
            Kind::VsCode => "VS Code",
            Kind::Npp => "Notepad++",
        }
    }

    fn convert(self, name: &str, files: &Files) -> Result<Imported, String> {
        match self {
            Kind::File => {
                let text = files.values().next().map_or("", String::as_str);
                Ok(Imported {
                    bundle: Bundle::parse(text)?,
                    taken: Vec::new(),
                    left: Vec::new(),
                })
            }
            Kind::VsCode => vscode::convert(name, files),
            Kind::Npp => npp::convert(name, files),
        }
    }
}

pub struct State {
    kind: Kind,
    found: Vec<Found>,
    /// Which of `found` is shown.
    picked: usize,
    /// What it became, or why it did not; None while there is nothing.
    result: Option<Result<Imported, String>>,
    name: String,
    parts: BTreeSet<Part>,
    /// Install the extensions that are missing.
    extensions: bool,
    error: Option<String>,
}

impl State {
    fn new(kind: Kind) -> State {
        State {
            kind,
            found: Vec::new(),
            picked: 0,
            result: None,
            name: String::new(),
            parts: BTreeSet::new(),
            extensions: true,
            error: None,
        }
    }

    /// Reads what is picked.
    fn read(&mut self, app: &App) {
        self.error = None;
        let Some(f) = self.found.get(self.picked) else {
            self.result = None;
            return;
        };
        let result = self.kind.convert(&f.name, &f.files);
        if let Ok(i) = &result {
            self.name = super::free_name(&app.profiles.list, &i.bundle.name);
            self.parts = i.bundle.parts.clone();
        }
        self.result = Some(result);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn add(&mut self, app: &App, found: Found) {
        self.found.push(found);
        self.picked = self.found.len() - 1;
        self.read(app);
    }
}

/// Opens it with settings that were already found ([`crate::setup`]).
#[cfg(not(target_arch = "wasm32"))]
pub fn open_found(app: &mut App, ctx: &egui::Context, kind: Kind, found: Vec<Found>) {
    app.profiles.refresh();
    let mut s = State::new(kind);
    s.found = found;
    s.read(app);
    app.profiles.import = Some(s);
    ctx.request_repaint();
}

pub fn open(app: &mut App, ctx: &egui::Context, kind: Kind) {
    app.profiles.refresh();
    #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
    let mut s = State::new(kind);
    #[cfg(not(target_arch = "wasm32"))]
    {
        s.found = match kind {
            Kind::File => browse(kind).into_iter().collect(),
            Kind::VsCode => vscode::find(),
            Kind::Npp => npp::find(),
        };
        if kind == Kind::File && s.found.is_empty() {
            return;
        }
        s.read(app);
    }
    app.profiles.import = Some(s);
    #[cfg(target_arch = "wasm32")]
    crate::platform::open_dialog(app);
    ctx.request_repaint();
}

/// Asks for the file or the folder.
#[cfg(not(target_arch = "wasm32"))]
fn browse(kind: Kind) -> Option<Found> {
    let dialog = rfd::FileDialog::new().set_title(kind.title());
    let read = |path: &std::path::Path| -> Files {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let text = std::fs::read(path).unwrap_or_default();
        [(name.into(), String::from_utf8_lossy(&text).into())].into()
    };
    let (path, files) = match kind {
        Kind::File => {
            let path = dialog
                .add_filter("NotepadEX profile", &[bundle::EXTENSION])
                .pick_file()?;
            let files = read(&path);
            (path, files)
        }
        Kind::VsCode => {
            let path = dialog
                .add_filter("VS Code settings or profile", &["json", "code-profile"])
                .pick_file()?;
            let mut files = read(&path);
            // settings.json, with the keybindings beside it
            if files.keys().all(|n| n.ends_with(".json")) {
                files.extend(path.parent().map(vscode::read_folder).unwrap_or_default());
            }
            (path, files)
        }
        Kind::Npp => {
            let path = dialog.pick_folder()?;
            let files = npp::read_folder(&path);
            (path, files)
        }
    };
    Some(Found {
        name: kind.name().into(),
        files,
        place: path.display().to_string(),
    })
}

/// The web app read a file the user picked. True when it is a profile, or
/// one the import window waits for; the editor does not open it then.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub fn take_opened(app: &mut App, name: &str, bytes: &[u8]) -> bool {
    let is_profile = name
        .to_ascii_lowercase()
        .ends_with(&format!(".{}", bundle::EXTENSION));
    let waiting = app.profiles.import.as_ref().map(|s| s.kind);
    let kind = match waiting {
        _ if is_profile => Kind::File,
        Some(Kind::VsCode) if vscode::knows(name) => Kind::VsCode,
        Some(Kind::Npp) if name.to_ascii_lowercase().ends_with(".xml") => Kind::Npp,
        _ => return false,
    };
    let mut s = match app.profiles.import.take() {
        Some(s) if s.kind == kind && kind != Kind::File => s,
        _ => State::new(kind),
    };
    // a theme is in a folder of its own, which a browser does not tell
    let name = match kind {
        Kind::Npp if !npp::knows(name) => format!("themes/{name}"),
        _ => name.to_string(),
    };
    let text = String::from_utf8_lossy(bytes)
        .trim_start_matches('\u{feff}')
        .to_string();
    if s.found.is_empty() {
        s.found.push(Found {
            name: kind.name().into(),
            files: Files::new(),
            place: String::new(),
        });
    }
    s.found[0].files.insert(name, text);
    s.read(app);
    app.profiles.import = Some(s);
    true
}

enum Ask {
    Read,
    Browse,
    Import,
    Cancel,
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut s) = app.profiles.import.take() else {
        return;
    };
    let mut open = true;
    let mut ask = None;
    let width = 520.0_f32.min(ctx.content_rect().width() - 40.0);
    crate::os_window::simple(
        ctx,
        "profile-import",
        s.kind.title(),
        width,
        &mut open,
        |ui| {
            ui.set_width(crate::narrow::width(ui.ctx(), width));
            contents(app, ui, &mut s, &mut ask);
        },
    );
    match ask {
        _ if !open => return,
        Some(Ask::Cancel) => return,
        Some(Ask::Read) => s.read(app),
        Some(Ask::Browse) => {
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(f) = browse(s.kind) {
                s.add(app, f);
            }
            #[cfg(target_arch = "wasm32")]
            crate::platform::open_dialog(app);
        }
        Some(Ask::Import) => match import(app, ctx, &s) {
            Ok(()) => return,
            Err(e) => s.error = Some(format!("The profile was not made: {e}")),
        },
        None => {}
    }
    app.profiles.import = Some(s);
}

fn contents(app: &App, ui: &mut Ui, s: &mut State, ask: &mut Option<Ask>) {
    source(ui, s, ask);
    match &s.result {
        None => {
            ui.label(match s.kind {
                Kind::File => "Choose a .nexprofile file.",
                Kind::VsCode if crate::platform::IS_WEB => {
                    "Choose settings.json and keybindings.json from VS Code's User folder, or \
                     a .code-profile file."
                }
                Kind::VsCode => {
                    "VS Code was not found on this computer. Browse for its settings.json, or \
                     for a profile it exported."
                }
                Kind::Npp if crate::platform::IS_WEB => {
                    "Choose config.xml, shortcuts.xml and stylers.xml from Notepad++'s \
                     settings folder, %APPDATA%\\Notepad++."
                }
                Kind::Npp => {
                    "Notepad++ was not found on this computer. Browse for its settings folder, \
                     or for the folder of a portable Notepad++."
                }
            });
        }
        Some(Err(e)) => {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        Some(Ok(i)) => preview(app, ui, i, &mut s.name, &mut s.parts, &mut s.extensions),
    }
    if let Some(e) = &s.error {
        ui.colored_label(ui.visuals().error_fg_color, e);
    }
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        if matches!(s.result, Some(Ok(_))) {
            let problem = super::name_problem(&app.profiles.list, "", &s.name)
                .or(s.parts.is_empty().then_some("Nothing is chosen"));
            if ui
                .add_enabled(problem.is_none(), egui::Button::new("Import"))
                .on_hover_text("Makes a new profile and switches to it")
                .on_disabled_hover_text(problem.unwrap_or_default())
                .clicked()
            {
                *ask = Some(Ask::Import);
            }
        }
        if ui.button("Cancel").clicked() {
            *ask = Some(Ask::Cancel);
        }
    });
}

/// Where it is taken from.
fn source(ui: &mut Ui, s: &mut State, ask: &mut Option<Ask>) {
    ui.horizontal(|ui| {
        if s.found.len() > 1 {
            let label = ui.label("From:").id;
            let before = s.picked;
            crate::narrow::combo(
                ui.ctx(),
                egui::ComboBox::from_id_salt("profile-import-from"),
            )
            .width(crate::narrow::field(ui.ctx(), 260.0))
            .selected_text(&s.found[s.picked].name)
            .show_ui(ui, |ui| {
                for (i, f) in s.found.iter().enumerate() {
                    ui.selectable_value(&mut s.picked, i, &f.name)
                        .on_hover_text(&f.place);
                }
            })
            .response
            .labelled_by(label);
            if s.picked != before {
                *ask = Some(Ask::Read);
            }
        }
        let text = if crate::platform::IS_WEB {
            "Choose Files..."
        } else {
            "Browse..."
        };
        if ui.button(text).clicked() {
            *ask = Some(Ask::Browse);
        }
    });
    if let Some(f) = s.found.get(s.picked).filter(|f| !f.place.is_empty()) {
        ui.add(egui::Label::new(egui::RichText::new(&f.place).weak()).truncate());
    }
    ui.add_space(6.0);
}

fn preview(
    app: &App,
    ui: &mut Ui,
    i: &Imported,
    name: &mut String,
    parts: &mut BTreeSet<Part>,
    extensions: &mut bool,
) {
    ui.horizontal(|ui| {
        let label = ui.label("Name of the new profile:").id;
        ui.add(
            egui::TextEdit::singleline(name).desired_width(crate::narrow::field(ui.ctx(), 240.0)),
        )
        .labelled_by(label);
    });
    ui.add_space(6.0);
    ui.strong("Import");
    for part in Part::ALL {
        if !i.bundle.parts.contains(&part) {
            continue;
        }
        let mut on = parts.contains(&part);
        if ui
            .checkbox(&mut on, part.label())
            .on_hover_text(part.hover())
            .changed()
        {
            if on {
                parts.insert(part);
            } else {
                parts.remove(&part);
            }
        }
    }
    let shared: Vec<&str> = Part::ALL
        .into_iter()
        .filter(|p| !i.bundle.parts.contains(p))
        .map(Part::label)
        .collect();
    if !shared.is_empty() {
        ui.weak(format!("As in Default: {}", shared.join(", ")));
    }
    let missing = i.bundle.missing_extensions(app);
    if !missing.is_empty() && parts.contains(&Part::Extensions) {
        ui.add_space(6.0);
        let names: Vec<&str> = missing.iter().map(|e| e.name.as_str()).collect();
        let names = names.join(", ");
        if crate::extensions::can_install() {
            ui.checkbox(
                extensions,
                format!("Install the Zed extensions it uses: {names}"),
            );
        } else {
            ui.weak(format!(
                "Used with Zed extensions that are not here: {names}"
            ));
        }
    }
    for w in i.bundle.warnings(parts) {
        ui.add_space(6.0);
        ui.colored_label(ui.visuals().warn_fg_color, format!("⚠ {w}"));
    }
    list(ui, "What comes over", &i.taken, true);
    list(ui, "What has no counterpart here", &i.left, false);
}

fn list(ui: &mut Ui, title: &str, items: &[String], open: bool) {
    if items.is_empty() {
        return;
    }
    ui.add_space(6.0);
    egui::CollapsingHeader::new(format!("{title} ({})", items.len()))
        .id_salt(title)
        .default_open(open)
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt(title)
                .max_height(130.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for i in items {
                        ui.label(i);
                    }
                });
        });
}

/// Makes the profile and switches to it.
fn import(app: &mut App, ctx: &egui::Context, s: &State) -> std::io::Result<()> {
    let Some(Ok(i)) = &s.result else {
        return Ok(());
    };
    let mut bundle = i.bundle.clone();
    // first: the language of new documents may be one of them
    if install_languages(&bundle.languages)? > 0 {
        app.udl.reload();
        crate::file_prefs::fill_default_languages(app);
    }
    if let Some(name) = &bundle.new_language {
        let names = crate::file_prefs::default_languages();
        if let Some(at) = names.iter().position(|n| n == name) {
            bundle.config.insert(
                "Preferences/New Document/Select/IDC_COMBO_DEFAULTLANG".into(),
                at.to_string(),
            );
        }
    }
    let p = bundle.install(&s.name, &s.parts)?;
    super::switch(app, ctx, &p.id);
    if let Some(keys) = i.bundle.keys.as_ref().filter(|_| p.owns(Part::Shortcuts)) {
        crate::keymap::apply(app, crate::keymap::Preset::VsCode);
        for k in keys {
            if let Some(place) = k.place.clone() {
                crate::shortcuts::places::set(app, k.id, place, k.key);
                continue;
            }
            // a key is one command's
            if let Some(key) = k.key {
                let other: Vec<i32> = app
                    .shortcuts
                    .iter()
                    .filter(|(s, id)| *s == key && *id != k.id)
                    .map(|(_, id)| *id)
                    .collect();
                for id in other {
                    crate::shortcuts::set_key(app, id, None);
                }
            }
            crate::shortcuts::set_key(app, k.id, k.key);
        }
        crate::shortcuts::save(app);
    }
    if s.extensions && p.owns(Part::Extensions) {
        let missing = i.bundle.missing_extensions(app);
        let missing: Vec<_> = missing.into_iter().map(|e| (e.id, e.name)).collect();
        // where their progress is shown
        app.extensions.window_open |= !missing.is_empty() && !crate::platform::IS_WEB;
        crate::extensions::install_all(app, ctx, missing);
    }
    Ok(())
}

/// Adds the user-defined languages that are not here yet; they are every
/// profile's. Returns how many.
fn install_languages(files: &BTreeMap<String, String>) -> std::io::Result<usize> {
    let mut n = 0;
    for l in files
        .values()
        .flat_map(|x| crate::udl::parse(x).unwrap_or_default())
    {
        let file = crate::udl::file_name(&l.name);
        if crate::app::read_raw(&file).is_some_and(|t| !t.trim().is_empty()) {
            continue;
        }
        let xml = crate::udl::write(std::slice::from_ref(&l));
        crate::app::write_raw(&file, &xml)?;
        #[cfg(target_arch = "wasm32")]
        crate::udl::adopt(&file, &xml);
        n += 1;
    }
    Ok(n)
}
