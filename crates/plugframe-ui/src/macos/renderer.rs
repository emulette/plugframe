//! Draws egui's output with Metal into a layer over the editor's view.
//!
//! A frame drawn as the window opens, in AppKit's display pass or at a new size is presented with the Core Animation
//! transaction it is drawn in (`presentsWithTransaction`): it shows in the first frame the host composites the view in,
//! where a frame presented on its own would show a frame later and leave the view empty, or stretched, until then. That
//! waits on the main thread for the GPU to schedule the frame, so every other frame is presented on its own.
//!
//! A frame holds its drawable from the time it is presented until the next one shows, and the layer has three. A host
//! may show none for a while, as Pro Tools while it resizes its window, or leave the transaction a frame was presented
//! with for several passes of the run loop, and a frame that asks for a fourth drawable blocks until one is freed,
//! freezing the editor. A frame drawn while the layer has no drawable free is skipped instead, and drawn again as soon
//! as one shows and frees one, not at the display's next refresh: a window that draws at each refresh often draws just
//! before Metal tells that the last one showed a frame, and waiting for the next would leave out every such frame.
//!
//! Colours are as egui_glow draws them: textures and the drawable hold gamma-encoded sRGB, the vertex colour and the
//! texture are multiplied in gamma space, and premultiplied alpha is blended there too, then dithered to 8 bits. The
//! layer is tagged sRGB, so the system shows those values as sRGB on any display.
//!
//! The device, its queue, the pipeline and the samplers are made once on the main thread and shared by every editor
//! of the process; each editor keeps its own textures, since egui numbers them per editor.
//!
//! The frames in flight may still be reading a texture egui changes: the change is copied into it on the GPU, by a
//! command buffer committed before the frame's, which the GPU runs once the frames before are done with the texture,
//! rather than written by the CPU at once, under them. A texture set again at its size takes the new image in place.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use baseview::{HandlerError, WindowContext, WindowSize, WindowWaker};
use block2::RcBlock;
use egui::epaint::{ImageDelta, Vertex};

use crate::errors::TextureRefused;
use crate::meshes::gather;
use crate::textures::{BYTES_PER_TEXEL, Copies};
use egui::{Context, FullOutput, TextureFilter, TextureId, TextureOptions, TextureWrapMode};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_core_graphics::{CGColorSpace, kCGColorSpaceSRGB};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use objc2_metal::{
    MTLBlendFactor, MTLBlitCommandEncoder, MTLBuffer, MTLClearColor, MTLCommandBuffer,
    MTLCommandEncoder, MTLCommandQueue, MTLCompileOptions, MTLCreateSystemDefaultDevice, MTLDevice,
    MTLDrawable, MTLIndexType, MTLLanguageVersion, MTLLibrary, MTLLoadAction, MTLOrigin,
    MTLPixelFormat, MTLPrimitiveType, MTLRegion, MTLRenderCommandEncoder, MTLRenderPassDescriptor,
    MTLRenderPipelineDescriptor, MTLRenderPipelineState, MTLResourceOptions, MTLSamplerAddressMode,
    MTLSamplerDescriptor, MTLSamplerMinMagFilter, MTLSamplerState, MTLScissorRect, MTLSize,
    MTLStoreAction, MTLTexture, MTLTextureDescriptor,
};
use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer, CATransaction};

use super::errors::{NoMetal, Unmade};
use super::view;

const SHADERS: &str = r"
#include <metal_stdlib>
using namespace metal;

struct Vertex {
    packed_float2 pos;
    packed_float2 uv;
    uchar4 color;
};

struct Fragment {
    float4 position [[position]];
    float2 uv;
    float4 color;
};

vertex Fragment vertex_main(const device Vertex* vertices [[buffer(0)]],
                            constant float2& screen [[buffer(1)]],
                            uint id [[vertex_id]]) {
    Vertex v = vertices[id];
    Fragment out;
    out.position = float4(2.0 * v.pos.x / screen.x - 1.0, 1.0 - 2.0 * v.pos.y / screen.y, 0.0, 1.0);
    out.uv = v.uv;
    out.color = float4(v.color) / 255.0;
    return out;
}

