//! The probe's gain, lookahead, bypass, key, auxiliary buses, layouts, state and editor through each format.

use plugframe::{Parameter, Parameters, Plugin, StateKind};
use plugframe_probe::{
    DEPTH, DRIVE, DRIVE_KIND, DRIVE_REDUCTION, ECHO, FINE, FINE_STEPS, FREQUENCY, GAIN, GAIN_CV,
    GAIN_REDUCTION, KEY, KEY_LISTEN, LOOKAHEAD, LOW_LATENCY, MARK, MEASURE, MEASURED_SAMPLES,
    MEASURED_TEXT, OFFLINE_FAIL, OLD_CLASS, PEAK, Probe, RAMP_SECONDS, REDUCTION_CV, SEEN_MARK,
    SHOW_LEVELS, SNAP, SOLO, SPEAKERS, SeenRecord, THRESHOLD, echo_samples,
};

use plugframe_vst3::Vst3Plugin;
use serde_json::json;

use plugframe_test_host::plughost::{self, FailureKind, Layout, ParameterEvent};
use plugframe_test_host::{
    BLOCK, Bundle, Format, Play, Plugin as Hosted, SAMPLE_RATE, eventually, scan_vst3, skip, state,
};

const BUNDLE: Bundle = Bundle {
    name: "plugframe Probe",
    clap_id: "dev.plugframe.probe",
    au_unit: "aufx:PfPr:Pfrm",
};

/// Two blocks and a bit, so that a delay or a crossfade crosses a block's end.
const LENGTH: usize = 1_300;
/// The crossfade the bypass switches over, with a margin.
const CROSSFADE: usize = (SAMPLE_RATE * 0.01) as usize + 2;

/// Each layout the probe takes as plughost asks for it and as plugframe gives it the probe, mono and stereo first.
const LAYOUTS: [(Layout, plugframe::Layout); 33] = [
    (Layout::Mono, plugframe::Layout::Mono),
    (Layout::Stereo, plugframe::Layout::Stereo),
    (Layout::Lcr, plugframe::Layout::Lcr),
    (Layout::Quad, plugframe::Layout::Quad),
    (Layout::Surround50, plugframe::Layout::Surround50),
    (Layout::Surround51, plugframe::Layout::Surround51),
    (Layout::Surround70, plugframe::Layout::Surround70),
    (Layout::Surround71, plugframe::Layout::Surround71),
    (Layout::Surround512, plugframe::Layout::Surround512),
    (Layout::Surround514, plugframe::Layout::Surround514),
    (Layout::Surround702, plugframe::Layout::Surround702),
    (Layout::Surround712, plugframe::Layout::Surround712),
    (Layout::Surround714, plugframe::Layout::Surround714),
    (Layout::Surround716, plugframe::Layout::Surround716),
    (Layout::Ambisonics1, plugframe::Layout::Ambisonics1),
    (Layout::Ambisonics3, plugframe::Layout::Ambisonics3),
    (Layout::Ambisonics4, plugframe::Layout::Ambisonics4),
    (Layout::Surround916, plugframe::Layout::Surround916),
    (Layout::Lcrs, plugframe::Layout::Lcrs),
    (Layout::Surround60, plugframe::Layout::Surround60),
    (Layout::Surround61, plugframe::Layout::Surround61),
    (Layout::Surround70Sdds, plugframe::Layout::Surround70Sdds),
    (Layout::Surround71Sdds, plugframe::Layout::Surround71Sdds),
    (Layout::Surround502, plugframe::Layout::Surround502),
    (Layout::Surround504, plugframe::Layout::Surround504),
    (Layout::Surround704, plugframe::Layout::Surround704),
    (Layout::Surround706, plugframe::Layout::Surround706),
    (Layout::Surround904, plugframe::Layout::Surround904),
    (Layout::Surround914, plugframe::Layout::Surround914),
    (Layout::Surround906, plugframe::Layout::Surround906),
    (Layout::Ambisonics5, plugframe::Layout::Ambisonics5),
    (Layout::Ambisonics6, plugframe::Layout::Ambisonics6),
    (Layout::Ambisonics7, plugframe::Layout::Ambisonics7),
];

/// The layouts `format`'s adapter offers a host: all, but for CLAP those of 9.x, whose wide speakers a CLAP surround
/// port lacks.
fn layouts(format: Format) -> impl Iterator<Item = &'static (Layout, plugframe::Layout)> {
    LAYOUTS.iter().filter(move |&&(layout, _)| match format {
        Format::Vst3 => true,
        Format::Clap => !matches!(
            layout,
            Layout::Surround904 | Layout::Surround906 | Layout::Surround914 | Layout::Surround916
        ),
        #[cfg(target_os = "macos")]
        Format::Au => true,
    })
}

fn parameter(index: impl Into<usize>) -> &'static Parameter {
    &Probe::PARAMETERS[index.into()]
}

/// A ramp from 0 by 1/1000 a sample: every sample differs, so a delay shows as a shift.
fn ramp() -> Vec<f32> {
    (0..LENGTH).map(|frame| frame as f32 / 1_000.0).collect()
}

fn assert_close(actual: &[f32], expected: &[f32]) {
    assert_eq!(actual.len(), expected.len());
    for (frame, (actual, expected)) in actual.iter().zip(expected).enumerate() {
        assert!(
            (actual - expected).abs() < 1e-5,
            "frame {frame}: {actual} is not {expected}"
        );
    }
}

/// `input` delayed by `latency` samples, times `gain`.
fn delayed(input: &[f32], latency: usize, gain: f32) -> Vec<f32> {
    (0..input.len())
        .map(|frame| {
            frame
                .checked_sub(latency)
                .map_or(0.0, |at| input[at] * gain)
        })
        .collect()
}

pub fn the_gain_scales_the_audio(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    let gain = parameter(GAIN);
    plugin.set(gain.numeric_id(), gain.normalized(-6.0));
    let input = ramp();
    let output = plugin.play(&input);
    assert_eq!(plugin.take_restart(), 0);
    // Once the gain has ramped to its new value.
    let ramped = (SAMPLE_RATE * RAMP_SECONDS) as usize;
    assert_close(
        &output[ramped..],
        &delayed(&input, 0, 10f32.powf(-6.0 / 20.0))[ramped..],
    );
}

pub fn a_lookahead_delays_the_audio_and_tells_the_host_the_latency(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    told_nothing_yet(&mut plugin);
    let lookahead = parameter(LOOKAHEAD);
    plugin.set(lookahead.numeric_id(), lookahead.normalized(2.0));
    eventually("the host is told of the lookahead's latency", || {
        plugin.latency_told().then_some(())
    });
    assert_eq!(plugin.take_restart(), 256);
    let input = ramp();
    assert_close(&plugin.play(&input), &delayed(&input, 256, 1.0));
}

pub fn a_reset_clears_what_the_plugin_holds(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    let lookahead = parameter(LOOKAHEAD);
    plugin.set(lookahead.numeric_id(), lookahead.normalized(1.0));
    assert_eq!(plugin.take_restart(), 64);
    let input = ramp();
    plugin.play(&input);
    plugin.chain.reset().expect("plughost resets the plugin");
    // The lookahead starts empty again: silence, then the input, not the end of what was played before.
    assert_close(&plugin.play(&input), &delayed(&input, 64, 1.0));
}

