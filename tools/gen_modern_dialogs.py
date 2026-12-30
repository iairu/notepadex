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
    # NotepadEX's own controls on Notepad++'s pages
    m = re.search(r'const NOTEPADEX_CONTROLS_RC: &str = r#"(.*?)"#;', rs, re.S)
    for name, (_, ctls) in parse_rc(m.group(1)).items():
        dialogs[name][1].extend(ctls)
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
    def __init__(self, w=0, h=0, fill=False):
        self.w, self.h = (None if fill else w), h
        self.fill = fill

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
        if not self.children:
            return 0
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

    def __init__(self, key, *children, new=None, check=None, w=None, gap=ROW_GAP, head=None, bare=False):
        self.key, self.new, self.check, self.head = key, new, check, head
        # `bare`: a group box without a caption: as much room above as below
        self.top = PAD_BOTTOM if bare else PAD_TOP
        self.body = Stack(*children, gap=gap)
        self.w = w
        self.fill = w is None
        self.min_h = 0

    def measure(self, w):
        top = self.top
        if self.head is not None:
            top += max(0, self.head.measure(self.head.width()) - 12)
        return max(top + self.body.measure(w - 2 * PAD_X) + PAD_BOTTOM, self.min_h)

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
        if self.head is not None:
            # buttons and check boxes on the caption's line, to the right
            hw = self.head.width()
            self.head.place(d, x + w - PAD_X - hw, y + 3, hw)
            top = self.top + max(0, self.head.measure(hw) - 12)
        else:
            top = self.top
        self.body.place(d, x + PAD_X, y + top, w - 2 * PAD_X)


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


class At(Node):
    """A node at a place of its own (dialog units from the dialog's corner)."""

    def __init__(self, x, y, node, w=None):
        self.x, self.y, self.node = x, y, node
        self.w = w if w is not None else node.width()
        self.fill = False

    def measure(self, w):
        return 0

    def place(self, d, x, y, w):
        self.node.place(d, self.x, self.y, self.w)

    def bottom(self):
        return self.y + self.node.measure(self.w)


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


HEIGHTS = {}


def dialog(name, width, *children, drop=(), gap=CARD_GAP, pad=0, keep_size=False, caption=None,
           height=None, as_name=None, park=False, min_h=0, same=None):
    """`park`: controls left out keep their place (they are never shown
    with this layout); `as_name`: the layout of `name` under another name."""
    d = Doc(name)
    body = Stack(*children, gap=gap)
    h = body.measure(width - 2 * pad)
    body.place(d, pad, pad, width - 2 * pad)
    for key, other in (same or {}).items():
        # a control in the place of another (never shown together)
        c, o = d.get(key), d.get(other)
        c.x, c.y, c.w, c.h = o.x, o.y, o.w, o.h
        c.placed = True
    for key in drop:
        d.get(key).placed = True
        d.get(key).dropped = True
    missing = [c.id if c.id != "IDC_STATIC" else c.text for c in d.ctls if not c.placed]
    if missing and not park:
        sys.exit("%s: not placed: %s" % (name, ", ".join(missing)))
    m = re.match(r"^(\w+)\s+(DIALOGEX?)\s+(-?\d+)\s*,\s*(-?\d+)\s*,\s*(\d+)\s*,\s*(\d+)(.*)$", d.header[0])
    hh = height if height is not None else max(h + 2 * pad, min_h)
    w, hh = (int(m.group(5)), int(m.group(6))) if keep_size else (width, hh)
    HEIGHTS[as_name or name] = hh
    out = ["%s %s %s, %s, %d, %d%s" % (as_name or m.group(1), m.group(2), m.group(3), m.group(4), w, hh, m.group(7))]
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
          chk("IDC_CHECK_AUTOHIDEMENUBAR"),
          chk("IDC_CHECK_ALTFOCUSMENUBAR"),
          chk("IDC_CHECK_HIDERIGHTSHORTCUTSOFMENUBAR")),
     Card("IDC_KEYBOARDFOCUS_GB_STATIC", chk("IDC_CHECK_REFOCUSEDITOR")),
     Card("IDC_DIALOG_FONT_GB_STATIC",
          Row(lbl("IDC_STATIC_DIALOG_FONT_NAME", 30), cmb("IDC_COMBO_DIALOG_FONT_NAME"),
              Gap(10), lbl("IDC_STATIC_DIALOG_FONT_SIZE", 22), cmb("IDC_COMBO_DIALOG_FONT_SIZE", 40))))

