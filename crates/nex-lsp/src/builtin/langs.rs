//! The languages of the engine.

use super::records as rec;
use super::scan::{lax, string, Esc, Rule, Str, DQ, SQ};
use super::spec::{block, def, Block, Brackets, Kind, Ref, Spec, PLAIN};

const C_COMMENT: Rule = Rule::Block("/*", "*/", false);
const BACKSLASH: Rule = string("\"", Esc::By(b'\\'), 0);

const LABEL: &[Kind] = &[Kind::Label];
const FUNCTION: &[Kind] = &[Kind::Function, Kind::Method];
const MACRO: &[Kind] = &[Kind::Macro];

const fn names(re: &'static str, kinds: &'static [Kind], missing: &'static str) -> Ref {
    Ref {
        re,
        kinds,
        missing,
        strings: false,
        list: false,
    }
}

/// `#If` or `#ifdef` ... `#endif`.
const C_IF: Block = block(
    ("#if", "#endif"),
    r"^[ \t]*#[ \t]*if(def|ndef)?\b",
    r"^[ \t]*#[ \t]*endif\b",
)
.mid(r"^[ \t]*#[ \t]*(else|elif|elseif|elseifdef|elseifndef)\b")
.conditional();

pub static SPECS: &[Spec] = &[
    AUTOIT,
    BATCH,
    VB,
    NSIS,
    INNO,
    TCL,
    INI,
    PROPS,
    REGISTRY,
    RC,
    SAS,
    POSTSCRIPT,
    SPICE,
    CSOUND,
    FREEBASIC,
    PUREBASIC,
    BLITZBASIC,
    KIX,
    AVS,
    ST,
    REBOL,
    ASN1,
    ACTIONSCRIPT,
    HOLLYWOOD,
    ESCRIPT,
    NNCRONTAB,
    PROLOG,
    SMALLTALK,
    TXT2TAGS,
    GUI4CLI,
    BAANC,
    OSCRIPT,
    DIFF,
    IHEX,
    SREC,
    TEHEX,
    ERRORLIST,
    ESCSEQ,
];

macro_rules! data {
    ($name:literal) => {
        include_str!(concat!("data/", $name, ".txt"))
    };
}

