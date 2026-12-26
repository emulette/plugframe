//! What the factory says of the plugin to cargo-plugframe, which opens the library it built and asks for it, through an
//! interface of plugframe's own that no host asks for: the module as its `moduleinfo.json` lists it, and the factory
//! presets with the plugin they are of, in JSON.
//!
//! cargo-plugframe's `describe.rs` declares the interface again, as the two do not build together: a change of its
//! contract takes another id on both sides.

use std::ffi::{c_char, c_void};

use plugframe::panics;
use plugframe::wrapper::{json_string, presets_json};
use vst3::Steinberg::{
    FUnknown, FUnknownVtbl, IPluginFactory3Trait, IPluginFactoryTrait, PClassInfoW, PFactoryInfo,
    PFactoryInfo_, TUID, kInternalError, kInvalidArgument, kResultOk, tresult,
};
use vst3::com_scrape_types::{
    Class, Construct, Guid, Header, Inherits, Interface, Unknown, Wrapper,
};

use crate::factory::Factory;
use crate::{Vst3Plugin, enums, replaced, strings};

/// What `describe` is asked for: the module, as its `moduleinfo.json` lists it.
const MODULE: u32 = 0;
/// The plugin and its factory presets, each with its state, for the files hosts keep presets in: an instance is made for
/// each.
const PRESETS: u32 = 1;

/// Takes the `length` bytes at `data`, JSON in UTF-8, which are there for the call alone; `context` is the one given
/// beside it.
pub(crate) type Sink =
    unsafe extern "system" fn(context: *mut c_void, data: *const u8, length: usize);

/// The interface cargo-plugframe asks the factory for.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct IDescribe {
    vtbl: *const IDescribeVtbl,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct IDescribeVtbl {
    base: FUnknownVtbl,
    describe: unsafe extern "system" fn(
        this: *mut IDescribe,
        what: u32,
        sink: Option<Sink>,
        context: *mut c_void,
    ) -> tresult,
}

// SAFETY: the interface's vtable starts with `FUnknown`'s.
unsafe impl Inherits<FUnknown> for IDescribe {}

impl Unknown for IDescribe {
    unsafe fn query_interface(this: *mut Self, iid: &Guid) -> Option<*mut c_void> {
        // SAFETY: the caller passes a live object, whose vtable starts with `FUnknown`'s.
        unsafe { FUnknown::query_interface(this.cast(), iid) }
    }

    unsafe fn add_ref(this: *mut Self) -> usize {
        // SAFETY: as above.
        unsafe { FUnknown::add_ref(this.cast()) }
    }

    unsafe fn release(this: *mut Self) -> usize {
        // SAFETY: as above.
        unsafe { FUnknown::release(this.cast()) }
    }
}

// SAFETY: the interface is a pointer to its vtable, which starts with `FUnknown`'s, the one it inherits.
unsafe impl Interface for IDescribe {
    type Vtbl = IDescribeVtbl;
    /// The same bytes on every system, made at random.
    const IID: Guid = [
        0x2d, 0x56, 0x80, 0x2c, 0x9b, 0xc0, 0x13, 0xbc, 0x95, 0x99, 0xcd, 0xc4, 0xbc, 0xe7, 0x49,
        0xc5,
    ];

    fn inherits(iid: &Guid) -> bool {
        iid == &Self::IID || FUnknown::inherits(iid)
    }
}

pub(crate) trait IDescribeTrait {
    /// Gives `sink`, once, the JSON of what `what` names, with `context`; `kInvalidArgument` for another `what` or no
    /// sink.
    ///
    /// # Safety
    ///
    /// `sink` takes `context` and the bytes of its call.
    unsafe fn describe(&self, what: u32, sink: Option<Sink>, context: *mut c_void) -> tresult;
}

