-- The probe's checks in REAPER that a script can make, run by run.py as REAPER starts, in each format. run.py reads
-- the renders and results.txt, a line of tab-separated fields each.
-- The checks run in a coroutine that waits between steps, so that REAPER runs meanwhile: a CLAP plugin hears of a
-- parameter the host sets only as the host processes it next.

local work = os.getenv("PF_WORK")
local results = io.open(work .. "/results.txt", "w")

local RATE = 48000
-- Whether REAPER lists the format's factory presets: it lists a VST3 plugin's programs, and no CLAP plugin's presets.
local FORMATS = {
  { name = "VST3", fx = "VST3: plugframe Probe (plugframe)", presets = true },
  { name = "CLAP", fx = "CLAP: plugframe Probe (plugframe)", presets = false },
}
-- The probe's gain runs from -24 to 12 dB.
local GAIN_0_DB = 24 / 36
local GAIN_MINUS_12_DB = 12 / 36
-- Where the gain steps, in frames: 701 apart from 4801, so that no step falls on the boundary of a block of a power of
-- two from 64 frames.
local FIRST_STEP = 4801
local STEP_FRAMES = 701
local STEPS = 24
-- A float WAV, which the null's silence needs.
local WAV_FLOAT = "ZXZhdyAAAQ=="

-- How long to let REAPER run after it adds a plug-in or sets a parameter.
local SETTLE_SECONDS = 0.5
-- How long to play in Touch while the editor moves the gain: its edits come a second apart.
local TOUCH_SECONDS = 4
-- REAPER's track automation mode Touch, and TrackFX_Show's FX chain closed and shown, and floating window closed and
-- shown.
local AUTOMATION_TOUCH = 2
local CLOSE_CHAIN = 0
local SHOW_CHAIN = 1
local CLOSE_FLOATING = 2
local SHOW_FLOATING = 3
-- The probe's Key parameter at Listen: the key in place of the input.
local KEY_LISTEN = 1
-- How many times the editors open and close.
local EDITOR_ROUNDS = 5
-- How long run.py may take to type into an editor.
local TYPING_SECONDS = 60
-- The values the copy and the plugin taken offline keep: a gain of -15 dB and the longest lookahead.
local KEPT = { gain = 0.25, lookahead = 1 }

-- Lets REAPER run for `seconds` before the checks go on.
local function wait(seconds)
  local until_time = reaper.time_precise() + seconds
  while reaper.time_precise() < until_time do
    coroutine.yield()
  end
end

local function note(...)
  results:write(table.concat({ ... }, "\t"), "\n")
  results:flush()
end

local function clear()
  for index = reaper.CountTracks(0) - 1, 0, -1 do
    reaper.DeleteTrack(reaper.GetTrack(0, index))
  end
end

local function track_with(path)
  reaper.InsertTrackAtIndex(reaper.CountTracks(0), false)
  local track = reaper.GetTrack(0, reaper.CountTracks(0) - 1)
  local item = reaper.AddMediaItemToTrack(track)
  local take = reaper.AddTakeToMediaItem(item)
  local source = reaper.PCM_Source_CreateFromFile(path)
  reaper.SetMediaItemTake_Source(take, source)
  reaper.SetMediaItemInfo_Value(item, "D_POSITION", 0)
  reaper.SetMediaItemInfo_Value(item, "D_LENGTH", (reaper.GetMediaSourceLength(source)))
  return track
end

local function add_probe(track, format)
  local fx = reaper.TrackFX_AddByName(track, format.fx, false, -1)
  if fx < 0 then
    error("REAPER does not list " .. format.fx)
  end
  wait(SETTLE_SECONDS)
  return fx
end

-- The index of the parameter named `name`, which REAPER may list among parameters of its own.
local function parameter(track, fx, name)
  for index = 0, reaper.TrackFX_GetNumParams(track, fx) - 1 do
    local _, listed = reaper.TrackFX_GetParamName(track, fx, index)
    if listed == name then
      return index
    end
  end
  error("the probe has no parameter " .. name)
end

