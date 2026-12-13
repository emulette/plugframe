//! The note expressions a plugin that takes notes and MIDI takes from VST3 hosts, which a host lists for its note
//! expression lanes (`INoteExpressionController`): volume, pan, tuning, vibrato, expression, brightness and pressure,
//! on each channel of the event input bus. Their values map between VST3's normalized ones and plugframe's ranges,
//! which are CLAP's. A host that turns MPE into note expressions asks which takes each of MPE's gestures
//! (`INoteExpressionPhysicalUIMapping`): the X axis's pitch bend the tuning, the Y axis's CC74 the brightness, and the
//! pressure the pressure.

use plugframe::{Expression, panics};
use vst3::Steinberg::Vst::NoteExpressionTypeIDs_::{
    kBrightnessTypeID, kCustomStart, kExpressionTypeID, kInvalidTypeID, kPanTypeID, kTuningTypeID,
    kVibratoTypeID, kVolumeTypeID,
};
use vst3::Steinberg::Vst::NoteExpressionTypeInfo_::NoteExpressionTypeFlags_::{
    kIsAbsolute, kIsBipolar,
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

/// A note expression VST3 names and plugframe takes, as a host lists it.
struct Kind {
    expression: Expression,
    type_id: NoteExpressionTypeID,
    name: &'static str,
    short_name: &'static str,
    unit: &'static str,
    /// Its value before the host changes it, normalized.
    default: f64,
}

impl Kind {
    const fn new(
        expression: Expression,
        type_id: NoteExpressionTypeID,
        name: &'static str,
        short_name: &'static str,
        unit: &'static str,
        default: f64,
    ) -> Self {
        Self {
            expression,
            type_id,
            name,
            short_name,
            unit,
            default,
        }
    }
}

/// The pressure's type id: VST3 names none, and a plugin's own start at `kCustomStart`.
const PRESSURE_TYPE_ID: NoteExpressionTypeID = kCustomStart;

const EXPRESSIONS: [Kind; 7] = [
    Kind::new(
        Expression::Volume,
        kVolumeTypeID,
        "Volume",
        "Vol",
        "dB",
        0.25,
    ),
    Kind::new(Expression::Pan, kPanTypeID, "Pan", "Pan", "", 0.5),
    Kind::new(
        Expression::Tuning,
        kTuningTypeID,
        "Tuning",
        "Tun",
        "st",
        0.5,
    ),
    Kind::new(
        Expression::Vibrato,
        kVibratoTypeID,
        "Vibrato",
        "Vib",
        "",
        0.0,
    ),
    Kind::new(
        Expression::Expression,
        kExpressionTypeID,
        "Expression",
        "Expr",
        "",
        1.0,
    ),
    Kind::new(
        Expression::Brightness,
        kBrightnessTypeID,
        "Brightness",
        "Brt",
        "",
        0.5,
    ),
    Kind::new(
        Expression::Pressure,
        PRESSURE_TYPE_ID,
        "Pressure",
        "Pres",
        "",
        0.0,
    ),
];

/// The note expression that takes MPE's gesture `physical`: the X axis the tuning, the Y axis the brightness and the
/// pressure the pressure; `kInvalidTypeID`, none, for another.
fn physical_mapping(physical: PhysicalUITypeID) -> NoteExpressionTypeID {
    if physical == enums::as_u32(kPUIXMovement) {
        kTuningTypeID
    } else if physical == enums::as_u32(kPUIYMovement) {
        kBrightnessTypeID
    } else if physical == enums::as_u32(kPUIPressure) {
        PRESSURE_TYPE_ID
    } else {
        kInvalidTypeID
    }
}

/// The expression VST3 names `type_id`; none for one plugframe does not take.
pub(crate) fn expression(type_id: NoteExpressionTypeID) -> Option<Expression> {
    EXPRESSIONS
        .iter()
        .find(|kind| kind.type_id == type_id)
        .map(|kind| kind.expression)
}

/// The type id VST3 names `expression` by.
pub(crate) fn type_id(expression: Expression) -> Option<NoteExpressionTypeID> {
    EXPRESSIONS
        .iter()
        .find(|kind| kind.expression == expression)
        .map(|kind| kind.type_id)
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
    /// The expressions of the event input bus `bus`'s `channel`: all of them for a plugin that takes notes and MIDI,
    /// which has the one bus, and none otherwise.
    fn expressions(&self, bus: int32, channel: int16) -> &'static [Kind] {
        if P::MIDI_INPUT && bus == 0 && (0..16).contains(&channel) {
            &EXPRESSIONS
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
    ) -> Option<Expression> {
        self.expressions(bus, channel)
            .iter()
            .find(|kind| kind.type_id == id)
            .map(|kind| kind.expression)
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
            let Some(kind) = usize::try_from(note_expression_index)
                .ok()
                .and_then(|index| self.expressions(bus_index, channel).get(index))
            else {
                return kInvalidArgument;
            };
            info.typeId = kind.type_id;
            strings::copy_utf16(kind.name, &mut info.title);
            strings::copy_utf16(kind.short_name, &mut info.shortTitle);
            strings::copy_utf16(kind.unit, &mut info.units);
            // In no unit.
            info.unitId = -1;
            info.valueDesc = NoteExpressionValueDescription {
                defaultValue: kind.default,
                minimum: 0.0,
                maximum: 1.0,
                stepCount: 0,
            };
            info.associatedParameterId = kNoParamId;
            let bipolar = if matches!(kind.expression, Expression::Pan | Expression::Tuning) {
                enums::as_i32(kIsBipolar)
            } else {
                0
            };
            info.flags = enums::as_i32(kIsAbsolute) | bipolar;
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
            let Some(expression) = self.expression_of(bus_index, channel, id) else {
                return kInvalidArgument;
            };
            strings::copy_utf16(&text(expression, value_normalized), string);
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
            let Some(expression) = self.expression_of(bus_index, channel, id) else {
                return kInvalidArgument;
            };
            match parse(expression, &text) {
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
            if self.expressions(bus_index, channel).is_empty() {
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
                map.noteExpressionTypeID = physical_mapping(map.physicalUITypeID);
            }
            kResultOk
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vst3_s_values_map_onto_plugframe_s_ranges_and_back() {
        assert_eq!(expression_value(Expression::Volume, 0.25), 1.0, "0 dB");
        assert_eq!(expression_value(Expression::Volume, 1.0), 4.0);
        assert_eq!(expression_value(Expression::Tuning, 0.5), 0.0);
        assert_eq!(expression_value(Expression::Tuning, 1.0), 120.0);
        assert_eq!(expression_value(Expression::Tuning, 0.0), -120.0);
        assert_eq!(expression_value(Expression::Pan, 0.3), 0.3);
        for Kind {
            expression,
            type_id,
            ..
        } in EXPRESSIONS
        {
            assert_eq!(super::expression(type_id), Some(expression));
            assert_eq!(super::type_id(expression), Some(type_id));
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
    }
}
