//! A plugin's AU bundle opened through AudioToolbox itself, as a host opens it, for what plughost does not show: the
//! unit registered in the process from the factory of the bundle `cargo plugframe au` built, and AudioToolbox's C
//! interface, as much of it as more than one test binary uses. A test binary of its own (`harness = false`) runs its
//! tests with `run`, on the main thread, whose run loop the unit's timer needs.

use std::cell::Cell;
use std::ffi::{CString, c_char, c_void};
use std::fs;
use std::io::Write;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use crate::{Bundle, errors, path};

pub type OsStatus = i32;
pub type AudioUnit = *mut c_void;
pub type AudioComponent = *mut c_void;
pub type CfStringRef = *const c_void;
/// AudioToolbox's `AudioUnitPropertyListenerProc`.
pub type Listener = unsafe extern "C" fn(*mut c_void, AudioUnit, u32, u32, u32);
type Factory = unsafe extern "C" fn(*const ComponentDescription) -> *mut c_void;

#[repr(C)]
struct ComponentDescription {
    component_type: u32,
    sub_type: u32,
    manufacturer: u32,
    flags: u32,
    flags_mask: u32,
}

/// AudioToolbox's `AudioTimeStamp`, its SMPTE time as bytes.
#[repr(C)]
pub struct AudioTimeStamp {
    sample_time: f64,
    host_time: u64,
    rate_scalar: f64,
    word_clock_time: u64,
    smpte_time: [u8; 24],
    flags: u32,
    reserved: u32,
}

/// AudioToolbox's `AudioBufferList` of two buffers.
#[repr(C)]
pub struct StereoBuffers {
    pub count: u32,
    pub buffers: [AudioBuffer; 2],
}

/// AudioToolbox's `AudioBuffer`.
#[repr(C)]
pub struct AudioBuffer {
    pub channels: u32,
    pub bytes: u32,
    pub data: *mut c_void,
}

/// CoreMIDI's `MIDIEventList` of one packet, whose time stamp it lays out with 4-byte alignment.
#[repr(C, packed(4))]
pub struct EventList {
    pub protocol: i32,
    pub count: u32,
    pub time: u64,
    pub words: u32,
    pub data: [u32; 64],
}

/// AudioToolbox's `MusicDeviceNoteParams`, of a pitch and a velocity alone.
#[repr(C)]
struct NoteParams {
    /// How many of the values that follow there are.
    count: u32,
    pitch: f32,
    velocity: f32,
    /// `NoteParamsControlValue`s, none of them given.
    controls: [u32; 2],
}

