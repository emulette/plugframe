//! A gain whose editor a host opens in its view, as any plugin's, and the example's app opens in a window of its own
//! (`src/main.rs`): one editor, its screen code, renderer and window code, in both. In the app's window, the
//! files dropped on it are listed by name.

use plugframe::{
    Block, Editor, Param, Parameter, Parameters, Plugin, PluginError, Processor, Range, Setup,
    Smoothed,
};
use plugframe_clap::{ClapPlugin, features};
use plugframe_ui::egui::{self, DroppedFileHandle, Ui, Vec2, vec2};
use plugframe_ui::{EguiEditor, Frame, widgets};
use plugframe_vst3::Vst3Plugin;

/// The parameters, in the order hosts list them.
const PARAMETERS: [Parameter; 1] = [Parameter::new(
    "gain",
    "Gain",
    Range::Linear {
        min: -24.0,
        max: 12.0,
    },
    0.0,
)
.with_unit("dB")];

/// The gain in dB.
pub const GAIN: Param<f64> = Param::new(&PARAMETERS, 0);

/// How long the gain takes to move to a new value.
pub const RAMP_SECONDS: f64 = 0.01;

/// The editor's size, in logical pixels: the host's view's and the app's window's.
pub const SIZE: Vec2 = vec2(360.0, 240.0);

pub struct Windowed;

impl Plugin for Windowed {
    const NAME: &'static str = "plugframe Window";
    const VENDOR: &'static str = "plugframe";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    const PARAMETERS: &'static [Parameter] = &PARAMETERS;

    type Processor = GainProcessor;

    fn new() -> Self {
        Windowed
    }

    fn processor(
        &self,
        setup: &Setup,
        parameters: &Parameters,
    ) -> Result<GainProcessor, PluginError> {
        Ok(GainProcessor {
            gain: Smoothed::new(
                linear(parameters.value(GAIN)),
                RAMP_SECONDS,
                setup.sample_rate,
            ),
        })
    }

    fn editor(&self) -> Option<Box<dyn Editor>> {
        Some(Box::new(editor()))
    }
}

/// What the editor keeps: the names of the files dropped on its window, the latest last.
#[derive(Default)]
pub struct Dropped {
    pub names: Vec<String>,
}

/// The editor, the plugin's and the app's.
pub fn editor() -> EguiEditor<Dropped> {
    plugframe_ui::editor(SIZE, Dropped::default(), update)
}

/// The editor's layout: the gain, and the files dropped on its window. A host's view takes no files; the app's window
/// gives egui the files dragged over it and dropped on it.
fn update(ui: &mut Ui, dropped: &mut Dropped, frame: &mut Frame<'_, Dropped>) {
    let (hovering, names) = ui.ctx().input(|input| {
        (
            !input.raw.hovered_files.is_empty(),
            file_names(&input.raw.dropped_files),
        )
    });
    dropped.names.extend(names);
    egui::CentralPanel::default().show(ui, |ui| {
        ui.heading("plugframe Window");
        widgets::slider(ui, frame, GAIN);
        ui.separator();
        if hovering {
            ui.label("Drop the files to list them");
        } else if dropped.names.is_empty() {
            ui.label("Drop files on the app's window to list them here");
        }
        egui::ScrollArea::vertical().show(ui, |ui| {
            for name in &dropped.names {
                ui.label(name);
            }
        });
    });
}

/// The names of `files`, as the editor lists them: each one's file name, or its whole path when it has none.
pub fn file_names(files: &[DroppedFileHandle]) -> Vec<String> {
    files
        .iter()
        .map(|file| {
            let path = file.path();
            path.file_name().map_or_else(
                || path.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            )
        })
        .collect()
}

/// `db` as a linear gain.
fn linear(db: f64) -> f32 {
    10f64.powf(db / 20.0) as f32
}

/// The gain, ramped to each new value.
pub struct GainProcessor {
    gain: Smoothed,
}

impl Processor for GainProcessor {
    fn process(&mut self, block: &mut Block<'_, '_>) {
        self.gain.set_target(linear(block.value(GAIN)));
        let frames = block.frames();
        let channels = block.channels();
        for frame in 0..frames {
            let gain = self.gain.advance();
            for channel in channels.iter_mut() {
                channel[frame] *= gain;
            }
        }
    }

    fn reset(&mut self) {}
}

impl Vst3Plugin for Windowed {
    const CLASS_ID: [u32; 4] = [0x5046_574E, 0x444F_0001, 0x2B7C_91E4, 0x6A0D_3F58];
    const SUBCATEGORIES: &'static str = "Fx|Tools";
}

impl ClapPlugin for Windowed {
    const ID: &'static str = "dev.plugframe.example.window";
    const DESCRIPTION: &'static str = "A gain whose editor an app opens in a window of its own";
    const FEATURES: &'static [&'static std::ffi::CStr] = &[features::UTILITY];
}

plugframe_vst3::export!(Windowed);
plugframe_clap::export!(Windowed);
plugframe_glue::export!(Windowed);

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use plugframe_ui::egui::DroppedFile;

    use super::*;

    /// A file dropped, by its path.
    #[derive(Debug)]
    struct Dropped(PathBuf);

    impl DroppedFile for Dropped {
        fn path(&self) -> &Path {
            &self.0
        }

        fn bytes(&self) -> Result<Vec<u8>, String> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn the_files_dropped_are_listed_by_name() {
        let files: Vec<DroppedFileHandle> = ["/takes/one.wav", "/takes/two.wav", "/"]
            .into_iter()
            .map(|path| Arc::new(Dropped(PathBuf::from(path))) as DroppedFileHandle)
            .collect();
        assert_eq!(file_names(&files), ["one.wav", "two.wav", "/"]);
    }
}
