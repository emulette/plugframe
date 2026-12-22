//! The host plugframe's examples and probe test their bundles in: the plugin loaded by plughost in a helper process,
//! from the bundles `cargo plugframe bundle` and `au` built, and played block by block. A test binary of its own
//! (`harness = false`) runs its tests with `run`, which first gives the process a home folder of its own and removes it
//! at the end. As libtest's, the runner takes names on its command line, `cargo test --test it -- <name>`, and runs the
//! tests whose names hold one, or with `--exact` are one, less those `--skip` names. A test that cannot judge what it
//! checks in a format ends with `skip`, and is reported skipped rather than passed.
//!
//! An effect plays its main input to its main output of the same layout (`Plugin::new`, `Plugin::with_layout`); an
//! instrument, a MIDI effect and an effect of another input than its output name their main buses' layouts
//! (`Plugin::with_buses`), and a chain of plugins one after the other each slot's (`Plugin::chain`). `Plugin::play_with`
//! plays the host's notes and MIDI with the audio, and gives back what the plugins sent. A plugin's auxiliary input and
//! output are turned on by their names (`Plugin::with_aux`).

use std::env::consts::EXE_SUFFIX;
use std::fs;
use std::io::Write;
use std::panic;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use plughost::{
    AudioBusConfig, AudioBusRole, AudioDirection, AudioInputRoute, AudioSource, AutomationEvent,
    BlockContext, Chain, ChainSlot, Events, FactoryPresetId, FailureKind, HostIdentity, Layout,
    ParameterChange, ParameterEvent, PluginRef, PluginState, PluginTiming, PresetDiscoveryTarget,
    PresetLocation, PresetQueryOptions, RoutedChainConfig, Scanner, SpawnOptions, Transport,
};

#[cfg(target_os = "macos")]
pub mod audiotoolbox;
pub mod errors;

/// plughost itself, for what a test asks of the chain beyond `Plugin`'s, as a state of a given purpose.
pub use plughost;

/// The state plughost saved in `bytes`, as `PluginState::to_bytes` writes it to a file.
///
/// # Panics
///
/// If `bytes` are no such state.
pub fn state(bytes: &[u8]) -> PluginState {
    PluginState::from_bytes(bytes).expect("the state file holds a state plughost saved")
}

pub const SAMPLE_RATE: f64 = 48_000.0;
pub const BLOCK: usize = 512;
/// How long a CLAP preset provider may take to list its presets.
const DISCOVERY: Duration = Duration::from_secs(30);

/// The plugin under test, as its manifest names it.
pub struct Bundle {
    /// `[package.metadata.plugframe] name`: the bundles' name.
    pub name: &'static str,
    /// `ClapPlugin::ID`.
    pub clap_id: &'static str,
    /// The AU's type, subtype and manufacturer, joined by colons, as `aufx:PfGn:Pfrm`. The type is the one of the
    /// manifest's `kind`: `aufx` for an effect, `aumf` for a MIDI-controlled effect, `aumu` for an instrument and
    /// `aumi` for a MIDI effect.
    pub au_unit: &'static str,
}

/// A test, by name, run once for each format.
pub type Test = (&'static str, fn(Format));

/// A plugin format the example is bundled as.
#[derive(Clone, Copy, Debug)]
pub enum Format {
    Vst3,
    Clap,
    #[cfg(target_os = "macos")]
    Au,
}

/// Every format the platform loads: the probe's.
#[cfg(target_os = "macos")]
pub const ALL_FORMATS: &[Format] = &[Format::Vst3, Format::Clap, Format::Au];
#[cfg(windows)]
pub const ALL_FORMATS: &[Format] = &[Format::Vst3, Format::Clap];
/// The formats an example's tests load: its VST3 and CLAP bundles, which `cargo plugframe bundle` builds.
pub const BUNDLE_FORMATS: &[Format] = &[Format::Vst3, Format::Clap];

fn target() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target")
}

/// The `plughost` command, which is its own helper, as the verify scripts install it: what `Chain::spawn` and a
/// `Scanner` take, for a test that sets up its own chain.
pub fn helper() -> PathBuf {
    target().join(format!("plughost/bin/plughost{EXE_SUFFIX}"))
}

fn path(bundle: &Bundle, extension: &str) -> PathBuf {
    target().join(format!("bundles/{}.{extension}", bundle.name))
}

/// Why a test ended through `skip`.
struct Skipped(&'static str);

/// Ends the test under way, which cannot judge what it checks in this format, for `reason`: the runner reports it
/// skipped, neither passed nor failed.
pub fn skip(reason: &'static str) -> ! {
    // Not a panic: the panic hook says nothing of it.
    panic::resume_unwind(Box::new(Skipped(reason)))
}

/// What `poll` gives once it is `Some`, polled every 20 ms for up to 10 s.
///
/// # Panics
///
/// With `what` if `poll` gives nothing within 10 s.
pub fn eventually<T>(what: &str, mut poll: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(polled) = poll() {
            return polled;
        }
        assert!(Instant::now() < deadline, "{what}");
        #[expect(
            clippy::disallowed_methods,
            reason = "a poll: a host is told of nothing that ends the wait"
        )]
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The tests the command line selects, as libtest's: those whose names hold one of the names it gives, or with
/// `--exact` are one, all when it gives none, less those whose names hold one given with `--skip`, or with `--exact`
/// are one.
pub(crate) struct Selection {
    names: Vec<String>,
    skipped: Vec<String>,
    exact: bool,
}

