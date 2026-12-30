//! Completion lists, user lists and call tips Notepad++ plugins open
//! (`SCI_AUTOCSHOW`, `SCI_USERLISTSHOW`, `SCI_CALLTIPSHOW`).
//!
//! Scintilla puts them in windows of their own; here the editor draws them
//! over the text. What opens and closes them, which entry a typed word
//! selects and what plugins are told follows `ScintillaBase`,
//! `AutoComplete` and `CallTip` of Scintilla 5.
//!
//! The settings belong to the view ([`Settings`], [`TipSettings`] in
//! [`super::sci::ViewExtra`]); what is open is in the state of the tab
//! ([`Popups`] in [`ViewState`]), where the editor finds it. The editor
//! cannot call plugins: what they must hear waits in [`Popups::notices`],
//! and a chosen entry in [`Popups::accept`], until [`super::settle`].

use super::msgs::*;
use super::sci::{c_str, MarkerImage, Sci};
use crate::editor::ViewState;
use egui::{pos2, vec2, Align2, Color32, FontId, Key, Modifiers, Pos2, Rect, Stroke, Ui};
use nex_core::Document;
use std::cmp::Ordering;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

/// `SC_AUTOCOMPLETE_SELECT_FIRST_ITEM` of `SCI_AUTOCSETOPTIONS`.
const SELECT_FIRST_ITEM: isize = 2;
const SC_ORDER_PERFORMSORT: isize = 1;
const SC_ORDER_CUSTOM: isize = 2;
const SC_MULTIAUTOC_ONCE: isize = 0;
const SC_MULTIAUTOC_EACH: isize = 1;
/// `SC_ELEMENT_LIST`, `_BACK`, `_SELECTED` and `_SELECTED_BACK`.
const ELEMENT_LIST: usize = 0;

/// The `SCI_AUTOCSET...` settings of a view.
#[derive(Debug, Clone)]
pub struct Settings {
    pub separator: u8,
    pub type_separator: u8,
    /// `SCI_AUTOCSTOPS`: characters that close the list.
    pub stops: Vec<u8>,
    /// `SCI_AUTOCSETFILLUPS`: characters that choose the selected entry.
    pub fill_ups: Vec<u8>,
    pub ignore_case: bool,
    /// `SC_CASEINSENSITIVEBEHAVIOUR_IGNORECASE`: no entry of the exact
    /// case is looked for.
    pub case_behaviour: isize,
    pub choose_single: bool,
    pub cancel_at_start: bool,
    pub auto_hide: bool,
    pub drop_rest: bool,
    pub multi: isize,
    pub order: isize,
    pub options: isize,
    /// In characters; 0: as wide as the widest entry.
    pub max_width: isize,
    /// Rows shown at once.
    pub max_height: isize,
    pub style: isize,
    /// In percent.
    pub image_scale: isize,
    /// `SCI_REGISTERIMAGE`, `SCI_REGISTERRGBAIMAGE`, by type.
    pub images: HashMap<i32, Arc<MarkerImage>>,
}

impl Default for Settings {
    /// Scintilla's, but for `multi`, which Notepad++ sets.
    fn default() -> Self {
        Settings {
            separator: b' ',
            type_separator: b'?',
            stops: Vec::new(),
            fill_ups: Vec::new(),
            ignore_case: false,
            case_behaviour: 0,
            choose_single: false,
            cancel_at_start: true,
            auto_hide: true,
            drop_rest: false,
            multi: SC_MULTIAUTOC_EACH,
            order: 0,
            options: 0,
            max_width: 0,
            max_height: 9,
            style: STYLE_DEFAULT as isize,
            image_scale: 100,
            images: HashMap::new(),
        }
    }
}

/// The `SCI_CALLTIPSET...` settings of a view; colours are 0xBBGGRR.
#[derive(Debug, Clone, Default)]
pub struct TipSettings {
    pub back: Option<u32>,
    pub fore: Option<u32>,
    pub highlight: Option<u32>,
    /// `SCI_CALLTIPUSESTYLE`: the colours of `STYLE_CALLTIP`, and the tab
    /// width in pixels.
    pub use_style: bool,
    pub tab: i32,
    pub above: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub text: String,
    /// The number after the type separator (`word?2`).
    pub image: Option<i32>,
}

/// An open list.
#[derive(Debug, Clone)]
pub struct List {
    /// 0 for a completion list, else the number of the user list.
    pub kind: i32,
    /// Where the word being completed starts and where the caret was when
    /// the list opened, in chars.
    pub word_start: usize,
    pub opened_at: usize,
    pub items: Vec<Item>,
    /// The entries in the order the search for a word needs.
    sorted: Vec<usize>,
    pub selected: Option<usize>,
    pub settings: Settings,
    /// Colours of the text, background, selected text and its background
    /// (`SC_ELEMENT_LIST`...).
    pub colours: [Option<u32>; 4],
    /// Columns of the widest entry.
    columns: usize,
    /// The selection moved: bring it into view.
    reveal: bool,
}

/// An open call tip.
#[derive(Debug, Clone)]
pub struct Tip {
    /// The position it points at, in chars.
    pub at: usize,
    /// `SCI_CALLTIPPOSSTART`: where the caret was; deleting back to it
    /// closes the tip.
    pub start: usize,
    pub text: String,
    /// `SCI_CALLTIPSETHLT`, bytes of `text`.
    pub highlight: (usize, usize),
    pub settings: TipSettings,
}

/// Something plugins are told (`SCN_...`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Notice {
    pub code: u32,
    pub position: isize,
    pub text: Option<String>,
    pub list_type: i32,
    pub ch: i32,
    /// `SC_AC_...`.
    pub method: u32,
}

