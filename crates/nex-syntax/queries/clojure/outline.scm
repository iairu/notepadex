; NotepadEX: in the format of zedex's outline queries
((list_lit
  .
  (sym_lit) @context
  .
  (sym_lit) @name) @item
  (#match? @context "^(def|ns$)"))

(comment) @annotation
