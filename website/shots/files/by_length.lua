-- Sorts the selected lines (every line when nothing is selected) by their
-- length, the shortest first. Lines of the same length are sorted by text.
editor:change_lines(function(lines)
  table.sort(lines, function(a, b)
    local la, lb = utf8.len(a) or #a, utf8.len(b) or #b
    if la ~= lb then return la < lb end
    return a < b
  end)
  print("Sorted " .. #lines .. " lines")
end)
