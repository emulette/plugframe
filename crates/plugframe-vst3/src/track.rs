//! The channel the host has the plugin on (`IInfoListener`), as a `plugframe::Track` the plugin is told: its name and
//! colour.

use plugframe::{Track, panics};
use vst3::ComRef;
use vst3::Steinberg::Vst::ChannelContext::{IInfoListenerTrait, kChannelColorKey, kChannelNameKey};
use vst3::Steinberg::Vst::{IAttributeList, IAttributeListTrait, TChar};
use vst3::Steinberg::{int64, kInternalError, kInvalidArgument, kResultOk, kResultTrue, tresult};

use crate::Vst3Plugin;
use crate::component::Component;

/// The longest name read, in UTF-16 units, its nul among them.
const NAME_UNITS: usize = 1_024;

/// The track `list` holds: the name and the colour it has.
fn track(list: &ComRef<'_, IAttributeList>) -> Track {
    let mut track = Track::default();
    let mut name = [0 as TChar; NAME_UNITS];
    // SAFETY: the key is the SDK's nul-terminated constant, and the buffer holds as many bytes as are given.
    let result = unsafe {
        list.getString(
            kChannelNameKey,
            name.as_mut_ptr(),
            size_of_val(&name) as u32,
        )
    };
    if result == kResultOk || result == kResultTrue {
        let length = name
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(NAME_UNITS);
        track.name = Some(String::from_utf16_lossy(&name[..length]));
    }
    let mut color: int64 = 0;
    // SAFETY: as above, the value writable.
    let result = unsafe { list.getInt(kChannelColorKey, &mut color) };
    if result == kResultOk || result == kResultTrue {
        // A colour spec: alpha, red, green and blue, from the high byte down.
        let [alpha, red, green, blue] = (color as u32).to_be_bytes();
        track.color = Some([red, green, blue, alpha]);
    }
    track
}

impl<P: Vst3Plugin> IInfoListenerTrait for Component<P> {
    unsafe fn setChannelContextInfos(&self, list: *mut IAttributeList) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a live attribute list or null.
            let Some(list) = (unsafe { ComRef::from_raw(list) }) else {
                return kInvalidArgument;
            };
            crate::survey::channel_context(self.survey_id(), &list);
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
    use crate::errors::TEST_PANICS;
    use crate::stream::tests::Passing;

    /// A host's attribute list of a channel's name, if any, and colour, if any.
    struct Attributes {
        name: Option<&'static str>,
        color: Option<u32>,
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
            match self.color {
                // SAFETY: the plugin passes a writable value.
                Some(color) if is(id, kChannelColorKey) => unsafe {
                    *value = int64::from(color);
                    kResultTrue
                },
                _ => kResultFalse,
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
            match self.name {
                Some(name) if is(id, kChannelNameKey) => {
                    let units: Vec<u16> = name.encode_utf16().chain([0]).collect();
                    assert!(units.len() * 2 <= size_in_bytes as usize, "{TEST_PANICS}");
                    // SAFETY: the plugin passes a buffer of `size_in_bytes`, which holds the name and its nul.
                    unsafe {
                        string.copy_from_nonoverlapping(units.as_ptr() as *const TChar, units.len())
                    };
                    kResultTrue
                }
                _ => kResultFalse,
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
            self.0.lock().expect(TEST_PANICS).push(track.clone());
        }
    }

    impl Vst3Plugin for Tracked {
        const CLASS_ID: [u32; 4] = [1, 2, 3, 4];
        const SUBCATEGORIES: &'static str = "Fx";
    }

    #[test]
    fn the_plugin_is_told_the_channel_s_name_and_colour() {
        let component = Component::<Tracked>::new();
        for attributes in [
            Attributes {
                name: Some("Vocals"),
                color: Some(0xFF_C8_1E_0A),
            },
            Attributes {
                name: None,
                color: None,
            },
        ] {
            let list = ComWrapper::new(attributes)
                .to_com_ptr::<IAttributeList>()
                .expect(TEST_PANICS);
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
            .expect(TEST_PANICS)
            .clone();
        assert_eq!(told[0].name.as_deref(), Some("Vocals"));
        assert_eq!(told[0].color, Some([0xC8, 0x1E, 0x0A, 0xFF]));
        assert_eq!(
            told[1],
            Track::default(),
            "a host that tells nothing of the channel"
        );
    }
}
