//! Notepad++'s `session.xml`: File > Load Session and Save Session, the
//! `-openSession` switch and `NPPM_LOADSESSION` / `NPPM_SAVESESSION`.
//!
//! ```xml
//! <NotepadPlus>
//!     <Session activeView="0">
//!         <mainView activeIndex="0">
//!             <File firstVisibleLine="0" startPos="12" endPos="12" lang="C++"
//!                   encoding="-1" userReadOnly="no" filename="C:\a.cpp" ...>
//!                 <Mark line="3" />
//!                 <Fold line="10" />
//!             </File>
//!         </mainView>
//!         <subView activeIndex="0" />
//!     </Session>
//! </NotepadPlus>
//! ```
//!
//! Notepad++ has two views. NotepadEX can have more: the files of the
//! third view and those after it are written in `<subView>`, where
//! Notepad++ opens them, with a `nexView="2"` (and so on) that tells
//! NotepadEX their view; `nexActive="yes"` marks the file such a view
//! shows and `nexActiveView` the view with the focus. Notepad++ ignores
//! attributes it does not know.
//!
//! A document cloned to the other view is a `<File>` with the same
//! `filename` in each view, as in Notepad++.
//!
//! `startPos` and `endPos` are byte offsets in the UTF-8 text (Scintilla's
//! positions): [`Session::byte_offsets`] tells so.

use crate::{Session, TabState};

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
    out
}

fn yes(b: bool) -> &'static str {
    if b {
        "yes"
    } else {
        "no"
    }
}

/// The `encoding` attribute: a code page, or -1 for none.
fn code_page(encoding: &str) -> i64 {
    encoding
        .strip_prefix("cp")
        .and_then(|n| n.parse().ok())
        .unwrap_or(-1)
}

/// The session as a `session.xml`. Its tabs should all have files
/// (Notepad++ leaves the others out of a saved session), `lang` the
/// Language menu name, and caret and anchor in bytes. `word_wrap` is View >
/// Word wrap, which Notepad++ keeps per file.
pub fn to_xml(session: &Session, word_wrap: bool) -> String {
    let focus_view = session.tabs.get(session.active).map_or(0, |t| t.view);
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<NotepadPlus>\n");
    out.push_str(&format!(
        "    <Session activeView=\"{}\"",
        focus_view.min(1)
    ));
    if focus_view > 1 {
        out.push_str(&format!(" nexActiveView=\"{focus_view}\""));
    }
    out.push_str(">\n");
    for (element, range) in [("mainView", 0..=0), ("subView", 1..=usize::MAX)] {
        let tabs: Vec<&TabState> = session
            .tabs
            .iter()
            .filter(|t| range.contains(&t.view))
            .collect();
        // the second view's shown file; with more views, the first one's
        let active = tabs
            .iter()
            .position(|t| t.shown && t.view == *range.start())
            .or_else(|| tabs.iter().position(|t| t.shown))
            .unwrap_or(0);
        if tabs.is_empty() {
            out.push_str(&format!("        <{element} activeIndex=\"{active}\" />\n"));
            continue;
        }
        out.push_str(&format!("        <{element} activeIndex=\"{active}\">\n"));
        for t in tabs {
            let name = t.name.as_deref().unwrap_or(&t.untitled);
            out.push_str(&format!(
                "            <File firstVisibleLine=\"{}\" xOffset=\"0\" scrollWidth=\"1\" startPos=\"{}\" endPos=\"{}\" selMode=\"0\" offset=\"0\" wrapCount=\"1\" lang=\"{}\" encoding=\"{}\" userReadOnly=\"{}\" filename=\"{}\" backupFilePath=\"\" originalFileLastModifTimestamp=\"0\" originalFileLastModifTimestampHigh=\"0\" tabColourId=\"{}\" RTL=\"{}\" wordWrap=\"{}\" tabPinned=\"{}\" mapFirstVisibleDisplayLine=\"-1\" mapFirstVisibleDocLine=\"-1\" mapLastVisibleDocLine=\"-1\" mapNbLine=\"-1\" mapHigherPos=\"-1\" mapWidth=\"-1\" mapHeight=\"-1\" mapKByteInDoc=\"512\" mapWrapIndentMode=\"-1\" mapIsWrap=\"no\"",
                t.first_line,
                t.anchor.unwrap_or(t.caret),
                t.caret,
                escape(t.lang.as_deref().unwrap_or("")),
                code_page(&t.encoding),
                yes(t.read_only),
                escape(name),
                t.colour.map_or(-1, i32::from),
                yes(t.rtl),
                yes(word_wrap),
                yes(t.pinned),
            ));
            if t.view > 1 {
                out.push_str(&format!(" nexView=\"{}\"", t.view));
                if t.shown {
                    out.push_str(" nexActive=\"yes\"");
                }
            }
            if t.marks.is_empty() && t.folds.is_empty() {
                out.push_str(" />\n");
                continue;
            }
            out.push_str(">\n");
            for line in &t.marks {
                out.push_str(&format!("                <Mark line=\"{line}\" />\n"));
            }
            for line in &t.folds {
                out.push_str(&format!("                <Fold line=\"{line}\" />\n"));
            }
            out.push_str("            </File>\n");
        }
        out.push_str(&format!("        </{element}>\n"));
    }
    out.push_str("    </Session>\n</NotepadPlus>\n");
    out
}

