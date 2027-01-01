#!/usr/bin/env python3
"""The texts of the interface, and what of them is not translated yet.

    python tools/interface_texts.py              what each language still lacks
    python tools/interface_texts.py --todo cs    the texts Czech lacks, as JSON
    python tools/interface_texts.py --add cs F   takes the translations of F (JSON)
    python tools/interface_texts.py --check      fails when a translation is broken
    python tools/interface_texts.py --prune      forgets texts the program no longer has

The program is written in English, and what it draws is looked up in
resources/notepadex/lang/<code>.json (crates/notepadex/src/native_lang/texts.rs). Nothing marks a text
in the source: this script reads the string literals that look like something
to read, out of the Rust source, the dialog templates and the table of
Preferences.
docs/TRANSLATIONS.md has the rules.
"""

from __future__ import annotations

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LANG = ROOT / "resources/notepadex/lang"
# the languages of the website (website/langs.mjs)
CODES = re.findall(r'\["([a-zA-Z-]+)", "', (ROOT / "website/langs.mjs").read_text(encoding="utf-8"))
CODES = [c for c in CODES if c != "en"]

TOKEN = re.compile(
    r"""(?P<comment>//[^\n]*|/\*.*?\*/)
      |(?P<raw>\bb?r(?P<h>\#*)".*?"(?P=h))
      |(?P<string>\bb?"(?:[^"\\]|\\.)*"|"(?:[^"\\]|\\.)*")
      |(?P<char>b?'(?:[^'\\\n]|\\(?:x..|u\{[^}]*\}|.))')
      |(?P<life>'[a-z_]\w*)
      |(?P<word>[A-Za-z_]\w*!?)
      |(?P<attr>\#!?\[)
      |(?P<punct>[^\s\w])""",
    re.X | re.S,
)
ESCAPES = {"n": "\n", "t": "\t", "r": "\r", "0": "\0", "\\": "\\", '"': '"', "'": "'"}


def unescape(s: str) -> str:
    def one(m: re.Match) -> str:
        e = m.group(1)
        if e[0] == "\n":
            return ""
        if e[0] == "u":
            return chr(int(e[2:-1].replace("_", ""), 16))
        if e[0] == "x":
            return chr(int(e[1:], 16))
        return ESCAPES.get(e, e)

    return re.sub(r"\\(\n\s*|u\{[^}]*\}|x..|.)", one, s, flags=re.S)


