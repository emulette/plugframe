# A large latency: a lookahead limiter

This example is a peak limiter that looks ahead. It holds the audio back by the lookahead, up to 85 ms, so that it sees
a peak before the peak reaches the output and has the gain down in time: nothing comes out above the ceiling. The
lookahead is the plugin's latency, and the example is about what goes with a latency that large, which the user
changes: telling the host, delaying by exactly what the host was told, starting over where playback does, a tail, the
delayed input for a delta, and the same plugin as a processing AudioSuite plugin in Pro Tools. It assumes you read
[the gain's how-to](../gain/README.md) and does not repeat it.

Code: [`src/lib.rs`](src/lib.rs) (the plugin) and [`src/limiter.rs`](src/limiter.rs) (the gain it applies). Manifest:
[`Cargo.toml`](Cargo.toml). Tests: [`tests/it`](tests/it) (the bundles) and [`tests/limiter.rs`](tests/limiter.rs).

## 1. A latency the user changes

The lookahead is a choice of four lengths. `Automation::ChangesLatency` marks a parameter that changes the latency:
hosts do not automate it, and when it changes plugframe tells the host the new latency, which the processor made next
has:

```rust
Parameter::new("lookahead", "Lookahead", Range::Choice(&["1 ms", "5 ms", "20 ms", "85 ms"]), 2.0)
    .with_short_name("Look")
    .with_automation(Automation::ChangesLatency),
```

`Plugin::latency` gives the latency in samples for the sample rate and the parameters. 85 ms is 4,080 samples at 48 kHz
and 8,160 at 96 kHz, so the latency is a function of the set-up as well as of the parameter. `processor` asks `latency`
for the same arguments, so the processor lags by exactly what the host is told:

```rust
fn latency(&self, setup: &Setup, parameters: &Parameters) -> u32 {
    samples(LOOKAHEAD_MS[parameters.value(LOOKAHEAD)], setup.sample_rate)
}
```

## 2. Delaying by exactly the latency

A host compensates for the latency it was told, so the audio must come out exactly that late. A sample more or fewer and
the track is out of time with the others, and the host's bypass, which plugframe delays by the latency, no longer
matches the processed sound. The processor keeps no delay line of its own: plugframe keeps each channel's input delayed
by exactly the latency for the bypass and gives it as `Block::delayed_input`, so the limiter takes its audio from there
and its delay is the reported one by construction. The block's channels hold the input as it arrives, the lookahead
ahead of what comes out, and the gain is made from them:

```rust
let peak = (0..channels)
    .map(|channel| block.channels()[channel][frame].abs())
    .fold(0.0, f32::max);
let gain = self.limiter.gain(peak);
// ... for each channel:
let delayed = block.delayed_input(channel)[frame];
block.channels()[channel][frame] = delayed * gain;
```

`block.channels()` and `block.delayed_input` both borrow the block, so the loop reads one and writes the other in short
borrows, a frame at a time. `src/limiter.rs` makes the gain from the largest peak in the frame being output and the
lookahead after it, lets it fall at once and rise at the release's rate, and averages it over the lookahead, so that
each fall is a ramp that ends as the peak arrives. What it holds is allocated in `processor`, on the main thread;
processing allocates nothing, which `tests/limiter.rs` counts.

## 3. Starting over

A host that does not reset a plugin where playback starts (Pro Tools does not) leaves it holding the place it was
last at. A limiter that went on from there would play the last lookahead of the earlier audio first, and have the gain
still down from its peaks. `Block::starts_over` marks a block that does not follow on from the last: the first after
the processor was made or reset, playback starting, and a jump while playing, as a locate or a loop's wrap makes it.
plugframe starts the delayed input over from silence for such a block, and the limiter forgets its gain:

```rust
if block.starts_over() {
    self.limiter.clear();
}
```

`Processor::reset`, which the host's own reset reaches, clears the limiter too: it sounds the same wherever playback
starts.

## 4. The tail

`Plugin::tail` says how long the plugin goes on working after its input falls silent, so that a host that renders keeps
processing. The limiter's gain is still coming back up from the last peak for about its release:

```rust
fn tail(&self, setup: &Setup, parameters: &Parameters) -> Tail {
    Tail::Samples(samples(parameters.value(RELEASE), setup.sample_rate))
}
```

The release is a logarithmic range, from 10 ms to a second, as a time's control is: each doubling takes as much travel
as the last.

## 5. A delta from the delayed input

The Delta toggle makes the output what the limiter takes away: the limited output minus the input as the bypass delays
it. The two must be delayed alike, or the difference would compare two different moments. `Block::delayed_input` is the
input in step with the output, which is what such a comparison needs:

```rust
let limited = delayed * gain;
block.channels()[channel][frame] = if delta { limited - delayed } else { limited };
```

## 6. AudioSuite

The manifest gives each layout an AudioSuite id beside its insert one, and the plugin a category Pro Tools lists it in:

```toml
[package.metadata.plugframe.aax]
category = "dynamics"

[package.metadata.plugframe.aax.layouts]
mono = { insert = "PfL1", audiosuite = "PfK1" }
stereo = { insert = "PfL2", audiosuite = "PfK2" }
```

In Pro Tools the same plugin then processes the clips selected, offline, from the AudioSuite menu. AudioSuite has no
transport to start a pass, so plugframe makes the processor again at the start of each clip: each clip starts over, with
an empty delay and no gain reduction, whatever was processed before it, and goes on from block to block, its blocks
neither playing nor at a position, whatever Pro Tools says of its transport. The plugin needs no code for that; `starts_over`
is for the insert, where playback starts without a reset.

The render reads each clip ahead by the latency, so it lines up with the original. The tail needs room. Pro Tools renders
the selection with its handles, the audio around it, 2 seconds by default (Preferences > Processing > AudioSuite), and
places the clip at the selection: the release goes on into the handle after it, which dragging the clip's end shows. A
selection that takes in the empty space after the clip keeps the release in the clip itself. A plugin whose tail should
always end its clips turns the handles off in the manifest, and then each clip ends its tail after the selection:

```toml
[package.metadata.plugframe.aax]
disable-handles = true
```

## 7. Build and check

From the workspace root, with cargo-plugframe installed:

```sh
cargo plugframe bundle -p plugframe-example-lookahead      # target/bundles/plugframe Lookahead.vst3 and .clap
cargo plugframe validate -p plugframe-example-lookahead    # Steinberg's validator, clap-validator, pluginval
cargo plugframe aax -p plugframe-example-lookahead         # with AAX_SDK_DIR: the insert and the AudioSuite plugin
plughost check "target/bundles/plugframe Lookahead.vst3"   # what a host sees, at six sample rates
```

An AAX plugin loads only in Pro Tools Developer until its distributor
signs it with PACE.
