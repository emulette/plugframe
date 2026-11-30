//! The gain's editor: plugframe-ui's widgets bound to the gain (a slider), the lookahead (a button that opens the
//! system's menu of its choices), the host's bypass (a check box) and the factory presets (a menu), each of which
//! reaches the host as edits; the peak of the last clip analysed; and what the processor last saw of the host, drawn
//! again only when what it shows changed. Its layout is in points, and it zooms: at 150% each point is 1.5 logical
//! pixels, and the editor asks the host for its points times the zoom.

use std::sync::Arc;

use plugframe::{ResizeLimits, Timecode, Transport};
use plugframe_ui::egui::{self, Ui, Vec2, vec2};
use plugframe_ui::{EguiEditor, Frame, widgets};

use crate::analysis::LastPeak;
use crate::seen::Seen;
use crate::{BYPASS, GAIN, LOOKAHEAD, PRESETS};

/// The editor's size in points.
const POINTS: Vec2 = vec2(360.0, 360.0);
/// How far a VST3 or CLAP host may resize the editor by its window's edges: from its size at 100% to three times it,
/// in logical pixels; the layout fills whatever size the window has.
const LIMITS: ResizeLimits = ResizeLimits {
    min: (360.0, 360.0),
    max: (1080.0, 1080.0),
    aspect_ratio: None,
};
/// The zooms the editor offers.
const ZOOMS: [f32; 3] = [1.0, 1.5, 2.0];

/// What the editor shows.
pub struct Shown {
    last_peak: Arc<LastPeak>,
    seen: Arc<Seen>,
    /// The report as the last frame drew it.
    drawn: Vec<String>,
}

/// The editor, opening at 100%, showing `last_peak` and `seen`.
pub fn editor(last_peak: Arc<LastPeak>, seen: Arc<Seen>) -> EguiEditor<Shown> {
    let shown = Shown {
        last_peak,
        seen,
        drawn: Vec::new(),
    };
    plugframe_ui::editor(POINTS, shown, update)
        .with_resize_limits(LIMITS)
        .redraw_when(|shown| report(shown) != shown.drawn)
}

fn update(ui: &mut Ui, shown: &mut Shown, frame: &mut Frame<'_, Shown>) {
    egui::CentralPanel::default().show(ui, |ui| {
        ui.heading("plugframe Probe");
        ui.horizontal(|ui| {
            zoom(ui, frame);
            widgets::presets(ui, frame, &PRESETS);
        });
        widgets::slider(ui, frame, GAIN);
        widgets::choice(ui, frame, LOOKAHEAD);
        widgets::toggle(ui, frame, BYPASS);
        shown.drawn = report(shown);
        let (analysed, host) = shown.drawn.split_at(1);
        ui.label(&analysed[0]);
        ui.separator();
        ui.label("What the processor last saw:");
        for line in host {
            ui.label(line);
        }
    });
}

/// The editor's size: a zoom chosen applies from the next frame, and the host is asked for the size it makes.
fn zoom(ui: &mut Ui, frame: &mut Frame<'_, Shown>) {
    let current = ui.ctx().zoom_factor();
    ui.horizontal(|ui| {
        ui.label("Size");
        for zoom in ZOOMS {
            let label = format!("{}%", (zoom * 100.0).round());
            if ui.selectable_label(current == zoom, label).clicked() && current != zoom {
                ui.ctx().set_zoom_factor(zoom);
                frame.resize(POINTS * zoom);
            }
        }
    });
}

/// What the editor shows of the last clip analysed and of what the processor last saw of the host, a line each.
fn report(shown: &Shown) -> Vec<String> {
    let mut lines = vec![match shown.last_peak.db() {
        Some(db) => format!("Last clip analysed: peak {db:.1} dBFS"),
        None => "No clip analysed".to_owned(),
    }];
    let seen = &shown.seen;
    let Some((sample_rate, latency)) = seen.made_with() else {
        lines.push("Not processing yet".to_owned());
        return lines;
    };
    let transport = seen.transport();
    let flag = |on: bool, name: &str| {
        if on {
            name.to_owned()
        } else {
            format!("not {name}")
        }
    };
    lines.push(format!(
        "{sample_rate} Hz, latency {latency} samples, {}",
        if seen.bypassed() {
            "bypassed"
        } else {
            "active"
        }
    ));
    lines.push(format!(
        "{}, {}, {}",
        flag(transport.playing, "playing"),
        flag(transport.recording, "recording"),
        flag(transport.looping, "looping")
    ));
    lines.push(match transport.position {
        Some(position) => format!(
            "Position: sample {position} ({:.3} s)",
            position as f64 / sample_rate
        ),
        None => "Position: none".to_owned(),
    });
    lines.push(match transport.tempo {
        Some(tempo) => format!("Tempo: {tempo:.2} BPM"),
        None => "Tempo: none".to_owned(),
    });
    lines.push(musical_text(&transport));
    lines.push(match transport.timecode {
        Some(timecode) => format!("Timecode: {}", timecode_text(&timecode)),
        None => "Timecode: none".to_owned(),
    });
    lines
}

/// The position in quarter notes, the bar it is in and the time signature, and the loop's range.
fn musical_text(transport: &Transport) -> String {
    let at = match (transport.beats, transport.bar_start) {
        (Some(beats), Some(bar_start)) => format!(
            "Beats: {beats:.3} (bar from {bar_start:.3}, {:.3} in)",
            beats - bar_start
        ),
        (Some(beats), None) => format!("Beats: {beats:.3}"),
        (None, _) => "Beats: none".to_owned(),
    };
    let signature = transport
        .time_signature
        .map_or("none".to_owned(), |signature| {
            format!("{}/{}", signature.numerator, signature.denominator)
        });
    let looped = transport
        .loop_range
        .map_or("none".to_owned(), |(start, end)| {
            format!("{start:.3} to {end:.3}")
        });
    format!("{at}; time signature {signature}; loop {looped}")
}

/// The timecode's rate, and its start as hours, minutes, seconds and frames counted at the rate's whole frames a
/// second: a drop-frame start counts without its dropped numbers, so it reads a little ahead of the host's.
fn timecode_text(timecode: &Timecode) -> String {
    let rate = timecode.rate;
    let fps = i64::from(rate.frames_per_second);
    let frames = timecode.start.div_euclid(80);
    let (hours, rest) = (frames / (fps * 3600), frames % (fps * 3600));
    let (minutes, rest) = (rest / (fps * 60), rest % (fps * 60));
    let (seconds, frame) = (rest / fps, rest % fps);
    let speed = if rate.pulled_down {
        format!("{:.3}", rate.frames_per_second as f64 * 1000.0 / 1001.0)
    } else {
        rate.frames_per_second.to_string()
    };
    let drop = if rate.drop { " drop" } else { "" };
    format!(
        "{speed}{drop} fps, start {hours:02}:{minutes:02}:{seconds:02}:{frame:02} ({frames} frames)"
    )
}
