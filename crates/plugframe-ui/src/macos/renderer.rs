//! Draws egui's output with Metal into a layer over the editor's view.
//!
//! A frame drawn as the window opens, in AppKit's display pass or at a new size is presented with the Core Animation
//! transaction it is drawn in (`presentsWithTransaction`): it shows in the first frame the host composites the view in,
//! where a frame presented on its own would show a frame later and leave the view empty, or stretched, until then. That
//! waits on the main thread for the GPU to schedule the frame, so every other frame is presented on its own.
//!
//! A frame holds its drawable from the time it is presented until the next one shows, and the layer has three. A host
//! may show none for a while, as Pro Tools while it resizes its window, or leave the transaction a frame was presented
//! with for several passes of the run loop, and a frame that asked for a fourth drawable waited a second for one,
//! freezing the editor. A frame drawn while the layer has no drawable free is skipped instead, and drawn again as soon
//! as one shows and frees one.
//!
//! Colours are as egui_glow draws them: textures and the drawable hold gamma-encoded sRGB, the vertex colour and the
//! texture are multiplied in gamma space, and premultiplied alpha is blended there too, then dithered to 8 bits. The
//! layer is tagged sRGB, so the system shows those values as sRGB on any display.
//!
//! The device, its queue, the pipeline and the samplers are made once on the main thread and shared by every editor
//! of the process; each editor keeps its own textures, since egui numbers them per editor.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use baseview::{HandlerError, WindowContext, WindowSize, WindowWaker};
use block2::RcBlock;
use egui::epaint::{ImageDelta, Primitive, Vertex};
use egui::{Context, FullOutput, TextureFilter, TextureId, TextureOptions, TextureWrapMode};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_core_graphics::{CGColorSpace, kCGColorSpaceSRGB};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use objc2_metal::{
    MTLBlendFactor, MTLBuffer, MTLClearColor, MTLCommandBuffer, MTLCommandEncoder, MTLCommandQueue,
    MTLCreateSystemDefaultDevice, MTLDevice, MTLDrawable, MTLIndexType, MTLLibrary, MTLLoadAction,
    MTLOrigin, MTLPixelFormat, MTLPrimitiveType, MTLRegion, MTLRenderCommandEncoder,
    MTLRenderPassDescriptor, MTLRenderPipelineDescriptor, MTLRenderPipelineState,
    MTLResourceOptions, MTLSamplerAddressMode, MTLSamplerDescriptor, MTLSamplerMinMagFilter,
    MTLSamplerState, MTLScissorRect, MTLSize, MTLStoreAction, MTLTexture, MTLTextureDescriptor,
};
use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer, CATransaction};

use super::errors::NoMetal;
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
const BYTES_PER_TEXEL: usize = 4;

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
        let library = device
            .newLibraryWithSource_options_error(&NSString::from_str(SHADERS), None)
            .map_err(|_| NoMetal)?;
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
            .map_err(|_| NoMetal)?;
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
}

fn filter(filter: TextureFilter) -> MTLSamplerMinMagFilter {
    match filter {
        TextureFilter::Nearest => MTLSamplerMinMagFilter::Nearest,
        TextureFilter::Linear => MTLSamplerMinMagFilter::Linear,
    }
}

struct Texture {
    texture: Retained<ProtocolObject<dyn MTLTexture>>,
    sampler: Retained<ProtocolObject<dyn MTLSamplerState>>,
}

/// One mesh of a frame, in the frame's shared vertex and index buffers.
struct Draw {
    texture: TextureId,
    scissor: MTLScissorRect,
    vertex_offset: usize,
    index_offset: usize,
    index_count: usize,
}

