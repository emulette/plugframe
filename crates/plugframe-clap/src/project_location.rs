//! CLAP's draft extension `project-location`, through which a host tells where in its project the plugin is
//! (`Plugin::set_project`). clack and clap-sys have it not: its table is declared here, by CLAP's names.
//!
//! `hot_reload/gen_extensions.py` reads the declarations here.

use std::ffi::{CStr, c_char};
use std::slice;

use clack_plugin::extensions::prelude::*;
use clap_sys::color::clap_color;
use clap_sys::string_sizes::{CLAP_NAME_SIZE, CLAP_PATH_SIZE};
use plugframe::{Project, ProjectElement, ProjectElementKind, ProjectTrackKind, panics};

use crate::ClapPlugin;
use crate::plugin::Clap;

/// The extension's id.
pub(crate) const CLAP_EXT_PROJECT_LOCATION: &CStr = c"clap.project-location/2";

/// The kinds of element.
const CLAP_PROJECT_LOCATION_PROJECT: u32 = 1;
const CLAP_PROJECT_LOCATION_TRACK_GROUP: u32 = 2;
const CLAP_PROJECT_LOCATION_TRACK: u32 = 3;
const CLAP_PROJECT_LOCATION_DEVICE: u32 = 4;
const CLAP_PROJECT_LOCATION_NESTED_DEVICE_CHAIN: u32 = 5;

/// The kinds of track.
const CLAP_PROJECT_LOCATION_INSTRUMENT_TRACK: u32 = 1;
const CLAP_PROJECT_LOCATION_AUDIO_TRACK: u32 = 2;
const CLAP_PROJECT_LOCATION_HYBRID_TRACK: u32 = 3;
const CLAP_PROJECT_LOCATION_RETURN_TRACK: u32 = 4;
const CLAP_PROJECT_LOCATION_MASTER_TRACK: u32 = 5;

/// The flag of an element whose `index` counts.
const CLAP_PROJECT_LOCATION_HAS_INDEX: u64 = 1 << 0;
/// The flag of an element whose `color` counts.
const CLAP_PROJECT_LOCATION_HAS_COLOR: u64 = 1 << 1;

/// The most elements taken of a location: deeper than any host nests, so that a wrong count is not walked.
const ELEMENTS_MAX: u32 = 64;

/// An element of the path from the project to the plugin.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct clap_project_location_element {
    /// Which of `index` and `color` count.
    pub(crate) flags: u64,
    /// What it is.
    pub(crate) kind: u32,
    /// What a track holds.
    pub(crate) track_kind: u32,
    /// Its place in the element before.
    pub(crate) index: u32,
    /// The host's identifier of it.
    pub(crate) id: [c_char; CLAP_PATH_SIZE],
    /// Its name.
    pub(crate) name: [c_char; CLAP_NAME_SIZE],
    /// Its colour.
    pub(crate) color: clap_color,
}

/// The extension's table.
#[repr(C)]
pub(crate) struct clap_plugin_project_location {
    /// On the main thread: the plugin is at the end of `path`, `num_elements` long, the project first.
    pub(crate) set: Option<
        unsafe extern "C" fn(
            plugin: *const clap_plugin,
            path: *const clap_project_location_element,
            num_elements: u32,
        ),
    >,
}

/// The elements a host gives, the first `ELEMENTS_MAX` of them; none for a null `path`.
///
/// # Safety
///
/// `path` is null or holds `num_elements` elements, for `'a`.
pub(crate) unsafe fn elements<'a>(
    path: *const clap_project_location_element,
    num_elements: u32,
) -> &'a [clap_project_location_element] {
    if path.is_null() {
        return &[];
    }
    // SAFETY: the caller passes at least as many elements.
    unsafe { slice::from_raw_parts(path, num_elements.min(ELEMENTS_MAX) as usize) }
}

/// The text of a field of fixed size, up to its nul or the field's end; `None` for an empty one.
fn text(field: &[c_char]) -> Option<String> {
    let bytes: Vec<u8> = field
        .iter()
        .take_while(|&&unit| unit != 0)
        .map(|&unit| unit as u8)
        .collect();
    (!bytes.is_empty()).then(|| String::from_utf8_lossy(&bytes).into_owned())
}

