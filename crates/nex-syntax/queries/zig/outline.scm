; NotepadEX: in the format of zedex's outline queries
(function_declaration
  "pub"? @context
  "fn" @context
  name: (_) @name) @item

(variable_declaration
  "pub"? @context
  ["const" "var"] @context
  (identifier) @name
  [(struct_declaration) (enum_declaration) (union_declaration)]) @item

(test_declaration
  "test" @context
  [(string) (identifier)] @name) @item

(comment) @annotation
