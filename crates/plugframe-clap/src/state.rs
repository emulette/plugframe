//! The state the host keeps: plugframe's, the parameters and the plugin's own. A host that says what it keeps a state
//! for, through the state-context extension, has a preset and a duplicate saved as one; any other state is the
//! project's, unless REAPER, which does not have the extension, says otherwise as it restores one (`reaper`). A state
//! loaded asks the host to read the parameters' values again, even one whose plugin's own part was not taken back. The
//! next activation takes the latency they give: a state loaded while the plugin is active that gives another latency
//! asks the host to restart it.

use std::io::{Read, Write};

use clack_extensions::state::PluginStateImpl;
use clack_extensions::state_context::{PluginStateContextImpl, StateContextType};
use clack_plugin::plugin::PluginError;
use clack_plugin::stream::{InputStream, OutputStream};
use plugframe::StateKind;
use plugframe::wrapper::Restored;

use crate::ClapPlugin;
use crate::errors::StateTooLong;
use crate::plugin::MainThread;
use crate::reaper;

/// The most bytes a state read takes: a plugin's own part holds 4 GiB less a byte at most, and as much again leaves room
/// for any parameter list's values. A stream longer than that holds no state plugframe saved, and would only take memory.
const STATE_BYTES_MAX: u64 = 2 * u32::MAX as u64;

/// The bytes of `input` to its end; an error for more than `most`.
fn read_at_most(input: impl Read, most: u64) -> Result<Vec<u8>, PluginError> {
    let mut bytes = Vec::new();
    input.take(most.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > most {
        return Err(StateTooLong.into());
    }
    Ok(bytes)
}

fn kind(context: StateContextType) -> StateKind {
    match context {
        StateContextType::ForPreset => StateKind::Preset,
        StateContextType::ForDuplicate => StateKind::Duplicate,
        _ => StateKind::Project,
    }
}

impl<P: ClapPlugin> MainThread<'_, P> {
    fn save_as(&self, output: &mut OutputStream, kind: StateKind) -> Result<(), PluginError> {
        output.write_all(&self.shared.instance.save(kind))?;
        Ok(())
    }

    fn load_as(&self, input: &mut InputStream, kind: StateKind) -> Result<(), PluginError> {
        let bytes = read_at_most(input, STATE_BYTES_MAX)?;
        // The host reads the values the state set again, though the plugin did not take back its own part of it.
        let plugin = match self.shared.instance.take_back(&bytes, kind) {
            Restored::Nothing(error) => return Err(PluginError::Error(error)),
            Restored::Parameters(plugin) => plugin,
        };
        self.values_changed();
        plugin.map_err(|error| PluginError::Error(error))
    }
}

impl<P: ClapPlugin> PluginStateImpl for MainThread<'_, P> {
    fn save(&self, output: &mut OutputStream) -> Result<(), PluginError> {
        self.save_as(output, StateKind::Project)
    }

    fn load(&self, input: &mut InputStream) -> Result<(), PluginError> {
        self.load_as(input, reaper::restored_kind(&self.host))
    }
}

