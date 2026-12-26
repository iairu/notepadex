//! Text pasted into a terminal. Programs that do not mark pasted text
//! (bracketed paste) take each line break as Enter, so the commands in it
//! run at once; and text from a web page can hold characters nobody sees.
//! In both cases the text is shown first.

use egui::text::{LayoutJob, TextFormat};
use egui::{FontId, RichText};

/// The most characters shown.
const SHOWN: usize = 20_000;

/// A control character that no pasted text needs: Esc would let the text end
/// the paste itself, Ctrl+C or Ctrl+U act on the line typed before.
fn control(c: char) -> bool {
    c.is_control() && !matches!(c, '\t' | '\n' | '\r')
}

/// A character that shows nothing, or changes the order the others show in.
/// Those that emoji and scripts such as Persian need there are not meant.
fn hidden(before: Option<char>, c: char, after: Option<char>) -> bool {
    let foreign = |c: Option<char>| c.is_some_and(|c| !c.is_ascii());
    match c {
        '\u{200c}'..='\u{200f}' => !(foreign(before) && foreign(after)),
        '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}' => {
            let again = matches!(
                before,
                Some('\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')
            );
            // (a keycap: a digit, this and U+20E3)
            again || !(foreign(before) || after == Some('\u{20e3}'))
        }
        '\u{ad}'
        | '\u{34f}'
        | '\u{61c}'
        | '\u{115f}'
        | '\u{1160}'
        | '\u{180e}'
        | '\u{200b}'
        | '\u{2028}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}'
        | '\u{3164}'
        | '\u{feff}'
        | '\u{ffa0}'
        | '\u{e0000}'..='\u{e007f}' => true,
        c => control(c),
    }
}

/// The characters of `text`, and whether each is hidden.
fn marked(text: &str) -> impl Iterator<Item = (char, bool)> + '_ {
    let mut before = None;
    let mut chars = text.chars().peekable();
    std::iter::from_fn(move || {
        let c = chars.next()?;
        let is = hidden(before, c, chars.peek().copied());
        before = Some(c);
        Some((c, is))
    })
}

/// How a hidden character is shown: `^[` for Esc, else `[U+200B]`.
fn name(c: char) -> String {
    match c as u32 {
        n @ 0..=0x1f => format!("^{}", (n as u8 + b'@') as char),
        n => format!("[U+{n:04X}]"),
    }
}

/// What the program gets for `text`: Enter for each line break, no control
/// characters, and the marks around it if it asked for them (`bracketed`).
pub fn bytes(text: &str, bracketed: bool) -> Vec<u8> {
    let mut text = text.replace("\r\n", "\r").replace('\n', "\r");
    // without Esc the text cannot end the paste itself
    text.retain(|c| !control(c));
    if bracketed {
        text = format!("\x1b[200~{text}\x1b[201~");
    }
    text.into_bytes()
}

/// What the user chose.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Answer {
    Paste,
    /// Without the line break at its end.
    NotRun,
    Cancel,
}

/// Text that waits for an answer.
pub struct Question {
    /// Its line breaks are `\n`.
    text: String,
    hidden: usize,
    /// The question was drawn before.
    drawn: bool,
}

impl Question {
    pub fn new(text: &str) -> Question {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        Question {
            hidden: marked(&text).filter(|c| c.1).count(),
            text,
            drawn: false,
        }
    }

    /// It would run something at once, or has something nobody sees.
    pub fn risky(&self, bracketed: bool) -> bool {
        self.hidden > 0 || self.runs(bracketed)
    }

    fn runs(&self, bracketed: bool) -> bool {
        !bracketed && self.text.contains('\n')
    }

    /// Its lines, without empty ones at the end.
    fn lines(&self) -> usize {
        self.text.trim_end_matches('\n').split('\n').count()
    }

    /// The text to paste after `answer`: nothing hidden is left in it.
    pub fn answered(&self, answer: Answer) -> Option<String> {
        let text: String = marked(&self.text).filter(|c| !c.1).map(|c| c.0).collect();
        match answer {
            Answer::Paste => Some(text),
            Answer::NotRun => Some(text.trim_end_matches('\n').to_string()),
            Answer::Cancel => None,
        }
    }

