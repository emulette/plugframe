# Changelog

All notable changes to plugframe are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Releases follow [Semantic
Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.4.5] - 2027-01-02

### Added

- `Plugin::LOG_CRATE` lets a plugin use `Some(env!("CARGO_CRATE_NAME"))` for its log target
  without using the plugin's full Rust type name at startup.
- `cargo plugframe bundle`, `au` and `aax` list in a note the folders of the building machine a release binary still names, as by `env!("CARGO_MANIFEST_DIR")`.
- On Windows the VST3, CLAP and AAX binaries show the plugin's name, version, vendor and copyright in their properties; a version resource the plugin's own build links in stays.
- On Windows `cargo plugframe bundle --release` and `aax --release` keep the symbols to read a crash report by in `target/symbols/bundle` and `target/symbols/aax`: the AAX had none, and building it took the place of the VST3's and CLAP's.

### Changed

- `cargo plugframe bundle --release` takes the local symbols out of the VST3 and CLAP binaries on macOS and Linux, and on Linux the debug information; to read a crash report, keep the library in `target/release`.
- The templates set `Plugin::LOG_CRATE`; add it to a plugin made from them to keep its type's name out of the binaries.
- The templates link the C runtime into the plugin on Windows, so that it loads without Microsoft's Visual C++ Redistributable; to have that in a plugin made from them, copy `template/.cargo/config.toml` into its project.

### Fixed

- `cargo plugframe` takes the building machine's folders out of the binaries also where a cargo configuration sets `target.<triple>.rustflags`, with which all of them stayed.
- `cargo plugframe` takes the folders of path dependencies, vendored packages and a target folder outside the workspace out of the binaries too.
- AAX: on Windows a plugin built with `-C target-feature=+crt-static` no longer needs the Visual C++ Redistributable, as its VST3 and CLAP do not.
- On Windows the note of the folders a release binary still names finds them also where they are written with `/` or in another case.
- AU and AAX: on macOS the binaries no longer carry the code of the other formats and of hot reload, which made them nearly twice as large.

## [0.4.4] - 2027-01-01

### Fixed

- AU: in Logic Pro's Controls view, a new insert's logarithmic and skewed parameters no longer jump on the first
  edit.

## [0.4.3] - 2026-12-31

### Fixed

- plugframe-ui: on macOS, an editor that moves, as under a drag, no longer leaves out up to every third frame.
- plugframe-ui: on macOS, a popup no longer flashes white as it closes.

## [0.4.2] - 2026-12-31

### Changed

- The templates' CI checks the plugin on Linux too, on Ubuntu 26.04; copy `.github/workflows/ci.yml` again to have it.
- `cargo plugframe` refuses a value of the wrong type in `[package.metadata.plugframe]`, as `formats = "clap"`, which it ignored before: write a text in quotes and a list as `["clap"]`.
- A hot reload no longer swaps in a build that does not take the running instance's state, or, in CLAP, one whose layouts changed: the instance keeps the build it has, and the log and the editor's badge say why.
- `cargo plugframe bundle` and `validate` refuse an empty `formats`, where they did nothing and reported success: name a format, or leave the key out for both.

### Fixed

- AAX: Compare in Pro Tools no longer lights on a new insert after the user saved another default, where Pro Tools compared it with the default before.
- VST3: automation takes effect at its frame also where the host processes without playing its transport, whenever the host tells the plugin's controller the same values.
- VST3: an effect whose main input the host turned off, or gives no buffers for, processes silence, so that its tail goes on, where it fell silent at once.
- `cargo plugframe validate` builds clap-validator without the flags `RUSTFLAGS` or a cargo configuration sets for the plugin, as a sanitizer's, with which it could fail to build.
- VST3: on Linux, a host that gives a run loop that takes timers only by its component handler or the editor's frame is told the plugin's notices, as a changed latency.
- plugframe-ui: on Linux, a text field takes the input method again after it was restarted, started after the editor, or stopped answering for a while, where Korean could not be typed until the editor was opened again.
- plugframe-ui: on Linux, a key types and is a shortcut by the keyboard's current layout, Caps Lock and Shift, where the editor kept those from when it opened.
- plugframe-ui: on Linux, pasting text copied in the host no longer freezes the host for about 24 seconds.
- plugframe-ui: on Linux, a key held down is one press that repeats, where it was let go and pressed again each time.
- plugframe-ui: on Linux, an editor nothing moves in no longer asks the X server hundreds of things a second on the host's main thread.
- plugframe-ui: on Linux, a process that ends right after the editor closed no longer crashes now and then.
- plugframe-ui: on Linux, the editor draws on after a panic while it painted a frame.
- cargo-plugframe: on Linux, a VST3 bundle built for another architecture has its library in that architecture's folder.
- cargo-plugframe: on Linux, `doctor` looks for the linker `cc`, which every build needs, and asks for a C++ compiler for the VST3 validator alone.
- VST3: a parameter the host changes while it gives the plugin no blocks, as one it bypasses, takes the value at once, where the plugin kept the old one until the host processed again.
- VST3: on Linux, a host that closes the plugin or its editor within a call from its run loop no longer has the plugin use freed memory.
- VST3: a note velocity or poly pressure that is no number reaches the plugin as 0.
- CLAP: an editor's context the plugin keeps after the host removed it, as in a dialog left open, no longer reaches the host, which could crash it.
- CLAP: on Windows and Linux, the host is told that the editor took its scale also where the host refuses the size that goes with it.
- CLAP: a host may set the editor's size within a request the editor makes as it closes, where the call failed.
- CLAP: a note's velocity and expression a host gives outside their ranges, or as no number, reach the processor within them.
- A MIDI 2.0 per-note pitch bend adds to the pitch its note started at, and reaches as far as the host or the plugin set with registered controller 0/7, where it was always 48 semitones from the key.
- A MIDI 2.0 note's tuning stays within the 120 semitones a tuning expression reaches, and a pitch bend or tuning a plugin sends that is no number bends nothing, where it bent all the way down.
- A block of no frames no longer switches the bypass early, which ended the notes that play, while a bypass is on its way through the plugin's latency.
- Reset All Controllers (121) forgets the registered or assignable parameter number chosen, so that a later data entry sets nothing.
- A taper's top label that ends in the parameter's unit, as "Endless" with `s`, is read back when a host or the user gives it as text.
- A linear, logarithmic or skewed parameter at its maximum no longer reads a rounding error above it, as 16000.000000000002 for 16000.
- `testing::measured_latency` no longer takes a delay that leaves only a few frames to compare for the best match, as it did for a filtered impulse.
- `TestHost::render` moves the transport on between blocks as within one: a stopped transport stays where it is, and the steady position, system time, seconds and bar move too.
- `TestHost::render` takes a block length up to `usize::MAX` without overflowing.
- plugframe-ui: on macOS, a drag ends where a menu or a dialog took the release of the button, where the control went on following the pointer and the host's edit stayed open.
- plugframe-ui: on macOS, an editor no longer takes the host down when Metal has no memory for a frame's shapes, and draws the frame again later.
- plugframe-ui: on macOS, a frame skipped while the system had no room for it is always drawn again, where the editor could go on showing the one before.
- plugframe-ui: on macOS, ⌥⌘C, ⌥⌘X, ⌥⌘V and ⌥⌘A go to the host's menus while a field of the editor is typed in, as the same keys with ⇧⌘ do.
- plugframe-ui: on Windows, a change to part of an egui texture that reaches past the texture's edges draws the part within, where what it did was undefined.
- plugframe-ui: on Windows, text that could not be put on the clipboard, as while another program has it open, is logged.
- plugframe-ui: on Linux, an editor that fails as it opens no longer leaves its window's thread running, which could corrupt the host's memory.
- plugframe-ui: on Linux, a button let go while a message or a file dialog is open ends its drag, and the host's edit with it.
- plugframe-ui: a button released after the pointer left the window ends its drag, where the release could be lost.
- plugframe-ui: a key held as the editor loses the keyboard is let go, for egui and in `Frame::raw_keys`, where it stayed down.
- plugframe-ui: a `LevelMeter` whose range has an end that is not finite shows no level, where it was drawn anew without end.
- plugframe-ui: a zoom outside 1/40 to 40, as a damaged state may give, is ignored, where the editor opened at a size without bounds or of almost nothing.
- A hot reload no longer hangs or crashes where the host makes or removes plugins, or opens or closes their editors, during a swap.
- AU: under hot reload, a view the host keeps after its plugin is gone no longer crashes the host.
- AU and AAX: under hot reload, a sample rate, a track's name or other set-up the host gives during a swap reaches the new build.
- macOS: a hot reload shell the host lets go and loads again in one process loads the newest build, where it could get an older one.
- `cargo plugframe aax` on macOS refuses a target folder whose path has a character the AAX SDK's build breaks on, as `&` or `(`, where the build failed and could write a stray file beside the folder.
- `cargo plugframe bundle --hot-reload` builds the shell with the workspace's cargo configuration, wherever it is run from.
- `cargo plugframe` no longer panics on an argument that is no Unicode, and takes such a path for `--aax-sdk` and `--aax-validator`.

## [0.4.1] - 2026-12-29

### Fixed

- CLAP: a plugin no longer asks the host for a call while the host stops, deactivates or destroys it, which crashed REAPER as another project was opened, but once it runs again.
- AAX: a new instance in Pro Tools starts at the values `Plugin::initial_values` sets, or at the default the user saved last, where it started at the parameters' defaults.
- AAX: settings pasted into an insert leave its bypass as Pro Tools shows it, where the plugin took the bypass of the insert they were copied from.
- AAX: a value changed while Pro Tools does not run the insert is saved with the session.
- AAX: Compare in Pro Tools no longer lights on an insert just made whose values Pro Tools gives back changed in a float's last digit.
- AU and AAX: a plugin that fails to save its state gives the host an error, where the host was told that an empty state was saved.
- VST3: the key input takes the main bus's surround layout where the track becomes surround, and goes back as it is mono or stereo again.
- VST3: the hidden parameters that carry MIDI controllers are marked read-only too, as VST3 asks.
- VST3: a preset's state says that it is one: a host that gives it back without saying so leaves the parameters kept out of presets as they are.
- CLAP: a plugin that takes notes and gives a tail with `Tail::Samples` is no longer put to sleep in the silence between its echoes.
- CLAP: parameter changes the host flushes on the audio thread take effect at once, where they could overwrite newer values of the next block.
- CLAP: the host is told of a changed latency also where the activation that brought it failed and a later one succeeds.
- CLAP: where the host moves its position within a block, the bypassed output and `Block::delayed_input` start over from silence there, and the notes and events waiting to pass on end, where up to the latency of the audio before the jump was heard after it.
- AU: a ramp longer than a render leaves the parameter at the value it reached, where it went on to the ramp's end.
- AU: a project or preset no longer keeps the bus names the plugin gives, which stood in place of its current ones.
- `Smoothed::one_pole` reaches its target and settles with common time constants, as 10 ms at 48 kHz, where it could stop just short of it for good.
- While the transport is stopped, the later parts of a split block keep its position, seconds, beats and bar, where they moved on as if it played.
- `plugframe::ring::ring` holds two blocks of `max_frames` however short they are, and its documentation says how many frames it holds in blocks shorter than 32.
- `EditorContext::apply_settings` is no longer overtaken by a value `ParameterEdits` set before it that the host was yet to be told.
- `Settings::from_text` reads back a parameter whose id has a `=` in it.
- plugframe-ui: on macOS, ⌘C, ⌘X, ⌘V and ⌘A act on the editor's text field on a Korean and any other keyboard of no Latin letters, and a shortcut pressed as text is composed no longer loses that text.
- plugframe-ui: on macOS, a text field composes the accents typed with the keyboard's own dead keys.
- plugframe-ui: on macOS, the wheel turns the control under the pointer while another of the host's windows is the active one.
- plugframe-ui: on Windows, a text field follows Caps Lock and composes the accents typed with dead keys.
- plugframe-ui: on Windows, a drag ends where another window takes the mouse from the editor.
- plugframe-ui: an editor without the keyboard no longer draws its text field as focused.
- plugframe-ui: on Windows, an editor that fits itself to the screen with `Frame::fit_size` stays on it in a host that leaves its window reaching below the taskbar, as Pro Tools does, and the host is told of a size the editor asks for in its first frame.
- plugframe-ui: on Windows, `dialogs::reveal` selects the file, and the open and save dialogs open on the folder, where the path has `/` in it.
- plugframe-ui: on Windows, text of several lines pasted into a field no longer keeps carriage returns, or gets two spaces for each line break in a field of one line.
- plugframe-ui: a drag of a slider or an `xy_pad` ends for the host as its popup closes or it is no longer drawn, where the host was not told and the parameter's next drag was no edit of its own.
- plugframe-ui: on macOS, `Waker::wake` called within the editor's own frame has the next frame drawn.
- Windows: a log that several processes or formats write to stays within its size after one of them moves it aside, where the others went on filling `<name>.old.log`.
- Windows: hot reload loads the next build after one that could not be loaded (AAX), and after the host unloaded and loaded the plugin again (VST3 and CLAP), where the new copy met a locked file of the same name.
- AAX on Windows: the plugin no longer contains the path of the AAX SDK on the machine that built it.
- `cargo plugframe doctor` fails only where a tool every build needs is missing, and says of the others, as the AAX SDK, which commands need them.
- `cargo plugframe bundle` and `presets` succeed where the new output is in place and the old one cannot be removed, as on Windows while a host has it open: a note names what is left, and the next build removes it.
- `cargo plugframe validate-au` passes an Audio Unit that passed where its copy cannot be removed, and says where the copy is.
- `cargo plugframe validate` runs clap-validator where `CARGO_BUILD_TARGET` or a cargo configuration sets a target, and fetches a validator again where the first download was stopped part-way.
- `cargo plugframe bundle --hot-reload` finds `plugframe-vst3` and `plugframe-clap` where a feature given with `--features` brings them in.
- `cargo plugframe au` and `aax` build after the project's folder was moved with its `target`.
- `cargo plugframe aax` leaves no code of a feature turned off since the last build in the bundle.
- `cargo plugframe aax` builds with a `copyright` or `vendor` with `&`, `<` or `;` on macOS and shows it whole.
- `cargo plugframe au` and `aax` refuse a bundle `name` that CMake reads as something else, as one with `;`, `${}` or `@x@`.
- `cargo plugframe au` builds a plugin of a `name` or `vendor` that CMake takes for false, as `OFF`.
- `cargo plugframe aax` refuses a `name` with `&`, `'`, `(`, `)`, `$` or a backtick on macOS, where the AAX SDK's build broke on it with no word of the name.
- macOS: the ad hoc signature of a bundle whose name has Hangul or accented letters is valid.
- The templates' CI passes for a project that leaves out a format or the `au` table; copy `.github/workflows/ci.yml` again to have it.
- The templates' CI and start guide install plughost-cli 0.7.1.
- The command that installs `cargo-plugframe`, in the template's start guide and in the error of a `cargo-plugframe` too old for the glue, runs in zsh, macOS' shell, as it is pasted.
- `cargo plugframe au` keeps the last `.component` where the build fails, where it removed it before it built.
- `cargo plugframe doctor` takes `--aax-sdk <folder>`, as `aax` does, where it found the AAX SDK by `AAX_SDK_DIR` alone.
- `cargo plugframe` says that two files have the same name where one of `resources` has that of another file in the bundle, in place of the system's `File exists`.

## [0.4.0] - 2026-12-27

Upgrading from 0.3:

- Move every `plugframe` crate and `cargo-plugframe` to 0.4 together: `cargo plugframe aax` builds the C++ of the `plugframe-glue` the plugin depends on, which stops the build under a `cargo-plugframe` older than 0.4. The templates' CI and start guides install `cargo-plugframe` `~0.4` and plughost-cli 0.7.0, and a project made from either template depends on `"0.4"`.
- Match the `TrashError` of `plugframe_ui::dialogs::trash`, with a wildcard arm, where code took a `String`: `TrashError::Cancelled` is the user's no, which needs no message, and `to_string()` gives the text of any other.
- Add a wildcard arm to a `match` on `MousePhase`.
- Where `save` or `restore` tests for `StateKind::Project`, test for `StateKind::Preset` instead, as `if kind == StateKind::Preset { … } else { … }`: a CLAP host's duplicate comes as `StateKind::Duplicate`, and holds what a project does.
- Let `restore` take a project's bytes under `StateKind::Preset`, and leave aside what a preset does not hold: a .pst in Logic Pro and an .rpl in REAPER come so, where they came as `StateKind::Project`.
- Give `Plugin::tail` as `Tail::None` for a plugin with nothing in, neither audio, a key, an auxiliary input nor notes and MIDI, that does fall silent by itself: its default there is now `Tail::Infinite`.
- Look at the names given to `Parameter::with_group`: a `/` in one now makes a group within a group in VST3 hosts, as `EQ/Low`, and an empty step, as in `EQ//Low` or `/Low`, stops the build.
- Take `multi-mono = true` out of `[package.metadata.plugframe.aax]` for an effect that takes notes and MIDI and is to stay out of multi-mono: the key did nothing for it, and now offers it there.
- Join a path outside the plugin's folder yourself, where code gave `support_folder::path` an absolute one or one with `..`: it now gives an error for them.
- In a test that compares all a `testing::RecordingHost` recorded of an applied preset or settings, expect `HostEdit::StartGroup` before the edits and `HostEdit::FinishGroup` after them.
- Add an `egui::Slider` and make its edits with `EditorContext` in an editor that wants the slider as it was: plugframe-ui's now takes a double-click as a reset to the default, and the wheel.

