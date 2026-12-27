//! The factory presets as VST3 hosts see them: the root unit's program list, with a preset's name for each program,
//! and its program change parameter, which hosts list after the bypass and set to choose a preset. Choosing one sets
//! the parameters on the host's UI thread, as the editor's choice does, and tells the host to read their values again.
//! The parameter is at the preset chosen last, by the host or the editor, the first before one is. Once a preset is
//! chosen or a state restored, a host that sets it to the preset it is at, as one syncing its values does, leaves the
//! parameters as they are. The user may still choose that program explicitly through `IEditControllerHostEditing`.
//! A plugin without factory presets has neither a program list nor a program change parameter.
//!
//! What a preset says of itself, its creator, description and tags, reaches hosts as the attributes the SDK names for
//! presets (`PresetAttributes`, and those of the media attributes its preset files hold).

use std::ffi::CStr;

use plugframe::{Parameter, Parameters, Preset, PresetTag, Range};
use vst3::Steinberg::Vst::ParameterInfo_::ParameterFlags_::{kIsList, kIsProgramChange};
use vst3::Steinberg::Vst::{ParameterInfo, ProgramListID, ProgramListInfo, kRootUnitId};

use crate::{Vst3Plugin, strings};

/// The program list's id, the root unit's only one.
pub(crate) const LIST_ID: ProgramListID = 1;
const LIST_NAME: &str = "Factory Presets";
/// The program change parameter as plugframe would describe it, for its numeric id: its id is no parameter's.
const PROGRAM: Parameter =
    Parameter::new("plugframe.program", "Program", Range::Toggle, 0.0).with_short_name("Prg");
/// The program change parameter's numeric id.
pub(crate) const PROGRAM_ID: u32 = PROGRAM.numeric_id();

/// Panics if a parameter of `list` has the program change parameter's numeric id. Evaluated as a constant, it stops the
/// plugin's build.
pub(crate) const fn check(list: &[Parameter]) {
    let mut index = 0;
    while index < list.len() {
        if list[index].numeric_id() == PROGRAM_ID {
            panic!(
                "a parameter's id hashes to the numeric id of the VST3 program change parameter, plugframe.program"
            );
        }
        index += 1;
    }
}

/// The index hosts list the program change parameter at, after the plugin's parameters and the bypass; none without
/// presets.
pub(crate) fn parameter_index(parameters: &Parameters, presets: &[Preset]) -> Option<usize> {
    (!presets.is_empty()).then(|| parameters.count())
}

/// Fills `info` with the program change parameter of `presets`.
pub(crate) fn parameter_info(presets: &[Preset], info: &mut ParameterInfo) {
    info.id = PROGRAM_ID;
    strings::copy_utf16(PROGRAM.name(), &mut info.title);
    strings::copy_utf16(PROGRAM.short_name(), &mut info.shortTitle);
    strings::copy_utf16("", &mut info.units);
    info.stepCount = last(presets) as i32;
    info.defaultNormalizedValue = 0.0;
    info.unitId = kRootUnitId;
    info.flags = kIsProgramChange | kIsList;
}

/// Fills `info` with the program list of `presets`.
pub(crate) fn list_info(presets: &[Preset], info: &mut ProgramListInfo) {
    info.id = LIST_ID;
    strings::copy_utf16(LIST_NAME, &mut info.name);
    info.programCount = presets.len() as i32;
}

