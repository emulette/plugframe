//! The factory presets as CLAP hosts see them: a preset-discovery factory beside the plugin factory, whose one provider
//! lists the presets inside the plugin, each by its name as its load key, which stays the preset's as presets are added
//! or reordered, and the preset-load extension, which loads
//! one by that key on the main thread, as the editor's choice does, and asks the host to read the values again. A
//! plugin without factory presets has no preset-discovery factory.

use std::ffi::{CStr, CString};
use std::marker::PhantomData;

use clack_extensions::preset_discovery::HostPresetLoad;
use clack_extensions::preset_discovery::PluginPresetLoadImpl;
use clack_extensions::preset_discovery::factory::{
    PresetDiscoveryFactoryImpl, PresetDiscoveryFactoryWrapper,
};
use clack_extensions::preset_discovery::indexer::{Indexer, IndexerInfo};
use clack_extensions::preset_discovery::metadata_receiver::MetadataReceiver;
use clack_extensions::preset_discovery::preset_data::{Flags, Location, LocationInfo};
use clack_extensions::preset_discovery::provider::{
    ProviderDescriptor, ProviderImpl, ProviderInstance,
};
use clack_plugin::entry::prelude::*;
use clack_plugin::plugin::PluginError;
use clack_plugin::utils::UniversalPluginId;
use plugframe::Preset;

use crate::ClapPlugin;
use crate::errors;
use crate::plugin::{Clap, MainThread};

/// The name of the location the presets are in: the plugin.
const LOCATION_NAME: &CStr = c"Factory presets";

/// What the host finds in the plugin's entry: the plugin factory, and the preset-discovery factory of a plugin with
/// factory presets.
pub struct Entry<P: ClapPlugin> {
    plugins: SinglePluginEntry<Clap<P>>,
    presets: PresetDiscoveryFactoryWrapper<Presets<P>>,
}

impl<P: ClapPlugin> clack_plugin::entry::Entry for Entry<P> {
    fn new(plugin_path: Option<&CStr>) -> Result<Self, EntryLoadError> {
        Ok(Self {
            plugins: SinglePluginEntry::new(plugin_path)?,
            presets: PresetDiscoveryFactoryWrapper::new(Presets::new()),
        })
    }

    fn declare_factories<'a>(&'a self, builder: &mut EntryFactories<'a>) {
        self.plugins.declare_factories(builder);
        if !P::PRESETS.is_empty() {
            builder.register_factory(&self.presets);
        }
    }
}

/// The preset-discovery factory, with its one provider.
struct Presets<P> {
    descriptor: ProviderDescriptor,
    plugin: PhantomData<fn() -> P>,
}

impl<P: ClapPlugin> Presets<P> {
    fn new() -> Self {
        let descriptor = ProviderDescriptor::new(
            &format!("{}.factory-presets", P::ID),
            &format!("{} factory presets", P::NAME),
        )
        .with_vendor(P::VENDOR);
        Self {
            descriptor,
            plugin: PhantomData,
        }
    }
}

impl<P: ClapPlugin> PresetDiscoveryFactoryImpl for Presets<P> {
    fn provider_count(&self) -> u32 {
        1
    }

    fn provider_descriptor(&self, index: u32) -> Option<&ProviderDescriptor> {
        (index == 0).then_some(&self.descriptor)
    }

    fn create_provider<'a>(
        &'a self,
        indexer: IndexerInfo<'a>,
        provider_id: &CStr,
    ) -> Option<ProviderInstance<'a>> {
        if self.descriptor.id() != Some(provider_id) {
            return None;
        }
        Some(ProviderInstance::new(
            indexer,
            &self.descriptor,
            |mut indexer: Indexer<'a>| {
                indexer
                    .declare_location(LocationInfo {
                        name: LOCATION_NAME,
                        flags: Flags::IS_FACTORY_CONTENT,
                        location: Location::Plugin,
                    })
                    .map_err(|_| PluginError::Message(errors::PRESET_LOCATION_REFUSED))?;
                Provider::<P>::new()
            },
        ))
    }
}

/// The provider: lists `P::PRESETS` in the plugin.
struct Provider<P> {
    /// The plugin's CLAP id, which each preset names.
    id: CString,
    plugin: PhantomData<fn() -> P>,
}

