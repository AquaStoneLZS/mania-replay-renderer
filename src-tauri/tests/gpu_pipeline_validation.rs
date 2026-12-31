//! Native validation of the preview WGSL + render pipeline (decision D11).
//!
//! The web backend defers shader/pipeline validation to async browser
//! errors, which release builds never surface (the canvas just stays
//! black). Native wgpu reports the same validation failures EAGERLY with
//! full WGSL line numbers, so this test is the debugging instrument: run
//! it, read the panic, fix the shader.
//!
//! Requires a GPU on the machine.

use osr_reply_loader::gpu::SHADER;

/// Mirror of `gpu::pipeline.rs`'s pipeline creation, byte-for-byte (the
/// layouts/attributes/blend must stay in lockstep — a mismatch here is a
/// test bug, not a product bug).
fn create_preview_pipeline(device: &wgpu::Device, format: wgpu::TextureFormat) {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("preview-sprite"),
        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
    });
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
    let pipeline_layout =
        device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("preview"),
            bind_group_layouts: &[Some(&tex_bind_layout)],
            immediate_size: 0,
        });
    let _pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("preview-sprite"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: 96,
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
            })],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::One,
                        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::One,
                        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                        operation: wgpu::BlendOperation::Add,
                    },
                }),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    });
}

#[test]
fn preview_shader_and_pipeline_validate_on_device() {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(
        &wgpu::RequestAdapterOptions::default(),
    ))
    .expect("no GPU adapter on this machine");
    let (device, _queue) = pollster::block_on(adapter.request_device(
        &wgpu::DeviceDescriptor {
            label: Some("gpu-validation"),
            required_features: wgpu::Features::empty(),
            ..Default::default()
        },
    ))
    .expect("request_device");

    // Eagerly surface EVERYTHING (the web build swallows these errors
    // silently; here they must panic).
    device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
        panic!("wgpu validation error: {e}");
    }));

    // Both alpha formats a web surface can hand us (validation failures
    // hit the uncaptured handler above and panic with full detail):
    for format in [
        wgpu::TextureFormat::Bgra8Unorm,
        wgpu::TextureFormat::Rgba8Unorm,
    ] {
        create_preview_pipeline(&device, format);
    }
    device.poll(wgpu::PollType::Wait {
        submission_index: None,
        timeout: None,
    });
}
