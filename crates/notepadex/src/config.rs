//! `config.xml`: the settings that outlive a launch.
//!
//! Notepad++ keeps its Preferences and the View menu's toggles in
//! `%APPDATA%\Notepad++\config.xml`. NotepadEX keeps them in `config.xml` of
//! its own settings folder ([`crate::app::config_dir`]; the browser's storage
//! in the web app), in the same shape:
//!
//! ```xml
//! <NotepadPlus>
//!   <GUIConfigs>
//!     <GUIConfig name="ScintillaPrimaryView" Wrap="yes" whiteSpaceShow="hide" ... />
//!   </GUIConfigs>
//!   <Preferences>
//!     <Page name="General">
//!       <Check id="IDC_CHECK_HIDESTATUSBAR" value="yes" />
//!       <Text id="radio:IDC_RADIO_..." value="IDC_RADIO_..." />
//!       <Select id="IDC_COMBO_..." value="2" />
//!       <Slider id="IDC_..._SLIDER" value="40" />
//!     </Page>
//!   </Preferences>
//! </NotepadPlus>
//! ```
//!
//! * `GUIConfigs` holds what has a Notepad++ name, with Notepad++'s
//!   attribute names and values (see [`VIEW`]).
//! * `Preferences` holds every control of every Preferences page, by the
//!   control's resource id: whatever a page shows is what comes back at the
//!   next launch. Only values that differ from the defaults are written, so
//!   a default changed in a later version reaches everyone who left it alone.
//!
//! # How a setting is bound
//!
//! A Preferences control needs nothing more than to be drawn: its value
//! lives in its page's [`DialogState`](crate::dialog::DialogState), and
//! [`Config::autosave`] notices the change and writes it. Code that acts on a
//! setting reads it from there, every time it needs it:
//!
//! ```ignore
//! let page = app.dialogs.preference_page("Editing 1");
//! let blink = page.checked("IDC_CHECK_CARETBLINK");
//! ```
//!
//! and its Notepad++ default goes in `preference_defaults` (dialogs.rs).
//! Settings outside the Preferences dialog are fields of [`App`]: add them
//! to [`VIEW`] (or a table like it) with their Notepad++ `GUIConfig`
//! attribute, a getter and a setter.
//!
//! Every window is a process of its own. A save writes only the values this
//! window changed since its last save, over what is on disk then, so two
//! windows do not undo each other's changes.

use crate::app::App;
use crate::dialog::DialogState;
use crate::dialogs::PREFERENCE_PAGES;
use crate::power_mode::Effect;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

pub const FILE: &str = "config.xml";

/// The settings, flattened: `GUIConfig/<name>/<attribute>` and
/// `Preferences/<page>/<Check|Text|Select|Slider>/<control id>`.
pub type Values = BTreeMap<String, String>;

/// How soon after a change it is written.
const SAVE_DELAY: f64 = 0.4;

/// How soon a change that could not be written is tried again.
const RETRY: f64 = 10.0;

/// The settings are read this often at most while frames follow each other:
/// all of them take as long as a good part of a frame.
const LOOK: f64 = 0.2;

/// `config.xml` as this window knows it.
#[derive(Default)]
pub struct Config {
    /// The values as this window last read or wrote them.
    saved: Values,
    /// The values that come from no file: Notepad++'s defaults.
    defaults: Values,
    /// A change is waiting to be written, since this time (one to come
    /// after a write that failed).
    pending_since: Option<f64>,
    /// When the settings were looked at last.
    looked: Option<f64>,
    /// What another thread writes now.
    writing: Option<Writing>,
    /// `settings.json` as it was last taken over, and what it sets of these
    /// values. They are not `config.xml`'s: a change of one goes there.
    json: Rc<serde_json::Value>,
    over: Values,
    /// `over` is to be made again.
    look_again: bool,
}

/// Changed values on their way into the file.
struct Writing {
    done: std::sync::mpsc::Receiver<std::io::Result<()>>,
    /// Those values as they were before: they are still to be written when
    /// this fails.
    before: Vec<(String, Option<String>)>,
}

fn yes_no(v: bool) -> &'static str {
    if v {
        "yes"
    } else {
        "no"
    }
}

fn show_hide(v: bool) -> &'static str {
    if v {
        "show"
    } else {
        "hide"
    }
}

pub fn is_true(v: &str) -> bool {
    matches!(v, "yes" | "show" | "true" | "1")
}

/// A setting of the window with a Notepad++ `GUIConfig` attribute.
pub struct Setting {
    pub gui_config: &'static str,
    pub attribute: &'static str,
    pub get: fn(&App) -> String,
    pub set: fn(&mut App, &str),
}

