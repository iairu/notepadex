//! Main window: menu bar, toolbar, tab bar, editor and status bar.

use crate::dialogs::Dialogs;
use crate::editor::{self, EditorSettings, ViewState};
use crate::resources::{self, cmd};
use crate::roles::roles;
use crate::scroll_menu::{ResponseExt as _, UiExt as _};
use crate::shortcuts::shown;
use crate::tables;
use egui::{
    pos2, vec2, Align, Color32, FontId, Key, KeyboardShortcut, Layout, Modifiers, Rect, Sense,
    Stroke, TextureHandle, Ui, ViewportCommand,
};
use nex_core::Document;
use nex_rc::{strip_mnemonic, MenuItem};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

use crate::theme::Theme;

pub const APP_NAME: &str = "NotepadEX";
pub const DEFAULT_FONT_SIZE: f32 = 13.0;

/// The Save box Notepad++ shows when several unsaved documents close.
pub const SAVE_OR_NOT: &str = "IDD_DOSAVEORNOTBOX";
const IDC_DOSAVEORNOTTEXT: i32 = 1761;

/// The answers to "Save file ... ?".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveOrNot {
    Yes,
    No,
    Cancel,
    /// "Yes to all" (`IDRETRY`): saves this and every other queued document.
    YesToAll,
    /// "No to all" (`IDIGNORE`): discards the changes of the rest as well.
    NoToAll,
}

/// Pseudo command range used to activate the n-th open document.
pub const CMD_ACTIVATE_TAB: i32 = 1_000_000;

pub struct Tab {
    pub id: u64,
    pub doc: Document,
    pub view: ViewState,
    /// "new 1", "new 2"... for documents without a file.
    pub untitled: String,
    /// Pinned (Pin Tab): stays at the start of the tab bar.
    pub pinned: bool,
    /// View > Tab > Apply Color 1 to 5 (0 to 4).
    pub colour: Option<u8>,
    /// The view it is in, and its clone in the other view.
    pub split: crate::views::TabView,
}

impl Tab {
    pub fn name(&self) -> String {
        self.doc.display_name(&self.untitled)
    }

    /// What tells the kind of the document: its file, or without one its
    /// name. A document synced from another device has only the name its
    /// file has there ("plan.md"). Nothing may be read or written at it.
    pub fn kind_path(&self) -> &Path {
        match &self.doc.path {
            Some(p) => p,
            None => Path::new(&self.untitled),
        }
    }

    pub fn full_name(&self) -> String {
        match &self.doc.path {
            // the copy of a file on a server: sftp://...
            Some(p) => crate::sftp::url_of(p).unwrap_or_else(|| p.display().to_string()),
            None => self.untitled.clone(),
        }
    }
}

/// A tab being dragged with the mouse.
#[derive(Clone, Copy)]
struct TabDrag {
    id: u64,
    /// Where the pointer holds the tab, from the tab's top left corner.
    grab: egui::Vec2,
    /// Last known pointer position, in window coordinates; it can be
    /// outside the window.
    pointer: egui::Pos2,
    /// Pulled out of the tab bar: dropping it moves it to another window.
    detached: bool,
    /// The view whose tab bar it was dragged from.
    view: crate::views::ViewId,
}

/// How far, in points, a tab is pulled away from the tab bar before it
/// leaves for another window.
const TAB_DETACH_DISTANCE: f32 = 30.0;

/// Over the tab bar `bar`, or so near that a tab dropped there stays in it.
fn near_tab_bar(tb: &crate::window_prefs::TabBar, bar: Rect, p: egui::Pos2) -> bool {
    if tb.vertical {
        bar.expand(TAB_DETACH_DISTANCE).contains(p)
    } else {
        bar.expand2(vec2(0.0, TAB_DETACH_DISTANCE)).contains(p)
    }
}

/// The physical pixel size of a logical `size`-point icon at the current DPI.
pub fn icon_pixel_size(ctx: &egui::Context, logical: u32) -> u32 {
    (logical as f32 * ctx.pixels_per_point()).round().max(1.0) as u32
}

/// The size, in points, at which an icon of [`icon_pixel_size`] has one pixel
/// of its own for each of the screen. At a scale of 110% that is not quite
/// `logical`: 16 points would be 17.6 pixels, and the icon would be blurred.
pub fn icon_size(ctx: &egui::Context, logical: f32) -> egui::Vec2 {
    let ppp = ctx.pixels_per_point();
    egui::Vec2::splat((logical * ppp).round().max(1.0) / ppp)
}

/// Paints an icon of [`icon_size`] in the middle of `rect`, on whole pixels.
/// (egui's `Image` rounds the left and the right edge one by one, so that an
/// icon is one pixel too wide or too narrow at some scales.)
pub fn paint_icon(p: &egui::Painter, icon: egui::TextureId, rect: Rect, size: egui::Vec2) {
    use egui::emath::GuiRounding as _;
    let at = (rect.center() - size / 2.0).round_to_pixels(p.pixels_per_point());
    let all = Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
    p.image(icon, Rect::from_min_size(at, size), all, Color32::WHITE);
}

/// A button with an icon that [`paint_icon`] paints, and `text` beside it.
pub fn icon_button(
    ui: &mut egui::Ui,
    icon: egui::TextureId,
    size: egui::Vec2,
    text: Option<egui::RichText>,
    look: impl FnOnce(egui::Button<'static>) -> egui::Button<'static>,
) -> egui::Response {
    let id = egui::IdSalt::new("icon");
    let place = egui::Atom::custom(id, size);
    let button = match text {
        Some(text) => egui::Button::new((place, text)),
        None => egui::Button::new(place),
    };
    let shown = look(button).atom_ui(ui);
    if let Some(rect) = shown.rect(id) {
        paint_icon(ui.painter(), icon, rect, size);
    }
    shown.response
}

/// The icons of a toolbar button in the icon set and colours of
/// Preferences > Toolbar: enabled and disabled, light and dark.
/// `px` is the physical pixel size matching the current DPI scale.
fn toolbar_icons(
    ctx: &egui::Context,
    (name, icon, disabled): (&str, &str, &str),
    style: &crate::window_prefs::Toolbar,
    px: u32,
    theme: Option<&nex_ext::IconTheme>,
) -> [TextureHandle; 4] {
    use crate::window_prefs::{recolour_icon, secondary, IconSet};
    let load = |image: egui::ColorImage, key: String| {
        crate::textures::kept(ctx, key, image, egui::TextureOptions::LINEAR)
    };
    // the icon theme of an extension, unless Preferences > Toolbar asks for
    // other icons or colours
    let themed = theme
        .filter(|_| style.is_default_look())
        .and_then(|t| themed_toolbar_icon(ctx, name, icon, style, px, t));
    if let Some(image) = themed {
        let off = load(
            crate::icon_palette::faded(&image),
            format!("{name}#theme-disabled"),
        );
        let enabled = load(image, format!("{name}#theme"));
        return [enabled.clone(), off.clone(), enabled, off];
    }
    if style.set == IconSet::Standard {
        // the bitmaps of old Notepad++, greyed out when disabled
        let bmp = crate::tables::TOOLBAR_STANDARD
            .iter()
            .find(|(c, _)| *c == name)
            .and_then(|(_, b)| load_bitmap(b))
            .unwrap_or_else(|| egui::ColorImage::filled([16, 16], Color32::TRANSPARENT));
        let mut grey = bmp.clone();
        for p in grey.pixels_mut().iter_mut() {
            let [r, g, b, a] = p.to_srgba_unmultiplied();
            let l = ((r as u32 * 3 + g as u32 * 6 + b as u32) / 10) as u8;
            *p = Color32::from_rgba_unmultiplied(l, l, l, (a as f32 * 0.45) as u8);
        }
        let enabled = load(bmp, format!("{name}#standard"));
        let off = load(grey, format!("{name}#standard-disabled"));
        return [enabled.clone(), off.clone(), enabled, off];
    }
    let path = |p: &str, dark: bool| {
        let mut p = p.to_string();
        if style.set.filled() {
            p = p.replace("/regular/", "/filled/");
        }
        if dark {
            p = p.replace("icons/light/", "icons/dark/");
        }
        p
    };
    let one = |p: String, dark: bool, normal: bool| {
        let mut image = load_icon_sized(&p, px).unwrap_or_else(|| {
            egui::ColorImage::filled([px as usize, px as usize], Color32::TRANSPARENT)
        });
        // only the normal icons take the colour (IconList::addIcon)
        if let Some((every, to)) = style.recolour(dark).filter(|_| normal) {
            recolour_icon(&mut image, every, secondary(dark), to);
        }
        load(image, format!("{p}#{px}#{:?}", style.recolour(dark)))
    };
    [
        one(path(icon, false), false, true),
        one(path(disabled, false), false, false),
        one(path(icon, true), true, true),
        one(path(disabled, true), true, false),
    ]
}

/// The icon of a toolbar button with an icon theme: the theme's own folder
/// and file icons where they say what the button does, the Fluent icon in
/// the colours of the theme elsewhere.
fn themed_toolbar_icon(
    ctx: &egui::Context,
    name: &str,
    icon: &str,
    style: &crate::window_prefs::Toolbar,
    px: u32,
    theme: &nex_ext::IconTheme,
) -> Option<egui::ColorImage> {
    let palette = crate::file_icons::look(ctx).palette?;
    let folder = |open| crate::file_icons::rasterize(theme.folder_icon(Path::new(""), open)?, px);
    let own = match name {
        // (a theme may draw both alike: these two buttons must differ)
        "IDM_FILE_OPEN" => folder(true).filter(|open| {
            folder(false).is_some_and(|shut| crate::icon_palette::differ(open, &shut))
        }),
        "IDM_VIEW_FILEBROWSER" => folder(false),
        _ => None,
    };
    if own.is_some() {
        return own;
    }
    let path = if style.set.filled() {
        icon.replace("/regular/", "/filled/")
    } else {
        icon.to_string()
    };
    let mut image = load_icon_sized(&path, px)?;
    palette.colour_fluent(&mut image, crate::icon_palette::role_of(name));
    Some(image)
}

/// The icons of Notepad++'s toolbar, by command.
fn all_toolbar_icons(
    ctx: &egui::Context,
    style: &crate::window_prefs::Toolbar,
    px: u32,
    theme: Option<&nex_ext::IconTheme>,
) -> HashMap<i32, crate::toolbar::Icons> {
    let buttons = tables::TOOLBAR.iter();
    buttons
        .filter_map(|source| {
            let id = resources::command_id(source.0)?;
            Some((id, toolbar_icons(ctx, *source, style, px, theme)))
        })
        .collect()
}

/// A toolbar bitmap of "Standard icons", its background (the colour of
/// its first pixel, LR_LOADTRANSPARENT) made transparent.
fn load_bitmap(path: &str) -> Option<egui::ColorImage> {
    let bytes = resources::bitmap_bytes(path)?;
    let mut img = image::load_from_memory_with_format(bytes, image::ImageFormat::Bmp)
        .ok()?
        .to_rgba8();
    let key = *img.get_pixel(0, 0);
    for p in img.pixels_mut() {
        if p.0[..3] == key.0[..3] {
            p.0[3] = 0;
        }
    }
    let img = if img.width() != 16 || img.height() != 16 {
        image::imageops::resize(&img, 16, 16, image::imageops::FilterType::Nearest)
    } else {
        img
    };
    Some(egui::ColorImage::from_rgba_unmultiplied([16, 16], &img))
}

pub struct App {
    pub tabs: Vec<Tab>,
    /// Ctrl+mouse wheel over the editor: the part of a zoom step turned so
    /// far (a touchpad scrolls in small amounts).
    pub zoom_wheel: f32,
    /// View > Zoom: pixels added to the size of the theme's font, as
    /// Notepad++ adds points to it (-10 to 20).
    pub zoom: f32,
    /// The same of the terminals' text (Ctrl+wheel and the zoom keys there).
    pub terminal_zoom: i32,
    /// View > Interface Zoom, in percent (crate::interface_zoom).
    pub interface_zoom: i32,
    /// The zoom this frame is drawn with, 1.0 for 100%.
    pub interface_scale: f32,
    /// How much larger the system wants text (crate::system_prefs).
    pub system_text: f32,
    /// The Style Configurator's font (Default Style), once loaded.
    pub editor_font: crate::editor_font::EditorFont,
    /// The theme's font size in pixels, if it gives one.
    pub editor_font_base: Option<f32>,
    /// The pictures behind the text (Preferences > Background Image).
    pub backdrops: crate::backdrop::Backdrops,
    pub gpu: crate::gpu::State,
    pub active: usize,
    /// The MCP server (Preferences > MCP Server); the web app has none.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub mcp: crate::mcp::Mcp,
    /// Tools > Integrations: the requests on their way (none in the web app).
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub integrations: crate::integrations::Integrations,
    /// Tools > Integrations > Web Clipper: the browser extension's receiver.
    pub clipper: crate::clipper::Clipper,
    /// Git: the margin marks, the branch and the Git Panel (crate::git).
    pub git: crate::git::Git,
    /// What of the documents on screen is not committed (crate::faded_text).
    pub faded_text: crate::faded_text::Known,
    /// View > Terminal (crate::terminal).
    pub terminal: crate::terminal::Terminal,
    /// View > Agent Panel and Edit > Inline Assist (crate::agent).
    pub agent: crate::agent::Agent,
    /// Edit > AI Completion: Ollama completions as you type.
    pub ai_complete: crate::ai_complete::AiComplete,
    /// The built-in AI's models (crate::offline).
    #[cfg(not(target_arch = "wasm32"))]
    pub offline: crate::offline::Offline,
    /// Edit > Dictation (crate::dictation).
    #[cfg(not(target_arch = "wasm32"))]
    pub dictation: crate::dictation::Dictation,
    /// View > Markdown Preview (crate::markdown).
    pub markdown: crate::markdown::Preview,
    /// `[[links]]` between notes and View > Backlinks (crate::wiki).
    pub wiki: crate::wiki::Wiki,
    /// View > Properties (crate::note_props).
    pub note_props: crate::note_props::State,
    /// Query blocks in the Markdown Preview (crate::note_query).
    pub note_query: crate::note_query::ui::State,
    /// View > Live Markdown Editing (crate::live_markdown).
    pub live_markdown: crate::live_markdown::Live,
    /// Handwriting in notes (crate::ink).
    pub ink: crate::ink::Ink,
    /// Recordings in notes (crate::note_audio).
    #[cfg(not(target_arch = "wasm32"))]
    pub note_audio: crate::note_audio::NoteAudio,
    /// View > CSV Table View (crate::csv_view).
    pub table_view: crate::csv_view::TableView,
    pub tables: crate::csv_view::Tables,
    /// View > Data Tree (crate::data_view).
    pub data_view: crate::data_view::DataView,
    /// View > Database (crate::database).
    pub database: crate::database::Database,
    next_tab_id: u64,
    pub settings: EditorSettings,
    /// The toolbar and what is on it (crate::toolbar).
    pub bar: crate::toolbar::Bar,
    /// Preferences > Toolbar as the toolbar icons were last made.
    toolbar_style: crate::window_prefs::Toolbar,
    /// Physical pixel size at which the toolbar icons were last rasterized.
    toolbar_icon_px: u32,
    /// The document state icons of the tab bar, by path.
    tab_icons: HashMap<&'static str, TextureHandle>,
    /// Physical pixel size at which `tab_icons` were last rasterized.
    tab_icon_px: u32,
    /// General > Menu: how the menu bar is shown and used by keys.
    pub menu_bar_state: crate::menu_bar::State,
    /// Whether the system draws the window's frame, as last told to the
    /// window (Title Bar > "Use the system's title bar").
    pub decorations: Option<bool>,
    /// General > Dialog Font > Name: the font the dialogs have.
    dialog_font: String,
    /// The chosen dialog font was just loaded (it is used from the next
    /// frame on).
    dialog_font_pending: bool,
    /// The dialog font, once loaded.
    dialog_face: Option<std::sync::Arc<egui::FontData>>,
    /// A system font for the script of the localization (CJK, Arabic, ...),
    /// after egui's own fonts.
    script_face: Option<std::sync::Arc<egui::FontData>>,
    /// Preferences > General > Localization: the nativeLang file chosen
    /// (`-L` changes the language of one launch, not this).
    pub localization: String,
    pub shortcuts: Vec<(KeyboardShortcut, i32)>,
    pub shortcut_text: HashMap<i32, String>,
    command_titles: HashMap<i32, String>,
    pub dialogs: Dialogs,
    pub palette: crate::palette::Palette,
    /// View > Compare: the comparisons shown in place of tabs' editors,
    /// by tab id (crate::compare).
    pub compares: std::collections::HashMap<u64, crate::compare::Compare>,
    /// Classic or modern, one column or two (crate::compare).
    pub compare_look: crate::compare::Look,
    /// Folders compared in tabs (crate::folder_compare).
    pub folder_compare: crate::folder_compare::State,
    /// The three-way merge editor (crate::merge).
    pub merge: crate::merge::State,
    /// The image viewer (crate::image_view).
    pub images: crate::image_view::Images,
    /// Text from pictures (crate::ocr).
    pub ocr: crate::ocr::Ocr,
    /// Plugins > HEX-Editor (crate::hex_view).
    pub hex: crate::hex_view::Hex,
    /// Files too large to load, shown from the disk (crate::huge_view).
    pub huge: crate::huge_view::Huge,
    /// Files being saved.
    #[cfg(not(target_arch = "wasm32"))]
    pub saves: crate::saving::Saves,
    /// Saves that would lose characters, and wait for an answer.
    pub lossy: crate::lossy_save::Questions,
    /// Files another program changed before they were saved.
    pub overwrites: crate::overwrite::Questions,
    /// Many files dropped at once: asked about first.
    pub open_many: crate::drag_open::Question,
    /// View > Log Viewer (crate::log_viewer).
    pub logs: crate::log_viewer::Logs,
    /// Canvas boards, `.canvas` files (crate::canvas).
    pub canvas: crate::canvas::Boards,
    /// What a screen reader is told of the boards and diagrams.
    pub board_items: crate::a11y_board::Boards,
    /// UMLet diagrams, `.uxf` files (crate::umlet).
    pub umlet: crate::umlet::Boards,
    /// Excalidraw drawings and draw.io diagrams (crate::diagram).
    pub diagram: crate::diagram::Boards,
    /// ? > Help Book (crate::help).
    pub help: crate::help::Help,
    /// View > To-Do (crate::todo).
    pub todo: crate::todo::Todo,
    /// Kanban boards, Markdown files shown as columns (crate::kanban).
    pub kanban: crate::kanban::Boards,
    /// The PDF viewer (crate::pdf_view).
    pub pdfs: crate::pdf_view::Pdfs,
    /// What failed, and the Crash Reports window (crate::crash).
    pub crash: crate::crash::State,
    /// The window of a safe start (crate::safe_start).
    #[cfg(not(target_arch = "wasm32"))]
    pub safe_start: crate::safe_start::State,
    #[cfg(not(target_arch = "wasm32"))]
    pub backup: crate::backup::State,
    #[cfg(target_os = "linux")]
    pub app_menu: crate::app_menu::State,
    /// File > Password Protection and the password of encrypted files
    /// being opened (crate::encryption).
    pub encryption: crate::encryption::State,
    /// File > Lock NotepadEX.
    #[cfg(not(target_arch = "wasm32"))]
    pub away: crate::away::State,
    /// Preferences > Backup > Master Password... (crate::master_password).
    #[cfg(not(target_arch = "wasm32"))]
    pub master_password: crate::master_password::State,
    /// What the command line's switches leave for the run (crate::cmdline).
    pub cmdline: crate::cmdline::State,
    /// Search > Search by Meaning (crate::semantic).
    pub semantic: crate::semantic::Semantic,
    /// Replace in Files: its window and what can be undone.
    pub replace_files: crate::replace_files::ReplaceFiles,
    /// Search > Structural Search and Replace (crate::structural).
    pub structural: crate::structural::Structural,
    /// Edit > Format Document (crate::formatters).
    pub formatters: crate::formatters::Formatters,
    /// Run > Run Task (crate::tasks).
    pub tasks: crate::tasks::Tasks,
    /// The errors the tasks wrote (crate::build_errors).
    #[cfg(not(target_arch = "wasm32"))]
    pub build_errors: crate::build_errors::BuildErrors,
    /// Run > Tests: the Test Explorer (crate::test_explorer).
    pub tests: crate::test_explorer::TestExplorer,
    /// Run > Profiler (crate::profiler).
    pub profiler: crate::profiler::Profiler,
    /// Run > Run Cell or Selection: kernels and outputs (crate::repl).
    pub repl: crate::repl::Repl,
    /// Plugins > Lua Scripts (crate::scripts).
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub scripts: crate::scripts::Scripts,
    /// Run > HTTP Client: requests of .http files (crate::http_client).
    pub http: crate::http_client::HttpClient,
    /// Go to File's listing of the workspace (crate::file_finder).
    pub finder: crate::file_finder::Finder,
    /// Daily notes, the scratchpad and templates (crate::notes).
    pub notes: crate::notes::Notes,
    /// File > Quick Note, and its shortcut for every program.
    #[cfg(not(target_arch = "wasm32"))]
    pub quick_note: crate::quick_note::QuickNote,
    /// File > Export Markdown and Import as Markdown (crate::convert_ui).
    pub convert: crate::convert_ui::ConvertUi,
    /// File > Publish Notes as Website (crate::publish).
    pub publish: crate::publish::Publish,
    /// File > Print's dialog on macOS and Linux (crate::print_ui).
    pub print_ui: crate::print_ui::PrintUi,
    /// File > Open from Server (SFTP) (crate::sftp; desktop only).
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub sftp: crate::sftp::Sftp,
    /// File > Dev Containers (crate::devcontainer; desktop only).
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub devcontainers: crate::devcontainer::DevContainers,
    pub trust: crate::trust::Trust,
    pub fence: crate::fence::Access,
    pub restricted: crate::restricted::Window,
    /// View > Live Preview in Browser (crate::live_page).
    #[cfg(not(target_arch = "wasm32"))]
    pub live_page: crate::live_page::LivePage,
    /// File > Program Connections (crate::connections).
    #[cfg(not(target_arch = "wasm32"))]
    pub connections: crate::connections::Connections,
    /// File > Helper Programs (crate::helpers).
    #[cfg(not(target_arch = "wasm32"))]
    pub helpers: crate::helpers::Helpers,
    /// Questions before secrets are shared (crate::leaks).
    pub leaks: crate::leaks::Leaks,
    /// View > Hide Passwords and Keys (crate::conceal).
    pub hide_secrets: bool,
    /// File > Collaborate (crate::collab).
    pub collab: crate::collab::Collab,
    /// View > Breadcrumbs (crate::breadcrumbs).
    pub breadcrumbs: crate::breadcrumbs::Breadcrumbs,
    /// What was said of the line the caret is on (crate::line_notes).
    pub line_said: crate::line_notes::Said,
    /// Go Back / Go Forward and Add Cursor Above / Below
    /// (crate::navigation).
    pub nav: crate::navigation::History,
    /// Vim mode (Preferences > Keymap): the engine and the tab it is on.
    pub vim: crate::vim::Vim,
    pub vim_tab: Option<u64>,
    /// Helix mode (Preferences > Keymap): the engine and the tab it is on.
    pub helix: crate::helix::Helix,
    pub helix_tab: Option<u64>,
    /// The look of Preferences, and its window in that look.
    pub prefs_style: crate::prefs_styles::State,
    /// The setup window.
    pub setup: crate::setup::State,
    /// The keymap's two-key commands and the which-key popup.
    pub chords: crate::keymap::Chords,
    pub macros: crate::macros::Macros,
    pub panels: crate::panels::Panels,
    /// View > Synchronize Vertical / Horizontal Scrolling.
    pub sync_scroll: (bool, bool),
    /// Search options of the last Edit > Multi-select command (Skip
    /// Current & Go to Next Multi-select uses them again).
    pub multi_select: nex_core::SearchOptions,
    /// NotepadEX mark shown in the title bar.
    pub theme: Theme,
    /// Transient message shown in the status bar, with its expiry time.
    pub status_message: Option<(String, f64)>,
    /// Documents waiting to be closed (each may ask to be saved first).
    pub close_queue: VecDeque<u64>,
    /// The button picked in the Save box of several files (Yes, No,
    /// Cancel, Yes to all, No to all), for [`App::pump_close_queue`].
    pub save_or_not_answer: Option<SaveOrNot>,
    /// The same question in a box of the system (Windows).
    pub save_box: Option<crate::save_box::SaveBox>,
    /// "Yes to all" / "No to all" was picked for the documents still queued.
    close_all_answer: Option<SaveOrNot>,
    pub exit_after_close: bool,
    allow_exit: bool,
    title: String,
    pub pending_commands: Vec<i32>,
    /// The icon in the system tray (Preferences > MISC., `-systemtray`).
    pub tray: crate::tray::Tray,
    /// View > Monitoring: the documents that follow their file.
    pub monitor: crate::monitor::Monitor,
    screenshot: Option<(PathBuf, u32)>,
    /// Which documents are being typed in.
    pub pace: crate::pace::Pace,
    /// Preferences > Graphics > Frame Rate.
    pub frame_rate: crate::frame_rate::State,
    /// Tabs out of sight for long, whose text is packed away.
    #[cfg(not(target_arch = "wasm32"))]
    pub sleep: crate::sleep::Sleep,
    /// What is freed when the computer runs short of memory.
    #[cfg(not(target_arch = "wasm32"))]
    pub low_memory: crate::low_memory::State,
    /// The benchmark of this run (`NOTEPADEX_BENCH`).
    #[cfg(not(target_arch = "wasm32"))]
    pub bench: Option<Box<crate::bench::Bench>>,
    /// Cloud sync of the open documents (Dropbox, Google Drive, OneDrive).
    pub cloud: crate::cloud::Cloud,
    /// Settings > Profiles.
    pub profiles: crate::profiles::Profiles,
    /// zedex extensions (not plugins): Extensions menu and manager.
    pub extensions: crate::extensions::Extensions,
    /// Slash commands and context servers of extensions.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub ext_tools: crate::ext_tools::ExtTools,
    /// Breakpoints and the debug session (debug adapters of extensions).
    pub debugger: crate::debugger::Debugger,
    /// A phone or tablet: a finger on the text scrolls it.
    pub touch: bool,
    /// The session of this window: its id and what was last stored of it.
    pub session: crate::session::Local,
    /// This window among the other NotepadEX windows.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub windows: crate::multiwindow::Windows,
    /// The window is gone, or about to go.
    #[cfg(not(target_arch = "wasm32"))]
    pub leaving: crate::leaving::State,
    /// Language menu choices and the language servers.
    pub lsp: crate::lsp::Lsp,
    /// The Python environment of each Python project.
    #[cfg(not(target_arch = "wasm32"))]
    pub python_env: crate::python_env::PythonEnvs,
    /// The packages Python files import and do not have.
    #[cfg(not(target_arch = "wasm32"))]
    pub python_packages: crate::python_packages::PythonPackages,
    /// The versions of Node.js, Rust, Go and Java (crate::toolchains).
    #[cfg(not(target_arch = "wasm32"))]
    pub toolchains: crate::toolchains::Toolchains,
    /// Syntax highlighting (tree-sitter).
    pub syntax: crate::syntax::Syntax,
    tab_drag: Option<TabDrag>,
    /// The tabs as drawn in the last frame, in window coordinates.
    pub tab_rects: Vec<Rect>,
    /// The first tab on screen in the bar of each view, when its tabs do not
    /// all fit (`tab_overflow`).
    first_tabs: HashMap<crate::views::ViewId, usize>,
    tab_bar_rect: Rect,
    /// Paste Special > Paste HTML (true) / RTF (false) Content waiting for
    /// the clipboard.
    pub special_paste: Option<bool>,
    /// A question of the File menu waiting for an answer.
    pub ask: Option<crate::file_ops::Ask>,
    /// Always on Top, Full Screen, Post-It, Distraction Free.
    pub modes: crate::view_ops::WindowModes,
    /// View > Zen Mode (crate::zen).
    pub zen: crate::zen::Zen,
    /// Which panels each workspace has open.
    pub workspace_panels: crate::workspace_panels::State,
    /// File > Workspaces.
    pub saved_workspaces: crate::saved_workspaces::State,
    #[cfg(not(target_arch = "wasm32"))]
    pub window_place: crate::window_place::State,
    pub updater: crate::update::Updater,
    /// Run dialog: the commands run before, newest first.
    pub run_history: Vec<String>,
    pub plugins_admin: crate::plugins_admin::PluginsAdmin,
    pub udl: crate::udl::Udls,
    pub views: crate::views::Views,
    pub conversion_panel: crate::bundled_plugins::ConversionPanel,
    /// Plugins > DSpellCheck.
    pub spell: crate::spell::State,
    pub deceptive: crate::deceptive::State,
    /// Its Check Grammar and Style.
    pub grammar: crate::grammar::State,
    pub find_results: crate::find_ops::Results,
    pub autocomplete: crate::autocomplete::AutoComplete,
    pub clipboard_history: crate::tool_panels::ClipboardHistory,
    pub project_panels: [crate::tool_panels::ProjectPanel; 3],
    pub udl_pending: Option<usize>,
    /// Settings > Style Configurator while it is open.
    pub styler: crate::styler::Styler,
    /// Run menu commands saved from the Run dialog: name and command line.
    pub user_commands: Vec<(String, String)>,
    /// The keys that apply in one place only, such as the terminal.
    pub place_keys: Vec<crate::shortcuts::places::Binding>,
    /// Scintilla commands given other keys in the Shortcut Mapper.
    pub scintilla_keys: crate::shortcuts::ScintillaKeys,
    /// Preferences > MISC. > File Status Auto-Detection.
    pub watch: crate::file_watch::Watch,
    pub opening: crate::opening::Opening,
    /// The `.editorconfig` settings of the open files.
    pub editorconfig: crate::editorconfig::Cache,
    /// Preferences > MISC.: Document Switcher and Peeker.
    pub switcher: crate::switcher::Switcher,
    /// Preferences > Performance and the other pages of crate::prefs.
    pub prefs_state: crate::prefs::State,
    /// Recent files, last used folder and the other state of Preferences >
    /// New Document to Backup.
    pub file_prefs: crate::file_prefs::State,
    /// Documents closed without saving that can come back.
    pub closed_unsaved: crate::closed_unsaved::State,
    pub undo_history: crate::undo_history::State,
    /// File > Automatic Saving.
    #[cfg(not(target_arch = "wasm32"))]
    pub autosave: crate::autosave::State,
    /// Settings > Snippets (crate::snippets).
    pub snippets: crate::snippets::Snippets,
    /// `config.xml`: Preferences and View toggles kept between launches.
    pub config: crate::config::Config,
    /// Notepad++ plugins (DLLs, Windows only).
    pub npp: crate::npp::NppPlugins,
    /// NotepadEX's own plugins, WebAssembly on every platform.
    pub nexplugins: crate::nexplugins::NexPlugins,
}

/// Where NotepadEX keeps its settings (plugins, user defined languages,
/// contextMenu.xml...).
/// Reads a settings file of NotepadEX (shortcuts.xml...): from the
/// settings folder, or the browser's storage in the web app. A file that
/// belongs to the settings profile in use is the profile's.
pub fn read_config(name: &str) -> Option<String> {
    read_raw(&crate::profiles::resolve(name))
}

/// Reads a file of the settings folder by its real name, whatever profile
/// is in use.
pub fn read_raw(name: &str) -> Option<String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let path = config_dir().join(name);
        (crate::later::waiting(&path)).or_else(|| std::fs::read_to_string(path).ok())
    }
    #[cfg(target_arch = "wasm32")]
    {
        crate::platform::storage_get(&format!("notepadex:{name}"))
    }
}

