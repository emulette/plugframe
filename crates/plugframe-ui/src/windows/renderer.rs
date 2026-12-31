//! Draws egui's output with Direct3D 11 into a swap chain of the editor's window.
//!
//! A frame is presented as soon as it is drawn, without waiting for the display, so that drawing never holds up the
//! host's window thread; the system's compositor shows each frame whole. The swap chain does not stretch its last frame
//! to a new size: the window draws a frame at once at each new size.
//!
//! Colours are as egui_glow draws them: textures and the back buffer hold gamma-encoded sRGB, the vertex colour and the
//! texture are multiplied in gamma space, and premultiplied alpha is blended there too, then dithered to 8 bits. The
//! system shows the back buffer's values as sRGB.
//!
//! The device, its context, the shaders and the states are made once on the window thread and shared by every editor
//! of the process; each editor keeps its own swap chain and textures, since egui numbers them per editor. A device the
//! system took away, as a driver update or a change of graphics card does, is made again: an editor whose frame failed
//! on it makes its swap chain and its textures again on the new one, from the copies of the textures it keeps, and the
//! next editor to open takes the new one too.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::slice;

use baseview::{HandlerError, WindowContext, WindowSize};
use egui::epaint::{ImageDelta, Vertex};

use crate::meshes::gather;
use crate::textures::{self, Copies};
use egui::{Context, FullOutput, TextureFilter, TextureId, TextureOptions, TextureWrapMode};
use windows::Win32::Foundation::{E_INVALIDARG, E_POINTER, HMODULE, HWND, RECT};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1,
    D3D_FEATURE_LEVEL_11_0, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST, ID3DBlob,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_INDEX_BUFFER, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BIND_VERTEX_BUFFER, D3D11_BLEND_DESC, D3D11_BLEND_INV_DEST_ALPHA,
    D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD, D3D11_BOX, D3D11_BUFFER_DESC,
    D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_COMPARISON_NEVER, D3D11_CREATE_DEVICE_FLAG,
    D3D11_CULL_NONE, D3D11_FILL_SOLID, D3D11_FILTER, D3D11_FILTER_MIN_LINEAR_MAG_MIP_POINT,
    D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_FILTER_MIN_MAG_MIP_POINT,
    D3D11_FILTER_MIN_POINT_MAG_MIP_LINEAR, D3D11_FLOAT32_MAX, D3D11_INPUT_ELEMENT_DESC,
    D3D11_INPUT_PER_VERTEX_DATA, D3D11_RASTERIZER_DESC, D3D11_RENDER_TARGET_BLEND_DESC,
    D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION, D3D11_SAMPLER_DESC, D3D11_SDK_VERSION,
    D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_TEXTURE_ADDRESS_MIRROR,
    D3D11_TEXTURE_ADDRESS_WRAP, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_IMMUTABLE,
    D3D11_VIEWPORT, D3D11CreateDevice, ID3D11BlendState, ID3D11Buffer, ID3D11Device,
    ID3D11DeviceContext, ID3D11InputLayout, ID3D11PixelShader, ID3D11RasterizerState,
    ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D,
    ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM,
    DXGI_FORMAT_R32_UINT, DXGI_FORMAT_R32G32_FLOAT, DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_MWA_NO_ALT_ENTER, DXGI_PRESENT, DXGI_SCALING_NONE, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT,
    IDXGIDevice, IDXGIFactory2, IDXGISwapChain1,
};
use windows::core::{Error, Interface, PCSTR, s};

use super::errors::NoDirect3D;
use super::view;

const SHADERS: &str = r"
cbuffer Screen : register(b0) {
    float2 screen;
};

struct Vertex {
    float2 pos : POSITION;
    float2 uv : TEXCOORD;
    float4 color : COLOR;
};

struct Fragment {
    float4 position : SV_POSITION;
    float2 uv : TEXCOORD;
    float4 color : COLOR;
};

Fragment vertex_main(Vertex v) {
    Fragment output;
    output.position = float4(2.0 * v.pos.x / screen.x - 1.0, 1.0 - 2.0 * v.pos.y / screen.y, 0.0, 1.0);
    output.uv = v.uv;
    output.color = v.color;
    return output;
}

