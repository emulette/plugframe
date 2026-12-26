//! The gain's editor: plugframe-ui's widgets bound to the gain (a slider, and a pad with Snap), the lookahead (a button
//! that opens the system's menu of its choices), the key and Solo (others), the host's bypass (a check box) and the
//! factory presets (a menu), each of which reaches the host as edits; the peak of the last clip analysed; and what the
//! processor last saw of the host, the layout and the speaker each channel feeds included, drawn again only when what
//! it shows changed. Its layout is in points, and its zoom follows its size: dragged larger, it draws larger, and its
//! sizes are presets of the zoom, fitted to the screen. It opens at the zoom the plugin keeps, an About window beside
//! it, a panel over itself that takes Esc, and a menu of its own in popups outside itself; it shows whether the host
//! refused the size it last asked for, gave it another, or the user dragged it, and whether the host took its last
//! request to turn the key input or Send on or off. While Move Gain is on, it moves the gain itself. Its first row is a
//! Name field, typed in with the system's input methods, whose text goes to the log; the system's Hangul font shows a
//! Korean name. A strip drags two files out of it.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use plugframe::{
    AuxDirection, FeetFrames, FrameRate, HostNotifier, Layout, Notice, Plugin, Timecode, Transport,
    TransportRequest, support_folder,
};
use plugframe_ui::egui::{self, KeyboardShortcut, Modifiers, Ui, Vec2, vec2};
use plugframe_ui::{EguiEditor, Frame, widgets};

use crate::analysis::LastPeak;
use crate::dragged;
use crate::popup_menu::{self, Menu};
use crate::seen::{Seen, location_text};
use crate::work::Work;
use crate::{
    BYPASS, GAIN, KEY, LOOKAHEAD, MARK, MOVE_GAIN, OFFLINE_FAIL, OFFLINE_WAIT, PRESETS, Probe,
    SEND, SNAP, SOLO,
};

/// The editor's base size in points, its size at 100%.
const POINTS: Vec2 = vec2(360.0, 520.0);
/// The least and the most the user may resize the editor to, times its base size.
const LEAST: f32 = 1.0;
const MOST: f32 = 3.0;
/// The sizes the editor offers, as zooms.
const ZOOMS: [f32; 3] = [1.0, 1.5, 2.0];

/// The size of the pad of the gain and Snap, in points: as high as the controls beside it.
const PAD: Vec2 = vec2(120.0, 90.0);

/// The About window's size, in points, and its title, which opens and closes it.
const ABOUT: Vec2 = vec2(300.0, 120.0);
const ABOUT_TITLE: &str = "About plugframe Probe";

/// How long each of the editor's own edits of the gain lasts, and how often one starts, in seconds.
const MOVE_SECONDS: f64 = 0.5;
const MOVE_EVERY: f64 = 1.0;

/// The key that closes the panel.
const CLOSE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, egui::Key::Escape);
/// How many of the panel's last keys and its text it shows.
const PANEL_KEYS: usize = 8;

/// The system's Hangul font, which egui's own fonts lack: in the Windows folder, and on macOS. On Linux fontconfig says
/// which it is.
#[cfg(windows)]
const HANGUL_FONT: &str = "Fonts/malgun.ttf";
#[cfg(target_os = "macos")]
const HANGUL_FONT: &str = "/System/Library/Fonts/AppleSDGothicNeo.ttc";

/// What the editor shows.
pub struct Shown {
    last_peak: Arc<LastPeak>,
    seen: Arc<Seen>,
    /// The zoom the plugin keeps, as the bits of an `f32`.
    zoom: Arc<AtomicU32>,
    /// The Name the plugin keeps, and what tells the host it changed.
    kept_name: Arc<Mutex<String>>,
    notifier: Arc<OnceLock<HostNotifier>>,
    /// The zoom the editor was at, and the one the plugin kept, as the last frame found them.
    zoomed: f32,
    kept: f32,
    /// The Name the plugin kept, as the last frame found it.
    named: String,
    /// The editor has fitted its size to the screen since it was made.
    fitted: bool,
    /// The report as the last frame drew it.
    drawn: Vec<String>,
    /// What the editor's size last did other than as asked: refused by the host, given another, or dragged.
    sizing: &'static str,
    /// The panel over the editor, which takes Esc, is open.
    panel: bool,
    /// The keys the panel took, the last `PANEL_KEYS`, and the text typed into it.
    keys: Vec<String>,
    text: String,
    /// The Name field's text.
    name: String,
    /// Whether the key input and Send are on, as the host last took a request to turn each, and what came of the last.
    key_on: bool,
    send_on: bool,
    asked: String,
    /// What Work starts.
    work: Arc<Work>,
    /// The editor's own edit of the gain is under way.
    moving: bool,
    /// The menu in popups.
    pub(crate) menu: Menu,
}