/// The View menu's toggles, as Notepad++ keeps them in
/// `<GUIConfig name="ScintillaPrimaryView">`.
pub const VIEW: &[Setting] = &[
    // the look of Preferences (crate::prefs_styles)
    Setting {
        gui_config: "NotepadEXView",
        attribute: "preferencesStyle",
        get: |a| (a.prefs_style.style as usize).to_string(),
        set: |a, v| a.prefs_style.style = crate::prefs_styles::Style::read(v),
    },
    // what the Print window was set to (crate::print_setup)
    Setting {
        gui_config: "NotepadEXView",
        attribute: "printing",
        get: |a| a.print_ui.setup.value(),
        set: |a, v| a.print_ui.setup = crate::print_setup::Setup::read(v),
    },
    // the setup of the first start was there (crate::setup)
    Setting {
        gui_config: "NotepadEXView",
        attribute: "setupDone",
        get: |a| yes_no(a.setup.done).into(),
        set: |a, v| a.setup.done = is_true(v),
    },
    // the Search results window's context menu (Notepad++'s FinderConfig)
    Setting {
        gui_config: "FinderConfig",
        attribute: "wrappedLines",
        get: |a| yes_no(a.find_results.main.wrap).into(),
        set: |a, v| a.find_results.main.wrap = is_true(v),
    },
    Setting {
        gui_config: "FinderConfig",
        attribute: "purgeBeforeEverySearch",
        get: |a| yes_no(a.find_results.main.purge).into(),
        set: |a, v| a.find_results.main.purge = is_true(v),
    },
    // the box beside Replace All in All Opened Documents
    Setting {
        gui_config: "Searching",
        attribute: "confirmReplaceInAllOpenDocs",
        get: |a| yes_no(a.dialogs.find.checked("IDC_CONFIRMREPLACEOPENDOCS")).into(),
        set: |a, v| {
            let find = &mut a.dialogs.find;
            find.set_checked("IDC_CONFIRMREPLACEOPENDOCS", is_true(v));
        },
    },
    // the Function List's Preferences button
    Setting {
        gui_config: "MISC",
        attribute: "sortFunctionList",
        get: |a| yes_no(a.panels.function_list.sort_by_default).into(),
        set: |a, v| a.panels.function_list.sort_by_default = is_true(v),
    },
    Setting {
        gui_config: "ScintillaPrimaryView",
        attribute: "Wrap",
        get: |a| yes_no(a.settings.word_wrap).into(),
        set: |a, v| a.settings.word_wrap = is_true(v),
    },
    // beyond Notepad++: View > Word Wrap Column
    Setting {
        gui_config: "ScintillaPrimaryView",
        attribute: "wrapColumn",
        get: |a| a.settings.wrap.column.to_string(),
        set: |a, v| a.settings.wrap.column = crate::wrap_column::parse_column(v).unwrap_or(0),
    },
    Setting {
        gui_config: "ScintillaPrimaryView",
        attribute: "wrapColumnRuler",
        get: |a| yes_no(a.settings.wrap.ruler).into(),
        set: |a, v| a.settings.wrap.ruler = is_true(v),
    },
    Setting {
        gui_config: "ScintillaPrimaryView",
        attribute: "wrapColumnCenter",
        get: |a| yes_no(a.settings.wrap.center).into(),
        set: |a, v| a.settings.wrap.center = is_true(v),
    },
    Setting {
        gui_config: "ScintillaPrimaryView",
        attribute: "whiteSpaceShow",
        get: |a| show_hide(a.settings.show_whitespace).into(),
        set: |a, v| a.settings.show_whitespace = is_true(v),
    },
    Setting {
        gui_config: "ScintillaPrimaryView",
        attribute: "eolShow",
        get: |a| show_hide(a.settings.show_eol).into(),
        set: |a, v| a.settings.show_eol = is_true(v),
    },
    Setting {
        gui_config: "ScintillaPrimaryView",
        attribute: "npcShow",
        get: |a| show_hide(a.settings.show_npc).into(),
        set: |a, v| a.settings.show_npc = is_true(v),
    },
    Setting {
        gui_config: "ScintillaPrimaryView",
        attribute: "ccShow",
        get: |a| yes_no(a.settings.show_cc).into(),
        set: |a, v| a.settings.show_cc = is_true(v),
    },
    Setting {
        gui_config: "ScintillaPrimaryView",
        attribute: "indentGuideLine",
        get: |a| show_hide(a.settings.indent_guides).into(),
        set: |a, v| a.settings.indent_guides = is_true(v),
    },
    Setting {
        gui_config: "ScintillaPrimaryView",
        attribute: "wrapSymbolShow",
        get: |a| show_hide(a.settings.wrap_symbol).into(),
        set: |a, v| a.settings.wrap_symbol = is_true(v),
    },
    Setting {
        gui_config: "ScintillaPrimaryView",
        attribute: "zoomSync",
        get: |a| yes_no(a.modes.zoom_sync).into(),
        set: |a, v| a.modes.zoom_sync = is_true(v),
    },
    // Notepad++'s zoom is points added to the font size, -10 to 20
    Setting {
        gui_config: "ScintillaPrimaryView",
        attribute: "zoom",
        get: |a| format!("{}", a.zoom.round() as i32),
        set: |a, v| {
            if let Ok(z) = v.trim().parse::<i32>() {
                a.zoom = z.clamp(-10, 20) as f32;
                a.settings.font_size = a.editor_font_size();
            }
        },
    },
    // NotepadEX's own: the zoom of the terminals, counted as the editor's
    Setting {
        gui_config: "NotepadEXView",
        attribute: "terminalZoom",
        get: |a| a.terminal_zoom.to_string(),
        set: |a, v| {
            if let Ok(z) = v.trim().parse::<i32>() {
                let range = crate::terminal::ZOOM;
                a.terminal_zoom = z.clamp(*range.start(), *range.end());
            }
        },
    },
    // NotepadEX's own: View > Interface Zoom (crate::interface_zoom)
    Setting {
        gui_config: "NotepadEXView",
        attribute: "interfaceZoom",
        get: |a| a.interface_zoom.to_string(),
        set: |a, v| {
            if let Some(z) = crate::interface_zoom::read(v) {
                a.interface_zoom = z;
            }
        },
    },
    // whether the zooms were chosen with the system's text size counted in
    // (crate::interface_zoom::stored_follow)
    Setting {
        gui_config: "NotepadEXView",
        attribute: crate::interface_zoom::KNOWS,
        get: |a| {
            let larger = a.interface_zoom > crate::interface_zoom::DEFAULT || a.zoom > 0.0;
            yes_no(larger).into()
        },
        set: |_, _| {},
    },
    // NotepadEX's own: View > Synchronize Vertical / Horizontal Scrolling
    Setting {
        gui_config: "NotepadEXView",
        attribute: "syncScrollV",
        get: |a| yes_no(a.sync_scroll.0).into(),
        set: |a, v| a.sync_scroll.0 = is_true(v),
    },
    // the open panels (restored as Multi-Instance & Date > Panel State says)
    Setting {
        gui_config: "NotepadEXView",
        attribute: "panels",
        get: crate::prefs::panels_value,
        set: crate::prefs::panels_restore,
    },
    // the Explorer's sections (crate::explorer)
    Setting {
        gui_config: "NotepadEXView",
        attribute: "explorer",
        get: |a| a.panels.explorer.value(),
        set: |a, v| a.panels.explorer.restore(v),
    },
    // the Explorer's folders, as Notepad++ keeps Folder as Workspace's
    // roots in its session
    Setting {
        gui_config: "NotepadEXView",
        attribute: "explorerFolders",
        // a window with folders of its own keeps them in its session
        get: |a| match &a.session.shared_folders {
            Some(shared) => shared.clone(),
            None => folders_value(a),
        },
        set: |a, v| {
            a.panels.folders = v
                .split('|')
                .filter(|p| !p.is_empty())
                .map(std::path::PathBuf::from)
                // (one on a drive that does not answer may be there)
                .filter(|p| crate::drives::is_dir(p) != Some(false))
                .collect();
        },
    },
    // the sizes of the plugin panels' docks and floating frames
    // (Notepad++'s DockingManager)
    Setting {
        gui_config: "DockingManager",
        attribute: "leftWidth",
        get: |a| a.npp.docking.size_value(0),
        set: |a, v| a.npp.docking.set_size(0, v),
    },
    Setting {
        gui_config: "DockingManager",
        attribute: "rightWidth",
        get: |a| a.npp.docking.size_value(1),
        set: |a, v| a.npp.docking.set_size(1, v),
    },
    Setting {
        gui_config: "DockingManager",
        attribute: "topHeight",
        get: |a| a.npp.docking.size_value(2),
        set: |a, v| a.npp.docking.set_size(2, v),
    },
    Setting {
        gui_config: "DockingManager",
        attribute: "bottomHeight",
        get: |a| a.npp.docking.size_value(3),
        set: |a, v| a.npp.docking.set_size(3, v),
    },
    Setting {
        gui_config: "DockingManager",
        attribute: "floatingWindows",
        get: |a| a.npp.docking.floats_value(),
        set: |a, v| a.npp.docking.set_floats(v),
    },
    // the panels of Notepad++ plugins that are open (Notepad++'s PluginDlg)
    Setting {
        gui_config: "DockingManager",
        attribute: "openPluginPanels",
        get: |a| a.npp.open_panels_value(),
        set: |a, v| a.npp.docking.reopen = Some(v.to_string()).filter(|v| !v.is_empty()),
    },
    // where the panels are docked, or float (crate::dock)
    Setting {
        gui_config: "NotepadEXView",
        attribute: "docking",
        get: |a| a.panels.dock.value(),
        set: |a, v| a.panels.dock.restore(v),
    },
    // Preferences > General > Localization (Notepad++ copies the file to
    // nativeLang.xml; NotepadEX keeps its name)
    Setting {
        gui_config: "NotepadEXView",
        attribute: "localization",
        get: |a| a.localization.clone(),
        set: |a, v| {
            a.localization = v.to_string();
            crate::native_lang::set(Some(v));
        },
    },
    // the page the Help Book was left at (crate::help)
    Setting {
        gui_config: "NotepadEXView",
        attribute: "helpPage",
        get: |a| crate::help::page(a),
        set: |a, v| crate::help::set_page(a, v),
    },
    // Edit > Format on Save (crate::formatters)
    Setting {
        gui_config: "NotepadEXView",
        attribute: "formatOnSave",
        get: |a| yes_no(a.formatters.on_save).into(),
        set: |a, v| a.formatters.on_save = is_true(v),
    },
    // Run > Tests > Run Affected Tests on Save (crate::test_explorer)
    Setting {
        gui_config: "NotepadEXView",
        attribute: "testsOnSave",
        get: |a| yes_no(a.tests.on_save).into(),
        set: |a, v| a.tests.on_save = is_true(v),
    },
    // View > Image Viewer (crate::image_view)
    Setting {
        gui_config: "NotepadEXView",
        attribute: "imageViewer",
        get: |a| yes_no(a.images.enabled).into(),
        set: |a, v| a.images.enabled = is_true(v),
    },
    // View > PDF Viewer (crate::pdf_view)
    Setting {
        gui_config: "NotepadEXView",
        attribute: "pdfViewer",
        get: |a| yes_no(a.pdfs.enabled).into(),
        set: |a, v| a.pdfs.enabled = is_true(v),
    },
    // the panel with the contents, comments and thumbnails of a PDF
    Setting {
        gui_config: "NotepadEXView",
        attribute: "pdfPanel",
        get: |a| crate::pdf_view::sidebar_setting(a).into(),
        set: |a, v| a.pdfs.sidebar = (v != "auto").then(|| is_true(v)),
    },
    Setting {
        gui_config: "NotepadEXView",
        attribute: "pdfPanelShows",
        get: |a| crate::pdf_view::side_setting(a).into(),
        set: |a, v| crate::pdf_view::set_side(a, v),
    },
    Setting {
        gui_config: "NotepadEXView",
        attribute: "pdfPaper",
        get: |a| crate::pdf_view::paper_setting(a).into(),
        set: |a, v| crate::pdf_view::set_paper(a, v),
    },
    Setting {
        gui_config: "NotepadEXView",
        attribute: "pdfSpread",
        get: |a| crate::pdf_view::spread_setting(a).into(),
        set: |a, v| crate::pdf_view::set_spread(a, v),
    },
    Setting {
        gui_config: "NotepadEXView",
        attribute: "pdfTextCursor",
        get: |a| yes_no(a.pdfs.cursor).into(),
        set: |a, v| a.pdfs.cursor = is_true(v),
    },
    // View > Live Markdown Editing (crate::live_markdown)
    Setting {
        gui_config: "NotepadEXView",
        attribute: "liveMarkdown",
        get: |a| yes_no(a.live_markdown.on).into(),
        set: |a, v| a.live_markdown.on = is_true(v),
    },
    Setting {
        gui_config: "NotepadEXView",
        attribute: "liveMarkdownWrap",
        get: |a| yes_no(a.live_markdown.wrap).into(),
        set: |a, v| a.live_markdown.wrap = is_true(v),
    },
    Setting {
        gui_config: "NotepadEXView",
        attribute: "liveMarkdownBar",
        get: |a| yes_no(a.live_markdown.bar).into(),
        set: |a, v| a.live_markdown.bar = is_true(v),
    },
    // the fonts chosen in its formatting bar (crate::doc_font)
    Setting {
        gui_config: "NotepadEXView",
        attribute: "markdownFonts",
        get: |a| a.live_markdown.fonts.files_value(),
        set: |a, v| a.live_markdown.fonts.read_files(v),
    },
    Setting {
        gui_config: "NotepadEXView",
        attribute: "markdownRecentFonts",
        get: |a| a.live_markdown.fonts.recent_value(),
        set: |a, v| a.live_markdown.fonts.read_recent(v),
    },
    // Settings > Customize Toolbar (crate::toolbar)
    Setting {
        gui_config: "NotepadEXToolbar",
        attribute: "buttons",
        get: |a| a.bar.layout.items_value(),
        set: |a, v| a.bar.layout.read_items(v),
    },
    Setting {
        gui_config: "NotepadEXToolbar",
        attribute: "hiddenPlugins",
        get: |a| crate::toolbar::set_value(&a.bar.layout.plugins_off),
        set: |a, v| a.bar.layout.plugins_off = crate::toolbar::read_set(v),
    },
    Setting {
        gui_config: "NotepadEXToolbar",
        attribute: "removedPluginButtons",
        get: |a| crate::toolbar::set_value(&a.bar.layout.removed),
        set: |a, v| a.bar.layout.removed = crate::toolbar::read_set(v),
    },
    // View > Breadcrumbs (crate::breadcrumbs)
    Setting {
        gui_config: "NotepadEXView",
        attribute: "breadcrumbs",
        get: |a| yes_no(a.breadcrumbs.show).into(),
        set: |a, v| a.breadcrumbs.show = is_true(v),
    },
    // View > Sticky Scroll, Minimap and Scroll Bar Marks (crate::sticky,
    // crate::minimap)
    Setting {
        gui_config: "NotepadEXView",
        attribute: "stickyScroll",
        get: |a| yes_no(a.settings.sticky_scroll).into(),
        set: |a, v| a.settings.sticky_scroll = is_true(v),
    },
    Setting {
        gui_config: "NotepadEXView",
        attribute: "minimap",
        get: |a| yes_no(a.settings.minimap).into(),
        set: |a, v| a.settings.minimap = is_true(v),
    },
    Setting {
        gui_config: "NotepadEXView",
        attribute: "scrollBarMarks",
        get: |a| yes_no(a.settings.scroll_marks).into(),
        set: |a, v| a.settings.scroll_marks = is_true(v),
    },
    // View > Compare: how it looks (crate::compare)
    Setting {
        gui_config: "NotepadEXView",
        attribute: "compareModern",
        get: |a| yes_no(a.compare_look.modern).into(),
        set: |a, v| a.compare_look.modern = is_true(v),
    },
    Setting {
        gui_config: "NotepadEXView",
        attribute: "compareUnified",
        get: |a| yes_no(a.compare_look.unified).into(),
        set: |a, v| a.compare_look.unified = is_true(v),
    },
    Setting {
        gui_config: "NotepadEXView",
        attribute: "compareHideUnchanged",
        get: |a| yes_no(a.compare_look.hide_same).into(),
        set: |a, v| a.compare_look.hide_same = is_true(v),
    },
    // View > Hide Passwords and Keys (crate::conceal)
    Setting {
        gui_config: "NotepadEXView",
        attribute: "hideSecrets",
        get: |a| yes_no(a.hide_secrets).into(),
        set: |a, v| a.hide_secrets = is_true(v),
    },
    // View > Typewriter Mode (crate::zen)
    Setting {
        gui_config: "NotepadEXView",
        attribute: "typewriter",
        get: |a| yes_no(a.settings.typewriter).into(),
        set: |a, v| a.settings.typewriter = is_true(v),
    },
    // Plugins > Pixel Cats (crate::pixel_cats)
    Setting {
        gui_config: "NotepadEXView",
        attribute: "pixelCats",
        get: |a| a.settings.cats.look.number().to_string(),
        set: |a, v| a.settings.cats.look = crate::pixel_cats::Look::read(v),
    },
    Setting {
        gui_config: "NotepadEXView",
        attribute: "pixelCatsRun",
        get: |a| yes_no(a.settings.cats.run).into(),
        set: |a, v| a.settings.cats.run = is_true(v),
    },
    Setting {
        gui_config: "NotepadEXView",
        attribute: "pixelCatsCalm",
        get: |a| yes_no(a.settings.cats.calm).into(),
        set: |a, v| a.settings.cats.calm = is_true(v),
    },
    // Plugins > Power Mode Effects (crate::power_mode)
    Setting {
        gui_config: "NotepadEXView",
        attribute: "powerMode",
        get: |a| yes_no(a.settings.power.on).into(),
        set: |a, v| a.settings.power.on = is_true(v),
    },
    Setting {
        gui_config: "NotepadEXView",
        attribute: "powerModeShake",
        get: |a| yes_no(a.settings.power.has(Effect::Shake)).into(),
        set: |a, v| a.settings.power.set(Effect::Shake, is_true(v)),
    },
    Setting {
        gui_config: "NotepadEXView",
        attribute: "powerModeSparks",
        get: |a| yes_no(a.settings.power.has(Effect::Sparks)).into(),
        set: |a, v| a.settings.power.set(Effect::Sparks, is_true(v)),
    },
    Setting {
        gui_config: "NotepadEXView",
        attribute: "powerModeExplosions",
        get: |a| yes_no(a.settings.power.has(Effect::Explosions)).into(),
        set: |a, v| a.settings.power.set(Effect::Explosions, is_true(v)),
    },
    Setting {
        gui_config: "NotepadEXView",
        attribute: "powerModeShockwaves",
        get: |a| yes_no(a.settings.power.has(Effect::Shockwaves)).into(),
        set: |a, v| a.settings.power.set(Effect::Shockwaves, is_true(v)),
    },
    Setting {
        gui_config: "NotepadEXView",
        attribute: "powerModeFlames",
        get: |a| yes_no(a.settings.power.has(Effect::Flames)).into(),
        set: |a, v| a.settings.power.set(Effect::Flames, is_true(v)),
    },
    Setting {
        gui_config: "NotepadEXView",
        attribute: "powerModeFireworks",
        get: |a| yes_no(a.settings.power.has(Effect::Fireworks)).into(),
        set: |a, v| a.settings.power.set(Effect::Fireworks, is_true(v)),
    },
    Setting {
        gui_config: "NotepadEXView",
        attribute: "powerModeConfetti",
        get: |a| yes_no(a.settings.power.has(Effect::Confetti)).into(),
        set: |a, v| a.settings.power.set(Effect::Confetti, is_true(v)),
    },
    Setting {
        gui_config: "NotepadEXView",
        attribute: "powerModeCombo",
        get: |a| yes_no(a.settings.power.has(Effect::Combo)).into(),
        set: |a, v| a.settings.power.set(Effect::Combo, is_true(v)),
    },
    Setting {
        gui_config: "NotepadEXView",
        attribute: "powerModeFiesta",
        get: |a| yes_no(a.settings.power.has(Effect::Fiesta)).into(),
        set: |a, v| a.settings.power.set(Effect::Fiesta, is_true(v)),
    },
    // the message about their power was shown (crate::frame_rate)
    Setting {
        gui_config: "NotepadEXView",
        attribute: "powerUseTold",
        get: |a| yes_no(a.frame_rate.told).into(),
        set: |a, v| a.frame_rate.told = is_true(v),
    },
    // View > Graph View (crate::notes_graph)
    Setting {
        gui_config: "NotepadEXView",
        attribute: "graph",
        get: |a| a.wiki.graph.opts.value(),
        set: |a, v| a.wiki.graph.opts = crate::notes_graph::Options::read(v),
    },
    // View > Git > Inline Blame (crate::git)
    Setting {
        gui_config: "NotepadEXView",
        attribute: "gitInlineBlame",
        get: |a| yes_no(!a.git.blame_off).into(),
        set: |a, v| a.git.blame_off = !is_true(v),
    },
    // the Git Panel and Git Settings (crate::git::prefs)
    Setting {
        gui_config: "NotepadEXView",
        attribute: "gitPanel",
        get: |a| a.git.prefs.value(),
        set: |a, v| a.git.prefs = crate::git::prefs::Prefs::read(v),
    },
    Setting {
        gui_config: "NotepadEXView",
        attribute: "syncScrollH",
        get: |a| yes_no(a.sync_scroll.1).into(),
        set: |a, v| a.sync_scroll.1 = is_true(v),
    },
];

