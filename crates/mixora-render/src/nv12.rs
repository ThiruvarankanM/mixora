use crate::{PendingFrame, Pool, Renderer};

#[derive(Debug)]
pub(crate) struct Converter {
    pipeline: wgpu::ComputePipeline,
    group: wgpu::BindGroup,
    storage: wgpu::Buffer,
    pool: Pool,
}

impl Converter {
    pub fn new(renderer: &Renderer) -> Self {
        let device = &renderer.device;
        let module = device.create_shader_module(wgpu::include_wgsl!("nv12.wgsl"));
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("BT.709 NV12"),
            layout: None,
            module: &module,
            entry_point: Some("convert"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        });
        let storage = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("NV12 planes"),
            size: renderer.nv12_size(),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Program to NV12"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(
                        renderer.output_view(crate::Output::Program),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: storage.as_entire_binding(),
                },
            ],
        });
        Self {
            pipeline,
            group,
            storage,
            pool: Pool::default(),
        }
    }
}

impl Renderer {
    fn nv12_size(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height) * 3 / 2
    }

    /// Prepare the conversion once before the render loop starts.
    pub fn prepare_nv12(&mut self) -> bool {
        let limits = self.device.limits();
        if !self.width.is_multiple_of(4)
            || !self.height.is_multiple_of(2)
            || self.nv12_size() > limits.max_storage_buffer_binding_size
            || limits.max_compute_invocations_per_workgroup < 64
        {
            return false;
        }
        if self.nv12.is_none() {
            self.nv12 = Some(Converter::new(self));
        }
        true
    }

    /// Convert the last rendered Program texture. The returned bytes are
    /// tightly packed Y followed by interleaved chroma, without row padding.
    pub fn submit_nv12(&self) -> Option<PendingFrame> {
        let converter = self.nv12.as_ref()?;
        let mut commands = self.copy_encoder();
        {
            let mut pass = commands.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("NV12 conversion"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&converter.pipeline);
            pass.set_bind_group(0, &converter.group, &[]);
            pass.dispatch_workgroups(self.width.div_ceil(32), self.height.div_ceil(16), 1);
        }
        let size = self.nv12_size();
        let buffer = converter
            .pool
            .try_lock()
            .ok()
            .and_then(|mut pool| pool.pop())
            .unwrap_or_else(|| {
                self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("NV12 readback"),
                    size,
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                })
            });
        commands.copy_buffer_to_buffer(&converter.storage, 0, &buffer, 0, size);
        Some(self.map_submission(commands, buffer, converter.pool.clone(), 0))
    }
}
