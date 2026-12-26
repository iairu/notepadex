// What is named where in a document, read with a Tree-sitter parser.

import "./node/tree-sitter.mjs";
import { Language, Parser, Query } from "web-tree-sitter";
import { GRAMMARS } from "./code-grammars.mjs";
import { KIND } from "./code-kinds.mjs";
import { bytes } from "./wasm.mjs";

const ANY_NAME = "(_ name: (_) @name)";
/** Parents with a `name` that name nothing: they use one. */
const USES = /invocation|call|access|expression|qualified|scoped|reference|argument|attribute|annotation|modifier|(^|_)use(_|$)|import|include|generic|heritage|super|_type$|directive|pair|index|selector|label|new_|catch/;
// C names a type by it wherever one is used: with a body it is its definition
const NEEDS_BODY = /_specifier$/;

/** What a declaration is part of, with its type and its modifiers. */
const AROUND = /^(declaration|(pointer|reference|init|array|function|parenthesized)_declarator|decorated_definition|template_declaration|field_declaration|method_signature|(local_)?(variable|lexical|const|var|val|property|declaration)_(declaration|statement|definition|list)|variable_declaration_list|local_declaration_statement|class_member|declaration_statement|function_definition)$/;
const MAKES_FUNCTION = /^(function|lambda|closure|procedure|anonymous_function|arrow_function)(_definition|_expression|_declaration|_literal)?$/;

/** What the type of a node says that it defines; undefined if nothing. */
const kinds = new Map();
function kindOf(type) {
  if (!kinds.has(type)) kinds.set(type, findKind(type));
  return kinds.get(type);
}
function findKind(type) {
  if (/namespace_declaration/.test(type)) return KIND.module;
  if (/^(data_type|newtype)$/.test(type)) return KIND.class;
  if (USES.test(type) && !/^(for|foreach|range|short|closure|block)_/.test(type)) return undefined;
  if (/param/.test(type)) return KIND.parameter;
  if (/constructor|destructor|init_declaration/.test(type) && !/data/.test(type)) return KIND.constructor;
  if (/method/.test(type)) return KIND.method;
  if (/func|procedure|subroutine|modifier_definition|signature/.test(type)) return KIND.function;
  if (/macro|preproc/.test(type)) return KIND.function;
  if (/enum(_|erat|$)?.*(variant|constant|member|entry|case|value)|enumerator$|_constructor$|variant$/.test(type)) return KIND.enumMember;
  if (/enum/.test(type)) return KIND.enum;
  if (/interface|trait|protocol/.test(type)) return KIND.interface;
  if (/struct|union/.test(type)) return KIND.struct;
  if (/class|object_definition|object_declaration|record|contract|library|resource|data_type|newtype/.test(type)) return KIND.class;
  if (/module|namespace|package|mod_item/.test(type)) return KIND.module;
  if (/const/.test(type)) return KIND.constant;
  if (/field|property|member|event/.test(type)) return KIND.field;
  if (/type|alias|typedef|delegate/.test(type)) return KIND.type;
  if (/var|val_|let|declar|bind|static|assign|given|default|output|error|state|initialized|for|range|binary|declaration|definition|_spec$|_item$/.test(type)) return KIND.variable;
  return undefined;
}

const parser = (() => {
  let made;
  return () => (made ??= Parser.init().then(() => new Parser()));
})();
const languages = new Map();