page("IDD_PREFERENCE_SUB_TOOLBAR",
     Card(None, Row(chk("IDC_CHECK_HIDE"), btn("IDC_TOOLBAR_CUSTOMIZE_BUTTON", 100)),
          chk("IDC_CHECK_WRAPTOOLBAR"), new="Toolbar"),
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
          txt("IDC_DISABLEPALETTE_STATIC", h=16, indent=INDENT),
          chk("IDC_CHECK_PALETTEICON")))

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
          Row(lbl("IDC_SMOOTHFONT_STATIC", 56), cmb("IDC_COMBO_SMOOTHFONT", 130), Gap()),
          Row(lbl("IDC_FADEDTEXT_STATIC", 170), cmb("IDC_COMBO_FADEDTEXT", 130), Gap()),
          chk("IDC_CHECK_VIRTUALSPACE"), chk("IDC_CHECK_FOLDINGTOGGLE"),
          chk("IDC_CHECK_RIGHTCLICKKEEPSSELECTION"), chk("IDC_CHECK_LINECUTCOPYWITHOUTSELECTION"),
          chk("IDC_CHECK_SELECTEDTEXTSINGLECOLOR"), chk("IDC_CHECK_SCROLLBEYONDLASTLINE"),
          chk("IDC_CHECK_DISABLEADVANCEDSCROLL"), chk("IDC_CHECK_DISABLESELECTEDTEXTDRAGDROP"),
          chk("IDC_CHECK_WORDWRAPBYDEFAULT"), chk("IDC_CHECK_STICKYSCROLLBYDEFAULT"),
          chk("IDC_CHECK_INLINEBLAME"),
          new="Editor"),
     # a list in its place
     drop=["IDC_CHECK_SMOOTHFONT"])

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
     Card("IDC_CONTRAST_GB_STATIC",
          Row(chk("IDC_RADIO_CONTRAST_SYSTEM", w=80), chk("IDC_RADIO_CONTRAST_ON", w=80),
              chk("IDC_RADIO_CONTRAST_OFF"))),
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
              gap=8, align="top")),
     Card("IDC_RAINBOW_GB_STATIC", chk("IDC_CHECK_RAINBOWBRACKETS")),
     Cols(Card("IDC_SYNTAXERRORS_GB_STATIC", chk("IDC_CHECK_SYNTAXERRORS")),
          Card("IDC_DECEPTIVECHARS_GB_STATIC", chk("IDC_CHECK_DECEPTIVECHARS"))))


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
          chk("IDC_CHECK_HIGHLIGHTMATCHES"), chk("IDC_CHECK_INLINEFIND"),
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
          chk("IDC_CHECK_KEEPABSENTFILESINSESSION"),
          chk("IDC_CHECK_KEEPCLOSED"),
          chk("IDC_CHECK_KEEPUNDO"),
          Row(btn("IDC_MASTERPASSWORD_BUTTON", 90), txt("IDC_MASTERPASSWORD_STATIC"))),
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
              Stack(chk("IDC_CHECK_AUTOC_LANGPAIRS"), w=116),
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
     Card(None, chk("IDC_CHECK_PERFORMANCE_SUPPRESS2GBWARNING"), new="Very Large Files"),
     Card(None,
          Row(lbl("IDC_STATIC_PERFORMANCE_UNDO", 130), fld("IDC_EDIT_PERFORMANCE_UNDO", 30),
              txt("IDC_STATIC_PERFORMANCE_UNDO_MB")),
          new="Undo History"))

