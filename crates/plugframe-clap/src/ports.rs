//! The audio ports: a main input and a main output, of one of the plugin's pairs of layouts, processed in place if the
//! host likes where the pair's input is its output, and for a plugin with a key input another input, Sidechain, mono,
//! stereo or one of the layouts of the plugin's pairs. An instrument has no main input, its key's port coming first,
//! and a MIDI effect no audio port at all. Each speaker layout but mono and stereo is a surround port, whose channel
//! map, given through the surround extension, is the layout's speakers in plugframe's order; the 9.x ones, whose wide
//! speakers CLAP lacks, are none. An ambisonic layout is an ambisonic port, in ACN order and SN3D normalized, as the
//! ambisonic extension says.
//!
//! The host configures the ports while the plugin is inactive, a MIDI effect's not at all: it asks for the layout of
//! each port, or selects one of the plugin's pairs from their list, by its name. Until it does, they are of the pair
//! plugframe gives a host that chooses none. The host may turn the key's port off while the plugin is inactive, as it
//! does when no key is routed: the processor then gets none. The plugin's auxiliary inputs are inputs after the key's,
//! and its auxiliary outputs outputs after the main one, each of its own layout in every configuration, which the
//! host may turn off as it may the key's: the processor then gets none of it.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::atomic::Ordering;

use clack_extensions::ambisonic::{
    AmbisonicConfig, AmbisonicLayout, AmbisonicNormalization, AmbisonicOrdering,
    PluginAmbisonicImpl,
};
use clack_extensions::audio_ports::{
    AudioPortFlags, AudioPortInfo, AudioPortInfoWriter, AudioPortType, PluginAudioPortsImpl,
};
use clack_extensions::audio_ports_activation::{
    PluginAudioPortsActivationImpl, PluginAudioPortsActivationSetImpl, SampleSize,
};
use clack_extensions::audio_ports_config::{
    AudioPortConfigSelectError, AudioPortConfigWriter, AudioPortsConfiguration, MainPortInfo,
    PluginAudioPortsConfigImpl, PluginAudioPortsConfigInfoImpl,
};
use clack_extensions::configurable_audio_ports::{
    AudioPortRequest, PluginConfigurableAudioPortsImpl,
};
use clack_extensions::surround::{
    PluginSurroundImpl, SurroundChannel, SurroundChannels, SurroundConfig, SurroundMapWriter,
};
use clack_plugin::plugin::PluginError;
use clack_plugin::utils::ClapId;
use plugframe::wrapper::{self, Bus, Instance, MAX_AUX, Shape};
use plugframe::{AuxBus, AuxDirection, Buses, Layout, Speaker, SpeakerKind};

use crate::ClapPlugin;
use crate::plugin::{MainThread, Shared};
use crate::processor::AudioProcessor;
use crate::text;

const PORT_ID: ClapId = ClapId::new(0);
const KEY_ID: ClapId = ClapId::new(1);
/// The index of the key's port among the inputs, after the main input.
pub(crate) const KEY_PORT: u32 = 1;
/// The id of the first auxiliary input's port, and of the first auxiliary output's: each next one's is one more.
const FIRST_AUX_ID: u32 = 2;

/// The audio ports a plugin has, as its pairs of layouts and its key input make them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ports {
    /// A main input.
    pub(crate) input: bool,
    /// A main output.
    pub(crate) output: bool,
    /// The index of the key's port among the inputs, for a plugin with a key input: after the main input, or first
    /// where there is none.
    pub(crate) key: Option<u32>,
    /// The auxiliary inputs, after the main input and the key's port.
    pub(crate) aux_inputs: &'static [AuxBus],
    /// The auxiliary outputs, after the main output.
    pub(crate) aux_outputs: &'static [AuxBus],
}

/// One of the ports a plugin has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Port {
    /// The main input or output.
    Main,
    /// The key's input.
    Key,
    /// The auxiliary input, or output, at this index among the plugin's.
    Aux(usize),
}

impl Ports {
    /// `P`'s ports.
    pub(crate) fn of<P: ClapPlugin>() -> Self {
        let shape = Shape::of::<P>();
        Self {
            input: shape.input,
            output: shape.output,
            key: P::SIDECHAIN.then_some(if shape.input { KEY_PORT } else { 0 }),
            aux_inputs: P::AUX_INPUTS,
            aux_outputs: P::AUX_OUTPUTS,
        }
    }

    /// Whether there is a port at all, which a host may configure. A MIDI effect has none, and offering a host the
    /// configuration of its ports would have it look for a request the plugin takes where there is none.
    pub(crate) fn configurable(self) -> bool {
        self.input || self.output || self.key.is_some()
    }

