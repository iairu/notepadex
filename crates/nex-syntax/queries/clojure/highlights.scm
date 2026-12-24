; NotepadEX: for tree-sitter-clojure-orchard
(num_lit) @number

[
  (str_lit)
  (char_lit)
] @string

(regex_lit) @string.regex

[
  (bool_lit)
  (nil_lit)
] @constant.builtin

(kwd_lit) @constant

[
  (comment)
  (dis_expr)
] @comment

(meta_lit) @attribute

((sym_lit) @type
  (#match? @type "^[A-Z]"))

; what a list calls
(list_lit
  .
  (sym_lit) @function)

(anon_fn_lit
  .
  (sym_lit) @function)

(list_lit
  .
  (sym_lit) @keyword
  (#any-of? @keyword
    "ns" "in-ns" "require" "import" "use" "def" "defn" "defn-" "defmacro" "defonce" "defmulti"
    "defmethod" "defprotocol" "defrecord" "deftype" "defstruct" "definterface" "declare" "fn"
    "let" "letfn" "loop" "recur" "if" "if-not" "if-let" "if-some" "when" "when-not" "when-let"
    "when-some" "when-first" "cond" "condp" "cond->" "cond->>" "case" "do" "doseq" "dotimes"
    "doto" "for" "while" "try" "catch" "finally" "throw" "quote" "var" "new" "binding"
    "with-open" "reify" "extend-type" "extend-protocol" "proxy" "->" "->>" "as->" "some->"
    "some->>" "and" "or" "deftest" "testing" "is"))

; the name a (def...) form gives
((list_lit
  .
  (sym_lit) @_def
  .
  (sym_lit) @function)
  (#match? @_def "^(def|ns$)"))

[
  "'" "`" "~" "@" "~@"
] @operator

[
  "(" ")" "[" "]" "{" "}"
] @punctuation.bracket
