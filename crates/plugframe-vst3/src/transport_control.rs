//! What a VST3 host's component handler takes requests to play and stop through, `ITransportControl`, which the VST3 SDK
//! has from 3.8.1 on and the `vst3` crate has no bindings of, declared as it declares its own.

#![expect(
    non_snake_case,
    reason = "the methods and the fields have the C++ interface's names"
)]

use std::ffi::c_void;

use plugframe::TransportRequest;
use vst3::Steinberg::Vst::IComponentHandler;
use vst3::Steinberg::{FUnknown, FUnknownVtbl, int32, kResultOk, tresult};
use vst3::com_scrape_types::{
    Class, Construct, Guid, Header, Inherits, Interface, SmartPtr, Unknown, Wrapper,
};
use vst3::{ComPtr, uid};

use crate::presonus::guid;

/// The action that starts playing.
pub(crate) const PLAYBACK_START: int32 = 1;
/// The action that stops.
pub(crate) const PLAYBACK_STOP: int32 = 2;

/// Asks the host whose handler `handler` is to carry `request` out, on its UI thread; whether it took it: false for a
/// host without the interface.
pub(crate) fn request(handler: &ComPtr<IComponentHandler>, request: TransportRequest) -> bool {
    let action = match request {
        TransportRequest::Start => PLAYBACK_START,
        TransportRequest::Stop => PLAYBACK_STOP,
        _ => return false,
    };
    handler
        .cast::<ITransportControl>()
        // SAFETY: the host's handler is alive while it is held, and is called on the UI thread; neither action takes a
        // position.
        .is_some_and(|control| unsafe {
            control.requestAction(action, std::ptr::null_mut()) == kResultOk
        })
}

/// The host's transport, which a plugin asks to act.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct ITransportControl {
    vtbl: *const ITransportControlVtbl,
}

// SAFETY: the interface's vtable starts with `FUnknown`'s.
unsafe impl Inherits<FUnknown> for ITransportControl {}

impl Unknown for ITransportControl {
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
unsafe impl Interface for ITransportControl {
    type Vtbl = ITransportControlVtbl;
    const IID: Guid = guid(uid(0xD752_F52D, 0x0043_48A0, 0xB431_B045, 0xF0DC_A49C));

    fn inherits(iid: &Guid) -> bool {
        iid == &Self::IID || FUnknown::inherits(iid)
    }
}

/// Its functions; `position` is the SDK's `TransportPosition`, which the actions plugframe asks for leave null.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct ITransportControlVtbl {
    base: FUnknownVtbl,
    requestAction: unsafe extern "system" fn(
        this: *mut ITransportControl,
        action: int32,
        position: *mut c_void,
    ) -> tresult,
    isActionSupported:
        unsafe extern "system" fn(this: *mut ITransportControl, action: int32) -> tresult,
}

pub(crate) trait ITransportControlTrait {
    /// Asks the host to carry `action` out, at `position` or, where it is null, where the transport is; `kResultOk` where
    /// it takes the request.
    unsafe fn requestAction(&self, action: int32, position: *mut c_void) -> tresult;
    /// Whether the host carries `action` out: `kResultTrue` where it does.
    unsafe fn isActionSupported(&self, action: int32) -> tresult;
}

impl<P> ITransportControlTrait for P
where
    P: SmartPtr,
    P::Target: Inherits<ITransportControl>,
{
    unsafe fn requestAction(&self, action: int32, position: *mut c_void) -> tresult {
        let this = self.ptr().cast::<ITransportControl>();
        // SAFETY: the pointer's object is alive while it is held, and has the interface; the rest is the caller's.
        unsafe { ((*(*this).vtbl).requestAction)(this, action, position) }
    }

    unsafe fn isActionSupported(&self, action: int32) -> tresult {
        let this = self.ptr().cast::<ITransportControl>();
        // SAFETY: as above.
        unsafe { ((*(*this).vtbl).isActionSupported)(this, action) }
    }
}

impl ITransportControl {
    const fn make_vtbl<C, W, const OFFSET: isize>() -> ITransportControlVtbl
    where
        C: ITransportControlTrait + Class,
        W: Wrapper<C>,
    {
        unsafe extern "system" fn requestAction<C, W, const OFFSET: isize>(
            this: *mut ITransportControl,
            action: int32,
            position: *mut c_void,
        ) -> tresult
        where
            C: ITransportControlTrait + Class,
            W: Wrapper<C>,
        {
            // SAFETY: the caller passes the interface of a live object of `C`, `OFFSET` bytes into its header.
            unsafe {
                let header = this.cast::<u8>().offset(-OFFSET).cast::<Header<C>>();
                (*W::data_from_header(header)).requestAction(action, position)
            }
        }

        unsafe extern "system" fn isActionSupported<C, W, const OFFSET: isize>(
            this: *mut ITransportControl,
            action: int32,
        ) -> tresult
        where
            C: ITransportControlTrait + Class,
            W: Wrapper<C>,
        {
            // SAFETY: as above.
            unsafe {
                let header = this.cast::<u8>().offset(-OFFSET).cast::<Header<C>>();
                (*W::data_from_header(header)).isActionSupported(action)
            }
        }

        ITransportControlVtbl {
            base: FUnknown::make_vtbl::<C, W, OFFSET>(),
            requestAction: requestAction::<C, W, OFFSET>,
            isActionSupported: isActionSupported::<C, W, OFFSET>,
        }
    }
}

// SAFETY: the object points to the interface's vtable for `C`, at `OFFSET` in its header.
unsafe impl<C, W, const OFFSET: isize> Construct<C, W, OFFSET> for ITransportControl
where
    C: ITransportControlTrait + Class,
    W: Wrapper<C>,
{
    const OBJ: Self = Self {
        vtbl: &Self::make_vtbl::<C, W, OFFSET>(),
    };
}
