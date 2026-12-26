//! The note expressions a plugin that takes notes and MIDI takes from VST3 hosts, which a host lists for its note
//! expression lanes (`INoteExpressionController`): those the plugin lists (`Plugin::NOTE_EXPRESSIONS`), on each channel
//! of the event input bus. Their values map between VST3's normalized ones and plugframe's ranges, which are CLAP's;
//! the text of one that is a note's own value of a parameter is the parameter's. A host that turns MPE into note
//! expressions asks which takes each of MPE's gestures (`INoteExpressionPhysicalUIMapping`): the X axis's pitch bend
//! the tuning, the Y axis's CC74 the brightness, and the pressure the pressure, each where the plugin lists it.

use plugframe::{Expression, NoteExpressionLane, Parameter, panics};
use vst3::Steinberg::Vst::NoteExpressionTypeIDs_::{
    kBrightnessTypeID, kCustomStart, kExpressionTypeID, kInvalidTypeID, kPanTypeID, kTuningTypeID,
    kVibratoTypeID, kVolumeTypeID,
};
use vst3::Steinberg::Vst::NoteExpressionTypeInfo_::NoteExpressionTypeFlags_::{
    kAssociatedParameterIDValid, kIsAbsolute, kIsBipolar,
};
use vst3::Steinberg::Vst::PhysicalUITypeIDs_::{kPUIPressure, kPUIXMovement, kPUIYMovement};
use vst3::Steinberg::Vst::{
    INoteExpressionControllerTrait, INoteExpressionPhysicalUIMappingTrait, NoteExpressionTypeID,
    NoteExpressionTypeInfo, NoteExpressionValue, NoteExpressionValueDescription, PhysicalUIMapList,
    PhysicalUITypeID, String128, TChar, kNoParamId,
};
use vst3::Steinberg::{
    int16, int32, kInternalError, kInvalidArgument, kResultFalse, kResultOk, tresult,
};

use crate::Vst3Plugin;
use crate::component::Component;
use crate::controller;
use crate::enums;
use crate::strings;

/// The pressure's type id: VST3 names none, and a plugin's own start at `kCustomStart`.
const PRESSURE_TYPE_ID: NoteExpressionTypeID = kCustomStart;
/// The type id of the plugin's own expression numbered 0, the others' following it.
const FIRST_OWN_TYPE_ID: NoteExpressionTypeID = PRESSURE_TYPE_ID + 1;

/// The note expression that takes MPE's gesture `physical`, where the plugin's `lanes` list it: the X axis the tuning,
/// the Y axis the brightness and the pressure the pressure; `kInvalidTypeID`, none, for another.
fn physical_mapping(
    lanes: &[NoteExpressionLane],
    physical: PhysicalUITypeID,
) -> NoteExpressionTypeID {
    let taking = if physical == enums::as_u32(kPUIXMovement) {
        Expression::Tuning
    } else if physical == enums::as_u32(kPUIYMovement) {
        Expression::Brightness
    } else if physical == enums::as_u32(kPUIPressure) {
        Expression::Pressure
    } else {
        return kInvalidTypeID;
    };
    lanes
        .iter()
        .find(|lane| lane.expression() == taking)
        .and_then(|lane| type_id(lane.expression()))
        .unwrap_or(kInvalidTypeID)
}

/// The expression VST3 names `type_id`; none for one plugframe does not take.
pub(crate) fn expression(type_id: NoteExpressionTypeID) -> Option<Expression> {
    #[expect(
        non_upper_case_globals,
        reason = "the constants are named as the SDK's"
    )]
    Some(match type_id {
        kVolumeTypeID => Expression::Volume,
        kPanTypeID => Expression::Pan,
        kTuningTypeID => Expression::Tuning,
        kVibratoTypeID => Expression::Vibrato,
        kExpressionTypeID => Expression::Expression,
        kBrightnessTypeID => Expression::Brightness,
        PRESSURE_TYPE_ID => Expression::Pressure,
        _ => Expression::Custom(u8::try_from(type_id.checked_sub(FIRST_OWN_TYPE_ID)?).ok()?),
    })
}