page("IDD_PREFERENCE_SUB_CLOUD_LINK",
     Card("IDC_SETTINGSONCLOUD_GB_STATIC",
          chk("IDC_NOCLOUD_RADIO"), chk("IDC_WITHCLOUD_RADIO"),
          Row(fld("IDC_CLOUDPATH_EDIT"), btn("IDD_CLOUDPATH_BROWSE_BUTTON", 20), indent=INDENT),
          txt("IDC_SETTINGSONCLOUD_WARNING_STATIC", h=16, indent=INDENT)),
     Card("IDC_CLICKABLELINK_STATIC",
          Row(chk("IDC_CHECK_CLICKABLELINK_ENABLE", w=70), chk("IDC_CHECK_CLICKABLELINK_NOUNDERLINE", w=90),
              chk("IDC_CHECK_CLICKABLELINK_FULLBOXMODE")),
          txt("IDC_URISCHEMES_STATIC"),
          fld("IDC_URISCHEMES_EDIT", h=34)),
     Card("IDC_WEBPICTURES_GB_STATIC",
          chk("IDC_CHECK_WEBPICTURES")))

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
          Row(btn("IDC_MCP_COPY_CODE_BUTTON", 120), btn("IDC_MCP_COPY_DESKTOP_BUTTON", 120),
              btn("IDC_MCP_NEW_KEY_BUTTON", 60), Gap(), gap=8)))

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
          chk("IDC_CHECK_MUTE_SOUNDS"),
          Row(chk("IDC_CHECK_NOANIMATIONS"), chk("IDC_CHECK_BLOCKFOREIGN")),
          chk("IDC_CHECK_FOLLOWMOTION", indent=INDENT),
          chk("IDC_CHECK_FOLLOWTEXTSIZE"),
          chk("IDC_CHECK_COPIEDSECRETS"),
          chk("IDC_CHECK_DETECTENCODING"), chk("IDC_CHECK_SHORTTITLE"),
          chk("IDC_CHECK_SAVEALLCONFIRM"), chk("IDC_CHECK_ALOOWSIMLINKFAW"),
          new="Application"),
     Card(None,
          Row(lbl("IDC_SCROLLROWS_STATIC", 80), fld("IDC_SCROLLROWS_EDIT", 30), Gap(14),
              lbl("IDC_SCROLLCOLUMNS_STATIC", 100), fld("IDC_SCROLLCOLUMNS_EDIT", 30), Gap()),
          txt("IDC_SCROLLSTEP_STATIC"),
          Row(chk("IDC_CHECK_NOSMOOTHSCROLL"), chk("IDC_CHECK_MIDDLECLICKSCROLL")),
          new="Scrolling"),
     Card(None,
          txt("IDC_LINENOTES_STATIC"),
          Row(chk("IDC_CHECK_SAYERRORS"), chk("IDC_CHECK_SAYSPELLING")),
          Row(chk("IDC_CHECK_SAYCHANGES"), chk("IDC_CHECK_SAYBREAKPOINTS")),
          chk("IDC_CHECK_LINESOUNDS"),
          new="Line Under the Caret"),
     Card(None,
          chk("IDC_CHECK_COMMANDLINETOOLS"), txt("IDC_COMMANDLINETOOLS_STATIC", indent=INDENT),
          new="Command Line"),
     Card(None,
          Row(lbl("IDC_TERMINALSHELL_STATIC", 56), cmb("IDC_COMBO_TERMINALSHELL", 160), Gap()),
          new="Terminal"),
     Card(None,
          Row(lbl("IDC_SESSIONFILEEXT_STATIC", 80), fld("IDC_EDIT_SESSIONFILEEXT", 50), Gap()),
          Row(lbl("IDC_WORKSPACEFILEEXT_STATIC", 80), fld("IDC_EDIT_WORKSPACEFILEEXT", 50), Gap()),
          new="File Extensions"))


# ----------------------------------------------------------------- dialogs

DIALOGS = []


def footer(*buttons, w=50):
    """OK, Cancel and the like: at the bottom right."""
    return Row(Gap(fill=True), *[btn(b, w) if isinstance(b, str) else b for b in buttons])


# User Defined Language: the bar of the dialog, then the tabs (placed by
# udl.rs at UDL_TAB_Y) and the pages under them (at 8, UDL_PAGE_Y).
UDL_W = 470
UDL_PW = UDL_W - 16
UDL_TAB_Y, UDL_PAGE_Y = 44, 62


def styler(key):
    return Row(btn(key, 50), Gap(fill=True))


def fold_card(n, title_key, edits, w=None):
    rows = [styler("IDC_FOLDER_IN_%s_STYLER" % n)]
    for part in ("OPEN", "MIDDLE", "CLOSE"):
        rows.append(Stack(txt("IDC_FOLDER_IN_%s_%s_STATIC" % (n, part)),
                          fld("IDC_FOLDER_IN_%s_%s_EDIT" % (n, part), h=edits), gap=2))
    return Card(title_key, *rows, w=w)


