; NotepadEX: in the format of zedex's outline queries
(class_declaration
  ["class" "interface"] @context
  name: (identifier) @name) @item

(object_declaration
  "object" @context
  name: (identifier) @name) @item

(companion_object
  "companion" @context
  "object" @name) @item

(function_declaration
  "fun" @context
  name: (identifier) @name) @item

[
  (line_comment)
  (block_comment)
] @annotation