impl IDescribe {
    const fn make_vtbl<C, W, const OFFSET: isize>() -> IDescribeVtbl
    where
        C: IDescribeTrait + Class,
        W: Wrapper<C>,
    {
        unsafe extern "system" fn describe<C, W, const OFFSET: isize>(
            this: *mut IDescribe,
            what: u32,
            sink: Option<Sink>,
            context: *mut c_void,
        ) -> tresult
        where
            C: IDescribeTrait + Class,
            W: Wrapper<C>,
        {
            // SAFETY: the caller passes the interface of a live object of `C`, `OFFSET` bytes into its header, and a
            // sink that takes its context.
            unsafe {
                let header = this.cast::<u8>().offset(-OFFSET).cast::<Header<C>>();
                (*W::data_from_header(header)).describe(what, sink, context)
            }
        }

        IDescribeVtbl {
            base: FUnknown::make_vtbl::<C, W, OFFSET>(),
            describe: describe::<C, W, OFFSET>,
        }
    }
}

// SAFETY: the object points to the interface's vtable for `C`, at `OFFSET` in its header.
unsafe impl<C, W, const OFFSET: isize> Construct<C, W, OFFSET> for IDescribe
where
    C: IDescribeTrait + Class,
    W: Wrapper<C>,
{
    const OBJ: Self = Self {
        vtbl: &Self::make_vtbl::<C, W, OFFSET>(),
    };
}

impl<P: Vst3Plugin> IDescribeTrait for Factory<P> {
    unsafe fn describe(&self, what: u32, sink: Option<Sink>, context: *mut c_void) -> tresult {
        panics::caught(kInternalError, || {
            let Some(sink) = sink else {
                return kInvalidArgument;
            };
            let json = match what {
                MODULE => module(self),
                PRESETS => presets(self),
                _ => return kInvalidArgument,
            };
            // SAFETY: the bytes are there for the call, and the caller gave the context for the sink.
            unsafe { sink(context, json.as_ptr(), json.len()) };
            kResultOk
        })
    }
}

/// The module of `factory` in JSON, by the keys the SDK's `moduleinfo.json` has, but the module's own name and version,
/// which are the bundle's. Each value is read back from what the factory gives a host, so that a text its structures
/// cut is cut here too.
fn module<P: Vst3Plugin>(factory: &Factory<P>) -> String {
    // SAFETY: the structures are of integers alone, valid zeroed, and writable for each call.
    let (info, classes) = unsafe {
        let mut info: PFactoryInfo = std::mem::zeroed();
        factory.getFactoryInfo(&mut info);
        let classes: Vec<String> = (0..factory.countClasses())
            .map(|index| {
                let mut info: PClassInfoW = std::mem::zeroed();
                factory.getClassInfoUnicode(index, &mut info);
                class(&info)
            })
            .collect();
        (info, classes)
    };
    let flag = |flag| enums::as_i32(flag) & info.flags != 0;
    let compatibility = if P::REPLACES.is_empty() {
        String::new()
    } else {
        format!("\"Compatibility\":{},", replaced::json::<P>())
    };
    format!(
        "{{\"Factory Info\":{{\"Vendor\":{},\"URL\":{},\"E-Mail\":{},\"Flags\":{{\"Unicode\":{},\
         \"Classes Discardable\":{},\"Component Non Discardable\":{}}}}},{compatibility}\"Classes\":[{}]}}",
        utf8(&info.vendor),
        utf8(&info.url),
        utf8(&info.email),
        flag(PFactoryInfo_::FactoryFlags_::kUnicode),
        flag(PFactoryInfo_::FactoryFlags_::kClassesDiscardable),
        flag(PFactoryInfo_::FactoryFlags_::kComponentNonDiscardable),
        classes.join(","),
    )
}

/// The plugin's class and factory presets, in JSON. The class's texts are read back as a host gets them, which looks for
/// the presets' files in folders of its vendor's and its name.
fn presets<P: Vst3Plugin>(factory: &Factory<P>) -> String {
    // SAFETY: the structure is of integers alone, valid zeroed, and writable for the call.
    let info = unsafe {
        let mut info: PClassInfoW = std::mem::zeroed();
        factory.getClassInfoUnicode(0, &mut info);
        info
    };
    format!(
        "{{\"CID\":\"{}\",\"Name\":{},\"Vendor\":{},\"Sub Categories\":{},\"Presets\":{}}}",
        class_id_text(&info.cid),
        json_string(&strings::read_utf16(&info.name)),
        json_string(&strings::read_utf16(&info.vendor)),
        utf8(&info.subCategories),
        presets_json::<P>(),
    )
}

