//! The wide probe's inputs, gate, parameters, state and automation through each format.

use plugframe::{Param, Parameter, Plugin};
use plugframe_probe_wide::{
    BAND_PARAMETERS, BANDS, FIRST_BAND, GATE, GATE_NOTES, OUTPUT, ProbeWide,
};

use plugframe_test_host::plughost::{
    AudioBusRole, AudioDirection, Event, Events, Layout, StatePurpose,
};
use plugframe_test_host::{BLOCK, Bundle, Format, Play, Plugin as Hosted, SAMPLE_RATE, skip};

const BUNDLE: Bundle = Bundle {
    name: "plugframe Probe Wide",
    clap_id: "dev.plugframe.probe.wide",
    au_unit: "aumf:PfWi:Pfrm",
};

/// Two blocks.
const LENGTH: usize = 2 * BLOCK;
/// The hidden parameters a VST3 plugin that takes MIDI has for the host's controllers, pressure and pitch bend
/// (`IMidiMapping`): 130 for each of 16 channels.
const VST3_MIDI_PARAMETERS: usize = 2_080;

fn parameter<T: plugframe::Value>(param: Param<T>) -> &'static Parameter {
    &ProbeWide::PARAMETERS[param.index()]
}

/// Band `band`'s `index`th parameter.
fn band(band: usize, index: usize) -> &'static Parameter {
    &ProbeWide::PARAMETERS[FIRST_BAND + band * BAND_PARAMETERS + index]
}

/// A ramp from 0 by 1/1000 a sample, a channel's, offset by `channel` tenths: every sample differs.
fn ramp(channel: usize) -> Vec<f32> {
    (0..LENGTH)
        .map(|frame| frame as f32 / 1_000.0 + channel as f32 / 10.0)
        .collect()
}

fn assert_close(actual: &[f32], expected: impl Fn(usize) -> f32) {
    assert_eq!(actual.len(), LENGTH);
    for (frame, &actual) in actual.iter().enumerate() {
        let expected = expected(frame);
        assert!(
            (actual - expected).abs() < 1e-5,
            "frame {frame}: {actual} is not {expected}"
        );
    }
}

fn notes() -> Events {
    [
        Event::note_on(100, 0, 60, 100),
        Event::note_on(200, 1, 64, 100),
        Event::note_off(300, 0, 60, 0),
        Event::note_off(700, 1, 64, 0),
    ]
    .into_iter()
    .collect()
}

pub fn a_mono_input_plays_on_both_channels_of_the_output(format: Format) {
    let mut plugin = Hosted::with_buses(&BUNDLE, format, Layout::Mono, Layout::Stereo);
    let input = [ramp(0)];
    let output = plugin.play_with(Play::new(LENGTH).input(&input)).channels;
    assert_eq!(output.len(), 2);
    for channel in &output {
        assert_close(channel, |frame| input[0][frame]);
    }
}

pub fn a_stereo_input_passes_in_place_unchanged_with_notes_coming(format: Format) {
    let mut plugin = Hosted::with_buses(&BUNDLE, format, Layout::Stereo, Layout::Stereo);
    let input = [ramp(0), ramp(1)];
    let notes = notes();
    let output = plugin
        .play_with(Play::new(LENGTH).input(&input).events(&notes))
        .channels;
    for (channel, input) in output.iter().zip(&input) {
        assert_close(channel, |frame| input[frame]);
    }
}

/// Whether a note is held at `frame` of `notes`.
fn held(frame: usize) -> bool {
    (100..700).contains(&frame)
}

pub fn notes_open_the_gate_from_their_frames(format: Format) {
    for (input_layout, output_layout, input) in [
        (Layout::Mono, Layout::Stereo, vec![ramp(0)]),
        (Layout::Stereo, Layout::Stereo, vec![ramp(0), ramp(1)]),
        (Layout::Stereo, Layout::Mono, vec![ramp(0), ramp(1)]),
    ] {
        let mut plugin = Hosted::with_buses(&BUNDLE, format, input_layout, output_layout);
        let gate = parameter(GATE);
        plugin.set(gate.numeric_id(), gate.normalized(GATE_NOTES as f64));
        let notes = notes();
        let output = plugin
            .play_with(Play::new(LENGTH).input(&input).events(&notes))
            .channels;
        for (index, channel) in output.iter().enumerate() {
            let input = &input[index.min(input.len() - 1)];
            assert_close(
                channel,
                |frame| {
                    if held(frame) { input[frame] } else { 0.0 }
                },
            );
        }
    }
}

