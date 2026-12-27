//! Messages of a Notepad++ plugin that runs in a process of its own.
//!
//! Many `NPPM_*` and `SCI_*` messages carry pointers, which mean nothing in
//! another process. Here a message is taken apart into what its parameters
//! point at ([`pack`], where the plugin runs), and put together again around
//! memory of the process that answers it ([`answer`], in NotepadEX). What a
//! parameter is comes from the same tables on both sides, so NotepadEX
//! never follows a pointer it was sent.

use super::msgs::*;
use super::sci::{bytes_at, c_str, CharacterRange, TextRange, TextToFind};

/// The questions besides the messages that are passed on.
pub mod ask {
    /// A message to the main window: its number and what [`super::pack`] made.
    pub const NPP: isize = 0;
    /// One to a Scintilla window: the view first.
    pub const SCI: isize = 1;
    /// The text of a view, if it is not the one the plugin has.
    pub const TEXT: isize = 2;
    pub const DOCK: isize = 3;
    pub const TOOLBAR: isize = 4;
    pub const NEW_VIEW: isize = 5;
    pub const SESSION_FILES: isize = 6;
    pub const SAVE_SESSION: isize = 7;
    /// A menu command (`WM_COMMAND`).
    pub const COMMAND: isize = 8;
    /// The plugin does something that only works inside NotepadEX. With the
    /// name of the plugin it has a message for (`NPPM_MSGTOPLUGIN`), or none.
    pub const NEEDS_INSIDE: isize = 9;
    /// What a Scintilla window the plugin made shows ([`super::super::own`]).
    pub const OWN: isize = 10;
    /// The views to paint on, and what was painted ([`super::super::ink`]).
    pub const VIEWS: isize = 11;
    pub const INK: isize = 12;
}

// ----- bytes ------------------------------------------------------------------

/// Numbers and byte strings, one after the other.
#[derive(Default)]
pub struct Writer(pub Vec<u8>);

impl Writer {
    pub fn number(mut self, n: isize) -> Self {
        self.0.extend_from_slice(&(n as i64).to_le_bytes());
        self
    }

    pub fn bytes(self, b: &[u8]) -> Self {
        let mut w = self.number(b.len() as isize);
        w.0.extend_from_slice(b);
        w
    }

    pub fn text(self, s: &str) -> Self {
        self.bytes(s.as_bytes())
    }
}

pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub fn number(&mut self) -> Option<isize> {
        let (n, rest) = self.0.split_first_chunk::<8>()?;
        self.0 = rest;
        Some(i64::from_le_bytes(*n) as isize)
    }

    pub fn bytes(&mut self) -> Option<&'a [u8]> {
        let n = usize::try_from(self.number()?).ok()?;
        let (b, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(b)
    }

    pub fn text(&mut self) -> Option<String> {
        self.bytes()
            .map(|b| String::from_utf8_lossy(b).into_owned())
    }
}

// ----- parameters -------------------------------------------------------------

/// What a parameter is; the kinds of [`Param`] and those of `NPPM_*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Sci(Param),
    /// A NUL terminated UTF-16 string.
    Wide,
    /// A buffer for one, of as many characters as wParam says when `true`.
    OutWide(bool),
    /// A buffer of that many bytes.
    OutBytes(usize),
}

const NUMBER: Kind = Kind::Sci(Param::Number);

/// The most characters a buffer for a name or a path has.
const NAMES: usize = 0x1_0000;
/// The most bytes a plugin can ask for at once.
const LARGE: usize = 1 << 30;

/// The parameters of message `msg` to a Scintilla window.
fn sci_kinds(msg: u32) -> Option<(Kind, Kind)> {
    // answered where the plugin runs
    if matches!(msg, SCI_GETCHARACTERPOINTER | SCI_GETRANGEPOINTER) {
        return None;
    }
    let (w, l) = SCI_PARAMS
        .iter()
        .find(|(m, ..)| *m == msg)
        .map_or((Param::Number, Param::Number), |(_, w, l)| (*w, *l));
    (w != Param::Refused && l != Param::Refused).then_some((Kind::Sci(w), Kind::Sci(l)))
}

