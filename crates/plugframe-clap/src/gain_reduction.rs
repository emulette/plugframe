//! CLAP's draft extension `gain-adjustment-metering`, through which a plugin with `Plugin::GAIN_REDUCTION_METER` shows
//! its host how far it lowers the gain. clack and clap-sys have it not: its table is declared here, by CLAP's names.
//!
//! CLAP asks for the change of the gain at a block's last sample; plugframe has the most of a block, and gives that.
//!
//! `hot_reload/gen_extensions.py` reads the declarations here.

use std::ffi::CStr;
use std::sync::atomic::{AtomicU32, Ordering};

use clack_plugin::extensions::prelude::*;
use plugframe::wrapper::gain_adjustment;

use crate::ClapPlugin;
use crate::plugin::Clap;

/// The extension's id.
pub(crate) const CLAP_EXT_GAIN_ADJUSTMENT_METERING: &CStr = c"clap.gain-adjustment-metering/0";

/// The extension's table.
#[repr(C)]
pub(crate) struct clap_plugin_gain_adjustment_metering {
    /// On the audio thread: how far the plugin changed the gain in the last block, in decibels, below 0 for a gain
    /// lowered; 0 for none, and while the plugin does not process.
    pub(crate) get: Option<unsafe extern "C" fn(plugin: *const clap_plugin) -> f64>,
}

/// How far the last block lowered the gain, as `Processor::gain_reduction` has it. An atomic, so that a host that asks
/// from another thread than the audio one, or while the plugin is not active, gets an answer too.
#[derive(Default)]
pub(crate) struct LastReduction(AtomicU32);

impl LastReduction {
    /// After a block: how far it lowered the gain.
    pub(crate) fn set(&self, reduction: f32) {
        self.0.store(reduction.to_bits(), Ordering::Relaxed);
    }

    /// As processing stops or starts over: no block was processed.
    pub(crate) fn clear(&self) {
        self.set(0.0);
    }

    fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
}

/// The extension, as clack registers it.
#[derive(Clone, Copy)]
pub(crate) struct PluginGainAdjustmentMetering;

// SAFETY: the extension's table is `clap_plugin_gain_adjustment_metering`, as CLAP's header has it.
unsafe impl Extension for PluginGainAdjustmentMetering {
    const IDENTIFIERS: &[&CStr] = &[CLAP_EXT_GAIN_ADJUSTMENT_METERING];
    type ExtensionSide = PluginExtensionSide;

    unsafe fn from_raw(_raw: RawExtension<Self::ExtensionSide>) -> Self {
        Self
    }
}

// SAFETY: the table is the extension's, with a function of the type it names.
unsafe impl<P: ClapPlugin> ExtensionImplementation<Clap<P>> for PluginGainAdjustmentMetering {
    const IMPLEMENTATION: RawExtensionImplementation =
        RawExtensionImplementation::new(&clap_plugin_gain_adjustment_metering {
            get: Some(get::<P>),
        });
}

/// # Safety
///
/// `plugin` is null or a plugin of `P` clack made, not destroyed.
unsafe extern "C" fn get<P: ClapPlugin>(plugin: *const clap_plugin) -> f64 {
    // SAFETY: as the caller says.
    let reduction = unsafe {
        PluginWrapper::<Clap<P>>::handle(plugin, |plugin| Ok(plugin.shared().reduction.get()))
    };
    gain_adjustment(reduction.unwrap_or(0.0))
}

#[cfg(test)]
mod tests {
    use clack_plugin::events::io::EventBuffer;
    use plugframe::{Block, Layout, Parameter, Parameters, Plugin, PluginError, Processor, Setup};

    use super::*;
    use crate::testing::{Effect, HOST, offers, process_mono, with_initialized};

    /// Lowers the gain by 6 dB.
    struct Reducing;

    struct Lowered;

    impl Processor for Lowered {
        fn process(&mut self, _block: &mut Block<'_, '_>) {}

        fn reset(&mut self) {}

        fn gain_reduction(&self) -> f32 {
            6.0
        }
    }

    impl Plugin for Reducing {
        const NAME: &'static str = "Reducing";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        const LAYOUTS: &'static [Layout] = &[Layout::Mono];
        const GAIN_REDUCTION_METER: bool = true;
        type Processor = Lowered;

        fn new() -> Self {
            Reducing
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Lowered, PluginError> {
            Ok(Lowered)
        }
    }

    impl ClapPlugin for Reducing {
        const ID: &'static str = "dev.plugframe.test.reducing";
        const DESCRIPTION: &'static str = "";
        const FEATURES: &'static [&'static CStr] = &[];
    }

    #[test]
    fn a_host_reads_how_far_the_last_block_lowered_the_gain_and_0_while_not_processing() {
        with_initialized::<Reducing, _>(&HOST, |plugin| {
            // SAFETY: clack's functions of the plugin it made, in the order CLAP has, on the test's thread, which is
            // its main thread and its audio thread; the id is nul-terminated, and the table the extension's.
            unsafe {
                let raw: &clap_plugin = &*plugin;
                let get = raw.get_extension.expect("the test panics")(
                    plugin,
                    CLAP_EXT_GAIN_ADJUSTMENT_METERING.as_ptr(),
                )
                .cast::<clap_plugin_gain_adjustment_metering>()
                .as_ref()
                .and_then(|table| table.get)
                .expect("a plugin with the meter offers the extension");
                assert_eq!(get(plugin), 0.0, "not active");
                assert!(raw.activate.expect("the test panics")(
                    plugin, 48_000.0, 1, 64
                ));
                assert!(raw.start_processing.expect("the test panics")(plugin));
                assert_eq!(get(plugin), 0.0, "before the first block");
                process_mono(plugin, &EventBuffer::new());
                assert!((get(plugin) + 6.0).abs() < 0.1);
                raw.stop_processing.expect("the test panics")(plugin);
                assert_eq!(get(plugin), 0.0, "stopped");
                raw.deactivate.expect("the test panics")(plugin);
            }
        });
    }

    #[test]
    fn a_plugin_without_the_meter_does_not_offer_the_extension() {
        assert!(!offers::<Effect>(CLAP_EXT_GAIN_ADJUSTMENT_METERING));
    }
}
