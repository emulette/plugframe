# Start an instrument of your own

This folder is a small instrument, a sine on up to 8 voices that plays the host's notes at their velocities, with the
host's bypass and an editor with a slider and a check box, made to be copied: it is the plugin to change into yours. It
builds as VST3, CLAP, Audio Unit and AAX, and carries a GitHub Actions workflow that builds and checks it. For an effect,
start from [the effect template](../template/README.md) instead. The parts every plugin has, parameters, the processor
and the editor, are walked through line by line in [the first example's how-to](../examples/gain/README.md), and what
makes a plugin an instrument in [the synth's](../examples/synth/README.md).

Code: [`src/lib.rs`](src/lib.rs). Manifest: [`Cargo.toml`](Cargo.toml). CI: the effect template's
[`.github/workflows/ci.yml`](../template/.github/workflows/ci.yml), which serves both.

The [effect template's guide](../template/README.md) takes you from the prerequisites to the DAW and CI, and holds for
an instrument too; this one says what differs.

## Make a project from the template

Copy this folder out of plugframe's repository, and the effect template's hidden `.cargo` and `.github` folders, its
build settings and its CI, into it:

```sh
cp -R plugframe/template-instrument my-instrument
cp -R plugframe/template/.cargo plugframe/template/.github my-instrument/
```

Then change the manifest, the names, the ids and the codes as steps 2 and 3 of that guide say.

The manifest's `kind = "instrument"` builds the Audio Unit as a music device and the AAX plugin as an instrument, listed
in Pro Tools under the category `category` names; keep it while the plugin is an instrument, as a bundle whose kind is
not the one its buses and MIDI make refuses to load.

The plugin has a stereo output. To offer a mono one too, list it in `Plugin::BUSES`
(`Buses::instrument(Layout::Mono)`), and give it an AAX `insert` id in `.aax.layouts`; a layout keeps its id from release
to release, as the others do.

## Write your instrument

Your sound goes in `Processor::process`: it gets the block's channels, silent, to write the sound into, the parameters'
values by their handles, and the notes and MIDI of the block (`Block::events`), in order, each at its frame, and it must
not allocate, lock, block or log. What it holds between blocks, the voices, lives in the processor's struct, made in
`Plugin::processor` on the host's main thread, where allocating is allowed. A note on takes a free voice, or else the
voice of the oldest note in its release, or else of the oldest held, going on from its phase and level to soften the
change; a note off releases the notes it names, by the host's id or else by key and channel. The events left after the
last frame are taken too, as a host may end a note in a block of no frames. The template takes notes, MIDI's "all sound
off" (controller 120), which silences a channel at once as a host's panic does, and "all notes off" (123) alone; pitch
bend, the other controllers and each note's expressions come as the other kinds of `Message`, which
[the synth](../examples/synth/README.md) plays.
`Plugin::tail` tells the host how long the release goes on after the last note ends.

## Build, check and load it

Steps 5 to 8 of the effect template's guide are the same, the bundles named My Instrument. In step 7, load it where the
DAW puts instruments: an instrument track, or in Logic a software instrument track's Instrument slot.

## Next

- [`examples/synth`](../examples/synth/README.md): an instrument of 16 voices, explained, with pitch bend and each
  note's expressions.
- [`examples/chords`](../examples/chords/README.md): a MIDI effect, which plays a chord for each note before the
  instrument.
- [`examples/gain`](../examples/gain/README.md): the parts every plugin has, explained.
- [`examples/presets`](../examples/presets): factory presets, the user's default, the user's presets and an A/B
  comparison.
- [`examples/window`](../examples/window): the plugin's editor in an app's window of its own.