    /// The auxiliary inputs, or outputs.
    fn aux(self, is_input: bool) -> &'static [AuxBus] {
        if is_input {
            self.aux_inputs
        } else {
            self.aux_outputs
        }
    }

    /// The index of the first auxiliary input's port among the inputs, or of the first auxiliary output's among the
    /// outputs.
    pub(crate) fn first_aux(self, is_input: bool) -> u32 {
        if is_input {
            u32::from(self.input) + u32::from(self.key.is_some())
        } else {
            u32::from(self.output)
        }
    }

    /// How many inputs, or outputs, there are.
    fn count(self, is_input: bool) -> u32 {
        self.first_aux(is_input) + self.aux(is_input).len().min(MAX_AUX) as u32
    }

    /// The port that is the input, or the output, at `index`; `None` where there is none.
    fn at(self, is_input: bool, index: u32) -> Option<Port> {
        if is_input && self.key == Some(index) {
            Some(Port::Key)
        } else if index == 0 && (if is_input { self.input } else { self.output }) {
            Some(Port::Main)
        } else if (self.first_aux(is_input)..self.count(is_input)).contains(&index) {
            Some(Port::Aux((index - self.first_aux(is_input)) as usize))
        } else {
            None
        }
    }

    /// The layout of the input, or the output, at `index`, as `bus` has the ports; `None` where there is no port, or
    /// the key has none.
    fn layout(self, bus: Bus, is_input: bool, index: u32) -> Option<Layout> {
        match self.at(is_input, index)? {
            Port::Key => bus.key,
            Port::Main if is_input => bus.buses.input(),
            Port::Main => bus.buses.output(),
            Port::Aux(aux) => Some(self.aux(is_input)[aux].layout()),
        }
    }

    /// The name `instance` gives the auxiliary input, or output, at `index` now; `None` where the port is another or
    /// there is none.
    fn aux_name<P: ClapPlugin>(
        self,
        instance: &Instance<P>,
        is_input: bool,
        index: u32,
    ) -> Option<Cow<'static, str>> {
        let Port::Aux(aux) = self.at(is_input, index)? else {
            return None;
        };
        let direction = if is_input {
            AuxDirection::Input
        } else {
            AuxDirection::Output
        };
        instance.aux_name(direction, aux)
    }

    /// What the host is told of the input, or the output, at `index`, as `bus` has the ports, an auxiliary one named
    /// `aux_name`; `None` where there is no port.
    fn info(
        self,
        bus: Bus,
        is_input: bool,
        index: u32,
        aux_name: &str,
    ) -> Option<AudioPortInfo<'_>> {
        Some(match self.at(is_input, index)? {
            Port::Key => AudioPortInfo {
                id: KEY_ID,
                name: b"Sidechain",
                channel_count: bus.key.map_or(0, Layout::channels) as u32,
                flags: AudioPortFlags::empty(),
                port_type: bus.key.and_then(port_type),
                in_place_pair: None,
            },
            Port::Aux(aux) => {
                let aux_bus = self.aux(is_input)[aux];
                AudioPortInfo {
                    id: ClapId::new(FIRST_AUX_ID + aux as u32),
                    name: text::fitting(aux_name, text::NAME_BYTES).as_bytes(),
                    channel_count: aux_bus.layout().channels() as u32,
                    flags: AudioPortFlags::empty(),
                    port_type: port_type(aux_bus.layout()),
                    in_place_pair: None,
                }
            }
            Port::Main => {
                let layout = self.layout(bus, is_input, index)?;
                AudioPortInfo {
                    id: PORT_ID,
                    name: if is_input { b"Input" } else { b"Output" },
                    channel_count: layout.channels() as u32,
                    flags: AudioPortFlags::IS_MAIN,
                    port_type: port_type(layout),
                    // In place only where the input is as the output is: the host gives one buffer for both.
                    in_place_pair: (bus.buses.input() == bus.buses.output()).then_some(PORT_ID),
                }
            }
        })
    }
}

/// The names of the auxiliary ports the host has, as it read them last or was told to read them again, by whether the
/// port is an input and its index.
#[derive(Debug, Default)]
pub(crate) struct ToldAuxNames(RefCell<BTreeMap<(bool, u32), Cow<'static, str>>>);

impl ToldAuxNames {
    /// Notes that the host has `name` for the port; whether it had another, or none.
    fn tell(&self, is_input: bool, index: u32, name: Cow<'static, str>) -> bool {
        let before = self.0.borrow_mut().insert((is_input, index), name.clone());
        before != Some(name)
    }
}

impl<P: ClapPlugin> MainThread<'_, P> {
    /// Whether the plugin names an auxiliary port otherwise than the host has it, which has the names from then on: the
    /// caller tells it to read them again.
    pub(crate) fn take_new_aux_names(&self) -> bool {
        let ports = Ports::of::<P>();
        let mut new = false;
        for is_input in [true, false] {
            for index in ports.first_aux(is_input)..ports.count(is_input) {
                if let Some(name) = ports.aux_name(&self.shared.instance, is_input, index) {
                    new |= self.told_aux_names.tell(is_input, index, name);
                }
            }
        }
        new
    }

    /// Writes the host what it is told of the input, or the output, at `index`, as `bus` has the ports; nothing where
    /// there is no port.
    fn write_port(&self, bus: Bus, is_input: bool, index: u32, writer: &mut AudioPortInfoWriter) {
        let ports = Ports::of::<P>();
        let name = ports.aux_name(&self.shared.instance, is_input, index);
        if let Some(info) = ports.info(bus, is_input, index, name.as_deref().unwrap_or_default()) {
            writer.set(&info);
        }
        if let Some(name) = name {
            self.told_aux_names.tell(is_input, index, name);
        }
    }
}

impl<P: ClapPlugin> PluginAudioPortsImpl for MainThread<'_, P> {
    fn count(&self, is_input: bool) -> u32 {
        Ports::of::<P>().count(is_input)
    }

    fn get(&self, index: u32, is_input: bool, writer: &mut AudioPortInfoWriter) {
        let bus = self.shared.instance.prepared().bus;
        self.write_port(bus, is_input, index, writer);
    }
}

impl<P: ClapPlugin> PluginConfigurableAudioPortsImpl for MainThread<'_, P> {
    fn can_apply_configuration(&self, list: &[AudioPortRequest<'_>]) -> bool {
        self.taken(list).is_some()
    }

    fn apply_configuration(&self, list: &[AudioPortRequest<'_>]) -> bool {
        let Some(configuration) = self.taken(list) else {
            return false;
        };
        let instance = &self.shared.instance;
        configuration
            .buses
            .is_none_or(|buses| instance.set_buses(buses))
            && configuration.key.is_none_or(|key| instance.set_key(key))
    }
}

/// The plugin's pairs of layouts as a list the user picks from by name.
impl<P: ClapPlugin> PluginAudioPortsConfigImpl for MainThread<'_, P> {
    fn count(&self) -> u32 {
        wrapper::buses::<P>().len() as u32
    }

    fn get(&self, index: u32, writer: &mut AudioPortConfigWriter) {
        let Some(&buses) = wrapper::buses::<P>().get(index as usize) else {
            return;
        };
        let ports = Ports::of::<P>();
        let main = |layout: Layout| MainPortInfo {
            channel_count: layout.channels() as u32,
            port_type: port_type(layout),
        };
        writer.write(&AudioPortsConfiguration {
            id: configuration_id(buses),
            name: configuration_name(buses).as_bytes(),
            input_port_count: ports.count(true),
            output_port_count: ports.count(false),
            main_input: buses.input().map(main),
            main_output: buses.output().map(main),
        });
    }

    /// Sets the pair, and leaves the key's layout. clack refuses it while the plugin is active.
    fn select(&self, id: ClapId) -> Result<(), PluginError> {
        configuration::<P>(id)
            .filter(|&buses| self.shared.instance.set_buses(buses))
            .map(|_| ())
            .ok_or_else(|| AudioPortConfigSelectError.into())
    }
}

