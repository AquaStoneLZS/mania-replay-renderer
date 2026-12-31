//! The shared wgpu pipeline for WebView preview and native export.
//!
//! Renders a [`Sprite`] list into a dedicated `<canvas>` via WebGPU, with
//! wgpu's WebGL2 backend (feature `webgl`) as the automatic fallback —
//! including an explicit WebGL2 retry on a fresh canvas. Design points:
//!
//! - **Premultiplied src-over**: skin textures are premultiplied RGBA8
//!   (tiny-skia's native layout), so blending is `(ONE,
//!   ONE_MINUS_SRC_ALPHA)` — the exact composite the CPU renderer does.
//! - **Instanced quads, one draw per sprite** (a few
//!   hundred draw calls are well under 1 ms on any GPU). The batch-ready
//!   shape is kept: all instances live in ONE vertex buffer and sprites
//!   sharing a texture could become one instanced draw later — the per-
//!   sprite `set_bind_group + draw(i..i+1)` is all that needs collapsing.
//! - Destination rects are canvas px mapped to NDC in the vertex
//!   shader; vflip is already folded into the sprite's uv by the draw
//!   list, so the pipeline has no state beyond texture + tint.
//! - **Trilinear sampling with clamp-to-edge** and 4x anisotropy where supported.
//!   The CPU builds mip levels from the same premultiplied bytes on all backends.
//! - Every fallible step returns `Result<_, String>` — the JS host maps a
//!   failure to an automatic CPU fallback + status hint, never a blank
//!   canvas.

use std::{borrow::Cow, collections::HashMap, sync::{Arc, Weak}};

mod badge;
#[cfg(any(target_arch = "wasm32", test))]
mod usage;

use crate::gpu::{
    pad_rgba_rows, padded_bytes_per_row, COPY_BYTES_PER_ROW_ALIGNMENT,
    quad::{pack, pack_blur, BlurLayer, Quad, BLUR_FLOATS, BLUR_SHADER, QUAD_FLOATS, QUAD_SHADER},
    GpuSkin, Sprite, SpriteBlend, SLOT_STATIC, SLOT_WHITE,
};

/// Destination, UV, tint, sampling, viewport, mask and three extra corners.
const INSTANCE_FLOATS: usize = 24;
const INSTANCE_BYTES: usize = INSTANCE_FLOATS * 4;
const QUAD_BYTES: usize = QUAD_FLOATS * 4;
// A common ceiling keeps the mip base consistent on desktop and WebView.
// An adapter with a lower limit still gets the usual oversize fallback.
const PORTABLE_TEXTURE_LIMIT: u32 = 16_384;

/// Different GPU backends can contract a multiply-add on opposite sides
/// of a subpixel boundary. Snap rotated corners once, before submission.
fn rotated_corners(dst: [f32; 4], angle: f32, scale: f32) -> [[f32; 2]; 4] {
    let [x, y, w, h] = dst.map(f64::from);
    let (sin, cos) = f64::from(angle).sin_cos();
    let grid = 256.0 * f64::from(scale);
    let snap = |v: f64| ((v * grid).round_ties_even() / grid) as f32;
    [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]].map(|[u, v]| {
        let (dx, dy) = (u * w, v * h);
        [snap(x + w * 0.5 + cos * dx - sin * dy), snap(y + h * 0.5 + sin * dx + cos * dy)]
    })
}

/// Everything `GpuRenderer::new` needs, produced by the async
/// [`request`] (adapter/device acquisition must be awaited; texture
/// uploads afterwards are sync `queue.write_buffer`s).
#[cfg(target_arch = "wasm32")]
pub struct GpuDevice {
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface: wgpu::Surface<'static>,
    format: wgpu::TextureFormat,
    alpha_mode: wgpu::CompositeAlphaMode,
    /// Initial canvas size. A different aspect reconfigures the same surface.
    canvas_size: (u32, u32),
    /// Real max texture dimension — oversize skin art (投皮 128×40000
    /// bodies) is nearest-downsampled to fit instead of failing the device.
    max_texture_size: u32,
    anisotropy: u16,
    /// Human-readable backend ("WebGPU" / "WebGL2") for the HUD/status.
    backend: String,
}

/// A WebGL2 retry must exclude WebGPU even if navigator.gpu is available.
#[cfg(target_arch = "wasm32")]
pub async fn request(canvas: web_sys::HtmlCanvasElement, webgl_only: bool) -> Result<GpuDevice, String> {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    let instance = if webgl_only {
        desc.backends = wgpu::Backends::GL;
        wgpu::Instance::new(desc)
    } else {
        wgpu::util::new_instance_with_webgpu_detection(desc).await
    };
    let surface = instance
        .create_surface(wgpu::SurfaceTarget::Canvas(canvas.clone()))
        .map_err(|e| format!("create_surface: {e}"))?;
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: Some(&surface),
            apply_limit_buckets: false,
        })
        .await
        .map_err(|e| format!("request_adapter: {e}"))?;
    let limits = adapter.limits();
    let anisotropy = sampler_anisotropy(&adapter);
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("osr-preview-gpu"),
            required_features: wgpu::Features::empty(),
            required_limits: limits.clone(),
            experimental_features: wgpu::ExperimentalFeatures::default(),
            memory_hints: wgpu::MemoryHints::default(),
            trace: wgpu::Trace::Off,
        })
        .await
        .map_err(|e| format!("request_device: {e}"))?;
    // Surface EVERY wgpu error in the webview console. Uncaptured
    // validation errors are otherwise completely silent (the browser's
    // GPUDevice.onuncapturederror has no listener), so a broken upload
    // would black the canvas with nothing to diagnose from. The closure
    // captures nothing, so it satisfies the handler's Send + Sync bound.
    device.on_uncaptured_error(std::sync::Arc::new(|error| {
        web_sys::console::error_1(&wasm_bindgen::JsValue::from_str(&format!(
            "wgpu uncaptured error: {error}"
        )));
    }));
    let caps = surface.get_capabilities(&adapter);
    let format = *caps
        .formats
        .iter()
        .find(|format| matches!(format, wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm))
        .or_else(|| caps.formats.first())
        .ok_or_else(|| "surface reports no formats".to_string())?;
    // Frames are fully opaque; premultiplied is the honest alpha mode and
    // every web surface offers it or Opaque.
    let alpha_mode = if caps
        .alpha_modes
        .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
    {
        wgpu::CompositeAlphaMode::PreMultiplied
    } else {
        wgpu::CompositeAlphaMode::Opaque
    };
    // Configure BEFORE handing the surface out: a WebGPU surface that is
    // presented without configuration draws nothing (black canvas) and
    // only reports async validation errors.
    surface.configure(
        &device,
        &wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Srgb,
            width: canvas.width().max(1),
            height: canvas.height().max(1),
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        },
    );
    let backend = match adapter.get_info().backend {
        wgpu::Backend::BrowserWebGpu => "WebGPU".to_string(),
        wgpu::Backend::Gl => "WebGL2".to_string(),
        other => format!("{other:?}"),
    };
    Ok(GpuDevice {
        device,
        queue,
        surface,
        format,
        alpha_mode,
        canvas_size: (canvas.width(), canvas.height()),
        max_texture_size: limits.max_texture_dimension_2d,
        anisotropy,
        backend,
    })
}