/// The class `info` is of, in JSON.
fn class(info: &PClassInfoW) -> String {
    let utf16 = |units| json_string(&strings::read_utf16(units));
    let subcategories: Vec<String> = strings::read_utf8(&info.subCategories)
        .split('|')
        .filter(|part| !part.is_empty())
        .map(json_string)
        .collect();
    let subcategories = if subcategories.is_empty() {
        String::new()
    } else {
        format!("\"Sub Categories\":[{}],", subcategories.join(","))
    };
    format!(
        "{{\"CID\":\"{}\",\"Category\":{},\"Name\":{},\"Vendor\":{},\"Version\":{},\"SDKVersion\":{},\
         {subcategories}\"Class Flags\":{},\"Cardinality\":{}}}",
        class_id_text(&info.cid),
        utf8(&info.category),
        utf16(&info.name),
        utf16(&info.vendor),
        utf16(&info.version),
        utf16(&info.sdkVersion),
        info.classFlags,
        info.cardinality,
    )
}

/// The UTF-8 text in `bytes` as a JSON string.
fn utf8(bytes: &[c_char]) -> String {
    json_string(&strings::read_utf8(bytes))
}

/// The class id `id` as the SDK writes one in text, the same on every system: 32 hexadecimal digits.
pub(crate) fn class_id_text(id: &TUID) -> String {
    let [a0, a1, a2, a3, b0, b1, b2, b3, rest @ ..] = id.map(|byte| byte as u8);
    // On Windows the first eight bytes are a COM GUID's number and its two halves of one, each from its low byte on.
    #[cfg(windows)]
    let [a0, a1, a2, a3, b0, b1, b2, b3] = [a3, a2, a1, a0, b1, b0, b3, b2];
    [a0, a1, a2, a3, b0, b1, b2, b3]
        .iter()
        .chain(&rest)
        .map(|byte| format!("{byte:02X}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use plugframe::{Parameter, Parameters, Plugin, PluginError, Setup};
    use vst3::ComWrapper;
    use vst3::Steinberg::IPluginFactory;

    use super::*;
    use crate::Replaced;
    use crate::stream::tests::Passing;

    /// What cargo-plugframe gets of `P`'s factory for `what`, asked as it asks: the result, and each text given.
    fn described<P: Vst3Plugin>(what: u32) -> (tresult, Vec<String>) {
        unsafe extern "system" fn keep(context: *mut c_void, data: *const u8, length: usize) {
            // SAFETY: the test passes its list, and the factory `length` readable bytes.
            unsafe {
                let bytes = std::slice::from_raw_parts(data, length).to_vec();
                (*context.cast::<Vec<String>>())
                    .push(String::from_utf8(bytes).expect("the JSON is text"));
            }
        }
        let factory = ComWrapper::new(Factory::<P>::new())
            .to_com_ptr::<IPluginFactory>()
            .expect("the factory is one");
        let mut given = Vec::new();
        // SAFETY: the factory is alive while the interface is held, which is released once; the list outlives the call.
        let result = unsafe {
            let describe =
                <IPluginFactory as Unknown>::query_interface(factory.as_ptr(), &IDescribe::IID)
                    .expect("the factory describes the plugin")
                    .cast::<IDescribe>();
            let result =
                ((*(*describe).vtbl).describe)(describe, what, Some(keep), (&raw mut given).cast());
            IDescribe::release(describe);
            result
        };
        (result, given)
    }

    /// A plugin of the name `$name`, whose class is `$id`, of the subcategories `$subcategories`, in the place of
    /// `$replaced`.
    macro_rules! plugin {
        ($type:ident, $name:expr, $id:expr, $subcategories:expr, $replaced:expr) => {
            struct $type;

            impl Plugin for $type {
                const NAME: &'static str = $name;
                const VENDOR: &'static str = "C:\\Audio";
                const URL: &'static str = "https://example.com";
                const EMAIL: &'static str = "me@example.com";
                const VERSION: &'static str = "1.2.3";
                const PARAMETERS: &'static [Parameter] = &[];
                type Processor = Passing;

                fn new() -> Self {
                    $type
                }

                fn processor(
                    &self,
                    _setup: &Setup,
                    _parameters: &Parameters,
                ) -> Result<Passing, PluginError> {
                    Ok(Passing)
                }
            }

            impl Vst3Plugin for $type {
                const CLASS_ID: [u32; 4] = $id;
                const SUBCATEGORIES: &'static str = $subcategories;
                const REPLACES: &'static [Replaced] = $replaced;
            }
        };
    }

    const ID: [u32; 4] = [0x0123_4567, 0x89AB_CDEF, 0x0011_2233, 0x4455_6677];
    plugin!(
        Quoted,
        "게인 \"Gain\"",
        ID,
        "Fx|EQ",
        &[Replaced::new([1, 2, 3, 4])]
    );
    /// 82 characters, of which the structure holds 63.
    const LONG: &str =
        "0123456789012345678901234567890123456789012345678901234567890123456789012345678901";
    plugin!(Cut, LONG, ID, "", &[]);

    #[test]
    fn the_module_is_what_the_factory_gives_a_host() {
        let (result, given) = described::<Quoted>(MODULE);
        assert_eq!(result, kResultOk);
        assert_eq!(
            given,
            [concat!(
                r#"{"Factory Info":{"Vendor":"C:\\Audio","URL":"https://example.com","E-Mail":"me@example.com","#,
                r#""Flags":{"Unicode":true,"Classes Discardable":false,"Component Non Discardable":false}},"#,
                r#""Compatibility":[{"New":"0123456789ABCDEF0011223344556677","Old":["00000001000000020000000300000004"]}],"#,
                r#""Classes":[{"CID":"0123456789ABCDEF0011223344556677","Category":"Audio Module Class","#,
                r#""Name":"게인 \"Gain\"","Vendor":"C:\\Audio","Version":"1.2.3","SDKVersion":"VST 3.8.0","#,
                r#""Sub Categories":["Fx","EQ"],"Class Flags":0,"Cardinality":2147483647},"#,
                r#"{"CID":"0123456789ABCDEF00112233BBAA9988","Category":"Plugin Compatibility Class","#,
                r#""Name":"게인 \"Gain\"","Vendor":"C:\\Audio","Version":"1.2.3","SDKVersion":"VST 3.8.0","#,
                r#""Class Flags":0,"Cardinality":2147483647}]}"#,
            )]
        );
    }

    #[test]
    fn a_name_the_factory_s_structure_cuts_is_cut_and_what_there_is_none_of_left_out() {
        let (_, given) = described::<Cut>(MODULE);
        let name = format!("\"Name\":\"{}\"", &LONG[..63]);
        assert!(given.iter().all(|json| json.contains(&name)), "{given:?}");
        assert!(
            given
                .iter()
                .all(|json| !json.contains("Compatibility") && !json.contains("Sub Categories")),
            "{given:?}"
        );
    }

    #[test]
    fn the_presets_come_with_the_class_a_host_finds_their_files_by() {
        let (result, given) = described::<Cut>(PRESETS);
        assert_eq!(result, kResultOk);
        let expected = format!(
            r#"{{"CID":"0123456789ABCDEF0011223344556677","Name":"{}","Vendor":"C:\\Audio","Sub Categories":"","Presets":[]}}"#,
            &LONG[..63]
        );
        assert_eq!(given, [expected]);
    }

    #[test]
    fn what_no_cargo_plugframe_asks_for_is_refused() {
        assert_eq!(described::<Cut>(u32::MAX), (kInvalidArgument, Vec::new()));
    }
}
