//! What a Notepad++ plugin does to the documents: it sends messages to the
//! two editors ("Scintilla"), with positions that need not be there. The
//! plugins themselves are programs for Windows, which this does not start.

use crate::npp::msgs::*;
use crate::uitest::driver::Ui;
use nex_damaged::Rng;
use serde::{Deserialize, Serialize};

/// A message to the first or the second editor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Message {
    second: bool,
    name: String,
    w: i32,
    l: i32,
    /// Given in place of `l`, and with [`Kind::Sized`] its length as `w`.
    text: String,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Two numbers.
    Numbers,
    /// A number and a text that ends in a zero.
    Text,
    /// The length of a text and the text.
    Sized,
    /// The size of a buffer, or a number, and the buffer.
    Buffer,
}

macro_rules! messages {
    ($($kind:ident: $($name:ident)*;)*) => {
        const MESSAGES: &[(&str, u32, Kind)] =
            &[$($((stringify!($name), $name, Kind::$kind),)*)*];
    };
}

// (not SCI_SETSAVEPOINT: a plugin that says so of text that is not saved
// has lost it itself)
messages! {
    Numbers:
        SCI_DELETERANGE SCI_CLEAR SCI_DELETEBACK SCI_NEWLINE SCI_TAB SCI_UNDO SCI_REDO
        SCI_SETCURRENTPOS SCI_SETANCHOR SCI_SETSEL SCI_GOTOPOS SCI_GOTOLINE
        SCI_SETEMPTYSELECTION SCI_SELECTALL SCI_SETSELECTIONSTART SCI_SETSELECTIONEND
        SCI_SETSELECTION SCI_ADDSELECTION SCI_CLEARSELECTIONS
        SCI_GETLINESELSTARTPOSITION SCI_ENSUREVISIBLE SCI_GETCHARAT SCI_LINEFROMPOSITION
        SCI_POSITIONFROMLINE SCI_GETLINEENDPOSITION SCI_LINELENGTH SCI_GETCOLUMN
        SCI_FINDCOLUMN SCI_POSITIONBEFORE SCI_POSITIONAFTER SCI_POSITIONRELATIVE
        SCI_COUNTCHARACTERS SCI_WORDSTARTPOSITION SCI_WORDENDPOSITION SCI_ISRANGEWORD
        SCI_GETLINEINDENTATION SCI_GETLINEINDENTPOSITION SCI_SETLINEINDENTATION
        SCI_SETLINESTATE SCI_SETFIRSTVISIBLELINE SCI_LINESCROLL SCI_POINTXFROMPOSITION
        SCI_POINTYFROMPOSITION SCI_POSITIONFROMPOINT SCI_CONVERTEOLS SCI_SETTABWIDTH
        SCI_SETINDENT SCI_MARKERDEFINE SCI_MARKERADD SCI_MARKERDELETE SCI_MARKERNEXT
        SCI_MARKERPREVIOUS SCI_MARKERLINEFROMHANDLE SCI_MARKERDELETEHANDLE
        SCI_INDICSETSTYLE SCI_SETINDICATORCURRENT SCI_SETINDICATORVALUE
        SCI_INDICATORFILLRANGE SCI_INDICATORCLEARRANGE SCI_INDICATORVALUEAT
        SCI_INDICATORSTART SCI_INDICATOREND SCI_ANNOTATIONSETSTYLE SCI_ANNOTATIONCLEARALL
        SCI_EOLANNOTATIONCLEARALL SCI_SETTARGETSTART SCI_SETTARGETEND SCI_SETTARGETRANGE
        SCI_TARGETWHOLEDOCUMENT SCI_TARGETFROMSELECTION SCI_SEARCHANCHOR SCI_COPYRANGE
        SCI_LINEDELETE SCI_LINEDUPLICATE SCI_UPPERCASE SCI_LOWERCASE SCI_SHOWLINES
        SCI_HIDELINES SCI_LINEDOWNEXTEND SCI_WORDRIGHTEXTEND SCI_DOCUMENTEND
        SCI_GETCHARACTERPOINTER SCI_GETRANGEPOINTER
        SCI_AUTOCCOMPLETE SCI_AUTOCCANCEL SCI_AUTOCSETORDER
        SCI_CALLTIPSETHLT SCI_CALLTIPCANCEL;
    Text:
        SCI_SETTEXT SCI_REPLACESEL SCI_INSERTTEXT SCI_ANNOTATIONSETTEXT
        SCI_EOLANNOTATIONSETTEXT SCI_AUTOCSHOW SCI_USERLISTSHOW SCI_CALLTIPSHOW
        SCI_SEARCHNEXT SCI_SEARCHPREV SCI_AUTOCSELECT;
    Sized:
        SCI_ADDTEXT SCI_APPENDTEXT SCI_REPLACETARGET SCI_REPLACETARGETMINIMAL
        SCI_SEARCHINTARGET SCI_COPYTEXT;
    Buffer:
        SCI_GETTEXT SCI_GETLINE SCI_GETCURLINE SCI_GETSELTEXT SCI_GETTARGETTEXT
        SCI_AUTOCGETCURRENTTEXT;
}

