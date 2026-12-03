-- The probe's checks in REAPER that a script can make, run by run.py as REAPER starts. For each format it renders
-- the gain automated in steps and the probe nulled against its input at each lookahead, chooses the factory presets
-- (VST3's: REAPER has no CLAP preset discovery), saves and reopens a project, and plays in Touch while the open
-- editor moves the gain itself, as the user would; run.py reads the renders and results.txt, a line of tab-separated
-- fields each.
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
-- Where the gain steps, in frames: shorter apart than a block, and on no block's boundary.
local FIRST_STEP = 4801
local STEP_FRAMES = 701
local STEPS = 24
-- A float WAV, which the null's silence needs.
local WAV_FLOAT = "ZXZhdyAAAQ=="

-- How long to let REAPER run after it adds a plug-in or sets a parameter.
local SETTLE_SECONDS = 0.5
-- How long to play in Touch while the editor moves the gain: its edits come a second apart.
local TOUCH_SECONDS = 4
-- REAPER's track automation mode Touch, and TrackFX_Show's floating window shown and closed.
local AUTOMATION_TOUCH = 2
local SHOW_FLOATING = 3
local CLOSE_FLOATING = 2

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
  local gain, lookahead = values(track, fx)
  note("reopen", format.name, string.format("%.6f", gain), string.format("%.6f", lookahead))
end

-- The editor's own edits of the gain, recorded: in Touch, playing, the open editor moves the gain while Move Gain is
-- on, and REAPER writes the gain's envelope as it does a knob the user drags. A script's TrackFX_SetParamNormalized
-- does not pass through the plugin's edits, so the probe makes them. The envelope's points after it, and the gain
-- REAPER reads at the end of the last edit, which a knob that snaps back to the envelope would not be at.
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

local function all_checks()
  for _, format in ipairs(FORMATS) do
    for _, check in ipairs({ automation, null, presets, reopen, touch }) do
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
  note("done")
  results:close()
  -- File: Quit REAPER.
  reaper.Main_OnCommand(40004, 0)
end

step()
