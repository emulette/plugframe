//! The plugin factory the host gets from the bundle: the plugin's class, whose class info it gives in UTF-16 too, and
//! after it, for a plugin that takes the place of older classes, the class that lists them. cargo-plugframe asks it for
//! what `describe.rs` gives.

#[cfg(target_os = "linux")]
use std::cell::RefCell;
use std::ffi::c_void;
use std::marker::PhantomData;

use plugframe::panics;
#[cfg(target_os = "linux")]
use vst3::ComPtr;
#[cfg(target_os = "linux")]
use vst3::Steinberg::Linux::IRunLoop;
use vst3::Steinberg::{
    FIDString, FUnknown, IPluginFactory2Trait, IPluginFactory3, IPluginFactory3Trait,
    IPluginFactoryTrait, PClassInfo, PClassInfo_, PClassInfo2, PClassInfoW, PFactoryInfo,
    PFactoryInfo_, TUID, kInternalError, kInvalidArgument, kResultOk, tresult,
};
use vst3::{Class, ComWrapper};

use crate::Vst3Plugin;
use crate::component::Component;
use crate::describe::IDescribe;
use crate::enums;
use crate::replaced::Compatibility;
#[cfg(target_os = "linux")]
use crate::run_loop;
use crate::strings;

const CATEGORY: &str = "Audio Module Class";
/// The category hosts find the class of `IPluginCompatibility` by.
const COMPATIBILITY_CATEGORY: &str = "Plugin Compatibility Class";
const SDK_VERSION: &str = "VST 3.8.0";

/// The bytes `PFactoryInfo` has for the maker's page, its nul among them.
const URL_ROOM: usize = 256;
/// The bytes `PFactoryInfo` has for the maker's e-mail address, its nul among them.
const EMAIL_ROOM: usize = 128;

/// Panics if the maker's page `url` or e-mail address `email` does not fit the factory's info, as one cut short leads
/// nowhere. Evaluated as a constant, it stops the plugin's build.
const fn check_links(url: &str, email: &str) {
    if url.len() >= URL_ROOM {
        panic!("the plugin's page (URL) is longer than the 255 bytes VST3 has room for");
    }
    if email.len() >= EMAIL_ROOM {
        panic!("the maker's e-mail address (EMAIL) is longer than the 127 bytes VST3 has room for");
    }
}

pub(crate) struct Factory<P> {
    plugin: PhantomData<fn() -> P>,
    /// The run loop of the context the host set, for the instances made after; on the host's UI thread alone.
    #[cfg(target_os = "linux")]
    run_loop: RefCell<Option<ComPtr<IRunLoop>>>,
}

impl<P: Vst3Plugin> Factory<P> {
    pub(crate) fn new() -> Self {
        const { check_links(P::URL, P::EMAIL) };
        Self {
            plugin: PhantomData,
            #[cfg(target_os = "linux")]
            run_loop: RefCell::new(None),
        }
    }
}

impl<P: Vst3Plugin> Class for Factory<P> {
    type Interfaces = (IPluginFactory3, IDescribe);
}

/// What a host is told of one of the factory's classes, beside what is the same of each.
struct ClassDescription {
    id: TUID,
    category: &'static str,
    subcategories: &'static str,
}

/// The factory's classes, in its order: the plugin, and the class that lists those it replaces, where it replaces any.
fn classes<P: Vst3Plugin>() -> impl Iterator<Item = ClassDescription> {
    let compatibility = (!P::REPLACES.is_empty()).then(|| ClassDescription {
        id: Compatibility::<P>::class_id(),
        category: COMPATIBILITY_CATEGORY,
        subcategories: "",
    });
    [ClassDescription {
        id: class_id::<P>(),
        category: CATEGORY,
        subcategories: P::SUBCATEGORIES,
    }]
    .into_iter()
    .chain(compatibility)
}

/// The factory's class at the host's `index`.
fn class_at<P: Vst3Plugin>(index: i32) -> Option<ClassDescription> {
    classes::<P>().nth(usize::try_from(index).ok()?)
}

/// The class id of `P`.
pub(crate) fn class_id<P: Vst3Plugin>() -> TUID {
    let [a, b, c, d] = P::CLASS_ID;
    vst3::uid(a, b, c, d)
}

