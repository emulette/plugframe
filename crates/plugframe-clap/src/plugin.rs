//! The plugin as clack holds it: its descriptor, the extensions it gives the host, and its parts. The shared part is
//! the instance, with the render mode the host set, which the audio thread reads, and the editor's edits on their way
//! to the host; the main thread's part has the host's handle and the editor.
//!
//! The render mode arrives from the host on the main thread, before activation or while active; processing set up
//! offline renders offline, and from then on each block is taken as offline or not as the mode is when it arrives.

use std::cell::{Cell, RefCell};
use std::ffi::CStr;
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use clack_extensions::ambisonic::PluginAmbisonic;
use clack_extensions::audio_ports::{AudioPortRescanFlags, HostAudioPorts, PluginAudioPorts};
use clack_extensions::audio_ports_activation::PluginAudioPortsActivation;
use clack_extensions::audio_ports_config::{PluginAudioPortsConfig, PluginAudioPortsConfigInfo};
use clack_extensions::configurable_audio_ports::PluginConfigurableAudioPorts;
use clack_extensions::gui::PluginGui;
use clack_extensions::latency::{HostLatency, PluginLatency, PluginLatencyImpl};
use clack_extensions::note_ports::PluginNotePorts;
use clack_extensions::params::{HostParams, ParamRescanFlags, PluginParams};
use clack_extensions::preset_discovery::PluginPresetLoad;
use clack_extensions::remote_controls::PluginRemoteControls;
use clack_extensions::render::{PluginRender, PluginRenderImpl, RenderMode};
use clack_extensions::state::{HostState, PluginState};
use clack_extensions::state_context::PluginStateContext;
use clack_extensions::surround::PluginSurround;
use clack_extensions::tail::PluginTail;
use clack_extensions::track_info::{HostTrackInfo, PluginTrackInfo};
use clack_extensions::voice_info::{HostVoiceInfo, PluginVoiceInfo};
use clack_plugin::entry::DefaultPluginFactory;
use clack_plugin::extensions::PluginExtensions;
use clack_plugin::host::{HostMainThreadHandle, HostSharedHandle};
use clack_plugin::plugin::features;
use clack_plugin::plugin::{Plugin, PluginDescriptor, PluginError, PluginMainThread, PluginShared};
use plugframe::wrapper::{Instance, Kind, MAX_AUX, Shape};
use plugframe::{Host, Layout, Notice, ProcessMode, logging, panics};

use crate::ClapPlugin;
use crate::edits::{Edits, Outside, Queued};
use crate::gain_reduction::{LastReduction, PluginGainAdjustmentMetering};
use crate::gui::Gui;
use crate::mini_curve_display::{Drawn, HostMiniCurveDisplay, PluginMiniCurveDisplay};
use crate::notices::Waking;
use crate::octave_number::PluginOctaveNumber;
use crate::ports::{self, ToldAuxNames};
use crate::processor::AudioProcessor;
use crate::project_location::PluginProjectLocation;
use crate::remote_controls;
use crate::swap_activation::PluginSwapActivation;

/// A plugframe plugin as a CLAP plugin.
pub struct Clap<P>(PhantomData<fn() -> P>);

impl<P: ClapPlugin> Plugin for Clap<P> {
    type AudioProcessor<'a> = AudioProcessor<'a, P>;
    type Shared<'a> = Shared<'a, P>;
    type MainThread<'a> = MainThread<'a, P>;

    fn declare_extensions(builder: &mut PluginExtensions<Self>, _shared: Option<&Shared<'_, P>>) {
        builder
            .register::<PluginAudioPorts>()
            .register::<PluginParams>()
            .register::<PluginState>()
            .register::<PluginStateContext>()
            .register::<PluginRender>()
            .register::<PluginLatency>()
            .register::<PluginTail>()
            .register::<PluginGui>()
            .register::<PluginPresetLoad>()
            .register::<PluginSurround>()
            .register::<PluginAmbisonic>();
        if ports::Ports::of::<P>().configurable() {
            builder
                .register::<PluginConfigurableAudioPorts>()
                .register::<PluginAudioPortsConfig>()
                .register::<PluginAudioPortsConfigInfo>();
        }
        if P::SIDECHAIN || !(P::AUX_INPUTS.is_empty() && P::AUX_OUTPUTS.is_empty()) {
            builder.register::<PluginAudioPortsActivation>();
        }
        if P::MIDI_INPUT || P::MIDI_OUTPUT {
            builder.register::<PluginNotePorts>();
        }
        if P::VOICES > 0 {
            builder.register::<PluginVoiceInfo>();
        }
        builder
            .register::<PluginTrackInfo>()
            .register::<PluginProjectLocation>()
            .register::<PluginOctaveNumber>()
            .register::<PluginSwapActivation>();
        if !P::REMOTE_CONTROLS.is_empty() {
            builder.register::<PluginRemoteControls>();
        }
        if P::GAIN_REDUCTION_METER {
            builder.register::<PluginGainAdjustmentMetering>();
        }
        if !P::CURVES.is_empty() {
            builder.register::<PluginMiniCurveDisplay>();
        }
    }
}

