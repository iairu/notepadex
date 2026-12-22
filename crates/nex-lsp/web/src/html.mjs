// HTML, with the CSS of its <style> elements: the language services of
// Visual Studio Code's HTML server. Scripts are left alone (that needs the
// TypeScript compiler, ten times the size of everything here).

import { getCSSLanguageService } from "vscode-css-languageservice";
import { getLanguageService, TokenType } from "vscode-html-languageservice";
import { TextDocument } from "vscode-languageserver-textdocument";
import { CLIENT, LINKS, serve, wholeRange } from "./server.mjs";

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

export function create() {
  const html = getLanguageService({ clientCapabilities: CLIENT });
  const css = getCSSLanguageService({ clientCapabilities: CLIENT });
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
  const either = (inCss, inHtml) => (d, p) => {
    const made = parse(d);
    const offset = d.offsetAt(p.position);
    const styled = made.regions.some((r) => r.start <= offset && offset <= r.end);
    return styled ? inCss(made, p) : inHtml(d, p, made.page);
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
        (m, p) => css.doComplete(m.styles, p.position, m.sheet),
        (d, p, page) => html.doComplete(d, p.position, page, settings.html?.suggest),
      ),
      "textDocument/hover": either(
        (m, p) => css.doHover(m.styles, p.position, m.sheet),
        (d, p, page) => html.doHover(d, p.position, page),
      ),
      "textDocument/documentHighlight": either(
        (m, p) => css.findDocumentHighlights(m.styles, p.position, m.sheet),
        (d, p, page) => html.findDocumentHighlights(d, p.position, page),
      ),
      "textDocument/definition": either(
        (m, p) => css.findDefinition(m.styles, p.position, m.sheet),
        () => null,
      ),
      "textDocument/references": either(
        (m, p) => css.findReferences(m.styles, p.position, m.sheet),
        (d, p, page) =>
          html
            .findDocumentHighlights(d, p.position, page)
            .map(({ range }) => ({ uri: d.uri, range })),
      ),
      "textDocument/rename": either(
        (m, p) => css.doRename(m.styles, p.position, p.newName, m.sheet),
        (d, p, page) => html.doRename(d, p.position, p.newName, page),
      ),
      "textDocument/documentSymbol": (d) => html.findDocumentSymbols2(d, parse(d).page),
      "textDocument/documentLink": (d) => html.findDocumentLinks(d, LINKS),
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
