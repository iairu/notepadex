; From nvim-treesitter (Apache-2.0): its queries for HCL and Terraform
[
  "!" "*" "/" "%" "+" "-" ">" ">=" "<" "<=" "==" "!=" "&&" "||"
] @operator

[
  "{" "}" "[" "]" "(" ")"
] @punctuation.bracket

[
  "." ".*" "," "[*]" "=>"
] @punctuation.delimiter

[
  (ellipsis)
  "?"
] @punctuation.special

[
  "for" "endfor" "in" "if" "else" "endif"
] @keyword

[
  (quoted_template_start)
  (quoted_template_end)
  (template_literal)
] @string

(heredoc_identifier) @label

(heredoc_start) @punctuation.delimiter

[
  (template_interpolation_start)
  (template_interpolation_end)
  (template_directive_start)
  (template_directive_end)
  (strip_marker)
] @punctuation.special

(numeric_lit) @number

(bool_lit) @boolean

(null_lit) @constant.builtin

(comment) @comment

(identifier) @variable

(body
  (block
    (identifier) @keyword))

(body
  (block
    (body
      (block
        (identifier) @type))))

(function_call
  (identifier) @function)

(attribute
  (identifier) @property)

(object_elem
  key: (expression
    (variable_expr
      (identifier) @property)))

(expression
  (variable_expr
    (identifier) @variable.special)
  (get_attr
    (identifier) @property))

((identifier) @type.builtin
  (#any-of? @type.builtin
    "bool" "string" "number" "object" "tuple" "list" "map" "set" "any"))