Texture2D image : register(t0);
SamplerState image_sampler : register(s0);

// Interleaved gradient noise (Jimenez 2014), as egui_glow dithers with.
float noise(float2 n) {
    float f = 0.06711056 * n.x + 0.00583715 * n.y;
    return frac(52.9829189 * frac(f));
}

float4 fragment_main(Fragment input) : SV_TARGET {
    float4 color = input.color * image.Sample(image_sampler, input.uv);
    color.rgb += (noise(input.position.xy) - 0.5) * 0.95 / 255.0;
    return color;
}
";
const VERTEX_FUNCTION: PCSTR = s!("vertex_main");
const FRAGMENT_FUNCTION: PCSTR = s!("fragment_main");
const VERTEX_TARGET: PCSTR = s!("vs_4_0");
const FRAGMENT_TARGET: PCSTR = s!("ps_4_0");
const BACK_BUFFER_FORMAT: DXGI_FORMAT = DXGI_FORMAT_B8G8R8A8_UNORM;
const TEXTURE_FORMAT: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;
const BYTES_PER_TEXEL: u32 = textures::BYTES_PER_TEXEL as u32;
/// Two buffers, the fewest a flip swap chain takes: one shown while the other is drawn.
const BUFFERS: u32 = 2;
/// The widest and tallest texture a device of feature level 10_0 or 10_1 takes, Direct3D 10's
/// `D3D10_REQ_TEXTURE2D_U_OR_V_DIMENSION`.
const LEVEL_10_TEXTURE_SIDE: u32 = 8192;

thread_local! {
    /// The Direct3D objects the open editors draw with, made by the first that opens and released with the last that
    /// closes. Hosts unload the plug-in before their window thread ends, which would then never release them: a device
    /// left behind keeps the graphics driver's threads, and REAPER's process with them, from ending.
    static GPU: RefCell<Weak<Gpu>> = const { RefCell::new(Weak::new()) };
}

/// What every editor draws with.
struct Gpu {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    factory: IDXGIFactory2,
    vertex_shader: ID3D11VertexShader,
    fragment_shader: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    blend: ID3D11BlendState,
    rasterizer: ID3D11RasterizerState,
    /// The window's size in points, as the vertex shader takes it.
    screen: ID3D11Buffer,
    samplers: RefCell<HashMap<TextureOptions, ID3D11SamplerState>>,
}

impl Gpu {
    /// The open editors', made now if none is open.
    fn shared() -> Result<Rc<Self>, NoDirect3D> {
        GPU.with_borrow_mut(|gpu| {
            if let Some(gpu) = gpu.upgrade().filter(|gpu| !gpu.removed()) {
                return Ok(gpu);
            }
            let made = Rc::new(Self::new()?);
            *gpu = Rc::downgrade(&made);
            Ok(made)
        })
    }

