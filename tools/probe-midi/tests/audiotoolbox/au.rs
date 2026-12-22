//! The tests of the MIDI probe's AU through AudioToolbox, and the C interface only they use.

use std::ffi::c_void;
use std::process::ExitCode;
use std::sync::Mutex;

use plugframe_test_host::Bundle;
use plugframe_test_host::audiotoolbox::{
    AudioTimeStamp, AudioUnit, AudioUnitInitialize, AudioUnitSetProperty, Component, GLOBAL_SCOPE,
    MusicDeviceMIDIEvent, OsStatus, Test, Unit, run as run_tests,
};

const BUNDLE: Bundle = Bundle {
    name: "plugframe Probe MIDI",
    clap_id: "dev.plugframe.probe.midi",
    au_unit: "aumi:PfMi:Pfrm",
};

const TESTS: &[Test] = &[
    (
        "each_message_goes_to_the_host_in_packets_of_its_own_of_256_bytes_at_most",
        each_message_goes_to_the_host_in_packets_of_its_own_of_256_bytes_at_most,
    ),
    (
        "an_event_list_s_packet_plays_at_its_time_from_the_list_s_offset",
        an_event_list_s_packet_plays_at_its_time_from_the_list_s_offset,
    ),
];

pub fn run() -> ExitCode {
    run_tests(&BUNDLE, env!("CARGO_PKG_NAME"), TESTS, || {})
}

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
    fn MusicDeviceMIDIEventList(unit: AudioUnit, offset: u32, list: *const EventList) -> OsStatus;
}

/// CoreMIDI's `MIDIEventList` of one packet, whose time stamp it lays out with 4-byte alignment.
#[repr(C, packed(4))]
struct EventList {
    protocol: i32,
    count: u32,
    time: u64,
    words: u32,
    data: [u32; 64],
}

/// CoreMIDI's `kMIDIProtocol_2_0`.
const MIDI_2_0: i32 = 2;

/// The packets the unit gave the callback, each its time stamp and its bytes.
type Packets = Mutex<Vec<(u64, Vec<u8>)>>;

/// Notes in the `Packets` it is called with each packet of a `MIDIPacketList`, which CoreMIDI lays out with 4-byte alignment, each packet after the
/// last at the next 4-byte boundary on arm64 and at once elsewhere.
unsafe extern "C" fn take_packets(
    user_data: *mut c_void,
    _time: *const AudioTimeStamp,
    _output: u32,
    list: *const c_void,
) -> OsStatus {
    let list = list.cast::<u8>();
    // SAFETY: the test's packets outlive the unit, and the unit passes a packet list, valid during this call, of as many packets as its first word says, each
    // a time stamp, a length and as many bytes.
    unsafe {
        let count = list.cast::<u32>().read_unaligned();
        let mut packet = list.add(4);
        let mut packets = (*user_data.cast::<Packets>())
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for _ in 0..count {
            let length = usize::from(packet.add(8).cast::<u16>().read_unaligned());
            let data = packet.add(10);
            let time = packet.cast::<u64>().read_unaligned();
            packets.push((time, std::slice::from_raw_parts(data, length).to_vec()));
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

/// The probe's AU, initialized as a host that takes its MIDI by the callback, into `packets`, which outlives it, does.
fn unit(component: Component, packets: &Packets) -> Unit {
    let callback = MidiOutputCallback {
        callback: take_packets,
        user_data: std::ptr::from_ref(packets).cast_mut().cast(),
    };
    let unit = Unit::open(component);
    // SAFETY: the unit is alive, and copies the callback it is given.
    let (set, initialized) = unsafe {
        let set = AudioUnitSetProperty(
            unit.raw(),
            MIDI_OUTPUT_CALLBACK,
            GLOBAL_SCOPE,
            0,
            (&raw const callback).cast(),
            size_of::<MidiOutputCallback>() as u32,
        );
        (set, AudioUnitInitialize(unit.raw()))
    };
    assert_eq!(set, 0, "the AU takes the MIDI output callback");
    assert_eq!(
        initialized, 0,
        "AudioToolbox opens and initializes the MIDI probe's AU"
    );
    unit
}

/// What `packets` holds.
fn taken(packets: &Packets) -> Vec<(u64, Vec<u8>)> {
    packets
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

fn each_message_goes_to_the_host_in_packets_of_its_own_of_256_bytes_at_most(component: Component) {
    let sysex: Vec<u8> = [0xF0]
        .into_iter()
        .chain((0..600).map(|index| (index % 128) as u8))
        .chain([0xF7])
        .collect();
    // As many controllers at one frame as Logic Pro sends at once, more bytes than a packet it reads.
    let controllers: Vec<Vec<u8>> = (0..100).map(|index| vec![0xB0, 100, index]).collect();
    let packets = Packets::default();
    // Declared last, so disposed of before the packets it gives go.
    let unit = unit(component, &packets);
    // SAFETY: the unit is alive; the data outlives the call that reads it.
    let mut status = unsafe { MusicDeviceSysEx(unit.raw(), sysex.as_ptr(), sysex.len() as u32) };
    for bytes in &controllers {
        let [message, data1, data2] = bytes[..] else {
            panic!("a controller is three bytes");
        };
        let [message, data1, data2] = [message, data1, data2].map(u32::from);
        // SAFETY: the unit is alive.
        status |= unsafe { MusicDeviceMIDIEvent(unit.raw(), message, data1, data2, 0) };
    }
    assert_eq!(status, 0, "the AU takes the events and the data");
    assert_eq!(unit.render(), 0, "the AU renders");
    let packets: Vec<_> = taken(&packets)
        .into_iter()
        .map(|(_, bytes)| bytes)
        .collect();
    assert!(packets.iter().all(|packet| packet.len() <= PACKET_BYTES));
    let parts = packets.len() - controllers.len();
    assert_eq!(packets[..parts].concat(), sysex);
    // No more parts than the message's size asks for, where one of 6 bytes for each of MIDI 2.0's packets would be.
    assert!(parts <= 4, "{parts} parts");
    assert_eq!(packets[parts..], controllers);
}

fn an_event_list_s_packet_plays_at_its_time_from_the_list_s_offset(component: Component) {
    let mut list = EventList {
        protocol: MIDI_2_0,
        count: 1,
        time: 5,
        words: 4,
        data: [0; 64],
    };
    // A note at half of MIDI 2.0's velocity, and a controller in the same packet.
    list.data = std::array::from_fn(|index| {
        [0x4090_3C00, 0x8000_0000, 0x40B0_0700, u32::MAX]
            .get(index)
            .copied()
            .unwrap_or_default()
    });
    let packets = Packets::default();
    let unit = unit(component, &packets);
    // SAFETY: the unit is alive; the list outlives the call that reads it.
    let status = unsafe { MusicDeviceMIDIEventList(unit.raw(), 10, &raw const list) };
    assert_eq!(status, 0, "the AU takes event lists");
    assert_eq!(unit.render(), 0, "the AU renders");
    assert_eq!(
        taken(&packets),
        [(15, vec![0x90, 60, 64]), (15, vec![0xB0, 7, 127])]
    );
}