/// Reads a `session.xml`. `read_backup` reads a `backupFilePath` (the
/// unsaved text Notepad++ keeps of a document); it gives none when there
/// is no such file. None when `xml` is not a session.
pub fn from_xml(xml: &str, read_backup: impl Fn(&str) -> Option<String>) -> Option<Session> {
    let xml = xml.trim_start_matches('\u{feff}');
    let doc = roxmltree::Document::parse(xml).ok()?;
    let root = doc.root_element();
    if !root.has_tag_name("NotepadPlus") {
        return None;
    }
    let node = root.children().find(|n| n.has_tag_name("Session"))?;
    let num = |n: roxmltree::Node, a: &str| -> Option<i64> { n.attribute(a)?.trim().parse().ok() };
    let flag = |n: roxmltree::Node, a: &str| n.attribute(a).is_some_and(|v| v == "yes");
    let mut session = Session {
        byte_offsets: true,
        open: true,
        ..Default::default()
    };
    // (view, index of its shown tab) of each view
    let mut shown: Vec<(usize, usize)> = Vec::new();
    for (k, element) in ["mainView", "subView"].into_iter().enumerate() {
        let Some(view) = node.children().find(|n| n.has_tag_name(element)) else {
            continue;
        };
        let active = num(view, "activeIndex").unwrap_or(0).max(0) as usize;
        let mut index = 0;
        for f in view.children().filter(|n| n.has_tag_name("File")) {
            let Some(filename) = f.attribute("filename").filter(|s| !s.is_empty()) else {
                continue;
            };
            let backup = f
                .attribute("backupFilePath")
                .filter(|s| !s.is_empty())
                .and_then(&read_backup);
            // an untitled document ("new 1") has a name without a folder
            let untitled = backup.is_some() && !filename.contains(['/', '\\']);
            let lines = |tag: &str| -> Vec<usize> {
                f.children()
                    .filter(|n| n.has_tag_name(tag))
                    .filter_map(|n| num(n, "line"))
                    .filter(|l| *l >= 0)
                    .map(|l| l as usize)
                    .collect()
            };
            let view_no = match num(f, "nexView") {
                Some(v) if k == 1 && v >= 1 => v as usize,
                _ => k,
            };
            let caret = num(f, "endPos").unwrap_or(0).max(0) as usize;
            let anchor = num(f, "startPos").unwrap_or(caret as i64).max(0) as usize;
            let encoding = match num(f, "encoding") {
                Some(cp) if cp > 0 => format!("cp{cp}"),
                _ => String::new(),
            };
            let tab = TabState {
                name: (!untitled).then(|| filename.to_owned()),
                untitled: if untitled {
                    filename.to_owned()
                } else {
                    String::new()
                },
                dirty: backup.is_some(),
                text: backup,
                encoding,
                caret,
                anchor: (anchor != caret).then_some(anchor),
                first_line: num(f, "firstVisibleLine").unwrap_or(0).max(0) as usize,
                lang: f
                    .attribute("lang")
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                marks: lines("Mark"),
                folds: lines("Fold"),
                view: view_no,
                read_only: flag(f, "userReadOnly"),
                pinned: flag(f, "tabPinned"),
                colour: num(f, "tabColourId")
                    .filter(|c| (0..5).contains(c))
                    .map(|c| c as u8),
                rtl: flag(f, "RTL"),
                ..Default::default()
            };
            let i = session.tabs.len();
            if view_no > 1 {
                if flag(f, "nexActive") {
                    shown.push((view_no, i));
                }
            } else if index == active {
                shown.push((view_no, i));
            }
            index += 1;
            session.tabs.push(tab);
        }
    }
    if session.tabs.is_empty() && node.children().all(|n| !n.has_tag_name("mainView")) {
        return None;
    }
    // a view whose activeIndex is past its files shows its first one
    let views: std::collections::BTreeSet<usize> = session.tabs.iter().map(|t| t.view).collect();
    for v in views {
        if !shown.iter().any(|(w, _)| *w == v) {
            if let Some(i) = session.tabs.iter().position(|t| t.view == v) {
                shown.push((v, i));
            }
        }
    }
    for &(_, i) in &shown {
        session.tabs[i].shown = true;
    }
    // the same file in another view is a clone
    for i in 0..session.tabs.len() {
        let Some(name) = session.tabs[i].name.clone() else {
            continue;
        };
        let view = session.tabs[i].view;
        let twin = (0..i).find(|&j| {
            let t = &session.tabs[j];
            t.name.as_deref() == Some(&name)
                && t.view != view
                && t.clone_of.is_none()
                && !session.tabs.iter().any(|u| u.clone_of == Some(j))
        });
        session.tabs[i].clone_of = twin;
    }
    let focus_view = match num(node, "nexActiveView") {
        Some(v) if v > 1 => v as usize,
        _ => num(node, "activeView").unwrap_or(0).clamp(0, 1) as usize,
    };
    session.active = shown
        .iter()
        .find(|(v, _)| *v == focus_view)
        .or_else(|| shown.iter().find(|(v, _)| *v == 0))
        .or(shown.first())
        .map_or(0, |(_, i)| *i);
    Some(session)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, view: usize) -> TabState {
        TabState {
            name: Some(name.into()),
            view,
            ..Default::default()
        }
    }

    #[test]
    fn reads_notepad_plus_plus_sessions() {
        let xml = "\u{feff}<?xml version=\"1.0\" encoding=\"UTF-8\" ?>
<NotepadPlus>
    <Session activeView=\"1\">
        <mainView activeIndex=\"1\">
            <File firstVisibleLine=\"5\" startPos=\"3\" endPos=\"9\" lang=\"C++\" encoding=\"1252\" userReadOnly=\"no\" filename=\"C:\\a &amp; b.cpp\" backupFilePath=\"\" tabColourId=\"2\" RTL=\"no\" tabPinned=\"yes\">
                <Mark line=\"4\" />
                <Mark line=\"8\" />
                <Fold line=\"12\" />
            </File>
            <File firstVisibleLine=\"0\" startPos=\"0\" endPos=\"0\" lang=\"Normal text\" encoding=\"-1\" userReadOnly=\"yes\" filename=\"new 1\" backupFilePath=\"C:\\backup\\new 1@2024\" tabColourId=\"-1\" />
        </mainView>
        <subView activeIndex=\"0\">
            <File startPos=\"2\" endPos=\"2\" filename=\"C:\\a &amp; b.cpp\" RTL=\"yes\" />
            <File filename=\"/tmp/x.rs\" />
        </subView>
    </Session>
</NotepadPlus>";
        let s = from_xml(xml, |p| {
            (p == "C:\\backup\\new 1@2024").then(|| "draft".into())
        })
        .unwrap();
        assert!(s.byte_offsets);
        assert_eq!(s.tabs.len(), 4);
        let a = &s.tabs[0];
        assert_eq!(a.name.as_deref(), Some("C:\\a & b.cpp"));
        assert_eq!((a.anchor, a.caret, a.first_line), (Some(3), 9, 5));
        assert_eq!(a.lang.as_deref(), Some("C++"));
        assert_eq!(a.encoding, "cp1252");
        assert_eq!(a.marks, vec![4, 8]);
        assert_eq!(a.folds, vec![12]);
        assert_eq!(a.colour, Some(2));
        assert!(a.pinned && !a.shown && !a.read_only);
        // an untitled document with Notepad++'s backup of its text
        let b = &s.tabs[1];
        assert_eq!((b.name.as_deref(), b.untitled.as_str()), (None, "new 1"));
        assert_eq!(b.text.as_deref(), Some("draft"));
        assert!(b.dirty && b.read_only && b.shown);
        // the same file in the second view is a clone
        let c = &s.tabs[2];
        assert_eq!(
            (c.view, c.clone_of, c.anchor, c.caret),
            (1, Some(0), None, 2)
        );
        assert!(c.rtl && c.shown);
        assert!(!s.tabs[3].shown);
        // the focus is in the second view
        assert_eq!(s.active, 2);
    }

    #[test]
    fn refuses_what_is_not_a_session() {
        assert!(from_xml("not xml", |_| None).is_none());
        assert!(from_xml("<NotepadPlus><GUIConfigs/></NotepadPlus>", |_| None).is_none());
        assert!(from_xml("<Other><Session/></Other>", |_| None).is_none());
        let empty = from_xml(
            "<NotepadPlus><Session activeView=\"0\"><mainView activeIndex=\"0\" /></Session></NotepadPlus>",
            |_| None,
        )
        .unwrap();
        assert!(empty.tabs.is_empty());
    }

    /// From a damaged session file.
    #[test]
    fn a_view_with_a_huge_number_is_written() {
        let session = Session {
            tabs: vec![file("/a.txt", 0), file("/b.txt", usize::MAX)],
            ..Default::default()
        };
        assert!(to_xml(&session, false).contains("/b.txt"));
    }

    #[test]
    fn round_trip_with_more_than_two_views() {
        let session = Session {
            active: 3,
            tabs: vec![
                TabState {
                    anchor: Some(1),
                    caret: 4,
                    first_line: 2,
                    lang: Some("Python".into()),
                    marks: vec![0, 3],
                    folds: vec![7],
                    shown: true,
                    pinned: true,
                    colour: Some(4),
                    encoding: "cp1250".into(),
                    ..file("/a \"q\" <x>.py", 0)
                },
                TabState {
                    lang: Some("Normal text".into()),
                    read_only: true,
                    ..file("/b.txt", 0)
                },
                TabState {
                    shown: true,
                    lang: Some("Python".into()),
                    clone_of: Some(0),
                    ..file("/a \"q\" <x>.py", 1)
                },
                TabState {
                    shown: true,
                    rtl: true,
                    lang: Some("Normal text".into()),
                    ..file("/c.txt", 2)
                },
                TabState {
                    lang: Some("Normal text".into()),
                    ..file("/d.txt", 3)
                },
            ],
            ..Default::default()
        };
        let xml = to_xml(&session, true);
        assert!(xml.contains("<Session activeView=\"1\" nexActiveView=\"2\">"));
        assert!(xml.contains("wordWrap=\"yes\""));
        let back = from_xml(&xml, |_| None).unwrap();
        assert_eq!(back.active, 3);
        let strip = |s: &Session| -> Vec<TabState> {
            s.tabs
                .iter()
                .map(|t| TabState {
                    encoding: t.encoding.clone(),
                    ..t.clone()
                })
                .collect()
        };
        let mut want = strip(&session);
        // the fourth view shows its only file
        want[4].shown = true;
        assert_eq!(strip(&back), want);
    }
}