/// The type id VST3 names `expression` by.
pub(crate) fn type_id(expression: Expression) -> Option<NoteExpressionTypeID> {
    Some(match expression {
        Expression::Volume => kVolumeTypeID,
        Expression::Pan => kPanTypeID,
        Expression::Tuning => kTuningTypeID,
        Expression::Vibrato => kVibratoTypeID,
        Expression::Expression => kExpressionTypeID,
        Expression::Brightness => kBrightnessTypeID,
        Expression::Pressure => PRESSURE_TYPE_ID,
        Expression::Custom(number) => FIRST_OWN_TYPE_ID + NoteExpressionTypeID::from(number),
        _ => return None,
    })
}

/// Whether `lanes` list `expression`, whose changes the plugin then takes and sends.
pub(crate) fn lists(lanes: &[NoteExpressionLane], expression: Expression) -> bool {
    lanes.iter().any(|lane| lane.expression() == expression)
}

/// The value in `expression`'s range of VST3's normalized `normalized`: a volume of 0.25 is a gain of 1, 0 dB, and a
/// tuning of 0.5 none, each 1/240 of the rest a semitone; the others are VST3's.
pub(crate) fn expression_value(expression: Expression, normalized: f64) -> f32 {
    let normalized = if normalized.is_nan() {
        0.0
    } else {
        normalized.clamp(0.0, 1.0)
    };
    (match expression {
        Expression::Volume => 4.0 * normalized,
        Expression::Tuning => 240.0 * (normalized - 0.5),
        _ => normalized,
    }) as f32
}

/// VST3's normalized value of `value` in `expression`'s range, as `expression_value` maps them.
pub(crate) fn normalized(expression: Expression, value: f32) -> f64 {
    let value = f64::from(value);
    let normalized = match expression {
        Expression::Volume => value / 4.0,
        Expression::Tuning => value / 240.0 + 0.5,
        _ => value,
    };
    if normalized.is_nan() {
        0.0
    } else {
        normalized.clamp(0.0, 1.0)
    }
}

/// The text of `expression` at VST3's normalized `normalized`: a volume in decibels, a tuning in semitones, the others
/// as plugframe's values.
fn text(expression: Expression, normalized: f64) -> String {
    let value = expression_value(expression, normalized);
    match expression {
        Expression::Volume if value <= 0.0 => "-inf".to_owned(),
        Expression::Volume => format!("{:.1}", 20.0 * value.log10()),
        _ => format!("{value:.2}"),
    }
}

/// VST3's normalized value of `expression` that `text` says, as `text` writes it; none for text that is no number.
fn parse(expression: Expression, text: &str) -> Option<f64> {
    let text = text.trim();
    if expression == Expression::Volume && text == "-inf" {
        return Some(0.0);
    }
    let value: f32 = text.parse().ok().filter(|value: &f32| value.is_finite())?;
    let value = match expression {
        Expression::Volume => 10f32.powf(value / 20.0),
        _ => value,
    };
    Some(normalized(expression, value))
}

impl<P: Vst3Plugin> Component<P> {
    /// The expressions of the event input bus `bus`'s `channel`: those the plugin lists, for one that takes notes and
    /// MIDI, which has the one bus, and none otherwise.
    fn expressions(&self, bus: int32, channel: int16) -> &'static [NoteExpressionLane] {
        if P::MIDI_INPUT && bus == 0 && (0..16).contains(&channel) {
            P::NOTE_EXPRESSIONS
        } else {
            &[]
        }
    }

    /// The expression of the type `id` on the event input bus `bus`'s `channel`.
    fn expression_of(
        &self,
        bus: int32,
        channel: int16,
        id: NoteExpressionTypeID,
    ) -> Option<&'static NoteExpressionLane> {
        self.expressions(bus, channel)
            .iter()
            .find(|lane| type_id(lane.expression()) == Some(id))
    }

    /// The parameter `lane` is the note's own value of, with its index.
    fn parameter_of(&self, lane: &NoteExpressionLane) -> Option<(usize, &Parameter)> {
        let parameters = &self.shared.instance.parameters;
        let index = parameters.index_of_id(lane.parameter()?)?;
        Some((index, parameters.info(index)?))
    }
}

