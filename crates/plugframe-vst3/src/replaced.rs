//! The older classes a plugin takes the place of, as a VST2 version's or one built with another framework: a class of
//! the factory's own that lists them (`IPluginCompatibility`), and the parameters of the plugin that take the place of
//! theirs (`IRemapParamID`).

use std::marker::PhantomData;

use plugframe::{BYPASS, Parameter, panics};
use vst3::Steinberg::Vst::{IRemapParamIDTrait, ParamID, kNoParamId};
use vst3::Steinberg::{
    IBStream, IPluginCompatibility, IPluginCompatibilityTrait, TUID, kInternalError,
    kInvalidArgument, kResultFalse, kResultOk, tresult,
};
use vst3::{Class, ComRef};

use crate::Vst3Plugin;
use crate::component::Component;
use crate::stream;

/// An older class the plugin takes the place of in the sessions saved with it, one of `Vst3Plugin::REPLACES`.
#[derive(Debug, Clone, Copy)]
pub struct Replaced {
    class_id: [u32; 4],
    parameters: &'static [(u32, &'static str)],
}

impl Replaced {
    /// The class `class_id`, as `Vst3Plugin::CLASS_ID` takes one, with none of its parameters.
    pub const fn new(class_id: [u32; 4]) -> Self {
        Self {
            class_id,
            parameters: &[],
        }
    }

    /// With the parameters of the plugin that take the place of the class's, each by the class's `ParamID`, for a VST2
    /// plugin the parameter's index, with the id of the plugin's, or of the host bypass (`plugframe::BYPASS`). A host
    /// moves the automation of one to the other as it is, from 0 to 1, so the two map it to their values alike. A
    /// parameter not among them loses its automation.
    #[must_use]
    pub const fn with_parameters(self, parameters: &'static [(u32, &'static str)]) -> Self {
        Self { parameters, ..self }
    }
}

/// Panics if a class of `replaced` is the plugin's own, `class_id`, or listed twice, or if a parameter of one is listed
/// twice or goes to none of `parameters` nor the bypass. Evaluated as a constant, it stops the plugin's build.
pub(crate) const fn check(class_id: [u32; 4], replaced: &[Replaced], parameters: &[Parameter]) {
    let mut at = 0;
    while at < replaced.len() {
        let Replaced {
            class_id: old,
            parameters: moved,
        } = replaced[at];
        if same_class(old, class_id) {
            panic!("a plugin takes the place of its own class: REPLACES lists older ones alone");
        }
        let mut earlier = 0;
        while earlier < at {
            if same_class(old, replaced[earlier].class_id) {
                panic!("REPLACES lists a class twice");
            }
            earlier += 1;
        }
        // A list goes in the parameters' order, as a rule: each is compared with the one after the last found first,
        // which takes the compiler fewer of the steps it limits.
        let mut next = 0;
        let mut highest = 0;
        let mut index = 0;
        while index < moved.len() {
            let (old_id, id) = moved[index];
            // One above every one before it is none of them.
            let mut earlier = if old_id > highest { index } else { 0 };
            while earlier < index {
                if moved[earlier].0 == old_id {
                    panic!("REPLACES lists a parameter of a class twice");
                }
                earlier += 1;
            }
            if old_id > highest {
                highest = old_id;
            }
            if next < parameters.len() && same_text(parameters[next].id(), id) {
                next += 1;
            } else if !same_text(BYPASS.id(), id) {
                next = 0;
                while next < parameters.len() && !same_text(parameters[next].id(), id) {
                    next += 1;
                }
                if next == parameters.len() {
                    panic!(
                        "REPLACES moves a parameter to one the plugin does not have: give the id of one of its PARAMETERS, or the bypass's"
                    );
                }
                next += 1;
            }
            index += 1;
        }
        at += 1;
    }
}

/// Whether `one` and `other` are one class id, as a `const fn` compares them.
const fn same_class(one: [u32; 4], other: [u32; 4]) -> bool {
    one[0] == other[0] && one[1] == other[1] && one[2] == other[2] && one[3] == other[3]
}

