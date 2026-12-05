# Changelog

All notable changes to plugframe are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Releases follow [Semantic
Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.7] - 2026-12-06

### Changed

- `cargo plugframe validate-au` checks a copy of the AU with a manufacturer code of its own, `PfVd`, installed in
  `~/Library/Audio/Plug-Ins/Components` as `<name> (validation).component` with a bundle identifier of its own and
  removed afterwards, in place of a copy an earlier validation left there. auval and pluginval find an AU by its codes,
  so it no longer stops at an AU of the plugin's name or codes installed already, as a release of it in `/Library`,
  which had to be moved aside for every validation.

## [0.1.6] - 2026-12-05

### Added

- `plugframe-ui`: `Frame::asked_after` counts the runs an update asked for with `after` on a detached frame that the
  test has not run, so that a test can see an update asked for a dialog without showing it.
- `wrapper::Instance::take_back` takes back a saved state and says what it changed, as `wrapper::Restored`: nothing,
  for bytes plugframe did not save, or the parameters, with what the plugin's `restore` gave.

### Changed

- `plugframe-glue`: the C ABI is version 8 (`plugframe_glue_abi_8`): `plugframe_restore` returns what it changed,
  `PF_RESTORED_NOTHING`, `PF_RESTORED_ALL` or `PF_RESTORED_PARAMETERS`.

### Fixed

- A continuous or stepped parameter's value that rounds to 0 in a range across 0, as one just below 0, shows without a
  minus sign (`0.0` rather than `-0.0`) in VST3, CLAP and AAX hosts and in the editor.
- A state whose plugin's own part `Plugin::restore` refuses, after the parameters took the state's values, is reported
  to the host as before, and the host is now told the new values as well: VST3 restarts the component for them, CLAP
  asks the host to rescan the values and to restart for a new latency, AU gives the unit's parameters the values and
  AAX tells Pro Tools them, each with the latency. Before, the sound followed the new values while the host and the
  editor did not know them.
- `plugframe-ui`: an editor made `with_scaling` zooms in steps of 2.5% rather than 2%, so that a window asked for at
  0.75 or 1.25 times its base, as a menu of sizes does, is drawn at that zoom, not at 0.74 or 1.24 with the layout a
  little smaller than the window. 0.5, 1, 1.5, 2 and 3 times the base are steps too.
- `plugframe-glue`: the AU's `RestoreState` builds without a warning for comparing different enumerations' values.
- The probe's open editor takes the zoom of a state the plugin takes back, as Pro Tools' Paste Settings has it do from
  the editor's own window, also when the state's parameters are as they were. Before, the editor stayed at its zoom and
  the plugin kept that zoom in place of the state's.

## [0.1.5] - 2026-12-04

### Added

- A key input: a plugin whose `Plugin::SIDECHAIN` is true has a second input, mono or stereo, that its processor
  reads in each block as `Block::key`, in step with the block and not delayed by the latency; `None` while the host
  gives no key. VST3 gives it an auxiliary input bus, Sidechain, that the host turns on as the user picks a key; CLAP
  a second input port, Sidechain, that the host may turn off through `audio-ports-activation`; AU a second input
  element, Sidechain; AAX Pro Tools' side-chain input, a mono key, on the track and in the processing AudioSuite
  plugin (the analysis AudioSuite plugin takes none). The key is held before the outputs are written, so that a host
  that gives it in an output's buffer does not lose it.
  `AudioSlot::hold_key` and `Bypassable::hold_key` hold it for a wrapper's block.
- `plugframe::testing::TestHost`, a host for a plugin's tests without a format: an instance of a given channels, role
  and context outside the editor, activated, processed block by block with a transport and a key, its parameters
  changed at a frame, its gain reduction, latency, editor's context and state, so that a plugin's tests need not hold
  `wrapper`'s instance and processor.
- `plugframe-ui`: a test drives what an update asked for on a detached frame: `Frame::take_menus` gives each menu it
  asked for, as an `AskedMenu` whose items it reads and one of which it chooses, running `chosen`;
  `Frame::run_after` runs what it asked to run after the frame; `Frame::take_windows` gives each window it asked to
  open, as an `AskedWindow` it draws with the window's update in a detached frame of its own.