impl<P: Vst3Plugin> INoteExpressionControllerTrait for Component<P> {
    unsafe fn getNoteExpressionCount(&self, bus_index: int32, channel: int16) -> int32 {
        panics::caught(0, || self.expressions(bus_index, channel).len() as int32)
    }

    unsafe fn getNoteExpressionInfo(
        &self,
        bus_index: int32,
        channel: int16,
        note_expression_index: int32,
        info: *mut NoteExpressionTypeInfo,
    ) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a writable info or null.
            let Some(info) = (unsafe { info.as_mut() }) else {
                return kInvalidArgument;
            };
            let Some((lane, id)) = usize::try_from(note_expression_index)
                .ok()
                .and_then(|index| self.expressions(bus_index, channel).get(index))
                .and_then(|lane| Some((lane, type_id(lane.expression())?)))
            else {
                return kInvalidArgument;
            };
            let parameter = self.parameter_of(lane).map(|(_, parameter)| parameter);
            let unit = match parameter {
                Some(parameter) if lane.unit().is_empty() => parameter.unit(),
                _ => lane.unit(),
            };
            info.typeId = id;
            strings::copy_utf16(lane.name(), &mut info.title);
            strings::copy_utf16(lane.short_name(), &mut info.shortTitle);
            strings::copy_utf16(unit, &mut info.units);
            // In no unit.
            info.unitId = -1;
            info.valueDesc = NoteExpressionValueDescription {
                defaultValue: normalized(lane.expression(), lane.default()),
                minimum: 0.0,
                maximum: 1.0,
                stepCount: 0,
            };
            info.associatedParameterId = parameter.map_or(kNoParamId, Parameter::numeric_id);
            info.flags = enums::as_i32(kIsAbsolute);
            if lane.is_bipolar() {
                info.flags |= enums::as_i32(kIsBipolar);
            }
            if parameter.is_some() {
                info.flags |= enums::as_i32(kAssociatedParameterIDValid);
            }
            kResultOk
        })
    }

    unsafe fn getNoteExpressionStringByValue(
        &self,
        bus_index: int32,
        channel: int16,
        id: NoteExpressionTypeID,
        value_normalized: NoteExpressionValue,
        string: *mut String128,
    ) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a writable string or null.
            let Some(string) = (unsafe { string.as_mut() }) else {
                return kInvalidArgument;
            };
            let Some(lane) = self.expression_of(bus_index, channel, id) else {
                return kInvalidArgument;
            };
            let of_parameter = self.parameter_of(lane).and_then(|(index, parameter)| {
                let plain = parameter.plain(value_normalized);
                self.shared.instance.value_text(index, plain, false)
            });
            match of_parameter {
                Some(value) => strings::copy_utf16(&value.text, string),
                None => {
                    strings::copy_utf16(&text(lane.expression(), value_normalized), string);
                }
            }
            kResultOk
        })
    }

    unsafe fn getNoteExpressionValueByString(
        &self,
        bus_index: int32,
        channel: int16,
        id: NoteExpressionTypeID,
        string: *const TChar,
        value_normalized: *mut NoteExpressionValue,
    ) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a nul-terminated string or null.
            let Some(text) = (unsafe { controller::host_text(string) }) else {
                return kInvalidArgument;
            };
            // SAFETY: the host passes a writable value or null.
            let Some(value_normalized) = (unsafe { value_normalized.as_mut() }) else {
                return kInvalidArgument;
            };
            let Some(lane) = self.expression_of(bus_index, channel, id) else {
                return kInvalidArgument;
            };
            let value = match self.parameter_of(lane) {
                Some((index, parameter)) => self
                    .shared
                    .instance
                    .parse_value(index, &text)
                    .map(|plain| parameter.normalized(plain)),
                None => parse(lane.expression(), &text),
            };
            match value {
                Some(value) => {
                    *value_normalized = value;
                    kResultOk
                }
                None => kResultFalse,
            }
        })
    }
}

