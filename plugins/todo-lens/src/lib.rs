//! TODO Lens, the sample plugin of the NotepadEX plugin SDK. It has one of
//! everything a plugin can add: commands in three menus, a panel, text
//! decorations, margin symbols and settings.

use nex_plugin::ui::{self, Item, Node};
use nex_plugin::{Decoration, Document, Event, Plugin, Result, Style, Symbol, TextEdit, Value};

/// A word that was found: bytes `start..end`.
#[derive(Debug, Clone, PartialEq)]
struct Todo {
    start: usize,
    end: usize,
    line: usize,
    /// The word and what follows it on its line.
    text: String,
}

/// Where the words stand alone in `text`.
fn find(text: &str, words: &[&str]) -> Vec<Todo> {
    let part_of_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = Vec::new();
    let mut line_start = 0;
    for (line, l) in text.split_inclusive('\n').enumerate() {
        let mut from = 0;
        while let Some((at, word)) = words
            .iter()
            .filter_map(|w| l[from..].find(w).map(|i| (from + i, *w)))
            .min()
        {
            let end = at + word.len();
            if !l[..at].ends_with(part_of_word) && !l[end..].starts_with(part_of_word) {
                out.push(Todo {
                    start: line_start + at,
                    end: line_start + end,
                    line,
                    text: l[at..].trim_end().chars().take(200).collect(),
                });
                // one for each line
                break;
            }
            from = end;
        }
        line_start += l.len();
    }
    out
}

#[derive(Default)]
struct TodoLens {
    document: Option<Document>,
    todos: Vec<Todo>,
}

impl TodoLens {
    /// Reads the document again and shows what is in it.
    fn refresh(&mut self) -> Result<()> {
        let info = Document::all()?.into_iter().find(|d| d.active);
        let Some(info) = info else {
            return Ok(());
        };
        let document = Document::from(&info);
        self.document = Some(document);
        // a document that cannot be read (password-protected) has none
        let text = document.text().map(|t| t.text).unwrap_or_default();
        let words: String = nex_plugin::setting("words")?;
        let words: Vec<&str> = words.split_whitespace().collect();
        self.todos = find(&text, &words);

        let highlight: bool = nex_plugin::setting("highlight")?;
        let decorations = if highlight {
            self.decorations(&nex_plugin::setting::<String>("style")?)
        } else {
            Vec::new()
        };
        document.decorate("todos", decorations)?;
        nex_plugin::set_command("highlight", true, highlight)?;
        nex_plugin::set_command("next", !self.todos.is_empty(), false)?;
        nex_plugin::set_panel("todos", self.panel(&info.name, highlight))
    }

    fn decorations(&self, style: &str) -> Vec<Decoration> {
        let style = match style {
            "box" => Style::Box,
            "underline" => Style::Underline,
            "squiggle" => Style::Squiggle,
            _ => Style::Fill,
        };
        let mut out = Vec::new();
        for t in &self.todos {
            let color = color(&t.text);
            out.push(Decoration::Range {
                start: t.start,
                end: t.end,
                style,
                color: color.into(),
                hover: Some(format!("{}\n\nTODO Lens", t.text)),
            });
            out.push(Decoration::Line {
                line: t.line,
                background: None,
                symbol: Some(Symbol::Circle),
                color: color.into(),
                note: None,
            });
        }
        out
    }

    fn panel(&self, name: &str, highlight: bool) -> Node {
        let count = match self.todos.len() {
            0 => format!("Nothing to do in {name}."),
            1 => format!("1 in {name}"),
            n => format!("{n} in {name}"),
        };
        ui::column([
            ui::checkbox("highlight", "Highlight in the text", highlight),
            ui::text(count),
            Node::Separator,
            ui::list(self.todos.iter().enumerate().map(|(i, t)| Item {
                id: i.to_string(),
                text: t.text.clone(),
                detail: (t.line + 1).to_string(),
                color: Some(color(&t.text).into()),
            })),
        ])
    }

    fn next(&mut self) -> Result<()> {
        self.refresh()?;
        let Some(document) = self.document else {
            return Ok(());
        };
        let caret = document.selection()?.caret;
        let next = self.todos.iter().find(|t| t.start > caret);
        match next.or(self.todos.first()) {
            Some(t) => document.reveal(t.start),
            None => Err("There is no TODO in this document.".into()),
        }
    }
}

fn color(text: &str) -> &'static str {
    if text.starts_with("FIXME") || text.starts_with("XXX") {
        "error"
    } else if text.starts_with("TODO") {
        "info"
    } else {
        "warning"
    }
}

impl Plugin for TodoLens {
    fn start(&mut self) -> Result<()> {
        self.refresh()
    }

    fn command(&mut self, id: &str) -> Result<()> {
        match id {
            "next" => self.next(),
            "add" => {
                let document = Document::active()?;
                let at = document.selection()?.start();
                document.edit(
                    vec![TextEdit {
                        start: at,
                        end: at,
                        text: "TODO: ".into(),
                    }],
                    None,
                )?;
                document.reveal(at + "TODO: ".len())
            }
            "highlight" => {
                let on: bool = nex_plugin::setting("highlight")?;
                nex_plugin::set_setting("highlight", !on)?;
                self.refresh()
            }
            _ => Ok(()),
        }
    }

    fn panel_opened(&mut self, _panel: &str) -> Result<()> {
        self.refresh()
    }

    fn panel_action(&mut self, _panel: &str, id: &str, value: &Value) -> Result<()> {
        if id == "highlight" {
            nex_plugin::set_setting("highlight", value.clone())?;
            return self.refresh();
        }
        let row = id.parse().ok().and_then(|i: usize| self.todos.get(i));
        match (self.document, row) {
            (Some(document), Some(t)) => document.reveal(t.start),
            _ => Ok(()),
        }
    }

    fn setting_changed(&mut self, _key: &str, _value: &Value) -> Result<()> {
        self.refresh()
    }

    fn event(&mut self, event: &Event) -> Result<()> {
        match event {
            Event::DocumentActivated { .. } => self.refresh(),
            // once the typing pauses
            Event::DocumentChanged { .. } => nex_plugin::timer("refresh", 150),
            Event::Timer { .. } => self.refresh(),
            _ => Ok(()),
        }
    }
}

nex_plugin::plugin!(TodoLens, "../plugin.toml");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_that_stand_alone() {
        let text = "a\r\n// TODO: é one\nTODOS and FIXME two TODO\nmy_TODO\n";
        let found = find(text, &["TODO", "FIXME"]);
        let words: Vec<_> = found.iter().map(|t| &text[t.start..t.end]).collect();
        assert_eq!(words, ["TODO", "FIXME"]);
        assert_eq!(found[0].text, "TODO: é one");
        assert_eq!((found[0].line, found[1].line), (1, 2));
        assert!(find("x", &[]).is_empty());
    }
}
