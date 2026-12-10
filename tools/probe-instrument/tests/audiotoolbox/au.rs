//! AudioToolbox's C interface, as much of it as the tests use, and the tests.

use std::ffi::{CString, c_char, c_void};
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use plugframe_probe_instrument::QUIET_CONTROLLER;

use super::errors;

type OsStatus = i32;
type AudioUnit = *mut c_void;
type AudioComponent = *mut c_void;
type CfStringRef = *const c_void;
type Factory = unsafe extern "C" fn(*const ComponentDescription) -> *mut c_void;
type Listener = unsafe extern "C" fn(*mut c_void, AudioUnit, u32, u32, u32);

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
struct AudioTimeStamp {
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
struct StereoBuffers {
    count: u32,
    buffers: [AudioBuffer; 2],
}

#[repr(C)]
struct AudioBuffer {
    channels: u32,
    bytes: u32,
    data: *mut c_void,
}

const GLOBAL_SCOPE: u32 = 0;
/// AudioToolbox's `kAudioUnitProperty_ClassInfo`.
const CLASS_INFO: u32 = 0;
/// AudioToolbox's `kAudioUnitProperty_CocoaUI`.
const COCOA_UI: u32 = 31;
/// AudioToolbox's `kAudioUnitProperty_PresentPreset`.
const PRESENT_PRESET: u32 = 36;
/// AudioToolbox's `kAudioUnitErr_InvalidProperty`.
const INVALID_PROPERTY: OsStatus = -10879;
/// AudioToolbox's `kAudioTimeStampSampleTimeValid`.
const SAMPLE_TIME_VALID: u32 = 1;
const FRAMES: u32 = 512;
const CONTROL_CHANGE: u32 = 0xB0;
const RTLD_NOW: i32 = 2;
const UTF8: u32 = 0x0800_0100;

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioComponentRegister(
        description: *const ComponentDescription,
        name: CfStringRef,
        version: u32,
        factory: Factory,
    ) -> AudioComponent;
    fn AudioComponentInstanceNew(component: AudioComponent, unit: *mut AudioUnit) -> OsStatus;
    fn AudioComponentInstanceDispose(unit: AudioUnit) -> OsStatus;
    fn AudioUnitInitialize(unit: AudioUnit) -> OsStatus;
    fn AudioUnitUninitialize(unit: AudioUnit) -> OsStatus;
    fn AudioUnitGetPropertyInfo(
        unit: AudioUnit,
        property: u32,
        scope: u32,
        element: u32,
        size: *mut u32,
        writable: *mut u8,
    ) -> OsStatus;
    fn AudioUnitAddPropertyListener(
        unit: AudioUnit,
        property: u32,
        listener: Listener,
        context: *mut c_void,
    ) -> OsStatus;
    fn AudioUnitRender(
        unit: AudioUnit,
        flags: *mut u32,
        time: *const AudioTimeStamp,
        element: u32,
        frames: u32,
        buffers: *mut StereoBuffers,
    ) -> OsStatus;
    fn MusicDeviceMIDIEvent(
        unit: AudioUnit,
        status: u32,
        data1: u32,
        data2: u32,
        offset: u32,
    ) -> OsStatus;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopDefaultMode: CfStringRef;
    fn CFRunLoopRunInMode(mode: CfStringRef, seconds: f64, after_source: u8) -> i32;
    fn CFStringCreateWithCString(
        allocator: *const c_void,
        text: *const c_char,
        encoding: u32,
    ) -> CfStringRef;
}

unsafe extern "C" {
    fn dlopen(path: *const c_char, mode: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn pthread_main_np() -> i32;
}

/// The properties the unit told a listener of, in order.
static TOLD: Mutex<Vec<u32>> = Mutex::new(Vec::new());

unsafe extern "C" fn listen(
    _context: *mut c_void,
    _unit: AudioUnit,
    property: u32,
    _scope: u32,
    _element: u32,
) {
    if let Ok(mut told) = TOLD.lock() {
        told.push(property);
    }
}

/// A four-character code as AudioToolbox takes it.
fn code(text: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*text)
}

/// The instrument probe's AU bundle's code, which `cargo plugframe au` built.
fn bundle_binary() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
        "../../target/bundles/plugframe Probe Instrument.component/Contents/MacOS/plugframe Probe Instrument",
    )
}

/// The instrument probe's AU, registered in this process from its bundle's factory.
fn component() -> AudioComponent {
    let path = CString::new(bundle_binary().into_os_string().into_encoded_bytes())
        .expect(errors::BUNDLE_PATH);
    // SAFETY: the path and the names are nul-terminated; the bundle stays loaded for the process.
    unsafe {
        let bundle = dlopen(path.as_ptr(), RTLD_NOW);
        assert!(!bundle.is_null(), "{}", errors::BUNDLE_BUILT);
        let factory = dlsym(bundle, c"PF_AUFactory".as_ptr());
        assert!(!factory.is_null(), "{}", errors::BUNDLE_BUILT);
        let factory: Factory = std::mem::transmute::<*mut c_void, Factory>(factory);
        let description = ComponentDescription {
            component_type: code(b"aumu"),
            sub_type: code(b"PfIn"),
            manufacturer: code(b"Pfrm"),
            flags: 0,
            flags_mask: 0,
        };
        let name = CFStringCreateWithCString(
            std::ptr::null(),
            c"plugframe: plugframe Probe Instrument".as_ptr(),
            UTF8,
        );
        let component = AudioComponentRegister(&description, name, 1, factory);
        assert!(!component.is_null(), "{}", errors::UNIT_OPENS);
        component
    }
}

