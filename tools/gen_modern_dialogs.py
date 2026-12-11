#!/usr/bin/env python3
"""Generates resources/notepadex/modern.rc: NotepadEX's own layouts of the
Notepad++ dialogs.

Usage: tools/gen_modern_dialogs.py

Every control of a dialog is taken from its original template (identifier,
text, class and styles, in the original order, so radio groups and the tab
order stay as they were); only its position and size come from the layouts
below. A layout is a tree of rows, stacks, columns and cards (group boxes),
measured in dialog units, so the controls line up on one grid with the same
spacing on every page. New captions and texts are added as IDC_STATIC
controls. The generator stops if a control of the original is left out.
"""
import os, re, sys

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
NPP = os.path.join(ROOT, "resources", "npp")
OUT = os.path.join(ROOT, "resources", "notepadex", "modern.rc")

# ----------------------------------------------------------------- parsing

TEXT_KINDS = {"LTEXT", "RTEXT", "CTEXT", "GROUPBOX", "PUSHBUTTON", "DEFPUSHBUTTON",
              "CHECKBOX", "AUTOCHECKBOX", "RADIOBUTTON", "AUTORADIOBUTTON", "ICON"}
NO_TEXT_KINDS = {"EDITTEXT", "COMBOBOX", "LISTBOX", "SCROLLBAR"}


def split_args(s):
    """Splits at the commas that are not inside a string."""
    out, cur, q = [], "", False
    i = 0
    while i < len(s):
        ch = s[i]
        if ch == '"':
            # "" inside a string is a quote
            if q and i + 1 < len(s) and s[i + 1] == '"':
                cur += '""'
                i += 2
                continue
            q = not q
        if ch == "," and not q:
            out.append(cur.strip())
            cur = ""
        else:
            cur += ch
        i += 1
    out.append(cur.strip())
    return out


class Ctl:
    def __init__(self, kind, args):
        self.kind = kind
        self.args = args
        if kind == "CONTROL":
            self.text, self.id, self.cls, self.styles = args[0], args[1], args[2], args[3]
            self.pos = 4
        elif kind in NO_TEXT_KINDS:
            self.text, self.id, self.cls, self.styles = None, args[0], None, None
            self.pos = 1
        else:
            self.text, self.id, self.cls, self.styles = args[0], args[1], None, None
            self.pos = 2
        self.x, self.y, self.w, self.h = (int(v) for v in args[self.pos:self.pos + 4])
        self.placed = False
        self.new = False

    def emit(self):
        args = list(self.args)
        if self.kind == "COMBOBOX":
            # the height of a combo box is its drop-down list's
            self.h = max(self.h, 80)
        args[self.pos:self.pos + 4] = [str(self.x), str(self.y), str(self.w), str(self.h)]
        if self.kind in NO_TEXT_KINDS:
            return "    %-15s %s" % (self.kind, ",".join(args))
        return "    %-15s %s" % (self.kind, ",".join(args))


class Raw:
    """A line the generator does not read (a preprocessor line): kept."""

    def __init__(self, line):
        self.line, self.id, self.text = line, None, ""
        self.placed = True

    def emit(self):
        return "    " + self.line


def strip_comment(line):
    """The line without a // comment (one outside a string)."""
    q = False
    for i, ch in enumerate(line):
        if ch == '"':
            q = not q
        elif ch == "/" and not q and line[i:i + 2] == "//":
            return line[:i]
    return line


def parse_rc(text):
    dialogs = {}
    lines = text.replace("\r", "").split("\n")
    i = 0
    while i < len(lines):
        m = re.match(r"^(\w+)\s+DIALOGEX?\s+(.*)$", lines[i])
        if not m:
            i += 1
            continue
        name = m.group(1)
        header = [lines[i]]
        i += 1
        while not lines[i].strip().startswith("BEGIN") and lines[i].strip() != "{":
            header.append(lines[i])
            i += 1
        i += 1
        ctls = []
        buf = ""
        while lines[i].strip() not in ("END", "}"):
            line = strip_comment(lines[i]).rstrip()
            i += 1
            if not line.strip():
                continue
            buf = (buf + " " + line.strip()) if buf else line.strip()
            if buf.endswith(",") or buf.endswith("|"):
                continue
            parts = buf.split(None, 1)
            try:
                ctls.append(Ctl(parts[0], split_args(parts[1])))
            except (IndexError, ValueError):
                ctls.append(Raw(buf))
            buf = ""
        dialogs[name] = (header, ctls)
        i += 1
    return dialogs


def load_sources():
    dialogs = {}
    for dirpath, _, files in os.walk(NPP):
        for f in sorted(files):
            if f.endswith(".rc"):
                dialogs.update(parse_rc(open(os.path.join(dirpath, f), encoding="utf-8").read()))
    # NotepadEX's own pages, from resources.rs
    rs = open(os.path.join(ROOT, "crates", "notepadex", "src", "resources.rs"), encoding="utf-8").read()
    m = re.search(r'const NOTEPADEX_RC: &str = r#"(.*?)"#;', rs, re.S)
    dialogs.update(parse_rc(m.group(1)))
    return dialogs


SOURCES = load_sources()

# ------------------------------------------------------------------ layout

PAD_X, PAD_TOP, PAD_BOTTOM = 8, 15, 7     # inside a card
ROW_GAP = 3                              # between rows
CARD_GAP = 7                             # between cards
INDENT = 12                              # a setting that depends on the one above

H = {"chk": 10, "txt": 8, "fld": 12, "cmb": 12, "btn": 14, "sld": 13, "lst": 60}


class Node:
    fill = False

    def width(self):
        return getattr(self, "w", None)


class Item(Node):
    """A control of the original dialog, `key` being its identifier (or
    "STATIC:<text>" for an IDC_STATIC one)."""

    def __init__(self, key, kind, w=None, h=None, indent=0, as_=None, text=None, dy=0, overlay=False):
        self.key, self.kind = key, kind
        self.overlay = overlay  # drawn over what is above: takes no room
        self.w = w
        self.fill = w is None
        self.h = h if h is not None else H[kind]
        self.indent = indent
        self.as_ = as_      # a new keyword (LTEXT for an RTEXT label)
        self.text = text    # a new caption
        self.dy = dy

    def measure(self, w):
        return 0 if self.overlay else self.h

    def place(self, d, x, y, w):
        c = d.get(self.key)
        width = self.w if self.w is not None and not isinstance(self, New) else w - self.indent
        c.x, c.y, c.w, c.h = x + self.indent, y + self.dy, width, self.h
        if self.as_:
            c.kind = self.as_
        if self.text is not None:
            c.args[0] = c.text = self.text
        c.placed = True


