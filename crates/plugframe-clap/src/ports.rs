//! The audio ports: one main input and one main output, processed in place if the host likes, both mono or both
//! stereo, and for a plugin with a key input a second input, Sidechain, mono or stereo. Stereo unless the host
//! configures them otherwise, which it may only while the plugin is inactive. The host may turn the key's port off
//! while the plugin is inactive, as it does when no key is routed: the processor then gets none.

use std::sync::atomic::Ordering;

use clack_extensions::audio_ports::{
    AudioPortFlags, AudioPortInfo, AudioPortInfoWriter, AudioPortType, PluginAudioPortsImpl,
};
use clack_extensions::audio_ports_activation::{
    PluginAudioPortsActivationImpl, PluginAudioPortsActivationSetImpl, SampleSize,
};
use clack_extensions::configurable_audio_ports::{
    AudioPortRequest, PluginConfigurableAudioPortsImpl,
};
use clack_plugin::utils::ClapId;
use plugframe::Layout;

use crate::ClapPlugin;
use crate::plugin::{MainThread, Shared};
use crate::processor::AudioProcessor;

const PORT_ID: ClapId = ClapId::new(0);
const KEY_ID: ClapId = ClapId::new(1);
/// The index of the key's port among the inputs.
pub(crate) const KEY_PORT: u32 = 1;

impl<P: ClapPlugin> PluginAudioPortsImpl for MainThread<'_, P> {
    fn count(&self, is_input: bool) -> u32 {
        if P::SIDECHAIN && is_input { 2 } else { 1 }
    }

    fn get(&self, index: u32, is_input: bool, writer: &mut AudioPortInfoWriter) {
        if P::SIDECHAIN && is_input && index == KEY_PORT {
            let key = self.shared.instance.prepared().bus.key;
            let channels = key.map_or(0, Layout::channels) as u32;
            writer.set(&AudioPortInfo {
                id: KEY_ID,
                name: b"Sidechain",
                channel_count: channels,
                flags: AudioPortFlags::empty(),
                port_type: AudioPortType::from_channel_count(channels),
                in_place_pair: None,
            });
            return;
        }
        if index != 0 {
            return;
        }
        let channels = self.shared.instance.prepared().bus.layout.channels() as u32;
        writer.set(&AudioPortInfo {
            id: PORT_ID,
            name: if is_input { b"Input" } else { b"Output" },
            channel_count: channels,
            flags: AudioPortFlags::IS_MAIN,
            port_type: AudioPortType::from_channel_count(channels),
            in_place_pair: Some(PORT_ID),
        });
    }
}

impl<P: ClapPlugin> PluginConfigurableAudioPortsImpl for MainThread<'_, P> {
    fn can_apply_configuration(&self, list: &[AudioPortRequest<'_>]) -> bool {
        self.taken(list).is_some()
    }

    fn apply_configuration(&self, list: &[AudioPortRequest<'_>]) -> bool {
        let Some(requested) = self.taken(list) else {
            return false;
        };
        let instance = &self.shared.instance;
        requested.main.is_none_or(|main| instance.set_layout(main))
            && requested.key.is_none_or(|key| instance.set_key(key))
    }
}

impl<P: ClapPlugin> PluginAudioPortsActivationImpl for MainThread<'_, P> {
    fn can_activate_while_processing(&self) -> bool {
        false
    }
}

impl<P: ClapPlugin> PluginAudioPortsActivationSetImpl for MainThread<'_, P> {
    fn set_active(&self, is_input: bool, index: u32, active: bool, _size: SampleSize) -> bool {
        set_active(self.shared, is_input, index, active)
    }
}

/// Only while the plugin is inactive, as `can_activate_while_processing` says.
impl<P: ClapPlugin> PluginAudioPortsActivationSetImpl for AudioProcessor<'_, P> {
    fn set_active(&self, _is_input: bool, _index: u32, _active: bool, _size: SampleSize) -> bool {
        false
    }
}

/// Turns the key's port on or off; the main ports are always on.
fn set_active<P: ClapPlugin>(
    shared: &Shared<'_, P>,
    is_input: bool,
    index: u32,
    active: bool,
) -> bool {
    if P::SIDECHAIN && is_input && index == KEY_PORT {
        shared.key.active.store(active, Ordering::Relaxed);
        return true;
    }
    index == 0 && active
}

impl<P: ClapPlugin> MainThread<'_, P> {
    /// The layouts `list` asks for, where the plugin takes them all.
    fn taken(&self, list: &[AudioPortRequest<'_>]) -> Option<Requested> {
        let instance = &self.shared.instance;
        requested(list, P::SIDECHAIN).filter(|requested| {
            requested
                .main
                .is_none_or(|main| instance.takes_layout(main))
                && requested.key.is_none_or(|key| instance.takes_key(key))
        })
    }
}

/// The layouts a configuration asks for: the main ports', the same for both, and the key's.
#[cfg_attr(test, derive(Debug, PartialEq))]
struct Requested {
    main: Option<Layout>,
    key: Option<Layout>,
}

/// The layout of a port of `count` channels, mono or stereo.
fn layout(count: u32) -> Option<Layout> {
    match count {
        1 => Some(Layout::Mono),
        2 => Some(Layout::Stereo),
        _ => None,
    }
}

/// The layouts the requests ask for, mono or stereo: the same for every request for a main port, and the key's port's
/// own where the plugin has one, `sidechain`; `None` for anything else, or no request.
fn requested(list: &[AudioPortRequest<'_>], sidechain: bool) -> Option<Requested> {
    let mut requested = Requested {
        main: None,
        key: None,
    };
    for request in list {
        let details = request.details();
        let count = details.channel_count();
        let typed_as_count = details
            .port_type()
            .is_none_or(|kind| Some(kind) == AudioPortType::from_channel_count(count));
        let layout = layout(count).filter(|_| typed_as_count)?;
        let asked = match request.port_index() {
            0 => &mut requested.main,
            KEY_PORT if sidechain && request.is_input() => &mut requested.key,
            _ => return None,
        };
        if asked.is_some_and(|asked| asked != layout) {
            return None;
        }
        *asked = Some(layout);
    }
    (requested.main.is_some() || requested.key.is_some()).then_some(requested)
}

#[cfg(test)]
mod tests {
    use clack_extensions::configurable_audio_ports::AudioPortRequestDetails;

    use super::*;

    fn input(index: u32, details: AudioPortRequestDetails<'static>) -> AudioPortRequest<'static> {
        AudioPortRequest::new(true, index, details)
    }

    #[test]
    fn the_main_ports_take_one_layout_and_the_key_its_own() {
        let mono = AudioPortRequestDetails::mono;
        let stereo = AudioPortRequestDetails::stereo;
        let both = [
            input(0, stereo()),
            AudioPortRequest::new(false, 0, stereo()),
            input(KEY_PORT, mono()),
        ];
        assert_eq!(
            requested(&both, true),
            Some(Requested {
                main: Some(Layout::Stereo),
                key: Some(Layout::Mono),
            })
        );
        // A plugin without a key input has no second port.
        assert_eq!(requested(&both, false), None);
        // The key's port is an input only.
        assert_eq!(
            requested(&[AudioPortRequest::new(false, KEY_PORT, mono())], true),
            None
        );
        // The main input and output take the same layout.
        assert_eq!(
            requested(
                &[input(0, mono()), AudioPortRequest::new(false, 0, stereo())],
                true
            ),
            None
        );
        assert_eq!(
            requested(
                &[input(KEY_PORT, AudioPortRequestDetails::untyped(3))],
                true
            ),
            None
        );
        assert_eq!(requested(&[], true), None);
    }
}
