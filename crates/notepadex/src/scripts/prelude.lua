-- What scripts see of NotepadEX: `npp`, `editor`, and documents. Run once
-- when the interpreter starts; `host` is what engine.rs gives it, and the
-- table returned at the end is what engine.rs calls.
--
-- Positions count characters from 0 (before the first character), as
-- Scintilla's; lines and columns count from 1, as the status bar's.
local host = ...
local raw_call = host.call
local api = {}

-- A script that is to stop does so too when it catches its errors.
local function caught(ok, ...)
  if not ok and host.stopping() then error("the script was stopped", 0) end
  return ok, ...
end
for t, name in pairs({ [_G] = "pcall", [coroutine] = "resume" }) do
  local raw = t[name]
  t[name] = function(...) return caught(raw(...)) end
end
local raw_xpcall = xpcall
function xpcall(...) return caught(raw_xpcall(...)) end

-- Asks the app. Errors point at the line of the script that called the
-- function of `npp` or the document (`level` calls up from here). Those
-- functions say `return (ask(...))`: without the parentheses it is a tail
-- call, which leaves the stack, and the error would name another line.
local function ask(level, op, ...)
  local ok, value = raw_call(op, ...)
  if not ok then error(value, level + 1) end
  return value
end

local function want(kind, value, name, level)
  if type(value) ~= kind then
    error(name .. " must be a " .. kind .. ", not " .. type(value), level + 1)
  end
end

------------------------------------------------------------------ console