class New(Item):
    """A control that is not in the original: a caption or a note."""

    def __init__(self, kind, text, w=None, h=None, styles=None, indent=0):
        Item.__init__(self, None, "txt", w=w, h=h if h is not None else 8, indent=indent)
        self.keyword, self.caption, self.styles = kind, text, styles

    def place(self, d, x, y, w):
        args = ['"%s"' % self.caption, "IDC_STATIC", "0", "0", "0", "0"]
        if self.styles:
            args.append(self.styles)
        c = Ctl(self.keyword, args)
        c.x, c.y, c.w, c.h = x + self.indent, y, w - self.indent, self.h
        c.placed = c.new = True
        d.extra.append(c)


class Gap(Node):
    def __init__(self, w=0, h=0):
        self.w, self.h = w, h
        self.fill = False

    def measure(self, w):
        return self.h

    def place(self, d, x, y, w):
        pass


class Row(Node):
    """Children side by side, centred on the row's height. Children without
    a width share what is left."""

    def __init__(self, *children, gap=4, indent=0, w=None, align="center"):
        self.children, self.gap, self.indent = children, gap, indent
        self.w = w
        self.fill = w is None
        self.align = align

    def widths(self, w):
        w -= self.indent
        fixed = sum(c.width() or 0 for c in self.children if not c.fill)
        n = sum(1 for c in self.children if c.fill)
        rest = w - fixed - self.gap * (len(self.children) - 1)
        share = rest // n if n else 0
        return [share if c.fill else c.width() for c in self.children]

    def measure(self, w):
        return max(c.measure(cw) for c, cw in zip(self.children, self.widths(w)))

    def place(self, d, x, y, w):
        h = self.measure(w)
        x += self.indent
        for c, cw in zip(self.children, self.widths(w)):
            ch = c.measure(cw)
            dy = (h - ch) // 2 if self.align == "center" else 0
            c.place(d, x, y + dy, cw)
            x += cw + self.gap


class Stack(Node):
    def __init__(self, *children, gap=ROW_GAP, w=None, indent=0):
        self.children, self.gap = children, gap
        self.w = w
        self.fill = w is None
        self.indent = indent

    def measure(self, w):
        w -= self.indent
        return sum(c.measure(w) for c in self.children) + self.gap * (len(self.children) - 1)

    def place(self, d, x, y, w):
        x += self.indent
        w -= self.indent
        for c in self.children:
            c.place(d, x, y, w)
            y += c.measure(w) + self.gap


class Card(Node):
    """A group box around its rows. `key` is the group box of the original
    (or a new caption with `new=`); `check` puts a check box in the caption's
    place (Notepad++'s check box group boxes)."""

    def __init__(self, key, *children, new=None, check=None, w=None, gap=ROW_GAP):
        self.key, self.new, self.check = key, new, check
        self.body = Stack(*children, gap=gap)
        self.w = w
        self.fill = w is None
        self.min_h = 0

    def measure(self, w):
        return max(PAD_TOP + self.body.measure(w - 2 * PAD_X) + PAD_BOTTOM, self.min_h)

    def place(self, d, x, y, w):
        h = self.measure(w)
        if self.new is not None:
            New("GROUPBOX", self.new, h=h).place(d, x, y, w)
        else:
            c = d.get(self.key)
            c.x, c.y, c.w, c.h = x, y, w, h
            c.placed = True
        if self.check:
            c = d.get(self.check)
            c.x, c.y, c.w, c.h = x + 6, y + 2, min(w - 12, 160), 10
            c.placed = True
        self.body.place(d, x + PAD_X, y + PAD_TOP, w - 2 * PAD_X)


class Cols(Node):
    """Cards (or stacks of them) side by side; the cards of one row are
    as tall as the tallest."""

    def __init__(self, *children, gap=CARD_GAP):
        self.row = Row(*children, gap=gap, align="top")

    def measure(self, w):
        for c, cw in zip(self.row.children, self.row.widths(w)):
            if isinstance(c, Card):
                c.min_h = 0
        h = self.row.measure(w)
        return h

    def place(self, d, x, y, w):
        h = self.measure(w)
        for c in self.row.children:
            if isinstance(c, Card):
                c.min_h = h
        self.row.place(d, x, y, w)


class Doc:
    def __init__(self, name):
        header, ctls = SOURCES[name]
        self.name, self.header, self.ctls = name, header, ctls
        self.extra = []
        self.statics = {}
        for c in ctls:
            if c.id == "IDC_STATIC":
                key = "STATIC:" + c.text.strip('"')
                n = 2
                while key in self.statics:
                    key = "STATIC:%s#%d" % (c.text.strip('"'), n)
                    n += 1
                self.statics[key] = c

    def get(self, key):
        if key.startswith("STATIC:"):
            if key in self.statics:
                return self.statics[key]
            # by the start of its text
            found = [k for k in self.statics if k.startswith(key)]
            if len(found) == 1:
                return self.statics[found[0]]
            raise KeyError("%s: no single control %s" % (self.name, key))
        for c in self.ctls:
            if c.id == key:
                return c
        raise KeyError("%s: no control %s" % (self.name, key))


def dialog(name, width, *children, drop=(), gap=CARD_GAP, pad=0, keep_size=False, caption=None):
    d = Doc(name)
    body = Stack(*children, gap=gap)
    h = body.measure(width - 2 * pad)
    body.place(d, pad, pad, width - 2 * pad)
    for key in drop:
        d.get(key).placed = True
        d.get(key).dropped = True
    missing = [c.id if c.id != "IDC_STATIC" else c.text for c in d.ctls if not c.placed]
    if missing:
        sys.exit("%s: not placed: %s" % (name, ", ".join(missing)))
    m = re.match(r"^(\w+)\s+(DIALOGEX?)\s+(-?\d+)\s*,\s*(-?\d+)\s*,\s*(\d+)\s*,\s*(\d+)(.*)$", d.header[0])
    w, hh = (int(m.group(5)), int(m.group(6))) if keep_size else (width, h + 2 * pad)
    out = ["%s %s %s, %s, %d, %d%s" % (m.group(1), m.group(2), m.group(3), m.group(4), w, hh, m.group(7))]
    for line in d.header[1:]:
        if caption and line.startswith("CAPTION"):
            line = 'CAPTION "%s"' % caption
        out.append(line)
    out.append("BEGIN")
    for c in d.ctls:
        if getattr(c, "dropped", False):
            continue
        out.append(c.emit())
    for c in d.extra:
        out.append(c.emit())
    out.append("END")
    return "\n".join(out)


