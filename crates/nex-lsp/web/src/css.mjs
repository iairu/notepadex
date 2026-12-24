// CSS, SCSS and Less: the language service of Visual Studio Code's CSS
// server. Names that are defined in other files of the opened folder are
// found by names.mjs.

import {
  getCSSLanguageService,
  getLESSLanguageService,
  getSCSSLanguageService,
} from "vscode-css-languageservice";
import { defined, definitions, ENDINGS, fileName, nameAt, namesIn, references, valueOf } from "./names.mjs";
import { ending, Project } from "./project.mjs";
import { CLIENT, links, serve } from "./server.mjs";

const before = (a, b) => a.line < b.line || (a.line === b.line && a.character < b.character);
const START = { line: 0, character: 0 };
const overlaps = (a, b) => !before(a.end, b.start) && !before(b.end, a.start);

const inside = (r, p) => !before(p, r.start) && !before(r.end, p);
/** The kinds of names that are renamed in every file. A class is also in what a server writes. */
const RENAMED = new Set(["property", "variable", "mixin", "function", "placeholder"]);
/** LSP's completion item kinds. */
const KIND = { function: 3, variable: 6 };

/** Names of other files that fit where `position` is, as completions. */
export function namesToComplete(project, document, position) {
  const start = { line: position.line, character: 0 };
  const line = document.getText({ start, end: position });
  const language = document.languageId;
  const patterns = [
    [/(?<![\w-])--[\w-]*$/, "property"],
    [/var\(\s*()$/, "property"],
    language === "scss" && [/\$[\w-]*$/, "variable"],
    language === "less" && [/@[\w-]*$/, "variable"],
    language === "scss" && [/@include\s+([\w-]*)$/, "mixin"],
    language === "scss" && [/@extend\s+(%[\w-]*)$/, "placeholder"],
  ];
  for (const pattern of patterns) {
    const m = pattern && pattern[0].exec(line);
    if (!m) continue;
    const typed = (m[1] ?? m[0]).length;
    const range = { start: { line: position.line, character: position.character - typed }, end: position };
    const own = new Set(namesIn(document).filter((n) => n.def).map((n) => n.name));
    return [...defined(project, pattern[1], document)]
      .filter(([name]) => !own.has(name))
      .map(([name, at]) => ({
        label: name,
        kind: pattern[1] === "mixin" ? KIND.function : KIND.variable,
        detail: fileName(at.d.uri),
        documentation: valueOf(at) || undefined,
        textEdit: { range, newText: name },
      }));
  }
  return [];
}

/** What a hover over a name says that another file, or this one, defines. */
export function describeName(project, document, position) {
  const name = nameAt(document, position);
  if (name?.kind !== "property" && name?.kind !== "variable") return null;
  const lines = [];
  for (const d of project.all()) {
    for (const n of namesIn(d)) {
      if (!n.def || n.kind !== name.kind || n.name !== name.name || lines.length >= 12) continue;
      const where = `${fileName(d.uri)}:${d.positionAt(n.start).line + 1}`;
      lines.push(`${n.name}: ${valueOf({ d, n })}  (${where})`);
    }
  }
  if (!lines.length) return null;
  const range = { start: document.positionAt(name.start), end: document.positionAt(name.end) };
  return { contents: { kind: "plaintext", value: lines.join("\n") }, range };
}

export function create(host) {
  const project = new Project(host, (uri) => ENDINGS.has(ending(uri)));
  const options = { clientCapabilities: CLIENT, fileSystemProvider: project.fileSystem };
  const services = {
    css: getCSSLanguageService(options),
    scss: getSCSSLanguageService(options),
    less: getLESSLanguageService(options),
  };
  const context = links(host);
  const language = (document) => (document.languageId in services ? document.languageId : "css");
  const of = (document) => services[language(document)];
  let settings = {};
  const parsed = new WeakMap();
  const parse = (document) => {
    const known = parsed.get(document);
    if (known?.version === document.version) return known.sheet;
    const sheet = of(document).parseStylesheet(document);
    parsed.set(document, { version: document.version, sheet });
    return sheet;
  };
  const format = (d, range, options) =>
    of(d).format(d, range, { ...settings[language(d)]?.format, ...options });
  return {
    capabilities: {
      completionProvider: { triggerCharacters: ["/", "-", ":"] },
      hoverProvider: true,
      documentSymbolProvider: true,
      documentHighlightProvider: true,
      documentLinkProvider: {},
      definitionProvider: true,
      referencesProvider: true,
      renameProvider: { prepareProvider: true },
      codeActionProvider: { codeActionKinds: ["quickfix"] },
      documentFormattingProvider: true,
      documentRangeFormattingProvider: true,
      foldingRangeProvider: true,
      selectionRangeProvider: true,
    },
    configure(all) {
      settings = all;
      for (const [name, service] of Object.entries(services)) service.configure(all[name]);
    },
    validate(document) {
      if (settings[language(document)]?.validate === false) return [];
      return of(document).doValidation(document, parse(document));
    },
    requests: {
      "textDocument/completion": async (d, p) => {
        await project.ready();
        const list = await of(d).doComplete2(d, p.position, parse(d), context);
        list.items.push(...namesToComplete(project, d, p.position));
        return list;
      },
      "textDocument/hover": async (d, p) => {
        await project.ready();
        return describeName(project, d, p.position) ?? of(d).doHover(d, p.position, parse(d));
      },
      "textDocument/documentSymbol": (d) => of(d).findDocumentSymbols2(d, parse(d)),
      "textDocument/documentHighlight": (d, p) =>
        of(d).findDocumentHighlights(d, p.position, parse(d)),
      "textDocument/documentLink": (d) => of(d).findDocumentLinks2(d, parse(d), context),
      "textDocument/definition": async (d, p) => {
        await project.ready();
        const file = (await of(d).findDocumentLinks2(d, parse(d), context)).find(
          (l) => l.target && inside(l.range, p.position),
        );
        if (file) return { uri: file.target, range: { start: START, end: START } };
        const name = nameAt(d, p.position);
        const found = name && definitions(project, d, name);
        return found?.length ? found : of(d).findDefinition(d, p.position, parse(d));
      },
      "textDocument/references": async (d, p) => {
        await project.ready();
        const name = nameAt(d, p.position);
        const found = name && references(project, d, name, p.context?.includeDeclaration !== false);
        return found?.length ? found : of(d).findReferences(d, p.position, parse(d));
      },
      "textDocument/prepareRename": (d, p) => of(d).prepareRename(d, p.position, parse(d)),
      "textDocument/rename": async (d, p) => {
        await project.ready();
        const name = nameAt(d, p.position);
        const found = name && RENAMED.has(name.kind) && references(project, d, name);
        if (!found || !found.length) return of(d).doRename(d, p.position, p.newName, parse(d));
        const changes = {};
        // the mark in front stays when only the name was typed
        const mark = /^(--|[$@%])/.exec(name.name)?.[0] ?? "";
        const newText = p.newName.startsWith(mark) ? p.newName : mark + p.newName;
        for (const { uri, range } of found) (changes[uri] ??= []).push({ range, newText });
        return { changes };
      },
      "textDocument/codeAction": (d, p) => {
        // the problems as found here: the fixes need their codes
        const diagnostics = of(d)
          .doValidation(d, parse(d))
          .filter((x) => overlaps(x.range, p.range));
        return of(d).doCodeActions2(d, p.range, { ...p.context, diagnostics }, parse(d));
      },
      "textDocument/formatting": (d, p) => format(d, undefined, p.options),
      "textDocument/rangeFormatting": (d, p) => format(d, p.range, p.options),
      "textDocument/foldingRange": (d) => of(d).getFoldingRanges(d),
      "textDocument/selectionRange": (d, p) => of(d).getSelectionRanges(d, p.positions, parse(d)),
    },
  };
}

if (globalThis.WorkerGlobalScope) serve(create);
