; NotepadEX: in the format of zedex's outline queries
(class_declaration
  declaration_kind: _ @context
  name: (_) @name) @item

(protocol_declaration
  "protocol" @context
  name: (_) @name) @item

(function_declaration
  "func" @context
  name: (_) @name) @item

(init_declaration
  "init" @name) @item

(comment) @annotation
