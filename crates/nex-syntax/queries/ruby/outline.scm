; NotepadEX: in the format of zedex's outline queries
(class
  "class" @context
  name: (_) @name) @item

(singleton_class
  "class" @context
  "<<" @context
  value: (_) @name) @item

(module
  "module" @context
  name: (_) @name) @item

(method
  "def" @context
  name: (_) @name) @item

(singleton_method
  "def" @context
  object: (_) @context
  "." @context
  name: (_) @name) @item

(comment) @annotation