/// Writes a settings file (see [`read_config`]).
pub fn write_config(name: &str, text: &str) -> std::io::Result<()> {
    write_raw(&crate::profiles::resolve(name), text)
}

/// The same without the window waiting for the disk ([`crate::later`]), for
/// what may fail without a word.
pub fn store_config(name: &str, text: &str) {
    let name = crate::profiles::resolve(name);
    #[cfg(not(target_arch = "wasm32"))]
    if !crate::good_copies::has_copies(&name) {
        let path = config_dir().join(&name);
        crate::later::put(&path, text.to_owned(), move |text| {
            let _ = write_raw(&name, text);
        });
        return;
    }
    let _ = write_raw(&name, text);
}

/// Writes a file of the settings folder by its real name. One of
/// [`crate::good_copies`] is not written over a file that cannot be read.
pub fn write_raw(name: &str, text: &str) -> std::io::Result<()> {
    crate::good_copies::check(name, text)?;
    crate::good_copies::write(name, text, || put_raw(name, text))
}

fn put_raw(name: &str, text: &str) -> std::io::Result<()> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let path = config_dir().join(name);
        // (an older text must not come after this one)
        if crate::later::waiting(&path).is_some() {
            crate::later::finish(crate::later::COMMAND);
        }
        // `themes/` and `profiles/<id>/` too
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        nex_core::safe_write::write(path, text)
    }
    #[cfg(target_arch = "wasm32")]
    {
        if crate::platform::storage_set(&format!("notepadex:{name}"), text) {
            Ok(())
        } else {
            Err(std::io::Error::other("the browser storage is full"))
        }
    }
}

pub fn config_dir() -> PathBuf {
    #[cfg(not(target_arch = "wasm32"))]
    {
        // Preferences > Cloud & Link > Settings on cloud: the folder chosen
        // there holds the settings from the next launch on
        static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        DIR.get_or_init(|| {
            crate::prefs::cloud_at_start(&local_config_dir()).unwrap_or_else(local_config_dir)
        })
        .clone()
    }
    #[cfg(target_arch = "wasm32")]
    {
        PathBuf::from("/notepadex")
    }
}

/// The settings folder on this computer, where the cloud choice is kept.
#[cfg(not(target_arch = "wasm32"))]
pub fn local_config_dir() -> PathBuf {
    crate::lsp::config_dir().unwrap_or_else(|| std::env::temp_dir().join("notepadex"))
}

/// Decodes an `.ico` file to an RGBA image of `size` pixels.
pub fn load_icon(bytes: &[u8], size: u32) -> Option<image::RgbaImage> {
    let dir = image::codecs::ico::IcoDecoder::new(std::io::Cursor::new(bytes)).ok()?;
    let img = image::DynamicImage::from_decoder(dir).ok()?;
    Some(if img.width() == size {
        img.to_rgba8()
    } else {
        img.resize_exact(size, size, image::imageops::FilterType::Lanczos3)
            .to_rgba8()
    })
}

/// Loads the document state icons of the tab bar at `px` physical pixels.
fn load_tab_icons(ctx: &egui::Context, px: u32) -> HashMap<&'static str, TextureHandle> {
    let mut tab_icons = HashMap::new();
    for alt in [false, true] {
        for dark in [false, true] {
            for (dirty, ro, mon) in [
                (false, false, false),
                (true, false, false),
                (false, true, false),
                (false, false, true),
            ] {
                let path = crate::window_prefs::tab_icon(alt, dark, dirty, ro, mon);
                if let Some(image) = load_icon_sized(path, px) {
                    tab_icons.insert(
                        path,
                        crate::textures::kept(
                            ctx,
                            format!("{path}#{px}"),
                            image,
                            egui::TextureOptions::LINEAR,
                        ),
                    );
                }
            }
        }
    }
    tab_icons
}

/// Picks the entry of a multi-size `.ico` closest to `size`.
pub(crate) fn load_icon_sized(path: &str, size: u32) -> Option<egui::ColorImage> {
    let bytes = resources::icon_bytes(path)?;
    // ICONDIR: reserved, type, count; then 16-byte entries.
    let count = u16::from_le_bytes([*bytes.get(4)?, *bytes.get(5)?]) as usize;
    let mut best: Option<(u32, usize, usize)> = None;
    for i in 0..count {
        let e = bytes.get(6 + i * 16..22 + i * 16)?;
        let w = if e[0] == 0 { 256 } else { e[0] as u32 };
        let len = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as usize;
        let off = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as usize;
        let better = match best {
            None => true,
            Some((bw, ..)) => {
                (w >= size && (bw < size || w < bw)) || (w < size && bw < size && w > bw)
            }
        };
        if better {
            best = Some((w, off, len));
        }
    }
    let (_, off, len) = best?;
    let data = bytes.get(off..off + len)?;
    let img = if data.starts_with(b"\x89PNG") {
        image::load_from_memory_with_format(data, image::ImageFormat::Png)
            .ok()?
            .to_rgba8()
    } else {
        load_icon(bytes, size)?
    };
    let img = if img.width() != size {
        image::imageops::resize(&img, size, size, image::imageops::FilterType::Lanczos3)
    } else {
        img
    };
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [size as usize, size as usize],
        &img,
    ))
}

/// The key of a Notepad++ `VK_` name.
pub fn vk_name_to_key(vk: &str) -> Option<Key> {
    let name = vk.strip_prefix("VK_")?;
    Some(match name {
        "TAB" => Key::Tab,
        "RETURN" => Key::Enter,
        "SPACE" => Key::Space,
        "UP" => Key::ArrowUp,
        "DOWN" => Key::ArrowDown,
        "LEFT" => Key::ArrowLeft,
        "RIGHT" => Key::ArrowRight,
        "PRIOR" => Key::PageUp,
        "NEXT" => Key::PageDown,
        "INSERT" => Key::Insert,
        "DELETE" => Key::Delete,
        "HOME" => Key::Home,
        "END" => Key::End,
        "BACK" => Key::Backspace,
        "ESCAPE" => Key::Escape,
        _ => Key::from_name(name)?,
    })
}

/// Key name as Notepad++ prints it in menus.
fn vk_display(vk: &str) -> String {
    match vk {
        "VK_RETURN" => "Enter".into(),
        "VK_PRIOR" => "PageUp".into(),
        "VK_NEXT" => "PageDown".into(),
        "VK_INSERT" => "INS".into(),
        "VK_DELETE" => "DEL".into(),
        "VK_SPACE" => "Spacebar".into(),
        "VK_TAB" => "Tab".into(),
        "VK_UP" => "Up".into(),
        "VK_DOWN" => "Down".into(),
        "VK_LEFT" => "Left".into(),
        "VK_RIGHT" => "Right".into(),
        other => {
            let n = other.trim_start_matches("VK_");
            match n.strip_prefix("NUMPAD") {
                Some(d) => format!("Numpad {d}"),
                None => n.to_string(),
            }
        }
    }
}

/// A file's modification time and size, to tell when it changed.
pub fn file_stamp(path: &std::path::Path) -> Option<(std::time::SystemTime, u64)> {
    #[cfg(target_arch = "wasm32")]
    if crate::notes::stored_in_browser(path) {
        return crate::notes::stamp(path);
    }
    let meta = nex_core::fs::metadata(path).ok()?;
    Some((meta.modified?, meta.len))
}