impl<P: Vst3Plugin> INoteExpressionPhysicalUIMappingTrait for Component<P> {
    unsafe fn getPhysicalUIMapping(
        &self,
        bus_index: int32,
        channel: int16,
        list: *mut PhysicalUIMapList,
    ) -> tresult {
        panics::caught(kInternalError, || {
            let lanes = self.expressions(bus_index, channel);
            if lanes.is_empty() {
                return kInvalidArgument;
            }
            // SAFETY: the host passes a writable list or null.
            let Some(list) = (unsafe { list.as_mut() }) else {
                return kInvalidArgument;
            };
            let Ok(count) = usize::try_from(list.count) else {
                return kInvalidArgument;
            };
            if count == 0 {
                return kResultOk;
            }
            if list.map.is_null() {
                return kInvalidArgument;
            }
            // SAFETY: the host's list holds `count` writable maps at `map`, checked not null above.
            let maps = unsafe { std::slice::from_raw_parts_mut(list.map, count) };
            for map in maps {
                map.noteExpressionTypeID = physical_mapping(lanes, map.physicalUITypeID);
            }
            kResultOk
        })
    }
}

#[cfg(test)]
mod tests {
    use plugframe::{
        Block, Buses, Layout, Parameters, Plugin, PluginError, Processor, Range, Setup,
    };
    use vst3::Steinberg::Vst::NoteExpressionTypeIDs_::kTextTypeID;

    use super::*;

    #[test]
    fn vst3_s_values_map_onto_plugframe_s_ranges_and_back() {
        assert_eq!(expression_value(Expression::Volume, 0.25), 1.0, "0 dB");
        assert_eq!(expression_value(Expression::Volume, 1.0), 4.0);
        assert_eq!(expression_value(Expression::Tuning, 0.5), 0.0);
        assert_eq!(expression_value(Expression::Tuning, 1.0), 120.0);
        assert_eq!(expression_value(Expression::Tuning, 0.0), -120.0);
        assert_eq!(expression_value(Expression::Pan, 0.3), 0.3);
        let own = [0, 255].map(|number| NoteExpressionLane::custom(number, "Own"));
        for lane in NoteExpressionLane::ALL.iter().chain(&own) {
            let expression = lane.expression();
            let type_id = type_id(expression).expect("VST3 has an id for each");
            assert_eq!(super::expression(type_id), Some(expression));
            for normalized_value in [0.0, 0.25, 0.5, 1.0] {
                let value = expression_value(expression, normalized_value);
                assert!((normalized(expression, value) - normalized_value).abs() < 1e-6);
                let parsed = parse(expression, &text(expression, normalized_value));
                assert!(
                    parsed.is_some_and(|parsed| (parsed - normalized_value).abs() < 1e-2),
                    "{expression:?} {normalized_value}: {parsed:?}"
                );
            }
        }
        assert_eq!(text(Expression::Volume, 0.25), "0.0");
        for none in [
            kInvalidTypeID,
            kTextTypeID,
            PRESSURE_TYPE_ID - 1,
            FIRST_OWN_TYPE_ID + 256,
        ] {
            assert_eq!(super::expression(none), None);
        }
    }

    const DRIVE: [Parameter; 1] = [Parameter::new(
        "drive",
        "Drive",
        Range::Linear {
            min: 0.0,
            max: 24.0,
        },
        0.0,
    )
    .with_unit("dB")];

    /// Lists a brightness renamed, a drive of its own that is the note's of the parameter, and a grain.
    struct Listing;

    impl Plugin for Listing {
        const NAME: &'static str = "Listing";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &DRIVE;
        const BUSES: &'static [Buses] = &[Buses::instrument(Layout::Stereo)];
        const MIDI_INPUT: bool = true;
        const NOTE_EXPRESSIONS: &'static [NoteExpressionLane] = &[
            NoteExpressionLane::new(Expression::Brightness).with_name("Timbre"),
            NoteExpressionLane::custom(3, "Drive").with_parameter("drive"),
            NoteExpressionLane::custom(0, "Grain")
                .with_short_name("Gr")
                .with_unit("%")
                .with_default(0.25)
                .bipolar(),
        ];
        type Processor = Silent;