/// The parameters of message `msg` to the main window. None for those that
/// are not passed on as they are.
fn npp_kinds(msg: u32) -> Option<(Kind, Kind)> {
    let l = match msg {
        NPPM_GETCURRENTSCINTILLA
        | NPPM_GETCURRENTLANGTYPE
        | NPPM_ALLOCATECMDID
        | NPPM_ALLOCATEMARKER
        | NPPM_ALLOCATEINDICATOR
        | NPPM_GETNBUSERLANG
        | NPPM_GETEXTERNALLEXERAUTOINDENTMODE
        | NPPM_GETSHORTCUTBYCMDID => Kind::OutBytes(4),
        NPPM_GETDARKMODECOLORS => Kind::OutBytes(12 * 4),
        NPPM_GETNATIVELANGFILENAME => Kind::OutBytes(1),
        NPPM_SWITCHTOFILE
        | NPPM_DOOPEN
        | NPPM_RELOADFILE
        | NPPM_SAVECURRENTFILEAS
        | NPPM_SAVEFILE
        | NPPM_SETUNTITLEDNAME
        | NPPM_SETSTATUSBAR
        | NPPM_LOADSESSION
        | NPPM_SAVECURRENTSESSION
        | NPPM_DMMVIEWOTHERTAB => Kind::Wide,
        NPPM_DMMGETPLUGINHWNDBYNAME => return Some((Kind::Wide, Kind::Wide)),
        NPPM_GETFULLCURRENTPATH
        | NPPM_GETCURRENTDIRECTORY
        | NPPM_GETFILENAME
        | NPPM_GETNAMEPART
        | NPPM_GETEXTPART
        | NPPM_GETCURRENTWORD
        | NPPM_GETNPPDIRECTORY
        | NPPM_GETNPPFULLFILEPATH
        | NPPM_GETFILENAMEATCURSOR
        | NPPM_GETCURRENTLINESTR
        | NPPM_GETPLUGINSCONFIGDIR
        | NPPM_GETPLUGINHOMEPATH
        | NPPM_GETNPPSETTINGSDIRPATH
        | NPPM_GETSETTINGSONCLOUDPATH
        | NPPM_GETCURRENTCMDLINE => Kind::OutWide(true),
        NPPM_GETFULLPATHFROMBUFFERID | NPPM_GETLANGUAGENAME | NPPM_GETLANGUAGEDESC => {
            Kind::OutWide(false)
        }
        // their numbers
        NPPM_GETNBOPENFILES
        | NPPM_GETMENUHANDLE
        | NPPM_ENCODESCI
        | NPPM_DECODESCI
        | NPPM_ACTIVATEDOC
        | NPPM_LAUNCHFINDINFILESDLG
        | NPPM_DMMSHOW
        | NPPM_DMMHIDE
        | NPPM_DMMUPDATEDISPINFO
        | NPPM_SETCURRENTLANGTYPE
        | NPPM_GETCURRENTDOCINDEX
        | NPPM_SAVECURRENTFILE
        | NPPM_SAVEALLFILES
        | NPPM_SETMENUITEMCHECK
        | NPPM_GETWINDOWSVERSION
        | NPPM_MAKECURRENTBUFFERDIRTY
        | NPPM_MENUCOMMAND
        | NPPM_TRIGGERTABBARCONTEXTMENU
        | NPPM_GETNPPVERSION
        | NPPM_HIDETABBAR
        | NPPM_ISTABBARHIDDEN
        | NPPM_GETPOSFROMBUFFERID
        | NPPM_GETBUFFERIDFROMPOS
        | NPPM_GETCURRENTBUFFERID
        | NPPM_RELOADBUFFERID
        | NPPM_GETBUFFERLANGTYPE
        | NPPM_SETBUFFERLANGTYPE
        | NPPM_GETBUFFERENCODING
        | NPPM_SETBUFFERENCODING
        | NPPM_GETBUFFERFORMAT
        | NPPM_SETBUFFERFORMAT
        | NPPM_HIDETOOLBAR
        | NPPM_ISTOOLBARHIDDEN
        | NPPM_HIDEMENU
        | NPPM_ISMENUHIDDEN
        | NPPM_HIDESTATUSBAR
        | NPPM_ISSTATUSBARHIDDEN
        | NPPM_GETCURRENTNATIVELANGENCODING
        | NPPM_ALLOCATESUPPORTED_DEPRECATED
        | NPPM_SHOWDOCLIST
        | NPPM_ISDOCLISTSHOWN
        | NPPM_GETAPPDATAPLUGINSALLOWED
        | NPPM_GETCURRENTVIEW
        | NPPM_DOCLISTDISABLEEXTCOLUMN
        | NPPM_DOCLISTDISABLEPATHCOLUMN
        | NPPM_GETEDITORDEFAULTFOREGROUNDCOLOR
        | NPPM_GETEDITORDEFAULTBACKGROUNDCOLOR
        | NPPM_SETSMOOTHFONT
        | NPPM_SETEDITORBORDEREDGE
        | NPPM_DISABLEAUTOUPDATE
        | NPPM_REMOVESHORTCUTBYCMDID
        | NPPM_SETLINENUMBERWIDTHMODE
        | NPPM_GETLINENUMBERWIDTHMODE
        | NPPM_SETEXTERNALLEXERAUTOINDENTMODE
        | NPPM_ISAUTOINDENTON
        | NPPM_GETCURRENTMACROSTATUS
        | NPPM_ISDARKMODEENABLED
        | NPPM_GETBOOKMARKID
        | NPPM_GETTABCOLORID
        | NPPM_ADDSCNMODIFIEDFLAGS
        | NPPM_GETTOOLBARICONSETCHOICE
        | NPPM_DESTROYSCINTILLAHANDLE_DEPRECATED
        | NPPM_GETCURRENTLINE
        | NPPM_GETCURRENTCOLUMN => NUMBER,
        _ => return None,
    };
    Some((NUMBER, l))
}