const AUTOIT: Spec = Spec {
    name: "autoit",
    title: "AutoIt",
    ignore_case: true,
    word: "$@",
    prefix: "#",
    sigil: "$",
    plain_strings: true,
    rules: &[
        Rule::Lines(
            &["#cs", "#comments-start"],
            &["#ce", "#comments-end"],
        ),
        Rule::Line(";"),
        DQ,
        SQ,
    ],
    continuation: b'_',
    defs: &[
        def(r"^[ \t]*(?:volatile[ \t]+)?func[ \t]+(?P<n>\w+)[ \t]*\((?P<a>[^\n]*)\)", Kind::Function)
            .until(r"^[ \t]*endfunc\b")
            .unique(),
        def(r"^[ \t]*#region[ \t]+(?P<n>[^\s;][^\n;]*[^\s;])", Kind::Section).until(r"^[ \t]*#endregion\b"),
        def(r"^[ \t]*(?:global[ \t]+(?:const|enum)|const)[ \t]+(?:step[ \t]+\S+[ \t]+)?(?P<n>\$\w+)", Kind::Constant)
            .list()
            .global(),
        def(r"^[ \t]*global[ \t]+(?:static[ \t]+)?(?P<n>\$\w+)", Kind::Variable).list().global(),
        def(r"^[ \t]*(?:local|dim|static)[ \t]+(?:(?:const|static|local|enum)[ \t]+)*(?:step[ \t]+\S+[ \t]+)?(?P<n>\$\w+)", Kind::Variable).list(),
        def(r"^[ \t]*for[ \t]+(?P<n>\$\w+)", Kind::Variable).implicit(),
        def(r"^[ \t]*(?P<n>\$\w+)[ \t]*[-+*/&]?=", Kind::Variable).implicit(),
    ],
    blocks: &[
        block(("Func", "EndFunc"), r"^[ \t]*(?:volatile[ \t]+)?func\b", r"^[ \t]*endfunc\b"),
        block(("If", "EndIf"), r"^[ \t]*if\b[^\n]*\bthen[ \t]*$", r"^[ \t]*endif\b").mid(r"^[ \t]*else(if)?\b"),
        block(("While", "WEnd"), r"^[ \t]*while\b", r"^[ \t]*wend\b"),
        block(("Do", "Until"), r"^[ \t]*do\b", r"^[ \t]*until\b"),
        block(("For", "Next"), r"^[ \t]*for\b", r"^[ \t]*next\b"),
        block(("Switch", "EndSwitch"), r"^[ \t]*switch\b", r"^[ \t]*endswitch\b"),
        block(("Select", "EndSelect"), r"^[ \t]*select\b", r"^[ \t]*endselect\b"),
        block(("With", "EndWith"), r"^[ \t]*with\b", r"^[ \t]*endwith\b"),
        block(("#Region", "#EndRegion"), r"^[ \t]*#region\b", r"^[ \t]*#endregion\b"),
    ],
    // names of the user's own functions start with _ by convention
    refs: &[
        names(r"\b(?P<r>_\w+)[ \t]*\(", FUNCTION, "No function is called \"{}\""),
        Ref { strings: true, ..names(r#"\b(?:hotkeyset|adlibregister|adlibunregister|oncallback\w*|guictrlsetonevent|guisetonevent|guiregistermsg|onautoitexitregister|dllcallbackregister)[ \t]*\((?:[^"'\n)]*,)?[^"'\n]*?["'](?P<r>\w+)["'][^"'\n]*\)?[ \t]*$"#, FUNCTION, "") },
    ],
    brackets: Brackets::Line("()[]"),
    include: r#"^[ \t]*#include[ \t]*(?:<(?P<s>[^>\n]+)>|["'](?P<f>[^"'\n]+)["'])"#,
    data: data!("autoit"),
    ..PLAIN
};

const BATCH: Spec = Spec {
    name: "batch",
    title: "Batch",
    ignore_case: true,
    word: "-.#",
    prefix: "@",
    sigil: "%!",
    sigil_only: true,
    rules: &[
        Rule::Word("rem", "&(@|"),
        Rule::LineAt("::", "&("),
        lax("\"", Esc::None, false),
    ],
    continuation: b'^',
    defs: &[
        def(r"^[ \t]*:(?P<n>[^\s:%!&|<>(),;=+]+)", Kind::Label)
            .to_next()
            .global()
            .unique(),
        def(
            r#"(?:^|[&(|@ \t])set[ \t]+(?:/p[ \t]+)?"?(?P<n>[^\s="%!&|/()][^="%!&|()\n]*?)="#,
            Kind::Variable,
        )
        .implicit()
        .strings(),
        def(
            r#"(?:^|[&(|@ \t])set[ \t]+/a[ \t]+"?(?P<n>\w+)[ \t]*[-+*/&|^]?="#,
            Kind::Variable,
        )
        .implicit()
        .strings(),
    ],
    refs: &[
        names(
            r"\bgoto[ \t]*:(?P<r>[^\s:%!&|<>(),;=+]+)",
            LABEL,
            "No label is called \"{}\"",
        ),
        names(
            r"\bgoto[ \t]+(?P<r>[^\s:%!&|<>(),;=+]+)",
            LABEL,
            "No label is called \"{}\"",
        ),
        names(
            r"\bcall[ \t]+:(?P<r>[^\s:%!&|<>(),;=+]+)",
            LABEL,
            "No label is called \"{}\"",
        ),
        names(r"\bdefined[ \t]+(?P<r>[^\s%!()]+)", &[Kind::Variable], ""),
    ],
    include: r#"(?:^|[&(|@ \t])call[ \t]+(?:"(?P<f>[^"\n]+\.(?:bat|cmd))"|(?P<s>[^\s":]+\.(?:bat|cmd)))"#,
    data: data!("batch"),
    check: Some(rec::batch),
    hover: Some(rec::batch_hover),
    ..PLAIN
};

macro_rules! vb {
    ($rest:literal) => {
        concat!(
            r"^[ \t]*(?:<[^>\n]*>[ \t]*)?(?:(?:public|private|friend|protected|shared|static|default|overrides|overridable|notoverridable|overloads|shadows|readonly|writeonly|partial|async|iterator|mustinherit|notinheritable|widening|narrowing|global|withevents)[ \t]+)*",
            $rest
        )
    };
}

const VB: Spec = Spec {
    name: "vb",
    title: "Visual Basic",
    ignore_case: true,
    prefix: "#",
    rules: &[Rule::Line("'"), Rule::Word("rem", ":"), DQ],
    separator: b':',
    continuation: b'_',
    defs: &[
        def(vb!(r"(?:sub|function|operator)[ \t]+(?P<n>\w+)(?:\([ \t]*of[^)\n]*\))?[ \t]*(?:\((?P<a>[^\n]*?)\))?[ \t]*(?:as\b[^\n]*|handles\b[^\n]*|implements\b[^\n]*)?$"), Kind::Function)
            .until(r"^[ \t]*end[ \t]+(?:sub|function|operator)\b"),
        def(vb!(r"property[ \t]+(?:get|let|set)[ \t]+(?P<n>\w+)[ \t]*(?:\((?P<a>[^\n]*?)\))?"), Kind::Method)
            .until(r"^[ \t]*end[ \t]+property\b"),
        def(vb!(r"(?:(?:mustoverride|declare(?:[ \t]+ptrsafe)?(?:[ \t]+(?:ansi|unicode|auto))?|delegate)[ \t]+)(?:sub|function)[ \t]+(?P<n>\w+)"), Kind::Function),
        def(vb!(r"property[ \t]+(?P<n>\w+)"), Kind::Property).global(),
        def(vb!(r"class[ \t]+(?P<n>\w+)"), Kind::Class).until(r"^[ \t]*end[ \t]+class\b"),
        def(vb!(r"module[ \t]+(?P<n>\w+)"), Kind::Class).until(r"^[ \t]*end[ \t]+module\b"),
        def(vb!(r"namespace[ \t]+(?P<n>[\w.]+)"), Kind::Section).until(r"^[ \t]*end[ \t]+namespace\b"),
        def(vb!(r"(?:structure|type)[ \t]+(?P<n>\w+)[ \t]*$"), Kind::Struct).until(r"^[ \t]*end[ \t]+(?:structure|type)\b"),
        def(vb!(r"interface[ \t]+(?P<n>\w+)"), Kind::Interface).until(r"^[ \t]*end[ \t]+interface\b"),
        def(vb!(r"enum[ \t]+(?P<n>\w+)"), Kind::Enum).until(r"^[ \t]*end[ \t]+enum\b"),
        def(vb!(r"event[ \t]+(?P<n>\w+)"), Kind::Event),
        def(vb!(r"const[ \t]+(?P<n>\w+)"), Kind::Constant).list(),
        def(vb!(r"(?:dim|redim(?:[ \t]+preserve)?)[ \t]+(?:withevents[ \t]+)?(?P<n>\w+)"), Kind::Variable).list(),
        def(r"^[ \t]*(?:public|private|friend|protected|global|static)[ \t]+(?:(?:shared|readonly|withevents|shadows)[ \t]+)*(?P<n>\w+)(?:\([^)\n]*\))?(?:[ \t]*,[^\n]*|[ \t]*=[^\n]*|[ \t]+as\b[^\n]*)?$", Kind::Variable).list(),
        def(r"^[ \t]*for[ \t]+(?:each[ \t]+)?(?P<n>\w+)", Kind::Variable).implicit(),
        def(r"^[ \t]*(?:set[ \t]+)?(?P<n>\w+)[ \t]*=", Kind::Variable).implicit(),
    ],
    blocks: &[
        block(("Sub", "End Sub"), VB_SUB, r"^[ \t]*end[ \t]+sub\b").unless(VB_NO_BODY).not_in("Interface"),
        block(("Function", "End Function"), VB_FUNCTION, r"^[ \t]*end[ \t]+function\b").unless(VB_NO_BODY).not_in("Interface"),
        block(("Class", "End Class"), vb!(r"class[ \t]+\w"), r"^[ \t]*end[ \t]+class\b"),
        block(("Module", "End Module"), vb!(r"module[ \t]+\w"), r"^[ \t]*end[ \t]+module\b"),
        block(("Interface", "End Interface"), vb!(r"interface[ \t]+\w"), r"^[ \t]*end[ \t]+interface\b"),
        block(("If", "End If"), r"^[ \t]*(?:\d+[ \t]+)?if\b[^\n]*\bthen[ \t]*$", r"^[ \t]*end[ \t]*if\b").mid(r"^[ \t]*else[ \t]*(if\b[^\n]*)?$"),
        block(("Select Case", "End Select"), r"^[ \t]*select[ \t]+\w", r"^[ \t]*end[ \t]+select\b"),
        block(("With", "End With"), r"^[ \t]*with\b", r"^[ \t]*end[ \t]+with\b"),
        block(("Do", "Loop"), r"^[ \t]*do\b", r"^[ \t]*loop\b"),
        block(("While", "End While"), r"^[ \t]*while\b", r"^[ \t]*(?:wend|end[ \t]+while)\b"),
        block(("Try", "End Try"), r"^[ \t]*try[ \t]*$", r"^[ \t]*end[ \t]+try\b"),
        C_IF_VB,
    ],
    refs: &[names(r"\b(?:goto|gosub|resume)[ \t]+(?P<r>[A-Za-z]\w*)[ \t]*$", LABEL, "")],
    brackets: Brackets::All("()"),
    data: data!("vb"),
    ..PLAIN
};

const VB_NO_BODY: &str = r"\b(?:mustoverride|declare|delegate|exit|end)\b";
// also the lambdas of VB.NET that go on in the next lines
const VB_SUB: &str = r"^(?:[ \t]*(?:<[^>\n]*>[ \t]*)?(?:(?:public|private|friend|protected|shared|static|default|overrides|overridable|notoverridable|overloads|shadows|partial|async)[ \t]+)*sub[ \t]+\w|[^\n]*[=(,{ \t]sub[ \t]*\([^()\n]*(?:\([^()\n]*\)[^()\n]*)*\)[ \t]*$)";
const VB_FUNCTION: &str = r"^(?:[ \t]*(?:<[^>\n]*>[ \t]*)?(?:(?:public|private|friend|protected|shared|static|default|overrides|overridable|notoverridable|overloads|shadows|partial|async|iterator)[ \t]+)*function[ \t]+\w|[^\n]*[=(,{ \t]function[ \t]*\([^()\n]*(?:\([^()\n]*\)[^()\n]*)*\)[ \t]*(?:as[ \t]+[\w.]+(?:\([^)\n]*\))?[ \t]*)?$)";
const C_IF_VB: Block = block(
    ("#If", "#End If"),
    r"^[ \t]*#if\b",
    r"^[ \t]*#end[ \t]*if\b",
)
.mid(r"^[ \t]*#else")
.conditional();

const NSIS: Spec = Spec {
    name: "nsis",
    title: "NSIS",
    ignore_case: true,
    word: ".",
    prefix: "!${",
    sigil: "$",
    sigil_only: true,
    rules: &[
        C_COMMENT,
        Rule::Line(";"),
        Rule::LineAt("#", ""),
        string("\"", Esc::By(b'$'), b'\\'),
        lax("'", Esc::By(b'$'), false),
        lax("`", Esc::By(b'$'), false),
    ],
    continuation: b'\\',
    defs: &[
        def(r"^[ \t]*function[ \t]+(?P<n>[\w.$\{\}-]+)", Kind::Function).until(r"^[ \t]*functionend\b").unique(),
        def(r#"^[ \t]*section[ \t]+(?:/o[ \t]+)?["'`]?(?P<n>[^\s"'`/][^"'`\n]*?)["'`]?(?:[ \t]+\w+)?[ \t]*$"#, Kind::Section)
            .until(r"^[ \t]*sectionend\b")
            .strings(),
        def(r#"^[ \t]*sectiongroup[ \t]+(?:/e[ \t]+)?["'`]?(?P<n>[^\s"'`/][^"'`\n]*?)["'`]?(?:[ \t]+\w+)?[ \t]*$"#, Kind::Section)
            .until(r"^[ \t]*sectiongroupend\b")
            .strings(),
        def(r#"^[ \t]*section[ \t]+(?:/o[ \t]+)?["'`][^"'`\n]*["'`][ \t]+(?P<n>\w+)"#, Kind::Constant).strings().global(),
        def(r"^[ \t]*!macro[ \t]+(?P<n>[^\s]+)(?:[ \t]+(?P<a>[^\n]*?))?[ \t]*$", Kind::Macro).until(r"^[ \t]*!macroend\b"),
        def(r"^[ \t]*!define[ \t]+(?:/\w+[ \t]+)*(?P<n>[^\s/][^\s]*)", Kind::Constant).global(),
        def(r"^[ \t]*!searchparse\b[^\n]*[ \t](?P<n>\w+)[ \t]*$", Kind::Constant).global(),
        def(r"^[ \t]*var[ \t]+(?:/global[ \t]+)?(?P<n>[\w.]+)", Kind::Variable).global(),
        def(r"^[ \t]*(?:langstring|licenselangstring)[ \t]+(?P<n>\w+)", Kind::Constant).global(),
        def(r"^[ \t]*(?P<n>[A-Za-z_.][\w.]*):(?:[ \t]|$)", Kind::Label),
    ],
    blocks: &[
        block(("!macro", "!macroend"), r"^[ \t]*!macro\b", r"^[ \t]*!macroend\b").opaque(),
        block(("Function", "FunctionEnd"), r"^[ \t]*function\b", r"^[ \t]*functionend\b"),
        block(("Section", "SectionEnd"), r"^[ \t]*section(?:[ \t]|$)", r"^[ \t]*sectionend\b"),
        block(("SectionGroup", "SectionGroupEnd"), r"^[ \t]*sectiongroup(?:[ \t]|$)", r"^[ \t]*sectiongroupend\b"),
        block(("PageEx", "PageExEnd"), r"^[ \t]*pageex\b", r"^[ \t]*pageexend\b"),
        block(("${If}", "${EndIf}"), r"^[ \t]*\$\{(?:if|ifnot|unless)\}", r"^[ \t]*\$\{(?:endif|endunless)\}")
            .mid(r"^[ \t]*\$\{(?:else|elseif|elseifnot|elseunless)\}"),
        block(("${Do}", "${Loop}"), r"^[ \t]*\$\{do(?:while|until)?\}", r"^[ \t]*\$\{loop(?:while|until)?\}"),
        block(("${While}", "${EndWhile}"), r"^[ \t]*\$\{while\}", r"^[ \t]*\$\{endwhile\}"),
        block(("${For}", "${Next}"), r"^[ \t]*\$\{for(?:each)?\}", r"^[ \t]*\$\{next\}"),
        block(("${Select}", "${EndSelect}"), r"^[ \t]*\$\{select\}", r"^[ \t]*\$\{endselect\}"),
        block(("${Switch}", "${EndSwitch}"), r"^[ \t]*\$\{switch\}", r"^[ \t]*\$\{endswitch\}"),
        block(("!if", "!endif"), r"^[ \t]*!if(?:def|ndef|macrodef|macrondef)?\b", r"^[ \t]*!endif\b")
            .mid(r"^[ \t]*!else\b")
            .conditional(),
    ],
    refs: &[
        names(r"^[ \t]*goto[ \t]+(?P<r>[A-Za-z_.][\w.]*)[ \t]*$", LABEL, "No label is called \"{}\""),
        names(r"^[ \t]*(?:call|getfunctionaddress[ \t]+\S+)[ \t]+(?P<r>[A-Za-z_.][\w.]*)[ \t]*$", FUNCTION, "No function is called \"{}\""),
        names(r"^[ \t]*!insertmacro[ \t]+(?P<r>[A-Za-z_][\w.]*)(?:[ \t]|$)", MACRO, "No macro is called \"{}\""),
        Ref { strings: true, ..names(r"\$[\{(](?P<r>[\w.]+)[)}]", &[Kind::Constant, Kind::Macro], "") },
        names(r"^[ \t]*!(?:undef|ifdef|ifndef)[ \t]+(?P<r>[\w.]+)", &[Kind::Constant], ""),
        names(r"^[ \t]*(?:page|pagecallbacks|!define[ \t]+mui_page_custom\w*)\b[^\n]*?[ \t](?P<r>[A-Za-z_.][\w.]*)[ \t]*$", FUNCTION, ""),
        names(r"^[ \t]*(?:messagebox|iferrors|iffileexists|strcmp|strcmps|intcmp|intcmpu|ifsilent|ifabort|ifrebootflag|iswindow)\b[^\n]*?[ \t](?P<r>[A-Za-z_][\w.]*)[ \t]*$", LABEL, ""),
    ],
    include: r#"^[ \t]*!include[ \t]+(?:/\w+(?:=\S+)?[ \t]+)*(?:"(?P<f>[^"\n]+)"|'(?P<s>[^'\n]+)'|(?P<x>[^\s"']+))"#,
    data: data!("nsis"),
    ..PLAIN
};

const INNO_CODE: &[Rule] = &[
    Rule::Line("//"),
    Rule::Block("(*", "*)", false),
    Rule::Block("{", "}", false),
    SQ,
    DQ,
];

const INNO: Spec = Spec {
    name: "inno",
    title: "Inno Setup",
    ignore_case: true,
    prefix: "#",
    rules: &[
        Rule::LineAt(";", ""),
        Rule::LineAt("//", ""),
        lax("\"", Esc::Doubled, false),
    ],
    section_rules: Some(("code", INNO_CODE)),
    sections: true,
    defs: &[
        def(
            r"^[ \t]*(?:function|procedure)[ \t]+(?P<n>\w+)[ \t]*(?:\((?P<a>[^)]*)\))?[^\n;]*;",
            Kind::Function,
        )
        .until(r"^end;"),
        def(
            r"^[ \t]*#define[ \t]+(?:public[ \t]+|protected[ \t]+|private[ \t]+)?(?P<n>\w+)",
            Kind::Constant,
        )
        .global(),
        def(
            r#"^[ \t]*name:[ \t]*"?(?P<n>[\w\\]+)"?[^\n]*\bdescription:"#,
            Kind::Label,
        )
        .strings()
        .global(),
        def(
            r#"^[ \t]*name:[ \t]*"?(?P<n>\w+)"?[^\n]*\bmessagesfile:"#,
            Kind::Label,
        )
        .strings()
        .global(),
        def(
            r"^[ \t]*(?P<n>\w+)(?:[ \t]*,[ \t]*\w+)*[ \t]*:[ \t]*\w+[^\n;]*;[ \t]*$",
            Kind::Variable,
        )
        .within(
            r"^[ \t]*var[ \t]*$",
            r"^[ \t]*(?:begin|function|procedure|const|type)\b|^\[",
        ),
    ],
    blocks: &[
        block(
            ("begin", "end"),
            r"\b(?:begin|case|try|record)\b",
            r"\bend\b",
        ),
        block(
            ("#if", "#endif"),
            r"^[ \t]*#if(?:def|ndef|exist|nexist)?\b",
            r"^[ \t]*#endif\b",
        )
        .mid(r"^[ \t]*#(?:else|elif)\b")
        .conditional(),
    ],
    blocks_in: "code",
    refs: &[
        Ref {
            strings: true,
            list: true,
            ..names(r"\btasks:[ \t]*(?P<r>[\w\\]+(?: [\w\\]+)*)", LABEL, "")
        },
        Ref {
            strings: true,
            list: true,
            ..names(r"\bcomponents:[ \t]*(?P<r>[\w\\]+(?: [\w\\]+)*)", LABEL, "")
        },
        Ref {
            strings: true,
            ..names(
                r"\b(?:check|beforeinstall|afterinstall):[ \t]*(?P<r>\w+)",
                FUNCTION,
                "",
            )
        },
        Ref {
            strings: true,
            ..names(r"\{#(?P<r>\w+)\}", &[Kind::Constant], "")
        },
        Ref {
            strings: true,
            ..names(
                r"\{code:(?P<r>\w+)",
                FUNCTION,
                "No function is called \"{}\"",
            )
        },
    ],
    include: r#"^[ \t]*#include[ \t]+(?:"(?P<f>[^"\n]+)"|<(?P<s>[^>\n]+)>)"#,
    data: data!("inno"),
    check: Some(rec::inno),
    ..PLAIN
};

const TCL: Spec = Spec {
    name: "tcl",
    title: "Tcl",
    word: ":",
    sigil: "$",
    rules: &[
        Rule::LineAt("#", ";{"),
        lax("\"", Esc::By(b'\\'), true),
    ],
    separator: b';',
    continuation: b'\\',
    defs: &[
        def(r"^[ \t]*(?:(?:public|private|protected)[ \t]+)?proc[ \t]+(?P<n>[^\s{}]+)[ \t]+(?:\{(?P<a>[^\n]*?)\}|\w+)[ \t]*\{", Kind::Function).brace(),
        def(r"^[ \t]*(?:(?:public|private|protected)[ \t]+)?method[ \t]+(?P<n>[^\s{}]+)[ \t]+\{(?P<a>[^\n]*?)\}", Kind::Method).brace(),
        def(r"^[ \t]*namespace[ \t]+eval[ \t]+(?P<n>[\w:]+)", Kind::Section).brace(),
        def(r"^[ \t]*(?:oo::class[ \t]+create|class|itcl::class)[ \t]+(?P<n>[\w:]+)", Kind::Class).brace(),
        def(r"^[ \t]*variable[ \t]+(?P<n>\w+)", Kind::Variable),
        def(r"(?:^|\[|\{)[ \t]*(?:set|lappend|append|incr)[ \t]+(?P<n>[\w:]+)", Kind::Variable).implicit(),
        def(r"\bforeach[ \t]+(?P<n>\w+)", Kind::Variable).implicit(),
    ],
    refs: &[
        names(r"\b(?:set|lappend|append|incr|global|unset|upvar|variable)[ \t]+(?P<r>[\w:]+)", &[Kind::Variable], ""),
    ],
    assign_local: true,
    include: r#"^[ \t]*source[ \t]+(?:"(?P<f>[^"$\[\n]+)"|(?P<s>[^\s"$\[\{]+))"#,
    data: data!("tcl"),
    check: Some(rec::tcl),
    ..PLAIN
};

const INI: Spec = Spec {
    name: "ini",
    title: "INI",
    ignore_case: true,
    word: ".-",
    rules: &[Rule::LineAt(";", ""), Rule::LineAt("#", "")],
    sections: true,
    defs: &[def(r"^[ \t]*(?P<n>[^\s=;#\[][^=\n]*?)[ \t]*=", Kind::Property).global()],
    data: data!("ini"),
    check: Some(rec::ini),
    ..PLAIN
};

const PROPS: Spec = Spec {
    name: "props",
    title: "Properties",
    ignore_case: true,
    word: ".-",
    rules: &[
        Rule::LineAt("#", ""),
        Rule::LineAt("!", ""),
        Rule::LineAt(";", ""),
    ],
    continuation: b'\\',
    sections: true,
    defs: &[def(
        r"^[ \t]*(?P<n>[^\s=:;#!\[][^=:\n]*?)[ \t]*[=:]",
        Kind::Property,
    )
    .global()],
    data: data!("props"),
    check: Some(rec::props),
    ..PLAIN
};

const REGISTRY: Spec = Spec {
    name: "registry",
    title: "Registry",
    ignore_case: true,
    rules: &[Rule::LineAt(";", "")],
    continuation: b'\\',
    defs: &[
        def(r"^[ \t]*\[-?(?P<n>[^\n]+)\][ \t]*$", Kind::Section).to_next(),
        def(
            r#"^[ \t]*"(?P<n>(?:[^"\\\n]|\\.)+)"[ \t]*="#,
            Kind::Property,
        )
        .global(),
    ],
    data: data!("registry"),
    check: Some(rec::registry),
    hover: Some(rec::registry_hover),
    ..PLAIN
};

const RC: Spec = Spec {
    name: "rc",
    title: "RC",
    prefix: "#",
    rules: &[
        C_COMMENT,
        Rule::Line("//"),
        lax("\"", Esc::Doubled, false),
    ],
    continuation: b'\\',
    defs: &[
        def(r"^[ \t]*(?P<n>\w+)[ \t]+(?:DIALOG|DIALOGEX|MENU|MENUEX|ACCELERATORS|VERSIONINFO|TOOLBAR|DLGINIT)\b", Kind::Struct)
            .until(r"^[ \t]*(?:END|\})"),
        def(r"^[ \t]*(?P<n>\w+)[ \t]+(?:ICON|BITMAP|CURSOR|FONT|RCDATA|HTML|MANIFEST|RT_MANIFEST|MESSAGETABLE|PNG)\b", Kind::File),
        def(r"^[ \t]*(?P<n>STRINGTABLE)\b", Kind::Section).until(r"^[ \t]*(?:END|\})"),
        def(r"^[ \t]*#[ \t]*define[ \t]+(?P<n>\w+)", Kind::Constant),
    ],
    blocks: &[
        block(("BEGIN", "END"), r"\bBEGIN\b", r"\bEND\b"),
        C_IF,
    ],
    include: r#"^[ \t]*#[ \t]*include[ \t]+(?:"(?P<f>[^"\n]+)"|<(?P<s>[^>\n]+)>)"#,
    data: data!("rc"),
    ..PLAIN
};

const SAS: Spec = Spec {
    name: "sas",
    title: "SAS",
    ignore_case: true,
    prefix: "%",
    sigil: "&",
    rules: &[
        C_COMMENT,
        Rule::Statement("%*"),
        Rule::Statement("*"),
        Rule::Datalines(&["datalines4", "cards4", "datalines", "cards", "lines"]),
        lax("'", Esc::Doubled, true),
        lax("\"", Esc::Doubled, true),
    ],
    separator: b';',
    free_form: true,
    defs: &[
        def(
            r"^\s*%macro\s+(?P<n>\w+)\s*(?:\((?P<a>[^)]*)\))?",
            Kind::Function,
        )
        .until(r"^\s*%mend\b")
        .unique(),
        def(r"^\s*data\s+(?P<n>[\w.]+)", Kind::Struct).to_next(),
        def(r"^\s*proc\s+(?P<n>\w+)", Kind::Section).to_next(),
        def(r"^\s*(?:%local|%global)\s+(?P<n>\w+)", Kind::Variable),
        def(r"^\s*%let\s+(?P<n>\w+)\s*=", Kind::Variable).implicit(),
        def(r"%do\s+(?P<n>\w+)\s*=", Kind::Variable).implicit(),
        def(r"^\s*libname\s+(?P<n>\w+)", Kind::Constant).global(),
    ],
    blocks: &[
        block(("%macro", "%mend"), r"^\s*%macro\b", r"^\s*%mend\b"),
        block(("%do", "%end"), r"%do\b", r"^\s*%end\b"),
        block(
            ("do", "end"),
            r"(?:^|\bthen\s|\belse\s|\botherwise\s|\))\s*do\b",
            r"^\s*end\s*$",
        ),
    ],
    include: r#"^\s*%inc(?:lude)?\s+["'](?P<f>[^"'&\n]+)["']"#,
    data: data!("sas"),
    ..PLAIN
};

const POSTSCRIPT: Spec = Spec {
    name: "postscript",
    title: "PostScript",
    word: ".-*$?!@",
    prefix: "=",
    sigil: "/",
    plain_strings: true,
    rules: &[Rule::Nested(b'(', b')', b'\\'), Rule::Line("%")],
    defs: &[
        def(r"/(?P<n>[\w.$*?!@-]+)[ \t\r\n]*\{", Kind::Function)
            .brace()
            .global(),
        def(
            r"/(?P<n>[\w.$*?!@-]+)[ \t]+[^\s{/][^\n{}]*?\b(?:def|bdef|store)\b",
            Kind::Constant,
        )
        .global(),
    ],
    brackets: Brackets::All("{}"),
    data: data!("postscript"),
    ..PLAIN
};

const SPICE: Spec = Spec {
    name: "spice",
    title: "Spice",
    ignore_case: true,
    word: "-",
    prefix: ".",
    rules: &[
        Rule::LineAt("*", ""),
        Rule::Line(";"),
        lax("\"", Esc::None, false),
    ],
    defs: &[
        def(
            r"^[ \t]*\.subckt[ \t]+(?P<n>\S+)[ \t]*(?P<a>[^\n]*)",
            Kind::Function,
        )
        .until(r"^[ \t]*\.ends\b")
        .unique(),
        def(r"^[ \t]*\.model[ \t]+(?P<n>\S+)", Kind::Struct).global(),
        def(r"^[ \t]*\.param[ \t]+(?P<n>\w+)[ \t]*=", Kind::Constant).global(),
    ],
    blocks: &[
        block(
            (".subckt", ".ends"),
            r"^[ \t]*\.subckt\b",
            r"^[ \t]*\.ends\b",
        ),
        block(
            (".control", ".endc"),
            r"^[ \t]*\.control\b",
            r"^[ \t]*\.endc\b",
        ),
    ],
    include: r#"^[ \t]*\.inc(?:lude)?[ \t]+(?:["'](?P<f>[^"'\n]+)["']|(?P<x>[^\s"']+))"#,
    data: data!("spice"),
    hover: Some(rec::spice_hover),
    ..PLAIN
};

const CSOUND: Spec = Spec {
    name: "csound",
    title: "Csound",
    prefix: "#<",
    rules: &[
        C_COMMENT,
        Rule::Line(";"),
        Rule::Line("//"),
        Rule::Str(Str { open: "{{", close: "}}", esc: Esc::None, multi: true, cont: 0, check: false }),
        lax("\"", Esc::By(b'\\'), false),
    ],
    continuation: b'\\',
    defs: &[
        def(r"^[ \t]*instr[ \t]+(?P<n>\w+)", Kind::Function).until(r"^[ \t]*endin\b"),
        def(r"^[ \t]*opcode[ \t]+(?P<n>\w+)[ \t]*(?:,[ \t]*(?P<a>[^\n]*))?", Kind::Function).until(r"^[ \t]*endop\b"),
        def(r"^[ \t]*#define[ \t]+(?P<n>\w+)", Kind::Constant).global(),
        def(r"^[ \t]*(?P<n>g[aikSf]\w+)(?:\[\])*(?:[ \t]*,[^\n=]*)?[ \t]+(?:\w|=|\()", Kind::Variable).implicit().global(),
        def(r"^[ \t]*(?P<n>[aikSfpw]\w+)(?:\[\])*(?:[ \t]*,[^\n=]*)?[ \t]*(?:=|[ \t][A-Za-z]\w*[ \t])", Kind::Variable).implicit(),
        def(r"^[ \t]*(?P<n>[A-Za-z_]\w*):(?:[ \t]|$)", Kind::Label),
        def(r"^[ \t]*<(?P<n>Cs\w+)>", Kind::Section).to_next(),
    ],
    blocks: &[
        block(("instr", "endin"), r"^[ \t]*instr\b", r"^[ \t]*endin\b"),
        block(("opcode", "endop"), r"^[ \t]*opcode\b", r"^[ \t]*endop\b"),
    ],
    refs: &[
        names(r"\b(?:goto|igoto|kgoto|rireturn|reinit|timout[^\n]*,)[ \t]+(?P<r>[A-Za-z_]\w*)[ \t]*$", LABEL, "No label is called \"{}\""),
    ],
    include: r#"^[ \t]*#include[ \t]+"(?P<f>[^"\n]+)""#,
    data: data!("csound"),
    ..PLAIN
};

const FREEBASIC: Spec = Spec {
    name: "freebasic",
    title: "FreeBASIC",
    ignore_case: true,
    prefix: "#",
    rules: &[
        Rule::Block("/'", "'/", true),
        Rule::Line("'"),
        Rule::Word("rem", ":"),
        DQ,
    ],
    separator: b':',
    continuation: b'_',
    defs: &[
        def(r"^[ \t]*(?:(?:private|public|static)[ \t]+)*(?:sub|function|operator|property|constructor|destructor)[ \t]+(?P<n>[\w.]+)[^(\n]*(?:\((?P<a>[^\n]*?)\))?[ \t]*(?:static\b|as\b[^\n]*|export\b|const\b[^\n]*)?[ \t]*$", Kind::Function)
            .until(r"^[ \t]*end[ \t]+(?:sub|function|operator|property|constructor|destructor)\b"),
        def(r"^[ \t]*type[ \t]+(?P<n>\w+)", Kind::Struct).until(r"^[ \t]*end[ \t]+type\b"),
        def(r"^[ \t]*enum[ \t]+(?P<n>\w+)", Kind::Enum).until(r"^[ \t]*end[ \t]+enum\b"),
        def(r"^[ \t]*namespace[ \t]+(?P<n>[\w.]+)", Kind::Section).until(r"^[ \t]*end[ \t]+namespace\b"),
        def(r"^[ \t]*#macro[ \t]+(?P<n>\w+)[ \t]*(?:\((?P<a>[^)\n]*)\))?", Kind::Macro).until(r"^[ \t]*#endmacro\b"),
        def(r"^[ \t]*#define[ \t]+(?P<n>\w+)", Kind::Constant).global(),
        def(r"^[ \t]*const[ \t]+(?:as[ \t]+[\w.]+(?:[ \t]+ptr)*[ \t]+)?(?P<n>\w+)[ \t]*(?:as\b[^\n]*)?=", Kind::Constant).list(),
        def(r"^[ \t]*(?:dim|redim|common|extern|static)[ \t]+(?:shared[ \t]+|preserve[ \t]+|byref[ \t]+)*(?:as[ \t]+(?:const[ \t]+)?(?:unsigned[ \t]+)?[\w.]+(?:[ \t]*\*[ \t]*\d+)?(?:[ \t]+(?:ptr|pointer))*[ \t]+)?(?P<n>\w+)", Kind::Variable).list(),
        def(r"^[ \t]*var[ \t]+(?:shared[ \t]+)?(?P<n>\w+)", Kind::Variable).list(),
        def(r"^[ \t]*for[ \t]+(?P<n>\w+)[ \t]+as\b", Kind::Variable).implicit(),
    ],
    blocks: &[
        block(("#macro", "#endmacro"), r"^[ \t]*#macro\b", r"^[ \t]*#endmacro\b").opaque(),
        block(("Sub", "End Sub"), r"^[ \t]*(?:(?:private|public|static)[ \t]+)*sub[ \t]+\w", r"^[ \t]*end[ \t]+sub\b"),
        block(("Function", "End Function"), r"^[ \t]*(?:(?:private|public|static)[ \t]+)*function[ \t]+\w", r"^[ \t]*end[ \t]+function\b"),
        block(("If", "End If"), r"^[ \t]*if\b[^\n]*\bthen[ \t]*$", r"^[ \t]*end[ \t]*if\b").mid(r"^[ \t]*else[ \t]*(if\b[^\n]*)?$"),
        block(("Select Case", "End Select"), r"^[ \t]*select[ \t]+case\b", r"^[ \t]*end[ \t]+select\b"),
        block(("While", "Wend"), r"^[ \t]*while\b", r"^[ \t]*wend\b"),
        block(("Do", "Loop"), r"^[ \t]*do\b", r"^[ \t]*loop\b"),
        block(("With", "End With"), r"^[ \t]*with\b", r"^[ \t]*end[ \t]+with\b"),
        C_IF,
    ],
    refs: &[names(r"\b(?:goto|gosub)[ \t]+(?P<r>[A-Za-z_]\w*)[ \t]*$", LABEL, "")],
    brackets: Brackets::Line("()"),
    include: r#"^[ \t]*#include(?:[ \t]+once)?[ \t]*"(?P<f>[^"\n]+)""#,
    data: data!("freebasic"),
    ..PLAIN
};

const PUREBASIC: Spec = Spec {
    name: "purebasic",
    title: "PureBasic",
    ignore_case: true,
    word: "#$",
    sigil: "@?",
    plain_strings: true,
    rules: &[
        Rule::Line(";"),
        Rule::Str(Str { open: "~\"", close: "\"", esc: Esc::By(b'\\'), multi: false, cont: 0, check: true }),
        string("\"", Esc::None, 0),
        lax("'", Esc::None, false),
    ],
    separator: b':',
    defs: &[
        def(r"^[ \t]*(?:runtime[ \t]+)?procedure(?:c|dll|cdll)?(?:\.\w+)?[ \t]+(?P<n>\w+)[ \t]*\((?P<a>[^\n]*)\)", Kind::Function)
            .until(r"^[ \t]*endprocedure\b"),
        def(r"^[ \t]*macro[ \t]+(?P<n>\w+)[ \t]*(?:\((?P<a>[^)\n]*)\))?", Kind::Macro).until(r"^[ \t]*endmacro\b"),
        def(r"^[ \t]*structure[ \t]+(?P<n>\w+)", Kind::Struct).until(r"^[ \t]*endstructure\b"),
        def(r"^[ \t]*interface[ \t]+(?P<n>\w+)", Kind::Interface).until(r"^[ \t]*endinterface\b"),
        def(r"^[ \t]*(?:declare)?module[ \t]+(?P<n>\w+)", Kind::Section).until(r"^[ \t]*end(?:declare)?module\b"),
        def(r"^[ \t]*(?P<n>#\w+\$?)[ \t]*=", Kind::Constant).global(),
        def(r"^[ \t]*(?P<n>#\w+)[ \t]*$", Kind::Constant)
            .within(r"^[ \t]*enumeration(?:binary)?\b[^\n]*$", r"^[ \t]*endenumeration\b")
            .global(),
        def(r"^[ \t]*(?:global|define|protected|static|shared|threaded)(?:\.\w+)?[ \t]+(?:(?:new)?(?:dim|list|map)[ \t]+)?(?P<n>\*?\w+\$?)", Kind::Variable).list(),
        def(r"^[ \t]*(?:dim|newlist|newmap)[ \t]+(?P<n>\w+)", Kind::Variable),
        def(r"^[ \t]*(?P<n>[A-Za-z_]\w*\$?)(?:\.\w+)?[ \t]*=", Kind::Variable).implicit(),
        def(r"^[ \t]*(?P<n>[A-Za-z_]\w*):[ \t]*$", Kind::Label),
    ],
    blocks: &[
        block(("Macro", "EndMacro"), r"^[ \t]*macro\b", r"^[ \t]*endmacro\b").opaque(),
        block(("Procedure", "EndProcedure"), r"^[ \t]*(?:runtime[ \t]+)?procedure(?:c|dll|cdll)?(?:\.\w+)?[ \t]", r"^[ \t]*endprocedure\b"),
        block(("If", "EndIf"), r"^[ \t]*if\b", r"^[ \t]*endif\b").mid(r"^[ \t]*else(if)?\b"),
        block(("Select", "EndSelect"), r"^[ \t]*select\b", r"^[ \t]*endselect\b"),
        block(("For", "Next"), r"^[ \t]*for(?:each)?\b", r"^[ \t]*next\b"),
        block(("While", "Wend"), r"^[ \t]*while\b", r"^[ \t]*wend\b"),
        block(("Repeat", "Until"), r"^[ \t]*repeat\b", r"^[ \t]*(?:until|forever)\b"),
        block(("Structure", "EndStructure"), r"^[ \t]*structure\b", r"^[ \t]*endstructure\b"),
        block(("Enumeration", "EndEnumeration"), r"^[ \t]*enumeration(?:binary)?\b", r"^[ \t]*endenumeration\b"),
        block(("With", "EndWith"), r"^[ \t]*with\b", r"^[ \t]*endwith\b"),
        block(("CompilerIf", "CompilerEndIf"), r"^[ \t]*compilerif\b", r"^[ \t]*compilerendif\b")
            .mid(r"^[ \t]*compilerelse(if)?\b")
            .conditional(),
    ],
    refs: &[names(r"\b(?:goto|gosub)[ \t]+(?P<r>[A-Za-z_]\w*)[ \t]*$", LABEL, "")],
    brackets: Brackets::Line("()"),
    include: r#"^[ \t]*x?includefile[ \t]+"(?P<f>[^"\n]+)""#,
    data: data!("purebasic"),
    ..PLAIN
};

const BLITZBASIC: Spec = Spec {
    name: "blitzbasic",
    title: "BlitzBasic",
    ignore_case: true,
    word: "$%#",
    rules: &[Rule::Line(";"), string("\"", Esc::None, 0)],
    separator: b':',
    defs: &[
        def(
            r"^[ \t]*function[ \t]+(?P<n>\w+)[%#$]?(?:\.\w+)?[ \t]*\((?P<a>[^\n]*)\)",
            Kind::Function,
        )
        .until(r"^[ \t]*end[ \t]*function\b")
        .unique(),
        def(r"^[ \t]*type[ \t]+(?P<n>\w+)", Kind::Struct).until(r"^[ \t]*end[ \t]*type\b"),
        def(r"^[ \t]*const[ \t]+(?P<n>\w+)", Kind::Constant)
            .list()
            .global(),
        def(r"^[ \t]*(?:global|dim)[ \t]+(?P<n>\w+)", Kind::Variable)
            .list()
            .global(),
        def(r"^[ \t]*local[ \t]+(?P<n>\w+)", Kind::Variable).list(),
        def(r"^[ \t]*\.(?P<n>\w+)", Kind::Label),
        def(
            r"^[ \t]*(?:for[ \t]+)?(?P<n>\w+)[%#$]?(?:\.\w+)?[ \t]*=",
            Kind::Variable,
        )
        .implicit(),
    ],
    blocks: &[
        block(
            ("Function", "End Function"),
            r"^[ \t]*function\b",
            r"^[ \t]*end[ \t]*function\b",
        ),
        block(
            ("Type", "End Type"),
            r"^[ \t]*type\b",
            r"^[ \t]*end[ \t]*type\b",
        ),
        block(
            ("Select", "End Select"),
            r"^[ \t]*select\b",
            r"^[ \t]*end[ \t]*select\b",
        ),
        block(("For", "Next"), r"^[ \t]*for\b", r"^[ \t]*next\b"),
        block(("While", "Wend"), r"^[ \t]*while\b", r"^[ \t]*wend\b"),
        block(
            ("Repeat", "Until"),
            r"^[ \t]*repeat\b",
            r"^[ \t]*(?:until|forever)\b",
        ),
    ],
    refs: &[names(
        r"\b(?:goto|gosub|restore)[ \t]+\.?(?P<r>[A-Za-z_]\w*)[ \t]*$",
        LABEL,
        "",
    )],
    brackets: Brackets::Line("()"),
    include: r#"^[ \t]*include[ \t]+"(?P<f>[^"\n]+)""#,
    data: data!("blitzbasic"),
    ..PLAIN
};

const KIX: Spec = Spec {
    name: "kix",
    title: "KiXtart",
    ignore_case: true,
    word: "$@",
    sigil: "$",
    rules: &[
        C_COMMENT,
        Rule::Line(";"),
        lax("\"", Esc::None, true),
        lax("'", Esc::None, true),
    ],
    defs: &[
        def(
            r"^[ \t]*function[ \t]+(?P<n>\w+)[ \t]*(?:\((?P<a>[^\n]*?)\))?",
            Kind::Function,
        )
        .until(r"\bendfunction\b")
        .unique(),
        def(r"\bglobal[ \t]+(?P<n>\$\w+)", Kind::Variable)
            .list()
            .global(),
        def(r"\bdim[ \t]+(?P<n>\$\w+)", Kind::Variable).list(),
        def(r"^[ \t]*:(?P<n>\w+)", Kind::Label)
            .to_next()
            .global()
            .unique(),
        def(r"(?:^|[ \t])(?P<n>\$\w+)[ \t]*=", Kind::Variable).implicit(),
    ],
    blocks: &[
        block(
            ("Function", "EndFunction"),
            r"\bfunction\b",
            r"\bendfunction\b",
        ),
        block(("If", "EndIf"), r"\bif\b", r"\bendif\b").mid(r"\belse\b"),
        block(("Select", "EndSelect"), r"\bselect\b", r"\bendselect\b"),
        block(("While", "Loop"), r"\bwhile\b", r"\bloop\b"),
        block(("Do", "Until"), r"\bdo\b", r"\buntil\b"),
        block(("For", "Next"), r"\bfor\b", r"\bnext\b"),
    ],
    refs: &[names(
        r"\b(?:goto|gosub)[ \t]+:?(?P<r>[A-Za-z_]\w*)",
        LABEL,
        "No label is called \"{}\"",
    )],
    brackets: Brackets::All("()"),
    include: r#"\bcall[ \t]+["'](?P<f>[^"'$%@\n]+)["']"#,
    data: data!("kix"),
    ..PLAIN
};

const AVS: Spec = Spec {
    name: "avs",
    title: "AviSynth",
    ignore_case: true,
    rules: &[
        C_COMMENT,
        Rule::Block("[*", "*]", true),
        Rule::Line("#"),
        Rule::Str(Str {
            open: "\"\"\"",
            close: "\"\"\"",
            esc: Esc::None,
            multi: true,
            cont: 0,
            check: true,
        }),
        lax("\"", Esc::None, true),
    ],
    continuation: b'\\',
    defs: &[
        def(
            r"^[ \t]*function[ \t]+(?P<n>\w+)[ \t]*\((?P<a>[^)]*)\)",
            Kind::Function,
        )
        .brace(),
        def(r"^[ \t]*global[ \t]+(?P<n>\w+)[ \t]*=", Kind::Variable).global(),
        def(r"^[ \t]*(?P<n>\w+)[ \t]*=", Kind::Variable).implicit(),
    ],
    brackets: Brackets::All("(){}"),
    type_first: true,
    include: r#"\bimport[ \t]*\([ \t]*"(?P<f>[^"\n]+)""#,
    include_strict: true,
    data: data!("avs"),
    ..PLAIN
};

const ST: Spec = Spec {
    name: "fcST",
    title: "Structured Text",
    ignore_case: true,
    word: "#",
    rules: &[
        Rule::Block("(*", "*)", true),
        C_COMMENT,
        Rule::Line("//"),
        string("'", Esc::By(b'$'), 0),
        string("\"", Esc::By(b'$'), 0),
    ],
    defs: &[
        def(r"^[ \t]*function(?:_block)?[ \t]+(?:(?:public|private|internal|protected|final|abstract)[ \t]+)*(?P<n>\w+)", Kind::Function)
            .until(r"^[ \t]*end_function(?:_block)?\b")
            .unique(),
        def(r"^[ \t]*program[ \t]+(?P<n>\w+)", Kind::Function).until(r"^[ \t]*end_program\b"),
        def(r"^[ \t]*method[ \t]+(?:(?:public|private|internal|protected|final|abstract)[ \t]+)*(?P<n>\w+)", Kind::Method).until(r"^[ \t]*end_method\b"),
        def(r"^[ \t]*action[ \t]+(?P<n>\w+)", Kind::Method).until(r"^[ \t]*end_action\b"),
        def(r"^[ \t]*(?:type[ \t]+)?(?P<n>\w+)[ \t]*:[ \t]*(?:struct\b|\(|\w)", Kind::Struct).within(r"^[ \t]*type\b", r"\bend_type\b"),
        def(r"^[ \t]*(?P<n>\w+)(?:[ \t]*,[ \t]*\w+)*[ \t]*(?:at[ \t]+%[\w.*]+[ \t]*)?:[ \t]*[\w(]", Kind::Variable)
            .within(r"^[ \t]*var(?:_\w+)?\b[^\n]*$", r"\bend_var\b"),
    ],
    blocks: &[
        block(("FUNCTION", "END_FUNCTION"), r"^[ \t]*function\b", r"\bend_function\b"),
        block(("FUNCTION_BLOCK", "END_FUNCTION_BLOCK"), r"^[ \t]*function_block\b", r"\bend_function_block\b"),
        block(("PROGRAM", "END_PROGRAM"), r"^[ \t]*program[ \t]+\w+", r"\bend_program\b").not_in("CONFIGURATION"),
        block(("CONFIGURATION", "END_CONFIGURATION"), r"^[ \t]*configuration\b", r"\bend_configuration\b"),
        block(("TYPE", "END_TYPE"), r"^[ \t]*type\b", r"\bend_type\b"),
        block(("STRUCT", "END_STRUCT"), r"\bstruct\b", r"\bend_struct\b"),
        block(("VAR", "END_VAR"), r"^[ \t]*var(?:_\w+)?\b", r"\bend_var\b"),
        block(("IF", "END_IF"), r"\bif\b", r"\bend_if\b").mid(r"\b(?:else|elsif)\b"),
        block(("CASE", "END_CASE"), r"\bcase\b", r"\bend_case\b").mid(r"\belse\b"),
        block(("FOR", "END_FOR"), r"\bfor\b", r"\bend_for\b"),
        block(("WHILE", "END_WHILE"), r"\bwhile\b", r"\bend_while\b"),
        block(("REPEAT", "END_REPEAT"), r"\brepeat\b", r"\bend_repeat\b"),
    ],
    brackets: Brackets::All("()[]"),
    data: data!("fcST"),
    ..PLAIN
};

const REBOL: Spec = Spec {
    name: "rebol",
    title: "REBOL",
    ignore_case: true,
    word: "-?!*+.~&",
    rules: &[
        Rule::Line(";"),
        lax("\"", Esc::By(b'^'), false),
        Rule::Nested(b'{', b'}', b'^'),
    ],
    defs: &[
        def(r"(?:^|[ \t\[])(?P<n>[\w?!*+.~&-]+):[ \t]*(?:func|function|funct|does|has|use)\b[ \t]*(?:\[(?P<a>[^\]\n]*)\])?", Kind::Function).brace(),
        def(r"(?:^|[ \t\[])(?P<n>[\w?!*+.~&-]+):[ \t]*(?:make[ \t]+object!|context|object)\b", Kind::Class).brace(),
        def(r"(?:^|[ \t\[])(?P<n>[\w?!*+.~&-]+):(?:[ \t]|$)", Kind::Variable).implicit(),
    ],
    brackets: Brackets::All("[]()"),
    include: r"^[ \t]*do[ \t]+%(?P<f>[^\s\]]+)",
    data: data!("rebol"),
    ..PLAIN
};

const ASN1: Spec = Spec {
    name: "asn1",
    title: "ASN.1",
    word: "-",
    rules: &[Rule::Line("--"), lax("\"", Esc::Doubled, true)],
    defs: &[
        def(
            r"^[ \t]*(?P<n>[A-Z][\w-]*)[ \t]*(?:\{[^}\n]*\}[ \t]*)?DEFINITIONS\b",
            Kind::Section,
        ),
        def(
            r"^[ \t]*(?P<n>[a-z][\w-]*)[ \t]+(?:OBJECT-TYPE|OBJECT-IDENTITY|MODULE-IDENTITY|NOTIFICATION-TYPE|TRAP-TYPE|OBJECT-GROUP|NOTIFICATION-GROUP|MODULE-COMPLIANCE|AGENT-CAPABILITIES)\b",
            Kind::Property,
        ),
        def(
            r"^[ \t]*(?P<n>[a-z][\w-]*)[ \t]+OBJECT[ \t]+IDENTIFIER[ \t]*::=",
            Kind::Constant,
        ),
        def(
            r"^[ \t]*(?P<n>[A-Z][\w-]*)[ \t]*(?:\{[^}\n]*\})?[ \t]*::=",
            Kind::Struct,
        ),
        def(
            r"^[ \t]*(?P<n>[a-z][\w-]*)[ \t]+[A-Z][\w -]*::=",
            Kind::Constant,
        ),
    ],
    blocks: &[block(
        ("BEGIN", "END"),
        r"\bBEGIN\b",
        r"(?m)^[ \t]*END[ \t]*$",
    )],
    brackets: Brackets::All("{}()"),
    data: data!("asn1"),
    hover: Some(rec::oid_hover),
    ..PLAIN
};

const ACTIONSCRIPT: Spec = Spec {
    name: "actionscript",
    title: "ActionScript",
    word: "$",
    prefix: "#",
    rules: &[
        C_COMMENT,
        Rule::Line("//"),
        BACKSLASH,
        string("'", Esc::By(b'\\'), 0),
        Rule::Regex,
    ],
    defs: &[
        def(
            r"\bfunction[ \t]+(?:(?:get|set)[ \t]+)?(?P<n>[\w$]+)[ \t]*\((?P<a>[^)]*)\)",
            Kind::Function,
        )
        .brace(),
        def(
            r"(?P<n>[\w$]+)[ \t]*[=:][ \t]*function[ \t]*\((?P<a>[^)]*)\)",
            Kind::Function,
        )
        .brace(),
        def(r"\bclass[ \t]+(?P<n>[\w$.]+)", Kind::Class).brace(),
        def(r"\binterface[ \t]+(?P<n>[\w$.]+)", Kind::Interface).brace(),
        def(r"\bpackage[ \t]+(?P<n>[\w$.]+)", Kind::Section).brace(),
        def(r"\bconst[ \t]+(?P<n>[\w$]+)", Kind::Constant),
        def(r"\bvar[ \t]+(?P<n>[\w$]+)", Kind::Variable),
        def(
            r"^[ \t]*(?P<n>_(?:global|root)\.[\w$]+)[ \t]*=",
            Kind::Variable,
        )
        .implicit(),
    ],
    brackets: Brackets::All("(){}[]"),
    include: r#"^[ \t]*#include[ \t]+"(?P<f>[^"\n]+)""#,
    data: data!("actionscript"),
    ..PLAIN
};

const HOLLYWOOD: Spec = Spec {
    name: "hollywood",
    title: "Hollywood",
    ignore_case: true,
    word: "$#",
    prefix: "@",
    rules: &[
        C_COMMENT,
        Rule::Line(";"),
        BACKSLASH,
        Rule::Str(Str {
            open: "[[",
            close: "]]",
            esc: Esc::None,
            multi: true,
            cont: 0,
            check: false,
        }),
    ],
    defs: &[
        def(
            r"^[ \t]*(?:local[ \t]+)?function[ \t]+(?P<n>[\w.:]+)[ \t]*\((?P<a>[^\n]*?)\)",
            Kind::Function,
        )
        .until(r"^[ \t]*endfunction\b"),
        def(r"^[ \t]*const[ \t]+(?P<n>#\w+)", Kind::Constant)
            .list()
            .global(),
        def(r"^[ \t]*(?:global[ \t]+)(?P<n>[\w$]+)", Kind::Variable)
            .list()
            .global(),
        def(
            r"^[ \t]*(?:local|dim|dimstr)[ \t]+(?P<n>[\w$]+)",
            Kind::Variable,
        )
        .list(),
        def(r"^[ \t]*(?:for[ \t]+)?(?P<n>[\w$]+)[ \t]*=", Kind::Variable).implicit(),
    ],
    blocks: &[
        block(
            ("Function", "EndFunction"),
            r"\bfunction\b",
            r"\bendfunction\b",
        ),
        block(("If", "EndIf"), r"^[ \t]*if\b", r"^[ \t]*endif\b")
            .unless(r"\bthen\b")
            .mid(r"^[ \t]*else(if)?\b"),
        block(("While", "Wend"), r"^[ \t]*while\b", r"^[ \t]*wend\b").unless(r"\bdo\b"),
        block(
            ("Switch", "EndSwitch"),
            r"^[ \t]*switch\b",
            r"^[ \t]*endswitch\b",
        ),
        block(
            ("Block", "EndBlock"),
            r"^[ \t]*block\b",
            r"^[ \t]*endblock\b",
        ),
    ],
    brackets: Brackets::All("(){}"),
    include: r#"^[ \t]*@include[ \t]+"(?P<f>[^"\n]+)""#,
    data: data!("hollywood"),
    ..PLAIN
};

const ESCRIPT: Spec = Spec {
    name: "escript",
    title: "eScript",
    ignore_case: true,
    rules: &[C_COMMENT, Rule::Line("//"), lax("\"", Esc::By(b'\\'), true)],
    defs: &[
        def(
            r"^[ \t]*(?:exported[ \t]+)?function[ \t]+(?P<n>\w+)[ \t]*\((?P<a>[^)]*)\)",
            Kind::Function,
        )
        .until(r"^[ \t]*endfunction\b"),
        def(
            r"^[ \t]*program[ \t]+(?P<n>\w+)[ \t]*\((?P<a>[^)]*)\)",
            Kind::Function,
        )
        .until(r"^[ \t]*endprogram\b"),
        def(r"^[ \t]*enum[ \t]+(?P<n>\w+)", Kind::Enum).until(r"^[ \t]*endenum\b"),
        def(r"^[ \t]*const[ \t]+(?P<n>\w+)", Kind::Constant).global(),
        def(
            r"^[ \t]*(?:global|local|var|dictionary|array)[ \t]+(?P<n>\w+)",
            Kind::Variable,
        )
        .list(),
        def(r"^[ \t]*(?P<n>\w+)[ \t]*:=", Kind::Variable).implicit(),
    ],
    blocks: &[
        block(
            ("function", "endfunction"),
            r"^[ \t]*(?:exported[ \t]+)?function\b",
            r"^[ \t]*endfunction\b",
        ),
        block(
            ("program", "endprogram"),
            r"^[ \t]*program\b",
            r"^[ \t]*endprogram\b",
        ),
        block(("if", "endif"), r"^[ \t]*if\b", r"\bendif\b").mid(r"^[ \t]*(?:else|elseif)\b"),
        block(("while", "endwhile"), r"^[ \t]*while\b", r"\bendwhile\b"),
        block(
            ("foreach", "endforeach"),
            r"^[ \t]*foreach\b",
            r"\bendforeach\b",
        ),
        block(("for", "endfor"), r"^[ \t]*for\b", r"\bendfor\b"),
        block(("case", "endcase"), r"^[ \t]*case\b", r"\bendcase\b"),
        block(("enum", "endenum"), r"^[ \t]*enum\b", r"\bendenum\b"),
    ],
    brackets: Brackets::All("(){}[]"),
    include: r#"^[ \t]*(?:include[ \t]+"(?P<f>[^"\n]+)"|use[ \t]+(?P<s>\w+))"#,
    include_ext: "inc",
    data: data!("escript"),
    ..PLAIN
};

const NNCRONTAB: Spec = Spec {
    name: "nncrontab",
    title: "nnCron",
    ignore_case: true,
    word: "-@",
    rules: &[
        Rule::LineAt("\\", ""),
        Rule::LineAt("#  ", ""),
        lax("\"", Esc::None, false),
    ],
    defs: &[
        def(r"^[ \t]*#\([ \t]*(?P<n>\S+)", Kind::Function).until(r"^[ \t]*\)#"),
        def(r"^[ \t]*:[ \t]+(?P<n>\S+)", Kind::Function),
        def(r"^[ \t]*VARIABLE[ \t]+(?P<n>\S+)", Kind::Variable).global(),
        def(r"\bCONSTANT[ \t]+(?P<n>\S+)", Kind::Constant).global(),
    ],
    blocks: &[block(("#(", ")#"), r"^[ \t]*#\(", r"^[ \t]*\)#")],
    data: data!("nncrontab"),
    check: Some(rec::cron),
    hover: Some(rec::cron_hover),
    ..PLAIN
};

const PROLOG: Spec = Spec {
    name: "visualprolog",
    title: "Visual Prolog",
    prefix: "#",
    rules: &[
        C_COMMENT,
        Rule::Line("%"),
        Rule::Str(Str { open: "@\"", close: "\"", esc: Esc::Doubled, multi: true, cont: 0, check: false }),
        BACKSLASH,
        lax("'", Esc::By(b'\\'), false),
    ],
    defs: &[
        def(r"^[ \t]*(?:implement|class|interface)[ \t]+(?P<n>[a-z]\w*)[ \t]*(?::[^\n]*)?$", Kind::Class)
            .until(r"^[ \t]*end[ \t]+(?:implement|class|interface)\b"),
        def(r"^[ \t]*(?P<n>[a-z]\w*)[ \t]*:[ \t]*\((?P<a>[^)]*)\)", Kind::Function),
        def(r"^[ \t]*(?P<n>[a-z]\w*)[ \t]*(?:\((?P<a>[^)\n]*)\))?[ \t]*(?::-|=[^\n]*:-)", Kind::Method).implicit(),
    ],
    blocks: &[
        block(("implement", "end implement"), r"^[ \t]*implement[ \t]+\w", r"^[ \t]*end[ \t]+implement\b"),
        block(("interface", "end interface"), r"^[ \t]*interface[ \t]+\w", r"^[ \t]*end[ \t]+interface\b"),
        block(("class", "end class"), r"^[ \t]*class[ \t]+\w", r"^[ \t]*end[ \t]+class\b")
            .unless(r"\bclass[ \t]+(?:predicates|facts|domains|constants|properties|constructors|clauses)\b"),
    ],
    brackets: Brackets::All("()[]"),
    type_first: true,
    include: r##"^[ \t]*#include[ \t]+@?"(?P<f>[^"\n]+)""##,
    data: data!("visualprolog"),
    ..PLAIN
};

const SMALLTALK: Spec = Spec {
    name: "smalltalk",
    title: "Smalltalk",
    word: ":",
    sigil: "#",
    plain_strings: true,
    rules: &[
        Rule::Quote(b'$'),
        lax("'", Esc::Doubled, true),
        Rule::Block("\"", "\"", false),
    ],
    defs: &[
        def(r"\b[Ss]ubclass:[ \t]*#(?P<n>\w+)", Kind::Class).global(),
        def(
            r"^[ \t]*[\w.]+[ \t]+subclass:[ \t]*(?P<n>[A-Z]\w*)[ \t]*\[",
            Kind::Class,
        )
        .brace()
        .global(),
        def(
            r"^[ \t]*[A-Z]\w*(?:[ \t]+class)?[ \t]*>>[ \t]*(?P<n>[\w:]+)",
            Kind::Method,
        ),
        def(r"\|[ \t]*(?P<n>\w+)(?:[ \t]+\w+)*[ \t]*\|", Kind::Variable),
        def(r"^[ \t]*(?P<n>\w+)[ \t]*:=", Kind::Variable).implicit(),
    ],
    brackets: Brackets::All("()[]{}"),
    data: data!("smalltalk"),
    ..PLAIN
};

const TXT2TAGS: Spec = Spec {
    name: "txt2tags",
    title: "txt2tags",
    word: "-",
    prefix: "%!",
    rules: &[],
    include: r"^%!include(?:\([\w]+\))?:[ \t]*(?P<f>[^`'\x22\s][^\n]*?)[ \t]*$",
    include_strict: true,
    data: data!("txt2tags"),
    check: Some(rec::txt2tags),
    ..PLAIN
};

const GUI4CLI: Spec = Spec {
    name: "gui4cli",
    title: "Gui4Cli",
    ignore_case: true,
    rules: &[Rule::LineAt("//", "")],
    defs: &[
        def(r"^[ \t]*xroutine[ \t]+(?P<n>\S+)", Kind::Function).to_next(),
        def(r"^[ \t]*(?P<n>xon\w+)", Kind::Event).to_next(),
        def(r"^[ \t]*(?P<n>window)\b", Kind::Section),
        def(r"^[ \t]*label[ \t]+(?P<n>\w+)", Kind::Label),
        def(r"^[ \t]*id[ \t]+(?P<n>\S+)", Kind::Constant).global(),
        def(
            r"^[ \t]*(?:set|setvar|local)[ \t]+(?P<n>\w+)",
            Kind::Variable,
        )
        .implicit(),
    ],
    refs: &[
        names(r"\bgoto[ \t]+(?P<r>\w+)[ \t]*$", LABEL, ""),
        names(
            r"\bgosub[ \t]+(?:\S+[ \t]+)?(?P<r>\w+)[ \t]*$",
            FUNCTION,
            "",
        ),
    ],
    data: data!("gui4cli"),
    ..PLAIN
};

const BAANC: Spec = Spec {
    name: "baanc",
    title: "BaanC",
    ignore_case: true,
    word: ".$",
    prefix: "#",
    rules: &[Rule::Line("|"), lax("\"", Esc::Doubled, false)],
    continuation: b'^',
    defs: &[
        def(r"^[ \t]*function[ \t]+(?:extern[ \t]+)?(?:(?:void|long|double|string|domain[ \t]+[\w.]+|boolean|table[ \t]+[\w.]+)[ \t]+)?(?P<n>[\w.$]+)[ \t]*\((?P<a>[^)]*)\)", Kind::Function).brace(),
        def(r"^(?P<n>(?:before|after|on|init|choice|field|form|zoom|group|main|declaration|functions)[\w.]*):", Kind::Section).to_next(),
        def(r"^[ \t]*table[ \t]+(?P<n>\w+)", Kind::Struct),
        def(r"^[ \t]*#define[ \t]+(?P<n>[\w.$]+)", Kind::Constant).global(),
        def(r"^[ \t]*(?:(?:extern|static)[ \t]+)?(?:domain[ \t]+[\w.]+|long|double|string|boolean)[ \t]+(?P<n>[\w.$]+)", Kind::Variable).list(),
    ],
    brackets: Brackets::All("{}"),
    type_first: true,
    include: r#"^[ \t]*#include[ \t]+(?:"(?P<f>[^"\n]+)"|<(?P<s>[^>\n]+)>)"#,
    data: data!("baanc"),
    ..PLAIN
};

const OSCRIPT: Spec = Spec {
    name: "oscript",
    title: "OScript",
    ignore_case: true,
    prefix: "#",
    rules: &[
        C_COMMENT,
        Rule::Line("//"),
        lax("\"", Esc::Doubled, false),
        lax("'", Esc::Doubled, false),
        lax("`", Esc::None, false),
    ],
    continuation: b'\\',
    defs: &[
        def(r"^[ \t]*(?:nodebug[ \t]+)?function[ \t]+(?:(?:inherits|override|public|script)[ \t]+)*(?:(?:void|assoc|boolean|bytes|date|dynamic|error|file|integer|list|long|object|point|real|recarray|record|script|string|\w+)[ \t]+)?(?P<n>\w+)[ \t]*\((?P<a>[^)]*)\)", Kind::Function).to_next(),
        def(r"^[ \t]*(?:assoc|boolean|bytes|date|dynamic|error|file|integer|list|long|object|point|real|recarray|record|script|string|capiconnect|dapinode|dapisession|frame|regex|socket)[ \t]+(?P<n>\w+)[ \t]*(?:$|[=,])", Kind::Variable).list(),
    ],
    brackets: Brackets::All("(){}[]"),
    type_first: true,
    data: data!("oscript"),
    ..PLAIN
};

const DIFF: Spec = Spec {
    name: "diff",
    title: "Diff",
    words: false,
    check: Some(rec::diff),
    hover: Some(rec::diff_hover),
    ..PLAIN
};

const IHEX: Spec = Spec {
    name: "ihex",
    title: "Intel HEX",
    words: false,
    check: Some(rec::ihex),
    hover: Some(rec::ihex_hover),
    ..PLAIN
};

const SREC: Spec = Spec {
    name: "srec",
    title: "S-Record",
    words: false,
    check: Some(rec::srec),
    hover: Some(rec::srec_hover),
    ..PLAIN
};

const TEHEX: Spec = Spec {
    name: "tehex",
    title: "Tektronix HEX",
    words: false,
    check: Some(rec::tehex),
    hover: Some(rec::tehex_hover),
    ..PLAIN
};

const ERRORLIST: Spec = Spec {
    name: "errorlist",
    title: "Error list",
    words: false,
    ..PLAIN
};

const ESCSEQ: Spec = Spec {
    name: "escseq",
    title: "ANSI",
    words: false,
    hover: Some(rec::escape_hover),
    ..PLAIN
};
