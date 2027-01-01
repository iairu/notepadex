//! The letters that choose the entries of an open menu, as in Windows: the
//! one after the `&` of Notepad++'s own names, and one that is free for each
//! entry without it (those beyond Notepad++, the recent files, the plugins).
//!
//! What is in a menu is read from what was drawn, its widgets and their
//! texts, so an entry has its letter wherever in the program it is added.

use egui::epaint::text::cursor::CCursor;
use egui::epaint::TextShape;
use egui::{pos2, Color32, Context, Id, Key, LayerId, Rangef, Rect, Shape, Stroke};
use std::collections::{HashMap, HashSet};

/// Before the name of an entry that is on.
const TICK: &str = "✔ ";

/// A letter that was typed.
#[derive(Clone, Copy, Debug)]
pub struct Press {
    pub letter: char,
    /// With Shift: the next entry whose name begins with it.
    pub shift: bool,
}

impl Press {
    pub fn new(c: char, shift: bool) -> Press {
        Press {
            letter: lower(c),
            shift,
        }
    }
}

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// The letter or digit on `key`.
pub fn of_key(key: Key) -> Option<char> {
    let mut name = key.name().chars();
    let first = name.next().filter(|c| c.is_ascii_alphanumeric())?;
    name.next().is_none().then(|| lower(first))
}

/// The name of an entry without its `&`, and which character of it that
/// marks: "Save &As..." is ("Save As...", 5).
pub fn mark(text: &str) -> Option<(String, usize)> {
    nex_rc::mnemonic(text)?;
    let at = text.replace("&&", "\u{1}\u{1}").find('&')?;
    let before = nex_rc::strip_mnemonic(&text[..at]).chars().count();
    Some((nex_rc::strip_mnemonic(text), before))
}

/// Whether `c` is harder to type with Alt than the other letters of `name`:
/// one with an accent, which [`of_key`] does not know, and a Latin one while
/// the keyboard is Cyrillic.
fn awkward(name: &str, c: char) -> bool {
    if name.contains(|c| ('\u{400}'..'\u{530}').contains(&c)) {
        c.is_ascii()
    } else {
        matches!(c, '\u{80}'..'\u{250}' | '\u{1e00}'..'\u{1f00}')
    }
}

/// `names` with an `&` in each that had none, before a letter that no other
/// has, as long as there are any.
pub fn mark_all(names: &[String]) -> Vec<String> {
    let plain: Vec<(String, Option<usize>)> = names
        .iter()
        .map(|n| match mark(n) {
            Some((label, at)) => (label, Some(at)),
            None => (nex_rc::strip_mnemonic(n), None),
        })
        .collect();
    let all: Vec<_> = plain.iter().map(|(n, at)| (n.as_str(), *at)).collect();
    let marked = assign(&all, awkward).into_iter().zip(names).zip(&all);
    marked
        .map(|((at, name), (label, had))| match at {
            Some(at) if had.is_none() => {
                let byte = label.char_indices().nth(at).map_or(0, |(i, _)| i);
                let (before, rest) = label.split_at(byte);
                let [before, rest] = [before, rest].map(|s| s.replace('&', "&&"));
                format!("{before}&{rest}")
            }
            _ => name.clone(),
        })
        .collect()
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub id: Id,
    pub label: String,
    /// The letter that chooses it, if one was left.
    pub letter: Option<char>,
    pub sub_menu: bool,
    /// Where the line under the letter goes, and its color.
    line: Option<(Rangef, f32, Color32)>,
}

/// An open menu.
#[derive(Clone, Debug)]
pub struct Menu {
    pub layer: LayerId,
    /// The entry of another menu that opened it.
    pub button: Option<Id>,
    /// Those that can be chosen, from the top.
    pub entries: Vec<Entry>,
}