/// An initialized instance of the instrument probe's AU.
struct Unit(AudioUnit);

impl Unit {
    fn new(component: AudioComponent) -> Self {
        let mut unit: AudioUnit = std::ptr::null_mut();
        // SAFETY: the component is registered; the unit is disposed of as it drops.
        unsafe {
            assert_eq!(
                AudioComponentInstanceNew(component, &raw mut unit),
                0,
                "{}",
                errors::UNIT_OPENS
            );
            assert_eq!(AudioUnitInitialize(unit), 0, "{}", errors::UNIT_OPENS);
        }
        Self(unit)
    }

    /// Renders a block of `FRAMES`, which processes the MIDI events given since the last.
    fn render(&self) {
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
            sample_time: 0.0,
            host_time: 0,
            rate_scalar: 0.0,
            word_clock_time: 0,
            smpte_time: [0; 24],
            flags: SAMPLE_TIME_VALID,
            reserved: 0,
        };
        let mut flags = 0u32;
        // SAFETY: the unit is alive, and the buffers outlive the call.
        let status =
            unsafe { AudioUnitRender(self.0, &raw mut flags, &time, 0, FRAMES, &raw mut buffers) };
        assert_eq!(status, 0, "{}", errors::RENDERS);
    }
}

impl Drop for Unit {
    fn drop(&mut self) {
        // SAFETY: the unit is alive and dropped once.
        unsafe {
            AudioUnitUninitialize(self.0);
            AudioComponentInstanceDispose(self.0);
        }
    }
}

fn a_unit_without_an_editor_names_no_cocoa_view(component: AudioComponent) {
    let unit = Unit::new(component);
    let mut size = 0u32;
    let mut writable = 0u8;
    // SAFETY: the unit is alive, and the size and the flag are locals.
    let status = unsafe {
        AudioUnitGetPropertyInfo(
            unit.0,
            COCOA_UI,
            GLOBAL_SCOPE,
            0,
            &raw mut size,
            &raw mut writable,
        )
    };
    assert_eq!(status, INVALID_PROPERTY);
}

fn a_changed_state_is_told_as_the_class_info_and_the_present_preset_changing(
    component: AudioComponent,
) {
    let unit = Unit::new(component);
    for property in [CLASS_INFO, PRESENT_PRESET] {
        // SAFETY: the unit is alive; the listener goes with it.
        let status =
            unsafe { AudioUnitAddPropertyListener(unit.0, property, listen, std::ptr::null_mut()) };
        assert_eq!(status, 0, "{}", errors::LISTENER_ADDS);
    }
    // The quiet controller, turned on, changes the state and tells the host so.
    // SAFETY: the unit is alive.
    let status = unsafe {
        MusicDeviceMIDIEvent(unit.0, CONTROL_CHANGE, u32::from(QUIET_CONTROLLER), 127, 0)
    };
    assert_eq!(status, 0, "{}", errors::MIDI_TAKEN);
    unit.render();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut told = Vec::new();
    while Instant::now() < deadline && !told.contains(&PRESENT_PRESET) {
        // SAFETY: on the main thread, whose run loop this is.
        unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.02, 0) };
        told = TOLD.lock().map(|told| told.clone()).unwrap_or_default();
    }
    assert_eq!(told, [CLASS_INFO, PRESENT_PRESET]);
}

type Test = (&'static str, fn(AudioComponent));

const TESTS: &[Test] = &[
    (
        "a_unit_without_an_editor_names_no_cocoa_view",
        a_unit_without_an_editor_names_no_cocoa_view,
    ),
    (
        "a_changed_state_is_told_as_the_class_info_and_the_present_preset_changing",
        a_changed_state_is_told_as_the_class_info_and_the_present_preset_changing,
    ),
];

pub fn run() -> ExitCode {
    // SAFETY: a plain query of the calling thread.
    assert!(unsafe { pthread_main_np() } != 0, "{}", errors::MAIN_THREAD);
    let component = component();
    let mut stdout = std::io::stdout();
    let mut failed = 0;
    for (name, test) in TESTS {
        if let Ok(mut told) = TOLD.lock() {
            told.clear();
        }
        let passed = std::panic::catch_unwind(|| test(component)).is_ok();
        let verdict = if passed { "ok" } else { "FAILED" };
        writeln!(stdout, "test {name} ... {verdict}").expect(errors::OUTPUT_WRITES);
        failed += usize::from(!passed);
    }
    writeln!(stdout, "{} passed, {failed} failed", TESTS.len() - failed)
        .expect(errors::OUTPUT_WRITES);
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
