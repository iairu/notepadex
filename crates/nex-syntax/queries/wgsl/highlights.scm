; From nvim-treesitter (Apache-2.0): its queries for WGSL and Bevy's

(identifier) @variable

(int_literal) @number

(float_literal) @number.float

(bool_literal) @boolean

(type_declaration) @type

(function_declaration
  (identifier) @function)

(parameter
  (variable_identifier_declaration
    (identifier) @variable.parameter))

(struct_declaration
  (identifier) @type)

(struct_declaration
  (struct_member
    (variable_identifier_declaration
      (identifier) @property)))

(type_constructor_or_function_call_expression
  (type_declaration) @function.call)

[
  "bitcast"
  "discard"
  "enable"
  "fallthrough"
  "let"
  "var"
  "override"
  (texel_format)
] @keyword

[
  "struct"
  "type"
] @keyword.type

[
  "private"
  "storage"
  "uniform"
  "workgroup"
] @keyword.modifier

[
  "read"
  "read_write"
  "write"
] @keyword.modifier

"fn" @keyword.function

"return" @keyword.return

[
  ","
  "."
  ":"
  ";"
  "->"
] @punctuation.delimiter

[
  "("
  ")"
  "["
  "]"
  "{"
  "}"
] @punctuation.bracket

[
  "loop"
  "for"
  "while"
  "break"
  "continue"
  "continuing"
] @keyword.repeat

[
  "if"
  "else"
  "switch"
  "case"
  "default"
] @keyword.conditional

[
  "&"
  "&&"
  "/"
  "!"
  "="
  "=="
  "!="
  ">"
  ">="
  ">>"
  "<"
  "<="
  "<<"
  "%"
  "-"
  "+"
  "|"
  "||"
  "*"
  "~"
  "^"
  "@"
  "++"
  "--"
] @operator

(attribute
  (identifier) @attribute)

[
  (line_comment)
  (block_comment)
] @comment


[
  "virtual"
  "override"
] @keyword.modifier

[
  "#import"
  "#define_import_path"
  "as"
] @keyword.import

"::" @punctuation.delimiter

(function_declaration
  (import_path
    (identifier) @function .))

(import_path
  (identifier) @namespace
  (identifier))

(struct_declaration
  (preproc_ifdef
    (struct_member
      (variable_identifier_declaration
        (identifier) @property))))

(struct_declaration
  (preproc_ifdef
    (preproc_else
      (struct_member
        (variable_identifier_declaration
          (identifier) @property)))))

(preproc_ifdef
  name: (identifier) @constant.macro)

[
  "#ifdef"
  "#ifndef"
  "#endif"
  "#else"
] @keyword.directive