pub fn a_saved_state_brings_the_parameters_back(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    let (gain, lookahead) = (parameter(GAIN), parameter(LOOKAHEAD));
    plugin.set(gain.numeric_id(), gain.normalized(3.5));
    plugin.set(lookahead.numeric_id(), lookahead.normalized(1.0));
    let state = plugin
        .chain
        .save_state(0, plughost::StatePurpose::Project)
        .expect("the plugin saves its state");
    let mut reopened = Hosted::new(&BUNDLE, format, Some(state));
    assert_eq!(
        reopened.value(gain.numeric_id()),
        Some(gain.normalized(3.5))
    );
    assert_eq!(
        reopened.value(lookahead.numeric_id()),
        Some(lookahead.normalized(1.0))
    );
    assert_eq!(reopened.take_restart(), 64);
}

pub fn the_editor_opens_closes_and_opens_again(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    let told_open =
        |plugin: &mut Hosted| seen(&saved(plugin, plughost::StatePurpose::Project)).editor_open;
    plugin
        .chain
        .open_editor_without_focus(0)
        .expect("plughost opens and closes the plugin's editor");
    assert!(
        plugin
            .chain
            .editor_open(0)
            .expect("plughost opens and closes the plugin's editor")
    );
    // It draws and takes the host's changes while open, and the processor learns that it is.
    let gain = parameter(GAIN);
    plugin.set(gain.numeric_id(), gain.normalized(-3.0));
    plugin.play(&ramp());
    assert!(told_open(&mut plugin));
    plugin
        .chain
        .close_editor(0)
        .expect("plughost opens and closes the plugin's editor");
    assert!(
        !plugin
            .chain
            .editor_open(0)
            .expect("plughost opens and closes the plugin's editor")
    );
    plugin.play(&ramp());
    assert!(!told_open(&mut plugin));
    // The instance keeps its editor, which opens again in a new window.
    plugin
        .chain
        .open_editor_without_focus(0)
        .expect("plughost opens and closes the plugin's editor");
    assert!(
        plugin
            .chain
            .editor_open(0)
            .expect("plughost opens and closes the plugin's editor")
    );
    plugin.play(&ramp());
    plugin
        .chain
        .close_editor(0)
        .expect("plughost opens and closes the plugin's editor");
}

/// The size the open editor reports.
fn editor_size(plugin: &mut Hosted) -> (u32, u32) {
    plugin
        .chain
        .editor_size(0)
        .expect("the open editor reports its size")
        .expect("the open editor reports its size")
}

/// Asks the open editor for `size`; the size it took.
fn resize_editor(plugin: &mut Hosted, (width, height): (u32, u32)) -> (u32, u32) {
    plugin
        .chain
        .resize_editor(0, width, height)
        .expect("the open editor takes a size the host asks for")
        .expect("the open editor takes a size the host asks for")
}

/// `size` times `factor`.
fn scaled((width, height): (u32, u32), factor: f64) -> (u32, u32) {
    let scale = |side: u32| (f64::from(side) * factor).round() as u32;
    (scale(width), scale(height))
}

/// Whether `size` has `base`'s aspect ratio, each side rounded to a whole pixel.
fn keeps_the_ratio(size: (u32, u32), base: (u32, u32)) -> bool {
    let (size, base) = (
        (i64::from(size.0), i64::from(size.1)),
        (i64::from(base.0), i64::from(base.1)),
    );
    (size.0 * base.1 - size.1 * base.0).abs() <= base.0 + base.1
}

pub fn the_editor_takes_each_size_the_host_asks_at_its_aspect_ratio(format: Format) {
    #[cfg(target_os = "macos")]
    if matches!(format, Format::Au) {
        skip(
            "plughost gives an AU's view no size it asks for: the view takes the size of the window plughost opens it in",
        );
    }
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    plugin
        .chain
        .open_editor_without_focus(0)
        .expect("plughost opens and closes the plugin's editor");
    let opened = editor_size(&mut plugin);
    // The least, which the editor's limits bring in, sizes between, and the most, which the screen brings in too: last,
    // once the editor has drawn its first frame, which fits a size larger than the screen to it. On macOS plughost
    // offers no more than the screen shows, so there the editor's own fitting is not what brings it in.
    for asked in [
        (1, 1),
        scaled(opened, 0.75),
        scaled(opened, 1.25),
        scaled(opened, 1.5),
        (8_192, 8_192),
    ] {
        let took = resize_editor(&mut plugin, asked);
        assert_eq!(editor_size(&mut plugin), took, "asked {asked:?}");
        assert!(
            keeps_the_ratio(took, opened),
            "asked {asked:?}, took {took:?} from {opened:?}"
        );
    }
    plugin
        .chain
        .close_editor(0)
        .expect("plughost opens and closes the plugin's editor");
}

/// `state` with the probe's zoom `zoom` in place of its own: the four bytes before `SEEN_MARK`.
#[cfg(target_os = "macos")]
fn at_zoom(state: &plughost::PluginState, zoom: f32) -> plughost::PluginState {
    let mut bytes = state.to_bytes();
    let mark = bytes
        .windows(SEEN_MARK.len())
        .position(|bytes| bytes == SEEN_MARK)
        .expect("the state file holds a state plughost saved");
    bytes[mark - 4..mark].copy_from_slice(&zoom.to_le_bytes());
    plughost::PluginState::from_bytes(&bytes).expect("the state file holds a state plughost saved")
}

pub fn the_open_editor_takes_the_size_of_a_state_s_zoom(format: Format) {
    // plughost asks an AU's view for no size, so the zoom comes from a state saved at 100% with another zoom in its place.
    #[cfg(target_os = "macos")]
    if matches!(format, Format::Au) {
        let mut plugin = Hosted::new(&BUNDLE, format, None);
        plugin
            .chain
            .open_editor_without_focus(0)
            .expect("plughost opens and closes the plugin's editor");
        let opened = editor_size(&mut plugin);
        let state = plugin
            .chain
            .save_state(0, plughost::StatePurpose::Project)
            .expect("the plugin saves its state");
        plugin
            .chain
            .restore_state(0, &at_zoom(&state, 1.25), plughost::StatePurpose::Project)
            .expect("the plugin restores its state");
        // A zoom the screen holds: the editor fits a larger size to the screen.
        let zoomed = scaled(opened, 1.25);
        eventually(
            &format!("the open AU view takes the state's zoom, from {opened:?} to {zoomed:?}"),
            || (editor_size(&mut plugin) == zoomed).then_some(()),
        );
        plugin
            .chain
            .close_editor(0)
            .expect("plughost opens and closes the plugin's editor");
        return;
    }
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    plugin
        .chain
        .open_editor_without_focus(0)
        .expect("plughost opens and closes the plugin's editor");
    let opened = editor_size(&mut plugin);
    let project = |plugin: &mut Hosted| {
        plugin
            .chain
            .save_state(0, plughost::StatePurpose::Project)
            .expect("the plugin saves its state")
    };
    let before = project(&mut plugin);
    let zoomed = resize_editor(&mut plugin, scaled(opened, 1.25));
    // The probe keeps the zoom its editor draws at from the next frame it draws.
    let at_zoom = eventually("the probe keeps the editor's new zoom", || {
        Some(project(&mut plugin)).filter(|state| *state != before)
    });
    assert_eq!(resize_editor(&mut plugin, (1, 1)), opened);
    // The open editor goes on in its window, opening at the state's zoom. An editor opening larger than the room the
    // screen leaves below and beside its window fits its size to that room, keeping its proportions; the room depends on
    // where the host opened the window, and plughost's window has the editor's size before its scale as the editor
    // opens in it again.
    plugin
        .chain
        .restore_state(0, &at_zoom, plughost::StatePurpose::Project)
        .expect("the plugin restores its state");
    let restored = editor_size(&mut plugin);
    assert!(
        restored == zoomed
            || (restored.0 > opened.0
                && restored.0 < zoomed.0
                && keeps_the_ratio(restored, opened)),
        "the editor opens at the state's zoom, {zoomed:?} or fitted to the screen, from {opened:?}: {restored:?}"
    );
    plugin
        .chain
        .close_editor(0)
        .expect("plughost opens and closes the plugin's editor");
}

