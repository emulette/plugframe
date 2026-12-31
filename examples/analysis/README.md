# Measuring clips: an analysis AudioSuite plugin

This example measures. In Pro Tools it is an analysis AudioSuite plugin: it reads the clips selected on the timeline,
measures each one's peak, RMS level and length, and lists the results in its window. Its processing passes the audio
unchanged: as an insert, in VST3, CLAP and AU, and in the clips it renders. It assumes you read
[the gain's how-to](../gain/README.md), and shows only what is new: the manifest's `analysis` id, the `Analysis` trait,
sharing what it finds with the editor, and the instance's role.

Code: [`src/lib.rs`](src/lib.rs) (the plugin), [`src/analysis.rs`](src/analysis.rs) (the analysis and its results),
[`src/editor.rs`](src/editor.rs). Manifest: [`Cargo.toml`](Cargo.toml). Tests: [`tests/analysis.rs`](tests/analysis.rs).

## 1. What an analysis AudioSuite plugin is

Pro Tools runs AudioSuite plugins from its AudioSuite menu, offline, on the clips selected rather than on a track's live
audio. A processing one renders new audio through the plugin's processing (the [lookahead example](../lookahead) is
one). An analysis one does that too, and analyses first: when the user presses the window's Analyze button, Pro Tools
reads each clip selected through the plugin, from its first sample to its last, and the plugin keeps what it measured
and shows it in its window. Pro Tools shows any AudioSuite plugin's Render button, so an analysis plugin renders as a
processing one does; this one's processing leaves the clip as it is.

It is all one AAX plugin, whose instances Pro Tools makes as inserts on tracks and as its AudioSuite plugin, which is
the analysis one for a plugin with an analysis. Hosts of the other formats make inserts only.

## 2. The manifest

A plugin with an analysis gives the four characters Pro Tools knows its analysis AudioSuite plugin by, beside the ids of
its inserts, one for each of its layouts. Its layouts have no `audiosuite` ids: the analysis plugin is its AudioSuite
plugin.

```toml
[package.metadata.plugframe.aax]
manufacturer = "Pfrm"
product = "PfAy"
analysis = "PfYa"

[package.metadata.plugframe.aax.layouts]
mono = { insert = "PfY1" }
stereo = { insert = "PfY2" }
```

The AudioSuite menu lists the analysis plugin under the plugin's own name, short names and category. Analyze runs the
analysis, and Render runs the processor on each clip, aligned with it, as a leveler that measures the clips before it
rides them would. An editor's own buttons ask for the same with `EditorContext::request_analysis` and `request_render`,
and [the manifest's keys](../../crates/cargo-plugframe/README.md#manifest-keys) name the window's buttons and turn what
it offers on and off. Pro Tools keeps the plugin's settings by effect ids, which are the bundle id, and it with
`.analysis`, unless the manifest's `effect-id` and `analysis-effect-id` say otherwise. Its instance's role is
`Role::AudioSuite`, and it gets the context outside the editor, through which `end_run` may set its own parameters.

## 3. The `Analysis` trait

`Plugin::analysis` gives the analysis, made once an instance. Pro Tools drives it in runs over the clips selected:

```rust
pub trait Analysis {
    fn set_preview(&mut self, previewing: bool) {}
    fn begin_run(&mut self) {}
    fn begin_clip(&mut self, sample_rate: f64, layout: Layout) -> bool;
    fn add(&mut self, channels: &[&[f32]]);
    fn end_clip(&mut self);
    fn end_analysis(&mut self) {}
    fn end_run(&mut self) {}
}
```

- `set_preview` says whether what comes next is for the user to listen, as Pro Tools' Preview, or for a clip that stays.
- `begin_run` starts a run: this is where the last run's results go.
- `begin_clip` starts a clip in one of the plugin's layouts, mono or stereo here: Pro Tools tells only how many
  channels the clip has, and its layout is the first of `Plugin::LAYOUTS` with as many. Return `true` to analyse it, or
  `false` to skip it, which gives it no frames. The clip's sums start over here.
- `add` gives the clip's next frames, one slice per channel, all as long, until the clip is whole.
- `end_clip` ends the clip: its measurement is complete.
- `end_analysis` comes before the renders that follow what was analysed: where a plugin that processes by its results,
  as the leveler above, hands them to the same run's processing.
- `end_run` ends the run, after its last pass, analysis or render: where results that set parameters are handed
  over, through the context. What it sets takes effect from the next run on.

The analysis does not run on the audio thread, so it may allocate and lock, which `Processor::process` may not. Each
`add` counts the samples and keeps the peak and the sum of squares; `end_clip` turns the sums into the measurement:

```rust
for channel in channels {
    self.samples += channel.len() as u64;
    for &sample in channel.iter().filter(|sample| sample.is_finite()) {
        self.peak = self.peak.max(sample.abs());
        self.squares += f64::from(sample) * f64::from(sample);
    }
}
```

The peak is the largest sample, in dBFS, not a true peak. The RMS level is the root of the mean square over every sample
of every channel. A sample that is NaN or infinite, which a clip of floats may hold, counts as silence. A NaN in the
sums would make the clip's level NaN, which is not equal to itself, and the editor below would draw without end. The
length is the samples over the channels and the sample rate. Pro Tools gives a clip no name through the trait, so the
editor numbers the clips in the order they came.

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

## 5. The instance's role

An instance is an insert until the host says otherwise. Pro Tools tells an AAX instance made as its AudioSuite plugin
what it is before it processes or opens its editor, and plugframe keeps the answer: `Setup::role` gives it as the
processor is made, and `EditorContext::role` to the editor, which reads it to say what this instance is:

```rust
if frame.context().role() == Role::AudioSuite {
    ui.label("The analysis AudioSuite plugin: it measures the clips selected.");
} else {
    ui.label("An insert: the audio passes unchanged.");
}
```

`Plugin::set_role` tells a plugin the moment the host says it, for one that acts on it then.

`PassThrough` leaves the block as it is, on an insert and in a render.

## 6. Build and check

As [the gain's](../gain/README.md#6-build-and-check), with `-p plugframe-example-analysis`; the bundles are named
plugframe Clips.

`cargo test -p plugframe-example-analysis` drives the `Analysis` trait as Pro Tools does, with synthetic clips of known
peak, RMS level and length. plughost cannot load AAX. To try Clips in Pro Tools, select the clips, choose the plugin
in the AudioSuite menu and press Analyze.
