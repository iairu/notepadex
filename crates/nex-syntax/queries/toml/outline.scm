; NotepadEX: in the format of zedex's outline queries
(table
  .
  "[" @context
  .
  (_) @name
  .
  "]" @context) @item

(table_array_element
  .
  "[[" @context
  .
  (_) @name
  .
  "]]" @context) @item

(pair
  .
  (_) @name) @item

(comment) @annotation
