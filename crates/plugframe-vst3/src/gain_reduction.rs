//! The gain reduction a plugin with `Plugin::GAIN_REDUCTION_METER` shows its host, through PreSonus'
//! `IGainReductionInfo`: the most of the blocks since the host last asked, so that a host that draws less often than
//! blocks come misses no peak.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use plugframe::panics;
use plugframe::wrapper::gain_adjustment;

use crate::Vst3Plugin;
use crate::component::Component;
use crate::presonus::IGainReductionInfoTrait;

/// How long the last answer stands without a block, in milliseconds. A host draws more often than blocks come, and the
/// longest blocks hosts give, of 8192 frames, last 372 ms at 22.05 kHz: past this, processing has stopped.
const STANDS_MS: u64 = 500;

/// What `ReductionMeter::most` holds with no block since the host last asked.
const NO_BLOCK: u32 = 0;

/// The gain reduction on its way from the audio thread to the host. Nothing here locks or allocates.
pub(crate) struct ReductionMeter {
    /// The most of the blocks since the host last asked: one more than the bits of its decibels, an `f32` from 0 up,
    /// whose bits are in the order of the values, so that a greater reduction is a greater number; or `NO_BLOCK`.
    most: AtomicU32,
    /// The last answer that a block gave, as `f64` bits.
    shown: AtomicU64,
    /// When that was, in milliseconds since `made`.
    shown_at: AtomicU64,
    made: Instant,
}

impl Default for ReductionMeter {
    fn default() -> Self {
        Self {
            most: AtomicU32::new(NO_BLOCK),
            shown: AtomicU64::new(0f64.to_bits()),
            shown_at: AtomicU64::new(0),
            made: Instant::now(),
        }
    }
}

impl ReductionMeter {
    /// On the audio thread, after a block: takes how far it lowered the gain, as `Processor::gain_reduction` has it.
    pub(crate) fn add(&self, reduction: f32) {
        // No sign is left, not a zero's either, whose bits would be above every reduction's.
        let lowered = gain_adjustment(reduction).abs() as f32;
        self.most
            .fetch_max(lowered.to_bits() + 1, Ordering::Relaxed);
    }

    /// What the host shows, `now` after the meter was made: minus the most of the blocks since it last asked; without
    /// one the last answer, until `STANDS_MS` passed, and then 0.
    fn value(&self, now: Duration) -> f64 {
        let now = u64::try_from(now.as_millis()).unwrap_or(u64::MAX);
        let most = self.most.swap(NO_BLOCK, Ordering::Relaxed);
        if let Some(bits) = most.checked_sub(1) {
            let value = gain_adjustment(f32::from_bits(bits));
            self.shown.store(value.to_bits(), Ordering::Relaxed);
            self.shown_at.store(now, Ordering::Relaxed);
            value
        } else if now.saturating_sub(self.shown_at.load(Ordering::Relaxed)) < STANDS_MS {
            f64::from_bits(self.shown.load(Ordering::Relaxed))
        } else {
            0.0
        }
    }
}

impl<P: Vst3Plugin> IGainReductionInfoTrait for Component<P> {
    unsafe fn getGainReductionValueInDb(&self) -> f64 {
        panics::caught(0.0, || self.reduction.value(self.reduction.made.elapsed()))
    }
}

#[cfg(test)]
mod tests {
    use plugframe::{
        Block, Layout, Parameter, Parameters, Plugin, PluginError, Processor, Range, Setup,
    };
    use vst3::ComWrapper;
    use vst3::Steinberg::Vst::{
        AudioBusBuffers, IAudioProcessorTrait, IComponentTrait, ProcessData, ProcessModes_,
        ProcessSetup, SymbolicSampleSizes_,
    };
    use vst3::Steinberg::kResultOk;

    use super::*;
    use crate::enums;
    use crate::presonus::IGainReductionInfo;
    use crate::stream::tests::Kinds;

    /// Lowers the gain by its parameter's decibels.
    struct Reducing;

    struct Lowered(f32);

    impl Processor for Lowered {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            self.0 = block.plain(0usize) as f32;
        }

        fn reset(&mut self) {}

