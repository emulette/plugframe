//! The factory presets as CLAP hosts see them: a preset-discovery factory beside the plugin factory, whose one provider
//! lists the presets inside the plugin, each by its name with its id as its load key, which stays the preset's as
//! presets are added, reordered or renamed, and the preset-load extension, which loads one by that key on the main
//! thread, as the editor's choice does, and asks the host to read the values again. A key that is no preset's id is
//! taken as a name, as plugframe 0.2 keyed its presets, so that a session saved then opens the same preset. A host
//! with its own preset-load extension is told the preset loaded, or why it did not: no preset at that location has
//! that key, or the plugin refused its state. A preset's creator, description and tags reach the host with it, each part
//! of a tag as a feature. A plugin without factory presets has no preset-discovery factory.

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
use plugframe::{Preset, PresetTag};

use crate::ClapPlugin;
use crate::errors::PresetError;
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
        #[cfg(target_os = "linux")]
        plugframe::wrapper::pin();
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
                    .map_err(|_| PresetError::LocationRefused)?;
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
            id: CString::new(P::ID).map_err(|_| PresetError::TextNul)?,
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
        for preset in listed(P::PRESETS)? {
            let receiver = receiver
                .begin_preset(Some(&preset.name), Some(&preset.key))
                .map_err(|_| PresetError::PresetRefused)?
                .add_plugin_id(UniversalPluginId::clap(&self.id))
                .set_flags(Flags::IS_FACTORY_CONTENT);
            if !preset.creator.is_empty() {
                receiver.add_creator(&preset.creator);
            }
            if !preset.description.is_empty() {
                receiver.set_description(&preset.description);
            }
            for feature in &preset.features {
                receiver.add_feature(feature);
            }
        }
        Ok(())
    }
}

/// A preset as the provider lists it.
#[derive(Debug, PartialEq)]
struct Listed {
    name: CString,
    /// Its load key, its id.
    key: CString,
    /// Who made it; empty where it does not say.
    creator: CString,
    /// What it is for; empty where it does not say.
    description: CString,
    features: Vec<CString>,
}

/// Each preset of `presets`, in order, as the provider lists them; no two share a name or a load key.
fn listed(presets: &[Preset]) -> Result<Vec<Listed>, PresetError> {
    let text = |text: &str| CString::new(text).map_err(|_| PresetError::TextNul);
    presets
        .iter()
        .map(|preset| {
            Ok(Listed {
                name: text(preset.name())?,
                key: text(preset.id())?,
                creator: text(preset.creator())?,
                description: text(preset.description())?,
                features: features(preset.tags())
                    .iter()
                    .map(|feature| text(feature))
                    .collect::<Result<_, _>>()?,
            })
        })
        .collect()
}

/// The features of a preset with `tags`: each part between the bars by itself, in lower case as CLAP's own features
/// are, none twice.
fn features(tags: &[PresetTag]) -> Vec<String> {
    let mut features = Vec::new();
    for tag in tags {
        let text = match tag {
            PresetTag::Instrument(text) | PresetTag::Style(text) | PresetTag::Character(text) => {
                text
            }
            // A kind of tag this adapter does not know.
            _ => continue,
        };
        for part in text.split('|').map(str::to_lowercase) {
            if !part.is_empty() && !features.contains(&part) {
                features.push(part);
            }
        }
    }
    features
}

/// The index of the preset of `presets` whose id `load_key` is, or else whose name it is.
fn preset_index(presets: &[Preset], load_key: Option<&CStr>) -> Option<usize> {
    let key = load_key?.to_str().ok()?;
    presets
        .iter()
        .position(|preset| preset.id() == key)
        .or_else(|| presets.iter().position(|preset| preset.name() == key))
}

impl<P: ClapPlugin> PluginPresetLoadImpl for MainThread<'_, P> {
    /// Loads the preset, and tells a host with the preset-load extension that it did, or why it did not.
    fn load_from_location(
        &self,
        location: Location,
        load_key: Option<&CStr>,
    ) -> Result<(), PluginError> {
        let loaded = self.load_preset(location, load_key);
        if let Some(preset_load) = self.host.get_extension::<HostPresetLoad>() {
            match &loaded {
                Ok(()) => preset_load.loaded(&self.host, location, load_key),
                Err(error) => {
                    let message = CString::new(error.to_string()).ok();
                    preset_load.on_error(&self.host, location, load_key, 0, message.as_deref());
                }
            }
        }
        Ok(loaded?)
    }
}

