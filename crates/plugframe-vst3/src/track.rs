//! The channel the host has the plugin on (`IInfoListener`), as a `plugframe::Track` the plugin is told: its name,
//! colour, identifier, place in the host's order and the plugin's slot on it.

use plugframe::{Track, TrackSlot, panics};
use vst3::ComRef;
use vst3::Steinberg::Vst::ChannelContext::ChannelPluginLocation_::{
    kPostVolumeFader, kPreVolumeFader, kUsedAsPanner,
};
use vst3::Steinberg::Vst::ChannelContext::{
    IInfoListenerTrait, kChannelColorKey, kChannelIndexKey, kChannelIndexNamespaceKey,
    kChannelNameKey, kChannelPluginLocationKey, kChannelUIDKey,
};
use vst3::Steinberg::Vst::{IAttributeList, IAttributeListTrait, TChar};
use vst3::Steinberg::{int64, kInternalError, kInvalidArgument, kResultOk, kResultTrue, tresult};

use crate::Vst3Plugin;
use crate::component::Component;
use crate::enums;

/// The longest text read, in UTF-16 units, its nul among them.
const TEXT_UNITS: usize = 1_024;

/// The text `list` holds at `key`, the SDK's nul-terminated constant, if it holds any.
fn text(list: &ComRef<'_, IAttributeList>, key: *const std::ffi::c_char) -> Option<String> {
    let mut units = [0 as TChar; TEXT_UNITS];
    // SAFETY: the key is nul-terminated, and the buffer holds as many bytes as are given.
    let result = unsafe { list.getString(key, units.as_mut_ptr(), size_of_val(&units) as u32) };
    (result == kResultOk || result == kResultTrue).then(|| {
        let length = units
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(TEXT_UNITS);
        String::from_utf16_lossy(&units[..length])
    })
}

/// The integer `list` holds at `key`, the SDK's nul-terminated constant, if it holds one.
fn integer(list: &ComRef<'_, IAttributeList>, key: *const std::ffi::c_char) -> Option<int64> {
    let mut value: int64 = 0;
    // SAFETY: the key is nul-terminated, and the value writable.
    let result = unsafe { list.getInt(key, &mut value) };
    (result == kResultOk || result == kResultTrue).then_some(value)
}

/// The track `list` holds: what it has of the name, the colour, the identifier, the place and the plugin's slot.
fn track(list: &ComRef<'_, IAttributeList>) -> Track {
    let mut track = Track::default();
    track.name = text(list, kChannelNameKey);
    track.color = integer(list, kChannelColorKey).map(|color| {
        // A colour spec: alpha, red, green and blue, from the high byte down.
        let [alpha, red, green, blue] = (color as u32).to_be_bytes();
        [red, green, blue, alpha]
    });
    track.uid = text(list, kChannelUIDKey);
    track.index = integer(list, kChannelIndexKey)
        .and_then(|index| u32::try_from(index).ok())
        .filter(|&index| index > 0);
    track.index_namespace = text(list, kChannelIndexNamespaceKey);
    track.slot = integer(list, kChannelPluginLocationKey).and_then(|slot| {
        [
            (kPreVolumeFader, TrackSlot::PreFader),
            (kPostVolumeFader, TrackSlot::PostFader),
            (kUsedAsPanner, TrackSlot::Panner),
        ]
        .into_iter()
        .find(|&(location, _)| int64::from(enums::as_i32(location)) == slot)
        .map(|(_, slot)| slot)
    });
    track
}