/// `element` as plugframe has it; `None` for one of a kind it does not know.
fn element(element: &clap_project_location_element) -> Option<ProjectElement> {
    let kind = match element.kind {
        CLAP_PROJECT_LOCATION_PROJECT => ProjectElementKind::Project,
        CLAP_PROJECT_LOCATION_TRACK_GROUP => ProjectElementKind::TrackGroup,
        CLAP_PROJECT_LOCATION_TRACK => ProjectElementKind::Track,
        CLAP_PROJECT_LOCATION_DEVICE => ProjectElementKind::Device,
        CLAP_PROJECT_LOCATION_NESTED_DEVICE_CHAIN => ProjectElementKind::DeviceChain,
        _ => return None,
    };
    let has = |flag| element.flags & flag != 0;
    let mut told = ProjectElement::new(kind);
    told.index = has(CLAP_PROJECT_LOCATION_HAS_INDEX).then_some(element.index);
    told.id = text(&element.id);
    told.name = text(&element.name);
    told.color = has(CLAP_PROJECT_LOCATION_HAS_COLOR).then(|| {
        let color = &element.color;
        [color.red, color.green, color.blue, color.alpha]
    });
    if kind == ProjectElementKind::Track {
        told.track = match element.track_kind {
            CLAP_PROJECT_LOCATION_INSTRUMENT_TRACK => Some(ProjectTrackKind::Instrument),
            CLAP_PROJECT_LOCATION_AUDIO_TRACK => Some(ProjectTrackKind::Audio),
            CLAP_PROJECT_LOCATION_HYBRID_TRACK => Some(ProjectTrackKind::Hybrid),
            CLAP_PROJECT_LOCATION_RETURN_TRACK => Some(ProjectTrackKind::Return),
            CLAP_PROJECT_LOCATION_MASTER_TRACK => Some(ProjectTrackKind::Master),
            _ => None,
        };
    }
    Some(told)
}

/// The extension, as clack registers it.
#[derive(Clone, Copy)]
pub(crate) struct PluginProjectLocation;

// SAFETY: the extension's table is `clap_plugin_project_location`, as CLAP's header has it.
unsafe impl Extension for PluginProjectLocation {
    const IDENTIFIERS: &[&CStr] = &[CLAP_EXT_PROJECT_LOCATION];
    type ExtensionSide = PluginExtensionSide;

    unsafe fn from_raw(_raw: RawExtension<Self::ExtensionSide>) -> Self {
        Self
    }
}

// SAFETY: the table is the extension's, with a function of the type it names.
unsafe impl<P: ClapPlugin> ExtensionImplementation<Clap<P>> for PluginProjectLocation {
    const IMPLEMENTATION: RawExtensionImplementation =
        RawExtensionImplementation::new(&clap_plugin_project_location {
            set: Some(set::<P>),
        });
}