- `plugframe-ui`: popups outside the editor's window that the editor draws with egui, as menus of its own and their
  submenus, which a small window does not cut: `Frame::open_popup` opens one under a rectangle of the editor, or a
  popup's child beside its row, on the screen the anchor is on (on macOS, the one the editor's window is on, where
  AppKit keeps a window's child windows), at the editor's zoom. The deepest takes the keys; they close on Esc, on a
  click outside them (one in the editor goes no further), when the keys go elsewhere, and when the editor's window
  closes, hides, moves or zooms, or with `Frame::close_popups`, `close_popup` and `close_child_popup`. A press in the
  editor dragged to a popup gives it the moves and the release, which its update may take as a choice. A window a popup
  opens is the editor's, and outlives it. A test takes the popup a detached frame asked for with `Frame::take_popup`,
  and reads which it closed with `Frame::asked_popups_closed`.
- VST3: the log has each edit of the editor's begin and end, the thread each came on, how many values it sent, and how
  many the host sent the parameter meanwhile, in process calls and through `setParamNormalized`, for finding out why a
  host in a touch or latch mode records no edits and sends the parameter back to its automation's value, as REAPER is
  reported to.
- `OpenEditor::take_key` takes the key the host is handling while the open editor takes the keys, false by default; a
  `plugframe-ui` editor takes them while a field of it is typed in or it asks for them with `Frame::take_keys`, and on
  macOS passes the key's event to its view.
- `plugframe-ui`: `Frame::resize_adjusted` says the host took the size the editor last asked for but gave it another
  while it answered, as a host that fits it to the screen does, which `Frame::dragged` says too;
  `Frame::with_resize_adjusted` sets it on a detached frame.
- `plugframe-ui`: `EguiEditor::with_scaling(least, most)` has an editor's zoom follow its size: its size in points is
  its base, each frame zooms it by the smaller of its width and height over the base's, in steps of 2% so that a drag
  draws its text anew only at each step, and the user resizes it from
  `least` to `most` times the base in the base's proportions, a host that keeps neither drawing it smaller rather than
  cut. `Frame::scale_to` asks for the base times a zoom fitted to the screen, as a menu of sizes, and
  `Frame::set_base_size` gives it a new base as its view changes, keeping the zoom; `Frame::base_size`,
  `Frame::asked_base_size` and `Frame::with_scaling` read and set them in a test.
- `EditorContext::latency` gives the latency the host was last told, the one it compensates, and
  `EditorContext::setup` what it set processing up with, for an editor that shows them; each is `None` before
  processing is set up, and for a context made with `EditorContext::new`, as a test's.
- `examples/ducker`: a ducker keyed by another track, on an insert and as a processing AudioSuite plugin, which shows
  in its editor whether a key comes in.

### Changed

- `plugframe-glue`: the C ABI is version 7 (`plugframe_glue_abi_7`): `plugframe_process` takes the key's channels
  and their count, null and 0 for none; `export!` defines `plugframe_sidechain`, which says whether the plugin takes a
  key before there is an instance; and `Glued::hold_key` holds the key for the next `process`.
- `plugframe-ui`: `Frame::fit_size` leaves to the editor the room a host's window leaves on both sides of an editor
  narrower than its least width, as Pro Tools' does, rather than taking it for the window's frame, and is new in the
  frame after the window moves, which now draws one.

### Fixed

- `plugframe-ui`: a window `Frame::open_window` opens takes the keys as it opens or comes to the front, and gives them
  back to the editor's window as it closes, so that Esc closes the window in front: it took none, and Esc went to the
  editor behind it, as to a panel the editor took the keys for. On Windows the editor's view takes them back itself,
  where the host's window gave them to whatever of it had them last: after a click in the host's window, Esc went to
  REAPER, which closed its FX window, and to Pro Tools, which changed the edit tool, not to the panel.
- `plugframe-ui`, Windows: the editor in a host's view gives the keyboard back to the host's window whenever it has it
  while nothing of it takes the keys, so that the host's shortcuts (the space bar) reach the host after a click in the
  editor or on an item of a popup, and after Esc closes a popup: REAPER gives a VST3 editor's view the keyboard as it
  is clicked, and the view kept every key until a field was typed in.