# shorthands
def chk(key, **kw):
    return Item(key, "chk", **kw)


def txt(key, w=None, **kw):
    return Item(key, "txt", w=w, **kw)


def lbl(key, w, **kw):
    """A label before a field: left-aligned."""
    return Item(key, "txt", w=w, as_="LTEXT", **kw)


def fld(key, w=None, **kw):
    return Item(key, "fld", w=w, **kw)


def cmb(key, w=None, **kw):
    return Item(key, "cmb", w=w, **kw)


def btn(key, w=16, **kw):
    return Item(key, "btn", w=w, **kw)


def sld(key, w=None, **kw):
    return Item(key, "sld", w=w, **kw)


def lst(key, w=None, h=60, **kw):
    return Item(key, "lst", w=w, h=h, **kw)


def tip(key):
    return Item(key, "txt", w=10)


def note(text, h=8, w=None, indent=0):
    return New("LTEXT", text, w=w, h=h, indent=indent)


# ------------------------------------------------------------- Preferences

W = 400  # every Preferences page, so the window keeps its size

PAGES = []


def page(name, *children, **kw):
    PAGES.append(dialog(name, W, *children, **kw))


page("IDD_PREFERENCE_SUB_GENERAL",
     Cols(Card("IDC_LOCALIZATION_GB_STATIC", cmb("IDC_COMBO_LOCALIZATION")),
          Card("IDC_STATUSBAR_GB_STATIC", chk("IDC_CHECK_HIDESTATUSBAR"))),
     Card("IDC_MENU_GB_STATIC",
          chk("IDC_CHECK_HIDEMENUBAR"),
          chk("IDC_CHECK_HIDERIGHTSHORTCUTSOFMENUBAR")),
     Card("IDC_DIALOG_FONT_GB_STATIC",
          Row(lbl("IDC_STATIC_DIALOG_FONT_NAME", 30), cmb("IDC_COMBO_DIALOG_FONT_NAME"),
              Gap(10), lbl("IDC_STATIC_DIALOG_FONT_SIZE", 22), cmb("IDC_COMBO_DIALOG_FONT_SIZE", 40))))

page("IDD_PREFERENCE_SUB_TOOLBAR",
     Card(None, chk("IDC_CHECK_HIDE"), new="Toolbar"),
     Cols(Card(None,
               chk("IDC_RADIO_SMALLICON"), chk("IDC_RADIO_BIGICON"), chk("IDC_RADIO_SMALLICON2"),
               chk("IDC_RADIO_BIGICON2"), chk("IDC_RADIO_STANDARD"),
               new="Icons", w=130),
          Card("IDC_TOOLBAR_GB_COLORIZATION",
               Row(chk("IDC_RADIO_COMPLETE", w=80), chk("IDC_RADIO_PARTIAL")),
               Card("IDC_TOOLBAR_GB_COLORCHOICE",
                    Row(Stack(chk("IDC_RADIO_RED"), chk("IDC_RADIO_GREEN"), chk("IDC_RADIO_BLUE"),
                              chk("IDC_RADIO_PURPLE"), chk("IDC_RADIO_CYAN"), chk("IDC_RADIO_OLIVE"),
                              chk("IDC_RADIO_YELLOW"), w=70),
                        Stack(chk("IDC_RADIO_DEFAULTCOLOR"),
                              Row(chk("IDC_RADIO_ACCENTCOLOR", w=70), tip("IDD_ACCENT_TIP_STATIC"), Gap()),
                              chk("IDC_RADIO_CUSTOMCOLOR"),
                              # the colour picker goes 30 px left of this
                              Row(Gap(32, 16), txt("STATIC:", w=1), Gap())),
                        align="top")))))

page("IDD_PREFERENCE_SUB_TABBAR",
     Card(None,
          chk("IDC_CHECK_TAB_HIDE"),
          Row(lbl("IDC_TABCOMPACTLABELLEN_STATIC", 80), fld("IDC_EDIT_TABCOMPACTLABELLEN", 24),
              tip("IDC_TABCOMPACTLABELLEN_TIP_STATIC"), Gap()),
          new="Tab Bar"),
     Cols(Card("IDC_GB_BEHAVIOR",
               chk("IDC_CHECK_TAB_VERTICAL"), chk("IDC_CHECK_TAB_MULTILINE"), chk("IDC_CHECK_LOCK"),
               chk("IDC_CHECK_DBCLICK2CLOSE"), chk("IDC_CHECK_TAB_LAST_EXIT")),
          Card("IDC_GB_LOOKFEEL",
               chk("IDC_CHECK_REDUCE"), chk("IDC_CHECK_TAB_ALTICONS"), chk("IDC_CHECK_DRAWINACTIVE"),
               chk("IDC_CHECK_ORANGE"), chk("IDC_CHECK_ENABLETABCLOSE"), chk("IDC_CHECK_ENABLETABPIN"),
               chk("IDC_CHECK_SHOWONLYPINNEDBUTTON"), chk("IDC_CHECK_INACTTABDRAWBUTTON"))))

page("IDD_PREFERENCE_SUB_TITLEBAR",
     Card("IDC_TITLEBAR_GB_STATIC",
          chk("IDC_CHECK_NATIVETITLEBAR"),
          txt("IDC_NATIVETITLEBAR_STATIC", h=16, indent=INDENT)),
     Card("IDC_PALETTE_GB_STATIC",
          chk("IDC_CHECK_DISABLEPALETTE"),
          txt("IDC_DISABLEPALETTE_STATIC", h=16, indent=INDENT)))

