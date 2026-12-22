//! The MIDI controllers a VST3 host sends a plugin that takes notes and MIDI: VST3 has no event for a controller, a
//! channel's pressure or its pitch bend, and a host sends each as a change of the parameter the plugin assigns it
//! (`IMidiMapping`). Each channel's controllers 0 to 127, its pressure and its pitch bend have a hidden parameter of
//! their own, not automatable, in a block of ids just under 2^31, the top of the plugin's range, where no parameter of
//! the plugin may have its id. A process call turns their changes back into the events they were, at their frames,
//! and they never reach the parameters' values. The program change is not assigned: a host sends it to choose a
//! factory preset, as the program change parameter does.
//!
//! A change is an event only where its value is not the one the controller last gave the plugin, its default after a
//! reset: hosts put a point holding the value before each change at the frame before it, which is no event. A parameter
//! change cannot say that a controller was sent again at its value, as a pedal pressed again, and the plugin gets it
//! once. A channel mode message, 120 to 127, as All Notes Off, is a command whose value is mostly 0, and each of its
//! points is an event. The value the host reads back is the one last given the plugin, or the one it set itself since.

use std::sync::atomic::Ordering;
use std::sync::{PoisonError, TryLockError};

use plugframe::{BYPASS, Message, Parameter, panics};
use vst3::Steinberg::Vst::ControllerNumbers_::{kAfterTouch, kPitchBend};
use vst3::Steinberg::Vst::ParameterInfo_::ParameterFlags_::kIsHidden;
use vst3::Steinberg::Vst::{CtrlNumber, IMidiMappingTrait, ParamID, ParameterInfo, kRootUnitId};
use vst3::Steinberg::{
    int16, int32, kInternalError, kInvalidArgument, kResultFalse, kResultTrue, tresult,
};

use crate::Vst3Plugin;
use crate::component::Component;
use crate::enums;
use crate::programs;
use crate::strings;

/// The MIDI channels a host assigns controllers on.
const CHANNELS: u32 = 16;
/// The controllers of a channel: MIDI's 0 to 127, then VST3's numbers for its pressure (`kAfterTouch`, 128) and its
/// pitch bend (`kPitchBend`, 129).
const CONTROLLERS: u32 = 130;
/// How many controllers have a parameter: 2,080.
pub(crate) const COUNT: usize = (CHANNELS * CONTROLLERS) as usize;
/// The id of the first channel's controller 0. Controller `c` of channel `n`, from 0, has `FIRST_ID + n * 130 + c`,
/// the last channel's pitch bend `2^31 - 1`, the most a plugin's id is.
pub(crate) const FIRST_ID: ParamID = (1 << 31) - COUNT as ParamID;

const _: () = assert!(BYPASS.numeric_id() < FIRST_ID && programs::PROGRAM_ID < FIRST_ID);

/// The most a 14-bit pitch bend is.
const BEND_MAX: f64 = 16_383.0;
/// A 14-bit pitch bend's centre, where nothing is bent.
const BEND_CENTRE: f64 = 8_192.0;

/// Panics if a parameter of `list` has its numeric id among the controllers'. Evaluated as a constant for a plugin
/// that takes notes and MIDI, it stops the plugin's build.
pub(crate) const fn check(list: &[Parameter]) {
    let mut index = 0;
    while index < list.len() {
        if list[index].numeric_id() >= FIRST_ID {
            panic!(
                "a parameter's id hashes into the ids of the VST3 MIDI controllers' parameters, from 2^31 - 2,080 up, which a plugin that takes notes and MIDI has: give the parameter another id"
            );
        }
        index += 1;
    }
}

/// The parameter a host sends `controller` of `channel` as; none for a controller without one, as the program change.
pub(crate) fn id(channel: i16, controller: CtrlNumber) -> Option<ParamID> {
    let channel = u32::try_from(channel)
        .ok()
        .filter(|&channel| channel < CHANNELS)?;
    let controller = u32::try_from(controller)
        .ok()
        .filter(|&controller| controller < CONTROLLERS)?;
    Some(FIRST_ID + channel * CONTROLLERS + controller)
}

/// The channel and the controller of the parameter `id`; none for an id outside the block.
pub(crate) fn controller(id: ParamID) -> Option<(u8, u8)> {
    let index = id
        .checked_sub(FIRST_ID)
        .filter(|&index| index < COUNT as ParamID)?;
    Some(((index / CONTROLLERS) as u8, (index % CONTROLLERS) as u8))
}

/// The index in the block of the controller's parameter `id`; none for an id outside the block.
pub(crate) fn index(id: ParamID) -> Option<usize> {
    id.checked_sub(FIRST_ID)
        .map(|index| index as usize)
        .filter(|&index| index < COUNT)
}

/// The controller's parameter at `index` of the block, its id, as hosts list it after the plugin's own.
pub(crate) fn id_at(index: usize) -> Option<ParamID> {
    (index < COUNT).then(|| FIRST_ID + index as ParamID)
}