impl Notice {
    fn bare(code: u32) -> Notice {
        Notice {
            code,
            ..Default::default()
        }
    }
}

/// The selected entry was chosen: how (`SC_AC_...`), and the fill-up
/// character that did it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Accept {
    pub method: u32,
    pub ch: i32,
}

/// What plugins opened over a view.
#[derive(Debug, Clone, Default)]
pub struct Popups {
    pub list: Option<List>,
    pub tip: Option<Tip>,
    pub notices: VecDeque<Notice>,
    pub accept: Option<Accept>,
    /// Input that came after an entry was chosen: it waits for the entry
    /// to be written.
    pub held: Vec<egui::Event>,
    /// The editor had the keyboard since the popup opened.
    focused: bool,
    /// Where the popups were drawn.
    areas: [Option<Rect>; 2],
}

/// What a key did to the popups.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum KeyUse {
    /// The editor does with it what it does.
    Pass,
    /// Taken.
    Used,
    /// The editor deletes, then calls [`Popups::deleted`].
    Deletes,
}

fn compare(a: &[u8], b: &[u8], ignore_case: bool) -> Ordering {
    if ignore_case {
        let up = |s: &[u8]| s.to_ascii_uppercase();
        up(a).cmp(&up(b))
    } else {
        a.cmp(b)
    }
}

/// `strncmp(word, item, strlen(word))`.
fn compare_start(word: &str, item: &str, ignore_case: bool) -> Ordering {
    let (w, i) = (word.as_bytes(), item.as_bytes());
    compare(w, &i[..w.len().min(i.len())], ignore_case)
}

/// The entries of a list as plugins write it: `one?1 two three?2`.
fn parse(list: &[u8], s: &Settings) -> Vec<Item> {
    list.split(|&b| b == s.separator)
        .map(|part| {
            let at = part.iter().rposition(|&b| b == s.type_separator);
            let (text, number) = match at {
                Some(i) => (&part[..i], std::str::from_utf8(&part[i + 1..]).ok()),
                None => (part, None),
            };
            Item {
                text: String::from_utf8_lossy(text).into_owned(),
                image: number.and_then(|n| n.trim().parse().ok()),
            }
        })
        .collect()
}

impl List {
    fn new(kind: i32, word_start: usize, opened_at: usize, list: &[u8], s: &Settings) -> List {
        let mut items = parse(list, s);
        let mut sorted: Vec<usize> = (0..items.len()).collect();
        let by = |a: &Item, b: &Item| compare(a.text.as_bytes(), b.text.as_bytes(), s.ignore_case);
        if s.order == SC_ORDER_PERFORMSORT {
            items.sort_by(by);
        } else if s.order == SC_ORDER_CUSTOM {
            sorted.sort_by(|&a, &b| by(&items[a], &items[b]));
        }
        let columns = items
            .iter()
            .map(|i| crate::editor::col_of(&i.text, i.text.chars().count(), 1))
            .max()
            .unwrap_or(0);
        List {
            kind,
            word_start,
            opened_at,
            items,
            sorted,
            selected: None,
            settings: s.clone(),
            colours: [None; 4],
            columns,
            reveal: true,
        }
    }

    pub fn selected_text(&self) -> Option<&str> {
        Some(self.items.get(self.selected?)?.text.as_str())
    }

    /// The entry `AutoComplete::Select` finds for `word`: a binary search,
    /// so a list out of order gives what it gives in Scintilla.
    fn find(&self, word: &str) -> Option<usize> {
        let ignore = self.settings.ignore_case;
        let item = |i: usize| self.items[self.sorted[i]].text.as_str();
        let n = self.sorted.len();
        let (mut start, mut end) = (0, n);
        while start < end {
            let mut pivot = (start + end - 1) / 2;
            match compare_start(word, item(pivot), ignore) {
                Ordering::Less => end = pivot,
                Ordering::Greater => start = pivot + 1,
                Ordering::Equal => {
                    while pivot > start && compare_start(word, item(pivot - 1), ignore).is_eq() {
                        pivot -= 1;
                    }
                    let mut found = pivot;
                    if ignore && self.settings.case_behaviour == 0 {
                        found = (pivot..end)
                            .take_while(|&i| compare_start(word, item(i), true).is_eq())
                            .find(|&i| item(i).starts_with(word))
                            .unwrap_or(pivot);
                    }
                    if self.settings.order == SC_ORDER_CUSTOM {
                        // the first of the matches in the plugin's order
                        for i in found + 1..end {
                            if compare_start(word, item(i), true).is_ne() {
                                break;
                            }
                            if self.sorted[i] < self.sorted[found] && item(i).starts_with(word) {
                                found = i;
                            }
                        }
                    }
                    return Some(self.sorted[found]);
                }
            }
        }
        None
    }
}

impl Popups {
    /// Whether [`super::settle`] has something to do.
    pub fn waiting(&self) -> bool {
        self.accept.is_some() || !self.notices.is_empty()
    }

    fn select(&mut self, doc: &Document, item: Option<usize>) {
        let Some(list) = self.list.as_mut() else {
            return;
        };
        list.selected = item;
        list.reveal = true;
        self.notices.push_back(Notice {
            code: SCN_AUTOCSELECTIONCHANGE,
            position: doc.char_to_offset(list.word_start.min(doc.len_chars())) as isize,
            text: Some(list.selected_text().unwrap_or("").to_owned()),
            list_type: list.kind,
            ..Default::default()
        });
    }