/// The layout of `plugin`'s main bus in `direction`.
fn main_layout(plugin: &mut Hosted, direction: AudioDirection) -> Option<Layout> {
    plugin
        .chain
        .audio_buses(0)
        .expect("plughost loads the plugin")
        .into_iter()
        .find(|bus| bus.direction == direction && bus.role == AudioBusRole::Main)
        .and_then(|bus| bus.layout)
}

pub fn a_host_that_asks_for_the_input_alone_keeps_the_output(format: Format) {
    if matches!(format, Format::Vst3) {
        skip(
            "a VST3 host sets the input's and the output's arrangements in one call (setBusArrangements), so it cannot ask for one side alone",
        );
    }
    // plughost asks a CLAP plugin only for the ports whose layout is not the one wanted: the output, stereo before
    // and after, never, and the input alone, from stereo to mono. An AU host sets each
    // element's stream format on its own.
    let mut plugin = Hosted::with_buses(&BUNDLE, format, Layout::Stereo, Layout::Stereo);
    assert_eq!(
        main_layout(&mut plugin, AudioDirection::Input),
        Some(Layout::Stereo)
    );
    assert_eq!(
        main_layout(&mut plugin, AudioDirection::Output),
        Some(Layout::Stereo)
    );
    let config = plugin
        .chain
        .main_bus_config(SAMPLE_RATE, BLOCK, Layout::Mono, &[Layout::Stereo])
        .expect("plughost loads the plugin");
    plugin
        .chain
        .prepare_audio(&config)
        .expect("plughost loads the plugin");
    assert_eq!(
        main_layout(&mut plugin, AudioDirection::Input),
        Some(Layout::Mono)
    );
    assert_eq!(
        main_layout(&mut plugin, AudioDirection::Output),
        Some(Layout::Stereo)
    );
}

pub fn every_parameter_is_listed_in_its_group(format: Format) {
    let mut plugin = Hosted::with_buses(&BUNDLE, format, Layout::Stereo, Layout::Stereo);
    let parameters = plugin
        .chain
        .parameters(0)
        .expect("plughost loads the plugin");
    let (hidden, listed): (Vec<_>, Vec<_>) =
        parameters.iter().partition(|(info, _)| info.flags.hidden);
    // The plugin's, then the bypass, which an AU has as a property of its own rather than a parameter.
    #[cfg(target_os = "macos")]
    let bypass = usize::from(!matches!(format, Format::Au));
    #[cfg(not(target_os = "macos"))]
    let bypass = 1;
    assert_eq!(listed.len(), ProbeWide::PARAMETERS.len() + bypass);
    for (parameter, (info, _)) in ProbeWide::PARAMETERS.iter().zip(&listed) {
        assert_eq!(info.id, u64::from(parameter.numeric_id()));
        assert_eq!(info.title, parameter.name());
    }
    let hidden_expected = match format {
        Format::Vst3 => VST3_MIDI_PARAMETERS,
        _ => 0,
    };
    assert_eq!(hidden.len(), hidden_expected);
    for (band_index, index) in [(0, 0), (11, 7), (BANDS - 1, BAND_PARAMETERS - 1)] {
        let parameter = band(band_index, index);
        let details = plugin
            .chain
            .parameter_details(0, u64::from(parameter.numeric_id()))
            .expect("plughost loads the plugin");
        let innermost = details
            .groups
            .and_then(|groups| groups.last().map(|group| group.name.clone()));
        assert_eq!(
            innermost.as_deref(),
            Some(format!("Band {}", band_index + 1).as_str()),
            "{}",
            parameter.id()
        );
    }
}

/// A value of `index`'s own, on a parameter's steps where it has them, and one of a slotted choice's choices.
fn distinct(index: usize) -> f64 {
    let parameter = &ProbeWide::PARAMETERS[index];
    let wanted = (index % 97) as f64 / 97.0;
    match parameter.step_count() {
        0 => wanted,
        steps => parameter
            .normalized(parameter.plain((wanted * f64::from(steps)).round() / f64::from(steps))),
    }
}

/// `distinct(index)` as `format`'s host has it: an AU host lists a slotted choice's choices alone, from 0 to 1.
fn hosted(format: Format, index: usize) -> f64 {
    let parameter = &ProbeWide::PARAMETERS[index];
    match parameter.range() {
        #[cfg(target_os = "macos")]
        plugframe::Range::SlottedChoice { labels, .. } if matches!(format, Format::Au) => {
            parameter.plain(distinct(index)) / (labels.len() - 1) as f64
        }
        _ => {
            let _ = format;
            distinct(index)
        }
    }
}