### Added

- `Event::live` says whether the user plays a note or a MIDI message now, as on a keyboard, rather than the host from its timeline: VST3 and CLAP hosts tell a plugin, and are told of the events it sends.
- AU: an instrument says it supports the music device calls that start and stop notes (`kMusicDeviceProperty_SupportsStartStopNote`), which a host asks before it uses them.
- `StateKind::Duplicate` says that a state is of a copy the host is making of an instance, as of a track duplicated, which a plugin that keeps an identity of its own in a project drops there; CLAP hosts alone tell it.
- AU: a plugin of a mono layout that sets `Plugin::PROCESSOR_PER_CHANNEL` processes a stream of more channels than it has a layout for with a processor for each, as on a stereo track in Audacity, which sets the channels without asking for those the plugin takes, where the unit refuses such a stream otherwise.
- `Parameter::read_only` makes a parameter that hosts and the editor show and only the processor sets, with `Block::show`: VST3, CLAP and AU hosts read it, and AAX, whose hosts have none, leaves it out.
- VST3: hosts find the parameter that shows a plugin's gain reduction by its function, `Function::GainReduction`, and its mix of dry and wet, its switch that sets the parameters at random and a panner's position, by `Function::DryWetMix`, `Randomize`, `PannerX`, `PannerY` and `PannerZ`.
- `Parameter::hidden` makes a parameter that hosts neither show nor set, only the plugin's editor, presets and states: an edit of it tells the host that the plugin's state changed.
- `Parameter::wrapping` tells VST3, CLAP and AAX hosts that a parameter's most value lies next to its least, as an angle's or a phase's.
- `Parameter::with_interval` keeps a continuous parameter's values on multiples of an interval, as every 0.5 dB, for the processor, the text and the editor, while hosts have it continuous.
- `Parameter::reversed` makes a control that runs from the most value to the least, as a threshold's that lowers as it is turned up, in VST3 and AAX hosts and in the editor; CLAP and AU hosts, which take plain values, have the range as it is.
- AAX: `Parameter::with_ring` says how the lights around a control surface's knob show a value, as from the centre out for a gain's boost or cut, by a `Ring`.
- `Transport` gives more of what hosts say: the position in seconds (`seconds`); CLAP's loop in seconds (`loop_seconds`); the bar's number in CLAP and AAX (`bar_number`); a count of samples that a loop does not turn back in VST3 and CLAP (`steady_position`); VST3's system time (`system_time`); and Pro Tools' selection, click, record button and film count (`selection`, `metronome`, `record_enabled`, `feet_frames`, a `FeetFrames`).
- `Scale` and `Chord` say in which key and on which chord a host is: `Transport::scale` gives Pro Tools' key signature, `Transport::chord` the chord of a VST3 host's chord track, and `Message::Scale` and `Message::Chord` bring those a VST3 host sends an instrument or another plugin that takes notes as events.
- `EditorContext::request_transport` asks the host to start or stop playing (`TransportRequest`), for a plugin that declares `Plugin::REQUESTS_TRANSPORT`: Pro Tools, VST3 hosts from the SDK 3.8.1 on and CLAP hosts with the draft extension `transport-control` take it.
- `Layout::Ambisonics5`, `Layout::Ambisonics6` and `Layout::Ambisonics7`, ambisonics of the fifth to the seventh order in ACN order and SN3D normalized (AmbiX), their channels `Speaker::Acn0` to `Speaker::Acn63`, in every format; AAX manifests name them `ambisonics5` to `ambisonics7`.
- `Layout::Surround502`, `Surround504`, `Surround704`, `Surround706`, `Surround904`, `Surround906` and `Surround914`, and with the new speakers `Speaker::LeftCenter`, `Speaker::RightCenter` and `Speaker::SurroundCenter`, `Layout::Lcrs`, `Surround60`, `Surround61`, `Surround70Sdds` and `Surround71Sdds`: every format has them but CLAP those of 9.x, whose wide speakers it lacks; AAX manifests name them `"5.0.2"` to `"9.1.4"`, `lcrs`, `"6.0"`, `"6.1"`, `"7.0_sdds"` and `"7.1_sdds"`.
- AU: a host may give a layout AU has no tag for, as 7.0.2 and 5.0.4, by its channels' descriptions, which tell it from another of as many channels; without them, or with those of no layout of the plugin's, it gets the first of as many the plugin lists.
- `Layout::name`, `Speaker::name` and `Speaker::short_name` name a layout and a speaker as hosts do ("5.1", "Left Side Surround", "Lss"), and `Speaker::kind` tells the speakers at the listener's height, above it, the low-frequency effects and ambisonic components apart, a `SpeakerKind`.
- CLAP: a plugin with audio ports lists its layouts, or its pairs of them, by name ("5.1", "Mono to Stereo") for hosts that let the user choose one, through `clap.audio-ports-config` and `clap.audio-ports-config-info/1`.
- AU: `[package.metadata.plugframe.au] kind` builds a unit of another kind than the plugin's, `effect` for a `midi-controlled-effect`, which then gets no MIDI, as for a plugin that took none in an earlier version and whose sessions find it as an effect, and `generator` for an `instrument` that takes no notes and MIDI, as a tone or noise source.
- AU: a host maps MIDI messages to the parameters of a plugin that takes notes and MIDI, or has the unit learn the next one, through Apple's parameter MIDI mapping properties (`kAudioUnitProperty_AllParameterMIDIMappings` and those beside it): a message moves its parameter at its frame, as automation does, still reaches the plugin, and a project keeps the mappings.
- AU: `Parameter::for_experts` sets a parameter apart for expert users, which hosts that show a simpler view leave out there.
- AU: `Parameter::with_dependents` names the parameters that change as another does, as those a macro moves, which hosts then read again when it changes.
- AU: `Plugin::OVERVIEW` names the parameters that say most of the plugin, which hosts with room for a few show, as in a mixer's strip.
- `plugframe::units` has the sums between decibels and gains (`db_to_gain`, `gain_to_db`) and between MIDI keys and hertz (`key_to_hz`, `hz_to_key`).
- `plugframe::text` has pairs of functions for `Parameter::with_text` that write a value and read what a user types: hertz and kilohertz, a pan, a ratio, a percentage and a note, whose octaves may count from another middle C.
- `Plugin::NOTE_EXPRESSIONS` names the note expressions a VST3 host lists for a plugin's notes, each a `NoteExpressionLane` with a name, a unit and a default of the plugin's choice: some of the seven every plugin lists without it, and the plugin's own, which come as `Expression::Custom` and may be a note's own value of a parameter.
- `rpn::RpnReader` joins the controllers that set a registered or an assignable parameter number (RPN, NRPN), as a pitch bend's range, into one `Rpn`.
- `mpe::Mpe` turns the MPE that CLAP, AU and AAX hosts send as plain MIDI into each note's tuning, pressure and brightness, as VST3 hosts give them, in the zones the host or the plugin sets; `Plugin::MPE` tells CLAP and AU hosts that a plugin reads it.
- `voices::VoiceAllocator` says which of a synthesizer's voices plays which note: it takes a voice for a note past them, ends notes by id or key, holds those the sustain pedal does and follows a polyphony setting.
- `Plugin::voices` says how many voices a plugin plays now, as a polyphony setting leaves it, and `Notice::Voices` that it changed: CLAP hosts read it, where they read `Plugin::VOICES` alone.
- `Plugin::OVERLAPPING_NOTES` tells CLAP hosts that a plugin plays a key again while an earlier note of it sounds, telling the two apart by `Note::id`; an event of the host's for several notes, as a choke of a channel, then reaches each of them.
- AAX: `MeterKind::GainChange` meters a gain that goes up or down, from the middle of the host's meter, `MeterKind::Phase` the correlation of two channels, and `Meter::without_decay` makes a meter that shows each value as it comes, without the fall a host gives its meters.
- AAX: `Track::instance_group` tells which instances are one multi-mono insert's, by a number they share and no other instance has while they live.
- `HostNotifier::call_on_main_thread` has the host's main thread call the plugin's `Plugin::on_main_thread`, from any thread, the audio thread too, and with no editor open, with a context that edits the parameters and asks the host as an editor's does; `TestHost::call_main_thread` makes the call in a test.
- An auxiliary bus may be on from the start in a VST3 host, where it is off until the user routes it (`AuxBus::on_from_start`), and be told a VST3 host as one of control voltages (`AuxBus::control_voltage`), and `Plugin::aux_name` names an auxiliary bus as the plugin runs, which `Notice::AuxNames` tells VST3, CLAP and AU hosts of.
- A plugin learns more of its host: `Host::language`, the language Pro Tools 2024.3 and later shows itself in, `Host::middle_c_octave`, the octave a CLAP host with the draft extension `octave-number` writes middle C with, and through `Plugin::set_project` a `Project` with the session's file in Pro Tools and the instance's place in the project in CLAP hosts with the draft extension `project-location`; `TestHost::with_project` tells one in a test.
- `plugframe::handover` hands the audio thread a value it cannot copy, as a sample or an impulse response loaded while it plays, and takes back what it is done with, so that nothing is allocated or freed there.
- `Block::editor_open` tells a processor whether an editor of the instance is open, so that it may leave out what only an editor shows, as a spectrum; `TestHost::set_editor_open` and `BlockBuilder::with_editor_open` say so in a test.
- `Smoothed::fill` writes a slice of the next values, one a sample, and `Smoothed::skip` moves on by so many samples and gives the value it comes to, as for a coefficient worked out once a block.
- `Block::input_silent` says whether every sample of the main input is 0 in a block, so that a processor that holds no sound may leave out its work.
- cargo-plugframe: `[package.metadata.plugframe.aax]` keys say more of the plugin's AudioSuite plugin: `multi-input-only`, `continuous-only`, `preview`, `preview-without-analysis`, `reverse`, `destination-track`, `dither` and `whole-track`, which reads the track past the clip's end for the latency, and `clip-suffix`, `analyze-label` and `render-label`, for the rendered clip's name and the window's buttons.
- `EditorContext::request_render` and `HostEdits::request_render`: an editor asks the host to render the clips selected, which Pro Tools does for the plugin's AudioSuite plugin while its window is open; `testing::RecordingHost` records it as `HostEdit::Render`.
- `Setup::preview` and `Analysis::set_preview`: whether the host renders and analyses for the user to listen, as Pro Tools' Preview of an AudioSuite plugin does, and not for a clip that stays; `TestHost::with_preview` sets an instance up so.
- `Function::EqualizerBypass` and `Function::DynamicsBypass`: the switches that take the plugin's equalizer or its dynamics out, which control surfaces have a button for in AAX and which list the plugin in that category too.
- `Plugin::equalizer_band`, with `EqualizerBand`, `BandKind` and `BandState`: the kind of an equalizer's band and whether it is in, which AAX control surfaces show by their lamps.
- `Plugin::noise_floor` and `Notice::NoiseFloor`: the level of the noise the plugin makes by itself, below which Pro Tools' Dynamic Plug-In Processing takes a track as silent and rests its plugins.
- AAX: the host is told the least size of the plugin's window, the editor's resize limits' or its size without any.
- cargo-plugframe: `passes-audio = true` under `[package.metadata.plugframe.aax]` says the plugin's output is always its input, as a meter's, and has Pro Tools route the audio past it.
- cargo-plugframe: `show-in-menus = false` under `[package.metadata.plugframe.aax]` leaves a version kept for old sessions alone out of Pro Tools' menus.
- `EditorContext::together` makes edits of several parameters at one time, as an XY pad's two values, which a VST3 host may undo as one; `HostEdits::start_group` and `finish_group` tell a host.
- `EditorContext::request_open_editor` asks the host to show the plugin's editor, as from `Plugin::on_main_thread` while it is closed, which VST3 and CLAP hosts may do, and `EditorContext::request_sidechain` and `request_aux` ask it to turn the key input or an auxiliary bus on or off, which VST3 hosts may do.
- `HostNotifier::start_progress` has a VST3 host show the progress of a task that takes long, as of samples a plugin reads after a project opened, from any thread but the audio one, with or without an editor: a `Progress` of a `ProgressKind`, finished as it is dropped; `TestHost::progresses` gives a test those that run.
- `EditorContext::hover` tells the host which parameter's control the pointer is on, for an editor of another toolkit than plugframe-ui, over `HostEdits::hovered`; a test's `RecordingHost` records it as `HostEdit::Hovered`.
- plugframe-ui: `Frame::control_of_several` tells the host of a control that sets several parameters at once, as an XY pad: Pro Tools takes its own clicks on it for all of them. An editor of another toolkit offers it the mouse with `EditorContext::offer_mouse_on_several`, over `HostEdits::mouse_on_several`.
- plugframe-ui: `Frame::drag_files` drags files out of the editor, as a MIDI or an audio file the plugin made, for the user to drop on a host's track or in a folder; a test takes them with `Frame::take_dragged_files`.
- `Plugin::URL`, `EMAIL`, `MANUAL_URL` and `SUPPORT_URL` give hosts the addresses of the plugin's page, its maker, its manual and its support page: VST3 hosts read the first two, CLAP hosts all but the e-mail address.
- `Preset::with_creator`, `with_description` and `with_tags` say who made a factory preset, what it is for and by which instrument, style and character (`PresetTag`) a host's browser finds it: CLAP hosts read them through preset discovery, VST3 hosts as the attributes of the program (`getProgramInfo`).
- cargo-plugframe: `bundle` writes the VST3's `moduleinfo.json`, by which a host knows the plugin without loading it, and carries the pictures of its editor that `[package.metadata.plugframe.vst3.snapshots]` names; for it, the command opens the library it built and asks its factory.
- cargo-plugframe: `presets` writes the factory presets as `.vstpreset` files, and on macOS as `.aupreset` files, for the plugin's installer to copy to where hosts look.
- cargo-plugframe: `replaces` on a layout of `[package.metadata.plugframe.aax.layouts]` lists older plugins' inserts, whose instances Pro Tools gives to the plugin, and `Plugin::adopt_state` gets the chunks they saved.
- AU: `[[package.metadata.plugframe.au.replaces]]` lists the older units and VST2 plugins whose place a unit takes, with their parameters, for hosts that move their users' sessions, and `Plugin::adopt_state` gets the data of a class info that holds no state of plugframe's.
- cargo-plugframe: `doctor` names the tools the commands need for a package's formats, whether each is there and how to get it, and fails where one is missing.
- cargo-plugframe: `validate-aax` runs a program of yours, named by `--aax-validator` or `AAX_VALIDATOR`, on the AAX bundle, and fails where it does.
- AU: `[package.metadata.plugframe.au] icon` gives a plugin's Audio Unit an icon, an .icns file, for the hosts that show one.
- AU: `Track::instance_name` gives the name a host gives the instance, by which the user tells several of the plugin apart.
- A plugin that sends notes and MIDI may have up to 16 MIDI outputs, which `Plugin::MIDI_OUTPUTS` names and hosts show each as a port of its own; `Event::output` says which one an event goes to, and `BlockBuilder::with_midi_outputs` gives a test's block several.
- A plugin may play the orchestral articulations of MIDI 2.0's profile M2-123-UM: `Note::articulation` says how a note is to be played, or a note off how it ends, as VST3 hosts give it a plugin with `Plugin::ARTICULATIONS` and CLAP and AU hosts in MIDI 2.0's notes, `Plugin::articulations` tells VST3 hosts which the plugin has, `Notice::Articulations` that they changed, and `plugframe::articulation` finds the nearest to one it has not; what a plugin sends carries them to VST3 and AU hosts.
- plugframe-ui: the pointer takes every shape egui asks for, as a crosshair, a one-way arrow at an edge or none at all (`egui::CursorIcon::None`), where it was the arrow for all but a hand, a text's and four arrows.
- plugframe-ui: `Frame::lock_pointer` hides the pointer and holds it where it is while a drag goes on, so that a plugin's own knob turns on past the edge of the screen, and `Frame::asked_pointer_lock` tells a test; `Response::drag_motion` is the drag's movement with or without it.
- plugframe-ui: `Frame::drag` and `Frame::wheel` give a knob a plugin draws itself the movement the slider has: a drag's, a tenth with Shift, ⌘ or Ctrl held, with the pointer held in its place, and the wheel's in notches; `Frame::with_wheel` gives a detached frame a turn of the wheel.
- plugframe-ui: `widgets::xy_pad` sets two parameters at once by a dot on a pad, with the slider's fine drags, double-click and wheel, told to the host as one control of both.
- plugframe-ui: `widgets::LevelMeter` shows a level in dBFS as a bar, standing or lying, that rises at once and falls evenly, with a line that holds the last peak, and asks for frames only while it moves.
- plugframe-ui: `widgets::Keyboard` is a piano's keyboard that gives the keys played on it with the pointer (`KeyPlayed`), with their velocity, and shows the notes that sound.

### Changed

