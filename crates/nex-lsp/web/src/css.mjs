// CSS, SCSS and Less: the language service of Visual Studio Code's CSS
// server.

import {
  getCSSLanguageService,
  getLESSLanguageService,
  getSCSSLanguageService,
} from "vscode-css-languageservice";
import { CLIENT, LINKS, serve } from "./server.mjs";

const before = (a, b) => a.line < b.line || (a.line === b.line && a.character < b.character);
const overlaps = (a, b) => !before(a.end, b.start) && !before(b.end, a.start);

export function create() {
  const services = {
    css: getCSSLanguageService({ clientCapabilities: CLIENT }),
    scss: getSCSSLanguageService({ clientCapabilities: CLIENT }),
    less: getLESSLanguageService({ clientCapabilities: CLIENT }),
  };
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
      "textDocument/completion": (d, p) => of(d).doComplete(d, p.position, parse(d)),
      "textDocument/hover": (d, p) => of(d).doHover(d, p.position, parse(d)),
      "textDocument/documentSymbol": (d) => of(d).findDocumentSymbols2(d, parse(d)),
      "textDocument/documentHighlight": (d, p) =>
        of(d).findDocumentHighlights(d, p.position, parse(d)),
      "textDocument/documentLink": (d) => of(d).findDocumentLinks2(d, parse(d), LINKS),
      "textDocument/definition": (d, p) => of(d).findDefinition(d, p.position, parse(d)),
      "textDocument/references": (d, p) => of(d).findReferences(d, p.position, parse(d)),
      "textDocument/prepareRename": (d, p) => of(d).prepareRename(d, p.position, parse(d)),
      "textDocument/rename": (d, p) => of(d).doRename(d, p.position, p.newName, parse(d)),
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
