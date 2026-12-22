-- Keeps a line such as "Last modified: 2026-12-22 14:05" in the first ten
-- lines of a file up to date: run it once, and it works at every save.
-- `require "examples.last_modified"` in startup.lua turns it on at every start.
npp.on("beforesave", function(doc)
  if not doc:is_dirty() then return end
  local last = math.min(10, doc:line_count())
  for n, text in ipairs(doc:lines(1, last)) do
    local head = text:match("^(.-[Ll]ast modified:%s*)")
    if head then
      doc:set_line(n, head .. os.date("%Y-%m-%d %H:%M"))
      return
    end
  end
end)
print("Last modified lines are updated at every save.")