/// The editor, opening at the zoom `zoom` holds, showing `last_peak` and `seen`, its Name field `name`'s, telling the
/// host through `notifier` as the Name changes.
pub fn editor(
    last_peak: Arc<LastPeak>,
    seen: Arc<Seen>,
    zoom: Arc<AtomicU32>,
    name: Arc<Mutex<String>>,
    notifier: Arc<OnceLock<HostNotifier>>,
    work: Arc<Work>,
) -> EguiEditor<Shown> {
    let opening = f32::from_bits(zoom.load(Ordering::Relaxed));
    plugframe_ui::editor(
        POINTS,
        shown(last_peak, seen, zoom, name, notifier, work),
        update,
    )
    .with_style(add_hangul_font)
    .with_zoom(opening)
    .with_scaling(LEAST, MOST)
    .redraw_when(changed)
}

/// Whether the editor shows something new: the report, or a zoom or a Name the plugin took back from a state while no
/// parameter changed with it, which nothing else draws the editor for.
fn changed(shown: &mut Shown) -> bool {
    f32::from_bits(shown.zoom.load(Ordering::Relaxed)) != shown.kept
        || kept_name(shown) != shown.named
        || report(shown) != shown.drawn
}

/// The Name the plugin keeps.
fn kept_name(shown: &Shown) -> String {
    shown
        .kept_name
        .lock()
        .map(|name| name.clone())
        .unwrap_or_default()
}

/// What the editor shows as it opens, at the zoom `zoom` holds.
fn shown(
    last_peak: Arc<LastPeak>,
    seen: Arc<Seen>,
    zoom: Arc<AtomicU32>,
    kept_name: Arc<Mutex<String>>,
    notifier: Arc<OnceLock<HostNotifier>>,
    work: Arc<Work>,
) -> Shown {
    let opening = f32::from_bits(zoom.load(Ordering::Relaxed));
    let name = kept_name
        .lock()
        .map(|name| name.clone())
        .unwrap_or_default();
    Shown {
        last_peak,
        seen,
        zoom,
        kept_name,
        notifier,
        zoomed: opening,
        kept: opening,
        named: name.clone(),
        fitted: false,
        drawn: Vec::new(),
        sizing: "nothing yet",
        panel: false,
        keys: Vec::new(),
        text: String::new(),
        name,
        key_on: false,
        send_on: false,
        asked: "nothing yet".to_owned(),
        work,
        moving: false,
        menu: Menu::default(),
    }
}