// Interleaved gradient noise (Jimenez 2014), as egui_glow dithers with.
float noise(float2 n) {
    float f = 0.06711056 * n.x + 0.00583715 * n.y;
    return fract(52.9829189 * fract(f));
}

fragment float4 fragment_main(Fragment in [[stage_in]],
                              texture2d<float> image [[texture(0)]],
                              sampler image_sampler [[sampler(0)]]) {
    float4 color = in.color * image.sample(image_sampler, in.uv);
    color.rgb += (noise(in.position.xy) - 0.5) * 0.95 / 255.0;
    return color;
}
";
const VERTEX_FUNCTION: &str = "vertex_main";
const FRAGMENT_FUNCTION: &str = "fragment_main";
const DRAWABLE_FORMAT: MTLPixelFormat = MTLPixelFormat::BGRA8Unorm;
const TEXTURE_FORMAT: MTLPixelFormat = MTLPixelFormat::RGBA8Unorm;
/// The widest and tallest texture every Apple silicon GPU takes, of the Apple3 family on.
const MAX_TEXTURE_SIDE: usize = 16384;
/// How long after the layer gave no drawable the frame is drawn again: as long as the layer waits for one before it
/// gives none, so that a layer that keeps giving none leaves the main thread half the time.
const DRAWABLE_RETRY: Duration = Duration::from_secs(1);

thread_local! {
    /// The process's Metal objects, made by the first editor that opens.
    static GPU: RefCell<Option<Rc<Gpu>>> = const { RefCell::new(None) };
}

/// What every editor draws with.
struct Gpu {
    device: Retained<ProtocolObject<dyn MTLDevice>>,
    queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    samplers: RefCell<HashMap<TextureOptions, Retained<ProtocolObject<dyn MTLSamplerState>>>>,
}

/// The version of the Metal Shading Language the shaders are compiled at, the lowest they compile at. Without one, Metal
/// takes the version of the SDK the host was linked with: a version below 2.1 for a host linked with an SDK older than
/// macOS 10.14's, as Audacity 3.7 is, in which reading a `packed_float2`'s components does not compile.
const SHADER_LANGUAGE: MTLLanguageVersion = MTLLanguageVersion::Version2_1;

/// The shaders, compiled for `device` at `SHADER_LANGUAGE`; a compile error is logged.
fn library(
    device: &ProtocolObject<dyn MTLDevice>,
) -> Result<Retained<ProtocolObject<dyn MTLLibrary>>, NoMetal> {
    let options = MTLCompileOptions::new();
    options.setLanguageVersion(SHADER_LANGUAGE);
    device
        .newLibraryWithSource_options_error(&NSString::from_str(SHADERS), Some(&options))
        .map_err(|error| {
            log::error!(
                "Metal did not compile the editor's shaders: {}",
                error.localizedDescription()
            );
            NoMetal
        })
}

impl Gpu {
    /// The process's, made now if no editor has made it yet.
    fn shared() -> Result<Rc<Self>, NoMetal> {
        GPU.with_borrow_mut(|gpu| {
            if let Some(gpu) = gpu {
                return Ok(Rc::clone(gpu));
            }
            let made = Rc::new(Self::new()?);
            *gpu = Some(Rc::clone(&made));
            Ok(made)
        })
    }

