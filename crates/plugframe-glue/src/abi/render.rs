//! An AudioSuite render through the processing, as the AAX glue's host processor runs it for each AudioSuite plugin,
//! the processing one and the analysis one: each clip from a fresh processor, and each window of it aligned with the
//! clip, the processor reading ahead of the window by its latency.

use std::ffi::c_void;
use std::mem::offset_of;
use std::ptr;
use std::slice;
use std::sync::atomic::Ordering;

use plugframe::wrapper::MAX_CHANNELS;
use plugframe::{Buses, Transport, panics};

use super::layout;
use super::plugin::{PfPlugin, glued};
use crate::glued::Glued;

/// How the glue reads the clip a render processes: `read` writes up to `frames` frames from `location`, in frames from
/// the clip's start, into each of `channels` pointers, and returns how many it wrote: fewer, or none, past the clip's
/// end.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PfClipReader {
    /// What `read` is called with.
    pub context: *mut c_void,
    /// Writes the frames and returns how many it wrote.
    pub read: extern "C" fn(
        context: *mut c_void,
        location: i64,
        frames: u32,
        channels: *const *mut f32,
    ) -> u32,
}

// The C header asserts the same layout, so that a field changed on one side only stops the build.
const _: () = assert!(size_of::<PfClipReader>() == 16 && offset_of!(PfClipReader, read) == 8);

/// A render of a clip in the layout numbered `layout` starts (`plugframe_layout_of` gives a clip's): processing is set
/// up afresh in it, as `plugframe_prepare` sets it up, and the processor is to be given the clip's first frames, as
/// many as its latency, before the first window; whether the plugin can run so. Not called during `plugframe_render`.
/// Spike: with a head (`plugframe_head_at`), the render starts that many frames ahead of the clip, at a negative
/// location, and the processor is given as many fewer frames ahead.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub unsafe extern "C" fn plugframe_render_begin(
    plugin: *const PfPlugin,
    sample_rate: f64,
    layout: u32,
    max_frames: u32,
) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a live instance.
        let (instance, glued) = unsafe { (&*plugin, glued(plugin)) };
        let prepared = layout::layout(layout).is_some_and(|layout| {
            glued.prepare(
                sample_rate,
                Buses::effect(layout),
                None,
                max_frames as usize,
            )
        });
        // The render starts `head` frames ahead of the clip: the processor has heard the clip as far as `latency -
        // head` by then, and what it says of the frames before is unprimed.
        let latency = if prepared { glued.latency() } else { 0 };
        let head = if prepared {
            layout::layout(layout).map_or(0, |layout| {
                glued.head_before_set_up(sample_rate, layout).min(latency)
            })
        } else {
            0
        };
        instance.head.store(head, Ordering::Relaxed);
        instance.unprimed.store(latency - head, Ordering::Relaxed);
        prepared
    })
}

/// Renders the window of `frames` frames at `location` of the clip, in frames from its start, into `outputs`: the
/// processor's output for them, read from `reader` as far ahead as its latency; the clip's first frames, as many, go to
/// the processor before the first window's. Past the clip's end the processor is given silence. Whether it rendered:
/// not for `channels` other than the layout's `plugframe_render_begin` set up, which writes nothing. Without `outputs`
/// or `frames` it writes nothing, and returns true.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `outputs` holds `channels` pointers, each to `frames` writable
/// samples, not overlapping one another; `reader` reads into them.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub unsafe extern "C" fn plugframe_render(
    plugin: *const PfPlugin,
    reader: PfClipReader,
    outputs: *const *mut f32,
    channels: u32,
    location: i64,
    frames: u32,
) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a live instance.
        let (instance, glued) = unsafe { (&*plugin, glued(plugin)) };
        let channels = channels as usize;
        if channels != glued.layout().channels() {
            return false;
        }
        if outputs.is_null() || frames == 0 {
            return true;
        }
        let latency = i64::from(glued.latency());
        let head = i64::from(instance.head.load(Ordering::Relaxed));
        let mut pointers = [ptr::null_mut(); MAX_CHANNELS];
        for (channel, pointer) in pointers.iter_mut().enumerate().take(channels) {
            // SAFETY: the caller passes `channels` pointers.
            *pointer = unsafe { *outputs.add(channel) };
        }
        let pointers = &pointers[..channels];
        // The processor's output for the frames ahead is not the clip's: the first window's writes over it.
        loop {
            let unprimed = instance.unprimed.load(Ordering::Relaxed);
            if unprimed == 0 {
                break;
            }
            let part = unprimed.min(frames);
            // SAFETY: each output holds `frames` writable samples, of which this writes `part`.
            unsafe {
                window(
                    glued,
                    reader,
                    pointers,
                    latency - head - i64::from(unprimed),
                    part as usize,
                )
            };
            instance.unprimed.store(unprimed - part, Ordering::Relaxed);
        }
        // SAFETY: each output holds `frames` writable samples.
        unsafe { window(glued, reader, pointers, location + latency, frames as usize) };
        true
    })
}