fn update(ui: &mut Ui, shown: &mut Shown, frame: &mut Frame<'_, Shown>) {
    let current = ui.ctx().zoom_factor();
    let kept = f32::from_bits(shown.zoom.load(Ordering::Relaxed));
    if kept != shown.kept {
        // The plugin took back a project's state while the editor is open, as Pro Tools' Paste Settings has it do from
        // the editor's own window: the editor takes its zoom.
        shown.kept = kept;
        frame.scale_to(kept);
    } else if current != shown.zoomed {
        // The editor zoomed, as the user resized it or chose a size: the plugin keeps the zoom it is at.
        shown.zoomed = current;
        shown.kept = current;
        shown.zoom.store(current.to_bits(), Ordering::Relaxed);
    }
    let named = kept_name(shown);
    if named != shown.named {
        // The plugin took back a project's state: the field shows its Name, in place of what was typed.
        shown.name.clone_from(&named);
        shown.named = named;
    }
    // A size larger than the screen, as a zoom kept from a larger screen gives, is made to fit once as the editor opens.
    if !shown.fitted
        && let Some(fit) = frame.fit_size()
    {
        shown.fitted = true;
        if frame.size().x > fit.x || frame.size().y > fit.y {
            frame.scale_to(current);
        }
    }
    if frame.resize_refused() {
        shown.sizing = "refused";
        log::info!("The host refused the editor's size");
    } else if frame.resize_adjusted() {
        shown.sizing = "given another by the host";
        log::info!(
            "The host gave the editor {:?} for the size it asked",
            frame.size()
        );
    } else if frame.dragged() {
        shown.sizing = "dragged";
        log::info!("The editor's size was dragged to {:?}", frame.size());
    }
    move_gain(ui, shown, frame);
    if shown.panel {
        // Esc closes the panel, not the host's window, in every host; the other keys stay the host's.
        frame.take_shortcut(CLOSE);
        if ui.input(|input| input.key_pressed(CLOSE.logical_key)) {
            shown.panel = false;
        }
    }
    egui::CentralPanel::default().show(ui, |ui| {
        ui.horizontal(|ui| {
            // The field is read with its label, which a screen reader otherwise leaves out.
            let label = ui.label("Name");
            if ui
                .text_edit_singleline(&mut shown.name)
                .labelled_by(label.id)
                .changed()
            {
                log::info!("The name field holds {:?}", shown.name);
                // A setting the project keeps: the host is told it changed.
                if let Ok(mut kept) = shown.kept_name.lock() {
                    kept.clone_from(&shown.name);
                }
                shown.named.clone_from(&shown.name);
                if let Some(notifier) = shown.notifier.get() {
                    notifier.notify(Notice::State);
                }
            }
        });
        ui.horizontal(|ui| {
            ui.heading("plugframe Probe");
            // egui's own command, which its links send as well.
            if ui.button("Website").clicked() {
                ui.open_url(egui::OpenUrl::new_tab(env!("CARGO_PKG_REPOSITORY")));
            }
            for (name, request) in [
                ("Play", TransportRequest::Start),
                ("Stop", TransportRequest::Stop),
            ] {
                if ui.button(name).clicked() {
                    let taken = frame.context().request_transport(request);
                    log::info!("{request:?} asked of the transport, taken: {taken}");
                }
            }
        });
        sizes(ui, frame);
        ui.horizontal(|ui| {
            widgets::presets(ui, frame, &PRESETS);
            if ui.button("About").clicked() {
                frame.open_window(ABOUT_TITLE, ABOUT, about);
            }
            if ui.button("Panel").clicked() {
                shown.panel = true;
            }
            // Pro Tools analyses the clips selected for the analysis AudioSuite plugin's editor; elsewhere, nothing.
            if ui.button("Analyze").clicked() {
                log::info!("analysis requested");
                frame.context().request_analysis();
            }
            // Pro Tools renders them, for either AudioSuite plugin's.
            if ui.button("Render").clicked() {
                log::info!("render requested");
                frame.context().request_render();
            }
            popup_menu::button(ui, shown, frame);
        });
        ui.label(format!(
            "The menu's item last chosen: {}",
            shown.menu.chosen.unwrap_or("none")
        ));
        ui.label(match frame.fit_size() {
            Some(fit) => format!("Fits the screen up to {:.0} by {:.0}", fit.x, fit.y),
            None => "On no screen".to_owned(),
        });
        ui.label(format!("The size last: {}", shown.sizing));
        widgets::slider(ui, frame, GAIN);
        ui.horizontal(|ui| {
            widgets::xy_pad(ui, frame, GAIN, SNAP, PAD);
            ui.vertical(|ui| {
                widgets::choice(ui, frame, LOOKAHEAD);
                widgets::choice(ui, frame, KEY);
                widgets::choice(ui, frame, SOLO);
                widgets::toggle(ui, frame, BYPASS);
            });
        });
        ui.horizontal(|ui| {
            widgets::toggle(ui, frame, MOVE_GAIN);
            widgets::toggle(ui, frame, MARK);
        });
        ui.horizontal(|ui| {
            widgets::toggle(ui, frame, OFFLINE_WAIT);
            widgets::toggle(ui, frame, OFFLINE_FAIL);
        });
        ui.horizontal(|ui| asks(ui, shown, frame));
        dragged::strip(ui, frame, || support_folder::path(Probe::NAME, "Dragged"));
        shown.drawn = report(shown);
        let (analysed, host) = shown.drawn.split_at(1);
        ui.label(&analysed[0]);
        ui.separator();
        ui.label("What the processor last saw:");
        // More lines than the editor has room for under its controls.
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                for line in host {
                    ui.label(line);
                }
            });
    });
    if shown.panel {
        panel(ui, shown);
    }
}

