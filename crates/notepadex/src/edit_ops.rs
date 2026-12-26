//! The Edit menu commands beyond the basic ones of `commands.rs`: Convert
//! Case to, Line Operations, Comment/Uncomment, Blank Operations, Paste
//! Special, On Selection and Insert > Date Time (customized).

use crate::app::App;
use crate::resources::cmd::*;
use crate::textops::{self, Case, CommentMode, Rng, Sort, Trim};
use nex_core::Document;

/// Runs `id` when it is one of these commands. Returns false otherwise.
pub fn run(app: &mut App, ctx: &egui::Context, id: i32) -> bool {
    let tab_width = crate::lang_prefs::active_tab_width(app);
    match id {
        IDM_EDIT_INSERT_DATETIME_CUSTOMIZED => {
            let format = custom_date_format(app);
            let text = format_date_time(&format, crate::platform::clock_secs());
            app.doc().insert(&text);
        }

        // ----- Convert Case to -------------------------------------------
        IDM_EDIT_UPPERCASE
        | IDM_EDIT_LOWERCASE
        | IDM_EDIT_PROPERCASE_FORCE
        | IDM_EDIT_PROPERCASE_BLEND
        | IDM_EDIT_SENTENCECASE_FORCE
        | IDM_EDIT_SENTENCECASE_BLEND
        | IDM_EDIT_INVERTCASE
        | IDM_EDIT_RANDOMCASE => {
            let case = match id {
                IDM_EDIT_UPPERCASE => Case::Upper,
                IDM_EDIT_LOWERCASE => Case::Lower,
                IDM_EDIT_PROPERCASE_FORCE => Case::ProperForce,
                IDM_EDIT_PROPERCASE_BLEND => Case::ProperBlend,
                IDM_EDIT_SENTENCECASE_FORCE => Case::SentenceForce,
                IDM_EDIT_SENTENCECASE_BLEND => Case::SentenceBlend,
                IDM_EDIT_INVERTCASE => Case::Invert,
                _ => Case::Random,
            };
            let mut rng = Rng::from_clock();
            textops::convert_selections(app.doc(), case, &mut rng);
        }

        // ----- Line Operations -------------------------------------------
        IDM_EDIT_REMOVE_ANY_DUP_LINES => {
            line_op(app, false, |l| Some(textops::remove_any_duplicates(l)))
        }
        IDM_EDIT_REMOVE_CONSECUTIVE_DUP_LINES => line_op(app, false, |l| {
            Some(textops::remove_consecutive_duplicates(l))
        }),
        IDM_EDIT_REMOVEEMPTYLINES | IDM_EDIT_REMOVEEMPTYLINESWITHBLANK => {
            let blank = id == IDM_EDIT_REMOVEEMPTYLINESWITHBLANK;
            line_op(app, true, |l| Some(textops::remove_empty(l, blank)))
        }
        IDM_EDIT_SPLIT_LINES => {
            let width = app.tab().view.text_cols.max(8);
            let doc = app.doc();
            if !doc.has_multiple() {
                let (first, last) = selection_lines(doc);
                let lines: Vec<String> = (first..=last).map(|l| doc.line_text(l)).collect();
                let out = textops::split(&lines, width);
                textops::apply_lines(doc, first, last, &out, true);
            }
        }
        IDM_EDIT_BLANKLINEABOVECURRENT | IDM_EDIT_BLANKLINEBELOWCURRENT => {
            let doc = app.doc();
            let eol = doc.eol.as_str().to_string();
            let line = doc.line_of(doc.sel.caret);
            if id == IDM_EDIT_BLANKLINEABOVECURRENT {
                let at = doc.line_start(line);
                doc.replace_range(at, at, &eol);
                doc.set_caret(at, false);
            } else {
                let at = doc.line_end(line);
                doc.replace_range(at, at, &eol);
                let next = doc.line_start(line + 1);
                doc.set_caret(next, false);
            }
        }
        IDM_EDIT_SORTLINES_LEXICOGRAPHIC_ASCENDING
        | IDM_EDIT_SORTLINES_LEXICOGRAPHIC_DESCENDING
        | IDM_EDIT_SORTLINES_LEXICO_CASE_INSENS_ASCENDING
        | IDM_EDIT_SORTLINES_LEXICO_CASE_INSENS_DESCENDING
        | IDM_EDIT_SORTLINES_LOCALE_ASCENDING
        | IDM_EDIT_SORTLINES_LOCALE_DESCENDING
        | IDM_EDIT_SORTLINES_INTEGER_ASCENDING
        | IDM_EDIT_SORTLINES_INTEGER_DESCENDING
        | IDM_EDIT_SORTLINES_DECIMALCOMMA_ASCENDING
        | IDM_EDIT_SORTLINES_DECIMALCOMMA_DESCENDING
        | IDM_EDIT_SORTLINES_DECIMALDOT_ASCENDING
        | IDM_EDIT_SORTLINES_DECIMALDOT_DESCENDING
        | IDM_EDIT_SORTLINES_LENGTH_ASCENDING
        | IDM_EDIT_SORTLINES_LENGTH_DESCENDING
        | IDM_EDIT_SORTLINES_REVERSE_ORDER
        | IDM_EDIT_SORTLINES_RANDOMLY => sort(app, ctx, id),

        // ----- Comment/Uncomment -----------------------------------------
        IDM_EDIT_BLOCK_COMMENT | IDM_EDIT_BLOCK_COMMENT_SET | IDM_EDIT_BLOCK_UNCOMMENT => {
            let mode = match id {
                IDM_EDIT_BLOCK_COMMENT => CommentMode::Toggle,
                IDM_EDIT_BLOCK_COMMENT_SET => CommentMode::Comment,
                _ => CommentMode::Uncomment,
            };
            let lang = current_lang(app);
            let (_, start, end) = textops::comment_symbols(lang);
            let (line, ..) = textops::comment_symbols(lang);
            // no line comment and uncommenting: the block comment goes
            if line.is_empty()
                && mode == CommentMode::Uncomment
                && !start.is_empty()
                && !end.is_empty()
            {
                textops::stream_uncomment(app.doc(), lang);
            } else {
                let doc = app.doc();
                let (first, last) = selection_lines(doc);
                let lines: Vec<String> = (first..=last).map(|l| doc.line_text(l)).collect();
                if let Some(out) = textops::line_comment(&lines, lang, mode) {
                    let whole = !doc.sel.is_empty();
                    textops::apply_lines(doc, first, last, &out, whole);
                    if !whole {
                        let end = doc.line_end(first);
                        doc.set_caret(doc.sel.caret.min(end), false);
                    }
                }
            }
        }
        IDM_EDIT_STREAM_COMMENT => {
            let lang = current_lang(app);
            if !textops::stream_comment(app.doc(), lang) {
                // no block comment: a line comment instead
                let (line, ..) = textops::comment_symbols(lang);
                if !line.is_empty() {
                    return run(app, ctx, IDM_EDIT_BLOCK_COMMENT_SET);
                }
            }
        }
        IDM_EDIT_STREAM_UNCOMMENT => {
            let lang = current_lang(app);
            if !textops::stream_uncomment(app.doc(), lang) {
                let (line, ..) = textops::comment_symbols(lang);
                if !line.is_empty() {
                    return run(app, ctx, IDM_EDIT_BLOCK_UNCOMMENT);
                }
            }
        }

        // ----- Blank Operations ------------------------------------------
        IDM_EDIT_TRIMTRAILING | IDM_EDIT_TRIMLINEHEAD | IDM_EDIT_TRIM_BOTH => {
            let which = match id {
                IDM_EDIT_TRIMTRAILING => Trim::Tail,
                IDM_EDIT_TRIMLINEHEAD => Trim::Head,
                _ => Trim::Both,
            };
            if app.tab().view.rect.is_none() {
                line_op(app, false, |l| {
                    Some(l.iter().map(|x| textops::trim(x, which)).collect())
                });
            }
        }
        IDM_EDIT_EOL2WS | IDM_EDIT_TRIMALL => {
            if app.tab().view.rect.is_some() {
                return true;
            }
            let trim = id == IDM_EDIT_TRIMALL;
            let doc = app.doc();
            let (first, last, whole) = textops::line_scope(doc);
            let lines: Vec<String> = (first..=last)
                .map(|l| {
                    let t = doc.line_text(l);
                    if trim {
                        textops::trim(&t, Trim::Both)
                    } else {
                        t
                    }
                })
                .collect();
            let joined = textops::join(&lines);
            textops::apply_lines(doc, first, last, &[joined], !whole);
        }
        IDM_EDIT_TAB2SW | IDM_EDIT_SW2TAB_ALL | IDM_EDIT_SW2TAB_LEADING => {
            if app.tab().view.rect.is_some() {
                return true;
            }
            line_op(app, false, |l| {
                Some(
                    l.iter()
                        .map(|x| match id {
                            IDM_EDIT_TAB2SW => textops::tabs_to_spaces(x, tab_width),
                            IDM_EDIT_SW2TAB_ALL => textops::spaces_to_tabs(x, tab_width, false),
                            _ => textops::spaces_to_tabs(x, tab_width, true),
                        })
                        .collect(),
                )
            });
        }

        // ----- Paste Special ---------------------------------------------
        IDM_EDIT_COPY_BINARY | IDM_EDIT_CUT_BINARY => {
            let doc = app.doc();
            if doc.sel.is_empty() {
                return true;
            }
            // the text goes as it is, NUL characters included
            ctx.copy_text(doc.selected_text());
            if id == IDM_EDIT_CUT_BINARY {
                let sel = doc.sel;
                doc.replace_range(sel.start(), sel.end(), "");
            }
        }
        IDM_EDIT_PASTE_BINARY => {
            app.tab().view.focus = true;
            crate::editor::request_paste(ctx);
        }
        IDM_EDIT_PASTE_AS_HTML | IDM_EDIT_PASTE_AS_RTF => {
            app.special_paste = Some(id == IDM_EDIT_PASTE_AS_HTML);
            crate::platform::request_special_paste(ctx, id == IDM_EDIT_PASTE_AS_HTML);
        }

        // ----- On Selection ----------------------------------------------
        IDM_EDIT_OPENSELECTEDFILETOEDIT | IDM_EDIT_OPENSELECTEDFILEFOLDERINEXPLORER => {
            let Some(path) = file_name_at_cursor(app) else {
                return true;
            };
            if crate::drives::refuses(app, &path) {
                return true;
            }
            let exists = if id == IDM_EDIT_OPENSELECTEDFILETOEDIT {
                crate::drives::is_file(&path)
            } else {
                crate::drives::exists(&path)
            };
            let exists = exists == Some(true);
            if !exists {
                app.dialogs
                    .message("Open Path", "The path you're trying to open doesn't exist.");
            } else if id == IDM_EDIT_OPENSELECTEDFILETOEDIT {
                app.open_path(&path);
            } else if let Err(e) = crate::platform::reveal_in_file_manager(&path) {
                app.notify(ctx, format!("Open Containing Folder: {e}"));
            }
        }
        IDM_EDIT_REDACT_SELECTION => {
            let bullet = ctx.input(|i| i.modifiers.shift);
            let mask = if bullet { '●' } else { '█' };
            app.doc().for_each_selection(|d| {
                if d.sel.is_empty() {
                    return;
                }
                let sel = d.sel;
                let text: String = d
                    .selected_text()
                    .chars()
                    .map(|c| if c == '\r' || c == '\n' { c } else { mask })
                    .collect();
                d.replace_range(sel.start(), sel.end(), &text);
                d.select(sel.anchor, sel.caret);
            });
        }
        IDM_EDIT_SEARCHONINTERNET => {
            let doc = app.doc();
            if doc.has_multiple() || doc.sel.is_empty() {
                return true;
            }
            let word = doc.selected_text();
            let url = search_url(app).replace("$(CURRENT_WORD)", &url_encode(&word));
            if let Err(e) = crate::platform::open_url(ctx, &url) {
                app.notify(ctx, format!("Search on Internet: {e}"));
            }
        }
        IDM_EDIT_CHANGESEARCHENGINE => {
            let page = crate::dialogs::PREFERENCE_PAGES
                .iter()
                .position(|(t, _)| *t == "Search Engine")
                .unwrap_or(0);
            let now = ctx.input(|i| i.time);
            app.dialogs.open_preference(page, None, now);
        }
        IDM_EDIT_TOGGLESYSTEMREADONLY => {
            let Some(path) = app.tab().doc.path.clone() else {
                return true;
            };
            if crate::drives::refuses(app, &path) {
                return true;
            }
            crate::drives::forget(&path);
            let result = std::fs::metadata(&path).and_then(|m| {
                let mut p = m.permissions();
                let ro = !p.readonly();
                #[allow(clippy::permissions_set_readonly_false)]
                p.set_readonly(ro);
                std::fs::set_permissions(&path, p).map(|_| ro)
            });
            match result {
                Ok(ro) => {
                    let view = &mut app.tab().view;
                    view.read_only = ro || view.monitoring;
                }
                Err(e) => app
                    .dialogs
                    .message("Changing file read-only attribute failed", e.to_string()),
            }
        }
        IDM_SEARCH_PASTEMARKEDLINES => {
            let tab = app.tab();
            if tab.doc.bookmarks().next().is_some() {
                tab.view.paste_to_bookmarks = true;
                tab.view.focus = true;
                crate::editor::request_paste(ctx);
            }
        }
        _ => return false,
    }
    true
}