/// Whether `controller` is a channel mode message, 120 to 127, as All Sound Off and All Notes Off: a command, which a
/// host sends at the value it sent before.
pub(crate) fn is_mode(controller: u8) -> bool {
    (120..=127).contains(&controller)
}

/// Whether `controller` is a channel's pressure.
fn is_pressure(controller: u8) -> bool {
    i32::from(controller) == enums::as_i32(kAfterTouch)
}

/// Whether `controller` is a channel's pitch bend.
fn is_bend(controller: u8) -> bool {
    i32::from(controller) == enums::as_i32(kPitchBend)
}

/// The event a host's change of `controller` of `channel` to `normalized` is: a controller's value and a channel's
/// pressure as they are, and a pitch bend as its 14-bit value, so that the host's centre is no bend at all. None for a
/// value that is not a number.
pub(crate) fn message(channel: u8, controller: u8, normalized: f64) -> Option<Message<'static>> {
    if normalized.is_nan() {
        return None;
    }
    let normalized = normalized.clamp(0.0, 1.0);
    Some(if is_pressure(controller) {
        Message::ChannelPressure {
            channel,
            pressure: normalized as f32,
        }
    } else if is_bend(controller) {
        let bend = (normalized * BEND_MAX).round();
        Message::PitchBend {
            channel,
            value: ((bend - BEND_CENTRE) / BEND_CENTRE) as f32,
        }
    } else {
        Message::ControlChange {
            channel,
            controller,
            value: normalized as f32,
        }
    })
}

/// The value a controller's parameter has before the host sets it: a pitch bend's centre, and 0.
pub(crate) fn default_normalized(id: ParamID) -> f64 {
    match controller(id) {
        Some((_, controller)) if is_bend(controller) => BEND_CENTRE / BEND_MAX,
        _ => 0.0,
    }
}

/// The controller's name, as a host lists its parameter.
fn name(controller: u8) -> String {
    if is_pressure(controller) {
        "Channel Pressure".to_owned()
    } else if is_bend(controller) {
        "Pitch Bend".to_owned()
    } else {
        format!("CC {controller}")
    }
}

/// Fills `info` with the controller's parameter of `id`, hidden and not automatable, in the root unit.
pub(crate) fn info(id: ParamID, info: &mut ParameterInfo) {
    let (channel, controller) = controller(id).unwrap_or_default();
    let name = name(controller);
    strings::copy_utf16(
        &format!("MIDI {name} (Channel {})", channel + 1),
        &mut info.title,
    );
    strings::copy_utf16(&name, &mut info.shortTitle);
    strings::copy_utf16("", &mut info.units);
    info.id = id;
    info.stepCount = 0;
    info.defaultNormalizedValue = default_normalized(id);
    info.unitId = kRootUnitId;
    info.flags = kIsHidden;
}

/// The MIDI value a normalized value of the controller's parameter `id` is: 0 to 127, a pitch bend -8,192 to 8,191.
fn midi_value(id: ParamID, normalized: f64) -> f64 {
    let normalized = if normalized.is_nan() {
        0.0
    } else {
        normalized.clamp(0.0, 1.0)
    };
    match controller(id) {
        Some((_, controller)) if is_bend(controller) => {
            (normalized * BEND_MAX).round() - BEND_CENTRE
        }
        _ => (normalized * 127.0).round(),
    }
}

/// The text of a normalized value of the controller's parameter `id`: its MIDI value.
pub(crate) fn text(id: ParamID, normalized: f64) -> String {
    format!("{}", midi_value(id, normalized))
}

/// The normalized value of the controller's parameter `id` the text of a MIDI value says; none for text that is no
/// number.
pub(crate) fn parse(id: ParamID, text: &str) -> Option<f64> {
    let value: f64 = text
        .trim()
        .parse()
        .ok()
        .filter(|value: &f64| value.is_finite())?;
    Some(
        match controller(id) {
            Some((_, controller)) if is_bend(controller) => (value + BEND_CENTRE) / BEND_MAX,
            _ => value / 127.0,
        }
        .clamp(0.0, 1.0),
    )
}

impl<P: Vst3Plugin> Component<P> {
    /// Whether `id` is a MIDI controller's parameter, which a plugin that takes notes and MIDI has.
    pub(crate) fn is_controller(id: ParamID) -> bool {
        P::MIDI_INPUT && controller(id).is_some()
    }

    /// The value the MIDI controller's parameter `id` was last set to, by the host or by the controller's last event
    /// given the processor; its default before. Any for another id.
    pub(crate) fn controller_value(&self, id: ParamID) -> f64 {
        index(id)
            .and_then(|index| self.controllers.get(index))
            .map_or(0.0, |value| f64::from_bits(value.load(Ordering::Relaxed)))
    }

    /// Notes `normalized` as the value of the MIDI controller's parameter `id`, which the host reads back.
    pub(crate) fn set_controller_value(&self, id: ParamID, normalized: f64) {
        if let Some(value) = index(id).and_then(|index| self.controllers.get(index)) {
            value.store(normalized.to_bits(), Ordering::Relaxed);
        }
    }