impl Selection {
    /// The selection `arguments` make, the program's name left out. libtest's other options are left as they are,
    /// with the value of those that take one.
    pub(crate) fn new(arguments: impl IntoIterator<Item = String>) -> Self {
        let mut selection = Self {
            names: Vec::new(),
            skipped: Vec::new(),
            exact: false,
        };
        let mut arguments = arguments.into_iter();
        while let Some(argument) = arguments.next() {
            match argument.as_str() {
                "--exact" => selection.exact = true,
                "--skip" => selection.skipped.extend(arguments.next()),
                "--test-threads" | "--color" | "--format" | "--logfile" | "-Z" => {
                    arguments.next();
                }
                _ if argument.starts_with('-') => {}
                _ => selection.names.push(argument),
            }
        }
        selection
    }

    pub(crate) fn includes(&self, name: &str) -> bool {
        let given = |names: &[String]| {
            names.iter().any(|given| {
                if self.exact {
                    name == given
                } else {
                    name.contains(given.as_str())
                }
            })
        };
        (self.names.is_empty() || given(&self.names)) && !given(&self.skipped)
    }
}

/// Runs each of `tests` the command line selects for each of `formats`, in a home folder of the process's own,
/// removed when they are done; the exit code says whether every one passed or was skipped.
pub fn run(tests: &[Test], formats: &[Format]) -> ExitCode {
    let selection = Selection::new(std::env::args().skip(1));
    let home = isolate_home();
    #[expect(
        clippy::disallowed_methods,
        reason = "the runner prints each test's verdict, as libtest does"
    )]
    let mut stdout = std::io::stdout();
    let (mut passed, mut failed, mut skipped, mut filtered) = (0, 0, 0, 0);
    for (name, test) in tests {
        if !selection.includes(name) {
            filtered += formats.len();
            continue;
        }
        for &format in formats {
            let verdict = match panic::catch_unwind(|| test(format)) {
                Ok(()) => {
                    passed += 1;
                    "ok".to_owned()
                }
                Err(payload) => match payload.downcast::<Skipped>() {
                    Ok(reason) => {
                        skipped += 1;
                        format!("skipped: {}", reason.0)
                    }
                    Err(_) => {
                        failed += 1;
                        "FAILED".to_owned()
                    }
                },
            };
            writeln!(stdout, "test {name} ({format:?}) ... {verdict}")
                .expect("the test's output can be written");
        }
    }
    writeln!(
        stdout,
        "{passed} passed, {failed} failed, {skipped} skipped, {filtered} filtered out"
    )
    .expect("the test's output can be written");
    // What is left behind, from a helper still writing, takes nothing from the tests' verdict.
    let _ = fs::remove_dir_all(home);
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// A home folder of the test process's own, made the process's home before any test runs: the plugin writes its log
/// under the user's folders, which a test is not to fill. plughost's helpers inherit it.
fn isolate_home() -> PathBuf {
    let home = std::env::temp_dir().join(format!("plugframe-test-home-{}", std::process::id()));
    fs::create_dir_all(&home).expect("the test's home folder can be made");
    // SAFETY: called from `main` before any test runs, so no other thread reads the environment yet.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("APPDATA", home.join("AppData/Roaming"));
        std::env::set_var("LOCALAPPDATA", home.join("AppData/Local"));
    }
    home
}

/// How plughost finds `bundle` in `format`: a VST3 bundle scanned, as a host scans it, the others by their ids.
///
/// # Panics
///
/// If the bundle or plughost's command is not built, or the bundle holds no such plugin.
pub fn reference(bundle: &Bundle, format: Format) -> PluginRef {
    assert!(helper().exists(), "{}", errors::BUNDLES_BUILT);
    match format {
        #[cfg(target_os = "macos")]
        Format::Au => {
            assert!(
                path(bundle, "component").exists(),
                "{}",
                errors::BUNDLES_BUILT
            );
            let class: String = bundle
                .au_unit
                .split(':')
                .flat_map(|code| code.bytes())
                .map(|byte| format!("{byte:02X}"))
                .collect();
            // Loaded from the bundle built, installed or not.
            PluginRef::audio_unit_bundle(path(bundle, "component"), class)
        }
        Format::Clap => {
            assert!(path(bundle, "clap").exists(), "{}", errors::BUNDLES_BUILT);
            PluginRef::clap(path(bundle, "clap"), bundle.clap_id)
        }
        Format::Vst3 => {
            assert!(path(bundle, "vst3").exists(), "{}", errors::BUNDLES_BUILT);
            let cache = std::env::temp_dir().join(format!(
                "plugframe-scan-{}-{:?}.json",
                std::process::id(),
                std::thread::current().id()
            ));
            let scanned = Scanner::new(&helper(), &cache)
                .inspect(&path(bundle, "vst3"))
                .expect("plughost loads the plugin");
            let _ = fs::remove_file(&cache);
            scanned
                .plugins()
                .into_iter()
                .next()
                .map(|(plugin, _)| plugin)
                .expect("plughost loads the plugin")
        }
    }
}

/// The name every format gives a plugin's key input, which tells it from its auxiliary inputs.
const KEY_NAME: &str = "Sidechain";