impl<P: ClapPlugin> Provider<P> {
    fn new() -> Result<Self, PluginError> {
        Ok(Self {
            id: CString::new(P::ID).map_err(|_| PluginError::Message(errors::PRESET_TEXT_NUL))?,
            plugin: PhantomData,
        })
    }
}

impl<'a, P: ClapPlugin> ProviderImpl<'a> for Provider<P> {
    fn get_metadata(
        &mut self,
        location: Location,
        receiver: &mut MetadataReceiver,
    ) -> Result<(), PluginError> {
        if location != Location::Plugin {
            return Ok(());
        }
        for name in listed(P::PRESETS)? {
            receiver
                .begin_preset(Some(&name), Some(&name))
                .map_err(|_| PluginError::Message(errors::PRESET_REFUSED))?
                .add_plugin_id(UniversalPluginId::clap(&self.id))
                .set_flags(Flags::IS_FACTORY_CONTENT);
        }
        Ok(())
    }
}

/// The name of each preset of `presets`, in order, as the provider lists it: its name and its load key, which no two
/// presets share.
fn listed(presets: &[Preset]) -> Result<Vec<CString>, PluginError> {
    presets
        .iter()
        .map(|preset| {
            CString::new(preset.name).map_err(|_| PluginError::Message(errors::PRESET_TEXT_NUL))
        })
        .collect()
}

/// The index of the preset of `presets` that `load_key` names.
fn preset_index(presets: &[Preset], load_key: Option<&CStr>) -> Option<usize> {
    let name = load_key?.to_str().ok()?;
    presets.iter().position(|preset| preset.name == name)
}

impl<P: ClapPlugin> PluginPresetLoadImpl for MainThread<'_, P> {
    fn load_from_location(
        &self,
        location: Location,
        load_key: Option<&CStr>,
    ) -> Result<(), PluginError> {
        let index = match location {
            Location::Plugin => preset_index(P::PRESETS, load_key),
            Location::File { .. } => None,
        }
        .ok_or(PluginError::Message(errors::PRESET_UNKNOWN))?;
        if !self.shared.instance.apply_preset(index) {
            return Err(PluginError::Message(errors::PRESET_STATE_REFUSED));
        }
        self.values_changed();
        if let Some(preset_load) = self.host.get_extension::<HostPresetLoad>() {
            preset_load.loaded(&self.host, location, load_key);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRESETS: [Preset; 2] = [Preset::new("Quiet", &[]), Preset::new("Loud", &[])];

    #[test]
    fn the_provider_lists_the_presets_by_name_in_order() {
        let names: Vec<String> = listed(&PRESETS)
            .into_iter()
            .flatten()
            .map(|name| name.to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["Quiet", "Loud"]);
    }

    #[test]
    fn a_preset_s_load_key_is_its_name_wherever_it_is_listed() {
        for (index, name) in listed(&PRESETS).into_iter().flatten().enumerate() {
            assert_eq!(preset_index(&PRESETS, Some(&name)), Some(index));
        }
        // A preset added before it leaves a kept key naming the same preset.
        const REORDERED: [Preset; 3] = [
            Preset::new("Wide", &[]),
            Preset::new("Loud", &[]),
            Preset::new("Quiet", &[]),
        ];
        assert_eq!(preset_index(&REORDERED, Some(c"Loud")), Some(1));
        assert_eq!(preset_index(&PRESETS, Some(c"1")), None);
        assert_eq!(preset_index(&PRESETS, Some(c"loud")), None);
        assert_eq!(preset_index(&PRESETS, None), None);
    }

    #[test]
    fn a_preset_whose_bytes_the_plugin_refuses_is_not_loaded() {
        use crate::testing::{Remote, with_main_thread};

        with_main_thread::<Remote, _>(|main_thread| {
            let parameters = &main_thread.shared.instance.parameters;
            assert!(
                main_thread
                    .load_from_location(Location::Plugin, Some(c"Newer"))
                    .is_err()
            );
            assert_eq!(parameters.plain(0usize), 0.0);
            assert!(
                main_thread
                    .load_from_location(Location::Plugin, Some(c"Plain"))
                    .is_ok()
            );
            assert_eq!(parameters.plain(0usize), 0.25);
        });
    }
}