/// The buttons that ask the host to turn the key input and Send on, or off again, what came of the last request, and
/// Work, whose progress the host shows.
fn asks(ui: &mut Ui, shown: &mut Shown, frame: &Frame<'_, Shown>) {
    let context = frame.context();
    let (key_on, send_on) = (!shown.key_on, !shown.send_on);
    let mut asked = None;
    if ui.selectable_label(shown.key_on, "Key").clicked() {
        let taken = context.request_sidechain(key_on);
        shown.key_on ^= taken;
        asked = Some(("Key", key_on, taken));
    }
    if ui.selectable_label(shown.send_on, "Send").clicked() {
        let taken = context.request_aux(AuxDirection::Output, SEND, send_on);
        shown.send_on ^= taken;
        asked = Some(("Send", send_on, taken));
    }
    if let Some((bus, on, taken)) = asked {
        shown.asked = format!(
            "{bus} {}, {}",
            if on { "on" } else { "off" },
            if taken { "taken" } else { "not taken" }
        );
        log::info!("asked of the host: {}", shown.asked);
    }
    if ui.button("Work").clicked()
        && let Some(notifier) = shown.notifier.get()
    {
        shown.work.start(notifier.clone());
    }
    ui.label(format!("Asked of the host: {}", shown.asked));
}

/// While Move Gain is on, the editor's own edit of the gain: from -12 dB to 0 dB over `MOVE_SECONDS`, each
/// `MOVE_EVERY`, begun and ended as the user's drag is.
fn move_gain(ui: &Ui, shown: &mut Shown, frame: &Frame<'_, Shown>) {
    let context = frame.context();
    let phase = ui.input(|input| input.time) % MOVE_EVERY;
    let moving = context.value(MOVE_GAIN) && phase < MOVE_SECONDS;
    if moving && !shown.moving {
        context.begin(GAIN);
        log::info!("The editor began moving the gain");
    }
    if moving {
        context.set_value(GAIN, -12.0 + 12.0 * phase / MOVE_SECONDS);
    } else if shown.moving {
        context.end(GAIN);
        log::info!("The editor ended moving the gain");
    }
    shown.moving = moving;
    if context.value(MOVE_GAIN) {
        ui.ctx().request_repaint();
    }
}

/// The panel over the editor, which takes Esc alone while it is open: the keys and the text that reach the editor show
/// on it, apart, and go to the log; Esc or its button closes it.
fn panel(ui: &mut Ui, shown: &mut Shown) {
    let (keys, text) = ui.input(|input| {
        let mut keys = Vec::new();
        let mut text = String::new();
        for event in &input.events {
            match event {
                egui::Event::Key {
                    key, pressed: true, ..
                } => keys.push(key.name().to_owned()),
                egui::Event::Text(typed) => text.push_str(typed),
                _ => {}
            }
        }
        (keys, text)
    });
    for key in &keys {
        log::info!("The panel took the key {key}");
    }
    if !text.is_empty() {
        log::info!("The panel took the text {text:?}");
    }
    shown.keys.extend(keys);
    let over = shown.keys.len().saturating_sub(PANEL_KEYS);
    shown.keys.drain(..over);
    shown.text.push_str(&text);
    let over = shown.text.chars().count().saturating_sub(PANEL_KEYS * 4);
    shown.text = shown.text.chars().skip(over).collect();
    egui::Window::new("Panel")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .show(ui.ctx(), |ui| {
            ui.label("Esc closes this panel; the host gets the other keys.");
            ui.label(format!("Keys: {}", shown.keys.join(" ")));
            ui.label(format!("Text: {}", shown.text));
            if ui.button("Close").clicked() {
                shown.panel = false;
            }
        });
}