pub const GLOBAL_SCOPE: u32 = 0;
/// AudioToolbox's `kAudioUnitProperty_ClassInfo`.
pub const CLASS_INFO: u32 = 0;
/// AudioToolbox's `kAudioUnitProperty_ClassInfoFromDocument`.
pub const CLASS_INFO_FROM_DOCUMENT: u32 = 50;
/// CoreMIDI's `kMIDIProtocol_2_0`.
pub const MIDI_2_0: i32 = 2;
/// `kCFStringEncodingUTF8`.
pub const UTF8: u32 = 0x0800_0100;
/// AudioToolbox's `kAudioTimeStampSampleTimeValid`.
const SAMPLE_TIME_VALID: u32 = 1;
/// The frames `Unit::render` renders.
const FRAMES: u32 = 512;
/// MusicDevice's `kMusicNoteEvent_Unused`, for an instrument that is the group's.
const GROUP_INSTRUMENT: u32 = 0xFFFF_FFFF;
const RTLD_NOW: i32 = 2;
/// The manufacturer's name, which a component's registered name begins with.
const MANUFACTURER: &str = "plugframe";

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioComponentRegister(
        description: *const ComponentDescription,
        name: CfStringRef,
        version: u32,
        factory: Factory,
    ) -> AudioComponent;
    pub fn AudioComponentInstanceNew(component: AudioComponent, unit: *mut AudioUnit) -> OsStatus;
    pub fn AudioComponentInstanceDispose(unit: AudioUnit) -> OsStatus;
    pub fn AudioUnitInitialize(unit: AudioUnit) -> OsStatus;
    pub fn AudioUnitUninitialize(unit: AudioUnit) -> OsStatus;
    pub fn AudioUnitAddPropertyListener(
        unit: AudioUnit,
        property: u32,
        listener: Listener,
        context: *mut c_void,
    ) -> OsStatus;
    pub fn AudioUnitGetProperty(
        unit: AudioUnit,
        property: u32,
        scope: u32,
        element: u32,
        data: *mut c_void,
        size: *mut u32,
    ) -> OsStatus;
    pub fn AudioUnitSetProperty(
        unit: AudioUnit,
        property: u32,
        scope: u32,
        element: u32,
        data: *const c_void,
        size: u32,
    ) -> OsStatus;
    pub fn AudioUnitSetParameter(
        unit: AudioUnit,
        parameter: u32,
        scope: u32,
        element: u32,
        value: f32,
        offset: u32,
    ) -> OsStatus;
    pub fn AudioUnitGetParameter(
        unit: AudioUnit,
        parameter: u32,
        scope: u32,
        element: u32,
        value: *mut f32,
    ) -> OsStatus;
    fn AudioUnitRender(
        unit: AudioUnit,
        flags: *mut u32,
        time: *const AudioTimeStamp,
        element: u32,
        frames: u32,
        buffers: *mut StereoBuffers,
    ) -> OsStatus;
    pub fn MusicDeviceMIDIEvent(
        unit: AudioUnit,
        status: u32,
        data1: u32,
        data2: u32,
        offset: u32,
    ) -> OsStatus;
    pub fn MusicDeviceMIDIEventList(
        unit: AudioUnit,
        offset: u32,
        list: *const EventList,
    ) -> OsStatus;
    fn MusicDeviceStartNote(
        unit: AudioUnit,
        instrument: u32,
        group: u32,
        note: *mut u32,
        offset: u32,
        params: *const NoteParams,
    ) -> OsStatus;
    fn MusicDeviceStopNote(unit: AudioUnit, group: u32, note: u32, offset: u32) -> OsStatus;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopDefaultMode: CfStringRef;
    fn CFRunLoopRunInMode(mode: CfStringRef, seconds: f64, after_source: u8) -> i32;
    pub fn CFStringCreateWithCString(
        allocator: *const c_void,
        text: *const c_char,
        encoding: u32,
    ) -> CfStringRef;
}

unsafe extern "C" {
    fn dlopen(path: *const c_char, mode: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    pub fn pthread_main_np() -> i32;
}

/// What `poll` gives once it is `Some`, running the main thread's run loop for 20 ms between polls, for up to 10 s;
/// `None` if it gives nothing by then. Called on the main thread.
pub fn run_main_until<T>(mut poll: impl FnMut() -> Option<T>) -> Option<T> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(polled) = poll() {
            return Some(polled);
        }
        if Instant::now() >= deadline {
            return None;
        }
        // SAFETY: on the main thread, whose run loop this is.
        unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.02, 0) };
    }
}

/// A four-character code as AudioToolbox takes it.
fn code(text: &str) -> u32 {
    text.bytes()
        .fold(0, |code, byte| (code << 8) | u32::from(byte))
}

/// An AU registered in this process, for the life of the process.
#[derive(Clone, Copy)]
pub struct Component(AudioComponent);

impl Component {
    /// The component, for AudioToolbox's calls.
    pub fn raw(self) -> AudioComponent {
        self.0
    }
}

/// `bundle`'s AU, registered in this process from the factory of the bundle `cargo plugframe au --package package`
/// built.
///
/// # Panics
///
/// If the bundle is not built, or AudioToolbox does not register its AU.
pub fn component(bundle: &Bundle, package: &str) -> Component {
    let binary = path(bundle, "component").join(format!("Contents/MacOS/{}", bundle.name));
    let binary = CString::new(binary.into_os_string().into_encoded_bytes())
        .expect("the AU bundle's path has no nul");
    let name = CString::new(format!("{MANUFACTURER}: {}", bundle.name))
        .expect("the AU bundle's path has no nul");
    let codes: Vec<u32> = bundle.au_unit.split(':').map(code).collect();
    let [component_type, sub_type, manufacturer] = codes[..] else {
        panic!("the AU's unit is its type, subtype and manufacturer, joined by colons");
    };
    // SAFETY: the path and the names are nul-terminated; the bundle stays loaded for the process, and its
    // `PF_AUFactory` is an AU factory, as `cargo plugframe au` builds it.
    unsafe {
        let library = dlopen(binary.as_ptr(), RTLD_NOW);
        assert!(!library.is_null(), "{} {package}", errors::AU_BUILT);
        let factory = dlsym(library, c"PF_AUFactory".as_ptr());
        assert!(!factory.is_null(), "{} {package}", errors::AU_BUILT);
        let factory: Factory = std::mem::transmute::<*mut c_void, Factory>(factory);
        let description = ComponentDescription {
            component_type,
            sub_type,
            manufacturer,
            flags: 0,
            flags_mask: 0,
        };
        let name = CFStringCreateWithCString(std::ptr::null(), name.as_ptr(), UTF8);
        let component = AudioComponentRegister(&description, name, 1, factory);
        assert!(!component.is_null(), "{}", errors::AU_OPENS);
        Component(component)
    }
}

