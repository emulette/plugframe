//! The built bundles in a chain the tests set up and drive through plughost's own API, as a host does: each block's
//! context and transport, and the events, as the tests give them.

use plugframe_test_host::plughost::{
    Chain, ChainSlot, Layout, PluginRef, RoutedChainConfig, SpawnOptions,
};
use plugframe_test_host::{BLOCK, SAMPLE_RATE, errors, helper};

/// The plugins of `slots` in a chain, in order, and the set-up without an input and with an output of each slot's
/// layout in `outputs`, as a host's instrument track has its MIDI effects and its instrument, to prepare it with.
pub fn instrument_chain(slots: &[PluginRef], outputs: &[Layout]) -> (Chain, RoutedChainConfig) {
    let slots: Vec<ChainSlot> = slots.iter().cloned().map(ChainSlot::new).collect();
    let mut chain =
        Chain::spawn(&helper(), &slots, &SpawnOptions::default()).expect(errors::PLUGIN_LOADS);
    let config = chain
        .main_bus_config(SAMPLE_RATE, BLOCK, Layout::None, outputs)
        .expect(errors::PLUGIN_LOADS);
    (chain, config)
}
