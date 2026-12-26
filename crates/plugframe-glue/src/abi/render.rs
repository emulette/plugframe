//! An AudioSuite render through the processing, as the AAX glue's host processor runs it for each AudioSuite plugin,
//! the processing one and the analysis one: each clip from a fresh processor, and each window of it aligned with the
//! clip, the processor reading ahead of the window by its latency.

use std::ffi::c_void;
use std::mem::offset_of;
use std::ptr;
use std::slice;
use std::sync::atomic::Ordering;

use plugframe::wrapper::{MAX_CHANNELS, OnStack, Outcome};
use plugframe::{Buses, Layout, Transport, panics};

use super::layout;
use super::plugin::{PfPlugin, glued};
use crate::glued::Glued;

/// How the glue reads the clip a render processes: `read` writes up to `frames` frames from `location`, in frames from
/// the clip's start, into each of `channels` pointers, and as many of the key's, at the same location, to `key` where
/// it is not null, and returns how many it wrote: fewer, or none, where it has no more, as past the clip's end, which is
/// `length` frames from its start; it may give what the track has there.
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
        key: *mut f32,
    ) -> u32,
    /// How many frames the clip has.
    pub length: i64,
}

// The C header asserts the same layout, so that a field changed on one side only stops the build.
const _: () = assert!(
    size_of::<PfClipReader>() == 24
        && offset_of!(PfClipReader, read) == 8
        && offset_of!(PfClipReader, length) == 16
);

/// The host starts a preview, or ended it, before the passes it makes for it: the renders that begin from now on have it
/// in their processors' set-up (`Setup::preview`), and with `analysis`, for the analysis AudioSuite plugin's instance,
/// the analysis is told where it changed. Not called during `plugframe_render`.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_set_preview(
    plugin: *const PfPlugin,
    previewing: bool,
    analysis: bool,
) {
    panics::caught((), || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.set_preview(previewing, analysis);
    });
}

/// A render of a clip in the layout numbered `layout` starts (`plugframe_layout_of` gives a clip's), `ahead` frames
/// ahead of the clip, at that negative location: processing is set up afresh in it, as `plugframe_prepare` sets it up,
/// and the processor is to be given the clip's first frames, as many as its latency less `ahead`, before the first
/// window; whether the plugin can run so. With `scan`, a plugin that scans clips (`Plugin::SCANS_CLIPS`) is given the
/// clip to scan before the first window, as the processing AudioSuite plugin's renders do and the analysis plugin's do
/// not. The first render of a run of the analysis, and one that follows a clip the run analysed since the last,
/// tells the analysis its analysis ended (`Analysis::end_analysis`) before processing is set up. Not called
/// during `plugframe_render`.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_render_begin(
    plugin: *const PfPlugin,
    sample_rate: f64,
    layout: u32,
    max_frames: u32,
    ahead: u32,
    scan: bool,
) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a live instance.
        let (instance, glued) = unsafe { (&*plugin, glued(plugin)) };
        glued.end_analysis();
        let prepared = layout::layout(layout).is_some_and(|layout| {
            // Pro Tools gives an AudioSuite render's key in mono, as an insert's.
            glued.prepare(
                sample_rate,
                Buses::effect(layout),
                glued.sidechain().then_some(Layout::Mono),
                max_frames as usize,
            )
        });
        // By the first window, at `-ahead`, the processor has heard the clip as far as `latency - ahead`. A render
        // further ahead than the latency gives it none.
        let latency = if prepared { glued.latency() } else { 0 };
        instance.ahead.store(ahead, Ordering::Relaxed);
        instance
            .unscanned
            .store(prepared && scan && glued.scans_clips(), Ordering::Relaxed);
        instance
            .unprimed
            .store(latency.saturating_sub(ahead), Ordering::Relaxed);
        prepared
    })
}

/// What `plugframe_render` returns: the window is rendered.
pub(super) const PF_RENDER_DONE: u32 = 0;
/// The channels are not the layout's: nothing is written.
pub(super) const PF_RENDER_REFUSED: u32 = 1;
/// The processor could not process a block: the outputs hold what it left in them.
pub(super) const PF_RENDER_FAILED: u32 = 2;

