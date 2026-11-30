//! The plugin's units as VST3 hosts see them: the root, and below it one unit for each group of parameters, numbered as
//! `Parameters::group` numbers them, so that a parameter's unit id is its group's number.

use plugframe::{Parameters, panics};
use vst3::Steinberg::Vst::{
    BusDirection, CString, IUnitInfoTrait, MediaType, ProgramListID, ProgramListInfo, String128,
    UnitID, UnitInfo, kNoParentUnitId, kNoProgramListId, kRootUnitId,
};
use vst3::Steinberg::{
    IBStream, int16, int32, kInternalError, kInvalidArgument, kNotImplemented, kResultFalse,
    kResultOk, tresult,
};

use crate::Vst3Plugin;
use crate::component::Component;
use crate::strings;

const ROOT_NAME: &str = "Root";

/// How many units there are: the root and the groups.
fn unit_count(parameters: &Parameters) -> usize {
    parameters.groups().len() + 1
}

/// Fills `info` with the unit at `index`, the root first; whether there is one.
pub(crate) fn unit_info(parameters: &Parameters, index: usize, info: &mut UnitInfo) -> bool {
    if index == 0 {
        info.id = kRootUnitId;
        info.parentUnitId = kNoParentUnitId;
        strings::copy_utf16(ROOT_NAME, &mut info.name);
    } else {
        let Some(group) = parameters.groups().get(index - 1) else {
            return false;
        };
        info.id = index as UnitID;
        info.parentUnitId = kRootUnitId;
        strings::copy_utf16(group, &mut info.name);
    }
    info.programListId = kNoProgramListId;
    true
}

impl<P: Vst3Plugin> IUnitInfoTrait for Component<P> {
    unsafe fn getUnitCount(&self) -> int32 {
        panics::caught(0, || unit_count(&self.shared.instance.parameters) as int32)
    }

    unsafe fn getUnitInfo(&self, unit_index: int32, info: *mut UnitInfo) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a writable unit info or null.
            let Some(info) = (unsafe { info.as_mut() }) else {
                return kInvalidArgument;
            };
            match usize::try_from(unit_index) {
                Ok(index) if unit_info(&self.shared.instance.parameters, index, info) => kResultOk,
                _ => kInvalidArgument,
            }
        })
    }

    unsafe fn getProgramListCount(&self) -> int32 {
        panics::caught(0, || 0)
    }

    unsafe fn getProgramListInfo(
        &self,
        _list_index: int32,
        _info: *mut ProgramListInfo,
    ) -> tresult {
        panics::caught(kInternalError, || kInvalidArgument)
    }

    unsafe fn getProgramName(
        &self,
        _list_id: ProgramListID,
        _program_index: int32,
        _name: *mut String128,
    ) -> tresult {
        panics::caught(kInternalError, || kInvalidArgument)
    }

    unsafe fn getProgramInfo(
        &self,
        _list_id: ProgramListID,
        _program_index: int32,
        _attribute_id: CString,
        _attribute_value: *mut String128,
    ) -> tresult {
        panics::caught(kInternalError, || kNotImplemented)
    }

    unsafe fn hasProgramPitchNames(
        &self,
        _list_id: ProgramListID,
        _program_index: int32,
    ) -> tresult {
        panics::caught(kInternalError, || kResultFalse)
    }

    unsafe fn getProgramPitchName(
        &self,
        _list_id: ProgramListID,
        _program_index: int32,
        _midi_pitch: int16,
        _name: *mut String128,
    ) -> tresult {
        panics::caught(kInternalError, || kResultFalse)
    }

    unsafe fn getSelectedUnit(&self) -> UnitID {
        panics::caught(kRootUnitId, || kRootUnitId)
    }

    unsafe fn selectUnit(&self, _unit_id: UnitID) -> tresult {
        panics::caught(kInternalError, || kResultOk)
    }

    unsafe fn getUnitByBus(
        &self,
        _media_type: MediaType,
        _dir: BusDirection,
        _bus_index: int32,
        _channel: int32,
        _unit_id: *mut UnitID,
    ) -> tresult {
        panics::caught(kInternalError, || kResultFalse)
    }

    unsafe fn setUnitProgramData(
        &self,
        _list_or_unit_id: int32,
        _program_index: int32,
        _data: *mut IBStream,
    ) -> tresult {
        panics::caught(kInternalError, || kNotImplemented)
    }
}

#[cfg(test)]
mod tests {
    use plugframe::{Parameter, Range};

    use vst3::Steinberg::Vst::ParameterInfo;

    use super::*;
    use crate::parameters;

    const GROUPED: [Parameter; 3] = [
        Parameter::new("low", "Low", Range::Toggle, 0.0).with_group("EQ"),
        Parameter::new("mix", "Mix", Range::Toggle, 0.0),
        Parameter::new("ratio", "Ratio", Range::Toggle, 0.0).with_group("Dynamics"),
    ];

    fn name(units: &String128) -> String {
        let length = units
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(units.len());
        String::from_utf16_lossy(&units[..length])
    }

    #[test]
    fn each_group_is_a_unit_below_the_root_and_its_parameters_are_in_it() {
        let parameters = Parameters::new(&GROUPED);
        assert_eq!(unit_count(&parameters), 3);
        // SAFETY: `UnitInfo` is plain data, valid zeroed.
        let mut info: UnitInfo = unsafe { std::mem::zeroed() };
        let units: Vec<(UnitID, UnitID, String)> = (0..3)
            .map(|index| {
                assert!(unit_info(&parameters, index, &mut info));
                (info.id, info.parentUnitId, name(&info.name))
            })
            .collect();
        assert_eq!(
            units,
            [
                (kRootUnitId, kNoParentUnitId, "Root".to_owned()),
                (1, kRootUnitId, "EQ".to_owned()),
                (2, kRootUnitId, "Dynamics".to_owned()),
            ]
        );
        assert!(!unit_info(&parameters, 3, &mut info));
        // SAFETY: as above.
        let mut info: ParameterInfo = unsafe { std::mem::zeroed() };
        let parameter_units: Vec<UnitID> = (0..parameters.count())
            .filter_map(|index| {
                parameters::info(&parameters, index, parameters.info(index)?, &mut info);
                Some(info.unitId)
            })
            .collect();
        assert_eq!(
            parameter_units,
            [1, kRootUnitId, 2, kRootUnitId],
            "the bypass at the root"
        );
    }
}