UDL_PAGES = [
    dialog("IDD_FOLDER_STYLE_DLG", UDL_PW,
           Cols(Card("IDC_WEB_HELP_DESCGROUP_STATIC", Item("IDC_WEB_HELP_LINK", "txt", h=10)),
                Card("IDC_DEFAULT_DESCGROUP_STATIC", styler("IDC_DEFAULT_STYLER")),
                Card(None, chk("IDC_FOLDER_FOLD_COMPACT"), new="Folding")),
           Cols(fold_card("COMMENT", "IDC_FOLDER_IN_COMMENT_DESCGROUP_STATIC", 26, w=130),
                fold_card("CODE1", "IDC_FOLDER_IN_CODE1_DESCGROUP_STATIC", 26, w=130),
                fold_card("CODE2", "IDC_FOLDER_IN_CODE2_DESCGROUP_STATIC", 26))),
    dialog("IDD_KEYWORD_STYLE_DLG", UDL_PW,
           *[Cols(*[Card("IDC_KEYWORD%d_DESCGROUP_STATIC" % n,
                         Row(btn("IDC_KEYWORD%d_STYLER" % n, 50), chk("IDC_KEYWORD%d_PREFIX_CHECK" % n, w=60), Gap(fill=True),
                             gap=8),
                         fld("IDC_KEYWORD%d_EDIT" % n, h=32))
                    for n in (r, r + 1)])
             for r in (1, 3, 5, 7)]),
    dialog("IDD_COMMENT_STYLE_DLG", UDL_PW,
           Cols(Card("IDC_COMMENTLINE_POSITION_STATIC",
                     chk("IDC_ALLOW_ANYWHERE"), chk("IDC_FORCE_AT_BOL"), chk("IDC_ALLOW_WHITESPACE")),
                Card(None, chk("IDC_FOLDING_OF_COMMENTS"), new="Folding")),
           Cols(Card("IDC_COMMENTLINE_DESCGROUP_STATIC",
                     styler("IDC_COMMENTLINE_STYLER"),
                     Row(lbl("IDC_COMMENTLINE_OPEN_STATIC", 70), fld("IDC_COMMENTLINE_OPEN_EDIT", h=13)),
                     Row(lbl("IDC_COMMENTLINE_CONTINUE_STATIC", 70), fld("IDC_COMMENTLINE_CONTINUE_EDIT", h=13)),
                     Row(lbl("IDC_COMMENTLINE_CLOSE_STATIC", 70), fld("IDC_COMMENTLINE_CLOSE_EDIT", h=13))),
                Card("IDC_COMMENT_DESCGROUP_STATIC",
                     styler("IDC_COMMENT_STYLER"),
                     Row(lbl("IDC_COMMENT_OPEN_STATIC", 40), fld("IDC_COMMENT_OPEN_EDIT", h=13)),
                     Row(lbl("IDC_COMMENT_CLOSE_STATIC", 40), fld("IDC_COMMENT_CLOSE_EDIT", h=13)))),
           Card("IDC_NUMBER_DESCGROUP_STATIC",
                styler("IDC_NUMBER_STYLER"),
                *[Row(Row(lbl("IDC_NUMBER_%s1_STATIC" % k, 40), fld("IDC_NUMBER_%s1_EDIT" % k, h=20)),
                      Row(lbl("IDC_NUMBER_%s2_STATIC" % k, 40), fld("IDC_NUMBER_%s2_EDIT" % k, h=20)), gap=12)
                  for k in ("PREFIX", "EXTRAS", "SUFFIX")],
                Row(Row(lbl("IDC_NUMBER_RANGE_STATIC", 40), fld("IDC_NUMBER_RANGE_EDIT", h=20)),
                    Card("IDC_DECIMAL_SEPARATOR_STATIC",
                         Row(chk("IDC_DOT_RADIO", w=40), chk("IDC_COMMA_RADIO", w=44), chk("IDC_BOTH_RADIO"))),
                    gap=12))),
    dialog("IDD_SYMBOL_STYLE_DLG", UDL_PW,
           Card("IDC_OPERATOR_DESCGROUP_STATIC",
                styler("IDC_OPERATOR_STYLER"),
                Row(Stack(lbl("IDC_OPERATOR1_STATIC", None), fld("IDC_OPERATOR1_EDIT", h=20), gap=2),
                    Stack(lbl("IDC_OPERATOR2_STATIC", None), fld("IDC_OPERATOR2_EDIT", h=20), gap=2), gap=12)),
           *[Cols(*[Card("IDC_DELIMITER%d_DESCGROUP_STATIC" % n,
                         Row(lbl("IDC_DELIMITER%d_BOUNDARYOPEN_STATIC" % n, 28),
                             fld("IDC_DELIMITER%d_BOUNDARYOPEN_EDIT" % n, h=13)),
                         Row(lbl("IDC_DELIMITER%d_ESCAPE_STATIC" % n, 28),
                             fld("IDC_DELIMITER%d_ESCAPE_EDIT" % n, h=13)),
                         Row(lbl("IDC_DELIMITER%d_BOUNDARYCLOSE_STATIC" % n, 28),
                             fld("IDC_DELIMITER%d_BOUNDARYCLOSE_EDIT" % n, h=13)),
                         styler("IDC_DELIMITER%d_STYLER" % n))
                    for n in range(r, r + 4)])
             for r in (1, 5)]),
]
UDL_PAGE_H = max(HEIGHTS[n] for n in ("IDD_FOLDER_STYLE_DLG", "IDD_KEYWORD_STYLE_DLG",
                                       "IDD_COMMENT_STYLE_DLG", "IDD_SYMBOL_STYLE_DLG"))
