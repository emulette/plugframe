//! The host's state streams: reading and writing a whole state, and what the host keeps it for.
//!
//! A host says so in the stream's attributes. A state type decides alone where there is one: `Project` for a project,
//! `Default` or `TrackPreset` for a preset. Cubase gives a .vstpreset's stream none, as it loads and saves one from the
//! plug-in's header, but the file's path, which the SDK defines as that of the preset a stream comes from: a stream with
//! a path and no state type is a preset's. What the file is called is not looked at, neither the path's extension nor
//! the file's name (`kFileName`, `getFileName`), as a name alone does not say what it is of.
//!
//! A host that says so as it saves a preset may give the state back in a stream that says nothing, so a preset's state
//! ends in a mark of its own (`marked`). A state without one, in a stream that says nothing, is a project's, unless
//! REAPER, which gives no attributes, says otherwise as it restores one (`reaper`).

use std::ffi::{CStr, c_void};

use plugframe::{StateKind, state};
use vst3::ComRef;
use vst3::Steinberg::Vst::PresetAttributes::{kFilePathStringType, kStateType};
use vst3::Steinberg::Vst::StateType::{kDefault, kTrackPreset};
use vst3::Steinberg::Vst::{IStreamAttributes, IStreamAttributesTrait};
use vst3::Steinberg::{IBStream, IBStreamTrait, kResultOk, tresult};

use super::strings;

/// What the host keeps the state in `stream` for, as its attributes say; `None` for a stream that says nothing.
pub(super) fn kind(stream: ComRef<'_, IBStream>) -> Option<StateKind> {
    let attributes = stream.cast::<IStreamAttributes>()?;
    // SAFETY: the stream's attributes live while the stream does, which is for the host's call.
    let list = unsafe { ComRef::from_raw(attributes.getAttributes()) }?;
    let given = |key| strings::text(&list, key).filter(|text| !text.is_empty());
    let Some(state_type) = given(kStateType) else {
        return given(kFilePathStringType).map(|_| StateKind::Preset);
    };
    // SAFETY: the SDK's state types are nul-terminated constants.
    let preset_types = unsafe { [CStr::from_ptr(kDefault), CStr::from_ptr(kTrackPreset)] };
    let preset = preset_types
        .iter()
        .any(|preset| preset.to_bytes() == state_type.as_bytes());
    Some(if preset {
        StateKind::Preset
    } else {
        StateKind::Project
    })
}

/// What a preset's state ends in, past the bytes the state's format counts, which every version of plugframe leaves
/// aside as it reads a state.
const PRESET_MARK: &[u8] = b"PFSTpreset";

/// `state`, as plugframe saved it for `kind`, with the mark of a preset's where it is one.
pub(super) fn marked(mut state: Vec<u8>, kind: StateKind) -> Vec<u8> {
    if kind == StateKind::Preset {
        state.extend_from_slice(PRESET_MARK);
    }
    state
}

/// The state in `bytes` without the mark, and what the mark says it was saved for; `None` for a state without one.
pub(super) fn unmarked(bytes: &[u8]) -> (&[u8], Option<StateKind>) {
    match bytes.strip_suffix(PRESET_MARK) {
        // The plugin's own bytes may end as the mark does, as those of a plugin that keeps another's state: the state
        // is whole without a mark alone.
        Some(state) if state::decode(state).is_ok() => (state, Some(StateKind::Preset)),
        _ => (bytes, None),
    }
}

/// How much of the host's stream one read asks for: few reads for a state of megabytes, in a buffer small enough to make
/// once for each state read.
const READ_CHUNK_BYTES: usize = 64 * 1024;

/// The most bytes a state read takes: what `write_all` writes at most, past which a stream holds no state plugframe
/// saved and would only take memory.
const STATE_BYTES_MAX: usize = i32::MAX as usize;

/// The bytes from the stream's position to its end; `None` for more than a state holds. The end is the first read
/// that returns fewer bytes than asked for, whatever result it gives with them: some hosts answer a read at the end
/// with an error. A state cut short by a real error fails to decode.
pub(super) fn read_all(stream: ComRef<'_, IBStream>) -> Option<Vec<u8>> {
    read_at_most(stream, STATE_BYTES_MAX)
}