/// Not kept: the program's own marks (`<id>#disabled`, `#...`) and texts
/// it writes itself, such as the date format preview.
/// The indentation of each language, the languages switched off, the dialog
/// font and the customized colours are stored under such names too, and are
/// kept.
fn kept(id: &str) -> bool {
    if id.contains('#') {
        return id.starts_with("#tab:")
            || id == "#disabled_langs"
            || id == crate::window_prefs::FONT_CHOSEN
            || id == crate::font_prefs::CHOSEN
            || id.ends_with("#picker");
    }
    !crate::prefs::COMPUTED.contains(&id) && !crate::integrations::is_password(id)
}

/// The page, the kind of control and the control of a `Preferences/...`
/// key. A page's title can have slashes: "Margins/Border/Edge".
pub fn split_preference(key: &str) -> Option<(&str, &str, &str)> {
    let rest = key.strip_prefix("Preferences/")?;
    let (title, control) = PREFERENCE_PAGES
        .iter()
        .find_map(|(t, _)| Some((*t, rest.strip_prefix(t)?.strip_prefix('/')?)))
        .or_else(|| rest.split_once('/'))?;
    let (kind, id) = control.split_once('/')?;
    Some((title, kind, id))
}

/// Every persisted value of a Preferences page.
fn page_values(title: &str, page: &DialogState, out: &mut Values) {
    // the theme's font on the Fonts page is shown, not set
    let page = &*crate::font_prefs::stored(title, page);
    for (id, v) in page.checks.iter().filter(|(id, _)| kept(id)) {
        out.insert(format!("Preferences/{title}/Check/{id}"), yes_no(*v).into());
    }
    for (id, v) in page.texts.iter().filter(|(id, _)| kept(id)) {
        out.insert(format!("Preferences/{title}/Text/{id}"), v.clone());
    }
    for (id, v) in page.selected.iter().filter(|(id, _)| kept(id)) {
        out.insert(format!("Preferences/{title}/Select/{id}"), v.to_string());
    }
    for (id, v) in &page.sliders {
        out.insert(format!("Preferences/{title}/Slider/{id}"), format!("{v}"));
    }
}