/// The auxiliary buses of the first slot a test turns on, each by its name and with its layout: the input fed by the
/// chain's input after the main one and the key, and the output's channels after the main output's.
#[derive(Clone, Copy, Default)]
struct Aux<'a> {
    input: Option<(&'a str, Layout)>,
    output: Option<(&'a str, Layout)>,
}

/// A chain of new instances of `bundles` in `format`, one a slot in their order, the first restored from `state` if
/// given.
fn spawn(bundles: &[&Bundle], format: Format, state: Option<PluginState>) -> Chain {
    let slots: Vec<ChainSlot> = bundles
        .iter()
        .enumerate()
        .map(|(index, bundle)| {
            let slot = ChainSlot::new(reference(bundle, format));
            match &state {
                Some(state) if index == 0 => slot.with_state(state.clone()),
                _ => slot,
            }
        })
        .collect();
    Chain::spawn(&helper(), &slots, &SpawnOptions::default()).expect("plughost loads the plugin")
}

/// The configuration of `chain` through each slot's main buses, its main input of `input` and each slot's main output
/// of the layout in `outputs`, `Layout::None` for none, as `Chain::main_bus_config` makes it: the chain's events reach
/// the first slot's first event input and each slot's first event output the next slot's first event input. The events
/// of every slot but the last reach the test too. With `key`, the first slot's key input is turned on with its
/// layout, fed by the chain's input after the main one, as a host turns it on when the user picks a key. The first
/// slot's auxiliary buses `aux` names are turned on after it.
fn configured(
    chain: &mut Chain,
    format: Format,
    input: Layout,
    outputs: &[Layout],
    key: Option<Layout>,
    aux: Aux<'_>,
) -> RoutedChainConfig {
    let mut config = chain
        .main_bus_config(SAMPLE_RATE, BLOCK, input, outputs)
        .expect("plughost loads the plugin");
    if outputs.len() > 1 {
        config = config.with_event_output_slots((0..outputs.len() - 1).collect());
    }
    if let Some(key) = key {
        // A plugin's key is an auxiliary input, but an AU instrument has no main input: its key comes in on its only
        // input element, element 0, which plughost reports as the main input, as an effect's element 0 is. An AU host
        // feeds an instrument's side chain into that element, as Logic's Side Chain menu does.
        let role = match format {
            #[cfg(target_os = "macos")]
            Format::Au if input == Layout::None => AudioBusRole::Main,
            #[cfg(target_os = "macos")]
            Format::Au => AudioBusRole::Auxiliary,
            Format::Vst3 | Format::Clap => AudioBusRole::Auxiliary,
        };
        let input = chain
            .audio_buses(0)
            .expect("plughost loads the plugin")
            .into_iter()
            .find(|bus| {
                bus.direction == AudioDirection::Input && bus.role == role && bus.name == KEY_NAME
            })
            .expect("the plugin has an input for the key");
        let bus = config.inputs.len();
        config.inputs.push(key);
        config.slots[0].inputs.push(AudioInputRoute::new(
            AudioBusConfig::new(input.id, key, true),
            AudioSource::External { bus },
        ));
    }
    let named = |chain: &mut Chain, direction, name: &str| {
        chain
            .audio_buses(0)
            .expect("plughost loads the plugin")
            .into_iter()
            .find(|bus| bus.direction == direction && bus.name == name)
            .expect("the plugin has an auxiliary bus of the name")
            .id
    };
    if let Some((name, layout)) = aux.input {
        let id = named(chain, AudioDirection::Input, name);
        let bus = config.inputs.len();
        config.inputs.push(layout);
        config.slots[0].inputs.push(AudioInputRoute::new(
            AudioBusConfig::new(id, layout, true),
            AudioSource::External { bus },
        ));
    }
    if let Some((name, layout)) = aux.output {
        let id = named(chain, AudioDirection::Output, name);
        config.slots[0]
            .outputs
            .push(AudioBusConfig::new(id, layout, true));
    }
    config
}

/// A new instance of `bundle` in `format` in a chain of its own, and the chain's configuration: main buses of `main`,
/// and its key input turned on with `key`'s layout, as a host turns it on when the user picks a key.
fn keyed(bundle: &Bundle, format: Format, main: Layout, key: Layout) -> (Chain, RoutedChainConfig) {
    let mut chain = spawn(&[bundle], format, None);
    let config = configured(&mut chain, format, main, &[main], Some(key), Aux::default());
    (chain, config)
}

/// A factory preset as the plugin's format lists it to its hosts.
pub struct FactoryPreset {
    pub name: String,
    choice: Choice,
}

/// How a host chooses a factory preset.
enum Choice {
    /// A VST3 program or an AU preset, which the instance lists.
    Native(FactoryPresetId),
    /// A CLAP preset a preset-discovery provider lists, loaded by its location and key.
    Discovered {
        location: PresetLocation,
        load_key: Option<String>,
    },
}

/// What a test plays the plugin: so many frames of its main input, its key, the host's notes and MIDI and the host's
/// automation, in blocks of `BLOCK` frames unless it names their lengths. Nothing but silence of no events by default.
#[derive(Clone, Copy)]
pub struct Play<'a> {
    frames: usize,
    input: &'a [Vec<f32>],
    key: &'a [Vec<f32>],
    aux: &'a [Vec<f32>],
    events: Option<&'a Events>,
    automation: &'a [(u32, usize, f64)],
    modulation: &'a [(u32, usize, f64)],
    blocks: Option<&'a [usize]>,
}

