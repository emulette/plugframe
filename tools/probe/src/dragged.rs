//! The strip of the editor that drags files out of it: a short WAV and a small MIDI file, written as the drag starts.

use std::path::{Path, PathBuf};
use std::{f64, fs, io};

use plugframe_ui::Frame;
use plugframe_ui::egui::{Button, Response, Sense, Ui};

/// The WAV file: half a second of A4 at -12 dB, mono.
const SAMPLE_RATE: u32 = 48_000;
const FRAMES: u32 = SAMPLE_RATE / 2;
const HERTZ: f64 = 440.0;
const PEAK: f64 = 0.25;

/// The MIDI file: C4, E4, G4 and C5, a beat of 96 ticks each.
const KEYS: [u8; 4] = [60, 64, 67, 72];
const TICKS: u8 = 96;

/// Shows the strip, which drags both files out as the user drags it, written to `folder` as a drag starts.
pub fn strip<S: 'static>(
    ui: &mut Ui,
    frame: &mut Frame<'_, S>,
    folder: impl FnOnce() -> io::Result<PathBuf>,
) -> Response {
    let strip = ui.add(Button::new("Drag a WAV and a MIDI file out of here").sense(Sense::drag()));
    if strip.drag_started() {
        match folder().and_then(|folder| written(&folder)) {
            Ok(files) => {
                log::info!("dragged out: {files:?}");
                frame.drag_files(files);
            }
            Err(error) => log::error!("the files to drag out were not written: {error}"),
        }
    }
    strip
}

/// Both files in `folder`, written where they are not there yet: a host may be reading those of a drag before.
fn written(folder: &Path) -> io::Result<Vec<PathBuf>> {
    fs::create_dir_all(folder)?;
    [("Probe.wav", wav()), ("Probe.mid", midi())]
        .into_iter()
        .map(|(name, bytes)| {
            let path = folder.join(name);
            if fs::read(&path).is_ok_and(|there| there == bytes) {
                return Ok(path);
            }
            fs::write(&path, bytes)?;
            Ok(path)
        })
        .collect()
}

/// A WAV file of 16-bit samples.
fn wav() -> Vec<u8> {
    const SAMPLE_BYTES: u32 = 2;
    let data = FRAMES * SAMPLE_BYTES;
    let mut bytes = Vec::new();
    bytes.extend(b"RIFF");
    // The size of what follows: "WAVE", the format's chunk of 24 bytes and the data's of 8 and its samples.
    bytes.extend((4 + 24 + 8 + data).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16_u32.to_le_bytes());
    // PCM, of one channel.
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend(SAMPLE_RATE.to_le_bytes());
    bytes.extend((SAMPLE_RATE * SAMPLE_BYTES).to_le_bytes());
    bytes.extend((SAMPLE_BYTES as u16).to_le_bytes());
    bytes.extend(16_u16.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend(data.to_le_bytes());
    for frame in 0..FRAMES {
        let phase = f64::consts::TAU * HERTZ * f64::from(frame) / f64::from(SAMPLE_RATE);
        let sample = PEAK * f64::from(i16::MAX) * phase.sin();
        bytes.extend((sample as i16).to_le_bytes());
    }
    bytes
}

/// A standard MIDI file of one track.
fn midi() -> Vec<u8> {
    let mut track = Vec::new();
    for key in KEYS {
        // Each event after the ticks since the one before: on at once, off a beat later.
        track.extend([0, 0x90, key, 100]);
        track.extend([TICKS, 0x80, key, 0]);
    }
    track.extend([0, 0xFF, 0x2F, 0]);
    let mut bytes = Vec::new();
    bytes.extend(b"MThd");
    bytes.extend(6_u32.to_be_bytes());
    // One track alone, the format 0, and the ticks of a beat.
    bytes.extend(0_u16.to_be_bytes());
    bytes.extend(1_u16.to_be_bytes());
    bytes.extend(u16::from(TICKS).to_be_bytes());
    bytes.extend(b"MTrk");
    bytes.extend((track.len() as u32).to_be_bytes());
    bytes.extend(track);
    bytes
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;
    use std::sync::Arc;

    use plugframe::{EditorContext, NoHost, Parameters};
    use plugframe_ui::egui::{
        Context, Event, Modifiers, PointerButton, Pos2, RawInput, Rect, vec2,
    };

    use super::*;

    #[test]
    fn dragging_the_strip_drags_out_a_wav_and_a_midi_file_that_are_there() {
        let context = EditorContext::new(Arc::new(Parameters::new(&[])), Rc::new(NoHost));
        let folder = std::env::temp_dir().join(format!("plugframe-dragged-{}", std::process::id()));
        let egui = Context::default();
        let size = vec2(400.0, 100.0);
        // A frame of the strip alone with `events`: where it is, and the files it drags out.
        let run = |events: Vec<Event>| {
            let mut frame = Frame::<()>::detached(&context, size);
            let mut at = Pos2::ZERO;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                events,
                ..RawInput::default()
            };
            let mut output = egui.run_ui(input, |ui| {
                at = strip(ui, &mut frame, || Ok(folder.clone())).rect.center();
            });
            // No renderer takes the font atlas.
            output.textures_delta.clear();
            (at, frame.take_dragged_files())
        };
        let (at, _) = run(Vec::new());
        let press = Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        };
        run(vec![Event::PointerMoved(at)]);
        // egui may take the press alone as the start of a drag, or wait for the pointer to move.
        let files = [vec![press], vec![Event::PointerMoved(at + vec2(20.0, 0.0))]]
            .into_iter()
            .flat_map(|events| run(events).1)
            .collect::<Vec<_>>();

        let kinds: Vec<Vec<u8>> = files
            .iter()
            .filter_map(|file| Some(fs::read(file).ok()?.get(..4)?.to_vec()))
            .collect();
        assert_eq!(kinds, [b"RIFF", b"MThd"]);
        fs::remove_dir_all(&folder).expect("the test wrote the folder");
    }
}
