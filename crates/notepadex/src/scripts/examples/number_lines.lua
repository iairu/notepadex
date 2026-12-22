-- Numbers the selected lines: "1. ", "2. "... from the number you give.
local from = npp.prompt("Number the lines from:", "1", "Number Lines")
if not from then return end
local n = math.tointeger(tonumber(from)) or error("not a whole number: " .. from)
editor:map_lines(function(text)
  local numbered = string.format("%d. %s", n, text)
  n = n + 1
  return numbered
end)
