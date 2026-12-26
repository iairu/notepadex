// The languages that the code server (code.mjs) reads with a Tree-sitter
// parser: its WebAssembly, and what has a name in the language beyond what
// its grammar calls `name`.
//
// In a query, `@name` is a name and `@def` what it names; without a `@def`
// it is the name's nearest parent whose type says what it is.

import c from "@repomix/tree-sitter-wasms/out/tree-sitter-c.wasm";
import cpp from "@repomix/tree-sitter-wasms/out/tree-sitter-cpp.wasm";
import csharp from "@repomix/tree-sitter-wasms/out/tree-sitter-c_sharp.wasm";
import dart from "@repomix/tree-sitter-wasms/out/tree-sitter-dart.wasm";
import elixir from "@repomix/tree-sitter-wasms/out/tree-sitter-elixir.wasm";
import go from "@repomix/tree-sitter-wasms/out/tree-sitter-go.wasm";
import java from "@repomix/tree-sitter-wasms/out/tree-sitter-java.wasm";
import kotlin from "@repomix/tree-sitter-wasms/out/tree-sitter-kotlin.wasm";
import lua from "@repomix/tree-sitter-wasms/out/tree-sitter-lua.wasm";
import php from "@repomix/tree-sitter-wasms/out/tree-sitter-php.wasm";
import ruby from "@repomix/tree-sitter-wasms/out/tree-sitter-ruby.wasm";
import rust from "@repomix/tree-sitter-wasms/out/tree-sitter-rust.wasm";
import solidity from "@repomix/tree-sitter-wasms/out/tree-sitter-solidity.wasm";
import swift from "@repomix/tree-sitter-wasms/out/tree-sitter-swift.wasm";
import r from "@davisvaughan/tree-sitter-r/tree-sitter-r.wasm";
import terraform from "@tree-sitter-grammars/tree-sitter-hcl/tree-sitter-terraform.wasm";
import zig from "@tree-sitter-grammars/tree-sitter-zig/tree-sitter-zig.wasm";
import bicep from "tree-sitter-bicep/tree-sitter-bicep.wasm";
import groovy from "tree-sitter-groovy/tree-sitter-groovy.wasm";
import haskell from "tree-sitter-haskell/tree-sitter-haskell.wasm";
import odin from "tree-sitter-odin/tree-sitter-odin.wasm";
import powershell from "tree-sitter-powershell/tree-sitter-powershell.wasm";
import scala from "tree-sitter-scala/tree-sitter-scala.wasm";
import starlark from "tree-sitter-starlark/tree-sitter-starlark.wasm";

const C = [
  "(function_declarator declarator: [(identifier) (field_identifier)] @name)",
  "(init_declarator declarator: (identifier) @name)",
  "(init_declarator declarator: (pointer_declarator declarator: (identifier) @name))",
  "(declaration declarator: (identifier) @name)",
  "(declaration declarator: (pointer_declarator declarator: (identifier) @name))",
  "(parameter_declaration declarator: (identifier) @name)",
  "(parameter_declaration declarator: (pointer_declarator declarator: (identifier) @name))",
  "(field_declaration declarator: (field_identifier) @name)",
  "(field_declaration declarator: (pointer_declarator declarator: (field_identifier) @name))",
  "(array_declarator declarator: [(identifier) (field_identifier)] @name)",
  "(type_definition declarator: (type_identifier) @name)",
];
const CPP = [
  ...C,
  "(function_declarator declarator: (qualified_identifier name: (identifier) @name))",
  "(function_declarator declarator: (qualified_identifier name: (qualified_identifier name: (identifier) @name)))",
  "(function_declarator declarator: (destructor_name) @name)",
  "(reference_declarator (identifier) @name)",
  "(for_range_loop declarator: (identifier) @name)",
];

/**
 * By LSP language id. `group`: of the files whose names it shares; `word`:
 * what a name looks like, if it is unusual. What a parser cannot read is
 * not shown as a mistake: the languages are ahead of these grammars.
 */
