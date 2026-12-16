//! Offline analysis of clips, as an analysis AudioSuite plugin runs it in Pro Tools: a run over the clips selected,
//! each clip begun, its frames given block by block, and ended. What it finds is the plugin's to keep and show; it
//! changes no audio, though the instance may render the clips through its processing too.

use crate::layout::Layout;

/// A plugin's analysis of clips.
pub trait Analysis {
    /// The host starts a run over the clips selected: AAX's start of a pass group, before any of its passes. One
    /// Analyze, Render or preview is one run. Pro Tools' Render renders without analysing first: its run begins no
    /// clip.
    fn begin_run(&mut self) {}

    /// A clip of `layout` at `sample_rate` starts; whether it is analysed. A clip that is not gets no frames. Pro Tools
    /// tells an analysis only how many channels a clip has: its layout is the first of the plugin's pairs the same in
    /// and out (`Plugin::BUSES`, or else its `LAYOUTS`) with as many, and a clip none has as many of is not begun.
    fn begin_clip(&mut self, sample_rate: f64, layout: Layout) -> bool;

    /// The clip's next frames, one slice per channel of its layout, in its order, all as long.
    fn add(&mut self, channels: &[&[f32]]);

    /// The clip ended: every frame of it was given.
    fn end_clip(&mut self);

    /// The host ended the run: AAX's end of a pass group, which Pro Tools tells the analysis AudioSuite instance's data
    /// model of, as it tells it of the start, after the group's last pass, analysis or render. A host that analyses
    /// and renders in one run renders every clip before it ends: what this sets takes effect from the next run on.
    /// Where its results set parameters, this is where an analysis hands them over, as through the context
    /// `Plugin::host_context` gave, on the host's main thread if the host tells it there.
    fn end_run(&mut self) {}
}