/// Called every frame: Paste HTML / RTF Content inserts what the
/// clipboard had once it is there.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if app.special_paste.is_none() {
        return;
    }
    let Some(content) = crate::platform::take_special_paste() else {
        return;
    };
    let html = app.special_paste.take() == Some(true);
    match content {
        Some(text) if !app.tab().view.read_only => {
            let doc = app.doc();
            let sel = doc.sel;
            doc.replace_range(sel.start(), sel.end(), &text);
            app.tab().view.reveal_caret = true;
        }
        Some(_) => app.notify(ctx, "The document is read-only"),
        None => {
            let kind = if html { "HTML" } else { "RTF" };
            app.notify(ctx, format!("The clipboard has no {kind} content"));
        }
    }
}

/// The lines of the selection (the caret's line without one).
fn selection_lines(doc: &Document) -> (usize, usize) {
    let first = doc.line_of(doc.sel.start());
    let mut last = doc.line_of(doc.sel.end());
    if last > first && doc.sel.end() == doc.line_start(last) {
        last -= 1;
    }
    (first, last)
}

/// A line operation on the selected lines, or on all of them without a
/// selection.
fn line_op(app: &mut App, keep_one: bool, f: impl FnOnce(&[String]) -> Option<Vec<String>>) {
    let doc = app.doc();
    let (first, last, whole) = textops::line_scope(doc);
    let lines: Vec<String> = (first..=last).map(|l| doc.line_text(l)).collect();
    let Some(mut out) = f(&lines) else { return };
    if keep_one && whole && out.is_empty() {
        out.push(String::new());
    }
    textops::apply_lines(doc, first, last, &out, !whole);
}

