-- Written by Game Manager. Runs the cheats switched on there, only in the Cheat Engines it opened for a game.
local lists, cheats = [[{lists}]], [[{cheats}]]
local list = lists .. '\\' .. getCheatEngineProcessID() .. '.txt'
local on, amount, looked, found = {}, {}, 0, false
-- How many addresses came with the table, and whether it was already decided to stay open.
local given, stays = 0, false

local function failed(name, e)
  local f = io.open(lists .. '\\errors.log', 'a')
  if f then
    f:write(os.date('%Y-%m-%d %H:%M:%S '), name, ': ', tostring(e), '\n')
    f:close()
  end
end

-- One that fails is left alone until it is switched off and on again.
local function call(name, what)
  local c = on[name]
  if c and c[what] then
    local ok, e = pcall(c[what], amount[name])
    if not ok then
      on[name] = {}
      failed(name, e)
    end
  end
end

local runner = createTimer(nil, false)
runner.Interval = 15
runner.OnTimer = function()
  if getOpenedProcessID() == 0 then return end
  for name in pairs(on) do call(name, 'tick') end
end

local reader = createTimer(nil, true)
reader.Interval = 1000
reader.OnTimer = function()
  local f = io.open(list, 'r')
  if not f then
    looked = looked + 1
    -- No list: this Cheat Engine was opened by hand.
    if not found and looked > 60 then reader.Enabled = false end
    return
  end
  local want, whole, close = {}, false, false
  for l in f:lines() do
    -- A name, then its amount when it has one.
    local name, n = l:match('^(%S+) ?(%S*)$')
    if l == 'end' then whole = true elseif l == '/close' then close = true elseif name then want[name] = tonumber(n) or true end
  end
  f:close()
  if not whole then return end
  if not found then
    found, given = true, getAddressList().Count
  end
  local gone = {}
  for name in pairs(on) do
    if not want[name] then gone[#gone + 1] = name end
  end
  for _, name in ipairs(gone) do
    call(name, 'off')
    on[name] = nil
  end
  for name, n in pairs(want) do
    amount[name] = n
    if not on[name] then
      local ok, c = pcall(dofile, cheats .. '\\' .. name .. '.lua')
      if ok and type(c) == 'table' then
        on[name] = c
      else
        on[name] = {}
        failed(name, ok and 'it does not return a table' or c)
      end
    end
  end
  runner.Enabled = next(on) ~= nil
  if not close then
    stays = false
  elseif not stays then
    -- Closing does not ask to save, so one with addresses added by hand is left open.
    if getAddressList().Count > given then stays = true else closeCE() end
  end
end
