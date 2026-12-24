; NotepadEX: zedex's queries for CSS, and what the language adds
[
  (comment)
  (js_comment)
] @comment

[
  (tag_name)
  (nesting_selector)
  (universal_selector)
] @tag

[
  "~" ">" "+" "-" "|" "*" "/" "=" "==" "!=" "<" "<=" ">=" "^=" "|=" "~=" "$=" "*="
] @operator

[
  "and" "or" "not" "only"
] @keyword.operator

(id_name) @selector.id

(class_name) @selector.class

(namespace_name) @namespace

(attribute_name) @attribute

(pseudo_element_selector
  "::"
  (tag_name) @selector.pseudo)

(pseudo_class_selector
  ":"
  (class_name) @selector.pseudo)

[
  (feature_name)
  (property_name)
] @property

[
  (plain_value)
  (keyframes_name)
  (keyword_query)
] @constant.builtin

(identifier) @variable

(function_name) @function

(variable) @variable.special

(mixin_statement
  (identifier) @function)

(string_value) @string

(color_value) @string.special

[
  (integer_value)
  (float_value)
] @number

(unit) @type.unit

[
  "@media" "@import" "@charset" "@namespace" "@supports" "@keyframes"
  (at_keyword)
  (to)
  (from)
  (important)
] @keyword

[
  "," ":" "." "::" ";" "#"
] @punctuation.delimiter

[
  "{" ")" "(" "}" "[" "]"
] @punctuation.bracket

[
  "@at-root" "@debug" "@each" "@else" "@error" "@extend" "@for" "@forward" "@function" "@if"
  "@include" "@mixin" "@return" "@use" "@warn" "@while"
] @keyword

(each_statement
  "in" @keyword)

(for_statement
  "through" @keyword)

(function_statement
  name: (identifier) @function)

(include_statement
  (identifier) @function)

(parameter) @variable.special

"#{" @punctuation.special
