-- Thin Neovim client of `agent-monitor rows`: no task logic, no state besides the last rows and their seq.
local M = { bin = "agent-monitor", store = nil, rows = {}, seq = nil }

-- Add a stdout chunk to the state; every complete line becomes one row, a partial line waits for its newline.
function M.feed(st, chunk)
  local data, pos = st.tail .. chunk, 1
  while true do
    local nl = data:find("\n", pos, true)
    if not nl then break end
    local ok, row = pcall(vim.json.decode, data:sub(pos, nl - 1))
    if ok and type(row) == "table" then st.rows[#st.rows + 1] = row end -- an unreadable line is skipped, unknown keys stay unused
    pos = nl + 1
  end
  st.tail = data:sub(pos)
end

local function env() return { AGENT_MONITOR_STORE = M.store or vim.uv.cwd() } end

-- Run the list command again; `done(rows)` gets every row, the hello row sets M.seq.
function M.refresh(done)
  local st = { tail = "", rows = {} }
  vim.system({ M.bin, "rows" }, { env = env(), stdout = function(_, d) if d then M.feed(st, d) end end }, vim.schedule_wrap(function(r)
    if r.code ~= 0 then return vim.notify("agentmon: " .. (r.stderr or ""), vim.log.levels.ERROR) end
    M.feed(st, "\n")
    M.rows, M.seq = st.rows, st.rows[1] and st.rows[1].seq
    if done then done(M.rows) end
  end))
end

-- One-shot write; it carries the seq of the view it was drawn from and the store refuses a stale one.
function M.write(args, done)
  local cmd = { M.bin, "do" }
  vim.list_extend(cmd, args)
  vim.list_extend(cmd, { "--expect", tostring(M.seq) })
  vim.system(cmd, { env = env(), text = true }, vim.schedule_wrap(function(r)
    vim.notify(r.code == 0 and r.stdout or r.stderr, r.code == 0 and vim.log.levels.INFO or vim.log.levels.WARN)
    if done then done(r.code) end
  end))
end

-- Watch the event folder and the store, and run the list command again after a short quiet time.
function M.watch(path, redraw, ms)
  local timer, ev = vim.uv.new_timer(), vim.uv.new_fs_event()
  ev:start(path, {}, function() timer:start(ms or 200, 0, vim.schedule_wrap(function() M.refresh(redraw) end)) end)
  return function() ev:stop(); timer:stop() end
end

-- Show the task rows in a scratch buffer, indented by depth.
function M.show(rows)
  local lines = {}
  for _, r in ipairs(rows) do
    if r.t == "task" then lines[#lines + 1] = ("%s%s [%s] %d"):format(("  "):rep(r.depth), r.title, r.status, r.id) end
  end
  local buf = vim.api.nvim_create_buf(false, true)
  vim.api.nvim_buf_set_lines(buf, 0, -1, false, lines)
  vim.cmd("sbuffer " .. buf)
end

function M.open() M.refresh(M.show) end

return M
