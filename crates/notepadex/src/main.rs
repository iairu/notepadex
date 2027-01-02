//! NotepadEX: Notepad++ recreated in Rust.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod a11y;
mod a11y_board;
mod a11y_items;
mod a11y_text;
#[cfg(any(test, target_arch = "wasm32"))]
mod a11y_web;
// Zed's agent panel and inline assistant. (Programs, which external agents
// and MCP servers are, do not run in the web app.)
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
mod agent;
mod ai_complete;
mod apart;
mod api_list;
mod app;
#[cfg(target_os = "linux")]
mod app_menu;
mod appimage;
mod autocomplete;
#[cfg(not(target_arch = "wasm32"))]
mod autosave;
mod autoscroll;
#[cfg(not(target_arch = "wasm32"))]
mod away;
mod backdrop;
#[cfg(not(target_arch = "wasm32"))]
mod backup;
// Measures the program (bench/run.py): the desktop app.
#[cfg(not(target_arch = "wasm32"))]
mod bench;
mod bidi;
mod boost_regex;
mod boot;
mod brackets;
mod breadcrumbs;
#[cfg(not(target_arch = "wasm32"))]
mod build_errors;
mod bundled_plugins;
mod canvas;
mod chrome;
mod clipper;
mod closed_unsaved;
mod cloud;
mod cmdline;
mod collab;
mod command_line_tools;
mod commands;
mod compare;
mod conceal;
mod config;
mod context_menu;
mod contrast;
mod convert_ui;
mod crash;
mod crop;
mod csv_view;
#[cfg(test)]
mod damaged;
mod data_view;
mod database;
mod debugger;
mod deceptive;
mod devcontainer;
mod diagram;
mod dialog;
mod dialog_ops;
mod dialogs;
#[cfg(not(target_arch = "wasm32"))]
mod dictation;
mod doc_font;
mod doc_sources;
mod dock;
mod drag_open;
#[cfg(not(target_arch = "wasm32"))]
mod drivers;
mod drives;
mod edit_ops;
mod editing_prefs;
mod editor;
mod editor_font;
mod editorconfig;
mod encryption;
mod explorer;
#[cfg_attr(target_arch = "wasm32", path = "ext_host_web.rs")]
mod ext_host;
#[cfg_attr(target_arch = "wasm32", path = "ext_labels_web.rs")]
mod ext_labels;
mod ext_permissions;
mod ext_review;
mod ext_tools;
mod extensions;
mod faded_text;
mod field_keys;
mod file_finder;
mod file_icons;
mod file_ops;
mod file_prefs;
mod file_search;
#[cfg(any(windows, test))]
mod file_type_icons;
mod file_watch;
mod find;
mod icon_palette;
mod undo_history;
// its options by name are for scripts, which the web app has not
#[cfg(not(target_arch = "wasm32"))]
mod connections;
#[cfg(not(target_arch = "wasm32"))]
mod disk_watch;
mod fence;
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
mod find_macro;
mod find_ops;
mod fold;
mod fold_lang;
mod fold_margin;
mod fold_scan;
mod folder_compare;
mod folder_ops;
mod folder_watch;
mod quick_find;
#[cfg(not(target_arch = "wasm32"))]
mod quick_note;
#[cfg(not(target_arch = "wasm32"))]
mod raster;
// The browser has no installed fonts to build features into.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
mod font_features;
mod font_picker;
mod font_prefs;
mod font_preview;
mod foreign;
mod formatters;
#[cfg(not(target_arch = "wasm32"))]
mod found_fonts;
mod frame_rate;
mod freeze;
mod front_matter;
mod function_list;
mod git;
mod good_copies;
mod gpu;
mod grammar;
#[cfg(not(target_arch = "wasm32"))]
mod graphics;
mod hash;
mod helix;
mod help;
#[cfg(not(target_arch = "wasm32"))]
mod helpers;
mod hex_view;
mod hierarchy;
mod hits;
mod http_client;
mod http_net;
mod http_panel;
mod http_script;
mod huge_view;
mod image_view;
mod ink;
mod inline_find;
mod installed_fonts;
#[cfg(windows)]
mod installer_guard;
mod integrations;
mod interface_zoom;
#[cfg(unix)]
mod interrupt;
mod kanban;
mod keymap;
mod lang_prefs;
mod later;
mod leaks;
#[cfg(not(target_arch = "wasm32"))]
mod leaving;
mod line_notes;
mod links;
mod live_blocks;
mod live_images;
mod live_markdown;
// a browser page cannot listen for others
#[cfg(not(target_arch = "wasm32"))]
mod live_page;
mod log_viewer;
#[cfg(unix)]
mod login_path;
mod long_line;
mod lossy_save;
#[cfg(not(target_arch = "wasm32"))]
mod low_memory;
mod lsp;
mod lsp_features;
mod lsp_ui;
mod mac_window;
mod macros;
mod markdown;
#[cfg(not(target_arch = "wasm32"))]
mod master_password;
mod mcp;
mod md_bar;
mod md_format;
mod md_images;
mod md_math;
mod md_mermaid;
mod md_rich;
mod md_table;
mod menu_bar;
mod menu_letters;
mod menu_state;
mod merge;
#[cfg(not(target_arch = "wasm32"))]
mod mermaid_apart;
mod minimap;
mod monitor;
mod motion;
mod multibuffer;
mod multiwindow;
mod narrow;
mod native_for;
mod native_lang;
mod navigation;
mod netpath;
mod nexplugins;
#[cfg(not(target_arch = "wasm32"))]
mod note_audio;
mod note_links;
mod note_meta;
mod note_props;
mod note_query;
mod notes;
mod notes_graph;
mod notices;
mod npp;
mod ocr;
#[cfg(not(target_arch = "wasm32"))]
mod offline;
mod opening;
mod os_window;
#[cfg(not(target_arch = "wasm32"))]
mod outside;
mod overwrite;
mod pace;
mod palette;
mod palette_live;
mod palette_rank;
mod panel_keys;
mod panels;
mod passwords;
mod pdf_view;
mod pixel_cats;
mod platform;
mod plugins_admin;
#[cfg(not(target_arch = "wasm32"))]
mod portable;
mod power_mode;
mod prefs;
mod prefs_styles;
mod prefs_window;
mod print;
mod print_flow;
mod print_pdf;
mod print_setup;
mod print_source;
mod print_ui;
#[cfg(windows)]
mod print_win;
mod profiler;
mod profiles;
mod proportional;
mod proposal;
mod publish;
#[cfg(not(target_arch = "wasm32"))]
mod python_env;
#[cfg(not(target_arch = "wasm32"))]
mod python_packages;
mod redraw;
#[cfg(not(target_arch = "wasm32"))]
mod relaunch;
mod remote;
mod rendering;
#[cfg(not(target_arch = "wasm32"))]
mod repaint;
mod repl;
mod replace_files;
mod resources;
mod restricted;
mod roles;
#[cfg(not(target_arch = "wasm32"))]
mod safe_start;
mod save_box;
mod save_name;
mod saved_workspaces;
mod saving;
mod script_fonts;
mod scripts;
mod scroll_bar;
mod scroll_menu;
mod scrolling;
#[cfg(not(target_arch = "wasm32"))]
mod search_index;
mod search_ops;
mod semantic;
mod session;
mod settings_json;
mod setup;
mod sftp;
#[cfg(not(target_arch = "wasm32"))]
mod shared;
#[cfg(any(windows, test))]
#[cfg_attr(not(windows), allow(dead_code))]
mod sharpness;
#[cfg(windows)]
mod shell_menu;
mod shells;
mod shortcuts;
mod shown_as;
#[cfg(not(target_arch = "wasm32"))]
mod sleep;
mod snippets;
mod spell;
#[cfg(not(target_arch = "wasm32"))]
mod ssh_trust;
mod startup;
mod status_popup;
mod sticky;
mod structural;
mod styler;
mod switcher;
mod symbol_fonts;
mod syntax;
mod syntax_behind;
mod syntax_errors;
#[cfg(not(target_arch = "wasm32"))]
mod syntax_sections;
mod syntax_window;
mod system_prefs;
mod tab_order;
mod tab_overflow;
mod tables;
mod tasks;
mod terminal;
mod test_explorer;
mod textops;
mod textures;
mod theme;
mod tint;
mod todo;
mod tool_panels;
mod toolbar;
#[cfg(not(target_arch = "wasm32"))]
mod toolchains;
mod tray;
mod trust;
mod typing;
mod udl;
#[cfg(test)]
mod uitest;
mod umlet;
#[cfg_attr(target_arch = "wasm32", path = "undo_log/web.rs")]
mod undo_log;
mod update;
#[cfg(not(target_arch = "wasm32"))]
mod vault;
mod view_ops;
mod views;
mod vim;
#[cfg(target_arch = "wasm32")]
mod web_film;
mod which_key;
mod wiki;
#[cfg(not(target_arch = "wasm32"))]
mod window_place;
mod window_prefs;
// (in the web app, which has no other thread, only `Making`)
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
#[cfg(not(target_arch = "wasm32"))]
mod wiping;
mod workers;
mod workspace_panels;
mod wrap;
mod wrap_bar;
mod wrap_column;
mod zed_servers;
mod zed_theme;
mod zen;