DIALOGS += UDL_PAGES
DIALOGS.append(dialog(
    "IDD_GLOBAL_USERDEFINE_DLG", UDL_W,
    Row(lbl("IDC_LANGNAME_STATIC", 56), cmb("IDC_LANGNAME_COMBO"),
        btn("IDC_ADDNEW_BUTTON", 58), btn("IDC_SAVEAS_BUTTON", 46), btn("IDC_RENAME_BUTTON", 44),
        btn("IDC_REMOVELANG_BUTTON", 44), Gap(6), btn("IDC_DOCK_BUTTON", 40)),
    Row(btn("IDC_IMPORT_BUTTON", 50), btn("IDC_EXPORT_BUTTON", 50), Gap(4),
        chk("IDC_LANGNAME_IGNORECASE_CHECK", w=60), Gap(fill=True),
        chk("IDC_UD_TRANSPARENT_CHECK", w=56), sld("IDC_UD_PERCENTAGE_SLIDER", 40), Gap(6),
        lbl("IDC_EXT_STATIC", 18), fld("IDC_EXT_EDIT", 70)),
    gap=3, pad=8, height=UDL_PAGE_Y + UDL_PAGE_H + 8))

DIALOGS.append(dialog(
    "IDD_STYLER_POPUP_DLG", 300,
    Card("IDC_STYLER_STATIC_FONT_OPTIONS",
         Row(lbl("IDC_STYLER_NAME_STATIC", 26), cmb("IDC_STYLER_COMBO_FONT_NAME"),
             Gap(6), lbl("IDC_STYLER_SIZE_STATIC", 20), cmb("IDC_STYLER_COMBO_FONT_SIZE", 40)),
         Row(chk("IDC_STYLER_CHECK_BOLD", w=50), chk("IDC_STYLER_CHECK_ITALIC", w=50),
             chk("IDC_STYLER_CHECK_UNDERLINE"), gap=8),
         Gap(0, 2),
         # the colour pickers go right of the two labels (udl.rs)
         Row(lbl("IDC_STYLER_FG_STATIC", 66), Gap(28, 14), chk("IDC_STYLER_CHECK_FG_TRANSPARENT")),
         Row(lbl("IDC_STYLER_BG_STATIC", 66), Gap(28, 14), chk("IDC_STYLER_CHECK_BG_TRANSPARENT"))),
    Card("IDC_STYLER_STATIC_NESTING_GROUP",
         Row(Stack(*[chk("IDC_STYLER_CHECK_NESTING_DELIMITER%d" % n) for n in range(1, 9)]),
             Stack(*[chk("IDC_STYLER_CHECK_NESTING_KEYWORD%d" % n) for n in range(1, 9)]),
             Stack(chk("IDC_STYLER_CHECK_NESTING_COMMENT"), chk("IDC_STYLER_CHECK_NESTING_COMMENT_LINE"),
                   chk("IDC_STYLER_CHECK_NESTING_OPERATORS1"), chk("IDC_STYLER_CHECK_NESTING_OPERATORS2"),
                   chk("IDC_STYLER_CHECK_NESTING_NUMBERS")),
             align="top", gap=8)),
    footer("IDOK", "IDCANCEL"),
    pad=8))


class Over(Node):
    """A node drawn where the next one is (never shown together): takes no room."""

    def __init__(self, node):
        self.node = node
        self.fill = True

    def measure(self, w):
        return 0

    def place(self, d, x, y, w):
        self.node.place(d, x, y, w)


# Style Configurator: the colour pickers go right of their labels (styler.rs)
DIALOGS.append(dialog(
    "IDD_STYLER_DLG", 500,
    Row(lbl("IDC_SWITCH2THEME_STATIC", 50), cmb("IDC_SWITCH2THEME_COMBO", 150), Gap(fill=True)),
    Cols(Card("STATIC:",
              txt("IDC_LANGDESC_STATIC"), cmb("IDC_LANGUAGES_COMBO"),
              Gap(0, 1),
              txt("IDC_STYLEDESC_STATIC"), lst("IDC_STYLES_LIST", h=118),
              Gap(0, 1),
              Row(Stack(txt("IDC_DEF_EXT_STATIC"), fld("IDC_DEF_EXT_EDIT"), gap=2),
                  txt("IDC_PLUSSYMBOL2_STATIC", 6, dy=6),
                  Stack(txt("IDC_USER_EXT_STATIC"), fld("IDC_USER_EXT_EDIT"), gap=2)),
              w=170, bare=True),
         Card("STATIC:#2",
              txt("IDC_STYLEDESCRIPTION_STATIC", h=16),
              Cols(Card("IDC_COLOURGROUP_STATIC",
                        Row(lbl("IDC_FG_STATIC", 64), Gap(28, 14)),
                        Row(lbl("IDC_BG_STATIC", 64), Gap(28, 14)),
                        w=110),
                   Card("IDC_FONTGROUP_STATIC",
                        Row(lbl("IDC_FONTNAME_STATIC", 40), cmb("IDC_FONT_COMBO")),
                        Row(lbl("IDC_FONTSIZE_STATIC", 40), cmb("IDC_FONTSIZE_COMBO", 40), Gap(fill=True)),
                        Row(chk("IDC_BOLD_CHECK", w=40), chk("IDC_ITALIC_CHECK", w=40),
                            chk("IDC_UNDERLINE_CHECK"), gap=6))),
              # the keywords of a language, or the global overrides
              Over(Row(Stack(chk("IDC_GLOBAL_FG_CHECK"), chk("IDC_GLOBAL_BG_CHECK"),
                             Gap(0, 2),
                             txt("IDC_GLOBAL_GOTOSETTINGS_LINK", h=10),
                             txt("IDC_GLOBAL_WHATISGLOBALOVERRIDE_LINK", h=10)),
                       Stack(chk("IDC_GLOBAL_FONT_CHECK"), chk("IDC_GLOBAL_FONTSIZE_CHECK"),
                             chk("IDC_GLOBAL_BOLD_CHECK"), chk("IDC_GLOBAL_ITALIC_CHECK"),
                             chk("IDC_GLOBAL_UNDERLINE_CHECK")),
                       align="top", gap=8)),
              Row(Stack(txt("IDC_DEF_KEYWORDS_STATIC"), fld("IDC_DEF_KEYWORDS_EDIT", h=52), gap=2),
                  txt("IDC_PLUSSYMBOL_STATIC", 6, dy=4),
                  Stack(txt("IDC_USER_KEYWORDS_STATIC"), fld("IDC_USER_KEYWORDS_EDIT", h=52), gap=2)),
              bare=True)),
    Row(chk("IDC_SC_TRANSPARENT_CHECK", w=56), sld("IDC_SC_PERCENTAGE_SLIDER", 50), Gap(fill=True),
        btn("IDC_SAVECLOSE_BUTTON", 60), btn("IDCANCEL", 50)),
    pad=8))

