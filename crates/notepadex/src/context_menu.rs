//! The context menus of the editor and of the tab bar, and the files that say
//! what is in them: contextMenu.xml (Settings > Edit Popup ContextMenu) and
//! tabContextMenu.xml, as Notepad++ reads them.
//!
//! The files are read when the program starts and when they are saved in it.
//! What their entries name in the main menu is looked up then. What comes and
//! goes (macros, Run commands, plugins) is looked up when the menu opens.
//! While no menu is open there is nothing to do: see [`opening`].

use crate::app::App;
use crate::scroll_menu::UiExt as _;
use crate::{native_lang, resources, tables};
use nex_rc::{strip_mnemonic, MenuItem};
use std::sync::{Arc, RwLock};

/// An entry as it is shown.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Sub-menu the entry sits in; empty for the top level.
    pub folder: String,
    pub title: String,
    /// Command identifier; 0 is a separator.
    pub id: i32,
    /// `title` is shown as it is, not translated.
    pub verbatim: bool,
    pub enabled: bool,
    pub checked: bool,
}

/// What an entry stands for.
#[derive(Debug, Clone, PartialEq)]
enum Target {
    /// A command by its number; 0 is a separator.
    Id(i32),
    /// `MenuEntryName` and `MenuItemName`: English names in the main menu.
    Menu(String, String),
    /// `PluginEntryName` and `PluginCommandItemName`.
    Plugin(String, String),
}

/// An `<Item>` of the files.
#[derive(Debug, Clone, PartialEq)]
struct Item {
    folder: String,
    /// `TranslateID`: the text of the translation that names the sub-menu.
    translate: String,
    /// `ItemNameAs`: shown instead of the command's own name.
    shown_as: String,
    target: Target,
    /// The command, once found: its number and name.
    found: Option<(i32, String)>,
}

/// One of the two menus.
#[derive(Debug, Clone, PartialEq)]
pub struct Menu {
    items: Vec<Item>,
}

struct Menus {
    editor: Arc<Menu>,
    tab: Arc<Menu>,
}

/// How often the entries of a menu were put together.
#[cfg(test)]
pub static BUILT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

static MENUS: RwLock<Option<Menus>> = RwLock::new(None);

/// A name as the files' names are compared: without access keys, dots and
/// case. The files may come from Notepad++, whose menus say its own name.
fn normalized(name: &str) -> String {
    strip_mnemonic(name)
        .trim()
        .trim_end_matches("...")
        .to_lowercase()
        .replace("notepad++", "notepadex")
}

/// The first entry in `items` or their sub-menus that `wanted` picks.
fn find_item(items: &[MenuItem], wanted: &dyn Fn(&str, i32) -> bool) -> Option<(i32, String)> {
    items.iter().find_map(|item| match item {
        MenuItem::Item { text, id, .. } => {
            wanted(text, *id).then(|| (*id, strip_mnemonic(native_lang::english_name(text))))
        }
        MenuItem::Popup { items, .. } => find_item(items, wanted),
        MenuItem::Separator => None,
    })
}

/// Whether the menu path `path` is `menu` or one of its sub-menus.
fn within(path: &str, menu: &str) -> bool {
    path.strip_prefix(menu)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(": "))
}

/// A command as the command palette names it: the path of its menu, its own
/// name and its number.
type Named = (String, String, i32);

fn named(label: &str, id: i32) -> Named {
    let (path, name) = label.rsplit_once(": ").unwrap_or(("", label));
    (path.to_string(), name.to_string(), id)
}

