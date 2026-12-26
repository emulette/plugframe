//! The plugin's analysis of clips, as the AAX glue's AudioSuite host processor hands it over: each run the host starts
//! over the clips selected, and in it each clip, begun, given block by block and ended. Its render passes leave the
//! audio as it is.

use std::slice;

use plugframe::panics;
use plugframe::wrapper::{MAX_CHANNELS, OnStack};

use super::layout;
use super::plugin::{PfPlugin, glued};

/// The host starts a run over the clips selected.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_analysis_run(plugin: *const PfPlugin) {
    panics::caught((), || {
        // SAFETY: the caller passes a live instance.
        let glued = unsafe { glued(plugin) };
        glued.analysis_run(true);
        if let Some(analysis) = glued.analysis().as_mut() {
            analysis.begin_run();
        }
    });
}

/// A clip in the layout numbered `layout` starts (`plugframe_layout_of` gives a clip's); whether it is analysed: not by
/// a plugin without an analysis, nor in no layout.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_analysis_begin(
    plugin: *const PfPlugin,
    sample_rate: f64,
    layout: u32,
) -> bool {
    panics::caught(false, || {
        let Some(layout) = layout::layout(layout) else {
            return false;
        };
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }
            .analysis()
            .as_mut()
            .is_some_and(|analysis| analysis.begin_clip(sample_rate, layout))
    })
}

/// The clip's next `frames` frames, after a begin that returned true.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `inputs` holds `channels` pointers, each to `frames` samples.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_analysis_add(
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
        let mut slices = OnStack::<&[f32], MAX_CHANNELS>::new();
        for channel in 0..channels {
            // SAFETY: the caller passes `channels` pointers, each to `frames` readable samples.
            slices.push(unsafe { slice::from_raw_parts(*inputs.add(channel), frames as usize) });
        }
        // SAFETY: the caller passes a live instance.
        if let Some(analysis) = unsafe { glued(plugin) }.analysis().as_mut() {
            analysis.add(&slices);
        }
    });
}

/// The host ended the run over the clips selected.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_analysis_end_run(plugin: *const PfPlugin) {
    panics::caught((), || {
        // SAFETY: the caller passes a live instance.
        let glued = unsafe { glued(plugin) };
        glued.analysis_run(false);
        if let Some(analysis) = glued.analysis().as_mut() {
            analysis.end_run();
        }
    });
}

