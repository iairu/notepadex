// GraphQL: the language service of GraphiQL and Visual Studio Code, with
// the schema that the files of the opened folder make up.

import { buildASTSchema, GraphQLError, isExecutableDefinitionNode, isTypeSystemDefinitionNode, isTypeSystemExtensionNode, parse, visit } from "graphql";
import { getAutocompleteSuggestions, getDiagnostics, getHoverInformation } from "graphql-language-service";
import { plain } from "./plain.mjs";
import { ending, Project } from "./project.mjs";
import { serve } from "./server.mjs";

const ENDINGS = new Set(["graphql", "graphqls", "gql"]);
const BUILT_IN = ["Int", "Float", "String", "Boolean", "ID"];
const ERROR = 1;
const FUNCTION = 12, FIELD = 8, VALUE = 22;
const KINDS = {
  ObjectTypeDefinition: 5, InterfaceTypeDefinition: 11, UnionTypeDefinition: 10, EnumTypeDefinition: 10,
  InputObjectTypeDefinition: 23, ScalarTypeDefinition: 13, DirectiveDefinition: 24, SchemaDefinition: 3,
};

export function create(host) {
  const project = new Project(host, (uri) => ENDINGS.has(ending(uri)), () => host.checkAll());

  const parsed = new WeakMap();
  /** `{ ast }`, or the last one that could be read and the `error` there is now. */
  const read = (document) => {
    const known = parsed.get(document);
    if (known?.version === document.version) return known;
    const made = { version: document.version, ast: known?.ast, error: undefined };
    const text = document.getText();
    try {
      if (text.replace(/#.*/g, "").trim()) made.ast = parse(text);
      else made.ast = undefined;
    } catch (error) {
      if (!(error instanceof GraphQLError)) throw error;
      made.error = error;
    }
    made.current = !made.error;
    parsed.set(document, made);
    return made;
  };
  const definitions = function* () {
    for (const document of project.all()) {
      if (!ENDINGS.has(ending(document.uri)) && document.languageId !== "graphql") continue;
      for (const node of read(document).ast?.definitions ?? []) yield { document, node };
    }
  };

  let built;
  /** The schema of the folder; `sure` unless something in it is there twice. */
  const schema = () => {
    const nodes = [], names = new Set();
    let sure = true;
    for (const { node } of definitions()) {
      if (!isTypeSystemDefinitionNode(node) && !isTypeSystemExtensionNode(node)) continue;
      nodes.push(node);
      if (isTypeSystemExtensionNode(node)) continue;
      const name = `${node.kind === "DirectiveDefinition" ? "@" : ""}${node.name?.value ?? "schema"}`;
      if (names.has(name)) sure = false;
      names.add(name);
    }
    if (built && built.nodes.length === nodes.length && built.nodes.every((n, i) => n === nodes[i])) return built;
    built = { nodes, sure, schema: undefined };
    // (extensions of a type add to it only where the type is)
    if (nodes.some(isTypeSystemDefinitionNode)) {
      try {
        built.schema = buildASTSchema({ kind: "Document", definitions: merged(nodes) }, { assumeValidSDL: true });
      } catch (err) {
        console.warn("NotepadEX language server graphql:", err.message);
      }
    }
    return built;
  };
  /** The definitions with what `extend type` adds to them. */
  function merged(nodes) {
    const all = new Map();
    for (const node of nodes) if (isTypeSystemDefinitionNode(node)) all.set(`${node.kind}:${node.name?.value}`, node);
    for (const node of nodes) {
      if (!isTypeSystemExtensionNode(node)) continue;
      const key = `${node.kind.replace("Extension", "Definition")}:${node.name?.value}`;
      const base = all.get(key) ?? { ...node, kind: node.kind.replace("Extension", "Definition") };
      const joined = { ...base };
      if (all.has(key)) {
        for (const part of ["fields", "values", "types", "interfaces", "directives", "operationTypes"]) {
          if (node[part]?.length) joined[part] = [...(base[part] ?? []), ...node[part]];
        }
      }
      all.set(key, joined);
    }
    // a type that is nowhere is a mistake (`validate` says so), not the end of the schema
    const made = [...all.values()];
    const known = new Set([...BUILT_IN, ...made.map((n) => n.name?.value)]);
    visit({ kind: "Document", definitions: [...made] }, {
      NamedType({ name }) {
        if (known.has(name.value)) return;
        known.add(name.value);
        made.push({ kind: "ScalarTypeDefinition", name });
      },
    });
    return made;
  }

  const range = (document, { loc }) => ({ start: document.positionAt(loc.start), end: document.positionAt(loc.end) });
  // the service counts lines and characters as LSP does, in objects that ask to be compared
  const point = ({ line, character }) => ({
    line,
    character,
    setLine() {},
    setCharacter() {},
    lessThanOrEqualTo: (o) => line < o.line || (line === o.line && character <= o.character),
  });

  /** The name at `position`: `{ name, kind, parent }`, its use or definition. */
  const nameAt = (document, position) => {
    const { ast, current } = read(document);
    if (!ast || !current) return;
    const at = document.offsetAt(position);
    let found;
    visit(ast, {
      enter(node, _key, parent, _path, ancestors) {
        if (at < node.loc.start || at > node.loc.end) return false;
        if (node.kind === "Name") {
          const above = ancestors.filter((a) => !Array.isArray(a));
          found = { node, parent: Array.isArray(parent) ? above.at(-1) : parent, above };
        }
      },
    });
    return found;
  };
  /** What a name is one of: names of the same group and text are the same thing. */
  const group = ({ parent, above }) => {
    switch (parent.kind) {
      case "FragmentDefinition":
      case "FragmentSpread":
        return "fragment";
      case "Directive":
      case "DirectiveDefinition":
        return "directive";
      case "NamedType":
        return "type";
      case "Variable":
        return `variable ${above.find((a) => a.kind === "OperationDefinition" || a.kind === "FragmentDefinition")?.loc.start}`;
      case "FieldDefinition":
      case "InputValueDefinition":
      case "Field":
      case "Argument":
      case "ObjectField":
      case "EnumValueDefinition":
      case "OperationDefinition":
        return undefined;
      default:
        return /Type(Definition|Extension)$/.test(parent.kind) ? "type" : undefined;
    }
  };
  /** Every place of the thing named at `position`, `{ document, node, defines }`. */
  const places = (document, position) => {
    const at = nameAt(document, position);
    const which = at && group(at);
    if (!which) return [];
    const all = [];
    const documents = which.startsWith("variable") ? [document] : [...new Set([...definitions()].map((d) => d.document))];
    for (const d of documents) {
      visit(read(d).ast, {
        Name(node, _key, parent, _path, ancestors) {
          if (node.value !== at.node.value) return;
          const above = ancestors.filter((a) => !Array.isArray(a));
          if (group({ parent, above }) !== which) return;
          const defines = /Definition$/.test(parent.kind) || (parent.kind === "Variable" && above.at(-2)?.kind === "VariableDefinition") || false;
          all.push({ document: d, node, defines });
        },
      });
    }
    return all;
  };
  const location = ({ document, node }) => ({ uri: document.uri, range: range(document, node) });

  /** The definition of a field that is asked for, by the type that the schema gives. */
  const fieldDefinition = (document, position) => {
    const at = nameAt(document, position);
    if (at?.parent.kind !== "Field") return [];
    let type;
    for (const node of at.above) {
      if (node.kind === "OperationDefinition") type = schema().schema?.getRootType(node.operation)?.name;
      else if ((node.kind === "FragmentDefinition" || node.kind === "InlineFragment") && node.typeCondition) type = node.typeCondition.name.value;
      else if (node.kind === "Field" && node !== at.parent) {
        let next = schema().schema?.getType(type)?.getFields?.()[node.name.value]?.type;
        while (next?.ofType) next = next.ofType;
        type = next?.name;
      }
    }
    const found = [];
    for (const { document: d, node } of definitions()) {
      if (node.name?.value !== type || !node.fields) continue;
      for (const f of node.fields) if (f.name.value === at.node.value) found.push(location({ document: d, node: f.name }));
    }
    return found;
  };

  const waits = (handler) => async (d, p) => {
    await project.ready();
    return handler(d, p);
  };
  const fragments = (except) => [...definitions()].filter((d) => d.node.kind === "FragmentDefinition" && d.document !== except).map((d) => d.node);

  return {
    capabilities: {
      completionProvider: { triggerCharacters: [" ", ":", "$", "(", "@", "{"] },
      hoverProvider: true,
      definitionProvider: true,
      referencesProvider: true,
      documentHighlightProvider: true,
      renameProvider: true,
      documentSymbolProvider: true,
      workspaceSymbolProvider: true,
    },
    validate: waits((d) => {
      const { ast, error } = read(d);
      if (error) {
        const start = d.positionAt(error.positions?.[0] ?? 0);
        const end = d.positionAt((error.positions?.[0] ?? 0) + 1);
        return [{ range: { start, end }, severity: ERROR, source: "GraphQL", message: error.message.replace(/^Syntax Error: /, "") }];
      }
      if (!ast) return [];
      const { schema: whole, sure, nodes } = schema();
      if (!whole || !sure) return [];
      if (ast.definitions.some(isExecutableDefinitionNode)) {
        const known = new Set(ast.definitions.map((n) => n.name?.value));
        const others = fragments(d).filter((f) => !known.has(f.name.value));
        const lines = d.lineCount;
        return getDiagnostics(d.getText(), whole, undefined, false, others)
          .filter((x) => x.range.start.line < lines)
          .map(({ range: { start, end }, severity, message }) => ({
            range: { start: { line: start.line, character: start.character }, end: { line: end.line, character: end.character } },
            severity,
            source: "GraphQL",
            message,
          }));
      }
      // a schema: the types it names
      const types = new Set([...BUILT_IN, ...nodes.map((n) => n.name?.value)]);
      const unknown = [];
      visit(ast, {
        NamedType(node) {
          if (!types.has(node.name.value)) {
            unknown.push({ range: range(d, node), severity: ERROR, source: "GraphQL", message: `Unknown type "${node.name.value}".` });
          }
        },
      });
      return unknown;
    }),
    requests: {
      "textDocument/completion": waits((d, { position }) => {
        const { schema: whole } = schema();
        if (!whole) return [];
        return getAutocompleteSuggestions(whole, d.getText(), point(position), undefined, fragments(d))
          .filter((i) => i.label)
          .map((i) => ({
            label: i.label,
            kind: i.kind,
            detail: i.detail ? String(i.detail) : undefined,
            documentation: i.documentation || undefined,
            insertText: i.insertText,
            insertTextFormat: i.insertTextFormat,
            tags: i.isDeprecated ? [1] : undefined,
          }));
      }),
      "textDocument/hover": waits((d, { position }) => {
        const { schema: whole } = schema();
        const contents = whole && getHoverInformation(whole, d.getText(), point(position));
        if (contents) return { contents: typeof contents === "string" ? plain(contents) : contents };
        const type = nameAt(d, position);
        const node = type && group(type) === "type" && [...definitions()].find((x) => x.node.name?.value === type.node.value);
        if (!node) return null;
        const { loc, description } = node.node;
        const text = node.document.getText().slice(description?.loc.end ?? loc.start, loc.end).trim();
        return { contents: description ? `${text}\n\n${description.value}` : text };
      }),
      "textDocument/definition": waits((d, { position }) => {
        const defines = places(d, position).filter((x) => x.defines).map(location);
        return defines.length ? defines : fieldDefinition(d, position);
      }),
      "textDocument/references": waits((d, { position, context }) =>
        places(d, position).filter((x) => context?.includeDeclaration || !x.defines).map(location)),
      "textDocument/documentHighlight": waits((d, { position }) =>
        places(d, position).filter((x) => x.document === d).map((x) => ({ range: range(d, x.node), kind: x.defines ? 3 : 2 }))),
      "textDocument/rename": waits((d, { position, newName }) => {
        const changes = {};
        for (const x of places(d, position)) (changes[x.document.uri] ??= []).push({ range: range(x.document, x.node), newText: newName });
        return { changes };
      }),
      "textDocument/documentSymbol": (d) => (read(d).current ? (read(d).ast?.definitions ?? []) : []).map((n) => symbol(d, n)),
      "workspace/symbol": waits((_, { query }) => {
        const typed = query.toLowerCase();
        return [...definitions()]
          .filter(({ node }) => node.name?.value.toLowerCase().includes(typed))
          .map(({ document, node }) => ({ name: node.name.value, kind: KINDS[node.kind] ?? FUNCTION, location: location({ document, node: node.name }) }));
      }),
    },
  };

  function symbol(d, node) {
    const inner = node.fields ?? node.values ?? [];
    return {
      name: node.name?.value ?? node.operation ?? "schema",
      detail: node.operation,
      kind: KINDS[node.kind.replace("Extension", "Definition")] ?? FUNCTION,
      range: range(d, node),
      selectionRange: range(d, node.name ?? node),
      children: inner.map((f) => ({
        name: f.name.value,
        kind: node.values ? VALUE : FIELD,
        range: range(d, f),
        selectionRange: range(d, f.name),
      })),
    };
  }
}

if (globalThis.WorkerGlobalScope) serve(create);