/// Palette entries beyond the main menu: both context menus, the tray
/// icon's menu, and every Preferences page and control.
pub fn palette_extras() -> Vec<crate::palette::Entry> {
    use crate::palette::{Action, Entry};
    let mut out = Vec::new();
    out.push(Entry {
        label: format!("Settings: {}", crate::cloud::CLOUD_SYNC_TITLE),
        action: Action::Command(crate::cloud::CMD_CLOUD_SYNC),
    });
    out.push(Entry {
        label: format!("Settings: {}", crate::cloud::CLOUD_SESSIONS_TITLE),
        action: Action::Command(crate::cloud::CMD_CLOUD_SESSIONS),
    });
    #[cfg(not(target_arch = "wasm32"))]
    for (label, id) in crate::backup::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    #[cfg(target_os = "linux")]
    for (label, id) in crate::app_menu::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::profiles::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::toolbar::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::snippets::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    // Zed's tasks: in the web app too
    for (label, id) in crate::tasks::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::syntax::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in [
        ("Plugins: Plugins Admin...", cmd::IDM_SETTING_PLUGINADM),
        (
            "Macro: Modify Shortcut/Delete Macro...",
            cmd::IDM_SETTING_SHORTCUT_MAPPER_MACRO,
        ),
        (
            "Run: Modify Shortcut/Delete Command...",
            cmd::IDM_SETTING_SHORTCUT_MAPPER_RUN,
        ),
    ] {
        out.push(Entry {
            label: label.to_string(),
            action: Action::Command(id),
        });
    }
    out.push(Entry {
        label: format!("Plugins: {}", crate::nexplugins::MANAGER_TITLE),
        action: Action::Command(crate::nexplugins::CMD_MANAGER),
    });
    for (label, id) in crate::bundled_plugins::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (id, title) in crate::extensions::titles() {
        out.push(Entry {
            label: format!("{}: {title}", crate::extensions::MENU_TITLE),
            action: Action::Command(id),
        });
    }
    out.push(Entry {
        label: format!("View: {}", crate::markdown::TITLE),
        action: Action::Command(crate::markdown::CMD_MARKDOWN_PREVIEW),
    });
    for (label, id) in crate::wiki::palette_entries()
        .into_iter()
        .chain(crate::note_props::palette_entries())
    {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::live_markdown::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    out.push(Entry {
        label: format!("View: {}", crate::csv_view::TITLE),
        action: Action::Command(crate::csv_view::CMD_TABLE_VIEW),
    });
    for (label, id) in crate::data_view::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::md_format::palette_entries()
        .into_iter()
        .chain(crate::md_table::palette_entries())
    {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::todo::palette_entries().chain(crate::kanban::palette_entries()) {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::canvas::palette_entries()
        .chain(crate::umlet::palette_entries())
        .chain(crate::diagram::palette_entries())
        .chain(crate::redraw::palette_entries())
    {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::help::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::log_viewer::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::hex_view::palette_entries().chain(crate::huge_view::palette_entries())
    {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::image_view::palette_entries().chain(crate::ocr::palette_entries()) {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::pdf_view::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::encryption::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    #[cfg(not(target_arch = "wasm32"))]
    for (label, id) in crate::autosave::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    #[cfg(not(target_arch = "wasm32"))]
    out.push(Entry {
        label: crate::master_password::PALETTE_ENTRY.into(),
        action: Action::Command(crate::master_password::CMD_MASTER_PASSWORD),
    });
    #[cfg(not(target_arch = "wasm32"))]
    out.push(Entry {
        label: crate::away::PALETTE_ENTRY.into(),
        action: Action::Command(crate::away::CMD_LOCK),
    });
    for (label, id) in crate::formatters::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::lsp::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::collab::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    if !crate::platform::IS_WEB {
        for (label, id) in crate::crash::palette_entries() {
            out.push(Entry {
                label,
                action: Action::Command(id),
            });
        }
        for (label, id) in crate::test_explorer::palette_entries() {
            out.push(Entry {
                label,
                action: Action::Command(id),
            });
        }
        for (label, id) in crate::profiler::palette_entries() {
            out.push(Entry {
                label,
                action: Action::Command(id),
            });
        }
        for (label, id) in crate::database::palette_entries() {
            out.push(Entry {
                label,
                action: Action::Command(id),
            });
        }
        for (label, id) in crate::repl::palette_entries() {
            out.push(Entry {
                label,
                action: Action::Command(id),
            });
        }
        for (label, id) in crate::scripts::palette_entries() {
            out.push(Entry {
                label,
                action: Action::Command(id),
            });
        }
    }
    for (label, id) in crate::structural::palette_entries()
        .chain(crate::replace_files::palette_entries())
        .chain(crate::http_client::palette_entries())
        .chain(crate::semantic::palette_entries())
    {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    #[cfg(not(target_arch = "wasm32"))]
    for (label, id) in crate::quick_note::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::notes::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::wrap_column::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::fence::palette_entries().chain(crate::restricted::palette_entries()) {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::trust::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    #[cfg(not(target_arch = "wasm32"))]
    for (label, id) in crate::live_page::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    #[cfg(not(target_arch = "wasm32"))]
    for (label, id) in crate::connections::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    #[cfg(not(target_arch = "wasm32"))]
    for (label, id) in crate::helpers::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::devcontainer::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::sftp::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::saved_workspaces::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::file_finder::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::convert_ui::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::publish::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::print_ui::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::compare::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::merge::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::setup::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::keymap::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::navigation::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    out.push(Entry {
        label: format!("View: {}", crate::breadcrumbs::TITLE),
        action: Action::Command(crate::breadcrumbs::CMD_BREADCRUMBS),
    });
    for (id, title) in crate::zen::MENU
        .into_iter()
        .chain(crate::interface_zoom::MENU)
        .chain(crate::minimap::MENU)
        .chain(crate::conceal::MENU)
    {
        out.push(Entry {
            label: format!("View: {title}"),
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::panel_keys::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    #[cfg(not(target_arch = "wasm32"))]
    for (label, id) in crate::dictation::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    for (label, id) in crate::ai_complete::palette_entries() {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    let programs = crate::git::palette_entries().chain(crate::terminal::palette_entries());
    for (label, id) in programs
        .filter(|_| !crate::platform::IS_WEB)
        .chain(crate::agent::palette_entries())
    {
        out.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
    let menus = [
        (
            "Editor Context Menu",
            crate::context_menu::editor_menu().fixed(),
        ),
        ("Tab Context Menu", crate::context_menu::tab_menu().fixed()),
    ];
    for (name, entries) in menus {
        for e in entries.into_iter().filter(|e| e.id != 0) {
            let label = if e.folder.is_empty() {
                format!("{name}: {}", e.title)
            } else {
                format!("{name}: {}: {}", e.folder, e.title)
            };
            out.push(Entry {
                label,
                action: Action::Command(e.id),
            });
        }
    }
    // the tray menu is one unnamed popup
    for item in &resources::menu("IDR_SYSTRAYPOPUP_MENU").items {
        let items = match item {
            MenuItem::Popup { items, .. } => items.as_slice(),
            other => std::slice::from_ref(other),
        };
        let mut tray = Vec::new();
        crate::palette::collect_entries(items, "Tray Icon Menu", &mut tray);
        out.extend(tray);
    }
    for (page, (title, _)) in crate::dialogs::PREFERENCE_PAGES.iter().enumerate() {
        out.push(Entry {
            label: format!("Preferences: {title}"),
            action: Action::Setting {
                page,
                control: None,
            },
        });
    }
    for (page, control, label) in crate::dialogs::preference_settings() {
        out.push(Entry {
            label,
            action: Action::Setting {
                page,
                control: Some(control),
            },
        });
    }
    out
}

pub(crate) fn is_plugins_menu(item: &MenuItem) -> bool {
    matches!(item, MenuItem::Popup { text, .. } if text == "&Plugins")
}

/// How the menu bar, toolbar and status bar of the web app scroll sideways
/// when they do not fit: a finger (or the mouse) dragged along the bar, or
/// the wheel. The scroll bars stay hidden.
pub fn bar_scroll_source() -> egui::scroll_area::ScrollSource {
    egui::scroll_area::ScrollSource {
        scroll_bar: false,
        drag: egui::scroll_area::DragScroll::Always,
        mouse_wheel: true,
    }
}

fn collect_titles(items: &[MenuItem], out: &mut HashMap<i32, String>) {
    for item in items {
        match item {
            MenuItem::Item { text, id, .. } => {
                out.entry(*id).or_insert_with(|| {
                    strip_mnemonic(crate::native_lang::english_name(text))
                        .trim_end_matches("...")
                        .to_string()
                });
            }
            MenuItem::Popup { items, .. } => collect_titles(items, out),
            MenuItem::Separator => {}
        }
    }
}

/// A button that is painted only at times: the pointer finds it always, Tab
/// only while it can be seen.
fn shown_sense(shown: bool) -> Sense {
    match shown {
        true => Sense::click(),
        false => Sense::CLICK,
    }
}

impl App {
    pub fn new(ctx: &egui::Context, launch: crate::platform::Launch) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        crate::drives::start(ctx);
        ctx.add_plugin(crate::a11y::Outputs::default());
        crate::shortcuts::mac::start(ctx);
        ctx.add_plugin(crate::shortcuts::mac::Characters::default());
        #[cfg(target_arch = "wasm32")]
        crate::a11y_web::start(ctx);
        ctx.add_plugin(crate::tab_order::TabOrder::default());
        ctx.add_plugin(crate::conceal::Conceal);
        // (in this order: each hands the wheel on to the next)
        ctx.add_plugin(crate::scrolling::Faster);
        ctx.add_plugin(crate::autoscroll::Autoscroll::default());
        ctx.add_plugin(crate::scrolling::Turns::default());
        ctx.add_plugin(crate::motion::Wheel);
        // Ctrl+Plus/Minus zoom the editor's text (View > Zoom), not the
        // whole window as egui would
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let mut dialogs = Dialogs::new();
        crate::startup::mark("dialogs");
        // config.xml: the Preferences as they were left
        let stored = crate::config::read();
        let dialog_defaults = crate::config::dialog_values(&dialogs);
        crate::config::apply_dialogs(&mut dialogs, &stored);
        crate::startup::mark("config.xml");
        // Development hook: NOTEPADEX_THEME=light|black|red|green|blue|purple|cyan|olive
        if let Ok(name) = std::env::var("NOTEPADEX_THEME") {
            match name.to_ascii_uppercase().as_str() {
                "LIGHT" => dialogs.set_theme_radios(Some("IDC_RADIO_DARKMODE_LIGHTMODE"), None),
                tone => dialogs.set_theme_radios(
                    Some("IDC_RADIO_DARKMODE_DARKMODE"),
                    Some(&format!("IDC_RADIO_DARKMODE_{tone}")),
                ),
            }
        }
        let theme = Theme::new(dialogs.theme_mode(true));
        theme.apply(ctx);
        ctx.all_styles_mut(|style| {
            for font in style.text_styles.values_mut() {
                font.size = if font.family == egui::FontFamily::Monospace {
                    12.0
                } else {
                    12.5
                };
            }
        });

        crate::startup::mark("theme");
        let toolbar_style = crate::window_prefs::Toolbar::read(
            dialogs.preference_page(crate::window_prefs::TOOLBAR),
        );
        let toolbar_icon_px = icon_pixel_size(ctx, toolbar_style.set.size());
        let mut bar = crate::toolbar::Bar::default();
        bar.icons = all_toolbar_icons(ctx, &toolbar_style, toolbar_icon_px, None);
        // the document state icons of the tabs
        let tab_icon_px = icon_pixel_size(ctx, 16);
        let tab_icons = load_tab_icons(ctx, tab_icon_px);

        crate::startup::mark("toolbar icons");
        let mut shortcuts = Vec::new();
        let mut shortcut_text = HashMap::new();
        for (vk, command, ctrl, alt, shift, _name) in tables::KEY_DEFS {
            if *vk == "VK_NULL" {
                continue;
            }
            let Some(id) = resources::command_id(command) else {
                continue;
            };
            let modifiers = crate::shortcuts::modifiers(*ctrl, *alt, *shift);
            let mut text = String::new();
            if *ctrl {
                let key = vk_name_to_key(vk);
                text.push_str(crate::shortcuts::mac::ctrl_name(modifiers, key));
                text.push('+');
            }
            if *alt {
                let control = crate::shortcuts::mac::on_control(modifiers, vk_name_to_key(vk));
                text.push_str(if control { "Control+" } else { "Alt+" });
            }
            if *shift {
                text.push_str("Shift+");
            }
            text.push_str(&vk_display(vk));
            // a Mac's keyboard has no Insert: Copy is Cmd+C
            if *vk == "VK_INSERT" && crate::shortcuts::mac::on() {
                continue;
            }
            // Ctrl+Shift+P belongs to the command palette; "Playback" stays
            // reachable from the Macro menu and the toolbar.
            if id == cmd::IDM_MACRO_PLAYBACKRECORDEDMACRO {
                continue;
            }
            shortcut_text.entry(id).or_insert(text);
            // Cut/copy/paste reach the editor as clipboard events.
            if matches!(
                id,
                cmd::IDM_EDIT_CUT | cmd::IDM_EDIT_COPY | cmd::IDM_EDIT_PASTE
            ) {
                continue;
            }
            if let Some(key) = vk_name_to_key(vk) {
                shortcuts.push((KeyboardShortcut::new(modifiers, key), id));
            }
        }
        // The default keys of the commands beyond Notepad++ (Agents menu),
        // where Notepad++ has nothing on them.
        for (id, key, _, _) in crate::shortcuts::extra_commands() {
            let Some(k) = key else { continue };
            if !shortcuts.iter().any(|(s, _)| *s == k) {
                shortcuts.push((k, id));
                shortcut_text
                    .entry(id)
                    .or_insert(crate::shortcuts::label(&k));
            }
        }
        // Most specific shortcuts first, so Ctrl+Shift+S wins over Ctrl+S.
        shortcuts.sort_by_key(|(s, _)| {
            std::cmp::Reverse(
                s.modifiers.alt as u8 + s.modifiers.ctrl as u8 + s.modifiers.shift as u8,
            )
        });

        crate::startup::mark("shortcuts");
        let mut command_titles = HashMap::new();
        collect_titles(&resources::menu("IDR_M30_MENU").items, &mut command_titles);
        for (title, id) in
            crate::agent::palette_entries().chain(crate::ai_complete::palette_entries())
        {
            command_titles.insert(id, title);
        }
        command_titles.insert(
            crate::cloud::CMD_CLOUD_SYNC,
            crate::cloud::CLOUD_SYNC_TITLE.to_string(),
        );
        command_titles.insert(
            crate::print_ui::CMD_EXPORT_PDF,
            crate::print_ui::EXPORT_PDF_TITLE.to_string(),
        );
        for (title, id) in crate::convert_ui::palette_entries() {
            command_titles.insert(id, title);
        }
        for (title, id) in crate::publish::palette_entries() {
            command_titles.insert(id, title);
        }
        #[cfg(not(target_arch = "wasm32"))]
        for (title, id) in crate::live_page::palette_entries() {
            command_titles.insert(id, title);
        }
        command_titles.insert(
            crate::cloud::CMD_CLOUD_SESSIONS,
            crate::cloud::CLOUD_SESSIONS_TITLE.to_string(),
        );
        for (id, title) in crate::extensions::titles() {
            command_titles.insert(id, title.to_string());
        }

        crate::startup::mark("command titles");
        let palette =
            crate::palette::Palette::new(&resources::menu("IDR_M30_MENU").items, palette_extras());
        crate::startup::mark("command palette and context menus");
        let cloud = crate::cloud::Cloud::new(ctx);
        crate::startup::mark("Cloud sync");
        let extensions = crate::extensions::Extensions::new();
        crate::startup::mark("extensions");
        let windows = crate::multiwindow::Windows::start(ctx);
        crate::startup::mark("windows");
        let mut app = App {
            gpu: Default::default(),
            tabs: Vec::new(),
            active: 0,
            next_tab_id: 1,
            settings: EditorSettings {
                font_size: DEFAULT_FONT_SIZE,
                document_font: None,
                tab_width: 4,
                indent: Default::default(),
                auto_indent: Default::default(),
                indent_kind: Default::default(),
                pairs: Default::default(),
                lang_pairs: Default::default(),
                rainbow: false,
                delimiters: ('(', ')', false),
                show_whitespace: false,
                show_eol: false,
                show_npc: false,
                show_cc: true,
                indent_guides: true, // on by default in Notepad++
                word_wrap: false,
                wrap: Default::default(),
                wrap_symbol: false,
                multi_editing: true,
                column_to_multi: true,
                prefs: Default::default(),
                colors: theme.editor,
                font_style: Default::default(),
                markdown_tables: false,
                sticky_scroll: false,
                backdrop: None,
                cats: Default::default(),
                fps_counter: false,
                power: Default::default(),
                minimap: true,
                scroll_marks: true,
                typewriter: false,
            },
            bar,
            toolbar_style,
            toolbar_icon_px,
            tab_icons,
            tab_icon_px,
            menu_bar_state: Default::default(),
            decorations: None,
            dialog_font: String::new(),
            dialog_font_pending: false,
            dialog_face: None,
            script_face: None,
            localization: crate::native_lang::ENGLISH.to_string(),
            shortcuts,
            shortcut_text,
            command_titles,
            dialogs,
            palette,
            collab: Default::default(),
            breadcrumbs: Default::default(),
            line_said: Default::default(),
            nav: Default::default(),
            vim: crate::vim::Vim::new(),
            vim_tab: None,
            helix: crate::helix::Helix::new(),
            helix_tab: None,
            chords: Default::default(),
            prefs_style: Default::default(),
            setup: Default::default(),
            compares: Default::default(),
            compare_look: Default::default(),
            folder_compare: Default::default(),
            merge: Default::default(),
            images: Default::default(),
            ocr: Default::default(),
            hex: Default::default(),
            huge: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            saves: Default::default(),
            lossy: Default::default(),
            overwrites: Default::default(),
            open_many: Default::default(),
            logs: Default::default(),
            canvas: Default::default(),
            board_items: Default::default(),
            umlet: Default::default(),
            diagram: Default::default(),
            help: Default::default(),
            todo: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            quick_note: Default::default(),
            kanban: Default::default(),
            pdfs: Default::default(),
            tasks: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            build_errors: Default::default(),
            tests: Default::default(),
            profiler: Default::default(),
            repl: Default::default(),
            scripts: Default::default(),
            http: Default::default(),
            finder: Default::default(),
            notes: Default::default(),
            sftp: Default::default(),
            devcontainers: Default::default(),
            trust: Default::default(),
            fence: Default::default(),
            restricted: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            live_page: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            connections: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            helpers: Default::default(),
            leaks: Default::default(),
            hide_secrets: false,
            semantic: Default::default(),
            replace_files: Default::default(),
            structural: Default::default(),
            formatters: Default::default(),
            cmdline: Default::default(),
            crash: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            safe_start: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            backup: Default::default(),
            #[cfg(target_os = "linux")]
            app_menu: Default::default(),
            encryption: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            master_password: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            away: Default::default(),
            macros: Default::default(),
            panels: Default::default(),
            sync_scroll: (false, false),
            multi_select: Default::default(),
            theme,
            status_message: None,
            close_queue: VecDeque::new(),
            save_or_not_answer: None,
            save_box: None,
            close_all_answer: None,
            exit_after_close: false,
            allow_exit: false,
            title: String::new(),
            pending_commands: Vec::new(),
            tray: crate::tray::Tray::default(),
            monitor: Default::default(),
            watch: Default::default(),
            opening: Default::default(),
            editorconfig: Default::default(),
            switcher: Default::default(),
            prefs_state: Default::default(),
            mcp: Default::default(),
            integrations: Default::default(),
            clipper: Default::default(),
            git: Default::default(),
            faded_text: Default::default(),
            terminal: Default::default(),
            agent: Default::default(),
            ai_complete: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            offline: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            dictation: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            note_audio: Default::default(),
            markdown: Default::default(),
            wiki: Default::default(),
            note_props: Default::default(),
            note_query: Default::default(),
            live_markdown: Default::default(),
            ink: Default::default(),
            data_view: Default::default(),
            table_view: Default::default(),
            tables: Default::default(),
            database: Default::default(),
            screenshot: None,
            pace: Default::default(),
            frame_rate: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            sleep: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            low_memory: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            bench: crate::bench::start(),
            cloud,
            profiles: crate::profiles::Profiles::new(launch.cmdline.profile.is_some()),
            extensions,
            ext_tools: Default::default(),
            debugger: Default::default(),
            touch: false,
            session: crate::session::Local::new(crate::session::new_id()),
            windows,
            #[cfg(not(target_arch = "wasm32"))]
            leaving: Default::default(),
            lsp: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            python_env: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            python_packages: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            toolchains: Default::default(),
            syntax: Default::default(),
            tab_drag: None,
            tab_rects: Vec::new(),
            first_tabs: HashMap::new(),
            tab_bar_rect: Rect::NOTHING,
            special_paste: None,
            ask: None,
            modes: Default::default(),
            zen: Default::default(),
            workspace_panels: Default::default(),
            saved_workspaces: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            window_place: Default::default(),
            updater: Default::default(),
            run_history: Vec::new(),
            plugins_admin: Default::default(),
            udl: Default::default(),
            views: Default::default(),
            conversion_panel: Default::default(),
            spell: Default::default(),
            deceptive: Default::default(),
            grammar: Default::default(),
            find_results: Default::default(),
            autocomplete: Default::default(),
            clipboard_history: Default::default(),
            project_panels: Default::default(),
            udl_pending: None,
            styler: Default::default(),
            user_commands: Vec::new(),
            place_keys: Vec::new(),
            scintilla_keys: Default::default(),
            zoom_wheel: 0.0,
            zoom: 0.0,
            terminal_zoom: 0,
            interface_zoom: crate::interface_zoom::DEFAULT,
            interface_scale: 1.0,
            system_text: 1.0,
            editor_font: Default::default(),
            editor_font_base: None,
            backdrops: Default::default(),
            convert: Default::default(),
            publish: Default::default(),
            print_ui: Default::default(),
            file_prefs: Default::default(),
            closed_unsaved: Default::default(),
            undo_history: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            autosave: Default::default(),
            snippets: Default::default(),
            config: Default::default(),
            npp: Default::default(),
            nexplugins: Default::default(),
        };
        crate::config::Config::finish(&mut app, &stored, dialog_defaults);
        crate::system_prefs::attach(ctx);
        crate::interface_zoom::apply(&app, ctx);
        crate::native_lang::startup(&app.localization, launch.localization.as_deref());
        crate::startup::mark("App struct");
        // before anything connects
        #[cfg(not(target_arch = "wasm32"))]
        crate::ssh_trust::begin(ctx);
        // The session first: files of the command line join it.
        app.opening.set_wake(ctx);
        #[cfg(windows)]
        crate::terminal::distros::look(ctx);
        crate::platform::startup(&mut app, ctx, &launch);
        #[cfg(not(target_arch = "wasm32"))]
        {
            app.tray.prelaunch = launch.system_tray;
        }
        crate::startup::mark("session restored");
        // the files, and the switches for them (-n, -l, -ro, -qt...)
        #[cfg(not(target_arch = "wasm32"))]
        let workspace = launch.folders_as_workspace;
        #[cfg(target_arch = "wasm32")]
        let workspace = false;
        // a folder in a new window leaves the folders of the others alone
        #[cfg(not(target_arch = "wasm32"))]
        // (also one whose drive does not say what it is)
        if launch.new_window
            && (launch.files.iter()).any(|f| crate::drives::is_dir(f) != Some(false))
        {
            crate::session::keep_own_folders(&mut app);
        }
        crate::cmdline::startup(&mut app, ctx, &launch.cmdline, &launch.files, workspace);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some((old, new)) = &launch.diff {
            crate::folder_compare::open_pair(&mut app, ctx, old, new);
        }
        #[cfg(not(target_arch = "wasm32"))]
        crate::crash::startup(&mut app);
        #[cfg(not(target_arch = "wasm32"))]
        crate::prefs::tell_silent(&mut app);
        #[cfg(not(target_arch = "wasm32"))]
        crate::safe_start::startup(&mut app, ctx);
        #[cfg(not(target_arch = "wasm32"))]
        crate::backup::startup(&mut app);
        #[cfg(not(target_arch = "wasm32"))]
        crate::replace_files::startup(&mut app, ctx);
        #[cfg(not(target_arch = "wasm32"))]
        crate::merge::startup(&mut app, launch.wait, launch.merge.as_ref());
        if app.tabs.is_empty() {
            app.new_document();
        } else if crate::file_prefs::new_document_at_startup(&app)
            && !app
                .tabs
                .iter()
                .any(|t| t.doc.path.is_none() && !t.doc.is_dirty() && t.doc.len_chars() == 0)
        {
            // Preferences > New Document: "Always open a new document in
            // addition at startup"
            app.new_document();
        }
        // Development hooks: run commands at startup and save a screenshot.
        if let Ok(list) = std::env::var("NOTEPADEX_COMMANDS") {
            app.pending_commands = list
                .split(',')
                .filter_map(|n| resources::command_id(n.trim()).or_else(|| n.trim().parse().ok()))
                .collect();
        }
        crate::startup::mark("command line files opened");
        // The grammars of the open documents compile in the background
        // while the window comes up, the visible one first.
        app.syntax.set_wake(ctx);
        let mut order: Vec<usize> = (0..app.tabs.len()).collect();
        order.sort_by_key(|&i| i != app.active);
        for i in order {
            let language = crate::lsp::language_of(&app, i);
            app.syntax.prepare(language, &app.tabs[i].doc);
        }
        crate::scripts::load(&mut app);
        crate::shortcuts::load(&mut app);
        app.udl.load();
        crate::startup::mark("shortcuts.xml and user languages");
        if let Ok(list) = std::env::var("NOTEPADEX_PREFS") {
            crate::editing_prefs::set_from_env(&mut app.dialogs, &list);
        }
        if let Ok(query) = std::env::var("NOTEPADEX_PALETTE") {
            app.palette.show(&query);
        }
        if let Ok(spec) = std::env::var("NOTEPADEX_PREFS") {
            app.dialogs.set_preferences(&spec);
        }
        if std::env::var_os("NOTEPADEX_DROPBOX_SYNC").is_some() {
            app.cloud.window_open = true;
        }
        // NOTEPADEX_SFTP=user@host:port: the server browser, connected
        #[cfg(not(target_arch = "wasm32"))]
        if let Ok(server) = std::env::var("NOTEPADEX_SFTP") {
            crate::sftp::dev_open(&mut app, &server);
        }
        // NOTEPADEX_REMOTE_FOLDER=sftp://user@host:port/path: a remote
        // folder in the Explorer; NOTEPADEX_SFTP_FOLDER=user@host: the
        // Open Remote Folder window
        #[cfg(not(target_arch = "wasm32"))]
        if let Some((server, path)) = std::env::var("NOTEPADEX_REMOTE_FOLDER")
            .ok()
            .and_then(|u| crate::sftp::parse_url(&u))
        {
            crate::remote::open_folder(&mut app, &server, &path);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Ok(server) = std::env::var("NOTEPADEX_SFTP_FOLDER") {
            crate::sftp::dev_open(&mut app, &server);
            crate::sftp::dev_folder_mode(&mut app);
        }
        // NOTEPADEX_DEVCONTAINER=folder: the Dev Container window on it;
        // with NOTEPADEX_DEVCONTAINER_OPEN, it opens in its container
        #[cfg(not(target_arch = "wasm32"))]
        if let Ok(folder) = std::env::var("NOTEPADEX_DEVCONTAINER") {
            let open = std::env::var_os("NOTEPADEX_DEVCONTAINER_OPEN").is_some();
            crate::devcontainer::dev_open(&mut app, ctx, &folder, open);
        }
        #[cfg(not(target_arch = "wasm32"))]
        crate::collab::dev_start(&mut app, ctx);
        if std::env::var("NOTEPADEX_DEMO_SESSIONS").is_ok() {
            crate::cloud::demo_sessions(&mut app);
        }
        // NOTEPADEX_SPLITS=right,bottom,left: tabs dragged to the edges of
        // the views, one after the other
        if let Ok(spec) = std::env::var("NOTEPADEX_SPLITS") {
            crate::views::dev_splits(&mut app, &spec);
        }
        if let Ok(path) = std::env::var("NOTEPADEX_SCREENSHOT") {
            app.screenshot = Some((PathBuf::from(path), 0));
        }
        // NOTEPADEX_EMBED_DIALOGS: dialogs drawn inside the main window
        // (as in the web app), so that a screenshot shows them
        if std::env::var_os("NOTEPADEX_EMBED_DIALOGS").is_some() {
            ctx.set_embed_viewports(true);
        }
        if stored.is_empty() {
            crate::setup::first_start(&mut app, ctx);
        }
        app
    }

    // ----- documents -------------------------------------------------------

    pub fn new_document(&mut self) {
        // Notepad++ reuses the lowest free "new N" number.
        let mut n = 1;
        while self
            .tabs
            .iter()
            .any(|t| t.doc.path.is_none() && t.untitled == format!("new {n}"))
        {
            n += 1;
        }
        self.push_tab(Document::new(), format!("new {n}"));
        // Preferences > New Document: line ending, encoding and language
        crate::file_prefs::setup_new_document(self);
    }

    pub fn push_tab(&mut self, doc: Document, untitled: String) {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs.push(Tab {
            id,
            doc,
            view: ViewState {
                focus: true,
                ..Default::default()
            },
            untitled,
            pinned: false,
            colour: None,
            split: Default::default(),
        });
        self.active = self.tabs.len() - 1;
        // Preferences > Editing 1 > Enable word wrap by default for each
        // document
        let editing = crate::editing_prefs::read(&self.dialogs);
        if editing.wrap_by_default {
            self.settings.word_wrap = true;
        }
        // ... > Enable sticky scroll by default for each document
        if editing.sticky_by_default {
            self.settings.sticky_scroll = true;
        }
    }

    /// Opens `path`, or goes to its tab. A file that takes long to read
    /// opens a little later (crate::opening): what is to be done with the
    /// document goes into [`open_path_then`](Self::open_path_then).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_path(&mut self, path: &std::path::Path) {
        let _doing = crate::freeze::doing("opening a file");
        crate::opening::open(self, path, None);
    }

    /// The web app: opened once its browser has read it.
    #[cfg(target_arch = "wasm32")]
    pub fn open_path(&mut self, path: &std::path::Path) {
        let path = nex_core::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if let Some(i) = self
            .tabs
            .iter()
            .position(|t| t.doc.path.as_deref() == Some(&path))
        {
            self.activate(i);
            return;
        }
        let again = path.clone();
        if !crate::platform::web_fs::wait_for(&path, move |app| app.open_path(&again)) {
            crate::opening::open_here(self, &path);
        }
    }

    /// Opens `path` and does `then` with its document in front, which can be
    /// a little later. A file that cannot be opened, or opens as something
    /// else than a document, ends there.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_path_then(
        &mut self,
        path: &std::path::Path,
        then: impl FnOnce(&mut App) + 'static,
    ) {
        crate::opening::open(self, path, Some(Box::new(then)));
    }

    #[cfg(target_arch = "wasm32")]
    pub fn open_path_then(
        &mut self,
        path: &std::path::Path,
        then: impl FnOnce(&mut App) + 'static,
    ) {
        self.open_path(path);
        if crate::platform::is_waiting(path) {
            crate::platform::web_fs::after(path, then);
        } else {
            then(self);
        }
    }

    /// Opens a document from its content, for hosts that hand over files as
    /// bytes (the web app's file picker, files dropped on the page). `name`
    /// is the file name; there is no directory.
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub fn open_bytes(&mut self, name: &str, bytes: &[u8]) {
        if crate::encryption::intercept_bytes(self, name, bytes) {
            return;
        }
        if crate::repl::intercept_bytes(self, name, bytes)
            || crate::csv_view::excel::intercept_bytes(self, name, bytes)
        {
            return;
        }
        let mut doc = Document::from_bytes(bytes);
        doc.path = Some(PathBuf::from(name));
        self.push_opened(doc);
    }

    pub(crate) fn push_opened(&mut self, doc: Document) {
        // An untouched "new 1" is replaced by the first opened file.
        if self.tabs.len() == 1
            && self.tabs[0].doc.path.is_none()
            && !self.tabs[0].doc.is_dirty()
            && self.tabs[0].doc.len_chars() == 0
            && !crate::folder_compare::shows(self, 0)
            && !crate::help::shows(self, 0)
        {
            self.tabs.clear();
        }
        self.push_tab(doc, String::new());
    }

    pub fn activate(&mut self, index: usize) {
        let from = self.active;
        crate::views::before_activate(self, from, index);
        self.activate_raw(index);
    }

    /// Gives tab `index` the focus, without the work of the views.
    pub fn activate_raw(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active = index;
            self.tabs[index].view.focus = true;
            self.tabs[index].view.reveal_caret = true;
        }
    }

    pub fn tab(&mut self) -> &mut Tab {
        let i = self.active.min(self.tabs.len() - 1);
        &mut self.tabs[i]
    }

    pub fn doc(&mut self) -> &mut Document {
        &mut self.tab().doc
    }

    /// Removes a tab without asking; keeps at least one document open.
    pub fn remove_tab(&mut self, id: u64) {
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        crate::views::before_remove(self, i);
        let closed = self.tabs.remove(i);
        self.syntax.forget(id);
        #[cfg(not(target_arch = "wasm32"))]
        self.git.forget(id);
        self.lsp.forget(id);
        self.udl.forget(id);
        self.panels.function_list.forget(id);
        self.file_prefs.forget(id);
        if let Some(path) = &closed.doc.path {
            crate::file_prefs::closed(self, path);
        }
        if self.tabs.is_empty() {
            self.new_document();
        } else {
            if i < self.active || self.active >= self.tabs.len() {
                self.active = self.active.saturating_sub(1);
            }
            let a = self.active;
            self.activate(a);
        }
    }

    /// Removes a tab the user closed. Tab Bar > Exit on close the last
    /// tab: closing the only document quits.
    fn close_tab(&mut self, id: u64) {
        let last = self.tabs.len() == 1;
        self.remove_tab(id);
        let exit = self
            .dialogs
            .preference_page(crate::window_prefs::TAB_BAR)
            .checked("IDC_CHECK_TAB_LAST_EXIT");
        if last && exit && !self.is_exiting() && !crate::platform::IS_WEB {
            self.pending_commands.push(cmd::IDM_FILE_EXIT);
        }
    }

    /// Closes this window without asking about anything: its documents
    /// went to other windows.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub fn close_window_now(&mut self, ctx: &egui::Context) {
        crate::saved_workspaces::before_exit(self);
        self.tabs.clear();
        self.new_document();
        self.close_queue.clear();
        self.allow_exit = true;
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    /// Where a tab of another window goes when it is dropped at `p` (in this
    /// window's coordinates), and what shows it meanwhile. None: beside the
    /// active tab's view, at the end.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub fn arrival(&self, p: egui::Pos2) -> Option<(crate::multiwindow::Arrival, Rect)> {
        use crate::multiwindow::Arrival;
        let tb = crate::window_prefs::TabBar::read(
            self.dialogs.preference_page(crate::window_prefs::TAB_BAR),
        );
        let bar = self.tab_bar_rect;
        if bar.is_positive() && near_tab_bar(&tb, bar, p) {
            let rects = &self.tab_rects;
            let index = crate::multiwindow::insert_index(&tb, bar, rects, None, p);
            // a line between the two tabs it goes between
            let (tab, after) = match rects.get(index) {
                Some(r) => (*r, false),
                None => (rects.last().copied().unwrap_or(bar), true),
            };
            let line = match (tb.vertical, after) {
                (false, false) => Rect::from_min_max(tab.left_top(), tab.left_bottom()),
                (false, true) => Rect::from_min_max(tab.right_top(), tab.right_bottom()),
                (true, false) => Rect::from_min_max(tab.left_top(), tab.right_top()),
                (true, true) => Rect::from_min_max(tab.left_bottom(), tab.right_bottom()),
            };
            return Some((Arrival::Tab(index), line.expand(1.5)));
        }
        // an untouched "new 1" makes room for it: there is nothing to split
        if crate::multiwindow::is_untouched(self) {
            let area = self.views.area;
            return area.contains(p).then_some((
                Arrival::View(crate::views::Drop::Into(crate::views::MAIN)),
                area,
            ));
        }
        crate::views::drop_target(self, None, p).map(|(d, r)| (Arrival::View(d), r))
    }

    /// The tab bar of a window that is not split: its views have none.
    pub fn single_tab_bar(&self) -> Rect {
        if crate::views::is_split(self) {
            Rect::NOTHING
        } else {
            self.tab_bar_rect
        }
    }

    /// Shows where a dragged tab goes if it is dropped now.
    pub fn paint_drop(&self, ctx: &egui::Context, rect: Rect) {
        let t = self.theme;
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("tab_drop_target"),
        ));
        painter.rect_filled(rect, 0.0, t.accent.gamma_multiply(0.25));
        painter.rect_stroke(
            rect,
            0.0,
            Stroke::new(2.0, t.accent),
            egui::StrokeKind::Inside,
        );
    }

    /// Escape lets go of a dragged tab: it stays where it is.
    fn cancel_tab_drag(&mut self, ctx: &egui::Context) {
        if self.tab_drag.is_some() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.tab_drag = None;
        }
    }

    /// Moves a tab to `to` in the tab bar, keeping the active one active.
    pub fn move_tab(&mut self, from: usize, to: usize) {
        if from == to || from >= self.tabs.len() || to >= self.tabs.len() {
            return;
        }
        let active_id = self.tabs[self.active.min(self.tabs.len() - 1)].id;
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = self
            .tabs
            .iter()
            .position(|t| t.id == active_id)
            .unwrap_or(0);
    }

    /// Follows a dragged tab: along the tab bar it changes places with its
    /// neighbours (the tab bar's first tab is tab `first`); dropped near an
    /// edge of the editor area, or over the other view, it goes into a view
    /// there; dropped in the middle of its own view it opens in a new window
    /// (a maximized window has no outside to drop it on), and so it does out
    /// of the window, or it goes to the NotepadEX window there.
    fn drag_tab(
        &mut self,
        ui: &Ui,
        tb: &crate::window_prefs::TabBar,
        first: usize,
        rects: &[Rect],
        bar: Rect,
    ) {
        let Some(mut drag) = self.tab_drag else {
            return;
        };
        let ctx = ui.ctx().clone();
        let Some(index) = self.tabs.iter().position(|t| t.id == drag.id) else {
            self.tab_drag = None;
            return;
        };
        if let Some(p) = ctx.input(|i| i.pointer.latest_pos()) {
            drag.pointer = p;
        }
        let outside_window = !ctx.content_rect().contains(drag.pointer);
        // Pulled out: away from the tab bar, past the last tab (towards a
        // window that overlaps this one), or out of the window. Once out,
        // it comes back only over the tab bar.
        let tabs_right = rects.last().map_or(bar.left(), |r| r.right());
        let away = if tb.vertical {
            outside_window || !bar.expand(TAB_DETACH_DISTANCE).contains(drag.pointer)
        } else {
            outside_window
                || drag.pointer.y < bar.top() - TAB_DETACH_DISTANCE
                || drag.pointer.y > bar.bottom() + TAB_DETACH_DISTANCE
                || drag.pointer.x > tabs_right + 2.0 * TAB_DETACH_DISTANCE
        };
        drag.detached = crate::multiwindow::MULTI_WINDOW
            && (away || (drag.detached && !bar.expand(4.0).contains(drag.pointer)));
        let released = ctx.input(|i| !i.pointer.primary_down());
        // over the editor area, away from its own tab bar: a view there
        let near_bar = near_tab_bar(tb, bar, drag.pointer);
        // the pointer on the screen, in pixels: windows on screens of
        // different scales do not agree on points
        let ppp = ctx.pixels_per_point();
        let origin = ctx.input(|i| {
            let v = i.viewport();
            v.inner_rect.or(v.outer_rect)
        });
        let screen = origin.map(|o| (o.min + drag.pointer.to_vec2()) * ppp);
        // over another NotepadEX window, which shows where the tab would go
        let elsewhere = drag.detached
            && screen.is_some_and(|s| {
                crate::multiwindow::over_another(self, &ctx, s, outside_window, !released)
            });
        let target = (!near_bar && !outside_window && !elsewhere)
            .then(|| crate::views::drop_target(self, Some(drag.id), drag.pointer))
            .flatten();
        if let Some((_, preview)) = target.filter(|_| !released) {
            // the part of the editor area it would take
            self.paint_drop(&ctx, preview);
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            self.tab_drag = Some(drag);
            ctx.request_repaint();
            return;
        }
        if let (true, Some((drop, _))) = (released, target) {
            self.tab_drag = None;
            crate::views::drop_tab(self, drag.id, drop);
            return;
        }
        // the middle of its own view: a window of its own
        let new_window = drag.detached
            && !near_bar
            && !outside_window
            && !elsewhere
            && self.tabs.len() > 1
            && self.views.area.contains(drag.pointer);
        let local = index.wrapping_sub(first);
        if (!drag.detached || (near_bar && !elsewhere)) && index >= first && local < rects.len() {
            // the place among the other tabs
            let to = crate::multiwindow::insert_index(tb, bar, rects, Some(local), drag.pointer);
            self.move_tab(index, first + to);
        }
        if !released {
            if drag.detached {
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            }
            if drag.detached && !outside_window && !elsewhere {
                // the tab follows the pointer while it is over this window
                let name = self.tabs[index].name();
                let theme = self.theme;
                if new_window {
                    self.paint_new_window(&ctx, drag.pointer - drag.grab);
                }
                egui::Area::new(egui::Id::unique("tab_drag_ghost"))
                    .order(egui::Order::Tooltip)
                    .fixed_pos(drag.pointer - drag.grab)
                    .interactable(false)
                    .show(&ctx, |ui| {
                        egui::Frame::new()
                            .fill(theme.ctrl_bg)
                            .stroke(Stroke::new(1.0, theme.edge))
                            .inner_margin(egui::Margin::symmetric(8, 3))
                            .show(ui, |ui| {
                                ui.label(egui::RichText::new(name).color(theme.text).size(12.0));
                            });
                    });
            }
            self.tab_drag = Some(drag);
            ctx.request_repaint();
            return;
        }
        self.tab_drag = None;
        if !drag.detached {
            return;
        }
        let Some(screen) = screen else {
            // the system does not say where the window is (Wayland)
            if new_window || (outside_window && self.tabs.len() > 1) {
                crate::multiwindow::to_new_window(self, &ctx, index, false);
            }
            return;
        };
        // the new window puts the tab under the pointer, at the place the
        // first tab has in this window
        // (if its bar starts at that tab)
        let grab = (bar.min.to_vec2() + drag.grab) * ppp;
        let place = crate::multiwindow::Dropped {
            screen,
            grab,
            outside_window,
            new_window: new_window || outside_window,
        };
        crate::multiwindow::drop_outside(self, &ctx, drag.id, place);
    }

    /// The outline of the window a dragged tab would open, its tab at `at`.
    fn paint_new_window(&self, ctx: &egui::Context, at: egui::Pos2) {
        let t = self.theme;
        let size = (self.views.area.size() * 0.5).min(vec2(420.0, 270.0));
        let window = Rect::from_min_size(at - vec2(8.0, 8.0), size);
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("tab_new_window"),
        ));
        painter.rect_filled(window, 4.0, t.accent.gamma_multiply(0.25));
        painter.rect_stroke(
            window,
            4.0,
            Stroke::new(2.0, t.accent),
            egui::StrokeKind::Inside,
        );
        painter.text(
            window.center(),
            egui::Align2::CENTER_CENTER,
            crate::native_lang::ui("New window"),
            FontId::proportional(14.0),
            t.text,
        );
    }

    /// True while the application is on its way out: tabs that disappear
    /// now are not documents the user closed.
    pub fn is_exiting(&self) -> bool {
        self.exit_after_close || self.allow_exit
    }

    pub fn request_close(&mut self, ids: impl IntoIterator<Item = u64>) {
        self.close_queue.extend(ids);
    }

    pub fn notify(&mut self, ctx: &egui::Context, text: impl Into<String>) {
        let text = text.into();
        // a screen reader says it: it is all a command may show
        crate::a11y::announce(ctx, text.clone());
        self.status_message = Some((text, ctx.input(|i| i.time) + 4.0));
    }

    /// Adds a keyboard shortcut for command `id` (a saved macro), shown as
    /// `text` in the menus.
    pub fn bind_shortcut(&mut self, shortcut: KeyboardShortcut, id: i32, text: String) {
        self.shortcuts.retain(|(s, _)| *s != shortcut);
        self.shortcuts.push((shortcut, id));
        self.shortcut_text.insert(id, text);
    }

    pub fn shortcut_text(&self, id: i32) -> Option<String> {
        self.shortcut_text.get(&id).cloned()
    }

    /// The name of a command, of those with one.
    pub fn known_title(&self, id: i32) -> Option<String> {
        self.command_titles.get(&id).cloned()
    }

    pub fn command_title(&self, id: i32) -> String {
        self.command_titles
            .get(&id)
            .cloned()
            .or_else(|| resources::npp().command_names.get(&id).cloned())
            .or_else(|| crate::bundled_plugins::title(id).map(String::from))
            .unwrap_or_else(|| id.to_string())
    }

    /// Closes queued documents, asking about unsaved changes one by one.
    /// With several unsaved documents queued, the question is Notepad++'s
    /// `IDD_DOSAVEORNOTBOX`, which adds "Yes to all" and "No to all". On
    /// Windows both are a box of the system ([`crate::save_box`]).
    fn pump_close_queue(&mut self, ctx: &egui::Context) {
        // (it goes away unless its question is still the one to ask)
        let mut save_box = self.save_box.take();
        while let Some(&id) = self.close_queue.front() {
            let Some(i) = self.tabs.iter().position(|t| t.id == id) else {
                self.close_queue.pop_front();
                continue;
            };
            // a huge file is saved in the background, and closed then
            if crate::huge_view::saving(self, i) {
                return;
            }
            // so is one whose encoding cannot hold it, once that is answered
            if crate::lossy_save::asks(self, i) {
                return;
            }
            // and one whose file another program changed
            if crate::overwrite::asks(self, i) {
                return;
            }
            // and what is being saved is closed once it is written
            if crate::saving::of_tab(self, i) {
                crate::saving::wait_box(self, ctx);
                return;
            }
            if !self.tabs[i].doc.is_dirty()
                || crate::views::has_twin(self, i)
                || crate::collab::kept_elsewhere(self, i)
            {
                self.close_queue.pop_front();
                self.close_tab(id);
                continue;
            }
            // one that saves itself is written, and closed then
            #[cfg(not(target_arch = "wasm32"))]
            if crate::autosave::before_close(self, i) {
                continue;
            }
            // Ask: Save file "name" ?
            if self.active != i {
                self.activate(i);
            }
            let answer = match self.close_all_answer {
                Some(all) => Some(all),
                None if crate::save_box::OF_SYSTEM => {
                    crate::save_box::answer(self, ctx, i, save_box.take())
                }
                None if self.unsaved_in_close_queue() > 1 => match self.save_or_not_answer.take() {
                    Some(a) => Some(a),
                    None => {
                        if self.dialogs.generic_state(SAVE_OR_NOT).is_none() {
                            let name = self.tabs[i].full_name();
                            let text = crate::native_lang::control(
                                SAVE_OR_NOT,
                                IDC_DOSAVEORNOTTEXT,
                                "Save file \"$STR_REPLACE$\" ?",
                            )
                            .replace("$STR_REPLACE$", &name);
                            let s = self.dialogs.open_generic(SAVE_OR_NOT);
                            *s = crate::dialog::DialogState::default();
                            s.set_text("IDC_DOSAVEORNOTTEXT", text);
                        }
                        return;
                    }
                },
                None => {
                    let name = self.tabs[i].full_name();
                    let mut answer = None;
                    let modal = crate::a11y::modal(ctx, egui::Id::unique("save_or_not"), |ui| {
                        ui.set_min_width(crate::narrow::width(ui.ctx(), 300.0));
                        ui.heading("Save");
                        ui.add_space(8.0);
                        ui.label(crate::said!("Save file \"{name}\" ?"));
                        ui.add_space(12.0);
                        answer = crate::a11y::answers(ui, &["Yes", "No", "Cancel"])
                            .map(|i| [SaveOrNot::Yes, SaveOrNot::No, SaveOrNot::Cancel][i]);
                    });
                    if modal.should_close() {
                        answer = answer.or(Some(SaveOrNot::Cancel));
                    }
                    answer
                }
            };
            match answer {
                Some(a @ (SaveOrNot::Yes | SaveOrNot::YesToAll)) if !crate::platform::IS_WEB => {
                    if a == SaveOrNot::YesToAll {
                        self.close_all_answer = Some(SaveOrNot::Yes);
                    }
                    if !self.save_in_background(i, false) && !crate::lossy_save::asks(self, i) {
                        self.stop_closing();
                    }
                }
                Some(a @ (SaveOrNot::Yes | SaveOrNot::YesToAll)) => {
                    if self.save_tab(i, false) {
                        if a == SaveOrNot::YesToAll {
                            self.close_all_answer = Some(SaveOrNot::Yes);
                        }
                        // closed once it is written
                        if crate::saving::of_tab(self, i) {
                            continue;
                        }
                        self.close_queue.pop_front();
                        self.close_tab(id);
                    } else if crate::lossy_save::asks(self, i) || crate::overwrite::asks(self, i) {
                        return;
                    } else {
                        crate::platform::close_once_saved(id);
                        self.close_queue.clear();
                        self.exit_after_close = false;
                    }
                }
                Some(a @ (SaveOrNot::No | SaveOrNot::NoToAll)) => {
                    if a == SaveOrNot::NoToAll {
                        self.close_all_answer = Some(SaveOrNot::No);
                    }
                    self.close_queue.pop_front();
                    // discard: drop the tab even though it is dirty
                    let copy = crate::closed_unsaved::take(self, i);
                    let tab_id = self.tabs[i].id;
                    self.close_tab(tab_id);
                    crate::closed_unsaved::keep(self, copy);
                }
                Some(SaveOrNot::Cancel) => {
                    self.close_queue.clear();
                    self.exit_after_close = false;
                }
                None => return,
            }
        }
        self.close_all_answer = None;
        self.save_or_not_answer = None;
        self.dialogs.close_generic(SAVE_OR_NOT);
        if self.exit_after_close {
            self.exit_after_close = false;
            self.allow_exit = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    /// Closes nothing more: a document could not be saved.
    pub(crate) fn stop_closing(&mut self) {
        self.close_queue.clear();
        self.exit_after_close = false;
    }

    /// How many queued documents would ask to be saved.
    pub(crate) fn unsaved_in_close_queue(&self) -> usize {
        self.close_queue
            .iter()
            .filter_map(|id| self.tabs.iter().position(|t| t.id == *id))
            .filter(|&i| {
                self.tabs[i].doc.is_dirty()
                    && !crate::views::has_twin(self, i)
                    && !crate::collab::kept_elsewhere(self, i)
            })
            .count()
    }

    /// Saves a document, asking for a file name when it has none or when
    /// `ask` is set. Returns false when the user cancelled or it failed.
    /// Waits until the file is written, for callers that need that (but
    /// for huge files); [`App::save_in_background`] does not.
    pub fn save_tab(&mut self, index: usize, ask: bool) -> bool {
        self.save(index, ask, true)
    }

    /// Begins to save a document, asking for a file name when it has none
    /// or when `ask` is set. Returns false when the user cancelled; when
    /// writing fails later, [`crate::saving`] says so.
    pub fn save_in_background(&mut self, index: usize, ask: bool) -> bool {
        self.save(index, ask, false)
    }

    fn save(&mut self, index: usize, ask: bool, wait: bool) -> bool {
        let _doing = crate::freeze::doing("saving a file");
        if crate::cmdline::saving_forbidden(self) {
            self.dialogs.message(
                "Save",
                "Saving is disabled: NotepadEX was started with -fullReadOnlySavingForbidden.",
            );
            return false;
        }
        // a file of somebody else's folder is saved there
        if !ask && crate::collab::save(self, index) {
            return true;
        }
        // a huge file: in the background (crate::huge_view)
        let shown = crate::views::document_index(self, index);
        if crate::huge_view::shows(self, shown) {
            return crate::huge_view::save(self, shown, ask);
        }
        // a script's handler can change the document, or close others
        let id = self.tabs[index].id;
        crate::scripts::before_save(self, index);
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else {
            return false;
        };
        crate::npp::saving(self, index, None);
        #[cfg(not(target_arch = "wasm32"))]
        {
            let started = crate::saving::start(self, index, ask);
            started.is_some_and(|save| !wait || crate::saving::wait(self, save))
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = wait;
            if crate::lossy_save::before_web_save(self, index, ask) {
                return false;
            }
            let saved = crate::platform::save_tab(self, index, ask);
            crate::npp::saving(self, index, Some(saved));
            // (what the browser is writing is saved once it says so)
            if saved && !crate::saving::of_tab(self, index) {
                self.saved(index);
            }
            saved
        }
    }

    /// Tab `index` was just written to its file.
    #[cfg(target_arch = "wasm32")]
    pub fn saved(&mut self, index: usize) {
        // what is on disk now is our own writing
        if let Some(path) = self.tabs[index].doc.path.clone() {
            let id = self.tabs[index].id;
            self.watch.synced(id, path);
        }
        self.after_save(index);
    }

    /// Tells the parts of the program that tab `index` was written.
    pub fn after_save(&mut self, index: usize) {
        crate::folder_compare::saved(self, None, index);
        crate::merge::saved(self, index);
        crate::editorconfig::saved(self, index);
        // a copy of a remote file goes to its server
        crate::sftp::saved(self, index);
        crate::scripts::saved(self, index);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(path) = self.tabs[index].doc.path.clone() {
            crate::context_menu::saved(self, &path);
        }
        crate::collab::saved(self, index);
        crate::test_explorer::saved(self, index);
    }

    // ----- user interface --------------------------------------------------

    fn menu_items(&self, ui: &mut Ui, items: &[MenuItem], clicked: &mut Option<i32>) {
        for item in items {
            match item {
                MenuItem::Separator => {
                    ui.separator();
                }
                // the open documents take the place of "Recent Window"
                MenuItem::Item { id, .. }
                    if *id == cmd::IDM_WINDOW_MRU_FIRST || *id == cmd::IDM_DROPLIST_LIST =>
                {
                    self.document_list(ui, 0..self.tabs.len(), Some(self.active), clicked);
                }
                // Preferences > Language: languages taken out of the menu
                MenuItem::Item { id, .. } if crate::lang_prefs::menu_hidden(self, *id) => {}
                MenuItem::Popup { items, .. }
                    if !items.is_empty()
                        && items.iter().all(|i| {
                            matches!(i, MenuItem::Item { id, .. }
                                if crate::lang_prefs::menu_hidden(self, *id))
                        }) => {}
                MenuItem::Item {
                    text, id, flags, ..
                } => {
                    if *id == cmd::IDM_DEBUGINFO
                        && !crate::platform::IS_WEB
                        && ui.button("Crash Reports...").clicked()
                    {
                        *clicked = Some(crate::crash::CMD_REPORTS);
                    }
                    if *id == cmd::IDM_FILE_EXIT {
                        // the recent files come before Exit
                        crate::file_prefs::recent_menu(self, ui, clicked);
                        #[cfg(not(target_arch = "wasm32"))]
                        {
                            use crate::away as a;
                            let mut button = egui::Button::new(a::TITLE);
                            if let Some(s) = self.shortcut_text(a::CMD_LOCK) {
                                button = button.shortcut_text(s);
                            }
                            if ui.add(button).clicked() {
                                *clicked = Some(a::CMD_LOCK);
                            }
                        }
                    }
                    let grayed = flags.iter().any(|f| f == "GRAYED");
                    let text = crate::native_lang::command(*id, text);
                    crate::menu_bar::entry(&text);
                    let mut button = if self.command_checked(*id) {
                        egui::Button::new(format!("✔ {}", strip_mnemonic(&text)))
                    } else {
                        egui::Button::new(strip_mnemonic(&text))
                    };
                    if let Some(s) = self.shortcut_text.get(id) {
                        // Ctrl+P is Go to File while the palette is on
                        if !(*id == cmd::IDM_FILE_PRINT
                            && *s == shown("Ctrl+P")
                            && self.go_to_file_key())
                        {
                            button = button.shortcut_text(s.as_str());
                        }
                    }
                    let enabled = !grayed && self.command_enabled(*id);
                    if ui.add_enabled(enabled, button).clicked() {
                        *clicked = Some(*id);
                    }
                    if *id == cmd::IDM_FILE_NEW {
                        // beyond Notepad++: a board in the JSON Canvas format
                        let nc = crate::canvas::CMD_NEW_CANVAS;
                        let mut button = egui::Button::new(crate::canvas::NEW_CANVAS_TITLE);
                        if let Some(s) = self.shortcut_text.get(&nc) {
                            button = button.shortcut_text(s.as_str());
                        }
                        if ui
                            .add(button)
                            .on_hover_text("A freeform board of cards, notes and links (.canvas)")
                            .clicked()
                        {
                            *clicked = Some(nc);
                        }
                        // beyond Notepad++: a diagram as UMLet's
                        if ui
                            .button(crate::umlet::NEW_TITLE)
                            .on_hover_text("UML and other diagrams, as UMLet's .uxf files")
                            .clicked()
                        {
                            *clicked = Some(crate::umlet::CMD_NEW);
                        }
                        // beyond Notepad++: Excalidraw's and draw.io's files
                        use crate::diagram as d;
                        for (title, tip, id) in [
                            (
                                d::NEW_EXCALIDRAW,
                                "A hand-drawn sketch, as Excalidraw's .excalidraw files",
                                d::CMD_NEW_EXCALIDRAW,
                            ),
                            (
                                d::NEW_DRAWIO,
                                "Flowcharts and other diagrams, as draw.io's .drawio files",
                                d::CMD_NEW_DRAWIO,
                            ),
                        ] {
                            if ui.button(title).on_hover_text(tip).clicked() {
                                *clicked = Some(id);
                            }
                        }
                        // beyond Notepad++: a board of tasks in columns
                        if ui
                            .button(crate::kanban::NEW_TITLE)
                            .on_hover_text(
                                "Tasks in columns, kept as plain Markdown (as Obsidian Kanban)",
                            )
                            .clicked()
                        {
                            *clicked = Some(crate::kanban::CMD_NEW);
                        }
                        // beyond Notepad++: templates, daily notes, scratchpad
                        crate::notes::file_menu(self, ui, clicked, &|id| {
                            self.shortcut_text.get(&id).cloned()
                        });
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    if *id == cmd::IDM_FILE_SAVEALL {
                        // beyond Notepad++: files that save themselves
                        use crate::autosave as a;
                        let tick = if a::checked(self) { "✔ " } else { "" };
                        let mut button = egui::Button::new(format!("{tick}{}", a::TITLE));
                        if let Some(s) = self.shortcut_text(a::CMD_SETTINGS) {
                            button = button.shortcut_text(s);
                        }
                        if ui.add(button).clicked() {
                            *clicked = Some(a::CMD_SETTINGS);
                        }
                    }
                    if *id == cmd::IDM_VIEW_DISTRACTIONFREE {
                        // beyond Notepad++: the text alone, and the caret's
                        // line in the middle
                        for (id, title) in crate::zen::MENU {
                            let tick = if self.command_checked(id) { "✔ " } else { "" };
                            let mut button = egui::Button::new(format!("{tick}{title}"));
                            if let Some(s) = self.shortcut_text(id) {
                                button = button.shortcut_text(s);
                            }
                            if ui.add(button).clicked() {
                                *clicked = Some(id);
                            }
                        }
                    }
                    if *id == cmd::IDM_VIEW_WRAP {
                        // beyond Notepad++: the column to wrap at
                        crate::wrap_column::menu(self, ui, clicked);
                    }
                    if *id == cmd::IDM_FILE_PRINTNOW {
                        // beyond Notepad++: the document as a PDF file
                        let pdf = crate::print_ui::CMD_EXPORT_PDF;
                        let mut button = egui::Button::new(crate::print_ui::EXPORT_PDF_TITLE);
                        if let Some(s) = self.shortcut_text.get(&pdf) {
                            button = button.shortcut_text(s.as_str());
                        }
                        if ui
                            .add_enabled(self.command_enabled(cmd::IDM_FILE_PRINTNOW), button)
                            .clicked()
                        {
                            *clicked = Some(pdf);
                        }
                        // beyond Notepad++: Markdown as Word, EPUB and HTML
                        crate::convert_ui::file_menu(self, ui, clicked);
                    }
                    if *id == cmd::IDM_FILE_OPENFOLDERASWORKSPACE {
                        // beyond Notepad++: Go to File and the recent folders
                        let mut button = egui::Button::new("Go to File...");
                        if self.go_to_file_key() {
                            button = button.shortcut_text(shown("Ctrl+P"));
                        }
                        if ui.add(button).clicked() {
                            *clicked = Some(crate::file_finder::CMD_GO_TO_FILE);
                        }
                        crate::file_finder::recent_menu(self, ui, clicked);
                        crate::saved_workspaces::menu(self, ui, clicked);
                        // beyond Notepad++: files on a server, over SSH
                        if ui.button(crate::sftp::OPEN_FOLDER_TITLE).clicked() {
                            *clicked = Some(crate::sftp::CMD_OPEN_FOLDER);
                        }
                        if ui.button(crate::sftp::OPEN_TITLE).clicked() {
                            *clicked = Some(crate::sftp::CMD_OPEN);
                        }
                        if ui.button(crate::sftp::SAVE_TITLE).clicked() {
                            *clicked = Some(crate::sftp::CMD_SAVE);
                        }
                        // and folders in Docker or Podman containers
                        crate::devcontainer::menu(ui, clicked);
                        if !crate::platform::IS_WEB
                            && ui.button(crate::trust::MANAGE_TITLE).clicked()
                        {
                            *clicked = Some(crate::trust::CMD_MANAGE);
                        }
                        // and what the programs NotepadEX starts may open
                        if !crate::platform::IS_WEB && ui.button(crate::fence::TITLE).clicked() {
                            *clicked = Some(crate::fence::CMD_ACCESS);
                        }
                        #[cfg(not(target_arch = "wasm32"))]
                        if ui.button(crate::connections::TITLE).clicked() {
                            *clicked = Some(crate::connections::CMD_SHOW);
                        }
                        #[cfg(not(target_arch = "wasm32"))]
                        if ui.button(crate::helpers::TITLE).clicked() {
                            *clicked = Some(crate::helpers::CMD_SHOW);
                        }
                    }
                    if *id == cmd::IDM_LANG_USER {
                        // the languages of userDefineLangs, as Notepad++ lists them
                        for (i, l) in self.udl.langs.iter().enumerate().skip(1) {
                            let id = cmd::IDM_LANG_USER + i as i32;
                            let label = if self.command_checked(id) {
                                format!("✔ {}", l.name)
                            } else {
                                l.name.clone()
                            };
                            if ui.button(label).clicked() {
                                *clicked = Some(id);
                            }
                        }
                    }
                    if *id == cmd::IDM_EXECUTE && !self.user_commands.is_empty() {
                        // the commands saved from the Run dialog
                        ui.separator();
                        for (i, (name, _)) in self.user_commands.iter().enumerate() {
                            let id = crate::dialog_ops::ID_USER_CMD + i as i32;
                            let mut button = egui::Button::new(name.as_str());
                            if let Some(s) = self.shortcut_text.get(&id) {
                                button = button.shortcut_text(s.as_str());
                            }
                            if ui.add(button).clicked() {
                                *clicked = Some(id);
                            }
                        }
                        if ui.button("Modify Shortcut/Delete Command...").clicked() {
                            *clicked = Some(cmd::IDM_SETTING_SHORTCUT_MAPPER_RUN);
                        }
                    }
                }
                MenuItem::Popup { text, items } => {
                    let settings_menu = text == "Se&ttings";
                    let plugins_menu = text == "&Plugins";
                    let macro_menu = text == "&Macro";
                    let view_menu = text == "&View";
                    let run_menu = text == "&Run";
                    let edit_menu = text == "&Edit";
                    let file_menu = text == "&File";
                    let search_menu = text == "&Search";
                    let label = crate::native_lang::popup(text);
                    crate::menu_bar::name_next(&label);
                    crate::menu_bar::entry(&label);
                    ui.scroll_menu_button(strip_mnemonic(&label), |ui| {
                        if plugins_menu {
                            // the plugins first, then Plugins Admin and the
                            // menu's own entries (PluginsManager::initMenu):
                            // the plugins Notepad++ ships with
                            let shortcut = |id: i32| self.shortcut_text.get(&id).cloned();
                            let checked = |id: i32| self.command_checked(id);
                            crate::bundled_plugins::menu(ui, &self.spell, &shortcut, &checked, clicked);
                            // language servers, as a plugin would add them
                            crate::lsp::plugin_menu(ui, clicked);
                            // Lua scripts, as LuaScript would add them
                            crate::scripts::menu(self, ui, clicked);
                            // NotepadEX's own plugins, on every platform
                            crate::nexplugins::menu(self, ui, clicked);
                            // Notepad++ plugin DLLs
                            crate::npp::menu(self, ui, clicked);
                            ui.separator();
                            if ui.button("Plugins Admin...").clicked() {
                                *clicked = Some(cmd::IDM_SETTING_PLUGINADM);
                            }
                            if ui.button(crate::nexplugins::MANAGER_TITLE).clicked() {
                                *clicked = Some(crate::nexplugins::CMD_MANAGER);
                            }
                        }
                        if text == "&?" {
                            // Beyond Notepad++: the documentation, inside
                            let id = crate::help::CMD_HELP;
                            let mut button = egui::Button::new(crate::help::TITLE);
                            if let Some(s) = self.shortcut_text(id) {
                                button = button.shortcut_text(s);
                            }
                            if ui.add(button).clicked() {
                                *clicked = Some(id);
                            }
                            ui.separator();
                        }
                        self.menu_items(ui, items, clicked);
                        crate::nexplugins::main_menu(self, ui, text, clicked);
                        if settings_menu {
                            // Beyond Notepad++: settings profiles, and sync of
                            // the open documents.
                            ui.separator();
                            crate::profiles::menu(self, ui, clicked);
                            for (id, title) in [
                                (crate::setup::CMD_SETUP, crate::setup::TITLE),
                                (crate::toolbar::CMD_CUSTOMIZE, crate::toolbar::TITLE),
                                (crate::snippets::CMD_WINDOW, crate::snippets::TITLE),
                            ] {
                                let mut button = egui::Button::new(format!("{title}..."));
                                if let Some(s) = self.shortcut_text(id) {
                                    button = button.shortcut_text(s);
                                }
                                if ui.add(button).clicked() {
                                    *clicked = Some(id);
                                }
                            }
                            if ui.button(crate::cloud::CLOUD_SYNC_TITLE).clicked() {
                                *clicked = Some(crate::cloud::CMD_CLOUD_SYNC);
                            }
                            if ui.button(crate::cloud::CLOUD_SESSIONS_TITLE).clicked() {
                                *clicked = Some(crate::cloud::CMD_CLOUD_SESSIONS);
                            }
                            #[cfg(not(target_arch = "wasm32"))]
                            crate::backup::menu(self, ui, clicked);
                            #[cfg(target_os = "linux")]
                            crate::app_menu::menu(self, ui, clicked);
                        }
                        if search_menu {
                            // Beyond Notepad++: Replace in Files is undone as
                            // a whole
                            ui.separator();
                            let id = crate::replace_files::CMD_UNDO;
                            let mut button = egui::Button::new(self.replace_files.undo_title());
                            if let Some(s) = self.shortcut_text.get(&id) {
                                button = button.shortcut_text(s.as_str());
                            }
                            let can = self.replace_files.can_undo();
                            if ui.add_enabled(can, button).clicked() {
                                *clicked = Some(id);
                            }
                            // Beyond Notepad++: code found by its syntax
                            let id = crate::structural::CMD_STRUCTURAL;
                            let title = format!("{}...", crate::structural::TITLE);
                            let mut button = egui::Button::new(title);
                            if let Some(s) = self.shortcut_text.get(&id) {
                                button = button.shortcut_text(s.as_str());
                            }
                            if ui.add(button).clicked() {
                                *clicked = Some(id);
                            }
                            // Beyond Notepad++: code and notes found by
                            // what they say
                            if !crate::platform::IS_WEB {
                                let id = crate::semantic::CMD_SEMANTIC;
                                let title = format!("{}...", crate::semantic::TITLE);
                                let mut button = egui::Button::new(title);
                                if let Some(s) = self.shortcut_text.get(&id) {
                                    button = button.shortcut_text(s.as_str());
                                }
                                if ui
                                    .add(button)
                                    .on_hover_text("Finds code and notes from a question in plain language")
                                    .clicked()
                                {
                                    *clicked = Some(id);
                                }
                            }
                        }
                        if file_menu {
                            // Beyond Notepad++: password-protected files
                            ui.separator();
                            ui.scroll_menu_button(crate::encryption::MENU_TITLE, |ui| {
                                for (title, id) in crate::encryption::menu_items() {
                                    let title = if self.command_checked(id) {
                                        format!("✔ {title}")
                                    } else {
                                        title.to_string()
                                    };
                                    let on = crate::encryption::enabled(self, id);
                                    if ui.add_enabled(on, egui::Button::new(title)).clicked() {
                                        *clicked = Some(id);
                                    }
                                }
                            });
                        }
                        if file_menu {
                            // Beyond Notepad++: editing with others
                            ui.separator();
                            ui.scroll_menu_button(crate::collab::MENU_TITLE, |ui| {
                                for (title, id) in crate::collab::menu() {
                                    if id == 0 {
                                        ui.separator();
                                        continue;
                                    }
                                    let on = crate::collab::enabled(self, id);
                                    if ui.add_enabled(on, egui::Button::new(title)).clicked() {
                                        *clicked = Some(id);
                                    }
                                }
                            });
                        }
                        if file_menu && !crate::platform::IS_WEB {
                            // Beyond Notepad++: earlier versions of files are git's
                            ui.separator();
                            if ui.button("Initialize Git Repository...").clicked() {
                                *clicked = Some(crate::git::CMD_GIT_INIT);
                            }
                        }
                        if edit_menu {
                            // Beyond Notepad++: Markdown formatting and
                            // table tools
                            ui.separator();
                            let live = crate::md_format::live(self);
                            let key = |id| {
                                let mapped = self.shortcut_text.get(&id).cloned();
                                mapped.or_else(|| crate::md_format::live_key(id).filter(|_| live))
                            };
                            *clicked = crate::md_format::submenus(ui, &key).or(*clicked);
                            // Beyond Notepad++: JSON, YAML, TOML and XML
                            ui.scroll_menu_button(crate::data_view::SUBMENU, |ui| {
                                for (title, id) in crate::data_view::MENU {
                                    if *id == 0 {
                                        ui.separator();
                                        continue;
                                    }
                                    let mut button = egui::Button::new(*title);
                                    if let Some(s) = self.shortcut_text.get(id) {
                                        button = button.shortcut_text(s.as_str());
                                    }
                                    if ui.add(button).clicked() {
                                        *clicked = Some(*id);
                                    }
                                }
                            });
                            // Beyond Notepad++: Ollama completions as you type
                            ui.separator();
                            crate::ai_complete::edit_menu(self, ui, clicked);
                            // Beyond Notepad++: speech to text
                            #[cfg(not(target_arch = "wasm32"))]
                            crate::dictation::edit_menu(self, ui, clicked);
                        }
                        if edit_menu {
                            ui.separator();
                        }
                        if edit_menu && !crate::platform::IS_WEB {
                            // the text of a screenshot (crate::ocr)
                            let ocr = crate::ocr::CMD_OCR_PASTE;
                            let mut button = egui::Button::new(crate::ocr::PASTE_TITLE);
                            if let Some(s) = self.shortcut_text.get(&ocr) {
                                button = button.shortcut_text(s.as_str());
                            }
                            if ui
                                .add(button)
                                .on_hover_text("Paste the text of the picture on the clipboard")
                                .clicked()
                            {
                                *clicked = Some(ocr);
                            }
                        }
                        if edit_menu {
                            // Beyond Notepad++: Zed's inline assistant
                            let ia = crate::agent::CMD_INLINE_ASSIST;
                            let mut button = egui::Button::new("Inline Assist...");
                            if let Some(s) = self.shortcut_text.get(&ia) {
                                button = button.shortcut_text(s.as_str());
                            }
                            if ui
                                .add(button)
                                .on_hover_text("Ask the Ollama model to rewrite the selection, or to write at the caret")
                                .clicked()
                            {
                                *clicked = Some(ia);
                            }
                        }
                        if edit_menu {
                            // Beyond Notepad++: Zed's formatters; in the web
                            // app its language servers format
                            ui.scroll_menu_button("Format", |ui| {
                                for (title, id) in crate::formatters::MENU {
                                    let title = if self.command_checked(*id) {
                                        format!("✔ {title}")
                                    } else {
                                        title.to_string()
                                    };
                                    let mut button = egui::Button::new(title);
                                    if let Some(s) = self.shortcut_text.get(id) {
                                        button = button.shortcut_text(s.as_str());
                                    }
                                    if ui.add(button).clicked() {
                                        *clicked = Some(*id);
                                    }
                                }
                                if crate::platform::IS_WEB {
                                    return;
                                }
                                ui.separator();
                                for (title, id) in [
                                    (
                                        "Edit Project Settings (.zed/settings.json)",
                                        crate::formatters::CMD_EDIT_PROJECT_SETTINGS,
                                    ),
                                    (
                                        "Edit Global Settings (settings.json)",
                                        crate::formatters::CMD_EDIT_GLOBAL_SETTINGS,
                                    ),
                                ] {
                                    if ui.button(title).clicked() {
                                        *clicked = Some(id);
                                    }
                                }
                            });
                        }
                        if run_menu {
                            // Beyond Notepad++: Zed's tasks (in the web app
                            // too: JavaScript runs in the browser)
                            ui.separator();
                            for (title, id) in crate::tasks::MENU {
                                if *id == 0 {
                                    ui.separator();
                                    continue;
                                }
                                let mut button = egui::Button::new(*title);
                                if let Some(s) = self.shortcut_text.get(id) {
                                    button = button.shortcut_text(s.as_str());
                                }
                                let enabled = crate::tasks::enabled(self, *id);
                                if ui.add_enabled(enabled, button).clicked() {
                                    *clicked = Some(*id);
                                }
                            }
                            // what tasks, tests and debugging may open
                            if !crate::platform::IS_WEB
                                && ui.button(crate::restricted::TITLE).clicked()
                            {
                                *clicked = Some(crate::restricted::CMD_RESTRICTED);
                            }
                        }
                        if run_menu {
                            // Beyond Notepad++: the requests of .http files
                            ui.separator();
                            ui.scroll_menu_button(crate::http_client::TITLE, |ui| {
                                crate::http_client::menu(self, ui, clicked);
                            });
                        }
                        if run_menu && !crate::platform::IS_WEB {
                            // Beyond Notepad++: the Test Explorer
                            ui.separator();
                            ui.scroll_menu_button("Tests", |ui| {
                                for (title, id) in crate::test_explorer::MENU {
                                    if *id == 0 {
                                        ui.separator();
                                        continue;
                                    }
                                    let checked = crate::test_explorer::checked(self, *id);
                                    let title = if checked {
                                        format!("✔ {title}")
                                    } else {
                                        title.to_string()
                                    };
                                    let mut button = egui::Button::new(title);
                                    if let Some(s) = self.shortcut_text.get(id) {
                                        button = button.shortcut_text(s.as_str());
                                    }
                                    let enabled = crate::test_explorer::enabled(self, *id);
                                    if ui.add_enabled(enabled, button).clicked() {
                                        *clicked = Some(*id);
                                    }
                                }
                            });
                            // Beyond Notepad++: the profiler
                            ui.scroll_menu_button(crate::profiler::TITLE, |ui| {
                                for (title, id) in crate::profiler::MENU {
                                    if *id == 0 {
                                        ui.separator();
                                        continue;
                                    }
                                    let title = match crate::profiler::checked(self, *id) {
                                        true => format!("✔ {title}"),
                                        false => title.to_string(),
                                    };
                                    let mut button = egui::Button::new(title);
                                    if let Some(s) = self.shortcut_text.get(id) {
                                        button = button.shortcut_text(s.as_str());
                                    }
                                    let enabled = crate::profiler::enabled(self, *id);
                                    if ui.add_enabled(enabled, button).clicked() {
                                        *clicked = Some(*id);
                                    }
                                }
                            });
                            // Beyond Notepad++: Zed's REPL and Jupyter kernels
                            ui.separator();
                            for (title, id) in crate::repl::MENU {
                                if *id == 0 {
                                    ui.separator();
                                    continue;
                                }
                                let mut button = egui::Button::new(*title);
                                if let Some(s) = self.shortcut_text.get(id) {
                                    button = button.shortcut_text(s.as_str());
                                }
                                let enabled = crate::repl::enabled(self, *id);
                                if ui.add_enabled(enabled, button).clicked() {
                                    *clicked = Some(*id);
                                }
                            }
                            // Beyond Notepad++: SQL on the connections of
                            // View > Database
                            if !crate::platform::IS_WEB {
                                ui.scroll_menu_button("SQL", |ui| {
                                    for (title, id) in crate::database::MENU {
                                        if *id == 0 {
                                            ui.separator();
                                            continue;
                                        }
                                        let mut button = egui::Button::new(*title);
                                        // in a SQL document Run Cell's keys
                                        // run the statement
                                        let key = if *id == crate::database::CMD_DB_RUN {
                                            self.shortcut_text
                                                .get(id)
                                                .or(self.shortcut_text.get(&crate::repl::CMD_REPL_RUN))
                                        } else {
                                            self.shortcut_text.get(id)
                                        };
                                        if let Some(s) = key {
                                            button = button.shortcut_text(s.as_str());
                                        }
                                        let enabled = *id != crate::database::CMD_DB_STOP
                                            || self.database.is_running();
                                        if ui.add_enabled(enabled, button).clicked() {
                                            *clicked = Some(*id);
                                        }
                                    }
                                });
                            }
                        }
                        if view_menu {
                            // Beyond Notepad++: the tools of Zed and VS Code
                            ui.separator();
                            self.extra_view_menu(ui, clicked);
                        }
                        if macro_menu && !self.macros.saved.is_empty() {
                            // the saved macros, as Notepad++ lists them
                            ui.separator();
                            for (i, (name, _)) in self.macros.saved.iter().enumerate() {
                                let id = crate::macros::ID_MACRO + i as i32;
                                let mut button = egui::Button::new(name.as_str());
                                if let Some(s) = self.shortcut_text.get(&id) {
                                    button = button.shortcut_text(s.as_str());
                                }
                                if ui.add_enabled(!self.macros.recording, button).clicked() {
                                    *clicked = Some(id);
                                }
                            }
                            ui.separator();
                            if ui.button("Modify Shortcut/Delete Macro...").clicked() {
                                *clicked = Some(cmd::IDM_SETTING_SHORTCUT_MAPPER_MACRO);
                            }
                        }
                        if macro_menu {
                            crate::scripts::macro_menu(self, ui, clicked);
                        }
                    });
                    if crate::interface_zoom::goes_below(item) {
                        crate::interface_zoom::menu(self, ui, clicked);
                    }
                }
            }
        }
    }

    /// The open documents `range`, to pick one; `current` is marked.
    fn document_list(
        &self,
        ui: &mut Ui,
        range: std::ops::Range<usize>,
        current: Option<usize>,
        clicked: &mut Option<i32>,
    ) {
        for (i, tab) in self.tabs.iter().enumerate() {
            if !range.contains(&i) {
                continue;
            }
            // a "*" after a modified document, as Notepad++ marks it
            let dirty = if tab.doc.is_dirty() { "*" } else { "" };
            let label = format!("{}: {}{dirty}", i + 1, tab.name());
            if ui
                .add(egui::Button::new(label).selected(Some(i) == current))
                .clicked()
            {
                *clicked = Some(CMD_ACTIVATE_TAB + i as i32);
            }
        }
    }

    pub fn menu_bar(&self, ui: &mut Ui, right_shortcuts: bool) -> Option<i32> {
        let mut clicked = None;
        let menu = resources::menu("IDR_M30_MENU");
        egui::MenuBar::new().ui(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            // The template holds the Language menu twice: the full list,
            // then the compact one (Preferences > Language > Make language
            // menu compact, on by default as in Notepad++).
            let compact = crate::lang_prefs::compact_language_menu(self);
            let mut language_menus = 0;
            let mut left_side = Vec::new();
            let mut right_side = Vec::new();
            for item in &menu.items {
                match item {
                    MenuItem::Popup { text, .. } if text == "&Language" => {
                        language_menus += 1;
                        if (language_menus == 2) == compact {
                            left_side.push(item);
                        }
                    }
                    // General > Menu > Hide right shortcuts ＋ ▼ ✕
                    MenuItem::Popup { text, .. } if text == "▼" => {
                        if right_shortcuts {
                            right_side.push(item)
                        }
                    }
                    MenuItem::Item { flags, .. } if flags.iter().any(|f| f == "HELP") => {
                        if right_shortcuts {
                            right_side.push(item)
                        }
                    }
                    other => left_side.push(other),
                }
            }
            if crate::platform::IS_WEB {
                // A browser window, or a phone, can be narrower than the
                // menu bar: the menus then scroll sideways.
                let width = (ui.available_width() - 70.0).max(40.0);
                egui::ScrollArea::horizontal()
                    .id_salt("menu_bar_scroll")
                    .max_width(width)
                    .scroll_source(bar_scroll_source())
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for item in left_side {
                                self.menu_items(ui, std::slice::from_ref(item), &mut clicked);
                                if is_plugins_menu(item) {
                                    crate::extensions::menu(self, ui, &mut clicked);
                                    crate::agent::menu(self, ui, &mut clicked);
                                }
                            }
                        });
                    });
            } else {
                for item in left_side {
                    self.menu_items(ui, std::slice::from_ref(item), &mut clicked);
                    // Beyond Notepad++: zedex extensions, next to (and apart
                    // from) the plugins.
                    if is_plugins_menu(item) {
                        crate::extensions::menu(self, ui, &mut clicked);
                        crate::agent::menu(self, ui, &mut clicked);
                    }
                }
            }
            // "＋ ▼ ✕" shortcuts at the right end of the menu bar.
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for item in right_side.into_iter().rev() {
                    match item {
                        MenuItem::Popup { text, .. } => {
                            let _ = text; // "▼"
                            let resp = ui
                                .scroll_menu_button("    ", |ui| {
                                    self.document_list(
                                        ui,
                                        0..self.tabs.len(),
                                        Some(self.active),
                                        &mut clicked,
                                    )
                                })
                                .response;
                            crate::a11y::button(&resp, "List All Documents");
                            let c = resp.rect.center();
                            ui.painter().add(egui::Shape::convex_polygon(
                                vec![
                                    c + vec2(-4.5, -2.5),
                                    c + vec2(4.5, -2.5),
                                    c + vec2(0.0, 3.5),
                                ],
                                self.theme.text,
                                Stroke::NONE,
                            ));
                        }
                        MenuItem::Item { text, id, .. } => {
                            // "＋" and "✕" are drawn, so they do not
                            // depend on the fonts that are installed
                            let (rect, resp) =
                                ui.allocate_exact_size(vec2(20.0, 18.0), Sense::click());
                            if resp.hovered() {
                                ui.painter().rect_filled(rect, 2.0, self.theme.hot_bg);
                            }
                            let c = rect.center();
                            let stroke = Stroke::new(1.4, self.theme.text);
                            let p = ui.painter();
                            if text == "＋" {
                                p.line_segment([c - vec2(4.5, 0.0), c + vec2(4.5, 0.0)], stroke);
                                p.line_segment([c - vec2(0.0, 4.5), c + vec2(0.0, 4.5)], stroke);
                            } else {
                                p.line_segment([c - vec2(4.0, 4.0), c + vec2(4.0, 4.0)], stroke);
                                p.line_segment([c + vec2(-4.0, 4.0), c + vec2(4.0, -4.0)], stroke);
                            }
                            let tip = self.command_titles.get(id).cloned().unwrap_or_default();
                            let tip = strip_mnemonic(&crate::native_lang::command(*id, &tip));
                            crate::a11y::button(&resp, &tip);
                            if resp.on_hover_text(tip).clicked() {
                                clicked = Some(*id);
                            }
                        }
                        MenuItem::Separator => {}
                    }
                }
            });
        });
        clicked
    }

    /// View > Markdown Preview, Breadcrumbs, Syntax Highlighting, Git and
    /// Terminal.
    fn extra_view_menu(&self, ui: &mut Ui, clicked: &mut Option<i32>) {
        let check = |on: bool, t: &str| {
            if on {
                format!("✔ {t}")
            } else {
                t.to_string()
            }
        };
        // the panels by keyboard
        ui.scroll_menu_button(crate::native_lang::ui(crate::panel_keys::TITLE), |ui| {
            for (id, title) in crate::panel_keys::MENU {
                if id == 0 {
                    ui.separator();
                    continue;
                }
                let title = crate::native_lang::ui(title);
                let mut button = egui::Button::new(check(self.command_checked(id), &title));
                if let Some(s) = self.shortcut_text(id) {
                    button = button.shortcut_text(s);
                }
                let enabled = crate::panel_keys::enabled(self, id);
                if ui.add_enabled(enabled, button).clicked() {
                    *clicked = Some(id);
                }
            }
        });
        let md = crate::markdown::CMD_MARKDOWN_PREVIEW;
        if ui
            .button(check(self.command_checked(md), crate::markdown::TITLE))
            .clicked()
        {
            *clicked = Some(md);
        }
        let bl = crate::wiki::CMD_BACKLINKS;
        if ui
            .button(check(self.command_checked(bl), crate::wiki::TITLE))
            .clicked()
        {
            *clicked = Some(bl);
        }
        for (id, title) in crate::notes_graph::PANEL_ENTRIES {
            let mut button = egui::Button::new(check(self.command_checked(id), title));
            if let Some(s) = self.shortcut_text(id) {
                button = button.shortcut_text(s);
            }
            if ui.add(button).clicked() {
                *clicked = Some(id);
            }
        }
        ui.scroll_menu_button(crate::notes_graph::MENU_TITLE, |ui| {
            for (i, group) in crate::notes_graph::MENU.iter().enumerate() {
                if i > 0 {
                    ui.separator();
                }
                for &(id, title) in *group {
                    let mut button = egui::Button::new(check(self.command_checked(id), title));
                    if let Some(s) = self.shortcut_text(id) {
                        button = button.shortcut_text(s);
                    }
                    if ui.add(button).clicked() {
                        *clicked = Some(id);
                    }
                }
            }
        });
        for (id, title) in [
            (crate::wiki::CMD_TAGS, crate::notes_graph::TAGS_TITLE),
            (crate::note_props::CMD_PROPERTIES, crate::note_props::TITLE),
            (crate::todo::CMD_TODO, crate::todo::TITLE),
            (crate::help::CMD_PANEL, crate::help::TITLE),
        ] {
            if ui.button(check(self.command_checked(id), title)).clicked() {
                *clicked = Some(id);
            }
        }
        let live = crate::live_markdown::CMD_LIVE_MARKDOWN;
        let mut button = egui::Button::new(check(
            self.command_checked(live),
            crate::live_markdown::TITLE,
        ));
        if let Some(s) = self.shortcut_text(live) {
            button = button.shortcut_text(s);
        }
        if ui.add(button).clicked() {
            *clicked = Some(live);
        }
        if self.command_checked(live) {
            for (id, title) in [
                (
                    crate::live_markdown::CMD_WRAP,
                    crate::live_markdown::WRAP_TITLE,
                ),
                (
                    crate::live_markdown::CMD_BAR,
                    crate::live_markdown::BAR_TITLE,
                ),
            ] {
                if ui.button(check(self.command_checked(id), title)).clicked() {
                    *clicked = Some(id);
                }
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let lp = crate::live_page::CMD_LIVE_PAGE;
            let mut button =
                egui::Button::new(check(self.command_checked(lp), crate::live_page::TITLE));
            if let Some(s) = self.shortcut_text(lp) {
                button = button.shortcut_text(s);
            }
            if ui
                .add(button)
                .on_hover_text("Show an HTML page in the browser and update it as you type")
                .clicked()
            {
                *clicked = Some(lp);
            }
        }
        let tv = crate::csv_view::CMD_TABLE_VIEW;
        if ui
            .button(check(self.command_checked(tv), crate::csv_view::TITLE))
            .on_hover_text(
                "Show a CSV or TSV file as a spreadsheet, with formulas, or its text again",
            )
            .clicked()
        {
            *clicked = Some(tv);
        }
        let dt = crate::data_view::CMD_DATA_TREE;
        if ui
            .button(check(self.command_checked(dt), crate::data_view::TITLE))
            .on_hover_text("Show a JSON, YAML, TOML or XML file as a tree that can be edited")
            .clicked()
        {
            *clicked = Some(dt);
        }
        if !crate::platform::IS_WEB {
            let db = crate::database::CMD_DATABASE;
            if ui
                .button(check(self.command_checked(db), crate::database::TITLE))
                .on_hover_text("Browse SQLite, PostgreSQL and MySQL databases and run SQL")
                .clicked()
            {
                *clicked = Some(db);
            }
        }
        let bc = crate::breadcrumbs::CMD_BREADCRUMBS;
        if ui
            .button(check(self.command_checked(bc), crate::breadcrumbs::TITLE))
            .clicked()
        {
            *clicked = Some(bc);
        }
        for (id, title) in crate::minimap::MENU.into_iter().chain(crate::conceal::MENU) {
            let mut button = egui::Button::new(check(self.command_checked(id), title));
            if let Some(s) = self.shortcut_text(id) {
                button = button.shortcut_text(s);
            }
            if ui.add(button).clicked() {
                *clicked = Some(id);
            }
        }
        // otherwise only in the command palette, which can be disabled
        let syntax = crate::syntax::CMD_TOGGLE;
        if ui
            .button(check(self.command_checked(syntax), "Syntax Highlighting"))
            .clicked()
        {
            *clicked = Some(syntax);
        }
        let iv = crate::image_view::CMD_IMAGE_VIEWER;
        if ui
            .button(check(self.command_checked(iv), "Image Viewer"))
            .on_hover_text("Open pictures as pictures rather than as text")
            .clicked()
        {
            *clicked = Some(iv);
        }
        let hx = crate::hex_view::CMD_VIEW_IN_HEX;
        let mut button = egui::Button::new(check(self.command_checked(hx), "Hex Editor"));
        if let Some(s) = self.shortcut_text(hx) {
            button = button.shortcut_text(s);
        }
        if ui
            .add(button)
            .on_hover_text("Show the document's bytes, and edit them (Plugins > HEX-Editor)")
            .clicked()
        {
            *clicked = Some(hx);
        }
        let lv = crate::log_viewer::CMD_LOG_VIEWER;
        let mut button =
            egui::Button::new(check(self.command_checked(lv), crate::log_viewer::TITLE));
        if let Some(s) = self.shortcut_text(lv) {
            button = button.shortcut_text(s);
        }
        if ui
            .add(button)
            .on_hover_text(
                "Follow a log with its levels in colour, filters, several logs merged by time",
            )
            .clicked()
        {
            *clicked = Some(lv);
        }
        let pv = crate::pdf_view::CMD_PDF_VIEWER;
        if ui
            .button(check(self.command_checked(pv), "PDF Viewer"))
            .on_hover_text("Open PDF files as pages rather than as text")
            .clicked()
        {
            *clicked = Some(pv);
        }
        ui.scroll_menu_button("Compare", |ui| {
            // the other open documents
            ui.scroll_menu_button("Compare with Document", |ui| {
                let active = self.active.min(self.tabs.len() - 1);
                let mut any = false;
                for (i, t) in self.tabs.iter().enumerate() {
                    if i == active || i >= 200 {
                        continue;
                    }
                    any = true;
                    if ui.button(t.name()).on_hover_text(t.full_name()).clicked() {
                        *clicked = Some(crate::compare::CMD_COMPARE_DOC + i as i32);
                    }
                }
                if !any {
                    ui.add_enabled(false, egui::Button::new("No other document is open"));
                }
            });
            for (title, id) in crate::compare::MENU {
                if *id == 0 {
                    ui.separator();
                    continue;
                }
                if !crate::compare::available(*id) {
                    continue;
                }
                let mut button = egui::Button::new(check(self.command_checked(*id), title));
                if let Some(s) = self.shortcut_text.get(id) {
                    button = button.shortcut_text(s.as_str());
                } else if *id == crate::compare::CMD_COMPARE_NEXT {
                    button = button.shortcut_text("Alt+Down");
                } else if *id == crate::compare::CMD_COMPARE_PREV {
                    button = button.shortcut_text("Alt+Up");
                }
                if ui
                    .add_enabled(crate::compare::enabled(self, *id), button)
                    .clicked()
                {
                    *clicked = Some(*id);
                }
            }
        });
        let ai = crate::agent::CMD_AGENT_PANEL;
        let mut button = egui::Button::new(check(self.command_checked(ai), crate::agent::TITLE));
        if let Some(s) = self.shortcut_text.get(&ai) {
            button = button.shortcut_text(s.as_str());
        }
        if ui
            .add(button)
            .on_hover_text(
                "Zed's agent with the models of your own Ollama server: it reads, edits and creates files",
            )
            .clicked()
        {
            *clicked = Some(ai);
        }
        if crate::platform::IS_WEB {
            return;
        }
        for (name, menu) in [
            ("Git", crate::git::MENU),
            ("Terminal", crate::terminal::MENU),
        ] {
            ui.scroll_menu_button(name, |ui| {
                for (title, id) in menu {
                    if *id == 0 {
                        ui.separator();
                        continue;
                    }
                    let mut button = egui::Button::new(check(self.command_checked(*id), title));
                    if let Some(s) = self.shortcut_text.get(id) {
                        button = button.shortcut_text(s.as_str());
                    }
                    if ui.add_enabled(self.command_enabled(*id), button).clicked() {
                        *clicked = Some(*id);
                    }
                }
            });
        }
    }

    /// Whether a menu entry shows a check mark (and its toolbar button
    /// shows as pressed).
    pub(crate) fn command_checked(&self, id: i32) -> bool {
        if let Some(on) = crate::menu_state::checked(self, id) {
            return on;
        }
        let s = &self.settings;
        if let Some(on) = crate::power_mode::checked(s.power, id) {
            return on;
        }
        match id {
            crate::spell::ID_AUTO => self.spell.auto,
            crate::grammar::ID_AUTO => self.grammar.on,
            crate::pixel_cats::ID_CALM..=crate::pixel_cats::ID_RUN => {
                crate::pixel_cats::checked(s.cats, id)
            }
            id if crate::npp::handles(id) => crate::npp::command_checked(self, id),
            id if crate::nexplugins::handles(id) => {
                crate::nexplugins::command_state(self, id).is_some_and(|s| s.1)
            }
            crate::markdown::CMD_MARKDOWN_PREVIEW => {
                self.panels.is_open(crate::panels::Panel::MarkdownPreview)
            }
            crate::wiki::CMD_BACKLINKS => self.panels.is_open(crate::panels::Panel::Backlinks),
            id if crate::notes_graph::handles(id) => crate::notes_graph::checked(self, id),
            crate::wiki::CMD_TAGS => self.panels.is_open(crate::panels::Panel::Tags),
            crate::note_props::CMD_PROPERTIES => {
                self.panels.is_open(crate::panels::Panel::Properties)
            }
            crate::scripts::CMD_CONSOLE => self.panels.is_open(crate::panels::Panel::ScriptConsole),
            crate::help::CMD_PANEL => self.panels.is_open(crate::panels::Panel::Help),
            crate::collab::CMD_PANEL => self.panels.is_open(crate::panels::Panel::SharedProject),
            crate::todo::CMD_TODO => self.panels.is_open(crate::panels::Panel::Todo),
            crate::http_client::CMD_PANEL => self.panels.is_open(crate::panels::Panel::Http),
            crate::csv_view::CMD_TABLE_VIEW => crate::csv_view::active(self),
            crate::data_view::CMD_DATA_TREE => self.panels.is_open(crate::panels::Panel::DataTree),
            crate::breadcrumbs::CMD_BREADCRUMBS => self.breadcrumbs.show,
            id if crate::live_markdown::handles(id) => crate::live_markdown::checked(self, id),
            id if crate::ink::handles(id) => self.ink.sheet.is_some(),
            #[cfg(not(target_arch = "wasm32"))]
            id if crate::note_audio::handles(id) => crate::note_audio::checked(self, id),
            id if crate::panel_keys::handles(id) => crate::panel_keys::checked(self, id),
            id if crate::zen::handles(id) => crate::zen::checked(self, id),
            id if crate::minimap::handles(id) => crate::minimap::checked(self, id),
            id if crate::conceal::handles(id) => crate::conceal::checked(self, id),
            id if crate::compare::handles(id) => crate::compare::checked(self, id),
            id if crate::image_view::handles(id) => crate::image_view::checked(self, id),
            id if crate::hex_view::handles(id) => crate::hex_view::checked(self, id),
            id if crate::huge_view::handles(id) => crate::huge_view::checked(self, id),
            id if crate::log_viewer::handles(id) => crate::log_viewer::checked(self, id),
            #[cfg(not(target_arch = "wasm32"))]
            crate::live_page::CMD_LIVE_PAGE => self.live_page.is_on(),
            id if crate::canvas::handles(id) => crate::canvas::checked(self, id),
            id if crate::umlet::handles(id) => crate::umlet::checked(self, id),
            id if crate::diagram::handles(id) => crate::diagram::checked(self, id),
            id if crate::kanban::handles(id) => crate::kanban::checked(self, id),
            id if crate::pdf_view::handles(id) => crate::pdf_view::checked(self, id),
            id if crate::formatters::handles(id) => crate::formatters::checked(self, id),
            id if crate::wrap_column::handles(id) => crate::wrap_column::checked(self, id),
            id if crate::encryption::handles(id) => crate::encryption::checked(self, id),
            id if crate::test_explorer::handles(id) => crate::test_explorer::checked(self, id),
            id if crate::profiler::handles(id) => crate::profiler::checked(self, id),
            crate::git::CMD_GIT_PANEL => self.panels.is_open(crate::panels::Panel::Git),
            crate::git::CMD_GITHUB_PANEL => self.panels.is_open(crate::panels::Panel::GitHub),
            crate::git::CMD_GIT_INLINE_BLAME => !self.git.blame_off,
            crate::syntax::CMD_TOGGLE => self.syntax.enabled,
            crate::terminal::CMD_TERMINAL => self.terminal.open,
            crate::agent::CMD_AGENT_PANEL => crate::agent::is_open(self),
            id if crate::ai_complete::handles(id) => crate::ai_complete::checked(self, id),
            #[cfg(not(target_arch = "wasm32"))]
            id if crate::dictation::handles(id) => crate::dictation::checked(self, id),
            cmd::IDM_VIEW_TAB_SPACE => s.show_whitespace && !s.show_eol,
            cmd::IDM_VIEW_EOL => s.show_eol && !s.show_whitespace,
            cmd::IDM_VIEW_ALL_CHARACTERS => s.show_whitespace && s.show_eol && s.show_npc,
            cmd::IDM_VIEW_NPC => s.show_npc,
            cmd::IDM_VIEW_NPC_CCUNIEOL => s.show_cc,
            cmd::IDM_EDIT_RTL => self.tabs[self.active.min(self.tabs.len() - 1)].view.rtl,
            cmd::IDM_EDIT_LTR => !self.tabs[self.active.min(self.tabs.len() - 1)].view.rtl,
            cmd::IDM_VIEW_INDENT_GUIDE => s.indent_guides,
            cmd::IDM_VIEW_WRAP => s.word_wrap,
            cmd::IDM_VIEW_SYNSCROLLV => self.sync_scroll.0,
            cmd::IDM_VIEW_SYNSCROLLH => self.sync_scroll.1,
            cmd::IDM_VIEW_MONITORING => {
                self.tabs[self.active.min(self.tabs.len() - 1)]
                    .view
                    .monitoring
            }
            cmd::IDM_EDIT_TOGGLEREADONLY => {
                self.tabs[self.active.min(self.tabs.len() - 1)]
                    .view
                    .read_only
            }
            id if crate::panels::Panel::from_command(id)
                .is_some_and(|p| self.panels.is_open(p)) =>
            {
                true
            }
            cmd::IDM_VIEW_WRAP_SYMBOL => s.wrap_symbol,
            cmd::IDM_VIEW_ALWAYSONTOP => self.modes.always_on_top,
            cmd::IDM_VIEW_FULLSCREENTOGGLE => self.modes.full_screen,
            cmd::IDM_VIEW_POSTIT => self.modes.post_it,
            cmd::IDM_VIEW_DISTRACTIONFREE => self.modes.distraction_free,
            cmd::IDM_VIEW_ZOOM_SYNC => self.modes.zoom_sync,
            cmd::IDM_PINTAB => self.tabs[self.active.min(self.tabs.len() - 1)].pinned,
            id if crate::view_ops::character_set(id).is_some() => {
                let cp = crate::view_ops::character_set(id).unwrap();
                self.tabs[self.active.min(self.tabs.len() - 1)].doc.encoding
                    == nex_core::Encoding::CodePage(cp)
            }
            cmd::IDM_EDIT_BEGINENDSELECT | cmd::IDM_EDIT_BEGINENDSELECT_COLUMNMODE => {
                let tab = &self.tabs[self.active.min(self.tabs.len() - 1)];
                tab.view
                    .begin_select
                    .is_some_and(|b| b.1 == (id == cmd::IDM_EDIT_BEGINENDSELECT_COLUMNMODE))
            }
            id if (cmd::IDM_LANG_USER..=cmd::IDM_LANG_USER_LIMIT).contains(&id) => {
                let index = self.active.min(self.tabs.len() - 1);
                let name = crate::lsp::language_of(self, index).name;
                let i = (id - cmd::IDM_LANG_USER) as usize;
                self.udl
                    .langs
                    .get(i)
                    .is_some_and(|l| name.strip_prefix("udl:") == Some(l.name.as_str()))
            }
            _ => crate::lsp::menu_checked(self, id),
        }
    }

    pub(crate) fn command_enabled(&self, id: i32) -> bool {
        if let Some(on) = crate::menu_state::enabled(self, id) {
            return on;
        }
        // of a comparison, the side with the keyboard
        struct Shown<'a> {
            doc: &'a Document,
            view: &'a ViewState,
        }
        let active = &self.tabs[self.active.min(self.tabs.len() - 1)];
        let tab = match crate::compare::beside(self, id) {
            Some((doc, view)) => Shown { doc, view },
            None => Shown {
                doc: &active.doc,
                view: &active.view,
            },
        };
        match id {
            // the stand-in of a huge file does not know
            cmd::IDM_EDIT_UNDO | cmd::IDM_EDIT_REDO | cmd::IDM_EDIT_CUT | cmd::IDM_EDIT_COPY
                if tab.doc.is_outside() =>
            {
                id == cmd::IDM_EDIT_COPY || !tab.view.read_only
            }
            id if crate::collab::handles(id) => crate::collab::enabled(self, id),
            id if crate::nexplugins::handles(id) => {
                crate::nexplugins::command_state(self, id).is_none_or(|s| s.0)
            }
            crate::terminal::CMD_TERMINAL_CLOSE => self.terminal.can_close(),
            id if crate::convert_ui::exports(id) => {
                !tab.doc.is_outside()
                    && crate::markdown::is_markdown(self, self.active.min(self.tabs.len() - 1))
            }
            cmd::IDM_FILE_SAVE => tab.doc.is_dirty(),
            cmd::IDM_FILE_SAVEALL => self.tabs.iter().any(|t| t.doc.is_dirty()),
            cmd::IDM_EDIT_PASTE | cmd::IDM_EDIT_UNDO | cmd::IDM_EDIT_REDO if tab.view.read_only => {
                false
            }
            cmd::IDM_EDIT_UNDO => tab.doc.can_undo(),
            crate::navigation::CMD_GO_BACK => self.nav.can_go_back(),
            crate::navigation::CMD_GO_FORWARD => self.nav.can_go_forward(),
            cmd::IDM_EDIT_REDO => tab.doc.can_redo(),
            // Preferences > Editing 1 > Enable Copy/Cut Line without selection
            cmd::IDM_EDIT_CUT => {
                (tab.doc.any_selected() || crate::editing_prefs::read(&self.dialogs).line_copy_cut)
                    && !tab.view.read_only
            }
            cmd::IDM_EDIT_COPY => {
                crate::image_view::active(self)
                    || tab.doc.any_selected()
                    || crate::editing_prefs::read(&self.dialogs).line_copy_cut
            }
            cmd::IDM_EDIT_MULTISELECTUNDO => tab.doc.has_multiple(),
            cmd::IDM_EDIT_MULTISELECTSSKIP => !tab.doc.sel.is_empty(),
            // the command that began a Begin/End Select ends it
            cmd::IDM_EDIT_BEGINENDSELECT => tab.view.begin_select.is_none_or(|b| !b.1),
            cmd::IDM_EDIT_BEGINENDSELECT_COLUMNMODE => tab.view.begin_select.is_none_or(|b| b.1),
            cmd::IDM_VIEW_MONITORING => tab.doc.path.is_some(),
            cmd::IDM_EDIT_TOGGLEREADONLY => !tab.view.monitoring,
            cmd::IDM_MACRO_STARTRECORDINGMACRO | cmd::IDM_MACRO_RUNMULTIMACRODLG => {
                !self.macros.recording
            }
            cmd::IDM_MACRO_STOPRECORDINGMACRO => self.macros.recording,
            cmd::IDM_MACRO_PLAYBACKRECORDEDMACRO | cmd::IDM_MACRO_SAVECURRENTMACRO => {
                !self.macros.recording && !self.macros.current.is_empty()
            }
            cmd::IDM_VIEW_GOTO_NEW_INSTANCE => crate::multiwindow::MULTI_WINDOW,
            // a second copy needs a file to load
            cmd::IDM_VIEW_LOAD_IN_NEW_INSTANCE => {
                crate::multiwindow::MULTI_WINDOW && tab.doc.path.is_some()
            }
            _ => true,
        }
    }

    /// The tab bar of view `view`, as Preferences > Tab Bar sets it up:
    /// with more than one view each has its own above it, as in Notepad++.
    fn tab_bar(&mut self, ui: &mut Ui, view: crate::views::ViewId) -> Option<i32> {
        let t = self.theme;
        let tb = crate::window_prefs::TabBar::read(
            self.dialogs.preference_page(crate::window_prefs::TAB_BAR),
        );
        let mut command = None;
        let mut activate = None;
        let mut close = None;
        let mut pin = None;
        let font = FontId::proportional(12.0);
        let bar = ui.available_rect_before_wrap();
        let height = tb.tab_height();
        let mut rects = Vec::with_capacity(self.tabs.len());
        let mut drag_start = None;
        let dragged = self.tab_drag.filter(|d| !d.detached).map(|d| d.id);
        let range = crate::views::tabs_in(self, view);
        let shown = crate::views::shown_in(self, view);
        let peek = crate::switcher::options(self);
        let mut peeked = None;
        let dark = t.is_dark();
        // whether the keyboard is in this view, and not in a panel
        let has_keys = !self.panels.dock.focus.any()
            && self
                .tabs
                .get(self.active)
                .is_none_or(|t| t.split.view == view);
        // tabs beyond the window are not drawn: of a thousand open files a
        // few have their tab on screen (a screen reader reads them all)
        let all = crate::a11y::enabled(ui.ctx());
        let label_of = |ui: &Ui, tab: &Tab| {
            ui.painter()
                .layout_no_wrap(tb.label(&tab.name()), font.clone(), t.text)
        };
        // along a tab: icon, name, pin button, close button
        let pin_w = if tb.pin_button { 14.0 } else { 0.0 };
        let close_w = if tb.close_button { 14.0 } else { 0.0 };
        let length_of =
            |label: &egui::Galley| 6.0 + 16.0 + 4.0 + label.size().x + 6.0 + pin_w + close_w + 4.0;
        // tabs in one row that do not all fit: the bar starts at the tab
        // `first`, and a button at its end lists them all
        let one_row = tb.vertical || !tb.multi_line;
        let room = if tb.vertical {
            bar.height()
        } else {
            bar.width()
        };
        let tabs = &self.tabs[range.clone()];
        let measure = |i: usize| length_of(&label_of(ui, &tabs[i]));
        let overflow = one_row && !crate::tab_overflow::fits(tabs.len(), room, measure);
        let mut first = 0;
        if overflow {
            let before = self.first_tabs.get(&view).copied().unwrap_or(0);
            // the tabs stay under a pointer that drags one, or that may be
            // about to click a second time
            let held = self.tab_drag.is_some_and(|d| d.view == view)
                || crate::tab_overflow::just_clicked(ui.ctx(), bar, height, tb.vertical);
            first = if held {
                before.min(tabs.len() - 1)
            } else {
                crate::tab_overflow::first(
                    tabs.len(),
                    before,
                    shown.map_or(0, |i| i - range.start),
                    room - crate::tab_overflow::BUTTON,
                    measure,
                )
            };
        }
        self.first_tabs.insert(view, first);
        // the length a tab off the screen is taken to have
        const UNSEEN: f32 = 100.0;
        let skipped: f32 = (0..first)
            .map(|i| {
                if all || dragged == Some(tabs[i].id) {
                    measure(i)
                } else {
                    UNSEEN
                }
            })
            .sum();
        let first = range.start + first;
        let mut tabs_ui = |ui: &mut Ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            let clip = ui.clip_rect();
            for (i, tab) in self
                .tabs
                .iter()
                .enumerate()
                .skip(range.start)
                .take(range.len())
            {
                let active = Some(i) == shown || dragged == Some(tab.id);
                // past the end of the bar, where a tab's length shows nowhere
                let at = ui.cursor().min;
                let past = if tb.vertical {
                    at.y > clip.bottom()
                } else {
                    at.x > clip.right() && !tb.multi_line
                };
                if (past || i < first) && !all && dragged != Some(tab.id) {
                    let size = if tb.vertical {
                        vec2(height, UNSEEN)
                    } else {
                        vec2(UNSEEN, height)
                    };
                    rects.push(ui.allocate_space(size).1);
                    continue;
                }
                let galley = label_of(ui, tab);
                let length = length_of(&galley);
                let size = if tb.vertical {
                    vec2(height, length)
                } else {
                    vec2(length, height)
                };
                let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
                crate::a11y::tab(&resp, &tab.name(), active);
                rects.push(rect);
                // a point `a` along the tab from where it starts, and `b`
                // across it from its middle (vertical tabs read upwards)
                let at = |a: f32, b: f32| {
                    if tb.vertical {
                        pos2(rect.center().x + b, rect.bottom() - a)
                    } else {
                        pos2(rect.left() + a, rect.center().y + b)
                    }
                };
                if resp.drag_started() && !tb.lock {
                    if let Some(p) = resp.interact_pointer_pos() {
                        drag_start = Some(TabDrag {
                            id: tab.id,
                            grab: p - rect.min,
                            pointer: p,
                            detached: false,
                            view,
                        });
                    }
                }
                let p = ui.painter();
                let hovered = resp.hovered();
                // Change inactive tab color: inactive tabs darker than the
                // active one; off, all alike
                let inactive_fill = if t.high_contrast {
                    t.soft_bg
                } else if !tb.inactive_colour {
                    t.ctrl_bg
                } else if dark {
                    t.bg
                } else {
                    Color32::from_rgb(0xE6, 0xE6, 0xE6)
                };
                let mut fill = if active { t.ctrl_bg } else { inactive_fill };
                // View > Tab > Apply Color (stylers.model.xml: Tab color 1-5)
                if let Some(c) = tab.colour {
                    let c = roles().tabs[c as usize % 5];
                    fill = if active {
                        c
                    } else {
                        crate::roles::wash(c, 0.75, c)
                    };
                } else if hovered && !active && fill != t.ctrl_bg && dragged.is_none() {
                    // hover on a darker inactive tab makes it lighter
                    fill = fill.lerp_to_gamma(t.ctrl_bg, 0.35);
                }
                p.rect_filled(rect, 0.0, fill);
                p.rect_stroke(
                    rect,
                    0.0,
                    Stroke::new(
                        1.0,
                        if dark || t.high_contrast {
                            t.edge
                        } else {
                            Color32::from_gray(0xB8)
                        },
                    ),
                    egui::StrokeKind::Inside,
                );
                if active && tb.top_bar {
                    // the orange bar of the active tab (on the outer edge)
                    let bar_rect = if tb.vertical {
                        Rect::from_min_size(rect.min, vec2(3.0, rect.height()))
                    } else {
                        Rect::from_min_size(rect.min, vec2(rect.width(), 3.0))
                    };
                    // pale, as Notepad++'s of the other view, while a panel
                    // or the other view has the keyboard
                    let orange = roles().focus;
                    let line = if has_keys {
                        orange
                    } else {
                        fill.lerp_to_gamma(orange, 0.4)
                    };
                    p.rect_filled(bar_rect, 0.0, line);
                }
                // document state icon (saved, unsaved, read-only, monitored)
                let icon = crate::window_prefs::tab_icon(
                    tb.alt_icons,
                    dark,
                    tab.doc.is_dirty(),
                    tab.view.read_only,
                    tab.view.monitoring,
                );
                // the icon theme of an extension: the file's icon, with the
                // state of the document in its corner
                if let Some(theme) = self.extensions.store.icon_theme() {
                    let c = at(6.0 + 8.0, 1.0);
                    let r = Rect::from_center_size(c, vec2(16.0, 16.0));
                    crate::file_icons::paint_file(ui, theme, Path::new(&tab.name()), r, &t);
                    let state = (tab.doc.is_dirty(), tab.view.read_only, tab.view.monitoring);
                    crate::file_icons::badge(ui.painter(), r, state, fill);
                } else if let Some(tex) = self.tab_icons.get(icon) {
                    let c = at(6.0 + 8.0, 1.0);
                    let size = icon_size(ui.ctx(), 16.0);
                    paint_icon(
                        ui.painter(),
                        tex.id(),
                        Rect::from_center_size(c, size),
                        size,
                    );
                }
                let p = ui.painter();
                let text_start = 6.0 + 16.0 + 4.0;
                if tb.vertical {
                    let pos = at(text_start, 0.0) - vec2(galley.size().y / 2.0, 0.0);
                    p.add(
                        egui::epaint::TextShape::new(pos, galley, t.text)
                            .with_angle(-std::f32::consts::FRAC_PI_2),
                    );
                } else {
                    let pos = at(text_start, -galley.size().y / 2.0 + 1.0);
                    p.galley(pos, galley, t.text);
                }

                // the buttons show on the active tab and the one under the
                // pointer, or on every tab (Show buttons on inactive tabs)
                let buttons_shown = active || hovered || tb.inactive_buttons;
                let end = length - 4.0;
                if tb.close_button {
                    let c = at(end - 7.0, 1.0);
                    let x_rect = Rect::from_center_size(c, vec2(12.0, 12.0));
                    let x_resp = ui.interact(
                        x_rect,
                        ui.scope_id().with(("tab_close", tab.id)),
                        shown_sense(buttons_shown),
                    );
                    crate::a11y::button(&x_resp, &crate::said!("Close {}", tab.name()));
                    if buttons_shown || x_resp.hovered() {
                        let x_color = if x_resp.hovered() {
                            roles().bad
                        } else {
                            t.dim_text
                        };
                        let stroke = Stroke::new(1.5, x_color);
                        let p = ui.painter();
                        p.line_segment([c + vec2(-3.0, -3.0), c + vec2(3.0, 3.0)], stroke);
                        p.line_segment([c + vec2(-3.0, 3.0), c + vec2(3.0, -3.0)], stroke);
                    }
                    if x_resp.clicked() {
                        close = Some(tab.id);
                    }
                }
                if tb.pin_button {
                    let c = at(end - close_w - 7.0, 1.0);
                    let pin_rect = Rect::from_center_size(c, vec2(12.0, 12.0));
                    let pin_resp = ui.interact(
                        pin_rect,
                        ui.scope_id().with(("tab_pin", tab.id)),
                        shown_sense(tab.pinned || !tb.only_pinned_button && buttons_shown),
                    );
                    crate::a11y::button(
                        &pin_resp,
                        &format!(
                            "{} {}",
                            if tab.pinned { "Unpin" } else { "Pin" },
                            tab.name()
                        ),
                    );
                    // a pinned tab always shows its pin; an unpinned one
                    // only with the buttons (and never with "Show only
                    // pinned button")
                    let show = tab.pinned
                        || (!tb.only_pinned_button && (buttons_shown || pin_resp.hovered()));
                    if show {
                        let colour = if tab.pinned {
                            roles().unsaved
                        } else if pin_resp.hovered() {
                            t.text
                        } else {
                            t.dim_text
                        };
                        let p = ui.painter();
                        let head = if tb.vertical {
                            c + vec2(2.0, 0.0)
                        } else {
                            c + vec2(0.0, -2.0)
                        };
                        let tail = if tb.vertical {
                            [c + vec2(-1.0, 0.0), c + vec2(-5.0, 0.0)]
                        } else {
                            [c + vec2(0.0, 1.0), c + vec2(0.0, 5.0)]
                        };
                        if tab.pinned {
                            p.circle_filled(head, 3.0, colour);
                        } else {
                            p.circle_stroke(head, 2.5, Stroke::new(1.2, colour));
                        }
                        p.line_segment(tail, Stroke::new(1.5, colour));
                    }
                    if pin_resp.clicked() {
                        pin = Some(i);
                    }
                }

                crate::autoscroll::taken(&resp);
                if resp.middle_clicked() || (tb.double_click_close && resp.double_clicked()) {
                    close = Some(tab.id);
                } else if resp.clicked() {
                    activate = Some(i);
                }
                // The context menu acts on the tab it was opened on.
                if resp.secondary_clicked() {
                    activate = Some(i);
                }
                resp.scroll_context_menu(|ui| {
                    let entries = crate::context_menu::tab_menu().entries(self);
                    if let Some(id) = crate::context_menu::show(ui, &entries) {
                        command = Some(id);
                    }
                });
                if !resp.context_menu_opened() {
                    if resp.hovered() && !active {
                        peeked = Some(tab.id);
                    }
                    crate::switcher::tab_tip(resp, tab, peek.peek_on_tab && !active);
                }
            }
        };
        if overflow {
            let (mut row, button) = crate::tab_overflow::split(bar, height, tb.vertical);
            let clip = ui.clip_rect().intersect(row);
            let layout = if tb.vertical {
                row.min.y -= skipped;
                egui::Layout::top_down(egui::Align::Min)
            } else {
                row.min.x -= skipped;
                egui::Layout::left_to_right(egui::Align::Min)
            };
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(row).layout(layout));
            child.set_clip_rect(clip);
            tabs_ui(&mut child);
            ui.allocate_space(button.max - bar.min);
            let id = ui.scope_id().with(("tab_overflow", view));
            crate::tab_overflow::button(ui, id, button, &t, tb.vertical, |ui| {
                self.document_list(ui, range.clone(), shown, &mut command);
            });
        } else if tb.vertical {
            ui.vertical(|ui| tabs_ui(ui));
        } else if tb.multi_line {
            ui.horizontal_wrapped(|ui| tabs_ui(ui));
        } else {
            ui.horizontal(|ui| tabs_ui(ui));
        }
        let peeked = peeked.filter(|_| peek.peek_on_map);
        if self.switcher.peek_map != peeked {
            self.switcher.peek_map = peeked;
            ui.ctx().request_repaint();
        }
        // double-click on the empty part of the tab bar opens a new document
        let used = ui.min_rect();
        let end = if overflow {
            bar.max - egui::Vec2::splat(crate::tab_overflow::BUTTON)
        } else {
            bar.max
        };
        let empty = if tb.vertical {
            let top = rects.last().map_or(bar.top(), |r| r.bottom());
            Rect::from_min_max(pos2(bar.left(), top), pos2(bar.left() + height, end.y))
        } else {
            let last = rects
                .last()
                .copied()
                .unwrap_or(Rect::from_min_size(bar.min, vec2(0.0, height)));
            Rect::from_min_max(pos2(last.right(), last.top()), pos2(end.x, last.bottom()))
        };
        if empty.width() > 0.0 && empty.height() > 0.0 {
            let resp = ui.interact(
                empty,
                ui.scope_id().with(("tab_bar_empty", view)),
                Sense::click(),
            );
            crate::a11y::hidden(&resp);
            if resp.double_clicked() {
                self.new_document();
            }
        }
        let bar_rect = if tb.vertical {
            Rect::from_min_size(bar.min, vec2(height, bar.height()))
        } else {
            Rect::from_min_max(
                bar.min,
                pos2(bar.right(), used.bottom().max(bar.top() + height)),
            )
        };
        // the other views' bars are not where other windows drop their tabs
        if view == crate::views::MAIN {
            self.tab_rects = rects.clone();
            self.tab_bar_rect = bar_rect;
        }
        if let Some(drag) = drag_start {
            if let Some(i) = self.tabs.iter().position(|t| t.id == drag.id) {
                self.activate(i);
            }
            self.tab_drag = Some(drag);
        }
        // the drag follows the bar it started in
        if self.tab_drag.is_some_and(|d| d.view == view) {
            self.drag_tab(ui, &tb, range.start, &rects, bar_rect);
        }
        if let Some(i) = activate {
            self.activate(i);
        }
        if let Some(i) = pin {
            // the pin button: Pin Tab on that tab
            self.activate(i);
            command = Some(cmd::IDM_PINTAB);
        }
        if let Some(id) = close {
            self.request_close([id]);
        }
        command
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        let now = ui.input(|i| i.time);
        if self
            .status_message
            .as_ref()
            .is_some_and(|(_, until)| *until < now)
        {
            self.status_message = None;
        }
        let message = self.status_message.as_ref().map(|(m, _)| m.clone());
        // the git branch, after the language
        let language = match crate::git::status_text(self) {
            Some(branch) => format!("{}    {branch}", crate::lsp::status_text(self)),
            None => crate::lsp::status_text(self),
        };
        // a Python file: its environment, a click away from the picker;
        // a JavaScript, Rust, Go or Java file: the version of its project
        #[cfg(not(target_arch = "wasm32"))]
        let python = crate::python_env::status_text(self);
        #[cfg(not(target_arch = "wasm32"))]
        let is_python = python.is_some();
        #[cfg(not(target_arch = "wasm32"))]
        let toolchain = python.or_else(|| crate::toolchains::status_text(self));
        let tab_width = crate::lang_prefs::active_tab_width(self);
        let vim_status = crate::vim::status_text(self).or_else(|| crate::helix::status_text(self));
        let overtype = self.tab().view.overtype;
        let column = self.tab().view.rect.is_some();
        let doc = &self.tab().doc;
        let line = doc.line_of(doc.sel.caret);
        let col =
            crate::long_line::char_col(doc, line, doc.sel.caret - doc.line_start(line), tab_width);
        let mut position = crate::said!(
            "Ln : {}    Col : {}    Pos : {}",
            line + 1,
            col + 1,
            doc.sel.caret + 1
        );
        if doc.has_multiple() {
            // as Notepad++: "rows x widest = chars" for a column, else
            // "Sel count : chars | lines"
            let sels = doc.selections_in_order();
            let chars: usize = sels.iter().map(|s| s.end() - s.start()).sum();
            let sel = if column {
                let widths: Vec<usize> = sels.iter().map(|s| s.end() - s.start()).collect();
                let widest = widths.iter().copied().max().unwrap_or(0);
                let same = widths.iter().all(|w| *w == widest);
                let op = if same { "=" } else { "->" };
                crate::said!("Sel : {}x{} {op} {}", sels.len(), widest, chars)
            } else {
                let lines: usize = sels
                    .iter()
                    .filter(|s| !s.is_empty())
                    .map(|s| doc.line_of(s.end()) - doc.line_of(s.start()) + 1)
                    .sum();
                crate::said!("Sel {} : {} | {}", sels.len(), chars, lines)
            };
            position = crate::said!("Ln : {}    Col : {}    {sel}", line + 1, col + 1);
        } else if !doc.sel.is_empty() {
            let sel_lines = doc.line_of(doc.sel.end()) - doc.line_of(doc.sel.start()) + 1;
            position = crate::said!(
                "Ln : {}    Col : {}    Sel : {} | {}",
                line + 1,
                col + 1,
                doc.sel.end() - doc.sel.start(),
                sel_lines
            );
        }
        // Vim mode: its mode or command line before the language
        let language = match vim_status {
            Some(v) => format!("{v}    {language}"),
            None => language,
        };
        let mut fields: [(String, f32); 5] = [
            (if overtype { "OVR" } else { "INS" }.to_string(), 30.0),
            (doc.encoding.display_name().to_string(), 120.0),
            (doc.eol.display_name().to_string(), 120.0),
            (position, 260.0),
            (
                crate::said!(
                    "length : {}    lines : {}",
                    doc.len_bytes(),
                    doc.len_lines()
                ),
                220.0,
            ),
        ];
        // a huge file: where the caret is in it, and its size
        if let Some((position, length)) = crate::huge_view::status(self) {
            fields[3].0 = position;
            fields[4].0 = length;
        }
        let doc = &self.tab().doc;
        // texts Notepad++ plugins put in the fields (NPPM_SETSTATUSBAR)
        let (revision, caret) = (doc.revision(), doc.sel.caret);
        let buffer = crate::npp::buffer_id(self, self.active.min(self.tabs.len() - 1));
        let mut language = language;
        for part in 0..6 {
            if let Some(t) = crate::npp::status_text(self, part, buffer, revision, caret) {
                match part {
                    0 => language = t,
                    // DOC_SIZE, CUR_POS, EOF_FORMAT, UNICODE_TYPE, TYPING_MODE
                    _ => fields[5 - part].0 = t,
                }
            }
        }
        // a field is one line high: a message of several lines (a language
        // server's error) would be centred as a block and cut off
        let first = crate::native_lang::ui(&one_line(&message.unwrap_or(language))).into_owned();
        for (text, _) in &mut fields {
            *text = crate::native_lang::ui(&one_line(text)).into_owned();
        }
        let narrow = crate::platform::IS_WEB && ui.available_width() < 900.0;
        let fields = if narrow {
            // On a narrow screen the fields keep their order from the left
            // and the bar scrolls sideways.
            fields.into_iter().rev().collect::<Vec<_>>()
        } else {
            fields.into_iter().collect()
        };
        if narrow {
            egui::ScrollArea::horizontal()
                .id_salt("status_bar_scroll")
                .scroll_source(bar_scroll_source())
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        let font = FontId::proportional(12.0);
                        let (ink, line) = (self.theme.text, self.theme.line);
                        for (text, min) in std::iter::once((first, 0.0)).chain(fields) {
                            let spoken = text.clone();
                            let galley = ui.painter().layout_no_wrap(text, font.clone(), ink);
                            let _ = min;
                            let width = galley.size().x + 14.0;
                            let (rect, resp) =
                                ui.allocate_exact_size(vec2(width, 18.0), Sense::hover());
                            crate::a11y::text_label(&resp, &spoken);
                            ui.painter().galley(
                                pos2(rect.left() + 5.0, rect.center().y - galley.size().y / 2.0),
                                galley,
                                ink,
                            );
                            ui.painter().vline(
                                rect.right(),
                                rect.y_range(),
                                Stroke::new(1.0, line),
                            );
                        }
                        crate::cloud::status_field(self, ui);
                    });
                });
            return;
        }
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(14.0);
                for (text, least) in fields {
                    let font = FontId::proportional(12.0);
                    let galley = ui
                        .painter()
                        .layout_no_wrap(text.clone(), font, self.theme.text);
                    // a translation can be longer than Notepad++'s field
                    let width = least.max(galley.size().x + 10.0);
                    let (rect, resp) = ui.allocate_exact_size(vec2(width, 18.0), Sense::hover());
                    // screen readers: each field is a text of the status bar
                    crate::a11y::text_label(&resp, &text);
                    ui.painter().vline(
                        rect.left(),
                        rect.y_range(),
                        Stroke::new(1.0, self.theme.line),
                    );
                    ui.painter().galley(
                        pos2(rect.left() + 5.0, rect.center().y - galley.size().y / 2.0),
                        galley,
                        self.theme.text,
                    );
                }
                crate::cloud::status_field(self, ui);
                // the settings profile, when there are several
                if let Some(p) = crate::profiles::status_text(self) {
                    let galley = ui.painter().layout_no_wrap(
                        p.name.clone(),
                        FontId::proportional(12.0),
                        self.theme.text,
                    );
                    let width = galley.size().x + 24.0;
                    let (rect, resp) = ui.allocate_exact_size(vec2(width, 18.0), Sense::click());
                    crate::a11y::button(&resp, &crate::said!("Profile: {}", p.name));
                    if resp.hovered() {
                        ui.painter().rect_filled(rect, 2.0, self.theme.hot_bg);
                    }
                    ui.painter().vline(
                        rect.left(),
                        rect.y_range(),
                        Stroke::new(1.0, self.theme.line),
                    );
                    let dot = pos2(rect.left() + 10.0, rect.center().y);
                    crate::profiles::dot(ui, dot, p.colour);
                    ui.painter().galley(
                        pos2(rect.left() + 18.0, rect.center().y - galley.size().y / 2.0),
                        galley,
                        self.theme.text,
                    );
                    let resp = resp.on_hover_text("Settings Profile");
                    egui::Popup::menu(&resp).show(|ui| {
                        let mut clicked = None;
                        crate::profiles::picker(self, ui, &mut clicked);
                        self.pending_commands.extend(clicked);
                    });
                }
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(text) = toolchain {
                    let galley = ui.painter().layout_no_wrap(
                        text.clone(),
                        FontId::proportional(12.0),
                        self.theme.text,
                    );
                    let width = galley.size().x + 12.0;
                    let (rect, resp) = ui.allocate_exact_size(vec2(width, 18.0), Sense::click());
                    crate::a11y::button(&resp, &text);
                    if resp.hovered() {
                        ui.painter().rect_filled(rect, 2.0, self.theme.hot_bg);
                    }
                    ui.painter().vline(
                        rect.left(),
                        rect.y_range(),
                        Stroke::new(1.0, self.theme.line),
                    );
                    ui.painter().galley(
                        pos2(rect.left() + 6.0, rect.center().y - galley.size().y / 2.0),
                        galley,
                        self.theme.text,
                    );
                    let resp = resp.on_hover_text(if is_python {
                        "Select Python Environment"
                    } else {
                        "Select Toolchain"
                    });
                    egui::Popup::menu(&resp).show(|ui| {
                        if is_python {
                            crate::python_env::picker(self, ui);
                        } else {
                            crate::toolchains::picker(self, ui);
                        }
                    });
                }
                // a folder whose files may not start programs: a click asks
                if let Some(text) = crate::trust::status_text(self) {
                    let galley = ui.painter().layout_no_wrap(
                        crate::native_lang::ui(text).into_owned(),
                        FontId::proportional(12.0),
                        self.theme.text,
                    );
                    let width = galley.size().x + 12.0;
                    let (rect, resp) = ui.allocate_exact_size(vec2(width, 18.0), Sense::click());
                    crate::a11y::button(&resp, text);
                    if resp.hovered() {
                        ui.painter().rect_filled(rect, 2.0, self.theme.hot_bg);
                    }
                    ui.painter().vline(
                        rect.left(),
                        rect.y_range(),
                        Stroke::new(1.0, self.theme.line),
                    );
                    ui.painter().galley(
                        pos2(rect.left() + 6.0, rect.center().y - galley.size().y / 2.0),
                        galley,
                        self.theme.text,
                    );
                    let resp = resp.on_hover_text(
                        "This folder's own files cannot start programs. Click to trust it.",
                    );
                    if resp.clicked() {
                        self.pending_commands.push(crate::trust::CMD_TRUST);
                    }
                }
                // who is in the session: a click opens the Collaborate window
                if let Some((text, short, command)) = crate::collab::status_text(self) {
                    let layout = |t: String| {
                        let font = FontId::proportional(12.0);
                        ui.painter().layout_no_wrap(t, font, self.theme.text)
                    };
                    let mut galley = layout(crate::native_lang::ui(&text).into_owned());
                    // a narrow window: how many there are, not who
                    if galley.size().x + 60.0 > ui.available_width() {
                        galley = layout(crate::native_lang::ui(&short).into_owned());
                    }
                    let width = galley.size().x + 12.0;
                    let (rect, resp) = ui.allocate_exact_size(vec2(width, 18.0), Sense::click());
                    crate::a11y::button(&resp, &text);
                    if resp.hovered() {
                        ui.painter().rect_filled(rect, 2.0, self.theme.hot_bg);
                    }
                    ui.painter().vline(
                        rect.left(),
                        rect.y_range(),
                        Stroke::new(1.0, self.theme.line),
                    );
                    ui.painter().galley(
                        pos2(rect.left() + 6.0, rect.center().y - galley.size().y / 2.0),
                        galley,
                        self.theme.text,
                    );
                    if resp.clicked() {
                        self.pending_commands.push(command);
                    }
                }
                #[cfg(not(target_arch = "wasm32"))]
                crate::update::status(self, ui);
                crate::lsp_features::install_field(self, ui);
                let rest = ui.available_rect_before_wrap();
                let id = egui::Id::unique("status-field-first");
                let resp = ui.interact(rest, id, Sense::hover());
                crate::a11y::text_label(&resp, &first);
                let font = FontId::proportional(12.0);
                let mut job =
                    egui::text::LayoutJob::simple_singleline(first.clone(), font, self.theme.text);
                job.wrap =
                    egui::text::TextWrapping::truncate_at_width((rest.width() - 10.0).max(0.0));
                let galley = ui.painter().layout_job(job);
                let cut = galley.elided;
                ui.painter().with_clip_rect(rest).galley(
                    pos2(rest.left() + 5.0, rest.center().y - galley.size().y / 2.0),
                    galley,
                    self.theme.text,
                );
                // what does not fit is in the tooltip
                if cut {
                    resp.on_hover_text(first);
                }
            });
        });
    }

    pub(crate) fn update_title(&mut self, ctx: &egui::Context) {
        let title = self.window_title();
        if title != self.title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            #[cfg(target_arch = "wasm32")]
            crate::platform::set_title(&title);
            self.title = title;
        }
    }
}