/// Has `context` fall back to the system's Hangul font, if it has one, for a name typed in Korean.
fn add_hangul_font(context: &egui::Context) {
    // Every window of the editor's (its About window, its menus) has a context of its own, and the font is megabytes.
    static HANGUL: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    let font = HANGUL.get_or_init(|| {
        #[cfg(windows)]
        let path = std::env::var_os("WINDIR")
            .map(|windows| std::path::Path::new(&windows).join(HANGUL_FONT));
        #[cfg(target_os = "macos")]
        let path = Some(std::path::PathBuf::from(HANGUL_FONT));
        #[cfg(target_os = "linux")]
        let path = std::process::Command::new("fc-match")
            .args(["--format=%{file}", "sans:lang=ko"])
            .output()
            .ok()
            .map(|found| String::from_utf8_lossy(&found.stdout).into_owned());
        let read = path.and_then(|path| std::fs::read(path).ok());
        if read.is_none() {
            log::warn!(
                "the system's Hangul font could not be read: the editor shows Hangul as boxes"
            );
        }
        read
    });
    let Some(data) = font else {
        return;
    };
    let families = [egui::FontFamily::Proportional, egui::FontFamily::Monospace]
        .map(|family| egui::epaint::text::InsertFontFamily {
            family,
            priority: egui::epaint::text::FontPriority::Lowest,
        })
        .to_vec();
    context.add_font(egui::epaint::text::FontInsert::new(
        "Hangul",
        egui::FontData::from_static(data),
        families,
    ));
}