/// Every persisted value of the Preferences pages.
pub fn dialog_values(dialogs: &crate::dialogs::Dialogs) -> Values {
    let mut out = Values::new();
    for (i, (title, _)) in PREFERENCE_PAGES.iter().enumerate() {
        page_values(title, &dialogs.preference_pages()[i], &mut out);
    }
    out
}

/// Whether a key is of a setting there is: a row of [`VIEW`], or a control
/// of a Preferences page. For the tests of what writes keys by hand.
#[cfg(test)]
pub fn is_known_key(key: &str) -> bool {
    if let Some(rest) = key.strip_prefix("GUIConfig/") {
        return VIEW
            .iter()
            .any(|s| rest.split_once('/') == Some((s.gui_config, s.attribute)));
    }
    let Some((page, _, id)) = split_preference(key) else {
        return false;
    };
    let id = id.strip_prefix("radio:").unwrap_or(id);
    let id = id.strip_suffix("#picker").unwrap_or(id);
    let pages = PREFERENCE_PAGES.iter().filter(|(t, _)| *t == page);
    let mut dialogs = pages.map(|(_, d)| crate::resources::dialog(d));
    id.starts_with('#')
        || id == crate::window_prefs::FONT_CHOSEN
        || id == crate::font_prefs::CHOSEN
        || id == crate::window_prefs::TOOLBAR_PICKER
        || dialogs.any(|d| d.control(id).is_some())
}

