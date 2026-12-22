//! The MIDI probe's AU bundle opened through AudioToolbox itself, as a host opens it: the packets of MIDI it gives the
//! host's output callback. Logic Pro reads no more than 256 bytes of a packet, and each packet as one message, so the
//! unit sends each message in packets of its own, a long one in parts. plughost hears the messages, not the packets
//! that carry them, so this reads them where an AU host does.

#![cfg(target_os = "macos")]

use std::ffi::c_void;
use std::sync::Mutex;

use plugframe_test_host::Bundle;
use plugframe_test_host::audiotoolbox::{
    AudioTimeStamp, AudioUnit, AudioUnitInitialize, AudioUnitSetProperty, GLOBAL_SCOPE,
    MusicDeviceMIDIEvent, OsStatus, Unit, component,
};

const BUNDLE: Bundle = Bundle {
    name: "plugframe Probe MIDI",
    clap_id: "dev.plugframe.probe.midi",
    au_unit: "aumi:PfMi:Pfrm",
};

type MidiOutput =
    unsafe extern "C" fn(*mut c_void, *const AudioTimeStamp, u32, *const c_void) -> OsStatus;

/// AudioToolbox's `AUMIDIOutputCallbackStruct`.
#[repr(C)]
struct MidiOutputCallback {
    callback: MidiOutput,
    user_data: *mut c_void,
}

/// AudioToolbox's `kAudioUnitProperty_MIDIOutputCallback`.
const MIDI_OUTPUT_CALLBACK: u32 = 48;
/// The most bytes of a packet Logic Pro reads.
const PACKET_BYTES: usize = 256;

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn MusicDeviceSysEx(unit: AudioUnit, data: *const u8, length: u32) -> OsStatus;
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
    // Declared last, so disposed of before the callback it holds goes.
    let unit = Unit::open(component(&BUNDLE, env!("CARGO_PKG_NAME")));
    // SAFETY: the unit is alive; the callback and the data outlive the calls that use them.
    let (set, initialized, taken) = unsafe {
        let set = AudioUnitSetProperty(
            unit.raw(),
            MIDI_OUTPUT_CALLBACK,
            GLOBAL_SCOPE,
            0,
            (&raw const callback).cast(),
            size_of::<MidiOutputCallback>() as u32,
        );
        let initialized = AudioUnitInitialize(unit.raw());
        let mut taken = MusicDeviceSysEx(unit.raw(), sysex.as_ptr(), sysex.len() as u32);
        for [status, data1, data2] in &controllers {
            taken |= MusicDeviceMIDIEvent(
                unit.raw(),
                u32::from(*status),
                u32::from(*data1),
                u32::from(*data2),
                0,
            );
        }
        (set, initialized, taken)
    };
    let rendered = unit.render();
    assert_eq!(set, 0, "the AU takes the MIDI output callback");
    assert_eq!(
        initialized, 0,
        "AudioToolbox opens and initializes the MIDI probe's AU"
    );
    assert_eq!(
        taken, 0,
        "the AU takes the MIDI events and the system exclusive data"
    );
    assert_eq!(rendered, 0, "the AU renders");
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