    fn new() -> Result<Self, NoDirect3D> {
        let mut device = None;
        let mut context = None;
        // SAFETY: the outputs are valid places for the device and its context.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                Some(&[
                    D3D_FEATURE_LEVEL_11_0,
                    D3D_FEATURE_LEVEL_10_1,
                    D3D_FEATURE_LEVEL_10_0,
                ]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        let device: ID3D11Device = made(device)?;
        let context = made(context)?;
        // SAFETY: the device is alive, and each description and its data outlive the call that reads them.
        unsafe {
            let factory = device
                .cast::<IDXGIDevice>()?
                .GetAdapter()?
                .GetParent::<IDXGIFactory2>()?;
            let vertex_code = compile(VERTEX_FUNCTION, VERTEX_TARGET)?;
            let fragment_code = compile(FRAGMENT_FUNCTION, FRAGMENT_TARGET)?;
            let mut vertex_shader = None;
            device.CreateVertexShader(bytes(&vertex_code), None, Some(&mut vertex_shader))?;
            let mut fragment_shader = None;
            device.CreatePixelShader(bytes(&fragment_code), None, Some(&mut fragment_shader))?;
            // egui's vertex: its position and texture coordinates in two floats each, then its colour in four bytes.
            let elements = [
                element(s!("POSITION"), DXGI_FORMAT_R32G32_FLOAT, 0),
                element(s!("TEXCOORD"), DXGI_FORMAT_R32G32_FLOAT, 8),
                element(s!("COLOR"), DXGI_FORMAT_R8G8B8A8_UNORM, 16),
            ];
            let mut layout = None;
            device.CreateInputLayout(&elements, bytes(&vertex_code), Some(&mut layout))?;
            // Premultiplied alpha; the alpha factors keep the back buffer's alpha meaningful, as egui_glow's do.
            let target = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_INV_DEST_ALPHA,
                DestBlendAlpha: D3D11_BLEND_ONE,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            let mut blend = None;
            device.CreateBlendState(
                &D3D11_BLEND_DESC {
                    RenderTarget: [target; 8],
                    ..D3D11_BLEND_DESC::default()
                },
                Some(&mut blend),
            )?;
            let mut rasterizer = None;
            device.CreateRasterizerState(
                &D3D11_RASTERIZER_DESC {
                    FillMode: D3D11_FILL_SOLID,
                    CullMode: D3D11_CULL_NONE,
                    ScissorEnable: true.into(),
                    DepthClipEnable: true.into(),
                    ..D3D11_RASTERIZER_DESC::default()
                },
                Some(&mut rasterizer),
            )?;
            let mut screen = None;
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    // A constant buffer is a whole number of 16 bytes.
                    ByteWidth: 16,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..D3D11_BUFFER_DESC::default()
                },
                None,
                Some(&mut screen),
            )?;
            Ok(Self {
                device,
                context,
                factory,
                vertex_shader: made(vertex_shader)?,
                fragment_shader: made(fragment_shader)?,
                layout: made(layout)?,
                blend: made(blend)?,
                rasterizer: made(rasterizer)?,
                screen: made(screen)?,
                samplers: RefCell::new(HashMap::new()),
            })
        }
    }

    /// The widest and tallest texture the device takes, in texels.
    fn max_texture_side(&self) -> usize {
        // SAFETY: the device is alive.
        let level = unsafe { self.device.GetFeatureLevel() };
        let side = if level.0 >= D3D_FEATURE_LEVEL_11_0.0 {
            D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION
        } else {
            LEVEL_10_TEXTURE_SIDE
        };
        side as usize
    }

    /// Whether the system took the device away, so that nothing draws with it any more.
    fn removed(&self) -> bool {
        // SAFETY: the device is alive.
        unsafe { self.device.GetDeviceRemovedReason() }.is_err()
    }

    /// The sampler for textures with `options`, made the first time.
    fn sampler(&self, options: TextureOptions) -> Result<ID3D11SamplerState, NoDirect3D> {
        if let Some(sampler) = self.samplers.borrow().get(&options) {
            return Ok(sampler.clone());
        }
        let wrap = match options.wrap_mode {
            TextureWrapMode::ClampToEdge => D3D11_TEXTURE_ADDRESS_CLAMP,
            TextureWrapMode::Repeat => D3D11_TEXTURE_ADDRESS_WRAP,
            TextureWrapMode::MirroredRepeat => D3D11_TEXTURE_ADDRESS_MIRROR,
        };
        let description = D3D11_SAMPLER_DESC {
            Filter: filter(options.minification, options.magnification),
            AddressU: wrap,
            AddressV: wrap,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            ComparisonFunc: D3D11_COMPARISON_NEVER,
            MaxLOD: D3D11_FLOAT32_MAX,
            ..D3D11_SAMPLER_DESC::default()
        };
        let mut sampler = None;
        // SAFETY: the description outlives the call.
        unsafe {
            self.device
                .CreateSamplerState(&description, Some(&mut sampler))?;
        }
        let sampler = made(sampler)?;
        self.samplers.borrow_mut().insert(options, sampler.clone());
        Ok(sampler)
    }

    /// A texture of `width` × `height` texels `texels`, 4 bytes each, rows packed, sampled as `options` say.
    fn texture(
        &self,
        width: usize,
        height: usize,
        texels: &[u8],
        options: TextureOptions,
    ) -> Result<Texture, NoDirect3D> {
        let (width, height) = (width as u32, height as u32);
        let row_bytes = width * BYTES_PER_TEXEL;
        let description = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: TEXTURE_FORMAT,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..D3D11_TEXTURE2D_DESC::default()
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: texels.as_ptr().cast(),
            SysMemPitch: row_bytes,
            SysMemSlicePitch: 0,
        };
        let mut texture = None;
        // SAFETY: `texels` holds `width` × `height` texels of 4 bytes, rows packed, and the descriptions
        // outlive the call.
        unsafe {
            self.device
                .CreateTexture2D(&description, Some(&data), Some(&mut texture))?;
        }
        let texture = made(texture)?;
        let mut view = None;
        // SAFETY: the texture is alive, made to be read by shaders.
        unsafe {
            self.device
                .CreateShaderResourceView(&texture, None, Some(&mut view))?;
        }
        Ok(Texture {
            texture,
            view: made(view)?,
            sampler: self.sampler(options)?,
            size: [width, height],
        })
    }
}