/** The parser's language and its questions, downloaded once. */
function load(id) {
  let language = languages.get(id);
  if (!language) {
    language = (async () => {
      const { wasm, queries } = GRAMMARS[id];
      await parser();
      const grammar = await Language.load(await bytes(wasm));
      // one that this version of the grammar does not know must not spoil the rest
      const good = (grammar.fields.includes("name") ? [ANY_NAME, ...queries] : queries).filter((text) => {
        try {
          new Query(grammar, text).delete();
          return true;
        } catch (err) {
          console.warn(`NotepadEX language server code (${id}): ${text}: ${err.message}`);
          return false;
        }
      });
      const asked = new Query(grammar, good.join("\n"));
      const general = good[0] === ANY_NAME ? 0 : -1;
      const types = [], keywords = new Set();
      for (let i = 0; i < grammar.nodeTypeCount; i++) {
        const type = grammar.nodeTypeForId(i);
        if (!type) continue;
        if (!grammar.nodeTypeIsNamed(i)) {
          if (/^[A-Za-z_]{2,}$/.test(type)) keywords.add(type);
        } else if (/identifier|^(name|constant|constructor|variable|alias|simple_name|function_name|instance_variable|global_variable|class_variable|field_name|variable_name|command_name)$/.test(type)) types.push(type);
      }
      const names = new Query(grammar, `[${[...new Set(types)].map((t) => `(${t})`).join(" ")}] @id`);
      return { grammar, asked, general, names, keywords: [...keywords] };
    })();
    languages.set(id, language);
    language.catch(() => languages.delete(id));
  }
  return language;
}

/** The last name in a compound one: `f` of `M.f`. */
function last(node) {
  while (node.namedChildCount && node.type !== "variable_name") node = node.lastNamedChild;
  return node;
}

export async function reader(id) {
  const { grammar, asked, general, names, keywords } = await load(id);
  const { word } = GRAMMARS[id];
  const parse = await parser();
  return {
    keywords,
    word,
    /** `{ defs, ids, quiet }`; the names in use only if they are `wanted`. */
    read(text, wanted) {
      parse.setLanguage(grammar);
      const tree = parse.parse(text);
      const defs = new Map(), ids = [], quiet = [];
      try {
        const matches = asked.matches(tree.rootNode).sort((a, b) => a.patternIndex - b.patternIndex);
        for (const { captures, patternIndex } of matches) {
          const sure = patternIndex !== general;
          const found = captures.find((c) => c.name === "name")?.node;
          if (!found) continue;
          const name = last(found);
          if (defs.has(name.startIndex) || !name.text || name.endIndex - name.startIndex > 200) continue;
          let def = captures.find((c) => c.name === "def")?.node;
          const word = captures.find((c) => c.name === "kind")?.node.text;
          let kind = word && (/module|protocol/.test(word) ? KIND.module : /^def/.test(word) ? KIND.function : KIND.class);
          if (!def) {
            def = found.parent;
            // the declaration around a declarator has its type and its modifiers
            while (def && !(kind = kindOf(def.type)) && (sure || !USES.test(def.type)) && def.parent?.parent) def = def.parent;
            if (!def || !kind || (NEEDS_BODY.test(def.type) && !def.childForFieldName("body"))) continue;
            for (let up = def.parent; up?.parent && AROUND.test(up.type) && up.startPosition.row === def.startPosition.row; up = up.parent) def = up;
          }
          kind ||= kindOf(def.type) ?? KIND.variable;
          if (kind === KIND.variable && ["value", "right", "rhs", "body"].some((f) => MAKES_FUNCTION.test(def.childForFieldName(f)?.type))) kind = KIND.function;
          // some grammars have the body beside what it belongs to
          const body = def.nextNamedSibling?.type === "function_body" ? def.nextNamedSibling : def;
          defs.set(name.startIndex, { name: name.text, kind, at: name.startIndex, to: name.endIndex, start: def.startIndex, end: body.endIndex });
        }
        if (wanted) {
          for (const { node } of names.captures(tree.rootNode)) {
            if (node.parent?.type === "variable_name") continue;
            if (!node.namedChildCount || node.type === "variable_name") ids.push({ name: node.text, at: node.startIndex, to: node.endIndex });
          }
          const cursor = tree.walk();
          let done = false;
          while (!done) {
            const type = cursor.nodeType;
            if (/comment|string|char_literal|heredoc/.test(type) && cursor.startIndex < cursor.endIndex) quiet.push([cursor.startIndex, cursor.endIndex]);
            if (cursor.gotoFirstChild() || cursor.gotoNextSibling()) continue;
            while (!(done = !cursor.gotoParent()) && !cursor.gotoNextSibling());
          }
          cursor.delete();
        }
      } finally {
        tree.delete();
      }
      return { defs: [...defs.values()].sort((a, b) => a.start - b.start || b.end - a.end), ids, quiet };
    },
  };
}
