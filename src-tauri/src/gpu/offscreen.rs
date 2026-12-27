//! Native render target and a bounded readback queue for the shared pipeline.

use std::collections::VecDeque;
use std::io::Write;
use std::sync::mpsc;
use std::{thread, time::Duration};

use crate::render::AspectRatio;
use super::pipeline::{GpuFrame, GpuRenderer, sampler_anisotropy};

const BUFFER_COUNT: usize = 3;

// The HD 630 report ends after Vulkan adapter selection. Bypass device
// creation because a process-level driver failure cannot be retried.
fn avoid_vulkan(vendor: u32, name: &str) -> bool {
    vendor == 0x8086 && name.ends_with(" HD Graphics 630")
}

async fn hardware_adapter(backends: wgpu::Backends) -> Result<wgpu::Adapter, String> {
    let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    descriptor.backends = backends;
    let instance = wgpu::Instance::new(descriptor);
    let adapter = instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }).await.map_err(|e| format!("GPU adapter: {e}"))?;
    let info = adapter.get_info();
    if info.device_type == wgpu::DeviceType::Cpu {
        return Err("no hardware GPU adapter for export".into());
    }
    eprintln!(
        "GPU: {} ({:?}), vendor={:#06x}, device={:#06x}, driver={} {}",
        info.name, info.backend, info.vendor, info.device, info.driver, info.driver_info,
    );
    Ok(adapter)
}

struct Nv12Converter {
    pipeline: wgpu::ComputePipeline,
    bindings: wgpu::BindGroup,
    packed: wgpu::Buffer,
    size: (u32, u32),
}

impl Nv12Converter {
    async fn new(device: &wgpu::Device, view: &wgpu::TextureView, size: (u32, u32)) -> Option<Self> {
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("RGBA to NV12"),
            source: wgpu::ShaderSource::Wgsl(include_str!("nv12.wgsl").into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("RGBA to NV12"),
            layout: None,
            module: &shader,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        if let Some(error) = validation.pop().await {
            eprintln!("GPU NV12 unavailable, using RGBA: {error}");
            return None;
        }
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let packed = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("NV12 frame"),
            size: nv12_bytes(size),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("NV12 bindings"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
                wgpu::BindGroupEntry { binding: 1, resource: packed.as_entire_binding() },
            ],
        });
        if let Some(error) = validation.pop().await {
            eprintln!("GPU NV12 bindings unavailable, using RGBA: {error}");
            return None;
        }
        Some(Self { pipeline, bindings, packed, size })
    }

    fn record(&self, encoder: &mut wgpu::CommandEncoder, buffer: &wgpu::Buffer) {
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bindings, &[]);
            // 8x8 threads, each packing four columns and two rows.
            pass.dispatch_workgroups(self.size.0.div_ceil(32), self.size.1.div_ceil(16), 1);
        }
        encoder.copy_buffer_to_buffer(&self.packed, 0, buffer, 0, nv12_bytes(self.size));
    }
}

fn nv12_bytes((width, height): (u32, u32)) -> u64 {
    u64::from(width) * u64::from(height) * 3 / 2
}

struct Pending {
    device: wgpu::Device,
    buffer: wgpu::Buffer,
    submission: wgpu::SubmissionIndex,
    rgba_width: Option<u32>,
    mapped: mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>,
}

pub struct OffscreenRenderer {
    gpu: GpuRenderer,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    nv12: Option<Nv12Converter>,
    buffers: Vec<wgpu::Buffer>,
    pending: VecDeque<Pending>,
}

impl OffscreenRenderer {
    pub fn new() -> Result<Self, String> {
        Self::with_scale(1.0)
    }

    pub fn with_scale(scale: f32) -> Result<Self, String> {
        Self::with_aspect(AspectRatio::default(), scale)
    }

    pub fn with_aspect(aspect: AspectRatio, scale: f32) -> Result<Self, String> {
        Self::for_export(false, scale, aspect)
    }