/// What a plugin's command does: some messages, undone in one step or not.
pub fn choose(ui: &mut Ui, rng: &mut Rng) -> Vec<Message> {
    let doc = ui.app().doc();
    let (size, lines) = (doc.len_chars() as i32, doc.len_lines() as i32);
    let number = |rng: &mut Rng| match rng.below(12) {
        0 => -1,
        1 => size + 1 + rng.below(100) as i32,
        2 => i32::MAX,
        3..=5 => rng.below(lines as usize + 1) as i32,
        6..=7 => rng.below(8) as i32,
        _ => rng.below(size as usize + 1) as i32,
    };
    let second = rng.below(5) == 0;
    let message = |name: &str| Message {
        second,
        name: name.into(),
        w: 0,
        l: 0,
        text: String::new(),
    };
    let mut all: Vec<Message> = (0..1 + rng.below(8))
        .map(|_| Message {
            w: number(rng),
            l: number(rng),
            text: super::steps::lines(rng, 2),
            ..message(MESSAGES[rng.below(MESSAGES.len())].0)
        })
        .collect();
    for m in &mut all {
        // (the line would get that many spaces: gigabytes)
        if m.name == "SCI_SETLINEINDENTATION" {
            m.l = m.l.min(1000);
        }
    }
    if rng.below(2) == 0 {
        all.insert(0, message("SCI_BEGINUNDOACTION"));
        all.push(message("SCI_ENDUNDOACTION"));
    }
    all
}

pub fn send(ui: &mut Ui, messages: &[Message]) {
    for m in messages {
        let known = MESSAGES.iter().find(|k| k.0 == m.name);
        let (number, kind) = match &m.name[..] {
            "SCI_BEGINUNDOACTION" => (SCI_BEGINUNDOACTION, Kind::Numbers),
            "SCI_ENDUNDOACTION" => (SCI_ENDUNDOACTION, Kind::Numbers),
            _ => match known {
                Some(k) => (k.1, k.2),
                None => continue,
            },
        };
        let mut w = m.w as isize as usize;
        let mut send = |number, w, l| {
            // SAFETY: each message gets what its kind says, which lives on.
            unsafe { crate::npp::sci_message(ui.app(), m.second as usize, number, w, l) }
        };
        // room for all there is, and an end after each selection
        let mut buffer = vec![0u8; send(SCI_GETLENGTH, 0, 0) as usize * 3 + 1000];
        let text = std::ffi::CString::new(m.text.clone()).unwrap_or_default();
        let l = match kind {
            Kind::Numbers => m.l as isize,
            Kind::Text => text.as_ptr() as isize,
            Kind::Sized => {
                w = m.text.len();
                text.as_ptr() as isize
            }
            Kind::Buffer => buffer.as_mut_ptr() as isize,
        };
        send(number, w, l);
    }
    ui.settle();
}