fn kinds(sci: bool, msg: u32) -> Option<(Kind, Kind)> {
    if sci {
        sci_kinds(msg)
    } else {
        npp_kinds(msg)
    }
}

/// Whether a message is passed on to NotepadEX.
#[cfg(test)]
pub fn passes(sci: bool, msg: u32) -> bool {
    kinds(sci, msg).is_some()
}

// ----- where the plugin runs ------------------------------------------------------

/// The UTF-16 string at `p` as bytes, with its NUL.
unsafe fn wide_bytes(p: isize) -> Vec<u8> {
    let p = p as *const u16;
    let mut out = Vec::new();
    let mut n = 0;
    loop {
        let c = p.add(n).read_unaligned();
        out.extend_from_slice(&c.to_le_bytes());
        if c == 0 {
            return out;
        }
        n += 1;
    }
}

/// An XPM picture as the text of a file, if it is an array of strings.
unsafe fn pixmap(p: isize) -> Vec<u8> {
    let first = c_str(p);
    if first.trim_ascii_start().starts_with(b"/*") {
        return [first, b"\0"].concat();
    }
    let lines = p as *const *const u8;
    let head = String::from_utf8_lossy(c_str(lines.read() as isize)).into_owned();
    let n: Vec<usize> = head
        .split_whitespace()
        .map_while(|n| n.parse().ok())
        .collect();
    let count = match n[..] {
        [_, h, colours, ..] if h <= 4096 && colours <= 4096 => 1 + h + colours,
        _ => 1,
    };
    let mut out = b"/* XPM */\nstatic char *x[] = {\n".to_vec();
    for i in 0..count {
        let line = lines.add(i).read();
        if line.is_null() {
            break;
        }
        out.push(b'"');
        out.extend_from_slice(c_str(line as isize));
        out.extend_from_slice(b"\",\n");
    }
    out.extend_from_slice(b"};\0");
    out
}

