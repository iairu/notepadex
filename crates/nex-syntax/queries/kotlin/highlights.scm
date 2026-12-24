; NotepadEX: for tree-sitter-grammars/tree-sitter-kotlin
(identifier) @variable

((identifier) @constant
  (#match? @constant "^_*[A-Z][A-Z0-9_]+$"))

(user_type
  (identifier) @type)

((identifier) @type.builtin
  (#any-of? @type.builtin
    "Any" "Unit" "Nothing" "Byte" "Short" "Int" "Long" "UByte" "UShort" "UInt" "ULong" "Float"
    "Double" "Boolean" "Char" "String" "Array" "Map" "Set" "List" "MutableMap" "MutableSet"
    "MutableList"))

(package_header
  (qualified_identifier) @namespace)

(import
  (qualified_identifier) @namespace)

(class_declaration
  name: (identifier) @type)

(object_declaration
  name: (identifier) @type)

(type_alias
  type: (identifier) @type)

(enum_entry
  (identifier) @constant)

(function_declaration
  name: (identifier) @function)

(call_expression
  .
  (identifier) @function.call)

(call_expression
  .
  (navigation_expression
    (identifier) @function.call .))

(parameter
  (identifier) @variable.parameter)

(class_parameter
  (identifier) @property)

(value_argument
  (identifier) @variable.parameter
  "=")

(annotation) @attribute

(file_annotation) @attribute

(label) @label

[
  "abstract" "actual" "annotation" "as" "as?" "by" "catch" "class" "companion" "const"
  "constructor" "crossinline" "data" "do" "else" "enum" "expect" "external" "final" "finally"
  "for" "fun" "get" "if" "import" "in" "infix" "init" "inline" "inner" "interface" "internal"
  "is" "lateinit" "noinline" "object" "open" "operator" "out" "override" "package" "private"
  "protected" "public" "return" "sealed" "set" "suspend" "tailrec" "throw" "try" "typealias"
  "val" "value" "var" "vararg" "when" "where" "while" "!in" "!is"
] @keyword

[
  "this"
  "super"
] @variable.special

((identifier) @keyword
  (#any-of? @keyword "break" "continue"))

((identifier) @constant.builtin
  (#any-of? @constant.builtin "true" "false" "null"))

(number_literal) @number

(float_literal) @number

(character_literal) @string

[
  (string_literal)
  (multiline_string_literal)
] @string

(escape_sequence) @string.escape

(interpolation
  [
    "${"
    "$"
    "}"
  ] @punctuation.special)

[
  (line_comment)
  (block_comment)
  (shebang)
] @comment

((block_comment) @comment.doc
  (#match? @comment.doc "^/\\*\\*[^*]"))

[
  "!" "!=" "!==" "=" "==" "===" ">" ">=" "<" "<=" "||" "&&" "+" "++" "+=" "-" "--" "-=" "*"
  "*=" "/" "/=" "%" "%=" "?:" "!!" ".." "..<" "->"
] @operator

[
  "(" ")" "[" "]" "{" "}"
] @punctuation.bracket

[
  "." "," ";" ":" "::" "?."
] @punctuation.delimiter
