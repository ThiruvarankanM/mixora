use std::error::Error;

use wgpu::naga::front::wgsl;
use wgpu::naga::valid::{Capabilities, ValidationFlags, Validator};

use crate::gpu::FORMAT;

/// A custom transition, ready for the GPU.
#[derive(Debug, Clone)]
pub struct Blender(pub(crate) wgpu::RenderPipeline);

/// Makes [`Blender`]s, on any thread.
#[derive(Debug, Clone)]
pub struct Compiler {
    device: wgpu::Device,
    vertex: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
}

impl Compiler {
    pub(crate) fn new(
        device: &wgpu::Device,
        vertex: wgpu::ShaderModule,
        layer: &wgpu::BindGroupLayout,
        frame: &wgpu::BindGroupLayout,
    ) -> Self {
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("custom transition"),
            bind_group_layouts: &[Some(layer), Some(frame), Some(frame)],
            immediate_size: 0,
        });
        let device = device.clone();
        Self {
            device,
            vertex,
            layout,
        }
    }

    /// Can take a while. The error is for the person who wrote `code`.
    pub fn compile(&self, code: &str) -> Result<Blender, String> {
        let source = format!("{code}{}", include_str!("custom.wgsl"));
        check(&source, code.lines().count())?;
        let invalid = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let internal = self.device.push_error_scope(wgpu::ErrorFilter::Internal);
        let pipeline = self.pipeline(source);
        let internal = pollster::block_on(internal.pop());
        let invalid = pollster::block_on(invalid.pop());
        match internal.or(invalid) {
            Some(error) => Err(brief(&error.to_string())),
            None => Ok(Blender(pipeline)),
        }
    }

    fn pipeline(&self, source: String) -> wgpu::RenderPipeline {
        let shader = self
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("custom transition"),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
        self.device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("custom transition"),
                layout: Some(&self.layout),
                vertex: wgpu::VertexState {
                    module: &self.vertex,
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
                    entry_point: Some("mixora_main"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(FORMAT.into())],
                }),
                multiview_mask: None,
                cache: None,
            })
    }
}

/// Leaves out the first lines, which only say what was called.
fn brief(error: &str) -> String {
    let lines = error.lines().map(str::trim).filter(|l| !l.is_empty());
    let lines: Vec<_> = lines.collect();
    lines
        .get(3..)
        .filter(|l| !l.is_empty())
        .unwrap_or(&lines)
        .join(": ")
}

/// Finds mistakes with their line, which the GPU's own errors bury in details.
fn check(source: &str, lines: usize) -> Result<(), String> {
    let at = |location: Option<wgpu::naga::SourceLocation>, message: String| match location {
        Some(l) if l.line_number as usize <= lines => format!("line {}: {message}", l.line_number),
        _ => message,
    };
    let module =
        wgsl::parse_str(source).map_err(|e| at(e.location(source), e.message().to_owned()))?;
    let mut validator = Validator::new(ValidationFlags::all(), Capabilities::empty());
    let valid = validator.validate(&module).map(drop);
    valid.map_err(|e| {
        let mut message = e.as_inner().to_string();
        let mut cause = e.as_inner().source();
        while let Some(inner) = cause {
            message = format!("{message}: {inner}");
            cause = inner.source();
        }
        at(e.location(source), message)
    })
}