impl<P: ClapPlugin> PluginStateContextImpl for MainThread<'_, P> {
    fn save(
        &self,
        output: &mut OutputStream,
        context_type: StateContextType,
    ) -> Result<(), PluginError> {
        self.save_as(output, kind(context_type))
    }

    fn load(
        &self,
        input: &mut InputStream,
        context_type: StateContextType,
    ) -> Result<(), PluginError> {
        self.load_as(input, kind(context_type))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::ffi::{CStr, c_char, c_void};
    use std::ptr::NonNull;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::{Arc, Mutex};

    use clack_extensions::params::ParamRescanFlags;
    use clack_plugin::host::{HostMainThreadHandle, HostSharedHandle};
    use clack_plugin::stream::{InputStream, OutputStream};
    use clap_sys::ext::params::{CLAP_EXT_PARAMS, clap_host_params, clap_param_rescan_flags};
    use clap_sys::host::clap_host;
    use clap_sys::stream::{clap_istream, clap_ostream};
    use plugframe::{Parameter, Parameters, Plugin, Range, Setup, wrapper};

    use super::*;
    use crate::gui::Gui;
    use crate::plugin::Shared;
    use crate::testing::{BARE_HOST, Passing};

    /// The flags of the rescans the host was asked for.
    static RESCANS: AtomicU32 = AtomicU32::new(0);

    const GAIN: [Parameter; 1] = [Parameter::new(
        "gain",
        "Gain",
        Range::Linear {
            min: -24.0,
            max: 12.0,
        },
        0.0,
    )];

    /// A gain that takes back no state of its own.
    struct Refusing;

    impl Plugin for Refusing {
        const NAME: &'static str = "Refusing";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &GAIN;
        type Processor = Passing;

        fn new() -> Self {
            Refusing
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, plugframe::PluginError> {
            Ok(Passing)
        }

        fn restore(&self, _bytes: &[u8], _kind: StateKind) -> Result<(), plugframe::PluginError> {
            Err("the test plugin takes back no state of its own".into())
        }
    }

    impl ClapPlugin for Refusing {
        const ID: &'static str = "dev.plugframe.test.refusing";
        const DESCRIPTION: &'static str = "";
        const FEATURES: &'static [&'static CStr] = &[];
    }

    /// Notes the kind of the last state it took back.
    pub(crate) struct Kinds(Mutex<Option<StateKind>>);

    impl Kinds {
        pub(crate) fn restored(&self) -> Option<StateKind> {
            *self.0.lock().expect("the test panics")
        }
    }

    impl Plugin for Kinds {
        const NAME: &'static str = "Kinds";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &GAIN;
        type Processor = Passing;

        fn new() -> Self {
            Kinds(Mutex::default())
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, plugframe::PluginError> {
            Ok(Passing)
        }

        fn restore(&self, _bytes: &[u8], kind: StateKind) -> Result<(), plugframe::PluginError> {
            *self.0.lock().expect("the test panics") = Some(kind);
            Ok(())
        }
    }

    impl ClapPlugin for Kinds {
        const ID: &'static str = "dev.plugframe.test.kinds";
        const DESCRIPTION: &'static str = "";
        const FEATURES: &'static [&'static CStr] = &[];
    }

    extern "C" fn rescan(_host: *const clap_host, flags: clap_param_rescan_flags) {
        RESCANS.fetch_or(flags, Ordering::Relaxed);
    }

    static HOST_PARAMS: clap_host_params = clap_host_params {
        rescan: Some(rescan),
        clear: None,
        request_flush: None,
    };

    /// The host's params extension, and no other.
    ///
    /// # Safety
    ///
    /// `id` is a nul-terminated string, as CLAP gives an extension's id.
    unsafe extern "C" fn extension(_host: *const clap_host, id: *const c_char) -> *const c_void {
        // SAFETY: clack passes an extension's nul-terminated id.
        if unsafe { CStr::from_ptr(id) } == CLAP_EXT_PARAMS {
            std::ptr::from_ref(&HOST_PARAMS).cast()
        } else {
            std::ptr::null()
        }
    }

    static HOST: clap_host = clap_host {
        get_extension: Some(extension),
        ..BARE_HOST
    };

    /// Reads from a byte slice the stream's context points to, as a host's stream does.
    ///
    /// # Safety
    ///
    /// `stream`'s context points to a live `&[u8]` of the bytes left, and `buffer` to `size` writable bytes.
    unsafe extern "C" fn read(stream: *const clap_istream, buffer: *mut c_void, size: u64) -> i64 {
        // SAFETY: the test's stream's context is a slice of the bytes left, which it outlives.
        let left = unsafe { &mut *(*stream).ctx.cast::<&[u8]>() };
        let count = left.len().min(size as usize);
        // SAFETY: the caller passes `size` writable bytes, and `count` is no more.
        unsafe { std::ptr::copy_nonoverlapping(left.as_ptr(), buffer.cast(), count) };
        *left = &left[count..];
        count as i64
    }

    /// Appends to the byte vector the stream's context points to, as a host's stream does.
    ///
    /// # Safety
    ///
    /// `stream`'s context points to a live `Vec<u8>` nothing else uses during the call, and `buffer` to `size`
    /// readable bytes.
    unsafe extern "C" fn write(
        stream: *const clap_ostream,
        buffer: *const c_void,
        size: u64,
    ) -> i64 {
        // SAFETY: the test's stream's context is a vector it outlives; the caller passes `size` readable bytes.
        let (bytes, written) = unsafe {
            (
                &mut *(*stream).ctx.cast::<Vec<u8>>(),
                std::slice::from_raw_parts(buffer.cast::<u8>(), size as usize),
            )
        };
        bytes.extend_from_slice(written);
        size as i64
    }

    /// Loads `bytes` as a host loads a state into `main_thread`, with `context` as one with `state-context` does.
    pub(crate) fn load<P: ClapPlugin>(
        main_thread: &MainThread<'_, P>,
        bytes: &[u8],
        context: Option<StateContextType>,
    ) -> Result<(), PluginError> {
        let mut left = bytes;
        let mut stream = clap_istream {
            ctx: std::ptr::from_mut(&mut left).cast(),
            read: Some(read),
        };
        // SAFETY: the stream and its context outlive the load.
        let input = unsafe { InputStream::from_raw_mut(&mut stream) };
        match context {
            Some(context) => PluginStateContextImpl::load(main_thread, input, context),
            None => PluginStateImpl::load(main_thread, input),
        }
    }

    #[test]
    fn a_stream_longer_than_a_state_is_not_read() {
        let bytes = [7u8; 64];
        assert_eq!(
            read_at_most(&bytes[..], 64).ok().as_deref(),
            Some(&bytes[..])
        );
        assert!(read_at_most(&bytes[..], 63).is_err());
    }

    #[test]
    fn a_state_s_context_says_what_it_is_for() {
        for (context, expected) in [
            (StateContextType::ForPreset, StateKind::Preset),
            (StateContextType::ForDuplicate, StateKind::Duplicate),
            (StateContextType::ForProject, StateKind::Project),
        ] {
            assert_eq!(kind(context), expected);
        }
    }

    #[test]
    fn a_state_the_plugin_refuses_fails_and_the_host_reads_the_values_it_set_again() {
        let raw = NonNull::from(&HOST);
        let shared = Shared {
            instance: wrapper::Instance::<Refusing>::new(),
            // SAFETY: the host is a static, valid for the test.
            host: unsafe { HostSharedHandle::from_raw(raw) },
            offline: AtomicBool::new(false),
            active: AtomicBool::new(false),
            restart_asked: AtomicBool::new(false),
            swap_activation: AtomicBool::new(false),
            // SAFETY: as above.
            waking: crate::notices::Waking::new(unsafe { HostSharedHandle::from_raw(raw) }),
            key: Default::default(),
            aux: Default::default(),
            reduction: Default::default(),
            drawn: Default::default(),
            edits: Arc::new(crate::edits::Edits::new(0)),
        };
        // SAFETY: as above.
        let host = unsafe { HostMainThreadHandle::from_raw(raw) };
        let main_thread = MainThread {
            shared: &shared,
            params: host.get_extension(),
            host,
            latency: None,
            state: None,
            track_info: None,
            voice_info: None,
            curve_display: None,
            gui: Gui::default(),
            lives: std::rc::Rc::default(),
            told: std::cell::RefCell::default(),
            told_aux_names: Default::default(),
            told_latency: Default::default(),
        };
        shared.instance.parameters.set_plain(0usize, 3.0);
        let mut saved = Vec::new();
        let mut stream = clap_ostream {
            ctx: std::ptr::from_mut(&mut saved).cast(),
            write: Some(write),
        };
        // SAFETY: the stream and its context outlive the save.
        let output = unsafe { OutputStream::from_raw_mut(&mut stream) };
        assert!(PluginStateImpl::save(&main_thread, output).is_ok());
        shared.instance.parameters.set_plain(0usize, 0.0);

        assert!(load(&main_thread, &saved, None).is_err());
        assert_eq!(shared.instance.parameters.plain(0usize), 3.0);
        assert_eq!(
            RESCANS.swap(0, Ordering::Relaxed),
            ParamRescanFlags::VALUES.bits()
        );
        // Not a state plugframe saved: nothing changed, and the host is told nothing.
        assert!(load(&main_thread, b"not a state", None).is_err());
        assert_eq!(RESCANS.load(Ordering::Relaxed), 0);
    }
}