- AAX: the bar's start counts the ticks within the beat that Pro Tools gives at 960,000 a quarter note, as it does;
  they were taken at the 960 it displays, which put the position within the bar a thousand times too far.
- `plugframe-ui`: the edges and the grip an editor draws over itself measure a drag on the screen, so that a host that
  moves the editor under the pointer as it resizes, as Logic Pro centres it in a window wider than it, no longer has it
  twitch and follow one way alone, and stop at the screen's edge (`Frame::fit_size`); on macOS a frame drawn while the
  layer has no drawable free is skipped and drawn again as one frees, where it waited for one, which froze the editor
  for a second as the size changed in Logic Pro, REAPER and Pro Tools, as each composited frames late while it resized;
  the grip is larger, three lines in the text's colour, where it was two faint ones.
- VST3: an editor that takes the keys tells the host it took a key it is sent (`onKeyDown` and `onKeyUp`), so that the
  host does not take it as its own shortcut too: REAPER took Esc, which closed a panel the editor drew over itself, to
  close its FX window as well. On macOS the editor's view is passed the key's event: REAPER sends a key the editor took
  no further, and a field took no letters.
- `plugframe-ui`, macOS: a field takes the text the input source the user chose types, through the system's text input:
  it took the characters of the key's event, those of the keyboard layout last set, Hangul jamo under ABC after
  Korean.
- `plugframe-ui`: an editor that asks for a size in a frame drawn for a size the host refused no longer overflows the
  stack and crashes the host. REAPER refuses a CLAP editor's size on macOS, and the window, put back to the size it
  had, drew the next frame within the resize the frame before had asked for, again and again. A frame is no longer
  drawn within another: the size a frame's resize brings is drawn once that frame is done.

## [0.1.4] - 2026-12-03

### Added

- `plugframe::NoHost`, a host that takes no edits and refuses every resize, for an editor's tests; an app's window of
  its own uses it.
- `plugframe-ui`: `Frame::detached(&context, size)`, a frame in no window for testing an editor's update, with
  `with_zoom` and `with_fit_size`; `Frame::asked_resize`, `asked_limits`, `opened_windows` and `closed_windows` read back
  what the update asked for.
- `plugframe-ui`: `Frame::resize_refused` says the host refused the size the editor last asked for, and
  `Frame::dragged` that its size changed other than as it asked (the user dragged an edge, or the host gave a size of its
  own), in the frame that follows; `Frame::with_resize_refused` and `with_dragged` set them on a detached frame.
- `plugframe-ui`: `Frame::set_zoom(zoom)` zooms the editor and asks for its size and resize limits times the change, the
  least size no larger than the screen's, so that the editor keeps its size in points; `Frame::asked_zoom` and
  `with_resize_limits` read and set them on a detached frame.
- `plugframe-ui`: `Frame::take_keys()` gives the editor in a host's view the keys until the next frame, outside a field
  as well, as for Esc to close a panel it draws over itself; on Windows its view takes the keyboard from the host's
  window, and a click in it takes it back. `Frame::asked_keys` reads it on a detached frame.

### Changed

- `plugframe-ui`: `Frame::fit_size` runs from the window's top left corner to the work area's right and bottom edges, a
  window partly off the work area counting as moved onto it, so that an editor whose window is away from the screen's
  top left corner no longer grows off the screen; a window on the screen still has room for its size. A maximised
  window on Windows no longer counts its border below the work area as taken around the editor.

### Fixed

- `plugframe-ui`: a window `Frame::open_window` opens goes to the right of the window the editor is in, or to its left
  where the right has no room, within the screen, rather than in the middle of the screen (macOS) or at its top left
  (Windows), over the editor.

## [0.1.3] - 2026-12-02

### Added

- AAX: the manifest's `analysis-renders = true` makes the analysis AudioSuite plugin the plugin's one AudioSuite plugin,
  in place of a processing one (`audiosuite-mono` and `audiosuite-stereo`, which `cargo plugframe aax` then refuses):
  Pro Tools lists it under the plugin's name and category, its Analyze runs the plugin's `Analysis` and its Render runs
  the processor on each clip from a fresh start, aligned with the clip, reading ahead of each window by the latency.
  Its instance's role is `Role::AudioSuite`, with the context outside the editor and the analysis runs, so that
  `Analysis::end_run` may set its own parameters. A plugin with `analysis` alone keeps its separate
  "<name> Analysis" plugin, whose Render leaves the audio as it is. The probe's one AudioSuite plugin is such a plugin.

