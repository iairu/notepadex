// HTML, with the CSS of its <style> elements: the language services of
// Visual Studio Code's HTML server. Classes and ids lead to the style sheets
// of the opened folder (names.mjs). Scripts are left alone (that needs the
// TypeScript compiler, ten times the size of everything here).

import { getCSSLanguageService } from "vscode-css-languageservice";
import { getLanguageService, TokenType } from "vscode-html-languageservice";
import { TextDocument } from "vscode-languageserver-textdocument";
import { describeName, namesToComplete } from "./css.mjs";
import { defined, definitions, ENDINGS, fileName, nameAt, namesIn, references } from "./names.mjs";
import { ending, Project } from "./project.mjs";
import { CLIENT, links, serve, wholeRange } from "./server.mjs";

const START = { line: 0, character: 0 };
const CLASS = 7; // LSP's completion item kind

/** The class or id being typed at `offset`: what it is and where it begins. */
function typedName(text, offset) {
  const from = text.lastIndexOf("<", offset - 1);
  const tag = text.slice(from, offset);
  const m = from >= 0 && /\s(class|id)\s*=\s*(?:"([^"]*)|'([^']*))$/i.exec(tag);
  if (!m) return null;
  const value = m[2] ?? m[3];
  return { kind: m[1].toLowerCase(), typed: /\S*$/.exec(value)[0].length };
}