/// What a call that succeeded gave back; a failure if it gave nothing, which a successful call does not do.
fn made<T>(output: Option<T>) -> Result<T, NoDirect3D> {
    output.ok_or_else(|| NoDirect3D(Error::from(E_POINTER)))
}

/// The shader function `entry` of `SHADERS`, compiled for `target`.
fn compile(entry: PCSTR, target: PCSTR) -> Result<ID3DBlob, NoDirect3D> {
    let mut code = None;
    // SAFETY: the source and the names outlive the call, and `code` is a valid place for the compiled code.
    unsafe {
        D3DCompile(
            SHADERS.as_ptr().cast(),
            SHADERS.len(),
            None,
            None,
            None,
            entry,
            target,
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            None,
        )?;
    }
    made(code)
}

/// The bytes `blob` holds.
fn bytes(blob: &ID3DBlob) -> &[u8] {
    // SAFETY: a blob holds its size in bytes at its pointer for as long as it lives.
    unsafe { slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize()) }
}

fn element(semantic: PCSTR, format: DXGI_FORMAT, offset: u32) -> D3D11_INPUT_ELEMENT_DESC {
    D3D11_INPUT_ELEMENT_DESC {
        SemanticName: semantic,
        SemanticIndex: 0,
        Format: format,
        InputSlot: 0,
        AlignedByteOffset: offset,
        InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
        InstanceDataStepRate: 0,
    }
}

/// Whether Direct3D's refusal of a texture is for good, as of a size or a description the device does not take, which
/// asking again cannot change; not one for now, as for memory short, nor any by a device `removed`, which refuses
/// everything, and whose textures are made again on the next.
fn lasting(refused: &Error, removed: bool) -> bool {
    !removed && refused.code() == E_INVALIDARG
}

fn filter(minification: TextureFilter, magnification: TextureFilter) -> D3D11_FILTER {
    match (minification, magnification) {
        (TextureFilter::Nearest, TextureFilter::Nearest) => D3D11_FILTER_MIN_MAG_MIP_POINT,
        (TextureFilter::Nearest, TextureFilter::Linear) => D3D11_FILTER_MIN_POINT_MAG_MIP_LINEAR,
        (TextureFilter::Linear, TextureFilter::Nearest) => D3D11_FILTER_MIN_LINEAR_MAG_MIP_POINT,
        (TextureFilter::Linear, TextureFilter::Linear) => D3D11_FILTER_MIN_MAG_MIP_LINEAR,
    }
}

struct Texture {
    texture: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
    sampler: ID3D11SamplerState,
    /// Its width and height in texels.
    size: [u32; 2],
}