    fn new() -> Result<Self, NoMetal> {
        let device = MTLCreateSystemDefaultDevice().ok_or(NoMetal)?;
        let queue = device.newCommandQueue().ok_or(NoMetal)?;
        let library = library(&device)?;
        let vertex = library
            .newFunctionWithName(&NSString::from_str(VERTEX_FUNCTION))
            .ok_or(NoMetal)?;
        let fragment = library
            .newFunctionWithName(&NSString::from_str(FRAGMENT_FUNCTION))
            .ok_or(NoMetal)?;
        let descriptor = MTLRenderPipelineDescriptor::new();
        descriptor.setVertexFunction(Some(&vertex));
        descriptor.setFragmentFunction(Some(&fragment));
        // SAFETY: attachment 0 always exists.
        let attachment = unsafe { descriptor.colorAttachments().objectAtIndexedSubscript(0) };
        attachment.setPixelFormat(DRAWABLE_FORMAT);
        attachment.setBlendingEnabled(true);
        // Premultiplied alpha; the alpha factors keep the drawable's alpha meaningful, as egui_glow's do.
        attachment.setSourceRGBBlendFactor(MTLBlendFactor::One);
        attachment.setDestinationRGBBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
        attachment.setSourceAlphaBlendFactor(MTLBlendFactor::OneMinusDestinationAlpha);
        attachment.setDestinationAlphaBlendFactor(MTLBlendFactor::One);
        let pipeline = device
            .newRenderPipelineStateWithDescriptor_error(&descriptor)
            .map_err(|error| {
                log::error!(
                    "Metal made no pipeline for the editor: {}",
                    error.localizedDescription()
                );
                NoMetal
            })?;
        Ok(Self {
            device,
            queue,
            pipeline,
            samplers: RefCell::new(HashMap::new()),
        })
    }

    /// The sampler for textures with `options`, made the first time.
    fn sampler(
        &self,
        options: TextureOptions,
    ) -> Result<Retained<ProtocolObject<dyn MTLSamplerState>>, NoMetal> {
        if let Some(sampler) = self.samplers.borrow().get(&options) {
            return Ok(sampler.clone());
        }
        let descriptor = MTLSamplerDescriptor::new();
        descriptor.setMagFilter(filter(options.magnification));
        descriptor.setMinFilter(filter(options.minification));
        let wrap = match options.wrap_mode {
            TextureWrapMode::ClampToEdge => MTLSamplerAddressMode::ClampToEdge,
            TextureWrapMode::Repeat => MTLSamplerAddressMode::Repeat,
            TextureWrapMode::MirroredRepeat => MTLSamplerAddressMode::MirrorRepeat,
        };
        descriptor.setSAddressMode(wrap);
        descriptor.setTAddressMode(wrap);
        let sampler = self
            .device
            .newSamplerStateWithDescriptor(&descriptor)
            .ok_or(NoMetal)?;
        self.samplers.borrow_mut().insert(options, sampler.clone());
        Ok(sampler)
    }

    /// A texture of `width` × `height` texels `texels`, 4 bytes each, rows packed, sampled as `options` say.
    ///
    /// # Errors
    ///
    /// `Unmade::Size` for an image of no texels, or wider or taller than the device takes, which Metal is not asked
    /// for; `Unmade::NoMetal` if Metal did not make the texture or its sampler.
    fn texture(
        &self,
        width: usize,
        height: usize,
        texels: &[u8],
        options: TextureOptions,
    ) -> Result<Texture, Unmade> {
        if width == 0 || height == 0 || width.max(height) > MAX_TEXTURE_SIDE {
            return Err(Unmade::Size);
        }
        // SAFETY: a 2D texture descriptor of a format and size the device takes.
        let descriptor = unsafe {
            MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                TEXTURE_FORMAT,
                width,
                height,
                false,
            )
        };
        let texture = self
            .device
            .newTextureWithDescriptor(&descriptor)
            .ok_or(Unmade::NoMetal)?;
        // No command buffer has the new texture yet, so the CPU writes it at once.
        write(&texture, [0, 0], width, height, texels);
        Ok(Texture {
            texture,
            sampler: self.sampler(options)?,
        })
    }

    /// A buffer holding a copy of `data`.
    fn buffer<T>(&self, data: &[T]) -> Result<Retained<ProtocolObject<dyn MTLBuffer>>, NoMetal> {
        let pointer = NonNull::from(data).cast::<c_void>();
        // SAFETY: `pointer` points to `size_of_val(data)` readable bytes, copied before the call returns.
        unsafe {
            self.device.newBufferWithBytes_length_options(
                pointer,
                size_of_val(data),
                MTLResourceOptions::StorageModeShared,
            )
        }
        .ok_or(NoMetal)
    }
}