fn sort(app: &mut App, ctx: &egui::Context, id: i32) {
    let (kind, descending) = match id {
        IDM_EDIT_SORTLINES_LEXICOGRAPHIC_ASCENDING => (Sort::Lexicographic, false),
        IDM_EDIT_SORTLINES_LEXICOGRAPHIC_DESCENDING => (Sort::Lexicographic, true),
        IDM_EDIT_SORTLINES_LEXICO_CASE_INSENS_ASCENDING => (Sort::LexicographicIgnoreCase, false),
        IDM_EDIT_SORTLINES_LEXICO_CASE_INSENS_DESCENDING => (Sort::LexicographicIgnoreCase, true),
        IDM_EDIT_SORTLINES_LOCALE_ASCENDING => (Sort::Locale, false),
        IDM_EDIT_SORTLINES_LOCALE_DESCENDING => (Sort::Locale, true),
        IDM_EDIT_SORTLINES_INTEGER_ASCENDING => (Sort::Integer, false),
        IDM_EDIT_SORTLINES_INTEGER_DESCENDING => (Sort::Integer, true),
        IDM_EDIT_SORTLINES_DECIMALCOMMA_ASCENDING => (Sort::DecimalComma, false),
        IDM_EDIT_SORTLINES_DECIMALCOMMA_DESCENDING => (Sort::DecimalComma, true),
        IDM_EDIT_SORTLINES_DECIMALDOT_ASCENDING => (Sort::DecimalDot, false),
        IDM_EDIT_SORTLINES_DECIMALDOT_DESCENDING => (Sort::DecimalDot, true),
        IDM_EDIT_SORTLINES_LENGTH_ASCENDING => (Sort::Length, false),
        IDM_EDIT_SORTLINES_LENGTH_DESCENDING => (Sort::Length, true),
        IDM_EDIT_SORTLINES_REVERSE_ORDER => (Sort::Reverse, false),
        _ => (Sort::Random, false),
    };
    let tab_width = crate::lang_prefs::active_tab_width(app);
    let tab = app.tab();
    let rect = tab.view.rect;
    let doc = &mut tab.doc;
    // a column selection sorts its lines by the selected columns
    let (first, last, cols, whole) = if let Some(r) = rect {
        let lines = r.lines();
        let (a, b) = r.cols();
        let _ = tab_width;
        (*lines.start(), *lines.end(), Some((a, b)), false)
    } else if doc.has_multiple() {
        return;
    } else if doc.sel.is_empty() {
        (0, doc.len_lines().saturating_sub(1), None, true)
    } else {
        let (first, last) = selection_lines(doc);
        if first == last {
            return;
        }
        (first, last, None, false)
    };
    let mut lines: Vec<String> = (first..=last).map(|l| doc.line_text(l)).collect();
    let mut rng = Rng::from_clock();
    match textops::sort_lines(&mut lines, kind, descending, cols, &mut rng) {
        Ok(()) => {
            if rect.is_some() {
                tab.view.rect = None;
                doc.clear_extra_selections();
            }
            textops::apply_lines(doc, first, last, &lines, !whole);
        }
        Err(i) => app.dialogs.message(
            "Sorting Error",
            format!(
                "Unable to perform numeric sorting due to line {}.",
                first + i + 1
            ),
        ),
    }
    let _ = ctx;
}