/// The CLAP features `P` lists: its kind's, as its buses and its notes make it, `mono`, `stereo`, `surround` and
/// `ambisonic` as the layouts of its pairs have them, and the plugin's own.
pub(crate) fn feature_list<P: ClapPlugin>() -> Vec<&'static CStr> {
    let layouts: Vec<Layout> = ports::layouts::<P>().collect();
    let kind = match Shape::of::<P>().kind() {
        Kind::Effect | Kind::MidiControlledEffect => features::AUDIO_EFFECT,
        Kind::Instrument => features::INSTRUMENT,
        Kind::MidiEffect => features::NOTE_EFFECT,
    };
    [
        Some(kind),
        layouts.contains(&Layout::Mono).then_some(features::MONO),
        layouts
            .contains(&Layout::Stereo)
            .then_some(features::STEREO),
        layouts
            .iter()
            .any(|&layout| ports::is_surround(layout))
            .then_some(features::SURROUND),
        layouts
            .iter()
            .any(|&layout| ports::is_ambisonic(layout))
            .then_some(features::AMBISONIC),
    ]
    .into_iter()
    .flatten()
    .chain(P::FEATURES.iter().copied())
    .collect()
}

impl<P: ClapPlugin> DefaultPluginFactory for Clap<P> {
    fn get_descriptor() -> PluginDescriptor {
        PluginDescriptor::new(P::ID, P::NAME)
            .with_vendor(P::VENDOR)
            .with_url(P::URL)
            .with_manual_url(P::MANUAL_URL)
            .with_support_url(P::SUPPORT_URL)
            .with_version(P::VERSION)
            .with_description(P::DESCRIPTION)
            .with_features(feature_list::<P>())
    }

    fn new_shared(host: HostSharedHandle<'_>) -> Result<Shared<'_, P>, PluginError> {
        const { remote_controls::check(P::PARAMETERS, P::REMOTE_CONTROLS) };
        logging::init::<P>("CLAP");
        let instance = Instance::<P>::new();
        // SAFETY: `Shared`'s drop closes the waking before the host it names is released. `close` waits without limit
        // for each call that saw the instance live to read the host's `request_callback`; a call it stops waiting for
        // after that reads no host memory and runs only the host's own `request_callback`, on a waking the notifier's
        // wake keeps alive.
        let waking = Waking::new(unsafe { host.with_arbitrary_lifetime() });
        let woken = Arc::clone(&waking);
        instance.wake_on_notice(Box::new(move || woken.wake()));
        let edits = Arc::new(Edits::new(instance.parameters.count()));
        let drawn = Drawn::new(&instance);
        Ok(Shared {
            instance,
            host,
            waking,
            offline: AtomicBool::new(false),
            active: AtomicBool::new(false),
            restart_asked: AtomicBool::new(false),
            swap_activation: AtomicBool::new(false),
            key: KeyPort::default(),
            aux: AuxPorts::default(),
            reduction: LastReduction::default(),
            drawn,
            edits,
        })
    }

    fn new_main_thread<'a>(
        host: HostMainThreadHandle<'a>,
        shared: &'a Shared<'a, P>,
    ) -> Result<MainThread<'a, P>, PluginError> {
        let latency = host.get_extension::<HostLatency>();
        let params = host.get_extension::<HostParams>();
        let state = host.get_extension::<HostState>();
        let track_info = host.get_extension::<HostTrackInfo>();
        let voice_info = host.get_extension::<HostVoiceInfo>();
        let curve_display = if P::CURVES.is_empty() {
            None
        } else {
            host.get_extension::<HostMiniCurveDisplay>()
        };
        if let Some(display) = &curve_display {
            display.set_static(&host);
        }
        let main_thread = MainThread {
            shared,
            host,
            latency,
            params,
            state,
            track_info,
            voice_info,
            curve_display,
            gui: Gui::default(),
            lives: Rc::new(()),
            told: RefCell::default(),
            told_aux_names: ToldAuxNames::default(),
            told_latency: Cell::default(),
        };
        let info = host.info();
        main_thread.tell_host(|told| {
            told.name = info.name().map(|name| name.to_string_lossy().into_owned());
            told.version = info
                .version()
                .map(|version| version.to_string_lossy().into_owned());
        });
        main_thread.tell_track();
        Ok(main_thread)
    }
}