pub fn each_parameter_is_listed_in_its_group(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    let (gain, lookahead, key) = (parameter(GAIN), parameter(LOOKAHEAD), parameter(KEY));
    for (parameter, group) in [(gain, "Level"), (lookahead, "Timing"), (key, "Key")] {
        let details = plugin
            .chain
            .parameter_details(0, u64::from(parameter.numeric_id()))
            .expect("plughost loads the plugin");
        // From the root, which VST3 and AU name too, to the group the parameter is in.
        let innermost = details
            .groups
            .and_then(|groups| groups.last().map(|group| group.name.clone()));
        assert_eq!(innermost.as_deref(), Some(group), "{}", parameter.id());
    }
    let details = plugin
        .chain
        .parameter_details(0, u64::from(parameter(SNAP).numeric_id()))
        .expect("plughost loads the plugin");
    let names: Vec<String> = details
        .groups
        .unwrap_or_default()
        .into_iter()
        .map(|group| group.name)
        .collect();
    // From the root or not, the group's path is what the names end in.
    let path: &[&str] = match format {
        Format::Vst3 => &["Checks", "Range"],
        Format::Clap => &["Checks", "Range"],
        #[cfg(target_os = "macos")]
        Format::Au => &["Checks/Range"],
    };
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    assert!(names.ends_with(path), "{names:?}");
}

pub fn the_factory_presets_are_listed_and_set_their_values(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    let (gain, lookahead) = (parameter(GAIN), parameter(LOOKAHEAD));
    let presets = plugin.factory_presets();
    let names: Vec<&str> = presets.iter().map(|preset| preset.name.as_str()).collect();
    assert_eq!(names, ["Quiet", "Look ahead"]);
    plugin.choose(&presets[0]);
    assert_eq!(
        plugin.value(gain.numeric_id()),
        Some(gain.normalized(-12.0))
    );
    // A preset sets the parameters it does not name to their defaults.
    plugin.choose(&presets[1]);
    assert_eq!(plugin.value(gain.numeric_id()), Some(gain.normalized(0.0)));
    assert_eq!(
        plugin.value(lookahead.numeric_id()),
        Some(lookahead.normalized(2.0))
    );
}

pub fn a_state_saved_by_0_1_0_brings_its_parameters_back(format: Format) {
    let saved: &[u8] = match format {
        Format::Vst3 => include_bytes!("states/0.1.0/vst3.state"),
        Format::Clap => include_bytes!("states/0.1.0/clap.state"),
        #[cfg(target_os = "macos")]
        Format::Au => include_bytes!("states/0.1.0/au.state"),
    };
    let mut plugin = Hosted::new(&BUNDLE, format, Some(state(saved)));
    let (gain, lookahead) = (parameter(GAIN), parameter(LOOKAHEAD));
    assert_eq!(plugin.value(gain.numeric_id()), Some(gain.normalized(3.5)));
    assert_eq!(
        plugin.value(lookahead.numeric_id()),
        Some(lookahead.normalized(1.0))
    );
    assert_eq!(plugin.take_restart(), 64);
}

/// The AU state saved by 0.1.0 with its class info's parameter data broken as a host may break it: the count of the
/// parameters that follow, after the scope and the element, made far more than the data holds.
#[cfg(target_os = "macos")]
pub fn an_au_state_whose_parameter_data_runs_short_brings_its_parameters_back(format: Format) {
    if !matches!(format, Format::Au) {
        skip("the class info's parameter data is an AU's alone");
    }
    let mut saved = include_bytes!("states/0.1.0/au.state").to_vec();
    let count: [u8; 12] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2];
    let at = saved
        .windows(count.len())
        .position(|bytes| bytes == count)
        .expect("the AU state holds the parameter data of the global scope's first element");
    saved[at + 8..at + 12].copy_from_slice(&0x7FFF_FFFF_u32.to_be_bytes());
    let mut plugin = Hosted::new(&BUNDLE, format, Some(state(&saved)));
    let (gain, lookahead) = (parameter(GAIN), parameter(LOOKAHEAD));
    assert_eq!(plugin.value(gain.numeric_id()), Some(gain.normalized(3.5)));
    assert_eq!(
        plugin.value(lookahead.numeric_id()),
        Some(lookahead.normalized(1.0))
    );
}

pub fn automation_within_a_block_takes_effect_at_its_frame(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    let gain = parameter(GAIN);
    // Past the first block, inside the second.
    let at = 700;
    let input = vec![0.5; LENGTH];
    let output = plugin.play_automated(&input, &[(gain.numeric_id(), at, gain.normalized(-6.0))]);
    // Before the change the gain is still 0 dB; from it, it ramps down, and once ramped it is -6 dB.
    assert_close(&output[..at], &input[..at]);
    assert!(output[at] < input[at], "frame {at}: {}", output[at]);
    let ramped = at + (SAMPLE_RATE * RAMP_SECONDS) as usize;
    assert_close(
        &output[ramped..],
        &delayed(&input, 0, 10f32.powf(-6.0 / 20.0))[ramped..],
    );
}

/// The key's channels the tests play: falling ramps, unlike the input's and each other's.
fn key(layout: Layout) -> Vec<Vec<f32>> {
    (1..=layout.channels())
        .map(|channel| {
            (0..LENGTH)
                .map(|frame| -(frame as f32) / (2_000.0 * channel as f32))
                .collect()
        })
        .collect()
}

/// Listening to a key of `key` with main buses of `main`, each output channel is its key channel, a mono key on every
/// one, delayed by the lookahead.
fn listened(format: Format, main: Layout, key: Layout) {
    let mut plugin = Hosted::with_key(&BUNDLE, format, main, key);
    let (listen, lookahead) = (parameter(KEY), parameter(LOOKAHEAD));
    plugin.set(listen.numeric_id(), listen.normalized(KEY_LISTEN as f64));
    plugin.set(lookahead.numeric_id(), lookahead.normalized(1.0));
    assert_eq!(plugin.take_restart(), 64);
    let key = self::key(key);
    let output = plugin.play_keyed(&ramp(), &key);
    assert_eq!(output.len(), main.channels());
    for (channel, output) in output.iter().enumerate() {
        assert_close(output, &delayed(&key[channel.min(key.len() - 1)], 64, 1.0));
    }
}

pub fn a_mono_key_listened_to_is_the_output(format: Format) {
    listened(format, Layout::Stereo, Layout::Mono);
}

pub fn a_stereo_key_listened_to_is_the_output(format: Format) {
    listened(format, Layout::Stereo, Layout::Stereo);
}

pub fn a_5_1_key_listened_to_is_the_output_of_5_1(format: Format) {
    listened(format, Layout::Surround51, Layout::Surround51);
}

/// Without its Return, the probe's Send carries the main input, a mono input on both its channels, and the main output
/// is the input as it is without the Send.
pub fn without_a_return_the_send_carries_the_main_input(format: Format) {
    for main in [Layout::Mono, Layout::Stereo] {
        let mut plugin = Hosted::with_aux(&BUNDLE, format, main, None, ("Send", Layout::Stereo));
        let input = channels(main);
        let output = plugin.play_with(Play::new(LENGTH).input(&input)).channels;
        assert_eq!(output.len(), main.channels() + 2, "{main:?}");
        assert_eq!(output[..main.channels()], input[..], "{main:?} main output");
        for (channel, send) in output[main.channels()..].iter().enumerate() {
            assert_eq!(
                *send,
                input[channel.min(input.len() - 1)],
                "{main:?} Send {channel}"
            );
        }
    }
}

