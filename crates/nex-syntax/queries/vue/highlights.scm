; NotepadEX: for the grammar of tree-sitter-grammars/tree-sitter-vue
(tag_name) @tag

(erroneous_end_tag_name) @tag

(doctype) @tag.doctype

(attribute_name) @attribute

[
  (attribute_value)
  (quoted_attribute_value)
] @string

(comment) @comment

(entity) @string.special

"=" @operator

[
  "<" ">" "</" "/>" "[" "]"
] @punctuation.bracket

[
  "{{" "}}"
] @punctuation.special

[
  (directive_name)
  "@"
  ":"
  "#"
] @keyword

(directive_value) @attribute

(directive_modifier) @function
