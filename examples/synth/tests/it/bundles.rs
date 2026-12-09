//! The built bundles as plughost loads them, for chains the tests set up themselves: an instrument's output without
//! an input, which test-host's own plugins, set up with an input of their output's layout, do not have.

use std::env::consts::EXE_SUFFIX;
use std::path::PathBuf;

use plugframe_test_host::plughost::{
    Chain, ChainSlot, Layout, PluginRef, RoutedChainConfig, SpawnOptions,
};
use plugframe_test_host::{BLOCK, Bundle, Format, SAMPLE_RATE, errors};

fn target() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target")
}

/// `bundle`'s bundle of `extension`, as `cargo plugframe bundle` builds it.
fn path(bundle: &Bundle, extension: &str) -> PathBuf {
    let path = target().join(format!("bundles/{}.{extension}", bundle.name));
    assert!(path.exists(), "{}", errors::BUNDLES_BUILT);
    path
}

/// `bundle`'s plugin in `format`, `vst3_class` its `Vst3Plugin::CLASS_ID`.
pub fn reference(bundle: &Bundle, format: Format, vst3_class: [u32; 4]) -> PluginRef {
    match format {
        Format::Vst3 => {
            let [a, b, c, d] = vst3_class;
            PluginRef::vst3(
                path(bundle, "vst3"),
                format!("{a:08X}{b:08X}{c:08X}{d:08X}"),
            )
        }
        Format::Clap => PluginRef::clap(path(bundle, "clap"), bundle.clap_id),
        #[cfg(target_os = "macos")]
        Format::Au => {
            let class: String = bundle
                .au_unit
                .split(':')
                .flat_map(|code| code.bytes())
                .map(|byte| format!("{byte:02X}"))
                .collect();
            PluginRef::audio_unit_bundle(path(bundle, "component"), class)
        }
    }
}

/// The plugins of `slots` in a chain, in order, and the set-up without an input and with an output of each slot's
/// layout in `outputs`, as a host's instrument track has its MIDI effects and its instrument, to prepare it with.
pub fn instrument_chain(slots: &[PluginRef], outputs: &[Layout]) -> (Chain, RoutedChainConfig) {
    let helper = target().join(format!("plughost/bin/plughost{EXE_SUFFIX}"));
    assert!(helper.exists(), "{}", errors::BUNDLES_BUILT);
    let slots: Vec<ChainSlot> = slots.iter().cloned().map(ChainSlot::new).collect();
    let mut chain =
        Chain::spawn(&helper, &slots, &SpawnOptions::default()).expect(errors::PLUGIN_LOADS);
    let config = chain
        .main_bus_config(SAMPLE_RATE, BLOCK, Layout::None, outputs)
        .expect(errors::PLUGIN_LOADS);
    (chain, config)
}