/// The `langs.xml` name of the current document's language.
fn current_lang(app: &App) -> &'static str {
    crate::lsp::language_of(app, app.active).name
}

/// Preferences > Multi-Instance & Date > Custom format.
fn custom_date_format(app: &App) -> String {
    let page = app.dialogs.preference_page("Multi-Instance & Date");
    let f = page.text("IDC_DATETIMEFORMAT_EDIT");
    if f.trim().is_empty() {
        "yyyy-MM-dd HH:mm:ss".to_string()
    } else {
        f.to_string()
    }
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
const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// `getDateTimeStrFrom`: the Windows date and time pictures (yyyy, MM,
/// dd, HH, mm, ss, tt...) with `secs` local seconds since 1970.
pub fn format_date_time(format: &str, secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, mo, d) = civil_from_days(days);
    let (h, mi, s) = (rem / 3600, rem % 3600 / 60, rem % 60);
    let weekday = (days + 4).rem_euclid(7) as usize; // 1970-01-01 was a Thursday
    let chars: Vec<char> = format.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            // quoted text
            let mut j = i + 1;
            while j < chars.len() && chars[j] != '\'' {
                out.push(chars[j]);
                j += 1;
            }
            i = j + 1;
            continue;
        }
        let mut n = 1;
        while i + n < chars.len() && chars[i + n] == c {
            n += 1;
        }
        let h12 = if h % 12 == 0 { 12 } else { h % 12 };
        let piece = match (c, n) {
            ('y', 1) => (y % 10).to_string(),
            ('y', 2) => format!("{:02}", y % 100),
            ('y', _) => format!("{y:04}"),
            ('M', 1) => mo.to_string(),
            ('M', 2) => format!("{mo:02}"),
            ('M', 3) => MONTHS[mo as usize - 1][..3].to_string(),
            ('M', _) => MONTHS[mo as usize - 1].to_string(),
            ('d', 1) => d.to_string(),
            ('d', 2) => format!("{d:02}"),
            ('d', 3) => DAYS[weekday][..3].to_string(),
            ('d', _) => DAYS[weekday].to_string(),
            ('H', 1) => h.to_string(),
            ('H', _) => format!("{h:02}"),
            ('h', 1) => h12.to_string(),
            ('h', _) => format!("{h12:02}"),
            ('m', 1) => mi.to_string(),
            ('m', _) => format!("{mi:02}"),
            ('s', 1) => s.to_string(),
            ('s', _) => format!("{s:02}"),
            ('t', 1) => (if h < 12 { "A" } else { "P" }).to_string(),
            ('t', _) => (if h < 12 { "AM" } else { "PM" }).to_string(),
            _ => std::iter::repeat_n(c, n).collect(),
        };
        out.push_str(&piece);
        i += n;
    }
    out
}

