; NotepadEX: scripts as TypeScript, which reads JavaScript too
((script_element
  (raw_text) @injection.content)
  (#set! injection.language "typescript"))


((style_element
  (start_tag) @_tag
  (raw_text) @injection.content)
  (#not-match? @_tag "lang=")
  (#set! injection.language "css"))

((style_element
  (start_tag) @_tag
  (raw_text) @injection.content)
  (#match? @_tag "lang=[\"']?(scss|sass|postcss)")
  (#set! injection.language "scss"))

((style_element
  (start_tag) @_tag
  (raw_text) @injection.content)
  (#match? @_tag "lang=[\"']?less")
  (#set! injection.language "less"))

((interpolation
  (raw_text) @injection.content)
  (#set! injection.language "typescript"))

((directive_attribute
  (quoted_attribute_value
    (attribute_value) @injection.content))
  (#set! injection.language "typescript"))
