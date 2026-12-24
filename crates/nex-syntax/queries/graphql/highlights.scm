; After nvim-treesitter's (Apache-2.0)
(named_type
  (name) @type)

[
  (scalar_type_definition (name) @type)
  (object_type_definition (name) @type)
  (interface_type_definition (name) @type)
  (union_type_definition (name) @type)
  (enum_type_definition (name) @type)
  (input_object_type_definition (name) @type)
  (scalar_type_extension (name) @type)
  (object_type_extension (name) @type)
  (interface_type_extension (name) @type)
  (union_type_extension (name) @type)
  (enum_type_extension (name) @type)
  (input_object_type_extension (name) @type)
]

(directive_definition
  "@" @attribute
  (name) @attribute)

(directive
  "@" @attribute
  (name) @attribute)

(field
  (name) @property)

(field
  (alias
    (name) @property))

(field_definition
  (name) @property)

(object_field
  (name) @property)

(enum_value
  (name) @constant)

(operation_definition
  (name) @function)

(fragment_name
  (name) @function)

(input_value_definition
  (name) @variable.parameter)

(argument
  (name) @variable.parameter)

(variable) @variable.special

(string_value) @string

[
  (int_value)
  (float_value)
] @number

(boolean_value) @boolean

(null_value) @constant.builtin

(description
  (string_value) @comment.doc)

(comment) @comment

[
  (executable_directive_location)
  (type_system_directive_location)
] @type.builtin

[
  "query" "mutation" "subscription" "fragment" "scalar" "type" "interface" "union" "enum"
  "input" "extend" "directive" "schema" "on" "repeatable" "implements"
] @keyword

[
  "(" ")" "[" "]" "{" "}"
] @punctuation.bracket

[
  "=" "|" "&" "!" "..."
] @operator

":" @punctuation.delimiter
