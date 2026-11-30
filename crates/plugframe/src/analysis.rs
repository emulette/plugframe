//! Offline analysis of clips, as an analysis AudioSuite plugin runs it in Pro Tools: a run over the clips selected,
//! each clip begun, its frames given block by block, and ended. What it finds is the plugin's to keep and show; it
//! changes no audio.

/// A plugin's analysis of clips.
pub trait Analysis {
    /// The host starts a run over the clips selected.
    fn begin_run(&mut self) {}

    /// A clip of `channels` channels at `sample_rate` starts; whether it is analysed. A clip that is not gets no frames.
    fn begin_clip(&mut self, sample_rate: f64, channels: usize) -> bool;

    /// The clip's next frames, one slice per channel, all as long.
    fn add(&mut self, channels: &[&[f32]]);

    fn end_clip(&mut self);
}