# What a literal is given to that nobody reads: logs, panics, comparisons.
SILENT = {
    "eprintln!", "println!", "eprint!", "print!", "panic!", "unreachable!", "todo!", "assert!", "assert_eq!",
    "assert_ne!", "debug_assert!", "debug_assert_eq!", "expect", "warn!", "info!", "error!", "debug!", "trace!",
    "contains", "starts_with", "ends_with", "strip_prefix", "strip_suffix", "find", "rfind", "split", "replace",
    "split_once", "rsplit_once", "trim_end_matches", "trim_start_matches", "trim_matches", "include_str!",
    "include_bytes!", "env!", "option_env!", "concat!", "has_tag_name", "attribute", "header", "set_header",
    "var", "var_os", "env", "arg", "args", "from_str", "unique", "with", "Id", "warn_1", "warn_2", "log_1",
    "getProcAddress", "get_ref", "regex", "Regex", "execute", "query", "prepare", "query_row", "execute_batch",
    "matches", "eq_ignore_ascii_case", "cfg", "feature", "link", "deprecated", "allow", "doc", "json!", "w!", "s!",
}
# Files whose texts are for programs, models, files or developers, not for
# whoever uses the interface.
SKIP = re.compile(
    r"""^crates/(?:
      notepadex/src/(?:native_lang|bench|cmdline|boot|damaged|md_math|main|crash/dump|app_menu/desktop)\.rs
    | notepadex/src/(?:command_line_tools/scripts|devcontainer/host|git/permalink|help/book|ink/drawing)\.rs
    | notepadex/src/mcp/(?:protocol|tools|http|bridge)\.rs
    | notepadex/src/agent/(?:tools|condense|rules|hide|mentions|rpc)\.rs
    | notepadex/src/ai_complete/(?:predict|zeta)\.rs
    | notepadex/src/(?:npp|pdf_view)/(?:sci|content|write|retext|draw|page)\.rs
    | nex-(?:cell|damaged|dialogs|letters|patch|rc|redraw|relay|session|split|tables|terminal|umlet|index|cell)/
    | nex-convert/src/(?:docx_out|epub_out|html_out|math)
    | nex-core/src/(?:age|container|there|ssh/shared|lang|wsl|fs/mem)
    | nex-diagram/src/(?:svg|json|xml)
    | nex-ext-host/src/(?!mcp|dap\.rs|limits|plugin)
    | nex-ext/src/(?:icon_types|material|registry|store|language|archive)
    | nex-fence/src/(?:linux|windows|places|proxy|there|macos)
    | nex-grammar/src/style
    | nex-http/src/(?:time|format)
    | nex-kernel/src/(?:repl|zmtp|web|jupyter)\.rs
    | nex-lsp/src/(?:builtin/langs|builtin/records|python_packages|toolchain|copilot|config)
    | nex-offline/src/(?:complete|lib|search)
    | nex-profile/src/(?:names|native)
    | nex-speech/src/spoken
    | nex-sync/src/(?:auth|gdrive|dropbox|onedrive)
    | nex-syntax/src/(?!errors)
    | nex-xlsx/src/style
    | [a-z-]+/src/bin/
    )""",
    re.X,
)


# Command lines, code, data and the names of programs' own things.
# What the threads of these files call their jobs: "blame {tab} {revision}".
JOBS_IN = re.compile(r"^crates/notepadex/src/(git|installed_fonts|mcp/key|npp/win|database/design|freeze|drives)")
JOB = re.compile(
    r"^(cmd|root|base|status|branches|diff|log|stashes|link|blame|tags|worktrees|dialog|remotes|account|sign in|sign out|"
    r"info|list|send|check out|propose|font|index|store|key|repo:|plugin|loading|step|ran|failed|unanswered)\b[^.]*\{[^.…]*$"
)
COMMANDS = set("""mkdir cat cp rm mv sh cd exec exit echo npx npm pip gem pecl python python3 git gh dotnet cargo brew
curl sudo chmod ssh scp tr if for while import from return const let fn def class struct package function select
wsl.exe winget docker podman sed awk printf test uname set trap export local ORDER GROUP WHERE JOIN LIMIT ALTER
CREATE HTTP/1.1 GET POST PUT PATCH HEAD Bearer Basic BEGIN END VALUES CASE CAST CONCAT COALESCE""".split())
CODE = [
    re.compile(p)
    for p in (
        r"\\[xdswn]",
        r"^[\w.-]+=\S",
        r"\w=\{",
        r'"\w+":',
        r"\bendstream\b|\bxmlns\b|/Type|\{:\?\}|\bobj\b",
        r"^/\w+ \w+",
        r"^\w+(, ?[\w+#.-]+)+$",
        r"\bIDC_|\bIDD_|charset=|\bNOT NULL\b|\w\.\w+ = |sp_rename|SAVEPOINT|TRANSACTION|PRIMARY KEY|FOREIGN KEY|^ON UPDATE",
        r"^(ADD|CHANGE|RENAME|DROP|MODIFY|KILL|EXEC|OFFSET|ANALYZE|RUN|BT|DEFAULT) .*(\{|[A-Z]{3})",
        r"^[qf\d{}. ]+ ([mlSf]|re|rg|cm|Tf)\b|^\W*(\w=)?\{\w*\}\W*$",
        r"^(yyyy|HH|M\{)|^Library/|CurrentControlSet|^«|^mutation\(|^x?ref\b",
    )
]