/// An instance of an AU, uninitialized and disposed of as it drops.
pub struct Unit {
    unit: AudioUnit,
    /// The sample time of the next block: a unit renders a block of the last one's time only once.
    next: Cell<f64>,
}

impl Unit {
    /// A new instance of `component`, uninitialized.
    ///
    /// # Panics
    ///
    /// If AudioToolbox does not open it.
    pub fn open(component: Component) -> Self {
        let mut unit: AudioUnit = std::ptr::null_mut();
        // SAFETY: the component is registered; the unit is a local, which AudioToolbox writes an instance to, and it
        // is disposed of as it drops.
        let status = unsafe { AudioComponentInstanceNew(component.0, &raw mut unit) };
        assert_eq!(status, 0, "{}", errors::AU_OPENS);
        Self {
            unit,
            next: Cell::new(0.0),
        }
    }

    /// A new instance of `component`, initialized.
    ///
    /// # Panics
    ///
    /// If AudioToolbox does not open or initialize it.
    pub fn new(component: Component) -> Self {
        let unit = Self::open(component);
        // SAFETY: the unit is alive.
        let status = unsafe { AudioUnitInitialize(unit.unit) };
        assert_eq!(status, 0, "{}", errors::AU_OPENS);
        unit
    }

    /// The instance, for AudioToolbox's calls, alive as long as `self`.
    pub fn raw(&self) -> AudioUnit {
        self.unit
    }

    /// Renders the next block, of 512 frames, silent, into two channels, the first at sample time 0, which processes the
    /// MIDI events given since the last; the status AudioToolbox returns.
    pub fn render(&self) -> OsStatus {
        self.render_block().0
    }

    /// Renders the next block as `render` does; its first channel.
    ///
    /// # Panics
    ///
    /// If AudioToolbox returns an error.
    pub fn output(&self) -> Vec<f32> {
        let [first, _] = self.outputs();
        first
    }

    /// Renders the next block as `render` does; its channels.
    ///
    /// # Panics
    ///
    /// If AudioToolbox returns an error.
    pub fn outputs(&self) -> [Vec<f32>; 2] {
        let (status, outputs) = self.render_block();
        assert_eq!(status, 0, "the AU renders");
        outputs
    }

    /// Starts a note of `pitch`, in semitones as keys are, at `velocity`, 0 to 127, on the group `group`, at the next
    /// block's first frame; the id the unit gives it.
    ///
    /// # Errors
    ///
    /// The status AudioToolbox returns where the unit does not start it.
    pub fn start_note(&self, group: u32, pitch: f32, velocity: f32) -> Result<u32, OsStatus> {
        let params = NoteParams {
            count: 2,
            pitch,
            velocity,
            controls: [0; 2],
        };
        let mut note = 0u32;
        // SAFETY: the unit is alive, and the id and the parameters are locals that outlive the call.
        let status = unsafe {
            MusicDeviceStartNote(
                self.unit,
                GROUP_INSTRUMENT,
                group,
                &raw mut note,
                0,
                &raw const params,
            )
        };
        if status == 0 { Ok(note) } else { Err(status) }
    }

    /// Stops the note of the id `note` on the group `group` at the next block's first frame; the status AudioToolbox
    /// returns.
    pub fn stop_note(&self, group: u32, note: u32) -> OsStatus {
        // SAFETY: the unit is alive.
        unsafe { MusicDeviceStopNote(self.unit, group, note, 0) }
    }