- The new `VoiceAllocator::new` limits its voice count to 1 through 65,536.
- plugframe-ui: editors on Windows take touch: a finger drags a control as the mouse does, where only taps reached the editor, held still it opens the host's menu of a parameter's control as a click of the secondary button does, and two fingers give egui's zoom and pan gestures.
- The glue's C ABI is `plugframe_glue_abi_21`: the glue's C++ and Rust of one version go together, as before.
- AAX: a version whose output has fewer channels than its input, as stereo in and mono out, has no bypass, which Pro Tools then does not offer and a session or the editor leaves off, where bypassing it kept the input's first channels alone.
- plugframe-ui: `dialogs::trash` gives a `dialogs::TrashError`, which tells a user's no from a file the system did not move, where it gave a `String`; its `to_string()` gives that text.
- `support_folder::path` gives an error of the kind `InvalidInput` for an entry or a name that leads out of the plugin's folder, as an absolute path or one with `..`, where it gave that path: join such a path yourself.
- `MousePhase` may gain phases: a `match` on it needs a wildcard arm.
- VST3: each note a plugin sends reaches the host under an id of the range VST3 leaves to plugins, and what the plugin sends of the note, and the note's end where plugframe ends it, under the same, whether the plugin gave the note an id or not, where the plugin's own id went out and could be that of a note of the host's; an expression, poly pressure or a note off without an id goes out for each note playing of its key.
- VST3: a plugin with `Plugin::GAIN_REDUCTION_METER` shows its gain reduction in the hosts that read PreSonus' `IGainReductionInfo`, as REAPER, where only Pro Tools showed it.
- CLAP: a plugin with `Plugin::GAIN_REDUCTION_METER` shows its gain reduction in the hosts that read the draft extension `gain-adjustment-metering`, as REAPER, where they showed none.
- AU: a note a host starts through an instrument's music device calls at a pitch between two keys reaches the plugin with the fraction as the note's `Expression::Tuning`, where the pitch was rounded to the key.
- AU: a preset a host loads into an instance it opened from a project, as a .pst in Logic Pro, comes as `StateKind::Preset`, in a project's bytes, and leaves the parameters excluded from presets as they are, where it came as `StateKind::Project`: a plugin that keeps more in a project than in a preset leaves the rest of such bytes aside.
- CLAP: a duplicate's state comes as `StateKind::Duplicate`, not `Project`: a plugin whose `save` or `restore` tests for `Project` tests for `Preset` instead, or a duplicate loses what a project keeps.
- VST3: a .vstpreset the host loads or saves with the file's path and no state type, as Cubase does from the plug-in's header, is a preset's (`StateKind::Preset`), and leaves the bypass and the parameters excluded from presets as they are, where it came as a project's and brought them.
- VST3 and CLAP: a preset REAPER loads, as an .rpl, is a preset's (`StateKind::Preset`), in a project's bytes, and leaves the bypass and the parameters excluded from presets as they are, where it came as a project's: a plugin that keeps more in a project than in a preset leaves the rest of such bytes aside.
- A block that plays from the position the last one started at follows on from it until the host has moved the position from a block to the next, as Audacity's VST3 host never does, where each such block started over (`Block::starts_over`) and a plugin with a latency played from silence in every one.
- VST3: a group named by a path, as `EQ/Low`, is a unit named Low within one named EQ, where it was one unit named by the whole path; the numbers of the other groups' units stay.
- `Parameter::with_group` fails the build for a path with an empty step, as `EQ//Low` or `/Low`: name each step, or leave out the slash.
- plugframe's own work on a block follows the channels and buses the plugin has, where it was that of the most a plugin may have: for a stereo effect in blocks of 16 frames it takes less than half the time.
- VST3: a host that gives 9.1.6 as the ITU arrangement, left and right of centre in the wides' place, now gets it, each channel at its place, where the plugin refused it; 9.0.4, 9.0.6 and 9.1.4 come in either arrangement too.
- AAX: an effect that takes notes and MIDI runs in multi-mono where its manifest says `multi-mono = true`, where the key did nothing for it: take the key out to stay out of multi-mono.
- AU: a parameter in `Hz`, `dB`, `ms`, `s` or `%` has Apple's own unit where a host may write its values itself without losing any of the text (`Parameter::with_unit`), so that a host shows and reads it as its own, where every unit was a custom one.
- AU: a host that asks for a parameter's name in few characters gets its short name (`Parameter::with_short_name`), and a group's name is cut to as many, where it got no name of the parameter and the group's whole.
- AU: hosts hear that a parameter excluded from presets is left out of them, and that a continuous one takes values finer than a controller's steps.
- AU: hosts draw a parameter of a `Range::Skewed` with a factor of 1/2, 2, 1/3 or 3 along its curve, where they drew it along a line.
- AU: a continuous parameter follows a ramp the host schedules in steps of 32 frames or, where renders are longer than 512, of a sixteenth of one, and hosts hear that it can, where it took the ramp's first and last value alone.
- CLAP: a host that reads the draft extension `mini-curve-display` draws the curves a plugin lists in `Plugin::CURVES`, and is told as the parameters or the state change them, where it had none.
- AU: a host reads the frequency response of a plugin with a `CurveKind::Equalizer` in `Plugin::CURVES` (`kAudioUnitProperty_FrequencyResponse`), where the unit had none.
- VST3 and CLAP: a silent output is marked as silent, so that a host may leave out what follows it.
- AAX: a MIDI effect says its audio passes unchanged, so that Pro Tools routes the audio past it, where it went through the plugin.
- VST3: a host takes the changes a factory preset or settings make in the editor (`EditorContext::apply_preset`, `apply_settings`) as made at one time, and may undo them as one, where each was an edit of its own; `testing::RecordingHost` records them between a `HostEdit::StartGroup` and a `FinishGroup`, which a test that compares all it recorded of an applied preset sees.
- plugframe-ui: Pro Tools, and a CLAP host with the draft extension `param-hovered`, as REAPER 7.80, are told which parameter's control the pointer is on, of the widgets and of a control told of with `Frame::control`.
- plugframe-ui: a slider sets the parameter's default on a double-click, moves by a tenth with Shift held, or ⌘, on Windows and Linux Ctrl, the pointer hidden and held in its place, and turns with the wheel, where a double-click left it at the pointer and the key and the wheel did nothing; an editor that wants the old one adds an `egui::Slider` and makes the edits with `EditorContext`.
- plugframe-ui: on macOS egui hears whether a mouse wheel, a trackpad's fingers or the momentum after them scroll, and where the gesture starts and ends, so that a `ScrollArea` stretches past its end under the fingers and springs back, where it stopped there.
- The templates' CI and start guides install plughost-cli 0.7.0, whose `check` also loads a generator's AU.

### Fixed

- AAX toggle controls and processing agree when a host sends a value between the two switch positions.
- CLAP keeps overlapping notes addressable by ID for tuning and release across blocks, ends a displaced note when the table fills and reserves room for All Sound Off during a full panic.
- AAX analysis plugins requesting transport control now declare it to the host.
- Failed preset exports and VST3 or CLAP builds preserve the previous output, escape Windows device names and reject conflicting resources or incomplete PNG snapshots.
- Bar position and number advance when a split block crosses a bar with a known time signature.
- Modulation at the first frame after restoring state reaches the processor without carrying over earlier modulation.
- All Sound Off and All Notes Off clear held notes and VST3 note IDs on the addressed output channel.
- On Linux, a refused file drag keeps the active drag protected until it ends.
- The keyboard reports every tap in a frame, including a second press of the same key.
- AU rejects an invalid replacement MIDI mapping table without clearing existing mappings, and toggles mapped to Note Off switch on release.
- VST3 hosts using `IEditControllerHostEditing` can reselect the current factory preset after restoring state and detect a rejected selection.
- Read-only parameters with a step interval now notify hosts only when their displayed step changes.
- Frequency input rejects a kilohertz value that overflows when converted to hertz.
- plugframe-ui: on Windows, an editor larger than the host's view it is in goes on drawing and leaves the host's thread free, where Windows asked it to paint without end and its timers stopped.
- plugframe-ui: on Windows, an editor follows the scale of the monitor the host's window is moved to, its size and text with it, where it kept the scale of the monitor it opened on.
- plugframe-ui: a popup opened as a mouse button is pressed closes on the next press outside it, as one opened by a click does, where a press in the host's window left it open.
- AAX: a changed latency reaches the processing while Pro Tools' delay compensation is off too, where the processor kept the earlier one.
- AAX: an insert whose plugin has a latency at its defaults shows it to Pro Tools from the start, as the descriptions declare it at 48 kHz, where the host learned it only once the instance was made.
- AAX on Windows: the editor opens in a window of its own size on a screen scaled past 100%, and follows the scale Pro Tools gives as its window moves to another screen, where the window was given the size at 100%.
- VST3: a plugin gets the ids below 0 of the notes it takes, and the expressions of those notes, as after another plugin that sends notes, where the ids and the expressions were dropped.
- CLAP: a host that asks whether a plugin takes a surround port's speakers hears of those of its auxiliary buses too, where only its main buses' counted.
- AU: each note a host starts through an instrument's music device calls has an id of its own, by which the host ends it and the plugin gets it, where two notes whose pitches round to one key ended together and key 0's id was one no note may have.
- AAX: a host older than Pro Tools 2023.3 is asked for its timecode only as its transport's version has it, where the render call asked it past its transport's end, which could crash it.
- Of two notes of one key on a channel that a plugin sends with ids of their own, the one left playing ends after a reset, as the bypass switches or as another processor takes over, where ending the other left it playing on.
- VST3, CLAP, AU and AAX: a host reads the parameters' names again as a state or a preset it sets changes one (`Plugin::parameter_name`), before any block is processed too, where it did only once the plugin told it.
- `Plugin::tail`'s default is `Tail::Infinite` for a plugin without an audio input, a key input, an auxiliary input, notes and MIDI, as a tone generator, where it was `Tail::None`, by which a host may stop processing the plugin, which then fell silent.
- AU: in a hot reload build, a host may dispose of the unit as it hears an edit of the plugin's, where the shell went on using what that freed.
- plugframe-ui: on Linux, an editor opens in a host whose environment sets `EGL_PLATFORM` to another windowing system than X11, as `wayland`, where it crashed the host.
- plugframe-ui: the host's gesture of a slider ends as Esc or another mouse button ends the drag, where it stayed open.

## [0.3.9] - 2026-12-24

### Added

- plugframe-ui: an editor in a host's view takes the keys it names, with their modifiers, with `Frame::take_shortcut`, as Esc to close a panel, while the host keeps the others, as the space bar; `Frame::take_keys` still takes every key, and `Frame::asked_shortcuts` tests which were named.

### Changed

- `Block::bypassed` follows the output in VST3, CLAP and AU too, as it did in AAX: it switches the latency after the bypass parameter that `Block::value` reads, which a processor that wants the bypass with its input reads instead.

### Fixed

- VST3, CLAP and AU: the bypass of a plugin with latency switches at its automation once the host has compensated the latency, where it switched the latency too early.
- AU: in Logic Pro, an effect whose Side Chain menu has None gets no key, where it got the track's own signal as one.
- plugframe-ui: an editor draws again as a popup it opened closes, where what the popup changed did not show until something else drew the editor.

## [0.3.8] - 2026-12-24

### Added

- A processor that could not process a block says so with `Block::fail`, and the host gets its format's processing error, in VST3, CLAP, AU and AudioSuite; `testing::TestHost::failed` tells a test of it.
- A plugin gives its parameters' values the texts hosts show from what the instance holds, with `Plugin::parameter_text` and `Plugin::parse_parameter_text`, and tells the host that they changed with `Notice::ParameterTexts`.
- plugframe-ui: a web address an editor opens as egui does, with `Ui::hyperlink` or `Context::open_url`, opens in the user's browser, where it did nothing.
- VST3 and CLAP plugins build and run on Linux x86_64. Ubuntu 26.04 and newer are supported; older releases and other distributions are not kept out, but may have issues.
- VST3 and CLAP: a plugin's editor opens on Linux, in the host's X11 window, which a Wayland desktop shows through XWayland: plugframe-ui draws it with OpenGL, takes Korean and other input methods through IBus or Fcitx, and opens its menus, popups and windows, the desktop's file dialogs through `xdg-desktop-portal`, and an app's window of its own with `EguiEditor::run`; screen readers read it over AT-SPI.
- A toolkit whose windows have threads of their own on Linux asks for the host's main thread with `EditorContext::event_wake`, and takes its events there in `OpenEditor::take_events`.

### Changed

- The glue's C ABI is `plugframe_glue_abi_20`, as it gained the changes kept for the audio, the blocks that fail and the texts the plugin gives: the glue's C++ and Rust of one version go together, as before.
- AU: a render whose processor panics gives the host an error, as VST3 does, where it went on as if the block were right.

### Fixed

- AAX: a control of an insert with up to 31 controls, and the bypass of any insert, keeps the value set last when playback starts, where it could go back to an earlier one after many changes made while Pro Tools did not run the insert.
- plugframe-ui: the first Korean syllable typed into an editor's field in a host on macOS is composed, where its first jamo stayed apart, as `ㅎㅏㄴ` for `한`.

## [0.3.7] - 2026-12-22

### Added

- plugframe-ui: a click on the hot reload badge opens a menu that moves it to another corner of the editor or makes it small, which every plugin's editor then keeps.
- CLAP: the note ports take and give MIDI 2.0, whose values come as the messages of MIDI 1.0 with 16 and 32 bits; the new `Message::NoteController` is a per-note controller that no `Expression` is.
- AU: a unit that takes or sends notes and MIDI does so in MIDI 2.0 event lists too, which bring system exclusive data at its frame, and in MIDI 1.0 for a host without them.
- VST3: a host learns which parameter's control is under the pointer, as Cubase does for its AI Knob: of plugframe-ui's widgets on its own, of a widget the editor draws itself with `Frame::control`, and of an editor of another toolkit with `OpenEditor::parameter_at`.
- VST3: a click of the secondary mouse button on a parameter's control opens the host's menu of the parameter, as for its automation, in the hosts that have one: on plugframe-ui's widgets and on a widget told of with `Frame::control`, unless the click opens a menu of the editor's own. An editor opens it itself with `EditorContext::open_host_menu`.
- AAX: Pro Tools takes its own clicks on a parameter's control, of plugframe-ui's widgets and of those told of with `Frame::control`: ⌃⌥⌘-click opens the menu that enables the parameter's automation, and ⌃⌘-click shows its automation in the Edit window. An editor of another toolkit offers it the mouse with `EditorContext::offer_mouse`.
- AAX: a plugin gives Pro Tools and its control surfaces its equalizer, dynamics and gain reduction curves to draw, listed in `Plugin::CURVES` and computed by `Plugin::curve_values`.
- VST3: a plugin takes the place of older classes, as those of its VST2 version or of one built with another framework, and of their parameters, with `Vst3Plugin::REPLACES`, for a host that looks for a session's missing plugin so.
- VST3 and CLAP: a plugin reads the states of the version it takes the place of, one built with another framework, with `Plugin::adopt_state`, where a state plugframe did not save was refused.

### Changed

- The glue's C ABI is `plugframe_glue_abi_19`, with `PfEditorHost` in the place of `PfResizer`, as it gained the curves, the host's mouse and MIDI 2.0: the glue's C++ and Rust of one version go together, as before.

### Fixed

- VST3: automation takes effect at its frame while the transport plays, whenever the host tells the plugin's controller the same values, where a value could be heard before its frame or an earlier one come back for part of a block.
- AU: a plugin without an editor shows Logic Pro's own controls again, where its window stayed empty since 0.3.6.
- AAX: a gain reduction that is not a number shows as none on Pro Tools' gain reduction meter, as the plugin's other meters show one, where the meter was given NaN.
- plugframe-ui: a slider moves to the primary mouse button alone, where a press of the secondary one, as for a menu, set it to the pointer's place too.

## [0.3.6] - 2026-12-21

### Added

- cargo-plugframe: `--hot-reload` builds the VST3, CLAP, AU or AAX bundle as a development shell that loads the plugin's library where `cargo build` writes it and, as each build writes it again, swaps every instance in the host for one of the new build, which takes the old one's state, set-up and editor. A build that changes the parameters, buses or what else the host keeps of the plugin is not swapped in. A shell keeps the plugin's names and codes, so sessions open with the plugin's release build, and `validate` and `validate-au` refuse it. An editor drawn with plugframe-ui shows in a corner which build it runs and why a build was not swapped in.
- A plugin can rename its parameters as it runs, as for macros named after what the user assigned them: `Plugin::parameter_name` gives the name hosts show in place of a parameter's name and short name, and `Notice::ParameterNames` through the `HostNotifier` has the host read the names again. VST3 hosts are told that the titles changed, CLAP hosts to rescan the parameters' info and AU hosts that the parameter list changed, and an AAX plugin renames its parameters in Pro Tools. The parameters' ids, which sessions save them by, stay.

### Changed

- plugframe-ui: a slider takes the keyboard focus while it is dragged, so that a screen reader follows it, and gives it back as it is released, so that the host's shortcuts, its Space among them, reach the host again. On macOS a slider with the focus, as Tab gives it, leaves the edit shortcuts (⌘C, ⌘V) to the host's menus, which only a field typed in takes.

### Fixed