/// The commands that are not in Notepad++'s menus, or not always there:
/// those of the user, of plugins, and NotepadEX's own.
fn live_commands(app: &App) -> Vec<Named> {
    let mut out = Vec::new();
    let mut add = |path: &str, name: &str, id: i32| out.push((path.into(), name.into(), id));
    for (id, (name, _)) in (crate::macros::ID_MACRO..).zip(&app.macros.saved) {
        add("Macro", name, id);
    }
    for (id, (name, _)) in (crate::dialog_ops::ID_USER_CMD..).zip(&app.user_commands) {
        add("Run", name, id);
    }
    // the first is the "User-Defined" entry of the menu itself
    for (id, lang) in (resources::cmd::IDM_LANG_USER..)
        .zip(&app.udl.langs)
        .skip(1)
    {
        add("Language", &lang.name, id);
    }
    for (id, name) in app.scripts.entries() {
        add("Lua Scripts", &name, id);
    }
    let plugins = crate::npp::palette_entries(app)
        .into_iter()
        .chain(crate::nexplugins::palette_entries(app));
    out.extend(plugins.map(|(label, id)| named(&label, id)));
    out.extend(app.palette.commands().filter_map(|e| match e.action {
        crate::palette::Action::Command(id) => Some(named(&e.label, id)),
        _ => None,
    }));
    out
}

impl Target {
    /// Whether this is the command `name`, `id`, in the menu `path`.
    fn is(&self, path: &str, name: &str, id: i32) -> bool {
        match self {
            Target::Id(wanted) => *wanted == id,
            Target::Menu(menu, item) => {
                normalized(name) == normalized(item) && within(&normalized(path), &normalized(menu))
            }
            Target::Plugin(plugin, item) => {
                let path = normalized(path);
                let path = path.strip_prefix("plugins: ").unwrap_or(&path);
                normalized(name) == normalized(item) && within(path, &normalized(plugin))
            }
        }
    }

    /// The command, if it is one of those that are always there.
    fn fixed(&self) -> Option<(i32, String)> {
        let menu = &resources::menu("IDR_M30_MENU").items;
        let main = match self {
            Target::Id(0) => return Some((0, String::new())),
            Target::Id(wanted) => find_item(menu, &|_, id| id == *wanted).or_else(|| {
                // Pin Tab is in no other menu
                let is = |t: &&(&str, &str, &str)| resources::command_id(t.0) == Some(*wanted);
                let t = tables::TAB_CONTEXT_MENU.iter().find(is)?;
                Some((*wanted, t.1.to_string()))
            }),
            Target::Menu(entry, item) => {
                let (entry, item) = (normalized(entry), normalized(item));
                menu.iter().find_map(|top| match top {
                    MenuItem::Popup { text, items } if normalized(text) == entry => {
                        find_item(items, &|text, _| {
                            normalized(text) == item
                                || normalized(native_lang::english_name(text)) == item
                        })
                    }
                    _ => None,
                })
            }
            Target::Plugin(..) => None,
        };
        main.or_else(|| {
            crate::bundled_plugins::palette_entries().find_map(|(label, id)| {
                let (path, name, id) = named(&label, id);
                self.is(&path, &name, id).then_some((id, name))
            })
        })
    }
}

/// How the files write it, to say that there is no such command.
impl std::fmt::Display for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Target::Id(id) => write!(f, "id {id}"),
            Target::Menu(menu, item) | Target::Plugin(menu, item) => write!(f, "{menu} > {item}"),
        }
    }
}

/// Drops separators at the ends and repeated ones.
fn tidy(entries: Vec<Entry>) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for e in entries {
        let duplicate = e.id == 0 && out.last().is_none_or(|l| l.id == 0 && l.folder == e.folder);
        if !duplicate {
            out.push(e);
        }
    }
    while out.last().is_some_and(|l| l.id == 0) {
        out.pop();
    }
    out
}

impl Menu {
    fn new(mut items: Vec<Item>) -> Menu {
        for item in &mut items {
            if item.found.is_none() {
                item.found = item.target.fixed();
            }
        }
        Menu { items }
    }

    /// The entries whose commands `find` knows.
    fn list(&self, find: impl Fn(&Item) -> Option<(i32, String, bool)>) -> Vec<Entry> {
        let entries = self.items.iter().filter_map(|item| {
            let (id, name, verbatim) = find(item)?;
            let renamed = !item.shown_as.is_empty();
            Some(Entry {
                folder: item.folder.clone(),
                title: if renamed { item.shown_as.clone() } else { name },
                id,
                verbatim: verbatim || renamed,
                enabled: true,
                checked: false,
            })
        });
        tidy(entries.collect())
    }