pub(crate) struct Renderer {
    gpu: Rc<Gpu>,
    /// The editor's window.
    hwnd: HWND,
    /// None only while it is made again on a new device.
    swap_chain: Option<IDXGISwapChain1>,
    /// The back buffer's size in pixels, and the view drawn into it, made again after the buffers are resized.
    size: [u32; 2],
    target: Option<ID3D11RenderTargetView>,
    textures: HashMap<TextureId, Texture>,
    /// A copy of each texture, to make it again from on a new device, or where making it failed.
    kept: Copies,
}

/// A swap chain of `size` pixels for the window `hwnd`, drawn with `gpu`.
fn swap_chain(gpu: &Gpu, hwnd: HWND, size: [u32; 2]) -> Result<IDXGISwapChain1, NoDirect3D> {
    let description = DXGI_SWAP_CHAIN_DESC1 {
        Width: size[0],
        Height: size[1],
        Format: BACK_BUFFER_FORMAT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: BUFFERS,
        Scaling: DXGI_SCALING_NONE,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
        AlphaMode: DXGI_ALPHA_MODE_IGNORE,
        ..DXGI_SWAP_CHAIN_DESC1::default()
    };
    // SAFETY: `hwnd` is an editor's window, alive while its renderer is, and the description outlives the call.
    unsafe {
        let swap_chain =
            gpu.factory
                .CreateSwapChainForHwnd(&gpu.device, hwnd, &description, None, None)?;
        // Alt-Enter belongs to the host.
        gpu.factory
            .MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER)?;
        Ok(swap_chain)
    }
}

/// The region of a texture of `size` that the `width` × `height` texels at `at` fill; `None` unless they lie within it.
fn region(size: [u32; 2], at: [usize; 2], width: u32, height: u32) -> Option<D3D11_BOX> {
    let left = u32::try_from(at[0]).ok()?;
    let top = u32::try_from(at[1]).ok()?;
    let right = left.checked_add(width).filter(|&right| right <= size[0])?;
    let bottom = top
        .checked_add(height)
        .filter(|&bottom| bottom <= size[1])?;
    Some(D3D11_BOX {
        left,
        top,
        front: 0,
        right,
        bottom,
        back: 1,
    })
}

impl Renderer {
    /// A renderer drawing into a new swap chain of the window of `window`.
    pub(crate) fn new(window: &WindowContext) -> Result<Self, HandlerError> {
        let gpu = Gpu::shared()?;
        let hwnd = view::hwnd(window).ok_or_else(|| NoDirect3D(Error::from(E_POINTER)))?;
        let physical = window.size().physical;
        let size = [physical.width.max(1), physical.height.max(1)];
        let swap_chain = swap_chain(&gpu, hwnd, size)?;
        Ok(Self {
            gpu,
            hwnd,
            swap_chain: Some(swap_chain),
            size,
            target: None,
            textures: HashMap::new(),
            kept: Copies::default(),
        })
    }

    /// The widest and tallest texture the renderer draws, in texels, which egui keeps its textures within.
    pub(crate) fn max_texture_side(&self) -> usize {
        self.gpu.max_texture_side()
    }

    /// Takes the texture changes in `output` of `egui`, and draws and presents its shapes over the whole window,
    /// `size`. Every frame is presented alike: `_shown_with_host`, a frame the host shows the window with, needs
    /// nothing more on Windows.
    pub(crate) fn render(
        &mut self,
        size: WindowSize,
        egui: &Context,
        mut output: FullOutput,
        _shown_with_host: bool,
    ) -> Result<(), HandlerError> {
        // The textures delta must be emptied as it is applied: egui checks that none is left when it drops. Each change
        // reaches the copies, whatever the device does with it.
        let deltas: Vec<(TextureId, ImageDelta)> = output
            .textures_delta
            .set
            .drain()
            .flat_map(|(id, deltas)| deltas.into_iter().map(move |delta| (id, delta)))
            .collect();
        for (id, delta) in &deltas {
            self.kept.note(*id, delta);
        }
        let pixels_per_point = egui.pixels_per_point();
        let primitives = egui.tessellate(output.shapes, pixels_per_point);
        let background = egui.global_style().visuals.panel_fill;
        // A device made again lacks the swap chain until one is made on it, and any texture not yet made again on it,
        // as where making them failed: each frame makes what is missing first.
        let drawn = (if self.swap_chain.is_none() {
            self.make_again()
        } else {
            Ok(())
        })
        .and_then(|()| {
            deltas
                .iter()
                .try_for_each(|(id, delta)| self.set_texture(*id, delta))
        })
        .and_then(|()| self.restore_missing())
        .and_then(|()| self.present(size, &primitives, pixels_per_point, background));
        if drawn.is_err() {
            // The deltas after the one that failed did not reach the device: each texture the frame changed is made
            // again from its copy, which has them all.
            for (id, _) in &deltas {
                self.textures.remove(id);
            }
        }
        for id in output.textures_delta.free.drain() {
            self.textures.remove(&id);
            self.kept.remove(id);
        }
        if drawn.is_err() && self.gpu.removed() {
            // The frame is lost with the device; the next is drawn on the new one.
            self.make_again()?;
        }
        Ok(drawn?)
    }