pub(crate) struct Renderer {
    gpu: Rc<Gpu>,
    layer: Retained<CAMetalLayer>,
    textures: HashMap<TextureId, Texture>,
    /// The layer's geometry as last set: its size in physical pixels and its scale.
    geometry: Option<([u32; 2], f64)>,
    /// The frames presented and not yet shown, each holding its drawable, beside the one the screen shows. Metal counts
    /// them down, on a thread of its own, as each shows.
    in_flight: Arc<AtomicUsize>,
    /// A frame was skipped since a frame last showed: the next to show has the window draw again.
    skipped: Arc<AtomicBool>,
    /// Asks the window for a frame from Metal's thread.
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
            geometry: None,
            in_flight: Arc::new(AtomicUsize::new(0)),
            skipped: Arc::new(AtomicBool::new(false)),
            waker: window.waker(),
        })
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
        // The textures delta must be emptied as it is applied: egui checks that none is left when it drops.
        for (id, deltas) in output.textures_delta.set.drain() {
            for delta in deltas {
                self.set_texture(id, &delta)?;
            }
        }
        let pixels_per_point = egui.pixels_per_point();
        let primitives = egui.tessellate(output.shapes, pixels_per_point);
        let background = egui.global_style().visuals.panel_fill;
        self.present(
            size,
            &primitives,
            pixels_per_point,
            background,
            with_transaction,
        )?;
        for id in output.textures_delta.free.drain() {
            self.textures.remove(&id);
        }
        Ok(())
    }

    fn set_texture(&mut self, id: TextureId, delta: &ImageDelta) -> Result<(), NoMetal> {
        let [width, height] = delta.image.size();
        let egui::ImageData::Color(image) = &delta.image;
        let origin = match delta.pos {
            Some([x, y]) => {
                let texture = self.textures.get(&id).ok_or(NoMetal)?;
                (x, y, &texture.texture)
            }
            None => {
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
                    .gpu
                    .device
                    .newTextureWithDescriptor(&descriptor)
                    .ok_or(NoMetal)?;
                let sampler = self.gpu.sampler(delta.options)?;
                self.textures.insert(id, Texture { texture, sampler });
                let texture = self.textures.get(&id).ok_or(NoMetal)?;
                (0, 0, &texture.texture)
            }
        };
        let (x, y, texture) = origin;
        let bytes = image.as_raw();
        let region = MTLRegion {
            origin: MTLOrigin { x, y, z: 0 },
            size: MTLSize {
                width,
                height,
                depth: 1,
            },
        };
        let pointer = NonNull::new(bytes.as_ptr().cast_mut().cast::<c_void>()).ok_or(NoMetal)?;
        // SAFETY: `bytes` holds `width` × `height` texels of 4 bytes, rows packed, and the region lies within the
        // texture: egui sends patches within the texture it set before.
        unsafe {
            texture.replaceRegion_mipmapLevel_withBytes_bytesPerRow(
                region,
                0,
                pointer,
                width * BYTES_PER_TEXEL,
            );
        }
        Ok(())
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
        // The frames in flight and the one shown hold every drawable: the next would wait for one.
        let in_flight = self.in_flight.load(Ordering::Acquire);
        if in_flight + 1 >= self.layer.maximumDrawableCount() {
            self.skipped.store(true, Ordering::Release);
            return Ok(());
        }
        self.set_geometry(physical, size.scale_factor);
        self.layer.setPresentsWithTransaction(with_transaction);
        let Some(drawable) = self.layer.nextDrawable() else {
            // No drawable came in time: this frame is skipped, and the next one draws.
            return Ok(());
        };
        let (vertices, indices, draws) = gather(primitives, pixels_per_point, physical);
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
        if !draws.is_empty() {
            let vertex_buffer = self.buffer(&vertices)?;
            let index_buffer = self.buffer(&indices)?;
            let screen = [
                physical[0] as f32 / pixels_per_point,
                physical[1] as f32 / pixels_per_point,
            ];
            encoder.setRenderPipelineState(&self.gpu.pipeline);
            let screen_pointer =
                NonNull::new(screen.as_ptr().cast_mut().cast::<c_void>()).ok_or(NoMetal)?;
            // SAFETY: the buffers and bytes outlive the encoding, and the indices bound below are the ones the
            // shaders read: the vertices at 0, the screen size at 1, the texture and sampler at 0.
            unsafe {
                encoder.setVertexBuffer_offset_atIndex(Some(&vertex_buffer), 0, 0);
                encoder.setVertexBytes_length_atIndex(screen_pointer, size_of_val(&screen), 1);
                for draw in &draws {
                    let Some(texture) = self.textures.get(&draw.texture) else {
                        continue;
                    };
                    encoder.setScissorRect(draw.scissor);
                    encoder.setVertexBufferOffset_atIndex(draw.vertex_offset, 0);
                    encoder.setFragmentTexture_atIndex(Some(&texture.texture), 0);
                    encoder.setFragmentSamplerState_atIndex(Some(&texture.sampler), 0);
                    encoder
                        .drawIndexedPrimitives_indexCount_indexType_indexBuffer_indexBufferOffset(
                            MTLPrimitiveType::Triangle,
                            draw.index_count,
                            MTLIndexType::UInt32,
                            &index_buffer,
                            draw.index_offset,
                        );
                }
            }
        }
        encoder.endEncoding();
        self.in_flight.fetch_add(1, Ordering::AcqRel);
        let (in_flight, skipped, waker) = (
            Arc::clone(&self.in_flight),
            Arc::clone(&self.skipped),
            self.waker.clone(),
        );
        let shown = RcBlock::new(move |_| {
            in_flight.fetch_sub(1, Ordering::AcqRel);
            if skipped.swap(false, Ordering::AcqRel) {
                waker.request_redraw();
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

    /// A buffer holding a copy of `data`.
    fn buffer<T>(&self, data: &[T]) -> Result<Retained<ProtocolObject<dyn MTLBuffer>>, NoMetal> {
        let pointer = NonNull::new(data.as_ptr().cast_mut().cast::<c_void>()).ok_or(NoMetal)?;
        // SAFETY: `pointer` points to `size_of_val(data)` readable bytes, copied before the call returns.
        unsafe {
            self.gpu.device.newBufferWithBytes_length_options(
                pointer,
                size_of_val(data),
                MTLResourceOptions::StorageModeShared,
            )
        }
        .ok_or(NoMetal)
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        self.layer.removeFromSuperlayer();
    }
}

/// The meshes of `primitives` in one vertex and one index list, and how to draw each: its texture, its clip rectangle
/// in pixels within `physical`, and where it is in the lists. Meshes clipped away entirely are left out.
fn gather(
    primitives: &[egui::ClippedPrimitive],
    pixels_per_point: f32,
    physical: [u32; 2],
) -> (Vec<Vertex>, Vec<u32>, Vec<Draw>) {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut draws = Vec::new();
    for primitive in primitives {
        // The editor paints no callbacks of its own.
        let Primitive::Mesh(mesh) = &primitive.primitive else {
            continue;
        };
        let clip = primitive.clip_rect;
        let left = (clip.min.x * pixels_per_point)
            .floor()
            .clamp(0.0, physical[0] as f32) as usize;
        let top = (clip.min.y * pixels_per_point)
            .floor()
            .clamp(0.0, physical[1] as f32) as usize;
        let right = (clip.max.x * pixels_per_point)
            .ceil()
            .clamp(0.0, physical[0] as f32) as usize;
        let bottom = (clip.max.y * pixels_per_point)
            .ceil()
            .clamp(0.0, physical[1] as f32) as usize;
        if right <= left || bottom <= top || mesh.indices.is_empty() {
            continue;
        }
        draws.push(Draw {
            texture: mesh.texture_id,
            scissor: MTLScissorRect {
                x: left,
                y: top,
                width: right - left,
                height: bottom - top,
            },
            vertex_offset: vertices.len() * size_of::<Vertex>(),
            index_offset: indices.len() * size_of::<u32>(),
            index_count: mesh.indices.len(),
        });
        vertices.extend_from_slice(&mesh.vertices);
        indices.extend_from_slice(&mesh.indices);
    }
    (vertices, indices, draws)
}
