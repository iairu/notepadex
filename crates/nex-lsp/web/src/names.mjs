// The names that style sheets and pages share: which classes, ids, custom
// properties, variables and mixins a file defines, and where it uses them.
// The language services know one file at a time; this connects the files.

/** At-rules, which Less writes like its variables. */
const AT_RULES = new Set(
  ("charset container counter-style document font-face font-feature-values import keyframes layer media " +
    "namespace page plugin property scope starting-style supports view-transition viewport").split(" "),
);
const STYLES = new Set(["css", "scss", "less"]);
const MARKUP = new Set(["html", "php", "vue", "svelte", "asp", "jsp", "javascriptreact", "typescriptreact"]);
/** The files whose names are looked at. */
export const ENDINGS = new Set(["css", "scss", "less", "html", "htm", "xhtml", "php", "vue", "svelte", "jsx", "tsx"]);

const blank = (s) => s.replace(/[^\r\n]/g, " ");

/** The text of a style sheet without comments and strings, of the same length. */
function plain(text, language) {
  const line = language === "css" ? "" : "|(?<![:\\w])\\/\\/[^\\r\\n]*";
  const what = new RegExp(`\\/\\*[^]*?(?:\\*\\/|$)|"(?:[^"\\\\\\r\\n]|\\\\.)*"|'(?:[^'\\\\\\r\\n]|\\\\.)*'${line}`, "g");
  return text.replace(what, blank);
}

