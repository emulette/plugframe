//! The parameters as VST3 hosts see them: their info, the changes hosts send with a process call, each at its frame
//! within the block, and the values a process call gives them of the read-only ones.

use plugframe::wrapper::Shown;
use plugframe::{Parameter, Parameters};
use vst3::ComRef;
use vst3::Steinberg::Vst::ParameterInfo_::ParameterFlags_::{
    kCanAutomate, kIsBypass, kIsHidden, kIsList, kIsReadOnly, kIsWrapAround,
};
use vst3::Steinberg::Vst::{
    IParamValueQueueTrait, IParameterChanges, IParameterChangesTrait, ParamID, ParameterInfo,
};
use vst3::Steinberg::kResultOk;

use crate::strings;

/// The parameter's steps as VST3 counts them, at most one short of `i32::MAX`: a host adds one to the count in an `i32`.
/// A parameter of more steps keeps its whole values; the host's steps take more than one each.
fn step_count(parameter: &Parameter) -> i32 {
    i32::try_from(parameter.step_count()).map_or(i32::MAX - 1, |steps| steps.min(i32::MAX - 1))
}

/// Fills `info` with the parameter `parameter` at `index` of `parameters`, in the unit of its group, titled with
/// `names`, its name and its short name as the host shows them now.
pub(crate) fn info(
    parameters: &Parameters,
    index: usize,
    parameter: &Parameter,
    names: (&str, &str),
    info: &mut ParameterInfo,
) {
    info.id = parameter.numeric_id();
    strings::copy_utf16(names.0, &mut info.title);
    strings::copy_utf16(names.1, &mut info.shortTitle);
    strings::copy_utf16(parameter.unit(), &mut info.units);
    info.stepCount = step_count(parameter);
    info.defaultNormalizedValue = parameter.default_normalized();
    info.unitId = parameters.group(index) as i32;
    let mut flags = if parameter.automatable() {
        kCanAutomate
    } else {
        0
    };
    if index == parameters.bypass_index() {
        flags |= kIsBypass;
    }
    if plugframe::wrapper::range_shape(&parameter.range()).list {
        flags |= kIsList;
    }
    if parameter.is_read_only() {
        flags |= kIsReadOnly;
    }
    if parameter.is_hidden() {
        flags |= kIsHidden | kIsReadOnly;
    }
    if parameter.is_wrapping() {
        flags |= kIsWrapAround;
    }
    info.flags = flags;
}

/// Takes the parameters' changes the host sends with a process call: every point of each queue, which `change`
/// gets as the parameter's index, the frame within the block it takes effect at, and its normalized value. Allocates
/// nothing.
pub(crate) fn take_changes(
    changes: Option<ComRef<'_, IParameterChanges>>,
    parameters: &Parameters,
    mut change: impl FnMut(usize, usize, f64),
) {
    for_each_point(
        changes,
        |id| parameters.index_of(id),
        |&parameter, offset, value| change(parameter, offset, value),
    );
}

/// Gives the host, in `changes`, the output parameter changes of a process call, the value of each read-only parameter
/// that is not the one `shown` last gave, at the block's first frame; those a host has no room for come with the next
/// call. Allocates nothing.
pub(crate) fn give_shown(
    changes: Option<ComRef<'_, IParameterChanges>>,
    parameters: &Parameters,
    shown: &Shown,
) {
    let Some(changes) = changes else {
        return;
    };
    shown.give(parameters, |index, value| {
        let Some(id) = parameters.info(index).map(Parameter::numeric_id) else {
            return false;
        };
        let mut at = 0;
        // SAFETY: the host's parameter changes are valid for the process call, and the id and the index outlive the
        // call.
        let queue = unsafe { ComRef::from_raw(changes.addParameterData(&id, &mut at)) };
        // SAFETY: the host's queue is valid for the process call, and the index outlives the call.
        queue.is_some_and(|queue| unsafe { queue.addPoint(0, value, &mut at) } == kResultOk)
    });
}