def noise(t: str) -> bool:
    if re.match(r"[A-Z][a-z]+ [\w\"{}.,'’:()/+-]+ [a-z]{2,} ", t) or re.match(r"\w+, [a-z]+\d?$", t):
        return False
    first = t.split(None, 1)[0]
    if first in COMMANDS and not re.search(r"[.…?!]$", t.strip()) and re.search(r"[-${}/|;<>()\"=]", t[len(first):]):
        return True
    return any(p.search(t) for p in CODE)


def readable(t: str) -> bool:
    """Whether a text looks like something to read."""
    if len(t) > 1500 or "\0" in t:
        return False
    plain = re.sub(r"\{[^{}]*\}", " ", t)
    letters = re.sub(r"[^A-Za-z]", "", plain)
    if len(letters) < 2:
        return False
    words = re.findall(r"[A-Za-z][A-Za-z'’-]*", plain)
    s = plain.strip()
    if re.search(r"https?://\S+$", s) and " " not in s:
        return False
    if len(words) == 1:
        # "Open", "&File", "Close...", "{n} files", but not names of things in code
        w = s.replace("&", "")
        if re.fullmatch(r"\W*[A-Z][a-z]+\W*", w):
            return not re.search(r"[/\\_=<>#$;@*]", w) and not re.search(r"\w\.\w", t)
        return "{" in t and bool(re.fullmatch(r"\s*[a-z]{3,}[\s.,:]*", s)) and " " in t.strip()
    if " " not in t.strip():
        return False
    if noise(t):
        return False
    # code, SQL, HTML, command lines, CSS, regular expressions
    if re.search(r"</?[a-z][a-z0-9]*[ >/]|\w+\(\)|::|=>|&&\s|\|\||;\s*$|\{\{|\}\}|\\[dws]|--[a-z]|\w=\"|^\s*[#.@$<\[(]", s):
        if not re.match(r"^[A-Z&“][^;{}<>]*[.…:?)]?$", s, re.S):
            return False
    if re.match(r"^(SELECT|INSERT|UPDATE|DELETE|CREATE|ALTER|DROP|PRAGMA|WITH|FROM|EXPLAIN|SHOW|SET|COPY|GRANT) ", s):
        return False
    if re.fullmatch(r"[a-z0-9_.,:;=/+*%&|<>()\[\]\"' -]+", s) and len(words) < 3 and "{" not in t:
        return False
    return True


def literals(source: str):
    """(offset, text, what it is given to, format or not) of the literals outside of tests."""
    calls: list[str] = []  # open brackets, each with the word before it
    skip_to = None  # the depth at which an item under #[cfg(test)] ends
    pending = False
    last = ""
    in_attr = 0
    attr = []
    pos = 0
    while m := TOKEN.search(source, pos):
        pos = m.end()
        kind = m.lastgroup if m.lastgroup != "h" else "raw"
        t = m.group()
        if kind in ("comment", "char", "life"):
            continue
        if in_attr:
            if t in "[(":
                in_attr += 1
            elif t in "])":
                in_attr -= 1
            attr.append(t)
            if not in_attr:
                a = "".join(attr)
                if re.match(r"(cfg\(test\)|cfg\(all\(test|test\b)", a):
                    pending = True
            continue
        if kind == "attr":
            in_attr, attr = 1, []
            continue
        if kind == "word":
            last = t
            continue
        if kind in ("string", "raw"):
            if skip_to is None and not t.startswith("b"):
                text = unescape(t[1:-1]) if kind == "string" else re.sub(r'^r#*"|"#*$', "", t)
                yield m.start(), text, calls[-1] if calls else "", last
            last = ""
            continue
        if t in "([{":
            calls.append(last if t != "{" else "{")
            if pending and t == "{" and skip_to is None:
                skip_to, pending = len(calls), False
        elif t in ")]}":
            if skip_to is not None and len(calls) == skip_to:
                skip_to = None
            if calls:
                calls.pop()
        elif t == ";" and pending and skip_to is None:
            pending = False
        # `format!(`: the word stays the one before the bracket
        if t not in ".!":
            last = ""