    fn move_by(&mut self, doc: &Document, by: isize) {
        let Some(list) = self.list.as_ref() else {
            return;
        };
        let now = list.selected.map_or(-1, |i| i as isize);
        let to = (now + by).min(list.items.len() as isize - 1).max(0);
        self.select(doc, Some(to as usize));
    }

    /// Selects the first entry that starts with `word`
    /// (`SCI_AUTOCSELECT`); none closes the list unless
    /// `SCI_AUTOCSETAUTOHIDE` says no.
    fn select_word(&mut self, doc: &Document, word: &str) {
        let Some(list) = self.list.as_ref() else {
            return;
        };
        match list.find(word) {
            None if list.settings.auto_hide => self.list = None,
            found => self.select(doc, found),
        }
    }

    fn select_current_word(&mut self, doc: &Document) {
        let Some(list) = self.list.as_ref() else {
            return;
        };
        if list.settings.options & SELECT_FIRST_ITEM != 0 {
            return;
        }
        let caret = doc.sel.caret;
        let word = doc.slice(list.word_start.min(caret), caret);
        self.select_word(doc, &word);
    }

    /// Closes the list and tells of it.
    pub fn cancel_list(&mut self) {
        if self.list.take().is_some() {
            self.notices.push_back(Notice::bare(SCN_AUTOCCANCELLED));
        }
    }

    /// `CancelModes`: a click, the focus leaving, another document.
    pub fn cancel(&mut self) {
        self.cancel_list();
        self.tip = None;
    }

    /// Whether the character about to be typed chooses the entry instead.
    pub fn fills_up(&mut self, text: &str) -> bool {
        let Some(&b) = text.as_bytes().first() else {
            return false;
        };
        let fills = self
            .list
            .as_ref()
            .is_some_and(|l| l.settings.fill_ups.contains(&b));
        if fills {
            self.accept = Some(Accept {
                method: SC_AC_FILLUP,
                ch: b as i32,
            });
        }
        fills
    }

    /// `text` was typed (`AutoCompleteCharacterAdded`).
    pub fn typed(&mut self, doc: &Document, text: &str) {
        let (Some(list), Some(b)) = (self.list.as_ref(), text.as_bytes().first()) else {
            return;
        };
        if list.settings.stops.contains(b) {
            self.cancel_list();
        } else {
            self.select_current_word(doc);
        }
    }

    /// The character before the caret was deleted
    /// (`AutoCompleteCharacterDeleted`).
    pub fn deleted(&mut self, doc: &Document) {
        let caret = doc.sel.caret;
        if let Some(list) = self.list.as_ref() {
            if caret < list.word_start || (list.settings.cancel_at_start && caret <= list.opened_at)
            {
                self.cancel_list();
            } else {
                self.select_current_word(doc);
            }
            self.notices.push_back(Notice::bare(SCN_AUTOCCHARDELETED));
        } else if self.tip.as_ref().is_some_and(|t| caret <= t.start) {
            self.tip = None;
        }
    }

    /// A key while something is open, as `ScintillaBase::KeyCommand` takes
    /// the command Scintilla has on it. Keys Scintilla has no command for
    /// (letters, Notepad++'s own shortcuts) change nothing.
    pub fn key(&mut self, doc: &Document, key: Key, m: Modifiers) -> KeyUse {
        if self.list.is_none() && self.tip.is_none() {
            return KeyUse::Pass;
        }
        let plain = m.is_none();
        if key == Key::Escape && plain {
            self.cancel();
            return KeyUse::Used;
        }
        let back = key == Key::Backspace && !(m.ctrl || m.command || m.alt);
        if let Some(rows) = self.list.as_ref().map(|l| l.settings.max_height.max(1)) {
            let by = match key {
                Key::ArrowDown if plain => Some(1),
                Key::ArrowUp if plain => Some(-1),
                Key::PageDown if plain => Some(rows),
                Key::PageUp if plain => Some(-rows),
                Key::Home if plain => Some(-5000),
                Key::End if plain => Some(5000),
                _ => None,
            };
            if let Some(by) = by {
                self.move_by(doc, by);
                return KeyUse::Used;
            }
            let method = match key {
                Key::Tab if plain => Some(SC_AC_TAB),
                Key::Enter if plain || m == Modifiers::SHIFT => Some(SC_AC_NEWLINE),
                _ => None,
            };
            if let Some(method) = method {
                self.accept = Some(Accept { method, ch: 0 });
                return KeyUse::Used;
            }
            if back {
                return KeyUse::Deletes;
            }
        }
        let command = matches!(
            key,
            Key::ArrowDown
                | Key::ArrowUp
                | Key::ArrowLeft
                | Key::ArrowRight
                | Key::PageDown
                | Key::PageUp
                | Key::Home
                | Key::End
                | Key::Tab
                | Key::Enter
                | Key::Delete
                | Key::Backspace
        );
        if !command {
            return KeyUse::Pass;
        }
        self.cancel_list();
        if back {
            return KeyUse::Deletes;
        }
        let along =
            matches!(key, Key::ArrowLeft | Key::ArrowRight) && !(m.ctrl || m.command || m.alt);
        if !along {
            self.tip = None;
        }
        KeyUse::Pass
    }

    /// Called every frame with whether the editor has the keyboard: the
    /// popups close when it goes, but not to the popups themselves. True
    /// when the editor must take it back.
    pub fn focus(&mut self, has: bool, pointer: Option<Pos2>) -> bool {
        if self.list.is_none() && self.tip.is_none() {
            self.focused = false;
            self.areas = [None; 2];
            return false;
        }
        if has {
            self.focused = true;
            return false;
        }
        let over = pointer.is_some_and(|p| self.areas.iter().flatten().any(|r| r.contains(p)));
        if self.focused && !over {
            self.cancel();
        }
        over
    }
}