/// Preferences > Search Engine.
fn search_url(app: &App) -> String {
    let page = app.dialogs.preference_page("Search Engine");
    match page.radio("IDC_SEARCHENGINE_DUCKDUCKGO_RADIO").as_str() {
        "IDC_SEARCHENGINE_GOOGLE_RADIO" => "https://www.google.com/search?q=$(CURRENT_WORD)".into(),
        "IDC_SEARCHENGINE_YAHOO_RADIO" => {
            "https://search.yahoo.com/search?q=$(CURRENT_WORD)".into()
        }
        "IDC_SEARCHENGINE_STACKOVERFLOW_RADIO" => {
            "https://stackoverflow.com/search?q=$(CURRENT_WORD)".into()
        }
        "IDC_SEARCHENGINE_CUSTOM_RADIO" => {
            let url: String = page
                .text("IDC_SEARCHENGINE_EDIT")
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            if url.starts_with("http://") || url.starts_with("https://") {
                url
            } else {
                "https://www.google.com/search?q=$(CURRENT_WORD)".into()
            }
        }
        _ => "https://duckduckgo.com/?q=$(CURRENT_WORD)".into(),
    }
}

fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// `NPPM_GETFILENAMEATCURSOR`: the selection, or the file name around
/// the caret; relative names are taken from the document's folder.
fn file_name_at_cursor(app: &mut App) -> Option<std::path::PathBuf> {
    let doc = &app.tab().doc;
    if doc.has_multiple() {
        return None;
    }
    let name = if doc.sel.is_empty() {
        let line = doc.line_of(doc.sel.caret);
        let text: Vec<char> = doc.line_text(line).chars().collect();
        let col = doc.sel.caret - doc.line_start(line);
        let ok = |c: char| !c.is_whitespace() && !"\"<>|*?'`()[]{},;".contains(c);
        let mut a = col;
        while a > 0 && ok(text[a - 1]) {
            a -= 1;
        }
        let mut b = col;
        while b < text.len() && ok(text[b]) {
            b += 1;
        }
        text[a..b].iter().collect::<String>()
    } else {
        doc.selected_text()
    };
    let name = name.trim().trim_matches('"').to_string();
    if name.is_empty() {
        return None;
    }
    let name = expand_env(&name);
    let path = std::path::PathBuf::from(&name);
    if path.is_absolute() || crate::drives::exists(&path) == Some(true) {
        return Some(path);
    }
    let dir = doc.path.as_ref().and_then(|p| p.parent())?;
    Some(dir.join(path))
}

