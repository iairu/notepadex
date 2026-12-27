// What the servers for TypeScript and for components share: the language service of the TypeScript
// compiler, over the files of the opened folder. One service runs for each
// tsconfig.json (or jsconfig.json) that has an open file, and one for the
// files that belong to none.
//
// The compiler reads files while it works and cannot wait. What it asks for
// that is not there yet (the packages in node_modules, mostly) is noted,
// fetched, and the question asked again (`Packages`, `settled`).

import ts from "typescript";
import LIBRARIES from "nex:typescript-libraries";
import { ending, pathOf, Project, uriOf } from "./project.mjs";

/** Where the compiler finds the declarations of the language itself. */
export const LIB = "/^lib/";
const SOURCES = new Set(["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"]);
const CONFIGS = ["tsconfig.json", "jsconfig.json"];
const DEFAULTS = {
  allowJs: true,
  allowNonTsExtensions: true,
  allowSyntheticDefaultImports: true,
  jsx: ts.JsxEmit.Preserve,
  module: ts.ModuleKind.ESNext,
  moduleResolution: ts.ModuleResolutionKind.Bundler,
  target: ts.ScriptTarget.ESNext,
};
/** The most source files of a folder without a tsconfig.json. */
const MAX_SOURCES = 1500;
/** The files fetched from node_modules, at most, and how often in a row. */
const MAX_PACKAGE_FILES = 4000;
const MAX_ROUNDS = 40;
const PATIENCE = 20_000;

/** Problems that only say that a package is not there, or follow from it. */
const NO_PACKAGE = new Set([2307, 2792, 7016]);
const NO_TYPES = new Set([2503, 2580, 2582, 2591, 2593, 2688, 2875, 7005, 7006, 7026, 7031, 7034, 7053]);
/** "Declared twice", among files that do not belong together. */
const DECLARED_TWICE = new Set([2300, 2393, 2451, 6200, 6203]);

const folderOf = (path) => path.slice(0, path.lastIndexOf("/")) || "/";
const nameOf = (path) => path.slice(path.lastIndexOf("/") + 1);
const join = (folder, name) => (folder === "/" ? `/${name}` : `${folder}/${name}`);

// ----- what is in node_modules -------------------------------------------------

/** The folders and files that searches leave out, read when they are needed. */
class Packages {
  constructor(host) {
    this.host = host;
    this.forget();
  }

  forget() {
    /** Path -> names in it (name -> whether a folder), or null. */
    this.folders = new Map();
    /** Path -> text, or null. */
    this.texts = new Map();
    this.wanted = { folders: new Set(), texts: new Set() };
  }

  static covers = (path) => path.includes("/node_modules");

  /** The names in a folder; null if there is none, undefined if not known yet. */
  folder(path) {
    if (!this.host.root || !Packages.covers(path)) return null;
    const known = this.folders.get(path);
    if (known !== undefined) return known;
    if (nameOf(path) !== "node_modules") {
      const parent = this.folder(folderOf(path));
      if (!parent) return parent;
      if (!parent.get(nameOf(path))) return null;
    }
    this.wanted.folders.add(path);
    return undefined;
  }

  isFile(path) {
    return this.folder(folderOf(path))?.get(nameOf(path)) === false;
  }

  text(path) {
    const known = this.texts.get(path);
    if (known !== undefined) return known ?? undefined;
    if (this.isFile(path) && this.texts.size < MAX_PACKAGE_FILES) this.wanted.texts.add(path);
    return undefined;
  }

  get waiting() {
    return this.wanted.folders.size + this.wanted.texts.size > 0;
  }

  async fetch() {
    const { folders, texts } = this.wanted;
    this.wanted = { folders: new Set(), texts: new Set() };
    const parts = (set) => {
      const all = [...set];
      return Array.from({ length: Math.ceil(all.length / 40) }, (_, i) => all.slice(i * 40, i * 40 + 40));
    };
    await Promise.all([
      ...parts(folders).map(async (paths) => {
        const answer = await this.host.request("nex/list", { uris: paths.map(uriOf) });
        answer.folders.forEach((f, i) => this.folders.set(paths[i], f && new Map(Object.entries(f))));
      }),
      ...parts(texts).map(async (paths) => {
        const answer = await this.host.request("nex/read", { uris: paths.map(uriOf) });
        answer.files.forEach((f, i) => this.texts.set(paths[i], f?.text ?? null));
      }),
    ]);
  }
}