### Changed

- `Analysis::begin_run` and `end_run` say what a run is: one Analyze, Render or preview, AAX's pass group, `end_run`
  coming after its last pass, analysis or render. A processing AudioSuite instance no longer begins runs, which it never
  ended.
- `plugframe-glue`'s C ABI is `plugframe_glue_abi_6`: `plugframe_render_begin`, `plugframe_render` and
  `PfClipReader` render a clip through the processing.

### Fixed


- AAX: a processing AudioSuite plugin renders each clip whole. Pro Tools says an AudioSuite clip plays from a position
  that does not move, so every block of 1024 frames started over: a latency longer than a block rendered silence, and a
  shorter one a gap as long as the latency in every block. An AudioSuite instance's blocks now neither play nor have a
  position; each clip still starts over as its pass does.

## [0.1.2] - 2026-12-02

### Added

- `Plugin::LOG_CRATES` names crates besides the plugin's own, as its screen's or measurement's, whose lines its log keeps
  from `info` up; `logging::start_with_crates` does the same for a standalone app. Other crates log their warnings and
  errors, as before.
- `plugframe-ui`: `Frame::close_window` closes a window `Frame::open_window` opened, by its title, from its own update,
  as an About window that closes on a click or Esc, or from the editor's; it can be opened again. The probe's About window
  closes so.
- `plugframe-ui`: `Frame::set_resize_limits` changes the editor's resize limits from the next frame on, for a least size
  that follows its view or zoom: its own edges, VST3's `checkSizeConstraint` and CLAP's resize hints follow them, and a
  CLAP host is told they changed (`HostEdits::resize_limits_changed`, which does nothing by default, through
  `EditorContext::resize_limits_changed`). The probe's least size is its size at the zoom chosen.
- `Plugin::GAIN_REDUCTION_METER` shows the host how far the processor lowers the gain, which
  `Processor::gain_reduction` gives after each block in decibels (0 by default): an AAX plugin has Pro Tools' gain
  reduction meter in its mixer and inserts, which takes 1 less the gain each buffer. A block split at automation gives the
  most of its parts, and a bypassed part none. The probe shows its gain below 0 dB there.