    pub(crate) fn for_export(full_power: bool, scale: f32, aspect: AspectRatio) -> Result<Self, String> {
        pollster::block_on(Self::request(full_power, scale, aspect))
            .map_err(|error| format!("export GPU initialization failed: {error}"))
    }

    /// The frame size in pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.texture.width(), self.texture.height())
    }

    pub(crate) fn pixel_format(&self) -> &'static str {
        if self.nv12.is_some() { "nv12" } else { "rgba" }
    }

    async fn request(full_power: bool, scale: f32, aspect: AspectRatio) -> Result<Self, String> {
        eprintln!("GPU init: selecting adapter");
        // Allow a process-local DX12 comparison without loading Vulkan at all.
        let backends = if cfg!(windows) && wgpu::Backends::from_env() == Some(wgpu::Backends::DX12) {
            wgpu::Backends::DX12
        } else {
            wgpu::Backends::default()
        };
        let adapter = hardware_adapter(backends).await?;
        let info = adapter.get_info();
        if !cfg!(windows) || info.backend != wgpu::Backend::Vulkan {
            return Self::create(adapter, full_power, scale, aspect).await;
        }
        if avoid_vulkan(info.vendor, &info.name) {
            eprintln!("GPU init: bypassing Vulkan device creation on Intel HD 630, selecting DX12");
            drop(adapter);
        } else {
            match Self::create(adapter, full_power, scale, aspect).await {
                Ok(renderer) => return Ok(renderer),
                Err(error) => eprintln!("GPU init: Vulkan failed ({error}), retrying DX12"),
            }
        }
        let dx12 = hardware_adapter(wgpu::Backends::DX12).await?;
        Self::create(dx12, full_power, scale, aspect).await
    }

    async fn create(adapter: wgpu::Adapter, full_power: bool, scale: f32, aspect: AspectRatio) -> Result<Self, String> {
        let scaled = |v: u32| (v as f32 * scale).round() as u32;
        let (width, height) = (scaled(aspect.width()), scaled(1080));
        eprintln!("GPU init: requesting device");
        let limits = adapter.limits();
        let (device, queue) = adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("mania export"),
            required_limits: wgpu::Limits::default().using_resolution(limits.clone()),
            ..Default::default()
        }).await.map_err(|e| format!("GPU device: {e}"))?;
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        eprintln!("GPU init: render target {width}x{height}");
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let mut usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;
        if full_power {
            usage |= wgpu::TextureUsages::TEXTURE_BINDING;
        }
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("mania export color"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let nv12 = if full_power {
            eprintln!("GPU init: NV12 converter");
            Nv12Converter::new(&device, &view, (width, height)).await
        } else {
            None
        };
        eprintln!("GPU init: readback buffers");
        let buffers = (0..BUFFER_COUNT).map(|_| device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mania export readback"),
            size: if nv12.is_some() { nv12_bytes((width, height)) } else { u64::from(super::padded_bytes_per_row(width)) * u64::from(height) },
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })).collect();
        eprintln!("GPU init: render pipelines");
        let gpu = GpuRenderer::new(
            device, queue, format, limits.max_texture_dimension_2d, sampler_anisotropy(&adapter), scale,
        )?;
        if let Some(error) = validation.pop().await {
            return Err(format!("GPU pipeline: {error}"));
        }
        Ok(Self { gpu, texture, view, nv12, buffers, pending: VecDeque::new() })
    }

    pub fn is_full(&self) -> bool {
        self.buffers.is_empty()
    }

    pub fn submit(&mut self, frame: GpuFrame<'_>) -> Result<(), String> {
        let pending = self.submit_frame(frame)?;
        self.pending.push_back(pending);
        Ok(())
    }

    fn submit_frame(&mut self, frame: GpuFrame<'_>) -> Result<Pending, String> {
        let buffer = self.buffers.last().ok_or("GPU readback queue is full")?;
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        self.gpu.record(&mut encoder, &self.view, frame)?;
        if let Some(nv12) = &self.nv12 {
            nv12.record(&mut encoder, buffer);
        } else {
            encoder.copy_texture_to_buffer(
                self.texture.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(super::padded_bytes_per_row(self.texture.width())),
                        rows_per_image: Some(self.texture.height()),
                    },
                },
                self.texture.size(),
            );
        }
        let submission = self.gpu.queue.submit([encoder.finish()]);
        let (tx, mapped) = mpsc::channel();
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        let buffer = self.buffers.pop().expect("reserved readback slot");
        let rgba_width = self.nv12.is_none().then_some(self.texture.width());
        Ok(Pending { device: self.gpu.device.clone(), buffer, submission, mapped, rgba_width })
    }

    pub fn write_oldest(&mut self, writer: &mut impl Write) -> Result<bool, String> {
        let Some(pending) = self.pending.pop_front() else { return Ok(false) };
        let result = pending.write(writer);
        self.buffers.push(pending.buffer);
        result?;
        Ok(true)
    }

    /// Stream in order without copying mapped pixels to a second CPU buffer.
    /// Only the three readback slots can be in flight. The writer owns each
    /// slot until the pipe has consumed its bytes.
    pub(crate) fn stream_parallel(
        &mut self,
        pipe: &mut (impl Write + Send),
        render: impl FnOnce(&mut dyn FnMut(GpuFrame<'_>) -> Result<(), String>) -> Result<(), String>,
    ) -> Result<(), String> {
        let (send, frames) = mpsc::channel::<Pending>();
        let (recycle, slots) = mpsc::channel();
        thread::scope(|scope| {
            let writer = scope.spawn(move || {
                for frame in frames {
                    frame.write(pipe)?;
                    if recycle.send(frame.buffer).is_err() { break; }
                }
                Ok::<(), String>(())
            });
            let rendered = render(&mut |frame| {
                if self.is_full() {
                    self.buffers.push(slots.recv().map_err(|_| "video writer stopped")?);
                }
                let pending = self.submit_frame(frame)?;
                send.send(pending).map_err(|_| "video writer stopped".into())
            });
            drop(send);
            writer.join().map_err(|_| "video writer panicked")??;
            self.buffers.extend(slots);
            rendered
        })
    }
}

impl Pending {
    fn write(&self, writer: &mut impl Write) -> Result<(), String> {
        self.device.poll(wgpu::PollType::Wait {
            submission_index: Some(self.submission.clone()),
            timeout: Some(Duration::from_secs(15)),
        }).map_err(|e| format!("GPU readback: {e}"))?;
        // A concurrent queue submission can be invoking the callback.
        self.mapped.recv_timeout(Duration::from_secs(15)).map_err(|e| format!("GPU map callback: {e}"))?
            .map_err(|e| format!("GPU map: {e}"))?;
        let buffer = &self.buffer;
        let result = {
            let view = buffer.slice(..).get_mapped_range()
                .map_err(|e| format!("read mapped GPU buffer: {e}"))?;
            // GPU texture copies require aligned rows. The encoder and PNG
            // sampler consume tightly packed pixels. NV12 is already packed.
            if let Some(width) = self.rgba_width.filter(|&w| super::padded_bytes_per_row(w) != w * 4) {
                view.chunks_exact(super::padded_bytes_per_row(width) as usize)
                    .try_for_each(|row| writer.write_all(&row[..width as usize * 4]))
            } else {
                writer.write_all(&view)
            }
        };
        buffer.unmap();
        result.map_err(|e| format!("write video frame: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::avoid_vulkan;

    #[test]
    fn only_the_reported_intel_hd_630_bypasses_vulkan() {
        assert!(avoid_vulkan(0x8086, "Intel(R) HD Graphics 630"));
        assert!(!avoid_vulkan(0x8086, "Intel(R) UHD Graphics 630"));
        assert!(!avoid_vulkan(0x8086, "Intel(R) HD Graphics 620"));
        assert!(!avoid_vulkan(0x10de, "Intel(R) HD Graphics 630"));
    }
}
