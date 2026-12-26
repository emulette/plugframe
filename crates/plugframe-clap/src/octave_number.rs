//! CLAP's draft extension `octave-number`, through which a host tells the octave number it writes middle C with
//! (`Host::middle_c_octave`). clack and clap-sys have it not: its table is declared here, by CLAP's names.
//!
//! `hot_reload/gen_extensions.py` reads the declarations here.

use std::ffi::CStr;

use clack_plugin::extensions::prelude::*;

use crate::ClapPlugin;
use crate::plugin::Clap;

/// The extension's id.
pub(crate) const CLAP_EXT_OCTAVE_NUMBER: &CStr = c"clap.octave-number/1";

/// The extension's table.
#[repr(C)]
pub(crate) struct clap_plugin_octave_number {
    /// On the main thread: MIDI key 60 is a C of the octave `octave_number`.
    pub(crate) set_note60_octave:
        Option<unsafe extern "C" fn(plugin: *const clap_plugin, octave_number: i8)>,
}

/// The extension, as clack registers it.
#[derive(Clone, Copy)]
pub(crate) struct PluginOctaveNumber;

// SAFETY: the extension's table is `clap_plugin_octave_number`, as CLAP's header has it.
unsafe impl Extension for PluginOctaveNumber {
    const IDENTIFIERS: &[&CStr] = &[CLAP_EXT_OCTAVE_NUMBER];
    type ExtensionSide = PluginExtensionSide;

    unsafe fn from_raw(_raw: RawExtension<Self::ExtensionSide>) -> Self {
        Self
    }
}

// SAFETY: the table is the extension's, with a function of the type it names.
unsafe impl<P: ClapPlugin> ExtensionImplementation<Clap<P>> for PluginOctaveNumber {
    const IMPLEMENTATION: RawExtensionImplementation =
        RawExtensionImplementation::new(&clap_plugin_octave_number {
            set_note60_octave: Some(set_note60_octave::<P>),
        });
}

/// # Safety
///
/// `plugin` is null or a plugin of `P` clack made, not destroyed, and this its main thread.
unsafe extern "C" fn set_note60_octave<P: ClapPlugin>(
    plugin: *const clap_plugin,
    octave_number: i8,
) {
    // SAFETY: as the caller says; the main thread's part is only ever borrowed shared.
    unsafe {
        PluginWrapper::<Clap<P>>::handle(plugin, |plugin| {
            plugin
                .main_thread()
                .tell_host(|host| host.middle_c_octave = Some(octave_number));
            Ok(())
        });
    }
}