export const GRAMMARS = {
  c: { wasm: c, group: "c", queries: C },
  cpp: { wasm: cpp, group: "c", queries: CPP },
  csharp: { wasm: csharp, group: "csharp", queries: ["(foreach_statement left: (identifier) @name)"] },
  java: { wasm: java, group: "java", queries: [] },
  go: {
    wasm: go, group: "go",
    queries: [
      "(short_var_declaration left: (expression_list (identifier) @name))",
      "(range_clause left: (expression_list (identifier) @name))",
    ],
  },
  rust: {
    wasm: rust, group: "rust",
    queries: [
      "(let_declaration pattern: (identifier) @name)", "(let_declaration pattern: (_ (identifier) @name))",
      "(parameter pattern: (identifier) @name)", "(for_expression pattern: (identifier) @name)",
      "(closure_parameters (identifier) @name)",
    ],
  },
  kotlin: {
    wasm: kotlin, group: "kotlin",
    queries: [
      "(property_declaration (variable_declaration (identifier) @name))", "(for_statement (variable_declaration (identifier) @name))",
      "(class_parameter (identifier) @name)", "(parameter (identifier) @name)", "(enum_entry (identifier) @name)",
    ],
  },
  scala: { wasm: scala, group: "scala", queries: ["(val_definition pattern: (identifier) @name)", "(var_definition pattern: (identifier) @name)"] },
  swift: { wasm: swift, group: "swift", queries: ["(property_declaration name: (pattern bound_identifier: (simple_identifier) @name))"] },
  php: {
    wasm: php, group: "php",
    queries: ["(assignment_expression left: (variable_name) @name)", "(const_element (name) @name)", "(foreach_statement (variable_name) @name)"],
  },
  ruby: {
    wasm: ruby, group: "ruby",
    queries: [
      "(assignment left: [(identifier) (constant) (instance_variable) (global_variable)] @name)",
      "(method_parameters (identifier) @name)", "(block_parameters (identifier) @name)",
    ],
  },
  lua: { wasm: lua, group: "lua", queries: ["(parameters name: (identifier) @name)"] },
  dart: { wasm: dart, group: "dart", queries: ["(initialized_identifier (identifier) @name)", "(mixin_declaration (identifier) @name)"] },
  elixir: {
    wasm: elixir, group: "elixir",
    queries: [
      '(call target: (identifier) @kind (arguments (alias) @name) (#any-of? @kind "defmodule" "defprotocol")) @def',
      '(call target: (identifier) @kind (arguments (call target: (identifier) @name)) (#match? @kind "^def(p|macrop?|guardp?|delegate)?$")) @def',
      '(call target: (identifier) @kind (arguments (identifier) @name) (#match? @kind "^def(p|macrop?)?$")) @def',
      '(call target: (identifier) @kind (arguments (binary_operator left: (call target: (identifier) @name))) (#match? @kind "^def(p|macrop?|guardp?)?$")) @def',
      '(binary_operator left: (identifier) @name operator: "=")',
    ],
  },
  solidity: { wasm: solidity, group: "solidity", queries: [] },
  r: {
    wasm: r, group: "r",
    queries: ['(binary_operator lhs: (identifier) @name operator: ["<-" "=" "<<-"]) @def'],
  },
  terraform: {
    wasm: terraform, group: "terraform",
    queries: [
      '(block (identifier) @kind . (string_lit (template_literal) @name) . (block_start) (#any-of? @kind "variable" "output" "module" "provider")) @def',
      '(block (identifier) @kind . (string_lit) . (string_lit (template_literal) @name) (#any-of? @kind "resource" "data")) @def',
      '(block (identifier) @kind (body (attribute (identifier) @name) @def) (#eq? @kind "locals"))',
    ],
  },
  zig: { wasm: zig, group: "zig", queries: ["(variable_declaration (identifier) @name)"] },
  bicep: {
    wasm: bicep, group: "bicep",
    queries: ["(parameter_declaration", "(resource_declaration", "(variable_declaration", "(module_declaration", "(output_declaration", "(type_declaration"]
      .map((q) => `${q} . (identifier) @name)`),
  },
  groovy: { wasm: groovy, group: "groovy", queries: [] },
  haskell: { wasm: haskell, group: "haskell", queries: [] },
  odin: {
    wasm: odin, group: "odin",
    queries: ["procedure", "struct", "enum", "union", "const", "variable"].map((t) => `(${t}_declaration . (identifier) @name)`)
      .concat("(parameter . (identifier) @name)", "(field . (identifier) @name)", '(assignment_statement . (identifier) @name ":=")'),
  },
  powershell: {
    wasm: powershell, group: "powershell", ignoreCase: true, word: "[\\p{L}_][\\p{L}\\p{N}_-]*",
    queries: [
      "(function_statement (function_name) @name)", "(class_statement . (simple_name) @name)", "(enum_statement . (simple_name) @name)",
      "(class_method_definition (simple_name) @name)", "(class_property_definition (variable) @name)", "(enum_member (simple_name) @name)", "(script_parameter (variable) @name)",
    ],
  },
  starlark: {
    wasm: starlark, group: "starlark",
    queries: ["(assignment left: (identifier) @name)", "(parameters (identifier) @name)"],
  },
};
