//! PreSonus' extensions of VST3 that plugframe takes, which the `vst3` crate has no bindings of, declared as it
//! declares its own. They come from the PreSonus Plug-In Extensions, which PreSonus Software Ltd. wrote and placed in
//! the public domain.
//!
//! `hot_reload/gen_forwarding.py` reads the traits here.

#![expect(
    non_snake_case,
    reason = "the methods and the fields have the C++ interfaces' names"
)]

use std::ffi::c_void;

use vst3::Steinberg::{FUnknown, FUnknownVtbl, TUID};
use vst3::com_scrape_types::{
    Class, Construct, Guid, Header, Inherits, Interface, SmartPtr, Unknown, Wrapper,
};

/// `id` as `com_scrape_types` has an interface's.
pub(crate) const fn guid(id: TUID) -> Guid {
    // SAFETY: both are 16 bytes, of which every value is one of the other's.
    unsafe { std::mem::transmute(id) }
}

/// How far a plugin lowers the gain, which the host asks its edit controller as it draws its meter
/// (`ipslgainreduction.h`).
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct IGainReductionInfo {
    pub(crate) vtbl: *const IGainReductionInfoVtbl,
}

// SAFETY: the interface's vtable starts with `FUnknown`'s.
unsafe impl Inherits<FUnknown> for IGainReductionInfo {}

impl Unknown for IGainReductionInfo {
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
unsafe impl Interface for IGainReductionInfo {
    type Vtbl = IGainReductionInfoVtbl;
    const IID: Guid = guid(vst3::uid(0x8e3c292c, 0x95924f9d, 0xb2590b1e, 0x100e4198));

    fn inherits(iid: &Guid) -> bool {
        iid == &Self::IID || FUnknown::inherits(iid)
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct IGainReductionInfoVtbl {
    pub(crate) base: FUnknownVtbl,
    pub(crate) getGainReductionValueInDb:
        unsafe extern "system" fn(this: *mut IGainReductionInfo) -> f64,
}

pub(crate) trait IGainReductionInfoTrait {
    /// The gain reduction to show now, in decibels: 0 for none, or below. The host shows it as it is.
    unsafe fn getGainReductionValueInDb(&self) -> f64;
}

impl<P> IGainReductionInfoTrait for P
where
    P: SmartPtr,
    P::Target: Inherits<IGainReductionInfo>,
{
    unsafe fn getGainReductionValueInDb(&self) -> f64 {
        let this = self.ptr().cast::<IGainReductionInfo>();
        // SAFETY: the pointer's object is alive while it is held, and has the interface.
        unsafe { ((*(*this).vtbl).getGainReductionValueInDb)(this) }
    }
}

impl IGainReductionInfo {
    const fn make_vtbl<C, W, const OFFSET: isize>() -> IGainReductionInfoVtbl
    where
        C: IGainReductionInfoTrait + Class,
        W: Wrapper<C>,
    {
        unsafe extern "system" fn getGainReductionValueInDb<C, W, const OFFSET: isize>(
            this: *mut IGainReductionInfo,
        ) -> f64
        where
            C: IGainReductionInfoTrait + Class,
            W: Wrapper<C>,
        {
            // SAFETY: the host passes the interface of a live object of `C`, `OFFSET` bytes into its header.
            unsafe {
                let header = this.cast::<u8>().offset(-OFFSET).cast::<Header<C>>();
                (*W::data_from_header(header)).getGainReductionValueInDb()
            }
        }

        IGainReductionInfoVtbl {
            base: FUnknown::make_vtbl::<C, W, OFFSET>(),
            getGainReductionValueInDb: getGainReductionValueInDb::<C, W, OFFSET>,
        }
    }
}

// SAFETY: the object points to the interface's vtable for `C`, at `OFFSET` in its header.
unsafe impl<C, W, const OFFSET: isize> Construct<C, W, OFFSET> for IGainReductionInfo
where
    C: IGainReductionInfoTrait + Class,
    W: Wrapper<C>,
{
    const OBJ: Self = Self {
        vtbl: &Self::make_vtbl::<C, W, OFFSET>(),
    };
}
