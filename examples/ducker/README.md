# A key input: a ducker

This example is a ducker: it lowers its input while another track's audio, its key, is loud, as music under a voice. The
key reaches the plugin through a second input that the host routes another track to, a sidechain. The example is about
that input: asking for it, reading it beside the main input, a key that is not there, routing one in each host, and the
same key in a processing AudioSuite plugin in Pro Tools. It assumes you read [the gain's how-to](../gain/README.md) and
does not repeat it.

Code: [`src/lib.rs`](src/lib.rs). Manifest: [`Cargo.toml`](Cargo.toml). Tests: [`tests/it`](tests/it) (the bundles).

## 1. Asking for a key

`Plugin::SIDECHAIN` gives the plugin a key input beside its main one:

```rust
const SIDECHAIN: bool = true;
```

Each format then has an input more: VST3 an auxiliary input bus, CLAP a second input port, AU a second input element,
each named Sidechain, and AAX Pro Tools' key input. Its channels are the host's choice, mono or stereo, whatever the main
input's; Pro Tools gives a mono key alone.

## 2. Reading the key

`Block::key` gives the key's channels, in step with the block. They are read-only and outlive the borrow of the block,
so the processor reads them while it writes the main channels:

```rust
let key = block.key().unwrap_or(&[]);
let frames = block.frames();
let channels = block.channels();
for frame in 0..frames {
    if key.iter().any(|channel| channel[frame].abs() > threshold) {
        self.held = self.hold;
    } else {
        self.held = self.held.saturating_sub(1);
    }
    self.gain.set_target(if self.held > 0 { lowered } else { 1.0 });
    let gain = self.gain.advance();
    for channel in channels.iter_mut() {
        channel[frame] *= gain;
    }
}
```

The input stays lowered for 50 ms after the key's last loud frame, so that the gaps between a voice's words do not let
the music up, and the gain ramps over 10 ms each way, so that it does not click. The key is not delayed by the plugin's
latency; a plugin that looks ahead delays it as it delays the main input.

## 3. A key that is not there

`Block::key` is `None` while the host gives no key: the user picked none, or the host turned the input off. A VST3 host
turns the bus off and Pro Tools gives none; a CLAP host that does not turn the port off, and an AU host that keeps the
element connected, give silence. The ducker treats both alike, as a key that never rises above the threshold, and
lowers nothing.

What the processor saw is the editor's to show: the processor stores the key's channels in a shared atomic, 0 for none,
and the editor redraws when it changes and shows "Key: none", "Key: mono" or the channels:

```rust
plugframe_ui::editor(vec2(320.0, 150.0), Shown { seen, drawn: 0 }, update)
    .redraw_when(|shown| shown.seen.key_channels.load(Ordering::Relaxed) != shown.drawn)
```

A user who hears nothing duck sees there whether the key arrives at all.

## 4. Routing a key

Each host routes a key its own way:

- REAPER: the plugin's pin connector (the "2 in 2 out" button of its window) maps the Sidechain input's pins to track
  channels, by default 3 and 4; another track's send to those channels is the key.
- Logic: the Side Chain menu at the top of the plugin's window picks a track or a bus.
- Pro Tools: the key input selector at the top of the plugin's window picks a bus; another track's send to that bus is
  the key.
- Cubase and Nuendo: the plugin window's sidechain button turns the bus on, and a track's send to the plugin's
  Sidechain input routes a key to it.

## 5. AudioSuite

The manifest gives the plugin AudioSuite ids beside its insert ones:

```toml
[package.metadata.plugframe.aax]
audiosuite-mono = "PfE1"
audiosuite-stereo = "PfE2"
category = "dynamics"
```

In Pro Tools the same plugin then processes the clips selected, offline, from the AudioSuite menu, and its AudioSuite
window has a key input selector too: the key is the audio of the track picked there under the selection, and the
processor reads it as `Block::key` as on the insert. An analysis AudioSuite plugin takes no key.

## 6. Build and check

From the workspace root, with cargo-plugframe installed:

```sh
cargo plugframe bundle -p plugframe-example-ducker      # target/bundles/plugframe Ducker.vst3 and .clap
cargo plugframe validate -p plugframe-example-ducker    # Steinberg's validator, clap-validator, pluginval
cargo plugframe aax -p plugframe-example-ducker         # with AAX_SDK_DIR: the insert and the AudioSuite plugin
plughost check "target/bundles/plugframe Ducker.vst3"   # what a host sees, at six sample rates
```

The bundle tests in `tests/it` load the bundles with plughost, route a key to the key input as a host routes another
track, and check, in each format, that a loud mono or stereo key lowers the input by the depth once the gain has ramped
down, keeps it lowered for the hold and lets it back after; that a key below the threshold lowers nothing; and that
without a key nothing is lowered. An AAX plugin loads only in Pro Tools Developer until its distributor signs it with
PACE.
