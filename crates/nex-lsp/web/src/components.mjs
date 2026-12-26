// Components (Vue, Svelte, Astro): a document of markup with TypeScript in
// it. The framework's own tool turns one into TypeScript, Volar leads the
// positions in it back, and the TypeScript service (typescript-service.mjs)
// answers. Tags, attributes and style sheets are the HTML service's.

import { createLanguage, FileMap } from "@volar/language-core";
import { resolveFileLanguageId } from "@volar/typescript";
import { decorateLanguageServiceHost } from "@volar/typescript/lib/node/decorateLanguageServiceHost.js";
import { createProxyLanguageService } from "@volar/typescript/lib/node/proxyLanguageService.js";
import { decode } from "@jridgewell/sourcemap-codec";
import ts from "typescript";
import { TextDocument } from "vscode-languageserver-textdocument";
import { create as createHtml } from "./html.mjs";
import { serve } from "./server.mjs";
import { create as createTypeScript } from "./typescript-service.mjs";

// the compiler has no `sys` in a browser
const typescript = { ...ts, sys: { getFileSize: () => 0, useCaseSensitiveFileNames: true } };

const EVERYTHING = { verification: true, completion: true, semantic: true, navigation: true, structure: true, format: false };

/**
 * What a source map says as the mappings of Volar. A map has the starts of
 * parts: how long one is, the texts tell.
 */
export function mappingsOf(source, generated, mappings) {
  const starts = (text) => {
    const lines = [0];
    for (let at = text.indexOf("\n"); at >= 0; at = text.indexOf("\n", at + 1)) lines.push(at + 1);
    return lines;
  };
  const from = starts(source), to = starts(generated);
  const points = [];
  decode(mappings).forEach((segments, line) => {
    for (const [column, file, sourceLine, sourceColumn] of segments) {
      if (file === undefined || to[line] === undefined || from[sourceLine] === undefined) points.push([to[line] + column]);
      else points.push([to[line] + column, from[sourceLine] + sourceColumn]);
    }
  });
  const sourceOffsets = [], generatedOffsets = [], lengths = [];
  points.forEach(([begin, origin], i) => {
    if (origin === undefined) return;
    const end = points[i + 1]?.[0] ?? generated.length;
    let at = begin, length = 0;
    // what was put before the part (a quote) belongs to it in the map
    if (generated[at] !== source[origin]) {
      const put = generated.slice(begin, end).indexOf(source[origin]);
      if (put < 1 || put > 2 || !source.startsWith(generated.slice(begin + put, end), origin)) return;
      at += put;
    }
    while (at + length < end && generated[at + length] === source[origin + length]) length++;
    const last = lengths.length - 1;
    if (!length) return;
    // parts that follow each other in both texts are one
    if (last >= 0 && sourceOffsets[last] + lengths[last] === origin && generatedOffsets[last] + lengths[last] === at) {
      lengths[last] += length;
      return;
    }
    sourceOffsets.push(origin);
    generatedOffsets.push(at);
    lengths.push(length);
  });
  const all = [{ sourceOffsets, generatedOffsets, lengths, data: EVERYTHING }];
  // a name that was put into quotes: what is wrong with it is said of the whole
  generatedOffsets.forEach((at, i) => {
    const length = /^[\w$-]+/.exec(source.slice(sourceOffsets[i], sourceOffsets[i] + lengths[i]))?.[0].length;
    const quote = generated[at - 1];
    if (!length || (quote !== '"' && quote !== "'") || generated[at + length] !== quote) return;
    all.push({
      sourceOffsets: [sourceOffsets[i]], generatedOffsets: [at - 1],
      lengths: [length], generatedLengths: [length + 2], data: { verification: true },
    });
  });
  return all;
}

/**
 * A plugin of Volar for one that turns a whole document into TypeScript:
 * `convert(text, path)` returns `{ code, mappings, kind }`, or throws.
 */
export function plugin(ending, convert) {
  const generate = (path, snapshot, old) => {
    const text = snapshot.getText(0, snapshot.getLength());
    const root = { id: "root", languageId: ending, snapshot, mappings: [], embeddedCodes: [], problem: undefined };
    try {
      const { code, mappings, kind = ts.ScriptKind.TSX, problems } = convert(text, path);
      root.kind = kind;
      root.problems = problems;
      root.embeddedCodes.push({ id: "code", languageId: "typescript", snapshot: ts.ScriptSnapshot.fromString(code), mappings });
    } catch (error) {
      // its tags are being written: nothing is said until they can be read
      root.error = error;
      root.kind = old?.kind ?? ts.ScriptKind.TSX;
      root.embeddedCodes.push({ id: "code", languageId: "typescript", snapshot: ts.ScriptSnapshot.fromString("export default {} as any;"), mappings: [] });
    }
    return root;
  };
  return {
    getLanguageId: (path) => (path.endsWith(`.${ending}`) ? ending : undefined),
    createVirtualCode: (path, languageId, snapshot) => (languageId === ending ? generate(path, snapshot) : undefined),
    updateVirtualCode: (path, old, snapshot) => generate(path, snapshot, old),
    typescript: {
      extraFileExtensions: [{ extension: ending, isMixedContent: true, scriptKind: ts.ScriptKind.Deferred }],
      getServiceScript: (root) => ({
        code: root.embeddedCodes[0],
        extension: { [ts.ScriptKind.TS]: ".ts", [ts.ScriptKind.JS]: ".js", [ts.ScriptKind.JSX]: ".jsx" }[root.kind] ?? ".tsx",
        scriptKind: root.kind,
      }),
    },
  };
}

