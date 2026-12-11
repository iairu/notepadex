; NotepadEX: in the format of zedex's outline queries
(function_declaration
  "local"? @context
  "function" @context
  name: (_) @name) @item

(assignment_statement
  (variable_list
    (_) @name)
  (expression_list
    (function_definition
      "function" @context))) @item

(comment) @annotation
