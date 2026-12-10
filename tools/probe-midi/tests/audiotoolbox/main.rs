//! The MIDI probe's AU bundle opened through AudioToolbox itself, as a host opens it: the packets of MIDI it gives the
//! host's output callback. Logic Pro reads no more than 256 bytes of a packet, and each packet as one message, so the
//! unit sends each message in packets of its own, a long one in parts. plughost hears the messages, not the packets
//! that carry them, so this reads them where an AU host does.

#![cfg(target_os = "macos")]

mod errors;

use std::ffi::{CString, c_char, c_void};
use std::path::PathBuf;
use std::sync::Mutex;

type OsStatus = i32;
type AudioUnit = *mut c_void;
type AudioComponent = *mut c_void;
type CfStringRef = *const c_void;
type Factory = unsafe extern "C" fn(*const ComponentDescription) -> *mut c_void;
type MidiOutput =
    unsafe extern "C" fn(*mut c_void, *const AudioTimeStamp, u32, *const c_void) -> OsStatus;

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

/// AudioToolbox's `AUMIDIOutputCallbackStruct`.
#[repr(C)]
struct MidiOutputCallback {
    callback: MidiOutput,
    user_data: *mut c_void,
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
/// AudioToolbox's `kAudioUnitProperty_MIDIOutputCallback`.
const MIDI_OUTPUT_CALLBACK: u32 = 48;
/// AudioToolbox's `kAudioTimeStampSampleTimeValid`.
const SAMPLE_TIME_VALID: u32 = 1;
const FRAMES: u32 = 512;
const RTLD_NOW: i32 = 2;
const UTF8: u32 = 0x0800_0100;
/// The most bytes of a packet Logic Pro reads.
const PACKET_BYTES: usize = 256;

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
    fn AudioUnitSetProperty(
        unit: AudioUnit,
        property: u32,
        scope: u32,
        element: u32,
        data: *const c_void,
        size: u32,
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
    fn MusicDeviceSysEx(unit: AudioUnit, data: *const u8, length: u32) -> OsStatus;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithCString(
        allocator: *const c_void,
        text: *const c_char,
        encoding: u32,
    ) -> CfStringRef;
}

unsafe extern "C" {
    fn dlopen(path: *const c_char, mode: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
}

/// A four-character code as AudioToolbox takes it.
fn code(text: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*text)
}

/// The MIDI probe's AU bundle's code, which `cargo plugframe au` built.
fn bundle_binary() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
        "../../target/bundles/plugframe Probe MIDI.component/Contents/MacOS/plugframe Probe MIDI",
    )
}

/// The MIDI probe's AU, registered in this process from its bundle's factory.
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
            component_type: code(b"aumi"),
            sub_type: code(b"PfMi"),
            manufacturer: code(b"Pfrm"),
            flags: 0,
            flags_mask: 0,
        };
        let name = CFStringCreateWithCString(
            std::ptr::null(),
            c"plugframe: plugframe Probe MIDI".as_ptr(),
            UTF8,
        );
        let component = AudioComponentRegister(&description, name, 1, factory);
        assert!(!component.is_null(), "{}", errors::UNIT_OPENS);
        component
    }
}

/// The packets the unit gave the callback, each its bytes.
static PACKETS: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());

/// Notes each packet of a `MIDIPacketList`, which CoreMIDI lays out with 4-byte alignment, each packet after the
/// last at the next 4-byte boundary on arm64 and at once elsewhere.
unsafe extern "C" fn take_packets(
    _user_data: *mut c_void,
    _time: *const AudioTimeStamp,
    _output: u32,
    list: *const c_void,
) -> OsStatus {
    let list = list.cast::<u8>();
    // SAFETY: the unit passes a packet list, valid during this call, of as many packets as its first word says, each
    // a time stamp, a length and as many bytes.
    unsafe {
        let count = list.cast::<u32>().read_unaligned();
        let mut packet = list.add(4);
        let mut packets = PACKETS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for _ in 0..count {
            let length = usize::from(packet.add(8).cast::<u16>().read_unaligned());
            let data = packet.add(10);
            packets.push(std::slice::from_raw_parts(data, length).to_vec());
            let end = data.add(length) as usize;
            let next = if cfg!(target_arch = "aarch64") {
                (end + 3) & !3
            } else {
                end
            };
            packet = next as *const u8;
        }
    }
    0
}

#[test]
fn each_message_goes_to_the_host_in_packets_of_its_own_of_256_bytes_at_most() {
    let component = component();
    let mut unit: AudioUnit = std::ptr::null_mut();
    // SAFETY: the component is registered; the unit is disposed of below.
    let status = unsafe { AudioComponentInstanceNew(component, &raw mut unit) };
    assert_eq!(status, 0, "{}", errors::UNIT_OPENS);
    let callback = MidiOutputCallback {
        callback: take_packets,
        user_data: std::ptr::null_mut(),
    };
    let sysex: Vec<u8> = [0xF0]
        .into_iter()
        .chain((0..600).map(|index| (index % 128) as u8))
        .chain([0xF7])
        .collect();
    // As many controllers at one frame as Logic Pro sends at once, more bytes than a packet it reads.
    let controllers: Vec<[u8; 3]> = (0..100).map(|index| [0xB0, 100, index]).collect();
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
    // SAFETY: the unit is alive; the callback, the data and the buffers outlive the calls that use them.
    let (set, initialized, taken, rendered) = unsafe {
        let set = AudioUnitSetProperty(
            unit,
            MIDI_OUTPUT_CALLBACK,
            GLOBAL_SCOPE,
            0,
            (&raw const callback).cast(),
            size_of::<MidiOutputCallback>() as u32,
        );
        let initialized = AudioUnitInitialize(unit);
        let mut taken = MusicDeviceSysEx(unit, sysex.as_ptr(), sysex.len() as u32);
        for [status, data1, data2] in &controllers {
            taken |= MusicDeviceMIDIEvent(
                unit,
                u32::from(*status),
                u32::from(*data1),
                u32::from(*data2),
                0,
            );
        }
        let mut flags = 0u32;
        let rendered = AudioUnitRender(unit, &raw mut flags, &time, 0, FRAMES, &raw mut buffers);
        AudioUnitUninitialize(unit);
        AudioComponentInstanceDispose(unit);
        (set, initialized, taken, rendered)
    };
    assert_eq!(set, 0, "{}", errors::CALLBACK_SETS);
    assert_eq!(initialized, 0, "{}", errors::UNIT_OPENS);
    assert_eq!(taken, 0, "{}", errors::MIDI_TAKEN);
    assert_eq!(rendered, 0, "{}", errors::RENDERS);
    let expected: Vec<Vec<u8>> = sysex
        .chunks(PACKET_BYTES)
        .map(<[u8]>::to_vec)
        .chain(controllers.iter().map(|controller| controller.to_vec()))
        .collect();
    let packets = PACKETS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    assert_eq!(*packets, expected);
}
