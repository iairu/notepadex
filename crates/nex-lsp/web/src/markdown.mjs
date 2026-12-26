// Markdown: links between the files of the opened folder, headings and link
// definitions, with the language service of Visual Studio Code.

import MarkdownIt from "markdown-it";
import { createLanguageService, DiagnosticLevel, githubSlugifier, IncludeWorkspaceHeaderCompletions } from "vscode-markdown-languageservice";
import { URI } from "vscode-uri";
import { ending, Project } from "./project.mjs";
import { serve } from "./server.mjs";

const ENDINGS = ["md", "markdown", "mdown", "mkd", "mkdn", "mdwn"];
const never = { isCancellationRequested: false, onCancellationRequested: () => ({ dispose() {} }) };

/** An event of Visual Studio Code's kind: a list of those who listen. */
function event() {
  const listeners = new Set();
  const on = (listener, self) => {
    const called = self ? listener.bind(self) : listener;
    listeners.add(called);
    return { dispose: () => listeners.delete(called) };
  };
  return { on, fire: (what) => listeners.forEach((l) => l(what)) };
}

export function create(host) {
  const isMarkdown = (uri) => ENDINGS.includes(ending(uri));
  const project = new Project(host, isMarkdown, refresh);
  const parser = new MarkdownIt({ html: true });
  const changed = event(), created = event(), deleted = event();

  // Documents as the service last saw them, to tell it what is different
  const seen = new Map();
  const wrap = (document) => {
    const known = seen.get(document.uri);
    if (known?.document === document) return known.shown;
    const shown = {
      uri: document.uri,
      $uri: URI.parse(document.uri),
      get version() {
        return document.version;
      },
      get lineCount() {
        return document.lineCount;
      },
      getText: (range) => document.getText(range),
      positionAt: (offset) => document.positionAt(offset),
      offsetAt: (position) => document.offsetAt(position),
    };
    seen.set(document.uri, { document, shown, version: document.version });
    return shown;
  };
  function look(uri) {
    const document = project.document(uri);
    const known = seen.get(uri);
    if (!document) {
      if (!known) return;
      seen.delete(uri);
      deleted.fire(URI.parse(uri));
    } else if (!known) created.fire(wrap(document));
    else if (known.document !== document || known.version !== document.version) changed.fire(wrap(document));
    const now = seen.get(uri);
    if (now && document) now.version = document.version;
  }
  function refresh() {
    for (const uri of new Set([...seen.keys(), ...project.files.keys()])) if (isMarkdown(uri)) look(uri);
    host.checkAll();
  }
  host.onDocument = look;

  const files = project.fileSystem;
  const FOLDER = 2;
  const service = createLanguageService({
    parser: {
      slugifier: githubSlugifier,
      tokenize: async (document) => parser.parse(document.getText(), {}),
    },
    logger: { level: 0, log() {} },
    markdownFileExtensions: ENDINGS,
    workspace: {
      onDidChangeMarkdownDocument: changed.on,
      onDidCreateMarkdownDocument: created.on,
      onDidDeleteMarkdownDocument: deleted.on,
      async getAllMarkdownDocuments() {
        await project.ready();
        const all = [];
        for (const d of project.all()) if (isMarkdown(d.uri) || host.documents.has(d.uri)) all.push(wrap(d));
        return all;
      },
      hasMarkdownDocument: (uri) => !!project.document(uri.toString()),
      async openMarkdownDocument(uri) {
        await project.ready();
        const document = project.document(uri.toString());
        return document && wrap(document);
      },
      async stat(uri) {
        const { type } = await files.stat(uri.toString());
        return type ? { isDirectory: type === FOLDER } : undefined;
      },
      readDirectory: async (uri) =>
        (await files.readDirectory(uri.toString())).map(([name, type]) => [name, { isDirectory: type === FOLDER }]),
      get workspaceFolders() {
        return host.root ? [URI.parse(host.root)] : [];
      },
    },
  });
  const CHECKS = {
    validateReferences: DiagnosticLevel.warning,
    validateFragmentLinks: DiagnosticLevel.warning,
    validateFileLinks: DiagnosticLevel.warning,
    validateMarkdownFileLinkFragments: DiagnosticLevel.warning,
    validateUnusedLinkDefinitions: DiagnosticLevel.hint,
    validateDuplicateLinkDefinitions: DiagnosticLevel.warning,
    ignoreLinks: [],
  };
  // what is not in the opened folder cannot be told to be missing
  const NO_FOLDER = { ...CHECKS, validateFileLinks: DiagnosticLevel.ignore, validateMarkdownFileLinkFragments: DiagnosticLevel.ignore };
  const at = (method) => (d, { position }) => service[method](wrap(d), position, never);
  /** The service asks for some files without waiting for them: they have to be read before. */
  const ready = (requests) => Object.fromEntries(
    Object.entries(requests).map(([method, handler]) => [method, async (d, params) => (await project.ready(), handler(d, params))]));

  return {
    capabilities: {
      completionProvider: { triggerCharacters: [".", "/", "#"] },
      hoverProvider: true,
      definitionProvider: true,
      referencesProvider: true,
      documentHighlightProvider: true,
      documentSymbolProvider: true,
      workspaceSymbolProvider: true,
      documentLinkProvider: { resolveProvider: true },
      foldingRangeProvider: true,
      selectionRangeProvider: true,
      renameProvider: { prepareProvider: true },
      codeActionProvider: { codeActionKinds: ["quickfix", "refactor", "source.organizeLinkDefinitions"] },
    },
    validate: async (d) => {
      await project.ready();
      return service.computeDiagnostics(wrap(d), host.root ? CHECKS : NO_FOLDER, never);
    },
    requests: ready({
      "textDocument/completion": (d, { position }) =>
        service.getCompletionItems(wrap(d), position, {
          includeWorkspaceHeaderCompletions: IncludeWorkspaceHeaderCompletions.onDoubleHash,
        }, never),
      "textDocument/hover": at("getHover"),
      "textDocument/definition": at("getDefinition"),
      "textDocument/references": (d, { position, context }) => service.getReferences(wrap(d), position, context, never),
      "textDocument/documentHighlight": at("getDocumentHighlights"),
      "textDocument/documentSymbol": (d) => service.getDocumentSymbols(wrap(d), { includeLinkDefinitions: true }, never),
      "workspace/symbol": (_, { query }) => service.getWorkspaceSymbols(query, never),
      "textDocument/documentLink": (d) => service.getDocumentLinks(wrap(d), never),
      "documentLink/resolve": (_, link) => service.resolveDocumentLink(link, never),
      "textDocument/foldingRange": (d) => service.getFoldingRanges(wrap(d), never),
      "textDocument/selectionRange": (d, { positions }) => service.getSelectionRanges(wrap(d), positions, never),
      "textDocument/prepareRename": at("prepareRename"),
      "textDocument/rename": (d, { position, newName }) => service.getRenameEdit(wrap(d), position, newName, never),
      "textDocument/codeAction": (d, { range, context }) => service.getCodeActions(wrap(d), range, context, never),
    }),
  };
}

if (globalThis.WorkerGlobalScope) serve(create);
