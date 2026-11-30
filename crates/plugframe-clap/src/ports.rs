//! The audio ports: one main input and one main output, processed in place if the host likes, both mono or both
//! stereo. Stereo unless the host configures them otherwise, which it may only while the plugin is inactive.

use clack_extensions::audio_ports::{
    AudioPortFlags, AudioPortInfo, AudioPortInfoWriter, AudioPortType, PluginAudioPortsImpl,
};
use clack_extensions::configurable_audio_ports::{
    AudioPortRequest, PluginConfigurableAudioPortsImpl,
};
use clack_plugin::utils::ClapId;
use plugframe::wrapper::MAX_CHANNELS;

use crate::ClapPlugin;
use crate::plugin::MainThread;

const PORT_ID: ClapId = ClapId::new(0);

impl<P: ClapPlugin> PluginAudioPortsImpl for MainThread<'_, P> {
    fn count(&self, _is_input: bool) -> u32 {
        1
    }

    fn get(&self, index: u32, is_input: bool, writer: &mut AudioPortInfoWriter) {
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
        requested_channels(list).is_some()
    }

    fn apply_configuration(&self, list: &[AudioPortRequest<'_>]) -> bool {
        let Some(channels) = requested_channels(list) else {
            return false;
        };
        self.shared.instance.set_channels(channels);
        true
    }
}

/// The channels the requests ask both ports for: the same mono or stereo for every request, each for a main port;
/// `None` for anything else.
fn requested_channels(list: &[AudioPortRequest<'_>]) -> Option<usize> {
    let mut channels = None;
    for request in list {
        let details = request.details();
        let count = details.channel_count();
        let typed_as_count = details
            .port_type()
            .is_none_or(|kind| Some(kind) == AudioPortType::from_channel_count(count));
        if request.port_index() != 0
            || !(1..=MAX_CHANNELS as u32).contains(&count)
            || !typed_as_count
            || channels.is_some_and(|channels| channels != count)
        {
            return None;
        }
        channels = Some(count);
    }
    channels.map(|channels| channels as usize)
}