/// With its Return, the probe's Send carries it, and the main output is the input as it is without them.
pub fn the_send_carries_the_return(format: Format) {
    let mut plugin = Hosted::with_aux(
        &BUNDLE,
        format,
        Layout::Stereo,
        Some(("Return", Layout::Stereo)),
        ("Send", Layout::Stereo),
    );
    let (input, returned) = (channels(Layout::Stereo), key(Layout::Stereo));
    let output = plugin
        .play_with(Play::new(LENGTH).input(&input).aux(&returned))
        .channels;
    assert_eq!(output.len(), 4);
    assert_eq!(output[..2], input[..]);
    assert_eq!(output[2..], returned[..]);
}

/// An AU host may set the probe's stereo Return to mono, as Logic does on a mono track: the Send carries it on both
/// channels.
#[cfg(target_os = "macos")]
pub fn a_mono_return_on_its_stereo_input_reaches_both_channels(format: Format) {
    if !matches!(format, Format::Au) {
        skip("an auxiliary input takes another layout than its own in an AU alone");
    }
    let mut plugin = Hosted::with_aux(
        &BUNDLE,
        format,
        Layout::Stereo,
        Some(("Return", Layout::Mono)),
        ("Send", Layout::Stereo),
    );
    let (input, returned) = (channels(Layout::Stereo), key(Layout::Mono));
    let output = plugin
        .play_with(Play::new(LENGTH).input(&input).aux(&returned))
        .channels;
    assert_eq!(output.len(), 4);
    assert_eq!(output[..2], input[..]);
    assert_eq!(output[2], returned[0]);
    assert_eq!(output[3], returned[0]);
}

/// The probe's Send carries the input before the gain, delayed by the lookahead as the main output is.
pub fn the_send_carries_the_input_before_the_gain_delayed_by_the_lookahead(format: Format) {
    let mut plugin = Hosted::with_aux(
        &BUNDLE,
        format,
        Layout::Stereo,
        None,
        ("Send", Layout::Stereo),
    );
    let (gain, lookahead) = (parameter(GAIN), parameter(LOOKAHEAD));
    plugin.set(gain.numeric_id(), gain.normalized(-12.0));
    plugin.set(lookahead.numeric_id(), lookahead.normalized(1.0));
    assert_eq!(plugin.take_restart(), 64);
    let input = channels(Layout::Stereo);
    let output = plugin.play_with(Play::new(LENGTH).input(&input)).channels;
    assert_eq!(output.len(), 4);
    let lowered = 10f32.powf(-12.0 / 20.0);
    for channel in 0..2 {
        assert_close(&output[channel], &delayed(&input[channel], 64, lowered));
        assert_close(&output[2 + channel], &delayed(&input[channel], 64, 1.0));
    }
}

/// The probe's control voltage carries the gain, and with Drive Kind at Reduction how far it lowers the level; its bus
/// is named for it, which the host reads again once told.
pub fn an_auxiliary_bus_s_name_that_reads_a_parameter_reaches_the_host_as_it_changes(
    format: Format,
) {
    let mut plugin = Hosted::with_aux(
        &BUNDLE,
        format,
        Layout::Stereo,
        None,
        (GAIN_CV, Layout::Mono),
    );
    let names = |plugin: &mut Hosted| {
        plugin
            .chain
            .audio_buses(0)
            .expect("plughost loads the plugin")
            .into_iter()
            .map(|bus| bus.name)
            .collect::<Vec<_>>()
    };
    assert!(names(&mut plugin).iter().any(|name| name == GAIN_CV));
    let (gain, kind) = (parameter(GAIN), parameter(DRIVE_KIND));
    plugin.set(gain.numeric_id(), gain.normalized(-12.0));
    let input = channels(Layout::Stereo);
    let lowered = 10f32.powf(-12.0 / 20.0);
    let voltage = |plugin: &mut Hosted| {
        let output = plugin.play_with(Play::new(LENGTH).input(&input)).channels;
        assert_eq!(output.len(), 3);
        output[2][LENGTH - 1]
    };
    assert!((voltage(&mut plugin) - lowered).abs() < 1e-4);
    plugin.set(kind.numeric_id(), kind.normalized(1.0));
    assert!((voltage(&mut plugin) - (1.0 - lowered)).abs() < 1e-4);
    let renamed = |names: Vec<String>| {
        (names.iter().any(|name| name == REDUCTION_CV) && names.iter().all(|name| name != GAIN_CV))
            .then_some(())
    };
    match format {
        Format::Clap => eventually("the host reads the bus's new name", || {
            renamed(names(&mut plugin))
        }),
        // plughost keeps the names it read as it prepared the plugin.
        Format::Vst3 => {
            let state = plugin
                .chain
                .save_state(0, plughost::StatePurpose::Project)
                .expect("plughost saves the plugin's state");
            let mut opened = Hosted::new(&BUNDLE, format, Some(state));
            assert_eq!(renamed(names(&mut opened)), Some(()));
        }
        // The AU v3 classes plughost hosts an AU through keep the names of its first moment; the AudioToolbox tests
        // read them.
        #[cfg(target_os = "macos")]
        Format::Au => {}
    }
}

/// A rising ramp on each of `layout`'s channels, each steeper than the one before, so that each channel shows as its
/// own.
fn channels(layout: Layout) -> Vec<Vec<f32>> {
    (1..=layout.channels())
        .map(|channel| {
            ramp()
                .iter()
                .map(|sample| sample * channel as f32)
                .collect()
        })
        .collect()
}

/// In each layout the format offers, Solo set to each of the layout's speakers leaves only the channel that feeds it,
/// at its index in plugframe's order; a speaker the layout lacks leaves silence, and Off every channel.
pub fn in_each_layout_solo_leaves_only_its_speaker_s_channel(format: Format) {
    let solo = parameter(SOLO);
    for &(layout, speakers) in layouts(format) {
        let mut plugin = Hosted::with_layout(&BUNDLE, format, layout);
        let input = channels(layout);
        assert_eq!(plugin.play_channels(&input), input, "{layout:?} Off");
        for (choice, &speaker) in SPEAKERS.iter().enumerate() {
            plugin.set(solo.numeric_id(), solo.normalized((choice + 1) as f64));
            let output = plugin.play_channels(&input);
            for (channel, (output, input)) in output.iter().zip(&input).enumerate() {
                let kept = speakers.index(speaker) == Some(channel);
                let expected = if kept {
                    input.clone()
                } else {
                    vec![0.0; LENGTH]
                };
                assert_eq!(
                    *output, expected,
                    "{layout:?} Solo {speaker:?} channel {channel}"
                );
            }
        }
    }
}

/// In each layout the format offers, the bypassed probe passes each channel on as it came, delayed by the latency.
pub fn in_each_layout_bypassed_each_channel_passes_delayed_by_the_latency(format: Format) {
    let (gain, lookahead) = (parameter(GAIN), parameter(LOOKAHEAD));
    for &(layout, _) in layouts(format) {
        let mut plugin = Hosted::with_layout(&BUNDLE, format, layout);
        plugin.set(gain.numeric_id(), gain.normalized(-12.0));
        plugin.set(lookahead.numeric_id(), lookahead.normalized(1.0));
        assert_eq!(plugin.take_restart(), 64, "{layout:?}");
        plugin.bypass();
        let input = channels(layout);
        let output = plugin.play_channels(&input);
        assert_eq!(output.len(), input.len(), "{layout:?}");
        for (output, input) in output.iter().zip(&input) {
            assert_close(&output[CROSSFADE..], &delayed(input, 64, 1.0)[CROSSFADE..]);
        }
    }
}

