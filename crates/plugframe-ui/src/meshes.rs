//! egui's meshes in one vertex and one index list, as both renderers draw them.

use egui::TextureId;
use egui::epaint::{ClippedPrimitive, Primitive, Vertex};

/// One mesh of a frame, in the frame's lists.
pub(crate) struct Draw {
    pub(crate) texture: TextureId,
    /// The pixels the mesh is clipped to: left, top, right and bottom.
    pub(crate) clip: [u32; 4],
    pub(crate) first_vertex: usize,
    pub(crate) first_index: usize,
    pub(crate) index_count: usize,
}

/// The meshes of `primitives` in one vertex and one index list, and how to draw each: its texture, its clip rectangle
/// in pixels within `physical`, and where it is in the lists. Meshes clipped away entirely are left out.
pub(crate) fn gather(
    primitives: &[ClippedPrimitive],
    pixels_per_point: f32,
    physical: [u32; 2],
) -> (Vec<Vertex>, Vec<u32>, Vec<Draw>) {
    let pixel = |point: f32, most: u32| (point * pixels_per_point).clamp(0.0, most as f32);
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut draws = Vec::new();
    for primitive in primitives {
        // The editor paints no callbacks of its own.
        let Primitive::Mesh(mesh) = &primitive.primitive else {
            continue;
        };
        let clip = primitive.clip_rect;
        let left = pixel(clip.min.x, physical[0]).floor() as u32;
        let top = pixel(clip.min.y, physical[1]).floor() as u32;
        let right = pixel(clip.max.x, physical[0]).ceil() as u32;
        let bottom = pixel(clip.max.y, physical[1]).ceil() as u32;
        if right <= left || bottom <= top || mesh.indices.is_empty() {
            continue;
        }
        draws.push(Draw {
            texture: mesh.texture_id,
            clip: [left, top, right, bottom],
            first_vertex: vertices.len(),
            first_index: indices.len(),
            index_count: mesh.indices.len(),
        });
        vertices.extend_from_slice(&mesh.vertices);
        indices.extend_from_slice(&mesh.indices);
    }
    (vertices, indices, draws)
}