impl Menu {
    /// The menu on `layer`, after it was drawn. `marks`: the characters that
    /// the names of entries mark themselves; `sub_menus`: the entries that
    /// open one.
    pub fn drawn(
        ctx: &Context,
        layer: LayerId,
        button: Option<Id>,
        marks: &HashMap<String, usize>,
        sub_menus: &[Id],
    ) -> Menu {
        let widgets: Vec<(Id, Rect)> = ctx.viewport(|v| {
            let all = v.this_pass.widgets.get_layer(layer);
            let all: Vec<_> = all.filter(|w| w.sense.senses_click()).collect();
            // (what scrolls takes clicks as well, behind the entries)
            let behind = |w: &egui::WidgetRect| {
                let mut others = all.iter().filter(|o| o.id != w.id);
                others.any(|o| w.rect.height() > o.rect.height() && w.rect.contains_rect(o.rect))
            };
            all.iter()
                .filter(|w| w.enabled && !behind(w))
                .map(|w| (w.id, w.rect))
                .collect()
        });
        let mut texts = Vec::new();
        ctx.graphics(|g| {
            for shape in g.get(layer).into_iter().flat_map(|l| l.all_entries()) {
                collect(&shape.shape, &mut texts);
            }
        });
        // (an entry has its name at the left, its shortcut at the right)
        let named: Vec<(Id, &TextShape)> = widgets
            .iter()
            .filter_map(|(id, rect)| {
                let inside = texts.iter().filter(|t| {
                    let at = t.pos + t.galley.rect.center().to_vec2();
                    rect.contains(at) && !t.galley.text().trim().is_empty()
                });
                let name = inside.min_by(|a, b| a.pos.x.total_cmp(&b.pos.x))?;
                Some((*id, name))
            })
            .collect();
        let names: Vec<(&str, Option<usize>)> = named
            .iter()
            .map(|(_, t)| {
                let name = t.galley.text();
                let name = name.strip_prefix(TICK).unwrap_or(name);
                (name, marks.get(name).copied())
            })
            .collect();
        let letters = assign(&names, |_, _| false);
        let entries = named
            .iter()
            .zip(&names)
            .zip(letters)
            .map(|(((id, text), (name, _)), at)| {
                let ticked = text.galley.text().len() > name.len();
                let skipped = if ticked { TICK.chars().count() } else { 0 };
                Entry {
                    id: *id,
                    label: name.to_string(),
                    letter: at.and_then(|at| name.chars().nth(at)).map(lower),
                    sub_menu: sub_menus.contains(id),
                    line: at.map(|at| line_under(text, at + skipped)),
                }
            })
            .collect();
        Menu {
            layer,
            button,
            entries,
        }
    }

    pub fn has(&self, id: Option<Id>) -> bool {
        self.entries.iter().any(|e| Some(e.id) == id)
    }

    /// Whether its entries can be chosen: not in its first frame, in which it
    /// is only measured.
    pub fn is_ready(&self) -> bool {
        !self.entries.is_empty()
    }

    /// Draws the lines under the letters.
    pub fn underline(&self, ctx: &Context) {
        let clip = ctx.viewport(|v| {
            let mut all = v.this_pass.widgets.get_layer(self.layer);
            // scrolled, an entry can be partly out of the menu
            let seen = |id| all.find(|w| w.id == id).map(|w| w.interact_rect);
            self.entries
                .iter()
                .map(|e| e.id)
                .map(seen)
                .collect::<Vec<_>>()
        });
        for (e, clip) in self.entries.iter().zip(clip) {
            let (Some((x, y, color)), Some(clip)) = (e.line, clip) else {
                continue;
            };
            if clip.is_positive() {
                ctx.layer_painter(self.layer).with_clip_rect(clip).hline(
                    x,
                    y,
                    Stroke::new(1.0, color),
                );
            }
        }
    }
}

fn collect(shape: &Shape, out: &mut Vec<TextShape>) {
    match shape {
        Shape::Text(t) => out.push(t.clone()),
        Shape::Vec(all) => all.iter().for_each(|s| collect(s, out)),
        _ => {}
    }
}

/// The line under character `at` of `text`.
fn line_under(text: &TextShape, at: usize) -> (Rangef, f32, Color32) {
    let place = |i| text.galley.pos_from_cursor(CCursor::new(i));
    let (from, to) = (place(at), place(at + 1));
    let from = pos2(from.left(), from.bottom()) + text.pos.to_vec2();
    let to = to.left() + text.pos.x;
    let color = text.override_text_color.unwrap_or(text.fallback_color);
    let color = color.gamma_multiply(text.opacity_factor);
    (Rangef::new(from.x, to), from.y - 1.0, color)
}

/// The character of each name that chooses it: the marked one, else one that
/// no other entry has, the beginnings of words before the rest. An entry
/// gives its letter to a later one that would have none, if it has another.
/// The letters of a name that are `last` come after all others.
fn assign(
    names: &[(&str, Option<usize>)],
    last: impl Fn(&str, char) -> bool,
) -> Vec<Option<usize>> {
    let marked = |(name, at): &(&str, Option<usize>)| name.chars().nth((*at)?).map(lower);
    let fixed: HashSet<char> = names.iter().filter_map(marked).collect();
    // what each entry without a mark could have, the best first
    let choices: Vec<Vec<(char, usize)>> = names
        .iter()
        .map(|(name, at)| {
            if at.is_some() {
                return Vec::new();
            }
            let chars: Vec<char> = name.chars().collect();
            let begins = |i: &usize| *i == 0 || !chars[*i - 1].is_alphanumeric();
            let (first, rest): (Vec<usize>, Vec<usize>) = (0..chars.len()).partition(begins);
            let mut seen = fixed.clone();
            let mut all: Vec<usize> = first.into_iter().chain(rest).collect();
            all.sort_by_key(|i| last(name, chars[*i]));
            all.into_iter()
                .map(|i| (lower(chars[i]), i))
                .filter(|(c, _)| c.is_alphanumeric() && seen.insert(*c))
                .collect()
        })
        .collect();
    let mut owner: HashMap<char, (usize, usize)> = HashMap::new();
    for entry in 0..names.len() {
        claim(entry, &choices, &mut owner, &mut HashSet::new());
    }
    let mut out: Vec<Option<usize>> = names.iter().map(|(_, at)| *at).collect();
    for (entry, at) in owner.into_values() {
        out[entry] = Some(at);
    }
    out
}