/// Renders the window of `frames` frames at `location` of the clip, in frames from its start, negative ahead of it,
/// into `outputs`: the processor's output for them, read from `reader` as far ahead as its latency; the clip's first
/// frames, as many less how far ahead of the clip the render started, go to the processor before the first window's.
/// Past what the reader gives, the processor is given silence. With `keyed`, the reader gives the key too, which the
/// processor reads as the block's key, in step with the clip. One of `PF_RENDER_*`: `PF_RENDER_REFUSED` for `channels`
/// other than the layout's `plugframe_render_begin` set up, which writes nothing, and `PF_RENDER_FAILED` where the
/// processor could not process a block of it (`Block::fail`), one it was given before the first window among them.
/// Without `outputs` or `frames` it writes nothing, and is done.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `outputs` holds `channels` pointers, each to `frames` writable
/// samples, not overlapping one another; `reader` reads into them.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_render(
    plugin: *const PfPlugin,
    reader: PfClipReader,
    outputs: *const *mut f32,
    channels: u32,
    keyed: bool,
    location: i64,
    frames: u32,
) -> u32 {
    panics::caught(PF_RENDER_FAILED, || {
        // SAFETY: the caller passes a live instance.
        let (instance, glued) = unsafe { (&*plugin, glued(plugin)) };
        let channels = channels as usize;
        if channels != glued.layout().channels() {
            return PF_RENDER_REFUSED;
        }
        if outputs.is_null() || frames == 0 {
            return PF_RENDER_DONE;
        }
        let latency = i64::from(glued.latency());
        let ahead = i64::from(instance.ahead.load(Ordering::Relaxed));
        let mut pointers = OnStack::<*mut f32, MAX_CHANNELS>::new();
        for channel in 0..channels {
            // SAFETY: the caller passes `channels` pointers.
            pointers.push(unsafe { *outputs.add(channel) });
        }
        let pointers = &pointers[..];
        if instance.unscanned.swap(false, Ordering::Relaxed) {
            // SAFETY: each output holds `frames` writable samples.
            unsafe { scan(glued, reader, pointers, keyed, frames as usize) };
        }
        let mut failed = false;
        // The processor's output for the frames ahead is not the clip's: the first window's writes over it.
        loop {
            let unprimed = instance.unprimed.load(Ordering::Relaxed);
            if unprimed == 0 {
                break;
            }
            let part = unprimed.min(frames);
            // SAFETY: each output holds `frames` writable samples, of which this writes `part`.
            failed |= unsafe {
                window(
                    glued,
                    reader,
                    pointers,
                    keyed,
                    latency - ahead - i64::from(unprimed),
                    part as usize,
                )
            };
            instance.unprimed.store(unprimed - part, Ordering::Relaxed);
        }
        // SAFETY: each output holds `frames` writable samples.
        failed |= unsafe {
            window(
                glued,
                reader,
                pointers,
                keyed,
                location + latency,
                frames as usize,
            )
        };
        if failed {
            PF_RENDER_FAILED
        } else {
            PF_RENDER_DONE
        }
    })
}

/// Gives the processor the clip to scan, from its first frame to its last, whatever the reader has past it, read
/// `frames` at a time into `outputs`, and with `keyed` the key's too, in step.
///
/// # Safety
///
/// Each of `outputs` points to `frames` writable samples, not overlapping another.
unsafe fn scan(
    glued: &dyn Glued,
    reader: PfClipReader,
    outputs: &[*mut f32],
    keyed: bool,
    frames: usize,
) {
    let mut key = if keyed { vec![0.0; frames] } else { Vec::new() };
    let key_pointer = if keyed {
        key.as_mut_ptr()
    } else {
        ptr::null_mut()
    };
    let mut location = 0;
    loop {
        let left = usize::try_from(reader.length.saturating_sub(location)).unwrap_or(0);
        let part = frames.min(left);
        if part == 0 {
            break;
        }
        let read = ((reader.read)(
            reader.context,
            location,
            part as u32,
            outputs.as_ptr(),
            key_pointer,
        ) as usize)
            .min(part);
        if read == 0 {
            break;
        }
        let mut channels = OnStack::<&[f32], MAX_CHANNELS>::new();
        for &output in outputs {
            // SAFETY: the caller passes `frames` samples, of which the reader wrote `read`, which nothing writes while
            // the slice lives.
            channels.push(unsafe { slice::from_raw_parts(output, read) });
        }
        let keys = [&key[..read.min(key.len())]];
        glued.scan_clip(&channels, keyed.then_some(&keys[..]));
        // Fewer than asked: the reader has no more.
        if read < part {
            break;
        }
        location += read as i64;
    }
}

