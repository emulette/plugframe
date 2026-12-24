//! Lays egui's output out as triangles on the main thread, for the window's own thread to paint.

use baseview::{HandlerError, WindowSize};
use egui::{Context, FullOutput};

use super::painter::Painting;
use super::window::WindowContext;

pub(crate) struct Renderer(WindowContext);

impl Renderer {
    pub(crate) fn new(window: &WindowContext) -> Result<Self, HandlerError> {
        Ok(Self(window.clone()))
    }

    pub(crate) fn max_texture_side(&self) -> usize {
        self.0.max_texture_side()
    }

    /// Gives the window's thread `output` to paint; an error is why the frame before was not painted, as this one is
    /// painted only after this returns.
    pub(crate) fn render(
        &mut self,
        _size: WindowSize,
        egui: &Context,
        mut output: FullOutput,
        _shown_with_host: bool,
    ) -> Result<(), HandlerError> {
        self.0.laid_out_with(egui);
        let pixels_per_point = egui.pixels_per_point();
        let set = output
            .textures_delta
            .set
            .drain()
            .flat_map(|(id, deltas)| deltas.into_iter().map(move |delta| (id, delta)))
            .collect();
        let free = output.textures_delta.free.drain().collect();
        let link = self.0.link();
        link.paint(Painting {
            primitives: egui.tessellate(output.shapes, pixels_per_point),
            pixels_per_point,
            background: egui
                .global_style()
                .visuals
                .panel_fill
                .to_normalized_gamma_f32(),
            set,
            free,
        });
        self.0.poll();
        link.failure().map_or(Ok(()), |failed| Err(failed.into()))
    }
}