/// What `preset`, one of `P`'s, says at the attribute `id`; `None` where it has nothing to say there.
pub(crate) fn attribute<P: Vst3Plugin>(preset: &Preset, id: &CStr) -> Option<String> {
    let text = match id.to_bytes() {
        b"Name" => preset.name().to_owned(),
        b"PlugInName" => P::NAME.to_owned(),
        b"PlugInCategory" => P::SUBCATEGORIES.to_owned(),
        b"MediaAuthor" => preset.creator().to_owned(),
        b"MediaComment" => preset.description().to_owned(),
        b"MusicalInstrument" => tags(preset, |tag| match tag {
            PresetTag::Instrument(text) => Some(text),
            _ => None,
        })
        .next()?
        .to_owned(),
        b"MusicalStyle" => tags(preset, |tag| match tag {
            PresetTag::Style(text) => Some(text),
            _ => None,
        })
        .next()?
        .to_owned(),
        b"MusicalCharacter" => tags(preset, |tag| match tag {
            PresetTag::Character(text) => Some(text),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("|"),
        _ => return None,
    };
    (!text.is_empty()).then_some(text)
}

/// The texts of the tags of `preset` that `of_kind` takes, in order.
fn tags(
    preset: &Preset,
    of_kind: fn(PresetTag) -> Option<&'static str>,
) -> impl Iterator<Item = &'static str> {
    preset.tags().iter().copied().filter_map(of_kind)
}

/// The index of the last preset.
fn last(presets: &[Preset]) -> usize {
    presets.len().saturating_sub(1)
}

/// The preset a normalized value of the program change parameter chooses.
pub(crate) fn preset_index(presets: &[Preset], normalized: f64) -> usize {
    let normalized = if normalized.is_nan() {
        0.0
    } else {
        normalized.clamp(0.0, 1.0)
    };
    (normalized * last(presets) as f64).round() as usize
}

/// The normalized value of the program change parameter that chooses the preset at `index`.
pub(crate) fn normalized(presets: &[Preset], index: usize) -> f64 {
    match last(presets) {
        0 => 0.0,
        last => index.min(last) as f64 / last as f64,
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::c_char;
    use std::ptr;

    use plugframe::{Plugin, PluginError, Setup, StateKind};
    use vst3::ComWrapper;
    use vst3::Steinberg::Vst::{
        IComponentTrait, IEditControllerHostEditing, IEditControllerHostEditingTrait,
    };
    use vst3::Steinberg::Vst::{IEditControllerTrait, IUnitInfoTrait, String128};
    use vst3::Steinberg::{kResultFalse, kResultOk};

    use super::*;
    use crate::Vst3Plugin;
    use crate::component::Component;
    use crate::stream::tests::Passing;
    use crate::stream::tests::Stream;

    const GAIN: [Parameter; 1] = [Parameter::new(
        "gain",
        "Gain",
        Range::Linear {
            min: -24.0,
            max: 12.0,
        },
        0.0,
    )];

    /// 62 characters of a UTF-16 unit each, then 40 of two: the 127 units a host's string has room for end within one.
    const LONG: &str = "01234567890123456789012345678901234567890123456789012345678901🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚🎚";

    /// A gain with two factory presets.
    struct Presetted;

    impl Plugin for Presetted {
        const NAME: &'static str = "Presetted";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &GAIN;
        const PRESETS: &'static [Preset] = &[
            Preset::new("quiet", "Quiet", &[("gain", -12.0)]),
            Preset::new("loud", "Loud", &[("gain", 6.0)])
                .with_creator("Ann")
                .with_description(LONG)
                .with_tags(&[
                    PresetTag::Character("Dry"),
                    PresetTag::Instrument("Bass|E. Bass"),
                    PresetTag::Instrument("Piano"),
                    PresetTag::Style("Jazz"),
                    PresetTag::Character("Soft"),
                ]),
        ];
        type Processor = Passing;

        fn new() -> Self {
            Presetted
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }
    }

    impl Vst3Plugin for Presetted {
        const CLASS_ID: [u32; 4] = [1, 2, 3, 4];
        const SUBCATEGORIES: &'static str = "Fx";
    }

    #[test]
    fn the_program_list_names_the_presets_in_order_and_choosing_one_sets_its_values() {
        let component = Component::<Presetted>::new();
        // SAFETY: each structure passed is writable and outlives its call.
        unsafe {
            assert_eq!(component.getProgramListCount(), 1);
            let mut list: ProgramListInfo = std::mem::zeroed();
            assert_eq!(component.getProgramListInfo(0, &mut list), kResultOk);
            assert_eq!(
                (list.id, list.programCount, strings::read_utf16(&list.name)),
                (LIST_ID, 2, LIST_NAME.to_owned())
            );
            let mut name: String128 = [0; 128];
            let names: Vec<String> = (0..2)
                .map(|index| {
                    assert_eq!(
                        component.getProgramName(LIST_ID, index, &mut name),
                        kResultOk
                    );
                    strings::read_utf16(&name)
                })
                .collect();
            assert_eq!(names, ["Quiet", "Loud"]);
            // The gain, the bypass, then the program change parameter.
            assert_eq!(component.getParameterCount(), 3);
            let mut info: ParameterInfo = std::mem::zeroed();
            assert_eq!(component.getParameterInfo(2, &mut info), kResultOk);
            assert_eq!(
                (info.id, info.stepCount, info.flags),
                (PROGRAM_ID, 1, kIsProgramChange | kIsList)
            );
            // The first preset, chosen first, applies, though the parameter is at it before any is chosen.
            assert_eq!(component.getParamNormalized(PROGRAM_ID), 0.0);
            assert_eq!(component.setParamNormalized(PROGRAM_ID, 0.0), kResultOk);
            assert_eq!(component.shared.instance.parameters.plain(0usize), -12.0);
            assert_eq!(component.setParamNormalized(PROGRAM_ID, 1.0), kResultOk);
            assert_eq!(component.shared.instance.parameters.plain(0usize), 6.0);
            assert_eq!(component.getParamNormalized(PROGRAM_ID), 1.0);
            // The program chosen, sent again as a host syncs its values, leaves the user's edit since.
            component.shared.instance.parameters.set_plain(0usize, 3.0);
            assert_eq!(component.setParamNormalized(PROGRAM_ID, 1.0), kResultOk);
            assert_eq!(component.shared.instance.parameters.plain(0usize), 3.0);
            assert_eq!(component.setParamNormalized(PROGRAM_ID, 0.0), kResultOk);
            assert_eq!(component.shared.instance.parameters.plain(0usize), -12.0);
        }
    }

    #[test]
    fn a_program_s_attributes_are_what_its_preset_says_of_itself() {
        let component = Component::<Presetted>::new();
        let asked = |list, index, id: *const c_char| {
            let mut value: String128 = [1; 128];
            // SAFETY: the component is alive, the id nul-terminated or null, and the value writable.
            let result = unsafe { component.getProgramInfo(list, index, id, &mut value) };
            (result == kResultOk).then(|| strings::read_utf16(&value))
        };
        for (id, quiet, loud) in [
            (c"Name", Some("Quiet"), Some("Loud")),
            (c"PlugInName", Some("Presetted"), Some("Presetted")),
            (c"PlugInCategory", Some("Fx"), Some("Fx")),
            (c"MediaAuthor", None, Some("Ann")),
            (c"MediaComment", None, Some(&LONG[..62 + 32 * 4])),
            (c"MusicalInstrument", None, Some("Bass|E. Bass")),
            (c"MusicalStyle", None, Some("Jazz")),
            (c"MusicalCharacter", None, Some("Dry|Soft")),
            (c"FileName", None, None),
        ] {
            for (index, expected) in [(0, quiet), (1, loud)] {
                let told = asked(LIST_ID, index, id.as_ptr());
                assert_eq!(told.as_deref(), expected, "{id:?} of {index}");
            }
        }
        for (list, index, id) in [
            (LIST_ID + 1, 0, c"Name".as_ptr()),
            (LIST_ID, 2, c"Name".as_ptr()),
            (LIST_ID, -1, c"Name".as_ptr()),
            (LIST_ID, 0, ptr::null()),
        ] {
            assert_eq!(asked(list, index, id), None, "list {list}, program {index}");
        }
        // SAFETY: the component is alive, and the id nul-terminated.
        let result =
            unsafe { component.getProgramInfo(LIST_ID, 0, c"Name".as_ptr(), ptr::null_mut()) };
        assert_eq!(result, kResultFalse);
    }

    #[test]
    fn a_restored_project_survives_the_host_sending_the_program_back() {
        let saved = Component::<Presetted>::new();
        saved.shared.instance.parameters.set_plain(0usize, 3.0);
        let project = Stream::host(None, saved.shared.instance.save(StateKind::Project));
        let restored = Component::<Presetted>::new();
        // SAFETY: the component and the stream are alive for each call.
        unsafe {
            assert_eq!(
                IComponentTrait::setState(&restored, project.as_ptr()),
                kResultOk
            );
            let synced = restored.getParamNormalized(PROGRAM_ID);
            assert_eq!(restored.setParamNormalized(PROGRAM_ID, synced), kResultOk);
        }
        assert_eq!(restored.shared.instance.parameters.plain(0usize), 3.0);
        let restored = ComWrapper::new(restored);
        let editing = restored
            .to_com_ptr::<IEditControllerHostEditing>()
            .expect("a host can choose a program explicitly");
        // SAFETY: both interfaces of the controller live across each call.
        unsafe {
            // The user selects the first program after the host synced the project.
            assert_eq!(editing.beginEditFromHost(PROGRAM_ID), kResultOk);
            assert_eq!(restored.setParamNormalized(PROGRAM_ID, 0.0), kResultOk);
            assert_eq!(restored.shared.instance.parameters.plain(0usize), -12.0);
            // A host may sync the program in response to the restart, before the edit ends.
            restored.shared.instance.parameters.set_plain(0usize, 3.0);
            assert_eq!(restored.setParamNormalized(PROGRAM_ID, 0.0), kResultOk);
            assert_eq!(restored.shared.instance.parameters.plain(0usize), 3.0);
            assert_eq!(editing.endEditFromHost(PROGRAM_ID), kResultOk);
            assert_eq!(restored.setParamNormalized(PROGRAM_ID, 0.0), kResultOk);
            assert_eq!(restored.shared.instance.parameters.plain(0usize), 3.0);
        }
    }

    const PRESETS: [Preset; 3] = [
        Preset::new("quiet", "Quiet", &[]),
        Preset::new("loud", "Loud", &[]),
        Preset::new("wide", "Wide", &[]),
    ];

    #[test]
    fn the_program_change_parameter_steps_through_the_presets() {
        assert_eq!(preset_index(&PRESETS, 0.0), 0);
        assert_eq!(preset_index(&PRESETS, 0.5), 1);
        assert_eq!(preset_index(&PRESETS, 1.0), 2);
        assert_eq!(preset_index(&PRESETS, f64::NAN), 0);
        for index in 0..PRESETS.len() {
            assert_eq!(preset_index(&PRESETS, normalized(&PRESETS, index)), index);
        }
        assert_eq!(normalized(&PRESETS[..1], 0), 0.0);
    }

    /// How many parameters the wide plugin has: as many as a full EQ's.
    const WIDE: usize = 487;
    /// How many presets it has, each setting every parameter.
    const WIDE_PRESETS_COUNT: usize = 128;
    /// How long each wide parameter's id is: as long as `band_12_q_gain`.
    const WIDE_ID: usize = 14;
    /// The wide parameters' ids, one after another: each `parameter_` and four hexadecimal digits of its index.
    const WIDE_IDS: &[u8; WIDE * WIDE_ID] = &{
        const PREFIX: &[u8] = b"parameter_";
        let mut ids = [0; WIDE * WIDE_ID];
        let mut at = 0;
        while at < ids.len() {
            let place = at % WIDE_ID;
            ids[at] = if place < PREFIX.len() {
                PREFIX[place]
            } else {
                b"0123456789abcdef"[(at / WIDE_ID) >> (4 * (WIDE_ID - 1 - place)) & 0xF]
            };
            at += 1;
        }
        ids
    };

    /// The id of the wide parameter at `index`.
    const fn wide_id(index: usize) -> &'static str {
        let (id, _) = WIDE_IDS
            .as_slice()
            .split_at(WIDE_ID * index)
            .1
            .split_at(WIDE_ID);
        match std::str::from_utf8(id) {
            Ok(id) => id,
            Err(_) => panic!("a test parameter's id is hexadecimal digits, which are text"),
        }
    }

    static WIDE_PARAMETERS: [Parameter; WIDE] = {
        let mut list = [Parameter::new("", "", Range::Toggle, 0.0); WIDE];
        let mut index = 0;
        while index < WIDE {
            list[index] = Parameter::new(wide_id(index), wide_id(index), Range::Toggle, 0.0);
            index += 1;
        }
        list
    };

    /// Every wide parameter off, then every one on.
    static WIDE_VALUES: [[(&str, f64); WIDE]; 2] = {
        let mut values = [[("", 0.0); WIDE]; 2];
        let mut index = 0;
        while index < WIDE {
            values[0][index] = (wide_id(index), 0.0);
            values[1][index] = (wide_id(index), 1.0);
            index += 1;
        }
        values
    };

    /// Presets that set every wide parameter, off and on in turn, each named by a parameter's id.
    static WIDE_PRESETS: [Preset; WIDE_PRESETS_COUNT] = {
        let mut presets = [Preset::new("", "", &[]); WIDE_PRESETS_COUNT];
        let mut index = 0;
        while index < presets.len() {
            presets[index] = Preset::new(wide_id(index), wide_id(index), &WIDE_VALUES[index % 2]);
            index += 1;
        }
        presets
    };

    /// A full EQ's parameters, presets that each set all of them and MIDI's controllers, which its build checks as
    /// any plugin's.
    struct Wide;

    impl Plugin for Wide {
        const NAME: &'static str = "Wide";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &WIDE_PARAMETERS;
        const PRESETS: &'static [Preset] = &WIDE_PRESETS;
        const MIDI_INPUT: bool = true;
        type Processor = Passing;

        fn new() -> Self {
            Wide
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }
    }

    impl Vst3Plugin for Wide {
        const CLASS_ID: [u32; 4] = [1, 2, 3, 5];
        const SUBCATEGORIES: &'static str = "Fx";
    }

    #[test]
    fn a_plugin_of_a_full_eq_s_parameters_and_presets_builds_with_its_programs_and_controllers() {
        let component = Component::<Wide>::new();
        let parameters = &component.shared.instance.parameters;
        // SAFETY: the component is alive for each call.
        unsafe {
            // The plugin's parameters, the bypass, the program change parameter and the controllers'.
            assert_eq!(
                component.getParameterCount(),
                (WIDE + 2 + crate::midi::COUNT) as i32
            );
            let last = (WIDE_PRESETS_COUNT - 1) as f64;
            assert_eq!(
                component.setParamNormalized(PROGRAM_ID, 1.0 / last),
                kResultOk
            );
            assert_eq!(parameters.plain(0usize), 1.0);
            assert_eq!(parameters.plain(WIDE - 1), 1.0);
            assert_eq!(
                component.setParamNormalized(PROGRAM_ID, 2.0 / last),
                kResultOk
            );
        }
        assert_eq!(parameters.plain(0usize), 0.0);
        assert_eq!(parameters.plain(WIDE - 1), 0.0);
    }
}