/// `AutoCompleteInsert`: puts `text` in place of the chars from
/// `word_start` to the caret, or of as many before every caret.
fn insert(doc: &mut Document, view: &mut ViewState, word_start: usize, s: &Settings, text: &str) {
    if view.read_only {
        return;
    }
    let caret = doc.sel.caret;
    let before = caret.saturating_sub(word_start);
    let put = |d: &mut Document| {
        let at = d.sel.caret;
        let mut end = at;
        if s.drop_rest {
            let line_end = d.line_end(d.line_of(at));
            end += d
                .slice(at, line_end)
                .chars()
                .take_while(|c| crate::lsp::is_word_char(*c))
                .count();
        }
        d.replace_range(at.saturating_sub(before), end, text);
        d.set_caret(at.saturating_sub(before) + text.chars().count(), false);
    };
    doc.begin_undo_group();
    if s.multi == SC_MULTIAUTOC_ONCE {
        doc.clear_extra_selections();
        put(doc);
    } else {
        doc.for_each_selection(put);
    }
    doc.end_undo_group();
    view.reveal_caret = true;
}

/// The first half of `AutoCompleteCompleted`: what plugins hear before
/// the entry is written. None: nothing is selected, the list closed.
pub fn choose(popups: &mut Popups, doc: &Document, a: Accept) -> Option<Chosen> {
    let list = popups.list.as_ref()?;
    let Some(text) = list.selected_text() else {
        popups.cancel_list();
        return None;
    };
    let notice = Notice {
        code: if list.kind > 0 {
            SCN_USERLISTSELECTION
        } else {
            SCN_AUTOCSELECTION
        },
        position: doc.char_to_offset(list.word_start.min(doc.len_chars())) as isize,
        text: Some(text.to_owned()),
        list_type: list.kind,
        ch: a.ch,
        method: a.method,
    };
    Some(Chosen {
        notice,
        word_start: list.word_start,
        settings: list.settings.clone(),
    })
}

pub struct Chosen {
    pub notice: Notice,
    word_start: usize,
    settings: Settings,
}

/// The second half, after the plugins heard of it: writes the entry,
/// unless a plugin closed the list (it wrote something itself) or it is a
/// user list, which writes nothing.
pub fn complete(view: &mut ViewState, doc: &mut Document, chosen: Chosen) {
    if chosen.notice.method == SC_AC_DOUBLECLICK {
        // the mouse took the keyboard to the list
        view.focus = true;
    }
    if view.popups.list.take().is_none() || chosen.notice.list_type > 0 {
        return;
    }
    if doc.sel.caret < chosen.word_start {
        return;
    }
    let text = chosen.notice.text.clone().unwrap_or_default();
    insert(doc, view, chosen.word_start, &chosen.settings, &text);
    view.popups.notices.push_back(Notice {
        code: SCN_AUTOCCOMPLETED,
        ..chosen.notice
    });
}

// ----- the messages ------------------------------------------------------

