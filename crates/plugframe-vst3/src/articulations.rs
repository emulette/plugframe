//! The articulations of notes as VST3 3.8.1 says them, for a plugin with `Plugin::ARTICULATIONS`: MIDI 2.0's attribute
//! of a note on or a note off as a note expression of a type id of its own, which names its note by the id, and the
//! articulations the plugin has, which a host asks its edit controller for (`IInfo`). The type ids stay out of the
//! plugin's list of note expressions, as that interface stands for them.
//!
//! VST3's header says neither whether a host gives such an expression as an integer or as a normalized value, nor where
//! it stands beside its note's event, but that an expression follows its note's note on. Both are taken, on either side
//! of the note at its frame; an integer is sent, after a note on and before a note off.

use plugframe::articulation::Articulation;
use plugframe::panics;
use plugframe::wrapper::{articulation_attribute, attribute_articulation};
use vst3::Steinberg::Vst::Event_::EventTypes_::{
    kNoteExpressionIntValueEvent, kNoteExpressionValueEvent,
};
use vst3::Steinberg::Vst::{
    NoteExpressionIntValueEvent, NoteExpressionTypeID, NoteExpressionValueEvent,
};
use vst3::Steinberg::{int16, int32, kInternalError, kInvalidArgument, kResultOk, tresult};

use crate::Vst3Plugin;
use crate::component::Component;
use crate::enums;
use crate::orchestral::{ClassificationVariations, IInfoTrait};

/// The type ids of a note on's attribute numbered 0 and of a note off's, the others' following each
/// (`kMidi2NoteOnAttributeStart`, `kMidi2NoteOffAttributeStart`).
const START_ATTRIBUTES: NoteExpressionTypeID = 203_000;
const END_ATTRIBUTES: NoteExpressionTypeID = 204_000;

/// A note's articulation as a host's event gives it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Tag {
    /// The host's id of the note.
    pub(crate) note: i32,
    /// Whether it is how the note ends.
    pub(crate) end: bool,
    pub(crate) articulation: Articulation,
}

