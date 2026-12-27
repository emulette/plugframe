# plugframe Probe

The probe is a plugin with every feature plugframe has, to check plugframe, not to learn from: the examples are for
that. The verify scripts build it in every format, run every validator on it, and its bundle tests load it with
plughost. In a DAW it shows what plugframe gets from the host, so a host can be checked against it.

It is a gain, which a CLAP host may modulate, with a lookahead that changes the latency, in every layout plugframe has
but second-order ambisonics, from mono to 9.1.6 and ambisonics, with a Solo parameter that silences every channel but
the one that feeds the speaker, or carries the ambisonic component, it names; a key input that its Key parameter set to
Listen plays in place of the input (a mono key on every channel, no key as silence); a stereo auxiliary output, Send,
that carries its stereo auxiliary input, Return, where the host gives one, and the main input otherwise (a mono input on
both channels), delayed by the lookahead and not changed by the gain; a mono auxiliary output, Gain CV, that carries the
gain as a control voltage, on from the start in VST3, or with Drive Kind at Reduction how far it lowers the level, as
Reduction CV; a frequency that changes nothing of the sound, on a logarithmic range finer than a control surface's knob
steps; Fine Steps, 4,097 whole values, more than a control surface takes, whose text the instance gives, "12 measured"
while Measure's latency is measured; a Threshold that changes nothing of the sound either, a level along a taper of
segments, −∞ at its least and Auto at its most; a Drive that changes nothing of the sound, whose text reads Drive Kind,
"+6.0 dB" of gain or "6.0 dB less", and whose name follows it, Reduction for reduction, which the processor tells the
host of; a read-only Peak and Gain Reduction, in which the processor shows the output's peak and how far the gain lowers
it while Show Levels is on; a Curve Off, the switch of the equalizer its curve draws, which makes the curve flat and
changes nothing of the sound; a Hiss that adds a noise of the probe's own and has it tell the host its floor, -60 dBFS;
a Phase that changes nothing of the sound, whose 360° lies next to 0°; a Snap and a Depth that change nothing of it
either, one on every 1.5 dB, the other with a control that runs from its most to its least; a Macro that moves Fine
Steps along with it; a hidden Mark, which the editor alone sets; an Echo that repeats the output 50 ms later at half its
level, which is its tail; a Measure that stands for a measurement the processor makes, adding 32 samples to the latency
and telling the host so from the audio thread, from which it also has the main thread call the probe, which counts the
calls; an Offline Wait that has each processor's first offline block wait 3 seconds before it is processed, as a plugin
waiting for its worker would; an Offline Fail that has the processor say it could not process each offline block; a Show
Editor that, turned on, has the probe ask the host to show its editor; each parameter in a group of its own but the
checks, Move Gain, Measure, Fine Steps, Threshold, Drive Kind, Drive, Offline Wait, Offline Fail, Macro, Show Levels,
Curve Off, Hiss and Show Editor, which share one, Snap and Depth, which are in Range within it, and Lookahead and Low
Latency, which share Timing; factory presets, one AudioSuite plugin that both processes the clips and notes each clip's
peak, an editor with zoom, resize limits and presets, and a panel of what the instance last saw: the track, the host and
the project it was told, the kind of the last state taken back, how many of those calls on the main thread came, the
sample rate, the latency, whether the host processes it as an offline edit, the bypass, how many blocks started over,
the layout and the speaker each channel feeds, the key, the transport, the musical position, the time signature, the
loop, the timecode and the rest a host may say of its timeline, a line each, the panel scrolling where it has no room
for them. A project keeps the editor's zoom, which it opens at; the process mode, the offline edit, the transport, its
steady position, the blocks that started over, the track, the host, the project, the calls on the main thread and the
last state's kind unless a project's, which the bundle tests read; and the Name field's text, a setting, which the
plugin tells the host of as it changes; the editor shows the size that fits the screen and asks for no more, and whether
the host last refused its size or the user dragged it; its Name field takes typing, an input method's included, and logs
its text as it changes; its About button opens a window beside the host's, its Website button plugframe's web page in
the browser, its Play and Stop buttons ask the host to play and stop, its Panel button a panel over the editor that
takes Esc and leaves the host the other keys, its Key and Send buttons ask the host to turn the key input and Send on,
and off again, showing whether it took the request, its Work button works for three seconds with a progress a VST3 host
shows, its Menu button a menu of its own in popups outside the editor, with a submenu, and its strip drags a short WAV
and a small MIDI file out of it, which it writes to the probe's folder among the user's application data. A pad beside
its controls sets the gain and Snap at once.

## Building

```sh
cargo plugframe bundle -p plugframe-probe     # plugframe Probe.vst3 and .clap
cargo plugframe au -p plugframe-probe         # macOS: plugframe Probe.component
cargo plugframe aax -p plugframe-probe        # with AAX_SDK_DIR: plugframe Probe.aaxplugin
cargo plugframe presets -p plugframe-probe    # plugframe Probe.presets, which its tests load
```

Its log is `~/Library/Logs/plugframe Probe/plugframe Probe.log` on macOS, `%LOCALAPPDATA%\plugframe
Probe\Logs\plugframe Probe.log` on Windows and `~/.local/state/plugframe Probe/Logs/plugframe Probe.log` on Linux.