/// A host that asks for main buses of a layout the probe does not take, second-order ambisonics, is refused them.
pub fn a_main_layout_the_plugin_does_not_take_is_refused(format: Format) {
    let (took, main, _) =
        Hosted::asked_layouts(&BUNDLE, format, Layout::Ambisonics2, Layout::Stereo);
    assert!(!took);
    assert_ne!(main, Some(Layout::Ambisonics2));
}

pub fn without_a_key_listening_is_silent(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    let listen = parameter(KEY);
    plugin.set(listen.numeric_id(), listen.normalized(KEY_LISTEN as f64));
    let output = plugin.play(&ramp());
    assert!(output.iter().all(|&sample| sample == 0.0));
}

/// A host that asks at once for mono main buses and a key in second-order ambisonics, which the probe cannot take, is
/// refused the key.
/// A VST3 host is not refused the main buses for it: the VST3 interface asks a plugin to take what it can of the
/// arrangements, the main buses' first. An AU host sets each element's format of its own. A CLAP host's configuration
/// is taken whole or not at all, and leaves the main buses as they were.
pub fn a_key_refused_with_the_main_layout_leaves_the_main_layout_as_its_format_does(
    format: Format,
) {
    let (took, main, key) =
        Hosted::asked_layouts(&BUNDLE, format, Layout::Mono, Layout::Ambisonics2);
    let expected_main = match format {
        Format::Clap => Layout::Stereo,
        _ => Layout::Mono,
    };
    assert!(!took);
    assert_eq!(main, Some(expected_main), "main");
    assert_ne!(key, Some(Layout::Ambisonics2), "key");
}

pub fn echo_repeats_the_output_and_tells_the_host_its_tail(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    let echo = parameter(ECHO);
    let repeat = echo_samples(SAMPLE_RATE);
    assert_eq!(plugin.chain.tail(), plughost::Tail::Samples(0));
    plugin.set(echo.numeric_id(), 1.0);
    let mut input = vec![0.0; repeat + 100];
    input[0] = 1.0;
    let output = plugin.play(&input);
    assert_eq!(output[0], 1.0);
    assert_eq!(output[repeat], 0.5);
    assert!(
        output
            .iter()
            .enumerate()
            .all(|(frame, sample)| frame == 0 || frame == repeat || *sample == 0.0)
    );
    assert_eq!(plugin.chain.tail(), plughost::Tail::Samples(repeat as u32));
}

/// Takes what the host was told as it prepared the plugin, as an AU tells the latency it initializes with, so that a
/// test sees only what it brings about; nothing of the latency is to be told then.
fn told_nothing_yet(plugin: &mut Hosted) {
    plugin.latency_told();
    assert!(!plugin.latency_told(), "the host is told of no latency yet");
}

/// The probe with Measure on, the host told of the latency its processor measured: Measure on, it measures as it
/// processes, and tells the host on the audio thread; the host hears of it on its main thread, between its requests.
/// The input to play next.
fn measured(format: Format) -> (Hosted, Vec<f32>) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    // Before Measure is on: for a CLAP plugin the host learns of a latency by playing a frame, which Measure measures.
    told_nothing_yet(&mut plugin);
    let measure = parameter(MEASURE);
    plugin.set(measure.numeric_id(), 1.0);
    let input = ramp();
    // One block, which measures: a CLAP host that hears of the latency before a next block refuses to process it until
    // the plugin is prepared again, as `latency_told` asks, and fails this one if it hears of it before the block's end.
    let block = vec![input[..BLOCK].to_vec(); 2];
    match plugin.try_play_with(Play::new(BLOCK).input(&block)) {
        Err(error)
            if matches!(format, Format::Clap) && error.kind() == FailureKind::RestartRequired => {}
        played => {
            played.expect("the plugin processes the block");
        }
    }
    eventually("the host is told of the measured latency", || {
        plugin.latency_told().then_some(())
    });
    (plugin, input)
}

pub fn a_latency_the_processor_measures_is_told_to_the_host(format: Format) {
    measured(format);
}

/// The processor has the main thread call the plugin as Measure turns on, with no editor open.
pub fn a_call_the_processor_asks_for_comes_on_the_main_thread(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    plugin.play(&ramp()[..BLOCK]);
    let calls = |plugin: &mut Hosted| {
        seen(&saved(plugin, plughost::StatePurpose::Project)).main_thread_calls
    };
    assert_eq!(calls(&mut plugin), 0);
    plugin.set(parameter(MEASURE).numeric_id(), 1.0);
    plugin.play(&ramp()[..BLOCK]);
    let came = eventually("the main thread calls the plugin", || {
        Some(calls(&mut plugin)).filter(|&calls| calls > 0)
    });
    assert_eq!(came, 1);
}

/// A VST3 host takes a latency it is told of by activating the plugin again, and an AU host by reading it, both of
/// which plughost's reset does on the instance that measured it. A CLAP host activates the plugin that asked again, as
/// plughost does to prepare its slot again.
pub fn a_measured_latency_the_host_takes_delays_the_output(format: Format) {
    let (mut plugin, input) = measured(format);
    if matches!(format, Format::Clap) {
        plugin
            .chain
            .reprepare_slot(0)
            .expect("plughost loads the plugin");
    } else {
        plugin.chain.reset().expect("plughost resets the plugin");
    }
    assert_eq!(plugin.chain.latency(), MEASURED_SAMPLES);
    assert_close(
        &plugin.play(&input),
        &delayed(&input, MEASURED_SAMPLES as usize, 1.0),
    );
}

pub fn a_parameter_s_text_is_plugframe_s_in_every_format(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    for (parameter, plain) in [
        (parameter(GAIN), -6.5),
        (parameter(FREQUENCY), 440.0),
        (parameter(LOOKAHEAD), 1.0),
    ] {
        let id = u64::from(parameter.numeric_id());
        // Normalized as the format's host normalizes it, which for CLAP and AU spans their plain ranges linearly.
        let normalized = plugin
            .chain
            .parameter_to_normalized(0, id, plain)
            .expect("plughost gives the parameter's text and reads it back");
        let text = plugin
            .chain
            .parameter_text(0, id, normalized)
            .expect("plughost gives the parameter's text and reads it back");
        // A CLAP host shows the text alone, so CLAP's has the unit; the others' hosts show the unit beside it.
        let expected = match (format, parameter.unit()) {
            (Format::Clap, unit) if !unit.is_empty() => format!("{} {unit}", parameter.text(plain)),
            _ => parameter.text(plain),
        };
        assert_eq!(text, expected, "{}", parameter.id());
        let read = plugin
            .chain
            .parameter_from_text(0, id, &text)
            .expect("plughost gives the parameter's text and reads it back");
        assert!(
            (read - normalized).abs() < 1e-6,
            "{}: {read}",
            parameter.id()
        );
    }
}

pub fn a_parameter_of_more_steps_than_a_surface_takes_keeps_every_step(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    let fine = parameter(FINE);
    let details = plugin
        .chain
        .parameter_details(0, u64::from(fine.numeric_id()))
        .expect("plughost loads the plugin");
    // An AU parameter has steps only as a list of names; a stepped one is a range of whole values.
    #[cfg(target_os = "macos")]
    let steps = if matches!(format, Format::Au) {
        0
    } else {
        FINE_STEPS as u32
    };
    #[cfg(not(target_os = "macos"))]
    let steps = FINE_STEPS as u32;
    assert_eq!(details.info.step_count, steps);
    for step in [4_095.0, f64::from(FINE_STEPS)] {
        plugin.set(fine.numeric_id(), fine.normalized(step));
        assert_eq!(plugin.value(fine.numeric_id()), Some(fine.normalized(step)));
    }
}

