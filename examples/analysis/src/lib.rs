//! A clip analysis: an analysis AudioSuite plugin for Pro Tools, which measures the peak, the RMS level and the length
//! of each clip selected and keeps the results of the last run for its editor. As an insert, and in VST3, CLAP and AU,
//! it passes the audio unchanged.

mod analysis;
mod editor;
pub mod errors;

use std::sync::Arc;

use plugframe::{
    Analysis, Block, Editor, Parameter, Parameters, Plugin, PluginError, Processor, Role, Setup,
};
use plugframe_clap::{ClapPlugin, features};
use plugframe_vst3::Vst3Plugin;

use analysis::ClipMeasure;
pub use analysis::{Measurement, Results};

/// The plugin: it holds the results its analysis keeps and its editor shows.
pub struct ClipAnalysis {
    results: Arc<Results>,
}

impl ClipAnalysis {
    /// What the analysis found, and whether this instance is the analysis AudioSuite plugin.
    pub fn results(&self) -> &Results {
        &self.results
    }
}

impl Plugin for ClipAnalysis {
    const NAME: &'static str = "plugframe Clips";
    const VENDOR: &'static str = "plugframe";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    const PARAMETERS: &'static [Parameter] = &[];

    type Processor = PassThrough;

    fn new() -> Self {
        ClipAnalysis {
            results: Arc::default(),
        }
    }

    fn set_role(&self, role: Role) {
        self.results.set_analysing(role == Role::Analysis);
    }

    fn processor(
        &self,
        _setup: &Setup,
        _parameters: &Parameters,
    ) -> Result<PassThrough, PluginError> {
        Ok(PassThrough)
    }

    fn editor(&self) -> Option<Box<dyn Editor>> {
        Some(Box::new(editor::editor(Arc::clone(&self.results))))
    }

    fn analysis(&self) -> Option<Box<dyn Analysis>> {
        Some(Box::new(ClipMeasure::new(Arc::clone(&self.results))))
    }
}

/// The insert's processing: the audio as it came.
pub struct PassThrough;

impl Processor for PassThrough {
    /// The block is processed in place, so leaving it alone passes it on.
    fn process(&mut self, _block: &mut Block<'_, '_>) {}

    /// A pass-through holds nothing of the audio it processed.
    fn reset(&mut self) {}
}

impl Vst3Plugin for ClipAnalysis {
    const CLASS_ID: [u32; 4] = [0x5046_414E, 0x4C59_0001, 0x58E2_C36B, 0x0D97_41F4];
    const SUBCATEGORIES: &'static str = "Fx|Analyzer";
}

impl ClapPlugin for ClipAnalysis {
    const ID: &'static str = "dev.plugframe.example.analysis";
    const DESCRIPTION: &'static str = "Measures the clips selected in Pro Tools";
    const FEATURES: &'static [&'static std::ffi::CStr] = &[features::ANALYZER];
}

plugframe_vst3::export!(ClipAnalysis);
plugframe_clap::export!(ClipAnalysis);
plugframe_glue::export!(ClipAnalysis);
