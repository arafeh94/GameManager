-- Focus Shot
-- range 0.5 1 0.75
-- Slows the game while right click is held.
local RIGHT_BUTTON = 2
-- The speed in use while slowed, or nil.
local slow
local normal, game = 1, 0

local function release()
  if slow then
    slow = nil
    speedhack_setSpeed(normal)
  end
end

return {
  tick = function(speed)
    local now = getOpenedProcessID()
    if now ~= game then
      -- Hooks the game's clock right away, so the first click does not stutter.
      game, slow = now, nil
      speedhack_setSpeed(1)
    end
    local held = isKeyPressed(RIGHT_BUTTON) and getForegroundProcess() == game
    if held and slow ~= speed then
      if not slow then normal = speedhack_getSpeed() end
      slow = speed
      speedhack_setSpeed(speed)
    elseif not held then
      release()
    end
  end,
  off = release,
}