    /// The text with its hidden characters written out, and how many
    /// characters are not in it.
    fn preview(&self, ui: &egui::Ui) -> (LayoutJob, usize) {
        let font = FontId::monospace(13.0);
        let plain = TextFormat::simple(font.clone(), ui.visuals().text_color());
        let mut mark = TextFormat::simple(font, ui.visuals().extreme_bg_color);
        mark.background = ui.visuals().warn_fg_color;
        let mut job = LayoutJob::default();
        let mut run = String::new();
        for (c, is) in marked(&self.text).take(SHOWN) {
            if is {
                job.append(&std::mem::take(&mut run), 0.0, plain.clone());
                job.append(&name(c), 0.0, mark.clone());
            } else {
                run.push(c);
            }
        }
        job.append(&run, 0.0, plain);
        (job, self.text.chars().count().saturating_sub(SHOWN))
    }

    /// Asks. `bracketed`: as the program has it now.
    pub fn ui(&mut self, ctx: &egui::Context, bracketed: bool) -> Option<Answer> {
        let first = !std::mem::replace(&mut self.drawn, true);
        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::unique("terminal_paste")).show(ctx, |ui| {
            ui.set_width(crate::narrow::width(ui.ctx(), 520.0));
            ui.heading("Paste this into the terminal?");
            ui.add_space(8.0);
            let runs = self.runs(bracketed);
            let lines = self.lines();
            if runs {
                let has = if lines == 1 {
                    "The text ends with a line break.".to_string()
                } else {
                    format!("The text has {lines} lines.")
                };
                ui.label(format!("{has} The program in this terminal does not tell pasted text from typed text, so each line break acts as Enter and commands run at once."));
                ui.add_space(4.0);
            }
            if self.hidden > 0 {
                let what = if self.hidden == 1 {
                    "1 hidden character, marked below. It is".to_string()
                } else {
                    format!("{} hidden characters, marked below. They are", self.hidden)
                };
                ui.label(format!("The text has {what} left out when you paste."));
                ui.add_space(4.0);
            }
            let (job, more) = self.preview(ui);
            egui::Frame::group(ui.style())
                .fill(ui.visuals().extreme_bg_color)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(260.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| ui.add(egui::Label::new(job).wrap()));
                });
            if more > 0 {
                ui.label(RichText::new(format!("{more} more characters are not shown")).weak());
            }
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                let size = egui::vec2(75.0, 22.0);
                let mut button = |text: &str, a: Answer| {
                    let r = ui.add(egui::Button::new(text).min_size(size));
                    if r.clicked() {
                        answer = Some(a);
                    }
                    r
                };
                let no = button("Don't Paste", Answer::Cancel);
                if first {
                    // Enter typed right after the paste runs nothing
                    no.request_focus();
                }
                button("Paste", Answer::Paste);
                if runs && lines == 1 {
                    button("Paste Without Running", Answer::NotRun);
                }
            });
        });
        // (a click beside the box is no answer)
        if modal.is_top_modal && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            answer = answer.or(Some(Answer::Cancel));
        }
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_before_lines_run() {
        assert!(Question::new("one\ntwo").risky(false));
        assert!(Question::new("one\r\n").risky(false));
        assert!(!Question::new("one\ntwo\n").risky(true));
        assert!(!Question::new("\tone two").risky(false));
        let q = Question::new("ls\r\n\r\n");
        assert_eq!(q.lines(), 1);
        assert_eq!(q.answered(Answer::NotRun).as_deref(), Some("ls"));
        assert_eq!(q.answered(Answer::Paste).as_deref(), Some("ls\n\n"));
        assert_eq!(q.answered(Answer::Cancel), None);
    }

    #[test]
    fn finds_hidden_characters() {
        let q = Question::new("l\u{200b}s \u{202e}x\x15");
        assert_eq!(q.hidden, 3);
        assert!(q.risky(true));
        assert_eq!(q.answered(Answer::Paste).as_deref(), Some("ls x"));
        // emoji of several parts, a keycap, Persian
        for text in [
            "👩\u{200d}💻",
            "❤\u{fe0f}",
            "1\u{fe0f}\u{20e3}",
            "می\u{200c}خواهم",
        ] {
            assert_eq!(Question::new(text).hidden, 0, "{text}");
        }
        assert_eq!(
            (name('\x1b'), name('\u{200b}')),
            ("^[".into(), "[U+200B]".into())
        );
    }

    #[test]
    fn text_cannot_end_the_paste() {
        // taking out the mark once would leave another one
        let text = "a\x1b[20\x1b[201~1~\nb";
        let sent = String::from_utf8(bytes(text, true)).unwrap();
        assert_eq!(sent, "\x1b[200~a[20[201~1~\rb\x1b[201~");
        assert_eq!(bytes("a\r\nb\n", false), b"a\rb\r");
    }
}