local function render(name)
  reaper.GetSetProjectInfo(0, "PROJECT_SRATE", RATE, true)
  reaper.GetSetProjectInfo(0, "PROJECT_SRATE_USE", 1, true)
  reaper.GetSetProjectInfo_String(0, "RENDER_FILE", work, true)
  reaper.GetSetProjectInfo_String(0, "RENDER_PATTERN", name, true)
  reaper.GetSetProjectInfo_String(0, "RENDER_FORMAT", WAV_FLOAT, true)
  reaper.GetSetProjectInfo(0, "RENDER_SETTINGS", 0, true)
  reaper.GetSetProjectInfo(0, "RENDER_BOUNDSFLAG", 1, true)
  reaper.GetSetProjectInfo(0, "RENDER_SRATE", RATE, true)
  reaper.GetSetProjectInfo(0, "RENDER_CHANNELS", 2, true)
  reaper.GetSetProjectInfo(0, "RENDER_TAILFLAG", 0, true)
  reaper.GetSetProjectInfo(0, "RENDER_DITHER", 0, true)
  reaper.GetSetProjectInfo(0, "RENDER_NORMALIZE", 0, true)
  -- File: Render project, using the most recent render settings, auto-close render dialog.
  reaper.Main_OnCommand(42230, 0)
end