use super::sprite_shader;

pub(crate) fn sampler_anisotropy(adapter: &wgpu::Adapter) -> u16 {
    if adapter.get_downlevel_capabilities().flags
        .contains(wgpu::DownlevelFlags::ANISOTROPIC_FILTERING)
    {
        4
    } else {
        1
    }
}

pub struct GpuFrame<'a> {
    pub skin: &'a GpuSkin,
    pub sprites: &'a [Sprite],
    /// lazer-mode quads, drawn after the sprites (full tier only).
    pub quads: &'a [Quad],
    /// Blurred layers rendered before the main pass; each binds its result
    /// to its texture slot for `quads` to draw.
    pub blur_layers: &'a [BlurLayer],
    pub static_layer: (&'a [u8], u32, u32, u32),
    pub tier: u32,
}

struct UploadedTexture {
    badge_uv: Option<[f32; 4]>,
    single_channel: bool,
    #[cfg(target_arch = "wasm32")]
    drawn: std::cell::Cell<bool>,
    bind_group: wgpu::BindGroup,
    size: [f32; 2],
    /// The texture this renderer uploaded (None for a blur layer, whose
    /// framebuffers belong to its `LayerTarget`). Multiple independent
    /// slots can reference one upload until the last owner goes away.
    texture: Option<wgpu::Texture>,
}

impl Drop for UploadedTexture {
    fn drop(&mut self) {
        if let Some(texture) = &self.texture {
            texture.destroy();
        }
    }
}

// The weak pixel reference prevents reuse of the Arc address while indexed.
// Neither the pixels nor their GPU allocation are kept alive by this index.
struct SharedUpload {
    source: Weak<tiny_skia::Pixmap>,
    upload: Weak<UploadedTexture>,
}

/// A blur layer's ping-pong framebuffers (the views keep the textures).
struct LayerTarget {
    size: (u32, u32),
    views: [wgpu::TextureView; 2],
    bind_groups: [wgpu::BindGroup; 2],
}

/// Texture uploads and draw commands shared by the surface and offscreen hosts.
pub(crate) struct GpuRenderer {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pipelines: Vec<wgpu::RenderPipeline>,
    /// Full-tier pipelines per blend mode (blending is fixed-function, so
    /// mode groups switch pipelines mid-pass): Normal / Additive /
    /// Multiplicative.
    mode_pipelines: [wgpu::RenderPipeline; 3],
    /// lazer quads (`gpu::quad`): Normal / Additive.
    quad_pipelines: [wgpu::RenderPipeline; 2],
    quad_buf: wgpu::Buffer,
    quad_cap: usize,
    blur_pipeline: wgpu::RenderPipeline,
    blur_buf: wgpu::Buffer,
    blur_cap: usize,
    layer_targets: Vec<LayerTarget>,
    format: wgpu::TextureFormat,
    tex_bind_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    textures: HashMap<u32, Arc<UploadedTexture>>,
    by_pixels: HashMap<(usize, Option<u32>), SharedUpload>,
    #[cfg(target_arch = "wasm32")]
    usage: usage::Totals,
    instance_buf: wgpu::Buffer,
    instance_cap: usize,
    /// Uploaded static-layer identity (slot SLOT_STATIC is re-uploaded when
    /// it changes — key = size + the CPU side's rebuild VERSION, which also
    /// covers BG-brightness changes of the layer).
    static_uploaded: Option<(u32, u32, u32)>,
    uploaded: usize,
    lazer_revision: u64,
    lazer_uploaded: HashMap<String, u32>,
    max_texture_size: u32,
    anisotropy: f32,
    /// Target pixels per virtual pixel (see [`super::render_scale`]).
    render_scale: f32,
}