- VST3: a processor made for a new latency goes in place even where the processor it follows panics as it is dropped. The new one was left out while the instance gave the host the new latency, so that a host that read it compensated for a latency the processor running did not have.
- An editor that sets a parameter to the value it has from the instance's `ParameterEdits`, before the host was told that value, tells the host the value. The host was told nothing and went on with the value before.
- A plugin whose continuous parameter range has an end that is not finite, or a skewed one an infinite factor, no longer builds, as one whose range cannot map its values does: its values were not numbers.
- A host that gives a most frames per block past 65,536, as a VST3 host may up to `i32::MAX`, has the processor's blocks split at 65,536 frames, which `Setup::max_frames` gives; a host that gives none has it be 1. plugframe allocated buffers as long as the host's most, which could take gigabytes, and a failed allocation stopped the host.
- A playback position near either end of the 64-bit range no longer overflows as plugframe moves the transport on or compares it with the last block's end, which panicked in a debug build and could take a block as a jump.
- A parameter id longer than 65,535 bytes, which a saved state cannot hold, stops the plugin's build. A saved state cut such an id's length short, so that the state read back as ended early; `state::encode`, which takes parameters no build checked, leaves such a parameter out and logs it. A plugin's own state of 4 GiB or more is logged and left out of the state, where its length was cut short and part of it read back as the whole.
- CLAP: a plugin with a finite tail and no latency asks the host to process it until its input has been quiet for the tail, and one with a latency is not let sleep. A plugin that takes notes is still let sleep only once its output is quiet, as its release after the last note and notes the sustain pedal holds sound past the tail. A host could let a plugin sleep as its output fell quiet, as an echo's does between its repeats, and that started the processor over and lost the rest of its tail; a latency could do the same to the delayed signal.
- CLAP: a parameter's modulation stays through a reset, as through a sleep the host starts, where it went back to 0 though the host, which tells an amount only as it changes, went on showing it: a plugin played unmodulated after its host let it sleep. A state taken back still ends it.
- CLAP: activation at a sample rate below 1 Hz or not finite, or for blocks of no frames, fails, as VST3's set-up does, where the plugin was set up with it and processed NaN.
- CLAP: a parameter's name, group and value text, an auxiliary bus's name and a remote controls page's names that are longer than the host's buffer are cut before the character that does not fit, where they could be cut inside it and reach the host as invalid UTF-8.
- VST3 and CLAP: a host's state stream longer than any state plugframe saves, 2 GiB in VST3 and 8 GiB in CLAP, is refused as it is read, where it was read whole into memory however long it was.
- VST3: a plugin that panics making or dropping a processor leaves the component able to turn processing on again, restore a state and update its latency, where every such call after failed.
- VST3 and CLAP: a host that asks whether it may resize the editor, or for its resize hints, within a resize the editor requests as it opens is given the editor's limits. The editor's opening panicked, so that Bitwig Studio, which asks so as a view on macOS takes the screen's scale, lost a CLAP plugin as it opened its window, and a VST3 host was given an error.
- AAX: Pro Tools asking for the editor's size within a resize the editor requests as it opens is given the size asked for, where it was given 0 × 0.
- VST3: an editor rectangle whose sides are further apart than `i32` reaches, or a size that would place them so, is taken at its ends, where the arithmetic overflowed.
- AU and AAX: a processor that cannot be made again for a new latency, or for a new AudioSuite pass, leaves the one there processing, which ends the notes it left playing only once another takes its place. The glue dropped it first, so the plugin processed nothing until the host set it up again, and AU told the host the new latency all the same. The glue's C ABI is `plugframe_glue_abi_18`, as it gained `plugframe_restart_for_latency`: the glue's C++ and Rust of one version go together, as before.
- AU: a host's time signature numerator or playback position that is not finite or past the range of an integer is left unsaid, where casting it was undefined behavior.
- AU: a host that asks for the unit's view off the main thread no longer has the plugin make its editor there, which `Plugin::editor` promises it is not: the unit answers from what the main thread found, and says it has a view before the main thread asked.
- AU: the timer calls the host's property listeners without the lock the unit's disposal takes, so that a host that disposes of the unit on another thread while a listener waits for that thread no longer deadlocks.
- plugframe-ui on macOS: an editor field typed in no longer takes ⌘C, ⌘V, ⌘X and ⌘A once a host control in the same window has the keyboard; the typing ends there, as it does on Windows when the host takes the keyboard back, and goes on when the window comes back to the front.
- cargo-plugframe: `au` and `aax` build a package whose version has a pre-release or build metadata, as `1.0.0-beta.1`, with its numbers alone, which CMake's `project` takes, where the build failed after cargo's; and they refuse a version past what an AU's and an AAX plugin's version holds, a minor version or a patch past 255 or a major version past 65,535, which ran into the number beside it.
- cargo-plugframe: `au` builds a package without a `description`, which Cargo has optional, with the plugin's name as the AU's description, where CMake stopped for the description it lacked.
- cargo-plugframe: `validate-au` removes the copy it installs in `~/Library/Audio/Plug-Ins/Components` when recoding or signing it fails, where the copy stayed, with the release's codes if recoding had not happened, for hosts to find in place of the release.
- cargo-plugframe: a `[package.metadata.plugframe]` `name` that is not a file name on every system, with a path separator, `..`, a character Windows refuses or a name Windows keeps for a device (`CON`, `NUL`, `COM1`), or that starts with a dot, which hides the bundle on macOS, is refused with an error saying so. The bundles' paths join it, so such a name failed later with an unclear error, and an absolute one had the build remove a folder of that path outside `target/bundles`.
- The README's third-party notices name the AccessKit macOS adapter that `plugframe-ui` has a copy of, and the Chromium license part of it carries, which a tool that gathers notices from the dependencies leaves out.
- AU and AAX: a parameter's name or short name longer than the 255 bytes the glue gives it is cut between characters, where hosts were given an empty name.
- AAX continuous controls count both endpoints. A control surface could land on a different value from a typed setting at the same step.
- AAX inserts with up to 31 controls receive automation with the corresponding audio. A change could reach the previous buffer when the host prepared automation ahead of rendering.
- On AAX audio inserts the bypass crossfade follows the sound at the automation point. Effects with latency could switch early by their full delay.
- On macOS, `cargo plugframe aax` sets the minimum system version in `Info.plist` to the version the AAX binary requires. The SDK's template could declare an older version.
- Each published crate, `plugframe`, `plugframe-clap`, `plugframe-vst3`, `plugframe-glue`, `plugframe-ui` and `cargo-plugframe`, carries the texts of the MIT and Apache-2.0 licenses it is offered under, which its package on crates.io lacked.

## [0.3.5] - 2026-12-20

### Added

- The editor's widgets are in the platform's accessibility tree: VoiceOver on macOS and Narrator on Windows read the controls and fields of a `plugframe-ui` editor and act on them, as do the tools that work a screen through the accessibility API. The tree is built only while a screen reader or such a tool asks for it.
- `Parameter::with_modulation` and `Parameter::modulatable`: a CLAP host may modulate the parameter, adding an amount to its value without changing it. The processor's blocks read the value with the amount added (`Block::plain`, `normalized` and `value`) and `Block::unmodulated` reads it without; a modulation within a block splits it as a change does, and the amount goes back to 0 as processing is set up, after a reset and after a state is taken back. A parameter that changes the latency does not build modulatable. `testing::TestHost::modulate_at` modulates a parameter in a plugin's tests.
- `Parameter::with_text_of`, with `Values`: a parameter's text and parse that read the plugin's other parameter values, for a parameter whose meaning or unit follows another's. `Parameter::text_in`, `text_with_unit_in` and `parse_in` read them in the values `Parameters::values` and `EditorContext::values` give; every format and the editor's widgets ask with the values as they are, and `text`, `text_with_unit` and `parse` read the other parameters at their defaults.
- `Plugin::SCANS_CLIPS` and `Processor::scan_clip`: a plugin's processor looks over each clip an AAX processing AudioSuite plugin renders before rendering it, to measure the clip's level or statistics and process it from its first sample with them, with Render alone.
- `Plugin::head`: how far ahead of its input a processor sounds, using its latency as lookahead. An AAX AudioSuite render of the analysis plugin, or of a processing plugin the manifest turns handles off for, starts that far ahead of the selection, keeping the sound ahead of a clip's first sample, as an insert plays it.
- `EditorContext::request_analysis` and `HostEdits::request_analysis`: an editor asks the host to analyse the clips selected without rendering them, which Pro Tools does for the analysis AudioSuite plugin while its window is open.
- `Analysis::end_analysis`: an analysis AudioSuite run's analysis ended and its renders come next, so that an analysis hands its results to the same run's processing: before the run's first render, and again before a render that follows a clip analysed since, where a host analyses and renders by turns.
- The AAX manifest's `analysis-required = true`: Pro Tools runs the analysis AudioSuite plugin's analysis before each render, its window then offering Render alone.
- `Transport::scrubbing` and `Transport::with_scrubbing`: whether Pro Tools scrubs or shuttles, which an AAX insert's blocks now say, telling a scrub apart from playback without a position.
- `Host` and `Plugin::set_host`: the host an instance runs in, its name and version as its format tells them, from VST3's host application, CLAP's host, an AU host's identifier where the host sets it, as Logic does, and Pro Tools' host name. `TestHost::with_host_info` tells a plugin under test.
- `Track::uid`, `Track::index`, `Track::index_namespace` and `Track::slot`, with the `TrackSlot` enum: the track's identifier, its place among the host's tracks of its kind and where on it the instance is, as VST3 hosts tell them. As they take part in `Track`'s equality, a track that moves to another place is another `Track`.
- `Transport::pre_roll` and `Transport::with_pre_roll`: whether the host plays its pre-roll, as a CLAP host says with `IS_WITHIN_PRE_ROLL`; `None` in the other formats.
- `Setup::offline_edit`: whether the host processes with the instance offline as an edit, as Cubase's and Nuendo's Direct Offline Processing does a clip, which VST3 hosts say by setting the I/O mode to offline processing (`setIoMode`) before setting processing up. Cubase's Export, Render in Place and Freeze, which process offline without it, are not offline edits, so a plugin can tell them apart. Always `false` in CLAP, AU and AAX. `testing::TestHost::with_offline_edit` sets it in a plugin's tests.

### Changed

- The glue's C ABI is `plugframe_glue_abi_17`, as it gained the host, the track, the scrub, the analysis's end and request, the head and the clip scan: the glue's C++ and Rust of one version go together, as before.
- The templates' CI and start guides install plughost-cli 0.5.0, whose `check` measures `reset` on a fresh instance, edits each parameter in turn until a saved state restores one, and passes a continuous parameter that reads back on a grid as coarse as 128 steps, which plughost's changelog lists.

### Fixed

- AAX: `cargo plugframe aax` builds on Windows with Rust 1.100 and newer. Their standard library needs `synchronization.lib`, which the glue did not link, so a plugin without a `plugframe-ui` editor failed to link, with `__imp_WakeByAddressSingle` unresolved.
- AAX: an insert that Pro Tools switches to offline processing, for Commit, an offline bounce or Freeze, sets its processing up again in that mode, so its `Setup::mode` is `ProcessMode::Offline` and the host is told the latency `Plugin::latency` gives offline; back in real time, its set-up and latency are real time's again. Where Pro Tools tells of the switch off its main thread, the glue switches at its timer's next tick, the blocks until then in the mode before, and logs that it did. The mode reached the blocks alone before, and the processor and latency stayed real time's.
- AU: a unit reads and takes back its state through `kAudioUnitProperty_ClassInfoFromDocument`, which Logic and REAPER set first as they open a project, duplicate a track or undo, as through the class info, restored as `StateKind::Project`. The unit refused the property, and the hosts set the class info again.
- AU: a stereo auxiliary input also takes mono, which the processor gets on both channels, and a mono one stereo, which it gets as the two channels' mean. Logic sets every input of an insert to the track's channels and left a unit that refused them uninitialized and silent, as a plugin with a stereo `AUX_INPUTS` bus on a mono track.
- macOS editor: it opens in hosts built with an SDK older than macOS 10.14's, as Audacity 3.7 is. Metal compiled its shaders at the language version of the host's SDK, below 2.1 for those hosts, which does not compile them, and the host showed its generic interface instead; the shaders are now compiled at version 2.1, and a compile error is logged.
- macOS editor: a choice in its menus takes effect in a host's modal window, as Audacity's effect dialog is. AppKit sent the item's action only to a target that works when modal, which the menus' target did not say it did, so the menu opened and a choice changed nothing.
- AAX: the plugin hears of the track's name as Pro Tools tells it, before the restore as Pro Tools opens a session, so that `Plugin::restore` knows the track. The name reached `Plugin::set_track` at the next tick of the glue's timer, up to a second after the restore.
- CLAP: a transport event within a block splits it there, the part from it with that transport, starting over where the position jumps or playback starts, as a parameter change splits a block, sharing its most splits; one at the block's first frame is the block's transport. The adapter read only the transport the process call gives at the block's start.

## [0.3.4] - 2026-12-16

### Added

- `Plugin::METERS` and `Processor::meters`: up to 16 meters the plugin shows the host besides the gain reduction's, each a `Meter` of a name and a `MeterKind` (input, output, a compressor's or a limiter's gain reduction, an expander's or a gate's, analysis, other), their values written after each block, the most of a block's parts heard. AAX shows them in Pro Tools' meters on the insert and in the mixer; VST3, CLAP and AU hosts show none. `testing::TestHost::meters` reads them in a plugin's tests.
- `Layout::Surround702` (7.0.2), `Layout::Surround716` (7.1.6) and `Layout::Ambisonics1` to `Ambisonics4`, ambisonics of the first to the fourth order in ACN order and SN3D normalized (AmbiX), their channels `Speaker::Acn0` to `Acn24`, in every format: VST3 as `k70_2`, `k71_6` and `kAmbi1stOrderACN` and on, CLAP as surround ports and ambisonic ports (the `ambisonic` extension), AU as `Logic_Atmos_7_1_6` and `HOA_ACN_SN3D`, AAX as the stems of the same names, whose ids the manifest gives by `"7.0.2"`, `"7.1.6"` and `ambisonics1` to `ambisonics4` in `[package.metadata.plugframe.aax.layouts]`. Core Audio has no tag for 7.0.2: an AU host gives it as nine channels without one, which an AU takes as the first of the plugin's layouts of nine channels, as it takes any element without a tag by its channels. A layout has up to 25 channels.
- `Plugin::set_track` tells the instance the track the host has it on, on the main thread, as the track changes and, in CLAP, as the instance is set up: a `Track` of its name from VST3 (`IInfoListener`), CLAP (`track-info`), AU (the context name) and AAX hosts, its colour from VST3 and CLAP hosts, and its `TrackKind`, a return track, a bus or the master, from CLAP hosts.
- CLAP: `ClapPlugin::REMOTE_CONTROLS` lists pages of up to eight parameters, each a `RemoteControls` of a name, an optional section and the parameters' ids, which a host maps its controller's knobs to (`remote-controls`), as Bitwig Studio does. A page of more than eight ids, or of an id of no parameter, does not build; a plugin without pages offers no remote controls, as before.
- `Parameter::with_function` gives a parameter a `Function` hosts find it by. `Function::LowLatencyMode` is a switch to lower latency, a `Range::Toggle` with `Automation::ChangesLatency`, which a VST3 host finds as `LowLatencyMode` (`IParameterFunctionName`) and Cubase and Nuendo turn on while they record with Constrain Delay Compensation. A function on a parameter it does not fit, or on two parameters, does not build.
- `Plugin::STATE_VERSION` versions the bytes `Plugin::save` gives, and `Plugin::migrate` takes the bytes of an earlier version to the plugin's own before `check_state`, `restore` and `state_matches` see them, on every path that takes a state back. A state of a higher version than the plugin's, saved by a newer version of it, is refused with `state::StateError::NewerPluginVersion`. A plugin that leaves the version at 0 saves the state it did; one that raises it saves a state of a new format version, which `state::decode` reads with `Saved::plugin_version` and plugframe 0.3.3 and earlier refuse.
- `cargo-plugframe`: `[package.metadata.plugframe.aax] disable-handles = true` renders the processing AudioSuite plugin's clips without handles, each ending the plugin's tail after the selection. A plugin whose manifest does not say so renders with the handles Pro Tools is set to.
- `Parameter::choices` gives the labels of a `Range::Choice` or a `Range::SlottedChoice`, and `None` for another range: a menu of a slotted choice's choices made from it lists them alone, where one made from `bounds` listed the last again for each slot left.

### Changed

- The docs of `Analysis`, `Notice::State`, `Plugin::save` and `Transport::position` say what Pro Tools does: its Render does not analyse first, it takes a state that `Plugin::state_matches` finds unchanged as no change, neither lighting Compare nor asking to save the session, and its half-speed playback gives a position that moves twice as fast as the timeline.
- `ring::Writer::write` is `#[must_use]`: a call that leaves out whether the block fit, and so drops a block that did not without a word, warns.
- `cargo-plugframe`: `validate` and `validate-au` refuse `--features` and `--locked`, which they took and ignored, as they refuse `--release`: they build nothing of the package.

### Fixed

