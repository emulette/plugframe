//! The parameters as VST3 hosts see them: their info, and the changes hosts send with a process call, each at its
//! frame within the block.

use plugframe::{Parameter, Parameters};
use vst3::ComRef;
use vst3::Steinberg::Vst::ParameterInfo_::ParameterFlags_::{kCanAutomate, kIsBypass, kIsList};
use vst3::Steinberg::Vst::{
    IParamValueQueueTrait, IParameterChanges, IParameterChangesTrait, ParameterInfo,
};
use vst3::Steinberg::kResultOk;

use crate::strings;

/// Fills `info` with the parameter `parameter` at `index` of `parameters`, in the unit of its group.
pub(crate) fn info(
    parameters: &Parameters,
    index: usize,
    parameter: &Parameter,
    info: &mut ParameterInfo,
) {
    info.id = parameter.numeric_id();
    strings::copy_utf16(parameter.name, &mut info.title);
    strings::copy_utf16(parameter.short_name, &mut info.shortTitle);
    strings::copy_utf16(parameter.unit, &mut info.units);
    info.stepCount = parameter.step_count() as i32;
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
    if matches!(parameter.range, plugframe::Range::Choice(_)) {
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
        let Some(parameter) = parameters.index_of(id) else {
            continue;
        };
        for point in 0..points {
            let mut offset = 0;
            let mut value = 0.0;
            // SAFETY: as above; the point is within the count, and the out values outlive the call.
            if unsafe { queue.getPoint(point, &mut offset, &mut value) } == kResultOk {
                change(parameter, offset.max(0) as usize, value);
            }
        }
    }
}