impl GpuRenderer {
    pub(crate) fn new(
        device: wgpu::Device,
        queue: wgpu::Queue,
        format: wgpu::TextureFormat,
        max_texture_size: u32,
        anisotropy: u16,
        render_scale: f32,
    ) -> Result<Self, String> {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("preview-sprite"),
            source: wgpu::ShaderSource::Wgsl(sprite_shader(render_scale)),
        });
        // No viewport uniform: on WebGPU a uniform-mapped viewport never
        // reaches the shader (every vertex clips — bare quad red, uniform-
        // mapped quad magenta in the tier bisection). Pass the viewport
        // width with the geometry so switching aspect keeps the device.
        let tex_bind_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("tex"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                ],
            });
        // One pipeline per tier, each isolating exactly one link of the
        // GPU pipeline (see gpu/mod.rs SHADER for the per-tier entry
        // points). Tier 4 is the shipping path.
        let pipeline_layout_none =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("preview-layout-none"),
                bind_group_layouts: &[],
                immediate_size: 0,
            });
        let pipeline_layout_view_tex =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("preview-layout-view-tex"),
                bind_group_layouts: &[Some(&tex_bind_layout)],
                immediate_size: 0,
            });
        let instance_attr_layout = [Some(wgpu::VertexBufferLayout {
            array_stride: INSTANCE_BYTES as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &[
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x4,
                    offset: 0,
                    shader_location: 0,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x4,
                    offset: 16,
                    shader_location: 1,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x4,
                    offset: 32,
                    shader_location: 2,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x4,
                    offset: 48,
                    shader_location: 3,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x4,
                    offset: 64,
                    shader_location: 4,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x4,
                    offset: 80,
                    shader_location: 5,
                },
            ],
        })];
        let make_pipeline = |label: &str,
                             vs_entry: &str,
                             fs_entry: &str,
                             layout: &wgpu::PipelineLayout,
                             instanced: bool,
                             blend: wgpu::BlendState|
         -> wgpu::RenderPipeline {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs_entry),
                    compilation_options: Default::default(),
                    buffers: if instanced {
                        &instance_attr_layout
                    } else {
                        &[]
                    },
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs_entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(blend),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let premul = wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING;
        let pipelines: Vec<wgpu::RenderPipeline> = vec![
            make_pipeline("tier0-bare", "vs_bare", "fs_flat", &pipeline_layout_none, false, premul),
            make_pipeline("tier1-inst-hard", "vs_inst_hard", "fs_flat", &pipeline_layout_none, true, premul),
            make_pipeline("tier2-inst-attr", "vs", "fs_flat", &pipeline_layout_none, true, premul),
            make_pipeline("tier3-full", "vs", "fs", &pipeline_layout_view_tex, true, premul),
        ];
        // Light blend modes (lazer/wiki semantics): additive glows sum;
        // the multiplicative stage light multiplies the column but leaves
        // transparent texels untouched (dst × (src + 1 − srcα)).
        let mode_pipelines = [
            make_pipeline("full-normal", "vs", "fs", &pipeline_layout_view_tex, true, premul),
            make_pipeline(
                "full-additive",
                "vs",
                "fs",
                &pipeline_layout_view_tex,
                true,
                wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::One,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::One,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Add,
                    },
                },
            ),
            make_pipeline(
                "full-multiplicative",
                "vs",
                "fs",
                &pipeline_layout_view_tex,
                true,
                wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::Dst,
                        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::Zero,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Add,
                    },
                },
            ),
        ];


        // lazer quads: their own shader and instance layout (14 vec4s), so the
        // sprite pipelines above stay exactly as they were.
        let quad_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lazer-quad"),
            source: wgpu::ShaderSource::Wgsl(QUAD_SHADER.into()),
        });
        let quad_attributes: [wgpu::VertexAttribute; QUAD_FLOATS / 4] = std::array::from_fn(|i| {
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: (i * 16) as u64,
                shader_location: i as u32,
            }
        });
        let quad_layout = [Some(wgpu::VertexBufferLayout {
            array_stride: QUAD_BYTES as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &quad_attributes,
        })];
        let make_quad_pipeline = |label: &str, blend: wgpu::BlendState| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout_view_tex),
                vertex: wgpu::VertexState {
                    module: &quad_shader,
                    entry_point: Some("vs_quad"),
                    compilation_options: Default::default(),
                    buffers: &quad_layout,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &quad_shader,
                    entry_point: Some("fs_quad"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(blend),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let additive = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let quad_pipelines = [
            make_quad_pipeline("quad-normal", premul),
            make_quad_pipeline("quad-additive", wgpu::BlendState { color: additive, alpha: additive }),
        ];
        // Blur passes replace the target (osu-framework BlendingParameters.None).
        let blur_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lazer-blur"),
            source: wgpu::ShaderSource::Wgsl(BLUR_SHADER.into()),
        });
        let blur_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("blur"),
            layout: Some(&pipeline_layout_view_tex),
            vertex: wgpu::VertexState {
                module: &blur_shader,
                entry_point: Some("vs_blur"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: (BLUR_FLOATS * 4) as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &[
                        wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 0, shader_location: 0 },
                        wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 16, shader_location: 1 },
                    ],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &blur_shader,
                entry_point: Some("fs_blur"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("skin"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            // The shader supplies the anisotropic footprint. Applying the
            // driver's filter on top of each tap gives different results
            // across Vulkan, WebGPU and WebGL2, even with an explicit LOD.
            anisotropy_clamp: 1,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });

        let instance_buf = Self::make_instance_buffer(&device, 256);
        let quad_buf = Self::make_quad_buffer(&device, 64);
        let blur_buf = Self::make_blur_buffer(&device, 8);
        let mut renderer = GpuRenderer {
            device,
            queue,
            pipelines,
            mode_pipelines,
            quad_buf,
            quad_pipelines,
            quad_cap: 64,
            blur_pipeline,
            blur_buf,
            blur_cap: 8,
            layer_targets: Vec::new(),
            format,
            tex_bind_layout,
            sampler,
            textures: HashMap::new(),
            by_pixels: HashMap::new(),
            #[cfg(target_arch = "wasm32")]
            usage: usage::Totals::default(),
            instance_buf,
            instance_cap: 256,
            static_uploaded: None,
            uploaded: 0,
            lazer_revision: 0,
            lazer_uploaded: HashMap::new(),
            max_texture_size: max_texture_size.min(PORTABLE_TEXTURE_LIMIT),
            anisotropy: f32::from(anisotropy),
            render_scale,
        };

        // 1×1 opaque white (solid-colour sprites tint this), then every
        // decodable skin texture (decoded premultiplied RGBA8).
        let white = vec![255u8; 4];
        renderer.upload_texture(SLOT_WHITE, 1, 1, &white, None)?;
        Ok(renderer)
    }

    fn make_blur_buffer(device: &wgpu::Device, passes: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("blur passes"),
            size: (passes * BLUR_FLOATS * 4) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    /// Framebuffers for blur layer `index`, recreated when its size changes.
    fn layer_target(&mut self, index: usize, size: (u32, u32)) -> &LayerTarget {
        if self.layer_targets.get(index).is_none_or(|t| t.size != size) {
            let make = |n: usize| {
                let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some(&format!("blur layer {index}.{n}")),
                    size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: self.format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                });
                let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
                let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some(&format!("blur layer bind {index}.{n}")),
                    layout: &self.tex_bind_layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&view) },
                    ],
                });
                (view, bind)
            };
            let ((view0, bind0), (view1, bind1)) = (make(0), make(1));
            let target = LayerTarget { size, views: [view0, view1], bind_groups: [bind0, bind1] };
            if index < self.layer_targets.len() {
                self.layer_targets[index] = target;
            } else {
                self.layer_targets.push(target);
            }
        }
        &self.layer_targets[index]
    }

    /// Draws `quads`, which sit in the quad buffer from instance `first` on.
    fn draw_quads(&self, pass: &mut wgpu::RenderPass<'_>, quads: &[Quad], first: usize) -> Result<(), String> {
        if quads.is_empty() {
            return Ok(());
        }
        pass.set_vertex_buffer(0, self.quad_buf.slice(..));
        for (i, quad) in quads.iter().enumerate() {
            let pipeline = match quad.blend {
                SpriteBlend::Normal => &self.quad_pipelines[0],
                SpriteBlend::Additive => &self.quad_pipelines[1],
                SpriteBlend::Multiplicative => return Err("multiplicative quads are not supported".into()),
            };
            pass.set_pipeline(pipeline);
            let Some(texture) = self.textures.get(&quad.tex) else {
                return Err(format!("no texture uploaded for slot {}", quad.tex));
            };
            #[cfg(target_arch = "wasm32")]
            texture.drawn.set(true);
            pass.set_bind_group(0, &texture.bind_group, &[]);
            let instance = (first + i) as u32;
            pass.draw(0..6, instance..instance + 1);
        }
        Ok(())
    }

    /// Renders each blur layer's children, blurs them, and binds the result
    /// to the layer's texture slot.
    fn record_blur_layers(&mut self, encoder: &mut wgpu::CommandEncoder, layers: &[BlurLayer], first_quad: usize) -> Result<(), String> {
        let passes: Vec<Vec<(u32, f32, [f32; 2])>> = layers.iter().map(BlurLayer::passes).collect();
        let total: usize = passes.iter().map(Vec::len).sum();
        if total > self.blur_cap {
            self.blur_cap = total.next_power_of_two();
            self.blur_buf = Self::make_blur_buffer(&self.device, self.blur_cap);
        }
        let blur_data: Vec<u8> = layers.iter().zip(&passes)
            .flat_map(|(layer, passes)| passes.iter().map(|&(radius, sigma, dir)| pack_blur(layer.size(), radius, sigma, dir)))
            .flatten()
            .flat_map(f32::to_le_bytes)
            .collect();
        if !blur_data.is_empty() {
            self.queue.write_buffer(&self.blur_buf, 0, &blur_data);
        }
        let (mut quad_at, mut blur_at) = (first_quad, 0u32);
        for (index, (layer, passes)) in layers.iter().zip(&passes).enumerate() {
            let size = layer.size();
            self.layer_target(index, size);
            let target = &self.layer_targets[index];
            let [r, g, b, a] = layer.clear.map(f64::from);
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("blur layer contents"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &target.views[0],
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color { r: r * a, g: g * a, b: b * a, a }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                self.draw_quads(&mut pass, &layer.quads, quad_at)?;
            }
            quad_at += layer.quads.len();
            let mut current = 0;
            for _ in passes {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("blur"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &target.views[1 - current],
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&self.blur_pipeline);
                pass.set_vertex_buffer(0, self.blur_buf.slice(..));
                pass.set_bind_group(0, &target.bind_groups[current], &[]);
                pass.draw(0..6, blur_at..blur_at + 1);
                blur_at += 1;
                current = 1 - current;
            }
            let bind_group = target.bind_groups[current].clone();
            let layer_tex = UploadedTexture {
                badge_uv: None,
                single_channel: false,
                bind_group, size: [size.0 as f32, size.1 as f32], texture: None,
                #[cfg(target_arch = "wasm32")]
                drawn: Default::default(),
            };
            self.bind_slot(layer.slot, Arc::new(layer_tex));
        }
        Ok(())
    }

    fn make_quad_buffer(device: &wgpu::Device, quads: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("quads"),
            size: (quads * QUAD_BYTES) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn make_instance_buffer(device: &wgpu::Device, sprites: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("instances"),
            size: (sprites * INSTANCE_BYTES) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn bind_slot(&mut self, slot: u32, texture: Arc<UploadedTexture>) {
        if let Some(old) = self.textures.insert(slot, texture) {
            #[cfg(target_arch = "wasm32")]
            self.usage.release(&old);
            drop(old);
        }
    }

    fn upload_pixmap(&mut self, slot: u32, pm: &Arc<tiny_skia::Pixmap>, badge_last: Option<u32>) -> Result<(), String> {
        // A note or lazer quad using the same art still needs the entire image.
        let key = (Arc::as_ptr(pm) as usize, badge_last);
        if let Some(upload) = self.by_pixels.get(&key).and_then(|entry| entry.upload.upgrade()) {
            self.bind_slot(slot, upload);
            return Ok(());
        }
        let (w, h) = (pm.width(), pm.height());
        if w.max(h) > self.max_texture_size {
            let (w, h, bytes) = fit_to_max(w, h, pm.data().to_vec(), self.max_texture_size);
            self.upload_texture(slot, w, h, &bytes, badge_last)?;
        } else if badge_last.is_some_and(|last| last >= 2) && w % 2 == 0 && h % 2 == 0 {
            // Above two texels per pixel the full-size level is never sampled.
            // Halving both axes exactly shifts the sprite shader's LOD by one.
            let mip = half_size_rgba(pm.data(), w as usize, h as usize);
            self.upload_texture(slot, w / 2, h / 2, &mip, None)?;
        } else {
            self.upload_texture(slot, w, h, pm.data(), badge_last)?;
        }
        self.by_pixels.insert(key, SharedUpload {
            source: Arc::downgrade(pm), upload: Arc::downgrade(&self.textures[&slot]),
        });
        Ok(())
    }

    /// Upload a premultiplied image, storing just coverage when lossless.
    fn upload_texture(&mut self, slot: u32, w: u32, h: u32, rgba: &[u8], badge_last: Option<u32>) -> Result<(), String> {
        let crop = badge_last.and_then(|last| badge::crop(w, h, rgba, last));
        let (mut w, mut h, rgba) = match &crop {
            Some(c) => (c.width, c.height, c.pixels.as_slice()),
            None => (w.max(1), h.max(1), rgba),
        };
        let size = [w as f32, h as f32];
        // The static stage is canvas-sized and drawn 1:1. A brightness or
        // layout change replaces it, so it needs no extra levels.
        let last = w.max(h).ilog2();
        let mip_level_count = if slot == SLOT_STATIC { 1 } else { badge_last.unwrap_or(last).min(last) + 1 };
        let single_channel = !matches!(slot, SLOT_STATIC | SLOT_WHITE) && is_white_mask(rgba);
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(&format!("tex{slot}")),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: if single_channel { wgpu::TextureFormat::R8Unorm } else { wgpu::TextureFormat::Rgba8Unorm },
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mut pixels = Cow::Borrowed(rgba);
        for level in 0..mip_level_count {
            self.write_texture_level(&texture, level, w, h, &pixels);
            if level + 1 < mip_level_count {
                pixels = Cow::Owned(half_size_rgba(&pixels, w as usize, h as usize));
                w = (w / 2).max(1);
                h = (h / 2).max(1);
            }
        }
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(&format!("bind{slot}")),
            layout: &self.tex_bind_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
            ],
        });
        #[cfg(target_arch = "wasm32")]
        self.usage.upload(usage::bytes(&texture));
        let uploaded = UploadedTexture {
            badge_uv: crop.as_ref().map(|c| c.uv),
            single_channel,
            bind_group: bind, size, texture: Some(texture),
            #[cfg(target_arch = "wasm32")]
            drawn: Default::default(),
        };
        self.bind_slot(slot, Arc::new(uploaded));
        Ok(())
    }

    fn write_texture_level(&self, texture: &wgpu::Texture, level: u32, w: u32, h: u32, rgba: &[u8]) {
        // WebGPU rejects any multi-row copy whose bytes_per_row is not a
        // multiple of 256: the write is dropped as a validation error and
        // the texture stays uninitialised (all-transparent) — a skin with
        // notes/receptors 75/150px wide (→ 300/600B rows) uploads nothing
        // this way and the canvas stays black. Aligned widths
        // upload as-is; anything else goes through a row-padded staging
        // buffer (fit_to_max's downsampled widths are arbitrary too).
        let mask = texture.format() == wgpu::TextureFormat::R8Unorm;
        let bytes_per_row = if mask { mask_stride(w) } else { padded_bytes_per_row(w) };
        let staging;
        let data = if mask {
            staging = mask_rows(rgba, w, h);
            &staging
        } else if bytes_per_row == 4 * w {
            rgba
        } else {
            staging = pad_rgba_rows(rgba, w, h);
            &staging
        };
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: level,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
    }

    /// The full-tier pipeline for one sprite blend mode.
    fn blend_pipeline(&self, mode: SpriteBlend) -> &wgpu::RenderPipeline {
        match mode {
            SpriteBlend::Normal => &self.mode_pipelines[0],
            SpriteBlend::Additive => &self.mode_pipelines[1],
            SpriteBlend::Multiplicative => &self.mode_pipelines[2],
        }
    }

    pub(crate) fn record(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        frame: GpuFrame<'_>,
    ) -> Result<(), String> {
        let GpuFrame { skin, sprites, quads, blur_layers, static_layer, tier } = frame;
        let scale = self.render_scale;
        // Blur framebuffers follow the target's resolution.
        let blur_layers: Cow<'_, [BlurLayer]> = if scale == 1.0 {
            blur_layers.into()
        } else {
            blur_layers.iter().map(|layer| layer.at_render_scale(scale)).collect()
        };
        let blur_layers: &[BlurLayer] = &blur_layers;
        for (slot, pm) in &skin.uploads()[self.uploaded..] {
            self.upload_pixmap(*slot, pm, badge::last_level(skin, *slot, scale))?;
            self.uploaded += 1;
        }
        if self.lazer_revision != skin.lazer.revision {
            let textures = &mut self.textures;
            skin.lazer.retire(&mut self.lazer_uploaded, |slot| {
                if let Some(old) = textures.remove(&slot) {
                    #[cfg(target_arch = "wasm32")]
                    self.usage.release(&old);
                    drop(old);
                }
            });
            self.by_pixels.retain(|_, entry| entry.source.strong_count() != 0 && entry.upload.strong_count() != 0);
            for (key, (slot, pm)) in &skin.lazer.active {
                if !self.lazer_uploaded.contains_key(key) {
                    self.upload_pixmap(*slot, pm, None)?;
                    self.lazer_uploaded.insert(key.clone(), *slot);
                }
            }
            self.lazer_revision = skin.lazer.revision;
        }
        let (static_rgba, static_w, static_h, static_version) = static_layer;
        let canvas_width = (static_w as f32 / scale).round();
        if self.static_uploaded != Some((static_w, static_h, static_version)) {
            self.upload_texture(SLOT_STATIC, static_w, static_h, static_rgba, None)?;
            self.static_uploaded = Some((static_w, static_h, static_version));
        }

        // Stage every sprite's instance data in ONE write (batch-ready: a
        // texture-run of instances could then be a single draw).
        let mut data = Vec::with_capacity(sprites.len() * INSTANCE_BYTES);
        for sp in sprites {
            let mut f = [0f32; INSTANCE_FLOATS];
            f[0..4].copy_from_slice(&sp.dst);
            let [u, v] = skin.content_uv(sp.tex);
            f[4..8].copy_from_slice(&[sp.uv[0] * u, sp.uv[1] * v, sp.uv[2] * u, sp.uv[3] * v]);
            f[8..12].copy_from_slice(&sp.tint);
            let texture = self.textures.get(&sp.tex);
            if let Some(uv) = texture.and_then(|tex| tex.badge_uv) {
                debug_assert_eq!(sp.uv, [0.0, 0.0, 1.0, 1.0]);
                f[4..8].copy_from_slice(&uv);
            }
            let size = texture.map_or([1.0; 2], |tex| tex.size);
            f[12..14].copy_from_slice(&size);
            f[14] = self.anisotropy;
            f[15] = sp.angle;
            f[16] = canvas_width;
            f[17] = if texture.is_some_and(|tex| tex.single_channel) { 1.0 } else { 0.0 };
            if sp.angle != 0.0 {
                let corners = rotated_corners(sp.dst, sp.angle, scale);
                // Keep the original size in dst.zw for mip and tap selection.
                f[..2].copy_from_slice(&corners[0]);
                f[18..].copy_from_slice(corners[1..].as_flattened());
            }
            for v in f {
                data.extend_from_slice(&v.to_le_bytes());
            }
        }
        if sprites.len() > self.instance_cap {
            self.instance_cap = sprites.len().next_power_of_two();
            self.instance_buf =
                Self::make_instance_buffer(&self.device, self.instance_cap);
        }
        self.queue.write_buffer(&self.instance_buf, 0, &data);
        // Main-pass quads first, then each blur layer's children re-projected
        // onto its framebuffer.
        let layer_quads = blur_layers.iter().flat_map(|layer| {
            let map = layer.projection();
            layer.quads.iter().map(move |quad| quad.reproject(map))
        });
        let mut all_quads: Vec<Quad> = quads.iter().copied().chain(layer_quads).collect();
        if scale != 1.0 {
            all_quads.iter_mut().for_each(|quad| *quad = quad.at_render_scale(scale));
        }
        if all_quads.len() > self.quad_cap {
            self.quad_cap = all_quads.len().next_power_of_two();
            self.quad_buf = Self::make_quad_buffer(&self.device, self.quad_cap);
        }
        if !all_quads.is_empty() {
            let bytes: Vec<u8> = all_quads.iter().enumerate().flat_map(|(i, quad)| {
                let mut data = pack(quad);
                // xform_b.z packs the hollow flag (1) and R8 flag (2).
                if self.textures.get(&quad.tex).is_some_and(|tex| tex.single_channel) {
                    data[6] += 2.0;
                }
                // Offscreen layer children already use BlurLayer::projection.
                data[7] = if i < quads.len() { canvas_width } else { 1920.0 };
                data
            }).flat_map(f32::to_le_bytes).collect();
            self.queue.write_buffer(&self.quad_buf, 0, &bytes);
        }
        self.record_blur_layers(encoder, blur_layers, quads.len())?;

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("preview"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        // The static layer sprite covers every pixel; the
                        // clear is just the well-defined base.
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 1.0,
                            g: 0.0,
                            b: 1.0,
                            a: 1.0,
                        }), // DIAGNOSTIC: magenta clear
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            let tier_idx = (tier as usize).min(self.pipelines.len() - 1);
            pass.set_pipeline(&self.pipelines[tier_idx]);
            match tier_idx {
                0 => {
                    // bare: no uniforms, no buffers, no bindings.
                    pass.draw(0..6, 0..1);
                }
                1 => {
                    // + vertex buffer binding + instanced draw (positions
                    // hardcoded in the shader -- buffer contents ignored).
                    pass.set_vertex_buffer(0, self.instance_buf.slice(..));
                    pass.draw(0..6, 0..1);
                }
                2 => {
                    // + instance ATTRIBUTES drive the geometry.
                    pass.set_vertex_buffer(0, self.instance_buf.slice(..));
                    for (i, _sp) in sprites.iter().enumerate() {
                        pass.draw(0..6, i as u32..i as u32 + 1);
                    }
                }
                _ => {
                    // + textures (the shipping path). Sprites carry a blend
                    // mode; the pass switches pipelines whenever the mode
                    // changes (the list is painted in order, so groups are
                    // contiguous per mode — and even when they are not,
                    // painter's order still holds: wgpu pipelines don't
                    // reorder anything).
                    pass.set_vertex_buffer(0, self.instance_buf.slice(..));
                    let mut cur_mode: Option<SpriteBlend> = None;
                    for (i, sp) in sprites.iter().enumerate() {
                        if cur_mode != Some(sp.mode) {
                            cur_mode = Some(sp.mode);
                            pass.set_pipeline(self.blend_pipeline(sp.mode));
                        }
                        let Some(texture) = self.textures.get(&sp.tex) else {
                            return Err(format!(
                                "no texture uploaded for slot {}",
                                sp.tex
                            ));
                        };
                        #[cfg(target_arch = "wasm32")]
                        texture.drawn.set(true);
                        pass.set_bind_group(0, &texture.bind_group, &[]);
                        pass.draw(0..6, i as u32..i as u32 + 1);
                    }
                    self.draw_quads(&mut pass, quads, 0)?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(target_arch = "wasm32")]
pub struct SurfaceRenderer {
    gpu: GpuRenderer,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    backend: String,
    dumped_tier: Option<u32>,
}

#[cfg(target_arch = "wasm32")]
impl SurfaceRenderer {
    pub fn new(dev: GpuDevice, render_scale: f32) -> Result<Self, String> {
        let GpuDevice { device, queue, surface, format, alpha_mode, canvas_size,
            max_texture_size, anisotropy, backend } = dev;
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Srgb,
            width: canvas_size.0.max(1),
            height: canvas_size.1.max(1),
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);
        let gpu = GpuRenderer::new(device, queue, format, max_texture_size, anisotropy, render_scale)?;
        Ok(Self { gpu, surface, config, backend, dumped_tier: None })
    }

    pub fn backend_name(&self) -> &str {
        &self.backend
    }

    // A CPU preview can still own the GPU device. Do not wait for another
    // GPU draw to retire the last scene's bindings and blur framebuffers.
    pub(crate) fn release_lazer(&mut self) {
        let gpu = &mut self.gpu;
        for (_, slot) in gpu.lazer_uploaded.drain() {
            if let Some(old) = gpu.textures.remove(&slot) {
                gpu.usage.release(&old);
            }
        }
        gpu.lazer_revision = 0;
        gpu.by_pixels.retain(|_, entry| entry.source.strong_count() != 0 && entry.upload.strong_count() != 0);
        gpu.textures.retain(|_, upload| upload.texture.is_some());
        for target in gpu.layer_targets.drain(..) {
            for view in target.views {
                view.texture().destroy();
            }
        }
    }

    /// Forget the textures of the session this renderer served: the next
    /// frame uploads the new session's skin from its first slot. The white
    /// texture uploaded at creation (`SLOT_WHITE`) belongs to the renderer
    /// and stays.
    pub fn reset_textures(&mut self) {
        self.release_lazer();
        self.gpu.textures.retain(|slot, _| *slot == SLOT_WHITE);
        self.gpu.by_pixels.clear();
        self.gpu.uploaded = 0;
        self.gpu.static_uploaded = None;
        self.gpu.usage = usage::Totals::default();
        self.gpu.usage.upload(4); // The resident 1x1 white pixel.
        self.gpu.textures[&SLOT_WHITE].drawn.set(false);
        self.dumped_tier = None;
    }

    pub fn render(&mut self, frame: GpuFrame<'_>) -> Result<(), String> {
        let (_, w, h, _) = frame.static_layer;
        if (w, h) != (self.config.width, self.config.height) {
            self.config.width = w.max(1);
            self.config.height = h.max(1);
            self.surface.configure(&self.gpu.device, &self.config);
        }
        if self.dumped_tier != Some(frame.tier) {
            let dump = super::format_sprite_dump(frame.tier, frame.sprites);
            web_sys::console::log_1(&wasm_bindgen::JsValue::from_str(&format!(
                "gpu: backend={} configured={}x{} {dump}",
                self.backend, self.config.width, self.config.height,
            )));
            self.dumped_tier = Some(frame.tier);
        }
        let surface_frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            other => return Err(format!("acquire frame: {other:?}")),
        };
        let view = surface_frame.texture.create_view(&Default::default());
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        self.gpu.record(&mut encoder, &view, frame)?;
        self.gpu.usage.frame(self.gpu.target_bytes() + self.gpu.buffer_bytes());
        self.gpu.queue.submit([encoder.finish()]);
        self.gpu.queue.present(surface_frame);
        Ok(())
    }
}

