// What is named where in a document of a language that has no parser here:
// comments and strings are left out, and expressions find what is defined.

import { KIND } from "./code-kinds.mjs";

const { function: FUNCTION, class: CLASS, module: MODULE, type: TYPE, variable: VARIABLE, constant: CONSTANT, interface: INTERFACE, struct: STRUCT, enum: ENUM, field: FIELD } = KIND;

const C_STYLE = { line: ["//"], block: [["/*", "*/"]], strings: `"'` };
const HASH = { line: ["#"], strings: `"'` };
const PERCENT = { line: ["%"], strings: "" };
const LISP = { line: [";"], strings: `"`, word: "[^\\s()\\[\\]{}\"';`,#@]+" };

/**
 * By LSP language id. `defs`: `[expression, kind]` with the name in the group
 * `n`, tried at each line (flags `gm`, with `i` when `ignoreCase`); `group`:
 * of the files whose names it shares; `word`: what a name looks like.
 */
export const WORDS = {
  sql: {
    group: "sql", ignoreCase: true, line: ["--"], block: [["/*", "*/"]], strings: `'"`,
    defs: [
      [/^[ \t]*create\s+(?:or\s+(?:replace|alter)\s+)?(?:(?:global|local|temp|temporary|unlogged|external|virtual)\s+)*(?:table|(?:materialized\s+)?view)\s+(?:if\s+not\s+exists\s+)?(?:[\w[\]"`$]+\.)*["`[]?(?<n>[\w$]+)/, STRUCT],
      [/^[ \t]*(?:create|alter)\s+(?:or\s+(?:replace|alter)\s+)?(?:function|proc(?:edure)?|trigger|aggregate)\s+(?:if\s+not\s+exists\s+)?(?:[\w[\]"`$]+\.)*["`[]?(?<n>[\w$]+)/, FUNCTION],
      [/^[ \t]*create\s+(?:unique\s+)?(?:index|sequence|type|domain|schema|role|user)\s+(?:concurrently\s+)?(?:if\s+not\s+exists\s+)?(?:[\w[\]"`$]+\.)*["`[]?(?<n>[\w$]+)/, TYPE],
      [/\bdeclare\s+(?<n>@?\w+)/, VARIABLE], [/(?:\bwith|\)\s*,)\s+(?<n>\w+)\s+as\s*\(/, STRUCT],
    ],
  },
  perl: {
    group: "perl", ...HASH, pod: true,
    defs: [[/^[ \t]*(?:my\s+)?(?:sub|method)\s+(?<n>[\w:']+)/, FUNCTION], [/^[ \t]*(?:package|class|role)\s+(?<n>[\w:]+)/, MODULE], [/\b(?:my|our|local|state)\s+\(?\s*(?<n>[$@%]\w+)/, VARIABLE], [/^[ \t]*use\s+constant\s+(?<n>\w+)/, CONSTANT]],
  },
  raku: {
    group: "raku", ...HASH, strings: `"`, word: "[\\p{L}_](?:[\\p{L}\\p{N}_]|[-'](?=\\p{L}))*",
    defs: [[/^[ \t]*(?:(?:multi|proto|only|my|our)\s+)*(?:sub|method|submethod|token|rule|regex)\s+(?<n>[\w-]+)/, FUNCTION], [/^[ \t]*(?:(?:unit|my|our)\s+)*(?:class|role|grammar|module|package|enum|subset)\s+(?<n>[\w:-]+)/, CLASS], [/\b(?:my|our|has|state|constant)\s+(?:[A-Z]\w*\s+)?(?<n>[$@%&]?[!.]?[\w-]+)/, VARIABLE]],
  },
  erlang: {
    group: "erlang", ...PERCENT, strings: `"`,
    defs: [[/^(?<n>[a-z]\w*)\s*\(/, FUNCTION], [/^-\s*module\s*\(\s*(?<n>\w+)/, MODULE], [/^-\s*record\s*\(\s*(?<n>\w+)/, STRUCT], [/^-\s*(?:type|opaque)\s+(?<n>\w+)/, TYPE], [/^-\s*define\s*\(\s*(?<n>\w+)/, CONSTANT]],
  },
  ocaml: {
    group: "ocaml", block: [["(*", "*)"]], strings: `"`,
    defs: [[/^[ \t]*(?:let|and)\s+(?:rec\s+)?(?<n>[a-z_][\w']*)/, FUNCTION], [/^[ \t]*(?:type|and)\s+(?:nonrec\s+)?(?:'?\w+\s+|\([^)]*\)\s*)?(?<n>[a-z_]\w*)\s*(?==)/, TYPE], [/^[ \t]*module\s+(?:type\s+|rec\s+)?(?<n>[A-Z]\w*)/, MODULE], [/^[ \t]*(?:val|external|method|exception)\s+(?<n>[\w']+)/, FUNCTION], [/^[ \t]*class\s+(?:virtual\s+)?(?<n>\w+)/, CLASS], [/^[ \t]*(?:fun|datatype|structure|signature|functor)\s+(?<n>[\w']+)/, FUNCTION]],
  },
  fsharp: {
    group: "fsharp", line: ["//"], block: [["(*", "*)"]], strings: `"`,
    defs: [[/^[ \t]*(?:let|and)\s+(?:(?:rec|inline|mutable|private|internal|public)\s+)*(?<n>[A-Za-z_][\w']*)/, FUNCTION], [/^[ \t]*(?:type|and)\s+(?:(?:private|internal|public)\s+)?(?<n>[A-Z]\w*)/, TYPE], [/^[ \t]*(?:module|namespace)\s+(?:(?:rec|private|internal|public|global)\s+)*(?:\w+\.)*(?<n>\w+)/, MODULE], [/^[ \t]*(?:(?:static|abstract|override|default)\s+)*(?:member|override|abstract|default)\s+(?:(?:inline|private|internal|public)\s+)*(?:\w+\.)?(?<n>\w+)/, KIND.method]],
  },
  nim: {
    group: "nim", ...HASH, strings: `"`,
    defs: [[/^[ \t]*(?:proc|func|method|iterator|template|macro|converter)\s+`?(?<n>\w+)/, FUNCTION], [/^\s+(?<n>[A-Z]\w*)\*?(?:\[[^\]]*\])?\s*(?:\{[^}]*\}\s*)?=\s*(?:ref\s+|ptr\s+)?(?:object|enum|tuple|distinct|concept)/, TYPE], [/^[ \t]*(?:var|let|const)\s+(?<n>\w+)/, VARIABLE]],
  },
  latex: { group: "tex", ...PERCENT, word: "\\\\?[A-Za-z@][\\w@:.-]*", escape: "\\", defs: texDefs() },
  tex: { group: "tex", ...PERCENT, word: "\\\\?[A-Za-z@][\\w@:.-]*", escape: "\\", defs: texDefs() },
  gdscript: {
    group: "gdscript", ...HASH,
    defs: [[/^[ \t]*(?:static\s+)?func\s+(?<n>\w+)/, FUNCTION], [/^[ \t]*(?:class_name|class)\s+(?<n>\w+)/, CLASS], [/^[ \t]*signal\s+(?<n>\w+)/, FUNCTION], [/^[ \t]*enum\s+(?<n>\w+)/, ENUM], [/^[ \t]*(?:@\w+(?:\([^)\n]*\))?\s+)*(?:static\s+)?var\s+(?<n>\w+)/, VARIABLE], [/^[ \t]*const\s+(?<n>\w+)/, CONSTANT], [/^[ \t]*for\s+(?<n>\w+)/, VARIABLE]],
  },
  fortran: {
    group: "fortran", ignoreCase: true, line: ["!"], strings: `"'`,
    defs: [[/^[ \t]*(?!end\b)(?:[\w*()=,][\w*()=, ]* )?(?:function|subroutine)\s+(?<n>\w+)/, FUNCTION], [/^[ \t]*(?:module(?!\s+procedure)|program|submodule\s*\([^)]*\))\s+(?<n>\w+)/, MODULE], [/^[ \t]*type\s*(?:,[^:\n]*)?(?:::)?\s+(?<n>\w+)[ \t]*$/, STRUCT], [/^[ \t]*interface\s+(?<n>\w+)/, INTERFACE], [/::\s*(?<n>\w+)/, VARIABLE]],
  },
  d: {
    group: "d", ...C_STYLE, block: [["/*", "*/"], ["/+", "+/"]],
    defs: [...cStyle(), [/^[ \t]*module\s+(?:\w+\.)*(?<n>\w+)/, MODULE], [/^[ \t]*(?:\w+\s+)*(?:class|struct|union|template|mixin\s+template)\s+(?<n>\w+)/, CLASS], [/^[ \t]*(?:\w+\s+)*interface\s+(?<n>\w+)/, INTERFACE], [/^[ \t]*(?:\w+\s+)*enum\s+(?<n>\w+)/, ENUM], [/^[ \t]*alias\s+(?<n>\w+)\s*=/, TYPE]],
  },
  "objective-cpp": {
    group: "objc", ...C_STYLE,
    defs: [...cStyle(), [/^[ \t]*@(?:interface|implementation)\s+(?<n>\w+)/, CLASS], [/^[ \t]*@protocol\s+(?<n>\w+)(?!.*;)/, INTERFACE], [/^[ \t]*[-+]\s*\([^)\n]*\)\s*(?<n>\w+)/, KIND.method], [/^[ \t]*@property\b[^\n;]*?(?<n>\w+)\s*;/, FIELD], [/^[ \t]*#\s*define\s+(?<n>\w+)/, CONSTANT], [/^[ \t]*typedef\b[^\n;]*?(?<n>\w+)\s*;/, TYPE], [/^[ \t]*(?:typedef\s+)?(?:struct|union|enum(?:\s+class)?|class)\s+(?<n>\w+)\s*[:{]/, STRUCT]],
  },
  cmake: {
    group: "cmake", ignoreCase: true, ...HASH, strings: `"`,
    defs: [[/^[ \t]*(?:function|macro)\s*\(\s*(?<n>\w+)/, FUNCTION], [/^[ \t]*(?:set|option)\s*\(\s*(?<n>\w+)/, VARIABLE], [/^[ \t]*(?:add_(?:library|executable|custom_target))\s*\(\s*(?<n>[\w.-]+)/, CLASS]],
  },
  makefile: {
    group: "makefile", ...HASH, strings: "", word: "[\\w.%-]+",
    defs: [[/^(?<n>[\w.%\/-]+)(?:[ \t]+[\w.%\/-]+)*[ \t]*::?(?!=)/, FUNCTION], [/^[ \t]*(?:export\s+|override\s+)*(?<n>[\w.-]+)\s*(?:[:?+!]|::)?=/, VARIABLE], [/^[ \t]*define\s+(?<n>[\w.-]+)/, FUNCTION]],
  },
  asm: { group: "asm", line: [";", "#", "//"], block: [["/*", "*/"]], strings: `"'`, word: "[.@$\\w?]+", defs: asmDefs() },
  mmixal: { group: "mmixal", line: ["%"], strings: `"`, defs: [[/^(?<n>[\w:]+)\s+(?:IS|GREG|LOC|BYTE|WYDE|TETRA|OCTA|[A-Z]{2,})\b/, FUNCTION]] },
  vhdl: {
    group: "vhdl", ignoreCase: true, line: ["--"], strings: `"`,
    defs: [[/^[ \t]*(?:entity|package(?:\s+body)?|configuration|component)\s+(?<n>\w+)/, CLASS], [/^[ \t]*architecture\s+(?<n>\w+)\s+of/, MODULE], [/^[ \t]*(?:pure\s+|impure\s+)?(?:function|procedure)\s+(?<n>\w+)/, FUNCTION], [/^[ \t]*(?<n>\w+)\s*:\s*(?:postponed\s+)?process\b/, FUNCTION], [/^[ \t]*(?:signal|shared\s+variable|variable|file)\s+(?<n>\w+)/, VARIABLE], [/^[ \t]*constant\s+(?<n>\w+)/, CONSTANT], [/^[ \t]*(?:type|subtype)\s+(?<n>\w+)/, TYPE], [/^[ \t]*(?<n>\w+)\s*:\s*(?:in|out|inout|buffer)\b/, FIELD]],
  },
  verilog: {
    group: "verilog", ...C_STYLE, strings: `"`,
    defs: [[/^[ \t]*(?:virtual\s+)?(?:module|macromodule|class|package|program|checker|primitive)\s+(?:automatic\s+)?(?<n>\w+)/, CLASS], [/^[ \t]*interface\s+(?!class\b)(?<n>\w+)/, INTERFACE], [/^[ \t]*(?:(?:virtual|static|local|protected|extern|pure)\s+)*(?:function|task)\b[^\n;(]*?(?<n>\w+)\s*[;(]/, FUNCTION], [/^[ \t]*(?:localparam|parameter)\b[^\n=;]*?(?<n>\w+)\s*=/, CONSTANT], [/^[ \t]*`define\s+(?<n>\w+)/, CONSTANT], [/^[ \t]*(?:(?:input|output|inout)\s+)?(?:wire|reg|logic|integer|bit|int|genvar)\b(?:\s*(?:signed|\[[^\]\n]*\]))*\s*(?<n>\w+)/, VARIABLE], [/^[ \t]*typedef\b[^\n]*?(?<n>\w+)\s*;/, TYPE]],
  },
  ada: {
    group: "ada", ignoreCase: true, line: ["--"], strings: `"`,
    defs: [[/^[ \t]*(?:overriding\s+|not\s+overriding\s+)?(?:function|procedure|entry)\s+(?<n>\w+)/, FUNCTION], [/^[ \t]*(?:package(?:\s+body)?|task(?:\s+(?:type|body))?|protected(?:\s+(?:type|body))?)\s+(?:\w+\.)*(?<n>\w+)/, MODULE], [/^[ \t]*(?:type|subtype)\s+(?<n>\w+)/, TYPE], [/^[ \t]*(?<n>\w+)\s*(?:,\s*\w+\s*)*:\s*(?!=)/, VARIABLE]],
  },
  pascal: {
    group: "pascal", ignoreCase: true, line: ["//"], block: [["{", "}"], ["(*", "*)"]], strings: `'`,
    defs: [[/^[ \t]*(?:class\s+)?(?:function|procedure|constructor|destructor|operator)\s+(?:\w+\.)*(?<n>\w+)/, FUNCTION], [/^[ \t]*(?:unit|program|library|package)\s+(?:\w+\.)*(?<n>\w+)/, MODULE], [/^[ \t]*(?<n>\w+)(?:<[^>\n]*>)?\s*=\s*(?:packed\s+)?(?:class|record|interface|object|set\s+of|array|\(|\^|type)/, CLASS], [/^[ \t]*property\s+(?<n>\w+)/, FIELD], [/^[ \t]*(?:var\s+|const\s+)?(?<n>\w+)\s*(?:,\s*\w+\s*)*:\s*(?!=)/, VARIABLE], [/^[ \t]*const\s+(?<n>\w+)\s*=/, CONSTANT]],
  },
  matlab: {
    group: "matlab", ...PERCENT, block: [["%{", "%}"]], strings: `"`,
    defs: [[/^[ \t]*function\s+(?:(?:\[[^\]\n]*\]|\w+)\s*=\s*)?(?:\w+\.)*(?<n>\w+)/, FUNCTION], [/^[ \t]*classdef\s+(?:\([^)\n]*\)\s*)?(?<n>\w+)/, CLASS], [/^[ \t]*(?<n>\w+)\s*(?:\([^)\n]*\))?\s*=(?!=)/, VARIABLE]],
  },
  coffeescript: {
    group: "coffeescript", ...HASH, block: [["###", "###"]],
    defs: [[/^[ \t]*class\s+(?:\w+\.)*(?<n>\w+)/, CLASS], [/^[ \t]*@?(?<n>[$\w]+)\s*[:=]\s*(?:\([^)\n]*\)\s*)?[-=]>/, FUNCTION], [/^[ \t]*(?<n>[$\w]+)\s*=(?!=)/, VARIABLE]],
  },
  forth: { group: "forth", line: ["\\ "], block: [["( ", ")"]], strings: "", word: "\\S+", ignoreCase: true, defs: [[/^[ \t]*:\s+(?<n>\S+)/, FUNCTION], [/\b(?:variable|2variable|constant|2constant|value|create|defer)\s+(?<n>\S+)/, VARIABLE]] },
  scheme: { group: "scheme", ...LISP, block: [["#|", "|#"]], defs: [[/\(define(?:-\w+)*\s+\(+(?<n>[^\s()]+)/, FUNCTION], [/\(define-(?:record-type|syntax|class|struct)\s+\(?(?<n>[^\s()]+)/, TYPE], [/\((?:define|struct)\s+(?<n>[^\s()]+)/, VARIABLE]] },
  commonlisp: { group: "lisp", ...LISP, ignoreCase: true, block: [["#|", "|#"]], defs: [[/\((?:defun|defmacro|defmethod|defgeneric)\s+(?<n>[^\s()]+)/, FUNCTION], [/\((?:defclass|defstruct|deftype|define-condition)\s+\(?(?<n>[^\s()]+)/, CLASS], [/\((?:defvar|defparameter|defconstant|defcustom)\s+(?<n>[^\s()]+)/, VARIABLE], [/\(defpackage\s+[#:]*(?<n>[^\s()]+)/, MODULE]] },
  clojure: { group: "clojure", ...LISP, defs: [[/\((?:defn-?|defmacro|defmulti|defmethod|deftest)\s+(?:\^\S+\s+)*(?<n>[^\s()[\]]+)/, FUNCTION], [/\((?:defprotocol|definterface)\s+(?<n>\S+)/, INTERFACE], [/\((?:defrecord|deftype)\s+(?<n>\S+)/, CLASS], [/\((?:def|defonce)\s+(?:\^\S+\s+)*(?<n>[^\s()]+)/, VARIABLE], [/\(ns\s+(?:\^\S+\s+)*(?<n>[^\s()]+)/, MODULE]] },
  cobol: { group: "cobol", ignoreCase: true, line: ["*>"], strings: `"'`, word: "[A-Za-z0-9][\\w-]*", defs: [[/^.{0,7}\s*program-id\.\s*(?<n>[\w-]+)/, MODULE], [/^.{0,7}\s*(?<n>[\w-]+)\s+(?:section|division)\s*\./, CLASS], [/^(?:.{6} | {7,10})(?<n>[A-Za-z0-9][\w-]*)\s*\.[ \t]*$/, FUNCTION], [/^.{0,7}\s*(?:0[1-9]|[1-4]\d|66|77|88)\s+(?<n>[\w-]+)/, VARIABLE]] },
  typst: { group: "typst", ...C_STYLE, strings: `"`, word: "[\\p{L}_][\\p{L}\\p{N}_-]*", defs: [[/#?\blet\s+(?<n>[\w-]+)\s*\(/, FUNCTION], [/#?\blet\s+(?<n>[\w-]+)/, VARIABLE], [/^(?:=+)\s+(?<n>[^\n]+)/, MODULE], [/<(?<n>[\w:.-]+)>/, CONSTANT]] },
  gleam: { group: "gleam", line: ["//"], strings: `"`, defs: [[/^[ \t]*(?:pub\s+)?fn\s+(?<n>\w+)/, FUNCTION], [/^[ \t]*(?:pub\s+)?(?:opaque\s+)?type\s+(?<n>\w+)/, TYPE], [/^[ \t]*(?:pub\s+)?const\s+(?<n>\w+)/, CONSTANT], [/^[ \t]*let\s+(?:assert\s+)?(?<n>\w+)/, VARIABLE]] },
  nix: { group: "nix", ...HASH, block: [["/*", "*/"]], strings: `"`, word: "[A-Za-z_][\\w'-]*", defs: [[/^[ \t]*(?:[\w'-]+\.)*(?<n>[A-Za-z_][\w'-]*)\s*=\s*(?:\{[^}\n]*\}\s*:|\w+\s*:)/, FUNCTION], [/^[ \t]*(?:[\w'-]+\.)*(?<n>[A-Za-z_][\w'-]*)\s*=(?!=)/, FIELD]] },
  fish: { group: "fish", ...HASH, word: "[\\w-]+", defs: [[/^[ \t]*function\s+(?<n>[\w-]+)/, FUNCTION], [/^[ \t]*set\s+(?:-\S+\s+)*(?<n>\w+)/, VARIABLE], [/^[ \t]*for\s+(?<n>\w+)\s+in/, VARIABLE]] },
  proto: { group: "proto", ...C_STYLE, defs: [[/^[ \t]*message\s+(?<n>\w+)/, STRUCT], [/^[ \t]*enum\s+(?<n>\w+)/, ENUM], [/^[ \t]*service\s+(?<n>\w+)/, INTERFACE], [/^[ \t]*rpc\s+(?<n>\w+)/, KIND.method], [/^[ \t]*(?:repeated\s+|optional\s+|required\s+)?(?:map\s*<[^>\n]*>|[\w.]+)\s+(?<n>\w+)\s*=\s*\d+/, FIELD], [/^[ \t]*package\s+(?<n>[\w.]+)/, MODULE]] },
  restructuredtext: { group: "rst", ignoreCase: true, line: [], strings: "", word: "[\\p{L}\\p{N}](?:[\\p{L}\\p{N}_.+-]*[\\p{L}\\p{N}])?", defs: [[/^(?<n>\S[^\n]*)\n([=\-~^"'`#*+.:_])\2{2,}[ \t]*$/, MODULE], [/^[ \t]*\.\. _(?<n>[^:\n]+):/, CONSTANT], [/^[ \t]*\.\. \|(?<n>[^|\n]+)\|/, CONSTANT], [/^[ \t]*\.\. \[(?<n>[^\]\n]+)\]/, CONSTANT]] },
  julia: { group: "julia", ...HASH, block: [["#=", "=#"]], strings: `"`, word: "[\\p{L}_][\\p{L}\\p{N}_!]*", defs: [[/^[ \t]*(?:@\w+\s+)*(?:function|macro)\s+(?:\w+\.)*(?<n>[\p{L}_][\p{L}\p{N}_!]*)/u, FUNCTION], [/^[ \t]*(?:\w+\.)*(?<n>[\p{L}_][\p{L}\p{N}_!]*)\([^\n]*\)\s*(?:::[^=\n]+)?=(?!=)/u, FUNCTION], [/^[ \t]*(?:mutable\s+)?struct\s+(?<n>\w+)/, STRUCT], [/^[ \t]*(?:abstract|primitive)\s+type\s+(?<n>\w+)/, TYPE], [/^[ \t]*(?:bare)?module\s+(?<n>\w+)/, MODULE], [/^[ \t]*(?:const\s+|global\s+|local\s+)?(?<n>[\p{L}_][\p{L}\p{N}_!]*)\s*=(?!=)/u, VARIABLE]] },
  glsl: { group: "glsl", ...C_STYLE, defs: [...cStyle(), [/^[ \t]*struct\s+(?<n>\w+)/, STRUCT], [/^[ \t]*#\s*define\s+(?<n>\w+)/, CONSTANT], [/^[ \t]*(?:layout\s*\([^)\n]*\)\s*)?(?:(?:uniform|in|out|inout|varying|attribute|const|flat|buffer|shared)\s+)+(?:(?:highp|mediump|lowp)\s+)?\w+\s+(?<n>\w+)/, VARIABLE]] },
  wgsl: { group: "wgsl", ...C_STYLE, defs: [[/^[ \t]*(?:@\w+(?:\([^)\n]*\))?\s*)*fn\s+(?<n>\w+)/, FUNCTION], [/^[ \t]*struct\s+(?<n>\w+)/, STRUCT], [/^[ \t]*alias\s+(?<n>\w+)/, TYPE], [/^[ \t]*(?:@\w+(?:\([^)\n]*\))?\s*)*(?:var(?:<[^>\n]*>)?|let|const|override)\s+(?<n>\w+)/, VARIABLE]] },
};

function cStyle() {
  // `type name(...)` that does not end in a semicolon, and `type name =`
  return [
    [/^[ \t]*(?!(?:return|else|new|delete|throw|case|goto|typedef|if|for|while|switch)\b)(?:[\w:<>,[\]]+[ \t*&]+)+(?<n>[A-Za-z_]\w*)[ \t]*\([^;{}]{0,500}\)[^;{}()=]{0,200}\{/, FUNCTION],
    [/^[ \t]*(?!(?:return|else|new|delete|throw|case|goto|typedef)\b)(?:[\w:<>,[\]]+[ \t*&]+)+(?<n>[A-Za-z_]\w*)[ \t]*(?:\[[^\]\n]*\][ \t]*)*[=;]/, VARIABLE],
  ];
}
function texDefs() {
  return [
    [/\\(?:part|chapter|section|subsection|subsubsection|paragraph)\*?(?:\[[^\]\n]*\])?\{(?<n>[^}\n]+)\}/, MODULE],
    [/\\label\{(?<n>[^}\n]+)\}/, CONSTANT], [/\\bibitem(?:\[[^\]\n]*\])?\{(?<n>[^}\n]+)\}/, CONSTANT],
    [/\\(?:(?:re)?newcommand|providecommand|DeclareMathOperator)\*?\{?(?<n>\\[A-Za-z@]+)/, FUNCTION],
    [/\\(?:[gex]?def|let)\s*(?<n>\\[A-Za-z@]+)/, FUNCTION], [/\\(?:re)?newenvironment\*?\{(?<n>[^}\n]+)\}/, TYPE],
  ];
}
function asmDefs() {
  return [
    [/^[ \t]*(?<n>[.@$\w?]+)\s*:(?!=)/, FUNCTION], [/^[ \t]*(?<n>[\w@$?]+)\s+(?:proc|macro)\b/i, FUNCTION], [/^[ \t]*%?(?:\.macro|macro)\s+(?<n>\w+)/i, FUNCTION],
    [/^[ \t]*(?<n>[\w@$?]+)\s+(?:equ|=|db|dw|dd|dq|dt|resb|resw|resd|resq|byte|word|dword|qword)\b/i, VARIABLE], [/^[ \t]*(?<n>[\w@$?]+)\s+struc?t?\b/i, STRUCT], [/^[ \t]*%define\s+(?<n>\w+)/i, CONSTANT],
  ];
}

/** The comments and strings of a text, as `[start, end]`. */
function quietIn(text, { line = [], block = [], strings = "", escape = "\\", pod }) {
  const quote = (s) => s.replace(/[.*+?^${}()|[\]\\/]/g, "\\$&");
  const parts = [
    ...(pod ? ["^=[a-z][^]*?(?:^=cut[^\\n]*|(?![^]))"] : []),
    ...block.map(([a, b]) => `${quote(a)}[^]*?(?:${quote(b)}|(?![^]))`),
    // a character with the escape before it starts nothing
    ...(line.length ? [`(?<!${quote(escape)})(?:${line.map(quote).join("|")})[^\\n]*`] : []),
    ...[...strings].map((q) => `${q}(?:\\\\[^\\n]|[^\\\\${q}\\n])*${q}`),
  ];
  if (!parts.length) return [];
  return [...text.matchAll(new RegExp(parts.join("|"), "gm"))].map((m) => [m.index, m.index + m[0].length]);
}

/** Lines that nobody wrote: looking for definitions in them would take long. */
const TOO_LONG = /[^\n]{1000,}/g;
/** An expression whose spaces end with the line: its time is bounded by the line's length. */
const inLine = ({ source }) => source.replace(/\\s(?=[*+])/g, "[ \\t]");

export function reader(id) {
  const spec = WORDS[id];
  const flags = `gm${spec.ignoreCase ? "i" : ""}`;
  const defs = spec.defs.map(([e, kind]) => [new RegExp(inLine(e), flags + (e.flags.includes("i") && !spec.ignoreCase ? "i" : "") + (e.unicode ? "u" : "")), kind]);
  const word = new RegExp(spec.word ?? "[\\p{L}_][\\p{L}\\p{N}_]*", "gu");
  return {
    keywords: [],
    word: word.source,
    read(text, wanted) {
      const quiet = quietIn(text, spec);
      // the same text without them, so that positions stay the same
      let bare = "", at = 0;
      for (const [start, end] of quiet) {
        bare += text.slice(at, start) + text.slice(start, end).replace(/[^\r\n]/g, " ");
        at = end;
      }
      bare += text.slice(at);
      const lines = bare.replace(TOO_LONG, (line) => "\u0001".repeat(line.length));
      const found = new Map();
      for (const [expression, kind] of defs) {
        for (const m of lines.matchAll(expression)) {
          const name = m.groups.n.trim();
          const start = m.index + m[0].lastIndexOf(m.groups.n);
          if (name && !found.has(start)) found.set(start, { name, kind, at: start, to: start + name.length, start: m.index + (m[0].length - m[0].trimStart().length), end: m.index + m[0].length });
        }
      }
      const all = [...found.values()].sort((a, b) => a.start - b.start);
      extend(text, all);
      const ids = wanted ? [...bare.matchAll(word)].map((m) => ({ name: m[0], at: m.index, to: m.index + m[0].length })) : [];
      return { defs: all, ids, quiet };
    },
  };
}

/** Without a parser, a function ends before the next definition that is not further in. */
function extend(text, defs) {
  const indent = (d) => d.start - (text.lastIndexOf("\n", d.start - 1) + 1);
  const LONG = new Set([KIND.function, KIND.method, KIND.class, KIND.module, KIND.struct, KIND.interface, KIND.enum, KIND.type]);
  const open = [];
  for (const d of defs) {
    const further = indent(d);
    while (open.length && open.at(-1).further >= further) {
      const { d: last } = open.pop();
      let end = d.start;
      while (end > last.end && /\s/.test(text[end - 1])) end--;
      last.end = Math.max(last.end, end);
    }
    if (LONG.has(d.kind)) open.push({ d, further });
  }
  for (const { d } of open) d.end = Math.max(d.end, text.trimEnd().length);
}