# Shortcut Mapper: the filter under the tabs; the grid (shortcuts.rs) from
# under the filter to the description
DIALOGS.append(dialog(
    "IDD_SHORTCUTMAPPER_DLG", 450,
    Item("IDC_BABYGRID_TABBAR", "fld", h=14),
    Row(lbl("IDC_BABYGRID_STATIC", 22), fld("IDC_BABYGRID_FILTER"), btn("IDC_BABYGRID_FILTER_CLEAR", 12, h=12)),
    Gap(0, 246),
    fld("IDC_BABYGRID_INFO", h=28),
    Row(Gap(fill=True), btn("IDM_BABYGRID_MODIFY", 50), btn("IDM_BABYGRID_CLEAR", 50), btn("IDM_BABYGRID_DELETE", 50),
        Gap(6), btn("IDOK", 50)),
    gap=4, pad=8))

# Plugins Admin: the tabs (plugins_admin.rs) above the search, the list
# from under it to the description
DIALOGS.append(dialog(
    "IDD_PLUGINSADMIN_DLG", 500,
    Gap(0, 14),
    Row(lbl("IDC_PLUGINADM_SEARCH_STATIC", 28), fld("IDC_PLUGINADM_SEARCH_EDIT", 150),
        btn("IDC_PLUGINADM_RESEARCH_NEXT", 50), Gap(fill=True),
        btn("IDC_PLUGINADM_DEACTIVATE", 60), btn("IDC_PLUGINADM_INSTALL", 60)),
    Gap(0, 124),
    fld("IDC_PLUGINADM_EDIT", h=60),
    Row(txt("IDC_PLUGINLIST_ADDR", 90, h=10, as_="LTEXT"), Gap(fill=True),
        txt("IDC_PLUGINLIST_VERSION_STATIC", 70), txt("IDC_PLUGINLIST_VERSIONNUMBER_STATIC", 24, as_="LTEXT"),
        Gap(6), btn("IDCANCEL", 50)),
    gap=6, pad=8,
    same={"IDC_PLUGINADM_UPDATE": "IDC_PLUGINADM_INSTALL", "IDC_PLUGINADM_REMOVE": "IDC_PLUGINADM_INSTALL",
          "IDC_PLUGINADM_ACTIVATE": "IDC_PLUGINADM_DEACTIVATE"}))

DIALOGS.append(dialog(
    "IDD_COLUMNEDIT", 220,
    Card("IDC_COL_TEXT_GRP_STATIC", fld("IDC_COL_TEXT_EDIT"), check="IDC_COL_TEXT_RADIO"),
    Card("IDC_COL_NUM_GRP_STATIC",
         Row(lbl("IDC_COL_INITNUM_STATIC", 56), fld("IDC_COL_INITNUM_EDIT", 60), Gap(fill=True)),
         Row(lbl("IDC_COL_INCRNUM_STATIC", 56), fld("IDC_COL_INCREASENUM_EDIT", 60), Gap(fill=True)),
         Row(lbl("IDC_COL_REPEATNUM_STATIC", 56), fld("IDC_COL_REPEATNUM_EDIT", 60), Gap(fill=True)),
         Row(lbl("IDC_COL_LEADING_STATIC", 56), cmb("IDC_COL_LEADING_COMBO", 90), Gap(fill=True)),
         Gap(0, 1),
         Card("IDC_COL_FORMAT_GRP_STATIC",
              Row(chk("IDC_COL_DEC_RADIO", w=40), chk("IDC_COL_HEX_RADIO", w=36), cmb("IDC_COL_HEXUC_COMBO", 40),
                  Gap(fill=True)),
              Row(chk("IDC_COL_OCT_RADIO", w=40), chk("IDC_COL_BIN_RADIO", w=36), Gap(fill=True))),
         check="IDC_COL_NUM_RADIO"),
    footer("IDOK", "IDCANCEL"),
    pad=8))

