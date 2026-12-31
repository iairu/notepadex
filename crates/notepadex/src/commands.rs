//! Menu command dispatch (the counterpart of Notepad++'s `NppCommands.cpp`).

use crate::app::{App, CMD_ACTIVATE_TAB};
use crate::dialogs;
use crate::editor;
use crate::resources::cmd::*;
use nex_core::{Document, Encoding, Eol};

/// Edit > Column Mode... (the text of Notepad++'s message box).
const COLUMN_MODE_TIP: &str = "There are 3 ways to switch to column-select mode:

1. (Keyboard and Mouse)  Hold Alt while left-click dragging

2. (Keyboard only)  Hold Alt+Shift while using arrow keys

3. (Keyboard or Mouse)
      Put caret at desired start of column block position, then
       execute \"Begin/End Select in Column Mode\" command;
      Move caret to desired end of column block position, then
       execute \"Begin/End Select in Column Mode\" command again";

/// Char range covering whole lines touched by the selection.
fn selected_lines(doc: &Document) -> (usize, usize) {
    let first = doc.line_of(doc.sel.start());
    let mut last = doc.line_of(doc.sel.end());
    if last > first && doc.sel.end() == doc.line_start(last) {
        last -= 1;
    }
    (first, last)
}

fn duplicate_line(doc: &mut Document) {
    let line = doc.line_of(doc.sel.caret);
    let caret = doc.sel.caret;
    let text = doc.line_text(line);
    let end = doc.line_end(line);
    let insert = format!("{}{}", doc.eol.as_str(), text);
    doc.replace_range(end, end, &insert);
    doc.set_caret(caret, false);
}

fn move_lines(doc: &mut Document, down: bool) {
    let (first, last) = selected_lines(doc);
    let count = doc.len_lines();
    if (!down && first == 0) || (down && last + 1 >= count) {
        return;
    }
    let sel = doc.sel;
    let eol = doc.eol.as_str().to_string();
    let block: Vec<String> = (first..=last).map(|l| doc.line_text(l)).collect();
    doc.begin_undo_group();
    if down {
        let other = doc.line_text(last + 1);
        let (a, b) = (doc.line_start(first), doc.line_end(last + 1));
        let text = format!("{other}{eol}{}", block.join(&eol));
        doc.replace_range(a, b, &text);
        let shift = other.chars().count() + eol.chars().count();
        doc.select(sel.anchor + shift, sel.caret + shift);
    } else {
        let other = doc.line_text(first - 1);
        let (a, b) = (doc.line_start(first - 1), doc.line_end(last));
        let text = format!("{}{eol}{other}", block.join(&eol));
        doc.replace_range(a, b, &text);
        let delta = other.chars().count() + (doc.line_start(first) - doc.line_end(first - 1));
        doc.select(
            sel.anchor.saturating_sub(delta),
            sel.caret.saturating_sub(delta),
        );
    }
    doc.end_undo_group();
}

/// Deletes the bookmarked lines (`marked`) or all the others.
fn delete_lines(doc: &mut Document, marked: bool) {
    let lines: Vec<usize> = (0..doc.len_lines())
        .filter(|l| doc.has_bookmark(*l) == marked)
        .collect();
    doc.begin_undo_group();
    for &line in lines.iter().rev() {
        let start = doc.line_start(line);
        let end = if line + 1 < doc.len_lines() {
            doc.line_start(line + 1)
        } else {
            doc.len_chars()
        };
        // the last line has no line ending of its own: take the one before
        let start = if end == doc.len_chars() && line > 0 && end == doc.line_end(line) {
            doc.line_end(line - 1)
        } else {
            start
        };
        if marked {
            doc.toggle_bookmark(line);
        }
        doc.replace_range(start, end, "");
    }
    doc.end_undo_group();
}

#[cfg(test)]
fn trim_trailing(doc: &mut Document) {
    doc.begin_undo_group();
    for line in 0..doc.len_lines() {
        let text = doc.line_text(line);
        let keep = text.trim_end_matches([' ', '\t']).chars().count();
        let start = doc.line_start(line);
        doc.replace_range(start + keep, start + text.chars().count(), "");
    }
    doc.end_undo_group();
}

fn join_lines(doc: &mut Document) {
    let (first, last) = selected_lines(doc);
    if first == last {
        return;
    }
    let joined: Vec<String> = (first..=last).map(|l| doc.line_text(l)).collect();
    let (a, b) = (doc.line_start(first), doc.line_end(last));
    let text = joined.join(" ");
    doc.replace_range(a, b, &text);
    doc.select(a, a + text.chars().count());
}

/// Days since 1970-01-01 to (year, month, day).
pub(crate) fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// "16:24 10/26/1985" becomes "10/26/1985 16:24": the date first.
pub fn reverse_date_time(text: &str) -> String {
    match text.split_once(' ') {
        Some((time, date)) => format!("{date} {time}"),
        None => text.to_string(),
    }
}

/// Edit > Insert > Date Time (short / long): the local date and time, as
/// Notepad++ takes it from `GetLocalTime`.
pub fn date_time(long: bool) -> String {
    let secs = crate::platform::clock_secs();
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let (hh, mm) = (rem / 3600, rem % 3600 / 60);
    if long {
        const DAYS: [&str; 7] = [
            "Thursday",
            "Friday",
            "Saturday",
            "Sunday",
            "Monday",
            "Tuesday",
            "Wednesday",
        ];
        const MONTHS: [&str; 12] = [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ];
        format!(
            "{hh:02}:{mm:02} {}, {} {d}, {y}",
            DAYS[days.rem_euclid(7) as usize],
            MONTHS[m as usize - 1]
        )
    } else {
        format!("{hh:02}:{mm:02} {m}/{d}/{y}")
    }
}

