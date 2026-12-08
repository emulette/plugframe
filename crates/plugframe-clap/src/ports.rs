//! The audio ports: one main input and one main output, processed in place if the host likes, both of one of the
//! plugin's layouts, and for a plugin with a key input a second input, Sidechain, mono, stereo or one of the plugin's
//! layouts. Each layout but mono and stereo is a surround port, whose channel map, given through the surround extension,
//! is the layout's speakers in plugframe's order; 9.1.6, whose wide speakers CLAP lacks, is none. The host configures
//! the ports while the plugin is inactive; until it does, they are of the layout plugframe gives a host that chooses
//! none. The host may turn the key's port off while the plugin is inactive, as it does when no key is routed: the
//! processor then gets none.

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
use clack_extensions::surround::{
    PluginSurroundImpl, SurroundChannel, SurroundChannels, SurroundConfig, SurroundMapWriter,
};
use clack_plugin::utils::ClapId;
use plugframe::{Layout, Speaker};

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
            writer.set(&AudioPortInfo {
                id: KEY_ID,
                name: b"Sidechain",
                channel_count: key.map_or(0, Layout::channels) as u32,
                flags: AudioPortFlags::empty(),
                port_type: key.and_then(port_type),
                in_place_pair: None,
            });
            return;
        }
        if index != 0 {
            return;
        }
        let layout = self.shared.instance.prepared().bus.layout;
        writer.set(&AudioPortInfo {
            id: PORT_ID,
            name: if is_input { b"Input" } else { b"Output" },
            channel_count: layout.channels() as u32,
            flags: AudioPortFlags::IS_MAIN,
            port_type: port_type(layout),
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

impl<P: ClapPlugin> PluginSurroundImpl for MainThread<'_, P> {
    /// Whether one of the plugin's layouts is a surround port of the speakers in `mask`.
    fn is_channel_mask_supported(&self, mask: SurroundChannels) -> bool {
        P::LAYOUTS.iter().any(|&layout| {
            surround(layout).is_some_and(|channels| {
                channels.iter().copied().collect::<SurroundChannels>() == mask
            })
        })
    }

    /// The channel map of a surround port: its layout's speakers, in plugframe's order.
    fn get_channel_map(&self, is_input: bool, port_index: u32, writer: &mut SurroundMapWriter) {
        let bus = self.shared.instance.prepared().bus;
        let layout = match port_index {
            0 => Some(bus.layout),
            KEY_PORT if P::SIDECHAIN && is_input => bus.key,
            _ => None,
        };
        if let Some(channels) = layout.and_then(surround) {
            writer.set(channels.iter().copied());
        }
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

/// Every layout plugframe has, which a port request may name.
const LAYOUTS: [Layout; 13] = [
    Layout::Mono,
    Layout::Stereo,
    Layout::Lcr,
    Layout::Quad,
    Layout::Surround50,
    Layout::Surround51,
    Layout::Surround70,
    Layout::Surround71,
    Layout::Surround512,
    Layout::Surround514,
    Layout::Surround712,
    Layout::Surround714,
    Layout::Surround916,
];

/// The CLAP surround channel of `speaker`; `None` for mono's and the wides, which a surround port lacks. CLAP's back
/// speakers are plugframe's surrounds, and its top side speakers the top middle ones.
fn channel(speaker: Speaker) -> Option<SurroundChannel> {
    Some(match speaker {
        Speaker::Left => SurroundChannel::FrontLeft,
        Speaker::Right => SurroundChannel::FrontRight,
        Speaker::Center => SurroundChannel::FrontCenter,
        Speaker::Lfe => SurroundChannel::LowFrequency,
        Speaker::SurroundLeft => SurroundChannel::BackLeft,
        Speaker::SurroundRight => SurroundChannel::BackRight,
        Speaker::SideLeft => SurroundChannel::SideLeft,
        Speaker::SideRight => SurroundChannel::SideRight,
        Speaker::TopFrontLeft => SurroundChannel::TopFrontLeft,
        Speaker::TopFrontRight => SurroundChannel::TopFrontRight,
        Speaker::TopMiddleLeft => SurroundChannel::TopSideLeft,
        Speaker::TopMiddleRight => SurroundChannel::TopSideRight,
        Speaker::TopRearLeft => SurroundChannel::TopBackLeft,
        Speaker::TopRearRight => SurroundChannel::TopBackRight,
        _ => return None,
    })
}

/// The channel map of `layout` as a surround port; `None` for mono and stereo, which have port types of their own, and
/// for a layout with a speaker a surround port lacks.
fn surround(layout: Layout) -> Option<Vec<SurroundChannel>> {
    if matches!(layout, Layout::Mono | Layout::Stereo) {
        return None;
    }
    layout
        .speakers()
        .iter()
        .map(|&speaker| channel(speaker))
        .collect()
}

/// Whether a port of `layout` is a surround port.
pub(crate) fn is_surround(layout: Layout) -> bool {
    surround(layout).is_some()
}

/// The port type of a port of `layout`: mono, stereo or surround; `None` for a layout CLAP has no type for.
fn port_type(layout: Layout) -> Option<AudioPortType<'static>> {
    match layout {
        Layout::Mono => Some(AudioPortType::MONO),
        Layout::Stereo => Some(AudioPortType::STEREO),
        layout => surround(layout).map(|_| AudioPortType::SURROUND),
    }
}

/// The layout a port request asks for: mono or stereo, typed so or untyped, or a surround port whose channel map is a
/// layout's speakers in plugframe's order.
fn layout(request: &AudioPortRequest<'_>) -> Option<Layout> {
    let details = request.details();
    let count = details.channel_count();
    if let Some(config) = details.downcast::<SurroundConfig>() {
        let channels: Option<Vec<_>> = config.into_iter().collect();
        return LAYOUTS
            .into_iter()
            .find(|&layout| channels.is_some() && surround(layout) == channels);
    }
    let typed_as_count = details
        .port_type()
        .is_none_or(|kind| Some(kind) == AudioPortType::from_channel_count(count));
    match count {
        1 if typed_as_count => Some(Layout::Mono),
        2 if typed_as_count => Some(Layout::Stereo),
        _ => None,
    }
}

/// The layouts the requests ask for: the same for every request for a main port, and the key's port's own where the
/// plugin has one, `sidechain`; `None` for anything else, or no request.
fn requested(list: &[AudioPortRequest<'_>], sidechain: bool) -> Option<Requested> {
    let mut requested = Requested {
        main: None,
        key: None,
    };
    for request in list {
        let layout = layout(request)?;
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

    fn input(index: u32, details: AudioPortRequestDetails<'_>) -> AudioPortRequest<'_> {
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

    #[test]
    fn a_surround_port_is_a_layout_s_speakers_in_plugframe_s_order() {
        use SurroundChannel::{
            BackLeft, BackRight, FrontCenter, FrontLeft, FrontRight, LowFrequency, SideLeft,
            SideRight,
        };
        let request =
            |channels: &'static [SurroundChannel]| [input(0, SurroundConfig::new(channels).into())];
        let five_one: &[SurroundChannel] = &[
            FrontLeft,
            FrontRight,
            FrontCenter,
            LowFrequency,
            BackLeft,
            BackRight,
        ];
        assert_eq!(
            requested(&request(five_one), false),
            Some(Requested {
                main: Some(Layout::Surround51),
                key: None,
            })
        );
        // The same speakers in another order, the surrounds before the centre, are no layout: the host would give them
        // in that order.
        let reordered: &[SurroundChannel] = &[
            FrontLeft,
            FrontRight,
            BackLeft,
            BackRight,
            FrontCenter,
            LowFrequency,
        ];
        assert_eq!(requested(&request(reordered), false), None);
        // Nor are other speakers: 6.0's sides in place of 5.1's surrounds.
        let sides: &[SurroundChannel] = &[
            FrontLeft,
            FrontRight,
            FrontCenter,
            LowFrequency,
            SideLeft,
            SideRight,
        ];
        assert_eq!(requested(&request(sides), false), None);
        assert_eq!(
            requested(&request(&[FrontLeft, FrontRight, BackLeft]), false),
            None
        );
        // Nor 16 channels untyped, as 9.1.6 would be: no request names 9.1.6.
        assert_eq!(
            requested(&[input(0, AudioPortRequestDetails::untyped(16))], false),
            None
        );
        // Every layout but mono, stereo and 9.1.6 is a surround port whose map names it again.
        for layout in LAYOUTS {
            let expected = !matches!(layout, Layout::Mono | Layout::Stereo | Layout::Surround916);
            assert_eq!(is_surround(layout), expected, "{layout:?}");
            if let Some(channels) = surround(layout) {
                let asked = [input(0, SurroundConfig::new(&channels).into())];
                assert_eq!(
                    requested(&asked, false).and_then(|requested| requested.main),
                    Some(layout)
                );
            }
        }
    }
}
