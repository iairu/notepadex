; NotepadEX: for tree-sitter-grammars/tree-sitter-svelte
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
  "<" ">" "</" "/>"
] @punctuation.bracket

[
  "{" "}"
] @punctuation.bracket

[
  "#" ":" "/" "@"
] @keyword

[
  "as" "await" "catch" "const" "debug" "each" "else" "html" "if" "key" "render" "snippet" "then"
] @keyword

(snippet_name) @function