// ----- the services ------------------------------------------------------------

class Workspace {
  constructor(host, components) {
    this.host = host;
    /** What reads components (components.mjs), if this is a service for them. */
    this.components = components;
    this.libraries = { ...LIBRARIES, ...components?.libraries };
    this.isSource = (uri) => SOURCES.has(ending(uri)) || ending(uri) === components?.ending;
    this.packages = new Packages(host);
    this.project = new Project(
      host,
      (uri) => this.isSource(uri) || /\/(tsconfig|jsconfig|package)[^/]*\.json$/.test(uri),
      () => {
        this.changed(true);
        host.checkAll();
      },
    );
    /** Config path ("" for none) -> service. */
    this.services = new Map();
    this.version = 0;
    host.onDocument = (uri) => {
      // a new file, or a config: imports lead elsewhere now
      this.changed(!this.project.files.has(uri) || uri.endsWith(".json"));
    };
  }

  /** Something changed; `files`: which files there are, or a config. */
  changed(files) {
    this.version++;
    if (!files) return;
    for (const s of this.services.values()) {
      s.config = undefined;
      s.unresolved = true;
    }
  }

  get root() {
    return this.host.root ? pathOf(this.host.root).replace(/\/$/, "") : "";
  }

  document(path) {
    return this.project.document(uriOf(path));
  }

  text(path) {
    if (path.startsWith(LIB)) return this.libraries[path.slice(LIB.length)];
    if (Packages.covers(path)) return this.packages.text(path);
    return this.document(path)?.getText();
  }

  fileExists = (path) =>
    path.startsWith(LIB)
      ? path.slice(LIB.length) in this.libraries
      : Packages.covers(path)
        ? this.packages.isFile(path)
        : this.project.has(uriOf(path));

  directoryExists = (path) => {
    const folder = path.replace(/(.)\/$/, "$1");
    if (`${folder}/`.startsWith(LIB)) return true;
    if (Packages.covers(folder)) return !!this.packages.folder(folder);
    return folder === this.root || this.project.folders.has(uriOf(folder));
  };

  /** The names in a folder: `[files, folders]`. */
  entries(path) {
    const folder = path.replace(/(.)\/$/, "$1");
    const names = Packages.covers(folder)
      ? this.packages.folder(folder)
      : this.project.folders.get(uriOf(folder));
    const files = [];
    const directories = [];
    for (const [name, isFolder] of names ?? []) {
      const plain = Packages.covers(folder) ? name : decodeURIComponent(name);
      (isFolder ? directories : files).push(plain);
    }
    return { files, directories };
  }

  readDirectory = (path, extensions, exclude, include, depth) =>
    ts.matchFiles(path, extensions, exclude, include, true, this.root || "/", depth, (p) => this.entries(p), (p) => p);

  /** The config file that `path` belongs to, or "". */
  configOf(path) {
    for (let folder = folderOf(path); this.root && folder.startsWith(this.root); folder = folderOf(folder)) {
      for (const name of CONFIGS) {
        const config = join(folder, name);
        if (this.fileExists(config)) return this.referenced(config, path) ?? config;
      }
      if (folder === this.root) break;
    }
    return "";
  }

  /** The project `config` refers to that has `path`, if it has none itself. */
  referenced(config, path) {
    const parsed = this.parse(config);
    if (parsed.fileNames.length || !parsed.projectReferences) return undefined;
    for (const r of parsed.projectReferences) {
      const other = ts.resolveProjectReferencePath(r);
      if (this.fileExists(other) && this.parse(other).fileNames.includes(path)) return other;
    }
    return undefined;
  }

  parse(config) {
    const { config: json } = ts.readConfigFile(config, (p) => this.text(p));
    const system = {
      useCaseSensitiveFileNames: true,
      fileExists: this.fileExists,
      readFile: (p) => this.text(p),
      readDirectory: this.readDirectory,
    };
    return ts.parseJsonConfigFileContent(json ?? {}, system, folderOf(config), undefined, config, undefined, this.components?.extensions);
  }