-- A value as the console shows it: strings in tables quoted, tables a few
-- levels deep.
local function inspect(value, depth, seen)
  depth = depth or 0
  if type(value) == "string" then
    return depth == 0 and value or string.format("%q", value):gsub("\\\n", "\\n")
  end
  if type(value) ~= "table" then return tostring(value) end
  local meta = getmetatable(value)
  if meta and meta.__tostring then return tostring(value) end
  seen = seen or {}
  if seen[value] then return "{...}" end
  if depth > 3 then return "{...}" end
  seen[value] = true
  local parts, count = {}, 0
  for _, v in ipairs(value) do
    count = count + 1
    if count > 200 then parts[#parts + 1] = "..." break end
    parts[#parts + 1] = (inspect(v, depth + 1, seen))
  end
  local keys = {}
  for k in pairs(value) do
    if not (math.type(k) == "integer" and k >= 1 and k <= #value) then keys[#keys + 1] = k end
  end
  table.sort(keys, function(a, b) return tostring(a) < tostring(b) end)
  for i, k in ipairs(keys) do
    if i > 200 then parts[#parts + 1] = "..." break end
    local name = type(k) == "string" and k:match("^[%a_][%w_]*$")
      or "[" .. inspect(k, depth + 1, seen) .. "]"
    parts[#parts + 1] = name .. " = " .. (inspect(value[k], depth + 1, seen))
  end
  seen[value] = nil
  return "{" .. table.concat(parts, ", ") .. "}"
end

local function joined(show, sep, ...)
  local out = table.pack(...)
  for i = 1, out.n do out[i] = (show(out[i])) end
  return table.concat(out, sep, 1, out.n)
end

function print(...) host.print(joined(tostring, "\t", ...), false) end

-- io.write goes to the console too; a part of a line waits for the rest.
local partial = ""
local function flush()
  if partial ~= "" then
    host.print(partial, false)
    partial = ""
  end
end
function io.write(...)
  partial = partial .. joined(tostring, "", ...)
  local whole, rest = partial:match("^(.*)\n([^\n]*)$")
  if whole then
    partial = rest
    host.print(whole, false)
  end
  return io.stdout
end

-- os.exit ends the script, not NotepadEX
function os.exit() error(host.exit, 0) end

api.show = function(...) host.print(joined(inspect, "\t", ...), false) end

---------------------------------------------------------------- documents

local Doc = {}
Doc.__index = Doc
Doc.__name = "document"
Doc.__eq = function(a, b) return a:id() == b:id() end
Doc.__tostring = function(d)
  local ok, name = raw_call("name", d._id)
  return "document(" .. (ok and name or "closed") .. ")"
end

local function doc(id)
  return id and setmetatable({ _id = id }, Doc) or nil
end

-- Functions that only pass their arguments on.
for _, name in ipairs({
  "text", "set_text", "length", "line_count", "path", "name", "language", "set_language",
  "eol", "set_eol", "encoding", "set_encoding", "is_dirty", "is_read_only", "set_read_only",
  "line", "set_line", "delete_line", "line_of", "column_of", "line_start", "line_end", "slice",
  "insert", "type", "append", "insert_at", "replace_range", "delete_range", "key", "cut", "copy",
  "caret", "goto_pos", "goto_line", "select", "select_all", "selected_text",
  "set_selections", "undo", "redo", "bookmarks", "set_bookmark", "clear_bookmarks",
}) do
  Doc[name] = function(self, ...) return (ask(2, name, self._id, ...)) end
end

function Doc:id() return (ask(2, "id", self._id)) end

-- start, end of the main selection
function Doc:selection()
  local s = ask(2, "selection", self._id)
  return s[1], s[2]
end

-- every selection, in the order of the document: { {start, end}, ... }
function Doc:selections() return (ask(2, "selections", self._id)) end

-- start, end of the word at a position (at the caret)
function Doc:word_at(pos)
  local w = ask(2, "word_at", self._id, pos)
  return w[1], w[2]
end

-- find(what, options): start, end, and what the groups matched; nil when
-- there is none. Options: regex, case, word, from, to.
function Doc:find(what, options)
  local m = ask(2, "find", self._id, what, options)
  if m then return m[1], m[2], table.unpack(m, 3) end
end

-- for start, stop, group1... in editor:matches(what, options) do
function Doc:matches(what, options)
  local all = ask(2, "find_all", self._id, what, options)
  local i = 0
  return function()
    i = i + 1
    local m = all[i]
    if m then return m[1], m[2], table.unpack(m, 3, #m) end
  end
end

-- replace(what, with, options): how many were replaced. `with` is a text
-- ($1 is the first group of a regex) or a function: it gets the match and
-- its groups and returns the new text, or nil to leave it.
function Doc:replace(what, with, options)
  if type(with) ~= "function" then
    return (ask(2, "replace", self._id, what, with, options))
  end
  local all = ask(2, "find_all", self._id, what, options, true)
  local edits = {}
  for _, m in ipairs(all) do
    local new = with(m[3], table.unpack(m, 4, #m))
    if new ~= nil and new ~= false then
      edits[#edits + 1] = { m[1], m[2], tostring(new) }
    end
  end
  if #edits > 0 then ask(2, "edit", self._id, edits) end
  return #edits
end

-- the lines first..last (every line) as a list of texts
function Doc:lines(first, last) return (ask(2, "lines", self._id, first, last)) end

function Doc:set_lines(first, last, lines)
  return (ask(2, "set_lines", self._id, first, last, lines))
end

-- The lines that are selected; every line when nothing is.
function Doc:line_range()
  local r = ask(2, "line_range", self._id)
  return r[1], r[2]
end

-- map_lines(f): f(text, number) for each selected line (every line when
-- nothing is selected). It returns the new text, false to delete the line,
-- or nil to leave it.
function Doc:map_lines(f)
  want("function", f, "the argument of map_lines", 2)
  local first, last = self:line_range()
  local old = self:lines(first, last)
  local new, changed = {}, false
  for i, text in ipairs(old) do
    local r = f(text, first + i - 1)
    if r == nil then r = text end
    if r ~= text then changed = true end
    if r then new[#new + 1] = tostring(r) end
  end
  if changed then ask(2, "set_lines", self._id, first, last, new) end
end

-- change_lines(f): f gets the list of the selected lines (every line when
-- nothing is selected) and returns the new list, or changes it in place.
function Doc:change_lines(f)
  want("function", f, "the argument of change_lines", 2)
  local first, last = self:line_range()
  local lines = self:lines(first, last)
  local new = f(lines) or lines
  ask(2, "set_lines", self._id, first, last, new)
end

-- map_selections(f): f(text) for each selection; it returns the new text,
-- or nil to leave it. Without a selection it gets the whole document.
function Doc:map_selections(f)
  want("function", f, "the argument of map_selections", 2)
  local edits = {}
  for _, s in ipairs(self:selections()) do
    if s[1] ~= s[2] then
      local new = f(self:slice(s[1], s[2]))
      if new ~= nil then edits[#edits + 1] = { s[1], s[2], tostring(new) } end
    end
  end
  local a, b = self:selection()
  if #edits == 0 and a == b then
    local new = f(self:text())
    if new ~= nil then ask(2, "set_text", self._id, tostring(new)) end
  elseif #edits > 0 then
    ask(2, "edit", self._id, edits, true)
  end
end

function Doc:activate() ask(2, "activate", self._id) end
function Doc:save() return (ask(2, "save", self._id)) end
function Doc:save_as(path) return (ask(2, "save_as", self._id, path)) end
-- Closes the document, asking about unsaved changes; false when the user
-- cancelled. close(true) drops the changes.
function Doc:close(discard) return (ask(2, "close", self._id, discard)) end

-- the document of the active tab, whichever that is at each call
editor = doc(0)

---------------------------------------------------------------------- npp

npp = { version = host.version, scripts_dir = host.scripts }

for _, name in ipairs({
  "command", "commands", "languages", "run", "status", "clipboard", "set_clipboard",
  "message", "confirm", "prompt", "choose", "save_all", "config_dir", "workspace_folders",
}) do
  npp[name] = function(...) return (ask(2, name, ...)) end
end

function npp.current() return doc(ask(2, "id", 0)) end
function npp.open(path) return doc(ask(2, "open", path)) end
function npp.new(text) return doc(ask(2, "new", text)) end
function npp.documents()
  local out = {}
  for i, id in ipairs(ask(2, "documents")) do out[i] = doc(id) end
  return out
end

function npp.sleep(ms)
  want("number", ms, "the time", 2)
  host.sleep(ms)
end

-- search(button, options): a button of the Find dialog. False when Find Next
-- or Replace finds nothing. In until_end it does not wrap around, and
-- finding nothing ends the loop, as in a macro.
local NOTHING_MORE = {}
local to_end = false

function npp.search(button, options)
  if to_end and type(options) == "table" and options.wrap then
    local copy = {}
    for k, v in pairs(options) do copy[k] = v end
    copy.wrap = nil
    options = copy
  end
  local found = ask(2, "search", button, options)
  if to_end and not found then error(NOTHING_MORE, 0) end
  return found
end

-- until_end(f): runs f until the caret is at the end of the document or a
-- run changes nothing, as Macro > Run a Macro Multiple Times does.
function npp.until_end(f)
  for _ = 1, 100000 do
    local before = ask(2, "progress", 0)
    local outer = to_end
    to_end = true
    local ok, e = pcall(f)
    to_end = outer
    if e == NOTHING_MORE then return end
    if not ok then error(e, 0) end
    local now = ask(2, "progress", 0)
    if now[3] or (now[1] == before[1] and now[2] == before[2]) then return end
  end
end

-- events and timers

local EVENTS = {
  open = true, new = true, close = true, activate = true, change = true, select = true,
  beforesave = true, save = true, char = true, shutdown = true,
}
local handlers, timers = {}, {}
-- the script that is running: what it registers replaces what its last
-- run did
local owner = "console"

function npp.on(event, f)
  if not EVENTS[event] then
    local names = {}
    for k in pairs(EVENTS) do names[#names + 1] = k end
    table.sort(names)
    error("there is no event \"" .. tostring(event) .. "\"; the events are "
      .. table.concat(names, ", "), 2)
  end
  want("function", f, "the handler", 2)
  local h = { event = event, f = f, owner = owner }
  handlers[#handlers + 1] = h
  return h
end

local function timer(ms, f, every)
  want("number", ms, "the time", 3)
  want("function", f, "the timer's function", 3)
  local t = { at = host.clock() + ms, every = every and math.max(ms, 10), f = f, owner = owner }
  timers[#timers + 1] = t
  return t
end

function npp.after(ms, f) return timer(ms, f, false) end
function npp.every(ms, f) return timer(ms, f, true) end

local function remove(list, keep)
  for i = #list, 1, -1 do
    if not keep(list[i]) then table.remove(list, i) end
  end
end

-- off(h): what npp.on, npp.after or npp.every returned
function npp.off(h)
  if type(h) ~= "table" then error("off needs what npp.on, npp.after or npp.every returned", 2) end
  h.dead = true
  local function other(x) return x ~= h end
  remove(handlers, other)
  remove(timers, other)
end

-- Runs a handler; one that fails is taken away, not to fail at every key.
local function guarded(h, what, ...)
  local before = owner
  owner = h.owner
  local ok, e = raw_xpcall(h.f, host.error_text, ...)
  owner = before
  flush()
  if not ok and not e:find(host.exit, 1, true) then
    npp.off(h)
    host.print(e, true)
    host.print("The " .. what .. " of " .. h.owner .. " was removed because of the error above.", true)
  end
end

-- what an event passes on: the document is the first argument
local DOCUMENT = {
  open = true, new = true, activate = true, change = true, select = true,
  beforesave = true, save = true, char = true,
}

function api.dispatch(event, first, ...)
  if DOCUMENT[event] then first = doc(first) end
  for _, h in ipairs({ table.unpack(handlers) }) do
    if h.event == event and not h.dead then
      -- closed since, perhaps by the script that caused the event
      if DOCUMENT[event] and not raw_call("name", first._id) then return end
      guarded(h, '"' .. event .. '" handler', first, ...)
    end
  end
end

function api.events()
  local names, seen = {}, {}
  for _, h in ipairs(handlers) do
    if not seen[h.event] then
      seen[h.event] = true
      names[#names + 1] = h.event
    end
  end
  return names, #timers
end

function api.next_timer()
  local now, at = host.clock(), nil
  for _, t in ipairs(timers) do
    if not at or t.at < at then at = t.at end
  end
  return at and math.max(at - now, 0)
end

function api.run_timers()
  local now = host.clock()
  for _, t in ipairs({ table.unpack(timers) }) do
    if t.at <= now and not t.dead then
      if t.every then t.at = now + t.every else npp.off(t) end
      guarded(t, "timer")
    end
  end
end

function api.reset()
  handlers, timers = {}, {}
end

---------------------------------------------------------------- scripts

local builtin = {}
for name in pairs(package.loaded) do builtin[name] = true end
local base_path = host.scripts .. host.sep .. "?.lua;"
  .. host.scripts .. host.sep .. "lib" .. host.sep .. "?.lua;" .. package.path

function api.begin_script(name, dir)
  owner = name
  flush()
  local function other(h) return h.owner ~= name end
  remove(handlers, other)
  remove(timers, other)
  package.path = (dir and dir .. host.sep .. "?.lua;" or "") .. base_path
  -- modules are read again: they may have been edited since the last run
  for module in pairs(package.loaded) do
    if not builtin[module] then package.loaded[module] = nil end
  end
end

return api
