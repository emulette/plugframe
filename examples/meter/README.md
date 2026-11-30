# A meter: work off the audio thread

This example is a level meter. The audio passes through unchanged; the processor measures each block and hands the
measurement to a worker thread, which keeps the level and the highest peak for the editor to show. It shows what a
plugin that measures needs beyond [gain](../gain/README.md): a queue and a worker thread, an editor that draws when its
data changes, and a measurement that a project keeps, a preset does not, and Pro Tools' Compare ignores. The crate, the
manifest, the parameter and the formats are as in gain's how-to.

Code: [`src/lib.rs`](src/lib.rs) (plugin and processor), [`src/levels.rs`](src/levels.rs) (what the worker keeps),
[`src/editor.rs`](src/editor.rs). Tests: [`tests/it`](tests/it) (the bundles), [`tests/meter.rs`](tests/meter.rs) (the
measurement and the state).

## 1. A reading a block, through a queue

The audio thread must not wait for anything, so it measures and hands on. What it hands on is a small `Copy` record, a
reading: the block's peak as a linear sample (the logarithm is the worker's work), its length, and the fall-off
setting, which the worker has no way to read itself:

```rust
pub(crate) struct Reading { pub peak: f32, pub seconds: f32, pub falloff: f32 }
```

`ring::queue` carries records without samples (`ring::ring` is for blocks of samples). `Plugin::processor` makes it on
the host's main thread, where allocating is allowed, and the queue is written through there, so the audio thread never
meets memory that is not mapped yet:

```rust
let (readings, mut taken) = ring::queue::<Reading>(QUEUE_READINGS);
```

The processor keeps the `QueueWriter` and the worker the `QueueReader`. `push` neither allocates nor blocks, and says
whether there was room:

```rust
// A full queue drops the reading: the meter misses a block rather than make the audio wait.
self.readings.push(Reading { peak, seconds, falloff });
```

The meter drops in every mode, so a bounce that renders faster than the worker takes can miss a peak. A plugin that
must not miss may wait for room in `ProcessMode::Offline`, which `Processor` allows; a real-time block never may.

## 2. The worker

`Worker::spawn(name, busy, idle, task)` runs `task` on a thread of its own, every `busy` while it returns `true` and
every `idle` while it returns `false`. This one empties the queue:

```rust
let worker = Worker::spawn("plugframe meter", BUSY, IDLE, move || {
    let mut busy = false;
    while let Some(reading) = taken.pop() {
        levels.take(reading);
        busy = true;
    }
    busy
});
```

The processor owns the worker (`_worker: Worker`). plugframe makes a processor and drops it on the host's main thread,
never in a process call, so dropping the worker, which stops its thread and waits for it, is safe there, and no thread
outlives the plugin, or its code once the host unloads it.

The worker keeps its results in `Levels`: the level and the highest peak in dBFS, each the bits of an `f32` in an
atomic, so that the editor and the state read them without a lock. `Levels` belongs to the plugin, an `Arc` the worker
and the editor share, not to the processor: it outlives each processor, and the state reads it. `take` is the work:

```rust
let peak = 20.0 * reading.peak.log10();
self.highest.raise(peak);
let fallen = self.level.get() - reading.falloff * reading.seconds;
self.level.set(fallen.max(peak).max(FLOOR_DB));
```

The level falls from where it was by the fall-off over the block's length, unless the block is louder, and stops at
silence (`FLOOR_DB`, -96 dBFS): a level at rest does not change, which the editor does not draw again.

## 3. An editor that draws when its data changed

The editor shows the level as egui's `ProgressBar`, the highest peak in dBFS, a button that clears it, and the
fall-off's slider. Nothing in it asks egui to draw at a fixed rate. `redraw_when` is asked about sixty times a second
whether the editor shows something new, and the editor says yes when the worker's values differ from what it drew
last:

```rust
plugframe_ui::editor(SIZE, Shown { levels, drawn }, update)
    .redraw_when(|shown| shown.levels.values() != shown.drawn)
```

`update` notes what it draws, with `shown.drawn = shown.levels.values()`. With the audio silent and the level at its
floor, nothing draws; input and the host's automation draw as they always do. The button changes `Levels` from the
editor's thread, and the next check sees the change and draws it.

## 4. A measurement in the state

The fall-off is a parameter: plugframe saves it in every state, and a preset holds it. The highest peak is a
measurement, so the plugin saves it beside the parameters, for a project only:

```rust
fn save(&self, kind: StateKind) -> Vec<u8> {
    match kind {
        StateKind::Project => self.levels.highest().to_le_bytes().to_vec(),
        StateKind::Preset => Vec::new(),
    }
}
```

`restore` takes the same four bytes back for a project and does nothing for a preset, so a preset the user loads leaves
the peak the meter has measured.

Pro Tools' Compare lights while the state differs from the one saved. By default that means the plugin's own bytes
differ, so a louder peak would light it with no setting changed. `state_matches` says whether restoring would leave the
settings as they are, and the plugin's own bytes hold no setting, so every state matches:

```rust
fn state_matches(&self, _saved: &[u8], _kind: StateKind) -> bool {
    true
}
```

plugframe compares the parameters itself, so a changed fall-off still lights Compare. A plugin whose own bytes mix a
setting with a measurement decodes them here and compares the setting.

## 5. Build and check

From the workspace root, as for gain:

```sh
cargo plugframe bundle -p plugframe-example-meter     # target/bundles/plugframe Meter.vst3 and .clap
cargo plugframe validate -p plugframe-example-meter   # Steinberg's validator, clap-validator, pluginval
cargo test -p plugframe-example-meter --test meter    # the measurement and the state
```

`tests/meter.rs` runs the processor as a host's audio thread does, plays blocks of known peaks and waits for the worker:
the highest peak is the loudest block until it is cleared, the level falls at the fall-off set, a project's state keeps
the peak and a preset's does not, and `state_matches` ignores the peak but not the fall-off. The bundle tests in
`tests/it` load the VST3 and CLAP bundles with plughost and check that the audio comes out as it went in, with the
editor open too. Copy a bundle into the system's plugin folder to see the meter move in a DAW.