/// Takes a message apart. `size`: how many bytes a picture or the styles of
/// a line have, for the message and its wParam. None when it means nothing
/// in another process.
///
/// # Safety
/// `w` and `l` are what the message expects.
pub unsafe fn pack(
    sci: bool,
    msg: u32,
    w: usize,
    l: isize,
    size: &mut dyn FnMut(Param, usize) -> usize,
) -> Option<Vec<u8>> {
    let (kw, kl) = kinds(sci, msg)?;
    let mut out = Writer::default();
    for (kind, value) in [(kw, w as isize), (kl, l)] {
        out = match kind {
            NUMBER => out.number(value),
            // a pointer: whether there is one, then what is there
            _ if value == 0 => out.number(0),
            _ => {
                out = out.number(1);
                match kind {
                    Kind::Sci(Param::Text) => out.bytes(c_str(value)),
                    Kind::Sci(Param::Counted) => out.bytes(bytes_at(value, w)),
                    Kind::Sci(p @ (Param::Styles | Param::Pixels)) => {
                        out.bytes(bytes_at(value, size(p, w).min(LARGE)))
                    }
                    Kind::Sci(Param::Pixmap) => out.bytes(&pixmap(value)),
                    Kind::Sci(Param::Range) => {
                        let r = (*(value as *const TextRange)).chrg;
                        out.number(r.cp_min).number(r.cp_max)
                    }
                    Kind::Sci(Param::Find) => {
                        let f = &*(value as *const TextToFind);
                        out.number(f.chrg.cp_min)
                            .number(f.chrg.cp_max)
                            .bytes(c_str(f.text as isize))
                    }
                    Kind::Wide => out.bytes(&wide_bytes(value)),
                    _ => out,
                }
            }
        };
    }
    Some(out.0)
}

/// Puts what [`answer`] gave where the plugin wants it.
///
/// # Safety
/// `l` is that of the message [`pack`] took apart.
pub unsafe fn unpack(sci: bool, msg: u32, l: isize, out: &[u8]) {
    if l == 0 || out.is_empty() {
        return;
    }
    let to = match kinds(sci, msg) {
        Some((_, Kind::Sci(Param::Range))) => (*(l as *const TextRange)).text,
        Some((_, Kind::Sci(Param::Find))) => (&raw mut (*(l as *mut TextToFind)).found).cast(),
        Some((_, Kind::Sci(Param::Out) | Kind::OutWide(_) | Kind::OutBytes(_))) => l as *mut u8,
        _ => return,
    };
    if !to.is_null() {
        std::ptr::copy_nonoverlapping(out.as_ptr(), to, out.len());
    }
}

// ----- in NotepadEX ---------------------------------------------------------------

/// A byte that is in no text, in UTF-8 or UTF-16: what is left of it in a
/// buffer was not written.
const BLANK: u8 = 0xFF;

/// Memory for a parameter. Of u64, so that structures are aligned in it.
struct Memory(Vec<u64>);

impl Memory {
    fn new(bytes: usize) -> Memory {
        Memory(vec![u64::MAX; bytes / 8 + 1])
    }

    fn at(&mut self) -> isize {
        self.0.as_mut_ptr() as isize
    }

    /// The bytes up to the last one that was written.
    fn written(&self) -> Vec<u8> {
        let mut b: Vec<u8> = self.0.iter().flat_map(|n| n.to_ne_bytes()).collect();
        let n = b.iter().rposition(|b| *b != BLANK).map_or(0, |i| i + 1);
        b.truncate(n);
        b
    }
}

