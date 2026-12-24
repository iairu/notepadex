; NotepadEX: for amaanq/tree-sitter-groovy
(identifier) @variable

((identifier) @constant
  (#match? @constant "^_*[A-Z][A-Z0-9_]+$"))

(type_identifier) @type

[
  (boolean_type)
  (integral_type)
  (floating_point_type)
  (void_type)
] @type.builtin

(class_declaration name: (identifier) @type)
(interface_declaration name: (identifier) @type)
(enum_declaration name: (identifier) @type)

(method_declaration name: (identifier) @function)
(constructor_declaration name: (identifier) @function)
(function_definition name: (identifier) @function)
(method_invocation name: (identifier) @function)
(juxt_function_call name: (identifier) @function)

(formal_parameter name: (identifier) @variable.parameter)

(map_item key: (identifier) @property)

(field_access field: (identifier) @property)

(marker_annotation) @attribute

(annotation
  "@" @attribute
  name: (_) @attribute)

[
  "abstract" "as" "assert" "break" "case" "catch" "class" "continue" "def" "default" "do" "else"
  "enum" "extends" "final" "finally" "for" "if" "implements" "import" "in" "instanceof"
  "interface" "native" "new" "package" "private" "protected" "public" "return" "static"
  "strictfp" "switch" "synchronized" "throw" "throws" "transient" "try" "volatile" "while"
  "yield" "@interface"
] @keyword

[
  (true)
  (false)
  (null_literal)
] @constant.builtin

[
  (this)
  (super)
] @variable.special

[
  (binary_integer_literal)
  (decimal_integer_literal)
  (hex_integer_literal)
  (octal_integer_literal)
  (decimal_floating_point_literal)
  (hex_floating_point_literal)
] @number

[
  (string_literal)
  (character_literal)
] @string

(escape_sequence) @string.escape

(string_interpolation) @variable

[
  (line_comment)
  (block_comment)
  (shebang)
] @comment

((block_comment) @comment.doc
  (#match? @comment.doc "^/\\*\\*[^*]"))

[
  "!" "!=" "%" "&" "&&" "*" "**" "+" "++" "+=" "-" "--" "-=" "->" ".." "/" "<=" "=" "==" ">="
  "?" "|" "||" "~"
] @operator

[
  "(" ")" "[" "]" "{" "}"
] @punctuation.bracket

[
  "," "." ":" "::" ";"
] @punctuation.delimiter