    /// The entries that are always there, as the command palette lists them.
    pub fn fixed(&self) -> Vec<Entry> {
        self.list(|item| item.found.clone().map(|(id, name)| (id, name, false)))
    }

    /// The entries as they are now.
    pub fn entries(&self, app: &App) -> Vec<Entry> {
        #[cfg(test)]
        BUILT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let live = std::cell::OnceCell::new();
        let mut entries = self.list(|item| {
            if let Some((id, name)) = &item.found {
                return Some((*id, name.clone(), false));
            }
            let live = live.get_or_init(|| live_commands(app));
            let is = |c: &&Named| item.target.is(&c.0, &c.1, c.2);
            live.iter().find(is).map(|c| (c.2, c.1.clone(), true))
        });
        for e in entries.iter_mut().filter(|e| e.id != 0) {
            e.enabled = app.command_enabled(e.id);
            e.checked = app.command_checked(e.id);
        }
        // sub-menus in the language of the program
        for e in entries.iter_mut().filter(|e| !e.folder.is_empty()) {
            let id = self
                .items
                .iter()
                .find(|i| i.folder == e.folder)
                .map_or("", |i| i.translate.as_str());
            e.folder = native_lang::misc(id)
                .unwrap_or_else(|| strip_mnemonic(&native_lang::popup(&e.folder)));
        }
        entries
    }

    /// What the file names and is not there.
    #[cfg(not(target_arch = "wasm32"))]
    fn missing(&self, app: &App) -> Vec<String> {
        let mut unknown = self.items.iter().filter(|i| i.found.is_none()).peekable();
        if unknown.peek().is_none() {
            return Vec::new();
        }
        let live = live_commands(app);
        unknown
            .filter(|i| !live.iter().any(|c| i.target.is(&c.0, &c.1, c.2)))
            .map(|i| i.target.to_string())
            .collect()
    }
}

/// `xml` as Notepad++ would still read it where the XML reader is strict: `&`
/// by itself, and `--` in comments. Lines stay where they are.
fn lenient(xml: &str) -> String {
    let mut text = String::with_capacity(xml.len());
    let mut rest = xml.trim_start_matches('\u{feff}');
    while let Some(i) = rest.find("<!--") {
        text.push_str(&rest[..i]);
        // (one without an end stays, for the reader to say so)
        let Some(end) = rest[i..].find("-->").map(|j| i + j + 3) else {
            rest = &rest[i..];
            break;
        };
        text.extend(rest[i..end].chars().filter(|c| *c == '\n'));
        rest = &rest[end..];
    }
    text.push_str(rest);
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..=i]);
        rest = &rest[i + 1..];
        let entity = rest.split_once(';').is_some_and(|(name, _)| {
            matches!(name, "amp" | "lt" | "gt" | "quot" | "apos")
                || name.strip_prefix('#').is_some_and(|n| {
                    !n.is_empty() && n.chars().all(|c| c.is_ascii_hexdigit() || c == 'x')
                })
        });
        if !entity {
            out.push_str("amp;");
        }
    }
    out.push_str(rest);
    out
}

/// The items of the menu `section` (`ScintillaContextMenu`, `TabContextMenu`)
/// in the text of a file, as `NppParameters::getContextMenuFromXmlTree`
/// takes them.
fn parse(xml: &str, section: &str) -> Result<Vec<Item>, String> {
    let xml = lenient(xml);
    let doc = roxmltree::Document::parse(&xml).map_err(|e| e.to_string())?;
    let menu = doc
        .root()
        .children()
        .find(|n| n.has_tag_name("NotepadPlus"))
        .and_then(|n| n.children().find(|n| n.has_tag_name(section)))
        .ok_or_else(|| format!("there is no <{section}> in <NotepadPlus>"))?;
    let items: Vec<Item> = menu
        .children()
        .filter(|n| n.has_tag_name("Item"))
        .filter_map(|n| {
            let get = |name: &str| n.attribute(name).unwrap_or_default().to_string();
            let id = get("id").trim().parse::<i32>().ok().filter(|id| *id >= 0);
            let (menu, item) = (get("MenuEntryName"), get("MenuItemName"));
            let (plugin, command) = (get("PluginEntryName"), get("PluginCommandItemName"));
            let target = if let Some(id) = id {
                Target::Id(id)
            } else if !menu.is_empty() && !item.is_empty() {
                Target::Menu(menu, item)
            } else if !plugin.is_empty() && !command.is_empty() {
                Target::Plugin(plugin, command)
            } else {
                return None;
            };
            Some(Item {
                folder: get("FolderName"),
                translate: get("TranslateID"),
                shown_as: strip_mnemonic(&get("ItemNameAs")),
                target,
                found: None,
            })
        })
        .collect();
    if items.is_empty() {
        return Err(format!("there is no <Item> in <{section}>"));
    }
    Ok(items)
}

