// XML: libxml2 compiled to WebAssembly says what is wrong with a document,
// by itself and against its DTD or schema in the opened folder; the rest is
// small and here.

import { ParseOption, XmlBufferInputProvider, XmlDocument, xmlRegisterInputProvider, XsdValidator } from "libxml2-wasm";
import { ending, Project } from "./project.mjs";
import { serve } from "./server.mjs";
import { schemaOf } from "./xml-schema.mjs";
import { elementAt, openAt, read } from "./xml-tree.mjs";

const FIELD = 5, PROPERTY = 10, VALUE = 12, SNIPPET = 2, MODULE = 2;
/** Documents longer than this are not read against a schema: it takes a second for each change. */
const LONGEST = 4_000_000;

serve((host) => {
  const project = new Project(host, (uri) => ["xsd", "dtd", "ent", "mod"].includes(ending(uri)), () => {
    schemas.clear();
    host.checkAll();
  });
  // what libxml2 may read: schemas and DTDs of the opened folder, nothing else
  const files = new XmlBufferInputProvider({});
  const provider = {
    match: (name) => !!give(name),
    open: (name) => {
      const uri = give(name);
      files.addBuffer(uri, new TextEncoder().encode(project.document(uri).getText()));
      return files.open(uri);
    },
    read: (fd, buffer) => files.read(fd, buffer),
    close: (fd) => files.close(fd),
  };
  function give(name) {
    try {
      const uri = new URL(name).href;
      return ["xsd", "dtd", "ent", "mod"].includes(ending(uri)) && project.document(uri) ? uri : undefined;
    } catch {
      return undefined;
    }
  }
  xmlRegisterInputProvider(provider);

  const trees = new WeakMap();
  const tree = (document) => {
    const known = trees.get(document);
    if (known?.version === document.version) return known;
    const made = { version: document.version, ...read(document.getText()) };
    trees.set(document, made);
    return made;
  };
  const value = (element, name) => element?.attributes.find((a) => a.name.endsWith(name))?.value;
  const resolve = (path, base) => {
    try {
      return give(new URL(path, base).href);
    } catch {
      return undefined;
    }
  };
  /** The schema file that a document names, in the opened folder. */
  const schemaFile = (document) => {
    const root = tree(document).roots[0];
    const alone = value(root, ":noNamespaceSchemaLocation");
    const pairs = value(root, ":schemaLocation")?.trim().split(/\s+/) ?? [];
    const own = root && (root.attributes.find((a) => a.name === (root.name.includes(":") ? `xmlns:${root.name.split(":")[0]}` : "xmlns"))?.value);
    const at = pairs.findIndex((space, i) => i % 2 === 0 && space === own);
    const path = alone ?? (at >= 0 ? pairs[at + 1] : undefined);
    return path && resolve(path, document.uri);
  };
  const schemas = new Map();
  /** The schema's `names` (xml-schema.mjs) and its `validator`, made when they are asked for. */
  const schema = (document) => {
    const uri = schemaFile(document);
    if (!uri) return undefined;
    const version = project.document(uri).getText();
    let known = schemas.get(uri);
    if (known?.version !== version) {
      known?.validator?.dispose();
      known = { version, uri };
      schemas.set(uri, known);
    }
    return known;
  };
  const names = (document) => {
    const known = schema(document);
    if (!known) return undefined;
    if (!known.names) {
      const all = new Map();
      const add = (uri) => {
        if (!uri || all.has(uri)) return;
        const d = project.document(uri);
        const t = { ...read(d.getText()), text: d.getText() };
        all.set(uri, t);
        for (const node of t.roots[0]?.children ?? []) {
          if (/(^|:)(include|import|redefine)$/.test(node.name)) add(resolve(value(node, "schemaLocation") ?? "", uri));
        }
      };
      add(known.uri);
      known.names = schemaOf([...all.values()]);
    }
    return known.names;
  };
  const validator = (known) => {
    if (known.validator === undefined) {
      known.validator = null;
      let doc;
      try {
        doc = XmlDocument.fromString(known.version, { url: known.uri, option: ParseOption.XML_PARSE_NONET });
        known.validator = XsdValidator.fromDoc(doc);
      } catch (err) {
        known.wrong = String(err.message).split("\n")[0];
      } finally {
        doc?.dispose();
      }
    }
    return known.validator;
  };

  const problem = (document, d) => {
    const line = Math.min(Math.max(d.line - 1, 0), document.lineCount - 1);
    const text = document.getText({ start: { line, character: 0 }, end: { line: line + 1, character: 0 } }).replace(/\r?\n$/, "");
    // a schema's messages have the line alone; columns count bytes
    let from = d.col > 0 ? new TextDecoder().decode(new TextEncoder().encode(text).slice(0, d.col - 1)).length : text.length - text.trimStart().length;
    from = Math.min(from, Math.max(text.length - 1, 0));
    const to = d.col > 0 ? from + 1 : text.trimEnd().length;
    return {
      range: { start: { line, character: from }, end: { line, character: Math.max(to, from) } },
      severity: d.level === 1 ? 2 : 1,
      source: "XML",
      message: d.message.trim().replace(/^Element '\{[^}]*\}/, "Element '"),
    };
  };
  const own = (document) => (d) => !d.file || d.file === document.uri;

  const waits = (handler) => async (d, p) => {
    await project.ready();
    return handler(d, p);
  };
  const range = (d, start, end) => ({ start: d.positionAt(start), end: d.positionAt(end) });
  /** The first and last name of the element whose name is at `position`. */
  const pair = (d, position) => {
    const offset = d.offsetAt(position);
    const { tags } = tree(d);
    const tag = tags.find((t) => t.name <= offset && t.element && offset <= t.name + t.element.name.length);
    if (!tag) return [];
    return tags.filter((t) => t.element === tag.element).map((t) => range(d, t.name, t.name + t.element.name.length));
  };

  function complete(d, position) {
    const text = d.getText();
    const offset = d.offsetAt(position);
    const { tags } = tree(d);
    const from = text.lastIndexOf("<", offset - 1);
    const inTag = from >= 0 && /^<\/?[^<>]*$/.test(text.slice(from, offset).replace(/"[^"]*"|'[^']*'/g, ""));
    const allowed = names(d);
    if (!inTag) return [];
    const tagText = text.slice(from, offset);
    if (tagText.startsWith("</")) {
      const open = openAt(tree(d), from);
      if (!open) return [];
      const rest = /^[^<>\s]*>?/.exec(text.slice(offset))[0];
      return [{ label: `/${open.name}`, filterText: open.name, kind: PROPERTY, textEdit: { range: range(d, from + 2, offset + rest.length), newText: `${open.name}>` } }];
    }
    const typedName = /^<([^\s<>/"'=]*)$/.exec(tagText);
    const doc = (i) => ({ documentation: i.documentation || undefined });
    if (typedName) {
      const parent = openAt(tree(d), from);
      const prefix = parent?.name.includes(":") ? `${parent.name.split(":")[0]}:` : "";
      const known = allowed?.elements(parent).map((e) => ({ ...e, name: prefix + e.name })) ?? [];
      const list = known.length ? known : [...new Set(tags.filter((t) => t.start !== from && !t.closing).map((t) => t.element.name))].map((name) => ({ name }));
      const items = list.map((e) => ({ label: e.name, kind: PROPERTY, ...doc(e), textEdit: { range: range(d, from + 1, offset), newText: e.name } }));
      if (parent && !typedName[1]) items.push({ label: `/${parent.name}`, kind: PROPERTY, textEdit: { range: range(d, from + 1, offset), newText: `/${parent.name}>` } });
      return items;
    }
    const element = tags.find((t) => t.start === from)?.element;
    if (!element) return [];
    const quoted = /([^\s"'=<>]+)\s*=\s*("[^"]*|'[^']*)$/.exec(tagText);
    const known = allowed?.attributes(element) ?? [];
    if (quoted) {
      const attribute = known.find((a) => a.name === quoted[1]);
      const list = attribute?.values.length ? attribute.values
        : [...new Set(tags.flatMap((t) => (t.closing || t.element === element || t.element.name !== element.name ? [] : t.element.attributes)).filter((a) => a.name === quoted[1]).map((a) => a.value))];
      return list.filter(Boolean).map((v) => ({ label: v, kind: VALUE, textEdit: { range: range(d, offset - quoted[2].length + 1, offset), newText: v } }));
    }
    if (!/\s[^\s"'=]*$/.test(tagText)) return [];
    const typed = /[^\s"'=]*$/.exec(tagText)[0].length;
    const there = new Set(element.attributes.filter((a) => a.start !== offset - typed).map((a) => a.name));
    const same = tags.filter((t) => !t.closing && t.element !== element && t.element.name === element.name);
    const list = known.length ? known : [...new Set(same.flatMap((t) => t.element.attributes.map((a) => a.name)))].map((name) => ({ name }));
    return list.filter((a) => !there.has(a.name)).map((a) => ({
      label: a.name, kind: FIELD, ...doc(a), sortText: `${a.required ? 0 : 1}${a.name}`, insertTextFormat: SNIPPET,
      textEdit: { range: range(d, offset - typed, offset), newText: `${a.name}="$1"` },
    }));
  }

  return {
    capabilities: {
      completionProvider: { triggerCharacters: ["<", "/", " ", '"', "'"] },
      hoverProvider: true,
      definitionProvider: true,
      documentHighlightProvider: true,
      documentSymbolProvider: true,
      foldingRangeProvider: true,
      renameProvider: true,
      linkedEditingRangeProvider: true,
    },
    validate: waits((d) => {
      const text = d.getText();
      if (!text.trim()) return [];
      const { XML_PARSE_DTDLOAD, XML_PARSE_DTDVALID, XML_PARSE_NONET, XML_PARSE_IGNORE_ENC } = ParseOption;
      const dtd = /<!DOCTYPE\s+[^\s[>]+\s+(?:SYSTEM|PUBLIC\s+(?:"[^"]*"|'[^']*'))\s+(?:"([^"]*)"|'([^']*)')/.exec(text.slice(0, 20_000));
      const reads = dtd && resolve(dtd[1] ?? dtd[2], d.uri);
      const internal = /<!DOCTYPE[^>[]*\[[^]*?<!ELEMENT/.test(text.slice(0, 20_000));
      const option = XML_PARSE_NONET | XML_PARSE_IGNORE_ENC | (reads ? XML_PARSE_DTDLOAD | XML_PARSE_DTDVALID : internal && !dtd ? XML_PARSE_DTDVALID : 0);
      let doc;
      try {
        doc = XmlDocument.fromString(text, { url: d.uri, option });
        const problems = doc.warnings.filter(own(d)).map((w) => problem(d, w));
        const known = text.length < LONGEST ? schema(d) : undefined;
        if (!known) return problems;
        const check = validator(known);
        if (!check) return [...problems, problem(d, { line: 1, col: 0, level: 1, message: `The schema cannot be read: ${known.wrong}` })];
        try {
          check.validate(doc);
        } catch (err) {
          if (!err.details) throw err;
          problems.push(...err.details.map((x) => problem(d, x)));
        }
        return problems;
      } catch (err) {
        if (!err.details) throw err;
        return err.details.filter(own(d)).slice(0, 100).map((x) => problem(d, x));
      } finally {
        doc?.dispose();
      }
    }),
    requests: {
      "textDocument/completion": waits((d, { position }) => complete(d, position)),
      "textDocument/hover": waits((d, { position }) => {
        const offset = d.offsetAt(position);
        const element = elementAt(tree(d), offset);
        const known = element && names(d);
        if (!known) return null;
        const attribute = element.attributes.find((a) => a.start <= offset && offset <= a.start + a.name.length);
        if (attribute) {
          const about = known.attributes(element).find((a) => a.name === attribute.name);
          const lines = [about?.documentation, about?.values.length ? `One of: ${about.values.join(", ")}` : ""].filter(Boolean);
          return lines.length ? { contents: `${attribute.name}\n\n${lines.join("\n\n")}` } : null;
        }
        const about = pair(d, position).length ? known.about(element) : undefined;
        return about?.documentation ? { contents: `${element.name}\n\n${about.documentation}` } : null;
      }),
      // from one end of an element to the other
      "textDocument/definition": (d, { position }) => {
        const ends = pair(d, position);
        const within = ({ start, end }) => d.offsetAt(start) <= d.offsetAt(position) && d.offsetAt(position) <= d.offsetAt(end);
        const other = ends.find((r) => !within(r));
        return other ? { uri: d.uri, range: other } : null;
      },
      "textDocument/documentHighlight": (d, { position }) => pair(d, position).map((r) => ({ range: r, kind: 1 })),
      "textDocument/linkedEditingRange": (d, { position }) => {
        const ranges = pair(d, position);
        return ranges.length === 2 ? { ranges } : null;
      },
      "textDocument/rename": (d, { position, newName }) => ({
        changes: { [d.uri]: pair(d, position).map((r) => ({ range: r, newText: newName })) },
      }),
      "textDocument/documentSymbol": (d) => {
        // a long list of data is not an outline
        let left = 5000;
        const symbols = (list) => {
          const made = [];
          for (const e of list) {
            if (left-- <= 0) break;
            const named = e.attributes.find((a) => /^(xml:)?(id|name|key)$/i.test(a.name));
            made.push({
              name: e.name || "?",
              detail: named?.value,
              kind: MODULE,
              range: range(d, e.start, e.end),
              selectionRange: range(d, e.start, Math.min(e.open, e.end)),
              children: symbols(e.children),
            });
          }
          return made;
        };
        return symbols(tree(d).roots);
      },
      "textDocument/foldingRange": (d) => {
        const folds = [];
        for (const { element, closing } of tree(d).tags) {
          if (closing || element.close === undefined) continue;
          const startLine = d.positionAt(element.start).line;
          const endLine = d.positionAt(element.close).line - 1;
          if (endLine > startLine) folds.push({ startLine, endLine });
        }
        return folds;
      },
    },
  };
});
