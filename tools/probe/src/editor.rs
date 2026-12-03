//! The gain's editor: plugframe-ui's widgets bound to the gain (a slider), the lookahead (a button that opens the
//! system's menu of its choices), the host's bypass (a check box) and the factory presets (a menu), each of which
//! reaches the host as edits; the peak of the last clip analysed; and what the processor last saw of the host, drawn
//! again only when what it shows changed. Its layout is in points, and it zooms: at 150% each point is 1.5 logical
//! pixels, and the editor asks the host for its size times the change, fitted to the screen. It opens at the zoom the
//! plugin keeps, an About window beside it, and a panel over itself that takes the keys; it shows whether the host
//! refused the size it last asked for, or the user dragged it.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use plugframe::{ResizeLimits, Timecode, Transport};
use plugframe_ui::egui::{self, Ui, Vec2, vec2};
use plugframe_ui::{EguiEditor, Frame, widgets};

use crate::analysis::LastPeak;
use crate::seen::Seen;
use crate::{BYPASS, GAIN, LOOKAHEAD, PRESETS};

/// The editor's size in points.
const POINTS: Vec2 = vec2(360.0, 360.0);
/// The most the user may resize the editor to, in logical pixels: three times its size at 100%.
const LARGEST: f64 = 1080.0;
/// The zooms the editor offers.
const ZOOMS: [f32; 3] = [1.0, 1.5, 2.0];

/// The About window's size, in logical pixels, and its title, which opens and closes it.
const ABOUT: Vec2 = vec2(300.0, 120.0);
const ABOUT_TITLE: &str = "About plugframe Probe";

/// What the editor shows.
pub struct Shown {
    last_peak: Arc<LastPeak>,
    seen: Arc<Seen>,
    /// The zoom the plugin keeps, as the bits of an `f32`.
    zoom: Arc<AtomicU32>,
    /// The editor has fitted its size to the screen since it was made.
    fitted: bool,
    /// The report as the last frame drew it.
    drawn: Vec<String>,
    /// What the editor's size last did other than as asked: refused by the host, or dragged.
    sizing: &'static str,
    /// The panel over the editor, which takes the keys, is open.
    panel: bool,
}

/// The editor, opening at the zoom `zoom` holds, showing `last_peak` and `seen`.
pub fn editor(
    last_peak: Arc<LastPeak>,
    seen: Arc<Seen>,
    zoom: Arc<AtomicU32>,
) -> EguiEditor<Shown> {
    let opening = f32::from_bits(zoom.load(Ordering::Relaxed));
    let shown = Shown {
        last_peak,
        seen,
        zoom,
        fitted: false,
        drawn: Vec::new(),
        sizing: "nothing yet",
        panel: false,
    };
    plugframe_ui::editor(POINTS, shown, update)
        .with_zoom(opening)
        .with_resize_limits(limits(opening, None))
        .redraw_when(|shown| report(shown) != shown.drawn)
}

fn update(ui: &mut Ui, shown: &mut Shown, frame: &mut Frame<'_, Shown>) {
    let current = ui.ctx().zoom_factor();
    shown.zoom.store(current.to_bits(), Ordering::Relaxed);
    frame.set_resize_limits(limits(current, frame.fit_size()));
    // A size larger than the screen, as a zoom kept from a larger screen gives, is made to fit once as the editor opens.
    if !shown.fitted
        && let Some(fit) = frame.fit_size()
    {
        shown.fitted = true;
        if frame.size().x > fit.x || frame.size().y > fit.y {
            frame.resize(frame.size().min(fit));
        }
    }
    if frame.resize_refused() {
        shown.sizing = "refused";
        log::info!("The host refused the editor's size");
    } else if frame.dragged() {
        shown.sizing = "dragged";
        log::info!("The editor's size was dragged to {:?}", frame.size());
    }
    if shown.panel {
        // Esc closes the panel, not the host's window, in every host.
        frame.take_keys();
        if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            shown.panel = false;
        }
    }
    egui::CentralPanel::default().show(ui, |ui| {
        ui.heading("plugframe Probe");
        ui.horizontal(|ui| {
            zoom(ui, frame);
            widgets::presets(ui, frame, &PRESETS);
            if ui.button("About").clicked() {
                frame.open_window(ABOUT_TITLE, ABOUT, about);
            }
            if ui.button("Panel").clicked() {
                shown.panel = true;
            }
        });
        ui.label(match frame.fit_size() {
            Some(fit) => format!("Fits the screen up to {:.0} by {:.0}", fit.x, fit.y),
            None => "On no screen".to_owned(),
        });
        ui.label(format!("The size last: {}", shown.sizing));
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
    if shown.panel {
        panel(ui, shown);
    }
}

/// The panel over the editor, which takes the keys while it is open: the keys typed show on it, and Esc or its button
/// closes it.
fn panel(ui: &mut Ui, shown: &mut Shown) {
    egui::Window::new("Panel")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .show(ui.ctx(), |ui| {
            ui.label("The editor takes the keys: Esc closes this panel.");
            let keys = ui.input(|input| {
                input
                    .events
                    .iter()
                    .filter_map(|event| match event {
                        egui::Event::Key {
                            key, pressed: true, ..
                        } => Some(key.name()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            });
            if let Some(key) = keys.last() {
                log::info!("The panel took the key {key}");
            }
            if ui.button("Close").clicked() {
                shown.panel = false;
            }
        });
}

/// How far the user may resize the editor at `zoom`, by its edges or a VST3 or CLAP host's window's: from its size at
/// the zoom, no larger than `fit` where it is known, to three times its size at 100%, in logical pixels; the layout
/// fills whatever size the window has.
fn limits(zoom: f32, fit: Option<Vec2>) -> ResizeLimits {
    let least = fit.map_or(POINTS * zoom, |fit| (POINTS * zoom).min(fit));
    ResizeLimits {
        min: (f64::from(least.x), f64::from(least.y)),
        max: (LARGEST, LARGEST),
        aspect_ratio: None,
    }
}

/// The editor's size: a zoom chosen applies from the next frame, and the host is asked for the editor's size times the
/// change, within the new zoom's limits.
fn zoom(ui: &mut Ui, frame: &mut Frame<'_, Shown>) {
    let current = ui.ctx().zoom_factor();
    ui.horizontal(|ui| {
        ui.label("Size");
        for zoom in ZOOMS {
            let label = format!("{}%", (zoom * 100.0).round());
            if ui.selectable_label(current == zoom, label).clicked() && current != zoom {
                frame.set_zoom(zoom);
                // The limits run to three times the size at 100% at every zoom, not the zoom's times the last.
                frame.set_resize_limits(limits(zoom, frame.fit_size()));
            }
        }
    });
}

/// The About window: a window beside the host's, in front of it, which a click or Esc closes.
fn about(ui: &mut Ui, _shown: &mut Shown, frame: &mut Frame<'_, Shown>) {
    egui::CentralPanel::default().show(ui, |ui| {
        ui.heading("plugframe Probe");
        ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
        ui.label("A window beside the editor: a click or Esc closes it.");
    });
    if ui.input(|input| input.pointer.primary_clicked() || input.key_pressed(egui::Key::Escape)) {
        frame.close_window(ABOUT_TITLE);
    }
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
    lines.push(match seen.key_channels() {
        Some(1) => "Key: mono".to_owned(),
        Some(channels) => format!("Key: {channels} channels"),
        None => "Key: none".to_owned(),
    });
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
