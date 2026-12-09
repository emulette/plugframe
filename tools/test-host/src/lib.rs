//! The host plugframe's examples and probe test their bundles in: the plugin loaded by plughost in a helper process,
//! from the bundles `cargo plugframe bundle` and `au` built, and played block by block. A test binary of its own
//! (`harness = false`) runs its tests with `run`, which first gives the process a home folder of its own. A test that
//! cannot judge what it checks in a format ends with `skip`, and is reported skipped rather than passed.

use std::env::consts::EXE_SUFFIX;
use std::fs;
use std::io::Write;
use std::panic;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use plughost::{
    AudioBusConfig, AudioBusRole, AudioDirection, AudioInputRoute, AudioSource, AutomationEvent,
    BlockContext, Chain, ChainSlot, Events, FactoryPresetId, HostIdentity, Layout, ParameterChange,
    ParameterEvent, PluginRef, PluginState, PluginTiming, PresetDiscoveryTarget, PresetLocation,
    RoutedChainConfig, Scanner, SpawnOptions, Transport,
};

pub mod errors;

/// plughost itself, for what a test asks of the chain beyond `Plugin`'s, as a state of a given purpose.
pub use plughost;

/// The state plughost saved in `bytes`, as `PluginState::to_bytes` writes it to a file.
pub fn state(bytes: &[u8]) -> PluginState {
    PluginState::from_bytes(bytes).expect(errors::STATE_READ)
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
    /// The AU's type, subtype and manufacturer, joined by colons, as `aufx:PfGn:Pfrm`.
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

/// The `plughost` command, which is its own helper, as the verify scripts install it.
fn helper() -> PathBuf {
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

/// Runs each of `tests` for each of `formats`, after giving the process a home folder of its own; the exit code says
/// whether every one passed or was skipped.
pub fn run(tests: &[Test], formats: &[Format]) -> ExitCode {
    isolate_home();
    let mut stdout = std::io::stdout();
    let (mut passed, mut failed, mut skipped) = (0, 0, 0);
    for (name, test) in tests {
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
                .expect(errors::OUTPUT_WRITES);
        }
    }
    writeln!(
        stdout,
        "{passed} passed, {failed} failed, {skipped} skipped"
    )
    .expect(errors::OUTPUT_WRITES);
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// A home folder of the test process's own, made the process's home before any test runs: the plugin writes its log
/// under the user's folders, which a test is not to fill. plughost's helpers inherit it.
fn isolate_home() {
    let home = std::env::temp_dir().join(format!("plugframe-test-home-{}", std::process::id()));
    fs::create_dir_all(&home).expect(errors::HOME_MADE);
    // SAFETY: called from `main` before any test runs, so no other thread reads the environment yet.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("APPDATA", home.join("AppData/Roaming"));
        std::env::set_var("LOCALAPPDATA", home.join("AppData/Local"));
    }
}

fn reference(bundle: &Bundle, format: Format) -> PluginRef {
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
                .expect(errors::PLUGIN_LOADS);
            let _ = fs::remove_file(&cache);
            scanned
                .plugins()
                .into_iter()
                .next()
                .map(|(plugin, _)| plugin)
                .expect(errors::PLUGIN_LOADS)
        }
    }
}