- `plugframe-ui`: `dialogs::save_path` adds its `extension` to a name without it, in the macOS save panel and the Windows save dialog alike, and so asks before replacing the file of that name. It returned the name as typed, so a caller that added the extension after saved over a file of that name without asking. A path it returns ends in the extension, on macOS in its type's own spelling where the panel adds it, as `jpeg` for `jpg`; a caller that adds the extension only when the path lacks it needs no change, and one that adds it always now adds it twice. On macOS the panel saves no other type: a suggested name that ends in another type's extension, as `x.txt`, is offered with this one in its place, and an `extension` of more than one part, as `tar.gz`, which names no type, is not added; the Windows dialog adds this one after it, as `x.txt.csv`, but leaves such a name as it is for an `extension` of more than one part, as `tar.gz`.
- AAX: a processing AudioSuite plugin with a tail renders in place with handles longer than 0 seconds, Pro Tools' default of 2 seconds among them. Since 0.2.1 it lengthened its output by the tail, which Pro Tools took as the handles' range stretched: the rendered clip moved ahead and lost its first sound, and showed only part of the tail. With handles it no longer lengthens its render: the rendered clip has the selection's place and length, and the tail goes on into the handle after it, which dragging the clip's end shows, and into a selection that takes in the empty space after the clip. With handles of 0 seconds, its clips no longer end the tail after the selection; `disable-handles = true` in the manifest has them do so again, Pro Tools then rendering without handles.
- AAX: a processing AudioSuite plugin with a key input gives its processor the key the user picks in the AudioSuite window, as `Block::key`, in step with the clip; it gave none. The glue's `plugframe_render` takes whether the render has a key, and `PfClipReader`'s `read` a buffer for it, which the glue's C ABI marks as `plugframe_glue_abi_16`: the glue's C++ and Rust of one version go together, as before.
- `cargo-plugframe`: `cargo plugframe --help` prints the usage, and a command it does not know gives it, rather than the error for a missing plugin package; a workspace of several plugin packages gets an error asking for `-p` rather than that error. The VST3 validator is built in a folder of its pinned commit, `target/vst3sdk/<commit>`, so a cargo-plugframe that pins another commit builds it again rather than running the one built before; a CI cache of `target/vst3sdk/build` needs the new path, as `target/vst3sdk/*/build/bin/Release/validator`.
- `plugframe-ui`: on Windows, `dialogs::trash` takes a relative path to the Recycle Bin too, and asks before deleting for good a file the Recycle Bin cannot take, as one on a drive without one; it deleted such a file without a word and returned `Ok`. A user who has Windows confirm every delete is asked before a move to the Recycle Bin too. Call it from `Frame::after`, as the other dialogs that wait for the user.
- `state::decode` refuses bytes too short to hold a state's start, an empty state among them, with `StateError::NotPlugframe`, as other bytes that are no state; it gave `StateError::Truncated`.
- `Parameter::parse` reads a toggle's and a choice's text with the unit after it too, as it reads a number's: `"On dB"` is on for a toggle whose unit is dB.
- AAX: a block while Pro Tools scrubs or shuttles has no position, and follows on from the one before. Pro Tools says it plays then and gives each block the position 0, so every block started over (`Block::starts_over`), and a processor that resets as a block starts over, and the bypass's delay line, were emptied for as long as the scrub lasted; now only the block the scrub starts at starts over.
- `plugframe-ui`: `Frame::fit_size` leaves out the header Pro Tools shows above an editor narrower than its window, where Pro Tools puts the editor a point off the window's middle, as on Windows at 200%. Since 0.3.1 it counted the header as the editor's room there, so an editor zoomed to fit the screen went off its bottom edge.

## [0.3.3] - 2026-12-15

### Changed

- The templates' CI and start guides install plughost-cli 0.4.2, whose `check` writes every automatable parameter, past the first 32, and passes a plugframe slotted choice, and warns of output after the tail, of a difference between block sizes and of an editor's size by thresholds of its own, which plughost's changelog lists.
- The templates' CI runs on pushes to `main` and on pull requests, no longer twice for a pull request's branch, and keeps the format validators `cargo plugframe validate` builds between runs. The instrument template uses the effect template's workflow, which its start guide copies in.

### Fixed

- `audit::allocator_calls` counts the calls made on its own thread alone, as it says. Tests that counted at the same time on other threads, as `cargo test` runs them, added their calls to it.

## [0.3.2] - 2026-12-14

### Added

- `Plugin::DEFAULT_BUSES` names the pair of main layouts a host that does not choose one starts the plugin in, as REAPER does in CLAP: a surround plugin can start in surround, and one without stereo in another layout than its first. A pair the plugin does not take does not build.
- AAX: an effect's pair of `BUSES` of another layout in than out, as mono in and stereo out, is a version of its own where `[package.metadata.plugframe.aax.layouts]` names it, input first, as `"mono-stereo" = { insert = "<id>" }`: Pro Tools offers it on a track of the input's layout, which is of the output's after it. A pair is an insert only, without AudioSuite or multi-mono. A manifest that names no pair describes the versions it did.
- AAX: `[package.metadata.plugframe.aax] group-pages = true` adds control surface pages by the parameters' groups to the page table, of 5, 6, 8 and 16 controls, the sizes Avid asks for: each group from a page of its own and the parameters of none as one more, a group longer than a page going on over the next, and the master bypass on the last page. A plugin whose manifest does not say so has the page table it had.
- `Range::SlottedChoice` is a choice in a set count of slots, so that choices added in a later version move no saved value or automation of the earlier ones. VST3, CLAP and AAX hosts get it as steps rather than a list, and a value a host sets in a slot left reads as the last choice; a host that lists a parameter's steps lists the last choice again for each slot left. AU hosts save plain values, which choices added later do not move, so an AU lists its choices alone, in a menu, with automation stepping from one to the next as a choice's does.
- Auxiliary buses: `Plugin::AUX_INPUTS` and `Plugin::AUX_OUTPUTS` list up to 8 auxiliary inputs and 8 auxiliary outputs beside the main buses and the key, each an `AuxBus` of a name and a fixed layout. The processor reads an auxiliary input with `Block::aux_input` and writes an auxiliary output with `Block::aux_output`, or beside the main channels with `Block::channels_and_aux_outputs`, each `None` where the host does not give it; `testing::TestHost::process_with_aux` and `testing::BlockBuilder::with_aux_inputs` and `with_aux_outputs` give them in tests. Bypassed, the auxiliary outputs crossfade to silence. VST3 hosts get auxiliary buses after the main buses and the key, off until the user routes them; CLAP hosts get ports after the main ports and the key's, which they may turn off; AU hosts get elements after the main elements and the key's, every output element rendered once a cycle; Pro Tools gets each mono or stereo auxiliary output as an auxiliary output stem, and has no auxiliary inputs.

### Changed

