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
use plugframe::wrapper::MAX_CHANNELS;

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
            let channels = self.shared.key.channels.load(Ordering::Relaxed) as u32;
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
        let channels = self.shared.instance.prepared().bus.channels as u32;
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
        requested(list, P::SIDECHAIN).is_some()
    }

    fn apply_configuration(&self, list: &[AudioPortRequest<'_>]) -> bool {
        let Some(requested) = requested(list, P::SIDECHAIN) else {
            return false;
        };
        if let Some(channels) = requested.main {
            self.shared.instance.set_channels(channels);
        }
        if let Some(channels) = requested.key {
            self.shared.key.channels.store(channels, Ordering::Relaxed);
        }
        true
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

/// The channels a configuration asks for: the main ports', the same for both, and the key's.
#[cfg_attr(test, derive(Debug, PartialEq))]
struct Requested {
    main: Option<usize>,
    key: Option<usize>,
}

/// The channels the requests ask for, mono or stereo: the same for every request for a main port, and the key's
/// port's own where the plugin has one, `sidechain`; `None` for anything else, or no request.
fn requested(list: &[AudioPortRequest<'_>], sidechain: bool) -> Option<Requested> {
    let mut asked = Requested {
        main: None,
        key: None,
    };
    for request in list {
        let details = request.details();
        let count = details.channel_count();
        let typed_as_count = details
            .port_type()
            .is_none_or(|kind| Some(kind) == AudioPortType::from_channel_count(count));
        if !(1..=MAX_CHANNELS as u32).contains(&count) || !typed_as_count {
            return None;
        }
        let count = count as usize;
        let channels = match request.port_index() {
            0 => &mut asked.main,
            KEY_PORT if sidechain && request.is_input() => &mut asked.key,
            _ => return None,
        };
        if channels.is_some_and(|channels| channels != count) {
            return None;
        }
        *channels = Some(count);
    }
    (asked.main.is_some() || asked.key.is_some()).then_some(asked)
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
                main: Some(2),
                key: Some(1),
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
