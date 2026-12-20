//! The parameters as VST3 hosts see them: their info, and the changes hosts send with a process call, each at its
//! frame within the block.

use plugframe::{Parameter, Parameters};
use vst3::ComRef;
use vst3::Steinberg::Vst::ParameterInfo_::ParameterFlags_::{kCanAutomate, kIsBypass, kIsList};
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
    use plugframe::Range;

    use super::*;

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
