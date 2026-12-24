// JSON: the language service of Visual Studio Code's JSON server.

import { getLanguageService } from "vscode-json-languageservice";
import { plain } from "./plain.mjs";
import { schemas, serve, wholeRange } from "./server.mjs";

export function create(host) {
  const service = getLanguageService(schemas(host, (uri) => service.resetSchema(uri)));
  let validate = true;
  // the parsed form of each document, for the version it was made from
  const parsed = new WeakMap();
  const parse = (document) => {
    const known = parsed.get(document);
    if (known?.version === document.version) return known.json;
    const json = service.parseJSONDocument(document);
    parsed.set(document, { version: document.version, json });
    return json;
  };
  return {
    capabilities: {
      completionProvider: { triggerCharacters: ['"', ":"] },
      hoverProvider: true,
      documentSymbolProvider: true,
      documentFormattingProvider: true,
      documentRangeFormattingProvider: true,
      foldingRangeProvider: true,
      selectionRangeProvider: true,
      definitionProvider: true,
    },
    configure({ json = {} }) {
      validate = json.validate?.enable !== false;
      service.configure({
        validate,
        schemas: (json.schemas ?? []).map((s) => ({
          uri: s.url ?? `schema:${JSON.stringify(s.fileMatch)}`,
          fileMatch: s.fileMatch,
          schema: s.schema,
        })),
      });
    },
    validate(document) {
      // JSON5 has unquoted keys and single quotes, which are errors in JSON
      if (!validate || document.languageId === "json5" || !document.getText().trim()) return [];
      const jsonc = document.languageId === "jsonc";
      return service.doValidation(document, parse(document), {
        comments: jsonc ? "ignore" : "error",
        trailingCommas: jsonc ? "warning" : "error",
        schemaRequest: "warning",
        schemaValidation: "warning",
      });
    },
    requests: {
      "textDocument/completion": (d, p) => service.doComplete(d, p.position, parse(d)),
      "textDocument/hover": async (d, p) => {
        const hover = await service.doHover(d, p.position, parse(d));
        const text = hover?.contents.map(plain).join("\n\n").trim();
        return text ? { ...hover, contents: { kind: "plaintext", value: text } } : null;
      },
      "textDocument/documentSymbol": (d) => service.findDocumentSymbols2(d, parse(d)),
      "textDocument/formatting": (d, p) => service.format(d, wholeRange(d), p.options),
      "textDocument/rangeFormatting": (d, p) => service.format(d, p.range, p.options),
      "textDocument/foldingRange": (d) => service.getFoldingRanges(d),
      "textDocument/selectionRange": (d, p) => service.getSelectionRanges(d, p.positions, parse(d)),
      "textDocument/definition": (d, p) => service.findDefinition(d, p.position, parse(d)),
    },
  };
}

if (globalThis.WorkerGlobalScope) serve(create);