// A premultiplied white glyph has R = G = B = A. Reject even one coloured
// or grey texel, and check the decoded pixels rather than the file name.
fn is_white_mask(rgba: &[u8]) -> bool {
    rgba.chunks_exact(4).all(|px| px == [px[3]; 4])
}

fn mask_stride(w: u32) -> u32 {
    w.div_ceil(COPY_BYTES_PER_ROW_ALIGNMENT) * COPY_BYTES_PER_ROW_ALIGNMENT
}

// Extract directly into staging so narrow mip levels need no second copy.
fn mask_rows(rgba: &[u8], w: u32, h: u32) -> Vec<u8> {
    let stride = mask_stride(w) as usize;
    let mut out = vec![0; stride * (h as usize - 1) + w as usize];
    for (src, dst) in rgba.chunks_exact(4 * w as usize).zip(out.chunks_mut(stride)) {
        for (pixel, alpha) in src.chunks_exact(4).zip(dst) {
            *alpha = pixel[3];
        }
    }
    out
}

/// Reduce both axes using the area covered by each output texel. Work in
/// premultiplied RGBA so invisible colors cannot bleed into visible edges.
fn half_size_rgba(rgba: &[u8], w: usize, h: usize) -> Vec<u8> {
    let nw = (w / 2).max(1);
    let nh = (h / 2).max(1);
    let mut output = vec![0; nw * nh * 4];
    let stride = w * 4;
    if w % 2 == 0 && h % 2 == 0 {
        for (rows, output_row) in rgba.chunks_exact(2 * stride).zip(output.chunks_exact_mut(nw * 4)) {
            let (top, bottom) = rows.split_at(stride);
            for ((top, bottom), pixel) in top.chunks_exact(8).zip(bottom.chunks_exact(8))
                .zip(output_row.chunks_exact_mut(4))
            {
                for c in 0..4 {
                    let sum = u16::from(top[c]) + u16::from(top[c + 4])
                        + u16::from(bottom[c]) + u16::from(bottom[c + 4]);
                    pixel[c] = ((sum + 2) / 4) as u8;
                }
            }
        }
        return output;
    }

    let weight = mip_weights(w, 0).iter().sum::<u64>() * mip_weights(h, 0).iter().sum::<u64>();
    for (y, output_row) in output.chunks_exact_mut(nw * 4).enumerate() {
        let weights_y = mip_weights(h, y);
        let first_row = y * 2 * stride;
        for (x, pixel) in output_row.chunks_exact_mut(4).enumerate() {
            let weights_x = mip_weights(w, x);
            let mut sum = [0u64; 4];
            for (dy, wy) in weights_y.into_iter().enumerate().filter(|&(_, w)| w > 0) {
                let start = first_row + dy * stride + x * 8;
                for (dx, wx) in weights_x.into_iter().enumerate().filter(|&(_, w)| w > 0) {
                    let start = start + dx * 4;
                    for c in 0..4 {
                        sum[c] += u64::from(rgba[start + c]) * wx * wy;
                    }
                }
            }
            for c in 0..4 {
                pixel[c] = ((sum[c] + weight / 2) / weight) as u8;
            }
        }
    }
    output
}

