//! The plugin's units as VST3 hosts see them: the root, with the factory presets' program list, and below it one unit
//! for each group of parameters, numbered as `Parameters::group` numbers them, so that a parameter's unit id is its
//! group's number. A group whose name is a path is a unit within the ones before it on the path, and a step of a path
//! that is no group itself is a unit numbered after the groups.

use std::ffi::CStr;

use plugframe::{Parameters, Preset, panics};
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
use crate::programs;
use crate::strings;

const ROOT_NAME: &str = "Root";

/// A unit below the root: the group or the step of a group's path at `path`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Unit {
    path: &'static str,
    parent: UnitID,
}

/// The units below the root, each at one less than its id.
pub(crate) fn below_root(parameters: &Parameters) -> Box<[Unit]> {
    let mut paths = parameters.groups().to_vec();
    for group in parameters.groups() {
        for (slash, _) in group.match_indices('/') {
            let step = &group[..slash];
            if !paths.contains(&step) {
                paths.push(step);
            }
        }
    }
    let id_of = |path: &str| {
        paths
            .iter()
            .position(|&each| each == path)
            .map_or(kRootUnitId, |index| index as UnitID + 1)
    };
    paths
        .iter()
        .map(|&path| Unit {
            path,
            parent: path
                .rsplit_once('/')
                .map_or(kRootUnitId, |(above, _)| id_of(above)),
        })
        .collect()
}

/// Fills `info` with the unit at `index`, the root first, which has the factory presets' program list if there are
/// any of `presets`, then `units`, those below it; whether there is one.
fn unit_info(units: &[Unit], presets: &[Preset], index: usize, info: &mut UnitInfo) -> bool {
    info.programListId = kNoProgramListId;
    if index == 0 {
        info.id = kRootUnitId;
        info.parentUnitId = kNoParentUnitId;
        strings::copy_utf16(ROOT_NAME, &mut info.name);
        if !presets.is_empty() {
            info.programListId = programs::LIST_ID;
        }
    } else {
        let Some(unit) = units.get(index - 1) else {
            return false;
        };
        info.id = index as UnitID;
        info.parentUnitId = unit.parent;
        let name = unit
            .path
            .rsplit_once('/')
            .map_or(unit.path, |(_, last)| last);
        strings::copy_utf16(name, &mut info.name);
    }
    true
}

impl<P: Vst3Plugin> IUnitInfoTrait for Component<P> {
    unsafe fn getUnitCount(&self) -> int32 {
        panics::caught(0, || self.units.len() as int32 + 1)
    }

    unsafe fn getUnitInfo(&self, unit_index: int32, info: *mut UnitInfo) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a writable unit info or null.
            let Some(info) = (unsafe { info.as_mut() }) else {
                return kInvalidArgument;
            };
            match usize::try_from(unit_index) {
                Ok(index) if unit_info(&self.units, P::PRESETS, index, info) => kResultOk,
                _ => kInvalidArgument,
            }
        })
    }

    unsafe fn getProgramListCount(&self) -> int32 {
        panics::caught(0, || int32::from(!P::PRESETS.is_empty()))
    }

    unsafe fn getProgramListInfo(&self, list_index: int32, info: *mut ProgramListInfo) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a writable program list info or null.
            let Some(info) = (unsafe { info.as_mut() }) else {
                return kInvalidArgument;
            };
            if list_index != 0 || P::PRESETS.is_empty() {
                return kInvalidArgument;
            }
            programs::list_info(P::PRESETS, info);
            kResultOk
        })
    }

    unsafe fn getProgramName(
        &self,
        list_id: ProgramListID,
        program_index: int32,
        name: *mut String128,
    ) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a writable string or null.
            let Some(name) = (unsafe { name.as_mut() }) else {
                return kInvalidArgument;
            };
            let preset = usize::try_from(program_index)
                .ok()
                .and_then(|index| P::PRESETS.get(index));
            match preset {
                Some(preset) if list_id == programs::LIST_ID => {
                    strings::copy_utf16(preset.name(), name);
                    kResultOk
                }
                _ => kInvalidArgument,
            }
        })
    }

    unsafe fn getProgramInfo(
        &self,
        list_id: ProgramListID,
        program_index: int32,
        attribute_id: CString,
        attribute_value: *mut String128,
    ) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a writable string or null.
            let Some(value) = (unsafe { attribute_value.as_mut() }) else {
                return kResultFalse;
            };
            if attribute_id.is_null() || list_id != programs::LIST_ID {
                return kResultFalse;
            }
            // SAFETY: the host passes a nul-terminated string, checked not null above.
            let id = unsafe { CStr::from_ptr(attribute_id) };
            let text = usize::try_from(program_index)
                .ok()
                .and_then(|index| P::PRESETS.get(index))
                .and_then(|preset| programs::attribute::<P>(preset, id));
            match text {
                Some(text) => {
                    strings::copy_utf16(&text, value);
                    kResultOk
                }
                None => kResultFalse,
            }
        })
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

    const GROUPED: [Parameter; 5] = [
        Parameter::new("low", "Low", Range::Toggle, 0.0).with_group("EQ"),
        Parameter::new("mix", "Mix", Range::Toggle, 0.0),
        Parameter::new("ratio", "Ratio", Range::Toggle, 0.0).with_group("Dynamics"),
        Parameter::new("gain", "Gain", Range::Toggle, 0.0).with_group("EQ/Low"),
        Parameter::new("knee", "Knee", Range::Toggle, 0.0).with_group("Side/Key/Filter"),
    ];

    #[test]
    fn each_group_is_a_unit_within_its_path_s_and_its_parameters_are_in_it() {
        let parameters = Parameters::new(&GROUPED);
        let below_root = below_root(&parameters);
        assert_eq!(below_root.len(), 6);
        // SAFETY: `UnitInfo` is plain data, valid zeroed.
        let mut info: UnitInfo = unsafe { std::mem::zeroed() };
        let units: Vec<(UnitID, UnitID, String)> = (0..7)
            .map(|index| {
                assert!(unit_info(&below_root, &[], index, &mut info));
                (info.id, info.parentUnitId, strings::read_utf16(&info.name))
            })
            .collect();
        assert_eq!(
            units,
            [
                (kRootUnitId, kNoParentUnitId, "Root".to_owned()),
                (1, kRootUnitId, "EQ".to_owned()),
                (2, kRootUnitId, "Dynamics".to_owned()),
                (3, 1, "Low".to_owned()),
                (4, 6, "Filter".to_owned()),
                (5, kRootUnitId, "Side".to_owned()),
                (6, 5, "Key".to_owned()),
            ]
        );
        assert!(!unit_info(&below_root, &[], 7, &mut info));
        // SAFETY: as above.
        let mut info: ParameterInfo = unsafe { std::mem::zeroed() };
        let parameter_units: Vec<UnitID> = (0..parameters.count())
            .filter_map(|index| {
                let parameter = parameters.info(index)?;
                let names = (parameter.name(), parameter.short_name());
                parameters::info(&parameters, index, parameter, names, &mut info);
                Some(info.unitId)
            })
            .collect();
        assert_eq!(
            parameter_units,
            [1, kRootUnitId, 2, 3, 4, kRootUnitId],
            "the bypass at the root"
        );
    }
}