def rust_files():
    for top in ("crates",):
        for f in sorted((ROOT / top).rglob("*.rs")):
            r = f.relative_to(ROOT).as_posix()
            if re.search(r"/vendor/|/uitest/|/tests?/|/benches/|/examples/|_tests?\.rs$|/tests?\.rs$|/build\.rs$|/target/", r):
                continue
            yield r, f


def rc_texts():
    for f in ("resources/npp/Notepad_plus.rc", "resources/notepadex/modern.rc"):
        yield f, (ROOT / f).read_text(encoding="utf-8", errors="replace")
    for f in sorted((ROOT / "resources/npp").rglob("*.rc")):
        yield f.relative_to(ROOT).as_posix(), f.read_text(encoding="utf-8", errors="replace")
    # our own dialogs are in the source
    f = "crates/notepadex/src/resources.rs"
    yield f, (ROOT / f).read_text(encoding="utf-8")


# Texts of the interface that do not look like one, and words that are put
# into others: "Format on save {}".
EXTRA = """on|off|done|stopped|1 minute|1 hour|(built-in)|(default)|(none installed)|built-in|not available|this folder
main worktree|Cross-hatch|Hand-drawn|Read-only|To-Do|Constant 60|having _|having numbers|shorter than|blank|, new row
of {}|of {sheets}, {}|Wordiness|Wordy phrases ("in order to")|Redundant phrases ("free gift")
Filler adverbs ("basically")|Passive voice ("was written by")|leads to|comes from|connected with|, selected|locked|folder gone|letters|, disabled
Normal text file|User Defined language file|User Defined language file - {}|{} source file|Editing 2|Margins/Border/Edge"""


def preferences():
    """The texts of Preferences in the style of Zed and of VS Code, which are in
    a table: src/prefs_styles/items.rs reads it in the same way."""
    here = "crates/notepadex/src/prefs_styles/"

    def lines(name: str):
        for line in (ROOT / here / name).read_text(encoding="utf-8").splitlines():
            if line and not line.startswith("#"):
                yield line

    for line in lines("settings.txt"):
        _, zed, title, group, code_id, *what = line.split("|")
        while len(what) > 1 and what[-1][:1] in ("=", ":"):
            what.pop()
        # a switch that VS Code has the other way round has a name of its own:
        # "editor.insertSpaces" is "Insert Spaces"
        own = []
        if code_id.startswith("!"):
            name = re.sub(r"(?<=[a-z\d])(?=[A-Z])", " ", code_id.rpartition(".")[2])
            own = [name[0].upper() + name[1:]]
        for text in (*zed.split("/"), title, *group.split("/"), *own, *what):
            yield here + "settings.txt", text
    for line in lines("words.txt"):
        yield here + "words.txt", line


def english() -> dict[str, list[str]]:
    """Every text and where it is."""
    texts = "crates/notepadex/src/native_lang/texts.rs"
    out: dict[str, list[str]] = {t: [texts] for t in re.split(r"[|\n]", EXTRA)}
    for name, f in rust_files():
        if SKIP.match(name):
            continue
        for at, text, call, before in literals(f.read_text(encoding="utf-8")):
            # the shelf of shapes: "ellipse;|Use Case"
            if ";|" in text:
                text = text.rpartition("|")[2]
            if call in SILENT or not readable(text):
                continue
            if JOBS_IN.match(name) and JOB.match(text):
                continue
            out.setdefault(text, []).append(name)
    for name, text in preferences():
        out.setdefault(text, []).append(name)
    seen = set()
    for name, text in rc_texts():
        if name in seen:
            continue
        seen.add(name)
        for m in re.finditer(r'^\s*(?:CONTROL|[LRC]TEXT|GROUPBOX|(?:DEF)?PUSHBUTTON|CAPTION|POPUP|MENUITEM)\s+"((?:[^"]|"")*)"', text, re.M):
            t = m.group(1).replace('""', '"').replace("\\t", "\t").replace("\\n", "\n").split("\t")[0]
            t = t.replace("Notepad++", "NotepadEX")
            if re.search(r"[A-Za-z]{2}", t):
                out.setdefault(t, []).append(name)
    return out