/// An odd axis of length 2n+1 covers parts of three source texels per
/// destination texel. In units of 1/n, their coverage is n-i, n, i+1.
fn mip_weights(len: usize, index: usize) -> [u64; 3] {
    if len == 1 {
        [1, 0, 0]
    } else if len % 2 == 0 {
        [1, 1, 0]
    } else {
        [(len / 2 - index) as u64, (len / 2) as u64, (index + 1) as u64]
    }
}

/// Guard against GPU max-texture limits: 投皮 LN bodies go up to
/// 128×40000, desktop WebGL2 often tops out at 8192–16384. Nearest
/// subsampling keeps the premultiplied bytes exact (no blending) and the
/// draw-list's NORMALIZED uvs map the downsampled texture identically —
/// the sprite geometry never changes. Degradation: that one texture loses
/// resolution (a warning is printed).
fn fit_to_max(w: u32, h: u32, bytes: Vec<u8>, max: u32) -> (u32, u32, Vec<u8>) {
    if w <= max && h <= max {
        return (w, h, bytes);
    }
    let scale = (max as f32 / w.max(h) as f32).min(1.0);
    let (nw, nh) = ((w as f32 * scale).max(1.0) as u32, (h as f32 * scale).max(1.0) as u32);
    let Some(img) = image::RgbaImage::from_raw(w, h, bytes) else {
        // Unreachable for our own decodes (len == w*h*4 exactly); a 1×1
        // transparent pixel keeps write_texture's size validation happy.
        return (1, 1, vec![0, 0, 0, 0]);
    };
    let small = image::imageops::resize(&img, nw, nh, image::imageops::FilterType::Nearest);
    eprintln!("warning: skin texture {w}x{h} exceeds GPU limit {max}, downsampled to {nw}x{nh}");
    (nw, nh, small.into_raw())
}