/// The articulation the host's `event` gives a note; `None` for any other event.
///
/// # Safety
///
/// `event` is valid as the host gives it: its type says which of its data it holds.
pub(crate) unsafe fn tag(event: &vst3::Steinberg::Vst::Event) -> Option<Tag> {
    let kind = u32::from(event.r#type);
    let (type_id, note, data) = if kind == enums::as_u32(kNoteExpressionIntValueEvent) {
        // SAFETY: the event's type says it is a note expression's integer.
        let NoteExpressionIntValueEvent {
            typeId,
            noteId,
            value,
        } = unsafe { event.__field0.noteExpressionIntValue };
        (typeId, noteId, u16::try_from(value).ok()?)
    } else if kind == enums::as_u32(kNoteExpressionValueEvent) {
        // SAFETY: the event's type says it is a note expression's value.
        let NoteExpressionValueEvent {
            typeId,
            noteId,
            value,
        } = unsafe { event.__field0.noteExpressionValue };
        if !(0.0..=1.0).contains(&value) {
            return None;
        }
        (typeId, noteId, (value * f64::from(u16::MAX)).round() as u16)
    } else {
        return None;
    };
    let end = type_id >= END_ATTRIBUTES;
    let first = if end {
        END_ATTRIBUTES
    } else {
        START_ATTRIBUTES
    };
    let attribute = u8::try_from(type_id.checked_sub(first)?).ok()?;
    Some(Tag {
        note,
        end,
        articulation: attribute_articulation(end, attribute, data)?,
    })
}

/// The host's event data that says `tag`; `None` for an ending no attribute says.
pub(crate) fn event_data(tag: Tag) -> Option<NoteExpressionIntValueEvent> {
    let (attribute, data) = articulation_attribute(tag.end, tag.articulation)?;
    let first = if tag.end {
        END_ATTRIBUTES
    } else {
        START_ATTRIBUTES
    };
    Some(NoteExpressionIntValueEvent {
        typeId: first + NoteExpressionTypeID::from(attribute),
        noteId: tag.note,
        value: data.into(),
    })
}

impl<P: Vst3Plugin> IInfoTrait for Component<P> {
    unsafe fn getVariationsInfo(
        &self,
        bus_index: int32,
        channel: int16,
        info: *mut ClassificationVariations,
    ) -> tresult {
        panics::caught(kInternalError, || {
            let channel = u8::try_from(channel).ok().filter(|&channel| channel < 16);
            let (0, Some(channel), false) = (bus_index, channel, info.is_null()) else {
                return kInvalidArgument;
            };
            let variations = ClassificationVariations {
                classes: self.shared.instance.articulations(channel),
                reserved: [0; 16],
            };
            // SAFETY: the host passes a writable struct, which null is not.
            unsafe { info.write(variations) };
            kResultOk
        })
    }
}

#[cfg(test)]
mod tests {
    use plugframe::articulation::{ArticulationClass, Articulations};
    use plugframe::{
        Block, Buses, Layout, Parameter, Parameters, Plugin, PluginError, Processor, Setup,
    };
    use vst3::ComWrapper;

    use super::*;
    use crate::orchestral::IInfo;
    use crate::stream::tests::Kinds;

    struct Silent;

    impl Processor for Silent {
        fn process(&mut self, _block: &mut Block<'_, '_>) {}

        fn reset(&mut self) {}
    }

    /// An instrument of three core sounds, one of two variations, and a last one of its own class on channel 2 alone.
    struct Strings;

    impl Plugin for Strings {
        const NAME: &'static str = "Strings";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        const BUSES: &'static [Buses] = &[Buses::instrument(Layout::Stereo)];
        const MIDI_INPUT: bool = true;
        const ARTICULATIONS: bool = true;
        type Processor = Silent;

        fn new() -> Self {
            Strings
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Silent, PluginError> {
            Ok(Silent)
        }

        fn articulations(&self, channel: u8, _parameters: &Parameters) -> Articulations {
            let own = if channel == 2 { 16 } else { 0 };
            Articulations::new()
                .with(ArticulationClass::Core, 0, 2)
                .with(ArticulationClass::Core, 3, 1)
                .with(ArticulationClass::Own(5), 15, own)
        }
    }

    impl Vst3Plugin for Strings {
        const CLASS_ID: [u32; 4] = [60, 61, 62, 63];
        const SUBCATEGORIES: &'static str = "Instrument";
    }

    #[test]
    fn a_host_reads_the_variations_of_each_kind_on_a_channel_by_the_attributes_numbers() {
        let component = ComWrapper::new(Component::<Strings>::new());
        let info = component
            .to_com_ptr::<IInfo>()
            .expect("a plugin that plays articulations offers the interface");
        let read = |bus, channel| {
            let mut variations = ClassificationVariations {
                classes: [[0xFF; 16]; 16],
                reserved: [0xFF; 16],
            };
            // SAFETY: the struct lives for the call.
            let result = unsafe { info.getVariationsInfo(bus, channel, &mut variations) };
            (result, variations)
        };
        for channel in [0, 2, 15] {
            let (result, variations) = read(0, channel);
            assert_eq!(result, kResultOk);
            let mut expected = [[0; 16]; 16];
            expected[0][0] = 2;
            expected[0][3] = 1;
            expected[15][15] = if channel == 2 { 16 } else { 0 };
            assert_eq!(variations.classes, expected);
            assert_eq!(variations.reserved, [0; 16]);
        }
        for (bus, channel) in [(1, 0), (-1, 0), (0, 16), (0, -1)] {
            assert_eq!(read(bus, channel).0, kInvalidArgument, "{bus}, {channel}");
        }
        // SAFETY: a null struct is refused.
        let null = unsafe { info.getVariationsInfo(0, 0, std::ptr::null_mut()) };
        assert_eq!(null, kInvalidArgument);
    }

    #[test]
    fn a_plugin_that_plays_none_does_not_offer_the_interface() {
        let component = ComWrapper::new(Component::<Kinds>::new());
        assert!(component.to_com_ptr::<IInfo>().is_none());
    }
}