/// `%VAR%` and `$VAR` / `${VAR}`.
fn expand_env(s: &str) -> String {
    #[cfg(target_arch = "wasm32")]
    {
        s.to_string()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut out = String::new();
        let chars: Vec<char> = s.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if c == '%' {
                if let Some(j) = chars[i + 1..].iter().position(|c| *c == '%') {
                    let name: String = chars[i + 1..i + 1 + j].iter().collect();
                    if let Ok(v) = std::env::var(&name) {
                        out.push_str(&v);
                        i += j + 2;
                        continue;
                    }
                }
            } else if c == '$' {
                let braced = chars.get(i + 1) == Some(&'{');
                let start = i + 1 + braced as usize;
                let len = chars[start..]
                    .iter()
                    .take_while(|c| c.is_alphanumeric() || **c == '_')
                    .count();
                if len > 0 {
                    let name: String = chars[start..start + len].iter().collect();
                    if let Ok(v) = std::env::var(&name) {
                        out.push_str(&v);
                        i = start + len + braced as usize;
                        continue;
                    }
                }
            } else if c == '~' && i == 0 {
                if let Ok(home) = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) {
                    out.push_str(&home);
                    i += 1;
                    continue;
                }
            }
            out.push(c);
            i += 1;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_pictures() {
        // 1985-10-26 16:24:42
        let secs = 499_191_882;
        assert_eq!(
            format_date_time("yyyy-MM-dd HH:mm:ss", secs),
            "1985-10-26 16:24:42"
        );
        assert_eq!(format_date_time("H:m d/M/yyyy", secs), "16:24 26/10/1985");
        assert_eq!(
            format_date_time("MMM d, yyyy  tt h:m", secs),
            "Oct 26, 1985  PM 4:24"
        );
        assert_eq!(format_date_time("dddd 'at' HH", secs), "Saturday at 16");
    }

    #[test]
    fn encodes() {
        assert_eq!(url_encode("a b&c"), "a+b%26c");
    }
}