/// Gives `entry` a letter: a free one, else one whose entry can have another.
fn claim(
    entry: usize,
    choices: &[Vec<(char, usize)>],
    owner: &mut HashMap<char, (usize, usize)>,
    asked: &mut HashSet<char>,
) -> bool {
    let free = choices[entry].iter().find(|(c, _)| !owner.contains_key(c));
    if let Some((c, at)) = free {
        owner.insert(*c, (entry, *at));
        return true;
    }
    for (c, at) in &choices[entry] {
        if !asked.insert(*c) {
            continue;
        }
        let other = owner.get(c).map(|(other, _)| *other);
        if other.is_none_or(|other| claim(other, choices, owner, asked)) {
            owner.insert(*c, (entry, *at));
            return true;
        }
    }
    false
}

/// The entry that `press` is for, while `focused` has the keyboard, and
/// whether it is chosen. One of several with the same letter only gets the
/// keyboard, as in Windows, and the next press goes on to the next one.
pub fn find(entries: &[Entry], focused: Option<Id>, press: Press) -> Option<(&Entry, bool)> {
    let is_for = |e: &&Entry| {
        if press.shift {
            e.label.chars().next().map(lower) == Some(press.letter)
        } else {
            e.letter == Some(press.letter)
        }
    };
    let at = entries.iter().position(|e| Some(e.id) == focused);
    let after = at.map_or(0, |i| i + 1);
    let mut round = entries[after..].iter().chain(&entries[..after]);
    let entry = round.find(is_for)?;
    let several = entries.iter().filter(is_for).count() > 1;
    Some((entry, !press.shift && !several))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn letters(names: &[&str]) -> String {
        let marks: Vec<(String, Option<usize>)> = names
            .iter()
            .map(|n| match mark(n) {
                Some((label, at)) => (label, Some(at)),
                None => (n.to_string(), None),
            })
            .collect();
        let names: Vec<_> = marks.iter().map(|(n, at)| (n.as_str(), *at)).collect();
        let of = |((n, _), at): (&(&str, _), Option<usize>)| {
            at.and_then(|at| n.chars().nth(at)).map_or('-', lower)
        };
        names
            .iter()
            .zip(assign(&names, |_, _| false))
            .map(of)
            .collect()
    }

    #[test]
    fn letters_of_entries() {
        assert_eq!(mark("Save &As..."), Some(("Save As...".into(), 5)));
        assert_eq!(mark("Cut && &Paste"), Some(("Cut & Paste".into(), 6)));
        assert_eq!(mark("文件(&F)"), Some(("文件(F)".into(), 3)));
        assert_eq!(mark("Cloud && Link"), None);
        // the marked ones keep theirs, also when they come later
        assert_eq!(letters(&["New Canvas", "&New", "&Close"]), "enc");
        // "Zoom" gives up its letter for "Oz"
        assert_eq!(letters(&["Zen Mode", "Zoom", "Oz"]), "zmo");
        assert_eq!(letters(&["Oz", "Zo", "Zoo"]), "oz-");
        assert_eq!(letters(&["--", "Žltý", "1: a.txt"]), "-ž1");
        let marked = mark_all(&["&File", "Fast && Far", "Zed"].map(String::from));
        assert_eq!(marked, ["&File", "F&ast && Far", "&Zed"]);
        let marked = mark_all(&["Ügy", "Редагувати", "Розширення Zed"].map(String::from));
        assert_eq!(marked, ["Ü&gy", "&Редагувати", "Р&озширення Zed"]);
        // two marked alike stay so
        assert_eq!(letters(&["&Run", "&Reload"]), "rr");
    }

    #[test]
    fn finds_entries() {
        let entry = |n: usize, label: &str, letter| Entry {
            id: Id::unique(n),
            label: label.into(),
            letter: Some(letter),
            sub_menu: false,
            line: None,
        };
        let all = [
            entry(0, "Run", 'r'),
            entry(1, "Reload", 'r'),
            entry(2, "Close", 'c'),
            entry(3, "Convert", 'v'),
        ];
        let go = |focused: Option<usize>, c, shift| {
            let press = Press::new(c, shift);
            find(&all, focused.map(Id::unique), press).map(|(e, run)| (e.label.as_str(), run))
        };
        assert_eq!(go(None, 'c', false), Some(("Close", true)));
        assert_eq!(go(None, 'V', false), Some(("Convert", true)));
        assert_eq!(go(None, 'r', false), Some(("Run", false)));
        assert_eq!(go(Some(0), 'r', false), Some(("Reload", false)));
        assert_eq!(go(Some(1), 'r', false), Some(("Run", false)));
        assert_eq!(go(Some(2), 'c', true), Some(("Convert", false)));
        assert_eq!(go(None, 'x', false), None);
        assert_eq!(of_key(Key::F), Some('f'));
        assert_eq!(of_key(Key::Num1), Some('1'));
        assert_eq!(of_key(Key::F1), None);
    }
}