impl<'a> Play<'a> {
    /// `frames` frames of silence, of no events.
    pub fn new(frames: usize) -> Self {
        Self {
            frames,
            input: &[],
            key: &[],
            aux: &[],
            events: None,
            automation: &[],
            modulation: &[],
            blocks: None,
        }
    }

    /// The main input: a channel for each of the main input's, each `frames` long. An instrument and a MIDI effect
    /// have none; an effect played without one is given silence.
    pub fn input(self, channels: &'a [Vec<f32>]) -> Self {
        Self {
            input: channels,
            ..self
        }
    }

    /// The key: a channel for each of the key's, each `frames` long, for a plugin made with a key; silence where a play
    /// gives none.
    pub fn key(self, channels: &'a [Vec<f32>]) -> Self {
        Self {
            key: channels,
            ..self
        }
    }

    /// The auxiliary input: a channel for each of its, each `frames` long, for a plugin made with one turned on.
    pub fn aux(self, channels: &'a [Vec<f32>]) -> Self {
        Self {
            aux: channels,
            ..self
        }
    }

    /// The host's notes and MIDI, on the chain's event input, at their offsets from the first frame played, each before
    /// `frames`. Each block takes those of its frames, in the order of their offsets, those at one offset in the order
    /// given.
    pub fn events(self, events: &'a Events) -> Self {
        Self {
            events: Some(events),
            ..self
        }
    }

    /// The host's automation of the first slot's parameters: each change a parameter's numeric id, the frame it takes
    /// effect at, before `frames`, and its normalized value. Each block takes those of its frames, in the order of their
    /// frames, those at one frame in the order given.
    pub fn automation(self, automation: &'a [(u32, usize, f64)]) -> Self {
        Self { automation, ..self }
    }

    /// The host's modulation of the first slot's parameters, as `automation` gives changes, each with its amount in
    /// normalized units, -1 to 1, which a CLAP plugin takes times the parameter's range; after the automation at one
    /// frame. plughost refuses it for a parameter that is not modulatable, and for every one of a VST3 plugin or an AU.
    pub fn modulation(self, modulation: &'a [(u32, usize, f64)]) -> Self {
        Self { modulation, ..self }
    }

    /// The blocks' lengths, adding up to `frames`, none over `BLOCK`, in place of blocks of `BLOCK`. A length may be 0,
    /// but plughost never calls the plugin for a block of no frames: such a block processes nothing and takes no
    /// events, and the plugin sees the blocks around it as one after the other.
    pub fn blocks(self, lengths: &'a [usize]) -> Self {
        Self {
            blocks: Some(lengths),
            ..self
        }
    }

    /// The blocks' lengths: those named, or `BLOCK` each and the rest.
    fn lengths(&self) -> Vec<usize> {
        match self.blocks {
            Some(lengths) => {
                assert_eq!(
                    lengths.iter().sum::<usize>(),
                    self.frames,
                    "the blocks a test names add up to the frames it plays"
                );
                assert!(
                    lengths.iter().all(|&length| length <= BLOCK),
                    "no block a test names is longer than BLOCK"
                );
                lengths.to_vec()
            }
            None => (0..self.frames)
                .step_by(BLOCK)
                .map(|start| BLOCK.min(self.frames - start))
                .collect(),
        }
    }
}

/// What a play gave back: each channel of the main output of the chain's last slot, then of the auxiliary output turned
/// on, and the events each slot sent, at their offsets from the first frame played, as plughost reports them: on the
/// processing's timeline, not moved by a slot's latency.
pub struct Played {
    /// A channel for each of the main output's, then for each of the auxiliary output's, as long as the play.
    pub channels: Vec<Vec<f32>>,
    /// What the chain's last slot sent through its first event output.
    pub events: Events,
    /// What each slot before the last sent through its first event output, in the order of the slots.
    pub slot_events: Vec<Events>,
}

/// The plugin in a chain of its own, processing its main buses' layout, stereo unless it was made with another; or a
/// chain of plugins one after the other (`Plugin::chain`), whose first slot the methods that name no slot address.
pub struct Plugin {
    pub chain: Chain,
    format: Format,
    /// The main input's channels: the chain's first slot's.
    inputs: usize,
    /// The main output's channels, the chain's last slot's, and the auxiliary output's.
    outputs: usize,
    /// The key input's channels, none without a key.
    key: usize,
    /// The auxiliary input's channels, none without one.
    aux: usize,
    /// Where its CLAP bundle is, whose preset providers list its CLAP presets.
    clap_bundle: PathBuf,
}

impl Plugin {
    /// A new instance of `bundle` in `format`, restored from `state` if given.
    pub fn new(bundle: &Bundle, format: Format, state: Option<PluginState>) -> Self {
        Self::prepared(
            &[bundle],
            format,
            state,
            Layout::Stereo,
            &[Layout::Stereo],
            None,
        )
    }