/** The names in a style sheet: `{ kind, name, start, end, def, top }`. */
function namesInStyles(source, language, offset, out) {
  const text = plain(source, language);
  // braces and parentheses open before each place that is asked for, in order
  let at = 0;
  let braces = 0;
  let parens = 0;
  const depth = (to) => {
    for (; at < to; at++) {
      const c = text[at];
      if (c === "{") braces++;
      else if (c === "}") braces--;
      else if (c === "(") parens++;
      else if (c === ")") parens--;
    }
  };
  const add = (kind, name, start, def, top = true) =>
    out.push({ kind, name, start: offset + start, end: offset + start + name.length, def, top });
  // custom properties and variables
  const words = /--[\w-]+|(?<![\w-])\$[\w-]+|(?<![\w@-])@[\w-]+|@\{([\w-]+)\}/g;
  for (const m of text.matchAll(words)) {
    const [word] = m;
    depth(m.index);
    const defines = /^\s*:/.test(text.slice(m.index + word.length, m.index + word.length + 40)) && parens === 0;
    if (word.startsWith("--")) add("property", word, m.index, defines);
    else if (word[0] === "$") {
      if (language === "scss") add("variable", word, m.index, defines, braces === 0);
    } else if (language === "less" && !AT_RULES.has(word.slice(1)) && !m[1]) {
      add("variable", word, m.index, defines, braces === 0);
    }
  }
  if (language === "scss") {
    for (const m of text.matchAll(/@(mixin|include|function)\s+(?:[\w-]+\.)?([\w-]+)/g)) {
      const kind = m[1] === "function" ? "function" : "mixin";
      add(kind, m[2], m.index + m[0].length - m[2].length, m[1] !== "include");
    }
    for (const m of text.matchAll(/(?<![\w@-])([\w-]+)\(/g)) {
      const before = text.slice(Math.max(0, m.index - 40), m.index);
      if (!/@(mixin|include|function)\s+([\w-]+\.)?$/.test(before)) add("function", m[1], m.index, false);
    }
    for (const m of text.matchAll(/(?<![\w%)])%[a-zA-Z_][\w-]*/g)) {
      const extend = /@extend\s+$/.test(text.slice(Math.max(0, m.index - 20), m.index));
      add("placeholder", m[0], m.index, !extend);
    }
  }
  for (const m of text.matchAll(/@(?:-\w+-)?keyframes\s+([\w-]+)/g)) {
    add("animation", m[1], m.index + m[0].length - m[1].length, true);
  }
  for (const m of text.matchAll(/(?<![\w-])animation(?:-name)?\s*:([^;{}]*)/g)) {
    const from = m.index + m[0].length - m[1].length;
    for (const w of m[1].matchAll(/(?<![\w$@.-])[a-zA-Z_][\w-]*/g)) add("animation", w[0], from + w.index, false);
  }
  // classes and ids: in what stands before a `{`
  for (const m of text.matchAll(/([^{};]*)([{};]|$)/g)) {
    if (!m[0]) break;
    const extend = /^\s*@extend\b/.test(m[1]);
    if (!extend && (m[2] !== "{" || /^\s*@(?!at-root|nest)/.test(m[1]))) continue;
    for (const s of m[1].matchAll(/([.#])(-?[_a-zA-Z\u0080-\uffff][\w\u0080-\uffff-]*)/g)) {
      add(s[1] === "." ? "class" : "id", s[2], m.index + s.index + 1, !extend);
    }
  }
}

/** The classes and ids that the tags of a page name, and what its styles do. */
function namesInMarkup(text, out) {
  for (const m of text.matchAll(/<style\b([^>]*)>([^]*?)(?:<\/style|$)/gi)) {
    const language = /\blang=["']?(scss|less)/.exec(m[1])?.[1] ?? "css";
    namesInStyles(m[2], language, m.index + 7 + m[1].length, out);
  }
  const attribute = /(?<=[\s"'])(class|className|id|for|htmlFor|style)\s*=\s*(?:"([^"]*)"|'([^']*)'|\{\s*["'`]([^"'`]*)["'`]\s*\})/g;
  for (const m of text.matchAll(attribute)) {
    const value = m[2] ?? m[3] ?? m[4];
    const from = m.index + m[0].lastIndexOf(value);
    if (m[1] === "style") {
      for (const w of value.matchAll(/--[\w-]+/g)) {
        const def = /^\s*:/.test(value.slice(w.index + w[0].length));
        out.push({ kind: "property", name: w[0], start: from + w.index, end: from + w.index + w[0].length, def, top: true });
      }
      continue;
    }
    const kind = m[1].startsWith("class") ? "class" : "id";
    for (const w of value.matchAll(/[^\s{}$<>]+/g)) {
      out.push({ kind, name: w[0], start: from + w.index, end: from + w.index + w[0].length, def: false, top: true });
    }
  }
}

const read = new WeakMap();

/** The names in `document`, in no order. */
export function namesIn(document) {
  const known = read.get(document);
  if (known?.version === document.version) return known.names;
  const names = [];
  const text = document.getText();
  if (STYLES.has(document.languageId)) namesInStyles(text, document.languageId, 0, names);
  else if (MARKUP.has(document.languageId)) namesInMarkup(text, names);
  read.set(document, { version: document.version, names });
  return names;
}

/** The name at `position` of `document`. */
export function nameAt(document, position) {
  const at = document.offsetAt(position);
  const found = namesIn(document).filter((n) => n.start <= at && at <= n.end);
  // `lighten(` may be a function of the language: a name with a definition first
  return found.find((n) => n.def) ?? found[0];
}

const location = (document, n) => ({
  uri: document.uri,
  range: { start: document.positionAt(n.start), end: document.positionAt(n.end) },
});

/** Whether a name means the same in every file. */
function shared(document, name) {
  if (name.kind !== "variable") return true;
  // one that is set inside a rule belongs to that rule
  const defs = namesIn(document).filter((n) => n.def && n.kind === "variable" && n.name === name.name);
  return !defs.some((n) => !n.top);
}

/** Where `name` of `document` is defined; null if only the file itself matters. */
export function definitions(project, document, name) {
  if (!shared(document, name)) return null;
  return occurrences(project, name).filter(({ n }) => n.def && n.top).map(({ d, n }) => location(d, n));
}

/** Every place that means `name` of `document`; null as in `definitions`. */
export function references(project, document, name, withDefinitions = true) {
  if (!shared(document, name)) return null;
  const all = occurrences(project, name);
  // functions and animations that no file defines are the language's
  if (/^(function|animation|mixin)$/.test(name.kind) && !all.some(({ n }) => n.def)) return null;
  return all.filter(({ n }) => withDefinitions || !n.def).map(({ d, n }) => location(d, n));
}

function occurrences(project, { kind, name }) {
  const out = [];
  for (const d of project.all()) {
    for (const n of namesIn(d)) if (n.kind === kind && n.name === name) out.push({ d, n });
  }
  return out;
}

/** The names of `kind` that other files than `document` define: name -> `{ d, n }`. */
export function defined(project, kind, document) {
  const out = new Map();
  for (const d of project.all()) {
    if (d === document) continue;
    for (const n of namesIn(d)) if (n.def && n.top && n.kind === kind && !out.has(n.name)) out.set(n.name, { d, n });
  }
  return out;
}

/** What a property or variable is set to where it is defined. */
export function valueOf({ d, n }) {
  return /^\s*:\s*([^;{}]*)/.exec(d.getText().slice(n.end, n.end + 300))?.[1].trim() ?? "";
}

/** The file name in a URI. */
export const fileName = (uri) => decodeURIComponent(uri.slice(uri.lastIndexOf("/") + 1));