impl<P: ClapPlugin> MainThread<'_, P> {
    /// Loads the factory preset at `location` that `load_key` names; why not where there is none or the plugin refuses
    /// its state.
    fn load_preset(&self, location: Location, load_key: Option<&CStr>) -> Result<(), PresetError> {
        let index = match location {
            Location::Plugin => preset_index(P::PRESETS, load_key),
            Location::File { .. } => None,
        }
        .ok_or(PresetError::Unknown)?;
        if !self.shared.instance.apply_preset(index) {
            return Err(PresetError::StateRefused);
        }
        self.values_changed();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRESETS: [Preset; 2] = [
        Preset::new("quiet", "Quiet", &[]),
        Preset::new("loud", "Loud", &[]),
    ];

    #[test]
    fn the_provider_lists_the_presets_in_order_with_what_each_says_of_itself() {
        const DESCRIBED: [Preset; 2] = [
            PRESETS[0]
                .with_creator("Ann")
                .with_description("For a bass that plays along")
                .with_tags(&[
                    PresetTag::Instrument("Bass|E. Bass"),
                    PresetTag::Style("Jazz"),
                    PresetTag::Character("Soft"),
                    PresetTag::Character("Bass"),
                ]),
            PRESETS[1],
        ];
        assert_eq!(
            listed(&DESCRIBED).ok(),
            Some(vec![
                Listed {
                    name: c"Quiet".to_owned(),
                    key: c"quiet".to_owned(),
                    creator: c"Ann".to_owned(),
                    description: c"For a bass that plays along".to_owned(),
                    features: [c"bass", c"e. bass", c"jazz", c"soft"]
                        .map(CStr::to_owned)
                        .to_vec(),
                },
                Listed {
                    name: c"Loud".to_owned(),
                    key: c"loud".to_owned(),
                    creator: CString::default(),
                    description: CString::default(),
                    features: Vec::new(),
                },
            ])
        );
    }

    #[test]
    fn a_preset_s_load_key_is_its_id_wherever_it_is_listed_and_whatever_its_name() {
        for (index, Listed { key, .. }) in listed(&PRESETS).into_iter().flatten().enumerate() {
            assert_eq!(preset_index(&PRESETS, Some(&key)), Some(index));
        }
        // A preset added before it, and another name, leave a kept key naming the same preset.
        const LATER: [Preset; 3] = [
            Preset::new("wide", "Wide", &[]),
            Preset::new("loud", "Laut", &[]),
            Preset::new("quiet", "Leise", &[]),
        ];
        assert_eq!(preset_index(&LATER, Some(c"loud")), Some(1));
        assert_eq!(preset_index(&PRESETS, Some(c"1")), None);
        assert_eq!(preset_index(&PRESETS, None), None);
    }

    #[test]
    fn a_load_key_that_is_no_id_names_the_preset_of_that_name() {
        // plugframe 0.2 keyed a preset by its name, which a session saved then keeps.
        assert_eq!(preset_index(&PRESETS, Some(c"Loud")), Some(1));
        assert_eq!(preset_index(&PRESETS, Some(c"LOUD")), None);
        // An id comes first, whichever preset's name the key is.
        const CROSSED: [Preset; 2] = [
            Preset::new("loud", "Quiet", &[]),
            Preset::new("Loud", "Loud", &[]),
        ];
        assert_eq!(preset_index(&CROSSED, Some(c"Loud")), Some(1));
        assert_eq!(preset_index(&CROSSED, Some(c"Quiet")), Some(0));
    }

    mod host {
        use std::ffi::{c_char, c_void};
        use std::ptr::NonNull;
        use std::sync::Mutex;

        use clack_plugin::entry::DefaultPluginFactory as _;
        use clack_plugin::host::{HostMainThreadHandle, HostSharedHandle};
        use clap_sys::ext::preset_load::{CLAP_EXT_PRESET_LOAD, clap_host_preset_load};
        use clap_sys::factory::preset_discovery::{
            CLAP_PRESET_DISCOVERY_LOCATION_FILE, CLAP_PRESET_DISCOVERY_LOCATION_PLUGIN,
            clap_preset_discovery_location_kind,
        };
        use clap_sys::host::clap_host;

        use super::*;
        use crate::testing::BARE_HOST;
        use crate::testing::Remote;

        /// What the host was told of a load: its location's kind and path, its load key, and the error's code and
        /// message, or `None` for a preset loaded.
        type Told = (u32, String, String, Option<(i32, String)>);

        static TOLD: Mutex<Vec<Told>> = Mutex::new(Vec::new());

        /// `text`, a nul-terminated string or null, as a `String`.
        ///
        /// # Safety
        ///
        /// `text` is null or a nul-terminated string.
        unsafe fn owned(text: *const c_char) -> String {
            if text.is_null() {
                return String::new();
            }
            // SAFETY: as the caller ensures.
            unsafe { CStr::from_ptr(text) }
                .to_string_lossy()
                .into_owned()
        }

        /// # Safety
        ///
        /// `location`, `load_key` and `message` are null or nul-terminated strings, as CLAP gives them.
        unsafe extern "C" fn on_error(
            _host: *const clap_host,
            kind: clap_preset_discovery_location_kind,
            location: *const c_char,
            load_key: *const c_char,
            os_error: i32,
            message: *const c_char,
        ) {
            // SAFETY: clack passes nul-terminated strings or null.
            let told = unsafe {
                (
                    kind,
                    owned(location),
                    owned(load_key),
                    Some((os_error, owned(message))),
                )
            };
            TOLD.lock().expect("the test panics").push(told);
        }

        /// # Safety
        ///
        /// `location` and `load_key` are null or nul-terminated strings, as CLAP gives them.
        unsafe extern "C" fn loaded(
            _host: *const clap_host,
            kind: clap_preset_discovery_location_kind,
            location: *const c_char,
            load_key: *const c_char,
        ) {
            // SAFETY: clack passes nul-terminated strings or null.
            let told = unsafe { (kind, owned(location), owned(load_key), None) };
            TOLD.lock().expect("the test panics").push(told);
        }

        static HOST_PRESET_LOAD: clap_host_preset_load = clap_host_preset_load {
            on_error: Some(on_error),
            loaded: Some(loaded),
        };

        /// The host's preset-load extension, and no other.
        ///
        /// # Safety
        ///
        /// `id` is a nul-terminated string, as CLAP gives an extension's id.
        unsafe extern "C" fn extension(
            _host: *const clap_host,
            id: *const c_char,
        ) -> *const c_void {
            // SAFETY: clack passes an extension's nul-terminated id.
            if unsafe { CStr::from_ptr(id) } == CLAP_EXT_PRESET_LOAD {
                std::ptr::from_ref(&HOST_PRESET_LOAD).cast()
            } else {
                std::ptr::null()
            }
        }

        extern "C" fn request(_host: *const clap_host) {}

        static HOST: clap_host = clap_host {
            get_extension: Some(extension),
            request_restart: Some(request),
            request_process: Some(request),
            request_callback: Some(request),
            ..BARE_HOST
        };

        #[test]
        fn the_host_is_told_why_a_preset_was_not_loaded() {
            let raw = NonNull::from(&HOST);
            // SAFETY: the host is a static, valid for the test.
            let shared = Clap::<Remote>::new_shared(unsafe { HostSharedHandle::from_raw(raw) })
                .expect("the test panics");
            // SAFETY: as above.
            let main_thread = Clap::<Remote>::new_main_thread(
                unsafe { HostMainThreadHandle::from_raw(raw) },
                &shared,
            )
            .expect("the test panics");
            for (location, load_key, loads) in [
                (Location::Plugin, c"newer", false),
                (Location::Plugin, c"older", false),
                (Location::File { path: c"Plain" }, c"plain", false),
                (Location::Plugin, c"plain", true),
            ] {
                assert_eq!(
                    main_thread
                        .load_from_location(location, Some(load_key))
                        .is_ok(),
                    loads
                );
            }
            let told = |kind, location: &str, load_key: &str, error: Option<PresetError>| {
                let error = error.map(|error| (0, error.to_string()));
                (kind, location.to_owned(), load_key.to_owned(), error)
            };
            let plugin = CLAP_PRESET_DISCOVERY_LOCATION_PLUGIN;
            assert_eq!(
                *TOLD.lock().expect("the test panics"),
                [
                    told(plugin, "", "newer", Some(PresetError::StateRefused)),
                    told(plugin, "", "older", Some(PresetError::Unknown)),
                    told(
                        CLAP_PRESET_DISCOVERY_LOCATION_FILE,
                        "Plain",
                        "plain",
                        Some(PresetError::Unknown)
                    ),
                    told(plugin, "", "plain", None),
                ]
            );
        }
    }
}
