// Dockerfiles: the language service that Docker's own server is made of.

import { DockerfileLanguageServiceFactory } from "dockerfile-language-service";
import { CLIENT, serve } from "./server.mjs";

const QUICK_FIX = "quickfix";

export function create() {
  const service = DockerfileLanguageServiceFactory.createLanguageService();
  service.setCapabilities({ ...CLIENT.textDocument, foldingRange: { lineFoldingOnly: true } });
  const text = (document) => document.getText();
  return {
    capabilities: {
      completionProvider: { resolveProvider: true, triggerCharacters: ["=", " ", "$", "-"] },
      hoverProvider: true,
      definitionProvider: true,
      documentHighlightProvider: true,
      documentSymbolProvider: true,
      documentFormattingProvider: true,
      documentRangeFormattingProvider: true,
      documentLinkProvider: { resolveProvider: true },
      foldingRangeProvider: true,
      renameProvider: { prepareProvider: true },
      signatureHelpProvider: { triggerCharacters: ["-", "[", ",", '"', " ", "="] },
      codeActionProvider: { codeActionKinds: [QUICK_FIX] },
    },
    validate: (d) => service.validate(text(d)),
    requests: {
      "textDocument/completion": (d, { position }) => service.computeCompletionItems(text(d), position),
      "completionItem/resolve": (_, item) => service.resolveCompletionItem(item),
      "textDocument/hover": (d, { position }) => service.computeHover(text(d), position),
      "textDocument/definition": (d, { position }) => service.computeDefinition(d, text(d), position),
      "textDocument/documentHighlight": (d, { position }) => service.computeHighlightRanges(text(d), position),
      "textDocument/documentSymbol": (d) => service.computeSymbols(d, text(d)),
      "textDocument/formatting": (d, { options }) => service.format(text(d), options),
      "textDocument/rangeFormatting": (d, { range, options }) => service.formatRange(text(d), range, options),
      "textDocument/documentLink": (d) => service.computeLinks(text(d)),
      "documentLink/resolve": (_, link) => service.resolveLink(link),
      "textDocument/foldingRange": (d) => service.computeFoldingRanges(text(d)),
      "textDocument/prepareRename": (d, { position }) => service.prepareRename(text(d), position),
      "textDocument/rename": (d, { position, newName }) => ({
        changes: { [d.uri]: service.computeRename(d, text(d), position, newName) },
      }),
      "textDocument/signatureHelp": (d, { position }) => service.computeSignatureHelp(text(d), position),
      "textDocument/codeAction": (d, { range, context }) =>
        service.computeCodeActions(d, range, context).map((c) => ({
          title: c.title,
          kind: QUICK_FIX,
          diagnostics: context.diagnostics,
          edit: { changes: { [d.uri]: service.computeCommandEdits(text(d), c.command, c.arguments) } },
        })),
    },
  };
}

if (globalThis.WorkerGlobalScope) serve(create);
