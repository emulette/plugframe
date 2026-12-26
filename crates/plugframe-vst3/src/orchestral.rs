//! VST3 3.8.1's interface by which a host asks a plugin for its orchestral articulations, which the `vst3` crate has no
//! bindings of, declared as it declares its own (`ivstnoteexpression.h`, the namespace `NoteOnOrchestralArticulation`).
//!
//! `hot_reload/gen_forwarding.py` reads the trait here.

#![expect(
    non_snake_case,
    reason = "the method and the fields have the C++ interface's names"
)]

use std::ffi::c_void;

use vst3::Steinberg::{FUnknown, FUnknownVtbl, int16, int32, tresult};
use vst3::com_scrape_types::{
    Class, Construct, Guid, Header, Inherits, Interface, SmartPtr, Unknown, Wrapper,
};

use crate::presonus::guid;

/// How many variations a plugin has of each kind of articulation, 0 for none: a row for each class, in the order of the
/// numbers of their note on attributes, and one reserved after them.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct ClassificationVariations {
    pub(crate) classes: [[u8; 16]; 16],
    pub(crate) reserved: [u8; 16],
}

const _: () = assert!(size_of::<ClassificationVariations>() == 17 * 16);

/// Which orchestral articulations a plugin has, which the host asks its edit controller.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct IInfo {
    pub(crate) vtbl: *const IInfoVtbl,
}

// SAFETY: the interface's vtable starts with `FUnknown`'s.
unsafe impl Inherits<FUnknown> for IInfo {}

impl Unknown for IInfo {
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
unsafe impl Interface for IInfo {
    type Vtbl = IInfoVtbl;
    const IID: Guid = guid(vst3::uid(0x7d34a9b4, 0x89ca45f4, 0x9284a9fd, 0x4dd9c906));

    fn inherits(iid: &Guid) -> bool {
        iid == &Self::IID || FUnknown::inherits(iid)
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct IInfoVtbl {
    pub(crate) base: FUnknownVtbl,
    pub(crate) getVariationsInfo: unsafe extern "system" fn(
        this: *mut IInfo,
        busIndex: int32,
        channel: int16,
        info: *mut ClassificationVariations,
    ) -> tresult,
}

pub(crate) trait IInfoTrait {
    /// On the UI thread: writes into `info` what the plugin has for the notes of `channel` on the event input bus
    /// `busIndex`.
    unsafe fn getVariationsInfo(
        &self,
        busIndex: int32,
        channel: int16,
        info: *mut ClassificationVariations,
    ) -> tresult;
}

impl<P> IInfoTrait for P
where
    P: SmartPtr,
    P::Target: Inherits<IInfo>,
{
    unsafe fn getVariationsInfo(
        &self,
        busIndex: int32,
        channel: int16,
        info: *mut ClassificationVariations,
    ) -> tresult {
        let this = self.ptr().cast::<IInfo>();
        // SAFETY: the pointer's object is alive while it is held, and has the interface; the caller passes the
        // arguments it takes.
        unsafe { ((*(*this).vtbl).getVariationsInfo)(this, busIndex, channel, info) }
    }
}

impl IInfo {
    const fn make_vtbl<C, W, const OFFSET: isize>() -> IInfoVtbl
    where
        C: IInfoTrait + Class,
        W: Wrapper<C>,
    {
        unsafe extern "system" fn getVariationsInfo<C, W, const OFFSET: isize>(
            this: *mut IInfo,
            busIndex: int32,
            channel: int16,
            info: *mut ClassificationVariations,
        ) -> tresult
        where
            C: IInfoTrait + Class,
            W: Wrapper<C>,
        {
            // SAFETY: the host passes the interface of a live object of `C`, `OFFSET` bytes into its header, and the
            // arguments the interface takes.
            unsafe {
                let header = this.cast::<u8>().offset(-OFFSET).cast::<Header<C>>();
                (*W::data_from_header(header)).getVariationsInfo(busIndex, channel, info)
            }
        }

        IInfoVtbl {
            base: FUnknown::make_vtbl::<C, W, OFFSET>(),
            getVariationsInfo: getVariationsInfo::<C, W, OFFSET>,
        }
    }
}

// SAFETY: the object points to the interface's vtable for `C`, at `OFFSET` in its header.
unsafe impl<C, W, const OFFSET: isize> Construct<C, W, OFFSET> for IInfo
where
    C: IInfoTrait + Class,
    W: Wrapper<C>,
{
    const OBJ: Self = Self {
        vtbl: &Self::make_vtbl::<C, W, OFFSET>(),
    };
}