impl Sci<'_> {
    /// Answers the messages about lists and call tips, and the keyboard
    /// commands an open list takes. None: not one of them.
    ///
    /// # Safety
    /// The pointers in `w` and `l` are what the message expects.
    pub(super) unsafe fn popup_message(&mut self, msg: u32, w: usize, l: isize) -> Option<isize> {
        if let Some(r) = self.list_setting(msg, w, l) {
            // an open list takes a new setting at once
            if let Some(list) = self.view.popups.list.as_mut() {
                list.settings = self.extra.list.clone();
            }
            return Some(r);
        }
        if let Some(r) = self.tip_setting(msg, w, l) {
            let settings = self.tip_settings();
            if let Some(tip) = self.view.popups.tip.as_mut() {
                tip.settings = settings;
            }
            return Some(r);
        }
        let own_list = self.view.lsp.completion.is_some() && !self.extra.char_added;
        let popups = &mut self.view.popups;
        Some(match msg {
            SCI_AUTOCSHOW => {
                self.show_list(0, w, c_str(l));
                0
            }
            SCI_USERLISTSHOW => {
                self.show_list(w as i32, 0, c_str(l));
                0
            }
            SCI_AUTOCCANCEL => {
                popups.list = None;
                self.view.lsp.completion = None;
                0
            }
            // NotepadEX's own list counts: in Notepad++ it is Scintilla's
            SCI_AUTOCACTIVE => (popups.list.is_some() || own_list) as isize,
            SCI_AUTOCPOSSTART => {
                let at = popups.list.as_ref().map(|p| p.opened_at);
                at.map_or(0, |p| self.byte(p))
            }
            SCI_AUTOCCOMPLETE => {
                if popups.list.is_some() {
                    popups.accept = Some(Accept {
                        method: SC_AC_COMMAND,
                        ch: 0,
                    });
                }
                0
            }
            SCI_AUTOCSELECT => {
                let word = String::from_utf8_lossy(c_str(l)).into_owned();
                popups.select_word(self.doc, &word);
                0
            }
            SCI_AUTOCGETCURRENT => {
                let selected = popups.list.as_ref().and_then(|p| p.selected);
                selected.map_or(-1, |i| i as isize)
            }
            SCI_AUTOCGETCURRENTTEXT => {
                let text = popups.list.as_ref().and_then(|p| p.selected_text());
                let text = text.unwrap_or("").as_bytes();
                super::sci::write_bytes(l, text, true);
                text.len() as isize
            }
            SCI_CALLTIPSHOW => {
                let text = String::from_utf8_lossy(c_str(l)).replace('\r', "");
                let tip = Tip {
                    at: self.pos(w as isize),
                    start: self.doc.sel.caret,
                    text,
                    highlight: (0, 0),
                    settings: self.tip_settings(),
                };
                self.view.popups.list = None;
                self.view.lsp.completion = None;
                self.view.lsp.calltip = None;
                self.view.popups.tip = Some(tip);
                0
            }
            SCI_CALLTIPCANCEL => {
                popups.tip = None;
                self.view.lsp.calltip = None;
                0
            }
            SCI_CALLTIPACTIVE => (popups.tip.is_some() || self.view.lsp.calltip.is_some()) as isize,
            SCI_CALLTIPPOSSTART => {
                let at = popups.tip.as_ref().map(|t| t.start);
                at.map_or(0, |p| self.byte(p))
            }
            SCI_CALLTIPSETPOSSTART => {
                let at = self.pos(w as isize);
                if let Some(tip) = self.view.popups.tip.as_mut() {
                    tip.start = at;
                }
                0
            }
            SCI_CALLTIPSETHLT => {
                if let Some(tip) = popups.tip.as_mut() {
                    tip.highlight = (w, (l.max(0) as usize).max(w));
                }
                0
            }
            SCI_CANCEL => {
                popups.cancel();
                self.view.lsp.completion = None;
                self.view.lsp.calltip = None;
                0
            }
            SCI_LINEDOWN | SCI_LINEUP | SCI_PAGEDOWN | SCI_PAGEUP | SCI_VCHOME | SCI_LINEEND
            | SCI_TAB | SCI_NEWLINE
                if popups.list.is_some() =>
            {
                let key = match msg {
                    SCI_LINEDOWN => Key::ArrowDown,
                    SCI_LINEUP => Key::ArrowUp,
                    SCI_PAGEDOWN => Key::PageDown,
                    SCI_PAGEUP => Key::PageUp,
                    SCI_VCHOME => Key::Home,
                    SCI_LINEEND => Key::End,
                    SCI_TAB => Key::Tab,
                    _ => Key::Enter,
                };
                popups.key(self.doc, key, Modifiers::NONE);
                0
            }
            SCI_DELETEBACK | SCI_DELETEBACKNOTLINE
                if popups.list.is_some() || popups.tip.is_some() =>
            {
                if !self.view.read_only {
                    self.doc.delete_back();
                }
                self.view.popups.deleted(self.doc);
                0
            }
            _ => return None,
        })
    }

    unsafe fn list_setting(&mut self, msg: u32, w: usize, l: isize) -> Option<isize> {
        let s = &mut self.extra.list;
        let wi = w as isize;
        match msg {
            SCI_AUTOCSETSEPARATOR => s.separator = w as u8,
            SCI_AUTOCSETTYPESEPARATOR => s.type_separator = w as u8,
            SCI_AUTOCSTOPS => s.stops = c_str(l).to_vec(),
            SCI_AUTOCSETFILLUPS => s.fill_ups = c_str(l).to_vec(),
            SCI_AUTOCSETIGNORECASE => s.ignore_case = w != 0,
            SCI_AUTOCSETCASEINSENSITIVEBEHAVIOUR => s.case_behaviour = wi,
            SCI_AUTOCSETCHOOSESINGLE => s.choose_single = w != 0,
            SCI_AUTOCSETCANCELATSTART => s.cancel_at_start = w != 0,
            SCI_AUTOCSETAUTOHIDE => s.auto_hide = w != 0,
            SCI_AUTOCSETDROPRESTOFWORD => s.drop_rest = w != 0,
            SCI_AUTOCSETMULTI => s.multi = wi,
            SCI_AUTOCSETORDER => s.order = wi,
            SCI_AUTOCSETOPTIONS => s.options = wi,
            SCI_AUTOCSETMAXWIDTH => s.max_width = wi,
            SCI_AUTOCSETMAXHEIGHT => s.max_height = wi,
            SCI_AUTOCSETSTYLE => s.style = wi,
            SCI_AUTOCSETIMAGESCALE => s.image_scale = wi,
            SCI_REGISTERIMAGE => {
                if let Some(image) = super::sci::xpm_at(l) {
                    s.images.insert(w as i32, Arc::new(image));
                }
            }
            SCI_REGISTERRGBAIMAGE => {
                if let Some(image) = self.rgba_image(l) {
                    self.extra.list.images.insert(w as i32, image);
                }
            }
            SCI_CLEARREGISTEREDIMAGES => s.images.clear(),
            SCI_AUTOCGETSEPARATOR => return Some(s.separator as isize),
            SCI_AUTOCGETTYPESEPARATOR => return Some(s.type_separator as isize),
            SCI_AUTOCGETIGNORECASE => return Some(s.ignore_case as isize),
            SCI_AUTOCGETCASEINSENSITIVEBEHAVIOUR => return Some(s.case_behaviour),
            SCI_AUTOCGETCHOOSESINGLE => return Some(s.choose_single as isize),
            SCI_AUTOCGETCANCELATSTART => return Some(s.cancel_at_start as isize),
            SCI_AUTOCGETAUTOHIDE => return Some(s.auto_hide as isize),
            SCI_AUTOCGETDROPRESTOFWORD => return Some(s.drop_rest as isize),
            SCI_AUTOCGETMULTI => return Some(s.multi),
            SCI_AUTOCGETORDER => return Some(s.order),
            SCI_AUTOCGETOPTIONS => return Some(s.options),
            SCI_AUTOCGETMAXWIDTH => return Some(s.max_width),
            SCI_AUTOCGETMAXHEIGHT => return Some(s.max_height),
            SCI_AUTOCGETSTYLE => return Some(s.style),
            SCI_AUTOCGETIMAGESCALE => return Some(s.image_scale),
            _ => return None,
        }
        Some(0)
    }

    fn tip_setting(&mut self, msg: u32, w: usize, _l: isize) -> Option<isize> {
        let s = &mut self.extra.tip;
        let colour = w as u32 & 0xFF_FFFF;
        match msg {
            SCI_CALLTIPSETBACK | SCI_CALLTIPSETFORE => {
                let back = msg == SCI_CALLTIPSETBACK;
                if back {
                    s.back = Some(colour);
                } else {
                    s.fore = Some(colour);
                }
                let style = (STYLE_CALLTIP, back);
                self.extra.style_colours.insert(style, colour);
            }
            SCI_CALLTIPSETFOREHLT => s.highlight = Some(colour),
            SCI_CALLTIPUSESTYLE => {
                s.use_style = true;
                s.tab = w as i32;
            }
            SCI_CALLTIPSETPOSITION => s.above = w != 0,
            _ => return None,
        }
        Some(0)
    }

    /// The call tip settings with the colours it is to be drawn in.
    fn tip_settings(&self) -> TipSettings {
        let mut s = self.extra.tip.clone();
        if s.use_style {
            let style = |back| self.extra.style_colours.get(&(STYLE_CALLTIP, back));
            s.fore = style(false).copied().or(s.fore);
            s.back = style(true).copied().or(s.back);
        }
        s
    }

    /// `AutoCompleteStart`; `entered` is in bytes.
    fn show_list(&mut self, kind: i32, entered: usize, list: &[u8]) {
        let settings = self.extra.list.clone();
        let caret = self.doc.sel.caret;
        let word_start = self.pos(self.byte(caret) - entered as isize).min(caret);
        self.view.lsp.completion = None;
        self.view.lsp.calltip = None;
        self.view.popups.tip = None;
        if settings.choose_single && kind == 0 && !list.contains(&settings.separator) {
            let end = list.iter().position(|&b| b == settings.type_separator);
            let choice = String::from_utf8_lossy(&list[..end.unwrap_or(list.len())]).into_owned();
            if settings.ignore_case {
                insert(self.doc, self.view, word_start, &settings, &choice);
            } else {
                let rest = choice.get(entered..).unwrap_or("");
                let as_is = Settings {
                    drop_rest: false,
                    ..settings
                };
                insert(self.doc, self.view, caret, &as_is, rest);
            }
            let position = self.byte(self.doc.sel.caret) - entered as isize;
            self.view.popups.list = None;
            self.view.popups.notices.push_back(Notice {
                code: SCN_AUTOCCOMPLETED,
                position,
                text: Some(choice),
                method: SC_AC_SINGLE_CHOICE,
                ..Default::default()
            });
            return;
        }
        let mut list = List::new(kind, word_start, caret, list, &settings);
        list.colours = std::array::from_fn(|n| {
            let key = (SCI_GETELEMENTCOLOUR, ELEMENT_LIST + n);
            self.extra.values.get(&key).map(|&c| c as u32 & 0xFF_FFFF)
        });
        self.view.popups.list = Some(list);
        self.view.popups.accept = None;
        self.view.popups.select(self.doc, Some(0));
        if entered != 0 {
            self.view.popups.select_current_word(self.doc);
        }
    }
}