    /// Draws with a new device, the one the system took away let go: the swap chain made again on it, and the textures
    /// left for `restore_missing` to make again from their copies.
    fn make_again(&mut self) -> Result<(), NoDirect3D> {
        // The window takes a new swap chain once nothing holds the last one: the renderer's references go first, then
        // the context's, and the context destroys them as it is flushed.
        self.target = None;
        self.textures.clear();
        self.swap_chain = None;
        // SAFETY: the context is alive; this unbinds what it holds of the old buffers.
        unsafe {
            self.gpu.context.ClearState();
            self.gpu.context.Flush();
        }
        self.gpu = Gpu::shared()?;
        self.swap_chain = Some(swap_chain(&self.gpu, self.hwnd, self.size)?);
        Ok(())
    }

    /// Makes each texture kept but not on the device from its copy. One a device still there refuses for good, as an
    /// image larger than it takes, is let go, and the editor draws without it rather than failing every frame for it;
    /// one it refuses for now, as while memory is short, fails the frame and is made in the next.
    fn restore_missing(&mut self) -> Result<(), NoDirect3D> {
        let gpu = &self.gpu;
        self.kept.restore(
            &mut self.textures,
            |kept| gpu.texture(kept.width, kept.height, &kept.texels, kept.options),
            |refused| lasting(&refused.0, gpu.removed()),
            true,
        )
    }

    /// The swap chain, which only a device made again lacks, for a moment.
    fn chain(&self) -> Result<&IDXGISwapChain1, NoDirect3D> {
        self.swap_chain
            .as_ref()
            .ok_or_else(|| NoDirect3D(Error::from(E_POINTER)))
    }

    fn set_texture(&mut self, id: TextureId, delta: &ImageDelta) -> Result<(), NoDirect3D> {
        let [width, height] = delta.image.resolution();
        let egui::ImageData::Color(image) = &delta.image;
        let pixels = image.as_raw();
        let (width, height) = (width as u32, height as u32);
        let row_bytes = width * BYTES_PER_TEXEL;
        let gpu = &self.gpu;
        // The context copies what it writes into a texture the GPU may still be reading, and the GPU reads it once the
        // frames before are drawn.
        match delta.pos {
            Some(at) => {
                let Some(texture) = self.textures.get(&id) else {
                    // Its copy, if it has one, has the patch already, and `restore_missing` makes it from that.
                    return Ok(());
                };
                let Some(region) = region(texture.size, at, width, height) else {
                    // egui's release builds pass on a patch that reaches past the texture. Its copy took the part
                    // within, and `restore_missing` makes it from that.
                    self.textures.remove(&id);
                    return Ok(());
                };
                // SAFETY: `pixels` holds `width` × `height` texels of 4 bytes, rows packed, and the region lies within
                // the texture.
                unsafe {
                    gpu.context.UpdateSubresource(
                        &texture.texture,
                        0,
                        Some(&region),
                        pixels.as_ptr().cast(),
                        row_bytes,
                        0,
                    );
                }
            }
            None => {
                // A texture set again at its size, as a video's each frame, takes the image in place, rather than one
                // made anew each time.
                if let Some(texture) = self.textures.get_mut(&id)
                    && texture.size == [width, height]
                {
                    texture.sampler = gpu.sampler(delta.options)?;
                    // SAFETY: `pixels` holds `width` × `height` texels of 4 bytes, rows packed: the whole texture.
                    unsafe {
                        gpu.context.UpdateSubresource(
                            &texture.texture,
                            0,
                            None,
                            pixels.as_ptr().cast(),
                            row_bytes,
                            0,
                        );
                    }
                    return Ok(());
                }
                let texture =
                    gpu.texture(width as usize, height as usize, pixels, delta.options)?;
                self.textures.insert(id, texture);
            }
        }
        Ok(())
    }