const blank = (text) => text.replace(/[^\r\n]/g, " ");

/** The text of a component with everything but its scripts blank. */
function scriptsOf(text, frontmatter) {
  const code = /(<script\b[^>]*>)([^]*?)(?=<\/script|$)/gi;
  let made = "", at = 0;
  const keep = (from, to) => {
    made += blank(text.slice(at, from)) + text.slice(from, to);
    at = to;
  };
  const front = frontmatter?.exec(text);
  if (front) {
    const dashes = front[0].indexOf("---") + 3;
    keep(dashes, front[0].lastIndexOf("---"));
    code.lastIndex = front[0].length;
  }
  for (const m of text.matchAll(code)) if (m.index >= at) keep(m.index + m[1].length, m.index + m[0].length);
  return made + blank(text.slice(at));
}

/** A service for one document at a time that only looks at how it is written. */
function structure(frontmatter) {
  let file = "", content = "", version = 0;
  const syntax = ts.createLanguageService({
    getCompilationSettings: () => ({ allowNonTsExtensions: true, noLib: true }),
    getScriptFileNames: () => [file],
    getScriptVersion: () => String(version),
    getScriptSnapshot: (path) => (path === file ? ts.ScriptSnapshot.fromString(content) : undefined),
    getScriptKind: () => ts.ScriptKind.TS,
    getCurrentDirectory: () => "/",
    getDefaultLibFileName: () => "",
    fileExists: () => false,
    readFile: () => undefined,
  }, undefined, ts.LanguageServiceMode.Syntactic);
  return (path, text) => {
    file = path;
    content = scriptsOf(text, frontmatter);
    version++;
    return syntax;
  };
}

/** Names that only the generated TypeScript has. */
const GENERATED = /^(\$\$(render|sveltets|_)|__(sveltets|VLS)_|\w+__(Svelte|Astro)Component_$)/;

/** A TypeScript service that sees components. */
function service(plugins) {
  return (project, host) => {
    const { getScriptSnapshot, getScriptVersion } = host;
    // the same snapshot while the text is the same: a new one is converted again
    const snapshots = new Map();
    const snapshot = (path) => {
      const version = getScriptVersion(path);
      const known = snapshots.get(path);
      if (known?.version === version) return known.snapshot;
      const made = getScriptSnapshot(path);
      snapshots.set(path, { version, snapshot: made });
      return made;
    };
    host.getScriptSnapshot = snapshot;
    let cache = ts.createModuleResolutionCache("/", (n) => n, host.getCompilationSettings());
    host.resolveModuleNameLiterals = (literals, file, redirect, options, source) =>
      literals.map((l) =>
        ts.resolveModuleName(l.text, file, options, host, cache, redirect, ts.getModeForUsageLocation(source, l, options)));
    const { getProjectVersion } = host;
    let version;
    host.getProjectVersion = () => {
      const now = getProjectVersion();
      // files may have come: what was not there is looked for again
      if (project.unresolved && now !== version) cache = ts.createModuleResolutionCache("/", (n) => n, host.getCompilationSettings());
      version = now;
      return now;
    };
    const files = new FileMap(true);
    const language = createLanguage([...plugins(project, host), { getLanguageId: resolveFileLanguageId }], files, (path) => {
      const now = snapshot(path);
      if (now) language.scripts.set(path, now);
      else language.scripts.delete(path);
    });
    decorateLanguageServiceHost(typescript, language, host);
    const { proxy, initialize } = createProxyLanguageService(ts.createLanguageService(host));
    initialize(language);
    project.language = language;
    return proxy;
  };
}

/**
 * Starts the server of one kind of components:
 *
 * - `ending`: of their files, without a dot;
 * - `package`: what has to be in node_modules for types;
 * - `plugins(project, host)`: the plugins of Volar;
 * - `libraries`, `files(workspace)`: declarations that come along, and those to load;
 * - `options`: compiler options they need; `ignored`: codes of problems that are none;
 * - `ready`: a promise, if there is something to wait for;
 * - `problems(root, document)`: what is wrong with the markup;
 * - `frontmatter`: an expression for the code at the top that is in no element.
 */