DIALOGS.append(dialog(
    "IDD_GOLINE", 230,
    Row(chk("IDC_RADIO_GOTOLINE", w=50), chk("IDC_RADIO_GOTOOFFSET", w=50), Gap(fill=True)),
    Card(None,
         Row(lbl("ID_URHERE_STATIC", 96), fld("ID_CURRLINE_EDIT")),
         Row(lbl("ID_UGO_STATIC", 96), fld("ID_GOLINE_EDIT")),
         Row(lbl("ID_NOMORETHAN_STATIC", 96), txt("ID_LASTLINE")),
         new="", bare=True),
    footer("IDOK", "IDCANCEL", w=84),
    pad=8))

DIALOGS.append(dialog(
    "IDD_RUN_DLG", 402,
    Card("IDC_MAINTEXT_STATIC",
         Row(cmb("IDC_COMBO_RUN_PATH"), btn("IDC_BUTTON_FILE_BROWSER", 16), btn("IDC_BUTTON_VARIABLES", 16))),
    footer("IDOK", "IDC_BUTTON_SAVE", "IDCANCEL"),
    pad=8))

# Find / Replace / Find in Files / Find in Projects / Mark: a layout for
# each tab (dialogs.rs picks the one of the tab; the controls of the other
# tabs are never shown with it). The fields on the left, the buttons on the
# right, Search Mode and Transparency under the fold (FIND_FOLD).
FIND_W, FIND_FOLD = 412, 128
FX, FW = 8, 282          # the fields
BX, BW = 298, 92         # the buttons
SX = 394                 # the small check boxes right of the buttons
FIND_TOP = 20


def find_field(label, combo, extra=None):
    kids = [lbl(label, 56), cmb(combo)]
    if extra:
        kids += extra
    else:
        kids.append(Gap(24))
    return Row(*kids)


def find_variant(suffix, fields, options, buttons, smalls=(), same=None, swap=False):
    kids = [At(FX, FIND_TOP, Stack(*fields, gap=6), w=FW),
            At(FX, FIND_TOP + len(fields) * 18 + 4, options, w=FW),
            At(BX, FIND_TOP, Stack(*[btn(b, BW, h=h) for b, h in buttons], gap=4), w=BW),
            At(BX, 106, btn("IDCANCEL", BW), w=BW),
            At(SX, 108, btn("IDD_RESIZE_TOGGLE_BUTTON", 14, h=12), w=14),
            At(FX, FIND_FOLD,
               Cols(Card("IDC_MODE_STATIC",
                         chk("IDNORMAL"), chk("IDEXTENDED"),
                         Row(chk("IDREGEXP", w=80), chk("IDREDOTMATCHNL"))),
                    Card("IDC_TRANSPARENT_GRPBOX",
                         Row(chk("IDC_TRANSPARENT_LOSSFOCUS_RADIO", w=72), chk("IDC_TRANSPARENT_ALWAYS_RADIO")),
                         sld("IDC_PERCENTAGE_SLIDER"),
                         check="IDC_TRANSPARENT_CHECK", w=150)),
               w=FIND_W - 16)]
    for key, y in smalls:
        kids.append(At(SX, y, chk(key, w=12), w=12))
    if swap:
        kids.append(At(FX + FW - 20, FIND_TOP + 7, btn("IDD_FINDREPLACE_SWAP_BUTTON", 20, h=16), w=20))
    return dialog("IDD_FIND_REPLACE_DLG", FIND_W, *kids, park=True, height=FIND_FOLD + 58 + 8,
                  as_name="IDD_FIND_REPLACE_DLG__" + suffix, same=same)


def in_selection():
    return Card("IDC_REPLACEINSELECTION", chk("IDC_IN_SELECTION_CHECK"), bare=True, w=100)


def beside_options():
    return Stack(in_selection(), chk("IDC_CHECK_HIGHLIGHTALL"), w=100)