const EDITOR: &str = "ScintillaContextMenu";
/// The default contextMenu.xml: Notepad++'s.
const DEFAULT_XML: &str = include_str!("context_menu.xml");

fn default_editor() -> Menu {
    Menu::new(parse(DEFAULT_XML, EDITOR).expect("the default contextMenu.xml"))
}

fn default_tab() -> Menu {
    let items = tables::TAB_CONTEXT_MENU
        .iter()
        .map(|(command, title, folder)| {
            let id = resources::command_id(command).unwrap_or(0);
            Item {
                folder: folder.to_string(),
                translate: String::new(),
                shown_as: String::new(),
                target: Target::Id(id),
                // the program's own name where Notepad++ names itself
                found: Some((id, title.replace("Notepad++", crate::app::APP_NAME))),
            }
        });
    Menu::new(items.collect())
}

/// The user's contextMenu.xml (Settings > Edit Popup ContextMenu).
#[cfg(not(target_arch = "wasm32"))]
pub fn user_file() -> std::path::PathBuf {
    crate::app::config_dir().join("contextMenu.xml")
}

/// The menu in one of the user's files; None without the file.
#[cfg(not(target_arch = "wasm32"))]
fn read(path: &std::path::Path, section: &str) -> Option<Result<Menu, String>> {
    match std::fs::read(path) {
        Ok(bytes) => Some(parse(&String::from_utf8_lossy(&bytes), section).map(Menu::new)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => Some(Err(e.to_string())),
    }
}

#[cfg(not(target_arch = "wasm32"))]
const TAB: &str = "TabContextMenu";
#[cfg(not(target_arch = "wasm32"))]
const TAB_FILE: &str = "tabContextMenu.xml";

fn load() -> Menus {
    #[cfg(not(target_arch = "wasm32"))]
    let (editor, tab) = (
        read(&user_file(), EDITOR).and_then(Result::ok),
        read(&crate::app::config_dir().join(TAB_FILE), TAB).and_then(Result::ok),
    );
    #[cfg(target_arch = "wasm32")]
    let (editor, tab) = (None, None);
    Menus {
        editor: Arc::new(editor.unwrap_or_else(default_editor)),
        tab: Arc::new(tab.unwrap_or_else(default_tab)),
    }
}

fn menu(which: impl Fn(&Menus) -> Arc<Menu>) -> Arc<Menu> {
    if let Some(menus) = &*MENUS.read().unwrap_or_else(|e| e.into_inner()) {
        return which(menus);
    }
    let mut menus = MENUS.write().unwrap_or_else(|e| e.into_inner());
    which(menus.get_or_insert_with(load))
}

/// The editor's context menu.
pub fn editor_menu() -> Arc<Menu> {
    menu(|m| m.editor.clone())
}

/// The tab bar's context menu.
pub fn tab_menu() -> Arc<Menu> {
    menu(|m| m.tab.clone())
}

/// Opens contextMenu.xml, written with the default menu if it is not there.
#[cfg(not(target_arch = "wasm32"))]
pub fn edit(app: &mut App) {
    let path = user_file();
    if !path.exists() {
        let text = if cfg!(windows) {
            DEFAULT_XML.replace('\n', "\r\n")
        } else {
            DEFAULT_XML.to_string()
        };
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| nex_core::safe_write::write(&path, text));
        if let Err(e) = written {
            app.dialogs.message(
                "Editing contextMenu",
                format!("{} could not be written:\n{e}", path.display()),
            );
            return;
        }
    }
    app.dialogs.message(
        "Editing contextMenu",
        "Editing contextMenu.xml allows you to modify your NotepadEX popup context menu on edit zone.\nThe changes take effect as soon as you save contextMenu.xml.",
    );
    app.open_path(&path);
}