    fn render_block(&self) -> (OsStatus, [Vec<f32>; 2]) {
        let mut left = vec![0.0f32; FRAMES as usize];
        let mut right = vec![0.0f32; FRAMES as usize];
        let mut buffers = StereoBuffers {
            count: 2,
            buffers: [&mut left, &mut right].map(|channel| AudioBuffer {
                channels: 1,
                bytes: FRAMES * 4,
                data: channel.as_mut_ptr().cast(),
            }),
        };
        let time = AudioTimeStamp {
            sample_time: self.next.replace(self.next.get() + f64::from(FRAMES)),
            host_time: 0,
            rate_scalar: 0.0,
            word_clock_time: 0,
            smpte_time: [0; 24],
            flags: SAMPLE_TIME_VALID,
            reserved: 0,
        };
        let mut flags = 0u32;
        // SAFETY: the unit is alive, and the buffers, of `FRAMES` each, outlive the call.
        let status = unsafe {
            AudioUnitRender(
                self.unit,
                &raw mut flags,
                &time,
                0,
                FRAMES,
                &raw mut buffers,
            )
        };
        (status, [left, right])
    }
}

impl Drop for Unit {
    fn drop(&mut self) {
        // SAFETY: the unit is alive and dropped once; uninitializing an uninitialized unit does nothing.
        unsafe {
            AudioUnitUninitialize(self.unit);
            AudioComponentInstanceDispose(self.unit);
        }
    }
}

/// The class info of `unit` as `property` gives it, which the caller releases.
///
/// # Errors
///
/// The status AudioToolbox returns where the unit does not give it.
pub fn class_info(unit: &Unit, property: u32) -> Result<*const c_void, OsStatus> {
    let mut info: *const c_void = std::ptr::null();
    let mut size = size_of::<*const c_void>() as u32;
    // SAFETY: the unit is alive; the property is a property list reference, of the size given.
    let status = unsafe {
        AudioUnitGetProperty(
            unit.raw(),
            property,
            GLOBAL_SCOPE,
            0,
            (&raw mut info).cast(),
            &raw mut size,
        )
    };
    if status == 0 && !info.is_null() {
        Ok(info)
    } else {
        Err(status)
    }
}

/// Sets the class info of `unit` to `info` as `property`; the status AudioToolbox returns.
///
/// # Safety
///
/// `info` is a CF object, alive for the call.
pub unsafe fn set_class_info(unit: &Unit, property: u32, info: *const c_void) -> OsStatus {
    // SAFETY: the unit is alive, and the property is a property list reference, of the size given, to the caller's
    // object.
    unsafe {
        AudioUnitSetProperty(
            unit.raw(),
            property,
            GLOBAL_SCOPE,
            0,
            (&raw const info).cast(),
            size_of::<*const c_void>() as u32,
        )
    }
}

/// A test, by name, given the AU registered.
pub type Test = (&'static str, fn(Component));

/// Registers `bundle`'s AU, which `cargo plugframe au --package package` built, and runs each of `tests` the command
/// line selects, in a home folder of the process's own, as `crate::run` does, on it in turn, after `reset`; the exit
/// code says whether every one passed.
///
/// # Panics
///
/// If it is not called on the process's main thread, or the AU is not registered.
///
/// # Safety
///
/// No other thread runs as it is called, as at the start of `main`: it sets the process's environment.
pub unsafe fn run(bundle: &Bundle, package: &str, tests: &[Test], reset: fn()) -> ExitCode {
    // SAFETY: a plain query of the calling thread.
    let on_main = unsafe { pthread_main_np() } != 0;
    assert!(on_main, "the test runs on the process's main thread");
    // SAFETY: the caller's: no other thread runs. Before the AU loads, which logs from its first instance on.
    let home = unsafe { crate::isolate_home() };
    let component = component(bundle, package);
    let selection = crate::Selection::new(std::env::args().skip(1));
    #[expect(
        clippy::disallowed_methods,
        reason = "the runner prints each test's verdict, as libtest does"
    )]
    let mut stdout = std::io::stdout();
    let (mut ran, mut failed) = (0, 0);
    for (name, test) in tests {
        if !selection.includes(name) {
            continue;
        }
        ran += 1;
        reset();
        let passed = std::panic::catch_unwind(|| test(component)).is_ok();
        let verdict = if passed { "ok" } else { "FAILED" };
        writeln!(stdout, "test {name} ... {verdict}").expect("the test's output can be written");
        failed += usize::from(!passed);
    }
    writeln!(
        stdout,
        "{} passed, {failed} failed, {} filtered out",
        ran - failed,
        tests.len() - ran
    )
    .expect("the test's output can be written");
    // What is left behind takes nothing from the tests' verdict.
    let _ = fs::remove_dir_all(home);
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