// ----- drawing -------------------------------------------------------------

/// Where a popup of `size` goes beside the line `row` (the top and bottom
/// of the text it points at): below, or above when it does not fit below
/// and there is more room above.
fn beside(ui: &Ui, x: f32, row: egui::Rangef, size: egui::Vec2, above: bool) -> Pos2 {
    let screen = ui.ctx().content_rect();
    let fits_below = row.max + size.y <= screen.bottom();
    let fits_above = row.min - size.y >= screen.top();
    let up = if above {
        fits_above || !fits_below
    } else {
        !fits_below && row.min - screen.top() > screen.bottom() - row.max
    };
    let y = if up { row.min - size.y } else { row.max };
    let x = x.min(screen.right() - size.x).max(screen.left());
    pos2(x, y)
}

/// Draws the list with its entries under the word at `x` on line `row`. A
/// click selects an entry, a double click chooses it.
#[allow(clippy::too_many_arguments)]
pub fn draw_list(
    ui: &Ui,
    popups: &mut Popups,
    doc: &Document,
    x: f32,
    row: egui::Rangef,
    font: &FontId,
    char_w: f32,
    owner: egui::Id,
) {
    const MARGIN: f32 = 2.0;
    const PAD: f32 = 3.0;
    let Some(list) = popups.list.as_mut() else {
        return;
    };
    let s = &list.settings;
    let n = list.items.len();
    let row_h = (font.size * 1.35).ceil();
    let rows = n.min(s.max_height.max(1) as usize);
    let screen = ui.ctx().content_rect();
    let room = (screen.bottom() - row.max).max(row.min - screen.top()) - 2.0 * MARGIN - 2.0;
    let rows = rows.min((room / row_h).floor().max(1.0) as usize);
    // the pictures stand left of the text, in a column as wide as the
    // widest one registered
    let scale = s.image_scale.clamp(1, 800) as f32 / 100.0;
    let size_of = |i: &MarkerImage| {
        let k = scale * 100.0 / i.scale.max(1) as f32;
        let size = vec2(i.width as f32, i.height as f32) * k;
        size * (row_h / size.y).min(1.0)
    };
    let widest = s.images.values().map(|i| size_of(i).x).fold(0.0, f32::max);
    let icons = if widest > 0.0 { widest + 4.0 } else { 0.0 };
    let bar = if n > rows {
        ui.spacing().scroll.bar_width + 4.0
    } else {
        0.0
    };
    let mut text_w = (list.columns.max(8) as f32) * char_w + 2.0 * PAD;
    if s.max_width > 0 {
        text_w = text_w.min(s.max_width as f32 * char_w);
    }
    let width = (icons + text_w + bar).min(screen.width() - 2.0 * MARGIN - 2.0);
    let height = rows as f32 * row_h;
    let edge = MARGIN + ui.visuals().window_stroke.width;
    let outer = vec2(width, height) + egui::Vec2::splat(2.0 * edge);
    let at = beside(ui, x - icons - PAD - edge, row, outer, false);

    let colour =
        |n: usize, default: Color32| list.colours[n].map_or(default, |c| super::colour_of(c, 255));
    let v = ui.visuals();
    let fore = colour(0, v.text_color());
    let back = colour(1, v.window_fill);
    // (the theme's selection colour hardly shows on a popup)
    let selected_fore = colour(2, v.strong_text_color());
    let selected_back = colour(3, back.lerp_to_gamma(fore, 0.22));
    let hover = v.widgets.hovered.weak_bg_fill;
    let (mut clicked, mut chosen) = (None, false);
    let shown = egui::Area::new(egui::Id::unique(("npp_list", owner)))
        .order(egui::Order::Foreground)
        .fixed_pos(at)
        .constrain(false)
        .show(ui.ctx(), |ui| {
            let frame = egui::Frame::popup(ui.style())
                .fill(back)
                .inner_margin(MARGIN);
            frame.show(ui, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                let mut area = egui::ScrollArea::vertical()
                    .max_height(height)
                    .min_scrolled_height(height)
                    .auto_shrink([false, true]);
                if std::mem::take(&mut list.reveal) {
                    let i = list.selected.unwrap_or(0) as f32;
                    let top = (i - ((rows - 1) / 2) as f32) * row_h;
                    let last = (n - rows) as f32 * row_h;
                    area = area.vertical_scroll_offset(top.clamp(0.0, last));
                }
                area.show_rows(ui, row_h, n, |ui, range| {
                    for i in range {
                        let item = &list.items[i];
                        let (rect, resp) =
                            ui.allocate_exact_size(vec2(width - bar, row_h), egui::Sense::click());
                        let selected = list.selected == Some(i);
                        crate::a11y::item(&resp, &item.text, selected);
                        if selected {
                            crate::a11y::suggestion(ui.ctx(), &item.text, i + 1, n);
                            ui.painter().rect_filled(rect, 2.0, selected_back);
                        } else if resp.hovered() {
                            ui.painter().rect_filled(rect, 2.0, hover);
                        }
                        let image = item.image.and_then(|t| list.settings.images.get(&t));
                        if let Some(image) = image {
                            let r = Rect::from_center_size(
                                pos2(rect.left() + icons / 2.0, rect.center().y),
                                size_of(image),
                            );
                            crate::editor::paint_picture(ui.painter(), r, image);
                        }
                        ui.painter()
                            .with_clip_rect(rect.intersect(ui.clip_rect()))
                            .text(
                                pos2(rect.left() + icons + PAD, rect.center().y),
                                Align2::LEFT_CENTER,
                                &item.text,
                                font.clone(),
                                if selected { selected_fore } else { fore },
                            );
                        if resp.clicked() {
                            clicked = Some(i);
                            chosen = resp.double_clicked();
                        }
                    }
                });
            });
        });
    popups.areas[0] = Some(shown.response.rect);
    if let Some(i) = clicked {
        popups.select(doc, Some(i));
        // it is where the pointer is: the list must not move under it
        if let Some(list) = popups.list.as_mut() {
            list.reveal = false;
        }
        if chosen {
            popups.accept = Some(Accept {
                method: SC_AC_DOUBLECLICK,
                ch: 0,
            });
        }
    }
}