## Checks in a DAW

What a DAW shows of how it calls the plugin, which the validators and plughost do not: some checks repeat a
property the bundle tests check, in a host that calls the adapters in its own order and way. Each check names what to
do and what to see.

On macOS and Windows, `python3 tools/probe/reaper/run.py` (`python` on Windows) makes the checks REAPER can script, in
its VST3 and CLAP formats, in a REAPER configuration of its own that leaves yours as it is; `--help` lists them. On
Windows they include typing into the Name field: 한글 with the Korean input method, text sent as characters of their
own, as an on-screen keyboard sends them, and a composition with the Japanese and the Chinese input methods left by a
click outside the field, each skipped where Windows lacks its input method. The script clicks in the editor and sends
it keys, so leave the mouse and the keyboard alone while it runs.

Every host:

- Automation: render a constant tone through the probe with the gain automated in steps shorter than the host's
  block. In Pro Tools set Lookahead to zero, write a gain change inside a sustained tone and bounce offline.
  Repeat with the selection starting 1,024 and 4,096 samples earlier. Align the three files by their timeline
  positions. The gain transition must stay at the same sample, within the host's automation resolution.
  With Lookahead enabled, repeat with bypass automated: in the render, which the host has compensated, the switch is
  at its automation, not the lookahead earlier. In REAPER automate the probe's Bypass, not REAPER's own of the same
  name, which leaves the probe out; it has the probe's in VST3 and CLAP alone.
- Null: a copy of the track with its polarity inverted, summed with the probe's, is silent at every lookahead, and stays
  silent after the lookahead changes during playback.
- Presets: the editor's Presets menu sets the gain or the lookahead, and the host records the change as automation.
- Accessibility: with VoiceOver and Accessibility Inspector on macOS, and Narrator on Windows, the editor's controls
  and fields are read and can be worked; a host with the probe's VST3 and AU in one project (REAPER) opens both
  editors.
- Threshold: at its least the host shows -inf and automation drawn there reads back as -inf; at its most it shows
  Auto, which CLAP and AAX hosts show without dB.
- Drive: with Drive Kind at Gain the host shows Drive as "+6.0 dB" and at Reduction as "6.0 dB less", typing either
  sets it; after Drive Kind changes the host may keep the old text until Drive itself changes, as plugframe tells it
  nothing. With Drive Kind at Reduction, once the probe has processed a block, the host's automation lanes and
  parameter lists name Drive Reduction, and Drive again at Gain. A project saved with Drive Kind at Reduction names
  Drive Reduction as soon as it is opened, before anything plays.
- Fine Steps: with Measure turned on, once the probe has processed a block, the host shows Fine Steps as "12 measured",
  and as "12" again with Measure off, without Fine Steps being moved; typing either sets it. REAPER's and Logic's
  own views of the parameters show the new text only once they are opened again.
- Read-only: with Show Levels on, while the probe plays, the host's own view of the parameters shows Peak and Gain
  Reduction follow the sound, takes no change of them and offers no automation of them; with Show Levels off they stay
  as they are. Pro Tools lists neither.
- Hidden: no list of the parameters has Mark, nor does the host's automation. Turned on in the editor, it marks the
  project as changed, is no step of the host's undo, and is on again in the project saved and reopened.
- Interval: the host's control of Snap moves as any continuous one does, its text on every 1.5 dB alone, and an
  automation of it drawn between two of them plays the nearer.
- Reversed: the host's control of Depth is at 0 dB at its left or lower end and at -60 dB at the other in VST3 and AAX,
  and the other way around in CLAP and AU; the text and what automation plays agree in each.
- Website: the editor's Website button opens plugframe's page in the system's default browser, the editor staying open.
- Host's menu: a click of the secondary button on the gain's slider in the probe's editor opens the host's menu of the
  gain, as for its automation, at the pointer, and leaves the gain as it was, in a VST3 host that has one, as Cubase and
  REAPER do. Nothing opens between the controls.
- Slider: on the gain's slider in the probe's editor, a double-click on the rail sets 0 dB. With Shift held a press
  leaves the gain as it is, and a drag moves it by a tenth, on past the edge of the screen, the pointer hidden meanwhile
  and back where it was pressed as the button is released. With an automation write mode on, as Touch, the host records
  each as one gesture, the double-click's second press ending on 0 dB.
- Pointer let go: during such a fine drag, switch to another app by the keyboard: the pointer shows and moves again.
  Close the editor by the host's shortcut during another: it shows and moves too.
- Wheel: over the gain's slider, the wheel and a trackpad's two fingers raise the gain as they go up or to the right,
  with natural scrolling on or off on macOS, and the gain stays where it is once the fingers left the trackpad. The host
  records each as an edit, and the automation written in Touch follows it.
- Touch (Windows, on a touchscreen): the sliders of the probe's editor follow a finger, also past the editor's edge, and
  so does its bottom right grip; a tap on a button clicks it once; a finger held on the gain's slider opens the host's
  menu of the gain, where Host's menu has one. A tap on Menu opens the menu, a tap on an item chooses it, and a tap
  elsewhere in the editor or in the host's window closes it. The mouse works as before afterwards.