    /// Draws `primitives` into the next back buffer and presents it.
    fn present(
        &mut self,
        size: WindowSize,
        primitives: &[egui::ClippedPrimitive],
        pixels_per_point: f32,
        background: egui::Color32,
    ) -> Result<(), NoDirect3D> {
        let physical = [size.physical.width, size.physical.height];
        if physical[0] == 0 || physical[1] == 0 {
            return Ok(());
        }
        let target = self.target(physical)?;
        let gpu = Rc::clone(&self.gpu);
        let context = &gpu.context;
        let (vertices, indices, draws) = gather(primitives, pixels_per_point, physical);
        let [red, green, blue, alpha] = background.to_normalized_gamma_f32();
        // SAFETY: every object bound is alive until the frame is presented, and each description and its data
        // outlive the call that reads them.
        unsafe {
            context.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            context.ClearRenderTargetView(&target, &[red, green, blue, alpha]);
            if !draws.is_empty() {
                let vertex_buffer = self.buffer(&vertices, D3D11_BIND_VERTEX_BUFFER.0 as u32)?;
                let index_buffer = self.buffer(&indices, D3D11_BIND_INDEX_BUFFER.0 as u32)?;
                let screen = [
                    physical[0] as f32 / pixels_per_point,
                    physical[1] as f32 / pixels_per_point,
                    0.0,
                    0.0,
                ];
                context.UpdateSubresource(&gpu.screen, 0, None, screen.as_ptr().cast(), 0, 0);
                context.IASetInputLayout(&gpu.layout);
                context.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                let stride = size_of::<Vertex>() as u32;
                let offset = 0;
                context.IASetVertexBuffers(
                    0,
                    1,
                    Some(&Some(vertex_buffer)),
                    Some(&stride),
                    Some(&offset),
                );
                context.IASetIndexBuffer(&index_buffer, DXGI_FORMAT_R32_UINT, 0);
                context.VSSetShader(&gpu.vertex_shader, None);
                context.VSSetConstantBuffers(0, Some(&[Some(gpu.screen.clone())]));
                context.PSSetShader(&gpu.fragment_shader, None);
                context.OMSetBlendState(&gpu.blend, None, u32::MAX);
                context.RSSetState(&gpu.rasterizer);
                context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                    TopLeftX: 0.0,
                    TopLeftY: 0.0,
                    Width: physical[0] as f32,
                    Height: physical[1] as f32,
                    MinDepth: 0.0,
                    MaxDepth: 1.0,
                }]));
                for draw in &draws {
                    let Some(texture) = self.textures.get(&draw.texture) else {
                        continue;
                    };
                    let [left, top, right, bottom] = draw.clip.map(|edge| edge as i32);
                    context.RSSetScissorRects(Some(&[RECT {
                        left,
                        top,
                        right,
                        bottom,
                    }]));
                    context.PSSetShaderResources(0, Some(&[Some(texture.view.clone())]));
                    context.PSSetSamplers(0, Some(&[Some(texture.sampler.clone())]));
                    context.DrawIndexed(
                        draw.index_count as u32,
                        draw.first_index as u32,
                        draw.first_vertex as i32,
                    );
                }
            }
            self.chain()?.Present(0, DXGI_PRESENT(0)).ok()?;
        }
        Ok(())
    }

    /// The view of the back buffer to draw into, the buffers resized to `physical` pixels first if they are not.
    fn target(&mut self, physical: [u32; 2]) -> Result<ID3D11RenderTargetView, NoDirect3D> {
        if self.size != physical {
            // The buffers are resized only once nothing refers to them.
            self.target = None;
            // SAFETY: no view of the buffers is left, as resizing asks.
            unsafe {
                self.gpu.context.OMSetRenderTargets(None, None);
                self.chain()?.ResizeBuffers(
                    0,
                    physical[0],
                    physical[1],
                    DXGI_FORMAT_UNKNOWN,
                    DXGI_SWAP_CHAIN_FLAG(0),
                )?;
            }
            self.size = physical;
        }
        if let Some(target) = &self.target {
            return Ok(target.clone());
        }
        let mut target = None;
        // SAFETY: buffer 0 is the one drawn into next, and the view refers to it until the buffers are resized.
        unsafe {
            let buffer: ID3D11Texture2D = self.chain()?.GetBuffer(0)?;
            self.gpu
                .device
                .CreateRenderTargetView(&buffer, None, Some(&mut target))?;
        }
        let target = made(target)?;
        self.target = Some(target.clone());
        Ok(target)
    }

    /// A buffer bound as `bind`, holding a copy of `data`.
    fn buffer<T>(&self, data: &[T], bind: u32) -> Result<ID3D11Buffer, NoDirect3D> {
        let description = D3D11_BUFFER_DESC {
            ByteWidth: size_of_val(data) as u32,
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: bind,
            ..D3D11_BUFFER_DESC::default()
        };
        let contents = D3D11_SUBRESOURCE_DATA {
            pSysMem: data.as_ptr().cast(),
            SysMemPitch: 0,
            SysMemSlicePitch: 0,
        };
        let mut buffer = None;
        // SAFETY: `data` holds `size_of_val(data)` readable bytes, copied before the call returns.
        unsafe {
            self.gpu
                .device
                .CreateBuffer(&description, Some(&contents), Some(&mut buffer))?;
        }
        made(buffer)
    }
}

