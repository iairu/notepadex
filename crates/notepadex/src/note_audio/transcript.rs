//! The transcript of a recording in a note: a list below it whose times are
//! links into the sound, `- [00:05](recording.ogg#t=5.2) What was said`.
//! Every Markdown program shows it, and browsers play from there.

use nex_core::Document;
use nex_speech::whisper::Segment;
use nex_speech::write::clock;

/// A line of a transcript.
#[derive(Debug, Clone, PartialEq)]
pub struct Cue {
    pub line: usize,
    /// The link without the time.
    pub src: String,
    pub seconds: f64,
    /// The link as it is written.
    pub url: String,
}

/// The file and the time a link names: `recording.ogg#t=65.5`, `#t=1:05`.
pub fn split_time(url: &str) -> Option<(&str, f64)> {
    let (src, time) = url.split_once("#t=")?;
    if !crate::live_images::is_sound(src) {
        return None;
    }
    let time = time.split([',', '&']).next()?;
    let mut seconds = 0.0;
    for part in time.trim_end_matches('s').split(':') {
        let n: f64 = part.parse().ok()?;
        seconds = seconds * 60.0 + n;
    }
    (seconds.is_finite() && seconds >= 0.0).then_some((src, seconds))
}

/// Every time a note links to, in the order of its lines.
pub fn cues(doc: &Document) -> Vec<Cue> {
    let mut out = Vec::new();
    for line in 0..doc.len_lines() {
        let text = doc.line_text(line);
        if !text.contains("#t=") {
            continue;
        }
        for (at, _) in text.match_indices("](") {
            let rest = &text[at + 2..];
            let Some(url) = rest.split([')', ' ']).next() else {
                continue;
            };
            if let Some((src, seconds)) = split_time(url) {
                out.push(Cue {
                    line,
                    src: src.to_string(),
                    seconds,
                    url: url.to_string(),
                });
            }
        }
    }
    out
}

/// The lines of the list for what was said in `src`.
pub fn lines(src: &str, segments: &[Segment]) -> Vec<String> {
    let mut out = Vec::new();
    for s in segments {
        let text = s.text.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.is_empty() || nex_speech::spoken::is_noise(&text) {
            continue;
        }
        let start = f64::from((s.start.max(0.0) * 10.0).round()) / 10.0;
        out.push(format!("- [{}]({src}#t={start}) {text}", clock(s.start)));
    }
    out
}

/// Writes `lines` below the recording `src` of the note, as one undo step.
/// False when the recording is not in the note any more.
pub fn place(doc: &mut Document, src: &str, lines: &[String]) -> bool {
    let found = (0..doc.len_lines()).find(|&l| {
        let text = doc.line_text(l);
        text.contains(src)
            && crate::live_images::images_of(&text)
                .iter()
                .any(|s| s == src)
    });
    let Some(line) = found else { return false };
    let eol = doc.eol.as_str().to_string();
    let mut text = format!("{eol}{eol}{}", lines.join(&eol));
    if line + 1 < doc.len_lines() && !doc.line_text(line + 1).trim().is_empty() {
        text.push_str(&eol);
    }
    insert_at(doc, doc.line_end(line), &text);
    true
}

/// Puts `text` at `at`; the caret and the selection stay on their text.
pub fn insert_at(doc: &mut Document, at: usize, text: &str) {
    let sel = doc.sel;
    let n = text.chars().count();
    doc.replace_range(at, at, text);
    let moved = |p: usize| if p > at { p + n } else { p };
    doc.select(moved(sel.anchor), moved(sel.caret));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(start: f32, text: &str) -> Segment {
        Segment {
            start,
            end: start + 1.0,
            text: text.into(),
        }
    }

    #[test]
    fn times_in_links() {
        assert_eq!(split_time("a.ogg#t=5.2"), Some(("a.ogg", 5.2)));
        assert_eq!(split_time("a.mp3#t=1:05"), Some(("a.mp3", 65.0)));
        assert_eq!(split_time("a.mp3#t=1:00:05,70"), Some(("a.mp3", 3605.0)));
        for no in ["a.ogg", "a.md#t=5", "a.ogg#t=x", "a.ogg#t="] {
            assert_eq!(split_time(no), None, "{no}");
        }
    }

    #[test]
    fn a_transcript_goes_below_its_recording() {
        let mut d = Document::from_bytes(b"# Talk\n![Recording](rec%20a.ogg)\nmy notes\n");
        let caret = d.len_chars() - 3;
        d.set_caret(caret, false);
        let all = [
            said(0.0, " Hello there."),
            said(4.0, " [BLANK_AUDIO]"),
            said(65.24, " And  so on."),
        ];
        let lines = lines("rec%20a.ogg", &all);
        assert!(place(&mut d, "rec%20a.ogg", &lines));
        assert_eq!(
            d.text(),
            "# Talk\n![Recording](rec%20a.ogg)\n\n\
             - [00:00](rec%20a.ogg#t=0) Hello there.\n\
             - [01:05](rec%20a.ogg#t=65.2) And so on.\n\
             \nmy notes\n"
        );
        // the caret is where it was in the text
        assert_eq!(d.slice(d.sel.caret, d.len_chars()), "es\n");
        let found = cues(&d);
        assert_eq!(found.len(), 2);
        assert_eq!((found[1].line, found[1].seconds), (4, 65.2));
        assert_eq!(found[1].src, "rec%20a.ogg");
        d.undo();
        assert_eq!(cues(&d), []);
        assert!(!place(&mut d, "other.ogg", &lines));
    }
}