/// Every persisted value of the window's own settings (not Preferences).
fn view_values(app: &App) -> Values {
    VIEW.iter()
        .map(|s| {
            (
                format!("GUIConfig/{}/{}", s.gui_config, s.attribute),
                (s.get)(app),
            )
        })
        .collect()
}

/// Every persisted value of the window.
pub fn snapshot(app: &App) -> Values {
    let mut out = dialog_values(&app.dialogs);
    out.extend(view_values(app));
    out
}

/// The stored settings of the profile in use, with what its `settings.json`
/// sets over them; none when there is neither yet.
pub fn read() -> Values {
    let mut all = read_for(&crate::profiles::active());
    all.extend(overlay(&crate::settings_json::root()));
    all
}

fn overlay(root: &serde_json::Value) -> Values {
    crate::settings_json::prefs::overlay(root)
}

/// The stored settings of a profile: its own `config.xml` for the parts
/// that belong to it, the shared one for the rest.
pub fn read_for(profile: &crate::profiles::Profile) -> Values {
    let shared = read_file(FILE);
    if profile.is_default() {
        return shared;
    }
    profile.merge(shared, read_file(&profile.file(FILE)))
}

/// One `config.xml`, by its name relative to the settings folder; its newest
/// good copy while it cannot be read ([`crate::good_copies`]).
pub fn read_file(name: &str) -> Values {
    crate::later::finish(crate::later::COMMAND);
    crate::good_copies::read(name)
        .map(|t| from_xml(&t))
        .unwrap_or_default()
}

/// Writes changed values (None: removed) into the files they belong to,
/// over what is there now. An error when that cannot be read.
pub fn write_changes(
    profile: &crate::profiles::Profile,
    changes: Vec<(String, Option<String>)>,
) -> std::io::Result<()> {
    // (in the order in which they were made)
    crate::later::finish(crate::later::COMMAND);
    let (own, shared): (Vec<_>, Vec<_>) =
        changes.into_iter().partition(|(k, _)| profile.owns_key(k));
    for (name, changes) in [(FILE.to_string(), shared), (profile.file(FILE), own)] {
        if changes.is_empty() {
            continue;
        }
        let mut disk = crate::good_copies::load(&name)?
            .map(|t| from_xml(&t))
            .unwrap_or_default();
        for (key, value) in changes {
            match value {
                Some(v) => {
                    disk.insert(key, v);
                }
                None => {
                    disk.remove(&key);
                }
            }
        }
        crate::app::write_raw(&name, &to_xml(&disk))?;
    }
    Ok(())
}

/// Sets the Preferences pages from stored values. It comes before the
/// window is built, so that the first frame already has the right theme.
pub fn apply_dialogs(dialogs: &mut crate::dialogs::Dialogs, stored: &Values) {
    for (key, value) in stored {
        let Some((title, kind, id)) = split_preference(key) else {
            continue;
        };
        let Some(i) = PREFERENCE_PAGES.iter().position(|(t, _)| *t == title) else {
            continue;
        };
        let page = &mut dialogs.preference_pages_mut()[i];
        match kind {
            // a list since 0.6.18, and off was not stored
            "Check" if id == "IDC_CHECK_SMOOTHFONT" => {
                if is_true(value) {
                    let list = crate::editing_prefs::SMOOTH_FONT;
                    page.selected.insert(list.to_string(), 2);
                }
            }
            "Check" => page.set_checked(id, is_true(value)),
            "Text" => page.set_text(id, value.as_str()),
            "Select" => {
                if let Ok(n) = value.parse() {
                    page.selected.insert(id.to_string(), n);
                }
            }
            "Slider" => {
                if let Ok(n) = value.parse::<f32>() {
                    page.sliders.insert(id.to_string(), n.clamp(0.0, 100.0));
                }
            }
            _ => {}
        }
    }
}