#[cfg(not(target_arch = "wasm32"))]
const PROBLEM: &str = "Context menu: ";

/// `path` was saved: the menu is as it says from now on, and what is wrong in
/// it is in the status bar until it is right.
#[cfg(not(target_arch = "wasm32"))]
pub fn saved(app: &mut App, path: &std::path::Path) {
    let name = path.file_name().unwrap_or_default();
    let is = |own: &str| name.eq_ignore_ascii_case(own);
    let (own, section) = if is("contextMenu.xml") {
        (user_file(), EDITOR)
    } else if is(TAB_FILE) {
        (crate::app::config_dir().join(TAB_FILE), TAB)
    } else {
        return;
    };
    let same = path == own
        || matches!((path.canonicalize(), own.canonicalize()), (Ok(a), Ok(b)) if a == b);
    if !same {
        return;
    }
    let problem = match read(&own, section) {
        None => return,
        Some(Err(e)) => Some(format!("not changed, {e}")),
        Some(Ok(menu)) => {
            let missing = menu.missing(app);
            let menu = Arc::new(menu);
            let mut menus = MENUS.write().unwrap_or_else(|e| e.into_inner());
            let menus = menus.get_or_insert_with(load);
            if section == EDITOR {
                menus.editor = menu;
            } else {
                menus.tab = menu;
            }
            (!missing.is_empty()).then(|| format!("no command {}", missing.join(", ")))
        }
    };
    if let Some(problem) = problem {
        let file = name.to_string_lossy();
        app.status_message = Some((format!("{PROBLEM}{file}: {problem}"), f64::INFINITY));
    } else if matches!(&app.status_message, Some((m, _)) if m.starts_with(PROBLEM)) {
        app.status_message = None;
    }
}

/// Whether a context menu is open or may open in this frame. Its entries, and
/// whether each can be used, are only asked for then, not in every frame.
pub fn opening(ctx: &egui::Context) -> bool {
    egui::Popup::is_any_open(ctx)
        || ctx.input(|i| {
            i.pointer.secondary_released()
                // held down on a touch screen
                || (i.any_touches() && i.pointer.could_any_button_be_click())
        })
}