/// Reads `frames` frames of the clip from `location` into `outputs`, silence past what the reader gave, and processes
/// them in place.
///
/// # Safety
///
/// Each of `outputs` points to `frames` writable samples, not overlapping another.
unsafe fn window(
    glued: &dyn Glued,
    reader: PfClipReader,
    outputs: &[*mut f32],
    location: i64,
    frames: usize,
) {
    let read = ((reader.read)(reader.context, location, frames as u32, outputs.as_ptr()) as usize)
        .min(frames);
    let mut buffers: [&mut [f32]; MAX_CHANNELS] = std::array::from_fn(|_| <&mut [f32]>::default());
    for (buffer, &output) in buffers.iter_mut().zip(outputs) {
        // SAFETY: the caller passes `frames` writable samples, which nothing else refers to while the slice lives.
        *buffer = unsafe { slice::from_raw_parts_mut(output, frames) };
        buffer[read..].fill(0.0);
    }
    // A clip has no playback: its transport says nothing.
    glued.process(frames, &mut buffers[..outputs.len()], Transport::default());
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::abi::plugin::tests::{Delayed, LATENCY};
    use crate::abi::plugin::{PF_KIND_EFFECT, new, plugframe_free, plugframe_layout_of};

    const CLIP: usize = 5_000;
    const WINDOW: usize = 1_024;

    thread_local! {
        /// The clip the test reads: each frame its number from 1.
        static CLIP_FRAMES: RefCell<Vec<f32>> = RefCell::new((1..=CLIP).map(|frame| frame as f32).collect());
    }

    extern "C" fn read(
        _context: *mut c_void,
        location: i64,
        frames: u32,
        channels: *const *mut f32,
    ) -> u32 {
        CLIP_FRAMES.with(|clip| {
            let clip = clip.borrow();
            let start = (location as usize).min(clip.len());
            let read = (frames as usize).min(clip.len() - start);
            // SAFETY: the render passes one channel of `frames` writable samples.
            let channel = unsafe { slice::from_raw_parts_mut(*channels, frames as usize) };
            channel[..read].copy_from_slice(&clip[start..start + read]);
            read as u32
        })
    }

    #[test]
    fn a_render_is_the_processor_s_output_aligned_with_the_clip() {
        let reader = PfClipReader {
            context: ptr::null_mut(),
            read,
        };
        let mut rendered = Vec::new();
        let mut window = [0.0f32; WINDOW];
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before; the
        // output holds a window.
        unsafe {
            let plugin = new::<Delayed>(c"test".as_ptr(), PF_KIND_EFFECT);
            for _ in 0..2 {
                // Each clip from a fresh start.
                rendered.clear();
                assert!(plugframe_render_begin(
                    plugin,
                    48_000.0,
                    plugframe_layout_of(plugin, 1),
                    WINDOW as u32
                ));
                for location in (0..CLIP).step_by(WINDOW) {
                    assert!(plugframe_render(
                        plugin,
                        reader,
                        [window.as_mut_ptr()].as_ptr(),
                        1,
                        location as i64,
                        WINDOW as u32,
                    ));
                    rendered.extend_from_slice(&window);
                }
            }
            plugframe_free(plugin);
        }
        // The processor delays by its latency, which is longer than a window: the render is the clip itself, and
        // silence past its end.
        let clip: Vec<f32> = CLIP_FRAMES.with(|clip| clip.borrow().clone());
        const { assert!(LATENCY > WINDOW) };
        assert_eq!(rendered[..CLIP], clip[..]);
        assert!(rendered[CLIP..].iter().all(|&sample| sample == 0.0));
    }

    /// The test plugin's head, shorter than its latency.
    const HEAD: usize = 1_500;

    /// Delays its input by the latency and adds the input undelayed at half its level: each sound starts `HEAD`
    /// frames early, and so does its render.
    struct Headed;

    impl plugframe::Plugin for Headed {
        const NAME: &'static str = "Headed";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [plugframe::Parameter] = &[];
        type Processor = PreEchoing;

        fn new() -> Self {
            Headed
        }

        fn processor(
            &self,
            _setup: &plugframe::Setup,
            _parameters: &plugframe::Parameters,
        ) -> Result<PreEchoing, plugframe::PluginError> {
            Ok(PreEchoing)
        }

        fn latency(&self, _setup: &plugframe::Setup, _parameters: &plugframe::Parameters) -> u32 {
            LATENCY as u32
        }

        fn head(&self, _setup: &plugframe::Setup, _parameters: &plugframe::Parameters) -> u32 {
            HEAD as u32
        }
    }

    struct PreEchoing;

    impl plugframe::Processor for PreEchoing {
        fn process(&mut self, block: &mut plugframe::Block<'_, '_>) {
            for channel in 0..block.channels().len() {
                let delayed = block.delayed_input(channel).to_vec();
                for (sample, delayed) in block.channels()[channel].iter_mut().zip(delayed) {
                    *sample = delayed + 0.5 * *sample;
                }
            }
        }

        fn reset(&mut self) {}
    }

    #[test]
    fn a_render_with_a_head_starts_that_far_ahead_of_the_clip() {
        let reader = PfClipReader {
            context: ptr::null_mut(),
            read,
        };
        let mut rendered = Vec::new();
        let mut window = [0.0f32; WINDOW];
        // SAFETY: as above.
        unsafe {
            let plugin = new::<Headed>(c"test".as_ptr(), PF_KIND_EFFECT);
            let mono = plugframe_layout_of(plugin, 1);
            assert_eq!(
                crate::abi::plugin::plugframe_head_at(plugin, 48_000.0, mono),
                HEAD as i64
            );
            assert!(plugframe_render_begin(
                plugin,
                48_000.0,
                mono,
                WINDOW as u32
            ));
            for location in (-(HEAD as i64)..CLIP as i64).step_by(WINDOW) {
                assert!(plugframe_render(
                    plugin,
                    reader,
                    [window.as_mut_ptr()].as_ptr(),
                    1,
                    location,
                    WINDOW as u32,
                ));
                rendered.extend_from_slice(&window);
            }
            plugframe_free(plugin);
        }
        // Each rendered frame, from `HEAD` frames ahead of the clip: the clip's frame there and half the frame a
        // latency later, silence outside the clip.
        let clip: Vec<f32> = CLIP_FRAMES.with(|clip| clip.borrow().clone());
        let at = |frame: i64| {
            usize::try_from(frame)
                .ok()
                .and_then(|frame| clip.get(frame))
                .copied()
                .unwrap_or(0.0)
        };
        for (index, &sample) in rendered.iter().enumerate() {
            let frame = index as i64 - HEAD as i64;
            assert_eq!(
                sample,
                at(frame) + 0.5 * at(frame + LATENCY as i64),
                "frame {frame}"
            );
        }
    }

    #[test]
    fn a_render_of_other_channels_than_the_layout_s_is_refused() {
        let reader = PfClipReader {
            context: ptr::null_mut(),
            read,
        };
        let mut left = [7.0f32; WINDOW];
        let mut right = [7.0f32; WINDOW];
        // SAFETY: as above; the outputs hold a window each.
        unsafe {
            let plugin = new::<Delayed>(c"test".as_ptr(), PF_KIND_EFFECT);
            assert!(plugframe_render_begin(
                plugin,
                48_000.0,
                plugframe_layout_of(plugin, 1),
                WINDOW as u32
            ));
            assert!(!plugframe_render(
                plugin,
                reader,
                [left.as_mut_ptr(), right.as_mut_ptr()].as_ptr(),
                2,
                0,
                WINDOW as u32,
            ));
            assert!(!plugframe_render(
                plugin,
                reader,
                [].as_ptr(),
                0,
                0,
                WINDOW as u32
            ));
            plugframe_free(plugin);
        }
        assert!(
            left.iter().chain(&right).all(|&sample| sample == 7.0),
            "nothing written"
        );
    }
}