/// Writes the `width` × `height` texels `texels`, 4 bytes each, rows packed, into `texture` at `at`, which the caller
/// has checked they lie within, from the CPU at once, under any frame the GPU is drawing with it.
fn write(
    texture: &ProtocolObject<dyn MTLTexture>,
    at: [usize; 2],
    width: usize,
    height: usize,
    texels: &[u8],
) {
    let [x, y] = at;
    let region = MTLRegion {
        origin: MTLOrigin { x, y, z: 0 },
        size: MTLSize {
            width,
            height,
            depth: 1,
        },
    };
    let pointer = NonNull::from(texels).cast::<c_void>();
    // SAFETY: `texels` holds `width` × `height` texels of 4 bytes, rows packed, and the region lies within the texture.
    unsafe {
        texture.replaceRegion_mipmapLevel_withBytes_bytesPerRow(
            region,
            0,
            pointer,
            width * BYTES_PER_TEXEL,
        );
    }
}

/// The changes a frame copies into textures the GPU may still be reading, in a command buffer of their own, which is
/// committed as they are dropped: at the end of the frame's texture changes, or as the renderer goes after a panic
/// left them, as Metal takes no command buffer let go with its encoder still open.
struct Uploads {
    commands: Retained<ProtocolObject<dyn MTLCommandBuffer>>,
    blit: Retained<ProtocolObject<dyn MTLBlitCommandEncoder>>,
}

impl Drop for Uploads {
    fn drop(&mut self) {
        self.blit.endEncoding();
        self.commands.commit();
    }
}

/// Copies the `width` × `height` texels `texels`, 4 bytes each, rows packed, into `texture` at `at`, which the caller
/// has checked they lie within, among the frame's `uploads`, begun here if they are not yet. Where Metal gives no
/// command buffer or buffer to copy with, the CPU writes the change at once, once the copies before it are done, so
/// that none lands over it: the frames in flight may draw part of it, rather than the texture lacking it for good.
fn upload(
    uploads: &mut Option<Uploads>,
    gpu: &Gpu,
    texture: &ProtocolObject<dyn MTLTexture>,
    at: [usize; 2],
    width: usize,
    height: usize,
    texels: &[u8],
) {
    if width == 0 || height == 0 {
        return;
    }
    let begun = match uploads {
        Some(begun) => Some(begun),
        None => gpu
            .queue
            .commandBuffer()
            .and_then(|commands| {
                let blit = commands.blitCommandEncoder()?;
                Some(Uploads { commands, blit })
            })
            .map(|begun| uploads.insert(begun)),
    };
    let (Some(begun), Ok(source)) = (begun, gpu.buffer(texels)) else {
        if let Some(before) = uploads.take() {
            let commands = before.commands.clone();
            drop(before);
            commands.waitUntilCompleted();
        }
        write(texture, at, width, height, texels);
        return;
    };
    let row_bytes = width * BYTES_PER_TEXEL;
    let [x, y] = at;
    // SAFETY: `source` holds `width` × `height` texels of 4 bytes, rows packed, and the region lies within the texture;
    // the command buffer keeps both alive until it is done with them. A 2D texture takes no bytes per image.
    unsafe {
        begun.blit.copyFromBuffer_sourceOffset_sourceBytesPerRow_sourceBytesPerImage_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
            &source,
            0,
            row_bytes,
            0,
            MTLSize {
                width,
                height,
                depth: 1,
            },
            texture,
            0,
            0,
            MTLOrigin { x, y, z: 0 },
        );
    }
}

fn filter(filter: TextureFilter) -> MTLSamplerMinMagFilter {
    match filter {
        TextureFilter::Nearest => MTLSamplerMinMagFilter::Nearest,
        TextureFilter::Linear => MTLSamplerMinMagFilter::Linear,
    }
}