impl<P: Vst3Plugin> IPluginFactoryTrait for Factory<P> {
    unsafe fn getFactoryInfo(&self, info: *mut PFactoryInfo) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a writable `PFactoryInfo` or null.
            let Some(info) = (unsafe { info.as_mut() }) else {
                return kInvalidArgument;
            };
            strings::copy_utf8(P::VENDOR, &mut info.vendor);
            strings::copy_utf8(P::URL, &mut info.url);
            strings::copy_utf8(P::EMAIL, &mut info.email);
            // Cubase lists no class of a factory that does not give its class info in UTF-16.
            info.flags = enums::as_i32(PFactoryInfo_::FactoryFlags_::kUnicode);
            kResultOk
        })
    }

    unsafe fn countClasses(&self) -> i32 {
        panics::caught(0, || classes::<P>().count() as i32)
    }

    unsafe fn getClassInfo(&self, index: i32, info: *mut PClassInfo) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a writable `PClassInfo` or null.
            let Some(info) = (unsafe { info.as_mut() }) else {
                return kInvalidArgument;
            };
            let Some(class) = class_at::<P>(index) else {
                return kInvalidArgument;
            };
            info.cid = class.id;
            info.cardinality = enums::as_i32(PClassInfo_::ClassCardinality_::kManyInstances);
            strings::copy_utf8(class.category, &mut info.category);
            strings::copy_utf8(P::NAME, &mut info.name);
            kResultOk
        })
    }

    unsafe fn createInstance(
        &self,
        cid: FIDString,
        iid: FIDString,
        obj: *mut *mut c_void,
    ) -> tresult {
        panics::caught(kInternalError, || {
            if cid.is_null() || iid.is_null() || obj.is_null() {
                return kInvalidArgument;
            }
            // SAFETY: a class id is 16 bytes, checked not null above.
            let cid = unsafe { *cid.cast::<TUID>() };
            let instance = if cid == class_id::<P>() {
                let component = Component::<P>::new();
                #[cfg(target_os = "linux")]
                component.set_run_loop(self.run_loop.borrow().clone());
                ComWrapper::new(component).to_com_ptr::<FUnknown>()
            } else if !P::REPLACES.is_empty() && cid == Compatibility::<P>::class_id() {
                ComWrapper::new(Compatibility::<P>::new()).to_com_ptr::<FUnknown>()
            } else {
                return kInvalidArgument;
            }
            .expect("the class implements the interface it is cast to");
            let pointer = instance.as_ptr();
            // SAFETY: `pointer` is a live object; `queryInterface` takes its own reference for the host, and `instance`
            // releases the one it holds when it goes out of scope.
            unsafe { ((*(*pointer).vtbl).queryInterface)(pointer, iid.cast::<TUID>(), obj) }
        })
    }
}

impl<P: Vst3Plugin> IPluginFactory2Trait for Factory<P> {
    unsafe fn getClassInfo2(&self, index: i32, info: *mut PClassInfo2) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a writable `PClassInfo2` or null.
            let Some(info) = (unsafe { info.as_mut() }) else {
                return kInvalidArgument;
            };
            let Some(class) = class_at::<P>(index) else {
                return kInvalidArgument;
            };
            info.cid = class.id;
            info.cardinality = enums::as_i32(PClassInfo_::ClassCardinality_::kManyInstances);
            strings::copy_utf8(class.category, &mut info.category);
            strings::copy_utf8(P::NAME, &mut info.name);
            info.classFlags = 0;
            strings::copy_utf8(class.subcategories, &mut info.subCategories);
            strings::copy_utf8(P::VENDOR, &mut info.vendor);
            strings::copy_utf8(P::VERSION, &mut info.version);
            strings::copy_utf8(SDK_VERSION, &mut info.sdkVersion);
            kResultOk
        })
    }
}

