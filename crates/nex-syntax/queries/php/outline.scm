; NotepadEX: in the format of zedex's outline queries
(namespace_definition
  "namespace" @context
  name: (_) @name) @item

(class_declaration
  "class" @context
  name: (_) @name) @item

(interface_declaration
  "interface" @context
  name: (_) @name) @item

(trait_declaration
  "trait" @context
  name: (_) @name) @item

(enum_declaration
  "enum" @context
  name: (_) @name) @item

(function_definition
  "function" @context
  name: (_) @name) @item

(method_declaration
  "function" @context
  name: (_) @name) @item

(const_element
  (name) @name) @item

(property_element
  (variable_name) @name) @item

(comment) @annotation