- Key: route a track to the probe's sidechain (REAPER: the key's pins, after as many as the track has channels, 3 and 4
  on a stereo track; Logic: the Side Chain menu; Pro Tools: the key input, mono) and set Key to Listen: the output is
  that track, delayed by the lookahead, and the panel shows "Key: Mono" or "Key: Stereo"; with no key routed Listen is
  silent, and the panel shows "Key: none" where the host gives no key, as Logic on a track that sounds, or the key's
  layout where it gives silence.
- Send and Return: route the probe's Send to another track (REAPER: the output pins after the main ones; Pro Tools: the
  track's input menu, under plug-in): that track plays the probe's input, at its level before the gain, where the host
  gives no Return, and is silent where the host gives Return silent with nothing routed to it. Route a third track to
  Return as well (REAPER: the input pins after the key's, 5 and 6 on a stereo track; Pro Tools has no Return): Send
  plays that track instead. Bypassed, Send is silent.
- Gain CV: a VST3 host shows it on without its being routed, after Send, which is off, and as a control voltage where it
  tells those apart; Pro Tools lists it as a mono stem beside Send. Routed to another track, its level follows Gain.
  With Drive Kind at Reduction, once the probe has processed a block, the host lists the output as Reduction CV (VST3,
  CLAP and AU, where the host reads the names again; Pro Tools keeps Gain CV). The sound goes on from there, and the
  panel's count of blocks that started over does not keep rising.
- Layouts: on a track of each surround layout the host offers, the panel shows the layout and its speakers, and Solo set
  to each of them leaves only that speaker sounding, on the host's meter for it. On a track of each ambisonic order the
  host offers, the panel shows its components from 0 on, and Solo set to ACN 0 leaves only the omnidirectional
  component, W.
- Layouts' menu (CLAP: REAPER, Bitwig): the probe's ports follow the track's channels, as the panel's Layout shows,
  though it lists its layouts too; where the host has a menu of them, it shows their names, and choosing one sets the
  panel's Layout to it.
- Input method: in the Name field, an input method's text shows in the field as it is composed, its candidates under the
  field: the Korean input method's 한글, Backspace in a syllable, Enter or an arrow key after one, and Hanja's candidates;
  the Japanese input method's にほん converted to 日本; Microsoft Pinyin's ceshi chosen as 测试. A click outside the field
  while composing leaves the field holding the composition as it showed it, unconverted: the pinyin's letters as typed,
  ce'shi. Text sent as characters of their own, as the touch keyboard's emoji and symbols, shows in the field too.
- Track: the log's "track told" names the probe's track as the probe is inserted, and again after the track is renamed
  (VST3, CLAP, AU, AAX); its colour after the track's colour changes (VST3, CLAP); and Return on a return track
  (CLAP, where the host tells it).
- Instance group (AAX): the log's "track told" and the panel give the instances of a multi-mono insert one number, also
  after the track is renamed, and those of another multi-mono insert another.
- Host: the probe's panel shows the host's name and version as each format tells them: Logic's bundle identifier and
  version, Pro Tools' name with its version in it. In Pro Tools set to Korean, and to each of its two kinds of Chinese,
  the language is ko-KR, zh-Hans for Simplified and zh-Hant for Traditional. In a CLAP host with the draft
  `octave-number`, if Bitwig or REAPER has it, middle C is the one the host's piano roll shows.
- Project: in Pro Tools, the panel's Session is the session's file, and the new one after Save As. In a CLAP host with
  the draft `project-location`, if Bitwig or REAPER has it, Place in the project names the project, the track and the
  probe, and follows the probe as it is moved to another track.
- Main thread: with the editor closed, turn Measure on in the host's own view while the probe plays, then open the
  editor: the panel says one call on the main thread came, and one more each time Measure is switched.
- Show Editor: with the editor closed, turn Show Editor on in the host's own view while the probe plays: a VST3 or CLAP
  host that takes the request opens the editor, and the log's "editor asked of the host, taken" says which it is; with
  the editor open under another window, it may come to the front. AU and AAX hosts take none.
- Key and Send buttons (VST3; Cubase): the editor's Key button turns the probe's side-chain input on, as the host's own
  switch in the plug-in's window then shows, and once more off; Send does so with the output in the host's list of the
  probe's outputs. The editor says "taken" for each, and "not taken" in a host that has no such request, as every CLAP,
  AU and AAX host.
- Panel: playing, looping, position and tempo follow the host; the musical position, the bar and the time signature
  follow it where the host gives them.
- Duplicate (CLAP, where the host tells it): duplicate the probe's track at 150% and bypassed; the copy's panel says the
  last state taken back was a duplicate's, and its editor opens at 150%, bypassed.
- Files dragged out (Pro Tools, Logic, Cubase and REAPER, on each system the host runs on): dragged from the strip of
  the probe's editor, both files show their icons at the pointer, on Linux nothing; dropped on a track, or on the empty
  part of the arrangement, the host brings in half a second of a tone and four notes, or the one of them the track
  takes; dropped in a folder of the Finder, Explorer or the Linux desktop's file manager, both are copied there. The
  strip is not shown pressed while the drag goes on.
- A drag out ended: Esc during it on macOS and Windows, and a drop where nothing takes the files, bring nothing in and
  leave the editor usable: the gain's slider follows the next drag, a click on a button clicks it once, and nothing
  follows the pointer with no button held.
- Zoom kept: save a session with the editor at 150%, and open it again; the editor opens at 150%, without flickering at
  100% first.
- About: the About button opens a window to the right of the host's window, as large as the editor's zoom makes it (at
  150%, half again its size at 100%), its top along it (to its left where the right has no room, on the screen either
  way), in front of it; clicking it again brings that window to the front; closed by its own button, or by a click in it
  or Esc, it opens again; hiding or closing the editor hides or closes it too.
- Menu: pressing Menu opens a menu under it (over it near the screen's bottom), outside the editor and not cut to
  it; More opens its submenu to the right, or to the left near the screen's right edge. A click on an item, or pressing
  Menu, dragging to an item and releasing there, sets the gain or the bypass, and the editor shows the item; the menu
  takes the keys (the log has each), and Esc, the left arrow key in the submenu, a click outside the menu (pressing
  Menu again only closes it), switching to another window, moving the host's window or zooming close it, the host doing
  nothing with Esc or Return. Closing the editor closes it too.
- Resize: dragging the editor's bottom right grip, or its right or bottom edge, resizes it between its size at 100% and
  three times it, keeping its proportions, and the editor draws larger as it grows; at every zoom the grip is in the
  window's corner and the edges are the window's, and a drag of the right edge alone or the bottom edge alone grows the
  editor: its zoom follows its size.
- Fit: on a small screen (Windows at 200%, a 1366 by 768 screen), 200% asks for no more than the panel's fit, and the
  editor stays on the screen. With the host's window moved to the screen's right half, the fit is what is left from
  its top left corner to the screen's right and bottom edges, and 200% stays on the screen.
- Monitor's scale (Windows; REAPER, Cubase and Pro Tools): with two monitors of different scales, dragging the host's
  window with the editor open from one to the other, and back, makes the editor's size and text follow the scale, nothing
  of it cut.
- AU window: in Logic and REAPER the editor fills its window as it opens and each time it opens again.
- Sizes: 100%, 150% and 200% ask for the editor's size at 100% times that, fitted to the screen in its proportions;
  the size chosen lights while the editor is at it.
- Size answer: a drag of the editor's or the window's edges shows "dragged"; a size the host refuses shows "refused",
  and the editor keeps its size; a size the host takes but gives another for, as one that fits it to the screen, shows
  "given another by the host".
- Keys: with the Panel open, after a click in it, the space bar plays the host, once a press, and the host's other
  shortcuts work, none of them showing in the panel; Esc closes the panel, and the host does nothing with it. With
  it closed, the space bar reaches the host, and in the Name field it types. On Windows, after a click in the host's
  window and one back in the panel, Esc still closes it. In REAPER on macOS the CLAP and the AU get Esc and the space
  bar only with "Send all keyboard input to plug-in" on, in the + menu of the plug-in's window, and the space bar then
  does not play; without it Esc closes that window.
- Editor's edits recorded: with the track's automation in Touch or Latch, playing, turn Move Gain on with the editor
  open; the editor moves the gain from -12 dB to 0 dB each second, and the host records it in the gain's envelope, the
  knob not snapping back to the envelope while it moves.
- Hot reload badge: with the probe's bundles built with `--hot-reload`, a click on the badge opens its menu; the corner
  and the size chosen stay as `cargo build -p plugframe-probe --lib` swaps a new build in, and in the next editor opened.
- CLAP curves, in a host that reads `mini-curve-display`: beside the plugin's name in the mixer, the bell of the gain at
  the frequency and the compressor's lines at the threshold; each follows its parameters as the editor and the automation
  move them, playing and stopped.
- Links: a host that shows a plugin's page, manual or support page opens plugframe's page, its API docs and its issues;
  a VST3 host that shows the maker's e-mail address shows `probe@example.com`.

Pro Tools (AAX, Pro Tools Developer):

- Step the gain using the host controls and compare with typing that gain into the editor. Check both endpoints
  and the midpoint of a linear range. The display and a bounce of the same signal should agree.

- Older plugin: save a session with a build of the probe whose `product` is `PfOP` and whose stereo `insert` is `PfO2`,
  without `replaces`, its gain set and automated on a stereo track, then open it with the probe alone installed: the
  insert is the probe's, and the automation moves its gain.
- Mouse: on the gain's slider in the editor, ⌃⌥⌘-click opens Pro Tools' menu that enables the gain's automation, and
  ⌃⌘-click shows the gain's automation on the track in the Edit window; neither moves the gain, and an Avid plug-in's
  control does the same. Between the controls neither does anything.
- Pad: on the pad of the gain and Snap, ⌃⌥⌘-click opens Pro Tools' menu for the automation of both, and with both
  enabled and the track in Touch a drag of the dot writes both.
- Least window: on a display too small for the editor at 200%, note whether Pro Tools keeps the window at the editor's
  least size or more, which it need not.
- Pointer (with a control surface): as the pointer comes onto the gain's slider in the editor, the surface shows of the
  gain what it shows of a control of an Avid plug-in's under the pointer, and shows it no more once the pointer is
  between the controls, outside the editor, or the editor is closed over it. While the slider is dragged past its edge
  it stays the gain.
- Curve: the probe is listed under EQ. With the Mix window's EQ Curve view shown, the gain at +12 dB draws a bell at the
  Frequency parameter's place, which follows the two as the editor, the automation and a control surface move them,
  stopped as well as playing, and is flat at 0 dB.
- Equalizer of a control surface, with one that has an EQ section: its EQ in/out button turns Curve Off, which flattens
  the curve, and the lamps of the band show a bell that is in, and with Curve Off on one that is not.
- Noise floor: with Dynamic Plug-In Processing on (Setup > Playback Engine), Hiss on and an empty track, Pro Tools rests
  the probe while it plays, as with Hiss off: the open editor's transport stands still. Automate Hiss on and off: the
  same.
- Audio passed: the Meter example, which has `passes-audio`, and the MIDI probe on an instrument track show the level and
  send the notes as they play, and leave the sound as it is.
- Hidden: save a session with the probe, then build it with `show-in-menus = false`; the insert menus leave it out, and the
  session opens with it. Note whether the AudioSuite menu lists it.
- Bypass: automate the master bypass and an Avid plug-in's at the same place; the lane draws steps, and the switch
  lands where the Avid plug-in's does, on the first buffer starting at or after the step, not a buffer or more later.
- Compare: change the gain after saving a setting; Compare lights, and goes dark when the gain is back.
- Presets: at 150% and bypassed, open a .tfx preset saved at 100% and not bypassed; the gain is the preset's, the
  editor stays at 150% and bypassed, and Compare stays dark. Paste settings onto another insert and duplicate the track:
  their editors open at the zoom copied.
- AudioSuite: the AudioSuite menu lists one plugframe Probe, with Analyze and Render. At each lookahead, Render renders
  the same as the insert, aligned; the log names its instance's role AudioSuite and its processing Offline, while an
  insert's processing is Realtime.
- AudioSuite texts: the window's buttons say Find Peak and Render Pf, which this list calls Analyze and Render, and a
  clip rendered from the timeline is named as Pro Tools names one with "-Pf" added.
- AudioSuite keys: build the Look ahead example, a processing plugin, with each key in turn under
  `[package.metadata.plugframe.aax]`: with `continuous-only = true` the window offers no Clip by Clip, with
  `preview = false` no preview, and with `destination-track = true` the rendered clip goes to another track; with
  `multi-input-only = true`, note which mode a stereo clip is rendered in; with `category = "reverb"` the window offers
  Reverse, and with `reverse = false` besides it does not; with `dither = true`, note what a render of silence at 16 bits
  holds.
- Whole track: build the Look ahead example with `whole-track = true`; with handles of 0 seconds (Preferences >
  Processing > AudioSuite) and a loud clip right after the selection, Render brings the level down ahead of the
  selection's end as the insert does there, where without the key it does not. A selection at the track's last clip
  renders with no noise at its end.
- Preview without the analysis: build the probe with `analysis-required = true` and `preview-without-analysis = true`;
  the window offers a preview, and starting it logs no "analysis clip begun", where Render does.
- Analysis: Analyze shows the last clip's peak in the editor, and sets the AudioSuite plugin's gain to the one that
  would bring that peak to -6 dBFS, which its window shows. The log's "analysis run ended on thread" names the thread
  "context outside the editor given on thread" does, the main thread, or the analysis may not set parameters there. A
  Render's "analysis run ended" comes after its clips' "processing set up", so the gain it sets does not change that
  render; its "analysis ended, the run rendering next" comes before them, and an Analyze logs none. The editor's
  Analyze analyses the clips selected without rendering them, the peak shown changing, and with nothing selected Pro
  Tools says so; in an insert it does nothing.
- Render from the editor: the editor's Render renders the clips selected as the window's Render Pf does, and in an insert
  does nothing. With `analysis-required = true`, the log has the clips' "analysis clip begun" before their "processing set
  up".
- Preview or render: a preview of either AudioSuite plugin logs "made to render, for a preview: true", and a Render
  after it "false"; the analysis plugin's logs "the analysis told of a preview: true" before its first "analysis clip
  begun", and "false" once as it stops.
- Surround AudioSuite: in multi-input mode, Render on a 5.1 clip renders it as the 5.1 insert does, each channel in
  place, Solo included; Analyze on a 5.1 clip logs "analysis clip begun in Surround51". A surround insert's key is
  mono, and Listen plays it on every channel.
- Analysis required: build the probe with `analysis-required = true` under `[package.metadata.plugframe.aax]`; the
  AudioSuite window offers Render alone. Render in Clip by Clip on two clips, then in mono mode on a stereo clip: Pro
  Tools analyses each clip or channel and renders it before the next in one run, and in the log each render's
  "processing set up" follows an "analysis ended, the run rendering next" that comes after the "analysis clip begun"
  and "analysis clip ended" of the clip or channel it renders. The editor's Analyze analyses the clips selected without
  rendering them, and logs no "analysis ended".
- Offline switch: commit the probe's insert, bounce offline and freeze its track; for each, the log has a "processing
  set up" with "Offline" as it starts and one with "Realtime" once it is done.
- Offline Wait: with Offline Wait on, Commit, Freeze, an offline Bounce Mix and an AudioSuite Render stand still for 3
  seconds as they start, the log saying "offline block waited 3 s", and render what they render with it off; Pro Tools
  reports no error. An insert's offline render shows "Preparing bounce plugin" for the wait. An AudioSuite Render runs
  on Pro Tools' main thread, so its window does not respond for the wait, and Cancel clicked then is taken after the
  block, too late to stop the render. Playback and a real-time Bounce Mix do not wait.
- Offline Fail: with Offline Fail on, an AudioSuite Render ends at once and leaves an empty clip, of which Pro Tools
  says nothing, and Undo brings the clip back; an insert's Commit and offline Bounce Mix render what they render with
  it off, as an insert cannot tell of a failure. Logic's offline Bounce goes through and holds silence for the blocks
  that failed; REAPER renders what the blocks hold. Neither says anything.
- Track Commit: on a track of four clips or more with gaps of exact silence between them (1.2 s), commit the probe's
  insert with Consolidate Clips off, at the defaults, at Lookahead 64 and at Lookahead 256: the committed track has as
  many clips as before, each starting and ending on the same sample as its original, its end not cut.
- Gain reduction: the gain at -6 dB shows 6 dB in the insert's and the mixer's gain reduction meter, and none while
  bypassed or at 0 dB and above.
- Meters: the insert's meters show Input and Output beside Gain Reduction; with the gain at -6 dB, Output reads half
  of Input, and with Solo on a speaker the track lacks, Output reads nothing while Input goes on.
- Kinds of meters: on the insert, in the mixer and on a control surface, Gain Change stands at its middle at 0 dB, below
  it at -6 dB and above it at +6 dB, by as much; Correlation reads its most for the same signal on both channels, its
  least with one of them inverted, and its middle for noise of its own on each; Output, No Fall drops at once as the
  sound stops, where Output falls as the host's meters do. Note how each shows on which.
- AudioSuite tail: with Echo on, Render on a clip with a clip after it renders 50 ms past the selection, the echo of the
  clip's end in it, where it overlaps the clip after; with a lookahead too, the render stays aligned and no longer. The
  log names its processing Offline from the first render on.
- Clip scan: Render logs "clip scanned:" before each clip's first processing, the frames those of the selection, or with
  handles of the selection and its handles, and the clip's peak as the clip's own meter shows it; Entire Selection logs
  one scan over the whole selection, and a multi-mono render one for each channel. Analyze's plugin logs none.
- AudioSuite head: at Lookahead 64, Analyze's plugin (the analysis one, which renders without handles) renders a clip
  that starts 64 samples ahead of the selection, in silence, its sound on the same sample as the insert's bounce, in
  Clip by Clip and Entire Selection; a clip just before the selection loses its last 64 samples under it. Built with
  `disable-handles = true`, the processing plugin does the same; with handles, its clip starts at the selection.
- Scrub: the panel shows scrubbing while the Scrubber drags across the track and while shuttling, and not while
  playing or stopped.
- Selection: the panel's selection is the Edit window's start and end in samples, both the same for a cursor, and
  follows it while stopped and while playing.
- Click and record button: the panel says the click is on and off as the Transport window's metronome button is, and the
  record button "none" until the transport first changed, then on while the transport's record button is lit, before it
  records as well, and off for a track's own record button alone.
- Feet and frames: with the Session Setup window's feet and frames at each of its rates and a start other than 0, the
  panel shows that rate and that start.
- Bar number: while playing, the panel's bar number is one less than the bar the main counter shows, across a change of
  the meter too.
- Key signature: with a D major and an E minor key signature on the key signature ruler, the panel shows each one's root
  and notes as the playhead passes it, and "none" stopped.
- Play and stop: in the insert's editor and the analysis AudioSuite editor, Play starts the transport from where it is
  and Stop stops it. Check the log to see whether Pro Tools took each request.
- Measure: turned on, the insert's latency in the track's delay compensation grows by 32 samples.
- First latency: insert the Look ahead example; the track's delay compensation shows its latency, 960 samples at 48 kHz,
  as the insert appears, and as a session saved with it opens. An AudioSuite Render of the example lines up with the
  original to the sample.
- Delay compensation off (Options > Delay Compensation), in a session opened with it off and in one where it is turned
  off while open: a changed Lookahead changes the delay heard against a track without the probe, and the log shows the
  processing set up with the new latency, within about two seconds for the first change and at once for the next. With
  it on, both change as Pro Tools takes the new latency.
- Dirty: save the session, then type in the Name field only; File > Save Session lights, and Pro Tools asks to save as
  the session closes. A click on an empty part of the editor, Analyze or a measurement leaves it dark. A zoom lights it,
  though the probe tells nothing of it: Pro Tools counts a move or a resize of a plug-in's window as a change.
- Fine Steps: the AAX Validator passes its parameters test, and automation reaches every one of its values.
- A control surface, if there is one: the short names, the gain in steps of 0.1 dB, and the frequency across its whole
  range; Phase turns on past 360° to 0° and back; around the knob, Snap's lights go from the centre, 0 dB, out to
  its value, and the gain's show a dot.
- Scale (Windows, a screen at 150% and another at 100%): on the first the editor opens filling its window, neither cut
  nor with room beside it, its text sharp, and each zoom stays so; dragged to the other screen and back, it and its
  window keep the size they have beside Pro Tools' own windows.
- A size refused (Windows): with About open, choose a zoom whose size Pro Tools does not take, as 200% on a screen
  where it does not fit; the zoom chosen still takes effect, About still closes on a click, and a drag stops at the
  least size of the zoom chosen.

Logic Pro (AU):

- Groups: the automation menu lists the gain under Level; the lookahead, which is not automatable, is not in it.
- The preset menu lists Quiet and Look ahead, and choosing one sets the parameters.
- Preset files: with the `plugframe` folder of `target/bundles/plugframe Probe.presets` in `/Library/Audio/Presets`, the
  preset menu lists Quiet and Look ahead a second time, as files, and choosing one sets the parameters.
- An older plugin: no unit of the codes `aufx`, `PfOP`, `PfOM` is there, which the probe takes the place of. Where one of
  a plugin of your own is, listed in `replaces`, a project with an instance of it opens with the older plugin removed;
  see whether Logic offers or loads the new one, and whether its settings and automation come over.
- A .pst: save the probe's setting from the plug-in's menu, save the project and open it again, turn the bypass and Low
  Latency on and load the .pst; both stay on, and the panel says the last state was a preset's.
- Undo: in a project saved and opened again, turn Low Latency on in the editor and undo it; it is off again. So too in
  REAPER, with the probe as an AU.
- A channel strip: save a track's channel strip setting and load it onto another track; the probe there has the gain,
  Low Latency and the zoom of the first, and its panel says the last state was a project's.
- The panel's beats and bar follow the playhead.
- Value text: the generic view shows the gain as "-6.0 dB" and the frequency in Hz, the unit once.
- Units: the gain and the lookahead read the same number and unit in the plug-in's Controls view and in the editor, and
  the gain, which is automatable, in the automation lane too.
- Overview: where Logic shows a few of the plug-in's parameters alone, they are the gain and the lookahead.
- Macro: moving Macro in the Controls view moves Fine Steps there too, from 0 at 0% to 4096 at 100%.
- No editor: the windows of the MIDI and tone probes, which have none, show Logic's own controls.
- Icon: if Logic shows an Audio Unit's icon anywhere, the probe's is a yellow wave on a dark square.
- Instance name: if Logic lets the user name a plug-in in its slot, the probe's panel shows "Instance name" with the
  name given, and the line goes once the name is taken back.
- Tail: with Echo on, the sound a bounce renders (Bounce in Place, Include Audio Tail) ends 50 ms later.
- Latency change: change the lookahead during playback; the log shows the processing set up with the new latency at
  once.
- Offline Wait: with Offline Wait on, an offline Bounce stands still for 3 seconds as it starts, the log saying
  "offline block waited 3 s", and bounces what it bounces with it off. Playback and a real-time Bounce do not wait.

REAPER (VST3 and CLAP):

- Module info (REAPER 7.34 or later): after a scan of the VST3 anew, the probe is listed by the name, the vendor and
  the category it has without its `moduleinfo.json`, and opens.
- Groups: the parameter list shows the gain under Level and the lookahead under Timing, and Snap and Depth under Range
  within Checks, in VST3 and CLAP.
- Dirty: type in the Name field only; the project is marked changed, in VST3 and CLAP. Changing the zoom alone does
  not mark it.
- Measure: turning Measure on adds 32 samples to the plugin's delay compensation, in VST3 and CLAP; in CLAP, from the
  editor or automation, it restarts the plugin once, and dragging the lookahead's control without changing its value
  restarts nothing.
- Factory presets: the VST3 preset menu lists Quiet and Look ahead, and choosing one sets the parameters.
- Preset: save an .rpl preset at 100% and not bypassed, then load it at 150% and with the probe's own Bypass on, in VST3
  and CLAP: the gain is the preset's, the panel says the last state was a preset's, and the editor stays at 150% and
  bypassed. Undo brings back the gain, and the panel says a project's.
- Reopen a preset: choose Look ahead, change the gain, save the project and open it again; the gain is as changed.
- The editor's preset: choose Quiet in REAPER's VST3 preset menu, then Look ahead in the editor's Presets menu; REAPER's
  menu shows Look ahead, and choosing Quiet there sets it again.
- Resize: dragging the window's edge resizes the editor between its size at the zoom chosen and three times its size at
  100%.
- Reopen: close the editor at 150% and open it again; it opens at 150%.
- Gain reduction: with the gain at -6 dB, the track's meter shows 6 dB of gain reduction in VST3 and CLAP, and
  none bypassed.
- CLAP: the processing restarts cleanly after REAPER lets a quiet plugin sleep.
- Pointer (CLAP, REAPER 7.80 or later): a script that prints the probe's `param_hovered`, which
  `TrackFX_GetNamedConfigParm` gives, over and over names the parameter whose control the pointer is on in the editor,
  and none between the controls, outside the editor, and once the editor is closed. While the gain is dragged past its
  slider's edge it stays the gain.

Bitwig Studio (CLAP) and REAPER (VST3 and CLAP):

- Timeline: while playing, the panel's seconds are the host's own clock; the steady position goes on as a loop wraps,
  where the position goes back. In CLAP the bar number is one less than the bar the host shows, and the loop in seconds
  is the host's.
- Preset details: a CLAP host's browser of presets shows plugframe as the creator of Quiet and its description, and finds
  it by the tags piano, jazz, soft and clean.
- Play and stop: where the log says the host took them, the editor's Play button starts the transport from where it is
  and its Stop button stops it there; elsewhere they do nothing.

Cubase (VST3):

- The plug-in selector lists the probe and the probe instrument, and both open.
- Picture: the Media Bay and the plug-in selector, where they show pictures of plug-ins, show an orange bar on a dark
  ground for the probe.
- Groups: the plug-in's parameters in the automation list show Snap and Depth under Range, within Checks.
- Chord: with a chord track of C, C/E and no chord (X), the panel's chord is each one's root, bass and notes as the
  playhead passes it.
- Play and stop: in a Cubase whose log line says it took them, the editor's Play button starts the transport from where
  it is and its Stop button stops it.
- Low Latency: with Lookahead at 256 and Constrain Delay Compensation on, arm the track and record: Low Latency turns
  on, the delay compensation of the track drops by 256 samples, and Low Latency turns off again once Constrain Delay
  Compensation is off.
- Track: the probe's panel shows the track's id, its place among the Channels and its slot, Pre-fader in a slot above
  the fader and Post-fader below it; Move to Post-Fader Slot changes the slot, and a duplicated track has another id.
- Preset undone: choose Quiet, then Look ahead, in the editor's Presets menu; Edit > History, or the MixConsole's, has
  one step for each, and undoing one brings back both the gain and the lookahead of before.
- Pad: one drag of the dot on the pad of the gain and Snap is one step of the history for both, and undoing it brings
  back both.
- Progress: the editor's Work button has Cubase show a progress named "Probe at work", which goes on for three seconds
  and then goes away, also with the editor closed meanwhile; two clicks show two of them. Removing the probe amid one
  ends it, and nothing fails.
- Direct Offline Processing: add the probe to a clip's Direct Offline Processing; its editor's panel says it was made
  for an offline edit. In Export Audio Mixdown with the probe on a track, it does not.
- Offline Wait: with Offline Wait on, Export Audio Mixdown with real-time export off stands still for 3 seconds as it
  starts, the log saying "offline block waited 3 s", and exports what it exports with it off. With real-time export on,
  which sets the probe up for real-time processing, it does not wait.
- Silence: with the preference Suspend VST3 plug-in processing when no audio signals are received on, stop after a sound
  with the probe's Echo on and a reverb in the slot after it: the echo and the reverb's tail are heard to their ends,
  and the next sound comes whole.
- AI Knob: with the pointer over the gain's slider in the probe's editor, a controller's AI Knob moves the gain. Over
  the buttons and the ticks, as over those of Cubase's own plug-ins, and between the controls it moves nothing. The MIDI
  Remote's `mMouseCursor.mValueUnderMouse` is the AI Knob for a script.
- Preset file: at 150% and bypassed, load a .vstpreset from the plug-in's header saved at 100% and not bypassed, with
  another gain; the gain is the preset's, the panel says the last state was a preset's, and the editor stays at 150% and
  bypassed. A project opened again says a project's.
- Preset details: the preset browser shows plugframe as the author of Quiet and its comment, and finds it by the
  instrument, the style and the characters it is given.
- Preset files: with the `plugframe` folder of `target/bundles/plugframe Probe.presets` in the presets' folder of the
  system, the Media Bay lists Quiet and Look ahead with the author and the comment of Quiet, and loading one sets the
  parameters.
- Older class: save a project with a build of the probe whose `CLASS_ID` is `OLD_CLASS`, without `REPLACES`, and whose
  gain has the id 7, its gain set and automated, then open it with the probe alone installed: Cubase says that the probe
  replaced it, the gain is as saved, and the automation moves it.

Audacity (VST3):

- A position that stands still: Effect > the probe, Apply on a clip with Lookahead at 256: the panel shows one block that
  started over, and the result is aligned with the original, with no gaps.

The editor in a window of its own, [`examples/window`](../../examples/window)'s app (`cargo run -p
plugframe-example-window --bin plugframe-window`), on macOS and Windows:

- The window opens at the editor's size and does not shrink below it.
- On Windows it opens in the middle of the primary monitor's work area, at 100% and at 200%, without showing first at
  the screen's top left. An app whose executable has icon resource 1 shows that icon in its title bar and the taskbar;
  the example has none, and shows Windows' default.
- Files dropped on it are listed by name; while they are dragged over it, it says to drop them.
- In the gain's field, typing, ⌘C and ⌘V on macOS or Ctrl+C and Ctrl+V on Windows edit the text; ⌘= or Ctrl+= does
  not zoom the window.