  serviceFor(path) {
    const config = this.configOf(path);
    let service = this.services.get(config);
    if (!service) this.services.set(config, (service = new Service(this, config)));
    return service;
  }
}

class Service {
  constructor(workspace, config) {
    this.workspace = workspace;
    this.path = config;
    /** What the config says; read again when it is undefined. */
    this.config = undefined;
    /** Imports may lead elsewhere than when the program was made. */
    this.unresolved = true;
    const host = this.languageHost();
    const service = workspace.components?.service(this, host);
    this.service = service ?? ts.createLanguageService(host);
  }

  read() {
    if (this.config) return this.config;
    const w = this.workspace;
    if (this.path) {
      const { options, fileNames, projectReferences } = w.parse(this.path);
      this.config = {
        options: { ...options, allowJs: true, allowNonTsExtensions: true, noEmit: true },
        fileNames,
        projectReferences,
      };
    } else {
      const fileNames = [];
      for (const uri of w.project.files.keys()) {
        if (fileNames.length >= MAX_SOURCES) break;
        if (w.isSource(uri) && !/\.min\.[cm]?js$/.test(uri)) fileNames.push(pathOf(uri));
      }
      this.config = { options: DEFAULTS, fileNames };
    }
    if (w.components) Object.assign(this.config.options = { ...this.config.options }, w.components.options);
    return this.config;
  }

  languageHost() {
    const w = this.workspace;
    return {
      getCompilationSettings: () => this.read().options,
      getProjectReferences: () => this.read().projectReferences,
      getProjectVersion: () => String(w.version),
      getScriptFileNames: () => {
        const names = new Set([...this.read().fileNames, ...(w.components?.files(w) ?? [])]);
        for (const uri of w.host.documents.keys()) {
          const path = pathOf(uri);
          if (w.configOf(path) === this.path) names.add(path);
        }
        return [...names];
      },
      getScriptVersion: (path) => {
        if (path.startsWith(LIB) || Packages.covers(path)) return w.text(path) === undefined ? "" : "1";
        const open = w.host.documents.get(uriOf(path));
        return open ? `open ${open.version}` : `${w.document(path)?.version ?? ""}`;
      },
      getScriptSnapshot: (path) => {
        const text = w.text(path);
        return text === undefined ? undefined : ts.ScriptSnapshot.fromString(text);
      },
      getScriptKind: (path) => {
        const kind = ts.getScriptKindFromFileName(path);
        if (kind !== ts.ScriptKind.Unknown) return kind;
        return w.document(path)?.languageId.startsWith("typescript") ? ts.ScriptKind.TSX : ts.ScriptKind.JSX;
      },
      getCurrentDirectory: () => (this.path ? folderOf(this.path) : w.root || "/"),
      getDefaultLibFileName: (options) => LIB + ts.getDefaultLibFileName(options),
      useCaseSensitiveFileNames: () => true,
      fileExists: w.fileExists,
      readFile: (path) => w.text(path),
      directoryExists: w.directoryExists,
      getDirectories: (path) => w.entries(path).directories,
      readDirectory: w.readDirectory,
      hasInvalidatedResolutions: () => this.unresolved,
      hasChangedAutomaticTypeDirectiveNames: () => this.unresolved,
    };
  }

  /** Resolves once the program has every package it needs. */
  async settled() {
    const w = this.workspace;
    // one at a time: what another one is fetching is missing here too
    while (w.settling) await w.settling;
    w.settling = this.settle();
    try {
      await w.settling;
    } finally {
      w.settling = undefined;
    }
  }

  async settle() {
    const { packages } = this.workspace;
    const start = Date.now();
    for (let round = 0; ; round++) {
      this.service.getProgram();
      this.unresolved = false;
      if (!packages.waiting || round >= MAX_ROUNDS || Date.now() - start > PATIENCE) return;
      await packages.fetch();
      this.unresolved = true;
      this.workspace.version++;
    }
  }
}

// ----- the protocol ------------------------------------------------------------