/// The bytes from the stream's position to its end, as `read_all` reads them; `None` for more than `most`.
fn read_at_most(stream: ComRef<'_, IBStream>, most: usize) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut chunk = vec![0u8; READ_CHUNK_BYTES];
    loop {
        let mut read = 0;
        // SAFETY: `chunk` is writable for the length passed, and `read` outlives the call.
        unsafe {
            stream.read(
                chunk.as_mut_ptr().cast::<c_void>(),
                chunk.len() as i32,
                &mut read,
            )
        };
        let read = (read.max(0) as usize).min(chunk.len());
        if bytes.len() + read > most {
            log::error!(
                "the state is not restored: the host's stream holds 2 GiB or more, which no VST3 state saved"
            );
            return None;
        }
        bytes.extend_from_slice(&chunk[..read]);
        if read < chunk.len() {
            return Some(bytes);
        }
    }
}

/// Writes all of `bytes` at the stream's position; `kResultFalse` for bytes a stream's write does not take, 2 GiB or
/// more.
pub(super) fn write_all(stream: ComRef<'_, IBStream>, bytes: &[u8]) -> tresult {
    let Ok(length) = i32::try_from(bytes.len()) else {
        log::error!(
            "the state is not saved: it is 2 GiB or more, which a VST3 stream does not take"
        );
        return vst3::Steinberg::kResultFalse;
    };
    let mut written = 0;
    // SAFETY: `bytes` is readable for the length passed; the host only reads from it.
    let result = unsafe {
        stream.write(
            bytes.as_ptr().cast_mut().cast::<c_void>(),
            length,
            &mut written,
        )
    };
    if result != kResultOk || written != length {
        return vst3::Steinberg::kResultFalse;
    }
    kResultOk
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::{Cell, RefCell};
    use std::ffi::c_void;

    use plugframe::{Block, Parameter, Parameters, Plugin, PluginError, Processor, Range, Setup};
    use vst3::Steinberg::Vst::IAttributeList_::AttrID;
    use vst3::Steinberg::Vst::PresetAttributes::kFileName;
    use vst3::Steinberg::Vst::{IAttributeList, IComponentTrait, String128};
    use vst3::Steinberg::{int32, int64, kResultFalse};
    use vst3::{Class, ComWrapper};

    use super::*;
    use crate::Vst3Plugin;
    use crate::component::Component;
    use crate::track::tests::Attributes;

    /// A host's stream in memory, with attributes.
    pub(crate) struct Stream {
        bytes: RefCell<Vec<u8>>,
        at: Cell<usize>,
        attributes: vst3::ComPtr<IAttributeList>,
    }

    impl Stream {
        /// A stream holding `bytes`, whose attributes give `state_type`, as the host passes it.
        pub(crate) fn host(
            state_type: Option<&'static str>,
            bytes: Vec<u8>,
        ) -> vst3::ComPtr<IBStream> {
            Self::with_texts(
                state_type
                    .map(|state_type| (kStateType, state_type))
                    .into_iter()
                    .collect(),
                bytes,
            )
        }

        /// A stream holding `bytes`, whose attributes give `texts`, by key, as the host passes it.
        fn with_texts(
            texts: Vec<(AttrID, &'static str)>,
            bytes: Vec<u8>,
        ) -> vst3::ComPtr<IBStream> {
            let attributes = ComWrapper::new(Attributes::of_texts(texts))
                .to_com_ptr::<IAttributeList>()
                .expect("the class implements the interface it is cast to");
            ComWrapper::new(Stream {
                bytes: RefCell::new(bytes),
                at: Cell::new(0),
                attributes,
            })
            .to_com_ptr::<IBStream>()
            .expect("the class implements the interface it is cast to")
        }
    }

    impl Class for Stream {
        type Interfaces = (IBStream, IStreamAttributes);
    }

    impl IBStreamTrait for Stream {
        unsafe fn read(&self, buffer: *mut c_void, wanted: int32, read: *mut int32) -> tresult {
            let bytes = self.bytes.borrow();
            let from = self.at.get();
            let count = (wanted.max(0) as usize).min(bytes.len() - from);
            // SAFETY: the caller passes `wanted` writable bytes and a writable count.
            unsafe {
                std::ptr::copy_nonoverlapping(bytes[from..].as_ptr(), buffer.cast(), count);
                *read = count as int32;
            }
            self.at.set(from + count);
            kResultOk
        }

        unsafe fn write(&self, buffer: *mut c_void, count: int32, written: *mut int32) -> tresult {
            // SAFETY: the caller passes `count` readable bytes and a writable count.
            unsafe {
                let given = std::slice::from_raw_parts(buffer.cast::<u8>(), count as usize);
                self.bytes.borrow_mut().extend_from_slice(given);
                *written = count;
            }
            kResultOk
        }

        unsafe fn seek(&self, _pos: int64, _mode: int32, _result: *mut int64) -> tresult {
            kResultFalse
        }

        unsafe fn tell(&self, _pos: *mut int64) -> tresult {
            kResultFalse
        }
    }

    impl IStreamAttributesTrait for Stream {
        unsafe fn getFileName(&self, _name: *mut String128) -> tresult {
            kResultFalse
        }

        unsafe fn getAttributes(&self) -> *mut IAttributeList {
            self.attributes.as_ptr()
        }
    }

    const LIST: [Parameter; 2] = [
        Parameter::new("drive", "Drive", Range::Toggle, 0.0),
        Parameter::new("curve", "Curve", Range::Toggle, 0.0).excluded_from_presets(),
    ];

    pub(crate) struct Passing;

    impl Processor for Passing {
        fn process(&mut self, _block: &mut Block<'_, '_>) {}

        fn reset(&mut self) {}
    }

    /// A drive, and a curve presets leave out.
    pub(crate) struct Kinds;

    impl Plugin for Kinds {
        const NAME: &'static str = "Kinds";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &LIST;
        type Processor = Passing;

        fn new() -> Self {
            Kinds
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }
    }

    impl Vst3Plugin for Kinds {
        const CLASS_ID: [u32; 4] = [5, 6, 7, 8];
        const SUBCATEGORIES: &'static str = "Fx";
    }

    #[test]
    fn a_stream_longer_than_a_state_is_not_read() {
        let bytes: Vec<u8> = (0..=u8::MAX).cycle().take(3 * READ_CHUNK_BYTES).collect();
        let read = |most| read_at_most(Stream::host(None, bytes.clone()).as_com_ref(), most);
        assert_eq!(read(bytes.len()).as_deref(), Some(bytes.as_slice()));
        assert_eq!(read(bytes.len() - 1), None);
        assert_eq!(read(READ_CHUNK_BYTES), None, "a full chunk at the most");
    }

    #[test]
    fn a_stream_s_state_type_says_whether_it_is_a_preset() {
        let kind_of = |state_type| kind(Stream::host(state_type, Vec::new()).as_com_ref());
        assert_eq!(kind_of(Some("Project")), Some(StateKind::Project));
        assert_eq!(kind_of(Some("Default")), Some(StateKind::Preset));
        assert_eq!(kind_of(Some("TrackPreset")), Some(StateKind::Preset));
        assert_eq!(kind_of(None), None, "a host that does not say");
    }

    #[test]
    fn a_stream_with_a_file_s_path_and_no_state_type_is_a_preset_s() {
        let kind_of = |texts| kind(Stream::with_texts(texts, Vec::new()).as_com_ref());
        const PATH: &str = "/Presets/Warm.vstpreset";
        assert_eq!(
            kind_of(vec![(kFilePathStringType, PATH)]),
            Some(StateKind::Preset)
        );
        // Longer than the 128 units of the SDK's other strings.
        let long = String::leak(format!("/{}/Warm.vstpreset", "folder/".repeat(40)));
        assert_eq!(
            kind_of(vec![(kFilePathStringType, long)]),
            Some(StateKind::Preset)
        );
        assert_eq!(
            kind_of(vec![(kStateType, "Project"), (kFilePathStringType, PATH)]),
            Some(StateKind::Project)
        );
        assert_eq!(kind_of(vec![(kFilePathStringType, "")]), None);
        assert_eq!(kind_of(vec![(kFileName, "Warm.vstpreset")]), None);
    }

    #[test]
    fn a_preset_s_state_leaves_out_what_presets_do_and_a_project_s_keeps_it() {
        let component = Component::<Kinds>::new();
        let parameters = &component.shared.instance.parameters;
        let save = |state_type| {
            let stream = Stream::host(state_type, Vec::new());
            // SAFETY: the stream lives for the call.
            assert_eq!(unsafe { component.getState(stream.as_ptr()) }, kResultOk);
            stream
        };
        let restore = |stream: &vst3::ComPtr<IBStream>| {
            // SAFETY: as above.
            assert_eq!(unsafe { component.setState(stream.as_ptr()) }, kResultOk);
        };
        parameters.set_plain(0usize, 1.0);
        parameters.set_plain(1usize, 1.0);
        let preset = save(Some("Default"));
        let project = save(Some("Project"));
        parameters.set_plain(0usize, 0.0);
        parameters.set_plain(1usize, 0.0);
        let read_from = |stream: vst3::ComPtr<IBStream>, state_type| {
            Stream::host(
                state_type,
                read_all(stream.as_com_ref()).expect("a test state is shorter than a state holds"),
            )
        };
        restore(&read_from(preset, Some("Default")));
        assert_eq!(
            (parameters.plain(0usize), parameters.plain(1usize)),
            (1.0, 0.0)
        );
        restore(&read_from(project, Some("Project")));
        assert_eq!(
            (parameters.plain(0usize), parameters.plain(1usize)),
            (1.0, 1.0)
        );
    }

    #[test]
    fn a_state_saved_for_a_preset_is_one_in_a_stream_that_says_nothing_too() {
        let component = Component::<Kinds>::new();
        let parameters = &component.shared.instance.parameters;
        let save = |state_type| {
            let stream = Stream::host(state_type, Vec::new());
            // SAFETY: the stream lives for the call.
            assert_eq!(unsafe { component.getState(stream.as_ptr()) }, kResultOk);
            read_all(stream.as_com_ref()).expect("a test state is shorter than a state holds")
        };
        parameters.set_plain(0usize, 1.0);
        let presets = [Some("Default"), Some("TrackPreset")].map(save);
        let projects = [Some("Project"), None].map(save);
        let restored = |state_type, state: &[u8]| {
            parameters.set_plain(0usize, 0.0);
            parameters.set_plain(1usize, 1.0);
            let stream = Stream::host(state_type, state.to_vec());
            // SAFETY: as above.
            assert_eq!(unsafe { component.setState(stream.as_ptr()) }, kResultOk);
            (parameters.plain(0usize), parameters.plain(1usize))
        };
        for preset in &presets {
            assert_eq!(restored(None, preset), (1.0, 1.0));
            assert_eq!(
                restored(Some("Project"), preset),
                (1.0, 0.0),
                "the host's own word stands before the state's"
            );
        }
        for project in &projects {
            assert_eq!(restored(None, project), (1.0, 0.0));
        }
    }

    #[test]
    fn a_preset_s_mark_is_left_aside_as_the_state_is_read_and_a_project_s_state_has_none() {
        let component = Component::<Kinds>::new();
        for kind in [StateKind::Project, StateKind::Preset, StateKind::Duplicate] {
            let saved = component.shared.instance.save(kind);
            let given = marked(saved.clone(), kind);
            assert_eq!(state::decode(&given), state::decode(&saved), "{kind:?}");
            let preset = kind == StateKind::Preset;
            assert_eq!(given == saved, !preset, "{kind:?}");
            assert_eq!(
                unmarked(&given),
                (saved.as_slice(), preset.then_some(StateKind::Preset))
            );
        }
    }

    #[test]
    fn a_plugin_s_own_bytes_that_end_as_a_preset_s_mark_are_no_mark() {
        let instance = &Component::<Kinds>::new().shared.instance;
        let inner = marked(instance.save(StateKind::Preset), StateKind::Preset);
        let outer = state::encode(&instance.parameters, &inner, StateKind::Project);
        assert!(outer.ends_with(PRESET_MARK));
        assert_eq!(unmarked(&outer), (outer.as_slice(), None));
    }
}