pub struct Shared<'a, P: ClapPlugin> {
    pub(crate) instance: Instance<P>,
    pub(crate) host: HostSharedHandle<'a>,
    /// What asks the host for a call on its main thread as the plugin gives a notice.
    pub(crate) waking: Arc<Waking>,
    /// The host renders offline.
    pub(crate) offline: AtomicBool,
    /// The host has the plugin active, from its activation to its deactivation.
    pub(crate) active: AtomicBool,
    /// The host was asked to restart the plugin since it last activated it; it is asked once until it does.
    pub(crate) restart_asked: AtomicBool,
    /// The next activation is a hot reload shell's, of the instance it swaps in for one the host has active, which
    /// does not tell the host the latency.
    pub(crate) swap_activation: AtomicBool,
    /// The key's port, for a plugin with a key input.
    pub(crate) key: KeyPort,
    /// The auxiliary ports, for a plugin with them.
    pub(crate) aux: AuxPorts,
    /// The gain reduction the host reads, for a plugin with `GAIN_REDUCTION_METER`.
    pub(crate) reduction: LastReduction,
    /// What the host has of the plugin's curves, for a plugin with `CURVES`.
    pub(crate) drawn: Drawn,
    /// The editor's edits on their way to the host.
    pub(crate) edits: Arc<Edits>,
}

impl<'a, P: ClapPlugin> PluginShared<'a> for Shared<'a, P> {}

impl<P: ClapPlugin> Drop for Shared<'_, P> {
    fn drop(&mut self) {
        self.waking.close();
    }
}

impl<P: ClapPlugin> Shared<'_, P> {
    pub(crate) fn mode(&self) -> ProcessMode {
        if self.offline.load(Ordering::Acquire) {
            ProcessMode::Offline
        } else {
            ProcessMode::Realtime
        }
    }
}

/// The key's port: whether the host has it on. Its layout is the instance's.
pub(crate) struct KeyPort {
    pub(crate) active: AtomicBool,
}

impl Default for KeyPort {
    /// On, as every port is until the host turns it off.
    fn default() -> Self {
        Self {
            active: AtomicBool::new(true),
        }
    }
}

/// The auxiliary ports, by their index among the plugin's auxiliary inputs and outputs: whether the host has each on.
/// Their layouts are the plugin's.
pub(crate) struct AuxPorts {
    pub(crate) inputs: [AtomicBool; MAX_AUX],
    pub(crate) outputs: [AtomicBool; MAX_AUX],
}

impl Default for AuxPorts {
    /// On, as every port is until the host turns it off.
    fn default() -> Self {
        Self {
            inputs: std::array::from_fn(|_| AtomicBool::new(true)),
            outputs: std::array::from_fn(|_| AtomicBool::new(true)),
        }
    }
}