pub fn a_taper_s_ends_read_as_negative_infinity_and_its_label_in_every_format(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    let threshold = parameter(THRESHOLD);
    let id = u64::from(threshold.numeric_id());
    for (normalized, plain, text) in [(0.0, f64::NEG_INFINITY, "-inf"), (1.0, 0.0, "Auto")] {
        let shown = plugin
            .chain
            .parameter_text(0, id, normalized)
            .expect("plughost gives the parameter's text and reads it back");
        // A CLAP host shows the text alone, its unit after a number but not after a label of the taper's own.
        let expected = match format {
            Format::Clap => threshold.text_with_unit(plain),
            _ => text.to_owned(),
        };
        assert_eq!(shown, expected);
        let read = plugin
            .chain
            .parameter_from_text(0, id, &shown)
            .expect("plughost gives the parameter's text and reads it back");
        assert_eq!(read, normalized, "{shown}");
        plugin.set(threshold.numeric_id(), normalized);
        assert_eq!(plugin.value(threshold.numeric_id()), Some(normalized));
    }
}

/// What the probe last saw, as `state`, a project's, keeps it: the probe's own bytes start four bytes, its zoom, before
/// `SEEN_MARK`, wherever the format puts them.
fn seen(state: &plughost::PluginState) -> SeenRecord {
    let component = state.component();
    let mark = component
        .windows(SEEN_MARK.len())
        .position(|bytes| bytes == SEEN_MARK)
        .expect("the state file holds a state plughost saved");
    component
        .get(mark.saturating_sub(4)..)
        .and_then(plugframe_probe::seen_in)
        .expect("the state file holds a state plughost saved")
}

pub fn a_project_keeps_the_mode_transport_and_host_the_processor_last_saw(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    plugin.play(&ramp());
    let state = plugin
        .chain
        .save_state(0, plughost::StatePurpose::Project)
        .expect("the plugin saves its state");
    let seen = seen(&state);
    // Offline, as plughost processes unless told otherwise, playing, at the last block's start.
    let last_block = (LENGTH - 1) / plugframe_test_host::BLOCK * plugframe_test_host::BLOCK;
    assert_eq!(
        (seen.mode, seen.playing, seen.position),
        (3, true, Some(last_block as i64))
    );
    // plughost's steady count goes on from 0 as its position does, and an AU host has none.
    let steady = match format {
        Format::Vst3 | Format::Clap => Some(last_block as i64),
        #[cfg(target_os = "macos")]
        Format::Au => None,
    };
    assert_eq!(seen.steady_position, steady);
    // plughost names itself to a VST3 and a CLAP plugin, and sets no AU host identifier.
    let named = seen
        .host
        .as_ref()
        .and_then(|host| host.name.as_deref())
        .is_some_and(|name| !name.is_empty());
    #[cfg(target_os = "macos")]
    let au = matches!(format, Format::Au);
    #[cfg(not(target_os = "macos"))]
    let au = false;
    assert_eq!(named, !au, "{seen:?}");
}

/// Saves `plugin`'s state for `purpose`.
fn saved(plugin: &mut Hosted, purpose: plughost::StatePurpose) -> plughost::PluginState {
    plugin
        .chain
        .save_state(0, purpose)
        .expect("the plugin saves its state")
}

/// What `state`, a CLAP plugin's, holds: each parameter's value by id, and the probe's zoom and Name, which start and
/// end its own bytes.
fn kept(state: &plughost::PluginState) -> (Vec<(String, f64)>, Vec<u8>, Vec<u8>) {
    let (values, own) = plugframe::state::decode(state.component())
        .expect("a CLAP plugin's state is plugframe's")
        .into_parts();
    let after_mark = 4 + SEEN_MARK.len();
    let record = usize::from(u16::from_le_bytes([own[after_mark], own[after_mark + 1]]));
    (
        values,
        own[..4].to_vec(),
        own[after_mark + 2 + record..].to_vec(),
    )
}

pub fn a_duplicate_holds_what_a_project_does_and_says_it_is_one(format: Format) {
    if !matches!(format, Format::Clap) {
        skip("only a CLAP host says that a state is a duplicate's");
    }
    let mut original = Hosted::new(&BUNDLE, format, None);
    // The zoom and the Name are the editor's to set: they come from a project's state made here.
    let mut own = 1.25_f32.to_le_bytes().to_vec();
    own.extend_from_slice(SEEN_MARK);
    own.extend_from_slice(&0_u16.to_le_bytes());
    own.extend_from_slice("프로브".as_bytes());
    let parameters = Parameters::new(Probe::PARAMETERS);
    parameters.set_plain(GAIN, 3.5);
    parameters.set_plain(LOW_LATENCY, 1.0);
    parameters.set_plain(parameters.bypass_index(), 1.0);
    let project = plughost::PluginState::new(
        &original.chain.plugins()[0],
        plugframe::state::encode(&parameters, &own, StateKind::Project),
        None,
    );
    original
        .chain
        .restore_state(0, &project, plughost::StatePurpose::Project)
        .expect("the plugin restores its state");
    let of_original = saved(&mut original, plughost::StatePurpose::Project);
    assert_eq!(seen(&of_original).restored, None);

    let duplicate = saved(&mut original, plughost::StatePurpose::Duplicate);
    let mut copy = Hosted::new(&BUNDLE, format, None);
    copy.chain
        .restore_state(0, &duplicate, plughost::StatePurpose::Duplicate)
        .expect("the plugin restores its state");
    let of_copy = saved(&mut copy, plughost::StatePurpose::Project);
    assert_eq!(kept(&of_copy), kept(&project));
    assert_eq!(seen(&of_copy).restored, Some(StateKind::Duplicate));
}

pub fn the_track_the_host_tells_reaches_the_plugin_as_its_format_carries_it(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    for (name, [red, green, blue], kind, told_kind) in [
        (
            "Vocals",
            [200, 30, 10],
            plughost::TrackKind::Return,
            plugframe::TrackKind::Return,
        ),
        (
            "Lead",
            [1, 2, 3],
            plughost::TrackKind::Bus,
            plugframe::TrackKind::Bus,
        ),
    ] {
        let track = plughost::TrackInfo::new(name)
            .with_color(plughost::TrackColor::rgb(red, green, blue))
            .with_kind(kind);
        plugin
            .chain
            .set_track_info(Some(track))
            .expect("plughost tells the plugin the track, which its state then keeps");
        let state = plugin
            .chain
            .save_state(0, plughost::StatePurpose::Project)
            .expect("the plugin saves its state");
        let told = seen(&state)
            .track
            .expect("plughost tells the plugin the track, which its state then keeps");
        // An AU is told the name alone; only CLAP tells what the track is.
        #[cfg(target_os = "macos")]
        let au = matches!(format, Format::Au);
        #[cfg(not(target_os = "macos"))]
        let au = false;
        assert_eq!(told.name.as_deref(), Some(name));
        assert_eq!(told.color, (!au).then_some([red, green, blue, 255]));
        let clap = matches!(format, Format::Clap);
        assert_eq!(
            told.kind,
            if clap {
                told_kind
            } else {
                plugframe::TrackKind::Plain
            }
        );
    }
}

pub fn a_read_only_parameter_shows_the_host_what_the_processor_measured(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    let gain = parameter(GAIN);
    plugin.set(gain.numeric_id(), gain.normalized(-6.0));
    plugin.set(parameter(SHOW_LEVELS).numeric_id(), 1.0);
    plugin.play(&vec![0.5; LENGTH]);
    let half = 20.0 * 0.5f64.log10();
    for (shown, expected) in [(PEAK, half - 6.0), (GAIN_REDUCTION, -6.0)] {
        let parameter = parameter(shown);
        let id = parameter.numeric_id();
        let details = plugin
            .chain
            .parameter_details(0, u64::from(id))
            .expect("plughost loads the plugin");
        assert!(details.info.flags.read_only, "{}", parameter.id());
        assert!(!details.info.flags.automatable, "{}", parameter.id());
        let value = plugin
            .value(id)
            .map(|normalized| parameter.plain(normalized));
        assert!(
            value.is_some_and(|value| (value - expected).abs() < 0.01),
            "{} is {value:?}, not {expected}",
            parameter.id()
        );
    }
}