-- The gain stepping between 0 and -12 dB at frames apart from blocks, over a constant input.
local function automation(format)
  clear()
  local track = track_with(work .. "/dc.wav")
  local fx = add_probe(track, format)
  local gain = parameter(track, fx, "Gain")
  local envelope = reaper.GetFXEnvelope(track, fx, gain, true)
  reaper.InsertEnvelopePoint(envelope, 0, GAIN_0_DB, 1, 0, false, true)
  local frames = {}
  for step = 0, STEPS - 1 do
    local frame = FIRST_STEP + step * STEP_FRAMES
    local value = step % 2 == 0 and GAIN_MINUS_12_DB or GAIN_0_DB
    reaper.InsertEnvelopePoint(envelope, frame / RATE, value, 1, 0, false, true)
    frames[#frames + 1] = frame
  end
  reaper.Envelope_SortPoints(envelope)
  local name = "automation_" .. format.name
  render(name)
  note("automation", format.name, name .. ".wav", table.concat(frames, ","))
end

-- The probe at 0 dB summed with its input inverted, at each lookahead.
local function null(format)
  for choice = 0, 2 do
    clear()
    local track = track_with(work .. "/noise.wav")
    local fx = add_probe(track, format)
    reaper.TrackFX_SetParamNormalized(track, fx, parameter(track, fx, "Gain"), GAIN_0_DB)
    reaper.TrackFX_SetParamNormalized(track, fx, parameter(track, fx, "Lookahead"), choice / 2)
    local inverted = track_with(work .. "/noise.wav")
    reaper.SetMediaTrackInfo_Value(inverted, "B_PHASE", 1)
    wait(SETTLE_SECONDS)
    local name = "null_" .. format.name .. "_" .. choice
    render(name)
    note("null", format.name, name .. ".wav", tostring(choice))
  end
end

local function values(track, fx)
  return reaper.TrackFX_GetParamNormalized(track, fx, parameter(track, fx, "Gain")),
    reaper.TrackFX_GetParamNormalized(track, fx, parameter(track, fx, "Lookahead"))
end

local function note_values(kind, format, track, fx)
  local gain, lookahead = values(track, fx)
  note(kind, format.name, string.format("%.6f", gain), string.format("%.6f", lookahead))
end

-- The probe listening to its key: another track's noise sent to channels 3 and 4 of the probe's track, wired to the
-- key's first two pins, summed with that track inverted, is silent; with nothing sent, the probe's output is silent.
-- Its main input, a constant on channels 1 and 2, would show in either if the probe played it. The key's pins come after
-- as many as the main input's layout has channels and before Return's, so they are found by the name plugframe gives
-- the key's bus: the wiring puts the noise on the first two of them and nothing else.
local function key(format)
  clear()
  local track = track_with(work .. "/dc.wav")
  reaper.SetMediaTrackInfo_Value(track, "I_NCHAN", 4)
  local fx = add_probe(track, format)
  reaper.TrackFX_SetParamNormalized(track, fx, parameter(track, fx, "Key"), KEY_LISTEN)
  local _, inputs = reaper.TrackFX_GetIOSize(track, fx)
  local key_pins = 0
  for pin = 0, inputs - 1 do
    local _, name = reaper.TrackFX_GetNamedConfigParm(track, fx, "in_pin_" .. pin)
    local channel = pin < 2 and pin or nil
    if name:find("^Sidechain") then
      channel = key_pins < 2 and 2 + key_pins or nil
      key_pins = key_pins + 1
    end
    reaper.TrackFX_SetPinMappings(track, fx, 0, pin, channel and 1 << channel or 0, 0)
  end
  local keyed = track_with(work .. "/noise.wav")
  reaper.SetMediaTrackInfo_Value(keyed, "B_MAINSEND", 0)
  local send = reaper.CreateTrackSend(keyed, track)
  -- Channels 3 and 4, counted from 0.
  reaper.SetTrackSendInfo_Value(keyed, 0, send, "I_DSTCHAN", 2)
  local inverted = track_with(work .. "/noise.wav")
  reaper.SetMediaTrackInfo_Value(inverted, "B_PHASE", 1)
  wait(SETTLE_SECONDS)
  local routed = "key_" .. format.name
  render(routed)
  note("key", format.name, routed .. ".wav", "routed")
  reaper.DeleteTrack(inverted)
  reaper.RemoveTrackSend(keyed, 0, send)
  wait(SETTLE_SECONDS)
  local unrouted = "key_none_" .. format.name
  render(unrouted)
  note("key", format.name, unrouted .. ".wav", "none")
end

-- The latency REAPER compensates for the probe, as the lookahead sets it.
local function latency(format)
  clear()
  local track = track_with(work .. "/dc.wav")
  local fx = add_probe(track, format)
  for choice = 0, 2 do
    reaper.TrackFX_SetParamNormalized(track, fx, parameter(track, fx, "Lookahead"), choice / 2)
    wait(SETTLE_SECONDS)
    local _, samples = reaper.TrackFX_GetNamedConfigParm(track, fx, "pdc")
    note("latency", format.name, tostring(choice), samples)
  end
end

local function kept_probe(format)
  clear()
  local track = track_with(work .. "/dc.wav")
  local fx = add_probe(track, format)
  reaper.TrackFX_SetParamNormalized(track, fx, parameter(track, fx, "Gain"), KEPT.gain)
  reaper.TrackFX_SetParamNormalized(track, fx, parameter(track, fx, "Lookahead"), KEPT.lookahead)
  wait(SETTLE_SECONDS)
  return track, fx
end

-- A copy of the probe on another track has its parameters, as REAPER copies its state.
local function copy(format)
  local track, fx = kept_probe(format)
  reaper.InsertTrackAtIndex(reaper.CountTracks(0), false)
  local other = reaper.GetTrack(0, reaper.CountTracks(0) - 1)
  reaper.TrackFX_CopyToTrack(track, fx, other, 0, false)
  wait(SETTLE_SECONDS)
  note_values("copy", format, other, 0)
end

-- The probe taken offline, which unloads it, and back online keeps its parameters, as REAPER keeps its state.
local function offline(format)
  local track, fx = kept_probe(format)
  reaper.TrackFX_SetOffline(track, fx, true)
  wait(SETTLE_SECONDS)
  reaper.TrackFX_SetOffline(track, fx, false)
  wait(SETTLE_SECONDS)
  note_values("offline", format, track, fx)
end

-- Two instances' editors opened in floating windows and closed again, then one in the FX chain: how many times
-- REAPER found an editor open as asked, of how many, and whether the chain showed it.
local function editor(format)
  clear()
  local track = track_with(work .. "/dc.wav")
  local instances = { add_probe(track, format), add_probe(track, format) }
  local open = 0
  for _ = 1, EDITOR_ROUNDS do
    for _, fx in ipairs(instances) do
      reaper.TrackFX_Show(track, fx, SHOW_FLOATING)
    end
    wait(SETTLE_SECONDS)
    for _, fx in ipairs(instances) do
      if reaper.TrackFX_GetOpen(track, fx) then
        open = open + 1
      end
      reaper.TrackFX_Show(track, fx, CLOSE_FLOATING)
    end
    wait(SETTLE_SECONDS)
  end
  reaper.TrackFX_Show(track, instances[2], SHOW_CHAIN)
  wait(SETTLE_SECONDS)
  local chained = reaper.TrackFX_GetChainVisible(track) == instances[2]
  reaper.TrackFX_Show(track, instances[2], CLOSE_CHAIN)
  wait(SETTLE_SECONDS)
  note("editor", format.name, tostring(open), tostring(EDITOR_ROUNDS * #instances), tostring(chained))
end

-- The factory presets in REAPER's preset menu, the first chosen as a new instance's first choice.
local function presets(format)
  if not format.presets then
    return
  end
  clear()
  local track = track_with(work .. "/dc.wav")
  local fx = add_probe(track, format)
  local _, count = reaper.TrackFX_GetPresetIndex(track, fx)
  note("preset_count", format.name, tostring(count))
  for index = 0, count - 1 do
    reaper.TrackFX_SetPresetByIndex(track, fx, index)
    wait(SETTLE_SECONDS)
    local _, name = reaper.TrackFX_GetPreset(track, fx)
    local gain, lookahead = values(track, fx)
    note("preset", format.name, tostring(index), name, string.format("%.6f", gain), string.format("%.6f", lookahead))
  end
end

-- A project keeps the parameters as they were saved: the lookahead set by a preset where REAPER lists them, or
-- directly, then the gain edited to -6 dB, the project saved and opened again. A VST3 host that sends the program
-- change parameter back as it opens the project would undo the edit.
local function reopen(format)
  clear()
  local track = track_with(work .. "/dc.wav")
  local fx = add_probe(track, format)
  if format.presets then
    reaper.TrackFX_SetPreset(track, fx, "Look ahead")
  else
    reaper.TrackFX_SetParamNormalized(track, fx, parameter(track, fx, "Lookahead"), 1)
  end
  wait(SETTLE_SECONDS)
  reaper.TrackFX_SetParamNormalized(track, fx, parameter(track, fx, "Gain"), 0.5)
  wait(SETTLE_SECONDS)
  local path = work .. "/reopen_" .. format.name .. ".rpp"
  reaper.Main_SaveProjectEx(0, path, 0)
  reaper.Main_openProject("noprompt:" .. path)
  wait(SETTLE_SECONDS)
  track = reaper.GetTrack(0, 0)
  fx = reaper.TrackFX_GetByName(track, format.fx, false)
  note_values("reopen", format, track, fx)
end

-- The editor's own edits of the gain, recorded: in Touch, playing, the open editor moves the gain while Move Gain is
-- on, and REAPER writes the gain's envelope as it does a knob the user drags. A script's TrackFX_SetParamNormalized
-- does not pass through the plugin's edits, so the probe makes them. The envelope's points before and after them,
-- which the editor's edits written raise.
local function touch(format)
  clear()
  local track = track_with(work .. "/dc.wav")
  local fx = add_probe(track, format)
  local gain = parameter(track, fx, "Gain")
  local envelope = reaper.GetFXEnvelope(track, fx, gain, true)
  local before = reaper.CountEnvelopePoints(envelope)
  reaper.SetMediaTrackInfo_Value(track, "I_AUTOMODE", AUTOMATION_TOUCH)
  reaper.TrackFX_Show(track, fx, SHOW_FLOATING)
  wait(SETTLE_SECONDS)
  reaper.OnPlayButton()
  reaper.TrackFX_SetParamNormalized(track, fx, parameter(track, fx, "Move Gain"), 1)
  wait(TOUCH_SECONDS)
  reaper.TrackFX_SetParamNormalized(track, fx, parameter(track, fx, "Move Gain"), 0)
  wait(SETTLE_SECONDS)
  reaper.OnStopButton()
  reaper.TrackFX_Show(track, fx, CLOSE_FLOATING)
  note("touch", format.name, tostring(before), tostring(reaper.CountEnvelopePoints(envelope)))
end

-- On Windows, the editor open in a floating window while run.py types into its Name field, with input methods and
-- without, until run.py makes the file that says it is done.
local function typing(format)
  if not reaper.GetOS():match("^Win") then
    return
  end
  clear()
  local track = track_with(work .. "/dc.wav")
  local fx = add_probe(track, format)
  reaper.TrackFX_Show(track, fx, SHOW_FLOATING)
  wait(SETTLE_SECONDS)
  note("typing", format.name, format.fx)
  local typed = work .. "/typed_" .. format.name
  local until_time = reaper.time_precise() + TYPING_SECONDS
  while not reaper.file_exists(typed) and reaper.time_precise() < until_time do
    coroutine.yield()
  end
  reaper.TrackFX_Show(track, fx, CLOSE_FLOATING)
  wait(SETTLE_SECONDS)
end

local function all_checks()
  for _, format in ipairs(FORMATS) do
    for _, check in ipairs({ automation, null, key, latency, presets, reopen, copy, offline, editor, touch, typing }) do
      local ok, failure = pcall(check, format)
      if not ok then
        note("error", format.name, tostring(failure))
      end
    end
  end
end

local checks = coroutine.create(all_checks)

local function step()
  local ok, failure = coroutine.resume(checks)
  if not ok then
    note("error", "", tostring(failure))
  end
  if coroutine.status(checks) ~= "dead" then
    reaper.defer(step)
    return
  end
  clear()
  reaper.Main_SaveProjectEx(0, work .. "/last.rpp", 0)
  -- The project saved, open, so that REAPER quits without asking to save it.
  reaper.Main_openProject("noprompt:" .. work .. "/last.rpp")
  note("done")
  results:close()
  -- File: Quit REAPER.
  reaper.Main_OnCommand(40004, 0)
end

step()