/// Whether `one` and `other` are the same text, as a `const fn` compares them.
const fn same_text(one: &str, other: &str) -> bool {
    let (one, other) = (one.as_bytes(), other.as_bytes());
    if one.len() != other.len() {
        return false;
    }
    let mut index = 0;
    while index < one.len() {
        if one[index] != other[index] {
            return false;
        }
        index += 1;
    }
    true
}

/// The class that lists the classes `P` replaces, which the factory has beside the plugin's for one that replaces any.
pub(crate) struct Compatibility<P>(PhantomData<fn() -> P>);

impl<P: Vst3Plugin> Compatibility<P> {
    pub(crate) fn new() -> Self {
        Self(PhantomData)
    }

    /// The class's own id: the plugin's with the bits of its last word turned over, so that a plugin does not choose
    /// one. No session keeps it.
    pub(crate) fn class_id() -> TUID {
        let [a, b, c, d] = P::CLASS_ID;
        vst3::uid(a, b, c, !d)
    }
}

impl<P: Vst3Plugin> Class for Compatibility<P> {
    type Interfaces = (IPluginCompatibility,);
}

/// `class_id` as the SDK writes one in text: 32 hexadecimal digits.
fn text([a, b, c, d]: [u32; 4]) -> String {
    format!("{a:08X}{b:08X}{c:08X}{d:08X}")
}

/// The classes `P` replaces, as the SDK's JSON lists them.
pub(crate) fn json<P: Vst3Plugin>() -> String {
    let old: Vec<String> = P::REPLACES
        .iter()
        .map(|replaced| format!("\"{}\"", text(replaced.class_id)))
        .collect();
    format!(
        "[{{\"New\":\"{}\",\"Old\":[{}]}}]",
        text(P::CLASS_ID),
        old.join(",")
    )
}

impl<P: Vst3Plugin> IPluginCompatibilityTrait for Compatibility<P> {
    unsafe fn getCompatibilityJSON(&self, stream: *mut IBStream) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a valid stream or null.
            let Some(stream) = (unsafe { ComRef::from_raw(stream) }) else {
                return kInvalidArgument;
            };
            stream::write_all(stream, json::<P>().as_bytes())
        })
    }
}

impl<P: Vst3Plugin> IRemapParamIDTrait for Component<P> {
    unsafe fn getCompatibleParamID(
        &self,
        class: *const TUID,
        old: ParamID,
        id: *mut ParamID,
    ) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a class id and a writable id, or null.
            let (Some(class), Some(id)) = (unsafe { (class.as_ref(), id.as_mut()) }) else {
                return kInvalidArgument;
            };
            *id = kNoParamId;
            let found = P::REPLACES
                .iter()
                .find(|replaced| {
                    let [a, b, c, d] = replaced.class_id;
                    vst3::uid(a, b, c, d) == *class
                })
                .and_then(|replaced| replaced.parameters.iter().find(|(from, _)| *from == old))
                .and_then(|(_, to)| {
                    let parameters = &self.shared.instance.parameters;
                    parameters.info(parameters.index_of_id(to)?)
                });
            let Some(found) = found else {
                return kResultFalse;
            };
            *id = found.numeric_id();
            kResultOk
        })
    }
}

#[cfg(test)]
mod tests {
    use plugframe::{Parameters, Plugin, PluginError, Range, Setup};
    use vst3::Steinberg::{IPluginFactoryTrait, PClassInfo};

    use super::*;
    use crate::factory::Factory;
    use crate::stream::tests::{Passing, Stream};

    const LIST: [Parameter; 2] = [
        Parameter::new("drive", "Drive", Range::Toggle, 0.0),
        Parameter::new("curve", "Curve", Range::Toggle, 0.0),
    ];
    const FIRST: [u32; 4] = [0x0123_4567, 0x89AB_CDEF, 0, 1];
    const SECOND: [u32; 4] = [2, 2, 2, 2];

    /// A plugin in the place of two older ones, each of which had its drive under a number of its own.
    struct Successor;