/// # Safety
///
/// `plugin` is null or a plugin of `P` clack made, not destroyed, and this its main thread; `path` is null or holds
/// `num_elements` elements.
unsafe extern "C" fn set<P: ClapPlugin>(
    plugin: *const clap_plugin,
    path: *const clap_project_location_element,
    num_elements: u32,
) {
    // SAFETY: as the caller says.
    let path = unsafe { elements(path, num_elements) };
    let mut project = Project::default();
    project.location = path.iter().filter_map(element).collect();
    // SAFETY: as the caller says.
    unsafe {
        PluginWrapper::<Clap<P>>::handle(plugin, |plugin| {
            panics::caught((), || {
                plugin.shared().instance.plugin.set_project(&project);
            });
            Ok(())
        });
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::ptr;

    use plugframe::{Parameter, Parameters, Plugin, PluginError, Setup};

    use super::*;
    use crate::testing::{GAIN, HOST, Passing, with_initialized};

    thread_local! {
        /// What each `Located` of the test's thread was told, in order.
        static TOLD: RefCell<Vec<Project>> = const { RefCell::new(Vec::new()) };
    }

    struct Located;

    impl Plugin for Located {
        const NAME: &'static str = "Located";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &GAIN;
        type Processor = Passing;

        fn new() -> Self {
            Located
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }

        fn set_project(&self, project: &Project) {
            TOLD.with_borrow_mut(|told| told.push(project.clone()));
        }
    }

    impl ClapPlugin for Located {
        const ID: &'static str = "dev.plugframe.test.located";
        const DESCRIPTION: &'static str = "";
        const FEATURES: &'static [&'static CStr] = &[];
    }

    /// `text` in a field of fixed size, cut where it has no room, then without a nul.
    fn field<const N: usize>(text: &str) -> [c_char; N] {
        let mut field = [0; N];
        for (unit, byte) in field.iter_mut().zip(text.bytes()) {
            *unit = byte as c_char;
        }
        field
    }

    /// An element of `kind` named `name`, with neither index nor colour, though the fields hold some.
    fn named(kind: u32, name: &str) -> clap_project_location_element {
        clap_project_location_element {
            flags: 0,
            kind,
            track_kind: CLAP_PROJECT_LOCATION_RETURN_TRACK,
            index: 7,
            id: field(""),
            name: field(name),
            color: clap_color {
                alpha: 255,
                red: 200,
                green: 30,
                blue: 10,
            },
        }
    }

    /// What a `Located` is told as the host sets each of `paths`, an array and the count the host gives for it.
    fn told(paths: &[(*const clap_project_location_element, u32)]) -> Vec<Project> {
        TOLD.take();
        with_initialized::<Located, _>(&HOST, |plugin| {
            // SAFETY: clack's function of the plugin it made, on the test's thread, its main thread; the id is
            // nul-terminated, and the table the extension's.
            let set = unsafe {
                (*plugin).get_extension.expect("the test panics")(
                    plugin,
                    CLAP_EXT_PROJECT_LOCATION.as_ptr(),
                )
                .cast::<clap_plugin_project_location>()
                .as_ref()
            }
            .and_then(|table| table.set)
            .expect("every plugin offers the extension");
            for &(path, count) in paths {
                // SAFETY: as above, each path of as many elements as are read of it.
                unsafe { set(plugin, path, count) };
            }
        });
        TOLD.take()
    }

    #[test]
    fn a_host_s_path_reaches_the_plugin_but_for_elements_of_an_unknown_kind() {
        let mut track = named(CLAP_PROJECT_LOCATION_TRACK, "Vocals");
        track.flags = CLAP_PROJECT_LOCATION_HAS_INDEX | CLAP_PROJECT_LOCATION_HAS_COLOR;
        track.id = field("track-7");
        let path = [
            named(CLAP_PROJECT_LOCATION_PROJECT, "Song"),
            named(99, "Folder"),
            track,
            named(CLAP_PROJECT_LOCATION_DEVICE, ""),
        ];
        let told = told(&[(path.as_ptr(), 4), (ptr::null(), 4)]);

        let mut song = ProjectElement::new(ProjectElementKind::Project);
        song.name = Some("Song".to_owned());
        let mut vocals = ProjectElement::new(ProjectElementKind::Track);
        vocals.index = Some(7);
        vocals.id = Some("track-7".to_owned());
        vocals.name = Some("Vocals".to_owned());
        vocals.color = Some([200, 30, 10, 255]);
        vocals.track = Some(ProjectTrackKind::Return);
        let device = ProjectElement::new(ProjectElementKind::Device);
        let mut placed = Project::default();
        placed.location = vec![song, vocals, device];
        assert_eq!(told, [placed, Project::default()]);
    }

    #[test]
    fn a_text_without_a_nul_ends_with_its_field_and_a_count_too_high_is_cut() {
        let long = "n".repeat(CLAP_NAME_SIZE + 1);
        let path = [named(CLAP_PROJECT_LOCATION_NESTED_DEVICE_CHAIN, &long); ELEMENTS_MAX as usize];
        let told = told(&[(path.as_ptr(), u32::MAX)]);
        let location = &told[0].location;
        assert_eq!(location.len(), path.len());
        assert_eq!(
            location[0].name.as_ref().map(String::len),
            Some(CLAP_NAME_SIZE)
        );
    }
}