const KINDS = {
  // [completion item kind, symbol kind]
  class: [7, 5], const: [21, 14], constructor: [4, 9], enum: [13, 10], "enum member": [20, 22],
  function: [3, 12], getter: [10, 7], setter: [10, 7], interface: [8, 11], keyword: [14, 13],
  let: [6, 13], "local class": [7, 5], "local function": [3, 12], "local var": [6, 13],
  method: [2, 6], module: [9, 2], parameter: [6, 13], property: [10, 7], type: [25, 5],
  "type parameter": [25, 26], var: [6, 13], script: [17, 1], directory: [19, 4], string: [21, 15],
  alias: [18, 2], "external module name": [9, 2], accessor: [10, 7], index: [10, 7], construct: [4, 9],
};
const text = (parts) => ts.displayPartsToString(parts ?? []);

/** Documentation with its tags, as plain text. */
function documentation(d) {
  const tags = (d.tags ?? []).map((t) => `@${t.name} ${text(t.text)}`.trim());
  return [text(d.documentation), ...tags].filter(Boolean).join("\n");
}

/** The service; `components` is for documents with TypeScript in them (components.mjs). */
export function create(host, components) {
  const workspace = new Workspace(host, components);
  let settings = {};

  const range = (path, span) => {
    const source = workspace.document(path);
    if (source) return { start: source.positionAt(span.start), end: source.positionAt(span.start + span.length) };
    // a file of a package
    const at = (offset) => ts.getLineAndCharacterOfPosition(sourceOf(path), offset);
    return { start: at(span.start), end: at(span.start + span.length) };
  };
  const sources = new Map();
  const sourceOf = (path) => {
    const content = workspace.text(path) ?? "";
    let known = sources.get(path);
    if (known?.text !== content) sources.set(path, (known = ts.createSourceFile(path, content, ts.ScriptTarget.ESNext)));
    return known;
  };
  /** Locations, without those in the language's own declarations: they are no files. */
  const locations = (list) =>
    (list ?? [])
      .filter((l) => !l.fileName.startsWith(LIB))
      .map((l) => ({ uri: uriOf(l.fileName), range: range(l.fileName, l.textSpan) }));
  const edits = (path, changes) => changes.map((c) => ({ range: range(path, c.span), newText: c.newText }));
  const workspaceEdit = (files) => ({
    changes: Object.fromEntries(
      files
        .filter((f) => !f.fileName.startsWith(LIB) && !Packages.covers(f.fileName))
        .map((f) => [uriOf(f.fileName), edits(f.fileName, f.textChanges)]),
    ),
  });

  /** A handler that gets the settled service, the path and the offset. */
  const ready = () => Promise.all([workspace.project.ready(), components?.ready]);
  const ask = (handler) => async (d, p) => {
    await ready();
    const path = pathOf(d.uri);
    const service = workspace.serviceFor(path);
    await service.settled();
    return handler(service.service, path, p?.position ? d.offsetAt(p.position) : 0, d, p);
  };
  const formatting = (options = {}) => ({
    ...ts.getDefaultFormatCodeSettings("\n"),
    ...settings.format,
    ...(options.tabSize && { indentSize: options.tabSize, tabSize: options.tabSize }),
    ...(options.insertSpaces !== undefined && { convertTabsToSpaces: options.insertSpaces }),
    semicolons: ts.SemicolonPreference.Ignore,
  });
  const preferences = () => ({
    includeCompletionsForModuleExports: true,
    includeCompletionsWithInsertText: true,
    includeCompletionsForImportStatements: true,
    includePackageJsonAutoImports: "off",
    providePrefixAndSuffixTextForRename: true,
    allowRenameOfImportPath: false,
    ...host.options.preferences,
  });

  /** Whether the problem is only that a package is not installed here. */
  const forLackOfPackages = (service, d, lacking) => {
    if (NO_PACKAGE.has(d.code)) {
      const name = /'([^']+)'/.exec(ts.flattenDiagnosticMessageText(d.messageText, "\n"))?.[1] ?? "";
      if (!/^[./]/.test(name)) return true;
      // a picture or a style sheet, which a bundler takes
      const path = new URL(name, uriOf(d.file.fileName)).href;
      return workspace.project.has(path) && !SOURCES.has(ending(path));
    }
    if (NO_TYPES.has(d.code)) return lacking;
    return !service.path && DECLARED_TWICE.has(d.code) && !ts.isExternalModule(d.file);
  };

  const diagnostics = (service, path) => {
    const s = service.service;
    let semantic = s.getSemanticDiagnostics(path);
    // without the framework, nothing in the markup of its components has a type
    if (components && !workspace.packages.folder(join(workspace.root, `node_modules/${components.package}`))) {
      const inScript = components.scripts(workspace.text(path));
      semantic = semantic.filter((d) => inScript(d.start));
    }
    const lacking =
      !workspace.packages.folder(join(workspace.root, "node_modules")) ||
      semantic.some((d) => NO_PACKAGE.has(d.code) && forLackOfPackages(service, d, false));
    const hints = s.getSuggestionDiagnostics(path).filter((d) => d.reportsUnnecessary || d.reportsDeprecated);
    return [...s.getSyntacticDiagnostics(path), ...semantic, ...hints]
      .filter((d) => d.file && d.start !== undefined && !forLackOfPackages(service, d, lacking))
      .filter((d) => !components?.ignored?.has(d.code));
  };
  const SEVERITY = { [ts.DiagnosticCategory.Error]: 1, [ts.DiagnosticCategory.Warning]: 2, [ts.DiagnosticCategory.Message]: 3 };

  const symbols = (path, items) =>
    items.flatMap((i) => {
      const span = i.spans[0];
      const children = symbols(path, i.childItems ?? []);
      if (!span || i.text === "<function>" || i.kind === "alias") return children;
      const full = range(path, span);
      return [{
        name: i.text,
        kind: (KINDS[i.kind] ?? KINDS.var)[1],
        range: full,
        selectionRange: i.nameSpan ? range(path, i.nameSpan) : full,
        children,
      }];
    });

  /** What tells the structure of a document: for a component, that of its scripts alone. */
  const structure = (s, path) => components?.structure(path, workspace.text(path) ?? "") ?? s;

  const files = { filters: [{ pattern: { glob: `**/*.{${[...SOURCES].join(",")}}`, matches: "file" } }] };
  return {
    capabilities: {
      completionProvider: { triggerCharacters: [".", '"', "'", "`", "/", "@", "<", "#"], resolveProvider: true },
      hoverProvider: true,
      signatureHelpProvider: { triggerCharacters: ["(", ",", "<"], retriggerCharacters: [")"] },
      definitionProvider: true,
      typeDefinitionProvider: true,
      implementationProvider: true,
      referencesProvider: true,
      documentHighlightProvider: true,
      documentSymbolProvider: true,
      workspaceSymbolProvider: true,
      renameProvider: { prepareProvider: true },
      codeActionProvider: { codeActionKinds: ["quickfix", "source.organizeImports"] },
      documentFormattingProvider: true,
      documentRangeFormattingProvider: true,
      foldingRangeProvider: true,
      selectionRangeProvider: true,
      inlayHintProvider: true,
      workspace: { fileOperations: { willRename: files } },
    },
    configure(all) {
      settings = { ...all.javascript, ...all.typescript };
    },
    async validate(document) {
      await ready();
      const path = pathOf(document.uri);
      const service = workspace.serviceFor(path);
      await service.settled();
      // closed meanwhile
      if (!service.service.getProgram().getSourceFile(path)) return [];
      const own = components?.problems(service, path) ?? [];
      return own.concat(diagnostics(service, path)).map((d) => ({
        range: range(path, d),
        severity: d.reportsUnnecessary || d.reportsDeprecated ? 4 : (SEVERITY[d.category] ?? 4),
        code: d.code,
        source: d.source ?? "ts",
        message: ts.flattenDiagnosticMessageText(d.messageText, "\n"),
        tags: [...(d.reportsUnnecessary ? [1] : []), ...(d.reportsDeprecated ? [2] : [])],
      }));
    },
    requests: {
      "textDocument/completion": ask((s, path, offset, d) => {
        const list = s.getCompletionsAtPosition(path, offset, preferences(), formatting());
        if (!list) return null;
        const typed = /[\w$]*$/.exec(d.getText().slice(Math.max(0, offset - 80), offset))[0];
        // names to import are offered once it is clear what is looked for
        const fits = (e) =>
          !e.source || list.isMemberCompletion ||
          (typed.length > 1 && e.name.toLowerCase().startsWith(typed.toLowerCase()));
        const items = list.entries.filter(fits).map((e) => {
          const span = e.replacementSpan ?? list.optionalReplacementSpan;
          const newText = e.insertText ?? e.name;
          return {
            label: e.name,
            kind: (KINDS[e.kind] ?? KINDS.var)[0],
            sortText: e.sortText,
            filterText: e.filterText ?? (e.insertText && !e.replacementSpan ? e.insertText : e.name),
            detail: e.source && !list.isMemberCompletion ? e.sourceDisplay && text(e.sourceDisplay) : undefined,
            tags: e.kindModifiers?.includes("deprecated") ? [1] : [],
            ...(span ? { textEdit: { range: range(path, span), newText } } : { insertText: newText }),
            data: { path, offset, name: e.name, source: e.source, more: e.data },
          };
        });
        return { isIncomplete: items.length < list.entries.length, items };
      }),
      "completionItem/resolve": async (_, item) => {
        const { path, offset, name, source, more } = item.data ?? {};
        if (!path) return item;
        const { service } = workspace.serviceFor(path);
        const details = service.getCompletionEntryDetails(path, offset, name, formatting(), source, preferences(), more);
        if (!details) return item;
        const changes = (details.codeActions ?? []).flatMap((a) => a.changes);
        return {
          ...item,
          detail: text(details.displayParts),
          documentation: { kind: "plaintext", value: documentation(details) },
          additionalTextEdits: changes.filter((c) => c.fileName === path).flatMap((c) => edits(path, c.textChanges)),
        };
      },
      "textDocument/hover": ask((s, path, offset) => {
        const info = s.getQuickInfoAtPosition(path, offset);
        if (!info) return null;
        const value = [text(info.displayParts), documentation(info)].filter(Boolean).join("\n\n");
        return { contents: { kind: "plaintext", value }, range: range(path, info.textSpan) };
      }),
      "textDocument/signatureHelp": ask((s, path, offset) => {
        const help = s.getSignatureHelpItems(path, offset, undefined);
        if (!help) return null;
        const signatures = help.items.map((i) => {
          let label = text(i.prefixDisplayParts);
          const parameters = i.parameters.map((p, n) => {
            if (n) label += text(i.separatorDisplayParts);
            const start = label.length;
            label += text(p.displayParts);
            return { label: [start, label.length], documentation: text(p.documentation) };
          });
          return { label: label + text(i.suffixDisplayParts), documentation: documentation(i), parameters };
        });
        return { signatures, activeSignature: help.selectedItemIndex, activeParameter: help.argumentIndex };
      }),
      "textDocument/definition": ask((s, path, offset) => locations(s.getDefinitionAtPosition(path, offset))),
      "textDocument/typeDefinition": ask((s, path, offset) => locations(s.getTypeDefinitionAtPosition(path, offset))),
      "textDocument/implementation": ask((s, path, offset) => locations(s.getImplementationAtPosition(path, offset))),
      "textDocument/references": ask((s, path, offset, _, p) => {
        const found = (s.findReferences(path, offset) ?? []).flatMap((r) => r.references);
        return locations(found.filter((r) => !r.isDefinition || p.context?.includeDeclaration !== false));
      }),
      "textDocument/documentHighlight": ask((s, path, offset) =>
        (s.getDocumentHighlights(path, offset, [path]) ?? []).flatMap((h) =>
          h.highlightSpans.map((x) => ({ range: range(path, x.textSpan), kind: x.kind === "writtenReference" ? 3 : 2 })),
        ),
      ),
      "textDocument/documentSymbol": ask((s, path) => symbols(path, structure(s, path).getNavigationTree(path).childItems ?? [])),
      "workspace/symbol": async (_, { query }) => {
        await ready();
        const out = [];
        for (const service of workspace.services.values()) {
          await service.settled();
          for (const i of service.service.getNavigateToItems(query, 200, undefined, true)) {
            if (Packages.covers(i.fileName)) continue;
            const [location] = locations([i]);
            if (location) out.push({ name: i.name, kind: (KINDS[i.kind] ?? KINDS.var)[1], containerName: i.containerName, location });
          }
        }
        return out;
      },
      "textDocument/prepareRename": ask((s, path, offset) => {
        const info = s.getRenameInfo(path, offset, preferences());
        if (!info.canRename) throw new Error(info.localizedErrorMessage);
        return { range: range(path, info.triggerSpan), placeholder: info.displayName };
      }),
      "textDocument/rename": ask((s, path, offset, _, { newName }) => {
        const info = s.getRenameInfo(path, offset, preferences());
        if (!info.canRename) throw new Error(info.localizedErrorMessage);
        const changes = {};
        for (const l of s.findRenameLocations(path, offset, false, false, preferences()) ?? []) {
          if (l.fileName.startsWith(LIB) || Packages.covers(l.fileName)) {
            throw new Error("This name comes from a package.");
          }
          (changes[uriOf(l.fileName)] ??= []).push({
            range: range(l.fileName, l.textSpan),
            newText: (l.prefixText ?? "") + newName + (l.suffixText ?? ""),
          });
        }
        return { changes };
      }),
      "textDocument/codeAction": ask((s, path, _, d, p) => {
        const [start, end] = [d.offsetAt(p.range.start), d.offsetAt(p.range.end)];
        const only = p.context?.only;
        const wanted = (kind) => !only?.length || only.some((o) => kind === o || kind.startsWith(`${o}.`));
        const actions = [];
        if (wanted("quickfix")) {
          const near = diagnostics(workspace.serviceFor(path), path).filter((x) => x.start <= end && start <= x.start + x.length);
          for (const x of near) {
            const fixes = s.getCodeFixesAtPosition(path, x.start, x.start + x.length, [x.code], formatting(), preferences());
            for (const f of fixes) {
              if (actions.some((a) => a.title === f.description)) continue;
              actions.push({ title: f.description, kind: "quickfix", edit: workspaceEdit(f.changes) });
            }
          }
        }
        if (wanted("source.organizeImports")) {
          const changes = s.organizeImports({ type: "file", fileName: path }, formatting(), preferences());
          if (changes.length) {
            actions.push({ title: "Organize Imports", kind: "source.organizeImports", edit: workspaceEdit(changes) });
          }
        }
        return actions;
      }),
      "textDocument/formatting": ask((s, path, _, d, p) =>
        edits(path, s.getFormattingEditsForDocument(path, formatting(p.options))),
      ),
      "textDocument/rangeFormatting": ask((s, path, _, d, p) =>
        edits(path, s.getFormattingEditsForRange(path, d.offsetAt(p.range.start), d.offsetAt(p.range.end), formatting(p.options))),
      ),
      "textDocument/foldingRange": ask((s, path) =>
        structure(s, path).getOutliningSpans(path)
          .map((o) => ({ r: range(path, o.textSpan), kind: o.kind }))
          .filter(({ r }) => r.end.line > r.start.line)
          .map(({ r, kind }) => ({
            startLine: r.start.line,
            // the line with the closing bracket stays
            endLine: kind === "code" ? Math.max(r.start.line, r.end.line - 1) : r.end.line,
            kind: { comment: "comment", imports: "imports", region: "region" }[kind],
          })),
      ),
      "textDocument/selectionRange": ask((s, path, _, d, p) =>
        p.positions.map((at) => {
          const convert = (r) => ({ range: range(path, r.textSpan), ...(r.parent && { parent: convert(r.parent) }) });
          return convert(s.getSmartSelectionRange(path, d.offsetAt(at)));
        }),
      ),
      "textDocument/inlayHint": ask((s, path, _, d, p) => {
        const start = d.offsetAt(p.range.start);
        const span = { start, length: d.offsetAt(p.range.end) - start };
        return s.provideInlayHints(path, span, preferences()).map((h) => ({
          position: d.positionAt(h.position),
          label: h.text || text(h.displayParts),
          kind: { Type: 1, Parameter: 2 }[h.kind],
          paddingLeft: h.whitespaceBefore,
          paddingRight: h.whitespaceAfter,
        }));
      }),
      "workspace/willRenameFiles": async (_, { files: renamed }) => {
        await ready();
        const changes = {};
        for (const service of workspace.services.values()) {
          await service.settled();
          for (const { oldUri, newUri } of renamed) {
            const found = service.service.getEditsForFileRename(pathOf(oldUri), pathOf(newUri), formatting(), preferences());
            Object.assign(changes, workspaceEdit(found).changes);
          }
        }
        return { changes };
      },
    },
  };
}