/// Answers a message that was taken apart, with `send`, which gets it as if
/// it came from this process. The result, and what the message wrote.
/// None when it is not one that [`pack`] made.
pub fn answer(
    sci: bool,
    msg: u32,
    packed: &[u8],
    send: &mut dyn FnMut(u32, usize, isize) -> isize,
) -> Option<(isize, Vec<u8>)> {
    let (kw, kl) = kinds(sci, msg)?;
    let mut r = Reader(packed);
    // strings stay where they are until the message is answered; a NUL
    // follows each
    let mut first;
    let mut w = 0usize;
    if kw == NUMBER {
        w = r.number()? as usize;
    } else if r.number()? != 0 {
        first = [r.bytes()?, &[0, 0]].concat();
        w = first.as_mut_ptr() as usize;
    }
    if kl == NUMBER {
        return Some((send(msg, w, r.number()?), Vec::new()));
    }
    if r.number()? == 0 {
        // some messages read a buffer's address as "none"
        return Some((send(msg, w, 0), Vec::new()));
    }
    match kl {
        Kind::Sci(Param::Text | Param::Styles | Param::Pixmap | Param::Pixels) | Kind::Wide => {
            let bytes = r.bytes()?;
            // the document may have changed since these were counted
            let spare = match kl {
                Kind::Sci(p @ (Param::Styles | Param::Pixels)) => needed(p, w, send),
                _ => 0,
            };
            let mut b = bytes.to_vec();
            b.resize(bytes.len().max(spare) + 2, 0);
            Some((send(msg, w, b.as_ptr() as isize), Vec::new()))
        }
        Kind::Sci(Param::Counted) => {
            let b = [r.bytes()?, &[0]].concat();
            // wParam -1 stays: the string ends with its NUL
            let w = if w == usize::MAX { w } else { b.len() - 1 };
            Some((send(msg, w, b.as_ptr() as isize), Vec::new()))
        }
        Kind::Sci(Param::Out) => {
            // told how much room it takes when there is none
            let n = usize::try_from(send(msg, w, 0)).ok()?.min(LARGE);
            let mut m = Memory::new(n + 2);
            let result = send(msg, w, m.at());
            let mut out = m.written();
            if matches!(msg, SCI_ANNOTATIONGETSTYLES | SCI_MARGINGETSTYLES) {
                out = m.0.iter().flat_map(|n| n.to_ne_bytes()).collect();
                out.truncate(usize::try_from(result).unwrap_or(0));
            }
            Some((result, out))
        }
        Kind::Sci(Param::Range) => {
            let (from, to) = (r.number()?, r.number()?);
            let len = send(SCI_GETLENGTH, 0, 0);
            let end = if to < 0 { len } else { to.min(len) };
            // GetStyledText gives a style with each byte
            let room = (end - from.clamp(0, len)).max(0) as usize * 2 + 2;
            let mut m = Memory::new(room);
            let mut range = TextRange {
                chrg: CharacterRange {
                    cp_min: from,
                    cp_max: to,
                },
                text: m.at() as *mut u8,
            };
            let result = send(msg, w, &raw mut range as isize);
            Some((result, m.written()))
        }
        Kind::Sci(Param::Find) => {
            let chrg = CharacterRange {
                cp_min: r.number()?,
                cp_max: r.number()?,
            };
            let text = [r.bytes()?, &[0]].concat();
            let mut find = TextToFind {
                chrg,
                text: text.as_ptr(),
                found: CharacterRange {
                    cp_min: -1,
                    cp_max: -1,
                },
            };
            let result = send(msg, w, &raw mut find as isize);
            let found = if result < 0 {
                Vec::new()
            } else {
                [find.found.cp_min, find.found.cp_max]
                    .iter()
                    .flat_map(|n| n.to_ne_bytes())
                    .collect()
            };
            Some((result, found))
        }
        Kind::OutWide(counted) => {
            // no size given: Notepad++ takes it that the text fits
            let w = match (counted, w) {
                (true, 0) => NAMES,
                (true, w) => w.min(NAMES * 16),
                _ => w,
            };
            let mut m = Memory::new(if counted { w } else { NAMES } * 2 + 2);
            let result = send(msg, w, m.at());
            Some((result, m.written()))
        }
        Kind::OutBytes(n) => {
            let mut m = Memory::new(n);
            // -1 is a number too: nothing is left blank
            m.0.fill(0);
            let result = send(msg, w, m.at());
            let mut out: Vec<u8> = m.0.iter().flat_map(|n| n.to_ne_bytes()).collect();
            out.truncate(if result == 0 && msg != NPPM_GETNBUSERLANG {
                0
            } else {
                n
            });
            Some((result, out))
        }
        Kind::Sci(Param::Number | Param::Refused) => None,
    }
}

