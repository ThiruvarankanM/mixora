//! GPU compositor: turns a [`Composition`] into pixels with wgpu.
//!
//! Runs headless (no window) on Metal, DX12 or Vulkan. Output is RGBA8.

use std::num::NonZeroU64;
use std::sync::mpsc;

use mixora_core::{Composition, Input, InputSource, TestPattern};
use thiserror::Error;

/// Upper bound on layers drawn in one frame.
pub const MAX_LAYERS: usize = 64;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const LAYER_SIZE: u64 = 32;
const PATTERN_NONE: u32 = 0;
const PATTERN_COLOR_BARS: u32 = 1;

#[derive(Debug, Error)]
pub enum RenderError {
    #[error("no GPU adapter available: {0}")]
    NoAdapter(#[from] wgpu::RequestAdapterError),
    #[error("could not open GPU device: {0}")]
    Device(#[from] wgpu::RequestDeviceError),
    #[error("output size {width}x{height} is not supported by this GPU")]
    InvalidSize { width: u32, height: u32 },
    #[error("composition has {0} layers, the limit is {MAX_LAYERS}")]
    TooManyLayers(usize),
    #[error("GPU poll failed: {0}")]
    Poll(#[from] wgpu::PollError),
    #[error("reading the frame back failed")]
    Readback,
}

#[derive(Debug)]
pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    layers: wgpu::Buffer,
    layer_stride: u64,
    bind_group: wgpu::BindGroup,
    target: wgpu::Texture,
    view: wgpu::TextureView,
    width: u32,
    height: u32,
}

impl Renderer {
    /// Opens the default GPU and allocates a `width` x `height` output.
    pub fn new(width: u32, height: u32) -> Result<Self, RenderError> {
        pollster::block_on(Self::new_async(width, height))
    }

    async fn new_async(width: u32, height: u32) -> Result<Self, RenderError> {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                ..Default::default()
            })
            .await?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("mixora"),
                ..Default::default()
            })
            .await?;

        let max = device.limits().max_texture_dimension_2d;
        if width == 0 || height == 0 || width > max || height > max {
            return Err(RenderError::InvalidSize { width, height });
        }

        let layer_stride = LAYER_SIZE.next_multiple_of(u64::from(
            device.limits().min_uniform_buffer_offset_alignment,
        ));
        let layers = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("layers"),
            size: layer_stride * MAX_LAYERS as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("layer"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: NonZeroU64::new(LAYER_SIZE),
                },
                count: None,
            }],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("layer"),
            layout: &bind_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &layers,
                    offset: 0,
                    size: NonZeroU64::new(LAYER_SIZE),
                }),
            }],
        });

        let pipeline = create_pipeline(&device, &bind_layout);

        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("program"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());

        Ok(Self {
            device,
            queue,
            pipeline,
            layers,
            layer_stride,
            bind_group,
            target,
            view,
            width,
            height,
        })
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Name of the GPU backend in use, for logs and bug reports.
    pub fn backend(&self) -> String {
        format!("{:?}", self.device.adapter_info().backend)
    }

    /// Draws `composition` over black. Layers whose input is not in `inputs` are skipped.
    /// Returns once the work is queued; call [`Renderer::wait`] to block until it is done.
    pub fn render(
        &mut self,
        composition: &Composition,
        inputs: &[Input],
    ) -> Result<(), RenderError> {
        if composition.layers.len() > MAX_LAYERS {
            return Err(RenderError::TooManyLayers(composition.layers.len()));
        }
        let draws: Vec<[u8; 32]> = composition
            .layers
            .iter()
            .filter_map(|layer| {
                let input = inputs.iter().find(|i| i.id == layer.input)?;
                Some(layer_uniform(&input.source, layer.opacity))
            })
            .collect();

        let stride = usize::try_from(self.layer_stride).expect("stride fits in usize");
        let mut staging = vec![0u8; stride * draws.len()];
        for (chunk, draw) in staging.chunks_exact_mut(stride).zip(&draws) {
            chunk[..draw.len()].copy_from_slice(draw);
        }
        if !staging.is_empty() {
            self.queue.write_buffer(&self.layers, 0, &staging);
        }

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("composite"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            for index in 0..draws.len() {
                let offset = u32::try_from(index as u64 * self.layer_stride)
                    .expect("layer buffer is smaller than 4 GiB");
                pass.set_bind_group(0, &self.bind_group, &[offset]);
                pass.draw(0..3, 0..1);
            }
        }
        self.queue.submit([encoder.finish()]);
        Ok(())
    }

    /// Blocks until all queued GPU work has finished.
    pub fn wait(&self) -> Result<(), RenderError> {
        self.device.poll(wgpu::PollType::wait_indefinitely())?;
        Ok(())
    }

    /// Copies the last rendered frame to the CPU as tightly packed RGBA8 rows.
    pub fn read_pixels(&self) -> Result<Vec<u8>, RenderError> {
        let row_bytes = self.width * 4;
        let padded_row = row_bytes.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: u64::from(padded_row) * u64::from(self.height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("readback"),
            });
        encoder.copy_texture_to_buffer(
            self.target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row),
                    rows_per_image: None,
                },
            },
            self.target.size(),
        );
        self.queue.submit([encoder.finish()]);

        let (tx, rx) = mpsc::channel();
        buffer.map_async(wgpu::MapMode::Read, .., move |result| {
            let _ = tx.send(result);
        });
        self.wait()?;
        rx.recv()
            .map_err(|_| RenderError::Readback)?
            .map_err(|_| RenderError::Readback)?;

        let mapped = buffer
            .get_mapped_range(..)
            .map_err(|_| RenderError::Readback)?;
        let row_bytes = row_bytes as usize;
        let mut pixels = Vec::with_capacity(row_bytes * self.height as usize);
        for row in mapped.chunks_exact(padded_row as usize) {
            pixels.extend_from_slice(&row[..row_bytes]);
        }
        Ok(pixels)
    }
}

fn create_pipeline(
    device: &wgpu::Device,
    bind_layout: &wgpu::BindGroupLayout,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("composite"),
        source: wgpu::ShaderSource::Wgsl(include_str!("composite.wgsl").into()),
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("composite"),
        bind_group_layouts: &[Some(bind_layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("composite"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: FORMAT,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// Packs one layer to match `Layer` in composite.wgsl.
fn layer_uniform(source: &InputSource, opacity: f32) -> [u8; 32] {
    let (color, pattern) = match source {
        InputSource::Color { color } => (color.0.map(|c| f32::from(c) / 255.0), PATTERN_NONE),
        InputSource::TestPattern {
            pattern: TestPattern::ColorBars,
        } => ([0.0; 4], PATTERN_COLOR_BARS),
    };
    let mut bytes = [0u8; 32];
    for (slot, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(color) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
    bytes[16..20].copy_from_slice(&opacity.clamp(0.0, 1.0).to_le_bytes());
    bytes[20..24].copy_from_slice(&pattern.to_le_bytes());
    bytes
}