    /// A new instance of `bundle` in `format` whose main buses are of `layout`.
    ///
    /// # Panics
    ///
    /// If the plugin does not take `layout`.
    pub fn with_layout(bundle: &Bundle, format: Format, layout: Layout) -> Self {
        Self::prepared(&[bundle], format, None, layout, &[layout], None)
    }

    /// A new instance of `bundle` in `format` whose main input is of `input` and main output of `output`, either
    /// `Layout::None` for none: an instrument's input, a MIDI effect's input and output. The chain's notes and MIDI
    /// reach its first event input, and what its first event output sends is the play's (`Played::events`).
    ///
    /// # Panics
    ///
    /// If the plugin does not take the pair.
    pub fn with_buses(bundle: &Bundle, format: Format, input: Layout, output: Layout) -> Self {
        Self::prepared(&[bundle], format, None, input, &[output], None)
    }

    /// A new instance of `bundle` in `format` as `with_buses` makes it, with a key of `key`'s layout, which `Play::key`
    /// plays into its key input, turned on as a host turns it on when the user picks a key: its first auxiliary input, or
    /// an AU instrument's input element 0.
    ///
    /// # Panics
    ///
    /// If the plugin does not take the pair with `key`.
    pub fn with_buses_and_key(
        bundle: &Bundle,
        format: Format,
        input: Layout,
        output: Layout,
        key: Layout,
    ) -> Self {
        Self::prepared(&[bundle], format, None, input, &[output], Some(key))
    }

    /// New instances of `bundles` in `format`, one after the other in a chain: the main input of `input` feeds the
    /// first slot's, each slot's main output of the layout in `outputs` the next slot's main input, and each slot's first
    /// event output the next slot's first event input, as `Chain::main_bus_config` routes them. What each slot before
    /// the last sends is the play's too (`Played::slot_events`).
    ///
    /// # Panics
    ///
    /// If `outputs` does not hold a layout for each of `bundles`, or a plugin does not take its buses.
    pub fn chain(bundles: &[&Bundle], format: Format, input: Layout, outputs: &[Layout]) -> Self {
        Self::prepared(bundles, format, None, input, outputs, None)
    }

    fn prepared(
        bundles: &[&Bundle],
        format: Format,
        state: Option<PluginState>,
        input: Layout,
        outputs: &[Layout],
        key: Option<Layout>,
    ) -> Self {
        Self::prepared_with_aux(bundles, format, state, input, outputs, key, Aux::default())
    }

    fn prepared_with_aux(
        bundles: &[&Bundle],
        format: Format,
        state: Option<PluginState>,
        input: Layout,
        outputs: &[Layout],
        key: Option<Layout>,
        aux: Aux<'_>,
    ) -> Self {
        let mut chain = spawn(bundles, format, state);
        let config = configured(&mut chain, format, input, outputs, key, aux);
        chain
            .prepare_audio(&config)
            .expect("plughost loads the plugin");
        let channels = |bus: Option<(&str, Layout)>| bus.map_or(0, |(_, layout)| layout.channels());
        Self {
            chain,
            format,
            inputs: input.channels(),
            outputs: outputs.last().map_or(0, |output| output.channels()) + channels(aux.output),
            key: key.map_or(0, Layout::channels),
            aux: channels(aux.input),
            clap_bundle: path(bundles[0], "clap"),
        }
    }

    /// A new instance of `bundle` in `format` whose main buses are of `main`, with its auxiliary output named `output`
    /// turned on in its layout, whose channels a play gives back after the main output's, and, with `input`, its
    /// auxiliary input of that name turned on in its layout, which `Play::aux` plays into.
    ///
    /// # Panics
    ///
    /// If the plugin has no such bus, or does not take the buses.
    pub fn with_aux(
        bundle: &Bundle,
        format: Format,
        main: Layout,
        input: Option<(&str, Layout)>,
        output: (&str, Layout),
    ) -> Self {
        let aux = Aux {
            input,
            output: Some(output),
        };
        Self::prepared_with_aux(&[bundle], format, None, main, &[main], None, aux)
    }

    /// A new instance of `bundle` in `format` whose main buses are of `main`, with a key of `key`'s layout, which
    /// `play_keyed` plays into its first auxiliary input, turned on as a host turns it on when the user picks a key.
    ///
    /// # Panics
    ///
    /// If the plugin does not take `main` with `key`.
    pub fn with_key(bundle: &Bundle, format: Format, main: Layout, key: Layout) -> Self {
        Self::prepared(&[bundle], format, None, main, &[main], Some(key))
    }

    /// What a host that asks `bundle` in `format` for a main input and output of `main` with a key of `key`, all at
    /// once, gets: whether the plugin took them, and then the layouts its main input and its key have.
    ///
    /// # Panics
    ///
    /// If the plugin does not load.
    pub fn asked_layouts(
        bundle: &Bundle,
        format: Format,
        main: Layout,
        key: Layout,
    ) -> (bool, Option<Layout>, Option<Layout>) {
        let (mut chain, config) = keyed(bundle, format, main, key);
        let took = chain.prepare_audio(&config).is_ok();
        let buses = chain.audio_buses(0).expect("plughost loads the plugin");
        let input = |role| {
            buses
                .iter()
                .find(|bus| {
                    bus.direction == AudioDirection::Input
                        && bus.role == role
                        && (role == AudioBusRole::Main || bus.name == KEY_NAME)
                })
                .and_then(|bus| bus.layout)
        };
        (
            took,
            input(AudioBusRole::Main),
            input(AudioBusRole::Auxiliary),
        )
    }