/// Shows a context menu. As in Notepad++, entries of one sub-menu that follow
/// each other are in it together. Returns the chosen command.
pub fn show(ui: &mut egui::Ui, entries: &[Entry]) -> Option<i32> {
    let mut clicked = None;
    let mut item = |ui: &mut egui::Ui, e: &Entry| {
        if e.id == 0 {
            ui.separator();
            return;
        }
        let title = if e.verbatim {
            e.title.clone()
        } else {
            strip_mnemonic(&native_lang::command(e.id, &e.title))
        };
        let title = if e.checked {
            format!("✔ {title}")
        } else {
            title
        };
        if ui
            .add_enabled(e.enabled, egui::Button::new(title))
            .clicked()
        {
            clicked = Some(e.id);
        }
    };
    for group in entries.chunk_by(|a, b| a.folder == b.folder) {
        let folder = &group[0].folder;
        if folder.is_empty() {
            group.iter().for_each(|e| item(ui, e));
        } else {
            ui.scroll_menu_button(folder.as_str(), |ui| {
                group.iter().for_each(|e| item(ui, e));
            });
        }
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resources::cmd::*;

    fn editor(items: &str) -> Vec<Entry> {
        let xml = format!("<NotepadPlus><{EDITOR}>{items}</{EDITOR}></NotepadPlus>");
        Menu::new(parse(&xml, EDITOR).unwrap()).fixed()
    }

    #[test]
    fn default_editor_menu_is_whole() {
        let menu = default_editor();
        let missing: Vec<_> = menu.items.iter().filter(|i| i.found.is_none()).collect();
        assert!(missing.is_empty(), "{missing:?}");
        let m = menu.fixed();
        let ids: Vec<i32> = m.iter().map(|e| e.id).collect();
        assert_eq!(
            &ids[..8],
            &[
                IDM_EDIT_CUT,
                IDM_EDIT_COPY,
                IDM_EDIT_PASTE,
                IDM_EDIT_DELETE,
                IDM_EDIT_SELECTALL,
                IDM_EDIT_BEGINENDSELECT,
                IDM_EDIT_BEGINENDSELECT_COLUMNMODE,
                0,
            ]
        );
        assert_eq!(m.len(), menu.items.len());
        let styled = m.iter().find(|e| e.id == 43022).unwrap();
        assert_eq!(styled.folder, "Style all occurrences of token");
        assert_eq!(styled.title, "Using 1st Style");
        assert!(!styled.verbatim);
        let plugin: Vec<_> = m
            .iter()
            .filter(|e| e.folder == "Plugin commands")
            .map(|e| (e.id, e.title.as_str()))
            .collect();
        assert_eq!(
            plugin,
            [
                (22010, "Base64 Encode"),
                (22013, "Base64 Decode"),
                (22034, "Copy Text with Syntax Highlighting"),
            ]
        );
        assert_eq!(m.last().unwrap().id, IDM_VIEW_HIDELINES);
    }

    #[test]
    fn items_as_notepad_plus_plus_reads_them() {
        let m = editor(
            r#"<Item id="0"/>
            <Item MenuEntryName='edit' MenuItemName = 'CUT' ItemNameAs="&R&&D > &quot;x&quot;"/>
            <Item id="42002" MenuEntryName="Edit" MenuItemName="Cut"/>
            <Item/> <Item MenuEntryName="Edit"/> <Item id="-1"/>
            <!-- <Item id="42005"/> -- not this -->
            <Item id="0"/><Item id="0"/>
            <Item MenuEntryName="Edit" MenuItemName="Read-Only on Current Document"/>
            <Item id="44048"/>
            <Item MenuEntryName="File" MenuItemName="Cut"/>
            <Item id="0"/>"#,
        );
        let got: Vec<_> = m.iter().map(|e| (e.id, e.title.as_str())).collect();
        assert_eq!(
            got[..3],
            [
                (IDM_EDIT_CUT, "R&D > \"x\""),
                (IDM_EDIT_COPY, "Copy"),
                (0, "")
            ]
        );
        assert_eq!(got[3].0, IDM_EDIT_TOGGLEREADONLY);
        assert_eq!(got[4].0, 44048);
        assert_eq!(got.len(), 5, "{got:?}");
    }

    #[test]
    fn faults_are_told() {
        let at = parse("<NotepadPlus>\n<!--\n-->\n<Item id=0/>", EDITOR).unwrap_err();
        assert!(at.contains("4:"), "{at}");
        for xml in [
            "",
            "<NotepadPlus/>",
            "<NotepadPlus><ScintillaContextMenu/></NotepadPlus>",
            "<NotepadPlus><!-- </NotepadPlus>",
        ] {
            assert!(parse(xml, EDITOR).is_err(), "{xml}");
        }
    }

    #[test]
    fn names_of_plugins_and_menus() {
        let plugin = Target::Plugin("Compare".into(), "Set as &First".into());
        assert!(plugin.is("Plugins: Compare", "Set as First", 1));
        assert!(plugin.is("Plugins: Compare: More", "Set as First...", 1));
        assert!(!plugin.is("Plugins: ComparePlus", "Set as First", 1));
        let own = Target::Menu("Macro".into(), "a: b".into());
        assert!(own.is("Macro", "a: b", 20000));
        assert!(!own.is("Run", "a: b", 20000));
    }

    #[test]
    fn tab_menu_has_every_command() {
        let m = default_tab().fixed();
        assert_eq!(m[0].id, IDM_FILE_CLOSE);
        assert_eq!(m.iter().filter(|e| e.id != 0).count(), 35);
        assert!(m.iter().any(|e| e.title == "Read-Only in NotepadEX"));
        for (command, ..) in tables::TAB_CONTEXT_MENU.iter().filter(|t| !t.0.is_empty()) {
            assert!(resources::command_id(command).is_some(), "{command}");
        }
    }
}