/// glibc puts the small pieces of memory that are freed aside, and joins all
/// of them the next time something large is freed. After the syntax trees of
/// a few long documents that takes 30 to 50 ms, on whatever thread it hits.
/// Without that they are joined one by one, and less memory is held.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn small_pieces_are_freed_at_once() {
    // SAFETY: only sets a number of the allocator
    unsafe { libc::mallopt(libc::M_MXFAST, 0) };
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    foreign::begin();
    // the process that reads pictures, PDFs and Office files: shut in before anything else
    if let Some(code) = apart::run_if_asked() {
        std::process::exit(code);
    }
    // the process that reads SQLite files: shut in as well
    if let Some(code) = nex_db::run_if_asked() {
        std::process::exit(code);
    }
    // the process that decodes a video: shut in as well, on Windows
    if let Some(code) = nex_video::run_if_asked() {
        std::process::exit(code);
    }
    #[cfg(target_os = "linux")]
    appimage::start();
    // a folder for the settings beside the program, for it and for every
    // process it starts
    portable::begin();
    // the process that holds a terminal: it outlives this NotepadEX (on
    // Windows that is a program of its own)
    if let Some(code) = nex_terminal::host::run_if_asked() {
        std::process::exit(code);
    }
    // the process that does for all windows what each would do again
    if let Some(code) = shared::run_if_asked() {
        std::process::exit(code);
    }
    // a Notepad++ plugin in a process of its own
    #[cfg(windows)]
    npp::apart::run_if_asked();
    // the process that lays out Mermaid diagrams
    if let Some(code) = mermaid_apart::run_if_asked() {
        std::process::exit(code);
    }
    // `--mcp-stdio`: the MCP server for Claude Desktop and other clients
    // that talk over standard input and output (see mcp/bridge.rs)
    if std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == "--mcp-stdio")
    {
        std::process::exit(mcp::bridge::run());
    }
    // `-action=convert`: UMLet diagrams to other formats, as UMLet does
    if let Some(code) = umlet::cli::run(&std::env::args_os().skip(1).collect::<Vec<_>>()) {
        std::process::exit(code);
    }
    // the installer's tick for the notepadex and nex commands
    if let Some(code) = command_line_tools::run(&std::env::args_os().skip(1).collect::<Vec<_>>()) {
        std::process::exit(code);
    }
    // NotepadEX started by ssh as its SSH_ASKPASS (File > Open from Server)
    if let Some(code) = sftp::askpass() {
        std::process::exit(code);
    }
    // the process that tests a graphics card (Preferences > Graphics)
    if let Some(code) = gpu::probe::run_if_asked() {
        std::process::exit(code);
    }
    // started by the NotepadEX that was quit, to update it
    if let Some(code) = update::helper() {
        std::process::exit(code);
    }
    // the process that waits for a crash of another NotepadEX
    if let Some(code) = relaunch::run_if_asked() {
        std::process::exit(code);
    }
    // a terminal that waits for NotepadEX is free as soon as Ctrl+C is pressed
    #[cfg(target_os = "linux")]
    interrupt::in_front();
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    small_pieces_are_freed_at_once();
    // started by an installer, whose protection keeps programs from being
    // found: Explorer starts it once more
    #[cfg(windows)]
    if installer_guard::left() {
        return Ok(());
    }
    startup::begin();
    #[cfg(target_os = "macos")]
    mac_window::no_question_after_a_crash();
    relaunch::begin();
    // on Windows this program also starts the limited ones (File > Program
    // Access)
    nex_fence::run_if_asked();
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    // a window opened for a tab dragged out of another one
    let window = multiwindow::Launch::take_from(&mut args.clone());
    let mut launch = platform::Launch::parse(args.clone());
    // -settingsDir="dir": every settings file of this run lives there
    if let Some(dir) = &launch.cmdline.settings_dir {
        // (.NET plugins cannot read a \\?\C:\x)
        let dir = nex_core::fs::plain(nex_session::instance::absolute(dir));
        // (on a drive that does not answer: this computer's settings)
        if prefs::answers_at_start(&dir, |d| {
            let _ = std::fs::create_dir_all(d);
            true
        }) {
            std::env::set_var("NOTEPADEX_CONFIG_DIR", dir);
        }
    }
    crash::install();
    vault::install();
    // NotepadEX runs once: a second launch hands its files to the first,
    // which adds them to its session.
    if launch.hand_over() {
        startup::mark("handed over to the running NotepadEX");
        return Ok(());
    }
    startup::mark("no running NotepadEX to hand over to");
    // one whose window has just gone stores its session first
    leaving::wait_until_stored();
    startup::mark("nobody stores a session");
    // a backup to restore (Settings > Restore a Backup...): before anything
    // reads what it replaces
    backup::restore::at_start();
    // it failed with a graphics card that was chosen: that one is given up
    if gpu::choice::take_failed() {
        safe_start::forgive();
    }
    // the last start failed: how to start this time
    if safe_start::begin(&mut launch) {
        return Ok(());
    }
    // from here on a crash starts NotepadEX again
    relaunch::start(&launch, &args);
    // which settings profile: before anything reads a settings file
    profiles::startup(launch.cmdline.profile.as_deref());
    #[cfg(unix)]
    login_path::start();
    fence::start();
    shared::start();
    #[cfg(windows)]
    shell_menu::ensure_registered();
    // The Notepad++ resources (menus, dialogs, strings) are parsed while
    // the window and its GL context are made.
    std::thread::spawn(|| {
        resources::npp();
    });

    system_prefs::start();
    let stored = config::read();
    foreign::hooks(&stored);
    // Preferences > MISC. > rendering mode
    rendering::startup(&stored);
    // the driver may be what ended the last start
    let wanted_graphics = (launch.cmdline.graphics.clone())
        .or_else(|| safe_start::on().then(|| safe_graphics().to_owned()));
    // Preferences > Graphics
    if wanted_graphics.is_none() && !safe_start::scripted() {
        let asks = !launch.system_tray && !launch.cmdline.quick_print;
        gpu::choice::startup(rendering::wants_directx(), asks);
    }
    // after the choice: a card that was chosen is not left asleep
    drivers::choose();
    // before anything reads what it protects
    if !master_password::at_start(&mut launch, &stored, wanted_graphics.as_deref()) {
        safe_start::over();
        return Ok(());
    }
    // Preferences > MISC. > Disable all animations
    motion::startup(&stored);
    // where the last window was, unless it is told where to go
    let keeps_place = !launch.cmdline.quick_print && !safe_start::scripted();
    let told = window.pos.or(launch.cmdline.window_pos());
    let last = window_place::read().filter(|_| keeps_place);
    let last_window = last
        .filter(|_| told.is_none())
        .and_then(window_place::Place::last_window);
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("NotepadEX")
        .with_app_id("notepadex")
        // NotepadEX draws its own title bar (see chrome.rs), unless
        // Preferences > Title Bar > "Use the system's title bar".
        // On macOS the system has a part in it either way (mac_window.rs).
        .with_decorations(mac_window::ON || window_prefs::stored_native_titlebar(&stored))
        .with_resizable(true)
        .with_inner_size(last.map_or(window_place::FIRST, |l| l.size))
        .with_min_inner_size([320.0, 200.0]);
    if mac_window::ON && !window_prefs::stored_native_titlebar(&stored) {
        viewport = viewport
            .with_fullsize_content_view(true)
            .with_title_shown(false)
            .with_titlebar_shown(false);
    }
    // -x and -y place the window, as a dragged-out tab's window is placed
    if let Some([x, y]) = told {
        viewport = viewport.with_position([x, y]);
    }
    // The window icon (title bar, taskbar, Alt+Tab, the X11 dock). macOS
    // masks nothing: its dock shows the sheet on the Void tile, as every
    // other app there has a tile.
    #[cfg(target_os = "macos")]
    let icon = image::load_from_memory(include_bytes!("../../../docs/brand/png/app-icon-1024.png"))
        .ok()
        .map(|i| {
            i.resize_exact(512, 512, image::imageops::FilterType::Lanczos3)
                .to_rgba8()
        });
    #[cfg(not(target_os = "macos"))]
    let icon = app::load_icon(include_bytes!("../../../docs/brand/logo/notepadex.ico"), 64);
    if let Some(icon) = icon {
        viewport = viewport.with_icon(std::sync::Arc::new(egui::IconData {
            width: icon.width(),
            height: icon.height(),
            rgba: icon.into_raw(),
        }));
    }
    // nobody waits for a window that goes to the tray, and scripts count its
    // frames
    let at_once = launch.system_tray || launch.cmdline.quick_print || safe_start::scripted();
    #[cfg(windows)]
    let early_window = (!at_once).then(|| boot::early(stored.clone()));
    #[cfg(not(windows))]
    let early_window = None;
    let options = eframe::NativeOptions {
        viewport,
        early_window,
        last_window,
        dithering: repaint::DITHERING,
        // found_fonts does it, without the window waiting for them
        system_font_fallback: false,
        ..Default::default()
    };
    startup::mark("window icon");
    let result = graphics::run(
        options,
        wanted_graphics.as_deref(),
        Box::new(move |cc| {
            startup::mark("window and graphics created");
            #[cfg(unix)]
            interrupt::watch(&cc.egui_ctx);
            found_fonts::install(&cc.egui_ctx);
            let repaint = repaint::prepare(cc);
            let make = move |ctx: &egui::Context| {
                let mut app = app::App::new(ctx, launch);
                // last: it takes the frame as the other plugins leave it
                if let Some(repaint) = repaint {
                    ctx.add_plugin(repaint);
                }
                if let Some(tab) = window
                    .tab_file
                    .as_deref()
                    .and_then(multiwindow::read_tab_file)
                {
                    multiwindow::receive_tab(&mut app, tab, None);
                }
                app.windows.place = window.pos_px;
                if keeps_place {
                    app.window_place = window_place::State::keep(last);
                }
                let mut app = Box::new(app);
                // Notepad++ plugins send messages between frames too
                npp::register(&mut app);
                app
            };
            Ok(Box::new(boot::Boot::new(
                &cc.egui_ctx,
                stored,
                at_once,
                make,
            )))
        }),
    );
    freeze::over();
    later::finish(later::AT_THE_END);
    if result.is_ok() {
        safe_start::over();
        gpu::choice::over();
    }
    // `--wait --merge`: git asks whether the merge was completed
    let code = merge::exit_code();
    if result.is_ok() && code != 0 {
        std::process::exit(code);
    }
    result
}