/// A new instance of `bundle` in `format` in a chain of its own, and the chain's configuration: main buses of `main`,
/// and its first auxiliary input turned on with `key`'s layout, fed by the chain's second input, as a host turns it on
/// when the user picks a key.
fn keyed(bundle: &Bundle, format: Format, main: Layout, key: Layout) -> (Chain, RoutedChainConfig) {
    let slot = ChainSlot::new(reference(bundle, format));
    let mut chain =
        Chain::spawn(&helper(), &[slot], &SpawnOptions::default()).expect(errors::PLUGIN_LOADS);
    let mut config = chain
        .main_bus_config(SAMPLE_RATE, BLOCK, main, &[main])
        .expect(errors::PLUGIN_LOADS);
    let aux = chain
        .audio_buses(0)
        .expect(errors::PLUGIN_LOADS)
        .into_iter()
        .find(|bus| bus.direction == AudioDirection::Input && bus.role == AudioBusRole::Auxiliary)
        .expect(errors::KEY_BUS);
    config.inputs.push(key);
    config.slots[0].inputs.push(AudioInputRoute::new(
        AudioBusConfig::new(aux.id, key, true),
        AudioSource::External { bus: 1 },
    ));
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

/// The plugin in a chain of its own, processing its main buses' layout, stereo unless it was made with another.
pub struct Plugin {
    pub chain: Chain,
    format: Format,
    /// The main buses' channels.
    channels: usize,
    /// Where its CLAP bundle is, whose preset providers list its CLAP presets.
    clap_bundle: PathBuf,
}

impl Plugin {
    /// A new instance of `bundle` in `format`, restored from `state` if given.
    pub fn new(bundle: &Bundle, format: Format, state: Option<PluginState>) -> Self {
        Self::prepared(bundle, format, state, Layout::Stereo)
    }

    /// A new instance of `bundle` in `format` whose main buses are of `layout`.
    ///
    /// # Panics
    ///
    /// If the plugin does not take `layout`.
    pub fn with_layout(bundle: &Bundle, format: Format, layout: Layout) -> Self {
        Self::prepared(bundle, format, None, layout)
    }

    fn prepared(
        bundle: &Bundle,
        format: Format,
        state: Option<PluginState>,
        layout: Layout,
    ) -> Self {
        let mut slot = ChainSlot::new(reference(bundle, format));
        if let Some(state) = state {
            slot = slot.with_state(state);
        }
        let mut chain =
            Chain::spawn(&helper(), &[slot], &SpawnOptions::default()).expect(errors::PLUGIN_LOADS);
        let config = chain
            .main_bus_config(SAMPLE_RATE, BLOCK, layout, &[layout])
            .expect(errors::PLUGIN_LOADS);
        chain.prepare_audio(&config).expect(errors::PLUGIN_LOADS);
        Self {
            chain,
            format,
            channels: layout.channels(),
            clap_bundle: path(bundle, "clap"),
        }
    }

    /// A new instance of `bundle` in `format` whose main buses are of `main`, with a key of `key`'s layout, which
    /// `play_keyed` plays into its first auxiliary input, turned on as a host turns it on when the user picks a key.
    ///
    /// # Panics
    ///
    /// If the plugin does not take `main` with `key`.
    pub fn with_key(bundle: &Bundle, format: Format, main: Layout, key: Layout) -> Self {
        let (mut chain, config) = keyed(bundle, format, main, key);
        chain.prepare_audio(&config).expect(errors::PLUGIN_LOADS);
        Self {
            chain,
            format,
            channels: main.channels(),
            clap_bundle: path(bundle, "clap"),
        }
    }

    /// What a host that asks `bundle` in `format` for a main input and output of `main` with a key of `key`, all at
    /// once, gets: whether the plugin took them, and then the layouts its main input and its key have.
    pub fn asked_layouts(
        bundle: &Bundle,
        format: Format,
        main: Layout,
        key: Layout,
    ) -> (bool, Option<Layout>, Option<Layout>) {
        let (mut chain, config) = keyed(bundle, format, main, key);
        let took = chain.prepare_audio(&config).is_ok();
        let buses = chain.audio_buses(0).expect(errors::PLUGIN_LOADS);
        let input = |role| {
            buses
                .iter()
                .find(|bus| bus.direction == AudioDirection::Input && bus.role == role)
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
    pub fn factory_presets(&mut self) -> Vec<FactoryPreset> {
        if !matches!(self.format, Format::Clap) {
            return self
                .chain
                .factory_presets(0)
                .expect(errors::PRESETS_LISTED)
                .into_iter()
                .map(|preset| FactoryPreset {
                    name: preset.name,
                    choice: Choice::Native(preset.id),
                })
                .collect();
        }
        let host = HostIdentity::default();
        let providers = plughost::preset_providers(&helper(), &self.clap_bundle, &host, DISCOVERY)
            .expect(errors::PRESETS_LISTED);
        let mut presets = Vec::new();
        for provider in providers {
            for location in provider.locations {
                let target = PresetDiscoveryTarget::new(provider.id.clone(), location.location);
                let discovered = plughost::discover_presets(
                    &helper(),
                    &self.clap_bundle,
                    &host,
                    &target,
                    DISCOVERY,
                )
                .expect(errors::PRESETS_LISTED);
                presets.extend(discovered.presets.into_iter().map(|preset| FactoryPreset {
                    name: preset.name.expect(errors::PRESET_NAMED),
                    choice: Choice::Discovered {
                        location: preset.location,
                        load_key: preset.load_key,
                    },
                }));
            }
        }
        presets
    }

    /// Chooses `preset` as the format's hosts do.
    pub fn choose(&mut self, preset: &FactoryPreset) {
        match &preset.choice {
            Choice::Native(id) => self.chain.select_factory_preset(0, id),
            Choice::Discovered { location, load_key } => {
                self.chain
                    .load_discovered_preset(0, location, load_key.as_deref())
            }
        }
        .expect(errors::PRESET_CHOSEN);
    }

    /// Bypasses the plugin as the host's own bypass does.
    pub fn bypass(&mut self) {
        self.chain
            .set_bypass(0, true)
            .expect(errors::PARAMETER_SETS);
    }

    /// Sets the parameter whose numeric id is `id` to `normalized`.
    pub fn set(&mut self, id: u32, normalized: f64) {
        self.chain
            .set_parameter(0, u64::from(id), normalized)
            .expect(errors::PARAMETER_SETS);
    }

    /// The normalized value of the parameter whose numeric id is `id`.
    pub fn value(&mut self, id: u32) -> Option<f64> {
        self.chain
            .parameters(0)
            .expect(errors::PLUGIN_LOADS)
            .into_iter()
            .find(|(info, _)| info.id == u64::from(id))
            .and_then(|(_, value)| value)
    }

    /// Takes the plugin's latency changes as its format's hosts do; the latency the chain aligns to then. A VST3 host
    /// prepares the plugin again when it reports a new latency, a CLAP host when it asks to be; an AU host keeps the
    /// unit running and takes the latency it reports, which the unit's processing has already.
    pub fn take_restart(&mut self) -> u32 {
        let timing = self.timing();
        let restart = timing.is_some_and(|timing| timing.restart_required);
        let latency_changed = timing.is_some_and(|timing| timing.latency_changed);
        match self.format {
            #[cfg(target_os = "macos")]
            Format::Au if latency_changed => self.chain.reset().expect(errors::PLUGIN_RESETS),
            Format::Vst3 if latency_changed => {
                self.chain.reprepare_slot(0).expect(errors::PLUGIN_LOADS)
            }
            _ if restart => self.chain.reprepare_slot(0).expect(errors::PLUGIN_LOADS),
            _ => {}
        }
        self.chain.latency()
    }

    /// Whether the plugin told the host that its latency changed, as its format tells a host. A VST3 plugin and an AU
    /// announce it, which plughost records: this takes the records since it was last called, those of other kinds with
    /// them. A CLAP plugin asks to be prepared again, as CLAP has an active plugin do to change its latency: the
    /// request stands until the plugin is.
    pub fn latency_told(&mut self) -> bool {
        match self.format {
            Format::Clap => self.timing().is_some_and(|timing| timing.restart_required),
            _ => self
                .chain
                .take_parameter_events(0)
                .expect(errors::EVENTS_READ)
                .events
                .contains(&ParameterEvent::LatencyChanged),
        }
    }

    /// The plugin's timing as plughost last saw it, whatever was taken of its changes before; none before it saw one.
    fn timing(&mut self) -> Option<PluginTiming> {
        self.chain
            .take_changes()
            .expect(errors::CHANGES_READ)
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
    pub fn play_channels(&mut self, channels: &[Vec<f32>]) -> Vec<Vec<f32>> {
        let inputs: Vec<&[f32]> = channels.iter().map(Vec::as_slice).collect();
        self.play_blocks(&inputs, &[], &[])
    }

    /// Plays `samples` as `play` does, with `key`, one channel as long for each of the key's channels; every channel
    /// out.
    pub fn play_keyed(&mut self, samples: &[f32], key: &[Vec<f32>]) -> Vec<Vec<f32>> {
        self.play_blocks(&vec![samples; self.channels], key, &[])
    }

    /// Plays `samples` as `play` does, the host automating the parameters as `automation` says: each change a
    /// parameter's numeric id, the frame of `samples` it takes effect at, and its normalized value, in the order of
    /// their frames.
    pub fn play_automated(
        &mut self,
        samples: &[f32],
        automation: &[(u32, usize, f64)],
    ) -> Vec<f32> {
        let mut output = self.play_blocks(&vec![samples; self.channels], &[], automation);
        output.swap_remove(0)
    }

    /// Plays `inputs`, one for each of the main buses' channels, block by block, with `key`'s channels on the key's;
    /// every channel out.
    fn play_blocks(
        &mut self,
        inputs: &[&[f32]],
        key: &[Vec<f32>],
        automation: &[(u32, usize, f64)],
    ) -> Vec<Vec<f32>> {
        let length = inputs.first().map_or(0, |input| input.len());
        assert!(
            inputs.len() == self.channels && inputs.iter().all(|input| input.len() == length),
            "{}",
            errors::CHANNELS_PLAYED
        );
        let mut output = vec![Vec::with_capacity(length); self.channels];
        let mut produced = Events::for_block();
        let mut position = 0;
        for start in (0..length).step_by(BLOCK) {
            let frames = BLOCK.min(length - start);
            let mut input: Vec<&[f32]> = inputs
                .iter()
                .map(|channel| &channel[start..start + frames])
                .collect();
            input.extend(key.iter().map(|channel| &channel[start..start + frames]));
            let mut buffers = vec![vec![0.0; frames]; self.channels];
            let mut out: Vec<&mut [f32]> = buffers.iter_mut().map(Vec::as_mut_slice).collect();
            let changes: Vec<AutomationEvent> = automation
                .iter()
                .filter(|(_, frame, _)| (start..start + frames).contains(frame))
                .map(|&(id, frame, value)| {
                    AutomationEvent::new(
                        0,
                        ParameterChange::new(u64::from(id), frame - start, value),
                    )
                })
                .collect();
            let context = BlockContext::new(frames).with_transport(Transport::new(position, true));
            self.chain
                .process_audio_f32(
                    &context,
                    &input,
                    &mut out,
                    &changes,
                    &Events::new(),
                    &mut produced,
                )
                .expect(errors::PLUGIN_PROCESSES);
            for (channel, samples) in output.iter_mut().zip(&buffers) {
                channel.extend_from_slice(samples);
            }
            position += frames as i64;
        }
        output
    }
}