FIND_VARIANTS = [
    find_variant("FIND",
                 [find_field("IDFINDWHAT_STATIC", "IDFINDWHAT")],
                 Row(Stack(chk("IDC_BACKWARDDIRECTION"), chk("IDWHOLEWORD"), chk("IDMATCHCASE"), chk("IDWRAP")),
                     beside_options(), align="top"),
                 [("IDOK", 14), ("IDCCOUNTALL", 14), ("IDC_FINDALL_CURRENTFILE", 21),
                  ("IDC_FINDALL_OPENEDFILES", 21)],
                 smalls=[("IDC_2_BUTTONS_MODE", FIND_TOP + 2)]),
    find_variant("REPLACE",
                 [find_field("IDFINDWHAT_STATIC", "IDFINDWHAT"),
                  find_field("ID_STATICTEXT_REPLACE", "IDREPLACEWITH")],
                 Row(Stack(chk("IDC_BACKWARDDIRECTION"), chk("IDWHOLEWORD"), chk("IDMATCHCASE"), chk("IDWRAP")),
                     beside_options(), align="top"),
                 [("IDOK", 14), ("IDREPLACE", 14), ("IDREPLACEALL", 14), ("IDC_REPLACE_OPENEDFILES", 21)],
                 smalls=[("IDC_2_BUTTONS_MODE", FIND_TOP + 2), ("IDC_REPLACEANDSTOP", FIND_TOP + 20),
                         ("IDC_CONFIRMREPLACEOPENDOCS", FIND_TOP + 59)],
                 swap=True),
    find_variant("FINDINFILES",
                 [find_field("IDFINDWHAT_STATIC", "IDFINDWHAT"),
                  find_field("ID_STATICTEXT_REPLACE", "IDREPLACEWITH"),
                  find_field("IDD_FINDINFILES_FILTERS_STATIC", "IDD_FINDINFILES_FILTERS_COMBO",
                             [tip("IDC_FIF_FILTER_TIP_STATIC"), Gap(10)]),
                  find_field("IDD_FINDINFILES_DIR_STATIC", "IDD_FINDINFILES_DIR_COMBO",
                             [btn("IDD_FINDINFILES_BROWSE_BUTTON", 16), btn("IDD_FINDINFILES_SETDIRFROMDOC_BUTTON", 16)])],
                 Row(Stack(chk("IDWHOLEWORD"), chk("IDMATCHCASE")),
                     Stack(chk("IDD_FINDINFILES_RECURSIVE_CHECK"), chk("IDD_FINDINFILES_INHIDDENDIR_CHECK")),
                     align="top"),
                 [("IDD_FINDINFILES_FIND_BUTTON", 14), ("IDD_FINDINFILES_REPLACEINFILES", 14)],
                 swap=True),
    find_variant("FINDINPROJECTS",
                 [find_field("IDFINDWHAT_STATIC", "IDFINDWHAT"),
                  find_field("ID_STATICTEXT_REPLACE", "IDREPLACEWITH"),
                  find_field("IDD_FINDINFILES_FILTERS_STATIC", "IDD_FINDINFILES_FILTERS_COMBO",
                             [tip("IDC_FIF_FILTER_TIP_STATIC"), Gap(10)])],
                 Row(Stack(chk("IDWHOLEWORD"), chk("IDMATCHCASE")),
                     Stack(chk("IDD_FINDINFILES_PROJECT1_CHECK"), chk("IDD_FINDINFILES_PROJECT2_CHECK"),
                           chk("IDD_FINDINFILES_PROJECT3_CHECK")),
                     align="top"),
                 [("IDD_FINDINFILES_FIND_BUTTON", 14), ("IDD_FINDINFILES_REPLACEINPROJECTS", 14)],
                 swap=True),
    find_variant("MARK",
                 [find_field("IDFINDWHAT_STATIC", "IDFINDWHAT")],
                 Row(Stack(chk("IDC_MARKLINE_CHECK"), chk("IDC_PURGE_CHECK"), chk("IDC_BACKWARDDIRECTION"),
                           chk("IDWHOLEWORD"), chk("IDMATCHCASE"), chk("IDWRAP")),
                     in_selection(), align="top"),
                 [("IDCMARKALL", 14), ("IDC_CLEAR_ALL", 14), ("IDC_COPY_MARKED_TEXT", 14)]),
]
DIALOGS += FIND_VARIANTS

# ------------------------------------------------------------------ output

HEADER = """// NotepadEX's layouts of the Notepad++ dialogs.
// Generated by tools/gen_modern_dialogs.py. Do not edit.
//
// The controls, their identifiers and styles are those of the Notepad++
// templates; only their places differ.
"""

if __name__ == "__main__":
    os.makedirs(os.path.dirname(OUT), exist_ok=True)
    text = HEADER + "\n" + "\n\n".join(PAGES + DIALOGS) + "\n"
    open(OUT, "w", encoding="utf-8", newline="\n").write(text)
    print("wrote %s: %d dialogs" % (os.path.relpath(OUT, ROOT), len(PAGES + DIALOGS)))
