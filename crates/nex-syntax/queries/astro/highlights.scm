; NotepadEX: after the queries of tree-sitter-astro-next (MIT)
(tag_name) @tag

(erroneous_end_tag_name) @tag

(doctype) @tag.doctype

(attribute_name) @attribute

[
  (attribute_value)
  (quoted_attribute_value)
  (attribute_backtick_string)
] @string

(comment) @comment

"=" @operator

"---" @punctuation.special

[
  "{" "}" "<" ">" "</" "/>"
] @punctuation.bracket