    impl Plugin for Successor {
        const NAME: &'static str = "Successor";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &LIST;
        type Processor = Passing;

        fn new() -> Self {
            Successor
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }
    }

    impl Vst3Plugin for Successor {
        const CLASS_ID: [u32; 4] = [9, 9, 9, 9];
        const SUBCATEGORIES: &'static str = "Fx";
        const REPLACES: &'static [Replaced] = &[
            Replaced::new(FIRST).with_parameters(&[(0, "drive"), (1, "bypass")]),
            Replaced::new(SECOND).with_parameters(&[(0, "curve"), (1, "drive")]),
        ];
    }

    #[test]
    fn the_factory_s_second_class_lists_every_class_replaced() {
        let factory = Factory::<Successor>::new();
        let stream = Stream::host(None, Vec::new());
        // SAFETY: each structure is alive and writable for its call, and an interface's id is 16 bytes.
        unsafe {
            assert_eq!(factory.countClasses(), 2);
            let mut info: PClassInfo = std::mem::zeroed();
            assert_eq!(factory.getClassInfo(1, &mut info), kResultOk);
            let mut object = std::ptr::null_mut();
            let made = factory.createInstance(
                info.cid.as_ptr(),
                <IPluginCompatibility as vst3::Interface>::IID
                    .as_ptr()
                    .cast(),
                &mut object,
            );
            assert_eq!(made, kResultOk);
            let class = vst3::ComPtr::from_raw(object.cast::<IPluginCompatibility>())
                .expect("the factory made the class");
            assert_eq!(class.getCompatibilityJSON(stream.as_ptr()), kResultOk);
        }
        let written = stream::read_all(stream.as_com_ref()).expect("the stream holds the JSON");
        let json = String::from_utf8(written).expect("the JSON is text");
        assert_eq!(
            json,
            "[{\"New\":\"00000009000000090000000900000009\",\
             \"Old\":[\"0123456789ABCDEF0000000000000001\",\"00000002000000020000000200000002\"]}]"
        );
    }

    #[test]
    fn each_class_s_parameters_go_to_their_own_places() {
        let component = Component::<Successor>::new();
        let moved = |[a, b, c, d]: [u32; 4], old| {
            let mut id = 0;
            // SAFETY: the class id and the id outlive the call.
            let result =
                unsafe { component.getCompatibleParamID(&vst3::uid(a, b, c, d), old, &mut id) };
            (result == kResultOk).then_some(id)
        };
        assert_eq!(moved(FIRST, 0), Some(LIST[0].numeric_id()));
        assert_eq!(moved(FIRST, 1), Some(BYPASS.numeric_id()));
        assert_eq!(moved(SECOND, 0), Some(LIST[1].numeric_id()));
        assert_eq!(moved(SECOND, 1), Some(LIST[0].numeric_id()));
        assert_eq!(moved(SECOND, 2), None);
        assert_eq!(moved([3, 3, 3, 3], 0), None);
    }

    #[test]
    #[should_panic(expected = "one the plugin does not have")]
    fn a_misspelt_parameter_fails_the_check() {
        let moved = Replaced::new(FIRST).with_parameters(&[(0, "drive"), (1, "curv")]);
        check(SECOND, &[moved], &LIST);
    }

    #[test]
    #[should_panic(expected = "a parameter of a class twice")]
    fn a_parameter_listed_twice_fails_the_check() {
        let moved =
            Replaced::new(FIRST).with_parameters(&[(4, "drive"), (5, "curve"), (4, "curve")]);
        check(SECOND, &[moved], &LIST);
    }

    #[test]
    #[should_panic(expected = "a class twice")]
    fn a_class_listed_twice_fails_the_check() {
        check(SECOND, &[Replaced::new(FIRST), Replaced::new(FIRST)], &LIST);
    }

    #[test]
    #[should_panic(expected = "its own class")]
    fn the_plugin_s_own_class_fails_the_check() {
        check(FIRST, &[Replaced::new(FIRST)], &LIST);
    }
}
