//! The plugin as clack holds it: its descriptor, the extensions it gives the host, and its parts. The shared part is
//! the instance, with the render mode the host set, which the audio thread reads, and the editor's edits on their way
//! to the host; the main thread's part has the host's handle and the editor.
//!
//! The render mode arrives from the host on the main thread, before activation or while active; processing set up
//! offline renders offline, and from then on each block is taken as offline or not as the mode is when it arrives.

use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use clack_extensions::audio_ports::PluginAudioPorts;
use clack_extensions::audio_ports_activation::PluginAudioPortsActivation;
use clack_extensions::configurable_audio_ports::PluginConfigurableAudioPorts;
use clack_extensions::gui::PluginGui;
use clack_extensions::latency::{HostLatency, PluginLatency, PluginLatencyImpl};
use clack_extensions::params::{HostParams, PluginParams};
use clack_extensions::preset_discovery::PluginPresetLoad;
use clack_extensions::render::{PluginRender, PluginRenderImpl, RenderMode};
use clack_extensions::state::PluginState;
use clack_extensions::state_context::PluginStateContext;
use clack_extensions::surround::PluginSurround;
use clack_extensions::tail::PluginTail;
use clack_plugin::entry::DefaultPluginFactory;
use clack_plugin::extensions::PluginExtensions;
use clack_plugin::host::{HostMainThreadHandle, HostSharedHandle};
use clack_plugin::plugin::features;
use clack_plugin::plugin::{Plugin, PluginDescriptor, PluginError, PluginMainThread, PluginShared};
use plugframe::wrapper::Instance;
use plugframe::{Layout, ProcessMode, logging};

use crate::ClapPlugin;
use crate::edits::Edits;
use crate::gui::Gui;
use crate::ports;
use crate::processor::AudioProcessor;

/// A plugframe plugin as a CLAP plugin.
pub struct Clap<P>(PhantomData<fn() -> P>);

impl<P: ClapPlugin> Plugin for Clap<P> {
    type AudioProcessor<'a> = AudioProcessor<'a, P>;
    type Shared<'a> = Shared<'a, P>;
    type MainThread<'a> = MainThread<'a, P>;

    fn declare_extensions(builder: &mut PluginExtensions<Self>, _shared: Option<&Shared<'_, P>>) {
        builder
            .register::<PluginAudioPorts>()
            .register::<PluginConfigurableAudioPorts>()
            .register::<PluginParams>()
            .register::<PluginState>()
            .register::<PluginStateContext>()
            .register::<PluginRender>()
            .register::<PluginLatency>()
            .register::<PluginTail>()
            .register::<PluginGui>()
            .register::<PluginPresetLoad>()
            .register::<PluginSurround>();
        if P::SIDECHAIN {
            builder.register::<PluginAudioPortsActivation>();
        }
    }
}

impl<P: ClapPlugin> DefaultPluginFactory for Clap<P> {
    fn get_descriptor() -> PluginDescriptor {
        PluginDescriptor::new(P::ID, P::NAME)
            .with_vendor(P::VENDOR)
            .with_version(P::VERSION)
            .with_description(P::DESCRIPTION)
            .with_features(
                [
                    Some(features::AUDIO_EFFECT),
                    P::LAYOUTS.contains(&Layout::Mono).then_some(features::MONO),
                    P::LAYOUTS
                        .contains(&Layout::Stereo)
                        .then_some(features::STEREO),
                    P::LAYOUTS
                        .iter()
                        .any(|&layout| ports::is_surround(layout))
                        .then_some(features::SURROUND),
                ]
                .into_iter()
                .flatten()
                .chain(P::FEATURES.iter().copied()),
            )
    }

    fn new_shared(host: HostSharedHandle<'_>) -> Result<Shared<'_, P>, PluginError> {
        logging::init::<P>("CLAP");
        let instance = Instance::<P>::new();
        Ok(Shared {
            instance,
            host,
            offline: AtomicBool::new(false),
            active: AtomicBool::new(false),
            key: KeyPort::default(),
            edits: Arc::new(Edits::new()),
        })
    }

    fn new_main_thread<'a>(
        host: HostMainThreadHandle<'a>,
        shared: &'a Shared<'a, P>,
    ) -> Result<MainThread<'a, P>, PluginError> {
        let latency = host.get_extension::<HostLatency>();
        let params = host.get_extension::<HostParams>();
        Ok(MainThread {
            shared,
            host,
            latency,
            params,
            gui: Gui::default(),
        })
    }
}

pub struct Shared<'a, P: ClapPlugin> {
    pub(crate) instance: Instance<P>,
    pub(crate) host: HostSharedHandle<'a>,
    /// The host renders offline.
    pub(crate) offline: AtomicBool,
    /// The host has the plugin active, from its activation to its deactivation.
    pub(crate) active: AtomicBool,
    /// The key's port, for a plugin with a key input.
    pub(crate) key: KeyPort,
    /// The editor's edits on their way to the host.
    pub(crate) edits: Arc<Edits>,
}

impl<'a, P: ClapPlugin> PluginShared<'a> for Shared<'a, P> {}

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

pub struct MainThread<'a, P: ClapPlugin> {
    pub(crate) shared: &'a Shared<'a, P>,
    pub(crate) host: HostMainThreadHandle<'a>,
    /// The host's latency extension, which is told when activation changes the latency.
    pub(crate) latency: Option<HostLatency>,
    /// The host's params extension, which is told when a state changes the values.
    pub(crate) params: Option<HostParams>,
    /// The editor while the host shows it; it closes when dropped, at the latest with this part.
    pub(crate) gui: Gui,
}

impl<'a, P: ClapPlugin> PluginMainThread<'a, Shared<'a, P>> for MainThread<'a, P> {}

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