page("IDD_PREFERENCE_SUB_EDITING",
     Cols(Card("IDC_CURRENTLINEMARK_STATIC",
               chk("IDC_RADIO_CLM_NONE"), chk("IDC_RADIO_CLM_HILITE"), chk("IDC_RADIO_CLM_FRAME"),
               Row(lbl("IDC_CARETLINEFRAME_WIDTH_STATIC", 26), sld("IDC_CARETLINEFRAME_WIDTH_SLIDER"),
                   txt("IDC_CARETLINEFRAME_WIDTH_DISPLAY", 10), indent=INDENT)),
          Card("IDC_CARETSETTING_STATIC",
               Row(lbl("IDC_WIDTH_STATIC", 40), cmb("IDC_WIDTH_COMBO", 40), Gap()),
               Row(lbl("IDC_BLINKRATE_STATIC", 40), txt("IDC_CARETBLINKRATE_F_STATIC", 6),
                   sld("IDC_CARETBLINKRATE_SLIDER"), txt("IDC_CARETBLINKRATE_S_STATIC", 6)))),
     Card("IDC_LW_GB_STATIC",
          Row(chk("IDC_RADIO_LWDEF", w=70), chk("IDC_RADIO_LWALIGN", w=70), chk("IDC_RADIO_LWINDENT"))),
     Card(None,
          chk("IDC_CHECK_SMOOTHFONT"), chk("IDC_CHECK_VIRTUALSPACE"), chk("IDC_CHECK_FOLDINGTOGGLE"),
          chk("IDC_CHECK_RIGHTCLICKKEEPSSELECTION"), chk("IDC_CHECK_LINECUTCOPYWITHOUTSELECTION"),
          chk("IDC_CHECK_SELECTEDTEXTSINGLECOLOR"), chk("IDC_CHECK_SCROLLBEYONDLASTLINE"),
          chk("IDC_CHECK_DISABLEADVANCEDSCROLL"), chk("IDC_CHECK_DISABLESELECTEDTEXTDRAGDROP"),
          chk("IDC_CHECK_WORDWRAPBYDEFAULT"),
          new="Editor"))

page("IDD_PREFERENCE_SUB_EDITING2",
     Cols(Card("IDC_GB_STATIC_MULTIEDITING",
               chk("IDC_CHECK_MULTISELECTION"),
               chk("IDC_CHECK_COLUMN2MULTIEDITING", indent=INDENT)),
          Card("IDC_GB_STATIC_CRLF",
               chk("IDC_RADIO_ROUNDCORNER_CRLF"), chk("IDC_RADIO_PLAINTEXT_CRLF"),
               Row(chk("IDC_CHECK_WITHCUSTOMCOLOR_CRLF"), btn("IDC_BUTTON_LAUNCHSTYLECONF_CRLF", 20)),
               w=150)),
     Card("IDC_GB_STATIC_NPC",
          Card("IDC_STATIC_NPC_APPEARANCE",
               Row(chk("IDC_RADIO_NPC_ABBREVIATION", w=90), btn("IDC_BUTTON_NPC_NOTE", 20), Gap()),
               chk("IDC_RADIO_NPC_CODEPOINT"),
               Row(chk("IDC_CHECK_NPC_COLOR", w=90), btn("IDC_BUTTON_NPC_LAUNCHSTYLECONF", 20), Gap())),
          chk("IDC_CHECK_NPC_INCLUDECCUNIEOL"),
          chk("IDC_CHECK_NPC_NOINPUTC0")),
     drop=["STATIC:"])


def colour(n, w=86):
    # the colour picker goes in the 20 units left of the label
    return Row(Gap(20, 16), lbl("IDD_CUSTOMIZED_COLOR%d_STATIC" % n, w), gap=0, w=20 + w)


page("IDD_PREFERENCE_SUB_DARKMODE",
     Card(None,
          Row(chk("IDC_RADIO_DARKMODE_LIGHTMODE", w=80), chk("IDC_RADIO_DARKMODE_DARKMODE", w=80),
              chk("IDC_RADIO_DARKMODE_FOLLOWWINDOWS")),
          new="Mode"),
     Card("IDC_DARKMODE_TONES_GB_STATIC",
          Row(Stack(chk("IDC_RADIO_DARKMODE_BLACK"), chk("IDC_RADIO_DARKMODE_RED"),
                    chk("IDC_RADIO_DARKMODE_GREEN"), chk("IDC_RADIO_DARKMODE_BLUE"),
                    chk("IDC_RADIO_DARKMODE_PURPLE"), chk("IDC_RADIO_DARKMODE_CYAN"),
                    chk("IDC_RADIO_DARKMODE_OLIVE"), w=60),
              Stack(chk("IDC_RADIO_DARKMODE_CUSTOMIZED"),
                    Row(Stack(colour(1), colour(2), colour(3), colour(4), colour(5), gap=2, w=106),
                        Stack(colour(6), colour(7), colour(8), colour(10), gap=2, w=106),
                        Stack(colour(9), colour(11), colour(12), Gap(0, 16),
                              Row(Gap(20), btn("IDD_CUSTOMIZED_RESET_BUTTON", 70), gap=0),
                              gap=2, w=106),
                        gap=0, align="top", indent=4),
                    gap=6),
              gap=8, align="top")))

page("IDD_PREFERENCE_SUB_MARGING_BORDER_EDGE",
     Cols(Card("IDC_FMS_GB_STATIC",
               chk("IDC_RADIO_SIMPLE"), chk("IDC_RADIO_ARROW"), chk("IDC_RADIO_CIRCLE"),
               chk("IDC_RADIO_BOX"), chk("IDC_RADIO_FOLDMARGENONE")),
          Card("IDC_LINENUMBERMARGE_GB_STATIC",
               chk("IDC_CHECK_LINENUMBERMARGE"),
               chk("IDC_RADIO_DYNAMIC", indent=INDENT), chk("IDC_RADIO_CONSTANT", indent=INDENT),
               chk("IDC_CHECK_BOOKMARKMARGE")),
          Card("IDC_GB_CHANGHISTORY",
               chk("IDC_CHECK_CHANGHISTORYMARGIN"), chk("IDC_CHECK_CHANGHISTORYINDICATOR"))),
     Cols(Card("IDC_PADDING_STATIC",
               Row(lbl("IDC_PADDINGLEFT_STATIC", 56), sld("IDC_PADDINGLEFT_SLIDER"),
                   txt("IDC_PADDINGLEFTVAL_STATIC", 10)),
               Row(lbl("IDC_PADDINGRIGHT_STATIC", 56), sld("IDC_PADDINGRIGHT_SLIDER"),
                   txt("IDC_PADDINGRIGHTVAL_STATIC", 10)),
               Row(lbl("IDC_DISTRACTIONFREE_STATIC", 56), sld("IDC_DISTRACTIONFREE_SLIDER"),
                   txt("IDC_DISTRACTIONFREEVAL_STATIC", 10))),
          Card("IDC_BORDERWIDTH_STATIC",
               Row(sld("IDC_BORDERWIDTH_SLIDER"), txt("IDC_BORDERWIDTHVAL_STATIC", 10)),
               chk("IDC_CHECK_NOEDGE"),
               w=130)),
     Card("IDC_VES_GB_STATIC",
          Row(fld("IDC_COLUMNPOS_EDIT", h=26), tip("IDC_BUTTON_VES_TIP"), align="top"),
          chk("IDC_CHECK_EDGEBGMODE")))

