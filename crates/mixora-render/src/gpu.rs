use std::num::NonZeroU64;

use crate::custom::Compiler;
use crate::layer::LAYER_SIZE;

pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// How a layer's pixels are made.
#[derive(Debug, Clone, Copy)]
pub enum Shading {
    Plain,
    /// With keying and colour correction.
    Look,
    /// An input already drawn with its layers.
    Group,
    /// The walls, floor and ceiling of a virtual set.
    Room,
    Desk,
}

/// Pipeline objects shared by every frame.
#[derive(Debug)]
pub struct Pipeline {
    /// For each `Shading`: covering what is below, then adding to it.
    shadings: [[wgpu::RenderPipeline; 2]; 5],
    pub layer_layout: wgpu::BindGroupLayout,
    frame_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    pub compiler: Compiler,
}

fn frame_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("frame"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    })
}

impl Pipeline {
    pub fn new(device: &wgpu::Device) -> Self {
        let layer_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("layer"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: NonZeroU64::new(LAYER_SIZE as u64),
                },
                count: None,
            }],
        });
        let frame_layout = frame_layout(device);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("frame"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("composite"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(include_str!("composite.wgsl"), include_str!("room.wgsl")).into(),
            ),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("composite"),
            bind_group_layouts: &[Some(&layer_layout), Some(&frame_layout)],
            immediate_size: 0,
        });
        let pipeline = |fragment, blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fragment),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fragment),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: FORMAT,
                        blend: Some(blend),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let over = wgpu::BlendState::ALPHA_BLENDING;
        let group = wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING;
        let add = |over: wgpu::BlendState| wgpu::BlendState {
            color: wgpu::BlendComponent {
                dst_factor: wgpu::BlendFactor::One,
                ..over.color
            },
            alpha: wgpu::BlendComponent {
                dst_factor: wgpu::BlendFactor::One,
                ..over.alpha
            },
        };
        Self {
            shadings: [
                ("fs_main", over),
                ("fs_look", over),
                ("fs_group", group),
                ("fs_room", over),
                ("fs_desk", over),
            ]
            .map(|(shader, over)| [over, add(over)].map(|blend| pipeline(shader, blend))),
            compiler: Compiler::new(device, shader, &layer_layout, &frame_layout),
            layer_layout,
            frame_layout,
            sampler,
        }
    }

    pub fn bind(&self, device: &wgpu::Device, view: &wgpu::TextureView) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame"),
            layout: &self.frame_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        })
    }

    pub fn drawing(&self, shading: Shading, add: bool) -> &wgpu::RenderPipeline {
        &self.shadings[shading as usize][usize::from(add)]
    }
}

/// A GPU copy of an input's latest frame.
#[derive(Debug)]
pub struct FrameTexture {
    pub texture: wgpu::Texture,
    pub bind_group: wgpu::BindGroup,
}

impl FrameTexture {
    pub fn new(device: &wgpu::Device, pipeline: &Pipeline, width: u32, height: u32) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("frame"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = pipeline.bind(device, &view);
        Self {
            texture,
            bind_group,
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.texture.width(), self.texture.height())
    }

    pub fn write(&self, queue: &wgpu::Queue, rgba: &[u8]) {
        let (width, height) = self.size();
        queue.write_texture(
            self.texture.as_image_copy(),
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            self.texture.size(),
        );
    }
}