pub struct MainThread<'a, P: ClapPlugin> {
    pub(crate) shared: &'a Shared<'a, P>,
    pub(crate) host: HostMainThreadHandle<'a>,
    /// The host's latency extension, which is told when activation changes the latency.
    pub(crate) latency: Option<HostLatency>,
    /// The host's params extension, which is told when a state changes the values.
    pub(crate) params: Option<HostParams>,
    /// The host's state extension, which is told when the plugin's state beside its parameters changes.
    pub(crate) state: Option<HostState>,
    /// The host's track-info extension, which tells the track the plugin is on.
    pub(crate) track_info: Option<HostTrackInfo>,
    /// The host's voice-info extension, which is told when the plugin plays more or fewer voices.
    pub(crate) voice_info: Option<HostVoiceInfo>,
    /// The host's mini-curve-display extension, which is told when the curves change, for a plugin with `CURVES`.
    pub(crate) curve_display: Option<HostMiniCurveDisplay>,
    /// The editor while the host shows it; it closes when dropped, at the latest with this part.
    pub(crate) gui: Gui,
    /// What a context the plugin got outside its editor holds weakly, to reach the host no more once this part is gone.
    pub(crate) lives: Rc<()>,
    /// What the host told of itself, which the plugin is told whole each time the host adds to it.
    pub(crate) told: RefCell<Host>,
    /// The auxiliary ports' names the host has.
    pub(crate) told_aux_names: ToldAuxNames,
    /// The latency of the last activation that succeeded, which the host has; none before the first. One that fails
    /// leaves it, where the instance notes the latency as processing is set up.
    pub(crate) told_latency: Cell<u32>,
}

impl<P: ClapPlugin> Drop for MainThread<'_, P> {
    /// Before the editor and the rest of this part go, which may give notices as they do.
    fn drop(&mut self) {
        self.shared.waking.end();
    }
}

impl<P: ClapPlugin> MainThread<'_, P> {
    /// Notes what the host tells of itself, as `note` writes it, and tells the plugin all the host told.
    pub(crate) fn tell_host(&self, note: impl FnOnce(&mut Host)) {
        // A copy, as the plugin may have the host call back while it is told.
        let told = {
            let mut told = self.told.borrow_mut();
            note(&mut told);
            told.clone()
        };
        panics::caught((), || self.shared.instance.plugin.set_host(&told));
    }
}

impl<'a, P: ClapPlugin> PluginMainThread<'a, Shared<'a, P>> for MainThread<'a, P> {
    /// The host's call on its main thread, which a notice of the plugin's, an edit through its `ParameterEdits` or a
    /// change of a parameter that changes the latency asked for: the plugin's edits are queued for the host, as the
    /// editor's are, an active plugin whose latency changed asks to be restarted, the host marks a changed state as
    /// not saved, rescans the parameters' info for new names, their values' text for new texts and the ports for names
    /// it does not have, and reads the voices again. A host that shows the plugin's curves is told as they change, with
    /// the parameters or the state. Last, the plugin's `on_main_thread` where it asked for that. On Linux the open
    /// editor asks for it too, and takes what came to its windows.
    fn on_main_thread(&self) {
        self.gui.take_events();
        let notices = self.shared.instance.take_notices();
        if self.shared.edits.room_to_tell() {
            self.shared.instance.take_edits(&Queued {
                parameters: &self.shared.instance.parameters,
                edits: &self.shared.edits,
                params: self.params,
                host: self.host.shared(),
            });
        }
        self.restart_if_latency_changed();
        self.tell_curves(notices.contains(Notice::State));
        if notices.contains(Notice::State)
            && let Some(state) = &self.state
        {
            state.mark_dirty(&self.host);
        }
        if notices.contains(Notice::ParameterNames)
            && let Some(params) = &self.params
        {
            params.rescan(&self.host, ParamRescanFlags::INFO);
        }
        if notices.contains(Notice::ParameterTexts)
            && let Some(params) = &self.params
        {
            params.rescan(&self.host, ParamRescanFlags::TEXT);
        }
        if notices.contains(Notice::Voices)
            && let Some(voices) = &self.voice_info
        {
            voices.changed(&self.host);
        }
        if notices.contains(Notice::AuxNames)
            && let Some(ports) = self.host.get_extension::<HostAudioPorts>()
            && ports.is_rescan_flag_supported(&self.host, AudioPortRescanFlags::NAMES)
            // REAPER restarts the plugin for a rescan, and a processor may tell of the names it starts with: told of
            // names it has, the host would restart the plugin without end.
            && self.take_new_aux_names()
        {
            ports.rescan(&self.host, AudioPortRescanFlags::NAMES);
        }
        let call = self.shared.instance.main_thread_call(|| {
            Rc::new(Outside {
                lives: Rc::downgrade(&self.lives),
                parameters: Arc::clone(&self.shared.instance.parameters),
                edits: Arc::clone(&self.shared.edits),
                params: self.params,
                transport: self.host.get_extension(),
                gui: self.host.get_extension(),
                has_editor: self.has_editor(),
                // SAFETY: the host outlives this main-thread part, which `lives` goes with, and `Outside` reaches it
                // only while `lives` does.
                host: unsafe { self.host.shared().with_arbitrary_lifetime() },
            })
        });
        if let Some(call) = call {
            call();
        }
    }
}

