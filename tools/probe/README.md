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

## Optional REAPER script

On macOS and Windows, `python3 tools/probe/reaper/run.py` (`python` on Windows) exercises VST3 and CLAP in a
separate REAPER configuration. Run it with `--help` for options or `--no-build` to use existing bundles.
The script opens audio devices. On Windows it also clicks in the editor and sends keystrokes, so leave the mouse
and keyboard alone while it runs.