pub fn an_interval_and_a_reversed_control_reach_each_format_s_host(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    let (snap, depth) = (parameter(SNAP), parameter(DEPTH));
    // VST3's hosts have the control's position; CLAP's and AU's have the plain range, from its least.
    let depth_at_a_quarter = match format {
        Format::Vst3 => -15.0,
        _ => -45.0,
    };
    for (parameter, normalized, plain) in [
        (snap, 0.55, 1.5),
        (snap, 0.52, 0.0),
        (depth, 0.25, depth_at_a_quarter),
    ] {
        let id = u64::from(parameter.numeric_id());
        let details = plugin
            .chain
            .parameter_details(0, id)
            .expect("plughost loads the plugin");
        assert_eq!(details.info.step_count, 0, "{}", parameter.id());
        let text = plugin
            .chain
            .parameter_text(0, id, normalized)
            .expect("plughost gives the parameter's text and reads it back");
        let expected = match format {
            Format::Clap => parameter.text_with_unit(plain),
            _ => parameter.text(plain),
        };
        assert_eq!(text, expected, "{} at {normalized}", parameter.id());
    }
    plugin.set(depth.numeric_id(), 0.25);
    assert_eq!(plugin.value(depth.numeric_id()), Some(0.25));
}

pub fn a_hidden_parameter_is_not_the_host_s_to_show_or_set(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    let id = u64::from(parameter(MARK.index()).numeric_id());
    let listed = plugin
        .chain
        .parameters(0)
        .expect("plughost loads the plugin")
        .into_iter()
        .find(|(info, _)| info.id == id);
    match format {
        #[cfg(target_os = "macos")]
        Format::Au => assert!(listed.is_none(), "{listed:?}"),
        Format::Vst3 | Format::Clap => {
            let (info, value) = listed.expect("the host reads the parameter's flags");
            assert!(info.flags.hidden && info.flags.read_only);
            assert!(!info.flags.automatable);
            assert_eq!(value, Some(0.0));
        }
    }
}

pub fn a_vst3_host_finds_parameters_by_their_functions(format: Format) {
    if !matches!(format, Format::Vst3) {
        skip("only VST3 lets a host find a parameter by its function");
    }
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    for (function, index) in [
        (
            plughost::ParameterFunction::LowLatencyMode,
            LOW_LATENCY.index(),
        ),
        (
            plughost::ParameterFunction::GainReduction,
            GAIN_REDUCTION.index(),
        ),
    ] {
        let found = plugin
            .chain
            .parameter_for_function(0, function)
            .expect("plughost asks the plugin for the parameter of a function");
        assert_eq!(found, Some(u64::from(parameter(index).numeric_id())));
    }
}

pub fn a_vst3_host_finds_the_class_the_probe_replaces_and_its_parameters(format: Format) {
    if !matches!(format, Format::Vst3) {
        skip("only VST3 lets a plugin take the place of another class");
    }
    let [a, b, c, d] = OLD_CLASS;
    let old = plughost::PluginId::new(
        plughost::PluginFormat::Vst3,
        format!("{a:08X}{b:08X}{c:08X}{d:08X}"),
    );
    let (_, found) = scan_vst3(&BUNDLE);
    assert_eq!(found.replaces, std::slice::from_ref(&old));
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    let mut moved = |id| {
        plugin
            .chain
            .compatible_parameter(0, &old, id)
            .expect("plughost asks the plugin for the parameter in an old one's place")
    };
    assert_eq!(moved(7), Some(u64::from(parameter(GAIN).numeric_id())));
    assert_eq!(moved(3), Some(u64::from(plugframe::BYPASS.numeric_id())));
    assert_eq!(moved(0), None, "a parameter the probe does not list");
}

pub fn the_remote_control_pages_are_the_probe_s_in_order(format: Format) {
    if !matches!(format, Format::Clap) {
        skip("only CLAP has remote control pages");
    }
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    let pages = plugin
        .chain
        .remote_control_pages(0)
        .expect("plughost reads the plugin's remote control pages");
    let id = |name: &str| {
        Probe::PARAMETERS
            .iter()
            .find(|parameter| parameter.id() == name)
            .map(|parameter| u64::from(parameter.numeric_id()))
    };
    let read: Vec<_> = pages
        .iter()
        .map(|page| (page.section.as_str(), page.name.as_str(), page.parameters))
        .collect();
    assert_eq!(
        read,
        [
            (
                "",
                "Main",
                [
                    id("gain"),
                    id("lookahead"),
                    id("low_latency"),
                    id("key"),
                    id("solo"),
                    id("echo"),
                    None,
                    None
                ]
            ),
            (
                "Checks",
                "Checks",
                [
                    id("frequency"),
                    None,
                    id("fine_steps"),
                    id("threshold"),
                    id("measure"),
                    None,
                    None,
                    None
                ]
            ),
        ]
    );
}

pub fn a_text_that_reads_another_parameter_follows_it_in_every_format(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    let drive = u64::from(parameter(DRIVE).numeric_id());
    let kind = parameter(DRIVE_KIND).numeric_id();
    let text = |plugin: &mut Hosted| {
        let normalized = plugin
            .chain
            .parameter_to_normalized(0, drive, 6.0)
            .expect("plughost gives the parameter's text and reads it back");
        let text = plugin
            .chain
            .parameter_text(0, drive, normalized)
            .expect("plughost gives the parameter's text and reads it back");
        let read = plugin
            .chain
            .parameter_from_text(0, drive, &text)
            .expect("plughost gives the parameter's text and reads it back");
        assert!((read - normalized).abs() < 1e-6, "{text}: {read}");
        text
    };
    assert_eq!(text(&mut plugin), "+6.0 dB");
    let reduction = plugin
        .chain
        .parameter_to_normalized(0, u64::from(kind), 1.0)
        .expect("plughost gives the parameter's text and reads it back");
    plugin.set(kind, reduction);
    assert_eq!(text(&mut plugin), "6.0 dB less");
}

pub fn a_name_that_reads_another_parameter_reaches_the_host_as_it_changes(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    let drive = u64::from(parameter(DRIVE).numeric_id());
    let kind = parameter(DRIVE_KIND).numeric_id();
    let name = |plugin: &mut Hosted| {
        plugin
            .chain
            .parameters(0)
            .expect("plughost loads the plugin")
            .into_iter()
            .find(|(info, _)| info.id == drive)
            .map(|(info, _)| info.title)
            .expect("the plugin lists the parameter")
    };
    assert_eq!(name(&mut plugin), parameter(DRIVE).name());
    // What the plugin told as it loaded, left out.
    let _ = plugin
        .chain
        .take_parameter_events(0)
        .expect("plughost reports what the plugin told it");
    let reduction = plugin
        .chain
        .parameter_to_normalized(0, u64::from(kind), 1.0)
        .expect("plughost gives the parameter's text and reads it back");
    plugin.set(kind, reduction);
    // The processor sees Drive Kind change as it processes, and tells the host, which hears of it on its main thread.
    plugin.play(&[0.0; BLOCK]);
    eventually("the host is told the names changed", || {
        plugin
            .chain
            .take_parameter_events(0)
            .expect("plughost reports what the plugin told it")
            .events
            .contains(&ParameterEvent::MetadataChanged)
            .then_some(())
    });
    assert_eq!(name(&mut plugin), DRIVE_REDUCTION);
    // And back as Drive Kind returns to its default.
    let gain = plugin
        .chain
        .parameter_to_normalized(0, u64::from(kind), 0.0)
        .expect("plughost gives the parameter's text and reads it back");
    plugin.set(kind, gain);
    plugin.play(&[0.0; BLOCK]);
    eventually("the host is told the names changed back", || {
        plugin
            .chain
            .take_parameter_events(0)
            .expect("plughost reports what the plugin told it")
            .events
            .contains(&ParameterEvent::MetadataChanged)
            .then_some(())
    });
    assert_eq!(name(&mut plugin), parameter(DRIVE).name());
}