page("IDD_PREFERENCE_SUB_NEWDOCUMENT",
     Cols(Card("IDC_FORMAT_GB_STATIC",
               chk("IDC_RADIO_F_WIN"), chk("IDC_RADIO_F_UNIX"), chk("IDC_RADIO_F_MAC"), w=130),
          Card("IDC_ENCODING_STATIC",
               chk("IDC_RADIO_ANSI"), chk("IDC_RADIO_UTF8_NO_BOM"),
               chk("IDC_CHECK_OPENANSIASUTF8", indent=INDENT),
               chk("IDC_RADIO_UTF8"), chk("IDC_RADIO_UTF16BIG"), chk("IDC_RADIO_UTF16SMALL"),
               Row(chk("IDC_RADIO_OTHERCP", w=10), cmb("IDC_COMBO_OTHERCP", 120), Gap()))),
     Card("IDC_NEWDOCUMENT_GR_STATIC",
          Row(lbl("IDC_DEFAULTLANG_STATIC", 70), cmb("IDC_COMBO_DEFAULTLANG", 130), Gap()),
          chk("IDC_CHECK_ADDNEWDOCONSTARTUP"),
          chk("IDC_CHECK_USECONTENTASTABNAME")))

page("IDD_PREFERENCE_SUB_DEFAULTDIRECTORY",
     Card("IDC_OPENSAVEDIR_GR_STATIC",
          chk("IDC_OPENSAVEDIR_FOLLOWCURRENT_RADIO"),
          chk("IDC_OPENSAVEDIR_REMEMBERLAST_RADIO"),
          Row(chk("IDC_OPENSAVEDIR_ALWAYSON_RADIO", w=10), fld("IDC_OPENSAVEDIR_ALWAYSON_EDIT"),
              btn("IDD_OPENSAVEDIR_ALWAYSON_BROWSE_BUTTON", 20))),
     Card(None, chk("IDC_OPENSAVEDIR_CHECK_DROPFOLDEROPENFILES"), new="Folder Drop"))

page("IDD_PREFERENCE_SUB_RECENTFILESHISTORY",
     Card("IDC_HISTORY_GB_STATIC",
          chk("IDC_CHECK_DONTCHECKHISTORY"),
          Row(lbl("IDC_MAXNBFILE_STATIC", 90), fld("IDC_EDIT_MAXNBFILEVAL", 24),
              txt("IDC_MAXNBFILE_RANGE_STATIC"))),
     Card("IDC_DISPLAY_STATIC",
          chk("IDC_CHECK_INSUBMENU"),
          chk("IDC_RADIO_ONLYFILENAME"), chk("IDC_RADIO_FULLFILENAMEPATH"),
          Row(chk("IDC_RADIO_CUSTOMIZELENTH", w=110), fld("IDC_EDIT_CUSTOMIZELENGTHVAL", 24),
              txt("IDC_CUSTOMIZELENGTH_RANGE_STATIC"))))

page("IDD_REGEXT_BOX",
     txt("IDC_ADMINMUSTBEONMSG_STATIC", h=16),
     Card(None,
          Row(Stack(txt("IDC_SUPPORTEDEXTS_STATIC"), lst("IDC_REGEXT_LANG_LIST", h=130), w=110),
              Stack(Gap(0, 8), lst("IDC_REGEXT_LANGEXT_LIST", h=130),
                    # shown over the extensions of "customize"
                    fld("IDC_CUSTOMEXT_EDIT", overlay=True, dy=-75), w=90),
              Stack(Gap(0, 52), btn("IDC_ADDFROMLANGEXT_BUTTON", 26), btn("IDC_REMOVEEXT_BUTTON", 26),
                    gap=6, w=26),
              Stack(txt("IDC_REGISTEREDEXTS_STATIC"), lst("IDC_REGEXT_REGISTEREDEXTS_LIST", h=130)),
              gap=8, align="top"),
          new="Extensions"),
     gap=6)

page("IDD_PREFERENCE_SUB_LANGUAGE",
     Card("IDC_CHECK_LANGMENU_GR_STATIC",
          chk("IDC_CHECK_LANGMENUCOMPACT"),
          Row(Stack(lbl("IDC_ENABLEDITEMS_STATIC", 150), lst("IDC_LIST_ENABLEDLANG", h=130), w=150),
              Stack(Gap(0, 50), btn("IDC_BUTTON_REMOVE", 26), btn("IDC_BUTTON_RESTORE", 26), gap=6, w=26),
              Stack(lbl("IDC_DISABLEDITEMS_STATIC", 150), lst("IDC_LIST_DISABLEDLANG", h=130), w=150),
              Gap(), gap=8, align="top")),
     Card(None, chk("IDC_CHECK_BACKSLASHISESCAPECHARACTERFORSQL"), new="SQL"))

page("IDD_PREFERENCE_SUB_INDENTATION",
     Card("IDC_TABSETTING_GB_STATIC",
          Row(lst("IDC_LIST_TABSETTNG", w=110, h=110),
              Card("IDC_GR_TABVALUE_STATIC",
                   Row(lbl("IDC_TABSIZE_STATIC", 50), fld("IDC_EDIT_TABSIZEVAL", 24), Gap()),
                   txt("IDC_INDENTUSING_STATIC"),
                   chk("IDC_RADIO_USINGTAB", indent=INDENT),
                   chk("IDC_RADIO_REPLACEBYSPACE", indent=INDENT),
                   chk("IDC_CHECK_BACKSPACEUNINDENT", h=20),
                   check="IDC_CHECK_DEFAULTTABVALUE"),
              gap=8, align="top")),
     Card("IDC_GROUPSTATIC_AUTOINDENT",
          Row(chk("IDC_RADIO_AUTOINDENT_NONE", w=70), chk("IDC_RADIO_AUTOINDENT_BASIC", w=70),
              chk("IDC_RADIO_AUTOINDENT_ADVANCED"))))

