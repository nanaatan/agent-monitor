-- Real Neovim: nvim --headless -u NONE -l tests/editor/test.lua ROWS_FILE STORE BIN
package.path = "editor/nvim/lua/?.lua;" .. package.path
local M = require("agentmon")
local file, store, bin = arg[1], arg[2], arg[3]
local s = assert(io.open(file)):read("*a")
local _, lines = s:gsub("\n", "")

-- a chunk split at every byte offset gives the same rows as the whole text
for off = 0, #s do
  local st = { tail = "", rows = {} }
  M.feed(st, s:sub(1, off)); M.feed(st, s:sub(off + 1))
  assert(#st.rows == lines and st.tail == "", "split at " .. off)
end
-- a corrupt tail and an unknown key do not break the rows around them
local st = { tail = "", rows = {} }
M.feed(st, '{"t":"x","new":1}\n{"t":"hello","v":1,"seq":7}\n{"t":"tas')
assert(#st.rows == 2 and st.tail == '{"t":"tas')

M.bin, M.store = bin, store
local got
M.refresh(function(rows) got = rows end)
assert(vim.wait(10000, function() return got ~= nil end), "refresh timed out")
assert(got[1].t == "hello" and M.seq == got[1].seq)
local seq0, code = M.seq, nil
M.write({ "1", "log", "from nvim" }, function(c) code = c end)
assert(vim.wait(10000, function() return code ~= nil end) and code == 0, "write failed")
code = nil
M.write({ "1", "log", "stale" }, function(c) code = c end) -- still the old seq
assert(vim.wait(10000, function() return code ~= nil end) and code ~= 0, "a stale write was accepted")
print(("nvim ok: %d bytes split at every offset, %d rows, seq %s"):format(#s, #got, seq0))