#[cfg(test)]
mod tests {
    use super::half_size_rgba;

    #[test]
    fn results_overlay_snaps_to_the_physical_subpixel_grid() {
        let dst = [1049.53125, -19.6875, 930.9375, 939.375];
        let corners = super::rotated_corners(dst, 0.12605795, 720.0 / 1080.0);
        assert_eq!((corners[0][1] * (720.0 / 1080.0) * 256.0).round(), -12711.0);
        for scale in [0.5, 720.0 / 1080.0, 1.0, 1440.0 / 1080.0, 2.0] {
            for value in super::rotated_corners(dst, 0.12605795, scale).into_iter().flatten() {
                let units = value * scale * 256.0;
                assert!((units - units.round()).abs() <= 0.0625);
            }
        }
    }

    #[test]
    fn white_glyph_coverage_is_lossless_in_aligned_and_odd_mip_rows() {
        use super::{is_white_mask, mask_rows, mask_stride};
        for (mut w, mut h) in [(256u32, 2u32), (257, 5), (1, 3)] {
            let mut rgba: Vec<_> = (0..w * h).flat_map(|a| [a as u8; 4]).collect();
            loop {
                assert!(is_white_mask(&rgba));
                let rows = mask_rows(&rgba, w, h);
                let stride = mask_stride(w) as usize;
                assert_eq!(stride % 256, 0);
                assert_eq!(rows.len(), (h as usize - 1) * stride + w as usize);
                for (row, src) in rows.chunks(stride).zip(rgba.chunks_exact(4 * w as usize)) {
                    let decoded: Vec<_> = row[..w as usize].iter().flat_map(|&r| [r; 4]).collect();
                    assert_eq!(decoded, src);
                }
                if (w, h) == (1, 1) { break; }
                rgba = half_size_rgba(&rgba, w as usize, h as usize);
                w = (w / 2).max(1);
                h = (h / 2).max(1);
            }
        }
        assert!(!is_white_mask(&[0, 0, 0, 0, 254, 255, 255, 255]));
        assert!(!is_white_mask(&[91, 91, 91, 92]));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn shared_upload_survives_independent_slot_replacement() {
        use std::sync::Arc;
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else { return };
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let mut gpu = super::GpuRenderer::new(device, queue, wgpu::TextureFormat::Rgba8Unorm, 8192, 1, 1.0).unwrap();
        let a = Arc::new(tiny_skia::Pixmap::new(4, 4).unwrap());
        let mut coloured = tiny_skia::Pixmap::new(2, 2).unwrap();
        coloured.data_mut()[..4].copy_from_slice(&[0, 1, 0, 1]);
        let b = Arc::new(coloured);
        gpu.upload_pixmap(2, &a, None).unwrap();
        gpu.upload_pixmap(3, &a, None).unwrap();
        assert!(Arc::ptr_eq(&gpu.textures[&2], &gpu.textures[&3]));
        gpu.upload_pixmap(4, &a, Some(2)).unwrap();
        assert_eq!(gpu.textures[&4].size, [2.0; 2]);
        assert_eq!(gpu.textures[&2].size, [4.0; 2]);
        assert!(!Arc::ptr_eq(&gpu.textures[&4], &gpu.textures[&2]));
        let original = Arc::downgrade(&gpu.textures[&2]);
        gpu.upload_pixmap(2, &b, None).unwrap();
        assert_eq!(gpu.textures[&2].size, [2.0; 2]);
        assert_eq!(gpu.textures[&3].size, [4.0; 2]);
        let colour = gpu.textures[&2].texture.as_ref().unwrap();
        let mask = gpu.textures[&3].texture.as_ref().unwrap();
        assert_eq!(colour.format(), wgpu::TextureFormat::Rgba8Unorm);
        assert_eq!(mask.format(), wgpu::TextureFormat::R8Unorm);
        assert_eq!(super::usage::bytes(colour), (4 + 1) * 4);
        assert_eq!(super::usage::bytes(mask), 16 + 4 + 1);
        assert_eq!(original.strong_count(), 1);
        gpu.upload_pixmap(3, &b, None).unwrap();
        assert!(original.upgrade().is_none());
        assert!(Arc::ptr_eq(&gpu.textures[&2], &gpu.textures[&3]));
    }

    #[test]
    fn mip_averages_premultiplied_color_and_alpha_together() {
        let pixels = [255, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(half_size_rgba(&pixels, 2, 2), [64, 0, 0, 64]);
    }

    #[test]
    fn mip_uses_last_texel_in_odd_and_single_texel_axes() {
        let pixels = [0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 255, 255];
        assert_eq!(half_size_rgba(&pixels, 3, 1), [85; 4]);
        assert_eq!(half_size_rgba(&pixels, 1, 3), [85; 4]);
        let mut rectangle = [0; 3 * 5 * 4];
        rectangle[3 * 5 * 4 - 4..].fill(255);
        assert_eq!(half_size_rgba(&rectangle, 3, 5), [0, 0, 0, 0, 34, 34, 34, 34]);
    }
}
