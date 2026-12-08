//! Parser for `MENU` and `DIALOG`/`DIALOGEX` resources.

use crate::defines::{Defines, Value};
use crate::lexer::{strip_comments, tokenize, Tok, Token};
use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum MenuItem {
    Separator,
    Item {
        text: String,
        /// Symbolic command name (`IDM_FILE_NEW`).
        id_name: String,
        id: i32,
        /// Extra options such as `GRAYED`, `CHECKED`, `HELP`.
        flags: Vec<String>,
    },
    Popup {
        text: String,
        items: Vec<MenuItem>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Menu {
    pub name: String,
    pub items: Vec<MenuItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlKind {
    PushButton,
    DefPushButton,
    CheckBox,
    RadioButton,
    GroupBox,
    /// Static text; alignment comes from `SS_RIGHT` / `SS_CENTER` styles.
    Text,
    Edit,
    ComboBox,
    ListBox,
    Icon,
    ScrollBar,
    /// Any other window class (`SysLink`, `msctls_updown32`, ...).
    Custom,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Control {
    pub kind: ControlKind,
    /// Window class as written for `CONTROL` statements, otherwise the
    /// implied class (`Button`, `Static`, `Edit`, ...).
    pub class: String,
    pub text: String,
    pub id_name: String,
    pub id: i32,
    /// Position and size in dialog units.
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub styles: Vec<String>,
    pub not_styles: Vec<String>,
    pub ex_styles: Vec<String>,
}

impl Control {
    pub fn has_style(&self, style: &str) -> bool {
        self.styles.iter().any(|s| s == style)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Dialog {
    pub name: String,
    pub id: i32,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub caption: String,
    pub styles: Vec<String>,
    pub ex_styles: Vec<String>,
    pub font_size: i32,
    pub font_name: String,
    pub controls: Vec<Control>,
}

impl Dialog {
    pub fn has_style(&self, style: &str) -> bool {
        self.styles.iter().any(|s| s == style)
    }

    pub fn control(&self, id_name: &str) -> Option<&Control> {
        self.controls.iter().find(|c| c.id_name == id_name)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Resources {
    pub menus: Vec<Menu>,
    pub dialogs: Vec<Dialog>,
}

impl Resources {
    pub fn menu(&self, name: &str) -> Option<&Menu> {
        self.menus.iter().find(|m| m.name == name)
    }

    pub fn dialog(&self, name: &str) -> Option<&Dialog> {
        self.dialogs.iter().find(|d| d.name == name)
    }

    pub fn extend(&mut self, other: Resources) {
        self.menus.extend(other.menus);
        self.dialogs.extend(other.dialogs);
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParseError {
    pub line: u32,
    pub message: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for ParseError {}

/// Parses a resource script. `defines` must already contain the symbols of
/// the headers the script includes.
pub fn parse(source: &str, defines: &Defines) -> Result<Resources, ParseError> {
    // Drop preprocessor lines; `#define`s inside the script itself are
    // picked up into a local copy of the table.
    let text = strip_comments(source);
    let mut local = defines.clone();
    local.load(&text);
    let mut body = String::with_capacity(text.len());
    for line in text.split('\n') {
        if !line.trim_start().starts_with('#') {
            body.push_str(line);
        }
        body.push('\n');
    }
    let toks = tokenize(&body, 1);
    let mut p = Parser {
        t: &toks,
        pos: 0,
        defs: &local,
    };
    p.resources()
}

struct Parser<'a> {
    t: &'a [Token],
    pos: usize,
    defs: &'a Defines,
}

type PResult<T> = Result<T, ParseError>;

const TEXT_FIRST: &[(&str, ControlKind, &str)] = &[
    ("LTEXT", ControlKind::Text, "Static"),
    ("RTEXT", ControlKind::Text, "Static"),
    ("CTEXT", ControlKind::Text, "Static"),
    ("PUSHBUTTON", ControlKind::PushButton, "Button"),
    ("DEFPUSHBUTTON", ControlKind::DefPushButton, "Button"),
    ("GROUPBOX", ControlKind::GroupBox, "Button"),
    ("CHECKBOX", ControlKind::CheckBox, "Button"),
    ("AUTOCHECKBOX", ControlKind::CheckBox, "Button"),
    ("AUTO3STATE", ControlKind::CheckBox, "Button"),
    ("STATE3", ControlKind::CheckBox, "Button"),
    ("RADIOBUTTON", ControlKind::RadioButton, "Button"),
    ("AUTORADIOBUTTON", ControlKind::RadioButton, "Button"),
    ("PUSHBOX", ControlKind::PushButton, "Button"),
];

const NO_TEXT: &[(&str, ControlKind, &str)] = &[
    ("EDITTEXT", ControlKind::Edit, "Edit"),
    ("COMBOBOX", ControlKind::ComboBox, "ComboBox"),
    ("LISTBOX", ControlKind::ListBox, "ListBox"),
    ("SCROLLBAR", ControlKind::ScrollBar, "ScrollBar"),
];

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&'a Tok> {
        self.t.get(self.pos).map(|t| &t.tok)
    }

    fn line(&self) -> u32 {
        self.t
            .get(self.pos)
            .or_else(|| self.t.last())
            .map(|t| t.line)
            .unwrap_or(0)
    }

    fn err<T>(&self, message: impl Into<String>) -> PResult<T> {
        Err(ParseError {
            line: self.line(),
            message: message.into(),
        })
    }

    fn next(&mut self) -> Option<&'a Tok> {
        let t = self.t.get(self.pos).map(|t| &t.tok);
        self.pos += 1;
        t
    }

    fn is_ident(&self, name: &str) -> bool {
        matches!(self.peek(), Some(Tok::Ident(s)) if s == name)
    }

    fn is_punct(&self, c: char) -> bool {
        matches!(self.peek(), Some(Tok::Punct(p)) if *p == c)
    }

    fn eat_comma(&mut self) -> bool {
        if self.is_punct(',') {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect_comma(&mut self) -> PResult<()> {
        if self.eat_comma() {
            Ok(())
        } else {
            self.err("expected ','")
        }
    }

    fn is_begin(&self) -> bool {
        self.is_ident("BEGIN") || self.is_punct('{')
    }

    fn is_end(&self) -> bool {
        self.is_ident("END") || self.is_punct('}')
    }

    fn expect_begin(&mut self) -> PResult<()> {
        if self.is_begin() {
            self.pos += 1;
            Ok(())
        } else {
            self.err("expected BEGIN")
        }
    }

    fn skip_line(&mut self, line: u32) {
        while self.t.get(self.pos).is_some_and(|t| t.line == line) {
            self.pos += 1;
        }
    }

    fn skip_block(&mut self) {
        let mut depth = 0;
        while self.pos < self.t.len() {
            if self.is_begin() {
                depth += 1;
            } else if self.is_end() {
                depth -= 1;
                if depth == 0 {
                    self.pos += 1;
                    return;
                }
            }
            self.pos += 1;
        }
    }

    fn int(&mut self) -> PResult<i32> {
        let mut pos = self.pos;
        match self.defs.eval(self.t, &mut pos) {
            Some(v) => {
                self.pos = pos;
                Ok(v as i32)
            }
            None => self.err("expected integer expression"),
        }
    }

    /// A string literal, or a macro expanding to one, or (for icons) a
    /// bare identifier / number which is kept as text.
    fn text(&mut self) -> PResult<String> {
        match self.next() {
            Some(Tok::Str(s)) => {
                let mut out = s.clone();
                // adjacent literals concatenate
                while let Some(Tok::Str(more)) = self.peek() {
                    out.push_str(more);
                    self.pos += 1;
                }
                Ok(out)
            }
            Some(Tok::Ident(name)) => Ok(match self.defs.get(name) {
                Some(Value::Str(s)) => s,
                _ => name.clone(),
            }),
            Some(Tok::Num(n)) => Ok(n.to_string()),
            _ => {
                self.pos -= 1;
                self.err("expected text")
            }
        }
    }

    /// Control or menu identifier: returns (symbolic name, numeric value).
    fn id(&mut self) -> PResult<(String, i32)> {
        let start = self.pos;
        let name = match self.peek() {
            Some(Tok::Ident(s)) => s.clone(),
            _ => String::new(),
        };
        let value = self.int().map_err(|_| ParseError {
            line: self.line(),
            message: format!("unknown identifier '{name}'"),
        })?;
        let single = self.pos == start + 1;
        Ok((if single { name } else { String::new() }, value))
    }

    /// `A | B | NOT C | 0x1` style list, kept symbolically.
    fn styles(&mut self, yes: &mut Vec<String>, no: &mut Vec<String>) -> PResult<()> {
        loop {
            let mut negated = false;
            if self.is_ident("NOT") {
                self.pos += 1;
                negated = true;
            }
            match self.next() {
                Some(Tok::Ident(s)) => {
                    if negated {
                        no.push(s.clone());
                    } else {
                        yes.push(s.clone());
                    }
                }
                Some(Tok::Num(n)) => {
                    if *n != 0 {
                        yes.push(format!("{n:#x}"));
                    }
                }
                _ => {
                    self.pos -= 1;
                    return self.err("expected style");
                }
            }
            if self.is_punct('|') {
                self.pos += 1;
            } else if !self.is_ident("NOT") {
                return Ok(());
            }
        }
    }

    fn resources(&mut self) -> PResult<Resources> {
        let mut res = Resources::default();
        while self.pos < self.t.len() {
            let line = self.line();
            let name = match self.next() {
                Some(Tok::Ident(s)) => s.clone(),
                Some(Tok::Num(n)) => n.to_string(),
                _ => {
                    self.skip_line(line);
                    continue;
                }
            };
            let kind = match self.peek() {
                Some(Tok::Ident(s)) => s.as_str(),
                _ => {
                    self.skip_line(line);
                    continue;
                }
            };
            match kind {
                "MENU" | "MENUEX" => {
                    self.pos += 1;
                    while !self.is_begin() && self.pos < self.t.len() {
                        self.pos += 1;
                    }
                    let items = self.menu_block()?;
                    res.menus.push(Menu { name, items });
                }
                "DIALOG" | "DIALOGEX" => {
                    self.pos += 1;
                    res.dialogs.push(self.dialog(name)?);
                }
                _ => {
                    // Single-line resources (ICON, BITMAP, CURSOR...) or
                    // block resources (VERSIONINFO, STRINGTABLE...).
                    self.skip_line(line);
                    let mut look = self.pos;
                    let next_line = self.t.get(look).map(|t| t.line);
                    // statements such as FILEVERSION precede BEGIN
                    while let Some(t) = self.t.get(look) {
                        match &t.tok {
                            Tok::Ident(s) if s == "BEGIN" => break,
                            Tok::Punct('{') => break,
                            _ if Some(t.line) == next_line => look += 1,
                            Tok::Ident(s)
                                if matches!(
                                    s.as_str(),
                                    "FILEVERSION"
                                        | "PRODUCTVERSION"
                                        | "FILEFLAGSMASK"
                                        | "FILEFLAGS"
                                        | "FILEOS"
                                        | "FILETYPE"
                                        | "FILESUBTYPE"
                                ) =>
                            {
                                let l = t.line;
                                while self.t.get(look).is_some_and(|t| t.line == l) {
                                    look += 1;
                                }
                            }
                            _ => break,
                        }
                    }
                    if kind == "VERSIONINFO" || kind == "STRINGTABLE" {
                        self.pos = look;
                        if self.is_begin() {
                            self.skip_block();
                        }
                    }
                }
            }
        }
        Ok(res)
    }

    fn menu_block(&mut self) -> PResult<Vec<MenuItem>> {
        self.expect_begin()?;
        let mut items = Vec::new();
        loop {
            if self.is_end() {
                self.pos += 1;
                return Ok(items);
            }
            match self.next() {
                Some(Tok::Ident(s)) if s == "MENUITEM" => {
                    if self.is_ident("SEPARATOR") {
                        self.pos += 1;
                        items.push(MenuItem::Separator);
                        continue;
                    }
                    let line = self.line();
                    let text = self.text()?;
                    self.expect_comma()?;
                    let (id_name, id) = self.id()?;
                    let mut flags = Vec::new();
                    while self.t.get(self.pos).is_some_and(|t| t.line == line) {
                        if let Some(Tok::Ident(f)) = self.next() {
                            flags.push(f.clone());
                        }
                    }
                    items.push(MenuItem::Item {
                        text,
                        id_name,
                        id,
                        flags,
                    });
                }
                Some(Tok::Ident(s)) if s == "POPUP" => {
                    let text = self.text()?;
                    while !self.is_begin() && self.pos < self.t.len() {
                        self.pos += 1;
                    }
                    let sub = self.menu_block()?;
                    items.push(MenuItem::Popup { text, items: sub });
                }
                None => return self.err("unterminated menu"),
                _ => {
                    self.pos -= 1;
                    return self.err("expected MENUITEM, POPUP or END");
                }
            }
        }
    }

    fn dialog(&mut self, name: String) -> PResult<Dialog> {
        let id = self.defs.int(&name).unwrap_or(0) as i32;
        // memory options carried over from 16-bit Windows
        while let Some(Tok::Ident(s)) = self.peek() {
            if matches!(
                s.as_str(),
                "DISCARDABLE" | "MOVEABLE" | "FIXED" | "PURE" | "IMPURE" | "PRELOAD" | "LOADONCALL"
            ) {
                self.pos += 1;
            } else {
                break;
            }
        }
        let x = self.int()?;
        self.expect_comma()?;
        let y = self.int()?;
        self.expect_comma()?;
        let w = self.int()?;
        self.expect_comma()?;
        let h = self.int()?;
        if self.eat_comma() {
            let _help_id = self.int()?;
        }
        let mut dlg = Dialog {
            name,
            id,
            x,
            y,
            w,
            h,
            caption: String::new(),
            styles: Vec::new(),
            ex_styles: Vec::new(),
            font_size: 8,
            font_name: String::new(),
            controls: Vec::new(),
        };
        let mut ignored = Vec::new();
        loop {
            if self.is_begin() {
                break;
            }
            let line = self.line();
            match self.next() {
                Some(Tok::Ident(s)) => match s.as_str() {
                    "STYLE" => self.styles(&mut dlg.styles, &mut ignored)?,
                    "EXSTYLE" => self.styles(&mut dlg.ex_styles, &mut ignored)?,
                    "CAPTION" => dlg.caption = self.text()?,
                    "FONT" => {
                        dlg.font_size = self.int()?;
                        self.expect_comma()?;
                        dlg.font_name = self.text()?;
                        self.skip_line(line);
                    }
                    _ => self.skip_line(line),
                },
                None => return self.err("unterminated dialog header"),
                _ => self.skip_line(line),
            }
        }
        self.expect_begin()?;
        loop {
            if self.is_end() {
                self.pos += 1;
                return Ok(dlg);
            }
            let Some(Tok::Ident(stmt)) = self.next() else {
                self.pos -= 1;
                return self.err("expected control statement");
            };
            let ctl = self.control(stmt)?;
            dlg.controls.push(ctl);
        }
    }

    fn rect(&mut self) -> PResult<(i32, i32, i32, i32)> {
        let x = self.int()?;
        self.expect_comma()?;
        let y = self.int()?;
        self.expect_comma()?;
        let w = self.int()?;
        self.expect_comma()?;
        let h = self.int()?;
        Ok((x, y, w, h))
    }

    fn control(&mut self, stmt: &str) -> PResult<Control> {
        let mut c = Control {
            kind: ControlKind::Custom,
            class: String::new(),
            text: String::new(),
            id_name: String::new(),
            id: 0,
            x: 0,
            y: 0,
            w: 0,
            h: 0,
            styles: Vec::new(),
            not_styles: Vec::new(),
            ex_styles: Vec::new(),
        };
        let mut ignored = Vec::new();
        if stmt == "CONTROL" {
            c.text = self.text()?;
            self.expect_comma()?;
            (c.id_name, c.id) = self.id()?;
            self.expect_comma()?;
            c.class = self.text()?;
            self.expect_comma()?;
            self.styles(&mut c.styles, &mut c.not_styles)?;
            self.expect_comma()?;
            (c.x, c.y, c.w, c.h) = self.rect()?;
            if self.eat_comma() {
                self.styles(&mut c.ex_styles, &mut ignored)?;
            }
            c.kind = classify(&c);
            return Ok(c);
        }
        if let Some((_, kind, class)) = TEXT_FIRST.iter().find(|(n, ..)| *n == stmt) {
            c.kind = *kind;
            c.class = class.to_string();
            c.text = self.text()?;
            self.expect_comma()?;
            match stmt {
                "RTEXT" => c.styles.push("SS_RIGHT".into()),
                "CTEXT" => c.styles.push("SS_CENTER".into()),
                _ => {}
            }
        } else if let Some((_, kind, class)) = NO_TEXT.iter().find(|(n, ..)| *n == stmt) {
            c.kind = *kind;
            c.class = class.to_string();
        } else if stmt == "ICON" {
            c.kind = ControlKind::Icon;
            c.class = "Static".into();
            c.text = self.text()?;
            self.expect_comma()?;
            (c.id_name, c.id) = self.id()?;
            self.expect_comma()?;
            c.x = self.int()?;
            self.expect_comma()?;
            c.y = self.int()?;
            if self.eat_comma() {
                c.w = self.int()?;
                self.expect_comma()?;
                c.h = self.int()?;
                if self.eat_comma() {
                    self.styles(&mut c.styles, &mut c.not_styles)?;
                    if self.eat_comma() {
                        self.styles(&mut c.ex_styles, &mut ignored)?;
                    }
                }
            }
            return Ok(c);
        } else {
            self.pos -= 1;
            return self.err(format!("unknown control statement '{stmt}'"));
        }
        (c.id_name, c.id) = self.id()?;
        self.expect_comma()?;
        (c.x, c.y, c.w, c.h) = self.rect()?;
        if self.eat_comma() {
            self.styles(&mut c.styles, &mut c.not_styles)?;
            if self.eat_comma() {
                self.styles(&mut c.ex_styles, &mut ignored)?;
            }
        }
        Ok(c)
    }
}

/// Maps a generic `CONTROL` statement to a control kind from its window
/// class and button/static styles.
fn classify(c: &Control) -> ControlKind {
    match c.class.to_ascii_lowercase().as_str() {
        "button" => {
            let has = |names: &[&str]| names.iter().any(|n| c.has_style(n));
            if has(&[
                "BS_AUTOCHECKBOX",
                "BS_CHECKBOX",
                "BS_AUTO3STATE",
                "BS_3STATE",
            ]) {
                ControlKind::CheckBox
            } else if has(&["BS_AUTORADIOBUTTON", "BS_RADIOBUTTON"]) {
                ControlKind::RadioButton
            } else if has(&["BS_GROUPBOX"]) {
                ControlKind::GroupBox
            } else if has(&["BS_DEFPUSHBUTTON"]) {
                ControlKind::DefPushButton
            } else {
                ControlKind::PushButton
            }
        }
        "static" => {
            if c.has_style("SS_ICON") {
                ControlKind::Icon
            } else {
                ControlKind::Text
            }
        }
        "edit" => ControlKind::Edit,
        "combobox" => ControlKind::ComboBox,
        "listbox" => ControlKind::ListBox,
        "scrollbar" => ControlKind::ScrollBar,
        _ => ControlKind::Custom,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RC: &str = r#"
#include <windows.h>
IDI_ICON ICON "icons/x.ico"
1 VERSIONINFO
FILEVERSION 1, 2, 3, 4
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        VALUE "A", "B\0"
    END
END
IDR_MENU MENU
BEGIN
    POPUP "&File"
    BEGIN
        MENUITEM "&New",   IDM_NEW
        MENUITEM SEPARATOR
        POPUP "Sub {} menu"
        BEGIN
            MENUITEM "Recent", IDM_NEW + 1, GRAYED
        END
    END
    MENUITEM "X", IDM_NEW, HELP
END
IDD_DLG DIALOGEX 0, 0, 100, 50
STYLE DS_SETFONT | WS_POPUP | WS_CAPTION
EXSTYLE WS_EX_TOOLWINDOW
CAPTION "Hello ""you"""
FONT 8, "MS Shell Dlg", 0, 0, 0x1
BEGIN
    LTEXT "Name:",IDC_STATIC,1,2,3,4
    RTEXT "Right",IDC_STATIC,1,2,3,4, NOT WS_GROUP
    EDITTEXT IDC_EDIT,5,6,7,8,ES_AUTOHSCROLL | ES_NUMBER
    CONTROL "Chec&k",IDC_CHECK,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,9,10,11,12
    CONTROL "",IDC_SPIN,"msctls_updown32",UDS_ARROWKEYS,1,1,1,1,WS_EX_CLIENTEDGE
    DEFPUSHBUTTON "OK",IDOK,1,1,50,14
END
"#;

    fn defs() -> Defines {
        let mut d = Defines::new();
        d.load("#define IDM_NEW 100\n#define IDD_DLG 2000\n#define IDC_STATIC -1\n#define IDC_EDIT 5\n#define IDC_CHECK 6\n#define IDC_SPIN 7\n#define IDOK 1\n");
        d
    }

    #[test]
    fn parses_menu() {
        let r = parse(RC, &defs()).unwrap();
        let m = r.menu("IDR_MENU").unwrap();
        assert_eq!(m.items.len(), 2);
        let MenuItem::Popup { text, items } = &m.items[0] else {
            panic!()
        };
        assert_eq!(text, "&File");
        assert_eq!(items.len(), 3);
        assert_eq!(
            items[0],
            MenuItem::Item {
                text: "&New".into(),
                id_name: "IDM_NEW".into(),
                id: 100,
                flags: vec![]
            }
        );
        let MenuItem::Popup { items: sub, .. } = &items[2] else {
            panic!()
        };
        assert_eq!(
            sub[0],
            MenuItem::Item {
                text: "Recent".into(),
                id_name: String::new(),
                id: 101,
                flags: vec!["GRAYED".into()]
            }
        );
    }

    #[test]
    fn parses_dialog() {
        let r = parse(RC, &defs()).unwrap();
        let d = r.dialog("IDD_DLG").unwrap();
        assert_eq!((d.id, d.w, d.h), (2000, 100, 50));
        assert_eq!(d.caption, "Hello \"you\"");
        assert_eq!(d.font_name, "MS Shell Dlg");
        assert!(d.has_style("WS_CAPTION"));
        assert_eq!(d.controls.len(), 6);
        assert_eq!(d.controls[1].not_styles, vec!["WS_GROUP"]);
        assert!(d.controls[1].has_style("SS_RIGHT"));
        assert_eq!(d.controls[2].kind, ControlKind::Edit);
        assert_eq!(d.controls[3].kind, ControlKind::CheckBox);
        assert_eq!((d.controls[3].x, d.controls[3].h), (9, 12));
        assert_eq!(d.controls[4].kind, ControlKind::Custom);
        assert_eq!(d.controls[4].ex_styles, vec!["WS_EX_CLIENTEDGE"]);
        assert_eq!(d.controls[5].kind, ControlKind::DefPushButton);
    }
}
