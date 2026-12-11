; NotepadEX: in the format of zedex's outline queries
(namespace_declaration
  "namespace" @context
  name: (_) @name) @item

(file_scoped_namespace_declaration
  "namespace" @context
  name: (_) @name) @item

(class_declaration
  (modifier)* @context
  "class" @context
  name: (_) @name) @item

(struct_declaration
  (modifier)* @context
  "struct" @context
  name: (_) @name) @item

(interface_declaration
  (modifier)* @context
  "interface" @context
  name: (_) @name) @item

(enum_declaration
  (modifier)* @context
  "enum" @context
  name: (_) @name) @item

(record_declaration
  (modifier)* @context
  "record" @context
  name: (_) @name) @item

(enum_member_declaration
  name: (_) @name) @item

(method_declaration
  (modifier)* @context
  returns: (_) @context
  name: (_) @name) @item

(constructor_declaration
  (modifier)* @context
  name: (_) @name) @item

(property_declaration
  (modifier)* @context
  type: (_) @context
  name: (_) @name) @item

(comment) @annotation