/// Reads `frames` frames of the clip from `location` into `outputs`, and with `keyed` the key's into a block's key,
/// silence past what the reader gave, and processes them in place; whether the processor could not. An offline render, so
/// the key's buffer is made for the window.
///
/// # Safety
///
/// Each of `outputs` points to `frames` writable samples, not overlapping another.
unsafe fn window(
    glued: &dyn Glued,
    reader: PfClipReader,
    outputs: &[*mut f32],
    keyed: bool,
    location: i64,
    frames: usize,
) -> bool {
    let mut key = if keyed { vec![0.0; frames] } else { Vec::new() };
    let key_pointer = if keyed {
        key.as_mut_ptr()
    } else {
        ptr::null_mut()
    };
    let read = ((reader.read)(
        reader.context,
        location,
        frames as u32,
        outputs.as_ptr(),
        key_pointer,
    ) as usize)
        .min(frames);
    if let Some(past) = key.get_mut(read..) {
        past.fill(0.0);
    }
    let mut buffers = OnStack::<&mut [f32], MAX_CHANNELS>::new();
    for &output in outputs {
        // SAFETY: the caller passes `frames` writable samples, which nothing else refers to while the slice lives.
        let buffer = unsafe { slice::from_raw_parts_mut(output, frames) };
        buffer[read..].fill(0.0);
        buffers.push(buffer);
    }
    if keyed {
        glued.hold_key(Some(&[&key[..]]));
    }
    // A clip has no playback: its transport says nothing.
    glued.process(frames, &mut buffers, Transport::default()) == Outcome::Failed
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;
    use crate::abi::layout::PF_LAYOUT_NONE;
    use crate::abi::plugin::tests::{Delayed, LATENCY};
    use crate::abi::plugin::{
        PF_KIND_EFFECT, new, plugframe_free, plugframe_head_at, plugframe_layout_of,
    };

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
        _key: *mut f32,
    ) -> u32 {
        CLIP_FRAMES.with(|clip| {
            let clip = clip.borrow();
            // SAFETY: the render passes one channel of `frames` writable samples.
            let channel = unsafe { slice::from_raw_parts_mut(*channels, frames as usize) };
            // Ahead of the clip, silence, as Pro Tools gives ahead of the selection.
            let silent = usize::try_from(-location).unwrap_or(0).min(channel.len());
            channel[..silent].fill(0.0);
            let start = usize::try_from(location).unwrap_or(0).min(clip.len());
            let read = (channel.len() - silent).min(clip.len() - start);
            channel[silent..silent + read].copy_from_slice(&clip[start..start + read]);
            (silent + read) as u32
        })
    }

    #[test]
    fn a_render_is_the_processor_s_output_aligned_with_the_clip() {
        let reader = PfClipReader {
            context: ptr::null_mut(),
            read,
            length: CLIP as i64,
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
                    WINDOW as u32,
                    0,
                    false
                ));
                for location in (0..CLIP).step_by(WINDOW) {
                    assert_eq!(
                        plugframe_render(
                            plugin,
                            reader,
                            [window.as_mut_ptr()].as_ptr(),
                            1,
                            false,
                            location as i64,
                            WINDOW as u32,
                        ),
                        PF_RENDER_DONE
                    );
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

    /// How far ahead of its input the test plugin sounds, less than its latency.
    const HEAD: u32 = 1_500;

    /// Delays its input by the latency and adds the input undelayed at half its level: each sound starts a latency
    /// early. It asks for a head of `ASKED`.
    struct Headed<const ASKED: u32>;

    impl<const ASKED: u32> plugframe::Plugin for Headed<ASKED> {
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
            ASKED
        }
    }

    struct PreEchoing;

    impl plugframe::Processor for PreEchoing {
        fn process(&mut self, block: &mut plugframe::Block<'_, '_>) {
            let delayed = block.delayed_input(0).to_vec();
            for (sample, delayed) in block.channels()[0].iter_mut().zip(delayed) {
                *sample = delayed + 0.5 * *sample;
            }
        }

        fn reset(&mut self) {}
    }

    #[test]
    fn a_plugin_s_head_is_at_most_its_latency() {
        // SAFETY: the formats are nul-terminated strings; each instance is freed below and used only before.
        unsafe {
            for (plugin, head) in [
                (new::<Headed<HEAD>>(c"test".as_ptr(), PF_KIND_EFFECT), HEAD),
                (
                    new::<Headed<{ u32::MAX }>>(c"test".as_ptr(), PF_KIND_EFFECT),
                    LATENCY as u32,
                ),
            ] {
                let mono = plugframe_layout_of(plugin, 1);
                assert_eq!(plugframe_head_at(plugin, 48_000.0, mono), head);
                assert_eq!(plugframe_head_at(plugin, 48_000.0, PF_LAYOUT_NONE), 0);
                plugframe_free(plugin);
            }
        }
    }

    #[test]
    fn a_render_ahead_of_the_clip_keeps_the_sound_ahead_of_it() {
        let reader = PfClipReader {
            context: ptr::null_mut(),
            read,
            length: CLIP as i64,
        };
        let clip: Vec<f32> = CLIP_FRAMES.with(|clip| clip.borrow().clone());
        let at = |frame: i64| {
            usize::try_from(frame)
                .ok()
                .and_then(|frame| clip.get(frame))
                .copied()
                .unwrap_or(0.0)
        };
        // As far ahead as the plugin's head, and, as for the analysis plugin's clip in a layout of a shorter head than
        // its longest, further ahead than its latency.
        for ahead in [HEAD, LATENCY as u32 + 700] {
            let mut rendered = Vec::new();
            let mut window = [0.0f32; WINDOW];
            // SAFETY: as above.
            unsafe {
                let plugin = new::<Headed<HEAD>>(c"test".as_ptr(), PF_KIND_EFFECT);
                assert!(plugframe_render_begin(
                    plugin,
                    48_000.0,
                    plugframe_layout_of(plugin, 1),
                    WINDOW as u32,
                    ahead,
                    false
                ));
                for location in (-i64::from(ahead)..CLIP as i64).step_by(WINDOW) {
                    assert_eq!(
                        plugframe_render(
                            plugin,
                            reader,
                            [window.as_mut_ptr()].as_ptr(),
                            1,
                            false,
                            location,
                            WINDOW as u32,
                        ),
                        PF_RENDER_DONE
                    );
                    rendered.extend_from_slice(&window);
                }
                plugframe_free(plugin);
            }
            // Each frame from `ahead` frames ahead of the clip: the clip's frame there and half the frame a latency
            // later, silence outside the clip.
            for (index, &sample) in rendered.iter().enumerate() {
                let frame = index as i64 - i64::from(ahead);
                assert_eq!(
                    sample,
                    at(frame) + 0.5 * at(frame + LATENCY as i64),
                    "ahead {ahead}, frame {frame}"
                );
            }
        }
    }

    #[test]
    fn a_render_whose_reader_has_more_than_the_clip_hears_it_past_the_clip_s_end() {
        // A clip that ends within a window, in a track that goes on for less than the processor reads ahead.
        const SHORT: usize = CLIP - LATENCY / 2;
        let reader = PfClipReader {
            context: ptr::null_mut(),
            read,
            length: SHORT as i64,
        };
        let mut rendered = Vec::new();
        let mut window = [0.0f32; WINDOW];
        // SAFETY: as above.
        unsafe {
            let plugin = new::<Headed<0>>(c"test".as_ptr(), PF_KIND_EFFECT);
            assert!(plugframe_render_begin(
                plugin,
                48_000.0,
                plugframe_layout_of(plugin, 1),
                WINDOW as u32,
                0,
                false
            ));
            for location in (0..SHORT).step_by(WINDOW) {
                let frames = WINDOW.min(SHORT - location);
                assert_eq!(
                    plugframe_render(
                        plugin,
                        reader,
                        [window.as_mut_ptr()].as_ptr(),
                        1,
                        false,
                        location as i64,
                        frames as u32,
                    ),
                    PF_RENDER_DONE
                );
                rendered.extend_from_slice(&window[..frames]);
            }
            plugframe_free(plugin);
        }
        let track: Vec<f32> = CLIP_FRAMES.with(|track| track.borrow().clone());
        for (frame, &sample) in rendered.iter().enumerate() {
            let ahead = track.get(frame + LATENCY).copied().unwrap_or(0.0);
            assert_eq!(sample, track[frame] + 0.5 * ahead, "frame {frame}");
        }
    }

    thread_local! {
        /// What the scanning test's processors scanned: the frames, and the clip's and the key's peaks.
        static SCANNED: Cell<(usize, f32, f32)> = const { Cell::new((0, 0.0, 0.0)) };
    }

    /// Scans its clips where `SCANS` says so.
    struct Scanning<const SCANS: bool>;

    impl<const SCANS: bool> plugframe::Plugin for Scanning<SCANS> {
        const NAME: &'static str = "Scanning";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [plugframe::Parameter] = &[];
        const SIDECHAIN: bool = true;
        const SCANS_CLIPS: bool = SCANS;
        type Processor = Scanner;

        fn new() -> Self {
            Scanning
        }

        fn processor(
            &self,
            _setup: &plugframe::Setup,
            _parameters: &plugframe::Parameters,
        ) -> Result<Scanner, plugframe::PluginError> {
            Ok(Scanner(0.0))
        }
    }

    /// Writes the peak of the clip it scanned over its output.
    struct Scanner(f32);

    impl plugframe::Processor for Scanner {
        fn process(&mut self, block: &mut plugframe::Block<'_, '_>) {
            block.channels()[0].fill(self.0);
        }

        fn reset(&mut self) {}

        fn scan_clip(&mut self, channels: &[&[f32]], key: Option<&[&[f32]]>) {
            let peak = |channel: &[f32]| {
                channel
                    .iter()
                    .fold(0.0f32, |peak, &sample| peak.max(sample.abs()))
            };
            self.0 = self.0.max(peak(channels[0]));
            let key_peak = key.map_or(0.0, |key| peak(key[0]));
            SCANNED.with(|scanned| {
                let (frames, clip, key) = scanned.get();
                scanned.set((
                    frames + channels[0].len(),
                    clip.max(self.0),
                    key.max(key_peak),
                ));
            });
        }
    }

    /// Renders a clip of the track's first `length` frames with `P` from a render begun with `scan`, twice, as a preview
    /// loops; each render's first window.
    fn first_windows<P: plugframe::Plugin>(scan: bool, length: usize) -> Vec<[f32; WINDOW]> {
        let reader = PfClipReader {
            context: ptr::null_mut(),
            read: read_keyed,
            length: length as i64,
        };
        let mut first = Vec::new();
        // SAFETY: as above.
        unsafe {
            let plugin = new::<P>(c"test".as_ptr(), PF_KIND_EFFECT);
            for _ in 0..2 {
                assert!(plugframe_render_begin(
                    plugin,
                    48_000.0,
                    plugframe_layout_of(plugin, 1),
                    WINDOW as u32,
                    0,
                    scan
                ));
                let mut window = [0.0f32; WINDOW];
                for location in (0..length).step_by(WINDOW) {
                    assert_eq!(
                        plugframe_render(
                            plugin,
                            reader,
                            [window.as_mut_ptr()].as_ptr(),
                            1,
                            true,
                            location as i64,
                            WINDOW as u32,
                        ),
                        PF_RENDER_DONE
                    );
                    if location == 0 {
                        first.push(window);
                    }
                }
            }
            plugframe_free(plugin);
        }
        first
    }

    #[test]
    fn a_plugin_that_scans_clips_processes_each_from_its_first_frame_with_what_it_scanned() {
        // Each render scans the whole clip and its key before processing: its first frame has the clip's peak. What the
        // track has past the clip is no part of it, whether the clip ends within a window or with one.
        for length in [CLIP, CLIP - 100, 2 * WINDOW] {
            SCANNED.with(|scanned| scanned.set((0, 0.0, 0.0)));
            for window in first_windows::<Scanning<true>>(true, length) {
                assert!(window.iter().all(|&sample| sample == length as f32));
            }
            assert_eq!(
                SCANNED.with(Cell::get),
                (2 * length, length as f32, key_at(length - 1).abs())
            );
        }
        // Neither a plugin that does not scan, nor the analysis plugin's render, scans.
        SCANNED.with(|scanned| scanned.set((0, 0.0, 0.0)));
        for window in first_windows::<Scanning<false>>(true, CLIP)
            .into_iter()
            .chain(first_windows::<Scanning<true>>(false, CLIP))
        {
            assert!(window.iter().all(|&sample| sample == 0.0));
        }
        assert_eq!(SCANNED.with(Cell::get).0, 0);
    }

    /// The key the keyed test reads: each frame its number from 1, negated.
    fn key_at(location: usize) -> f32 {
        -((location + 1) as f32)
    }

    extern "C" fn read_keyed(
        context: *mut c_void,
        location: i64,
        frames: u32,
        channels: *const *mut f32,
        key: *mut f32,
    ) -> u32 {
        let read = read(context, location, frames, channels, ptr::null_mut());
        if !key.is_null() {
            // SAFETY: the render passes a key of `frames` writable samples.
            let key = unsafe { slice::from_raw_parts_mut(key, frames as usize) };
            for (frame, sample) in key.iter_mut().enumerate().take(read as usize) {
                *sample = key_at(location as usize + frame);
            }
        }
        read
    }

    /// Writes the key over its output, delayed by the latency as the bypass delays the input.
    struct KeyEchoing(Vec<f32>);

    impl plugframe::Processor for KeyEchoing {
        fn process(&mut self, block: &mut plugframe::Block<'_, '_>) {
            let key = block.key().map(|key| key[0].to_vec());
            for (frame, sample) in block.channels()[0].iter_mut().enumerate() {
                self.0.push(key.as_ref().map_or(0.0, |key| key[frame]));
                *sample = if self.0.len() > LATENCY {
                    self.0[self.0.len() - 1 - LATENCY]
                } else {
                    0.0
                };
            }
        }

        fn reset(&mut self) {
            self.0.clear();
        }
    }

    struct Keyed;

    impl plugframe::Plugin for Keyed {
        const NAME: &'static str = "Keyed";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [plugframe::Parameter] = &[];
        const SIDECHAIN: bool = true;
        type Processor = KeyEchoing;

        fn new() -> Self {
            Keyed
        }

        fn processor(
            &self,
            _setup: &plugframe::Setup,
            _parameters: &plugframe::Parameters,
        ) -> Result<KeyEchoing, plugframe::PluginError> {
            Ok(KeyEchoing(Vec::new()))
        }

        fn latency(&self, _setup: &plugframe::Setup, _parameters: &plugframe::Parameters) -> u32 {
            LATENCY as u32
        }
    }

    #[test]
    fn a_keyed_render_gives_the_processor_the_key_in_step_with_the_clip() {
        let reader = PfClipReader {
            context: ptr::null_mut(),
            read: read_keyed,
            length: CLIP as i64,
        };
        let mut rendered = Vec::new();
        let mut window = [0.0f32; WINDOW];
        // SAFETY: as above.
        unsafe {
            let plugin = new::<Keyed>(c"test".as_ptr(), PF_KIND_EFFECT);
            assert!(plugframe_render_begin(
                plugin,
                48_000.0,
                plugframe_layout_of(plugin, 1),
                WINDOW as u32,
                0,
                false
            ));
            for location in (0..CLIP).step_by(WINDOW) {
                assert_eq!(
                    plugframe_render(
                        plugin,
                        reader,
                        [window.as_mut_ptr()].as_ptr(),
                        1,
                        true,
                        location as i64,
                        WINDOW as u32,
                    ),
                    PF_RENDER_DONE
                );
                rendered.extend_from_slice(&window);
            }
            plugframe_free(plugin);
        }
        // The key at each frame of the clip, aligned as the clip is, and silence past its end.
        for (frame, &sample) in rendered.iter().enumerate() {
            let expected = if frame < CLIP { key_at(frame) } else { 0.0 };
            assert_eq!(sample, expected, "frame {frame}");
        }
    }

    /// Fails the first block it is given, and the one of the clip's third window; it holds how many frames it was given.
    struct FailingTwice(usize);

    impl plugframe::Processor for FailingTwice {
        fn process(&mut self, block: &mut plugframe::Block<'_, '_>) {
            if self.0 == 0 || self.0 == LATENCY + 2 * WINDOW {
                block.fail();
            }
            self.0 += block.frames();
        }

        fn reset(&mut self) {}
    }

    struct Failing;

    impl plugframe::Plugin for Failing {
        const NAME: &'static str = "Failing";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [plugframe::Parameter] = &[];
        type Processor = FailingTwice;

        fn new() -> Self {
            Failing
        }

        fn processor(
            &self,
            _setup: &plugframe::Setup,
            _parameters: &plugframe::Parameters,
        ) -> Result<FailingTwice, plugframe::PluginError> {
            Ok(FailingTwice(0))
        }

        fn latency(&self, _setup: &plugframe::Setup, _parameters: &plugframe::Parameters) -> u32 {
            LATENCY as u32
        }
    }

    #[test]
    fn a_window_fails_where_the_processor_could_not_process_a_block_given_for_it() {
        let reader = PfClipReader {
            context: ptr::null_mut(),
            read,
            length: CLIP as i64,
        };
        let mut window = [0.0f32; WINDOW];
        // SAFETY: as above.
        unsafe {
            let plugin = new::<Failing>(c"test".as_ptr(), PF_KIND_EFFECT);
            assert!(plugframe_render_begin(
                plugin,
                48_000.0,
                plugframe_layout_of(plugin, 1),
                WINDOW as u32,
                0,
                false
            ));
            let rendered: Vec<u32> = (0..4 * WINDOW)
                .step_by(WINDOW)
                .map(|location| {
                    plugframe_render(
                        plugin,
                        reader,
                        [window.as_mut_ptr()].as_ptr(),
                        1,
                        false,
                        location as i64,
                        WINDOW as u32,
                    )
                })
                .collect();
            plugframe_free(plugin);
            // The first is the one given ahead of the first window, for the latency.
            assert_eq!(
                rendered,
                [
                    PF_RENDER_FAILED,
                    PF_RENDER_DONE,
                    PF_RENDER_FAILED,
                    PF_RENDER_DONE
                ]
            );
        }
    }

    #[test]
    fn a_render_of_other_channels_than_the_layout_s_is_refused() {
        let reader = PfClipReader {
            context: ptr::null_mut(),
            read,
            length: CLIP as i64,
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
                WINDOW as u32,
                0,
                false
            ));
            assert_eq!(
                plugframe_render(
                    plugin,
                    reader,
                    [left.as_mut_ptr(), right.as_mut_ptr()].as_ptr(),
                    2,
                    false,
                    0,
                    WINDOW as u32,
                ),
                PF_RENDER_REFUSED
            );
            assert_eq!(
                plugframe_render(plugin, reader, [].as_ptr(), 0, false, 0, WINDOW as u32,),
                PF_RENDER_REFUSED
            );
            plugframe_free(plugin);
        }
        assert!(
            left.iter().chain(&right).all(|&sample| sample == 7.0),
            "nothing written"
        );
    }
}
