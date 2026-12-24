local host, list = ...
local error, select, tostring, pairs, type = error, select, tostring, pairs, type
local protected, protected_with, resume, set_metatable = pcall, xpcall, coroutine.resume, setmetatable
local concat = table.concat

-- A script may not keep itself alive by catching the error that stops it.
local function unless_stopped(...)
  if host.stopped() then error("stopped", 0) end
  return ...
end
function pcall(...) return unless_stopped(protected(...)) end
function xpcall(body, handler, ...)
  -- The handler of a stopped script could not be interrupted.
  local function handle(problem)
    if host.stopped() then return problem end
    return handler(problem)
  end
  return unless_stopped(protected_with(body, handle, ...))
end
function coroutine.resume(...) return unless_stopped(resume(...)) end

-- Finalizers cannot be interrupted.
function setmetatable(value, metatable)
  if type(metatable) == "table" and rawget(metatable, "__gc") ~= nil then
    error("__gc is not supported", 2)
  end
  return set_metatable(value, metatable)
end

function print(...)
  local texts = {}
  for i = 1, select("#", ...) do texts[i] = tostring((select(i, ...))) end
  unless_stopped(host.log(concat(texts, " ")))
end

mixora = { log = print }
function mixora.apply(action)
  local events, failed = host.apply(action)
  unless_stopped()
  if failed then error(failed, 2) end
  return events
end
function mixora.state()
  local state, failed = host.state()
  unless_stopped()
  if failed then error(failed, 2) end
  return state
end
function mixora.sleep(time) return unless_stopped(host.sleep(time)) end
function mixora.next_event(limit) return unless_stopped(host.next_event(limit)) end
function mixora.list(values) return set_metatable(values or {}, list) end

-- mixora.set_preview({ input = 2 })
set_metatable(mixora, {
  __index = function(_, name)
    return function(fields)
      local action = {}
      for key, value in pairs(fields or {}) do action[key] = value end
      action.action = name
      local events, failed = host.apply(action)
      unless_stopped()
      if failed then error(failed, 2) end
      return events
    end
  end,
})

os = { time = os.time, date = os.date, clock = os.clock }
dofile, loadfile, load, collectgarbage = nil, nil, nil, nil