/// Text of one colour in a call tip, and whether that is the highlight's.
type Run = (String, bool);

/// The text of a call tip as it is drawn: `\x01` and `\x02` are the up and
/// down arrows to click, tabs go to the next stop. Gives the runs with
/// whether they are highlighted, and the arrows by char index.
fn tip_runs(tip: &Tip, char_w: f32) -> (Vec<Run>, Vec<(usize, isize)>) {
    let tab = tip.settings.tab;
    let stop = ((tab as f32 / char_w.max(1.0)).round() as usize).max(1);
    let mut runs: Vec<Run> = Vec::new();
    let mut arrows = Vec::new();
    let (mut n, mut col) = (0, 0);
    for (i, c) in tip.text.char_indices() {
        let strong = (tip.highlight.0..tip.highlight.1).contains(&i);
        let (c, times) = match c {
            '\u{1}' | '\u{2}' => {
                arrows.push((n, c as isize));
                (if c == '\u{1}' { '\u{25B2}' } else { '\u{25BC}' }, 1)
            }
            '\t' if tab > 0 => (' ', stop - col % stop),
            '\t' => (' ', 1),
            c => (c, 1),
        };
        match runs.last_mut() {
            Some((text, s)) if *s == strong => text.extend(std::iter::repeat_n(c, times)),
            _ => runs.push((std::iter::repeat_n(c, times).collect(), strong)),
        }
        n += times;
        col = if c == '\n' { 0 } else { col + times };
    }
    (runs, arrows)
}