/// Whether the `width` × `height` texels at `at` lie within a texture of `size`.
fn lies_within(size: [usize; 2], at: [usize; 2], width: usize, height: usize) -> bool {
    let ends = [at[0].checked_add(width), at[1].checked_add(height)];
    ends.iter()
        .zip(size)
        .all(|(end, side)| end.is_some_and(|end| end <= side))
}

/// Whether a frame is to be skipped, as every drawable is taken when `full` says so; `skipped` then has the next frame
/// to show ask for it again, until a frame is not skipped.
fn skips(skipped: &AtomicBool, full: impl Fn() -> bool) -> bool {
    if !full() {
        skipped.store(false, Ordering::SeqCst);
        return false;
    }
    skipped.store(true, Ordering::SeqCst);
    // The frames in flight may all have shown before the mark, and none is then left to see it.
    if full() {
        return true;
    }
    skipped.store(false, Ordering::SeqCst);
    false
}

struct Texture {
    texture: Retained<ProtocolObject<dyn MTLTexture>>,
    sampler: Retained<ProtocolObject<dyn MTLSamplerState>>,
}

pub(crate) struct Renderer {
    gpu: Rc<Gpu>,
    layer: Retained<CAMetalLayer>,
    textures: HashMap<TextureId, Texture>,
    /// A copy of each texture whose setting failed, with the patches egui sent for it since, which each frame tries to
    /// make it from again.
    failed: Copies,
    /// The changes the frame being drawn copies into its textures, committed before it draws.
    uploads: Option<Uploads>,
    /// The layer's geometry as last set: its size in physical pixels and its scale.
    geometry: Option<([u32; 2], f64)>,
    /// The frames presented and not yet shown, each holding its drawable, beside the one the screen shows. Metal counts
    /// them down, on a thread of its own, as each shows.
    in_flight: Arc<AtomicUsize>,
    /// The last frame was skipped: the next to show has the window draw it again.
    skipped: Arc<AtomicBool>,
    /// Has the window look for a skipped frame from Metal's thread.
    waker: WindowWaker,
}