impl<P: ClapPlugin> PluginRenderImpl for MainThread<'_, P> {
    fn has_hard_realtime_requirement(&self) -> bool {
        false
    }

    fn set(&self, mode: RenderMode) -> Result<(), PluginError> {
        self.shared
            .offline
            .store(mode == RenderMode::Offline, Ordering::Release);
        Ok(())
    }
}

impl<P: ClapPlugin> PluginLatencyImpl for MainThread<'_, P> {
    fn get(&self) -> u32 {
        self.shared.instance.latency()
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::{CStr, c_char, c_void};
    use std::ptr::NonNull;
    use std::sync::atomic::AtomicUsize;

    use clack_plugin::events::Pckn;
    use clack_plugin::events::event_types::ParamValueEvent;
    use clack_plugin::events::io::EventBuffer;
    use clack_plugin::host::HostAudioProcessorHandle;
    use clack_plugin::plugin::PluginAudioProcessor;
    use clack_plugin::prelude::ClapId;
    use clack_plugin::process::PluginAudioConfiguration;
    use clap_sys::ext::state::{CLAP_EXT_STATE, clap_host_state};
    use clap_sys::ext::voice_info::{CLAP_EXT_VOICE_INFO, clap_host_voice_info};
    use clap_sys::host::clap_host;
    use plugframe::{Automation, HostNotifier, Parameter, Parameters, Range, Setup};

    use super::*;
    use crate::octave_number::{CLAP_EXT_OCTAVE_NUMBER, clap_plugin_octave_number};
    use crate::processor::AudioProcessor;
    use crate::testing::{BARE_HOST, Passing, with_initialized};

    const LOOKAHEAD: [Parameter; 1] = [Parameter::new(
        "lookahead",
        "Lookahead",
        Range::Choice(&["Off", "Short", "Also short"]),
        0.0,
    )
    .with_automation(Automation::ChangesLatency)];

    /// 64 samples late with either lookahead on; it keeps its notifier.
    struct Lookahead(std::sync::OnceLock<HostNotifier>);

    impl plugframe::Plugin for Lookahead {
        const NAME: &'static str = "Lookahead";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &LOOKAHEAD;
        const VOICES: u32 = 8;
        type Processor = Passing;

        fn new() -> Self {
            Lookahead(std::sync::OnceLock::new())
        }

        fn set_host_notifier(&self, notifier: HostNotifier) {
            let _ = self.0.set(notifier);
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, plugframe::PluginError> {
            Ok(Passing)
        }

        fn latency(&self, _setup: &Setup, parameters: &Parameters) -> u32 {
            if parameters.plain(0usize) >= 1.0 {
                64
            } else {
                0
            }
        }
    }

    impl ClapPlugin for Lookahead {
        const ID: &'static str = "dev.plugframe.test.lookahead";
        const DESCRIPTION: &'static str = "";
        const FEATURES: &'static [&'static CStr] = &[];
    }

    static RESTARTS: AtomicUsize = AtomicUsize::new(0);
    static DIRTIES: AtomicUsize = AtomicUsize::new(0);
    static VOICES_CHANGED: AtomicUsize = AtomicUsize::new(0);
    static CALLBACKS: AtomicUsize = AtomicUsize::new(0);

    extern "C" fn request_callback(_host: *const clap_host) {
        CALLBACKS.fetch_add(1, Ordering::Relaxed);
    }

    extern "C" fn request_restart(_host: *const clap_host) {
        RESTARTS.fetch_add(1, Ordering::Relaxed);
    }

    extern "C" fn mark_dirty(_host: *const clap_host) {
        DIRTIES.fetch_add(1, Ordering::Relaxed);
    }

    extern "C" fn voices_changed(_host: *const clap_host) {
        VOICES_CHANGED.fetch_add(1, Ordering::Relaxed);
    }

    static HOST_VOICES: clap_host_voice_info = clap_host_voice_info {
        changed: Some(voices_changed),
    };

    static HOST_STATE: clap_host_state = clap_host_state {
        mark_dirty: Some(mark_dirty),
    };

    /// The host's state and voice-info extensions, and no other.
    ///
    /// # Safety
    ///
    /// `id` is a nul-terminated string, as CLAP gives an extension's id.
    unsafe extern "C" fn extension(_host: *const clap_host, id: *const c_char) -> *const c_void {
        // SAFETY: clack passes an extension's nul-terminated id.
        let id = unsafe { CStr::from_ptr(id) };
        if id == CLAP_EXT_STATE {
            std::ptr::from_ref(&HOST_STATE).cast()
        } else if id == CLAP_EXT_VOICE_INFO {
            std::ptr::from_ref(&HOST_VOICES).cast()
        } else {
            std::ptr::null()
        }
    }

    static HOST: clap_host = clap_host {
        get_extension: Some(extension),
        request_restart: Some(request_restart),
        request_callback: Some(request_callback),
        ..BARE_HOST
    };

    #[test]
    fn the_main_thread_s_call_restarts_an_active_plugin_whose_latency_changed_and_tells_the_notices()
     {
        let raw = NonNull::from(&HOST);
        // SAFETY: the host is a static, valid for the test.
        let shared = Clap::<Lookahead>::new_shared(unsafe { HostSharedHandle::from_raw(raw) })
            .expect("the test panics");
        // SAFETY: as above.
        let main_thread = Clap::<Lookahead>::new_main_thread(
            unsafe { HostMainThreadHandle::from_raw(raw) },
            &shared,
        )
        .expect("the test panics");
        let lookahead = |plain| shared.instance.parameters.set_plain(0usize, plain);
        shared.instance.set_up(plugframe::wrapper::Processing {
            sample_rate: 48_000.0,
            max_frames: 64,
            mode: ProcessMode::Realtime,
        });
        lookahead(1.0);
        main_thread.on_main_thread();
        assert_eq!(RESTARTS.load(Ordering::Relaxed), 0, "not active");
        shared.active.store(true, Ordering::Release);
        let _ = shared.instance.update_latency();
        lookahead(2.0);
        main_thread.on_main_thread();
        assert_eq!(RESTARTS.load(Ordering::Relaxed), 0, "the latency stays");
        lookahead(0.0);
        main_thread.on_main_thread();
        assert_eq!(RESTARTS.load(Ordering::Relaxed), 1);
        main_thread.on_main_thread();
        assert_eq!(
            RESTARTS.load(Ordering::Relaxed),
            1,
            "asked once until the host restarts"
        );

        assert_eq!(DIRTIES.load(Ordering::Relaxed), 0);
        let notifier = shared.instance.plugin.0.get().expect("the test panics");
        notifier.notify(Notice::State);
        notifier.notify(Notice::State);
        assert_eq!(
            CALLBACKS.load(Ordering::Relaxed),
            1,
            "asked once while pending"
        );
        main_thread.on_main_thread();
        assert_eq!(DIRTIES.load(Ordering::Relaxed), 1);
        main_thread.on_main_thread();
        assert_eq!(DIRTIES.load(Ordering::Relaxed), 1, "told once");
        assert_eq!(VOICES_CHANGED.load(Ordering::Relaxed), 0);
        notifier.notify(Notice::Voices);
        main_thread.on_main_thread();
        assert_eq!(VOICES_CHANGED.load(Ordering::Relaxed), 1);

        // SAFETY: as above.
        let mut processor = AudioProcessor::activate(
            unsafe { HostAudioProcessorHandle::from_raw(raw) },
            &main_thread,
            &shared,
            PluginAudioConfiguration {
                sample_rate: 48_000.0,
                min_frames_count: 1,
                max_frames_count: 64,
            },
        )
        .expect("the test panics");
        let id = ClapId::new(LOOKAHEAD[0].numeric_id());
        let mut events = EventBuffer::new();
        events.push(&ParamValueEvent::new(0, id, Pckn::match_all(), 1.0));
        let callbacks = CALLBACKS.load(Ordering::Relaxed);
        processor.take_changes(&events.as_input());
        assert_eq!(
            CALLBACKS.load(Ordering::Relaxed),
            callbacks + 1,
            "the audio thread asks for the main thread"
        );
        assert_eq!(
            RESTARTS.load(Ordering::Relaxed),
            1,
            "not from the audio thread"
        );
        main_thread.on_main_thread();
        assert_eq!(RESTARTS.load(Ordering::Relaxed), 2);
        processor.deactivate(&main_thread);
    }

    #[test]
    fn each_kind_lists_its_feature_and_its_layouts() {
        use crate::testing::{Arpeggiator, Effect, Field, Synth, Vocoder, Widening};
        use features::{AMBISONIC, AUDIO_EFFECT, INSTRUMENT, MONO, NOTE_EFFECT, STEREO, SURROUND};
        assert_eq!(feature_list::<Effect>(), [AUDIO_EFFECT, MONO, STEREO]);
        assert_eq!(feature_list::<Lookahead>(), [AUDIO_EFFECT, MONO, STEREO]);
        assert_eq!(feature_list::<Vocoder>(), [AUDIO_EFFECT, MONO, STEREO]);
        assert_eq!(feature_list::<Widening>(), [AUDIO_EFFECT, MONO, STEREO]);
        assert_eq!(feature_list::<Synth>(), [INSTRUMENT, STEREO, SURROUND]);
        assert_eq!(feature_list::<Arpeggiator>(), [NOTE_EFFECT]);
        assert_eq!(feature_list::<Field>(), [AUDIO_EFFECT, STEREO, AMBISONIC]);
    }

    thread_local! {
        /// The hosts each `Hosted` of the test's thread was told, in order.
        static HOSTS: RefCell<Vec<Host>> = const { RefCell::new(Vec::new()) };
    }

    struct Hosted;

    impl plugframe::Plugin for Hosted {
        const NAME: &'static str = "Hosted";
        const VENDOR: &'static str = "plugframe";
        const URL: &'static str = "https://example.com/hosted";
        const SUPPORT_URL: &'static str = "https://example.com/support";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &LOOKAHEAD;
        type Processor = Passing;

        fn new() -> Self {
            Hosted
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, plugframe::PluginError> {
            Ok(Passing)
        }

        fn set_host(&self, host: &Host) {
            HOSTS.with_borrow_mut(|hosts| hosts.push(host.clone()));
        }
    }

    impl ClapPlugin for Hosted {
        const ID: &'static str = "dev.plugframe.test.hosted";
        const DESCRIPTION: &'static str = "";
        const FEATURES: &'static [&'static CStr] = &[];
    }

    #[test]
    fn the_descriptor_gives_the_links_the_plugin_has_and_leaves_out_the_others() {
        let descriptor = Clap::<Hosted>::get_descriptor();
        assert_eq!(descriptor.url(), Some(c"https://example.com/hosted"));
        assert_eq!(
            descriptor.support_url(),
            Some(c"https://example.com/support")
        );
        assert_eq!(descriptor.manual_url(), None);
    }

    #[test]
    fn the_plugin_is_told_the_host_as_it_is_made_and_again_with_middle_c_s_octave() {
        static NAMED: clap_host = clap_host {
            name: c"Bitwig Studio".as_ptr(),
            version: c"6.1.10".as_ptr(),
            ..BARE_HOST
        };
        HOSTS.take();
        with_initialized::<Hosted, _>(&NAMED, |plugin| {
            // SAFETY: clack's function of the plugin it made, on the test's thread, its main thread; the id is
            // nul-terminated, and the table the extension's.
            let set = unsafe {
                (*plugin).get_extension.expect("the test panics")(
                    plugin,
                    CLAP_EXT_OCTAVE_NUMBER.as_ptr(),
                )
                .cast::<clap_plugin_octave_number>()
                .as_ref()
            }
            .and_then(|table| table.set_note60_octave)
            .expect("every plugin offers the extension");
            // SAFETY: as above.
            unsafe { set(plugin, 4) };
        });
        let hosts: Vec<_> = HOSTS
            .take()
            .into_iter()
            .map(|host| (host.name, host.version, host.middle_c_octave))
            .collect();
        let told = |octave| {
            let (name, version) = ("Bitwig Studio".to_owned(), "6.1.10".to_owned());
            (Some(name), Some(version), octave)
        };
        assert_eq!(hosts, [told(None), told(Some(4))]);
    }
}