page("IDD_PREFERENCE_SUB_HIGHLIGHTING",
     Cols(Card("IDC_MARKALL_STATIC",
               chk("IDC_CHECK_MARKALLCASESENSITIVE"), chk("IDC_CHECK_MARKALLWHOLEWORDONLY")),
          Card("IDC_TAGMATCHEDHILITE_STATIC",
               chk("IDC_CHECK_ENABLTAGSMATCHHILITE"),
               chk("IDC_CHECK_ENABLTAGATTRHILITE", indent=INDENT),
               chk("IDC_CHECK_HIGHLITENONEHTMLZONE", indent=INDENT))),
     Card("IDC_SMARTHILITING_STATIC",
          Row(Stack(chk("IDC_CHECK_ENABLSMARTHILITE"), chk("IDC_CHECK_SMARTHILITEANOTHERRVIEW"), w=150),
              Card("IDC_SMARTHILITEMATCHING_STATIC",
                   chk("IDC_CHECK_SMARTHILITECASESENSITIVE"),
                   chk("IDC_CHECK_SMARTHILITEWHOLEWORDONLY"),
                   chk("IDC_CHECK_SMARTHILITEUSEFINDSETTINGS")),
              gap=8, align="top")))


def part(label, edit):
    return Stack(lbl(label, None), fld(edit), gap=2)


page("IDD_PREFERENCE_SUB_PRINT",
     Cols(Card("IDC_COLOUROPT_STATIC",
               chk("IDC_RADIO_WYSIWYG"), chk("IDC_RADIO_INVERT"), chk("IDC_RADIO_BW"), chk("IDC_RADIO_NOBG")),
          Card("IDC_MARGESETTINGS_STATIC",
               Row(lbl("IDC_MT_STATIC", 30), fld("IDC_EDIT_MT", 24), Gap(12),
                   lbl("IDC_MB_STATIC", 30), fld("IDC_EDIT_MB", 24), Gap()),
               Row(lbl("IDC_ML_STATIC", 30), fld("IDC_EDIT_ML", 24), Gap(12),
                   lbl("IDC_MR_STATIC", 30), fld("IDC_EDIT_MR", 24), Gap()))),
     Card("IDC_HEADERFPPTER_GR_STATIC",
          Row(lbl("IDC_VAR_STATIC", 36), cmb("IDC_COMBO_VARLIST", 150), btn("IDC_BUTTON_ADDVAR", 50), Gap()),
          Card("IDC_HGB_STATIC",
               Row(part("IDC_HL_STATIC", "IDC_EDIT_HLEFT"), part("IDC_HM_STATIC", "IDC_EDIT_HMIDDLE"),
                   part("IDC_HR_STATIC", "IDC_EDIT_HRIGHT"), gap=6),
               Row(cmb("IDC_COMBO_HFONTNAME"), cmb("IDC_COMBO_HFONTSIZE", 36),
                   chk("IDC_CHECK_HBOLD", w=36), chk("IDC_CHECK_HITALIC", w=40), gap=6)),
          Card("IDC_FGB_STATIC",
               Row(part("IDC_FL_STATIC", "IDC_EDIT_FLEFT"), part("IDC_FM_STATIC", "IDC_EDIT_FMIDDLE"),
                   part("IDC_FR_STATIC", "IDC_EDIT_FRIGHT"), gap=6),
               Row(cmb("IDC_COMBO_FFONTNAME"), cmb("IDC_COMBO_FFONTSIZE", 36),
                   chk("IDC_CHECK_FBOLD", w=36), chk("IDC_CHECK_FITALIC", w=40), gap=6)),
          Stack(lbl("IDC_WHICHPART_STATIC", None), fld("IDC_EDIT_VIEWPANEL"), gap=2),
          gap=6),
     Card(None, chk("IDC_CHECK_PRINTLINENUM"), chk("IDC_CHECK_PRINTFORMFEED"), new="Options"))

page("IDD_PREFERENCE_SUB_SEARCHING",
     Card("IDD_FILL_FIND_FIELD_GRP_STATIC",
          Row(lbl("IDC_INSELECTION_THRESHOLD_STATIC", 160), fld("IDC_INSELECTION_THRESHOLD_EDIT", 30),
              tip("IDC_INSELECTION_THRESH_QUESTION_BUTTON"), Gap()),
          chk("IDC_CHECK_FILL_DIR_FIELD_FROM_ACTIVE_DOC"),
          chk("IDC_CHECK_FILL_FIND_FIELD_WITH_SELECTED"),
          Row(tip("IDC_FILLFINDWHAT_THRESH_QUESTION_BUTTON"), fld("IDC_FILLFINDWHAT_THRESHOLD_EDIT", 30),
              txt("IDC_FILLFINDWHAT_THRESHOLD_STATIC"), indent=INDENT, gap=2),
          chk("IDC_CHECK_FILL_FIND_FIELD_SELECT_CARET", indent=INDENT)),
     Card(None,
          chk("IDC_CHECK_MONOSPACEDFONT_FINDDLG"), chk("IDC_CHECK_FINDDLG_ALWAYS_VISIBLE"),
          chk("IDC_CHECK_SHOWONCEPERFOUNDLINE"), chk("IDC_CHECK_FIF_IGNOREOPENEDFILES"),
          new="Find Dialog and Search Results"))

page("IDD_PREFERENCE_SUB_BACKUP",
     Card("IDC_BACKUPDIR_RESTORESESSION_GRP_STATIC",
          chk("IDC_CHECK_REMEMBERSESSION"),
          chk("IDC_BACKUPDIR_RESTORESESSION_CHECK"),
          Row(lbl("IDD_BACKUPDIR_RESTORESESSION_STATIC1", 136), fld("IDC_BACKUPDIR_RESTORESESSION_EDIT", 24),
              txt("IDD_BACKUPDIR_RESTORESESSION_STATIC2"), indent=INDENT),
          Row(lbl("IDD_BACKUPDIR_RESTORESESSION_PATHLABEL_STATIC", 50),
              fld("IDD_BACKUPDIR_RESTORESESSION_PATH_EDIT"), indent=INDENT),
          chk("IDC_CHECK_KEEPABSENTFILESINSESSION")),
     Card("IDC_BACKUPDIR_GRP_STATIC",
          Row(chk("IDC_RADIO_BKNONE", w=70), chk("IDC_RADIO_BKSIMPLE", w=80), chk("IDC_RADIO_BKVERBOSE")),
          Card("IDC_BACKUPDIR_USERCUSTOMDIR_GRPSTATIC",
               Row(lbl("IDD_BACKUPDIR_STATIC", 40), fld("IDC_BACKUPDIR_EDIT"), btn("IDD_BACKUPDIR_BROWSE_BUTTON", 20)),
               check="IDC_BACKUPDIR_CHECK")))