    /// Forgets the host's notes playing and its controllers' values as the processor is reset: each controller is at
    /// its default again, for the processor and as the host reads it back, and its next value is an event.
    pub(crate) fn restart_incoming(&self) {
        self.incoming
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .restart();
        self.restart_controllers();
    }

    /// On the audio thread, as `restart_incoming` does, without waiting: what another thread holds is left as it is.
    /// Allocates nothing.
    pub(crate) fn restart_incoming_now(&self) {
        match self.incoming.try_lock() {
            Ok(mut incoming) => incoming.restart(),
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner().restart(),
            Err(TryLockError::WouldBlock) => {}
        }
        self.restart_controllers();
    }

    /// The values of the MIDI controllers' parameters the host reads back, each at its default.
    fn restart_controllers(&self) {
        for (index, value) in self.controllers.iter().enumerate() {
            let normalized = id_at(index).map_or(0.0, default_normalized);
            value.store(normalized.to_bits(), Ordering::Relaxed);
        }
    }
}

impl<P: Vst3Plugin> IMidiMappingTrait for Component<P> {
    /// The parameter of each controller, pressure and pitch bend of each channel of the event input bus, for a plugin
    /// that takes notes and MIDI; none for the program change.
    unsafe fn getMidiControllerAssignment(
        &self,
        bus_index: int32,
        channel: int16,
        midi_controller_number: CtrlNumber,
        id: *mut ParamID,
    ) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a writable id or null.
            let Some(id) = (unsafe { id.as_mut() }) else {
                return kInvalidArgument;
            };
            match self::id(channel, midi_controller_number) {
                Some(assigned) if P::MIDI_INPUT && bus_index == 0 => {
                    *id = assigned;
                    kResultTrue
                }
                _ => kResultFalse,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_channel_s_controllers_have_ids_of_their_own_up_to_the_most_a_plugin_s_is() {
        assert_eq!(FIRST_ID, 2_147_481_568);
        assert_eq!(id(0, 0), Some(FIRST_ID));
        assert_eq!(id(0, 7), Some(FIRST_ID + 7));
        assert_eq!(id(1, 0), Some(FIRST_ID + 130));
        assert_eq!(id(15, 129), Some((1 << 31) - 1));
        assert_eq!(id(0, 130), None, "the program change");
        assert_eq!((id(16, 0), id(-1, 0), id(0, -1)), (None, None, None));
        for index in 0..COUNT {
            let id = id_at(index).expect("the controller has a parameter of its own");
            let (channel, controller) =
                controller(id).expect("the controller has a parameter of its own");
            assert_eq!(
                super::id(i16::from(channel), CtrlNumber::from(controller)),
                Some(id)
            );
        }
        assert_eq!(id_at(COUNT), None);
        assert_eq!(controller(FIRST_ID - 1), None);
        assert_eq!(controller(1 << 31), None);
        assert_eq!(controller(u32::MAX), None, "no parameter's id");
    }

    #[test]
    fn a_change_is_the_event_it_was() {
        assert_eq!(
            message(2, 64, 1.0),
            Some(Message::ControlChange {
                channel: 2,
                controller: 64,
                value: 1.0
            })
        );
        assert_eq!(
            message(0, 128, 0.5),
            Some(Message::ChannelPressure {
                channel: 0,
                pressure: 0.5
            })
        );
        let bend = |normalized| match message(3, 129, normalized) {
            Some(Message::PitchBend { channel: 3, value }) => value,
            other => panic!("{other:?}"),
        };
        assert_eq!(bend(BEND_CENTRE / BEND_MAX), 0.0, "the host's centre");
        assert_eq!(bend(0.5), 0.0);
        assert_eq!(bend(0.0), -1.0);
        assert!((bend(1.0) - 8_191.0 / 8_192.0).abs() < 1e-6);
        assert_eq!(message(0, 1, f64::NAN), None);
    }

    #[test]
    fn a_controller_s_text_is_its_midi_value() {
        let cc = id(0, 7).expect("the controller has a parameter of its own");
        let bend = id(0, 129).expect("the controller has a parameter of its own");
        assert_eq!(text(cc, 1.0), "127");
        assert_eq!(text(bend, default_normalized(bend)), "0");
        assert_eq!(parse(cc, " 127 "), Some(1.0));
        assert_eq!(parse(bend, "0"), Some(default_normalized(bend)));
        assert_eq!(parse(cc, "loud"), None);
    }

    #[test]
    fn the_parameters_hosts_list_are_hidden_and_not_automatable() {
        // SAFETY: ParameterInfo is plain C data, all of it zero.
        let mut parameter: ParameterInfo = unsafe { std::mem::zeroed() };
        let bend = id(15, 129).expect("the controller has a parameter of its own");
        info(bend, &mut parameter);
        assert_eq!(parameter.id, bend);
        assert_eq!(parameter.flags, kIsHidden);
        assert_eq!(parameter.defaultNormalizedValue, default_normalized(bend));
        let title = String::from_utf16_lossy(&parameter.title);
        assert!(title.starts_with("MIDI Pitch Bend (Channel 16)"), "{title}");
    }
}