- The crates name [plugaudio.org](https://plugaudio.org), the guide to plugframe and plughost, as their homepage.
- `cargo plugframe` refuses `--aax-sdk` with a command other than `aax`, as it refuses any argument a command does not take, where it ignored it. Its usage gives `validate` and `validate-au` without `--release`, which they refuse.

### Fixed

- `ring::Writer::write` refuses a block whose channels are not all as long, returning false, where it panicked on the audio thread when a later channel was shorter than the first.
- AAX: the master bypass is a switch of two steps, which Pro Tools automates in steps and bypasses on the buffer it gives the step with, as it does Avid's plug-ins, where Pro Tools took it for a continuous parameter, drew its automation as ramps between breakpoints and bypassed from the first value above off, as early as a buffer after the breakpoint before.
- AAX: the control surface page table escapes a parameter id holding `&`, `<`, `>`, `'` or `"`, which broke the file Pro Tools reads.
- The editor's timer, which brings the frames of an automated parameter, of `redraw_when` and of a delayed redraw, asks every 15 ms, where it asked every 16 ms: on Windows within one tick of the system's 15.6 ms timer clock, as at 16 ms it fired on every second tick, about 32 times a second.
- Starting processing moves the processor to the heap at once, where it copied it several times on the stack of the host's thread: a processor of tens of kilobytes, as one holding its engine's buffers in place, overflowed a 512 KB thread such as the one pluginval sets an AU's processing up on.
- On Windows, `plugframe_ui::dialogs::alert` shows its message in the message box, with the detail under it, as on macOS, where the message was the box's title and the detail its only text.
- `cargo plugframe validate-au` without a built Audio Unit says to run `cargo plugframe au` first, where it said `cargo plugframe bundle`, and `cargo plugframe aax` for a package without plugframe-glue names the AAX plugin in its error too.

## [0.3.1] - 2026-12-13

### Added

- A VST3 plugin that takes notes and MIDI tells a host that turns MPE into note expressions, as Cubase and plughost do, which takes each gesture (`INoteExpressionPhysicalUIMapping`): the pitch bend the tuning, CC74 the brightness and the pressure the pressure, which it lists as a note expression of its own (`Expression::Pressure`). Each note of an MPE controller bends on its own. plughost takes VST3's own note expressions alone and passes the pressure on as channel pressure.

### Changed

- `cargo plugframe bundle` builds the VST3 and CLAP library without `plugframe-glue`'s C ABI, which the bundles take nothing of: they export the formats' four entry points alone, where they exported the glue's `plugframe_*` functions besides. Both `cargo-plugframe` and `plugframe-glue` of this release are needed for it; either of 0.3.0 keeps the exports as they were.
- `cargo plugframe au`, and `cargo plugframe aax` on macOS, take the local symbols out of a release build's binary with `strip -x` before signing it, as cargo's `strip` profile setting does not reach a library CMake links; a development build keeps them for a debugger. The AAX binary on macOS exports the ACF entry points alone, where it exported the Rust library's symbols too, and names the AAX SDK's files from `AAX_SDK` on.
- The VST3 and CLAP binary on macOS is named by the bundle's name, in place of the path cargo built the library at.
- `cargo plugframe` builds write the paths of the sources from `.` for the workspace and from `cargo` for cargo's home folder on, in place of the folders of the machine that builds: a release build everywhere, a development build where the code names them, as in a panic's location, leaving its debug information to a debugger. The `--remap-path-prefix` flags go before the user's `CARGO_ENCODED_RUSTFLAGS` or `RUSTFLAGS`, and otherwise after the configuration's `build.rustflags`; a configuration that sets `target.<triple>.rustflags` takes the place of these, as of every `build.rustflags`.
- The templates' CI and start guides install plughost-cli 0.4.0, whose `check` also checks a plugin without audio buses, such as a MIDI effect, by the events it sends.

### Fixed

- An AU editor fills its host's window on macOS. `Frame::fit_size` measured the host's window before it showed, a placeholder at the bottom of the screen, and gave the editor little room, so an editor that fits it shrank and stayed in the window's bottom left corner. A window yet to show now counts as at the top left of the screen, and all of a host's window left larger than the editor is the editor's to grow into.
- A VST3 plugin shows in Cubase. Its factory gives its class info in UTF-16 too (`IPluginFactory3`), and says so; Cubase listed no plugin of a factory that did not, though it scanned it.
- `cargo plugframe validate` builds the VST3 validator with Xcode versions that build for macOS 12.0 and later alone, for macOS 12.0, where the VST3 SDK asked for macOS 10.13 and CMake stopped.
- An AU takes a state whose element names a host keyed by something other than text, leaving those names out. It answered such a state with an error after the plugin had taken it, and its parameters kept their old values.
- A VST3 plugin whose latency changes while processing is active, by a parameter, a factory preset, a restored state or `Notice::Latency`, makes a processor with the new latency before it tells the host, as the AU plugin does, which takes over as the next process call starts. REAPER reads the new latency without setting processing up again, so it compensated for one the processor did not have, and a render was off by the difference. The new processor starts as at the start of processing, without the old one's delay lines, tails or voices; the notes a MIDI output left playing end as it starts, and the host's notes and controllers start over, as when processing starts. `Plugin::processor` is called on the main thread while processing runs; an `Err` from it keeps the processor there and the latency the host was told.

## [0.3.0] - 2026-12-12

Upgrading from 0.2:

- Move every `plugframe` crate and `cargo-plugframe` to 0.3 together: `cargo plugframe aax` builds the C++ of the `plugframe-glue` the plugin depends on, which stops the build under a `cargo-plugframe` older than 0.3. The templates' CI and start guides install `cargo-plugframe` `~0.3`, and a project made from either template depends on `"0.3"`.
- A `match` on `Range`, `Automation`, `Role`, `ProcessMode`, `StateKind`, `Tail` or `StateError`, or on `plugframe-ui`'s `Item` or `PopupsClosed`, needs a wildcard arm: a plugin that keeps its own bytes in a project alone, as by `match kind { StateKind::Project => …, StateKind::Preset => … }`, writes `if kind == StateKind::Project { … } else { … }`, and one that names each `ProcessMode` or `Role` adds `_ =>` with what it does for a mode or a role it does not know.
- Make `Transport`, `TimeSignature`, `Timecode`, `FrameRate`, `Saved` and `ParentWindow` with `new` and their `with_*` builders, and read them with the accessor of each field's name: `Transport::new().with_playing(true).with_position(Some(0))` where a test wrote `Transport { playing: true, position: Some(0), ..Transport::default() }`, and `transport.tempo()` where it read `transport.tempo`; `Transport::new()` is the stopped transport `Transport::default()` gives. `TimeSignature::new(6, 8)`, `Timecode::new(rate, start)` and `FrameRate::new(30).with_pulled_down(true).with_drop_frame(true)` make the others, and `ParentWindow::new(handle)`, which is `unsafe` as the handle must be a live view the editor is opened in on the main thread, and `handle()` take the tuple field's place. `Saved::values` and `Saved::plugin` read a decoded state, and `into_parts` takes both. `Settings::from_values` makes settings of ids and values, `iter` gives each id and value and `into_values` takes them, where code read or wrote `settings.values`; their text, `to_text` and `from_text`, is as it was, with `-inf` for a value of −∞.
- Read a `Parameter` with the accessor of each property's name, `parameter.name()` where code read `parameter.name`; make it with `new` and its `with_*` builders as before. `name`, `short_name`, `unit` and `group` give a `&str` borrowed from the parameter, and `Parameters::info`, `Parameters::by_id` and `EditorContext::parameter` a `&Parameter` borrowed from the parameters, where each gave a `'static` one: keep the `Parameter` itself, which is `Copy`, or the id, which `id()` still gives as `&'static str`, where code kept the borrow.
- Give each factory preset an id, which never changes: `Preset::new("warm", "Warm", &[…])` where a plugin wrote `Preset::new("Warm", &[…])`, read with `id()`, `name()` and `values()`; `name()` gives a `&str` borrowed from the preset, where `preset.name` was `'static`: keep the `Preset`, which is `Copy`, or its `id()`. Two presets of one id stop the build, as two of one name do, and so does an id that is empty or holds a nul. `HostEdit::PresetApplied` holds the preset's id.
- Make `ResizeLimits` with `ResizeLimits::new(min, max)` and `with_aspect_ratio(across, down)`, each `None` for limits no size keeps, and read them with `min()`, `max()` and `aspect_ratio()`, where code wrote or read the fields.
- Make an editor's context, as a test or a window of the editor's own does, with `EditorContext::new(parameters, host)`, without the `ResetRequest` it took; a test of `reset_processor` uses `TestHost::editor_context`. Make a block for a test of code that takes one with `testing::BlockBuilder` where it called `Block::new`, and match `TestHost::take_back`'s `testing::TakenBack`, with a wildcard arm, where it matched `testing::Restored`.
- Take `Worker::spawn`'s `io::Result` with `?` where a plugin starts its worker: `Plugin::processor` gives the error to the host as its `PluginError`, and a processor's own constructor that starts one passes it on to there.
- Give `EguiEditor::with_scaling` and `Frame::with_scaling` a zoom range both finite and above 0, its least no more than its most: they panic on another. A zoom from a state needs no check: `with_zoom` keeps the editor's zoom for one that is not finite and above 0.
- Pass `None` as the new first argument of `plugframe_ui::dialogs::open_path` and `open_paths` for the folder the system chose, or the folder to open on, as `save_path` takes it.

### Added

- `Range::Tapered`, a range along a taper of the plugin's own: a `Taper` of a pair of functions between the normalized and the plain value, or of `Segment`s of the control, each linear or logarithmic, as a level whose scale changes along its fader. `with_negative_infinity` puts −∞ at normalized 0, as a level falling to silence: the processor reads `f64::NEG_INFINITY`, its text is `-inf`, `parse` takes `-inf` and `-∞`, and VST3, CLAP, AU and AAX hosts are given the taper's least, which they give back as −∞, in `f32` as AU and AAX hosts keep it too, as they give back the most. `with_top_label` names the most value, as "Auto" or "Brickwall" at a control's end, which CLAP and AAX hosts and `plugframe-ui`'s widgets show without the unit, as `Parameter::text_with_unit` gives it. `Settings` keeps a value of −∞, and `Smoothed` jumps to and from a target that is not finite rather than ramping to NaN.
- `plugframe-ui`: `dialogs::open_path` and `dialogs::open_paths` open on the folder they are given, as `save_path` does.
- `testing::BlockBuilder`, which makes a block for a test of code of a processor that takes one.

### Changed

- `Range`, `Automation`, `Role`, `ProcessMode`, `StateKind`, `Tail` and `StateError`, and `plugframe-ui`'s `Item` and `PopupsClosed`, are `#[non_exhaustive]`, so that a later 0.3 release may add a variant.
- `Transport`, `TimeSignature`, `Timecode`, `FrameRate`, `Saved`, `Settings` and `ParentWindow` keep their fields private, so that a later 0.3 release may add one.
- `Parameter` and `Preset` keep their fields private, so that a later 0.3 release may add one, and so may hold their names elsewhere than in a `'static` text. `Parameters::info`, `Parameters::by_id` and `EditorContext::parameter` give a parameter borrowed from the parameters.
- A factory preset has an id, which hosts know it by in place of its name, so that a preset renamed or translated is the same preset: a CLAP host's load key is the id, a preset the editor applies is found among the factory presets by its id, and `RecordingHost` records the id. A CLAP load key that is no preset's id is taken as a name, as plugframe 0.2 keyed a preset, so that a session saved with 0.2 opens the same preset.
- `ResizeLimits` keeps its fields private, and refuses limits no size keeps: a least above its most, below 0 or infinite, a size that is not a number, and an aspect ratio with a side of 0 or that no size within the limits has, which made `constrain` panic and a size of 0, infinite or not a number in the editor's edges and in a CLAP host's aspect ratio.
- `plugframe-ui`: `EguiEditor::with_scaling` and `Frame::with_scaling` panic on a zoom range that is not finite and above 0 or whose least is above its most, where the editor went on with limits or a size that were not numbers. `EguiEditor::with_zoom` and `Frame::with_zoom` keep the zoom the editor has for a zoom that is not finite and above 0, as a damaged state may give, and `Frame::set_zoom` and `Frame::scale_to` ask for nothing for one.
- `Worker::spawn` returns an `io::Result`: the system's error where it starts no thread, and `InvalidInput` for a name with a nul, where it panicked.
- `ParentWindow::new` is `unsafe`: an editor opens in the handle as a live view, which safe code could not promise.
- `FrameRate`'s drop-frame flag is read with `drop_frame()` and set with `with_drop_frame`.
- The templates' CI and start guides install plughost-cli 0.3.2, whose `check` adds its determinism and block automation items.

### Removed

- `ResetRequest` and `Bypassable` are no part of plugframe's API any more, and `Block::new` and its `with_*` builders are private to plugframe, so that a block and its context may change in a 0.3 release: a test makes a block with `testing::BlockBuilder`. `testing::Restored` is now `testing::TakenBack`, of the testing module's own.
- `Parameter`'s `format` and `parse` fields, which no accessor replaces: `Parameter::text` and `Parameter::parse` call the functions `with_text` gave.

### Fixed

- AAX: the state chunk the host asks for is the one its size was given for: a chunk of another size, as of a size asked for on another thread meanwhile, is refused rather than written past, and the cache of it is held with a lock.
- AAX: Pro Tools' most is the parameter's most. Pro Tools keeps a normalized value in steps of 1/(2³² − 1) and gives the most back a step below 1, so a plugin read 11.999999992 for a gain whose most is 12 and missed a value it tells apart only at the most, as ∞:1 at a ratio's end. A value the host gives within a step and a half of the parameter's is taken as that value given back, and any other as `f32` holds it, as a JUCE plugin takes it, in what the plugin reads and what Pro Tools shows alike.
- AU: an instance the host disposes of off the main thread frees the plugin, its editor and what it shares with the editor on the main thread, without waiting for it.
- `plugframe-ui` on Windows: `dialogs::save_path` given a folder the dialog refuses opens where it would without one, where it returned `None` without asking.
- `plugframe-ui` on Windows: popups and native menus open where the editor shows their control in a host that gives the editor a scale of its own, other than its monitor's DPI; they were placed at the window's DPI.
- `plugframe-ui`: `Frame::fit_size` gives a size in a host window smaller than the editor, as REAPER's opens before it grows around the editor or as the user makes it, cutting the editor, where it gave `None` and a zoom asked for meanwhile was not fitted to the screen.

## [0.2.2] - 2026-12-10

### Added

- Notes and MIDI as a block holds them: `Event`, `Message`, `Note`, `NoteExpression` and `Expression`, and `EventBuffer`, room for a block's events made before processing, which gives them in order and never allocates after: at most `MAX_BLOCK_EVENTS` events and `MAX_BLOCK_SYSEX` bytes of system exclusive data, past which an event is dropped and counted. `Events` reads them.
- `Plugin::BUSES` lists the pairs of main input and output layouts a plugin takes (`Buses`), so that an effect may take mono in and stereo out, an instrument has an output without an input (`Buses::instrument`), and a MIDI effect has no audio (`Buses::NONE`). A plugin that lists none takes its `LAYOUTS` the same in and out, as before; one whose pairs disagree on having an input or an output, that lists a pair twice, that lists `Buses::NONE` beside others or without both taking and sending MIDI, or that takes a key input (`SIDECHAIN`) with `Buses::NONE` does not build. `Setup::input` gives the main input's layout. `Plugin::MIDI_INPUT` and `Plugin::MIDI_OUTPUT` say whether the plugin takes and sends notes and MIDI, and `Plugin::VOICES` how many voices it plays, for a host that shows it. `testing::TestHost::with_buses` sets the pair a test processes with.
- A plugin that takes notes and MIDI gets the host's in each block (`Block::events`, in order, at their offsets from the block's first frame, in the part of a block split at the host's automation they fall in), and one that sends them gives the host its own (`Block::send`), without allocating. A plugin whose input's layout is not its output's reads the input from `Block::input`, its channels starting silent; a block's length is `Block::frames` without channels too, as a MIDI effect's.
- The bypass of a plugin with notes and MIDI: the processor keeps running and its events are not heard; a MIDI effect passes the host's events on, delayed by its latency; an instrument fades to silence; a MIDI-controlled effect passes its audio on as an effect does. The host's events waiting to pass on share the room of a block's output. As the bypass switches, and after a reset, the output first ends the notes the plugin left playing; a note held through the plugin plays on as the transport starts or jumps, but one whose note off was still waiting to pass on in the bypass's delay ends at the block's start. An input of another layout than the output's is bypassed as a mono input to every channel, or else channel by channel.
- `Block::with_frames`, `with_input`, `with_events` and `with_output`, for a test that builds a block itself; `Bypassable::process_frames`, `push_event`, `hold_input`, `output_events`, `dropped_events`, `with_events` and `with_input_channels`, for one that runs the bypass itself.
- CLAP: instruments, MIDI effects and effects that take notes. The audio ports follow the plugin's pair of layouts (`Plugin::BUSES`): an instrument has no main input, its key's port coming first, a MIDI effect has no audio port and is processed all the same, for as many frames as the host says, and the ports are processed in place only where the input's layout is the output's. A host configuring the ports may choose any of the plugin's pairs, and one naming a single main port leaves the other as it is; a MIDI effect, which has no port to configure, offers no configurable audio ports. A plugin that takes notes has a note input, which takes CLAP's note events and MIDI's, system exclusive data included but not MIDI's other system messages: a choke reaches the plugin as a note off of velocity 0, a note off or choke of no key or channel, as a host's "all notes off", or of a note id alone, as a note off for each note the plugin holds that it names, a choke of no key and no note id, as a host's panic or stop, then as MIDI's All Sound Off (controller 120) on each channel it names, all 16 where it names none, and an expression of no key or channel, as one of every note of a channel or of a note id alone, as one for each note the plugin holds that it names. While a note is held the host is asked not to let the plugin sleep. One that sends notes has a note output, which gives notes and expressions as CLAP's note events, and controllers, channel pressure, pitch bend, program changes and system exclusive data as MIDI's, after the editor's edits in each block; a note ends with its note off, without CLAP's note end. The plugin lists the feature of its kind, `instrument`, `note-effect` or `audio-effect`, and a plugin with `Plugin::VOICES` tells the host its voices.
- `testing::TestHost::process_events` processes a block of so many frames with the host's events and an input apart from the channels, and gives what the plugin sent; `set_mode` processes the next blocks in another mode than the one processing was set up in, as a host that bounces while it plays does.
- AU: a plugin built as an instrument is a music device (`aumu`, listed under Synthesizer), one built as a MIDI effect a MIDI processor (`aumi`, under MIDI), and one built as an effect that takes notes and MIDI a music effect (`aumf`). The host's MIDI events reach the plugin at their offsets in the render, its system exclusive messages at the render's start, and an instrument also gets the notes the host starts and stops through the music device calls; the unit takes MIDI 1.0 alone, and offers hosts no MIDI 2.0 event lists. A plugin that sends notes and MIDI has one MIDI output, which the host takes them from at their offsets, each message in packets of its own of 256 bytes at most, a longer system exclusive message in parts: Logic Pro reads no more of a packet, and each packet as one message. The unit's elements take the plugin's `BUSES`: an effect's input may have another layout than its output's, an instrument has no input element, its key coming in on the only one, and a MIDI effect's output is silent.
- AAX: a plugin built as an instrument has versions whose input stem is their output's, the input not given to the plugin: Pro Tools lists no instrument without one; one built as a MIDI effect is listed among the MIDI effects too, its audio passing through in each layout the manifest names. A plugin that takes notes and MIDI has a MIDI input of its own, whose events reach it at their offsets in the buffer, system exclusive messages whole, and one that sends them has a MIDI output; neither runs in multi-mono. Pro Tools takes notes, pitch bend, polyphonic and channel pressure, bank select (controller 0) and program changes from a plugin's MIDI output, and no other message.
- `cargo-plugframe`: `[package.metadata.plugframe] kind` builds the AU and the AAX plugin as an `effect` (the kind of a manifest that names none), a `midi-controlled-effect`, an `instrument` or a `midi-effect`, which must be the kind the plugin's buses and MIDI make it: a bundle of another kind does not load. `validate-au` has auval check the unit of that kind's type, and `aax.category` takes `sw-generators`, `hw-generators` and `midi-effect` too. An instrument's AAX layouts name its outputs; an instrument and a MIDI effect have no AudioSuite plugin, and their manifest gives no `audiosuite` ids and no `analysis`.
- `cargo-plugframe`: `[package.metadata.plugframe.aax] multi-mono = false` keeps Pro Tools from offering the plugin in multi-mono, an instance a channel of a track of more than one. A plugin whose manifest does not say so is offered in multi-mono as before.
- `plugframe-ui`: `Frame::waker` gives a `Waker`, which a thread other than the editor's, as a decoder's or a network's, keeps and calls (`Waker::wake`) to have the editor's window draw its next frame as soon as its thread is free, rather than when the window next looks for work, up to 16 ms later. It wakes whichever window of the editor is open, and does nothing while none is.
- `plugframe-ui`: `Frame::raw_keys` gives each key the editor's window took since the frame before, as a `RawKey`: its place on the keyboard (W3C `code`, as `"KeyA"`) and what it is under the layout (W3C `key`, as `"ф"` or `"Shift"`), pressed or released, repeated, and the modifiers held. An editor reads a key's place whatever the layout, as for a keyboard played as a piano. `Frame::with_raw_keys` and `RawKey::new` give them to a detached frame in tests.
- `ParameterEdits`, which `Plugin::set_parameter_edits` gives an instance once after `new`, changes its parameters from outside its editor, as a network thread taking a remote's changes or another instance's link does, and tells the host as the editor's edits do, so that its automation, its undo and Pro Tools' Compare record them. Any thread may call it, the audio thread too, without blocking or allocating: `set` and `set_value` put the value in the parameters at once, and `begin`, `end` and `edit` (`begin`, `set`, `end`) mark a gesture, which every clone of the handle shares and which does not nest: an `end` from any clone ends it. The host is told on its main thread soon after, as it is told the plugin's notices, values set meanwhile reaching it as the last of them; a value set outside a gesture reaches it as an edit of its own. A value the host is told while the editor holds a gesture on the same parameter is told in that gesture. After the instance is gone, calls do nothing. Set no values while the instance is made, in `set_parameter_edits` or `initial_values`: a host would record them as the user's. `testing::TestHost::tell_edits` tells a test's `RecordingHost` the edits, as a host's main thread is told them. VST3 hosts are told through the component handler once they give it, CLAP hosts as gesture and value events, AU hosts as their listeners hear of a host's change and its gesture, and AAX hosts as a touch, a value and a release, each with or without the editor open. Whether a host records them is its own: REAPER writes a VST3 plugin's edits in an automation lane only while the plugin's own editor is open.
- `Plugin::preset_state` gives the bytes a factory preset keeps beside its values, as its samples or a macro's links: as a host's preset menu or the editor applies the preset, the plugin takes them back with `restore(bytes, StateKind::Preset)` after the values are set. As the editor applies the preset, a parameter whose value `restore` changes is told the host as an edit of its own.
- `Plugin::check_state` says whether the plugin can take back a state's bytes, asked before the parameters are set on every path that restores: a host's project or preset state, and a factory preset's bytes, whether a host or the editor applies it. A refusal leaves the parameters and the plugin as they are and tells the host the restore failed (`testing::Restored::Nothing`); the editor's preset is not applied. A `restore` that fails after `check_state` passed still leaves the parameters restored, as before. `testing::TestHost`'s `restore`, `take_back` and `apply_preset` ask it too. A VST3 host whose program change the plugin refuses so reads back the program still chosen, and a CLAP host is told the preset it loads so failed to load.
- VST3: a plugin's audio buses are those of its `BUSES`: an instrument has an output bus alone, a MIDI effect no audio bus at all, and an effect may take an input of another layout than its output, as mono in and stereo out. A plugin that takes notes and MIDI has an event input bus, and one that sends them an event output bus. Notes, poly pressure, note expressions (volume, pan, tuning, vibrato, expression and brightness, which the plugin lists for the host's note expression lanes) and system exclusive data reach the processor at their frames; a host's controllers, channel pressure and pitch bend come as the hidden, not automatable parameters the plugin assigns them (`IMidiMapping`), 2,080 of them listed after its own, with ids from 2^31 - 2,080 up, and reach the processor as events in order with the others, never as parameter values; a host that ignores `kIsHidden` lists them. A controller's change is an event only where its value is not the one the plugin last got, each controller starting, and again after a reset, at the value the host reads back before it sets one (the pitch bend's centre, otherwise 0): the point a host holds the value before a change at the frame before it is no event, and a controller the host sends again at its value, as a pedal pressed again, which no parameter change can say, reaches the plugin once. A note on's tuning follows it as the note's tuning expression, where the host gave the note an id. A plugin that takes notes and MIDI one of whose parameters' ids falls among those ids does not build. What the plugin sends reaches the host at its frames, controllers, channel pressure, pitch bend and program changes as MIDI's (`LegacyMIDICCOutEvent`); a note or pressure out of MIDI's range is dropped. No events pass through an event bus the host turned off. A call without audio, or of no frames, still processes the host's events. A plugin that declares none of these has the buses, parameters and processing it had.
- Examples: `synth`, an instrument of 16 voices that plays notes at their frames, by velocity, with pitch bend, each note's volume, pan and tuning expressions, and a release the host's tail covers; and `chords`, a MIDI effect without audio that sends a chord for each note, ends the chord it started whatever the chord is set to by then, and passes other events on. Their READMEs walk through each.
- `template-instrument`, a template to start an instrument from, a sine on 8 voices, with its own start guide and CI workflow, as `template` is for an effect.
- Measurements for a plugin's tests, which give numbers and leave the verdict to the test: `testing::TestHost::render` processes a whole signal as a host's blocks, of lengths taken in turn, with the key, the transport moving on block by block, and the host's parameter changes at the frames of the signal `testing::Change` names; `testing::compare` gives how two outputs differ bit for bit (`Difference`: how many samples, by at most how much, and the first), `testing::settling` how one settles (`Settling`: its non-finite and subnormal samples and the frame from which it is exactly silent), and `testing::measured_latency` the delay at which an output is most like its input, with how alike (`Latency`). `testing::BLOCK_LENGTHS` lists block lengths to compare an output in against one long block, and `testing::SAMPLE_RATES` the sample rates hosts commonly run at.
- `Bypassable::process_span` processes a host block in spans of up to `Bypassable::max_frames` frames, each holding its own key and input (`hold_key`, `hold_input`) from the host's buffers before its output is written, so that a block longer than the most the host announced keeps its key and its input to its end; the block's parameter changes and events, given once before its first span, take effect at their frames, and its output's events are the whole block's.
- `Smoothed::one_pole`, a value that moves toward each target as a one-pole low-pass filter does, keeping e^(−1 / (τ · sample rate)) of what is left each sample for a time constant τ, and settling once within 10^-5 of its target; and `Smoothed::multiplicative`, whose ramps multiply by the same ratio each sample, so that a cutoff or a Q moves evenly in octaves and a gain evenly in decibels, a ramp from or to 0 or below being linear. Both allocate nothing, as `Smoothed::new` does.

### Changed

- The docs of `Setup::mode`, `Block::mode`, `Plugin::latency` and `Plugin::tail` say that a block's mode is the host's for that block and may differ from the set-up's, while the latency and the tail stay the set-up's.
- `plugframe-ui`: egui learns the largest texture the GPU takes (`RawInput::max_texture_side`): 16384 texels a side on Apple silicon and on Direct3D 11 devices of feature level 11, 8192 on those of 10.x, where it took 2048. egui's font atlas may grow past 2048 texels, and an editor's own image larger than that no longer trips egui's debug check.
- `plugframe-ui`: a texture egui sets again at the size it had, as a video's each frame, takes the new image in place, as the editor's copy of it does on Windows, rather than a texture and a copy made anew each time.
- AAX: the plugin's log says so, the first time the host sets an instance up on a thread other than the one it set the first instance up on, and the first time it frees an instance on a thread other than the one it set that instance up on, neither of which Pro Tools does: the plugin's notices, a changed latency or state, may then not reach the host, or reach a freed instance.
- The AU and AAX glue's builds stop, with the command that installs the cargo-plugframe matching the glue, where the cargo-plugframe running passes no plugin kind, or for AAX no multi-mono choice, as cargo-plugframe 0.2.1 and older do: built so, an instrument's or a MIDI effect's bundle was an effect's, which does not load. `cargo plugframe au` and `cargo plugframe aax` pass both for every plugin, effects too.
- `cargo plugframe validate` and `validate-au` run pluginval on macOS with App Nap off, so that its editor tests no longer take several times as long while none of its windows is in front, as in CI or behind a terminal.

### Fixed

- AAX: a plugin without an editor has no GUI and asks Pro Tools for its own view of the parameters (`AAX_eProperty_UsesClientGUI`); its window was empty.
- `EditorContext::begin` and `end` no longer tell the host a gesture's begin twice, or lose its end. Gestures on a parameter that overlap, the context's, its clones', another context's and those of the plugin's `ParameterEdits`, reach the host as one, begun as the first begins and ended as the last ends: an editor that began a gesture on a parameter it already held told the host a second begin. A gesture an instance's editor context leaves open, as when the editor's window closes amid a drag, ends as the last clone of the context is dropped, where the host never heard it end. An end without a begin reaches the host only while it knows of no gesture on the parameter.
- A plugin of many parameters builds: the checks its build makes of its parameters' ids and of its factory presets take a number of steps that grows with how many there are, not with its square, and each is a constant of its own, which the compiler limits apart. A plugin of about 300 parameters or more stopped building with `long_running_const_eval` ("constant evaluation is taking a long time"), and built only with that lint allowed, slowly; 8,192 parameters now build, and presets that list some 190,000 values in all, in the parameters' order, as 96 presets each setting 2,048 parameters. `Plugin::PARAMETERS` and `Plugin::PRESETS` say what was measured. The checks fail on the same inputs with the same errors; a plugin that fails several of them is told of each, not only the first.
- Applying a factory preset, the editor's settings or a saved state, and finding a parameter by its numeric id or its id (`Parameters::index_of`, `by_id`, `index_of_id`), as a VST3 or CLAP host's change on the audio thread does, are faster with many parameters: applying takes a time that grows with the count of the parameters times its logarithm, not with its square, and finding one with the logarithm, not the count itself. With 2,048 parameters, applying a preset that sets each took 16.6 ms and takes 0.17 ms, restoring a state 14.4 ms and 0.32 ms.
- VST3: a preset the editor applies moves the host's program change parameter only when it is a factory preset, its name and its values; one of a factory preset's name and other values moved it to that factory preset.
- `plugframe-ui`: egui's key events carry the key's place on the keyboard (`physical_key`), and keys egui knew but did not get now reach it: Shift, Ctrl, Alt and ⌘ alone, F13 to F35, media, browser and Caps Lock keys among them. On a keyboard of no Latin letters, as a Russian or Greek one, a letter key pressed with Ctrl (⌘ on macOS) is the egui key at its place, so Ctrl-C copies, Ctrl-V pastes and an editor's shortcuts work; such a key was no egui key, and those shortcuts did nothing. Typed as text, alone or with AltGr, such a letter is still no egui key, so it fires no shortcut or hotkey.
- `plugframe-ui`, Windows: a texture Direct3D refuses for now, as while memory is short, fails the frame and is made again from the editor's copy of it in the next; before, the copy was dropped, and a font atlas lost so left the editor showing its background alone until egui sent the whole atlas again. Only a texture Direct3D refuses for good, as one larger than the device takes, is drawn without. A patch of a texture that has neither a texture nor a copy no longer fails the frame.
- `plugframe-ui`, macOS: a texture Metal fails to make is made again in each next frame from the image egui sent, with the patches egui sent since, until it is made; before, the editor drew without it, and dropped its patches, until egui sent the whole image again. An image of no size, or larger than any texture of the GPU, is logged and drawn without, rather than asked of Metal.
- `plugframe-ui`: an editor frame that fails to draw is logged, and waited after, as that frame's own. Before, a frame drawn while a menu or dialog the frame opened waited for the user took the failure as its own and the frame that failed counted as drawn, a failure was left over for the next frame after the editor's update panicked, and the frames skipped while the editor was hidden or a dialog had its state cleared the wait before the next try, so the first failure of the same run was logged again.
- `plugframe-ui`, macOS: a change egui makes to a texture is copied into it by the GPU once the frames still drawing with it are done; the CPU wrote it at once, under up to two frames in flight, so text could show garbled for a frame after egui's font atlas changed.
- `plugframe-ui`, macOS: a panic while the input method talks to an editor's view, as it composes, is logged and the call answered as with no composition, rather than unwinding into AppKit and taking the host down.
- CLAP: an instance being destroyed waits at most a second for a notice it is asking the host to call it for, then logs it and goes on; a host whose `request_callback` waited for its main thread, which destroys the instance, hung.
- AU: an effect's output is never flagged as silence. Where the host fed the unit silence, its render said its output was silent too, so a host could take a tail or the latency's delayed audio for silence, and where the host turned in-place processing off, the output was zeroed.
- AU: a class info whose state the unit refuses, one plugframe did not save or cannot read, leaves the unit's preset name, element names and render quality as they were. The host was told the restore failed, but the unit had taken them from it.
- AU: a changed state (`Notice::State`) reaches the host as the present preset changing too, beside the class info, once no gesture of the plugin's edits is open. Logic Pro, which does not listen to the class info, now marks the project changed, and lights the plugin window's Compare.
- AU: a plugin without an editor names no Cocoa view, so that its host shows its generic view. Logic Pro, told of a view the unit could not make, showed none and waited for it.
- AU: a host that initializes the unit off its main thread is told the latency of the processing it set up on the main thread, as the plugin's other notices are; its listeners were called on the thread that initialized the unit.
- AAX: for a plugin whose tail depends on its layout, a processing AudioSuite render goes on past the selection for the tail of its plugin's layout, and an analysis plugin's render for the longest tail of the plugin's layouts; both took the tail of the layout the clip before was in, and cut the tail short or rendered on too long.
- `cargo plugframe au` and `cargo plugframe aax` build the plugframe-glue a package depends on behind a feature that `--features` turns on; they stopped, saying the package depends on no plugframe-glue.
- The README's and the template's third-party notices name every licence of the egui fonts an editor carries: Hack's (MIT, and the Bitstream Vera License) and that of egui's icons, from emoji-icon-font (MIT), beside the Ubuntu Font Licence; the SIL Open Font License is Noto Emoji's, which egui's `monochrome_emoji_fonts` feature adds.
- AAX: a processing AudioSuite plugin renders its clips in its own layout, where the plugin lists another layout of as many channels before it, as 7.1 before 5.1.2 or 7.1.2 before 5.1.4; it rendered them in that other layout, its channels mapped to the wrong speakers.
- macOS: a VST3 instance that the host frees on a thread other than its main one, as its last release without `terminate` may, is freed with all it holds; the timer that tells the host of its notices kept it until the host quit. An AAX instance freed so no longer leaves that timer's own memory behind.
- A bypassed plugin whose processor writes NaN or infinity outputs its input delayed by the latency, bit for bit: the bypass mixed the processor's output in at a gain of 0, which leaves a NaN or an infinity a NaN. At the crossfade's ends the output is the one side alone.
- A host block longer than the most frames the host announced as processing started keeps its key input, and an input of another layout than the output's, to its end, in VST3, CLAP, AU and AAX and in `testing::TestHost`: the key and the input were held only for the first of those frames, after which a ducker lost its key and a mono-in, stereo-out effect its input. Each part of such a block is held from the host's buffers before its output is written, a key or an input the host gives in an output's buffer among them.
- A block processed while another thread sets processing up or resets it, as a host that processes during either does, is silence: it went out as it came in, neither processed nor delayed by the latency the host compensates for.
- CLAP, macOS: the first process call no longer allocates. The lock the editor's edits are taken under was made on its first use, on the audio thread.

## [0.2.1] - 2026-12-09

### Added

- `Plugin::set_host_notifier` gives the instance a `HostNotifier`, which tells the host, from any thread and without blocking or allocating, that the latency (`Notice::Latency`), the tail (`Notice::Tail`) or the state beside the parameters (`Notice::State`) changed outside the parameters. `testing::TestHost::take_notices` gives the notices a plugin gave, for its tests.

### Changed

- `cargo plugframe au` and `cargo plugframe aax` tell the glue's build cargo-plugframe's version, and the glue's build stops with the command that installs a newer cargo-plugframe when the one running is too old for it or says no version, as cargo-plugframe 0.2.0 does. A project that installs cargo-plugframe 0.2.0, as the 0.2.0 template's CI does, installs `--version ~0.2` instead to build its AU or AAX with this glue.
- The template installs the latest cargo-plugframe 0.2 (`--version ~0.2`), in its README and its CI, so that a newer glue finds the cargo-plugframe it needs.
- The docs of `Plugin::latency`, `Plugin::processor`, `Plugin::tail`, `Tail` and `Plugin::save` say how a latency the plugin's own state changes reaches the host, that a tail does not count the latency, and when to tell the host the state changed.

### Fixed

- cargo-plugframe refuses an AU or AAX code with `'`, `\`, `&`, `<` or `>`, which the AAX build took for another code and which broke the AU's property list, and two AAX plugins of one id, an insert's, an AudioSuite plugin's or the analysis plugin's, which Pro Tools took for one plugin.
- `cargo plugframe au` and `cargo plugframe aax` build the glue the package depends on, where a workspace's other package depends on another plugframe-glue.
- A block's parameter values hold for all its frames, as `Block` says, while the host or the editor changes a parameter on another thread: each block reads them as it starts.
- `Parameter::surface_steps` is at most 2,048 for a stepped parameter too, as it says; the parameter keeps its whole values.
- CLAP: a change of a parameter that changes the latency, from the editor or the host's automation, asks the host to restart the plugin only while it is active and the latency changed, not on every move of the control.
- VST3: output channels without an input, as when the host turns the main input off or gives fewer input channels than output ones, are silence; they held whatever the host left in its buffers.
- VST3: a stepped parameter of more steps than an `i32` holds gives the host one step short of `i32::MAX`, which the host can count one past, where its step count wrapped negative.
- AU: what the plugin tells the host reaches it on the main thread: a changed latency (`kAudioUnitProperty_Latency`, the processor made again there), a changed tail (`kAudioUnitProperty_TailTime`, which the host was never told) and a changed state (a `kAudioUnitProperty_ClassInfo` notification, which marks the project changed).
- AU: a parameter that changes the latency, set on the render thread, as `AudioUnitScheduleParameters` does, or on another thread off the main one, and a state or preset taken back off the main thread, no longer make the processor again and call the host's listeners there: the change is noted, and the main thread makes the processor and tells the host. A host that never runs its main thread's run loop learns of such a change only as it initializes the unit again.
- AU: a NULL `kAudioUnitProperty_ClassInfo` is refused as an invalid value; it crashed.
- AU: a continuous parameter's values have their text, as VST3, CLAP and AAX hosts show it, in hosts' generic views and automation (`kAudioUnitParameterFlag_ValuesHaveStrings`, `kAudioUnitProperty_ParameterStringFromValue` and `ParameterValueFromString`); hosts showed the number alone.
- AAX: a plugin no longer keeps Pro Tools processing its chain through silence, so Track Commit splits the render into clips where it is silent; one plugframe plugin on a track committed it as a single clip. Pro Tools stops the chain once its output, a delay or a tail included, has been silent a while.
- AAX: a processing AudioSuite render goes on past the selection's end for the plugin's tail, over silence, as an analysis plugin's render does too; the tail was cut at the clip's end. The render, through the host processor, aligns the clip by the latency itself, and an AudioSuite instance tells Pro Tools no latency, which would shift the render again. An AudioSuite instance processes as before until the host processor renders a clip.
- AAX: a stepped parameter of more than 2,048 steps gives Pro Tools 2,048, which the AAX Validator takes; the parameter keeps its whole values.
- AAX: an AudioSuite render refuses input and output channel counts other than its layout's, where it read past the outputs it was given.
- AAX: a changed state lights Pro Tools' Compare, through its count of changes, and a changed latency the plugin tells reaches Pro Tools on its main thread.
- Editor: a frame that fails to draw no longer closes the editor's window: it is skipped, the first failure logged, and the next frame drawn.
- Editor, Windows: when the system takes the Direct3D device away, as a driver update or a change of graphics card does, the open editors make it again and go on drawing; an editor opened afterwards no longer draws with the device lost.
- Editor: a menu's choice and what a dialog gave reach the editor's state without it borrowed, so one that asks for a new size, which a VST3 host answers at once, or that opens a modal dialog no longer panics in each frame drawn meanwhile.
- Asking an instance for its tail on the audio thread, as AU and VST3 hosts do, no longer waits while the main thread changes the processing set-up: it gives the tail last found.

## [0.2.0] - 2026-12-08

Upgrading from 0.1:

- Move every `plugframe` crate and `cargo-plugframe` to 0.2 together: `cargo plugframe aax` builds the C++ of the `plugframe-glue` the plugin depends on, and the two pass the layouts' ids between them.
- `setup.channels` is `setup.layout.channels()`. A plugin takes mono and stereo as before; to take surround, list its layouts in `const LAYOUTS`, and give each an AAX `insert` id (and an `audiosuite` id where the plugin has a processing AudioSuite plugin) in `[package.metadata.plugframe.aax.layouts]`.
- In 0.1 the main and key inputs had at most two channels; with surround `LAYOUTS`, whatever holds either holds as many as the widest of them. A key input's layout is the host's choice whatever the main's is, so a stereo instance may get a 7.1.4 key; `Setup::key` gives it as the processor is made.
- `Setup` is `#[non_exhaustive]`: a test that built one itself makes the plugin's processor through `testing::TestHost`.
- `Analysis::begin_clip(sample_rate, channels)` takes the clip's `Layout`: `layout.channels()` gives the count.
- `TestHost::with_channels(n)` is `with_layout(Layout::Mono)` or `with_layout(Layout::Stereo)`.
- In the AAX manifest, move the `mono`, `stereo`, `audiosuite-mono` and `audiosuite-stereo` ids to `[package.metadata.plugframe.aax.layouts]`, as `mono = { insert = "<mono>", audiosuite = "<audiosuite-mono>" }` and `stereo = { insert = "<stereo>", audiosuite = "<audiosuite-stereo>" }`, keeping their values.
- Tests that used `plugframe::wrapper` use `testing::TestHost` and `testing::RecordingHost`.
- AAX: a plugin with an `analysis` id has one AudioSuite plugin, the analysis one, which renders each clip through the processor, changing it as the processor does, and is listed under the plugin's own name, short names and category, where before it was "<name> Analysis", which gave the clip back unchanged, beside any processing one. Drop `analysis-renders` from the manifest, and the `audiosuite` ids of a plugin with an analysis.
- A plugin that kept the role from `Plugin::set_role` for its processor or editor reads it from `Setup::role` or `EditorContext::role` instead.
- egui is 0.38: an editor that depends on egui itself, or on a crate of its family as `egui_extras` and `egui_kittest`, moves them to 0.38, or uses `plugframe_ui::egui`. `Frame::open_window` takes points: pass the size without multiplying it by the editor's zoom.

### Added

- `Layout` and `Speaker`: the speaker layouts from mono to 9.1.6, each with its channels in plugframe's one order, and the speaker each channel feeds (`Layout::speakers`, `Layout::index`).
- `Plugin::LAYOUTS` lists the layouts the main input and output take, the same in and out; mono and stereo by default. A host that chooses none gets stereo where the plugin takes it, or else the first. A plugin that lists none, or one twice, does not build.
- `Setup::key` gives the layout of the key input the host chose, for a plugin with one: mono, stereo or one of `Plugin::LAYOUTS`.
- `testing::TestHost::with_layout` and `with_key` set the main and key layouts, as a host does before processing; each panics on a layout the plugin does not take.
- VST3: the main buses take each of the plugin's `LAYOUTS` (5.1.2 as `k51_2_TS`, with top side speakers; 9.1.6 as `k91_6_W`), and the key input mono, stereo or one of them.
- CLAP: the main ports take each of the plugin's `LAYOUTS` but 9.1.6, and the key's port mono, stereo or one of them; a layout other than mono and stereo is a surround port, its channel map given through the surround extension, and a host that asks for one gives its speakers in plugframe's order. A plugin whose ports start in 9.1.6 (the first of its `LAYOUTS`, without stereo among them) has 16-channel ports of no type until the host asks for another layout.
- AU: the effect takes each of the plugin's `LAYOUTS` in and out, starting in its default, and offers a channel layout tag for each (7.0 as `AudioUnit_7_0`, 7.1 as `MPEG_7_1_C` and `WAVE_7_1`, the Atmos layouts as Logic names them); the key input takes mono, stereo or one of them. A host that sets a tag has its channels given to the plugin in plugframe's order, as Logic's 7.x are not; one that sets none gets the first of the plugin's `LAYOUTS` with as many channels.
- AAX: a version of the plugin for each of its `LAYOUTS`, insert and processing AudioSuite alike, of that layout's stem in and out (7.0 and 7.1 as `7_0_DTS` and `7_1_DTS`, whose rear surrounds are plugframe's Ls and Rs; 7.1.2's top surrounds are plugframe's top middles), its channels given to the plugin in plugframe's order; and `Setup::key` is mono, as Pro Tools gives the key. The analysis AudioSuite plugin takes clips of as many channels as the plugin's widest layout, each in the first of its `LAYOUTS` with as many channels, its channels in plugframe's order.
- `Setup::role` and `EditorContext::role` give the instance's `Role`, as `Plugin::set_role` learned it: `Role::Insert` unless Pro Tools made it as its AudioSuite plugin.
- `plugframe_glue::Glued::layout_of` gives the layout of an analysis clip of so many channels.