/// Sets the window's own settings (View toggles) from stored values.
pub fn apply_view(app: &mut App, stored: &Values) {
    for (key, value) in stored {
        let mut parts = key.splitn(3, '/');
        if let (Some("GUIConfig"), Some(name), Some(attr)) =
            (parts.next(), parts.next(), parts.next())
        {
            if let Some(s) = VIEW
                .iter()
                .find(|s| s.gui_config == name && s.attribute == attr)
            {
                (s.set)(app, value);
            }
        }
    }
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\t' => out.push_str("&#9;"),
            c if crate::good_copies::fits_xml(c) => out.push(c),
            _ => {}
        }
    }
    out
}

/// `config.xml` from flattened values.
pub fn to_xml(values: &Values) -> String {
    let mut gui: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    let mut pages: BTreeMap<&str, Vec<(&str, &str, &str)>> = BTreeMap::new();
    for (key, value) in values {
        if let Some((page, kind, id)) = split_preference(key) {
            pages.entry(page).or_default().push((kind, id, value));
            continue;
        }
        let parts: Vec<&str> = key.splitn(3, '/').collect();
        if let ["GUIConfig", name, attr] = parts.as_slice() {
            gui.entry(name).or_default().push((attr, value));
        }
    }
    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<NotepadPlus>\n");
    xml += "    <GUIConfigs>\n";
    for (name, attrs) in &gui {
        xml += &format!("        <GUIConfig name=\"{}\"", escape(name));
        for (attr, value) in attrs {
            xml += &format!(" {attr}=\"{}\"", escape(value));
        }
        xml += " />\n";
    }
    xml += "    </GUIConfigs>\n    <Preferences>\n";
    for (page, controls) in &pages {
        xml += &format!("        <Page name=\"{}\">\n", escape(page));
        for (kind, id, value) in controls {
            xml += &format!(
                "            <{kind} id=\"{}\" value=\"{}\" />\n",
                escape(id),
                escape(value)
            );
        }
        xml += "        </Page>\n";
    }
    xml += "    </Preferences>\n</NotepadPlus>\n";
    xml
}