page("IDD_PREFERENCE_SUB_AUTOCOMPLETION",
     Card("IDD_AUTOC_GRPSTATIC",
          Row(Stack(chk("IDD_AUTOC_ENABLECHECK"),
                    chk("IDD_AUTOC_FUNCRADIO", indent=INDENT), chk("IDD_AUTOC_WORDRADIO", indent=INDENT),
                    chk("IDD_AUTOC_BOTHRADIO", indent=INDENT),
                    chk("IDD_AUTOC_BRIEF_CHECK"), chk("IDD_FUNC_CHECK"), chk("IDD_AUTOC_IGNORENUMBERS")),
              Stack(Row(lbl("IDD_AUTOC_STATIC_FROM", 20), txt("IDD_AUTOC_STATIC_N", 8),
                        txt("IDD_AUTOC_STATIC_CHAR"), gap=2),
                    Row(txt("IDD_AUTOC_SLIDER_MIN_STATIC", 6), sld("IDC_AUTOC_CHAR_SLIDER"),
                        txt("IDD_AUTOC_SLIDER_MAX_STATIC", 6), gap=2),
                    Card("IDD_AUTOC_USEKEY_GRP_STATIC",
                         Row(chk("IDD_AUTOC_USETAB", w=40), chk("IDD_AUTOC_USEENTER"))),
                    gap=4, w=130),
              gap=10, align="top")),
     Card("IDD_AUTOCINSERT_GRPSTATIC",
          Row(Stack(Row(chk("IDD_AUTOCPARENTHESES_CHECK", w=30), chk("IDD_AUTOC_DOUBLEQUOTESCHECK")),
                    Row(chk("IDD_AUTOCBRACKET_CHECK", w=30), chk("IDD_AUTOC_QUOTESCHECK")),
                    Row(chk("IDD_AUTOCCURLYBRACKET_CHECK", w=30), chk("IDD_AUTOCTAG_CHECK")),
                    gap=6, w=130),
              Stack(Row(Gap(64), lbl("IDC_MACHEDPAIROPEN_STATIC", 22), lbl("IDC_MACHEDPAIRCLOSE_STATIC", 22), Gap()),
                    Row(lbl("IDC_MACHEDPAIR_STATIC1", 64), fld("IDC_MACHEDPAIROPEN_EDIT1", 22),
                        fld("IDC_MACHEDPAIRCLOSE_EDIT1", 22), Gap()),
                    Row(lbl("IDC_MACHEDPAIR_STATIC2", 64), fld("IDC_MACHEDPAIROPEN_EDIT2", 22),
                        fld("IDC_MACHEDPAIRCLOSE_EDIT2", 22), Gap()),
                    Row(lbl("IDC_MACHEDPAIR_STATIC3", 64), fld("IDC_MACHEDPAIROPEN_EDIT3", 22),
                        fld("IDC_MACHEDPAIRCLOSE_EDIT3", 22), Gap()),
                    gap=2),
              gap=10, align="top")))

page("IDD_PREFERENCE_SUB_MULTIINSTANCE",
     Card("IDC_MULTIINST_GB_STATIC",
          chk("IDC_MONOINST_RADIO"), chk("IDC_MULTIINST_RADIO"), chk("IDC_SESSIONININST_RADIO")),
     Card("IDC_PANEL_IGNORESESSION_GB_STATIC",
          txt("IDD_STATIC_PANELSTATE_DESCRIPTION", h=16),
          Row(Stack(chk("IDC_CHECK_CLIPBOARDHISTORY"), chk("IDC_CHECK_DOCLIST"),
                    chk("IDC_CHECK_CHARPANEL"), chk("IDC_CHECK_FILEBROWSER")),
              Stack(chk("IDC_CHECK_PROJECTPANEL"), chk("IDC_CHECK_DOCMAP"),
                    chk("IDC_CHECK_FUNCLIST"), chk("IDC_CHECK_PLUGINPANEL")),
              gap=8, align="top")),
     Card("IDC_DATETIMEFORMAT_GB_STATIC",
          chk("IDD_DATETIMEFORMAT_REVERSEORDER_CHECK"),
          Row(txt("STATIC:yyyy-MM-dd", 90, h=25, as_="LTEXT"),
              txt("STATIC:1985-10-26", h=25),
              indent=INDENT),
          Row(lbl("IDD_DATETIMEFORMAT_STATIC", 60), fld("IDC_DATETIMEFORMAT_EDIT")),
          Row(Gap(64), txt("IDD_DATETIMEFORMAT_RESULT_STATIC"))),
     txt("IDD_STATIC_RESTARTNOTE", h=10))

page("IDD_PREFERENCE_SUB_DELIMITER",
     Card("IDC_WORDCHARLIST_GB_STATIC",
          chk("IDC_RADIO_WORDCHAR_DEFAULT"),
          chk("IDC_RADIO_WORDCHAR_CUSTOM", h=18),
          Row(fld("IDC_WORDCHAR_CUSTOM_EDIT", 220), tip("IDD_WORDCHAR_QUESTION_BUTTON"), Gap(), indent=INDENT),
          txt("IDD_STATIC_WORDCHAR_WARNING", indent=INDENT)),
     Card("IDC_DELIMITERSETTINGS_GB_STATIC",
          # the program moves "Close" after the second line when the
          # selection may span lines (lang_prefs::template)
          Row(lbl("IDD_STATIC_OPENDELIMITER", 22), fld("IDC_EDIT_OPENDELIMITER", 14),
              txt("IDD_STATIC_BLABLA", 60), fld("IDC_EDIT_CLOSEDELIMITER", 14),
              txt("IDD_STATIC_CLOSEDELIMITER", 30), Gap()),
          Row(Gap(26), txt("IDD_STATIC_BLABLA2NDLINE", 130), Gap(), gap=0),
          Gap(0, 8),
          chk("IDD_SEVERALLINEMODEON_CHECK")))