pub fn a_text_the_instance_gives_reaches_the_host_as_it_changes(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    let fine = parameter(FINE);
    let id = u64::from(fine.numeric_id());
    let text = |plugin: &mut Hosted| {
        let normalized = plugin
            .chain
            .parameter_to_normalized(0, id, 12.0)
            .expect("plughost gives the parameter's text and reads it back");
        let text = plugin
            .chain
            .parameter_text(0, id, normalized)
            .expect("plughost gives the parameter's text and reads it back");
        let read = plugin
            .chain
            .parameter_from_text(0, id, &text)
            .expect("plughost gives the parameter's text and reads it back");
        assert!((read - normalized).abs() < 1e-6, "{text}: {read}");
        text
    };
    assert_eq!(text(&mut plugin), fine.text(12.0));
    // What the plugin told as it loaded, left out.
    let _ = plugin
        .chain
        .take_parameter_events(0)
        .expect("plughost reports what the plugin told it");
    // The processor measures as it processes, and tells the host, which hears of it on its main thread. A VST3 host is
    // told that the values changed, whose texts it reads with them.
    plugin.set(parameter(MEASURE).numeric_id(), 1.0);
    plugin.play(&[0.0; BLOCK]);
    let told = match format {
        Format::Vst3 => ParameterEvent::ValuesChanged,
        _ => ParameterEvent::MetadataChanged,
    };
    eventually("the host is told the texts changed", || {
        plugin
            .chain
            .take_parameter_events(0)
            .expect("plughost reports what the plugin told it")
            .events
            .contains(&told)
            .then_some(())
    });
    assert_eq!(text(&mut plugin), format!("12{MEASURED_TEXT}"));
}

pub fn a_block_the_processor_fails_is_a_processing_error_to_the_host(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    plugin.play(&[0.0; BLOCK]);
    plugin.set(parameter(OFFLINE_FAIL).numeric_id(), 1.0);
    let failure = plugin
        .try_play_with(Play::new(BLOCK))
        .map(|_| ())
        .map_err(|error| error.kind());
    assert_eq!(failure, Err(FailureKind::Processing));
}

pub fn a_modulation_of_the_gain_moves_the_sound_and_leaves_the_value(format: Format) {
    if !matches!(format, Format::Clap) {
        skip("only CLAP has parameter modulation");
    }
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    let gain = parameter(GAIN);
    // Past the first block, inside the second: -6 dB of the gain's 36 dB range.
    let at = 700;
    let input = vec![0.5; LENGTH];
    let output = plugin.play_modulated(&input, &[(gain.numeric_id(), at, -6.0 / 36.0)]);
    // Before the modulation the gain is 0 dB; from it, it ramps down to -6 dB, as automation to -6 dB moves it.
    assert_close(&output[..at], &input[..at]);
    assert!(output[at] < input[at], "frame {at}: {}", output[at]);
    let ramped = at + (SAMPLE_RATE * RAMP_SECONDS) as usize;
    assert_close(
        &output[ramped..],
        &delayed(&input, 0, 10f32.powf(-6.0 / 20.0))[ramped..],
    );
    // The value the host shows stays at 0 dB.
    let value = plugin
        .value(gain.numeric_id())
        .expect("plughost reads the parameter's value");
    assert!((value - gain.normalized(0.0)).abs() < 1e-9, "{value}");
}

pub fn the_module_info_is_what_the_factory_gives_and_lists_the_pictures(format: Format) {
    if !matches!(format, Format::Vst3) {
        skip("only VST3 has a file of what the plugin is");
    }
    let bundle = plugframe_test_host::path(&BUNDLE, "vst3");
    let file = std::fs::read(bundle.join("Contents/Resources/moduleinfo.json"))
        .expect("cargo plugframe bundle writes the bundle's module info");
    let info: serde_json::Value = serde_json::from_slice(&file).expect("the file is JSON");
    let id = |[a, b, c, d]: [u32; 4]| format!("{a:08X}{b:08X}{c:08X}{d:08X}");
    let class_id = id(Probe::CLASS_ID);
    assert_eq!(info["Name"], BUNDLE.name);
    assert_eq!(info["Version"], Probe::VERSION);
    let factory = &info["Factory Info"];
    assert_eq!(factory["Vendor"], Probe::VENDOR);
    assert_eq!(factory["URL"], Probe::URL);
    assert_eq!(factory["E-Mail"], Probe::EMAIL);
    assert_eq!(factory["Flags"]["Unicode"], true);
    assert_eq!(
        info["Compatibility"],
        json!([{ "New": class_id, "Old": [id(OLD_CLASS)] }])
    );
    let class = &info["Classes"][0];
    assert_eq!(class["CID"], class_id);
    assert_eq!(class["Category"], "Audio Module Class");
    assert_eq!(class["Name"], Probe::NAME);
    assert_eq!(class["Vendor"], Probe::VENDOR);
    assert_eq!(class["Version"], Probe::VERSION);
    // A scan that reads the file finds the plugin as it was found without one.
    let (_, found) = scan_vst3(&BUNDLE);
    assert_eq!(found.name, Probe::NAME);
    assert_eq!(found.vendor, Probe::VENDOR);
    assert_eq!(found.version, Probe::VERSION);
    assert_eq!(class["SDKVersion"], found.sdk_version);
    assert_eq!(class["Sub Categories"], json!(found.categories));
    assert_eq!(found.categories.join("|"), Probe::SUBCATEGORIES);
    let snapshots = class["Snapshots"]
        .as_array()
        .expect("the manifest gives the probe pictures");
    let scales: Vec<_> = snapshots
        .iter()
        .map(|snapshot| snapshot["Scale Factor"].as_f64())
        .collect();
    assert_eq!(scales, [Some(1.0), Some(2.0)]);
    for (snapshot, picture) in snapshots.iter().zip([
        &include_bytes!("../../images/editor.png")[..],
        include_bytes!("../../images/editor@2x.png"),
    ]) {
        let path = snapshot["Path"].as_str().expect("a picture has a path");
        assert_eq!(
            std::fs::read(bundle.join(path)).ok().as_deref(),
            Some(picture),
            "{path}"
        );
    }
}

pub fn a_factory_preset_s_file_brings_its_values_as_a_host_opens_it(format: Format) {
    if !matches!(format, Format::Vst3) {
        skip("the file is a VST3 host's; tests/audiotoolbox reads an AU host's");
    }
    let file = plugframe_test_host::path(&BUNDLE, "presets")
        .join(Probe::VENDOR)
        .join(Probe::NAME)
        .join("Look ahead.vstpreset");
    let file = std::fs::read(file).expect("cargo plugframe presets writes the preset's file");
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    let (gain, lookahead) = (parameter(GAIN), parameter(LOOKAHEAD));
    plugin.set(gain.numeric_id(), gain.normalized(-6.0));
    plugin
        .chain
        .import_preset(0, &file)
        .expect("the plugin takes its preset's file");
    assert_eq!(plugin.value(gain.numeric_id()), Some(gain.normalized(0.0)));
    assert_eq!(
        plugin.value(lookahead.numeric_id()),
        Some(lookahead.normalized(2.0))
    );
}