        fn new() -> Self {
            Listing
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Silent, PluginError> {
            Ok(Silent)
        }
    }

    struct Silent;

    impl Processor for Silent {
        fn process(&mut self, _block: &mut Block<'_, '_>) {}

        fn reset(&mut self) {}
    }

    impl Vst3Plugin for Listing {
        const CLASS_ID: [u32; 4] = [40, 41, 42, 43];
        const SUBCATEGORIES: &'static str = "Instrument";
    }

    #[test]
    fn a_host_lists_the_plugin_s_expressions_alone_one_of_a_parameter_with_the_parameter_s_texts() {
        let component = Component::<Listing>::new();
        let drive = DRIVE[0].numeric_id();
        let absolute = enums::as_i32(kIsAbsolute);
        let expected = [
            (
                "Timbre",
                "Timbre",
                "",
                kBrightnessTypeID,
                0.5,
                kNoParamId,
                absolute,
            ),
            (
                "Drive",
                "Drive",
                "dB",
                kCustomStart + 4,
                0.0,
                drive,
                absolute | enums::as_i32(kAssociatedParameterIDValid),
            ),
            (
                "Grain",
                "Gr",
                "%",
                kCustomStart + 1,
                0.25,
                kNoParamId,
                absolute | enums::as_i32(kIsBipolar),
            ),
        ];
        // SAFETY: plain calls on a live component, what they read and write living for each.
        unsafe {
            assert_eq!(component.getNoteExpressionCount(0, 0), 3);
            for (index, (name, short_name, unit, id, default, parameter, flags)) in
                expected.into_iter().enumerate()
            {
                let mut info: NoteExpressionTypeInfo = std::mem::zeroed();
                assert_eq!(
                    component.getNoteExpressionInfo(0, 0, index as int32, &mut info),
                    kResultOk
                );
                let texts = [&info.title, &info.shortTitle, &info.units].map(utf16);
                assert_eq!(texts, [name, short_name, unit]);
                assert_eq!(info.typeId, id, "{name}");
                assert_eq!(info.valueDesc.defaultValue, default, "{name}");
                assert_eq!(info.associatedParameterId, parameter, "{name}");
                assert_eq!(info.flags, flags, "{name}");
            }
            let said = |id, value| {
                let mut string: String128 = [0; 128];
                let result = component.getNoteExpressionStringByValue(0, 0, id, value, &mut string);
                (result, utf16(&string))
            };
            let parameter_s = DRIVE[0].text(12.0);
            assert_eq!(said(kCustomStart + 4, 0.5), (kResultOk, parameter_s));
            assert_eq!(said(kCustomStart + 1, 0.5), (kResultOk, "0.50".to_owned()));
            assert_eq!(said(kTuningTypeID, 0.5).0, kInvalidArgument, "not listed");
            let typed: Vec<TChar> = "6 dB\0".encode_utf16().collect();
            let mut value = 0.0;
            assert_eq!(
                component.getNoteExpressionValueByString(
                    0,
                    0,
                    kCustomStart + 4,
                    typed.as_ptr(),
                    &mut value
                ),
                kResultOk
            );
            assert!((value - 0.25).abs() < 1e-9);
        }
        assert_eq!(
            [kPUIXMovement, kPUIYMovement, kPUIPressure].map(|physical| physical_mapping(
                Listing::NOTE_EXPRESSIONS,
                enums::as_u32(physical)
            )),
            [kInvalidTypeID, kBrightnessTypeID, kInvalidTypeID]
        );
    }

    /// The text of a host's string.
    fn utf16(string: &String128) -> String {
        let end = string.iter().position(|&unit| unit == 0).unwrap_or(128);
        String::from_utf16_lossy(&string[..end])
    }
}