/// The clip ends, after a begin that returned true: the run's next render is told the analysis ended before it.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_analysis_end(plugin: *const PfPlugin) {
    panics::caught((), || {
        // SAFETY: the caller passes a live instance.
        let glued = unsafe { glued(plugin) };
        if let Some(analysis) = glued.analysis().as_mut() {
            analysis.end_clip();
        }
        glued.clip_analysed();
    });
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use plugframe::{Analysis, Layout, Parameter, Parameters, Plugin, PluginError, Setup};

    use super::*;
    use crate::abi::layout::PF_LAYOUT_NONE;
    use crate::abi::plugin::tests::Passing;
    use crate::abi::plugin::{PF_KIND_EFFECT, new, plugframe_free, plugframe_layout_of};
    use crate::abi::render::{plugframe_render_begin, plugframe_set_preview};

    /// What the test plugin's analysis saw: each clip's layout and frames, the runs begun and ended, and the analyses
    /// ended.
    type Seen = (Vec<(Layout, usize)>, usize, usize, usize);

    thread_local! {
        static SEEN: Rc<RefCell<Seen>> = Rc::default();
        /// The previews the test plugin's analysis was told of, and whether each of its processors was made for one.
        static PREVIEWS: RefCell<(Vec<bool>, Vec<bool>)> = RefCell::default();
    }

    struct Counting;

    impl Analysis for Counting {
        fn set_preview(&mut self, previewing: bool) {
            PREVIEWS.with_borrow_mut(|(told, _)| told.push(previewing));
        }

        fn begin_run(&mut self) {
            SEEN.with(|seen| seen.borrow_mut().1 += 1);
        }

        fn begin_clip(&mut self, _sample_rate: f64, layout: Layout) -> bool {
            SEEN.with(|seen| seen.borrow_mut().0.push((layout, 0)));
            true
        }

        fn add(&mut self, channels: &[&[f32]]) {
            SEEN.with(|seen| {
                if let Some((_, frames)) = seen.borrow_mut().0.last_mut() {
                    *frames += channels[0].len();
                }
            });
        }

        fn end_clip(&mut self) {}

        fn end_analysis(&mut self) {
            SEEN.with(|seen| seen.borrow_mut().3 += 1);
        }

        fn end_run(&mut self) {
            SEEN.with(|seen| seen.borrow_mut().2 += 1);
        }
    }

    struct Analysed;

    impl Plugin for Analysed {
        const NAME: &'static str = "Analysed";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        const LAYOUTS: &'static [Layout] =
            &[Layout::Stereo, Layout::Surround71, Layout::Surround512];
        type Processor = Passing;

        fn new() -> Self {
            Analysed
        }

        fn processor(
            &self,
            setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            PREVIEWS.with_borrow_mut(|(_, made)| made.push(setup.preview));
            Ok(Passing)
        }

        fn analysis(&self) -> Option<Box<dyn Analysis>> {
            Some(Box::new(Counting))
        }
    }

    #[test]
    fn each_clip_reaches_the_analysis_in_the_first_layout_with_its_channels() {
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before.
        unsafe {
            let plugin = new::<Analysed>(c"test".as_ptr(), PF_KIND_EFFECT);
            let left = [0.5f32; 64];
            let inputs = [left.as_ptr(), left.as_ptr()];
            plugframe_analysis_run(plugin);
            assert!(plugframe_analysis_begin(
                plugin,
                48_000.0,
                plugframe_layout_of(plugin, 2)
            ));
            plugframe_analysis_add(plugin, inputs.as_ptr(), 2, 64);
            plugframe_analysis_add(plugin, inputs.as_ptr(), 2, 10);
            plugframe_analysis_end(plugin);
            // 8 channels are 7.1, listed before 5.1.2; no layout has 6 or 1.
            assert_eq!(
                plugframe_layout_of(plugin, 8),
                layout::number(Layout::Surround71)
            );
            assert!(plugframe_analysis_begin(
                plugin,
                48_000.0,
                plugframe_layout_of(plugin, 8)
            ));
            plugframe_analysis_end(plugin);
            assert_eq!(plugframe_layout_of(plugin, 6), PF_LAYOUT_NONE);
            assert_eq!(plugframe_layout_of(plugin, 1), PF_LAYOUT_NONE);
            assert!(!plugframe_analysis_begin(plugin, 48_000.0, PF_LAYOUT_NONE));
            plugframe_analysis_end_run(plugin);
            plugframe_free(plugin);
        }
        SEEN.with(|seen| {
            assert_eq!(
                *seen.borrow(),
                (vec![(Layout::Stereo, 74), (Layout::Surround71, 0)], 1, 1, 0)
            );
        });
    }

    #[test]
    fn the_analysis_ends_before_a_run_s_first_render() {
        let stereo = layout::number(Layout::Stereo);
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before.
        let ended = unsafe {
            let plugin = new::<Analysed>(c"test".as_ptr(), PF_KIND_EFFECT);
            let render = || {
                assert!(plugframe_render_begin(
                    plugin, 48_000.0, stereo, 64, 0, false
                ));
            };
            let ended = || SEEN.with(|seen| seen.borrow().3);
            plugframe_analysis_run(plugin);
            assert!(plugframe_analysis_begin(plugin, 48_000.0, stereo));
            plugframe_analysis_end(plugin);
            let before_render = ended();
            render();
            render();
            plugframe_analysis_end_run(plugin);
            // An Analyze, which renders nothing; then a render outside a run.
            plugframe_analysis_run(plugin);
            plugframe_analysis_end_run(plugin);
            render();
            let ended = (before_render, ended());
            plugframe_free(plugin);
            ended
        };
        assert_eq!(ended, (0, 1));
    }

    #[test]
    fn the_analysis_ends_again_before_a_render_that_follows_another_analysis() {
        let stereo = layout::number(Layout::Stereo);
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before.
        let ended = unsafe {
            let plugin = new::<Analysed>(c"test".as_ptr(), PF_KIND_EFFECT);
            let render = || {
                assert!(plugframe_render_begin(
                    plugin, 48_000.0, stereo, 64, 0, false
                ));
            };
            let analyse = || {
                assert!(plugframe_analysis_begin(plugin, 48_000.0, stereo));
                plugframe_analysis_end(plugin);
            };
            let ended = || SEEN.with(|seen| seen.borrow().3);
            // A run that analyses and renders each clip in turn, then renders once more without analysing.
            plugframe_analysis_run(plugin);
            analyse();
            render();
            let after_first = ended();
            analyse();
            render();
            let after_second = ended();
            render();
            plugframe_analysis_end_run(plugin);
            let ended = (after_first, after_second, ended());
            plugframe_free(plugin);
            ended
        };
        assert_eq!(ended, (1, 2, 2));
    }

    #[test]
    fn a_preview_reaches_its_renders_set_up_and_the_analysis_once() {
        let stereo = layout::number(Layout::Stereo);
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before.
        unsafe {
            let plugin = new::<Analysed>(c"test".as_ptr(), PF_KIND_EFFECT);
            let render = || {
                assert!(plugframe_render_begin(
                    plugin, 48_000.0, stereo, 64, 0, false
                ));
            };
            render();
            // A start told twice, and an end with no start before it.
            plugframe_set_preview(plugin, false, true);
            plugframe_set_preview(plugin, true, true);
            plugframe_set_preview(plugin, true, true);
            render();
            plugframe_set_preview(plugin, false, true);
            render();
            // A processing instance's.
            plugframe_set_preview(plugin, true, false);
            render();
            plugframe_free(plugin);
        }
        assert_eq!(
            PREVIEWS.take(),
            (vec![true, false], vec![false, true, false, true])
        );
    }
}