/// Goes through the points the host sends with a process call, queue by queue in its order: the points of each queue
/// whose id `wanted` takes, which `point` gets as what `wanted` gave for the id, the frame within the block the point
/// takes effect at, and its normalized value. Allocates nothing.
pub(crate) fn for_each_point<T>(
    changes: Option<ComRef<'_, IParameterChanges>>,
    mut wanted: impl FnMut(ParamID) -> Option<T>,
    mut point: impl FnMut(&T, usize, f64),
) {
    let Some(changes) = changes else {
        return;
    };
    // SAFETY: the host's parameter changes are valid for the process call.
    let count = unsafe { changes.getParameterCount() };
    for index in 0..count {
        // SAFETY: as above; `index` is within the count the host gave.
        let queue = unsafe { ComRef::from_raw(changes.getParameterData(index)) };
        let Some(queue) = queue else {
            continue;
        };
        // SAFETY: the host's queue is valid for the process call.
        let (id, points) = unsafe { (queue.getParameterId(), queue.getPointCount()) };
        let Some(taken) = wanted(id) else {
            continue;
        };
        for at in 0..points {
            let mut offset = 0;
            let mut value = 0.0;
            // SAFETY: as above; the point is within the count, and the out values outlive the call.
            if unsafe { queue.getPoint(at, &mut offset, &mut value) } == kResultOk {
                point(&taken, offset.max(0) as usize, value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::ptr;
    use std::rc::Rc;

    use plugframe::{Block, Param, Plugin, PluginError, Processor, Range, Setup};
    use vst3::Steinberg::Vst::{
        AudioBusBuffers, IAudioProcessorTrait, IComponentTrait, IEditControllerTrait,
        IParamValueQueue, ParamValue, ProcessData, ProcessModes_, ProcessSetup,
        SymbolicSampleSizes_,
    };
    use vst3::Steinberg::{int32, kResultFalse, tresult};
    use vst3::{Class, ComPtr, ComWrapper};

    use super::*;
    use crate::component::Component;
    use crate::{Vst3Plugin, enums};

    /// The points a process call gave: each the parameter's id, the offset and the value.
    type Given = Rc<RefCell<Vec<(ParamID, int32, ParamValue)>>>;

    /// A host's queue of the output changes of the parameter it is for.
    struct Queue(ParamID, Given);

    impl Class for Queue {
        type Interfaces = (IParamValueQueue,);
    }

    impl IParamValueQueueTrait for Queue {
        unsafe fn getParameterId(&self) -> ParamID {
            self.0
        }

        unsafe fn getPointCount(&self) -> int32 {
            0
        }

        unsafe fn getPoint(&self, _: int32, _: *mut int32, _: *mut ParamValue) -> tresult {
            kResultFalse
        }

        unsafe fn addPoint(&self, offset: int32, value: ParamValue, _: *mut int32) -> tresult {
            self.1.borrow_mut().push((self.0, offset, value));
            kResultOk
        }
    }

    /// A host's output changes of a process call, with room for the parameters it has a queue for.
    struct Changes(Vec<ComPtr<IParamValueQueue>>);

    impl Class for Changes {
        type Interfaces = (IParameterChanges,);
    }

    impl IParameterChangesTrait for Changes {
        unsafe fn getParameterCount(&self) -> int32 {
            0
        }

        unsafe fn getParameterData(&self, _: int32) -> *mut IParamValueQueue {
            ptr::null_mut()
        }

        unsafe fn addParameterData(
            &self,
            id: *const ParamID,
            _: *mut int32,
        ) -> *mut IParamValueQueue {
            // SAFETY: the plugin passes a valid id, and the queues are the host's own.
            let queue = self
                .0
                .iter()
                .find(|queue| unsafe { queue.getParameterId() == *id });
            queue.map_or(ptr::null_mut(), ComPtr::as_ptr)
        }
    }

    const METERED: [Parameter; 4] = [
        Parameter::new("gain", "Gain", Range::Linear { min: 0.0, max: 1.0 }, 0.0),
        Parameter::new("level", "Level", Range::Linear { min: 0.0, max: 2.0 }, 0.0).read_only(),
        Parameter::new("angle", "Angle", Range::Steps { min: 0, max: 359 }, 0.0).wrapping(),
        Parameter::new("own", "Own", Range::Linear { min: 0.0, max: 1.0 }, 0.0).hidden(),
    ];
    const LEVEL: Param<f64> = Param::new(&METERED, 1);

    /// Shows the first sample of each block.
    struct Metering;

    impl Processor for Metering {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            let level = block.channels()[0][0];
            block.show(LEVEL, f64::from(level));
        }

        fn reset(&mut self) {}
    }

    impl Plugin for Metering {
        const NAME: &'static str = "Metering";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &METERED;
        type Processor = Metering;

        fn new() -> Self {
            Metering
        }

        fn processor(&self, _: &Setup, _: &Parameters) -> Result<Metering, PluginError> {
            Ok(Metering)
        }
    }

    impl Vst3Plugin for Metering {
        const CLASS_ID: [u32; 4] = [13, 14, 15, 16];
        const SUBCATEGORIES: &'static str = "Fx";
    }

    #[test]
    fn a_parameter_s_flags_say_what_a_host_may_do_with_it() {
        let component = Component::<Metering>::new();
        let flags = [0, 1, 2, 3].map(|index| {
            // SAFETY: `ParameterInfo` is plain data, valid zeroed, and lives for the call.
            unsafe {
                let mut info: ParameterInfo = std::mem::zeroed();
                assert_eq!(component.getParameterInfo(index, &mut info), kResultOk);
                info.flags
            }
        });
        assert_eq!(
            flags,
            [
                kCanAutomate,
                kIsReadOnly,
                kCanAutomate | kIsWrapAround,
                kIsHidden | kIsReadOnly
            ]
        );
    }

    #[test]
    fn a_read_only_parameter_is_given_as_an_output_change_once_the_processor_changed_it() {
        let component = Component::<Metering>::new();
        let mut setup = ProcessSetup {
            processMode: enums::as_i32(ProcessModes_::kRealtime),
            symbolicSampleSize: enums::as_i32(SymbolicSampleSizes_::kSample32),
            maxSamplesPerBlock: 8,
            sampleRate: 48_000.0,
        };
        // SAFETY: the setup lives for the call.
        assert_eq!(unsafe { component.setupProcessing(&mut setup) }, kResultOk);
        // SAFETY: a plain call on a component that is set up.
        assert_eq!(unsafe { component.setActive(1) }, kResultOk);
        let given = Given::default();
        let id = METERED[1].numeric_id();
        let changes = |queues| {
            ComWrapper::new(Changes(queues))
                .to_com_ptr::<IParameterChanges>()
                .expect("the class implements the interface it is cast to")
        };
        let queue = ComWrapper::new(Queue(id, Rc::clone(&given)))
            .to_com_ptr::<IParamValueQueue>()
            .expect("the class implements the interface it is cast to");
        let (roomy, full) = (changes(vec![queue]), changes(Vec::new()));
        let play = |level: f32, changes: Option<&ComPtr<IParameterChanges>>| {
            let mut samples = [level; 8];
            let mut channels = [samples.as_mut_ptr()];
            // SAFETY: the buses and the data are plain C data, all of it null or zero.
            let (mut input, mut output, mut data): (AudioBusBuffers, AudioBusBuffers, ProcessData) =
                unsafe { std::mem::zeroed() };
            for bus in [&mut input, &mut output] {
                bus.numChannels = 1;
                bus.__field0.channelBuffers32 = channels.as_mut_ptr();
            }
            data.numSamples = 8;
            (data.numInputs, data.numOutputs) = (1, 1);
            (data.inputs, data.outputs) = (&mut input, &mut output);
            data.outputParameterChanges = changes.map_or(ptr::null_mut(), ComPtr::as_ptr);
            // SAFETY: the data, its buses and its changes live for the call.
            assert_eq!(unsafe { component.process(&mut data) }, kResultOk);
            given.take()
        };
        assert_eq!(play(0.0, Some(&roomy)), [], "the default, which it knows");
        assert_eq!(play(0.5, None), []);
        assert_eq!(play(0.5, Some(&full)), []);
        assert_eq!(play(0.5, Some(&roomy)), [(id, 0, 0.25)]);
        assert_eq!(play(0.5, Some(&roomy)), []);
        // Hosts give the controller an output change back, late.
        // SAFETY: a plain call on the component.
        assert_eq!(unsafe { component.setParamNormalized(id, 1.0) }, kResultOk);
        // SAFETY: the component is live.
        let shown = unsafe { component.getParamNormalized(id) };
        assert_eq!(shown, 0.25);
    }

    #[test]
    fn a_host_can_count_one_past_the_steps_of_any_parameter() {
        let stepped = |min, max| Parameter::new("offset", "Offset", Range::Steps { min, max }, 0.0);
        assert_eq!(step_count(&stepped(0, 4_096)), 4_096);
        for parameter in [stepped(i32::MIN, i32::MAX), stepped(-1, i32::MAX)] {
            let steps = step_count(&parameter);
            assert!(steps.checked_add(1).is_some(), "{steps} steps");
            assert!(steps > 0);
        }
    }
}