impl<P: ClapPlugin> PluginAudioPortsConfigInfoImpl for MainThread<'_, P> {
    /// The pair the ports are of, however the host set it.
    fn current_config(&self) -> Option<ClapId> {
        Some(configuration_id(self.shared.instance.prepared().bus.buses))
    }

    /// What the audio ports extension would say of the port once the host selected `id`, the key's layout as it is.
    fn get(&self, id: ClapId, index: u32, is_input: bool, writer: &mut AudioPortInfoWriter) {
        let key = self.shared.instance.prepared().bus.key;
        if let Some(buses) = configuration::<P>(id) {
            self.write_port(Bus::new(buses, key), is_input, index, writer);
        }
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
    /// Whether a layout the plugin's ports may have is a surround port of the speakers in `mask`.
    fn is_channel_mask_supported(&self, mask: SurroundChannels) -> bool {
        port_layouts::<P>().any(|layout| {
            surround(layout).is_some_and(|channels| {
                channels.iter().copied().collect::<SurroundChannels>() == mask
            })
        })
    }

    /// The channel map of a surround port: its layout's speakers, in plugframe's order.
    fn get_channel_map(&self, is_input: bool, port_index: u32, writer: &mut SurroundMapWriter) {
        let bus = self.shared.instance.prepared().bus;
        let layout = Ports::of::<P>().layout(bus, is_input, port_index);
        if let Some(channels) = layout.and_then(surround) {
            writer.set(channels.iter().copied());
        }
    }
}

impl<P: ClapPlugin> PluginAmbisonicImpl for MainThread<'_, P> {
    /// Whether `config` is ACN order and SN3D, plugframe's, and a layout the plugin's ports may have is ambisonic.
    fn is_config_supported(&self, config: AmbisonicConfig) -> bool {
        config == ACN_SN3D && port_layouts::<P>().any(is_ambisonic)
    }

    /// ACN order and SN3D for an ambisonic port; `None` for another.
    fn get_config(&self, is_input: bool, port_index: u32) -> Option<AmbisonicConfig> {
        let bus = self.shared.instance.prepared().bus;
        Ports::of::<P>()
            .layout(bus, is_input, port_index)
            .is_some_and(is_ambisonic)
            .then_some(ACN_SN3D)
    }
}

/// The name of the configuration of `buses`: its layout's, "Mono to Stereo" where the input's is another than the
/// output's, or an instrument's output's.
fn configuration_name(buses: Buses) -> Cow<'static, str> {
    match (buses.input(), buses.output()) {
        (Some(input), Some(output)) if input != output => {
            format!("{} to {}", input.name(), output.name()).into()
        }
        (_, layout) => layout.map_or("", Layout::name).into(),
    }
}

/// The id of the configuration of `buses`: its name's hash, so that a host's project finds it again in a version of the
/// plugin that lists more.
fn configuration_id(buses: Buses) -> ClapId {
    ClapId::new(wrapper::numeric_id(&configuration_name(buses)))
}

/// The pair of `P`'s whose configuration's id is `id`.
fn configuration<P: ClapPlugin>(id: ClapId) -> Option<Buses> {
    wrapper::buses::<P>()
        .into_iter()
        .find(|&buses| configuration_id(buses) == id)
}

/// The layouts of `P`'s pairs, inputs and outputs: its `LAYOUTS` for a plugin that lists no pairs.
pub(crate) fn layouts<P: ClapPlugin>() -> impl Iterator<Item = Layout> {
    wrapper::buses::<P>()
        .into_iter()
        .flat_map(|buses| [buses.input(), buses.output()])
        .flatten()
}

/// Every layout but mono and stereo that a port of `P`'s may have: those of its pairs, which the key's port takes too,
/// and its auxiliary buses'.
fn port_layouts<P: ClapPlugin>() -> impl Iterator<Item = Layout> {
    let aux = P::AUX_INPUTS.iter().chain(P::AUX_OUTPUTS);
    layouts::<P>().chain(aux.map(AuxBus::layout))
}

/// Turns the key's port or an auxiliary one on or off; the main ports are always on.
fn set_active<P: ClapPlugin>(
    shared: &Shared<'_, P>,
    is_input: bool,
    index: u32,
    active: bool,
) -> bool {
    match Ports::of::<P>().at(is_input, index) {
        Some(Port::Key) => {
            shared.key.active.store(active, Ordering::Relaxed);
            true
        }
        Some(Port::Aux(aux)) => {
            let ports = if is_input {
                &shared.aux.inputs
            } else {
                &shared.aux.outputs
            };
            ports[aux].store(active, Ordering::Relaxed);
            true
        }
        Some(Port::Main) => active,
        None => false,
    }
}

/// The main buses and the key a configuration asks for, each where it asks for it.
struct Configuration {
    buses: Option<Buses>,
    key: Option<Layout>,
}

impl<P: ClapPlugin> MainThread<'_, P> {
    /// What `list` asks for, where the plugin takes it all. Of a plugin that lists pairs, a request for one main port
    /// alone leaves the other's layout as it is: a pair it does not take is refused.
    fn taken(&self, list: &[AudioPortRequest<'_>]) -> Option<Configuration> {
        let instance = &self.shared.instance;
        let configuration = if P::BUSES.is_empty() {
            let requested = requested(list, Ports::of::<P>())?;
            Configuration {
                buses: requested.main.map(Buses::effect),
                key: requested.key,
            }
        } else {
            let sides = sides(list, Ports::of::<P>())?;
            let current = instance.prepared().bus.buses;
            let buses = match (sides.input, sides.output) {
                (None, None) => None,
                (Some(input), Some(output)) => Some(Buses::new(input, output)),
                (Some(input), None) => Some(Buses::new(input, current.output()?)),
                (None, Some(output)) => Some(match current.input() {
                    Some(input) => Buses::new(input, output),
                    None => Buses::instrument(output),
                }),
            };
            Configuration {
                buses,
                key: sides.key,
            }
        };
        (configuration
            .buses
            .is_none_or(|buses| instance.takes_buses(buses))
            && configuration.key.is_none_or(|key| instance.takes_key(key)))
        .then_some(configuration)
    }
}

/// The layouts a configuration asks for: the main ports', the same for both, and the key's.
#[cfg_attr(test, derive(Debug, PartialEq))]
struct Requested {
    main: Option<Layout>,
    key: Option<Layout>,
}

/// The layouts a configuration asks for, port by port: the main input's, the main output's and the key's.
#[cfg_attr(test, derive(Debug, PartialEq))]
struct Sides {
    input: Option<Layout>,
    output: Option<Layout>,
    key: Option<Layout>,
}

