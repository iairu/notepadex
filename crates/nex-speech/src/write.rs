//! The transcript of a file, as a document: text, text with times, or
//! subtitles.

use crate::whisper::Segment;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Format {
    /// Paragraphs, a new one after a pause.
    #[default]
    Text,
    /// A line a sentence, with the time it starts.
    Times,
    /// SubRip subtitles.
    Srt,
    /// WebVTT subtitles.
    Vtt,
}

impl Format {
    pub const ALL: [Format; 4] = [Format::Text, Format::Times, Format::Srt, Format::Vtt];

    /// Its name in the settings.
    pub fn id(self) -> &'static str {
        match self {
            Format::Text => "text",
            Format::Times => "times",
            Format::Srt => "srt",
            Format::Vtt => "vtt",
        }
    }

    pub fn from_id(id: &str) -> Option<Format> {
        Format::ALL.into_iter().find(|f| f.id() == id)
    }

    pub fn title(self) -> &'static str {
        match self {
            Format::Text => "Text",
            Format::Times => "Text with times",
            Format::Srt => "Subtitles (SRT)",
            Format::Vtt => "Subtitles (WebVTT)",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Format::Text | Format::Times => "txt",
            Format::Srt => "srt",
            Format::Vtt => "vtt",
        }
    }
}

/// A silence this long (in seconds) starts a paragraph, once the sentence
/// is over.
const PARAGRAPH: f32 = 2.0;

/// `1:02:03`, or `02:03` within the first hour.
pub fn clock(seconds: f32) -> String {
    let s = seconds.max(0.0) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

fn stamp(seconds: f32, point: char) -> String {
    let ms = (seconds.max(0.0) as f64 * 1000.0).round() as u64;
    format!(
        "{:02}:{:02}:{:02}{point}{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

/// The text of `segments` in `format`. Each of them can be written as it
/// comes: a later one never changes what is there (see [`Writer`]).
pub fn write(segments: &[Segment], format: Format) -> String {
    let mut w = Writer::new(format);
    let mut out = w.start().to_string();
    for s in segments {
        out.push_str(&w.next(s));
    }
    out.push_str(w.end());
    out
}

/// Writes segments one by one, while they are still coming.
pub struct Writer {
    format: Format,
    count: usize,
    last_end: f32,
    last: Option<char>,
}

impl Writer {
    pub fn new(format: Format) -> Writer {
        Writer {
            format,
            count: 0,
            last_end: 0.0,
            last: None,
        }
    }

    /// What the document starts with.
    pub fn start(&self) -> &'static str {
        match self.format {
            Format::Vtt => "WEBVTT\n",
            _ => "",
        }
    }

    pub fn next(&mut self, s: &Segment) -> String {
        let text = s.text.trim();
        if text.is_empty() {
            return String::new();
        }
        self.count += 1;
        let first = self.count == 1;
        let out = match self.format {
            Format::Text => {
                let over = self.last.is_some_and(|c| ".!?…。？！\"”»".contains(c));
                let space = if first {
                    ""
                } else if over && s.start - self.last_end >= PARAGRAPH {
                    "\n\n"
                } else if s.text.starts_with(' ') {
                    " "
                } else {
                    // Japanese, Chinese: no spaces
                    ""
                };
                format!("{space}{text}")
            }
            Format::Times => format!("[{}] {text}\n", clock(s.start)),
            Format::Srt => format!(
                "{}{}\n{} --> {}\n{text}\n",
                if first { "" } else { "\n" },
                self.count,
                stamp(s.start, ','),
                stamp(s.end, ',')
            ),
            Format::Vtt => format!(
                "\n{} --> {}\n{}\n",
                stamp(s.start, '.'),
                stamp(s.end, '.'),
                text.replace("-->", "->")
            ),
        };
        self.last_end = s.end;
        self.last = text.chars().last();
        out
    }

    /// What the document ends with.
    pub fn end(&self) -> &'static str {
        match self.format {
            Format::Text if self.count > 0 => "\n",
            _ => "",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said() -> Vec<Segment> {
        let s = |start, end, text: &str| Segment {
            start,
            end,
            text: text.into(),
        };
        vec![
            s(0.0, 2.5, " Hello there."),
            s(2.5, 4.0, " How are you?"),
            s(7.0, 3723.5, " Fine."),
        ]
    }

    #[test]
    fn paragraphs() {
        assert_eq!(
            write(&said(), Format::Text),
            "Hello there. How are you?\n\nFine.\n"
        );
        assert_eq!(write(&[], Format::Text), "");
    }

    #[test]
    fn times() {
        assert_eq!(
            write(&said(), Format::Times),
            "[00:00] Hello there.\n[00:02] How are you?\n[00:07] Fine.\n"
        );
        assert_eq!(clock(3723.5), "1:02:03");
    }

    #[test]
    fn subtitles() {
        assert!(write(&said(), Format::Srt)
            .starts_with("1\n00:00:00,000 --> 00:00:02,500\nHello there.\n\n2\n00:00:02,500 --> "));
        let vtt = write(&said(), Format::Vtt);
        assert!(vtt.starts_with("WEBVTT\n\n00:00:00.000 --> 00:00:02.500\nHello there.\n\n"));
        assert!(vtt.ends_with("00:00:07.000 --> 01:02:03.500\nFine.\n"));
    }

    #[test]
    fn ids_round_trip() {
        for f in Format::ALL {
            assert_eq!(Format::from_id(f.id()), Some(f));
        }
    }
}