/// A band's Type, a choice of 6 in 24 slots.
const TYPE: usize = 1;

pub fn a_slotted_choice_spans_its_slots_and_reads_one_left_as_its_last_choice(format: Format) {
    let mut plugin = Hosted::with_buses(&BUNDLE, format, Layout::Stereo, Layout::Stereo);
    let kind = band(0, TYPE);
    let id = u64::from(kind.numeric_id());
    let details = plugin
        .chain
        .parameter_details(0, id)
        .expect("plughost loads the plugin");
    // An AU host saves plain values, so the slots left for later choices keep nothing in place there: it lists the 6
    // choices alone. The other formats' hosts save normalized values, which span the 24 slots.
    #[cfg(target_os = "macos")]
    let au = matches!(format, Format::Au);
    #[cfg(not(target_os = "macos"))]
    let au = false;
    let steps = if au { 5 } else { kind.step_count() };
    assert_eq!(details.info.step_count, steps);
    let steps = f64::from(steps);
    // A choice's value is its index of the steps.
    for plain in [1.0, 5.0] {
        let normalized = plugin
            .chain
            .parameter_to_normalized(0, id, plain)
            .expect("plughost gives the parameter's text and reads it back");
        assert!(
            (normalized - plain / steps).abs() < 1e-9,
            "{plain}: {normalized}"
        );
    }
    // The last choice, and where the slots are, one left for later choices as automation reaches it, which reads as
    // the last choice.
    let mut texts = vec![(1.0, "Low Shelf"), (5.0, "Notch")];
    if !au {
        texts.push((9.0, "Notch"));
    }
    for (step, expected) in texts {
        let text = plugin
            .chain
            .parameter_text(0, id, step / steps)
            .expect("plughost gives the parameter's text and reads it back");
        assert_eq!(text, expected, "{step}");
    }
}

pub fn a_saved_state_brings_many_parameters_back(format: Format) {
    let mut plugin = Hosted::with_buses(&BUNDLE, format, Layout::Stereo, Layout::Stereo);
    for (index, parameter) in ProbeWide::PARAMETERS.iter().enumerate() {
        plugin.set(parameter.numeric_id(), hosted(format, index));
    }
    let saved = plugin
        .chain
        .save_state(0, StatePurpose::Project)
        .expect("the plugin saves its state");
    let mut restored = Hosted::new(&BUNDLE, format, Some(saved));
    let values = restored
        .chain
        .parameters(0)
        .expect("plughost loads the plugin");
    for (index, parameter) in ProbeWide::PARAMETERS.iter().enumerate() {
        let value = values
            .iter()
            .find(|(info, _)| info.id == u64::from(parameter.numeric_id()))
            .and_then(|(_, value)| *value)
            .expect("plughost loads the plugin");
        assert!(
            (value - hosted(format, index)).abs() < 1e-6,
            "{}: {value} is not {}",
            parameter.id(),
            hosted(format, index)
        );
    }
}

/// Plays a stereo ramp with `automation`; the left channel out.
fn automated(format: Format, automation: &[(u32, usize, f64)]) -> Vec<f32> {
    let mut plugin = Hosted::with_buses(&BUNDLE, format, Layout::Stereo, Layout::Stereo);
    let input = [ramp(0), ramp(0)];
    let mut output = plugin
        .play_with(Play::new(LENGTH).input(&input).automation(automation))
        .channels;
    output.swap_remove(0)
}

/// The Output's change to -6 dB at `frame`.
fn lowered(frame: usize) -> (u32, usize, f64) {
    let output = parameter(OUTPUT);
    (output.numeric_id(), frame, output.normalized(-6.0))
}

fn lowered_from(frame: usize) -> impl Fn(usize) -> f32 {
    let input = ramp(0);
    let gain = 10f32.powf(-6.0 / 20.0);
    move |at| {
        if at < frame {
            input[at]
        } else {
            input[at] * gain
        }
    }
}

pub fn automation_past_the_most_splits_takes_effect_at_the_last(format: Format) {
    // A band's parameter at each of the frames 1 to 40, then the Output's change: the block splits at the first 32, and
    // the changes after take effect at the last split, frame 32.
    let mut automation: Vec<(u32, usize, f64)> = (1..=40)
        .map(|frame| (band(frame % BANDS, frame / BANDS).numeric_id(), frame, 1.0))
        .collect();
    automation.push(lowered(200));
    assert_close(&automated(format, &automation), lowered_from(32));
}