### Changed

- `Setup::layout` replaces `Setup::channels`: a block has the layout's channels, in its order. `Setup` is `#[non_exhaustive]`.
- `Analysis::begin_clip` takes the clip's `Layout` in place of its channel count: the first of `Plugin::LAYOUTS` with as many channels as the clip, and a clip none has as many of is not begun.
- A key input takes mono, stereo and the plugin's `LAYOUTS`, and `Block::key` gives its channels in `Setup::key`'s layout.
- `Bypassable::new` takes the key's channels, for which it holds a block's key.
- CLAP: a plugin lists the `mono`, `stereo` and `surround` features as its `LAYOUTS` have them, where before every plugin listed `mono` and `stereo`.
- `plugframe-ui`: egui 0.38, whose types it gives an editor; an editor that depends on egui itself moves to 0.38 too, or uses `plugframe_ui::egui`.
- `plugframe-ui`: `Frame::open_window` takes the window's size in points, as `open_popup` does, and the window opens at the editor's zoom times it; before, it took logical pixels, so an editor zoomed away from 100% cut its window's layout short. An editor that multiplied the size by its zoom itself passes the size in points, without multiplying it. `AskedWindow::size` is in points.
- `cargo plugframe aax`: `[package.metadata.plugframe.aax.layouts]` gives the ids of each of the plugin's `LAYOUTS`, and replaces the `mono`, `stereo`, `audiosuite-mono` and `audiosuite-stereo` keys, which it names as an error: move them to `mono = { insert = "<mono>", audiosuite = "<audiosuite-mono>" }` and `stereo = { insert = "<stereo>", audiosuite = "<audiosuite-stereo>" }`, keeping their ids, which sessions find the plugin by. A plugin whose `LAYOUTS` are not the table's fails to load.
- AAX: the analysis AudioSuite plugin always renders through the processing, with a preview, and is listed under the plugin's own name, short names and category, as the plugin's one AudioSuite plugin: Pro Tools shows any AudioSuite plugin's Render button, and an analysis plugin that did not render gave the clip back unchanged. Its effect id is unchanged.
- `cargo plugframe aax`: a manifest with an `analysis` id and `audiosuite` ids among its layouts is an error, as is the `analysis-renders` key.