page("IDD_PREFERENCE_SUB_PERFORMANCE",
     Card("IDC_GROUPSTATIC_PERFORMANCE_RESTRICTION",
          Row(chk("IDC_CHECK_PERFORMANCE_ENABLE", w=200), tip("IDD_PERFORMANCE_TIP_QUESTION_BUTTON"), Gap()),
          Row(lbl("IDC_STATIC_PERFORMANCE_FILESIZE", 80), fld("IDC_EDIT_PERFORMANCE_FILESIZE", 30),
              txt("IDC_STATIC_PERFORMANCE_MB"), indent=INDENT),
          chk("IDC_CHECK_PERFORMANCE_DEACTIVATEWORDWRAP", indent=INDENT),
          chk("IDC_CHECK_PERFORMANCE_ALLOWAUTOCOMPLETION", indent=INDENT),
          chk("IDC_CHECK_PERFORMANCE_ALLOWSMARTHILITE", indent=INDENT),
          chk("IDC_CHECK_PERFORMANCE_ALLOWBRACEMATCH", indent=INDENT),
          chk("IDC_CHECK_PERFORMANCE_ALLOWCLICKABLELINK", indent=INDENT)),
     Card(None, chk("IDC_CHECK_PERFORMANCE_SUPPRESS2GBWARNING"), new="Very Large Files"))

page("IDD_PREFERENCE_SUB_CLOUD_LINK",
     Card("IDC_SETTINGSONCLOUD_GB_STATIC",
          chk("IDC_NOCLOUD_RADIO"), chk("IDC_WITHCLOUD_RADIO"),
          Row(fld("IDC_CLOUDPATH_EDIT"), btn("IDD_CLOUDPATH_BROWSE_BUTTON", 20), indent=INDENT),
          txt("IDC_SETTINGSONCLOUD_WARNING_STATIC", h=16, indent=INDENT)),
     Card("IDC_CLICKABLELINK_STATIC",
          Row(chk("IDC_CHECK_CLICKABLELINK_ENABLE", w=70), chk("IDC_CHECK_CLICKABLELINK_NOUNDERLINE", w=90),
              chk("IDC_CHECK_CLICKABLELINK_FULLBOXMODE")),
          txt("IDC_URISCHEMES_STATIC"),
          fld("IDC_URISCHEMES_EDIT", h=34)))

page("IDD_PREFERENCE_SUB_SEARCHENGINE",
     Card("IDC_SEARCHENGINES_GB_STATIC",
          Row(Stack(chk("IDC_SEARCHENGINE_DUCKDUCKGO_RADIO"), chk("IDC_SEARCHENGINE_GOOGLE_RADIO"),
                    chk("IDC_SEARCHENGINE_YAHOO_RADIO")),
              Stack(chk("IDC_SEARCHENGINE_STACKOVERFLOW_RADIO"), chk("IDC_SEARCHENGINE_CUSTOM_RADIO")),
              gap=8, align="top"),
          fld("IDC_SEARCHENGINE_EDIT", indent=INDENT),
          txt("IDD_SEARCHENGINE_NOTE_STATIC", indent=INDENT)))

page("IDD_PREFERENCE_SUB_MCP",
     Card("IDC_MCP_GB_STATIC",
          chk("IDC_CHECK_MCP_ENABLE"),
          Row(lbl("IDC_MCP_PORT_STATIC", 30), fld("IDC_MCP_PORT_EDIT", 40), Gap(), indent=INDENT),
          chk("IDC_CHECK_MCP_ALLOWEDIT", indent=INDENT),
          txt("IDC_MCP_STATUS_STATIC", h=16)),
     Card("IDC_MCP_CONNECT_GB_STATIC",
          txt("IDC_MCP_CLAUDECODE_STATIC"),
          fld("IDC_MCP_CLAUDECODE_EDIT"),
          Gap(0, 2),
          txt("IDC_MCP_CLAUDEDESKTOP_STATIC", h=16),
          Row(btn("IDC_MCP_COPY_CODE_BUTTON", 120), btn("IDC_MCP_COPY_DESKTOP_BUTTON", 120), Gap(), gap=8)))

page("IDD_PREFERENCE_SUB_MISC",
     Cols(Card("IDC_FILEAUTODETECTION_STATIC",
               cmb("IDC_COMBO_FILEUPDATECHOICE"),
               chk("IDC_CHECK_UPDATESILENTLY"), chk("IDC_CHECK_UPDATEGOTOEOF")),
          Stack(Card("IDC_DOCUMENTSWITCHER_STATIC",
                     chk("IDC_CHECK_ENABLEDOCSWITCHER"), chk("IDC_CHECK_STYLEMRU", indent=INDENT)),
                Card("IDC_DOCUMENTPEEK_STATIC",
                     chk("IDC_CHECK_ENABLEDOCPEEKER"), chk("IDC_CHECK_ENABLEDOCPEEKONMAP")),
                gap=CARD_GAP)),
     Card(None,
          Row(cmb("IDC_COMBO_SYSTRAY_ACTION_CHOICE", 130), txt("IDC_SYSTRAY_STATIC")),
          Row(cmb("IDC_COMBO_SC_TECHNOLOGY_CHOICE", 130), txt("IDC_SC_TECHNOLOGY_STATIC")),
          Row(lbl("IDC_AUTOUPDATE_STATIC", 56), cmb("IDC_COMBO_AUTOUPDATE", 130), Gap()),
          Gap(0, 2),
          chk("IDC_CHECK_MUTE_SOUNDS"), chk("IDC_CHECK_DETECTENCODING"), chk("IDC_CHECK_SHORTTITLE"),
          chk("IDC_CHECK_SAVEALLCONFIRM"), chk("IDC_CHECK_ALOOWSIMLINKFAW"),
          new="Application"),
     Card(None,
          Row(lbl("IDC_SESSIONFILEEXT_STATIC", 80), fld("IDC_EDIT_SESSIONFILEEXT", 50), Gap()),
          Row(lbl("IDC_WORKSPACEFILEEXT_STATIC", 80), fld("IDC_EDIT_WORKSPACEFILEEXT", 50), Gap()),
          new="File Extensions"))

# ------------------------------------------------------------------ output

HEADER = """// NotepadEX's layouts of the Notepad++ dialogs.
// Generated by tools/gen_modern_dialogs.py. Do not edit.
//
// The controls, their identifiers and styles are those of the Notepad++
// templates; only their places differ.
"""

if __name__ == "__main__":
    os.makedirs(os.path.dirname(OUT), exist_ok=True)
    text = HEADER + "\n" + "\n\n".join(PAGES) + "\n"
    open(OUT, "w", encoding="utf-8", newline="\n").write(text)
    print("wrote %s: %d dialogs" % (os.path.relpath(OUT, ROOT), len(PAGES)))