        fn gain_reduction(&self) -> f32 {
            self.0
        }
    }

    impl Plugin for Reducing {
        const NAME: &'static str = "Reducing";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[Parameter::new(
            "reduction",
            "Reduction",
            Range::Linear {
                min: 0.0,
                max: 24.0,
            },
            0.0,
        )];
        const LAYOUTS: &'static [Layout] = &[Layout::Mono];
        const GAIN_REDUCTION_METER: bool = true;
        type Processor = Lowered;

        fn new() -> Self {
            Reducing
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Lowered, PluginError> {
            Ok(Lowered(0.0))
        }
    }

    impl Vst3Plugin for Reducing {
        const CLASS_ID: [u32; 4] = [13, 14, 15, 16];
        const SUBCATEGORIES: &'static str = "Fx";
    }

    /// Processes a block of 8 frames in place.
    fn process(component: &Component<Reducing>) {
        let mut samples = [0.5f32; 8];
        let mut channels = [samples.as_mut_ptr()];
        // SAFETY: AudioBusBuffers is plain C data, all of it null or zero.
        let mut input: AudioBusBuffers = unsafe { std::mem::zeroed() };
        input.numChannels = 1;
        input.__field0.channelBuffers32 = channels.as_mut_ptr();
        let mut output = input;
        // SAFETY: ProcessData is plain C data, all of it null or zero.
        let mut data: ProcessData = unsafe { std::mem::zeroed() };
        data.numSamples = 8;
        data.numInputs = 1;
        data.numOutputs = 1;
        data.inputs = &mut input;
        data.outputs = &mut output;
        // SAFETY: the data, its buses and their channels live for the call.
        assert_eq!(unsafe { component.process(&mut data) }, kResultOk);
    }

    #[test]
    fn a_host_reads_the_most_the_gain_was_lowered_since_it_last_asked_and_none_bypassed() {
        let component = ComWrapper::new(Component::<Reducing>::new());
        let info = component
            .to_com_ptr::<IGainReductionInfo>()
            .expect("a plugin with the meter offers the interface");
        // SAFETY: a plain call on a live component.
        let read = || unsafe { info.getGainReductionValueInDb() };
        assert_eq!(read(), 0.0, "before processing");
        let mut setup = ProcessSetup {
            processMode: enums::as_i32(ProcessModes_::kRealtime),
            symbolicSampleSize: enums::as_i32(SymbolicSampleSizes_::kSample32),
            maxSamplesPerBlock: 8,
            sampleRate: 48_000.0,
        };
        // SAFETY: plain calls on a component, the setup living for its call.
        unsafe {
            assert_eq!(component.setupProcessing(&mut setup), kResultOk);
            assert_eq!(component.setActive(1), kResultOk);
        }
        let parameters = &component.shared.instance.parameters;
        parameters.set_plain(0usize, 6.0);
        process(&component);
        assert!((read() + 6.0).abs() < 0.1);
        parameters.set_plain(0usize, 12.0);
        process(&component);
        parameters.set_plain(0usize, 3.0);
        process(&component);
        assert!((read() + 12.0).abs() < 0.1, "the most of two blocks");
        process(&component);
        assert!((read() + 3.0).abs() < 0.1, "of the blocks since alone");
        parameters.set_normalized(parameters.bypass_index(), 1.0);
        process(&component);
        // The switch may fall within the block after it; the next is bypassed throughout.
        read();
        process(&component);
        assert_eq!(read(), 0.0, "bypassed");
    }

    #[test]
    fn the_last_answer_stands_between_blocks_and_ends_once_they_stop() {
        let meter = ReductionMeter::default();
        let at = Duration::from_millis;
        meter.add(6.0);
        assert_eq!(meter.value(at(1000)), -6.0);
        assert_eq!(meter.value(at(1000 + STANDS_MS - 1)), -6.0);
        assert_eq!(meter.value(at(1000 + STANDS_MS)), 0.0);
        meter.add(3.0);
        assert_eq!(meter.value(at(3000)), -3.0, "blocks come again");
        // A block that lowered nothing is one too.
        meter.add(0.0);
        assert_eq!(meter.value(at(3001)), 0.0);
        // What is no reduction leaves the most as it is.
        for none in [-0.0, -6.0, f32::NAN] {
            meter.add(1.0);
            meter.add(none);
            assert_eq!(meter.value(at(3002)), -1.0, "{none}");
        }
    }

    #[test]
    fn a_plugin_without_the_meter_does_not_offer_the_interface() {
        let component = ComWrapper::new(Component::<Kinds>::new());
        assert!(component.to_com_ptr::<IGainReductionInfo>().is_none());
    }
}
