# Measuring clips: an analysis AudioSuite plugin

This example measures. In Pro Tools it is an analysis AudioSuite plugin: it reads the clips selected on the timeline,
measures each one's peak, RMS level and length, and lists the results in its window. It changes no audio; as an insert,
and in VST3, CLAP and AU, it passes the audio unchanged. It assumes you read [the gain's how-to](../gain/README.md), and
shows only what is new: the manifest's `analysis` id, the `Analysis` trait, sharing what it finds with the editor, and
`set_role`.

Code: [`src/lib.rs`](src/lib.rs) (the plugin), [`src/analysis.rs`](src/analysis.rs) (the analysis and its results),
[`src/editor.rs`](src/editor.rs). Manifest: [`Cargo.toml`](Cargo.toml). Tests: [`tests/analysis.rs`](tests/analysis.rs)
(the analysis), [`tests/it`](tests/it) (the bundles).

## 1. What an analysis AudioSuite plugin is

Pro Tools runs AudioSuite plugins from its AudioSuite menu, offline, on the clips selected rather than on a track's live
audio. A processing one renders new audio (the [lookahead example](../lookahead) is one). An analysis one renders none:
when the user presses the window's Analyze button, Pro Tools reads each clip selected through the plugin, from its first
sample to its last, and the plugin keeps what it measured and shows it in its window.

It is all one AAX plugin, whose instances Pro Tools makes in three roles: an insert on a track, a processing AudioSuite
plugin and an analysis AudioSuite plugin. Hosts of the other formats make inserts only.

## 2. The manifest

A plugin with an analysis gives the four characters Pro Tools knows its analysis AudioSuite plugin by, beside the ids of
its inserts. This one has no `audiosuite-mono` and `audiosuite-stereo`, since it processes nothing offline:

```toml
[package.metadata.plugframe.aax]
manufacturer = "Pfrm"
product = "PfAy"
mono = "PfY1"
stereo = "PfY2"
analysis = "PfYa"
```

The AudioSuite menu lists the analysis plugin under the bundles' name with " Analysis" after it: "plugframe Clips
Analysis". Pro Tools keeps the plugin's settings by effect ids, which are the bundle id, and it with `.analysis`, unless
the manifest's `effect-id` and `analysis-effect-id` say otherwise.

A plugin that processes too, as a leveler that measures the clips before it rides them, can make this its one AudioSuite
plugin instead of having a processing one beside it: with `analysis-renders = true`, and no `audiosuite-mono` and
`audiosuite-stereo`, the AudioSuite menu lists it under the plugin's own name and category, Analyze runs the analysis
and Render runs the processor on each clip, aligned with it. Its instance's role is `Role::AudioSuite`, and it gets the
context outside the editor, through which `end_run` may set its own parameters.

## 3. The `Analysis` trait

`Plugin::analysis` gives the analysis, made once an instance. Pro Tools drives it in runs over the clips selected:

```rust
pub trait Analysis {
    fn begin_run(&mut self) {}
    fn begin_clip(&mut self, sample_rate: f64, channels: usize) -> bool;
    fn add(&mut self, channels: &[&[f32]]);
    fn end_clip(&mut self);
}
```

- `begin_run` starts a run: this is where the last run's results go.
- `begin_clip` starts a clip of one or two channels. Return `true` to analyse it, or `false` to skip it, which gives it
  no frames. The clip's sums start over here.
- `add` gives the clip's next frames, one slice per channel, all as long, until the clip is whole.
- `end_clip` ends the clip: its measurement is complete.

The analysis does not run on the audio thread, so it may allocate and lock, which `Processor::process` may not. Each
`add` counts the samples and keeps the peak and the sum of squares; `end_clip` turns the sums into the measurement:

```rust
for channel in channels {
    self.samples += channel.len() as u64;
    for &sample in channel.iter() {
        self.peak = self.peak.max(sample.abs());
        self.squares += f64::from(sample) * f64::from(sample);
    }
}
```

The peak is the largest sample, in dBFS, not a true peak. The RMS level is the root of the mean square over every sample
of every channel. The length is the samples over the channels and the sample rate. Pro Tools gives a clip no name
through the trait, so the editor numbers the clips in the order they came.

## 4. Sharing the results with the editor

The analysis runs on a thread of the host's, the editor on its main thread. `Plugin` makes both from one `Arc<Results>`:

```rust
fn editor(&self) -> Option<Box<dyn Editor>> {
    Some(Box::new(editor::editor(Arc::clone(&self.results))))
}

fn analysis(&self) -> Option<Box<dyn Analysis>> {
    Some(Box::new(ClipMeasure::new(Arc::clone(&self.results))))
}
```

`Results` holds the clips of the last run in a `Mutex`, which is fine as neither side is the audio thread. `begin_run`
clears it and `end_clip` adds a clip, so what the editor lists is the last run's, each clip joining as it ends. An
editor draws when asked, so it copies the clips each frame and asks for a new one when they differ:

```rust
plugframe_ui::editor(SIZE, shown, update)
    .redraw_when(|shown| shown.results.clips() != shown.drawn)
```

## 5. `set_role`

An instance is an insert until the host says otherwise. Pro Tools tells an AAX instance made as an AudioSuite or
analysis plugin what it is, before it processes or opens its editor; `set_role` is not called for an insert. It takes
`&self`, so the plugin keeps the answer in an atomic, which the editor reads to say what this instance is:

```rust
fn set_role(&self, role: Role) {
    self.results.set_analysing(role == Role::Analysis);
}
```

An analysis instance makes no processor: only its analysis and its editor, which is the AudioSuite window, are used. An
insert's `PassThrough` leaves the block as it is.

## 6. Build and check

From the workspace root, with cargo-plugframe installed:

```sh
cargo plugframe bundle -p plugframe-example-analysis   # target/bundles/plugframe Clips.vst3 and .clap
cargo plugframe aax -p plugframe-example-analysis      # with AAX_SDK_DIR: plugframe Clips.aaxplugin
cargo test -p plugframe-example-analysis --test analysis
```

`tests/analysis.rs` drives the `Analysis` trait as Pro Tools does, with synthetic clips of known peak, RMS level and
length, in blocks that do not divide them, and checks each measurement, that a new run replaces the last, and
`set_role`. The bundle tests in `tests/it` load the VST3 and CLAP bundles with plughost and check that the audio passes
unchanged and that the editor opens.

plughost cannot host AAX, so no test here runs the analysis as Pro Tools does. Check the AAX plugin with Avid's AAX
Validator and in Pro Tools Developer; cargo-plugframe runs neither. Copy the `.aaxplugin` into Pro Tools' plug-ins
folder, select clips whose level and length you know, choose the plugin in the AudioSuite menu, press Analyze, and
compare the table with them. An AAX plugin loads only in Pro Tools Developer until its distributor signs it with PACE.
