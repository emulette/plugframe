//! The plugin's analysis of clips, as the AAX glue's AudioSuite host processor hands it over: each run the host starts
//! over the clips selected, and in it each clip, begun, given block by block and ended. Its render passes leave the
//! audio as it is.

use std::slice;

use plugframe::panics;

use super::plugin::{PfPlugin, glued};

/// The most channels a clip has: stereo.
const MAX_CHANNELS: usize = 2;

/// The host starts a run over the clips selected.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_analysis_run(plugin: *const PfPlugin) {
    panics::caught((), || {
        // SAFETY: the caller passes a live instance.
        if let Some(analysis) = unsafe { glued(plugin) }.analysis().as_mut() {
            analysis.begin_run();
        }
    });
}

/// A clip starts; whether it is analysed: not by a plugin without an analysis, nor of more than two channels.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_analysis_begin(
    plugin: *const PfPlugin,
    sample_rate: f64,
    channels: u32,
) -> bool {
    panics::caught(false, || {
        let channels = channels as usize;
        if !(1..=MAX_CHANNELS).contains(&channels) {
            return false;
        }
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }
            .analysis()
            .as_mut()
            .is_some_and(|analysis| analysis.begin_clip(sample_rate, channels))
    })
}

/// The clip's next `frames` frames, after a begin that returned true.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `inputs` holds `channels` pointers, each to `frames` samples.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_analysis_add(
    plugin: *const PfPlugin,
    inputs: *const *const f32,
    channels: u32,
    frames: u32,
) {
    panics::caught((), || {
        let channels = (channels as usize).min(MAX_CHANNELS);
        if inputs.is_null() || frames == 0 {
            return;
        }
        let mut slices: [&[f32]; MAX_CHANNELS] = [&[], &[]];
        for (channel, samples) in slices.iter_mut().enumerate().take(channels) {
            // SAFETY: the caller passes `channels` pointers, each to `frames` readable samples.
            *samples = unsafe { slice::from_raw_parts(*inputs.add(channel), frames as usize) };
        }
        // SAFETY: the caller passes a live instance.
        if let Some(analysis) = unsafe { glued(plugin) }.analysis().as_mut() {
            analysis.add(&slices[..channels]);
        }
    });
}

/// The host ended the run over the clips selected.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_analysis_end_run(plugin: *const PfPlugin) {
    panics::caught((), || {
        // SAFETY: the caller passes a live instance.
        if let Some(analysis) = unsafe { glued(plugin) }.analysis().as_mut() {
            analysis.end_run();
        }
    });
}

/// The clip ends, after a begin that returned true.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_analysis_end(plugin: *const PfPlugin) {
    panics::caught((), || {
        // SAFETY: the caller passes a live instance.
        if let Some(analysis) = unsafe { glued(plugin) }.analysis().as_mut() {
            analysis.end_clip();
        }
    });
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use plugframe::{
        Analysis, Block, Parameter, Parameters, Plugin, PluginError, Processor, Setup,
    };

    use super::*;
    use crate::abi::plugin::{new, plugframe_free};

    thread_local! {
        /// What the test plugin's analysis saw: each clip's frames, and the runs begun and ended.
        static SEEN: Rc<RefCell<(Vec<usize>, usize, usize)>> = Rc::default();
    }

    struct Counting;

    impl Analysis for Counting {
        fn begin_run(&mut self) {
            SEEN.with(|seen| seen.borrow_mut().1 += 1);
        }

        fn begin_clip(&mut self, _sample_rate: f64, _channels: usize) -> bool {
            SEEN.with(|seen| seen.borrow_mut().0.push(0));
            true
        }

        fn add(&mut self, channels: &[&[f32]]) {
            SEEN.with(|seen| {
                if let Some(frames) = seen.borrow_mut().0.last_mut() {
                    *frames += channels[0].len();
                }
            });
        }

        fn end_clip(&mut self) {}

        fn end_run(&mut self) {
            SEEN.with(|seen| seen.borrow_mut().2 += 1);
        }
    }

    struct Passing;

    impl Processor for Passing {
        fn process(&mut self, _block: &mut Block<'_, '_>) {}

        fn reset(&mut self) {}
    }

    struct Analysed;

    impl Plugin for Analysed {
        const NAME: &'static str = "Analysed";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        type Processor = Passing;

        fn new() -> Self {
            Analysed
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }

        fn analysis(&self) -> Option<Box<dyn Analysis>> {
            Some(Box::new(Counting))
        }
    }

    #[test]
    fn each_clip_reaches_the_analysis_and_more_than_stereo_does_not() {
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before.
        unsafe {
            let plugin = new::<Analysed>(c"test".as_ptr());
            let left = [0.5f32; 64];
            let inputs = [left.as_ptr(), left.as_ptr()];
            plugframe_analysis_run(plugin);
            assert!(plugframe_analysis_begin(plugin, 48_000.0, 2));
            plugframe_analysis_add(plugin, inputs.as_ptr(), 2, 64);
            plugframe_analysis_add(plugin, inputs.as_ptr(), 2, 10);
            plugframe_analysis_end(plugin);
            assert!(!plugframe_analysis_begin(plugin, 48_000.0, 6));
            plugframe_analysis_end_run(plugin);
            plugframe_free(plugin);
        }
        SEEN.with(|seen| assert_eq!(*seen.borrow(), (vec![74], 1, 1)));
    }
}