impl<P: Vst3Plugin> IInfoListenerTrait for Component<P> {
    unsafe fn setChannelContextInfos(&self, list: *mut IAttributeList) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a live attribute list or null.
            let Some(list) = (unsafe { ComRef::from_raw(list) }) else {
                return kInvalidArgument;
            };
            self.shared.instance.plugin.set_track(&track(&list));
            kResultOk
        })
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::{CStr, c_void};
    use std::sync::Mutex;

    use plugframe::{Parameter, Parameters, Plugin, PluginError, Range, Setup};
    use vst3::Steinberg::Vst::IAttributeList_::AttrID;
    use vst3::Steinberg::{kResultFalse, uint32};
    use vst3::{Class, ComWrapper};

    use super::*;
    use crate::stream::tests::Passing;

    /// A host's attribute list of a channel: the texts and the integers it holds, by key.
    #[derive(Default)]
    struct Attributes {
        texts: Vec<(AttrID, &'static str)>,
        integers: Vec<(AttrID, int64)>,
    }

    impl Class for Attributes {
        type Interfaces = (IAttributeList,);
    }

    /// Whether `id` is `key`.
    fn is(id: AttrID, key: AttrID) -> bool {
        // SAFETY: both are nul-terminated, the keys the SDK's constants.
        unsafe { CStr::from_ptr(id) == CStr::from_ptr(key) }
    }

    impl IAttributeListTrait for Attributes {
        unsafe fn setInt(&self, _id: AttrID, _value: int64) -> tresult {
            kResultFalse
        }

        unsafe fn getInt(&self, id: AttrID, value: *mut int64) -> tresult {
            match self.integers.iter().find(|&&(key, _)| is(id, key)) {
                // SAFETY: the plugin passes a writable value.
                Some(&(_, integer)) => unsafe {
                    *value = integer;
                    kResultTrue
                },
                None => kResultFalse,
            }
        }

        unsafe fn setFloat(&self, _id: AttrID, _value: f64) -> tresult {
            kResultFalse
        }

        unsafe fn getFloat(&self, _id: AttrID, _value: *mut f64) -> tresult {
            kResultFalse
        }

        unsafe fn setString(&self, _id: AttrID, _string: *const TChar) -> tresult {
            kResultFalse
        }

        unsafe fn getString(
            &self,
            id: AttrID,
            string: *mut TChar,
            size_in_bytes: uint32,
        ) -> tresult {
            match self.texts.iter().find(|&&(key, _)| is(id, key)) {
                Some(&(_, text)) => {
                    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
                    assert!(
                        units.len() * 2 <= size_in_bytes as usize,
                        "the plugin is given its notifier as it is made"
                    );
                    // SAFETY: the plugin passes a buffer of `size_in_bytes`, which holds the name and its nul.
                    unsafe {
                        string.copy_from_nonoverlapping(units.as_ptr() as *const TChar, units.len())
                    };
                    kResultTrue
                }
                None => kResultFalse,
            }
        }

        unsafe fn setBinary(
            &self,
            _id: AttrID,
            _data: *const c_void,
            _size_in_bytes: uint32,
        ) -> tresult {
            kResultFalse
        }

        unsafe fn getBinary(
            &self,
            _id: AttrID,
            _data: *mut *const c_void,
            _size_in_bytes: *mut uint32,
        ) -> tresult {
            kResultFalse
        }
    }

    const GAIN: [Parameter; 1] = [Parameter::new(
        "gain",
        "Gain",
        Range::Linear { min: 0.0, max: 1.0 },
        1.0,
    )];

    /// Notes each track it is told.
    struct Tracked(Mutex<Vec<Track>>);

    impl Plugin for Tracked {
        const NAME: &'static str = "Tracked";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &GAIN;
        type Processor = Passing;

        fn new() -> Self {
            Tracked(Mutex::default())
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }

        fn set_track(&self, track: &Track) {
            self.0
                .lock()
                .expect("the plugin is given its notifier as it is made")
                .push(track.clone());
        }
    }

    impl Vst3Plugin for Tracked {
        const CLASS_ID: [u32; 4] = [1, 2, 3, 4];
        const SUBCATEGORIES: &'static str = "Fx";
    }

    #[test]
    fn the_plugin_is_told_the_channel_s_name_colour_identifier_place_and_its_slot() {
        let component = Component::<Tracked>::new();
        let place = |index, slot| Attributes {
            integers: vec![(kChannelIndexKey, index), (kChannelPluginLocationKey, slot)],
            ..Attributes::default()
        };
        for attributes in [
            Attributes {
                texts: vec![
                    (kChannelNameKey, "Vocals"),
                    (kChannelUIDKey, "2F1A"),
                    (kChannelIndexNamespaceKey, "Channel"),
                ],
                integers: vec![
                    (kChannelColorKey, 0xFF_C8_1E_0A),
                    (kChannelIndexKey, 3),
                    (kChannelPluginLocationKey, 1),
                ],
            },
            Attributes::default(),
            // Cubase's first index as it opens a project; a slot the SDK does not name.
            place(0, 7),
            place(-1, 2),
            place(int64::from(u32::MAX) + 1, 0),
        ] {
            let list = ComWrapper::new(attributes)
                .to_com_ptr::<IAttributeList>()
                .expect("the plugin is given its notifier as it is made");
            // SAFETY: the list is alive for the call.
            let result = unsafe { component.setChannelContextInfos(list.as_ptr()) };
            assert_eq!(result, kResultOk);
        }
        let told = component
            .shared
            .instance
            .plugin
            .0
            .lock()
            .expect("the plugin is given its notifier as it is made")
            .clone();
        assert_eq!(told[0].name.as_deref(), Some("Vocals"));
        assert_eq!(told[0].color, Some([0xC8, 0x1E, 0x0A, 0xFF]));
        assert_eq!(told[0].uid.as_deref(), Some("2F1A"));
        assert_eq!(told[0].index, Some(3));
        assert_eq!(told[0].index_namespace.as_deref(), Some("Channel"));
        assert_eq!(told[0].slot, Some(TrackSlot::PostFader));
        assert_eq!(
            told[1],
            Track::default(),
            "a host that tells nothing of the channel"
        );
        let places: Vec<_> = told[2..]
            .iter()
            .map(|track| (track.index, track.slot))
            .collect();
        assert_eq!(
            places,
            [
                (None, None),
                (None, Some(TrackSlot::Panner)),
                (None, Some(TrackSlot::PreFader)),
            ]
        );
    }
}
