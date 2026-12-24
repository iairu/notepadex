; NotepadEX: in the format of zedex's outline queries
(block
  (identifier) @context
  .
  (string_lit) @name
  .
  (string_lit)? @name) @item

(block
  (identifier) @name
  .
  (block_start)) @item

(comment) @annotation