    /// The plugin's factory presets, as its format's hosts list them: a VST3 plugin's programs and an AU's presets from
    /// the instance, a CLAP plugin's from the preset-discovery providers in its bundle.
    ///
    /// # Panics
    ///
    /// If the plugin or its provider fails to list them, or names none.
    pub fn factory_presets(&mut self) -> Vec<FactoryPreset> {
        if !matches!(self.format, Format::Clap) {
            return self
                .chain
                .factory_presets(0)
                .expect("the plugin's factory presets are listed")
                .into_iter()
                .map(|preset| FactoryPreset {
                    name: preset.name,
                    choice: Choice::Native(preset.id),
                })
                .collect();
        }
        let options = PresetQueryOptions::default()
            .with_host(HostIdentity::default())
            .with_timeout(DISCOVERY);
        let providers = plughost::preset_providers(&helper(), &self.clap_bundle, &options)
            .expect("the plugin's factory presets are listed");
        let mut presets = Vec::new();
        for provider in providers {
            for location in provider.locations {
                let target = PresetDiscoveryTarget::new(provider.id.clone(), location.location);
                let discovered =
                    plughost::discover_presets(&helper(), &self.clap_bundle, &target, &options)
                        .expect("the plugin's factory presets are listed");
                presets.extend(discovered.presets.into_iter().map(|preset| {
                    FactoryPreset {
                        name: preset
                            .name
                            .expect("each factory preset the provider lists has a name"),
                        choice: Choice::Discovered {
                            location: preset.location,
                            load_key: preset.load_key,
                        },
                    }
                }));
            }
        }
        presets
    }

    /// Chooses `preset` as the format's hosts do.
    ///
    /// # Panics
    ///
    /// If the plugin refuses it.
    pub fn choose(&mut self, preset: &FactoryPreset) {
        match &preset.choice {
            Choice::Native(id) => self.chain.select_factory_preset(0, id),
            Choice::Discovered { location, load_key } => {
                self.chain
                    .load_discovered_preset(0, location, load_key.as_deref())
            }
        }
        .expect("the factory preset is chosen");
    }

    /// Bypasses the plugin as the host's own bypass does.
    ///
    /// # Panics
    ///
    /// If plughost fails to bypass it.
    pub fn bypass(&mut self) {
        self.chain
            .set_bypass(0, true)
            .expect("plughost sets the parameter");
    }

    /// Turns plughost's MPE on or off for the blocks after: for a VST3 plugin, the notes of an MPE zone's member
    /// channels get ids, and their channels' bend, CC74 and pressure become the note expressions the plugin maps them
    /// to, those of VST3's own; a gesture mapped to none, or to one of the plugin's own, goes on as MIDI.
    ///
    /// # Panics
    ///
    /// If plughost refuses it.
    pub fn set_mpe(&mut self, on: bool) {
        self.chain
            .set_mpe(on)
            .expect("plughost turns MPE on or off");
    }

    /// Sets the parameter whose numeric id is `id` to `normalized`.
    ///
    /// # Panics
    ///
    /// If the plugin has no such parameter or `normalized` is not in 0 to 1.
    pub fn set(&mut self, id: u32, normalized: f64) {
        self.chain
            .set_parameter(0, u64::from(id), normalized)
            .expect("plughost sets the parameter");
    }

    /// The normalized value of the parameter whose numeric id is `id`.
    ///
    /// # Panics
    ///
    /// If plughost fails to read the parameters.
    pub fn value(&mut self, id: u32) -> Option<f64> {
        self.chain
            .parameters(0)
            .expect("plughost loads the plugin")
            .into_iter()
            .find(|(info, _)| info.id == u64::from(id))
            .and_then(|(_, value)| value)
    }

    /// Takes the plugin's latency changes as its format's hosts do; the latency the chain aligns to then. A VST3 host
    /// prepares the plugin again when it reports a new latency, a CLAP host when it asks to be; an AU host keeps the
    /// unit running and takes the latency it reports, which the unit's processing has already. For a CLAP plugin it
    /// plays a frame of silence, whose output it drops, to learn of the request (`latency_told`). Of a chain's plugins
    /// it takes the first's alone.
    ///
    /// # Panics
    ///
    /// If the plugin cannot be prepared again.
    pub fn take_restart(&mut self) -> u32 {
        if matches!(self.format, Format::Clap) {
            if self.restart_asked() {
                self.chain
                    .reprepare_slot(0)
                    .expect("plughost loads the plugin");
            }
            return self.chain.latency();
        }
        let timing = self.timing();
        let restart = timing.is_some_and(|timing| timing.restart_required);
        let latency_changed = timing.is_some_and(|timing| timing.latency_changed);
        match self.format {
            #[cfg(target_os = "macos")]
            Format::Au if latency_changed => {
                self.chain.reset().expect("plughost resets the plugin")
            }
            Format::Vst3 if latency_changed => self
                .chain
                .reprepare_slot(0)
                .expect("plughost loads the plugin"),
            _ if restart => self
                .chain
                .reprepare_slot(0)
                .expect("plughost loads the plugin"),
            _ => {}
        }
        self.chain.latency()
    }