export function start(components) {
  serve((host) => {
    const ending = components.ending;
    const code = createTypeScript(host, {
      libraries: {},
      files: () => [],
      options: {},
      ...components,
      extensions: [{ extension: `.${ending}`, isMixedContent: true, scriptKind: ts.ScriptKind.Deferred }],
      service: service(components.plugins),
      structure: structure(components.frontmatter),
      scripts(text) {
        const scripts = scriptsOf(text, components.frontmatter);
        return (offset) => /\S/.test(scripts[offset] ?? "");
      },
      problems: (project, path) => {
        const root = project.language.scripts.get(path)?.generated?.root;
        const file = { fileName: path };
        return (root && components.problems?.(root) || []).map((p) => ({
          file, start: p.start, length: Math.max(p.end - p.start, 1), source: ending,
          category: ts.DiagnosticCategory.Error, messageText: p.message, code: p.code,
        }));
      },
    });
    // the HTML service follows the documents by itself
    const onDocument = host.onDocument;
    const page = createHtml(host);
    host.onDocument = onDocument;

    const views = new WeakMap();
    /** The document as the HTML service gets it. */
    const view = (document) => {
      if (!components.frontmatter) return document;
      let known = views.get(document);
      if (known?.version !== document.version) {
        known = TextDocument.create(document.uri, "html", document.version, document.getText().replace(components.frontmatter, blank));
        views.set(document, known);
      }
      return known;
    };
    const inScript = (document, position) => {
      const before = document.getText().slice(0, document.offsetAt(position));
      const open = before.lastIndexOf("<script");
      if (open >= 0) return before.includes(">", open) && !before.includes("</script", open);
      const front = components.frontmatter?.exec(document.getText())?.[0].length ?? 0;
      return before.length < front;
    };
    const empty = (r) => !r || (Array.isArray(r) && !r.length) || (r.items && !r.items.length);
    /** What the TypeScript service says; else, outside of scripts, what the HTML one does. */
    const first = (method) => async (d, p) => {
      let failed;
      const answer = await code.requests[method](d, p).catch((err) => void (failed = err));
      if (!empty(answer)) return answer;
      const other = !inScript(d, p.position) && (await page.requests[method]?.(view(d), p));
      if (empty(other) && failed) throw failed;
      return other || null;
    };
    const both = (method) => async (d, p) => {
      const [a, b] = await Promise.all([code.requests[method](d, p).catch(() => []), page.requests[method](view(d), p)]);
      return [...(a ?? []), ...(b ?? [])];
    };
    const requests = {
      ...code.requests,
      "textDocument/completion": async (d, p) => {
        const typed = await code.requests["textDocument/completion"](d, p).catch(() => null);
        if (typed) typed.items = typed.items.filter((i) => !GENERATED.test(i.label));
        if (inScript(d, p.position)) return typed;
        const tags = await page.requests["textDocument/completion"](view(d), p);
        if (empty(typed)) return tags;
        const names = new Set(typed.items.map((i) => i.label));
        return { isIncomplete: true, items: [...typed.items, ...(tags?.items ?? []).filter((i) => !names.has(i.label))] };
      },
      "textDocument/hover": first("textDocument/hover"),
      "textDocument/definition": first("textDocument/definition"),
      "textDocument/references": first("textDocument/references"),
      "textDocument/documentHighlight": first("textDocument/documentHighlight"),
      "textDocument/rename": first("textDocument/rename"),
      "textDocument/documentSymbol": both("textDocument/documentSymbol"),
      "textDocument/foldingRange": both("textDocument/foldingRange"),
      "textDocument/documentLink": (d, p) => page.requests["textDocument/documentLink"](view(d), p),
      "textDocument/selectionRange": (d, p) => page.requests["textDocument/selectionRange"](view(d), p),
    };
    // a formatter for a part of the document would spoil the rest
    delete requests["textDocument/formatting"];
    delete requests["textDocument/rangeFormatting"];
    const { documentFormattingProvider: _, documentRangeFormattingProvider: __, ...capabilities } = code.capabilities;
    const triggers = new Set([...capabilities.completionProvider.triggerCharacters, ...page.capabilities.completionProvider.triggerCharacters]);
    return {
      capabilities: {
        ...capabilities,
        completionProvider: { ...capabilities.completionProvider, triggerCharacters: [...triggers] },
        documentLinkProvider: {},
        renameProvider: true,
      },
      configure(all) {
        code.configure(all);
        page.configure(all);
      },
      validate: async (d) => [...(await code.validate(d)), ...page.validate(view(d))],
      requests,
    };
  });
}