### Removed

- `plugframe::wrapper` is no longer part of the API: hidden from the documentation, it is the format adapters' own and changes in any release. A plugin's tests use `testing::TestHost` and `testing::RecordingHost`.
- `testing::TestHost::with_channels`: use `with_layout`.
- `Role::Analysis`: the analysis AudioSuite plugin's instances are `Role::AudioSuite`, as it is the plugin's one AudioSuite plugin.
- AAX: the manifest's `analysis-renders` key, and `plugframe-glue`'s `PF_ROLE_ANALYSIS`.

### Fixed

- `plugframe-ui`: in a host's view, an editor's resize grip and its right and bottom edges are at its window's edges when what it lays out runs past them, where before they followed the layout outside the window, out of reach.
- `plugframe-ui`: an editor whose resize limits keep proportions grows as well as shrinks by its right or bottom edge, the other side following; before, an edge could only make it smaller.
- `plugframe-ui`: on Windows, text sent as characters of their own, as the on-screen and touch keyboards send it, emoji included, goes into an editor's field; before, it typed nothing.

## [0.1.10] - 2026-12-08

### Changed

- `Parameter::surface_steps` gives a continuous parameter at most 2,048 steps, in place of 10,000.

### Fixed

- AAX: a continuous parameter takes at most 2,048 steps, where before it took up to 10,000 and the AAX Validator failed its parameters test for one with more than 2,048, as a frequency from 20 Hz to 20 kHz at no decimals. Where Pro Tools steps such a parameter, as by a control surface's knob, it moves in coarser steps.
- AU: a state whose parameter data is broken, as a count of parameters larger than the data holds, is restored from plugframe's own state, where before the plugin read past the data's end and could crash.

## [0.1.9] - 2026-12-07

### Fixed

- Windows: an input method, as Korean, composes in an editor's field: the text being composed shows in the field, its candidates by the field's cursor, and the text committed goes into it, where before the keys it takes typed nothing. Outside a field, and in a password field, the editor's window has no input method, so the keys an editor takes with `Frame::take_keys` are the keys pressed.
- macOS: the text an input method composes shows in an editor's field as it is composed, with its candidates by the field's cursor, where before it showed only once committed; Backspace takes the composition apart rather than deleting the text before it.

## [0.1.8] - 2026-12-06

### Added

- `Parameters::by_id` finds a parameter and its index by numeric id.
- `testing::TestHost::tail` gives the instance's tail.
- `testing::TestHost::at_defaults` makes an instance without calling `Plugin::initial_values`, so that a test does not read the user's default preset.
- `testing::TestHost::take_back`, `state_matches`, `apply_preset` and `update_latency`, and `testing::Restored`, which `take_back` gives.
- `testing::RecordingHost` records the edits, size requests and applied presets an editor's context tells its host, as `testing::HostEdit`s.

### Changed

- `plugframe_glue::Glued::change_at` and `apply_changes` have no default implementations.
- `testing::TestHost::activate`, `deactivate`, `process`, `process_keyed`, `change_at` and `reset` take `&self`, so that a test may hold the plugin while it processes.
- `Plugin::tail` is asked on the audio thread too: CLAP asks after each block, so the tail must neither block nor allocate.

### Removed

- VST3: the log of the editor's edit gestures.

### Fixed

- CLAP: `Plugin::editor` is called once an instance, as the host first asks about the editor rather than as the instance is made, and not again as the host creates the editor: a state the host restores before then sets what the editor opens at, as its zoom.
- `cargo plugframe` prints an error as its message, not quoted.
- AAX: a state chunk with a negative size is refused, and compares unequal.
- Windows: pasting into an editor's field reads no further than the clipboard's text, which may have no ending nul.
- `cargo plugframe validate-au` installs no copy of a package without AU metadata, rather than leaving one behind.
- `cargo plugframe validate` starts the VST3 SDK's checkout over when an earlier one stopped part-way, as on a failed fetch.
- VST3: a state of 2 GiB or more is logged and refused with `kResultFalse`, rather than failing as an internal error.
- `cargo plugframe au` and `aax` with `--locked` find plugframe-glue with the lockfile as it is, too.
- VST3: a process call that counts buses but gives null bus arrays is taken as one without audio.
- AU: a state that is refused leaves the parameters' values the host reads at those the plugin goes on with, not the refused state's.
- CLAP: the tail follows the parameters, and the host is told after a block that changes it, as VST3 and AU give it whenever asked.
- AU and AAX: a plugin whose `new` or `initial_values` panics fails to load, rather than stopping the host.

## [0.1.7] - 2026-12-06

### Changed

- `cargo plugframe validate-au` validates a copy of the AU with its own manufacturer code, `PfVd`, so an installed release with the plugin's codes no longer stops it.

## [0.1.6] - 2026-12-05

### Added

- `plugframe-ui`: `Frame::asked_after` counts the `after` runs a detached frame has not run.
- `wrapper::Instance::take_back` restores a state and returns what changed, as `wrapper::Restored`.

### Fixed

- A value that rounds to 0 in a range across 0 shows as `0.0`, not `-0.0`.
- A state whose `Plugin::restore` fails tells every format's host the parameters' new values and latency.
- `plugframe-ui`: `with_scaling` zooms in steps of 2.5%, so 0.75 and 1.25 times the base are steps.
- `plugframe-glue`: the AU's `RestoreState` builds without an enum-comparison warning.

## [0.1.5] - 2026-12-04

### Added

- `Plugin::SIDECHAIN`: a mono or stereo key input, read as `Block::key`, in VST3, CLAP, AU and AAX.
- `testing::TestHost` runs a plugin's instance in its tests without a format.
- `plugframe-ui`: `Frame::take_menus`, `run_after` and `take_windows` drive what an update asked for on a detached frame.
- `plugframe-ui`: `Frame::open_popup`, `close_popups`, `close_popup` and `close_child_popup` open and close popups outside the editor's window; `take_popup` and `asked_popups_closed` test them.
- VST3: the log records the editor's edit gestures.
- `OpenEditor::take_key`; a `plugframe-ui` editor takes keys while a field is typed in or after `Frame::take_keys`.
- `plugframe-ui`: `Frame::resize_adjusted` and `with_resize_adjusted`.
- `plugframe-ui`: `EguiEditor::with_scaling`, `Frame::scale_to`, `set_base_size`, `base_size`, `asked_base_size` and `with_scaling`.
- `EditorContext::latency` and `EditorContext::setup`.
- `examples/ducker`.

### Changed

- `plugframe-ui`: `Frame::fit_size` leaves the editor the room beside it in a wider host window, and updates in the frame after the window moves.

### Fixed

- `plugframe-ui`: a window from `Frame::open_window` takes the keys while in front and gives them back as it closes.
- `plugframe-ui`, Windows: the editor gives the keyboard back to the host when nothing in it takes keys.
- AAX: the bar start reads Pro Tools' ticks at 960,000 a quarter note, not 960.
- `plugframe-ui`: edge and grip drags are measured on the screen and stop at its edge; on macOS a frame without a free drawable is skipped instead of waiting.
- VST3: an editor that takes keys tells the host it took them (`onKeyDown`, `onKeyUp`); on macOS the view gets the key event.
- `plugframe-ui`, macOS: text fields use the system's text input, so the chosen input source types.
- `plugframe-ui`: a resize asked for in a frame for a refused size no longer recurses until the stack overflows.

## [0.1.4] - 2026-12-03

### Added

- `plugframe::NoHost`, a host that takes no edits and refuses every resize.
- `plugframe-ui`: `Frame::detached`, `with_zoom`, `with_fit_size`, `asked_resize`, `asked_limits`, `opened_windows` and `closed_windows`.
- `plugframe-ui`: `Frame::resize_refused`, `dragged`, `with_resize_refused` and `with_dragged`.
- `plugframe-ui`: `Frame::set_zoom`, `asked_zoom` and `with_resize_limits`.
- `plugframe-ui`: `Frame::take_keys` and `asked_keys`.

### Changed

- `plugframe-ui`: `Frame::fit_size` runs from the window's top left corner to the work area's right and bottom edges.

### Fixed

- `plugframe-ui`: a window from `Frame::open_window` opens beside the editor's window, not over it.

## [0.1.3] - 2026-12-02

### Added

- AAX: the manifest's `analysis-renders = true` makes the analysis AudioSuite plugin the one AudioSuite plugin, rendering through the processor.

### Changed

- `Analysis::begin_run` and `end_run` bracket one Analyze, Render or preview; processing AudioSuite instances no longer begin runs.

### Fixed

- AAX: a processing AudioSuite plugin renders each clip whole instead of starting over every block.

## [0.1.2] - 2026-12-02

### Added

- `Plugin::LOG_CRATES` and `logging::start_with_crates` log other crates from `info` up.
- `plugframe-ui`: `Frame::close_window`.
- `plugframe-ui`: `Frame::set_resize_limits`; CLAP hosts are told through `HostEdits::resize_limits_changed`.
- `Plugin::GAIN_REDUCTION_METER` and `Processor::gain_reduction` drive Pro Tools' gain reduction meter.
- `Plugin::host_context` (AAX) and `Analysis::end_run`.

### Changed

- AAX: a .tfx preset restores as `StateKind::Preset`, and Compare compares only what presets hold.

### Fixed

- `plugframe-ui`: a frame whose resize fails still runs the rest of what it asked for.
- `plugframe-ui`, Windows: an app's window opens centred on the primary monitor and shows the executable's icon.
- AAX: an analysis AudioSuite instance no longer logs a setup error at each Analyze.
- `cargo plugframe au` and `aax` reconfigure a CMake folder made from other plugframe-glue sources.
- `cargo plugframe aax` empties `Contents/Resources` before each build.
- `cargo plugframe validate-au` stops when another installed AU has the plugin's codes.

## [0.1.1] - 2026-12-01

### Added

- `Parameter::with_group`, `Parameters::groups` and `Parameters::group`.
- VST3 program lists and CLAP preset discovery list the factory presets.
- `plugframe-ui`: `EguiEditor::run(Standalone)`, `Frame::open_window`, `Frame::fit_size`, `EguiEditor::with_zoom`, and edges and grip drawn over a resizable editor.
- `examples/window`.
- VST3: the state types `Default` and `TrackPreset` restore as `StateKind::Preset`.
- A README for each crate on crates.io.

### Changed

- `Parameter` has a public field `group`; build it with `Parameter::new` and `with_*`.
- Automation within a block splits the block at each change, at most 32 times, in VST3, CLAP and AU.

## [0.1.0] - 2026-11-30

### Added

- `plugframe`: the plugin API, with typed parameters, a latency-keeping host bypass, state, presets, `Processor::reset` and `Block::starts_over`.
- `Smoothed`, `ring`, `Worker`, `state::compress`, `audit` and per-plugin logging.
- `plugframe-vst3` and `plugframe-clap`.
- `plugframe-ui`: egui editors drawn by Metal and Direct3D 11.
- `plugframe-glue`: Audio Unit v2 and AAX.
- `cargo-plugframe`: `bundle`, `validate`, `au`, `validate-au` and `aax`.
- The examples, the template and `tools/probe`.

[Unreleased]: https://github.com/emulette/plugframe/compare/v0.4.5...HEAD
[0.4.5]: https://github.com/emulette/plugframe/releases/tag/v0.4.5
[0.4.4]: https://github.com/emulette/plugframe/releases/tag/v0.4.4
[0.4.3]: https://github.com/emulette/plugframe/releases/tag/v0.4.3
[0.4.2]: https://github.com/emulette/plugframe/releases/tag/v0.4.2
[0.4.1]: https://github.com/emulette/plugframe/releases/tag/v0.4.1
[0.4.0]: https://github.com/emulette/plugframe/releases/tag/v0.4.0
[0.3.9]: https://github.com/emulette/plugframe/releases/tag/v0.3.9
[0.3.8]: https://github.com/emulette/plugframe/releases/tag/v0.3.8
[0.3.7]: https://github.com/emulette/plugframe/releases/tag/v0.3.7
[0.3.6]: https://github.com/emulette/plugframe/releases/tag/v0.3.6
[0.3.5]: https://github.com/emulette/plugframe/releases/tag/v0.3.5
[0.3.4]: https://github.com/emulette/plugframe/releases/tag/v0.3.4
[0.3.3]: https://github.com/emulette/plugframe/releases/tag/v0.3.3
[0.3.2]: https://github.com/emulette/plugframe/releases/tag/v0.3.2
[0.3.1]: https://github.com/emulette/plugframe/releases/tag/v0.3.1
[0.3.0]: https://github.com/emulette/plugframe/releases/tag/v0.3.0
[0.2.2]: https://github.com/emulette/plugframe/releases/tag/v0.2.2
[0.2.1]: https://github.com/emulette/plugframe/releases/tag/v0.2.1
[0.2.0]: https://github.com/emulette/plugframe/releases/tag/v0.2.0
[0.1.10]: https://github.com/emulette/plugframe/releases/tag/v0.1.10
[0.1.9]: https://github.com/emulette/plugframe/releases/tag/v0.1.9
[0.1.8]: https://github.com/emulette/plugframe/releases/tag/v0.1.8
[0.1.7]: https://github.com/emulette/plugframe/releases/tag/v0.1.7
[0.1.6]: https://github.com/emulette/plugframe/releases/tag/v0.1.6
[0.1.5]: https://github.com/emulette/plugframe/releases/tag/v0.1.5
[0.1.4]: https://github.com/emulette/plugframe/releases/tag/v0.1.4
[0.1.3]: https://github.com/emulette/plugframe/releases/tag/v0.1.3
[0.1.2]: https://github.com/emulette/plugframe/releases/tag/v0.1.2
[0.1.1]: https://github.com/emulette/plugframe/releases/tag/v0.1.1
[0.1.0]: https://github.com/emulette/plugframe/releases/tag/v0.1.0