    /// Whether the plugin told the host that its latency changed, as its format tells a host. A VST3 plugin and an AU
    /// announce it, which plughost records: this takes the records since it was last called, those of other kinds with
    /// them. A CLAP plugin asks to be prepared again, as CLAP has an active plugin do to change its latency: the
    /// request stands until the plugin is; plughost tells of it only as it refuses a block, so for a CLAP plugin this
    /// plays a frame of silence, whose output it drops, and which a plugin that did not ask processes. Of a chain's
    /// plugins it asks of the first's alone.
    ///
    /// # Panics
    ///
    /// If plughost fails to read the records, or a CLAP plugin fails the block otherwise.
    pub fn latency_told(&mut self) -> bool {
        match self.format {
            Format::Clap => self.restart_asked(),
            _ => self
                .chain
                .take_parameter_events(0)
                .expect("plughost reports what the plugin told it")
                .events
                .contains(&ParameterEvent::LatencyChanged),
        }
    }

    /// Whether a CLAP plugin asked to be prepared again, as `latency_told` says.
    fn restart_asked(&mut self) -> bool {
        let (key, aux) = (vec![vec![0.0]; self.key], vec![vec![0.0]; self.aux]);
        match self.try_play_with(Play::new(1).key(&key).aux(&aux)) {
            Ok(_) => false,
            Err(error) if error.kind() == FailureKind::RestartRequired => true,
            Err(error) => panic!("the plugin processes the block: {error}"),
        }
    }

    /// The plugin's timing as plughost last saw it, whatever was taken of its changes before; none before it saw one.
    fn timing(&mut self) -> Option<PluginTiming> {
        self.chain
            .take_changes()
            .expect("plughost reports the plugin's changes")
            .snapshot
            .first()
            .copied()
            .flatten()
    }

    /// Plays `samples` on every channel, block by block; the first channel out.
    pub fn play(&mut self, samples: &[f32]) -> Vec<f32> {
        self.play_automated(samples, &[])
    }

    /// Plays `channels`, one for each of the main buses' channels and as long as each other, block by block; every
    /// channel out.
    ///
    /// # Panics
    ///
    /// If there are not as many channels as the main input has, or the plugin fails to process them.
    pub fn play_channels(&mut self, channels: &[Vec<f32>]) -> Vec<Vec<f32>> {
        assert_eq!(channels.len(), self.inputs, "{}", errors::CHANNELS_PLAYED);
        let frames = channels.first().map_or(0, Vec::len);
        self.play_with(Play::new(frames).input(channels)).channels
    }

    /// Plays `samples` as `play` does, with `key`, one channel at least as long for each of the key's channels, of
    /// which it plays as many frames as `samples` has; every channel out.
    pub fn play_keyed(&mut self, samples: &[f32], key: &[Vec<f32>]) -> Vec<Vec<f32>> {
        let input = vec![samples.to_vec(); self.inputs];
        let key: Vec<Vec<f32>> = key
            .iter()
            .map(|channel| channel[..samples.len()].to_vec())
            .collect();
        self.play_with(Play::new(samples.len()).input(&input).key(&key))
            .channels
    }

    /// Plays `samples` as `play` does, the host automating the parameters as `automation` says: each change a
    /// parameter's numeric id, the frame of `samples` it takes effect at, and its normalized value, in the order of
    /// their frames. A change at a frame past `samples` is not played.
    pub fn play_automated(
        &mut self,
        samples: &[f32],
        automation: &[(u32, usize, f64)],
    ) -> Vec<f32> {
        let input = vec![samples.to_vec(); self.inputs];
        let automation: Vec<(u32, usize, f64)> = automation
            .iter()
            .copied()
            .filter(|&(_, frame, _)| frame < samples.len())
            .collect();
        let mut played = self.play_with(
            Play::new(samples.len())
                .input(&input)
                .automation(&automation),
        );
        played.channels.swap_remove(0)
    }

    /// Plays `samples` as `play` does, the host modulating the parameters as `modulation` says (`Play::modulation`), in
    /// the order of their frames, each before `samples`' end.
    pub fn play_modulated(
        &mut self,
        samples: &[f32],
        modulation: &[(u32, usize, f64)],
    ) -> Vec<f32> {
        let input = vec![samples.to_vec(); self.inputs];
        let mut played = self.play_with(
            Play::new(samples.len())
                .input(&input)
                .modulation(modulation),
        );
        played.channels.swap_remove(0)
    }

    /// Plays `play` block by block; what the chain gave back.
    ///
    /// # Panics
    ///
    /// If a block fails, as one whose events plughost cannot take; if `play`'s input, key or auxiliary input, where it
    /// gives one, is not a channel as long as the play for each of the bus's, an event or a change of its automation is
    /// at or past its frames, or the blocks it names do not add up to its frames or one is longer than `BLOCK`.
    pub fn play_with(&mut self, play: Play<'_>) -> Played {
        self.try_play_with(play)
            .expect("the plugin processes the block")
    }