/// Flattened values from `config.xml`; nothing from a file that does not
/// parse.
pub fn from_xml(text: &str) -> Values {
    let mut out = Values::new();
    let Ok(doc) = roxmltree::Document::parse(text) else {
        return out;
    };
    let root = doc.root_element();
    for section in root.children().filter(|n| n.is_element()) {
        match section.tag_name().name() {
            "GUIConfigs" => {
                for gc in section.children().filter(|n| n.has_tag_name("GUIConfig")) {
                    let Some(name) = gc.attribute("name") else {
                        continue;
                    };
                    for a in gc.attributes().filter(|a| a.name() != "name") {
                        out.insert(format!("GUIConfig/{name}/{}", a.name()), a.value().into());
                    }
                }
            }
            "Preferences" => {
                for page in section.children().filter(|n| n.has_tag_name("Page")) {
                    let Some(title) = page.attribute("name") else {
                        continue;
                    };
                    for c in page.children().filter(|n| n.is_element()) {
                        let (Some(id), Some(value)) = (c.attribute("id"), c.attribute("value"))
                        else {
                            continue;
                        };
                        let kind = c.tag_name().name();
                        out.insert(format!("Preferences/{title}/{kind}/{id}"), value.into());
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// The values that differ from `defaults`.
fn without_defaults(values: Values, defaults: &Values) -> Values {
    values
        .into_iter()
        .filter(|(k, v)| defaults.get(k) != Some(v))
        .collect()
}

/// The Explorer's folders of this window, as `config.xml` has them.
pub fn folders_value(app: &App) -> String {
    let folders = app.panels.folders.iter();
    folders
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join("|")
}

/// The Explorer's folders, in [`Values`].
pub const EXPLORER_FOLDERS: &str = "GUIConfig/NotepadEXView/explorerFolders";

/// True for values that belong to this device and are not synced to the
/// others (Settings Sync): the settings folder of Preferences > Cloud & Link,
/// the picture of Background Image, a file of this device,
/// and passwords, which only a `config.xml` of an earlier version has.
pub fn device_only(key: &str) -> bool {
    key.starts_with("Preferences/Cloud & Link/")
        || split_preference(key).is_some_and(|(_, _, id)| {
            id == crate::backdrop::EDITOR.path
                || id == crate::backdrop::TERMINAL.path
                || crate::integrations::is_password(id)
        })
}

/// `config.xml` as Settings Sync sends it: without the values of this
/// device alone. None when there is no `config.xml` that can be read.
pub fn synced_text() -> Option<String> {
    let values = crate::app::read_raw(FILE)
        .filter(|t| crate::good_copies::check(FILE, t).is_ok())
        .map(|t| from_xml(&t))?;
    Some(to_xml(
        &values
            .into_iter()
            .filter(|(k, _)| !device_only(k))
            .collect(),
    ))
}

/// A `config.xml` for the copies kept of it: without the tokens and the
/// address that let others in, which an earlier version left there.
pub fn without_secrets(text: &str) -> String {
    use crate::integrations::{PAGE, PASSWORDS};
    let secret = PASSWORDS.map(|(id, _)| format!("Preferences/{PAGE}/Text/{id}"));
    let mut values = from_xml(text);
    values.retain(|k, _| !secret.contains(k));
    to_xml(&values)
}

impl Config {
    /// Takes `config.xml` from another device (Settings Sync): writes it,
    /// keeping this device's own values, and applies it to the window.
    pub fn take_synced(app: &mut App, text: &str) -> std::io::Result<()> {
        crate::good_copies::check(FILE, text)?;
        let mut values: Values = from_xml(text)
            .into_iter()
            .filter(|(k, _)| !device_only(k))
            .collect();
        values.extend(read_file(FILE).into_iter().filter(|(k, _)| device_only(k)));
        crate::app::write_raw(FILE, &to_xml(&values))?;
        // the settings of the profile in use stay over the shared ones
        let mut all = app.config.defaults.clone();
        all.extend(read());
        apply_dialogs(&mut app.dialogs, &all);
        apply_view(app, &all);
        app.config.saved = without_defaults(snapshot(app), &app.config.defaults);
        app.config.pending_since = None;
        app.config.take_json(crate::settings_json::root());
        Ok(())
    }

    /// Puts the window in the state of the stored settings, as at a launch:
    /// after another profile was picked. The Explorer's folders are the
    /// window's, not the profile's, and stay.
    pub fn reapply(app: &mut App, ctx: &egui::Context) {
        let mut all = app.config.defaults.clone();
        all.extend(read());
        all.remove(EXPLORER_FOLDERS);
        for ((title, _), page) in PREFERENCE_PAGES
            .iter()
            .zip(app.dialogs.preference_pages_mut())
        {
            let has = |kind: &str, id: &str| {
                all.contains_key(&format!("Preferences/{title}/{kind}/{id}"))
            };
            page.checks.retain(|id, _| !kept(id) || has("Check", id));
            page.texts.retain(|id, _| !kept(id) || has("Text", id));
            page.selected.retain(|id, _| !kept(id) || has("Select", id));
            page.sliders.retain(|id, _| has("Slider", id));
            // lists filled with what is chosen selected, and the language
            // whose indentation the page shows
            page.items.remove("IDC_COMBO_DIALOG_FONT_NAME");
            page.texts.remove("#tab_shown");
        }
        app.panels.dock.reset();
        apply_dialogs(&mut app.dialogs, &all);
        apply_view(app, &all);
        crate::prefs::replace_panels(app);
        if let Some(i) = PREFERENCE_PAGES.iter().position(|(t, _)| *t == "General") {
            crate::native_lang::fill_combo(&mut app.dialogs.preference_pages_mut()[i]);
        }
        app.config.saved = without_defaults(snapshot(app), &app.config.defaults);
        app.config.pending_since = None;
        // the windows that hold what it sets for them
        let (old, new) = (app.config.json.clone(), crate::settings_json::root());
        app.config.take_json(new.clone());
        crate::settings_json::stores::changed(app, ctx, &old, &new);
    }

    /// Finishes reading `config.xml` once the window is built: its View
    /// toggles. `dialog_defaults` are the Preferences values from before
    /// [`apply_dialogs`]. Whatever the window holds now counts as saved, so
    /// a development hook (`NOTEPADEX_THEME`) is not written.
    pub fn finish(app: &mut App, stored: &Values, dialog_defaults: Values) {
        let mut defaults = dialog_defaults;
        defaults.extend(view_values(app));
        apply_view(app, stored);
        if !crate::interface_zoom::stored_follow(stored) {
            let page = app.dialogs.preference_page_mut("MISC.");
            page.set_checked(crate::interface_zoom::FOLLOW, false);
        }
        app.config = Config {
            saved: without_defaults(snapshot(app), &defaults),
            defaults,
            pending_since: None,
            ..Config::default()
        };
        app.config.take_json(crate::settings_json::root());
        crate::integrations::read_passwords(app);
    }

    /// `settings.json` is applied as it is now.
    fn take_json(&mut self, root: Rc<serde_json::Value>) {
        self.over = overlay(&root);
        self.json = root;
        self.look_again = false;
    }

    /// The value a setting has when nothing sets it.
    pub fn default_of(&self, key: &str) -> Option<&String> {
        self.defaults.get(key)
    }

    /// What `settings.json` says may mean something else now (a language
    /// came): it is looked at again in the next frame.
    pub fn look_again(&mut self) {
        self.look_again = true;
    }

    /// Once a frame: a `settings.json` that changed is applied. What it no
    /// longer sets goes back to `config.xml`'s value.
    pub fn follow_json(app: &mut App, ctx: &egui::Context) {
        let root = crate::settings_json::root();
        let old = app.config.json.clone();
        let same = Rc::ptr_eq(&old, &root);
        if same && !app.config.look_again {
            return;
        }
        if !same {
            crate::settings_json::stores::changed(app, ctx, &old, &root);
        }
        let before = std::mem::take(&mut app.config.over);
        app.config.take_json(root);
        let now = &app.config.over;
        let keys: Vec<String> = before
            .keys()
            .chain(now.keys())
            .filter(|k| before.get(*k) != now.get(*k))
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if !keys.is_empty() {
            Config::restore(app, &keys);
            ctx.request_repaint();
        }
    }

    /// Sets the settings `keys` as they are stored.
    fn restore(app: &mut App, keys: &[String]) {
        let mut stored = app.config.defaults.clone();
        stored.extend(read());
        stored.retain(|k, _| keys.contains(k));
        // a control without a value is as it is drawn
        for (title, kind, id) in keys.iter().filter_map(|k| split_preference(k)) {
            let Some(i) = PREFERENCE_PAGES.iter().position(|(t, _)| *t == title) else {
                continue;
            };
            let page = &mut app.dialogs.preference_pages_mut()[i];
            match kind {
                "Check" => drop(page.checks.remove(id)),
                "Text" => drop(page.texts.remove(id)),
                "Select" => drop(page.selected.remove(id)),
                _ => drop(page.sliders.remove(id)),
            }
            if id == crate::window_prefs::FONT_CHOSEN {
                // the list is filled again, with the font selected
                page.items.remove("IDC_COMBO_DIALOG_FONT_NAME");
            }
        }
        apply_dialogs(&mut app.dialogs, &stored);
        apply_view(app, &stored);
        if keys.iter().any(|k| k.ends_with("/localization")) {
            if let Some(i) = PREFERENCE_PAGES.iter().position(|(t, _)| *t == "General") {
                crate::native_lang::fill_combo(&mut app.dialogs.preference_pages_mut()[i]);
            }
        }
        let current = without_defaults(snapshot(app), &app.config.defaults);
        for key in keys {
            match current.get(key) {
                Some(v) => app.config.saved.insert(key.clone(), v.clone()),
                None => app.config.saved.remove(key),
            };
        }
    }

    /// Writes the changes of what `settings.json` sets there, and gives the
    /// others back.
    fn write_json(
        app: &mut App,
        changes: Vec<(String, Option<String>)>,
        now: f64,
    ) -> Vec<(String, Option<String>)> {
        let (json, xml): (Vec<_>, Vec<_>) = changes
            .into_iter()
            .partition(|(k, _)| app.config.over.contains_key(k));
        let defaults = &app.config.defaults;
        let set: Vec<_> = json
            .iter()
            .filter_map(|(k, v)| {
                let v = v.as_ref().or(defaults.get(k)).map(String::as_str);
                crate::settings_json::prefs::for_file(k, v)
            })
            .collect();
        if set.is_empty() {
            return xml;
        }
        match crate::settings_json::write(&set) {
            Ok(()) => app.config.take_json(crate::settings_json::root()),
            Err(e) => {
                app.status_message = Some((e, now + 8.0));
                let keys: Vec<String> = json.into_iter().map(|(k, _)| k).collect();
                Config::restore(app, &keys);
            }
        }
        xml
    }

    /// Writes the settings when they changed, a moment after the change.
    /// Call it once a frame; `closing` writes at once.
    pub fn autosave(app: &mut App, ctx: &egui::Context, closing: bool) {
        let now = ctx.input(|i| i.time);
        Config::written(app, now, closing);
        crate::integrations::store_passwords(app, ctx, closing);
        if let Some(left) = app.config.looked.map(|at| at + LOOK - now) {
            if !closing && left > 0.0 {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(left + 0.01));
                return;
            }
        }
        app.config.looked = Some(now);
        let current = without_defaults(snapshot(app), &app.config.defaults);
        if current == app.config.saved {
            app.config.pending_since = None;
            return;
        }
        if app.config.writing.is_some() {
            // (the window is drawn again when that is done)
            return;
        }
        let since = *app.config.pending_since.get_or_insert(now);
        if !closing && now - since < SAVE_DELAY {
            let left = since + SAVE_DELAY - now;
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
            return;
        }
        Config::write(app, ctx, current, now);
        if closing {
            Config::written(app, now, true);
        }
    }

    /// Writes what changed and was not written yet, before the window takes
    /// another profile.
    pub fn flush(app: &mut App, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        Config::written(app, now, true);
        let current = without_defaults(snapshot(app), &app.config.defaults);
        if current != app.config.saved {
            Config::write(app, ctx, current, now);
            Config::written(app, now, true);
        }
    }

    /// Takes in how writing went, once that is known. `wait`: now.
    fn written(app: &mut App, now: f64, wait: bool) {
        use std::sync::mpsc::TryRecvError;
        let Some(writing) = &app.config.writing else {
            return;
        };
        if wait {
            crate::later::finish(crate::later::COMMAND);
        }
        let done = match writing.done.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(std::io::Error::other("it was not written")),
            Ok(done) => done,
        };
        let Some(writing) = app.config.writing.take() else {
            return;
        };
        if let Err(e) = done {
            // they are still to be written
            for (key, value) in writing.before {
                match value {
                    Some(v) => app.config.saved.insert(key, v),
                    None => app.config.saved.remove(&key),
                };
            }
            app.config.pending_since = Some(now + RETRY);
            app.status_message = Some((format!("{FILE}: {e}"), now + 5.0));
        }
    }

    /// Only what this window changed, over what is on disk now. Another
    /// thread does it: the disk may take its time.
    fn write(app: &mut App, ctx: &egui::Context, current: Values, now: f64) {
        let saved = &app.config.saved;
        let keys: BTreeSet<&String> = saved.keys().chain(current.keys()).collect();
        let changes = keys
            .into_iter()
            .filter(|k| saved.get(*k) != current.get(*k))
            .map(|k| (k.clone(), current.get(k).cloned()))
            .collect();
        let before = std::mem::replace(&mut app.config.saved, current);
        app.config.pending_since = None;
        let changes = Config::write_json(app, changes, now);
        if changes.is_empty() {
            return;
        }
        let before = (changes.iter())
            .map(|(k, _)| (k.clone(), before.get(k).cloned()))
            .collect();
        let (send, done) = std::sync::mpsc::channel();
        app.config.writing = Some(Writing { done, before });
        let (profile, ctx) = (crate::profiles::active(), ctx.clone());
        crate::later::run(move || {
            let _ = send.send(write_changes(&profile, changes));
            ctx.request_repaint();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_round_trip() {
        let mut v = Values::new();
        v.insert("GUIConfig/ScintillaPrimaryView/Wrap".into(), "yes".into());
        v.insert("GUIConfig/ScintillaPrimaryView/zoom".into(), "-2".into());
        v.insert(
            "Preferences/General/Check/IDC_CHECK_HIDESTATUSBAR".into(),
            "yes".into(),
        );
        v.insert(
            "Preferences/Multi-Instance & Date/Text/IDC_DATETIMEFORMAT_EDIT".into(),
            "a \"b\" <c> & d\ne".into(),
        );
        v.insert(
            "Preferences/Print/Select/IDC_COMBO_HFONTSIZE".into(),
            "3".into(),
        );
        v.insert(
            "Preferences/Editing 1/Slider/IDC_CARETBLINKRATE_SLIDER".into(),
            "42.5".into(),
        );
        let xml = to_xml(&v);
        assert!(xml.contains("<GUIConfig name=\"ScintillaPrimaryView\""));
        assert!(!device_only(
            "Preferences/General/Check/IDC_CHECK_HIDESTATUSBAR"
        ));
        assert!(device_only(
            "Preferences/Cloud & Link/Text/IDC_CLOUDPATH_EDIT"
        ));
        assert!(device_only(
            "Preferences/Integrations/Text/IDC_INTEG_GIST_TOKEN_EDIT"
        ));
        assert!(device_only(
            "Preferences/Background Image/Text/IDC_BACKDROP_PATH_EDIT"
        ));
        assert!(!device_only(
            "Preferences/Integrations/Check/IDC_CHECK_INTEG_GIST_PUBLIC"
        ));
        assert_eq!(from_xml(&xml), v);
    }

    #[test]
    fn every_page_and_store_comes_back() {
        // a title with slashes in it, and the values kept under marks
        let mut d = crate::dialogs::Dialogs::new();
        let defaults = dialog_values(&d);
        let changes: Values = [
            (
                "Preferences/Margins/Border/Edge/Check/IDC_CHECK_LINENUMBERMARGE",
                "no",
            ),
            ("Preferences/Indentation/Text/#tab:default", "2 space -"),
            ("Preferences/Indentation/Text/#tab:python", ""),
            ("Preferences/Language/Text/#disabled_langs", "ada"),
            (
                "Preferences/General/Text/IDC_COMBO_DIALOG_FONT_NAME#chosen",
                "Inter",
            ),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        apply_dialogs(&mut d, &from_xml(&to_xml(&changes)));
        assert_eq!(without_defaults(dialog_values(&d), &defaults), changes);
        // written by an earlier version: the title cut at its first slash
        let old = r#"<NotepadPlus><Preferences><Page name="Margins">
            <Border id="Edge/Check/IDC_CHECK_LINENUMBERMARGE" value="no" />
            </Page></Preferences></NotepadPlus>"#;
        let mut d = crate::dialogs::Dialogs::new();
        apply_dialogs(&mut d, &from_xml(old));
        assert!(!d
            .preference_page("Margins/Border/Edge")
            .checked("IDC_CHECK_LINENUMBERMARGE"));
    }

    #[test]
    fn bad_file_gives_nothing() {
        assert!(from_xml("<NotepadPlus><GUIConfigs>").is_empty());
        assert!(from_xml("").is_empty());
    }

    #[test]
    fn reads_notepad_plus_plus_view_settings() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8" ?>
<NotepadPlus>
    <GUIConfigs>
        <GUIConfig name="ToolBar" visible="yes">standard</GUIConfig>
        <GUIConfig name="ScintillaPrimaryView" lineNumberMargin="show" Wrap="yes" eolShow="show" />
    </GUIConfigs>
</NotepadPlus>"#;
        let v = from_xml(xml);
        assert_eq!(v["GUIConfig/ScintillaPrimaryView/Wrap"], "yes");
        assert_eq!(v["GUIConfig/ScintillaPrimaryView/eolShow"], "show");
        assert_eq!(v["GUIConfig/ToolBar/visible"], "yes");
    }
}