/// Draws the call tip at `x` beside line `row`.
pub fn draw_tip(
    ui: &Ui,
    popups: &mut Popups,
    x: f32,
    row: egui::Rangef,
    font: &FontId,
    char_w: f32,
    owner: egui::Id,
) {
    const PAD: egui::Vec2 = vec2(5.0, 2.0);
    let Some(tip) = popups.tip.as_ref() else {
        return;
    };
    if tip.text.is_empty() {
        return;
    }
    let s = &tip.settings;
    let v = ui.visuals();
    // unless the plugin has colours: those of NotepadEX's own call tips
    let (fore, back, strong) = if v.dark_mode {
        (v.text_color(), v.window_fill, v.hyperlink_color)
    } else {
        (
            Color32::from_gray(0x20),
            Color32::from_rgb(0xFF, 0xFF, 0xE1),
            Color32::from_rgb(0x00, 0x40, 0xC0),
        )
    };
    let or = |c: Option<u32>, d: Color32| c.map_or(d, |c| super::colour_of(c, 255));
    let (fore, back, strong) = (or(s.fore, fore), or(s.back, back), or(s.highlight, strong));
    let (runs, arrows) = tip_runs(tip, char_w);
    let mut job = egui::text::LayoutJob::default();
    for (text, high) in &runs {
        let colour = if *high { strong } else { fore };
        let format = egui::TextFormat::simple(font.clone(), colour);
        job.append(text, 0.0, format);
    }
    let galley = ui.painter().layout_job(job);
    let arrow_rects: Vec<(Rect, isize)> = arrows
        .iter()
        .map(|&(i, which)| {
            let a = galley.pos_from_cursor(egui::text::CCursor::new(i));
            let b = galley.pos_from_cursor(egui::text::CCursor::new(i + 1));
            (Rect::from_min_max(a.min, pos2(b.min.x, a.max.y)), which)
        })
        .collect();
    // the text after the arrows stands at the position
    let main = arrow_rects.last().map_or(0.0, |(r, _)| r.right());
    let size = galley.size() + 2.0 * PAD;
    let row = egui::Rangef::new(row.min - 1.0, row.max + 1.0);
    let at = beside(
        ui,
        x - main - PAD.x,
        row,
        size,
        s.above || popups.list.is_some(),
    );
    let shown = egui::Area::new(egui::Id::unique(("npp_tip", owner)))
        .order(egui::Order::Foreground)
        .fixed_pos(at)
        .constrain(false)
        .show(ui.ctx(), |ui| {
            let (r, resp) = ui.allocate_exact_size(size, egui::Sense::click());
            ui.painter().rect_filled(r, 0.0, back);
            ui.painter().rect_stroke(
                r,
                0.0,
                Stroke::new(1.0, ui.visuals().window_stroke.color),
                egui::StrokeKind::Inside,
            );
            let label: String = runs.iter().map(|(t, _)| t.as_str()).collect();
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, label.as_str()));
            ui.painter().galley(r.min + PAD, galley, fore);
            let on = resp
                .clicked()
                .then(|| resp.interact_pointer_pos())
                .flatten();
            on.map(|p| {
                let p = p - (r.min + PAD).to_vec2();
                let hit = arrow_rects.iter().find(|(r, _)| r.contains(p));
                hit.map_or(0, |(_, which)| *which)
            })
        });
    popups.areas[1] = Some(shown.response.rect);
    if let Some(position) = shown.inner {
        popups.notices.push_back(Notice {
            code: SCN_CALLTIPCLICK,
            position,
            ..Default::default()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(text: &str, s: &Settings) -> List {
        List::new(0, 0, 0, text.as_bytes(), s)
    }

    #[test]
    fn entries_and_types() {
        let s = Settings::default();
        let items = parse(b"one?1 two a?b?12", &s);
        let item = |text: &str, image| Item {
            text: text.into(),
            image,
        };
        assert_eq!(
            items,
            [
                item("one", Some(1)),
                item("two", None),
                item("a?b", Some(12))
            ]
        );
        assert_eq!(parse(b"", &s), [item("", None)]);
    }

    #[test]
    fn finding_a_word() {
        let mut s = Settings::default();
        let l = list("Apple Bar apple bar bark", &s);
        assert_eq!(l.find("ba"), Some(3));
        assert_eq!(l.find("bark"), Some(4));
        assert_eq!(l.find("c"), None);
        s.ignore_case = true;
        let l = list("Bar bar BARK", &s);
        assert_eq!(l.find("ba"), Some(1), "the exact case first");
        assert_eq!(l.find("bA"), Some(0));
        s.case_behaviour = 1;
        assert_eq!(list("Bar bar BARK", &s).find("ba"), Some(0));
    }

    #[test]
    fn orders() {
        let mut s = Settings {
            order: SC_ORDER_PERFORMSORT,
            ..Default::default()
        };
        let texts = |l: &List| {
            let t: Vec<&str> = l.items.iter().map(|i| i.text.as_str()).collect();
            t.join(" ")
        };
        let l = list("foo bar?2 baz", &s);
        assert_eq!(texts(&l), "bar baz foo");
        assert_eq!(l.items[0].image, Some(2));
        // the plugin's order, and the first match in it
        s.order = SC_ORDER_CUSTOM;
        let l = list("foo baz bar", &s);
        assert_eq!(texts(&l), "foo baz bar");
        assert_eq!(l.find("ba"), Some(1));
        assert_eq!(l.find("bar"), Some(2));
    }

    #[test]
    fn tip_text() {
        let tip = Tip {
            at: 0,
            start: 0,
            text: "\u{1}a\tb".into(),
            highlight: (1, 2),
            settings: TipSettings {
                tab: 32,
                ..Default::default()
            },
        };
        let (runs, arrows) = tip_runs(&tip, 8.0);
        let run = |t: &str, strong| (t.to_string(), strong);
        assert_eq!(
            runs,
            [run("\u{25B2}", false), run("a", true), run("  b", false)]
        );
        assert_eq!(arrows, [(0, 1)]);
    }
}
