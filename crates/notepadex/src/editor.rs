//! The text editing widget (the role Scintilla plays in Notepad++).

use egui::{
    pos2, vec2, Align2, Color32, Event, EventFilter, FontId, Key, Modifiers, Rect, ScrollArea,
    Sense, Stroke, Ui, ViewportCommand,
};
use nex_core::Document;

// Default colours of the Notepad++ "Default (stylers.xml)" theme.
const BOOKMARK: Color32 = Color32::from_rgb(0x40, 0x60, 0xE0);

/// Per-document view state.
#[derive(Debug, Clone, Default)]
pub struct ViewState {
    /// Column the caret wants to be in while moving vertically.
    pub desired_col: Option<usize>,
    /// Scroll the caret into view on the next frame.
    pub reveal_caret: bool,
    /// Widest line seen so far, in columns (tracks the scroll width the
    /// way Scintilla does).
    pub max_cols: usize,
    pub focus: bool,
    /// On a phone or tablet: a finger on the text scrolls it, a tap places
    /// the caret and a long press selects a word.
    pub touch: bool,
    /// Overtype mode (Insert key): typed characters replace the next one.
    pub overtype: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct EditorSettings {
    pub font_size: f32,
    pub tab_width: usize,
    pub auto_indent: bool,
    /// View > Show Symbol: spaces and tabs / line endings.
    pub show_whitespace: bool,
    pub show_eol: bool,
    /// View > Show Symbol > Show Indent Guide.
    pub indent_guides: bool,
    pub colors: crate::theme::EditorColors,
}

/// Visual column of char offset `offset` in `line`, expanding tabs.
pub fn col_of(line: &str, offset: usize, tab: usize) -> usize {
    let mut col = 0;
    for c in line.chars().take(offset) {
        col = if c == '\t' {
            (col / tab + 1) * tab
        } else {
            col + 1
        };
    }
    col
}

/// Char offset in `line` nearest to visual column `col`.
pub fn offset_at_col(line: &str, col: usize, tab: usize) -> usize {
    let mut cur = 0;
    for (i, c) in line.chars().enumerate() {
        let next = if c == '\t' {
            (cur / tab + 1) * tab
        } else {
            cur + 1
        };
        if col < next {
            return if col - cur > (next - cur) / 2 {
                i + 1
            } else {
                i
            };
        }
        cur = next;
    }
    line.chars().count()
}

fn expand_tabs(line: &str, tab: usize) -> String {
    if !line.contains('\t') {
        return line.to_string();
    }
    let mut out = String::with_capacity(line.len() + 8);
    let mut col = 0;
    for c in line.chars() {
        if c == '\t' {
            let next = (col / tab + 1) * tab;
            out.extend(std::iter::repeat_n(' ', next - col));
            col = next;
        } else {
            out.push(c);
            col += 1;
        }
    }
    out
}

fn caret_line_col(doc: &Document, tab: usize) -> (usize, usize) {
    let line = doc.line_of(doc.sel.caret);
    let text = doc.line_text(line);
    (
        line,
        col_of(&text, doc.sel.caret - doc.line_start(line), tab),
    )
}

fn move_vertical(doc: &mut Document, view: &mut ViewState, delta: isize, extend: bool, tab: usize) {
    let (line, col) = caret_line_col(doc, tab);
    let want = *view.desired_col.get_or_insert(col);
    let last = doc.len_lines() - 1;
    let target = (line as isize + delta).clamp(0, last as isize) as usize;
    let pos = if target == line && delta < 0 && line == 0 {
        0
    } else if target == line && delta > 0 && line == last {
        doc.len_chars()
    } else {
        doc.line_start(target) + offset_at_col(&doc.line_text(target), want, tab)
    };
    let keep = view.desired_col;
    doc.set_caret(pos, extend);
    view.desired_col = keep;
}

/// Home key: toggles between the first non-blank character and column 0.
fn smart_home(doc: &Document) -> usize {
    let line = doc.line_of(doc.sel.caret);
    let start = doc.line_start(line);
    let indent = doc
        .line_text(line)
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .count();
    if doc.sel.caret == start + indent {
        start
    } else {
        start + indent
    }
}

/// Indents or unindents the selected lines (Tab / Shift+Tab).
pub fn indent_lines(doc: &mut Document, outdent: bool, tab: usize) {
    let first = doc.line_of(doc.sel.start());
    let mut last = doc.line_of(doc.sel.end());
    if last > first && doc.sel.end() == doc.line_start(last) {
        last -= 1;
    }
    doc.begin_undo_group();
    for line in first..=last {
        let start = doc.line_start(line);
        if outdent {
            let text = doc.line_text(line);
            let n = if text.starts_with('\t') {
                1
            } else {
                text.chars().take(tab).take_while(|c| *c == ' ').count()
            };
            doc.replace_range(start, start + n, "");
        } else if doc.line_end(line) > start {
            doc.replace_range(start, start, "\t");
        }
    }
    doc.end_undo_group();
    let a = doc.line_start(first);
    let b = if last + 1 < doc.len_lines() {
        doc.line_start(last + 1)
    } else {
        doc.len_chars()
    };
    doc.select(a, b);
}

/// Handles one key press. Returns true when the key was used.
fn handle_key(
    doc: &mut Document,
    view: &mut ViewState,
    key: Key,
    m: Modifiers,
    page: isize,
    s: &EditorSettings,
) -> bool {
    let tab = s.tab_width;
    let ctrl = m.command || m.ctrl;
    let shift = m.shift;
    if m.alt {
        return false;
    }
    let mut vertical = false;
    match key {
        Key::ArrowLeft => {
            let p = if ctrl {
                doc.word_left(doc.sel.caret)
            } else if !shift && !doc.sel.is_empty() {
                doc.sel.start()
            } else {
                doc.prev_pos(doc.sel.caret)
            };
            doc.set_caret(p, shift);
        }
        Key::ArrowRight => {
            let p = if ctrl {
                doc.word_right(doc.sel.caret)
            } else if !shift && !doc.sel.is_empty() {
                doc.sel.end()
            } else {
                doc.next_pos(doc.sel.caret)
            };
            doc.set_caret(p, shift);
        }
        Key::ArrowUp if !ctrl => {
            move_vertical(doc, view, -1, shift, tab);
            vertical = true;
        }
        Key::ArrowDown if !ctrl => {
            move_vertical(doc, view, 1, shift, tab);
            vertical = true;
        }
        Key::PageUp if !ctrl => {
            move_vertical(doc, view, -page, shift, tab);
            vertical = true;
        }
        Key::PageDown if !ctrl => {
            move_vertical(doc, view, page, shift, tab);
            vertical = true;
        }
        Key::Home => {
            let p = if ctrl { 0 } else { smart_home(doc) };
            doc.set_caret(p, shift);
        }
        Key::End => {
            let p = if ctrl {
                doc.len_chars()
            } else {
                doc.line_end(doc.line_of(doc.sel.caret))
            };
            doc.set_caret(p, shift);
        }
        Key::Backspace => {
            if ctrl && doc.sel.is_empty() {
                let p = doc.sel.caret;
                doc.replace_range(doc.word_left(p), p, "");
            } else {
                doc.delete_back();
            }
        }
        Key::Delete if !shift => {
            if ctrl && doc.sel.is_empty() {
                let p = doc.sel.caret;
                doc.replace_range(p, doc.word_right(p), "");
            } else {
                doc.delete_forward();
            }
        }
        Key::Enter if !ctrl => doc.new_line(s.auto_indent),
        Key::Tab if !ctrl => {
            let multi = doc.line_of(doc.sel.start()) != doc.line_of(doc.sel.end());
            if multi || shift {
                indent_lines(doc, shift, tab);
            } else {
                doc.insert("\t");
            }
        }
        Key::Insert if !ctrl && !shift => view.overtype = !view.overtype,
        Key::A if ctrl && !shift => doc.select_all(),
        // SCI_SELECTIONDUPLICATE: the selection, or the line without one
        Key::D if ctrl && !shift => {
            if doc.sel.is_empty() {
                let caret = doc.sel.caret;
                let line = doc.line_of(caret);
                let end = doc.line_end(line);
                let copy = format!("{}{}", doc.eol.as_str(), doc.line_text(line));
                doc.replace_range(end, end, &copy);
                doc.set_caret(caret, false);
            } else {
                let (sel, text) = (doc.sel, doc.selected_text());
                doc.replace_range(sel.end(), sel.end(), &text);
                doc.select(sel.anchor, sel.caret);
            }
        }
        Key::Z if ctrl && !shift => {
            doc.undo();
        }
        Key::Y if ctrl && !shift => {
            doc.redo();
        }
        Key::Z if ctrl && shift => {
            doc.redo();
        }
        _ => return false,
    }
    if !vertical {
        view.desired_col = None;
    }
    true
}

/// Width of a line's leading whitespace in columns; `None` for a line of
/// nothing but whitespace.
pub fn indent_cols(line: &str, tab: usize) -> Option<usize> {
    let lead = line.chars().take_while(|c| *c == ' ' || *c == '\t').count();
    (lead < line.chars().count()).then(|| col_of(line, lead, tab))
}

/// How far the indent guides of `line` reach, in columns. An empty line
/// continues the guides of its neighbours (Scintilla's "look both" mode),
/// so the guides of a block are not interrupted.
pub fn guide_extent(doc: &Document, line: usize, tab: usize) -> usize {
    if let Some(cols) = indent_cols(&doc.line_text(line), tab) {
        return cols;
    }
    const REACH: usize = 200;
    let before = (line.saturating_sub(REACH)..line)
        .rev()
        .find_map(|l| indent_cols(&doc.line_text(l), tab));
    let after = (line + 1..doc.len_lines().min(line + 1 + REACH))
        .find_map(|l| indent_cols(&doc.line_text(l), tab));
    before.unwrap_or(0).max(after.unwrap_or(0))
}

/// Shows the editor for `doc`, filling the available space.
pub fn show(
    ui: &mut Ui,
    doc: &mut Document,
    view: &mut ViewState,
    s: &EditorSettings,
    id: egui::Id,
    context_menu: impl FnOnce(&mut Ui),
) {
    let k = s.colors;
    let font = FontId::monospace(s.font_size);
    let (char_w, row_h) = ui.fonts_mut(|f| (f.glyph_width(&font, 'm'), f.row_height(&font)));
    let row_h = row_h.ceil();
    let tab = s.tab_width.max(1);

    let lines = doc.len_lines();
    let digits = lines.to_string().len().max(1);
    // Line-number margin plus the bookmark and fold margins of Notepad++.
    let number_w = (digits as f32 * char_w + 8.0).ceil();
    let gutter_w = number_w + 16.0 + 14.0;
    let text_left = gutter_w + 2.0;

    let outer = ui.available_rect_before_wrap();
    ui.painter().rect_filled(outer, 0.0, k.bg);
    let page_rows = ((outer.height() / row_h) as isize - 1).max(1);

    // ---- keyboard --------------------------------------------------------
    let had_focus = ui.memory(|m| m.has_focus(id));
    if view.focus {
        ui.memory_mut(|m| m.request_focus(id));
        view.focus = false;
    }
    if had_focus {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: false,
                },
            );
        });
        let events = ui.input(|i| i.events.clone());
        let before = (doc.sel, doc.len_chars(), doc.can_undo(), doc.can_redo());
        for ev in events {
            match ev {
                Event::Text(t) => {
                    let m = ui.input(|i| i.modifiers);
                    if !(m.ctrl || m.command) || m.alt {
                        if view.overtype && doc.sel.is_empty() {
                            // replace as many characters as are typed, but
                            // never the line ending
                            let caret = doc.sel.caret;
                            let end = doc.line_end(doc.line_of(caret));
                            let over = (caret + t.chars().count()).min(end);
                            doc.select(caret, over);
                        }
                        doc.type_text(&t);
                        view.desired_col = None;
                    }
                }
                Event::Copy => {
                    if !doc.sel.is_empty() {
                        ui.ctx().copy_text(doc.selected_text());
                    }
                }
                Event::Cut => {
                    if !doc.sel.is_empty() {
                        ui.ctx().copy_text(doc.selected_text());
                        doc.insert("");
                    }
                }
                // Text composed by an input method or an on-screen keyboard.
                Event::Ime(egui::ImeEvent::Commit(t)) => {
                    doc.type_text(&t);
                    view.desired_col = None;
                }
                Event::Paste(t) => {
                    doc.insert(&t);
                    view.desired_col = None;
                }
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    handle_key(doc, view, key, modifiers, page_rows, s);
                }
                _ => {}
            }
        }
        if before != (doc.sel, doc.len_chars(), doc.can_undo(), doc.can_redo()) {
            view.reveal_caret = true;
        }
    }

    // ---- layout ----------------------------------------------------------
    let content_w = text_left + (view.max_cols + 8) as f32 * char_w;
    let content_h = lines as f32 * row_h;
    let reveal = if view.reveal_caret {
        Some(caret_line_col(doc, tab))
    } else {
        None
    };
    view.reveal_caret = false;

    let area = ScrollArea::both().id_salt(id).auto_shrink([false, false]);
    area.show_viewport(ui, |ui, viewport| {
        ui.set_min_size(vec2(
            content_w.max(viewport.width()),
            content_h.max(viewport.height()),
        ));
        let origin = ui.min_rect().min;
        let clip = ui.clip_rect();
        let painter = ui.painter().clone();

        if let Some((line, col)) = reveal {
            let x = origin.x + text_left + col as f32 * char_w;
            let y = origin.y + line as f32 * row_h;
            let left = if x - 4.0 * char_w < clip.left() + gutter_w {
                x - text_left - 4.0 * char_w
            } else {
                x - 4.0 * char_w
            };
            let target = Rect::from_min_max(
                pos2(left.max(origin.x), y),
                pos2(x + 4.0 * char_w, y + row_h),
            );
            ui.scroll_to_rect(target, None);
        }

        let first = ((viewport.top() / row_h).floor().max(0.0) as usize).min(lines - 1);
        let last = ((viewport.bottom() / row_h).ceil() as usize).min(lines);
        let (sel_a, sel_b) = (doc.sel.start(), doc.sel.end());
        let caret = doc.sel.caret;
        let caret_line = doc.line_of(caret);

        // ---- mouse -------------------------------------------------------
        let sense = if view.touch {
            // the scroll area takes the drag
            Sense::click()
        } else {
            Sense::click_and_drag()
        };
        let resp = ui.interact(clip, id, sense);
        resp.context_menu(context_menu);
        let hit = |p: egui::Pos2, doc: &Document| -> usize {
            let line =
                (((p.y - origin.y) / row_h).floor().max(0.0) as usize).min(doc.len_lines() - 1);
            let col = ((p.x - origin.x - text_left) / char_w + 0.5)
                .floor()
                .max(0.0) as usize;
            let text = doc.line_text(line);
            // offset_at_col rounds within tabs; plain cells were rounded above
            let mut cur = 0;
            let mut off = text.chars().count();
            for (i, c) in text.chars().enumerate() {
                let next = if c == '\t' {
                    (cur / tab + 1) * tab
                } else {
                    cur + 1
                };
                if col < next {
                    off = if c == '\t' && col - cur > (next - cur) / 2 {
                        i + 1
                    } else {
                        i
                    };
                    break;
                }
                cur = next;
            }
            doc.line_start(line) + off
        };
        let in_margin = |p: egui::Pos2| p.x < clip.left() + gutter_w;
        let hover = resp.hover_pos();
        if hover.is_some_and(|p| !in_margin(p)) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
        }
        let margin_click = resp.interact_pointer_pos().filter(|p| in_margin(*p));
        if let Some(p) = margin_click {
            // a click in the bookmark margin toggles the line's bookmark
            if resp.clicked() && p.x >= clip.left() + number_w {
                let line =
                    (((p.y - origin.y) / row_h).floor().max(0.0) as usize).min(doc.len_lines() - 1);
                doc.toggle_bookmark(line);
            }
        } else if let Some(p) = resp.interact_pointer_pos() {
            let shift = ui.input(|i| i.modifiers.shift);
            if view.touch && resp.long_touched() {
                let (a, b) = doc.word_at(hit(p, doc));
                doc.select(a, b);
            } else if resp.triple_clicked() {
                let line = doc.line_of(hit(p, doc));
                let end = if line + 1 < doc.len_lines() {
                    doc.line_start(line + 1)
                } else {
                    doc.len_chars()
                };
                doc.select(doc.line_start(line), end);
            } else if resp.double_clicked() {
                let (a, b) = doc.word_at(hit(p, doc));
                doc.select(a, b);
            } else if resp.drag_started() || resp.clicked() {
                let pos = hit(p, doc);
                doc.set_caret(pos, shift);
                view.desired_col = None;
            } else if resp.dragged() {
                let pos = hit(p, doc);
                doc.set_caret(pos, true);
                view.desired_col = None;
                if p.y < clip.top() || p.y > clip.bottom() {
                    view.reveal_caret = true;
                }
            }
        }
        if resp.clicked() || resp.drag_started() || resp.long_touched() {
            ui.memory_mut(|m| m.request_focus(id));
        }
        let focused = ui.memory(|m| m.has_focus(id));

        // ---- text --------------------------------------------------------
        let mut guides = egui::Mesh::default();
        for line in first..last {
            let y = origin.y + line as f32 * row_h;
            let start = doc.line_start(line);
            let text = doc.line_text(line);
            let len = text.chars().count();
            let cols = col_of(&text, len, tab);
            view.max_cols = view.max_cols.max(cols);

            if line == caret_line {
                painter.rect_filled(
                    Rect::from_min_max(pos2(clip.left(), y), pos2(clip.right(), y + row_h)),
                    0.0,
                    k.current_line,
                );
            }
            if sel_a != sel_b && sel_a <= start + len && sel_b >= start {
                let a = col_of(&text, sel_a.saturating_sub(start).min(len), tab);
                let mut b = col_of(&text, (sel_b - start).min(len), tab) as f32;
                if sel_b > start + len {
                    b += 1.0; // the line ending is selected too
                }
                let x0 = origin.x + text_left + a as f32 * char_w;
                let x1 = origin.x + text_left + b * char_w;
                painter.rect_filled(
                    Rect::from_min_max(pos2(x0, y), pos2(x1, y + row_h)),
                    0.0,
                    k.selection,
                );
            }
            if s.indent_guides {
                // a dotted line at every indent level inside the indent
                let extent = guide_extent(doc, line, tab);
                let mut col = tab;
                while col < extent {
                    let x = (origin.x + text_left + col as f32 * char_w).round();
                    // Dots on whole pixels, in the same phase on every row.
                    // They go out as one mesh: the tessellator smooths
                    // shapes this small away.
                    let mut dot = y.round() + (y - origin.y).round() % 2.0;
                    while dot < y + row_h {
                        guides.add_colored_rect(
                            Rect::from_min_size(pos2(x, dot), vec2(1.0, 1.0)),
                            k.indent_guide,
                        );
                        dot += 2.0;
                    }
                    col += tab;
                }
            }
            if !text.is_empty() {
                painter.text(
                    pos2(origin.x + text_left, y),
                    Align2::LEFT_TOP,
                    expand_tabs(&text, tab),
                    font.clone(),
                    k.fg,
                );
            }
        }

        if !guides.is_empty() {
            painter.add(guides);
        }

        // ---- whitespace and line endings (View > Show Symbol) ------------
        if s.show_whitespace || s.show_eol {
            let ws = Stroke::new(1.0, k.whitespace);
            for line in first..last {
                let y = origin.y + line as f32 * row_h;
                let text = doc.line_text(line);
                let mut col = 0;
                if s.show_whitespace {
                    for c in text.chars() {
                        let x = origin.x + text_left + col as f32 * char_w;
                        if c == ' ' {
                            painter.circle_filled(
                                pos2(x + char_w / 2.0, y + row_h / 2.0),
                                1.1,
                                k.whitespace,
                            );
                            col += 1;
                        } else if c == '\t' {
                            let next = (col / tab + 1) * tab;
                            let x1 = origin.x + text_left + next as f32 * char_w - 2.0;
                            let m = y + row_h / 2.0;
                            painter.line_segment([pos2(x + 2.0, m), pos2(x1, m)], ws);
                            painter.line_segment([pos2(x1 - 3.0, m - 3.0), pos2(x1, m)], ws);
                            painter.line_segment([pos2(x1 - 3.0, m + 3.0), pos2(x1, m)], ws);
                            col = next;
                        } else {
                            col += 1;
                        }
                    }
                } else {
                    col = col_of(&text, text.chars().count(), tab);
                }
                if s.show_eol {
                    let (a, b) = (
                        doc.line_end(line),
                        doc.line_start(line) + doc.rope().line(line).len_chars(),
                    );
                    let label = match doc.slice(a, b).as_str() {
                        "\r\n" => "CRLF",
                        "\n" => "LF",
                        "\r" => "CR",
                        _ => "",
                    };
                    if !label.is_empty() {
                        let small = FontId::monospace((s.font_size * 0.7).max(7.0));
                        let x = origin.x + text_left + col as f32 * char_w + 2.0;
                        let galley =
                            painter.layout_no_wrap(label.to_string(), small, Color32::WHITE);
                        let r = Rect::from_min_size(
                            pos2(x, y + (row_h - galley.size().y) / 2.0 - 1.0),
                            galley.size() + egui::vec2(4.0, 2.0),
                        );
                        painter.rect_filled(r, 3.0, Color32::from_rgb(0x60, 0x60, 0x60));
                        painter.galley(r.min + egui::vec2(2.0, 1.0), galley, Color32::WHITE);
                    }
                }
            }
        }

        // ---- matching braces ------------------------------------------------
        if let Some(brace) = doc.brace_near(caret) {
            let other = doc.matching_brace(brace);
            // red for a matched pair, dark red for a brace without partner
            let colour = if other.is_some() {
                k.brace
            } else {
                k.bad_brace
            };
            for pos in [Some(brace), other].into_iter().flatten() {
                let line = doc.line_of(pos);
                if !(first..last).contains(&line) {
                    continue;
                }
                let text = doc.line_text(line);
                let col = col_of(&text, pos - doc.line_start(line), tab);
                let x = origin.x + text_left + col as f32 * char_w;
                let y = origin.y + line as f32 * row_h;
                let cell = Rect::from_min_size(pos2(x, y), egui::vec2(char_w, row_h));
                let bg = if line == caret_line {
                    k.current_line
                } else {
                    k.bg
                };
                painter.rect_filled(cell, 0.0, bg);
                let ch = doc.slice(pos, pos + 1);
                // drawn twice, one pixel apart: the bold of the brace style
                painter.text(pos2(x, y), Align2::LEFT_TOP, &ch, font.clone(), colour);
                painter.text(
                    pos2(x + 0.6, y),
                    Align2::LEFT_TOP,
                    &ch,
                    font.clone(),
                    colour,
                );
            }
        }

        // ---- caret -------------------------------------------------------
        if focused {
            // Tell the platform that text is being edited here and where
            // the caret is: input methods open next to it, and a phone
            // shows its keyboard.
            let col = col_of(
                &doc.line_text(caret_line),
                caret - doc.line_start(caret_line),
                tab,
            );
            let x = origin.x + text_left + col as f32 * char_w;
            let y = origin.y + caret_line as f32 * row_h;
            let cursor = Rect::from_min_max(pos2(x, y), pos2(x + 1.0, y + row_h));
            ui.output_mut(|o| {
                o.ime = Some(egui::output::IMEOutput {
                    purpose: egui::IMEPurpose::Normal,
                    rect: clip,
                    cursor_rect: cursor.intersect(clip),
                    should_interrupt_composition: false,
                });
            });
        }
        if focused && (first..last).contains(&caret_line) {
            let t = ui.input(|i| i.time);
            let on = (t * 1000.0) as u64 % 1200 < 600;
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
            if on {
                let col = col_of(
                    &doc.line_text(caret_line),
                    caret - doc.line_start(caret_line),
                    tab,
                );
                let x = (origin.x + text_left + col as f32 * char_w).round();
                let y = origin.y + caret_line as f32 * row_h;
                if view.overtype {
                    // overtype shows a bar under the character
                    painter.line_segment(
                        [pos2(x, y + row_h - 1.0), pos2(x + char_w, y + row_h - 1.0)],
                        Stroke::new(2.0, k.caret),
                    );
                } else {
                    painter
                        .line_segment([pos2(x, y), pos2(x, y + row_h)], Stroke::new(1.0, k.caret));
                }
            }
        }

        // ---- margins (stay put while scrolling horizontally) -------------
        let gx = clip.left();
        painter.rect_filled(
            Rect::from_min_max(
                pos2(gx, clip.top()),
                pos2(gx + number_w + 16.0, clip.bottom()),
            ),
            0.0,
            k.margin_bg,
        );
        painter.rect_filled(
            Rect::from_min_max(
                pos2(gx + number_w + 16.0, clip.top()),
                pos2(gx + gutter_w, clip.bottom()),
            ),
            0.0,
            k.fold_margin,
        );
        for line in first..last {
            let y = origin.y + line as f32 * row_h;
            painter.text(
                pos2(gx + number_w - 4.0, y),
                Align2::RIGHT_TOP,
                (line + 1).to_string(),
                font.clone(),
                k.margin_fg,
            );
            if doc.has_bookmark(line) {
                let c = pos2(gx + number_w + 8.0, y + row_h / 2.0);
                let r = (row_h / 2.0 - 2.0).min(6.0);
                painter.circle_filled(c, r, BOOKMARK);
                painter.circle_filled(
                    c + egui::vec2(-r * 0.3, -r * 0.3),
                    r * 0.3,
                    Color32::from_rgb(0xC8, 0xD8, 0xFF),
                );
                painter.circle_stroke(c, r, Stroke::new(1.0, Color32::from_rgb(0x20, 0x30, 0x90)));
            }
        }
    });
}

/// Asks the platform for the clipboard content; it arrives as a paste
/// event on the next frame.
pub fn request_paste(ctx: &egui::Context) {
    ctx.send_viewport_cmd(ViewportCommand::RequestPaste);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indent_guides_follow_the_block() {
        assert_eq!(indent_cols("    x", 4), Some(4));
        assert_eq!(indent_cols("\t  x", 4), Some(6));
        assert_eq!(indent_cols("x", 4), Some(0));
        assert_eq!(indent_cols("   ", 4), None);
        assert_eq!(indent_cols("", 4), None);

        let doc = Document::from_bytes(b"a {\n        b\n\n    c\n}\n");
        assert_eq!(guide_extent(&doc, 0, 4), 0);
        assert_eq!(guide_extent(&doc, 1, 4), 8);
        // the empty line takes the deeper of its neighbours
        assert_eq!(guide_extent(&doc, 2, 4), 8);
        assert_eq!(guide_extent(&doc, 3, 4), 4);
        assert_eq!(guide_extent(&doc, 5, 4), 0);
    }
}
