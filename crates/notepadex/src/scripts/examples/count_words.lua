-- Prints the most frequent words of the document in the script console.
local counts, words = {}, {}
for word in editor:text():lower():gmatch("[%w\128-\255']+") do
  if not counts[word] then
    counts[word] = 0
    words[#words + 1] = word
  end
  counts[word] = counts[word] + 1
end
table.sort(words, function(a, b)
  if counts[a] ~= counts[b] then return counts[a] > counts[b] end
  return a < b
end)
print(editor:name() .. ": " .. #words .. " different words")
for i = 1, math.min(20, #words) do
  print(string.format("%6d  %s", counts[words[i]], words[i]))
end
