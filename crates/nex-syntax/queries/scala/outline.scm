; NotepadEX: in the format of zedex's outline queries
(package_clause
  "package" @context
  name: (_) @name) @item

(class_definition
  "class" @context
  name: (_) @name) @item

(object_definition
  "object" @context
  name: (_) @name) @item

(trait_definition
  "trait" @context
  name: (_) @name) @item

(enum_definition
  "enum" @context
  name: (_) @name) @item

(function_definition
  "def" @context
  name: (_) @name) @item

(function_declaration
  "def" @context
  name: (_) @name) @item

(comment) @annotation