/// `text` with its lines joined by spaces, for a place one line high.
fn one_line(text: &str) -> String {
    if !text.contains(['\n', '\r']) {
        return text.to_string();
    }
    let lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    lines.collect::<Vec<_>>().join(" ")
}

impl eframe::App for App {
    /// For [`crate::platform::started`]: the page stores the session when it
    /// is hidden.
    #[cfg(target_arch = "wasm32")]
    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        crate::bench::input(self, ctx, raw_input);
        #[cfg(target_os = "macos")]
        crate::mac_window::input(raw_input);
    }

    #[cfg(target_arch = "wasm32")]
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        crate::a11y_web::input(raw_input);
    }

    /// Runs before every pass, and alone while the window is hidden in the
    /// system tray.
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if self.screenshot.is_some() {
            // also with other windows in front of it, when it gets no frames
            ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
            ctx.request_repaint();
        }
        #[cfg(not(target_arch = "wasm32"))]
        crate::safe_start::frame(ctx);
        #[cfg(not(target_arch = "wasm32"))]
        crate::relaunch::frame(self);
        #[cfg(not(target_arch = "wasm32"))]
        crate::gpu::logic(self, ctx);
        crate::npp::ui_begin();
        #[cfg(not(target_arch = "wasm32"))]
        crate::crash::part("window place", || {
            crate::window_place::frame(self, ctx, frame);
        });
        #[cfg(target_arch = "wasm32")]
        let _ = frame;
        #[cfg(not(target_arch = "wasm32"))]
        crate::crash::part("lock", || crate::away::poll(self, ctx));
        crate::interface_zoom::apply(self, ctx);
        #[cfg(target_os = "macos")]
        let minimized = crate::mac_window::minimized(frame);
        #[cfg(not(target_os = "macos"))]
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        crate::crash::part("tray", || crate::tray::poll(self, ctx, minimized));
        #[cfg(unix)]
        crate::crash::part("interrupt", || crate::interrupt::poll(self, ctx));
        #[cfg(not(target_arch = "wasm32"))]
        crate::crash::part("arrivals", || crate::platform::arrivals(self, ctx));
        #[cfg(not(target_arch = "wasm32"))]
        crate::crash::part("quick_note", || crate::quick_note::poll(self, ctx));
        crate::crash::part("reminders", || crate::todo::reminders::poll(self, ctx));
        crate::npp::ui_end();
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        crate::npp::ui_begin();
        crate::gpu::measured(ui.ctx(), frame.info().cpu_usage);
        // a panic in a part of the frame ends that part, one anywhere else
        // the frame; the program goes on
        let ctx = ui.ctx().clone();
        let viewport = ctx.viewport_id();
        crate::freeze::frame(self, &ctx);
        let whole = crate::crash::part("window", || self.ui_frame(ui, frame)).is_some();
        #[cfg(not(target_arch = "wasm32"))]
        if !whole && self.is_locked() {
            // whatever failed, the user can enter the password
            crate::crash::part("lock window", || crate::away::frame(self, ui, false));
        }
        crate::crash::after_frame(self, &ctx, whole, viewport);
        #[cfg(target_os = "macos")]
        {
            let system = self.native_titlebar() && !self.modes.bare();
            crate::mac_window::frame(&ctx, frame, system, None);
        }
        crate::npp::ui_end();
        #[cfg(not(target_arch = "wasm32"))]
        crate::bench::frame(self, ui.ctx());
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // the window goes first, if it is not gone yet
        crate::leaving::on_exit(self);
        // First all that the next start reads. One that has begun waits for
        // it, so nothing here may wait for other programs.
        // (development hook, and the tests)
        crate::freeze::on_request("storing");
        self.mcp.stop();
        self.clipper.stop();
        crate::quick_note::on_exit(self);
        crate::saving::wait_all(self);
        crate::closed_unsaved::on_exit(self);
        crate::snippets::on_exit(self);
        crate::huge_view::kept::on_exit(self);
        crate::scripts::shutdown(self);
        crate::collab::exit(self);
        crate::saved_workspaces::on_exit(self);
        crate::workspace_panels::on_exit(self);
        crate::window_place::on_exit(self);
        // View > Terminal: the shells come back at the next launch
        crate::terminal::on_exit(self);
        // Agent Panel: the threads are there again at the next launch
        crate::agent::on_exit(self);
        let last_sync = crate::cloud::send_last(self);
        crate::later::finish(crate::later::AT_THE_END);
        crate::leaving::stored(self);

        // From here on another NotepadEX may have the session and the
        // settings. It loads its plugins and syncs once these are done.
        crate::freeze::on_request("working");
        // Notepad++ plugins save their settings
        crate::npp::shutdown(self);
        crate::cloud::wait_for(self, last_sync);
        crate::leaving::worked(self);

        // what was saved last may be on its way to a server still
        crate::sftp::on_exit(self);
        // a recording that is still made is finished
        crate::note_audio::on_exit(self);
        // the dev containers this window started (`shutdownAction`)
        nex_core::container::stop_started();
        // Preferences > MISC. > Auto-updater: installs the update that is
        // ready once this process is gone
        crate::update::on_exit(self);
        crate::safe_start::on_exit(self);
        // the notebooks' kernels end with us, and the language servers when
        // the App is dropped
        crate::repl::on_exit(self);
    }
}