def places(t: str) -> list[str]:
    return [p.split(":")[0].strip() for p in re.findall(r"(?<!\$)\{(\s*[\w.]*\s*(?::[^{}]*)?)\}", t.replace("{{", "").replace("}}", ""))]


def wrong(english: str, translation: str) -> str | None:
    """What is wrong with a translation, or None."""
    if not translation.strip():
        return "empty"
    source, there = places(english), places(translation)
    nameless = sum(1 for p in source if not p or p.isdigit())
    count = 0
    for p in there:
        if not p:
            count += 1
            if count > nameless:
                return "has more {} than the English"
        elif p.isdigit():
            if int(p) >= nameless:
                return f"has {{{p}}}, which the English does not"
        elif p not in source:
            return f"has {{{p}}}, which the English does not"
    plural = {"s", "es", "y", "ies", "plural"}
    if len(there) < len([p for p in source if p and p not in plural and not p.isdigit()]):
        return "lacks a place of the English"
    for c in "{}":
        if (translation.count(c) - english.count(c)) % 2 and not source and "${" not in english:
            return f"has a {c} of its own"
    if "\0" in translation:
        return "has a NUL"
    for edge in (0, -1):
        if (english[edge] == "\n") != (translation[edge] == "\n"):
            return "does not begin or end its lines as the English"
    if english[0] == " " and translation[0] not in " \u3000(（。、，；" and not re.search(r"[\u3040-\u30ff\u4e00-\u9fff]", translation):
        return "does not begin with the space"
    return None


def load(code: str) -> dict[str, str]:
    f = LANG / f"{code}.json"
    return json.loads(f.read_text(encoding="utf-8")) if f.exists() else {}


def save(code: str, texts: dict[str, str]) -> None:
    # one text a line, sorted: two branches that add texts merge by themselves
    lines = [f"{json.dumps(k, ensure_ascii=False)}: {json.dumps(v, ensure_ascii=False)}" for k, v in sorted(texts.items())]
    (LANG / f"{code}.json").write_text("{\n" + ",\n".join(lines) + "\n}\n", encoding="utf-8")


def main() -> int:
    args = sys.argv[1:]
    here = english()
    match args:
        case ["--todo", code]:
            has = load(code)
            print(json.dumps([t for t in here if t not in has], ensure_ascii=False, indent=0))
        case ["--where", *words]:
            for t, files in here.items():
                if all(w.lower() in t.lower() for w in words):
                    print(json.dumps(t, ensure_ascii=False), *sorted(set(files)), sep="  ")
        case ["--add", code, file]:
            has, bad = load(code), 0
            for t, v in json.loads(Path(file).read_text(encoding="utf-8")).items():
                why = "not a text of the program" if t not in here else wrong(t, v)
                if why:
                    bad += 1
                    print(f"{code}: {t!r} -> {v!r}: {why}")
                else:
                    has[t] = v
            save(code, has)
            return 1 if bad else 0
        case ["--prune"]:
            for code in CODES:
                save(code, {k: v for k, v in load(code).items() if k in here})
        case ["--check"]:
            bad = [f"{c}: {t!r} -> {v!r}: {w}" for c in CODES for t, v in load(c).items() if (w := wrong(t, v))]
            print("\n".join(bad) or "Every translation has the places of its English.")
            return 1 if bad else 0
        case []:
            print(f"{len(here)} texts")
            for code in CODES:
                has = load(code)
                print(f"{code:6} lacks {sum(1 for t in here if t not in has):5}, has {sum(1 for t in has if t not in here)} the program does not")
        case _:
            print(__doc__)
            return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
