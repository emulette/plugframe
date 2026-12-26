//! CLAP's draft extension `clap.transport-control`, version 2, through which a plugin asks its host to play and stop,
//! declared here by hand as `clap-sys` has version 1.

use std::ffi::CStr;

use clack_plugin::extensions::prelude::*;
use clap_sys::fixedpoint::clap_beattime;
use clap_sys::host::clap_host;
use plugframe::TransportRequest;

/// One of the extension's requests that say nothing more; each is asked on the main thread, and the host may leave it.
type Request = Option<unsafe extern "C" fn(host: *const clap_host)>;

/// The extension's table.
#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct TransportControlTable {
    _request_start: Request,
    _request_stop: Request,
    /// Plays on from where the transport is.
    request_continue: Request,
    /// Stops where the transport is.
    request_pause: Request,
    _request_toggle_play: Request,
    _request_jump: Option<unsafe extern "C" fn(host: *const clap_host, position: clap_beattime)>,
    _request_loop_region: Option<
        unsafe extern "C" fn(host: *const clap_host, start: clap_beattime, duration: clap_beattime),
    >,
    _request_toggle_loop: Request,
    _request_enable_loop: Option<unsafe extern "C" fn(host: *const clap_host, enabled: bool)>,
    _request_record: Option<unsafe extern "C" fn(host: *const clap_host, recording: bool)>,
    _request_toggle_record: Request,
    _request_tempo: Option<unsafe extern "C" fn(host: *const clap_host, tempo: f64)>,
    _request_time_signature:
        Option<unsafe extern "C" fn(host: *const clap_host, numerator: u16, denominator: u16)>,
}

/// The extension, as clack finds it in a host.
#[derive(Clone, Copy)]
pub(crate) struct HostTransportControl(RawExtension<HostExtensionSide, TransportControlTable>);

// SAFETY: the extension's table is `TransportControlTable`, as CLAP's header declares it.
unsafe impl Extension for HostTransportControl {
    const IDENTIFIERS: &[&CStr] = &[c"clap.transport-control/2"];
    type ExtensionSide = HostExtensionSide;

    unsafe fn from_raw(raw: RawExtension<Self::ExtensionSide>) -> Self {
        // SAFETY: the caller passes the extension of the identifier above.
        Self(unsafe { raw.cast() })
    }
}

impl HostTransportControl {
    /// Asks `host`, on its main thread, to carry `request` out; whether it could be asked, as the host answers nothing.
    pub(crate) fn request(&self, host: &HostSharedHandle<'_>, request: TransportRequest) -> bool {
        let table = host.use_extension(&self.0);
        let function = match request {
            TransportRequest::Start => table.request_continue,
            TransportRequest::Stop => table.request_pause,
            _ => None,
        };
        let Some(function) = function else {
            return false;
        };
        // SAFETY: the host's own function, with the host, on the main thread, where the editor calls.
        unsafe { function(host.as_raw()) };
        true
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::RefCell;
    use std::ffi::{c_char, c_void};
    use std::ptr::{self, NonNull};

    use super::*;
    use crate::testing::BARE_HOST;

    thread_local! {
        /// The requests the test's host got.
        pub(crate) static ASKED: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    }

    unsafe extern "C" fn other(_host: *const clap_host) {
        ASKED.with_borrow_mut(|asked| asked.push("another"));
    }

    unsafe extern "C" fn play_on(_host: *const clap_host) {
        ASKED.with_borrow_mut(|asked| asked.push("continue"));
    }

    unsafe extern "C" fn pause(_host: *const clap_host) {
        ASKED.with_borrow_mut(|asked| asked.push("pause"));
    }

    pub(crate) const TRANSPORT: &TransportControlTable = &TABLE;
    const TABLE: TransportControlTable = TransportControlTable {
        _request_start: Some(other),
        _request_stop: Some(other),
        request_continue: Some(play_on),
        request_pause: Some(pause),
        _request_toggle_play: Some(other),
        _request_jump: None,
        _request_loop_region: None,
        _request_toggle_loop: Some(other),
        _request_enable_loop: None,
        _request_record: None,
        _request_toggle_record: Some(other),
        _request_tempo: None,
        _request_time_signature: None,
    };

    /// Gives the table `host_data` leads to, and no other extension.
    ///
    /// # Safety
    ///
    /// `host` is live, its data a `TransportControlTable`, and `id` a nul-terminated string.
    unsafe extern "C" fn extension(host: *const clap_host, id: *const c_char) -> *const c_void {
        // SAFETY: the caller's.
        unsafe {
            if CStr::from_ptr(id) == c"clap.transport-control/2" {
                (*host).host_data
            } else {
                ptr::null()
            }
        }
    }

    /// Whether a host with `table`, or without the extension, was asked to start and to stop, and what it got.
    fn asked(table: Option<TransportControlTable>) -> ([bool; 2], Vec<&'static str>) {
        let host = clap_host {
            host_data: table.as_ref().map_or(ptr::null_mut(), |table| {
                ptr::from_ref(table).cast_mut().cast()
            }),
            get_extension: Some(extension),
            ..BARE_HOST
        };
        // SAFETY: the host outlives the handle.
        let host = unsafe { HostSharedHandle::from_raw(NonNull::from(&host)) };
        let control = host.get_extension::<HostTransportControl>();
        let taken = [TransportRequest::Start, TransportRequest::Stop]
            .map(|request| control.is_some_and(|control| control.request(&host, request)));
        (taken, ASKED.take())
    }

    #[test]
    fn a_host_is_asked_to_play_on_and_to_stop_where_it_is_if_it_can_be() {
        assert_eq!(
            asked(Some(TABLE)),
            ([true, true], vec!["continue", "pause"])
        );
        let without_pause = TransportControlTable {
            request_pause: None,
            ..TABLE
        };
        assert_eq!(
            asked(Some(without_pause)),
            ([true, false], vec!["continue"])
        );
        assert_eq!(asked(None), ([false, false], vec![]));
    }
}