impl App {
    /// Runs a command. One that panics is cut short, and the program goes
    /// on ([`crate::crash`]).
    pub fn run_command(&mut self, ctx: &egui::Context, id: i32) {
        crate::crash::command(id);
        if crate::npp::intercept(self, id) {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        let _patiently = crate::drives::patiently();
        crate::crash::part("command", || self.run_command_unguarded(ctx, id));
    }

    /// A read-only document stays as it was: a command that would change it
    /// is undone and reported.
    fn run_command_unguarded(&mut self, ctx: &egui::Context, id: i32) {
        #[cfg(test)]
        crate::uitest::ran(id);
        if id == crate::crash::CMD_REPORTS {
            crate::crash::open_window(self);
            return;
        }
        crate::ink::before_command(self, ctx, id);
        if !crate::saving::before_command(self, id) {
            return;
        }
        if id == crate::toolbar::CMD_CUSTOMIZE {
            self.bar.window.open = true;
            return;
        }
        if crate::snippets::handles(id) {
            crate::snippets::run(self, id);
            return;
        }
        // Undo, Copy, Save... on the other side of a comparison
        if crate::compare::run_beside(self, ctx, id) {
            return;
        }
        // Copy, Paste... in the CSV table
        if crate::csv_view::command(self, ctx, id) {
            return;
        }
        // Find, Go To, Undo... in a file too large to load, and the
        // commands that need its whole text
        let asked = id;
        let id = crate::huge_view::translate(self, id).unwrap_or(id);
        if crate::extensions::handles(id) {
            crate::extensions::run(self, ctx, id);
            return;
        }
        if crate::profiles::handles(id) {
            crate::profiles::run(self, ctx, id);
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if crate::backup::handles(id) {
            crate::backup::run(self, ctx, id);
            return;
        }
        #[cfg(target_os = "linux")]
        if crate::app_menu::handles(id) {
            crate::app_menu::open(self);
            return;
        }
        if crate::nexplugins::handles(id) {
            crate::nexplugins::run(self, ctx, id);
            return;
        }
        if crate::npp::handles(id) {
            crate::npp::run(self, ctx, id);
            return;
        }
        if crate::git::handles(id) {
            crate::git::run(self, ctx, id);
            return;
        }
        if crate::terminal::handles(id) {
            crate::terminal::run(self, ctx, id);
            return;
        }
        if crate::ai_complete::handles(id) {
            crate::ai_complete::run(self, ctx, id);
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if crate::dictation::handles(id) {
            crate::dictation::run(self, ctx, id);
            return;
        }
        if crate::agent::handles(id) {
            crate::agent::run(self, ctx, id);
            return;
        }
        if crate::encryption::handles(id) {
            crate::encryption::run(self, ctx, id);
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if id == crate::master_password::CMD_MASTER_PASSWORD {
            self.master_password.open();
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if id == crate::away::CMD_LOCK {
            crate::away::run(self, ctx);
            return;
        }
        if crate::replace_files::handles(id) {
            crate::replace_files::run(self, ctx, id);
            return;
        }
        if crate::structural::handles(id) {
            crate::structural::run(self);
            return;
        }
        if crate::semantic::handles(id) {
            crate::semantic::run(self);
            return;
        }
        if crate::formatters::handles(id) {
            crate::formatters::run(self, ctx, id);
            return;
        }
        if crate::tasks::handles(id) {
            crate::tasks::run(self, ctx, id);
            return;
        }
        // View > Database; in a SQL document, Run Cell runs the statement
        if crate::database::handles(id) {
            crate::database::run(self, ctx, id);
            return;
        }
        if let Some(db) = crate::database::translate(self, id) {
            crate::database::run(self, ctx, db);
            return;
        }
        if crate::test_explorer::handles(id) {
            crate::test_explorer::run(self, ctx, id);
            return;
        }
        if crate::profiler::handles(id) {
            crate::profiler::run(self, ctx, id);
            return;
        }
        if crate::repl::handles(id) {
            crate::repl::run(self, ctx, id);
            return;
        }
        if crate::scripts::handles(id) {
            crate::scripts::run(self, ctx, id);
            return;
        }
        if crate::http_client::handles(id) {
            crate::http_client::run(self, ctx, id);
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if crate::quick_note::handles(id) {
            crate::quick_note::run(self, ctx, id);
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if id == crate::autosave::CMD_SETTINGS {
            crate::autosave::run(self);
            return;
        }
        if crate::notes::handles(id) {
            crate::notes::run(self, ctx, id);
            return;
        }
        if crate::wrap_column::handles(id) {
            crate::wrap_column::run(self, id);
            return;
        }
        if crate::print_ui::handles(id) {
            crate::print_ui::export_pdf(self, ctx);
            return;
        }
        if crate::convert_ui::handles(id) {
            crate::convert_ui::run(self, ctx, id);
            return;
        }
        if id == crate::restricted::CMD_RESTRICTED {
            crate::restricted::run(self, ctx);
            return;
        }
        if crate::publish::handles(id) {
            crate::publish::run(self, ctx);
            return;
        }
        if id == crate::fence::CMD_ACCESS {
            crate::fence::run(self, ctx);
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if id == crate::connections::CMD_SHOW {
            crate::connections::run(self, ctx);
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if id == crate::helpers::CMD_SHOW {
            crate::helpers::run(self);
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if id == crate::live_page::CMD_LIVE_PAGE {
            crate::live_page::run(self, ctx);
            return;
        }
        if crate::trust::handles(id) {
            crate::trust::run(self, ctx, id);
            return;
        }
        if crate::devcontainer::handles(id) {
            crate::devcontainer::run(self, ctx, id);
            return;
        }
        if crate::collab::handles(id) {
            crate::collab::run(self, ctx, id);
            return;
        }
        if crate::sftp::handles(id) {
            crate::sftp::run(self, ctx, id);
            return;
        }
        if crate::saved_workspaces::handles(id) {
            crate::saved_workspaces::run(self, ctx, id);
            return;
        }
        if crate::file_finder::handles(id) {
            crate::file_finder::run(self, ctx, id);
            return;
        }
        // a file too large to load: what its view does, and what it cannot
        if crate::huge_view::handles(id) {
            crate::huge_view::run(self, ctx, id);
            self.macros.record_huge(asked);
            return;
        }
        if crate::huge_view::encode(self, ctx, id) {
            return;
        }
        // Plugins > HEX-Editor, and the editing commands in a hex view
        if crate::hex_view::handles(id) {
            crate::hex_view::run(self, ctx, id);
            return;
        }
        if let Some(h) = crate::hex_view::translate(self, id) {
            crate::hex_view::run(self, ctx, h);
            return;
        }
        crate::pdf_view::typed(self, ctx);
        if crate::pdf_view::handles(id) {
            crate::pdf_view::run(self, ctx, id);
            return;
        }
        // View > Log Viewer, and Find, Copy, Select All and Go To in it
        if crate::log_viewer::handles(id) {
            crate::log_viewer::run(self, ctx, id);
            return;
        }
        if let Some(l) = crate::log_viewer::translate(self, id) {
            crate::log_viewer::run(self, ctx, l);
            return;
        }
        // Find, Copy, Select All, Go To and Zoom in a PDF file
        if let Some(pdf) = crate::pdf_view::translate(self, id) {
            crate::pdf_view::run(self, ctx, pdf);
            return;
        }
        if crate::help::handles(id) {
            crate::help::run(self, ctx, id);
            return;
        }
        // Find, Zoom and Save in a tab of the Help Book
        if let Some(h) = crate::help::translate(self, id) {
            crate::help::run(self, ctx, h);
            return;
        }
        if crate::todo::handles(id) {
            crate::todo::run(self, ctx, id);
            return;
        }
        if crate::kanban::handles(id) {
            crate::kanban::run(self, ctx, id);
            return;
        }
        // Copy, Cut, Paste, Delete and the line commands on a board
        if let Some(k) = crate::kanban::translate(self, id) {
            crate::kanban::run(self, ctx, k);
            return;
        }
        if crate::canvas::handles(id) {
            crate::canvas::run(self, ctx, id);
            return;
        }
        // Copy, Cut, Delete, Select All and Zoom on a canvas board
        if let Some(c) = crate::canvas::translate(self, id) {
            crate::canvas::run(self, ctx, c);
            return;
        }
        if crate::umlet::handles(id) {
            crate::umlet::run(self, ctx, id);
            return;
        }
        // Copy, Cut, Delete, Select All, Find and Zoom on a UMLet diagram
        if let Some(c) = crate::umlet::translate(self, ctx, id) {
            crate::umlet::run(self, ctx, c);
            return;
        }
        if crate::diagram::handles(id) {
            crate::diagram::run(self, ctx, id);
            return;
        }
        // the same on an Excalidraw drawing or a draw.io diagram
        if let Some(c) = crate::diagram::translate(self, ctx, id) {
            crate::diagram::run(self, ctx, c);
            return;
        }
        if crate::redraw::handles(id) {
            crate::redraw::run(self, ctx, id);
            return;
        }
        if crate::image_view::handles(id) {
            crate::image_view::run(self, ctx, id);
            return;
        }
        // Copy on a picture
        if let Some(c) = crate::image_view::translate(self, id) {
            crate::image_view::run(self, ctx, c);
            return;
        }
        if crate::ocr::handles(id) {
            crate::ocr::run(self, ctx, id);
            return;
        }
        if crate::merge::handles(id) {
            crate::merge::run(self, ctx, id);
            return;
        }
        if id == crate::folder_compare::CMD_COMPARE_FOLDERS {
            crate::folder_compare::run(self, ctx);
            return;
        }
        if crate::compare::handles(id) {
            crate::compare::run(self, ctx, id);
            return;
        }
        // Next and Previous Heading go from item to item there
        if crate::a11y_board::handles(self, id) {
            crate::a11y_board::run(self, ctx, id);
            return;
        }
        if crate::navigation::handles(id) {
            crate::navigation::run(self, ctx, id);
            return;
        }
        if crate::setup::handles(id) {
            crate::setup::run(self, ctx, id);
            return;
        }
        if crate::keymap::handles(id) {
            crate::keymap::run(self, ctx, id);
            return;
        }
        if crate::breadcrumbs::handles(id) {
            self.breadcrumbs.show = !self.breadcrumbs.show;
            return;
        }
        if crate::panel_keys::handles(id) {
            crate::panel_keys::run(self, ctx, id);
            return;
        }
        if crate::zen::handles(id) {
            crate::zen::run(self, ctx, id);
            return;
        }
        if crate::interface_zoom::handles(id) {
            crate::interface_zoom::run(self, ctx, id);
            return;
        }
        if crate::conceal::handles(id) {
            crate::conceal::run(self, ctx, id);
            return;
        }
        if crate::minimap::handles(id) {
            crate::minimap::run(self, id);
            return;
        }
        if crate::wiki::handles(id) {
            crate::wiki::run(self, ctx, id);
            return;
        }
        if crate::note_props::handles(id) {
            crate::note_props::run(self, ctx, id);
            return;
        }
        if crate::live_markdown::handles(id) {
            crate::live_markdown::run(self, id);
            return;
        }
        if crate::markdown::handles(id) {
            self.panels.toggle(crate::panels::Panel::MarkdownPreview);
            return;
        }
        if crate::csv_view::handles(id) {
            crate::csv_view::toggle(self, ctx);
            return;
        }
        if crate::data_view::handles(id) {
            crate::data_view::run(self, ctx, id);
            return;
        }
        if crate::ink::handles(id) {
            crate::ink::run(self, ctx);
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if crate::note_audio::handles(id) {
            crate::note_audio::run(self, ctx, id);
            return;
        }
        if crate::md_format::handles(id) {
            self.macros.record_command(id, &self.dialogs.find);
            crate::md_format::run(self, ctx, id);
            return;
        }
        if crate::md_table::handles(id) {
            self.macros.record_command(id, &self.dialogs.find);
            crate::md_table::run(self, ctx, id);
            return;
        }
        let guard = {
            let tab = self.tab();
            (tab.view.read_only && id != IDM_FILE_RELOAD)
                .then(|| (tab.id, tab.doc.revision(), tab.doc.clone()))
        };
        // the text behind the pages of a PDF, or a picture, is not to be
        // edited unseen
        let pdf = crate::pdf_view::guard(self, id);
        self.run_command_inner(ctx, id);
        if let Some(before) = pdf {
            crate::pdf_view::keep(self, ctx, before);
        }
        if let Some((tab_id, revision, mut doc)) = guard {
            if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
                if tab.doc.revision() != revision {
                    doc.goes_on_from(&tab.doc);
                    tab.doc = doc;
                    self.notify(ctx, "The document is read-only");
                }
            }
        }
    }

    /// View > Monitoring: the document of a tab follows its file, and is
    /// read-only. Not with changes in it, which the file would replace.
    pub fn start_monitoring(&mut self, index: usize) -> bool {
        let tab = &mut self.tabs[index];
        let Some(path) = tab.doc.path.clone() else {
            return false;
        };
        if tab.doc.is_dirty() {
            self.dialogs.message(
                "Monitoring problem",
                "The document is dirty. Please save the modification before monitoring it.",
            );
            return false;
        }
        tab.view.monitoring = true;
        tab.view.read_only = true;
        tab.view.monitor_stamp = crate::drives::stamp(&path);
        true
    }

    fn run_command_inner(&mut self, ctx: &egui::Context, id: i32) {
        if id >= CMD_ACTIVATE_TAB {
            self.activate((id - CMD_ACTIVATE_TAB) as usize);
            return;
        }
        self.macros.record_command(id, &self.dialogs.find);
        if let Some((_, command)) = crate::dialog_ops::user_command(self, id) {
            crate::dialog_ops::launch(self, ctx, &command);
            return;
        }
        if (crate::macros::ID_MACRO..crate::macros::ID_MACRO_LIMIT).contains(&id) {
            let index = (id - crate::macros::ID_MACRO) as usize + 1;
            self.run_macro(ctx, index, crate::macros::Times::Count(1));
            return;
        }
        let tab_width = crate::lang_prefs::active_tab_width(self);
        let active = self.active;
        let mut edited = true;
        match id {
            // ----- File ----------------------------------------------------
            IDM_FILE_NEW => self.new_document(),
            IDM_FILE_OPEN => crate::platform::open_dialog(self),
            IDM_FILE_RELOAD => crate::file_watch::reload_asked(self, active),
            IDM_FILE_SAVE => {
                // format on save: the save follows the formatting
                let formatting = crate::formatters::format_before_save(self, ctx, active);
                if !formatting {
                    self.save_in_background(active, false);
                }
            }
            IDM_FILE_SAVEAS => {
                self.save_in_background(active, true);
            }
            IDM_FILE_SAVECOPYAS if crate::huge_view::active(self) => {
                crate::huge_view::save_copy(self)
            }
            IDM_FILE_SAVECOPYAS => crate::platform::save_copy(self),
            IDM_FILE_SAVEALL => crate::prefs::save_all_confirm(self),
            IDM_FILE_CLOSE => {
                let id = self.tab().id;
                self.request_close([id]);
            }
            IDM_FILE_CLOSEALL => {
                let ids: Vec<u64> = self.tabs.iter().map(|t| t.id).collect();
                self.request_close(ids);
            }
            IDM_FILE_CLOSEALL_BUT_CURRENT
            | IDM_FILE_CLOSEALL_TOLEFT
            | IDM_FILE_CLOSEALL_TORIGHT
            | IDM_FILE_CLOSEALL_UNCHANGED => {
                let ids: Vec<u64> = self
                    .tabs
                    .iter()
                    .enumerate()
                    .filter(|(i, t)| match id {
                        IDM_FILE_CLOSEALL_BUT_CURRENT => *i != active,
                        IDM_FILE_CLOSEALL_TOLEFT => *i < active,
                        IDM_FILE_CLOSEALL_TORIGHT => *i > active,
                        _ => !t.doc.is_dirty(),
                    })
                    .map(|(_, t)| t.id)
                    .collect();
                self.request_close(ids);
            }
            IDM_FILE_EXIT => {
                self.tray.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close)
            }
            IDM_SYSTRAYPOPUP_CLOSE => crate::tray::close_icon(self, ctx),
            // the menu of the icon in the system tray
            IDM_SYSTRAYPOPUP_ACTIVATE
            | IDM_SYSTRAYPOPUP_NEWDOC
            | IDM_SYSTRAYPOPUP_NEW_AND_PASTE
            | IDM_SYSTRAYPOPUP_OPENFILE => {
                crate::tray::restore(self, ctx);
                match id {
                    IDM_SYSTRAYPOPUP_NEWDOC => self.new_document(),
                    IDM_SYSTRAYPOPUP_NEW_AND_PASTE => {
                        self.new_document();
                        editor::request_paste(ctx);
                    }
                    IDM_SYSTRAYPOPUP_OPENFILE => crate::platform::open_dialog(self),
                    _ => {}
                }
            }

            // ----- Edit ----------------------------------------------------
            IDM_EDIT_UNDO => {
                self.doc().undo();
            }
            IDM_EDIT_REDO => {
                self.doc().redo();
            }
            IDM_EDIT_CUT => {
                let line = crate::editing_prefs::read(&self.dialogs).line_copy_cut;
                let tab = self.tab();
                editor::cut_multi(&mut tab.doc, &mut tab.view, tab_width, line, |t| {
                    ctx.copy_text(t)
                });
            }
            IDM_EDIT_COPY => {
                let line = crate::editing_prefs::read(&self.dialogs).line_copy_cut;
                if let Some(text) = editor::copy_text(self.doc(), line) {
                    ctx.copy_text(text);
                }
            }
            IDM_EDIT_PASTE => {
                self.tab().view.focus = true;
                editor::request_paste(ctx);
            }
            IDM_EDIT_DELETE => self.doc().for_each_selection(|d| d.delete_forward()),
            IDM_EDIT_SELECTALL => self.doc().select_all(),
            IDM_EDIT_INSERT_DATETIME_SHORT | IDM_EDIT_INSERT_DATETIME_LONG => {
                let text = date_time(id == IDM_EDIT_INSERT_DATETIME_LONG);
                // Preferences > Multi-Instance & Date: date before time
                let text = if crate::prefs::reverse_date_order(self) {
                    reverse_date_time(&text)
                } else {
                    text
                };
                self.doc().insert(&text);
            }
            IDM_EDIT_FULLPATHTOCLIP => ctx.copy_text(self.tab().full_name()),
            IDM_EDIT_FILENAMETOCLIP => ctx.copy_text(self.tab().name()),
            IDM_EDIT_CURRENTDIRTOCLIP => {
                if let Some(dir) = self.tab().doc.path.as_ref().and_then(|p| p.parent()) {
                    ctx.copy_text(dir.display().to_string());
                }
            }
            IDM_EDIT_COPY_ALL_NAMES => ctx.copy_text(
                self.tabs
                    .iter()
                    .map(|t| t.name())
                    .collect::<Vec<_>>()
                    .join("\r\n"),
            ),
            IDM_EDIT_COPY_ALL_PATHS => ctx.copy_text(
                self.tabs
                    .iter()
                    .map(|t| t.full_name())
                    .collect::<Vec<_>>()
                    .join("\r\n"),
            ),
            IDM_EDIT_INS_TAB | IDM_EDIT_RMV_TAB => {
                let indent = crate::lang_prefs::active_indent(self);
                crate::typing::indent_lines(self.doc(), id == IDM_EDIT_RMV_TAB, indent);
            }
            IDM_EDIT_DUP_LINE => duplicate_line(self.doc()),
            IDM_EDIT_LINE_UP => move_lines(self.doc(), false),
            IDM_EDIT_LINE_DOWN => move_lines(self.doc(), true),
            IDM_EDIT_JOIN_LINES => join_lines(self.doc()),
            IDM_FORMAT_TODOS => self.doc().convert_eol(Eol::Windows),
            IDM_FORMAT_TOUNIX => self.doc().convert_eol(Eol::Unix),
            IDM_FORMAT_TOMAC => self.doc().convert_eol(Eol::Mac),
            IDM_EDIT_COLUMNMODE => self.dialogs.open_column_editor(),
            IDM_EDIT_COLUMNMODETIP => self.dialogs.message("Column Mode Tip", COLUMN_MODE_TIP),
            IDM_EDIT_BEGINENDSELECT | IDM_EDIT_BEGINENDSELECT_COLUMNMODE => {
                let column = id == IDM_EDIT_BEGINENDSELECT_COLUMNMODE;
                let tab = self.tab();
                let caret = tab.doc.sel.caret;
                match tab.view.begin_select.take() {
                    None => tab.view.begin_select = Some((caret, column)),
                    Some((start, _)) if column => {
                        let r = editor::RectSel {
                            anchor: editor::line_col(&tab.doc, start, tab_width),
                            caret: editor::line_col(&tab.doc, caret, tab_width),
                        };
                        editor::apply_rect(&mut tab.doc, &r, tab_width);
                        tab.view.rect = Some(r);
                    }
                    Some((start, _)) => {
                        tab.view.rect = None;
                        tab.doc.select(start, caret);
                    }
                }
            }
            IDM_EDIT_MULTISELECTALL
            | IDM_EDIT_MULTISELECTALLMATCHCASE
            | IDM_EDIT_MULTISELECTALLWHOLEWORD
            | IDM_EDIT_MULTISELECTALLMATCHCASEWHOLEWORD
            | IDM_EDIT_MULTISELECTNEXT
            | IDM_EDIT_MULTISELECTNEXTMATCHCASE
            | IDM_EDIT_MULTISELECTNEXTWHOLEWORD
            | IDM_EDIT_MULTISELECTNEXTMATCHCASEWHOLEWORD => {
                let all = matches!(
                    id,
                    IDM_EDIT_MULTISELECTALL
                        | IDM_EDIT_MULTISELECTALLMATCHCASE
                        | IDM_EDIT_MULTISELECTALLWHOLEWORD
                        | IDM_EDIT_MULTISELECTALLMATCHCASEWHOLEWORD
                );
                let opts = nex_core::SearchOptions {
                    match_case: matches!(
                        id,
                        IDM_EDIT_MULTISELECTALLMATCHCASE
                            | IDM_EDIT_MULTISELECTALLMATCHCASEWHOLEWORD
                            | IDM_EDIT_MULTISELECTNEXTMATCHCASE
                            | IDM_EDIT_MULTISELECTNEXTMATCHCASEWHOLEWORD
                    ),
                    whole_word: matches!(
                        id,
                        IDM_EDIT_MULTISELECTALLWHOLEWORD
                            | IDM_EDIT_MULTISELECTALLMATCHCASEWHOLEWORD
                            | IDM_EDIT_MULTISELECTNEXTWHOLEWORD
                            | IDM_EDIT_MULTISELECTNEXTMATCHCASEWHOLEWORD
                    ),
                    ..Default::default()
                };
                self.multi_select = opts;
                let tab = self.tab();
                tab.view.rect = None;
                if all {
                    tab.doc.multi_select_all(opts);
                } else {
                    tab.doc.multi_select_next(opts);
                }
                tab.view.reveal_caret = true;
            }
            IDM_EDIT_MULTISELECTUNDO => {
                let tab = self.tab();
                tab.view.rect = None;
                tab.doc.drop_main_selection();
                tab.view.reveal_caret = true;
            }
            IDM_EDIT_MULTISELECTSSKIP => {
                let opts = self.multi_select;
                let tab = self.tab();
                tab.view.rect = None;
                let before = tab.doc.selections().len();
                let had_text = !tab.doc.sel.is_empty();
                if tab.doc.multi_select_next(opts)
                    && had_text
                    && tab.doc.selections().len() > before
                {
                    // the one skipped was the main one before
                    tab.doc.extra.pop();
                }
                tab.view.reveal_caret = true;
            }

            // ----- Search --------------------------------------------------
            IDM_SEARCH_FIND | IDM_SEARCH_REPLACE | IDM_SEARCH_FINDINFILES | IDM_SEARCH_MARK => {
                let tab = match id {
                    IDM_SEARCH_FIND => 0,
                    IDM_SEARCH_REPLACE => 1,
                    IDM_SEARCH_FINDINFILES => 2,
                    _ => 4,
                };
                crate::inline_find::open(self, ctx, tab);
            }
            IDM_SEARCH_FINDNEXT => {
                dialogs::find_next(self, ctx, false);
            }
            IDM_SEARCH_FINDPREV => {
                dialogs::find_next(self, ctx, true);
            }
            IDM_SEARCH_SETANDFINDNEXT | IDM_SEARCH_SETANDFINDPREV => {
                let doc = self.doc();
                let text = if doc.sel.is_empty() {
                    let (a, b) = doc.word_at(doc.sel.caret);
                    doc.slice(a, b)
                } else {
                    doc.selected_text()
                };
                self.dialogs.find.set_text("IDFINDWHAT", text);
                dialogs::find_next(self, ctx, id == IDM_SEARCH_SETANDFINDPREV);
            }
            IDM_SEARCH_GOTOLINE => self.dialogs.open_goto(),
            IDM_SEARCH_FINDCHARINRANGE => crate::dialog_ops::open_find_chars(self),

            IDM_SEARCH_TOGGLE_BOOKMARK => {
                let doc = self.doc();
                let line = doc.line_of(doc.sel.caret);
                doc.toggle_bookmark(line);
            }
            IDM_SEARCH_NEXT_BOOKMARK | IDM_SEARCH_PREV_BOOKMARK => {
                let doc = self.doc();
                let line = doc.line_of(doc.sel.caret);
                let target = if id == IDM_SEARCH_NEXT_BOOKMARK {
                    doc.next_bookmark(line)
                } else {
                    doc.prev_bookmark(line)
                };
                if let Some(line) = target {
                    let pos = doc.line_start(line);
                    doc.set_caret(pos, false);
                }
            }
            IDM_SEARCH_CLEAR_BOOKMARKS => self.doc().clear_bookmarks(),
            IDM_SEARCH_INVERSEMARKS => self.doc().invert_bookmarks(),
            IDM_SEARCH_COPYMARKEDLINES | IDM_SEARCH_CUTMARKEDLINES => {
                let doc = self.doc();
                let eol = doc.eol.as_str();
                let text: String = doc
                    .bookmarks()
                    .map(|l| format!("{}{eol}", doc.line_text(l)))
                    .collect();
                if !text.is_empty() {
                    ctx.copy_text(text);
                }
                if id == IDM_SEARCH_CUTMARKEDLINES {
                    delete_lines(doc, true);
                }
            }
            IDM_SEARCH_DELETEMARKEDLINES => delete_lines(self.doc(), true),
            IDM_SEARCH_DELETEUNMARKEDLINES => delete_lines(self.doc(), false),
            IDM_SEARCH_GOTOMATCHINGBRACE | IDM_SEARCH_SELECTMATCHINGBRACES => {
                let doc = self.doc();
                if let Some(brace) = doc.brace_near(doc.sel.caret) {
                    if let Some(other) = doc.matching_brace(brace) {
                        if id == IDM_SEARCH_GOTOMATCHINGBRACE {
                            // to the same side of the partner brace
                            let before = brace + 1 == doc.sel.caret;
                            doc.set_caret(if before { other + 1 } else { other }, false);
                        } else {
                            doc.select(brace.min(other), brace.max(other) + 1);
                        }
                    }
                }
            }

            // ----- View ----------------------------------------------------
            IDM_VIEW_TAB_SPACE | IDM_VIEW_EOL | IDM_VIEW_ALL_CHARACTERS => {
                // the three entries are exclusive choices; picking the
                // active one turns the symbols off again
                let s = &mut self.settings;
                let current = (s.show_whitespace, s.show_eol);
                let wanted = match id {
                    IDM_VIEW_TAB_SPACE => (true, false),
                    IDM_VIEW_EOL => (false, true),
                    _ => (true, true),
                };
                (s.show_whitespace, s.show_eol) = if current == wanted {
                    (false, false)
                } else {
                    wanted
                };
                // Show All Characters covers the invisible ones too
                if id == IDM_VIEW_ALL_CHARACTERS {
                    s.show_npc = s.show_whitespace;
                    s.show_cc = s.show_whitespace || s.show_cc;
                }
            }
            IDM_VIEW_NPC => self.settings.show_npc = !self.settings.show_npc,
            IDM_VIEW_NPC_CCUNIEOL => self.settings.show_cc = !self.settings.show_cc,
            IDM_EDIT_RTL | IDM_EDIT_LTR => {
                let rtl = id == IDM_EDIT_RTL;
                // already in that direction: a beep, as in Notepad++
                if self.tab().view.rtl == rtl {
                    crate::prefs::beep(self);
                }
                self.tab().view.rtl = rtl;
                edited = false;
            }
            IDM_VIEW_INDENT_GUIDE => self.settings.indent_guides = !self.settings.indent_guides,
            IDM_VIEW_WRAP => {
                self.settings.word_wrap = !self.settings.word_wrap;
                // keep the caret in sight as the rows change
                self.tab().view.reveal_caret = true;
            }
            IDM_VIEW_WRAP_SYMBOL => self.settings.wrap_symbol = !self.settings.wrap_symbol,
            IDM_VIEW_ZOOMIN => self.zoom_by(1.0),
            IDM_VIEW_ZOOMOUT => self.zoom_by(-1.0),
            IDM_VIEW_ZOOMRESTORE => self.zoom_by(0.0),
            IDC_NEXT_DOC | IDC_PREV_DOC => crate::switcher::step(self, id == IDC_NEXT_DOC),
            IDM_VIEW_TAB_NEXT => {
                let n = (active + 1) % self.tabs.len();
                self.activate(n);
            }
            IDM_VIEW_TAB_MOVEFORWARD => {
                edited = false;
                if active + 1 < self.tabs.len() {
                    self.move_tab(active, active + 1);
                }
            }
            IDM_VIEW_TAB_MOVEBACKWARD => {
                edited = false;
                if active > 0 {
                    self.move_tab(active, active - 1);
                }
            }
            IDM_VIEW_GOTO_NEW_INSTANCE | IDM_VIEW_LOAD_IN_NEW_INSTANCE => {
                edited = false;
                crate::multiwindow::to_new_window(
                    self,
                    ctx,
                    active,
                    id == IDM_VIEW_LOAD_IN_NEW_INSTANCE,
                );
            }
            IDM_VIEW_TAB_PREV => {
                let n = (active + self.tabs.len() - 1) % self.tabs.len();
                self.activate(n);
            }

            // ----- Encoding ------------------------------------------------
            IDM_FORMAT_ANSI => crate::view_ops::read_as(self, ctx, Encoding::Ansi),
            IDM_FORMAT_AS_UTF_8 => crate::view_ops::read_as(self, ctx, Encoding::Utf8),
            IDM_FORMAT_UTF_8 => crate::view_ops::read_as(self, ctx, Encoding::Utf8Bom),
            IDM_FORMAT_UTF_16BE => crate::view_ops::read_as(self, ctx, Encoding::Utf16BeBom),
            IDM_FORMAT_UTF_16LE => crate::view_ops::read_as(self, ctx, Encoding::Utf16LeBom),

            // ----- dialogs whose behaviour comes in later milestones --------
            IDM_SETTING_PREFERENCE => self.dialogs.preferences_open = true,
            IDM_LANGSTYLE_CONFIG_DLG => crate::styler::open(self),
            IDM_SETTING_IMPORTSTYLETHEMES => crate::styler::import_themes(self, ctx),
            IDM_SETTING_SHORTCUT_MAPPER => crate::shortcuts::open_mapper(self, 0),
            IDM_SETTING_SHORTCUT_MAPPER_MACRO => crate::shortcuts::open_mapper(self, 1),
            IDM_SETTING_SHORTCUT_MAPPER_RUN => crate::shortcuts::open_mapper(self, 2),
            IDM_EXECUTE_VALIDATE_SHORTCUTSXML => crate::shortcuts::run_validate(self),
            IDM_SETTING_PLUGINADM => crate::plugins_admin::open(self, ctx),
            IDM_SETTING_IMPORTPLUGIN => crate::plugins_admin::import(self, ctx),
            IDM_EXECUTE => crate::dialog_ops::open_run(self),
            // ----- read-only and monitoring ----------------------------------
            IDM_EDIT_TOGGLEREADONLY | IDM_EDIT_CLEARREADONLYFORALLDOCS
                if crate::cmdline::saving_forbidden(self) =>
            {
                // -fullReadOnlySavingForbidden
                self.notify(ctx, "Read-only cannot be turned off in this session");
                edited = false;
            }
            IDM_EDIT_TOGGLEREADONLY => {
                let view = &mut self.tab().view;
                view.read_only = !view.read_only || view.monitoring;
                edited = false;
            }
            IDM_EDIT_SETREADONLYFORALLDOCS | IDM_EDIT_CLEARREADONLYFORALLDOCS => {
                let on = id == IDM_EDIT_SETREADONLYFORALLDOCS;
                for tab in &mut self.tabs {
                    tab.view.read_only = on || tab.view.monitoring;
                }
                edited = false;
            }
            IDM_VIEW_MONITORING => {
                let tab = self.tab();
                if tab.view.monitoring {
                    tab.view.monitoring = false;
                    tab.view.read_only = false;
                } else if tab.doc.path.is_some() {
                    // Notepad++ follows the end, like tail -f.
                    let index = self.active.min(self.tabs.len() - 1);
                    if self.start_monitoring(index) {
                        let doc = self.doc();
                        let end = doc.len_chars();
                        doc.set_caret(end, false);
                    }
                } else {
                    self.notify(ctx, "Monitoring needs a document saved in a file");
                    edited = false;
                }
            }

            // ----- printing and synchronized scrolling ----------------------
            IDM_FILE_PRINT => {
                crate::print_ui::print(self, ctx);
                edited = false;
            }
            IDM_FILE_PRINTNOW => {
                crate::print_ui::print_now(self, ctx);
                edited = false;
            }
            IDM_VIEW_SYNSCROLLV => {
                self.sync_scroll.0 = !self.sync_scroll.0;
                edited = false;
            }
            IDM_VIEW_SYNSCROLLH => {
                self.sync_scroll.1 = !self.sync_scroll.1;
                for tab in &mut self.tabs {
                    tab.view.sync_left = tab.view.scroll_left;
                }
                edited = false;
            }

            // ----- panels --------------------------------------------------
            IDM_VIEW_FILEBROWSER
            | IDM_VIEW_DOCLIST
            | IDM_VIEW_DOC_MAP
            | IDM_VIEW_FUNC_LIST
            | IDM_VIEW_PROJECT_PANEL_1
            | IDM_VIEW_PROJECT_PANEL_2
            | IDM_VIEW_PROJECT_PANEL_3
            | IDM_EDIT_CHAR_PANEL
            | IDM_EDIT_CLIPBOARDHISTORY_PANEL => {
                if let Some(p) = crate::panels::Panel::from_command(id) {
                    self.panels.toggle(p);
                }
                edited = false;
            }
            IDM_FILE_OPENFOLDERASWORKSPACE => {
                crate::platform::pick_folder_then(self, ctx, |app, _, dir| {
                    crate::panel_keys::opening(app);
                    crate::file_finder::add_folder(app, dir);
                });
                edited = false;
            }
            IDM_FILE_CONTAININGFOLDERASWORKSPACE => {
                let dir = self
                    .tab()
                    .doc
                    .path
                    .as_ref()
                    .and_then(|p| p.parent())
                    .map(|p| p.to_path_buf());
                // the web app knows the folder only of files in an open one
                if crate::platform::IS_WEB && !dir.as_deref().is_some_and(nex_core::fs::is_dir) {
                    self.pending_commands.push(IDM_FILE_OPENFOLDERASWORKSPACE);
                } else if let Some(dir) = dir {
                    crate::file_finder::add_folder(self, dir);
                }
                edited = false;
            }

            // ----- Macro ---------------------------------------------------
            IDM_MACRO_STARTRECORDINGMACRO => {
                self.macros.start();
                edited = false;
            }
            // Ctrl+Shift+R
            IDC_EDIT_TOGGLEMACRORECORDING => {
                if self.macros.recording {
                    self.macros.stop();
                } else {
                    self.macros.start();
                }
                edited = false;
            }
            IDM_MACRO_STOPRECORDINGMACRO => {
                self.macros.stop();
                edited = false;
            }
            IDM_MACRO_PLAYBACKRECORDEDMACRO => {
                self.run_macro(ctx, 0, crate::macros::Times::Count(1));
            }
            IDM_MACRO_SAVECURRENTMACRO => {
                self.dialogs.open_save_macro();
                edited = false;
            }
            IDM_MACRO_RUNMULTIMACRODLG => {
                let names = self.macros.names();
                self.dialogs.open_run_macro(&names);
                edited = false;
            }
            IDM_WINDOW_WINDOWS => crate::dialog_ops::open_windows(self),
            IDM_LANG_USER_DLG => crate::udl::open(self),
            _ if crate::udl::run_command(self, id) => {}
            _ if crate::fold::run(self, id) => edited = false,
            _ if crate::views::run(self, id) => edited = false,
            _ if crate::bundled_plugins::run(self, ctx, id) => {}
            _ if crate::find_ops::run(self, id) => edited = false,
            IDM_TOOL_MD5_GENERATE => {
                crate::dialog_ops::open_hash_text(self, crate::hash::Kind::Md5)
            }
            IDM_TOOL_SHA1_GENERATE => {
                crate::dialog_ops::open_hash_text(self, crate::hash::Kind::Sha1)
            }
            IDM_TOOL_SHA256_GENERATE => {
                crate::dialog_ops::open_hash_text(self, crate::hash::Kind::Sha256)
            }
            IDM_TOOL_SHA512_GENERATE => {
                crate::dialog_ops::open_hash_text(self, crate::hash::Kind::Sha512)
            }
            IDM_TOOL_MD5_GENERATEFROMFILE => {
                crate::dialog_ops::open_hash_files(self, crate::hash::Kind::Md5)
            }
            IDM_TOOL_SHA1_GENERATEFROMFILE => {
                crate::dialog_ops::open_hash_files(self, crate::hash::Kind::Sha1)
            }
            IDM_TOOL_SHA256_GENERATEFROMFILE => {
                crate::dialog_ops::open_hash_files(self, crate::hash::Kind::Sha256)
            }
            IDM_TOOL_SHA512_GENERATEFROMFILE => {
                crate::dialog_ops::open_hash_files(self, crate::hash::Kind::Sha512)
            }
            IDM_DEBUGINFO => crate::dialog_ops::open_debug_info(self, ctx),
            IDM_CMDLINEARGUMENTS => crate::dialog_ops::open_command_line_help(self),
            IDM_ABOUT => self.dialogs.about_open[0] = true,
            crate::resources::IDM_ABOUT_NPP => self.dialogs.about_open[1] = true,
            crate::resources::IDM_ABOUT_ZED => self.dialogs.about_open[2] = true,
            crate::resources::IDM_ABOUT_UMLET => self.dialogs.about_open[3] = true,
            crate::resources::IDM_ABOUT_DIAGRAMS => self.dialogs.about_open[4] = true,
            crate::cloud::CMD_CLOUD_SYNC => {
                edited = false;
                self.cloud.window_open = true;
            }
            crate::cloud::CMD_CLOUD_SESSIONS => {
                edited = false;
                crate::cloud::open_sessions(self);
            }

            _ if crate::integrations::run(self, ctx, id) => edited = false,
            _ if crate::clipper::run(self, id) => edited = false,
            _ if crate::edit_ops::run(self, ctx, id) => {}
            _ if crate::search_ops::run(self, ctx, id) => {}
            _ if crate::file_ops::run(self, ctx, id) => edited = false,
            _ if crate::file_prefs::run(self, id) => edited = false,
            _ if crate::closed_unsaved::run(self, id) => edited = false,
            _ if crate::view_ops::run(self, ctx, id) => edited = false,
            _ if crate::syntax::run_command(self, ctx, id) => edited = false,
            _ if crate::lsp::run_command(self, ctx, id) => {}
            _ if crate::autocomplete::run(self, id) => {}
            _ => {
                edited = false;
                let title = self.command_title(id);
                self.notify(ctx, format!("\"{title}\" is not implemented yet"));
            }
        }
        if edited {
            let tab = self.tab();
            tab.view.reveal_caret = true;
            tab.view.desired_col = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(text: &str) -> Document {
        let mut d = Document::from_bytes(text.as_bytes());
        d.eol = Eol::Unix;
        d
    }

    #[test]
    fn line_commands() {
        let mut d = doc("one\ntwo\nthree");
        d.set_caret(5, false);
        duplicate_line(&mut d);
        assert_eq!(d.text(), "one\ntwo\ntwo\nthree");
        assert_eq!(d.sel.caret, 5);
        d.undo();
        d.set_caret(5, false);
        move_lines(&mut d, true);
        assert_eq!(d.text(), "one\nthree\ntwo");
        assert_eq!(d.sel.caret, 11);
        move_lines(&mut d, false);
        assert_eq!(d.text(), "one\ntwo\nthree");
        assert_eq!(d.sel.caret, 5);
        move_lines(&mut d, false);
        assert_eq!(d.text(), "two\none\nthree");
        assert_eq!(d.sel.caret, 1);
        move_lines(&mut d, false);
        assert_eq!(d.text(), "two\none\nthree");
        d.select_all();
        join_lines(&mut d);
        assert_eq!(d.text(), "two one three");
    }

    #[test]
    fn marked_lines() {
        let mut d = doc("a\nb\nc\nd");
        d.toggle_bookmark(1);
        d.toggle_bookmark(3);
        delete_lines(&mut d, true);
        assert_eq!(d.text(), "a\nc");
        assert_eq!(d.bookmarks().count(), 0);
        d.undo();
        assert_eq!(d.text(), "a\nb\nc\nd");
        d.clear_bookmarks();
        d.toggle_bookmark(2);
        delete_lines(&mut d, false);
        assert_eq!(d.text(), "c");
        assert!(d.has_bookmark(0));
    }

    #[test]
    fn text_commands() {
        let mut d = doc("a  \n\tb\t \nc");
        trim_trailing(&mut d);
        assert_eq!(d.text(), "a\n\tb\nc");
        d.select(0, 1);
        crate::textops::convert_selections(
            &mut d,
            crate::textops::Case::Upper,
            &mut crate::textops::Rng::new(1),
        );
        assert_eq!(d.text(), "A\n\tb\nc");
        assert_eq!((d.sel.anchor, d.sel.caret), (0, 1));
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_795), (2026, 12, 8));
    }
}