    /// Plays `play` block by block; what the chain gave back, or plughost's error of the first block that failed,
    /// after which it plays no more.
    fn try_play_with(&mut self, play: Play<'_>) -> Result<Played, plughost::Error> {
        let frames = play.frames;
        let silence;
        let input = if play.input.is_empty() && self.inputs != 0 {
            silence = vec![vec![0.0; frames]; self.inputs];
            &silence
        } else {
            play.input
        };
        let key_silence;
        let key = if play.key.is_empty() && self.key != 0 {
            key_silence = vec![vec![0.0; frames]; self.key];
            &key_silence
        } else {
            play.key
        };
        let aux_silence;
        let aux = if play.aux.is_empty() && self.aux != 0 {
            aux_silence = vec![vec![0.0; frames]; self.aux];
            &aux_silence
        } else {
            play.aux
        };
        assert!(
            input.len() == self.inputs
                && key.len() == self.key
                && aux.len() == self.aux
                && input
                    .iter()
                    .chain(key)
                    .chain(aux)
                    .all(|channel| channel.len() == frames),
            "{}",
            errors::CHANNELS_PLAYED
        );
        let mut events = play.events.cloned().unwrap_or_default();
        events.sort_by_offset();
        assert!(
            events.iter().all(|event| event.offset < frames),
            "the events a test plays fall within the frames it plays"
        );
        // Each change with whether it is a modulation, in the order of their frames, stably.
        let mut automation: Vec<_> = play
            .automation
            .iter()
            .map(|&(id, frame, value)| (id, frame, value, false))
            .chain(
                play.modulation
                    .iter()
                    .map(|&(id, frame, amount)| (id, frame, amount, true)),
            )
            .collect();
        automation.sort_by_key(|&(_, frame, _, _)| frame);
        assert!(
            automation.iter().all(|&(_, frame, _, _)| frame < frames),
            "the automation a test plays falls within the frames it plays"
        );
        let mut played = Played {
            channels: vec![Vec::with_capacity(frames); self.outputs],
            events: Events::new(),
            slot_events: Vec::new(),
        };
        let mut produced = Events::for_block();
        let (mut next_event, mut next_change) = (0, 0);
        let mut start = 0;
        for length in play.lengths() {
            let end = start + length;
            let block: Vec<&[f32]> = input
                .iter()
                .chain(key)
                .chain(aux)
                .map(|channel| &channel[start..end])
                .collect();
            let mut buffers = vec![vec![0.0; length]; self.outputs];
            let mut out: Vec<&mut [f32]> = buffers.iter_mut().map(Vec::as_mut_slice).collect();
            let taken_changes =
                automation[next_change..].partition_point(|&(_, frame, _, _)| frame < end);
            let changes: Vec<AutomationEvent> = automation
                [next_change..next_change + taken_changes]
                .iter()
                .map(|&(id, frame, value, modulation)| {
                    let id = u64::from(id);
                    let change = if modulation {
                        ParameterChange::modulation(id, frame - start, value)
                    } else {
                        ParameterChange::new(id, frame - start, value)
                    };
                    AutomationEvent::new(0, change)
                })
                .collect();
            next_change += taken_changes;
            let mut taken = Events::new();
            while let Some(event) = events.get(next_event).filter(|event| event.offset < end) {
                taken
                    .push(event.at(event.offset - start))
                    .expect("the events a test plays fall within the frames it plays");
                next_event += 1;
            }
            let context =
                BlockContext::new(length).with_transport(Transport::new(start as i64, true));
            self.chain.process_audio_f32(
                &context,
                &block,
                &mut out,
                &changes,
                &taken,
                &mut produced,
            )?;
            for (channel, samples) in played.channels.iter_mut().zip(&buffers) {
                channel.extend_from_slice(samples);
            }
            moved(&produced, start, &mut played.events);
            let slots = self.chain.slot_events();
            played.slot_events.resize_with(slots.len(), Events::new);
            for (sent, all) in slots.iter().zip(&mut played.slot_events) {
                moved(sent, start, all);
            }
            start = end;
        }
        Ok(played)
    }
}

/// Appends `events` of a block to `all`, their offsets moved on by `start`, the block's first frame in the play.
fn moved(events: &Events, start: usize, all: &mut Events) {
    for event in events {
        all.push(event.at(event.offset + start))
            .expect("plughost reports what the plugin told it");
    }
}

#[cfg(test)]
mod tests {
    use super::Selection;

    fn selection(arguments: &[&str]) -> Selection {
        Selection::new(arguments.iter().map(|argument| (*argument).to_owned()))
    }

    #[test]
    fn no_name_selects_every_test() {
        let all = selection(&["--quiet", "--test-threads", "4"]);
        assert!(all.includes("a_mono_key_listened_to_is_the_output"));
    }

    #[test]
    fn a_name_selects_the_tests_that_hold_it() {
        let stereo = selection(&["stereo_key"]);
        assert!(stereo.includes("a_stereo_key_listened_to_is_the_output"));
        assert!(!stereo.includes("a_mono_key_listened_to_is_the_output"));
    }

    #[test]
    fn exact_selects_the_test_of_the_name_alone() {
        let exact = selection(&["--exact", "a_mono_key"]);
        assert!(!exact.includes("a_mono_key_listened_to_is_the_output"));
        assert!(exact.includes("a_mono_key"));
    }

    #[test]
    fn skip_leaves_out_the_tests_that_hold_its_name() {
        let skipping = selection(&["key", "--skip", "mono"]);
        assert!(skipping.includes("a_stereo_key_listened_to_is_the_output"));
        assert!(!skipping.includes("a_mono_key_listened_to_is_the_output"));
    }
}