/// The editor's sizes: each asks for its base size times the zoom, fitted to the screen, and the zoom follows.
fn sizes(ui: &mut Ui, frame: &mut Frame<'_, Shown>) {
    let current = ui.ctx().zoom_factor();
    ui.horizontal(|ui| {
        ui.label("Size");
        for zoom in ZOOMS {
            let label = format!("{}%", (zoom * 100.0).round());
            let chosen = (current - zoom).abs() < 0.005;
            if ui.selectable_label(chosen, label).clicked() {
                frame.scale_to(zoom);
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
    lines.push(match seen.track() {
        Some(track) => format!(
            "Track: {}, colour {}, {:?}",
            track.name.as_deref().unwrap_or("no name"),
            track.color.map_or_else(
                || "none".to_owned(),
                |[red, green, blue, alpha]| format!("#{red:02x}{green:02x}{blue:02x}{alpha:02x}")
            ),
            track.kind
        ),
        None => "Track: none told".to_owned(),
    });
    if let Some(track) = seen.track()
        && (track.uid.is_some() || track.index.is_some() || track.slot.is_some())
    {
        lines.push(format!(
            "Track id {}, {} {}, slot {:?}",
            track.uid.as_deref().unwrap_or("none"),
            track.index_namespace.as_deref().unwrap_or("index"),
            track
                .index
                .map_or_else(|| "none".to_owned(), |index| index.to_string()),
            track.slot
        ));
    }
    if let Some(name) = seen.track().and_then(|track| track.instance_name) {
        lines.push(format!("Instance name: {name}"));
    }
    if let Some(group) = seen.track().and_then(|track| track.instance_group) {
        lines.push(format!("Instance group: {group}"));
    }
    lines.push(match seen.host() {
        Some(host) => format!(
            "Host: {}, version {}, language {}, middle C {}",
            host.name.as_deref().unwrap_or("no name"),
            host.version.as_deref().unwrap_or("none"),
            host.language.as_deref().unwrap_or("none"),
            host.middle_c_octave
                .map_or_else(|| "none".to_owned(), |octave| format!("C{octave}"))
        ),
        None => "Host: none told".to_owned(),
    });
    let project = seen.project().unwrap_or_default();
    lines.push(format!(
        "Session: {}",
        project.path.as_deref().unwrap_or("none told")
    ));
    lines.push(match location_text(&project.location) {
        text if text.is_empty() => "Place in the project: none told".to_owned(),
        text => format!("Place in the project: {text}"),
    });
    lines.push(match seen.last_restored() {
        Some(kind) => format!("Last state taken back: {kind:?}"),
        None => "No state taken back".to_owned(),
    });
    lines.push(format!(
        "Calls on the main thread: {}",
        seen.main_thread_calls()
    ));
    let (Some((sample_rate, latency)), Some(layout)) = (seen.made_with(), seen.layout()) else {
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
    if seen.offline_edit() {
        lines.push("Made for an offline edit".to_owned());
    }
    lines.push(format!("Blocks that started over: {}", seen.starts_over()));
    lines.push(format!("Layout: {}", layout_text(layout)));
    lines.push(match (seen.key_channels(), seen.key()) {
        (Some(_), Some(key)) => format!("Key: {}", key.name()),
        _ => "Key: none".to_owned(),
    });
    lines.push(format!(
        "{}, {}, {}, {}",
        flag(transport.playing(), "playing"),
        flag(transport.recording(), "recording"),
        flag(transport.scrubbing(), "scrubbing"),
        flag(transport.looping(), "looping")
    ));
    lines.push(match transport.position() {
        Some(position) => format!(
            "Position: sample {position} ({:.3} s)",
            position as f64 / sample_rate
        ),
        None => "Position: none".to_owned(),
    });
    lines.push(match transport.tempo() {
        Some(tempo) => format!("Tempo: {tempo:.2} BPM"),
        None => "Tempo: none".to_owned(),
    });
    lines.push(musical_text(&transport));
    lines.push(match transport.timecode() {
        Some(timecode) => format!("Timecode: {}", timecode_text(&timecode)),
        None => "Timecode: none".to_owned(),
    });
    lines.extend(timeline_lines(&transport));
    lines
}

/// The rest the host says of its timeline, each fact on a line, with "none" for one it leaves out.
fn timeline_lines(transport: &Transport) -> [String; 11] {
    fn or_none<T>(value: Option<T>, text: impl FnOnce(T) -> String) -> String {
        value.map_or_else(|| "none".to_owned(), text)
    }
    fn on(value: Option<bool>) -> String {
        or_none(value, |on| if on { "on" } else { "off" }.to_owned())
    }
    [
        format!(
            "Seconds: {}",
            or_none(transport.seconds(), |at| format!("{at:.3}"))
        ),
        format!(
            "Loop in seconds: {}",
            or_none(transport.loop_seconds(), |(start, end)| format!(
                "{start:.3} to {end:.3}"
            ))
        ),
        format!(
            "Bar number: {}",
            or_none(transport.bar_number(), |number| number.to_string())
        ),
        format!(
            "Steady position: {}",
            or_none(transport.steady_position(), |at| at.to_string())
        ),
        format!(
            "System time: {}",
            or_none(transport.system_time(), |at| format!("{at} ns"))
        ),
        format!(
            "Selection: {}",
            or_none(transport.selection(), |(start, end)| format!(
                "{start} to {end}"
            ))
        ),
        format!("Click: {}", on(transport.metronome())),
        format!("Record button: {}", on(transport.record_enabled())),
        format!(
            "Feet and frames: {}",
            or_none(transport.feet_frames(), |film| film_text(&film))
        ),
        format!(
            "Key signature: {}",
            or_none(transport.scale(), |scale| notes_text(
                scale.root(),
                scale.root(),
                |key| scale.contains(key)
            ))
        ),
        format!(
            "Chord: {}",
            or_none(transport.chord(), |chord| if chord.notes() == 0 {
                "no chord".to_owned()
            } else {
                notes_text(chord.root(), chord.bass(), |key| chord.contains(key))
            })
        ),
    ]
}

/// A scale's or a chord's root, its bass where it is another, and its notes from the root up: "C/E: C E G".
fn notes_text(root: u8, bass: u8, contains: impl Fn(u8) -> bool) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let name = |key: u8| NAMES[usize::from(key % 12)];
    let mut text = name(root).to_owned();
    if bass != root {
        text.push('/');
        text.push_str(name(bass));
    }
    text.push(':');
    for key in (root..root + 12).filter(|&key| contains(key)) {
        text.push(' ');
        text.push_str(name(key));
    }
    text
}

/// The film count's rate, and its start in feet and frames.
fn film_text(film: &FeetFrames) -> String {
    let (feet, frames) = (
        film.start().div_euclid(FeetFrames::FRAMES_PER_FOOT),
        film.start().rem_euclid(FeetFrames::FRAMES_PER_FOOT),
    );
    format!("{} fps, start {feet}+{frames:02}", speed_text(film.rate()))
}

/// A rate's frames a second: "24", or "23.976" pulled down.
fn speed_text(rate: FrameRate) -> String {
    if rate.pulled_down() {
        format!("{:.3}", rate.frames_per_second() as f64 * 1000.0 / 1001.0)
    } else {
        rate.frames_per_second().to_string()
    }
}

/// `layout`'s name and the speaker each of its channels feeds, in its order: "5.1: L R C LFE Ls Rs".
fn layout_text(layout: Layout) -> String {
    let speakers: Vec<&str> = layout
        .speakers()
        .iter()
        .map(|speaker| speaker.short_name())
        .collect();
    format!("{}: {}", layout.name(), speakers.join(" "))
}

/// The position in quarter notes, the bar it is in and the time signature, and the loop's range.
fn musical_text(transport: &Transport) -> String {
    let at = match (transport.beats(), transport.bar_start()) {
        (Some(beats), Some(bar_start)) => format!(
            "Beats: {beats:.3} (bar from {bar_start:.3}, {:.3} in)",
            beats - bar_start
        ),
        (Some(beats), None) => format!("Beats: {beats:.3}"),
        (None, _) => "Beats: none".to_owned(),
    };
    let signature = transport
        .time_signature()
        .map_or("none".to_owned(), |signature| {
            format!("{}/{}", signature.numerator(), signature.denominator())
        });
    let looped = transport
        .loop_range()
        .map_or("none".to_owned(), |(start, end)| {
            format!("{start:.3} to {end:.3}")
        });
    format!("{at}; time signature {signature}; loop {looped}")
}

/// The timecode's rate, and its start as hours, minutes, seconds and frames counted at the rate's whole frames a
/// second: a drop-frame start counts without its dropped numbers, so it reads a little ahead of the host's.
fn timecode_text(timecode: &Timecode) -> String {
    let rate = timecode.rate();
    let fps = i64::from(rate.frames_per_second());
    let frames = timecode.start().div_euclid(80);
    let (hours, rest) = (frames / (fps * 3600), frames % (fps * 3600));
    let (minutes, rest) = (rest / (fps * 60), rest % (fps * 60));
    let (seconds, frame) = (rest / fps, rest % fps);
    let speed = speed_text(rate);
    let drop = if rate.drop_frame() { " drop" } else { "" };
    format!(
        "{speed}{drop} fps, start {hours:02}:{minutes:02}:{seconds:02}:{frame:02} ({frames} frames)"
    )
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use plugframe::{EditorContext, NoHost, Parameters};
    use plugframe_ui::egui::{Context, RawInput};

    use super::*;

    /// Runs the update once with `frame` at the zoom `zoom`, as the editor is drawn at it.
    fn run(frame: &mut Frame<'_, Shown>, shown: &mut Shown, zoom: f32) {
        let context = Context::default();
        context.set_zoom_factor(zoom);
        let mut output = context.run_ui(RawInput::default(), |ui| update(ui, shown, frame));
        // No renderer takes the font atlas.
        output.textures_delta.clear();
    }

    #[test]
    fn an_open_editor_shows_the_name_of_a_state_taken_back() {
        let context = EditorContext::new(
            Arc::new(Parameters::new(&crate::PARAMETERS)),
            Rc::new(NoHost),
        );
        let frame = || {
            Frame::detached(&context, POINTS)
                .with_scaling(POINTS, LEAST, MOST)
                .with_fit_size(vec2(1920.0, 1080.0))
        };
        let name = Arc::new(Mutex::new(String::from("A")));
        let mut shown = shown(
            Arc::default(),
            Arc::default(),
            Arc::default(),
            Arc::clone(&name),
            Arc::default(),
            Arc::default(),
        );
        assert_eq!(shown.name, "A");
        run(&mut frame(), &mut shown, 1.0);
        assert!(!changed(&mut shown));
        // A state taken back while the editor is open, the parameters as they were: the editor draws again for it and
        // its field shows the state's Name.
        if let Ok(mut name) = name.lock() {
            "B".clone_into(&mut name);
        }
        assert!(changed(&mut shown));
        run(&mut frame(), &mut shown, 1.0);
        assert_eq!(shown.name, "B");
        assert!(!changed(&mut shown));
    }
}