/// How many bytes the message reads for a parameter without a length.
fn needed(p: Param, w: usize, send: &mut dyn FnMut(u32, usize, isize) -> isize) -> usize {
    match p {
        Param::Styles => usize::try_from(send(SCI_ANNOTATIONGETTEXT, w, 0)).unwrap_or(0),
        // the largest picture it takes
        _ => 256 * 256 * 4,
    }
}

/// The size of the pictures that follow, from `SCI_RGBAIMAGESETWIDTH` and
/// `SCI_RGBAIMAGESETHEIGHT`: a picture is read with it.
#[derive(Default, Clone, Copy)]
pub struct Picture {
    width: usize,
    height: usize,
}

impl Picture {
    /// Watches the messages of a view.
    pub fn see(&mut self, msg: u32, w: usize) {
        match msg {
            SCI_RGBAIMAGESETWIDTH => self.width = w,
            SCI_RGBAIMAGESETHEIGHT => self.height = w,
            _ => {}
        }
    }

    pub fn bytes(&self) -> usize {
        self.width
            .saturating_mul(self.height)
            .saturating_mul(4)
            .min(LARGE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    /// What a plugin sends, answered by `f`.
    fn send(msg: u32, w: usize, l: isize, f: &mut dyn FnMut(u32, usize, isize) -> isize) -> isize {
        unsafe {
            let packed = pack(false, msg, w, l, &mut |_, _| 0).unwrap();
            let (r, out) = answer(false, msg, &packed, f).unwrap();
            unpack(false, msg, l, &out);
            r
        }
    }

    #[test]
    fn strings_and_buffers_of_the_main_window() {
        // two strings, the first of which may be missing
        let (name, module) = (wide("Panel"), wide("a.dll"));
        for given in [true, false] {
            let w = if given { name.as_ptr() as usize } else { 0 };
            let r = send(
                NPPM_DMMGETPLUGINHWNDBYNAME,
                w,
                module.as_ptr() as isize,
                &mut |_, w, l| unsafe {
                    assert_ne!(l, module.as_ptr() as isize, "memory of this side");
                    assert_eq!(wide_bytes(l), wide_bytes(module.as_ptr() as isize));
                    assert_eq!(w != 0, given);
                    if given {
                        assert_eq!(wide_bytes(w as isize), wide_bytes(name.as_ptr() as isize));
                    }
                    7
                },
            );
            assert_eq!(r, 7);
        }
        // only what was written comes back
        let path = wide("C:\\é.txt");
        let mut buffer = [0x7777u16; 32];
        send(
            NPPM_GETFULLCURRENTPATH,
            0,
            buffer.as_mut_ptr() as isize,
            &mut |_, w, l| unsafe {
                assert_eq!(w, NAMES, "a size, where Notepad++ needs none");
                std::ptr::copy_nonoverlapping(path.as_ptr(), l as *mut u16, path.len());
                1
            },
        );
        assert_eq!(&buffer[..path.len()], &path[..]);
        assert_eq!(buffer[path.len()], 0x7777);
        let mut n = 5i32;
        let at = &raw mut n as isize;
        send(NPPM_GETCURRENTSCINTILLA, 0, at, &mut |_, _, l| unsafe {
            *(l as *mut i32) = -1;
            1
        });
        assert_eq!(n, -1);
        send(NPPM_ALLOCATEMARKER, 0, at, &mut |_, _, _| 0);
        assert_eq!(n, -1, "refused: nothing is written");
    }

    #[test]
    fn what_is_not_a_message_is_not_answered() {
        let mut never = |_: u32, _: usize, _: isize| -> isize { panic!("answered") };
        assert!(!passes(false, NPPM_MSGTOPLUGIN));
        assert!(!passes(false, NPPMSG + 199));
        assert!(!passes(true, SCI_GETCHARACTERPOINTER));
        for packed in [&[][..], &[1; 8], &[0xFF; 40]] {
            assert!(answer(false, NPPM_DOOPEN, packed, &mut never).is_none());
            assert!(answer(true, SCI_FINDTEXTFULL, packed, &mut never).is_none());
        }
        assert!(answer(false, NPPM_MSGTOPLUGIN, &[0; 16], &mut never).is_none());
    }
}