#[cfg(test)]
mod tests {
    use egui::{Color32, ColorImage};
    use windows::Win32::Foundation::E_OUTOFMEMORY;
    use windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED;

    use super::*;

    #[test]
    fn a_texture_is_retried_unless_a_working_device_refused_its_description() {
        let id = TextureId::Managed(0);
        let image = ColorImage::filled([1, 1], Color32::WHITE);
        let delta = ImageDelta::full(image, TextureOptions::default());
        for (code, removed, retry) in [
            (E_OUTOFMEMORY, false, true),
            (DXGI_ERROR_DEVICE_REMOVED, false, true),
            (DXGI_ERROR_DEVICE_REMOVED, true, true),
            (E_INVALIDARG, false, false),
            (E_INVALIDARG, true, true),
        ] {
            let mut copies = Copies::default();
            copies.note(id, &delta);
            let mut textures = HashMap::new();
            let result = copies.restore(
                &mut textures,
                |_| Err(Error::from(code)),
                |error| lasting(error, removed),
                true,
            );
            assert_eq!(
                result.err().map(|error| error.code()),
                retry.then_some(code),
                "{code:?}, removed={removed}"
            );
            copies
                .restore(&mut textures, |_| Ok::<_, Error>(()), |_| false, true)
                .expect("the next frame can make the texture");
            assert_eq!(
                textures.contains_key(&id),
                retry,
                "{code:?}, removed={removed}"
            );
        }
    }

    #[test]
    fn a_patch_has_a_region_only_within_its_texture() {
        for (at, width, height, within) in [
            ([0, 0], 4, 2, true),
            ([3, 1], 1, 1, true),
            ([3, 0], 2, 1, false),
            ([0, 1], 1, 2, false),
            ([u32::MAX as usize, 0], 1, 1, false),
            ([usize::MAX, 0], 1, 1, false),
        ] {
            let region = region([4, 2], at, width, height);
            assert_eq!(region.is_some(), within, "{width} × {height} at {at:?}");
        }
    }
}
