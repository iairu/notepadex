//! What the menu entries must do, for the entries that need a document of
//! their own to do something: the document before, and after.
//!
//! The results are Notepad++'s. In the texts « is where the selection
//! begins (the anchor) and » where the caret is; without « nothing is
//! selected, and without either the caret is at the start.

pub struct Case {
    /// The entry's path in the menus, without shortcut and tick.
    pub entry: &'static str,
    /// The name of the file: its ending gives the language.
    pub file: &'static str,
    pub text: &'static str,
    /// Commands that run first.
    pub before: &'static [&'static str],
    pub after: After,
}

pub enum After {
    /// The document. With « or » in it, the selection too.
    Text(&'static str),
    Clipboard(&'static str),
    /// Something changes on the screen.
    Seen,
}
use After::{Clipboard, Seen, Text};

const fn case(entry: &'static str, text: &'static str, after: After) -> Case {
    Case {
        entry,
        file: "case.txt",
        text,
        before: &[],
        after,
    }
}

const fn code(entry: &'static str, text: &'static str, after: After) -> Case {
    Case {
        entry,
        file: "case.cpp",
        text,
        before: &[],
        after,
    }
}

const fn then(
    before: &'static [&'static str],
    entry: &'static str,
    text: &'static str,
    after: After,
) -> Case {
    Case {
        entry,
        file: "case.cpp",
        text,
        before,
        after,
    }
}

const CPP: &str = "int main()\n{\n\tif (a)\n\t{\n\t\tb();\n\t}\n}\n";
const MARK: &[&str] = &["IDM_SEARCH_TOGGLE_BOOKMARK"];

pub const CASES: &[Case] = &[
    // ----- Edit
    case("Edit > Cut", "a«bc»d", Text("a»d")),
    case("Edit > Cut", "a«bc»d", Clipboard("bc")),
    case("Edit > Copy", "a«bc»d", Clipboard("bc")),
    case("Edit > Paste", "a«bc»d", Text("aPASTED»d")),
    case("Edit > Delete", "a«bc»d", Text("a»d")),
    case("Edit > Delete", "a»bcd", Text("a»cd")),
    case("Edit > Select All", "ab\ncd", Text("«ab\ncd»")),
    then(
        &["IDM_EDIT_LINE_DOWN"],
        "Edit > Undo",
        "a\nb\n",
        Text("a\nb\n"),
    ),
    then(
        &["IDM_EDIT_LINE_DOWN", "IDM_EDIT_UNDO"],
        "Edit > Redo",
        "a\nb\n",
        Text("b\na\n"),
    ),
    case("Edit > Begin/End Select", "ab»c", Seen),
    case("Edit > Begin/End Select in Column Mode", "ab»c", Seen),
    case(
        "Edit > Indent > Increase Line Indent",
        "«a\nb»\nc",
        Text("\ta\n\tb\nc"),
    ),
    case(
        "Edit > Indent > Decrease Line Indent",
        "«\ta\n    b»\n\tc",
        Text("a\nb\n\tc"),
    ),
    case(
        "Edit > Convert Case to > UPPERCASE",
        "«aB éß»",
        Text("AB Éß"),
    ),
    case("Edit > Convert Case to > lowercase", "«aB É»", Text("ab é")),
    case(
        "Edit > Convert Case to > Proper Case",
        "«hello wORLD»",
        Text("Hello World"),
    ),
    case(
        "Edit > Convert Case to > Proper Case (blend)",
        "«hello wORLD»",
        Text("Hello WORLD"),
    ),
    case(
        "Edit > Convert Case to > Sentence case",
        "«hello wORLD. next»",
        Text("Hello world. Next"),
    ),
    case(
        "Edit > Convert Case to > Sentence case (blend)",
        "«hello wORLD. next»",
        Text("Hello wORLD. Next"),
    ),
    case(
        "Edit > Convert Case to > iNVERT cASE",
        "«hELLO»",
        Text("Hello"),
    ),
    case(
        "Edit > Line Operations > Duplicate Current Line",
        "a\nb»\nc",
        Text("a\nb\nb\nc"),
    ),
    case(
        "Edit > Line Operations > Remove Duplicate Lines",
        "b\na\nb\na\nc",
        Text("b\na\nc"),
    ),
    case(
        "Edit > Line Operations > Remove Consecutive Duplicate Lines",
        "b\nb\na\nb",
        Text("b\na\nb"),
    ),
    case(
        "Edit > Line Operations > Join Lines",
        "«a\nb»\nc",
        Text("a b\nc"),
    ),
    case(
        "Edit > Line Operations > Move Up Current Line",
        "a\nb»\nc",
        Text("b»\na\nc"),
    ),
    case(
        "Edit > Line Operations > Move Down Current Line",
        "a»\nb\nc",
        Text("b\na»\nc"),
    ),
    case(
        "Edit > Line Operations > Remove Empty Lines",
        "a\n\n \nb\n\n",
        Text("a\n \nb"),
    ),
    case(
        "Edit > Line Operations > Remove Empty Lines (Containing Blank characters)",
        "a\n\n \t\nb\n",
        Text("a\nb"),
    ),
    case(
        "Edit > Line Operations > Insert Blank Line Above Current",
        "a\nb»",
        Text("a\n\nb"),
    ),
    case(
        "Edit > Line Operations > Insert Blank Line Below Current",
        "a»\nb",
        Text("a\n\nb"),
    ),
    case(
        "Edit > Line Operations > Reverse Line Order",
        "a\nc\nb",
        Text("b\nc\na"),
    ),
    case(
        "Edit > Line Operations > Randomize Line Order",
        "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n13\n14\n15\n16",
        Seen,
    ),
    case(
        "Edit > Line Operations > Sort Lines Lexicographically Ascending",
        "b\nB\na\n10\n9",
        Text("10\n9\nB\na\nb"),
    ),
    case(
        "Edit > Line Operations > Sort Lines Lexicographically Descending",
        "b\nB\na\n10\n9",
        Text("b\na\nB\n9\n10"),
    ),
    case(
        "Edit > Line Operations > Sort Lines Lexicographically Ascending",
        "z\n«c\nb\na»\nA",
        Text("z\na\nb\nc\nA"),
    ),
    case(
        "Edit > Line Operations > Sort Lines Lex. Ascending Ignoring Case",
        "c\nB\na",
        Text("a\nB\nc"),
    ),
    case(
        "Edit > Line Operations > Sort Lines Lex. Descending Ignoring Case",
        "a\nB\nc",
        Text("c\nB\na"),
    ),
    case(
        "Edit > Line Operations > Sort Lines In Locale Order Ascending",
        "z\né\nf\nE",
        Text("E\né\nf\nz"),
    ),
    case(
        "Edit > Line Operations > Sort Lines In Locale Order Descending",
        "E\né\nf\nz",
        Text("z\nf\né\nE"),
    ),
    case(
        "Edit > Line Operations > Sort Lines As Integers Ascending",
        "10\n9\n-1\n100",
        Text("-1\n9\n10\n100"),
    ),
    case(
        "Edit > Line Operations > Sort Lines As Integers Descending",
        "10\n9\n-1\n100",
        Text("100\n10\n9\n-1"),
    ),
    case(
        "Edit > Line Operations > Sort Lines As Decimals (Comma) Ascending",
        "1,5\n1,25\n-2,5",
        Text("-2,5\n1,25\n1,5"),
    ),
    case(
        "Edit > Line Operations > Sort Lines As Decimals (Comma) Descending",
        "1,25\n1,5\n-2,5",
        Text("1,5\n1,25\n-2,5"),
    ),
    case(
        "Edit > Line Operations > Sort Lines As Decimals (Dot) Ascending",
        "1.5\n1.25\n-2.5",
        Text("-2.5\n1.25\n1.5"),
    ),
    case(
        "Edit > Line Operations > Sort Lines As Decimals (Dot) Descending",
        "1.25\n1.5\n-2.5",
        Text("1.5\n1.25\n-2.5"),
    ),
    case(
        "Edit > Line Operations > Sort Lines By Length Ascending",
        "ccc\na\nbb",
        Text("a\nbb\nccc"),
    ),
    case(
        "Edit > Line Operations > Sort Lines By Length Descending",
        "a\nccc\nbb",
        Text("ccc\nbb\na"),
    ),
    code(
        "Edit > Comment/Uncomment > Toggle Single Line Comment",
        "a»;\n",
        Text("// a;\n"),
    ),
    code(
        "Edit > Comment/Uncomment > Toggle Single Line Comment",
        "// a»;\n",
        Text("a;\n"),
    ),
    code(
        "Edit > Comment/Uncomment > Single Line Comment",
        "«a;\nb;»\n",
        Text("// a;\n// b;\n"),
    ),
    code(
        "Edit > Comment/Uncomment > Single Line Uncomment",
        "«// a;\n// b;»\n",
        Text("a;\nb;\n"),
    ),
    code(
        "Edit > Comment/Uncomment > Block Comment",
        "a «b» c",
        Text("a /* b */ c"),
    ),
    code(
        "Edit > Comment/Uncomment > Block Uncomment",
        "a /* b» */ c",
        Text("a b c"),
    ),
    code("Edit > Auto-Completion > Function Completion", "pri»", Seen),
    code(
        "Edit > Auto-Completion > Word Completion",
        "alphabet alpine al»",
        Seen,
    ),
    case("Edit > Auto-Completion > Path Completion", "/»", Seen),
    case(
        "Edit > Blank Operations > Trim Trailing Space",
        " a \t\nb  \n",
        Text(" a\nb\n"),
    ),
    case(
        "Edit > Blank Operations > Trim Leading Space",
        " a \n\tb\n",
        Text("a \nb\n"),
    ),
    case(
        "Edit > Blank Operations > Trim Leading and Trailing Space",
        " a \n\tb\t\n",
        Text("a\nb\n"),
    ),
    case(
        "Edit > Blank Operations > EOL to Space",
        "a\nb\nc",
        Text("a b c"),
    ),
    case(
        "Edit > Blank Operations > Trim both and EOL to Space",
        " a \n\tb \nc",
        Text("a b c"),
    ),
    case(
        "Edit > Blank Operations > TAB to Space",
        "\ta\tb",
        Text("    a   b"),
    ),
    case(
        "Edit > Blank Operations > Space to TAB (All)",
        "    a   b",
        Text("\ta\tb"),
    ),
    case(
        "Edit > Blank Operations > Space to TAB (Leading)",
        "    a   b",
        Text("\ta   b"),
    ),
    case(
        "Edit > EOL Conversion > Windows (CR LF)",
        "a\nb",
        Text("a\r\nb"),
    ),
    case(
        "Edit > EOL Conversion > Macintosh (CR)",
        "a\nb",
        Text("a\rb"),
    ),
    case("Edit > Markdown > Bold", "a «bc» d", Text("a **«bc»** d")),
    case(
        "Edit > Markdown > Clear Formatting",
        "«a **b** `c`»",
        Text("«a b c»"),
    ),
    case("Edit > Markdown > Paragraph", "## ti»tle", Text("ti»tle")),
    case(
        "Edit > Markdown > Promote Heading",
        "## ti»tle",
        Text("# ti»tle"),
    ),
    case("Edit > Markdown > Task List", "on»e", Text("- [ ] on»e")),
    case(
        "Edit > On Selection > Redact Selection █ (Shift: ●)",
        "a «bc» d",
        Text("a ██ d"),
    ),
    case(
        "Edit > Multi-select All > Ignore Case & Whole Word",
        "«ab» AB abc",
        Seen,
    ),
    then(
        &["IDM_EDIT_MULTISELECTNEXT"],
        "Edit > Undo the Latest Added Multi-Select",
        "«ab» ab",
        Seen,
    ),
    then(
        &["IDM_EDIT_SETREADONLYFORALLDOCS"],
        "Edit > Read-Only in NotepadEX > Clear Read-Only for All Documents",
        "a",
        Seen,
    ),
    // ----- Search
    case(
        "Search > Select and Find Next",
        "«ab» x ab",
        Text("ab x «ab»"),
    ),
    case(
        "Search > Select and Find Previous",
        "ab x «ab»",
        Text("«ab» x ab"),
    ),
    case(
        "Search > Find (Volatile) Next",
        "«ab» x ab",
        Text("ab x «ab»"),
    ),
    case(
        "Search > Find (Volatile) Previous",
        "ab x «ab»",
        Text("«ab» x ab"),
    ),
    then(
        &["IDM_SEARCH_SETANDFINDNEXT"],
        "Search > Find Next",
        "«ab» ab ab",
        Text("ab ab «ab»"),
    ),
    then(
        &["IDM_SEARCH_SETANDFINDNEXT"],
        "Search > Find Previous",
        "«ab» ab ab",
        Text("«ab» ab ab"),
    ),
    code(
        "Search > Go to Matching Brace",
        "»(a (b) c)",
        Text("(a (b) c»)"),
    ),
    code(
        "Search > Select All In-between {} [] or ()",
        "»(a (b) c)",
        Text("«(a (b) c)»"),
    ),
    then(
        &["IDM_SEARCH_MARKALLEXT1"],
        "Search > Clear Style > Clear 1st Style",
        "«ab» ab",
        Seen,
    ),
    then(
        &["IDM_SEARCH_MARKALLEXT2"],
        "Search > Clear Style > Clear 2nd Style",
        "«ab» ab",
        Seen,
    ),
    then(
        &["IDM_SEARCH_MARKALLEXT3"],
        "Search > Clear Style > Clear 3rd Style",
        "«ab» ab",
        Seen,
    ),
    then(
        &["IDM_SEARCH_MARKALLEXT4"],
        "Search > Clear Style > Clear 4th Style",
        "«ab» ab",
        Seen,
    ),
    then(
        &["IDM_SEARCH_MARKALLEXT5"],
        "Search > Clear Style > Clear 5th Style",
        "«ab» ab",
        Seen,
    ),
    then(
        &["IDM_SEARCH_MARKALLEXT5"],
        "Search > Clear Style > Clear all Styles",
        "«ab» ab",
        Seen,
    ),
    then(
        &["IDM_SEARCH_MARKALLEXT1"],
        "Search > Copy Styled Text > 1st Style",
        "x «ab» ab",
        Clipboard("ab\nab"),
    ),
    then(
        &["IDM_SEARCH_MARKALLEXT2"],
        "Search > Copy Styled Text > 2nd Style",
        "x «ab» ab",
        Clipboard("ab\nab"),
    ),
    then(
        &["IDM_SEARCH_MARKALLEXT3"],
        "Search > Copy Styled Text > 3rd Style",
        "x «ab» ab",
        Clipboard("ab\nab"),
    ),
    then(
        &["IDM_SEARCH_MARKALLEXT4"],
        "Search > Copy Styled Text > 4th Style",
        "x «ab» ab",
        Clipboard("ab\nab"),
    ),
    then(
        &["IDM_SEARCH_MARKALLEXT5"],
        "Search > Copy Styled Text > 5th Style",
        "x «ab» ab",
        Clipboard("ab\nab"),
    ),
    then(
        &["IDM_SEARCH_MARKALLEXT5"],
        "Search > Copy Styled Text > All Styles",
        "x «ab» ab",
        Clipboard("ab\nab"),
    ),
    then(
        &["IDM_SEARCH_MARKALLEXT1"],
        "Search > Jump Up > 1st Style",
        "ab\ny\n«ab»",
        Text("«ab»\ny\nab"),
    ),
    then(
        &["IDM_SEARCH_MARKALLEXT1"],
        "Search > Jump Down > 1st Style",
        "«ab»\ny\nab",
        Text("ab\ny\n«ab»"),
    ),
    then(
        &["IDM_SEARCH_MARKALLEXT2"],
        "Search > Jump Down > 2nd Style",
        "«ab»\ny\nab",
        Text("ab\ny\n«ab»"),
    ),
    then(
        &["IDM_SEARCH_MARKALLEXT3"],
        "Search > Jump Down > 3rd Style",
        "«ab»\ny\nab",
        Text("ab\ny\n«ab»"),
    ),
    then(
        &["IDM_SEARCH_MARKALLEXT4"],
        "Search > Jump Down > 4th Style",
        "«ab»\ny\nab",
        Text("ab\ny\n«ab»"),
    ),
    then(
        &["IDM_SEARCH_MARKALLEXT5"],
        "Search > Jump Down > 5th Style",
        "«ab»\ny\nab",
        Text("ab\ny\n«ab»"),
    ),
    then(
        &["IDM_SEARCH_MARKALLEXT2"],
        "Search > Jump Up > 2nd Style",
        "ab\ny\n«ab»",
        Text("«ab»\ny\nab"),
    ),
    then(
        &["IDM_SEARCH_MARKALLEXT3"],
        "Search > Jump Up > 3rd Style",
        "ab\ny\n«ab»",
        Text("«ab»\ny\nab"),
    ),
    then(
        &["IDM_SEARCH_MARKALLEXT4"],
        "Search > Jump Up > 4th Style",
        "ab\ny\n«ab»",
        Text("«ab»\ny\nab"),
    ),
    then(
        &["IDM_SEARCH_MARKALLEXT5"],
        "Search > Jump Up > 5th Style",
        "ab\ny\n«ab»",
        Text("«ab»\ny\nab"),
    ),
    then(
        &["IDM_SEARCH_TOGGLE_BOOKMARK", "IDM_EDIT_SELECTALL"],
        "Search > Bookmark > Next Bookmark",
        "a\nb»\nc",
        Text("a\n»b\nc"),
    ),
    then(
        &["IDM_SEARCH_TOGGLE_BOOKMARK", "IDM_EDIT_SELECTALL"],
        "Search > Bookmark > Previous Bookmark",
        "a\nb»\nc",
        Text("a\n»b\nc"),
    ),
    then(
        MARK,
        "Search > Bookmark > Clear All Bookmarks",
        "a\nb»\nc",
        Seen,
    ),
    then(
        MARK,
        "Search > Bookmark > Cut Bookmarked Lines",
        "a\nb»\nc",
        Text("a\nc"),
    ),
    then(
        MARK,
        "Search > Bookmark > Cut Bookmarked Lines",
        "a\nb»\nc",
        Clipboard("b\n"),
    ),
    then(
        MARK,
        "Search > Bookmark > Copy Bookmarked Lines",
        "a\nb»\nc",
        Clipboard("b\n"),
    ),
    then(
        MARK,
        "Search > Bookmark > Paste to (Replace) Bookmarked Lines",
        "a\nb»\nc",
        Text("a\nPASTED\nc"),
    ),
    then(
        MARK,
        "Search > Bookmark > Remove Bookmarked Lines",
        "a\nb»\nc",
        Text("a\nc"),
    ),
    then(
        MARK,
        "Search > Bookmark > Remove Non-Bookmarked Lines",
        "a\nb»\nc",
        Text("b"),
    ),
    // ----- View
    then(
        &["IDM_VIEW_ZOOMIN"],
        "View > Zoom > Restore Default Zoom",
        "a",
        Seen,
    ),
    then(
        &["IDM_VIEW_TAB_COLOUR_1"],
        "View > Tab > Remove Color",
        "a",
        Seen,
    ),
    then(
        // (moving the only document leaves one view, as in Notepad++)
        &["IDM_VIEW_CLONE_TO_ANOTHER_VIEW"],
        "View > Focus on Another View",
        "a",
        Seen,
    ),
    code("View > Fold All", CPP, Seen),
    then(&["IDM_VIEW_FOLDALL"], "View > Unfold All", CPP, Seen),
    code(
        "View > Fold Current Level",
        "int main()\n{\n\ta»();\n}\n",
        Seen,
    ),
    then(
        &["IDM_VIEW_FOLD_CURRENT"],
        "View > Unfold Current Level",
        "int main()\n{»\n\ta();\n}\n",
        Seen,
    ),
    code("View > Fold Level > 1", CPP, Seen),
    code("View > Fold Level > 2", CPP, Seen),
    then(&["IDM_VIEW_FOLD_1"], "View > Unfold Level > 1", CPP, Seen),
    then(&["IDM_VIEW_FOLD_2"], "View > Unfold Level > 2", CPP, Seen),
    // ----- Plugins
    case("Plugins > Converter > HEX -> ASCII", "«4869»", Text("Hi")),
    case(
        "Plugins > MIME Tools > Base64 Encode with padding",
        "«Hello»",
        Text("SGVsbG8="),
    ),
    case(
        "Plugins > MIME Tools > Base64 Decode",
        "«SGVsbG8=»",
        Text("Hello"),
    ),
    case(
        "Plugins > MIME Tools > Base64 Decode strict",
        "«SGVsbG8=»",
        Text("Hello"),
    ),
    case(
        "Plugins > MIME Tools > URL Encode",
        "«a b&c»",
        Text("a%20b&c"),
    ),
    case(
        "Plugins > MIME Tools > URL Decode",
        "«a%20b%26c»",
        Text("a b&c"),
    ),
    case(
        "Plugins > MIME Tools > Quoted-printable Encode",
        "«a=b»",
        Text("a=3Db"),
    ),
    case(
        "Plugins > MIME Tools > Quoted-printable Decode",
        "«a=3Db»",
        Text("a=b"),
    ),
];

/// Entries that rightly change nothing with the sample files, and why.
/// "*" at the end stands for any entry of that menu.
pub const NOTHING_TO_SEE: &[(&str, &str)] = &[
    (
        "Plugins > DSpellCheck > Spell Check Document Automatically",
        "no dictionary here",
    ),
    (
        "Plugins > DSpellCheck > Check Grammar and Style",
        "no mistakes in the sample, and kept in a file of its own",
    ),
    (
        "View > Show Passwords and Keys on This Line",
        "no passwords in the sample",
    ),
    (
        "View > Git > Refresh",
        "nothing changed since the last look",
    ),
    (
        "Run > Tests > Show Coverage in Margin",
        "no tests ran with coverage",
    ),
    (
        "Run > Profiler > Show Slow Lines in Editor",
        "nothing was profiled",
    ),
    ("Encoding > UTF-8", "it is UTF-8 already"),
    ("Encoding > Convert to UTF-8", "it is UTF-8 already"),
    (
        "Language > None (Normal Text)",
        "a text file has no language",
    ),
    (
        "Zed Extensions > Theme > Default (Catppuccin Latte / Catppuccin Frappé)",
        "chosen already",
    ),
    (
        "Zed Extensions > Icon Theme > Material Icon Theme",
        "chosen already",
    ),
    ("View > Word Wrap Column > Window Width", "chosen already"),
    (
        "View > Fold Level > *",
        "no blocks that deep in a text file",
    ),
    (
        "View > Unfold Level > *",
        "no blocks that deep in a text file",
    ),
    ("View > Tab > 2nd Tab", "that tab is in front already"),
    (
        "Window > 2: sample.txt*",
        "that document is in front already",
    ),
    ("Window > Sort By > *", "may be in that order already"),
    (
        "Edit > Line Operations > Split Lines",
        "splits at the window's width, as without an edge",
    ),
    ("Edit > Auto-Completion > *", "needs a function call"),
    ("Search > Next Search Result", "no search results yet"),
    ("Search > Previous Search Result", "no search results yet"),
    ("Search > Jump Up > Find Mark Style", "nothing is marked"),
    ("Search > Jump Down > Find Mark Style", "nothing is marked"),
    (
        "Search > Copy Styled Text > Find Mark Style",
        "nothing is marked",
    ),
    (
        "Plugins > DSpellCheck > Change Current Language > *",
        "the language in use",
    ),
    (
        "Plugins > HEX-Editor > Clear Compare Result",
        "nothing was compared",
    ),
    ("Plugins > Pixel Cats > Off", "off already"),
];