/// Every layout plugframe has, which a port request may name.
const LAYOUTS: [Layout; 34] = [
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
    Layout::Surround702,
    Layout::Surround716,
    Layout::Lcrs,
    Layout::Surround60,
    Layout::Surround61,
    Layout::Surround70Sdds,
    Layout::Surround71Sdds,
    Layout::Surround502,
    Layout::Surround504,
    Layout::Surround704,
    Layout::Surround706,
    Layout::Surround904,
    Layout::Surround914,
    Layout::Surround906,
    Layout::Ambisonics1,
    Layout::Ambisonics2,
    Layout::Ambisonics3,
    Layout::Ambisonics4,
    Layout::Ambisonics5,
    Layout::Ambisonics6,
    Layout::Ambisonics7,
];

/// The ambisonic configuration of plugframe's ambisonic layouts.
const ACN_SN3D: AmbisonicConfig =
    AmbisonicConfig::new(AmbisonicOrdering::ACN, AmbisonicNormalization::SN3D);

/// Whether `layout` is ambisonic.
pub(crate) fn is_ambisonic(layout: Layout) -> bool {
    layout
        .speakers()
        .iter()
        .all(|speaker| speaker.kind() == SpeakerKind::Ambisonic)
}

/// The CLAP surround channel of `speaker`; `None` for mono's, the wides and the ambisonic components, which a surround
/// port lacks. CLAP's back speakers are plugframe's surrounds, and its top side speakers the top middle ones.
fn channel(speaker: Speaker) -> Option<SurroundChannel> {
    Some(match speaker {
        Speaker::Left => SurroundChannel::FrontLeft,
        Speaker::Right => SurroundChannel::FrontRight,
        Speaker::Center => SurroundChannel::FrontCenter,
        Speaker::Lfe => SurroundChannel::LowFrequency,
        Speaker::SurroundLeft => SurroundChannel::BackLeft,
        Speaker::SurroundRight => SurroundChannel::BackRight,
        Speaker::LeftCenter => SurroundChannel::FrontLeftCenter,
        Speaker::RightCenter => SurroundChannel::FrontRightCenter,
        Speaker::SurroundCenter => SurroundChannel::BackCenter,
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

/// The port type of a port of `layout`: mono, stereo, surround or ambisonic; `None` for a layout CLAP has no type for.
fn port_type(layout: Layout) -> Option<AudioPortType<'static>> {
    match layout {
        Layout::Mono => Some(AudioPortType::MONO),
        Layout::Stereo => Some(AudioPortType::STEREO),
        layout if is_ambisonic(layout) => Some(AudioPortType::AMBISONIC),
        layout => surround(layout).map(|_| AudioPortType::SURROUND),
    }
}

/// The layout a port request asks for: mono or stereo, typed so or untyped, a surround port whose channel map is a
/// layout's speakers in plugframe's order, or an ambisonic port in ACN order and SN3D of a layout's channels.
fn layout(request: &AudioPortRequest<'_>) -> Option<Layout> {
    let details = request.details();
    let count = details.channel_count();
    if let Some(ambisonic) = details.downcast::<AmbisonicLayout>() {
        return LAYOUTS.into_iter().find(|&layout| {
            is_ambisonic(layout)
                && *ambisonic.config == ACN_SN3D
                && layout.channels() == ambisonic.channel_count as usize
        });
    }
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

/// The layouts the requests ask for of the ports `ports`, each port's the same in every request for it, and each
/// auxiliary port's its own; `None` for a port there is not, a layout there is not or other than an auxiliary port's,
/// or no request.
fn sides(list: &[AudioPortRequest<'_>], ports: Ports) -> Option<Sides> {
    let mut sides = Sides {
        input: None,
        output: None,
        key: None,
    };
    for request in list {
        let layout = layout(request)?;
        let is_input = request.is_input();
        let asked = match ports.at(is_input, request.port_index())? {
            Port::Key => &mut sides.key,
            Port::Main if is_input => &mut sides.input,
            Port::Main => &mut sides.output,
            Port::Aux(aux) if ports.aux(is_input)[aux].layout() == layout => continue,
            Port::Aux(_) => return None,
        };
        if asked.is_some_and(|asked| asked != layout) {
            return None;
        }
        *asked = Some(layout);
    }
    (!list.is_empty()).then_some(sides)
}

/// The layouts the requests ask for of the ports `ports`, an effect's of its `LAYOUTS`: the same for every request for
/// a main port, the key's port's own where the plugin has one, and each auxiliary port's own; `None` for anything else,
/// or no request.
fn requested(list: &[AudioPortRequest<'_>], ports: Ports) -> Option<Requested> {
    let sides = sides(list, ports)?;
    let main = match (sides.input, sides.output) {
        (Some(input), Some(output)) if input != output => return None,
        (input, output) => input.or(output),
    };
    Some(Requested {
        main,
        key: sides.key,
    })
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::ffi::{CStr, CString, c_char, c_void};

    use clack_extensions::configurable_audio_ports::AudioPortRequestDetails;
    use clap_sys::ext::audio_ports::{
        CLAP_AUDIO_PORTS_RESCAN_NAMES, CLAP_EXT_AUDIO_PORTS, clap_audio_port_info,
        clap_host_audio_ports, clap_plugin_audio_ports,
    };
    use clap_sys::ext::audio_ports_config::clap_audio_ports_config;
    use clap_sys::host::clap_host;
    use plugframe::{HostNotifier, Notice, Parameter, Parameters, Plugin, Setup};

    use super::*;
    use crate::testing::{BARE_HOST, Passing, with_initialized};

    /// The ports of an effect of its `LAYOUTS`, with a key input if `sidechain`, without auxiliary ports.
    fn effect(sidechain: bool) -> Ports {
        Ports {
            input: true,
            output: true,
            key: sidechain.then_some(KEY_PORT),
            aux_inputs: &[],
            aux_outputs: &[],
        }
    }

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
            requested(&both, effect(true)),
            Some(Requested {
                main: Some(Layout::Stereo),
                key: Some(Layout::Mono),
            })
        );
        // A plugin without a key input has no second port.
        assert_eq!(requested(&both, effect(false)), None);
        // The key's port is an input only.
        assert_eq!(
            requested(
                &[AudioPortRequest::new(false, KEY_PORT, mono())],
                effect(true)
            ),
            None
        );
        // The main input and output take the same layout.
        assert_eq!(
            requested(
                &[input(0, mono()), AudioPortRequest::new(false, 0, stereo())],
                effect(true)
            ),
            None
        );
        assert_eq!(
            requested(
                &[input(KEY_PORT, AudioPortRequestDetails::untyped(3))],
                effect(true)
            ),
            None
        );
        assert_eq!(requested(&[], effect(true)), None);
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
            requested(&request(five_one), effect(false)),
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
        assert_eq!(requested(&request(reordered), effect(false)), None);
        // Nor are other speakers: 6.0's sides in place of 5.1's surrounds.
        let sides: &[SurroundChannel] = &[
            FrontLeft,
            FrontRight,
            FrontCenter,
            LowFrequency,
            SideLeft,
            SideRight,
        ];
        assert_eq!(requested(&request(sides), effect(false)), None);
        assert_eq!(
            requested(&request(&[FrontLeft, FrontRight, BackLeft]), effect(false)),
            None
        );
        // Nor 16 channels untyped, as 9.1.6 would be: no request names a layout with wides.
        assert_eq!(
            requested(
                &[input(0, AudioPortRequestDetails::untyped(16))],
                effect(false)
            ),
            None
        );
        // Every speaker layout but mono, stereo and those with wides is a surround port whose map names it again.
        for layout in LAYOUTS {
            let expected = !matches!(layout, Layout::Mono | Layout::Stereo)
                && !layout.speakers().contains(&Speaker::WideLeft)
                && !is_ambisonic(layout);
            assert_eq!(is_surround(layout), expected, "{layout:?}");
            if let Some(channels) = surround(layout) {
                let asked = [input(0, SurroundConfig::new(&channels).into())];
                assert_eq!(
                    requested(&asked, effect(false)).and_then(|requested| requested.main),
                    Some(layout)
                );
            }
        }
    }

    #[test]
    fn an_ambisonic_port_is_an_order_s_channels_in_acn_order_and_sn3d() {
        let request = |config: &'static AmbisonicConfig, channel_count| {
            requested(
                &[input(
                    0,
                    AmbisonicLayout {
                        config,
                        channel_count,
                    }
                    .into(),
                )],
                effect(false),
            )
            .and_then(|requested| requested.main)
        };
        static FUMA: AmbisonicConfig =
            AmbisonicConfig::new(AmbisonicOrdering::FuMa, AmbisonicNormalization::MaxN);
        static N3D: AmbisonicConfig =
            AmbisonicConfig::new(AmbisonicOrdering::ACN, AmbisonicNormalization::N3D);
        assert_eq!(request(&ACN_SN3D, 4), Some(Layout::Ambisonics1));
        assert_eq!(request(&ACN_SN3D, 25), Some(Layout::Ambisonics4));
        assert_eq!(request(&ACN_SN3D, 64), Some(Layout::Ambisonics7));
        // Channels of no order, and another order or normalization, are no layout.
        assert_eq!(request(&ACN_SN3D, 5), None);
        assert_eq!(request(&FUMA, 4), None);
        assert_eq!(request(&N3D, 9), None);
        assert_eq!(
            port_type(Layout::Ambisonics3),
            Some(AudioPortType::AMBISONIC)
        );
    }

    #[test]
    fn a_plugin_with_an_ambisonic_bus_takes_acn_and_sn3d_and_gives_it_for_that_port() {
        use crate::testing::{Effect, Field, Panner, with_main_thread};
        static N3D: AmbisonicConfig =
            AmbisonicConfig::new(AmbisonicOrdering::ACN, AmbisonicNormalization::N3D);
        with_main_thread::<Panner, _>(|main_thread| {
            assert!(main_thread.is_config_supported(ACN_SN3D));
            assert!(!main_thread.is_config_supported(N3D));
            // The main output is stereo; the auxiliary output after it third-order ambisonics.
            assert_eq!(main_thread.get_config(false, 0), None);
            assert_eq!(main_thread.get_config(false, 1), Some(ACN_SN3D));
        });
        // A plugin's pair in ambisonics, whichever it is in now.
        with_main_thread::<Field, _>(|main_thread| {
            assert!(main_thread.is_config_supported(ACN_SN3D));
        });
        with_main_thread::<Effect, _>(|main_thread| {
            assert!(!main_thread.is_config_supported(ACN_SN3D));
        });
    }

    #[test]
    fn a_mask_is_supported_where_a_pair_or_an_auxiliary_bus_has_its_speakers() {
        use crate::testing::{Effect, Panner, Synth, with_main_thread};
        let mask = |layout| -> SurroundChannels {
            let channels = surround(layout).expect("the layout is a surround port's");
            channels.into_iter().collect()
        };
        let (quad, five_one) = (mask(Layout::Quad), mask(Layout::Surround51));
        with_main_thread::<Synth, _>(|main_thread| {
            assert!(main_thread.is_channel_mask_supported(five_one));
            assert!(!main_thread.is_channel_mask_supported(quad));
        });
        // Its main ports are mono or stereo, an auxiliary output quad.
        with_main_thread::<Panner, _>(|main_thread| {
            assert!(main_thread.is_channel_mask_supported(quad));
            assert!(!main_thread.is_channel_mask_supported(five_one));
        });
        with_main_thread::<Effect, _>(|main_thread| {
            assert!(!main_thread.is_channel_mask_supported(quad));
        });
    }

    /// What the host is told of each input, or output, `P` has, as its instance has the ports now.
    fn infos<P: ClapPlugin>(is_input: bool) -> Vec<AudioPortInfo<'static>> {
        crate::testing::with_main_thread::<P, _>(|main_thread| {
            let ports = Ports::of::<P>();
            let bus = main_thread.shared.instance.prepared().bus;
            (0..ports.count(is_input))
                .map(|index| {
                    let aux_name = match ports.at(is_input, index) {
                        Some(Port::Aux(aux)) => ports.aux(is_input)[aux].name(),
                        _ => "",
                    };
                    ports
                        .info(bus, is_input, index, aux_name)
                        .expect("the test panics")
                })
                .collect()
        })
    }

    fn main(name: &'static [u8], layout: Layout, in_place: bool) -> AudioPortInfo<'static> {
        AudioPortInfo {
            id: PORT_ID,
            name,
            channel_count: layout.channels() as u32,
            flags: AudioPortFlags::IS_MAIN,
            port_type: port_type(layout),
            in_place_pair: in_place.then_some(PORT_ID),
        }
    }

    fn key(layout: Layout) -> AudioPortInfo<'static> {
        AudioPortInfo {
            id: KEY_ID,
            name: b"Sidechain",
            channel_count: layout.channels() as u32,
            flags: AudioPortFlags::empty(),
            port_type: port_type(layout),
            in_place_pair: None,
        }
    }

    #[test]
    fn each_kind_has_the_audio_ports_of_its_pair() {
        use crate::testing::{Arpeggiator, Effect, Synth, Vocoder, Widening};
        // An effect of its `LAYOUTS` has a stereo input and output, in place.
        assert!(infos::<Effect>(true) == [main(b"Input", Layout::Stereo, true)]);
        assert!(infos::<Effect>(false) == [main(b"Output", Layout::Stereo, true)]);
        assert!(infos::<Vocoder>(true) == [main(b"Input", Layout::Stereo, true)]);
        // Mono in, stereo out, the first pair with a stereo output: not in place, the key after the input.
        assert!(
            infos::<Widening>(true) == [main(b"Input", Layout::Mono, false), key(Layout::Stereo)]
        );
        assert!(infos::<Widening>(false) == [main(b"Output", Layout::Stereo, false)]);
        // An instrument has no main input: its key's port is the first input.
        assert_eq!(
            Ports::of::<Synth>(),
            Ports {
                input: false,
                output: true,
                key: Some(0),
                aux_inputs: &[],
                aux_outputs: &[],
            }
        );
        assert!(infos::<Synth>(true) == [key(Layout::Stereo)]);
        assert!(infos::<Synth>(false) == [main(b"Output", Layout::Stereo, false)]);
        // A MIDI effect has no audio port.
        assert!(infos::<Arpeggiator>(true).is_empty());
        assert!(infos::<Arpeggiator>(false).is_empty());
        assert_eq!(Ports::of::<Arpeggiator>().at(false, 0), None);
    }

    fn aux(id: u32, name: &'static [u8], layout: Layout) -> AudioPortInfo<'static> {
        AudioPortInfo {
            id: ClapId::new(id),
            name,
            channel_count: layout.channels() as u32,
            flags: AudioPortFlags::empty(),
            port_type: port_type(layout),
            in_place_pair: None,
        }
    }

    #[test]
    fn auxiliary_ports_follow_the_main_ports_and_the_key_each_of_its_own_layout_and_id() {
        use crate::testing::Splitter;
        assert!(
            infos::<Splitter>(true)
                == [
                    main(b"Input", Layout::Stereo, true),
                    key(Layout::Stereo),
                    aux(FIRST_AUX_ID, b"Return", Layout::Stereo),
                ]
        );
        assert!(
            infos::<Splitter>(false)
                == [
                    main(b"Output", Layout::Stereo, true),
                    aux(FIRST_AUX_ID, b"Low", Layout::Mono),
                    aux(FIRST_AUX_ID + 1, b"High", Layout::Stereo),
                ]
        );
        let ports = Ports::of::<Splitter>();
        assert_eq!(ports.at(true, 2), Some(Port::Aux(0)));
        assert_eq!(ports.at(false, 2), Some(Port::Aux(1)));
        assert_eq!((ports.at(true, 3), ports.at(false, 3)), (None, None));
        // A configuration keeps each auxiliary port in its layout, and asks nothing of it otherwise.
        let mono = AudioPortRequestDetails::mono;
        let low = |details| AudioPortRequest::new(false, 1, details);
        assert_eq!(
            requested(&[input(0, mono()), low(mono())], ports),
            Some(Requested {
                main: Some(Layout::Mono),
                key: None,
            })
        );
        assert_eq!(
            requested(&[low(AudioPortRequestDetails::stereo())], ports),
            None
        );
    }

    #[test]
    fn only_a_plugin_with_audio_ports_offers_their_configuration() {
        use clap_sys::ext::audio_ports::CLAP_EXT_AUDIO_PORTS;
        use clap_sys::ext::audio_ports_config::{
            CLAP_EXT_AUDIO_PORTS_CONFIG, CLAP_EXT_AUDIO_PORTS_CONFIG_INFO,
        };
        use clap_sys::ext::configurable_audio_ports::{
            CLAP_EXT_CONFIGURABLE_AUDIO_PORTS, CLAP_EXT_CONFIGURABLE_AUDIO_PORTS_COMPAT,
        };

        use crate::testing::{Arpeggiator, Effect, Synth, Vocoder, Widening, offers};
        // Both ways, as each serves another host: one that shows the user a menu of layouts reads the list, and one
        // that sets the ports itself, as after a track's channels, asks for each port's layout.
        let configurable = [
            CLAP_EXT_CONFIGURABLE_AUDIO_PORTS,
            CLAP_EXT_CONFIGURABLE_AUDIO_PORTS_COMPAT,
            CLAP_EXT_AUDIO_PORTS_CONFIG,
            CLAP_EXT_AUDIO_PORTS_CONFIG_INFO,
        ];
        for id in configurable {
            assert!(offers::<Effect>(id));
            assert!(offers::<Vocoder>(id));
            assert!(offers::<Widening>(id));
            assert!(offers::<Synth>(id));
            assert!(!offers::<Arpeggiator>(id), "a MIDI effect has no port");
        }
        assert!(
            offers::<Arpeggiator>(CLAP_EXT_AUDIO_PORTS),
            "none, as it says"
        );
    }

    /// The configurations `P` lists, and for each, once selected, what the configuration's info said of every port
    /// before and what the audio ports say after, as a host reads them through the extensions' tables.
    fn configurations<P: ClapPlugin>() -> Vec<Listed> {
        use clap_sys::ext::audio_ports_config::{
            CLAP_EXT_AUDIO_PORTS_CONFIG, CLAP_EXT_AUDIO_PORTS_CONFIG_INFO,
            clap_plugin_audio_ports_config, clap_plugin_audio_ports_config_info,
        };
        with_initialized::<P, _>(&crate::testing::HOST, |plugin| {
            // SAFETY: clack's functions of the plugin it made, on the test's thread, its main thread, while it is not
            // active; each table is its extension's, and each info and configuration, zeroed, is all numbers, pointers
            // and arrays of them, its name and types nul-terminated strings.
            unsafe {
                let table = |id: &CStr| {
                    (*plugin).get_extension.expect("the test panics")(plugin, id.as_ptr())
                };
                let ports = &*table(CLAP_EXT_AUDIO_PORTS).cast::<clap_plugin_audio_ports>();
                let list =
                    &*table(CLAP_EXT_AUDIO_PORTS_CONFIG).cast::<clap_plugin_audio_ports_config>();
                let infos = &*table(CLAP_EXT_AUDIO_PORTS_CONFIG_INFO)
                    .cast::<clap_plugin_audio_ports_config_info>();
                let (count, get, select) = (
                    list.count.expect("the test panics"),
                    list.get.expect("the test panics"),
                    list.select.expect("the test panics"),
                );
                let current = infos.current_config.expect("the test panics");
                let n = count(plugin);
                let mut configuration = std::mem::zeroed();
                assert!(!get(plugin, n, &mut configuration));
                let before = current(plugin);
                assert!(!select(plugin, 0), "no configuration's id");
                assert_eq!(current(plugin), before);
                (0..n)
                    .map(|index| {
                        let mut each = std::mem::zeroed::<clap_audio_ports_config>();
                        assert!(get(plugin, index, &mut each));
                        let mut said = Vec::new();
                        for (is_input, count) in [
                            (true, each.input_port_count),
                            (false, each.output_port_count),
                        ] {
                            // One past the last is no port.
                            for port in 0..=count {
                                let mut info = std::mem::zeroed();
                                let get = infos.get.expect("the test panics");
                                let got = get(plugin, each.id, port, is_input, &mut info);
                                said.push(got.then(|| port_said(&info)));
                            }
                        }
                        assert!(select(plugin, each.id));
                        assert_eq!(current(plugin), each.id);
                        let mut now = Vec::new();
                        for is_input in [true, false] {
                            let count = ports.count.expect("the test panics")(plugin, is_input);
                            for port in 0..=count {
                                let mut info = std::mem::zeroed();
                                let get = ports.get.expect("the test panics");
                                let got = get(plugin, port, is_input, &mut info);
                                now.push(got.then(|| port_said(&info)));
                            }
                        }
                        assert_eq!(said, now);
                        Listed {
                            name: CStr::from_ptr(each.name.as_ptr())
                                .to_string_lossy()
                                .into_owned(),
                            input: each.has_main_input.then_some(each.main_input_channel_count),
                            output: each
                                .has_main_output
                                .then_some(each.main_output_channel_count),
                            ports: (each.input_port_count, each.output_port_count),
                        }
                    })
                    .collect()
            }
        })
    }

    /// A configuration as a host reads it: its name, its main ports' channels and how many ports it has.
    #[derive(Debug, PartialEq)]
    struct Listed {
        name: String,
        input: Option<u32>,
        output: Option<u32>,
        ports: (u32, u32),
    }

    /// What a port's info says that a configuration may change: its id, channels, pair and type.
    ///
    /// # Safety
    ///
    /// The info's type is null or a nul-terminated string.
    unsafe fn port_said(info: &clap_audio_port_info) -> (u32, u32, u32, Option<CString>) {
        // SAFETY: as the caller says.
        let kind = unsafe { info.port_type.as_ref().map(|kind| CStr::from_ptr(kind)) };
        (
            info.id,
            info.channel_count,
            info.in_place_pair,
            kind.map(CStr::to_owned),
        )
    }

    #[test]
    fn each_pair_is_a_configuration_by_name_that_a_host_selects() {
        use crate::testing::{Splitter, Synth, Widening};
        let listed = |name: &str, input, output, ports| Listed {
            name: name.to_owned(),
            input,
            output,
            ports,
        };
        // The key's port is an input of each.
        assert_eq!(
            configurations::<Widening>(),
            [
                listed("Mono", Some(1), Some(1), (2, 1)),
                listed("Mono to Stereo", Some(1), Some(2), (2, 1)),
                listed("Stereo", Some(2), Some(2), (2, 1)),
            ]
        );
        // An instrument's are its outputs', without a main input.
        assert_eq!(
            configurations::<Synth>(),
            [
                listed("5.1", None, Some(6), (1, 1)),
                listed("Stereo", None, Some(2), (1, 1)),
            ]
        );
        // The auxiliary ports count.
        assert!(
            configurations::<Splitter>()
                .iter()
                .all(|each| each.ports == (3, 3))
        );
    }

    #[test]
    fn a_selected_configuration_leaves_the_key_s_layout() {
        use crate::testing::{Widening, with_main_thread};
        with_main_thread::<Widening, _>(|main_thread| {
            let mono = AudioPortRequestDetails::mono();
            assert!(main_thread.apply_configuration(&[input(KEY_PORT, mono)]));
            let stereo = Buses::effect(Layout::Stereo);
            assert!(main_thread.select(configuration_id(stereo)).is_ok());
            let bus = main_thread.shared.instance.prepared().bus;
            assert_eq!((bus.buses, bus.key), (stereo, Some(Layout::Mono)));
        });
    }

    #[test]
    fn no_two_pairs_of_layouts_share_a_configuration_s_id() {
        let mut ids: Vec<u32> = LAYOUTS
            .into_iter()
            .flat_map(|input| {
                LAYOUTS.map(|output| configuration_id(Buses::new(input, output)).get())
            })
            .collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), LAYOUTS.len() * LAYOUTS.len());
    }

    #[test]
    fn a_host_configures_a_pair_whole_or_by_one_side() {
        use crate::testing::{Arpeggiator, Synth, Widening, with_main_thread};
        let mono = AudioPortRequestDetails::mono;
        let stereo = AudioPortRequestDetails::stereo;
        let output = |index, details| AudioPortRequest::new(false, index, details);
        with_main_thread::<Widening, _>(|main_thread| {
            let bus = || main_thread.shared.instance.prepared().bus;
            assert!(main_thread.apply_configuration(&[input(0, stereo()), output(0, stereo())]));
            assert_eq!(bus().buses, Buses::effect(Layout::Stereo));
            assert!(main_thread.apply_configuration(&[input(0, mono()), output(0, stereo())]));
            assert_eq!(bus().buses, Buses::new(Layout::Mono, Layout::Stereo));
            // Stereo in and mono out is no pair of the plugin's.
            assert!(!main_thread.can_apply_configuration(&[input(0, stereo()), output(0, mono())]));
            // One side alone leaves the other as it is.
            assert!(main_thread.apply_configuration(&[input(0, mono())]));
            assert_eq!(bus().buses, Buses::new(Layout::Mono, Layout::Stereo));
            assert!(main_thread.apply_configuration(&[input(0, stereo())]));
            assert_eq!(bus().buses, Buses::effect(Layout::Stereo));
            // Mono out of a stereo input is no pair of the plugin's: refused, the pair stays.
            assert!(!main_thread.apply_configuration(&[output(0, mono())]));
            assert_eq!(bus().buses, Buses::effect(Layout::Stereo));
            assert!(main_thread.apply_configuration(&[input(0, mono()), output(0, mono())]));
            assert!(
                main_thread.apply_configuration(&[output(0, stereo()), input(KEY_PORT, mono())])
            );
            assert_eq!(bus().buses, Buses::new(Layout::Mono, Layout::Stereo));
            assert_eq!(bus().key, Some(Layout::Mono));
        });
        with_main_thread::<Synth, _>(|main_thread| {
            let bus = || main_thread.shared.instance.prepared().bus;
            let five_one: &[SurroundChannel] = &[
                SurroundChannel::FrontLeft,
                SurroundChannel::FrontRight,
                SurroundChannel::FrontCenter,
                SurroundChannel::LowFrequency,
                SurroundChannel::BackLeft,
                SurroundChannel::BackRight,
            ];
            assert!(
                main_thread.apply_configuration(&[output(0, SurroundConfig::new(five_one).into())])
            );
            assert_eq!(bus().buses, Buses::instrument(Layout::Surround51));
            // The first input is the key's.
            assert!(main_thread.apply_configuration(&[input(0, mono())]));
            assert_eq!(bus().key, Some(Layout::Mono));
            assert!(!main_thread.can_apply_configuration(&[input(KEY_PORT, mono())]));
        });
        with_main_thread::<Arpeggiator, _>(|main_thread| {
            assert!(!main_thread.can_apply_configuration(&[output(0, stereo())]));
        });
    }

    thread_local! {
        /// The name `Renaming` gives its auxiliary input, and its notifier.
        static NAME: Cell<Option<&'static str>> = const { Cell::new(None) };
        static NOTIFIER: RefCell<Option<HostNotifier>> = const { RefCell::new(None) };
        /// Whether the host says it takes a rescan of the ports' names, and the flags it was asked to rescan.
        static SUPPORTS: Cell<bool> = const { Cell::new(false) };
        static RESCANNED: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    }

    /// Stereo in and out, with an auxiliary input named as `NAME` says.
    struct Renaming;

    impl Plugin for Renaming {
        const NAME: &'static str = "Renaming";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        const AUX_INPUTS: &'static [AuxBus] = &[AuxBus::new("Return", Layout::Stereo)];
        type Processor = Passing;

        fn new() -> Self {
            Renaming
        }

        fn set_host_notifier(&self, notifier: HostNotifier) {
            NOTIFIER.replace(Some(notifier));
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, plugframe::PluginError> {
            Ok(Passing)
        }

        fn aux_name(&self, _: AuxDirection, _: usize, _: &Parameters) -> Option<String> {
            NAME.get().map(str::to_owned)
        }
    }

    impl ClapPlugin for Renaming {
        const ID: &'static str = "dev.plugframe.test.renaming";
        const DESCRIPTION: &'static str = "";
        const FEATURES: &'static [&'static CStr] = &[];
    }

    extern "C" fn is_rescan_flag_supported(_host: *const clap_host, flag: u32) -> bool {
        SUPPORTS.get() && flag == CLAP_AUDIO_PORTS_RESCAN_NAMES
    }

    extern "C" fn rescan(_host: *const clap_host, flags: u32) {
        RESCANNED.with_borrow_mut(|rescanned| rescanned.push(flags));
    }

    /// The host's audio ports extension, and no other.
    ///
    /// # Safety
    ///
    /// `id` is a nul-terminated string, as CLAP gives an extension's id.
    unsafe extern "C" fn extension(_host: *const clap_host, id: *const c_char) -> *const c_void {
        static PORTS: clap_host_audio_ports = clap_host_audio_ports {
            is_rescan_flag_supported: Some(is_rescan_flag_supported),
            rescan: Some(rescan),
        };
        // SAFETY: clack passes an extension's nul-terminated id.
        if unsafe { CStr::from_ptr(id) } == CLAP_EXT_AUDIO_PORTS {
            std::ptr::from_ref(&PORTS).cast()
        } else {
            std::ptr::null()
        }
    }

    #[test]
    fn a_new_name_of_an_auxiliary_port_is_rescanned_where_the_host_takes_that() {
        static RESCANNING: clap_host = clap_host {
            get_extension: Some(extension),
            ..BARE_HOST
        };
        with_initialized::<Renaming, _>(&RESCANNING, |plugin| {
            let name = || {
                // SAFETY: clack's functions of the plugin it made, on the test's thread, its main thread; the table is
                // the extension's, and the info, zeroed, all numbers, pointers and arrays of them.
                unsafe {
                    let get = (*plugin).get_extension.expect("the test panics");
                    let ports = &*get(plugin, CLAP_EXT_AUDIO_PORTS.as_ptr())
                        .cast::<clap_plugin_audio_ports>();
                    let mut info: clap_audio_port_info = std::mem::zeroed();
                    assert!(ports.get.expect("the test panics")(
                        plugin, 1, true, &mut info
                    ));
                    CStr::from_ptr(info.name.as_ptr())
                        .to_string_lossy()
                        .into_owned()
                }
            };
            let rename = |to| {
                NAME.set(to);
                NOTIFIER.with_borrow(|notifier| {
                    notifier
                        .as_ref()
                        .expect("the plugin is given its notifier")
                        .notify(Notice::AuxNames);
                });
                // SAFETY: as above.
                unsafe { (*plugin).on_main_thread.expect("the test panics")(plugin) };
            };
            assert_eq!(name(), "Return");
            rename(Some("Drums"));
            assert_eq!(name(), "Drums");
            assert!(RESCANNED.take().is_empty(), "the host does not take it");
            SUPPORTS.set(true);
            rename(Some("Bass"));
            assert_eq!(RESCANNED.take(), [CLAP_AUDIO_PORTS_RESCAN_NAMES]);
            // A processor tells of the names it starts with, and REAPER restarts the plugin for a rescan: one for names
            // the host has would have it restart without end, whether it read them again since or not.
            rename(Some("Bass"));
            assert!(RESCANNED.take().is_empty(), "the host was told of it");
            assert_eq!(name(), "Bass");
            rename(Some("Bass"));
            assert!(RESCANNED.take().is_empty(), "the host has read it");
            // A name the host read before the plugin told of it, and which is another by then.
            NAME.set(Some("Keys"));
            assert_eq!(name(), "Keys");
            rename(Some("Bass"));
            assert_eq!(RESCANNED.take(), [CLAP_AUDIO_PORTS_RESCAN_NAMES]);
        });
    }
}