impl App {
    /// File > Lock NotepadEX: nothing of the documents may be shown.
    pub fn is_locked(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        return self.away.locked();
        #[cfg(target_arch = "wasm32")]
        false
    }

    fn ui_frame(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        crate::startup::frame();
        let ctx = ui.ctx().clone();
        crate::pace::frame(self, &ctx);
        crate::frame_rate::frame(self, &ctx);
        self.interface_scale = ctx.zoom_factor();
        self.system_text = crate::interface_zoom::text_scale(self);
        self.syntax.receive();
        // Preferences > MISC. > Disable all animations, Disable
        // smooth-scrolling, Middle-click scrolling
        crate::motion::sync(&self.dialogs, &ctx);
        crate::scrolling::sync(&self.dialogs, &ctx);
        crate::conceal::frame(self);
        // screen readers: the window's name and what the status bar says
        crate::a11y::window(&ctx, &self.title, false, false);
        crate::line_notes::speak(self, &ctx);
        crate::a11y::live_region(&ctx);
        // dialogs in windows of their own: a modal one keeps the keys
        crate::os_window::begin_frame(&ctx, frame);
        // Notepad++ plugins: loaded on the first frame, told what changed
        crate::crash::part("plugins", || crate::npp::frame(self, &ctx, frame));
        // one of them may lock this window: before anything is drawn
        crate::crash::part("other windows", || crate::multiwindow::poll(self, &ctx));

        if !self.is_locked() {
            // files that were saved in the background
            crate::crash::part("saving", || crate::saving::frame(self, &ctx));
            crate::crash::part("lossy_save", || crate::lossy_save::frame(self, &ctx));
            crate::crash::part("overwrite", || crate::overwrite::frame(self, &ctx));
            crate::crash::part("drag_open", || crate::drag_open::frame(self, &ctx));
        }

        // Preferences > MISC.: "Close to system tray" hides the window.
        let close_requested = ctx.input(|i| i.viewport().close_requested())
            && !crate::tray::intercept_close(self, &ctx)
            && {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    crate::leaving::begin(self);
                    crate::autosave::before_exit(self);
                }
                !crate::saving::hold_exit(self, &ctx)
            };
        // Window close button. Unsaved documents stay in the session of the
        // last window; otherwise they are asked about first.
        if close_requested && self.allow_exit {
            crate::platform::closing(self, true);
        } else if close_requested && crate::platform::closing(self, false) {
            self.allow_exit = true;
        }
        if close_requested && !self.allow_exit && self.tabs.iter().any(|t| t.doc.is_dirty()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if self.is_locked() {
                // the questions would name the files
                #[cfg(not(target_arch = "wasm32"))]
                self.away.stay();
            } else {
                crate::saved_workspaces::before_exit(self);
                self.exit_after_close = true;
                let ids: Vec<u64> = self
                    .tabs
                    .iter()
                    .filter(|t| t.doc.is_dirty())
                    .map(|t| t.id)
                    .collect();
                self.request_close(ids);
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        crate::leaving::frame(self, &ctx, close_requested && !self.exit_after_close);

        // Files dropped onto the window are opened.
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if !dropped.is_empty() && !self.is_locked() {
            crate::platform::open_dropped(self, &ctx, dropped);
        }
        crate::crash::part("session", || crate::platform::poll(self, &ctx));
        self.cancel_tab_drag(&ctx);
        #[cfg(not(target_arch = "wasm32"))]
        if crate::away::frame(self, ui, close_requested) {
            return;
        }
        crate::file_prefs::poll(self);
        #[cfg(windows)]
        crate::terminal::distros::frame(self);

        // the window has no menu of macOS to do it
        if crate::shortcuts::mac::on()
            && !crate::platform::IS_WEB
            && ctx.input_mut(|i| {
                let alone = !i.modifiers.alt && !i.modifiers.shift && !i.modifiers.ctrl;
                alone && i.consume_key(Modifiers::MAC_CMD, Key::M)
            })
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        let mut commands = std::mem::take(&mut self.pending_commands);
        let modal_open = !self.close_queue.is_empty() || crate::os_window::modal_open();
        // Ctrl+Shift+P opens the command palette, as in VS Code (unless
        // Title Bar > Command Palette > Disable: the key is then free for
        // the Shortcut Mapper, Macro > Playback as in Notepad++).
        crate::menu_bar::take_keys(self, &ctx);
        let menu_keys = crate::menu_bar::has_keys(self);
        let free = !modal_open && !self.palette.open && !menu_keys;
        crate::panel_keys::take_keys(self, &ctx, free, &mut commands);
        if !modal_open && !self.palette.open && !menu_keys {
            // the keys given to a command in one place, such as the terminal
            commands.extend(crate::shortcuts::places::frame(self, &ctx));
        }
        let palette_off = self.palette_disabled();
        if palette_off {
            self.close_disabled_palette();
        }
        let palette_key = KeyboardShortcut::new(Modifiers::CTRL | Modifiers::SHIFT, Key::P);
        if !modal_open && !palette_off && ctx.input_mut(|i| consume_shortcut(i, &palette_key)) {
            if self.palette.open {
                self.palette.close();
                self.tab().view.focus = true;
            } else {
                self.palette.show(">");
            }
        }
        // Ctrl+P: Go to File, as in VS Code and Zed. Notepad++ prints with
        // it; Print keeps it while the palette is disabled, and a key the
        // Shortcut Mapper gives another command stays that command's.
        let file_key = KeyboardShortcut::new(Modifiers::CTRL, Key::P);
        if !modal_open
            && self.go_to_file_key()
            && ctx.input_mut(|i| {
                !i.modifiers.shift && !i.modifiers.alt && consume_shortcut(i, &file_key)
            })
        {
            crate::file_finder::go_to_file(self);
        }
        // Preferences' own Ctrl+F, while it is drawn in this window
        if !modal_open && !self.palette.open {
            crate::prefs_window::take_keys(self, &ctx);
            // and the Help Book's
            crate::help::take_keys(self, &ctx);
        }
        // the inline Find bar's own keys, while it has the keyboard
        if !modal_open && !self.palette.open {
            crate::inline_find::take_keys(self, &ctx);
        }
        // the Search results window's own keys, while it has the keyboard
        crate::find_ops::finder_keys(self, &ctx);
        // the Explorer's tree's own keys, while it has the keyboard
        crate::explorer::take_keys(self, &ctx);
        // the Data Tree's own keys, while it has the keyboard
        crate::data_view::take_keys(self, &ctx);
        // the CSV table's own keys, while it has the keyboard
        crate::csv_view::take_keys(self, &ctx);
        crate::structural::keys(self, &ctx);
        // the terminal keeps the keys for its shell, but for the one that
        // hides it again
        if !modal_open && !self.palette.open && crate::terminal::has_focus(&ctx) {
            let id = crate::terminal::CMD_TERMINAL;
            if let Some(s) = crate::shortcuts::key_of(self, id) {
                if ctx.input_mut(|i| consume_exactly(i, &s)) {
                    commands.push(id);
                }
            }
        }
        // (else they are the menus')
        if !modal_open && !self.palette.open && !menu_keys && !crate::terminal::has_focus(&ctx) {
            crate::ink::take_keys(self, &ctx);
            crate::compare::take_keys(self, &ctx, &mut commands);
            // Vim or Helix mode takes the keys it uses before the
            // shortcuts do, then the keymap's Ctrl+K or Ctrl+X chords
            crate::vim::frame(self, &ctx, &mut commands);
            crate::helix::frame(self, &ctx, &mut commands);
            crate::keymap::chord_frame(self, &ctx, &mut commands);
            // a Markdown document shown live: Ctrl+B is Bold
            crate::md_format::take_keys(self, &ctx, &mut commands);
            // keys given to Scintilla commands in the Shortcut Mapper
            let keys = &self.scintilla_keys;
            let taken = &self.shortcuts;
            // a text field keeps the keys that edit it
            let in_field = ctx.text_edit_focused();
            if !in_field {
                commands.extend(ctx.input_mut(|i| keys.translate(&mut i.events, taken)));
            }
            for (shortcut, id) in &self.shortcuts {
                if in_field && crate::field_keys::edits(shortcut)
                    || in_field && self.dialogs.find_takes(shortcut)
                {
                    continue;
                }
                if ctx.input_mut(|i| consume_shortcut(i, shortcut)) {
                    commands.push(*id);
                }
            }
            // View > Zoom from the keyboard, as Scintilla does: Ctrl+Num +,
            // Ctrl+Num - and Ctrl+Num / (Restore Default Zoom), and the main
            // keyboard's Ctrl+= / Ctrl+- / Ctrl+/ (egui can't tell them
            // apart). Ctrl+0 stays Notepad++'s own. A key the Shortcut
            // Mapper gives a menu command was taken above. The image and
            // PDF viewers zoom themselves.
            let viewer = !self.tabs.is_empty()
                && (crate::pdf_view::active(self)
                    || crate::canvas::active(self)
                    || crate::umlet::active(self)
                    || crate::diagram::active(self)
                    || crate::kanban::active(self)
                    || crate::hex_view::active(self)
                    || crate::image_view::shows(
                        self,
                        crate::views::document_index(self, self.active.min(self.tabs.len() - 1)),
                    ));
            if !viewer {
                commands.extend(editor_zoom_keys(&ctx));
            }
        }

        // Preferences > Dark Mode decides the theme of the whole window.
        let system_dark = ctx.system_theme() != Some(egui::Theme::Light);
        // An extension theme, when one is chosen, takes its place.
        let mode = self.dialogs.theme_mode(system_dark);
        crate::extensions::sync_theme(self, &ctx, mode);
        // syntax colours: the extension theme's or Notepad++'s
        self.syntax.sync_extensions(&self.extensions.store);
        self.syntax
            .sync_theme(self.extensions.store.theme(), &self.theme);
        self.settings.colors = self.syntax.editor_colors(self.theme.editor);
        let fonts = crate::font_prefs::read(self);
        let font = fonts.spec(self.syntax.editor_font());
        let smooth = crate::editing_prefs::smooth_font(&self.dialogs).on();
        let look = crate::editor_font::letters(smooth, fonts.sharp, ctx.pixels_per_point());
        // the fonts of Markdown documents (crate::doc_font)
        let documents = crate::doc_font::wanted(self);
        self.editor_font
            .sync_documents(&documents, fonts.features());
        let mut rebuild = self.editor_font.sync(fonts.wanted(&font.name), look);
        rebuild |= crate::rendering::sync(self.dialogs.preference_page("MISC."));
        self.editor_font_base = font.points.map(crate::editor_font::pixels);
        self.settings.font_size = self.editor_font_size();
        self.settings.font_style = crate::editor_font::Style {
            custom: self.editor_font.ready(),
            // without anti-aliasing there is nothing between the pixels
            snap: fonts.sharp || !smooth,
            split_at_caret: fonts.split_at_caret,
            spacing: fonts.spacing,
            line_height: fonts.line_height,
            ..font.style
        };

        crate::backdrop::frame(self, &ctx);

        self.sync_dialog_font(&ctx, rebuild);
        let panel = egui::Frame::new().fill(self.theme.bg);
        // Post-It, Distraction Free and Zen Mode: the text alone
        let bare = self.modes.bare();
        let bar = if bare {
            crate::menu_bar::gone(self);
            Rect::NOTHING
        } else {
            self.window_bars(ui, &mut commands, panel)
        };
        use crate::crash::part;
        part("workspace panels", || {
            crate::workspace_panels::frame(self, &ctx);
        });
        self.panels_ui(ui);
        // also while no terminal is shown: a crash must not lose its shell
        #[cfg(not(target_arch = "wasm32"))]
        crate::terminal::keep_noted(self, &ctx);
        if !bare {
            part("terminal", || crate::terminal::ui(self, ui));
            part("shared terminal", || crate::collab::terminal_ui(self, ui));
            part("agent", || crate::agent::ui(self, ui));
            part("debugger", || crate::debugger::panel_ui(self, ui));
            part("cloud", || crate::cloud::panel_ui(self, ui));
        }
        self.find_panels_ui(ui);
        crate::views::normalize(self);
        let tb = crate::window_prefs::TabBar::read(
            self.dialogs.preference_page(crate::window_prefs::TAB_BAR),
        );
        if bare || tb.hide || self.cmdline.no_tabbar {
            self.tab_rects.clear();
            self.tab_bar_rect = Rect::NOTHING;
        } else if tb.vertical {
            egui::Panel::left("tab_bar_vertical")
                .frame(panel)
                .resizable(false)
                .exact_size(tb.tab_height())
                .show(ui, |ui| {
                    commands.extend(self.tab_bar(ui, crate::views::MAIN));
                });
        } else if crate::views::is_split(self) {
            // each view draws its own bar (editor_area)
            self.tab_rects.clear();
            self.tab_bar_rect = Rect::NOTHING;
        } else {
            egui::Panel::top("tab_bar").frame(panel).show(ui, |ui| {
                commands.extend(self.tab_bar(ui, crate::views::MAIN));
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        part("sleep", || crate::sleep::frame(self, &ctx));
        part("monitoring", || crate::monitor::frame(self, &ctx));
        part("prefs", || crate::prefs::frame(self, &ctx));
        part("mcp", || crate::mcp::frame(self, &ctx));
        part("agent", || crate::agent::frame(self, &ctx));
        part("integrations", || crate::integrations::frame(self, &ctx));
        part("clipper", || crate::clipper::frame(self, &ctx));
        part("git", || crate::git::frame(self, &ctx));
        part("opening", || crate::opening::frame(self, &ctx));
        part("file_watch", || crate::file_watch::frame(self, &ctx));
        part("switcher", || crate::switcher::frame(self, &ctx));
        crate::menu_bar::refocus(self, &ctx);
        crate::panel_keys::before_text(self);
        self.editor_area(ui, &ctx, &mut commands);
        part("inline assist", || {
            crate::agent::inline::show(self, &ctx);
        });
        crate::zen::frame(self, &ctx);
        // a panel dragged by its caption follows the pointer and docks
        // where it is dropped
        let theme = self.theme;
        self.panels.dock.frame_end(&ctx, &theme);
        crate::panel_keys::frame(self, &ctx);
        self.after_frame(&ctx, commands, bar);
        part("plugin panels", || crate::npp::frame_end(self, &ctx));
        // config.xml: Preferences and View toggles that changed
        crate::config::Config::follow_json(self, &ctx);
        crate::config::Config::autosave(self, &ctx, close_requested);
        crate::good_copies::report(self);
        // on a phone
        crate::narrow::fit(&ctx);
        // a modal dialog's window covers the main window
        if crate::os_window::end_frame(&ctx) | crate::tab_order::closed(&ctx) {
            // a dialog in the main window closed: back to the editor
            self.tab().view.focus = true;
        }
    }
}

impl App {
    /// Remakes the toolbar and tab icons when Preferences > Toolbar, the icon
    /// theme, the colours of the window or the display DPI scale changed.
    fn sync_toolbar_icons(&mut self, ctx: &egui::Context, style: crate::window_prefs::Toolbar) {
        let px = icon_pixel_size(ctx, style.set.size());
        self.extensions.store.icons_dark = self.theme.is_dark();
        let store = &self.extensions.store;
        let themed = crate::file_icons::sync(ctx, store, self.theme.bg, self.theme.text);
        let theme = store.icon_theme();
        if themed {
            self.panels.function_list.forget_icons();
        }
        if themed || style != self.toolbar_style || px != self.toolbar_icon_px {
            self.toolbar_style = style;
            self.toolbar_icon_px = px;
            self.bar.icons = all_toolbar_icons(ctx, &style, px, theme);
        }
        let tab_px = icon_pixel_size(ctx, 16);
        if tab_px != self.tab_icon_px {
            self.tab_icon_px = tab_px;
            self.tab_icons = load_tab_icons(ctx, tab_px);
        }
    }

    /// General > Dialog Font: its size, and the font of the chosen name
    /// once it is loaded.
    /// `editor_rebuild`: the editor's font was loaded or dropped.
    fn sync_dialog_font(&mut self, ctx: &egui::Context, editor_rebuild: bool) {
        let general = crate::window_prefs::General::read(
            self.dialogs.preference_page(crate::window_prefs::GENERAL),
        );
        crate::dialog::set_font_points(general.font_points);
        if general.font_name != self.dialog_font {
            self.dialog_font = general.font_name.clone();
            if general.font_name.is_empty() {
                crate::dialog::set_font_family_ready(false);
                self.dialog_face = None;
            } else {
                crate::window_prefs::system_fonts::load(general.font_name);
            }
        }
        let mut rebuild = editor_rebuild;
        if let Some((name, bytes, index)) = crate::window_prefs::system_fonts::take() {
            if name == self.dialog_font {
                let mut data = egui::FontData::from_owned(bytes);
                data.index = index;
                self.dialog_face = Some(std::sync::Arc::new(data));
                // the family exists from the next frame on
                self.dialog_font_pending = true;
                rebuild = true;
            }
        }
        // the font of the localization's script, once found
        if let Some((file, face)) = crate::native_lang::fonts::take() {
            if file.eq_ignore_ascii_case(&crate::native_lang::current_file()) {
                self.script_face = face.map(|(bytes, index)| {
                    let mut data = egui::FontData::from_owned(bytes);
                    data.index = index;
                    std::sync::Arc::new(data)
                });
                rebuild = true;
            }
        }
        // the font of UMLet diagrams, once found
        if let Some(faces) = crate::umlet::paint::fonts::take() {
            self.umlet.faces = Some(faces);
            rebuild = true;
        }
        // the handwriting of Excalidraw drawings, with the first diagram
        if self.diagram.hand && !self.diagram.hand_added {
            self.diagram.hand_added = true;
            rebuild = true;
        }
        if rebuild {
            ctx.set_fonts(self.font_definitions());
            ctx.request_repaint();
        } else if std::mem::take(&mut self.dialog_font_pending) {
            crate::dialog::set_font_family_ready(true);
        }
        crate::rendering::frame(rebuild);
        let settled = self.editor_font.settle(rebuild);
        if settled || rebuild {
            crate::proportional::fonts_changed();
        }
        if settled || !rebuild && self.editor_font.ready() != self.settings.font_style.custom {
            // drawn with from the next frame
            ctx.request_repaint();
        }
    }

    /// egui's fonts, those of the app's symbols and the localization's
    /// script font after them, and the
    /// dialog font's family (the dialog font first).
    pub(crate) fn font_definitions(&self) -> egui::FontDefinitions {
        let mut defs = egui::FontDefinitions::default();
        crate::symbol_fonts::add_to(&mut defs);
        if let Some(face) = &self.script_face {
            defs.font_data.insert("script".into(), face.clone());
            for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                defs.families
                    .entry(family)
                    .or_default()
                    .push("script".into());
            }
        }
        if let Some(face) = &self.dialog_face {
            defs.font_data.insert("dialog".into(), face.clone());
            let mut family = vec!["dialog".to_string()];
            family.extend(
                defs.families
                    .get(&egui::FontFamily::Proportional)
                    .cloned()
                    .unwrap_or_default(),
            );
            defs.families.insert(
                egui::FontFamily::Name(crate::dialog::DIALOG_FAMILY.into()),
                family,
            );
        }
        if let Some(faces) = &self.umlet.faces {
            crate::umlet::paint::add_to(&mut defs, faces);
        }
        if self.diagram.hand_added {
            crate::diagram::add_fonts(&mut defs);
        }
        self.editor_font.add_to(&mut defs);
        // the web app's fonts of Arabic, Hebrew and the Indic scripts
        crate::script_fonts::add_to(&mut defs);
        defs
    }

    /// The size of the editor's text: the theme's (Default Style) or the
    /// default, zoomed.
    pub fn editor_text_size(&self) -> f32 {
        (self.editor_font_base.unwrap_or(DEFAULT_FONT_SIZE) + self.zoom).clamp(5.0, 60.0)
    }

    /// The font size that gives the text this size on the screen, or as much
    /// larger as the system wants text, whatever the interface around it is
    /// zoomed to (crate::interface_zoom).
    pub fn editor_font_size(&self) -> f32 {
        self.editor_text_size() * self.system_text / self.interface_scale
    }

    /// View > Zoom by `steps` (0: restore).
    pub fn zoom_by(&mut self, steps: f32) {
        self.zoom = if steps == 0.0 {
            0.0
        } else {
            (self.zoom + steps).clamp(-10.0, 20.0)
        };
        self.settings.font_size = self.editor_font_size();
    }

    /// Makes the terminals' text `steps` points larger (0: as it was).
    pub fn zoom_terminals(&mut self, steps: i32) {
        let range = crate::terminal::ZOOM;
        self.terminal_zoom = if steps == 0 {
            0
        } else {
            (self.terminal_zoom + steps).clamp(*range.start(), *range.end())
        };
    }

    /// The title bar, the menu bar, the toolbar and the status bar. Returns
    /// the title bar's rectangle.
    fn window_bars(&mut self, ui: &mut Ui, commands: &mut Vec<i32>, panel: egui::Frame) -> Rect {
        // Title Bar > "Use the system's title bar": the system draws it, and
        // the palette opens from the top of the window.
        let bar = if self.native_titlebar() {
            let top = ui.max_rect();
            Rect::from_min_size(top.min, vec2(top.width(), 0.0))
        } else {
            let bar = egui::Panel::top("titlebar")
                .exact_size(crate::chrome::TITLEBAR_H)
                .frame(egui::Frame::new())
                .show_separator_line(false)
                .show(ui, |ui| ui.max_rect())
                .inner;
            let bar = Rect::from_min_size(bar.min, vec2(bar.width(), crate::chrome::TITLEBAR_H));
            self.titlebar(ui, bar);
            bar
        };
        let general = crate::window_prefs::General::read(
            self.dialogs.preference_page(crate::window_prefs::GENERAL),
        );
        crate::menu_bar::show(self, ui, bar, panel, commands);
        let toolbar = crate::window_prefs::Toolbar::read(
            self.dialogs.preference_page(crate::window_prefs::TOOLBAR),
        );
        self.sync_toolbar_icons(ui.ctx(), toolbar);
        if !toolbar.hide {
            egui::Panel::top("tool_bar")
                .frame(panel.inner_margin(egui::Margin::symmetric(0, 2)))
                .show(ui, |ui| {
                    commands.extend(crate::toolbar::show(self, ui, &toolbar));
                });
        }
        if !general.hide_status {
            egui::Panel::bottom("status_bar")
                .frame(panel.inner_margin(egui::Margin::symmetric(0, 1)))
                .show(ui, |ui| {
                    self.status_bar(ui);
                });
        }
        bar
    }

    /// The editor of the active document (docked panels, View > Folder as
    /// Workspace, Document Map..., sit beside it).
    fn editor_area(&mut self, ui: &mut Ui, ctx: &egui::Context, commands: &mut Vec<i32>) {
        // Macro recording: what the editor receives this frame.
        if self.macros.recording && !self.palette.open {
            let tab_id = self.tabs[self.active.min(self.tabs.len() - 1)].id;
            let editor_id = egui::Id::unique(("editor", tab_id));
            if ctx.memory(|m| m.has_focus(editor_id)) || crate::huge_view::has_focus(self) {
                let events = ctx.input(|i| i.events.clone());
                self.macros.record_input(&events);
            }
        }
        // Distraction Free: the editor pads the text into a column in the
        // middle (Preferences > Margins/Border/Edge > Padding)
        let tb = crate::window_prefs::TabBar::read(
            self.dialogs.preference_page(crate::window_prefs::TAB_BAR),
        );
        // with two views each draws its own horizontal tab bar
        let own_bars = !tb.hide && !tb.vertical && !self.modes.bare();
        egui::CentralPanel::default()
            .frame(egui::Frame::new())
            .show(ui, |ui| {
                let full = ui.max_rect();
                self.views.area = full;
                if !crate::views::is_split(self) {
                    self.views.panes = vec![crate::views::Pane {
                        view: crate::views::MAIN,
                        rect: full,
                        bar: Rect::NOTHING,
                    }];
                    if crate::session::is_coming(self) {
                        crate::boot::document(ui, full, &self.settings.colors);
                        return;
                    }
                    let index = self.active.min(self.tabs.len() - 1);
                    self.guarded_pane(ui, index, commands);
                    // (nothing to scroll together)
                    self.views.side_by_side.clear();
                    self.views.last_left = None;
                    for tab in &mut self.tabs {
                        tab.view.follow_line = None;
                        tab.view.scroll_to_left = None;
                    }
                    return;
                }
                // the views side by side and one above the other, with
                // splitters between them
                let (panes, splitters) = self.views.layout.place(full);
                for s in &splitters {
                    let resp = ui.interact(
                        s.rect,
                        ui.scope_id().with(("views_splitter", &s.path)),
                        Sense::DRAG,
                    );
                    if resp.hovered() || resp.dragged() {
                        ui.ctx().set_cursor_icon(if s.stacked {
                            egui::CursorIcon::ResizeVertical
                        } else {
                            egui::CursorIcon::ResizeHorizontal
                        });
                    }
                    if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.dragged()) {
                        let share = if s.stacked {
                            (p.y - s.area.top()) / s.area.height()
                        } else {
                            (p.x - s.area.left()) / s.area.width()
                        };
                        self.views.layout.set_ratio(&s.path, share);
                    }
                    ui.painter().rect_filled(s.rect, 0.0, self.theme.edge);
                }
                // the tab bars look up where a dragged tab is in the views
                // of the last frame: these are not all known yet
                let mut shown = Vec::with_capacity(panes.len());
                for (view, rect) in panes {
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                    child.set_clip_rect(rect);
                    let mut inner = rect;
                    let mut bar = Rect::NOTHING;
                    if own_bars {
                        // the view's tab bar, drawn as the single one
                        let mut bar_ui = child.new_child(egui::UiBuilder::new().max_rect(inner));
                        bar_ui.set_clip_rect(inner);
                        bar_ui.painter().rect_filled(
                            Rect::from_min_size(inner.min, vec2(inner.width(), tb.tab_height())),
                            0.0,
                            self.theme.bg,
                        );
                        let before = bar_ui.cursor().top();
                        commands.extend(self.tab_bar(&mut bar_ui, view));
                        let used = (bar_ui.min_rect().bottom() - before).max(tb.tab_height());
                        bar = Rect::from_min_size(inner.min, vec2(inner.width(), used));
                        inner.min.y += used;
                        child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
                        child.set_clip_rect(inner);
                    }
                    shown.push(crate::views::Pane { view, rect, bar });
                    let Some(mut index) = crate::views::shown_in(self, view) else {
                        continue;
                    };
                    // a click in another view gives it the focus, but not one
                    // on what lies over it: File > Save, picked from the open
                    // menu, would save the document under the menu
                    let pressed = child.input(|i| {
                        i.pointer.primary_pressed()
                            && i.pointer.interact_pos().is_some_and(|p| inner.contains(p))
                    }) && child.rect_contains_pointer(inner);
                    if pressed && index != self.active {
                        self.activate(index);
                        index = self.active;
                    }
                    self.guarded_pane(&mut child, index, commands);
                }
                self.views.panes = shown;
                for tab in &mut self.tabs {
                    // (left over where no text editor took it)
                    tab.view.follow_line = None;
                    tab.view.scroll_to_left = None;
                }
                // View > Synchronize Vertical Scrolling: the other views
                // follow by as many lines as the focused one scrolled
                let focused = self.active.min(self.tabs.len() - 1);
                let top = self.tabs[focused].view.visible_lines.0;
                if let Some((id, last)) = self.views.last_top {
                    if self.sync_scroll.0 && id == self.tabs[focused].id && last != top {
                        let v = self.tabs[focused].split.view;
                        for w in crate::views::view_ids(self) {
                            let Some(o) = crate::views::shown_in(self, w).filter(|_| w != v) else {
                                continue;
                            };
                            let t = self.tabs[o].view.visible_lines.0 as isize;
                            let to = (t + top as isize - last as isize).max(0) as usize;
                            self.tabs[o].view.follow_line = Some(to);
                            ctx.request_repaint();
                        }
                    }
                }
                self.views.last_top = Some((self.tabs[focused].id, top));
                // View > Synchronize Horizontal Scrolling: at the distance
                // they had when it was turned on
                let shown: Vec<usize> = crate::views::view_ids(self)
                    .into_iter()
                    .filter_map(|w| crate::views::shown_in(self, w))
                    .collect();
                let ids = shown.iter().map(|&i| self.tabs[i].id).collect();
                if self.views.side_by_side != ids {
                    // other documents: from where they are now
                    self.views.side_by_side = ids;
                    for &i in &shown {
                        self.tabs[i].view.sync_left = self.tabs[i].view.scroll_left;
                    }
                }
                let (id, view) = (self.tabs[focused].id, &self.tabs[focused].view);
                let (left, moved) = (view.scroll_left, view.scroll_left - view.sync_left);
                let last = self.views.last_left.replace((id, left));
                if self.sync_scroll.1 && last.is_some_and(|(i, l)| i == id && l != left) {
                    for i in shown.into_iter().filter(|&i| i != focused) {
                        let other = &mut self.tabs[i].view;
                        other.scroll_to_left = Some(other.sync_left + moved);
                        ctx.request_repaint();
                    }
                }
            });
        // a file or folder of the Explorer dropped on the editor
        crate::drag_open::over_editor(self, ctx);
    }

    /// [`App::editor_pane`]: when it fails, the other tabs still work.
    /// Finds the headings and functions of document `doc_index`, which the
    /// web app's text for screen readers has as headings. AccessKit has none
    /// in a text field, so elsewhere nobody would read them.
    fn headings(&mut self, ctx: &egui::Context, index: usize, doc_index: usize) {
        const MAX: usize = 4 << 20;
        if !(crate::platform::IS_WEB || cfg!(test)) || !crate::a11y::enabled(ctx) {
            return;
        }
        let language = crate::lsp::language_of(self, doc_index);
        let (id, doc) = (self.tabs[doc_index].id, &self.tabs[doc_index].doc);
        if doc.len_bytes() > MAX || self.pace.busy(id, doc) {
            return;
        }
        let ask = crate::syntax::Ask::Soon;
        let outline = self.syntax.outline(id, language, doc, ask);
        let found = crate::a11y_text::Found {
            revision: doc.revision(),
            language: language.name,
            outline: outline.map_or(0, |o| std::sync::Arc::as_ptr(&o) as usize),
        };
        let known = &self.tabs[index].view.headings;
        if known.as_ref().is_some_and(|h| h.found == found) {
            return;
        }
        let (symbols, all) = crate::panels::symbols_so_far(self, ctx, doc_index);
        if !all {
            return;
        }
        let headings = crate::a11y_text::Headings::of(found, &symbols);
        self.tabs[index].view.headings = Some(std::sync::Arc::new(headings));
    }

    fn guarded_pane(&mut self, ui: &mut Ui, index: usize, commands: &mut Vec<i32>) {
        let name = format!("editor of tab {}", self.tabs[index].id);
        crate::crash::area(ui, &name, |ui| self.editor_pane(ui, index, commands));
    }

    /// The editor of tab `index` (the focused one, or the tab the other
    /// view shows).
    fn editor_pane(&mut self, ui: &mut Ui, index: usize, commands: &mut Vec<i32>) {
        // View > Breadcrumbs, above the editor of each view
        if self.breadcrumbs.show && !self.modes.bare() {
            crate::breadcrumbs::bar(self, ui, index);
        }
        // a file opened from the Git Panel: which versions of it are shown
        #[cfg(not(target_arch = "wasm32"))]
        crate::git::versions::bar(self, ui, index);
        // View > Compare: the comparison in place of the editor
        if self.compares.contains_key(&self.tabs[index].id) {
            crate::compare::show(self, ui, index, commands);
            return;
        }
        self.tabs[index].view.compare = None;
        // folders compared: the two trees
        if crate::folder_compare::shows(self, index) {
            crate::folder_compare::show(self, ui, index);
            return;
        }
        if crate::help::shows(self, index) {
            crate::help::tab_ui(self, ui, index);
            return;
        }
        // a three-way merge: its columns, and the result in the editor below
        let mut below;
        let ui = if crate::merge::shows(self, index) {
            below = crate::merge::show(self, ui, index);
            &mut below
        } else {
            ui
        };
        let shown_doc = crate::views::document_index(self, index);
        // View > Log Viewer: the log's lines
        if crate::log_viewer::shows(self, shown_doc) {
            crate::log_viewer::show(self, ui, shown_doc);
            return;
        }
        // a file too large to load: read from the disk
        if crate::huge_view::shows(self, shown_doc) {
            crate::huge_view::show(self, ui, shown_doc);
            return;
        }
        // Plugins > HEX-Editor > View in HEX: the bytes
        if crate::hex_view::shows(self, shown_doc) {
            crate::hex_view::show(self, ui, shown_doc);
            return;
        }
        // a picture: the image viewer
        if crate::image_view::shows(self, shown_doc) {
            crate::image_view::show(self, ui, shown_doc);
            return;
        }
        // a .canvas file: the board
        if crate::canvas::shows(self, shown_doc) {
            crate::canvas::show(self, ui, shown_doc);
            crate::a11y_board::describe(self, ui.ctx(), shown_doc);
            return;
        }
        // a .uxf file: the UMLet diagram
        if crate::umlet::shows(self, shown_doc) {
            crate::umlet::show(self, ui, shown_doc);
            crate::a11y_board::describe(self, ui.ctx(), shown_doc);
            return;
        }
        // an Excalidraw drawing or a draw.io diagram
        if crate::diagram::shows(self, shown_doc) {
            crate::diagram::show(self, ui, shown_doc);
            crate::a11y_board::describe(self, ui.ctx(), shown_doc);
            return;
        }
        // a Markdown file that is a Kanban board: its columns
        if crate::kanban::shows(self, shown_doc) {
            crate::kanban::show(self, ui, shown_doc);
            return;
        }
        // a PDF file: the PDF viewer
        if crate::pdf_view::shows(self, shown_doc) {
            crate::pdf_view::show(self, ui, shown_doc);
            return;
        }
        // View > CSV Table View: the spreadsheet
        if crate::csv_view::shows(self, index) {
            crate::csv_view::show(self, ui, index);
            return;
        }
        self.text_editor(ui, index, commands);
    }

    /// The text of tab `index` in the editor (a side of a comparison too).
    pub(crate) fn text_editor(&mut self, ui: &mut Ui, index: usize, commands: &mut Vec<i32>) {
        let mut settings = self.settings;
        // Preferences > Editing 2 > Multi-Editing
        let p = self.dialogs.preference_page("Editing 2");
        settings.multi_editing = p.checked("IDC_CHECK_MULTISELECTION");
        settings.column_to_multi =
            settings.multi_editing && p.checked("IDC_CHECK_COLUMN2MULTIEDITING");
        // Preferences > Editing 1, Editing 2 and Margins/Border/Edge
        settings.prefs = crate::editing_prefs::read(&self.dialogs);
        settings.prefs.distraction_free = self.modes.distraction_free;
        // Preferences > Cloud & Link and Performance
        let doc_tab = crate::views::document_index(self, index);
        let large = crate::prefs::large_file(self, doc_tab);
        settings.prefs.links = crate::prefs::link_style(self, large);
        settings.prefs.no_brace_match = large.is_some_and(|l| !l.brace_match);
        let touch = self.touch;
        // View > Live Markdown Editing
        crate::live_markdown::prepare(self, index, doc_tab);
        let live = self.tabs[index].view.live_md.is_some();
        settings.word_wrap |= live && self.live_markdown.wrap;
        settings.document_font = live
            .then(|| crate::doc_font::of(self, doc_tab))
            .flatten()
            .and_then(|name| self.editor_font.document(&name));
        if live && crate::ink::bar(self, ui, index) {
            // the pens stand in for the formatting bar
        } else if live && self.live_markdown.bar && !self.modes.bare() {
            crate::md_bar::show(self, ui, index, commands);
        }
        // Plugins > DSpellCheck: the misspelt words around the screen
        {
            let doc_index = crate::views::document_index(self, index);
            let language = crate::lsp::language_of(self, doc_index);
            crate::spell::prepare(self, index, doc_index, language, large.is_some());
            crate::repl::fields::prepare(self, index, doc_index);
            crate::grammar::prepare(self, ui.ctx(), index, doc_index, language, large.is_some());
            // the errors of the tasks run
            #[cfg(not(target_arch = "wasm32"))]
            crate::build_errors::prepare(self, index, doc_index);
            // the packages a Python file imports and does not have
            #[cfg(not(target_arch = "wasm32"))]
            crate::python_packages::prepare(self, ui.ctx(), index, doc_index, large.is_some());
            // Preferences > Highlighting > Incorrect Syntax
            crate::syntax_errors::prepare(self, ui.ctx(), index, doc_index, language);
            // Preferences > Highlighting > Deceptive Characters
            let large = large.is_some();
            crate::deceptive::prepare(self, ui.ctx(), index, doc_index, language, large);
        }
        // a clone shown in the unfocused view draws its twin's document
        let doc_index = crate::views::document_index(self, index);
        let language = crate::lsp::language_of(self, doc_index);
        // Preferences > Indentation, Auto-Completion and Delimiter for the
        // document's language
        crate::lang_prefs::editor_settings(self, doc_index, language, &mut settings);
        crate::snippets::prepare(self, index, doc_index, language);
        // Preferences > Performance: no rainbow brackets in a large file
        settings.rainbow &= large.is_none();
        // Smart Highlighting (also in the other view, when asked) and
        // Highlight Matching Tags
        let focused = index == self.active;
        let active_doc = crate::views::document_index(self, self.active.min(self.tabs.len() - 1));
        // a language server's highlights of the symbol under the caret
        // stand in for Smart Highlighting's word matches
        let server_marks: Vec<(u8, usize, usize)> = if focused {
            self.tabs[index]
                .view
                .lsp
                .highlights
                .iter()
                .map(|&(a, b)| (editor::SMART_STYLE, a, b))
                .collect()
        } else {
            Vec::new()
        };
        let smart = crate::lang_prefs::smart_word(self, &self.tabs[active_doc].doc)
            .filter(|_| server_marks.is_empty())
            .filter(|w| focused || w.other_view)
            // Preferences > Performance > "Allow Smart Highlighting"
            .filter(|_| large.is_none_or(|l| l.smart_highlight));
        let mut extra_marks = smart
            .as_ref()
            .map(|w| {
                let lines = self.tabs[index].view.visible_lines;
                crate::lang_prefs::smart_marks(&self.tabs[doc_index].doc, lines, w)
            })
            .unwrap_or_default();
        // View > Minimap, Scroll Bar Marks and Sticky Scroll: not where
        // only the text is wanted
        let bare = self.modes.bare();
        settings.sticky_scroll &= !bare;
        // (nor twice, beside the Document Map)
        let map_open = self.panels.visible(crate::panels::Panel::DocumentMap);
        settings.minimap &= !bare && !touch && !(map_open && focused);
        settings.scroll_marks &= !bare;
        // Pixel Cats: in the editor one works in
        if bare || !focused {
            settings.cats.look = crate::pixel_cats::Look::Off;
        }
        // Power Mode: where one types
        settings.power.on &= focused;
        settings.fps_counter = focused && crate::frame_rate::counts(self);
        if self.modes.zen {
            crate::zen::editor_settings(&mut settings);
        }
        if self.tabs[index].view.compare.is_some() {
            crate::compare::settings(&mut settings);
        }
        let smart = smart.map(|w| {
            let text: String = w.text.iter().collect();
            crate::find::Query::plain(&text, w.match_case, w.whole_word)
        });
        crate::minimap::prepare(self, ui.ctx(), index, doc_index, smart);
        // Find and Replace: all matches highlighted
        crate::inline_find::prepare(self, index, doc_index, &mut extra_marks);
        let marked_lines = self.tabs[index].view.visible_lines;
        self.headings(ui.ctx(), index, doc_index);
        let faded = settings.prefs.faded_text;
        let faded = crate::faded_text::rule(self, ui.ctx(), index, doc_index, faded);
        self.tabs[index].view.faded = faded;
        // the context menu and the state of its commands, taken before the
        // document is borrowed for editing
        let (entries, plugin_entries) = if crate::context_menu::opening(ui.ctx()) {
            (
                crate::context_menu::editor_menu().entries(self),
                crate::nexplugins::context_menu(self),
            )
        } else {
            Default::default()
        };
        if focused {
            extra_marks.extend(crate::lang_prefs::tag_marks(
                self,
                &self.tabs[doc_index].doc,
                language,
                self.pace
                    .busy(self.tabs[doc_index].id, &self.tabs[doc_index].doc),
            ));
        }
        extra_marks.extend(server_marks);
        self.tabs[index].view.extra_marks = extra_marks;
        let syntax = &mut self.syntax;
        let udl = &mut self.udl;
        let extension_theme = self.extensions.store.theme();
        let udl_lang = language
            .name
            .strip_prefix("udl:")
            .and_then(|n| udl.get(n).cloned());
        let tab_id = self.tabs[index].id;
        let saved_sel = self.tabs[index].split.saved_sel;
        let pace = &self.pace;
        let doc_tab_id = self.tabs[doc_index].id;
        let (view, doc): (&mut ViewState, &mut nex_core::Document) = if doc_index == index {
            let tab = &mut self.tabs[index];
            (&mut tab.view, &mut tab.doc)
        } else {
            let (a, b) = if index < doc_index {
                let (l, r) = self.tabs.split_at_mut(doc_index);
                (&mut l[index], &mut r[0])
            } else {
                let (l, r) = self.tabs.split_at_mut(index);
                (&mut r[0], &mut l[doc_index])
            };
            (&mut a.view, &mut b.doc)
        };
        // the unfocused clone keeps its own selection
        let live_sel = doc.sel;
        if doc_index != index {
            let len = doc.len_chars();
            let sel = saved_sel.unwrap_or(live_sel);
            doc.sel = nex_core::Selection {
                anchor: sel.anchor.min(len),
                caret: sel.caret.min(len),
            };
        }
        view.busy = pace.busy(doc_tab_id, doc);
        view.map.cache.loaded(syntax.loaded());
        view.map.cache.late(syntax.late(tab_id));
        view.fold_wake.get_or_insert_with(|| ui.ctx().clone());
        view.fold_levels(doc, language, udl_lang.as_ref());
        view.touch = touch;
        let id = egui::Id::unique(("editor", tab_id));
        let semantic = view.lsp.semantic.clone();
        let mut highlight = |doc: &nex_core::Document,
                             first: usize,
                             last: usize,
                             shown: &crate::syntax::Shown| {
            let mut runs = match language.name.strip_prefix("udl:") {
                Some(name) => udl.lines(tab_id, name, doc, first, last),
                None => {
                    syntax.lines_soon(tab_id, language, doc, extension_theme, first, last, shown)
                }
            };
            if let Some(spans) = &semantic {
                crate::lsp::overlay_semantic(&mut runs, first, last, spans, |capture| {
                    syntax.capture_paint(language.name, capture, extension_theme)
                });
            }
            runs
        };
        // Ctrl+mouse wheel over the editor: View > Zoom In / Zoom Out
        let editor_rect = ui.available_rect_before_wrap();
        if ui.rect_contains_pointer(editor_rect) {
            let steps = wheel_turned(ui);
            self.zoom_wheel = wheel_zoom_steps(self.zoom_wheel + steps, commands);
        }
        // the formatting commands of a Markdown document shown live
        let live_keys = live.then_some(&self.shortcut_text);
        let spell = &mut self.spell;
        let mut spell_action = None;
        let mut grammar_action = None;
        let mut put_right = None;
        let read_only = view.read_only;
        editor::show(ui, doc, view, &settings, id, &mut highlight, |ui, under| {
            // over a character that is not what it looks like
            if let Some(it) = under.deceptive {
                if crate::deceptive::context_items(ui, it, read_only) {
                    put_right = Some(it.clone());
                }
            }
            // over a misspelt word: its corrections first
            if let Some(word) = under.word.filter(|_| spell.active()) {
                spell_action = crate::spell::context_items(spell, ui, word);
            }
            if let Some(issue) = under.issue {
                grammar_action = crate::grammar::context_items(ui, issue);
            }
            if let Some(keys) = live_keys {
                let key = |id| {
                    keys.get(&id)
                        .cloned()
                        .or_else(|| crate::md_format::live_key(id))
                };
                commands.extend(crate::md_format::submenus(ui, &key));
                ui.separator();
            }
            commands.extend(crate::context_menu::show(ui, &entries));
            if !plugin_entries.is_empty() {
                ui.separator();
                for (id, title, on) in &plugin_entries {
                    if ui
                        .add_enabled(*on, egui::Button::new(title.as_str()))
                        .clicked()
                    {
                        commands.push(*id);
                    }
                }
            }
        });
        commands.extend(view.map.command.take());
        if let Some(action) = spell_action {
            crate::spell::apply(spell, doc, action);
        }
        if let Some(it) = put_right {
            crate::deceptive::put_right(doc, &it);
        }
        if let Some(action) = grammar_action {
            crate::grammar::apply(&mut self.grammar, doc, action);
        }
        if doc_index != index {
            let sel = doc.sel;
            doc.sel = live_sel;
            self.tabs[index].split.saved_sel = Some(sel);
        }
        crate::repl::overlay(self, ui, index);
        crate::inline_find::drawn(self, ui.ctx(), index, marked_lines);
        crate::inline_find::overlay(self, ui, index);
        if live {
            crate::ink::overlay(self, ui, index);
            #[cfg(not(target_arch = "wasm32"))]
            crate::note_audio::overlay(self, ui, index);
            #[cfg(target_arch = "wasm32")]
            crate::web_film::overlay(self, ui, index);
        }
    }

    /// Runs the commands of the frame and shows what floats above the
    /// window.
    fn after_frame(&mut self, ctx: &egui::Context, commands: Vec<i32>, bar: Rect) {
        use crate::crash::part;
        let ctx = ctx.clone();
        for id in commands {
            use crate::resources::cmd::*;
            // picked by a person: a large document is searched meanwhile
            self.find_results.patient = matches!(
                id,
                IDM_SEARCH_FINDNEXT
                    | IDM_SEARCH_FINDPREV
                    | IDM_SEARCH_SETANDFINDNEXT
                    | IDM_SEARCH_SETANDFINDPREV
            );
            crate::panel_keys::before_command(self, id);
            self.run_command(&ctx, id);
            self.find_results.patient = false;
        }
        part("dialogs", || crate::dialogs::show(self, &ctx));
        part("editing_prefs", || crate::editing_prefs::frame(self));
        part("tool_panels", || {
            crate::tool_panels::watch_clipboard(self, &ctx)
        });
        part("autocomplete", || crate::autocomplete::frame(self));
        part("ai_complete", || crate::ai_complete::frame(self, &ctx));
        part("lang_prefs", || crate::lang_prefs::frame(self));
        part("find_ops", || crate::find_ops::frame(self, &ctx));
        part("inline_find", || crate::inline_find::frame(self));
        let mut room = 0.0;
        part("doc_sources", || {
            room = crate::doc_sources::frame(self, &ctx)
        });
        part("deceptive", || {
            room += crate::deceptive::frame(self, &ctx, room)
        });
        part("cloud", || crate::cloud::embedded::frame(self, &ctx, room));
        part("netpath", || crate::netpath::frame(self, &ctx));
        part("bundled_plugins", || {
            crate::bundled_plugins::show(self, &ctx)
        });
        part("spell", || crate::spell::frame(self, &ctx));
        part("grammar", || crate::grammar::frame(self, &ctx));
        part("breadcrumbs", || crate::breadcrumbs::frame(self));
        part("compare", || crate::compare::frame(self));
        part("folder_compare", || {
            crate::folder_compare::frame(self, &ctx)
        });
        part("merge", || crate::merge::frame(self, &ctx));
        part("image_view", || crate::image_view::frame(self));
        part("hex_view", || crate::hex_view::frame(self));
        part("huge_view", || crate::huge_view::frame(self, &ctx));
        part("log_viewer", || crate::log_viewer::frame(self, &ctx));
        part("log_viewer", || crate::log_viewer::rules_window(self, &ctx));
        part("hex_view", || crate::hex_view::windows(self, &ctx));
        part("canvas", || crate::canvas::frame(self));
        part("umlet", || crate::umlet::frame(self));
        part("diagram", || crate::diagram::frame(self, &ctx));
        part("kanban", || crate::kanban::frame(self));
        part("csv_view", || crate::csv_view::frame(self, &ctx));
        part("help", || crate::help::frame(self, &ctx));
        part("todo", || crate::todo::frame(self, &ctx));
        part("pdf_view", || crate::pdf_view::frame(self));
        part("tasks", || crate::tasks::frame(self, &ctx));
        part("test_explorer", || crate::test_explorer::frame(self, &ctx));
        part("profiler", || crate::profiler::frame(self, &ctx));
        part("repl", || crate::repl::frame(self, &ctx));
        part("database", || crate::database::frame(self, &ctx));
        part("scripts", || crate::scripts::frame(self, &ctx));
        part("http_client", || crate::http_client::frame(self, &ctx));
        part("closed_unsaved", || crate::closed_unsaved::frame(self));
        #[cfg(not(target_arch = "wasm32"))]
        part("autosave", || crate::autosave::frame(self, &ctx));
        part("snippets", || crate::snippets::frame(self, &ctx));
        part("saved_workspaces", || {
            crate::saved_workspaces::frame(self, &ctx)
        });
        part("file_finder", || crate::file_finder::frame(self, &ctx));
        part("notes", || crate::notes::frame(self, &ctx));
        #[cfg(not(target_arch = "wasm32"))]
        part("quick_note", || crate::quick_note::frame(self, &ctx));
        part("wrap_column", || crate::wrap_column::frame(self, &ctx));
        part("print_ui", || crate::print_ui::frame(self, &ctx));
        part("convert_ui", || crate::convert_ui::frame(self, &ctx));
        part("publish", || crate::publish::frame(self, &ctx));
        part("sftp", || crate::sftp::frame(self, &ctx));
        #[cfg(not(target_arch = "wasm32"))]
        part("ssh_trust", || crate::ssh_trust::frame(self, &ctx));
        part("devcontainer", || crate::devcontainer::frame(self, &ctx));
        part("trust", || crate::trust::frame(self, &ctx));
        part("fence", || crate::fence::frame(self, &ctx));
        part("restricted", || crate::restricted::frame(self, &ctx));
        #[cfg(not(target_arch = "wasm32"))]
        part("live_page", || crate::live_page::frame(self, &ctx));
        #[cfg(not(target_arch = "wasm32"))]
        part("connections", || crate::connections::frame(self, &ctx));
        #[cfg(not(target_arch = "wasm32"))]
        part("helpers", || crate::helpers::frame(self, &ctx));
        #[cfg(target_arch = "wasm32")]
        part("ext_host", || crate::ext_host::frame(self, &ctx));
        #[cfg(not(target_arch = "wasm32"))]
        part("low_memory", || crate::low_memory::frame(self, &ctx));
        part("ext_permissions", || {
            crate::ext_permissions::frame(self, &ctx)
        });
        part("leaks", || crate::leaks::frame(self, &ctx));
        part("replace_files", || crate::replace_files::frame(self, &ctx));
        part("structural", || crate::structural::frame(self, &ctx));
        part("semantic", || crate::semantic::frame(self, &ctx));
        part("collab", || crate::collab::frame(self, &ctx));
        part("formatters", || crate::formatters::frame(self, &ctx));
        part("cmdline", || crate::cmdline::frame(self, &ctx));
        part("git", || crate::git::dialogs::show(self, &ctx));
        part("wiki", || crate::wiki::frame(self, &ctx));
        crate::md_images::frame(&ctx);
        part("ink", || crate::ink::frame(self, &ctx));
        #[cfg(target_arch = "wasm32")]
        part("web_film", crate::web_film::rest);
        #[cfg(not(target_arch = "wasm32"))]
        part("note_audio", || crate::note_audio::frame(self, &ctx));
        part("live_images", || crate::live_images::frame(self, &ctx));
        part("ocr", || crate::ocr::frame(self, &ctx));
        #[cfg(not(target_arch = "wasm32"))]
        part("offline", || crate::offline::frame(self, &ctx));
        #[cfg(not(target_arch = "wasm32"))]
        part("dictation", || crate::dictation::frame(self, &ctx));
        part("encryption", || crate::encryption::show(self, &ctx));
        #[cfg(not(target_arch = "wasm32"))]
        part("master_password", || {
            crate::master_password::frame(self, &ctx)
        });
        #[cfg(not(target_arch = "wasm32"))]
        part("python_env", || crate::python_env::frame(self, &ctx));
        #[cfg(not(target_arch = "wasm32"))]
        part("python_packages", || {
            crate::python_packages::frame(self, &ctx)
        });
        #[cfg(unix)]
        part("login_path", || crate::login_path::frame(self, &ctx));
        #[cfg(not(target_arch = "wasm32"))]
        part("toolchains", || crate::toolchains::frame(self, &ctx));
        part("lsp", || crate::lsp::frame(self, &ctx));
        part("edit_ops", || crate::edit_ops::frame(self, &ctx));
        part("file_ops", || crate::file_ops::show(self, &ctx));
        part("update", || crate::update::frame(self, &ctx));
        part("cloud", || crate::cloud::poll(self, &ctx));
        part("profiles", || crate::profiles::frame(self, &ctx));
        part("cloud", || crate::cloud::show(self, &ctx));
        part("extensions", || crate::extensions::show(self, &ctx));
        part("ext_tools", || crate::ext_tools::frame(self, &ctx));
        part("nexplugins", || crate::nexplugins::frame(self, &ctx));
        part("debugger", || crate::debugger::frame(self, &ctx));
        part("navigation", || crate::navigation::frame(self, &ctx));
        self.pump_close_queue(&ctx);
        part("toolbar", || crate::toolbar::show_window(self, &ctx));
        part("crash reports", || crate::crash::show(self, &ctx));
        #[cfg(not(target_arch = "wasm32"))]
        part("safe start", || crate::safe_start::show(self, &ctx));
        part("graphics", || crate::gpu::frame(self, &ctx));
        #[cfg(not(target_arch = "wasm32"))]
        part("backup", || crate::backup::show(self, &ctx));
        #[cfg(target_os = "linux")]
        part("applications menu", || crate::app_menu::show(self, &ctx));
        part("setup", || crate::setup::show(self, &ctx));
        crate::which_key::show(self, &ctx);
        self.palette_ui(&ctx, bar);
        if !self.sync_decorations(&ctx) {
            self.window_edges(&ctx);
        }
        self.update_title(&ctx);

        // Development hook: save a screenshot after a few frames and quit.
        if let Some((path, frames)) = &mut self.screenshot {
            // NOTEPADEX_SCREENSHOT_DELAY: seconds to wait first.
            let delay = std::env::var("NOTEPADEX_SCREENSHOT_DELAY")
                .ok()
                .and_then(|s| s.parse::<f64>().ok())
                .unwrap_or(0.0);
            if ctx.input(|i| i.time) >= delay {
                *frames += 1;
            }
            ctx.request_repaint();
            if *frames == 20 {
                let path = path.clone();
                ctx.send_viewport_cmd(ViewportCommand::Screenshot(egui::ScreenshotCallback::new(
                    move |image| {
                        let _ = image::save_buffer(
                            &path,
                            image.as_raw(),
                            image.width() as u32,
                            image.height() as u32,
                            image::ColorType::Rgba8,
                        );
                        std::process::exit(0);
                    },
                )));
            }
        }
    }
}

/// Takes a shortcut's key press, as egui's `consume_shortcut` does, but a
/// key that moves the caret (arrows, Page Up/Down, Home, End) matches only
/// with exactly the shortcut's Alt and Shift: Alt+Shift+Up extends a column
/// selection, it is not Alt+Up, and Alt+Shift+Left is not Go Back
/// (Alt+Left).
pub fn consume_shortcut(i: &mut egui::InputState, s: &KeyboardShortcut) -> bool {
    let moves = matches!(
        s.logical_key,
        Key::ArrowLeft
            | Key::ArrowRight
            | Key::ArrowUp
            | Key::ArrowDown
            | Key::PageUp
            | Key::PageDown
            | Key::Home
            | Key::End
    );
    let mut taken = false;
    if !moves {
        if crate::shortcuts::mac::consume(i, s) {
            return true;
        }
        // Ctrl+Shift+1 comes as Ctrl+Shift+!
        if s.modifiers.shift {
            i.events.retain(|e| {
                let hit = crate::shortcuts::press::is_shifted(e, s);
                taken |= hit;
                !hit
            });
        }
        return taken;
    }
    i.events.retain(|e| {
        let egui::Event::Key {
            key,
            pressed: true,
            modifiers: m,
            ..
        } = e
        else {
            return true;
        };
        let hit = *key == s.logical_key
            && m.alt == s.modifiers.alt
            && m.shift == s.modifiers.shift
            && crate::shortcuts::mac::held(*m, s, false);
        taken |= hit;
        !hit
    });
    taken
}

/// The same, only with just the shortcut's modifiers: Ctrl+Shift+T is the
/// shell's when Ctrl+T is the shortcut. What it would type goes too.
pub fn consume_exactly(i: &mut egui::InputState, s: &KeyboardShortcut) -> bool {
    let (m, want) = (i.modifiers, s.modifiers);
    // (on a Mac Control is the shell's)
    let ctrl = crate::shortcuts::mac::held(m, s, true);
    let same = m.alt == want.alt && m.shift == want.shift && ctrl;
    if !same || !consume_shortcut(i, s) {
        return false;
    }
    i.events.retain(|e| !matches!(e, egui::Event::Text(_)));
    true
}

/// The editor's zoom keys pressed this frame, as View > Zoom commands.
pub(crate) fn editor_zoom_keys(ctx: &egui::Context) -> Vec<i32> {
    use crate::resources::cmd::{IDM_VIEW_ZOOMIN, IDM_VIEW_ZOOMOUT, IDM_VIEW_ZOOMRESTORE};
    let keys = [
        (Key::Plus, IDM_VIEW_ZOOMIN),
        (Key::Equals, IDM_VIEW_ZOOMIN),
        (Key::Minus, IDM_VIEW_ZOOMOUT),
        (Key::Slash, IDM_VIEW_ZOOMRESTORE),
    ];
    let mut out = Vec::new();
    ctx.input_mut(|i| {
        for (key, id) in keys {
            while i.consume_key(Modifiers::COMMAND, key) {
                out.push(id);
            }
        }
    });
    out
}

/// How far Ctrl+mouse wheel (Cmd on a Mac) turned in this frame, in lines.
/// [`crate::scrolling::Faster`] has taken Control off a Mac's.
pub(crate) fn wheel_turned(ui: &Ui) -> f32 {
    let line = ui.ctx().options(|o| o.input_options.line_scroll_speed);
    let notch = crate::motion::points_per_notch(line);
    ui.input(|i| {
        let mut turned = 0.0;
        for e in &i.events {
            if let egui::Event::MouseWheel {
                unit,
                delta,
                modifiers,
                ..
            } = e
            {
                if modifiers.command || modifiers.ctrl {
                    turned += match unit {
                        egui::MouseWheelUnit::Point => delta.y / notch,
                        // a notch is a line (a fine wheel turns
                        // part of one)
                        egui::MouseWheelUnit::Line => delta.y,
                        egui::MouseWheelUnit::Page => delta.y.signum(),
                    };
                }
            }
        }
        turned
    })
}

/// Turns whole steps of Ctrl+wheel (up is positive) into View > Zoom In /
/// Zoom Out; returns the part of a step left over.
pub(crate) fn wheel_zoom_steps(mut turned: f32, commands: &mut Vec<i32>) -> f32 {
    use crate::resources::cmd::{IDM_VIEW_ZOOMIN, IDM_VIEW_ZOOMOUT};
    // a notch that came in pieces adds up to a little less than one
    const WHOLE: f32 = 0.999;
    while turned >= WHOLE {
        commands.push(IDM_VIEW_ZOOMIN);
        turned -= 1.0;
    }
    while turned <= -WHOLE {
        commands.push(IDM_VIEW_ZOOMOUT);
        turned += 1.0;
    }
    turned
}

#[cfg(test)]
mod zoom_tests {
    use super::*;
    use crate::resources::cmd::{IDM_VIEW_ZOOMIN, IDM_VIEW_ZOOMOUT};

    #[test]
    fn wheel_steps_whole_notches_and_keeps_the_rest() {
        let mut c = Vec::new();
        let left = wheel_zoom_steps(2.5, &mut c);
        assert_eq!(c, vec![IDM_VIEW_ZOOMIN, IDM_VIEW_ZOOMIN]);
        assert!((left - 0.5).abs() < 1e-6);
        let mut c = Vec::new();
        let left = wheel_zoom_steps(-1.0, &mut c);
        assert_eq!(c, vec![IDM_VIEW_ZOOMOUT]);
        assert_eq!(left, 0.0);
        let mut c = Vec::new();
        assert_eq!(wheel_zoom_steps(0.3, &mut c), 0.3);
        assert!(c.is_empty());
        // six pieces of a notch
        let left = wheel_zoom_steps((0..6).map(|_| 40.0 / 6.0 / 40.0).sum::<f32>(), &mut c);
        assert_eq!(c, vec![IDM_VIEW_ZOOMIN]);
        assert!(left.abs() < 1e-3);
    }
}

#[cfg(test)]
mod shortcut_tests {
    use super::*;

    /// Whether `shortcut` takes a press of `key` with `modifiers`.
    fn takes(shortcut: KeyboardShortcut, key: Key, modifiers: Modifiers) -> bool {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            ..Default::default()
        };
        let mut taken = false;
        let mut out = ctx.run_ui(input, |ui| {
            taken = ui.ctx().input_mut(|i| consume_shortcut(i, &shortcut));
        });
        out.textures_delta.clear();
        taken
    }

    #[test]
    fn caret_keys_need_exactly_alt_and_shift() {
        let back = KeyboardShortcut::new(Modifiers::ALT, Key::ArrowLeft);
        assert!(takes(back, Key::ArrowLeft, Modifiers::ALT));
        // Alt+Shift+Left extends a column selection
        assert!(!takes(
            back,
            Key::ArrowLeft,
            Modifiers::ALT | Modifiers::SHIFT
        ));
        assert!(!takes(
            back,
            Key::ArrowLeft,
            Modifiers::CTRL | Modifiers::ALT
        ));
        // other keys match as egui matches them
        let save = KeyboardShortcut::new(Modifiers::CTRL, Key::S);
        assert!(takes(save, Key::S, Modifiers::CTRL));
    }
}