/** The offsets of the text inside the <style> elements that hold CSS. */
export function styleRegions(service, text) {
  const regions = [];
  const scanner = service.createScanner(text);
  let tag = "";
  let attribute = "";
  let css = true;
  for (let token = scanner.scan(); token !== TokenType.EOS; token = scanner.scan()) {
    switch (token) {
      case TokenType.StartTag:
        tag = scanner.getTokenText().toLowerCase();
        css = true;
        break;
      case TokenType.AttributeName:
        attribute = scanner.getTokenText().toLowerCase();
        break;
      case TokenType.AttributeValue:
        if (tag === "style" && (attribute === "type" || attribute === "lang")) {
          css = /^["']?(text\/)?css["']?$/i.test(scanner.getTokenText());
        }
        break;
      case TokenType.Styles:
        if (css) regions.push({ start: scanner.getTokenOffset(), end: scanner.getTokenEnd() });
        break;
    }
  }
  return regions;
}

export function create(host) {
  const project = new Project(host, (uri) => ENDINGS.has(ending(uri)));
  const options = { clientCapabilities: CLIENT, fileSystemProvider: project.fileSystem };
  const html = getLanguageService(options);
  const css = getCSSLanguageService(options);
  const context = links(host);
  let settings = {};

  // the parsed document, and its style sheets as one CSS document of the
  // same length: everything else is blank, so that positions stay the same
  const parsed = new WeakMap();
  const parse = (document) => {
    const known = parsed.get(document);
    if (known?.version === document.version) return known;
    const text = document.getText();
    const regions = styleRegions(html, text);
    let sheetText = "";
    let at = 0;
    for (const { start, end } of regions) {
      sheetText += text.slice(at, start).replace(/[^\r\n]/g, " ") + text.slice(start, end);
      at = end;
    }
    sheetText += text.slice(at).replace(/[^\r\n]/g, " ");
    const styles = TextDocument.create(document.uri, "css", document.version, sheetText);
    const made = {
      version: document.version,
      page: html.parseHTMLDocument(document),
      regions,
      styles,
      sheet: css.parseStylesheet(styles),
    };
    parsed.set(document, made);
    return made;
  };
  /** Asks the CSS service inside a <style> element, else the HTML one. */
  const either = (inCss, inHtml) => async (d, p) => {
    await project.ready();
    const made = parse(d);
    const offset = d.offsetAt(p.position);
    const styled = made.regions.some((r) => r.start <= offset && offset <= r.end);
    return styled ? inCss(made, p, d) : inHtml(d, p, made.page);
  };
  /** The classes and ids of the style sheets, inside `class="..."`. */
  const classNames = (d, position) => {
    const offset = d.offsetAt(position);
    const at = typedName(d.getText(), offset);
    if (!at) return [];
    const range = { start: d.positionAt(offset - at.typed), end: position };
    const names = new Map(defined(project, at.kind, d));
    for (const n of namesIn(d)) if (n.def && n.kind === at.kind) names.set(n.name, { d, n });
    return [...names].map(([name, where]) => ({
      label: name,
      kind: CLASS,
      detail: fileName(where.d.uri),
      textEdit: { range, newText: name },
    }));
  };
  /** The file that the address at `position` leads to. */
  const linked = (d, position) => {
    const at = d.offsetAt(position);
    const link = html.findDocumentLinks(d, context).find(
      ({ range }) => d.offsetAt(range.start) <= at && at <= d.offsetAt(range.end),
    );
    const uri = link?.target?.replace(/[?#].*$/, "");
    return uri && project.has(uri) ? { uri, range: { start: START, end: START } } : null;
  };
  /** The uses of the name at the position of `p`, in every file. */
  const named = (d, p) => {
    const name = nameAt(d, p.position);
    const found = name && references(project, d, name, p.context?.includeDeclaration !== false);
    return found?.length ? found : null;
  };
  const format = (d, range, options) =>
    html.format(d, range, { wrapLineLength: 120, ...settings.html?.format, ...options });
  return {
    capabilities: {
      completionProvider: { triggerCharacters: [".", ":", "<", '"', "=", "/"] },
      hoverProvider: true,
      documentSymbolProvider: true,
      documentHighlightProvider: true,
      documentLinkProvider: {},
      definitionProvider: true,
      referencesProvider: true,
      renameProvider: true,
      documentFormattingProvider: true,
      documentRangeFormattingProvider: true,
      foldingRangeProvider: true,
      selectionRangeProvider: true,
    },
    configure(all) {
      settings = all;
      css.configure(all.css);
    },
    validate(document) {
      const { regions, styles, sheet } = parse(document);
      if (!regions.length || settings.html?.validate?.styles === false) return [];
      return css.doValidation(styles, sheet);
    },
    requests: {
      "textDocument/completion": either(
        async (m, p) => {
          const list = await css.doComplete2(m.styles, p.position, m.sheet, context);
          list.items.push(...namesToComplete(project, m.styles, p.position));
          return list;
        },
        async (d, p, page) => {
          const list = await html.doComplete2(d, p.position, page, context, settings.html?.suggest);
          list.items.push(...classNames(d, p.position));
          return list;
        },
      ),
      "textDocument/hover": either(
        (m, p) =>
          describeName(project, m.styles, p.position) ?? css.doHover(m.styles, p.position, m.sheet),
        (d, p, page) => html.doHover(d, p.position, page),
      ),
      "textDocument/documentHighlight": either(
        (m, p) => css.findDocumentHighlights(m.styles, p.position, m.sheet),
        (d, p, page) => html.findDocumentHighlights(d, p.position, page),
      ),
      "textDocument/definition": either(
        (m, p, d) => {
          const name = nameAt(d, p.position);
          const found = name && definitions(project, d, name);
          return found?.length ? found : css.findDefinition(m.styles, p.position, m.sheet);
        },
        (d, p) => {
          const file = linked(d, p.position);
          if (file) return file;
          const name = nameAt(d, p.position);
          return name && definitions(project, d, name);
        },
      ),
      "textDocument/references": either(
        (m, p, d) =>
          named(d, p) ?? css.findReferences(m.styles, p.position, m.sheet),
        (d, p, page) =>
          named(d, p) ??
          html
            .findDocumentHighlights(d, p.position, page)
            .map(({ range }) => ({ uri: d.uri, range })),
      ),
      "textDocument/rename": either(
        (m, p) => css.doRename(m.styles, p.position, p.newName, m.sheet),
        (d, p, page) => html.doRename(d, p.position, p.newName, page),
      ),
      "textDocument/documentSymbol": (d) => html.findDocumentSymbols2(d, parse(d).page),
      "textDocument/documentLink": (d) => html.findDocumentLinks(d, context),
      "textDocument/formatting": (d, p) => format(d, wholeRange(d), p.options),
      "textDocument/rangeFormatting": (d, p) => format(d, p.range, p.options),
      "textDocument/foldingRange": (d) => {
        const { regions, styles } = parse(d);
        const inner = regions.length ? css.getFoldingRanges(styles) : [];
        return [...html.getFoldingRanges(d), ...inner];
      },
      "textDocument/selectionRange": (d, p) => html.getSelectionRanges(d, p.positions),
    },
  };
}

if (globalThis.WorkerGlobalScope) serve(create);