- `Plugin::host_context` gives the instance's context outside its editor, on the host's main thread, whose edits reach
  the host as the editor's do, for what sets the parameters without the editor, as an analysis handing its results to an
  insert; AAX gives it as the instance is set up, once its role is known, and the other formats do not yet.
  `Analysis::end_run` tells the analysis the host ended a run (AAX's end of a pass group). The probe's analysis sets its
  gain through the context as a run ends, and logs the threads both come on.

### Changed

- AAX: a .tfx preset is restored as a preset (`StateKind::Preset`), the bypass and the parameters excluded from presets
  left as they are, as Pro Tools says it opens one; a session, pasted settings, a duplicated track and an undo are
  restored as the project's, and a session opened after a .tfx preset without plugframe's state is the project's too;
  an undo, pasted settings or a duplicated track that comes next on that instance is still taken as a preset.
  Pro Tools keeps one state for both, so `Plugin::restore` gets a project's bytes as a
  `Preset`: take from them what a preset holds. The SDK's own chunk no longer holds the parameters excluded from presets
  (plugframe's state keeps them for the session), and Compare compares the parameters presets hold and the plugin's
  settings, so a .tfx preset just opened compares equal.
- `plugframe-glue`'s C ABI is `plugframe_glue_abi_5`: a parameter's info says whether presets hold it,
  `plugframe_matches_as_preset` replaces `plugframe_state_matches`, `plugframe_gain_reduction_meter` and
  `plugframe_gain_reduction` give the gain reduction meter, and `plugframe_host_connected` and
  `plugframe_analysis_end_run` give the context outside the editor and a run's end.
  `plugframe_glue::Glued`, the instance as the glue holds it, which nothing outside the glue can hand it, changes with
  them: `state_matches` is `matches_as_preset`, and `gain_reduction` and `host_context` are new. So does
  `plugframe_glue::PfParameterInfo`, the info the glue's C++ reads, which is not `#[non_exhaustive]`: its new field
  `in_presets` stops code that builds one with a struct literal from compiling.

### Fixed


- `plugframe-ui`: a frame whose resize fails still does the rest of what it asked for: what `Frame::after` and a menu's
  choice run, the new resize limits, and the windows it closes and opens. The failure is logged.
- `plugframe-ui`: on Windows an app's window (`EguiEditor::run`) opens in the middle of the primary monitor's work area,
  at the size it takes at the monitor's DPI, rather than at the screen's top left, and shows the executable's icon
  resource 1, if it has one, at that DPI's sizes in its title bar and the taskbar.
- AAX: an analysis AudioSuite plugin's instance no longer logs "processing was not set up before it was activated" as
  each Analyze starts: it has no processing for a pass's start or a latency change to start over.
- `cargo plugframe au` and `aax` build after a change of plugframe-glue: a CMake build folder configured from another
  plugframe-glue's sources, or from sources no longer there, is removed before configuring, which CMake would refuse;
  one configured from the same sources is kept. Update `cargo-plugframe` before the crates for it to take effect.
- `cargo plugframe aax` leaves no file in the bundle's `Contents/Resources` that the manifest's `resources` no longer
  names: the folder is emptied before each build and its page table, SDK notice and resources written again, as the
  other bundles are made anew.
- `cargo plugframe validate-au` no longer passes on another AU: it stops, naming the bundles, when an AU in
  `~/Library/Audio/Plug-Ins/Components` or `/Library/Audio/Plug-Ins/Components` declares the plugin's type, subtype and
  manufacturer, which the registry could give auval and pluginval in the build's place.

## [0.1.1] - 2026-12-01

### Added

- `Parameter::with_group` lists a parameter in a group: a VST3 unit, a CLAP module, an Audio Unit clump.
  `Parameters::groups` and `Parameters::group` give the groups and a parameter's.
- VST3 and CLAP hosts list the factory presets: a VST3 plugin has them as the root unit's program list, chosen by a
  program change parameter listed after the bypass, and a CLAP plugin through a preset-discovery provider and the
  preset-load extension, each preset by its name. Choosing one sets the parameters as the editor's choice does. The
  program change parameter is at the preset chosen last, in the host or the editor; once a preset is chosen or a state
  restored, setting it to the one it is at, as a host syncing its values does, leaves the parameters as they are. A
  parameter whose id hashes to the program change parameter's numeric id does not build, nor do two factory presets of
  one name.
- `plugframe-ui`: an app opens the plugin's editor in a window of its own with `EguiEditor::run(Standalone)`, which
  takes the keys and gives egui the files dropped on it; `Frame::open_window` opens a window beside the editor, over
  the host's, that closes with it; `Frame::fit_size` gives the largest size that fits the screen the editor is on; and
  `EguiEditor::with_zoom` opens the editor at a zoom the plugin kept, from its first frame. An editor with resize
  limits draws its right and bottom edges and a grip at its bottom right corner over itself, which resize it within
  them in every host, AU and AAX hosts among them. The probe keeps its zoom in a project's state and opens at it, opens
  an About window, shows its fit and fits its size requests in it.
- `examples/window`: the plugin's editor in an app's window, which lists the files dropped on it.
- A VST3 state stream whose attributes give the state type `Default` or `TrackPreset` is saved and restored as a
  preset (`StateKind::Preset`), `Project` and a stream without a state type as the project's.
- Each crate has a README of its own on crates.io, and the README and crate documentation link to the release's files.
- `cargo test` reads the fuzz seeds and checks what they parse to.
- `release-tests/package-consumer/run.py --published` builds the template on crates.io's current releases through the
  template's CI steps; the Maintenance workflow runs it on macOS and Windows.

### Changed

- `Parameter` has a new public field, `group`, so a `Parameter` written as a struct literal no longer builds: make it
  with `Parameter::new` and its `with_*` methods, or end the literal with `..Parameter::new(..)`.
- A host's automation within a block reaches the processor at its frame: plugframe splits the block at each change
  (a VST3 queue's points, a CLAP event's time, an AU's buffer offset), at most 32 times a block, the changes past the
  last split taking effect there. The processor's contract is the same, each part read as a block; the host bypass
  switches at its frame too. AAX takes a change at the start of its buffer, as before.

## [0.1.0] - 2026-11-30

### Added

- `plugframe`: the plugin API. Typed parameter handles (`Param`) read and set a parameter as the value it is. A `Plugin`
  sets where a new instance's parameters start, describes its parameters (linear, logarithmic, skewed, stepped, toggle
  and choice ranges, units, text and parsing, plugframe's or its own, and whether hosts may automate them; one that
  changes the latency is not automatable), makes its `Processor`, and reports its latency and tail. plugframe adds a
  host bypass that keeps the latency, crossfading over 10 ms, saves the parameters by id with the plugin's own state (a
  preset without the bypass or the parameters excluded from presets), offers factory presets (listed by AU hosts and
  applied by the editor), compares a saved state with the instance's settings for Pro Tools' Compare
  (`Plugin::state_matches`), and tells the host when the latency changes. A host's reset reaches `Processor::reset`,
  `Block::starts_over` marks a block that does not follow on from the last, and denormals are flushed to zero while the
  processor runs. A plugin two of whose parameters share a numeric id does not build.
- `Smoothed` ramps, `ring` and `Worker` hand blocks (and `ring::queue` records without samples) to a worker thread that
  stops as it is dropped, `state::compress` shrinks a large state at the level the plugin chooses, `audit` counts
  allocations on the audio thread, and the log, panic containment and support folder are each plugin's; a standalone app
  of the plugin's shares its log through `logging::start`.
- `plugframe-vst3` and `plugframe-clap` export a plugin with `export!`, with its parameters, state, latency, tail,
  transport (with the musical position, bar, time signature and loop range) and processing mode, and its editor.
- `plugframe-ui`: an editor drawn with egui by Metal on macOS and Direct3D 11 on Windows, with widgets bound to a
  parameter, whose edits reach the host as gestures, which asks the host for its size or lets a VST3 or CLAP host resize
  it within limits and zooms with egui's zoom factor, redraws when the host automates a parameter, and opens the
  system's menus and dialogs.
- `plugframe-glue`: the C ABI and C++ glue for Audio Unit v2 effects, with the AudioUnitSDK, and for AAX inserts,
  processing AudioSuite plugins and, for a plugin with an `Analysis`, analysis AudioSuite plugins, against the AAX SDK
  the developer downloads from Avid. An AU applies a new latency at once; AU and AAX plugins get the host's musical
  position, bar, time signature and loop range, and an AAX plugin Pro Tools' timecode.
- `cargo-plugframe`: `bundle` and `validate` for the VST3 and CLAP formats the manifest chooses, each bundle with its
  copyright and resources, `--features` and `--locked` passed to cargo, `validate` and `validate-au` running pluginval
  too, `au` and `validate-au` on macOS, and `aax`, whose manifest gives the AAX category, shorter names, effect ids, and
  whether there is a processing AudioSuite plugin. Codes must be four characters; names are escaped in the bundles'
  property lists.
- Examples, each one idea with a how-to: `gain` (the first plugin), `meter` (a worker thread, an editor that draws when
  its data changes, a measurement kept in a project only), `lookahead` (a large latency the user changes, blocks that
  do not follow on, a tail, the delayed input, a processing AudioSuite plugin), `analysis` (an analysis AudioSuite
  plugin) and `presets` (factory presets, the user's default, the user's presets, an A/B comparison); a `template` with
  the start guide and a CI workflow; and `tools/probe`, a plugin with every feature for checking plugframe in its
  bundle tests and in DAWs, with the checks to make in each.

[0.1.7]: https://github.com/emulette/plugframe/releases/tag/v0.1.7
[0.1.6]: https://github.com/emulette/plugframe/releases/tag/v0.1.6
[0.1.5]: https://github.com/emulette/plugframe/releases/tag/v0.1.5
[0.1.4]: https://github.com/emulette/plugframe/releases/tag/v0.1.4
[0.1.3]: https://github.com/emulette/plugframe/releases/tag/v0.1.3
[0.1.2]: https://github.com/emulette/plugframe/releases/tag/v0.1.2
[0.1.1]: https://github.com/emulette/plugframe/releases/tag/v0.1.1
[0.1.0]: https://github.com/emulette/plugframe/releases/tag/v0.1.0