impl Renderer {
    /// A renderer drawing into a new layer over the view of `window`.
    pub(crate) fn new(window: &WindowContext) -> Result<Self, HandlerError> {
        let gpu = Gpu::shared()?;
        let layer = CAMetalLayer::new();
        layer.setDevice(Some(&gpu.device));
        layer.setPixelFormat(DRAWABLE_FORMAT);
        layer.setFramebufferOnly(true);
        layer.setOpaque(true);
        // SAFETY: the constant is a colour space name the system defines.
        let srgb = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }));
        layer.setColorspace(srgb.as_deref());
        if !view::add_layer(window, &layer) {
            return Err(HandlerError::from(NoMetal));
        }
        Ok(Self {
            gpu,
            layer,
            textures: HashMap::new(),
            failed: Copies::default(),
            uploads: None,
            geometry: None,
            in_flight: Arc::new(AtomicUsize::new(0)),
            skipped: Arc::new(AtomicBool::new(false)),
            waker: window.waker(),
        })
    }

    /// Whether a frame drawn now is to be skipped, as the frames in flight and the one shown hold every drawable and it
    /// would wait for one; the window is then polled as a frame shows.
    pub(crate) fn skips_frame(&self) -> bool {
        let drawables = self.layer.maximumDrawableCount();
        skips(&self.skipped, || {
            self.in_flight.load(Ordering::SeqCst) + 1 >= drawables
        })
    }

    /// Whether the last frame was skipped.
    pub(crate) fn skipped(&self) -> bool {
        self.skipped.load(Ordering::SeqCst)
    }

    /// The widest and tallest texture the renderer draws, in texels, which egui keeps its textures within.
    pub(crate) fn max_texture_side(&self) -> usize {
        MAX_TEXTURE_SIDE
    }

    /// Takes the texture changes in `output` of `egui`, and draws and presents its shapes over the whole window,
    /// `size`, with the current Core Animation transaction when `with_transaction`.
    pub(crate) fn render(
        &mut self,
        size: WindowSize,
        egui: &Context,
        mut output: FullOutput,
        with_transaction: bool,
    ) -> Result<(), HandlerError> {
        // The textures delta must be emptied as it is applied, a frame that fails included: egui checks that none is
        // left when it drops, and the textures it frees go. The textures whose setting failed are made first, so that
        // this frame's patches reach them; but not those the frame sets whole again, which their old copy would not
        // reach.
        for (id, deltas) in &output.textures_delta.set {
            if deltas.iter().any(|delta| delta.pos.is_none()) {
                self.failed.remove(*id);
            }
        }
        let mut set = self.make_failed();
        for (id, deltas) in output.textures_delta.set.drain() {
            for delta in deltas {
                if let Err(failed) = self.set_texture(id, &delta) {
                    set = set.and(Err(failed));
                }
            }
        }
        // The copies are committed before the frame that draws with them.
        drop(self.uploads.take());
        let pixels_per_point = egui.pixels_per_point();
        let primitives = egui.tessellate(output.shapes, pixels_per_point);
        let background = egui.global_style().visuals.panel_fill;
        let drawn = set.and_then(|()| {
            self.present(
                size,
                &primitives,
                pixels_per_point,
                background,
                with_transaction,
            )
        });
        for id in output.textures_delta.free.drain() {
            self.textures.remove(&id);
            self.failed.remove(id);
        }
        Ok(drawn?)
    }

    /// Makes each texture whose setting failed from its copy, which has the patches since. Metal gives no reason for a
    /// texture it does not make, and one within the device's limits it rarely refuses: each is tried again in each frame
    /// until it is made, the frames failing meanwhile. One of a size no texture has is let go, and the editor draws
    /// without it.
    fn make_failed(&mut self) -> Result<(), NoMetal> {
        let gpu = &self.gpu;
        self.failed
            .restore(
                &mut self.textures,
                |kept| gpu.texture(kept.width, kept.height, &kept.texels, kept.options),
                |unmade| matches!(unmade, Unmade::Size),
                false,
            )
            .map_err(NoMetal::from)
    }

    fn set_texture(&mut self, id: TextureId, delta: &ImageDelta) -> Result<(), NoMetal> {
        let [width, height] = delta.image.resolution();
        let egui::ImageData::Color(image) = &delta.image;
        match delta.pos {
            Some([x, y]) => {
                let Some(texture) = self.textures.get(&id) else {
                    // A texture whose setting failed takes the patch in its copy, which it is made from again.
                    self.failed.note(id, delta);
                    return Ok(());
                };
                let size = [texture.texture.width(), texture.texture.height()];
                if !lies_within(size, [x, y], width, height) {
                    return Err(NoMetal);
                }
                upload(
                    &mut self.uploads,
                    &self.gpu,
                    &texture.texture,
                    [x, y],
                    width,
                    height,
                    image.as_raw(),
                );
                Ok(())
            }
            None => {
                let set = match self.textures.get_mut(&id) {
                    // A texture set again at its size, as a video's each frame, takes the image in place.
                    Some(texture)
                        if texture.texture.width() == width
                            && texture.texture.height() == height =>
                    {
                        self.gpu
                            .sampler(delta.options)
                            .map(|sampler| {
                                texture.sampler = sampler;
                                upload(
                                    &mut self.uploads,
                                    &self.gpu,
                                    &texture.texture,
                                    [0, 0],
                                    width,
                                    height,
                                    image.as_raw(),
                                );
                            })
                            .map_err(Unmade::from)
                    }
                    _ => self
                        .gpu
                        .texture(width, height, image.as_raw(), delta.options)
                        .map(|texture| {
                            self.textures.insert(id, texture);
                        }),
                };
                // A texture set again that cannot be set goes, so that no patch of its new image reaches the old one.
                // One no texture can be made of is let go, and the editor draws without it; any other's copy takes the
                // patches, and it is made from that in the next frames.
                match set {
                    Ok(()) => {
                        self.failed.remove(id);
                        Ok(())
                    }
                    Err(why @ Unmade::Size) => {
                        log::warn!("{}", TextureRefused { id, why });
                        self.textures.remove(&id);
                        self.failed.remove(id);
                        Ok(())
                    }
                    Err(Unmade::NoMetal) => {
                        self.textures.remove(&id);
                        self.failed.note(id, delta);
                        Err(NoMetal)
                    }
                }
            }
        }
    }

    /// Draws `primitives` over `background` into the layer's next drawable and presents it, with the current
    /// transaction when `with_transaction`.
    fn present(
        &mut self,
        size: WindowSize,
        primitives: &[egui::ClippedPrimitive],
        pixels_per_point: f32,
        background: egui::Color32,
        with_transaction: bool,
    ) -> Result<(), NoMetal> {
        let physical = [size.physical.width, size.physical.height];
        if physical[0] == 0 || physical[1] == 0 {
            return Ok(());
        }
        if self.skips_frame() {
            return Ok(());
        }
        self.set_geometry(physical, size.scale_factor);
        self.layer.setPresentsWithTransaction(with_transaction);
        let Some(drawable) = self.layer.nextDrawable() else {
            // No drawable came in time: this frame is skipped, and drawn again later.
            self.waker.request_redraw_after(DRAWABLE_RETRY);
            return Ok(());
        };
        let (vertices, indices, draws) = gather(primitives, pixels_per_point, physical);
        // Made before the encoder: a buffer Metal does not make ends the frame, and Metal takes no command buffer let go
        // with its encoder still open.
        let buffers = if draws.is_empty() {
            None
        } else {
            Some((self.gpu.buffer(&vertices)?, self.gpu.buffer(&indices)?))
        };
        let pass = MTLRenderPassDescriptor::renderPassDescriptor();
        // SAFETY: attachment 0 always exists.
        let attachment = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
        attachment.setTexture(Some(&drawable.texture()));
        attachment.setLoadAction(MTLLoadAction::Clear);
        attachment.setStoreAction(MTLStoreAction::Store);
        let [red, green, blue, alpha] = background.to_normalized_gamma_f32();
        attachment.setClearColor(MTLClearColor {
            red: f64::from(red),
            green: f64::from(green),
            blue: f64::from(blue),
            alpha: f64::from(alpha),
        });
        let commands = self.gpu.queue.commandBuffer().ok_or(NoMetal)?;
        let encoder = commands
            .renderCommandEncoderWithDescriptor(&pass)
            .ok_or(NoMetal)?;
        if let Some((vertex_buffer, index_buffer)) = &buffers {
            let screen = [
                physical[0] as f32 / pixels_per_point,
                physical[1] as f32 / pixels_per_point,
            ];
            encoder.setRenderPipelineState(&self.gpu.pipeline);
            let screen_pointer = NonNull::from(&screen).cast::<c_void>();
            // SAFETY: the buffers and bytes outlive the encoding, and the indices bound below are the ones the
            // shaders read: the vertices at 0, the screen size at 1, the texture and sampler at 0.
            unsafe {
                encoder.setVertexBuffer_offset_atIndex(Some(vertex_buffer), 0, 0);
                encoder.setVertexBytes_length_atIndex(screen_pointer, size_of_val(&screen), 1);
                for draw in &draws {
                    let Some(texture) = self.textures.get(&draw.texture) else {
                        continue;
                    };
                    let [left, top, right, bottom] = draw.clip.map(|edge| edge as usize);
                    encoder.setScissorRect(MTLScissorRect {
                        x: left,
                        y: top,
                        width: right - left,
                        height: bottom - top,
                    });
                    encoder
                        .setVertexBufferOffset_atIndex(draw.first_vertex * size_of::<Vertex>(), 0);
                    encoder.setFragmentTexture_atIndex(Some(&texture.texture), 0);
                    encoder.setFragmentSamplerState_atIndex(Some(&texture.sampler), 0);
                    encoder
                        .drawIndexedPrimitives_indexCount_indexType_indexBuffer_indexBufferOffset(
                            MTLPrimitiveType::Triangle,
                            draw.index_count,
                            MTLIndexType::UInt32,
                            index_buffer,
                            draw.first_index * size_of::<u32>(),
                        );
                }
            }
        }
        encoder.endEncoding();
        self.in_flight.fetch_add(1, Ordering::SeqCst);
        let (in_flight, skipped, waker) = (
            Arc::clone(&self.in_flight),
            Arc::clone(&self.skipped),
            self.waker.clone(),
        );
        let shown = RcBlock::new(move |_| {
            in_flight.fetch_sub(1, Ordering::SeqCst);
            if skipped.load(Ordering::SeqCst) {
                waker.request_poll();
            }
        });
        // SAFETY: Metal copies the block, which takes the drawable and returns nothing, as the handler does.
        unsafe { drawable.addPresentedHandler(RcBlock::as_ptr(&shown)) };
        if with_transaction {
            // Committed, scheduled, then presented, as Core Animation asks.
            commands.commit();
            commands.waitUntilScheduled();
            drawable.present();
        } else {
            commands.presentDrawable(ProtocolObject::from_ref(&*drawable));
            commands.commit();
        }
        Ok(())
    }

    /// Sizes the layer to `physical` pixels at `scale`, without the implicit animation a layer's change carries.
    fn set_geometry(&mut self, physical: [u32; 2], scale: f64) {
        if self.geometry == Some((physical, scale)) {
            return;
        }
        self.geometry = Some((physical, scale));
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        self.layer.setFrame(NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(
                f64::from(physical[0]) / scale,
                f64::from(physical[1]) / scale,
            ),
        ));
        self.layer.setContentsScale(scale);
        self.layer
            .setDrawableSize(NSSize::new(f64::from(physical[0]), f64::from(physical[1])));
        CATransaction::commit();
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        self.layer.removeFromSuperlayer();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Linked as a host built with an SDK older than macOS 10.14's is, with
    /// `RUSTFLAGS="-C link-arg=-Wl,-platform_version,macos,10.13,10.13"`, the shaders compile only at a version set.
    #[test]
    fn the_shaders_compile_at_their_language_version() {
        let device = MTLCreateSystemDefaultDevice().expect("the machine has a Metal device");
        assert!(library(&device).is_ok());
    }

    #[test]
    fn a_patch_lies_within_a_texture_up_to_its_edges() {
        for (at, width, height, within) in [
            ([0, 0], 4, 2, true),
            ([3, 1], 1, 1, true),
            ([3, 0], 2, 1, false),
            ([0, 1], 1, 2, false),
            ([usize::MAX, 0], 1, 1, false),
            ([0, usize::MAX], 1, 1, false),
        ] {
            assert_eq!(
                lies_within([4, 2], at, width, height),
                within,
                "{width} × {height} at {at:?}"
            );
        }
    }

    #[test]
    fn a_frame_is_skipped_only_while_one_in_flight_is_left_to_ask_for_it_again() {
        let skipped = AtomicBool::new(false);
        assert!(!skips(&skipped, || false));
        assert!(!skipped.load(Ordering::SeqCst));

        // The frames in flight show just after the first look, before the frame is marked as skipped.
        let looks = AtomicUsize::new(0);
        assert!(!skips(&skipped, || looks.fetch_add(1, Ordering::SeqCst) == 0));
        assert!(!skipped.load(Ordering::SeqCst));

        assert!(skips(&skipped, || true));
        assert!(skipped.load(Ordering::SeqCst));

        // A frame drawn since shows what the skipped one would have.
        assert!(!skips(&skipped, || false));
        assert!(!skipped.load(Ordering::SeqCst));
    }
}