/// What a safe start draws with: not what the last start did.
#[cfg(not(target_arch = "wasm32"))]
fn safe_graphics() -> &'static str {
    if rendering::wants_directx() {
        "software"
    } else {
        "directx"
    }
}

/// The web app: runs in the canvas with the id `notepadex` of the page that
/// loads it (see `website/static/app/index.html`).
#[cfg(target_arch = "wasm32")]
fn main() {
    use wasm_bindgen::JsCast as _;

    platform::parts::start();
    // a copy of the program that works for the page (platform::web_work)
    if web_sys::window().is_none() {
        platform::web_work::serve();
        return;
    }
    // ANSI files are read in the code page of the browser's language
    if let Some(lang) = web_sys::window().and_then(|w| w.navigator().language()) {
        nex_core::set_system_locale(&lang);
    }
    wasm_bindgen_futures::spawn_local(async {
        let canvas = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.get_element_by_id("notepadex"))
            .and_then(|e| e.dyn_into::<web_sys::HtmlCanvasElement>().ok())
            .expect("the page has no <canvas id=\"notepadex\">");
        platform::web_settings::load().await;
        profiles::startup(None);
        // the documents of the last visit
        platform::web_store::load().await;
        platform::web_extensions::load().await;
        let runner = eframe::WebRunner::new();
        let result = runner
            .start(
                canvas,
                eframe::WebOptions::default(),
                Box::new(|cc| Ok(Box::new(app::App::new(&cc.egui_ctx, Default::default())))),
            )
            .await;
        platform::started(runner);
        // The page shows a loading note until the app is up, and the error
        // when it could not start.
        let event = match &result {
            Ok(()) => "notepadex-ready",
            Err(_) => "notepadex-failed",
        };
        if let Some(window) = web_sys::window() {
            if let Ok(event) = web_sys::Event::new(event) {
                let _ = window.dispatch_event(&event);
            }
        }
    });
}