impl<P: Vst3Plugin> IPluginFactory3Trait for Factory<P> {
    unsafe fn getClassInfoUnicode(&self, index: i32, info: *mut PClassInfoW) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a writable `PClassInfoW` or null.
            let Some(info) = (unsafe { info.as_mut() }) else {
                return kInvalidArgument;
            };
            let Some(class) = class_at::<P>(index) else {
                return kInvalidArgument;
            };
            info.cid = class.id;
            info.cardinality = enums::as_i32(PClassInfo_::ClassCardinality_::kManyInstances);
            strings::copy_utf8(class.category, &mut info.category);
            strings::copy_utf16(P::NAME, &mut info.name);
            info.classFlags = 0;
            strings::copy_utf8(class.subcategories, &mut info.subCategories);
            strings::copy_utf16(P::VENDOR, &mut info.vendor);
            strings::copy_utf16(P::VERSION, &mut info.version);
            strings::copy_utf16(SDK_VERSION, &mut info.sdkVersion);
            kResultOk
        })
    }

    /// The factory keeps nothing of the host's context but its run loop, on Linux: each instance takes a context of
    /// its own as the host initializes it.
    #[cfg_attr(
        not(target_os = "linux"),
        expect(unused_variables, reason = "only Linux hosts give a run loop")
    )]
    unsafe fn setHostContext(&self, context: *mut FUnknown) -> tresult {
        #[cfg(target_os = "linux")]
        return panics::caught(kInternalError, || {
            // SAFETY: the host passes its live context, or null.
            let run_loop = unsafe { run_loop::given(context) };
            // The one before is released once the factory is no longer borrowed, as its release calls the host.
            let _before = self.run_loop.replace(run_loop);
            kResultOk
        });
        #[cfg(not(target_os = "linux"))]
        kResultOk
    }
}

#[cfg(test)]
mod tests {
    use plugframe::{Parameters, Plugin, PluginError, Setup};

    use super::*;
    use crate::stream::tests::Passing;
    use crate::strings::read_utf8;

    /// A plugin whose name is not ASCII.
    struct Named;

    impl Plugin for Named {
        const NAME: &'static str = "게인 Gain";
        const VENDOR: &'static str = "plugframe";
        const URL: &'static str = "https://example.com/gain";
        const EMAIL: &'static str = "support@example.com";
        const VERSION: &'static str = "1.0";
        const PARAMETERS: &'static [plugframe::Parameter] = &[];
        type Processor = Passing;

        fn new() -> Self {
            Named
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }
    }

    impl Vst3Plugin for Named {
        const CLASS_ID: [u32; 4] = [1, 2, 3, 4];
        const SUBCATEGORIES: &'static str = "Fx";
    }

    #[test]
    fn the_factory_gives_its_class_info_in_utf_16() {
        let factory = Factory::<Named>::new();
        // SAFETY: each structure is alive and writable for its call.
        unsafe {
            let mut factory_info: PFactoryInfo = std::mem::zeroed();
            assert_eq!(factory.getFactoryInfo(&mut factory_info), kResultOk);
            assert_eq!(
                factory_info.flags,
                enums::as_i32(PFactoryInfo_::FactoryFlags_::kUnicode)
            );
            assert_eq!(read_utf8(&factory_info.url), Named::URL);
            assert_eq!(read_utf8(&factory_info.email), Named::EMAIL);
            let mut info: PClassInfoW = std::mem::zeroed();
            assert_eq!(factory.getClassInfoUnicode(0, &mut info), kResultOk);
            assert_eq!(info.cid, class_id::<Named>());
            assert_eq!(strings::read_utf16(&info.name), Named::NAME);
            assert_eq!(strings::read_utf16(&info.vendor), Named::VENDOR);
            assert_eq!(strings::read_utf16(&info.version), Named::VERSION);
            assert_eq!(strings::read_utf16(&info.sdkVersion), SDK_VERSION);
            assert_eq!(factory.getClassInfoUnicode(1, &mut info), kInvalidArgument);
        }
    }

    #[test]
    fn links_as_long_as_the_factory_s_info_has_room_for_are_kept_whole() {
        // SAFETY: the structure is one of integers alone.
        let info: PFactoryInfo = unsafe { std::mem::zeroed() };
        assert_eq!((info.url.len(), info.email.len()), (URL_ROOM, EMAIL_ROOM));
        check_links(&"u".repeat(255), &"e".repeat(127));
    }

    #[test]
    #[should_panic(expected = "URL")]
    fn a_page_too_long_for_the_factory_s_info_is_refused() {
        check_links(&"u".repeat(256), "");
    }

    #[test]
    #[should_panic(expected = "EMAIL")]
    fn an_e_mail_address_too_long_for_the_factory_s_info_is_refused() {
        check_links("", &"e".repeat(128));
    }
}
