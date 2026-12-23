//! GPU compositor: turns a [`Composition`] into pixels with wgpu.
//!
//! Runs headless (no window) on Metal, DX12 or Vulkan. Output is RGBA8.

mod gpu;
mod layer;
mod nv12;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, mpsc};

use mixora_core::{ColorCorrection, Composition, Input, InputId, InputSource, Key, TestPattern};
use thiserror::Error;

use gpu::{FORMAT, FrameTexture, Pipeline};
use layer::{Fill, LAYER_SIZE};

/// Upper bound on layers drawn in one frame.
pub const MAX_LAYERS: usize = 64;
/// Idle readback buffers kept for reuse.
const POOLED: usize = 4;

#[derive(Debug, Error)]
pub enum RenderError {
    #[error("no GPU adapter available: {0}")]
    NoAdapter(#[from] wgpu::RequestAdapterError),
    #[error("could not open GPU device: {0}")]
    Device(#[from] wgpu::RequestDeviceError),
    #[error("size {width}x{height} is not supported by this GPU")]
    InvalidSize { width: u32, height: u32 },
    #[error("frame data is {actual} bytes, expected {expected} for RGBA8")]
    FrameLength { expected: usize, actual: usize },
    #[error("composition has {0} layers, the limit is {MAX_LAYERS}")]
    TooManyLayers(usize),
    #[error("GPU poll failed: {0}")]
    Poll(#[from] wgpu::PollError),
    #[error("mapping a texture upload buffer failed")]
    Upload,
    #[error("reading the frame back failed")]
    Readback,
}

/// The two images the renderer keeps: what is on air and what is cued next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    Program,
    Preview,
}

#[derive(Debug)]
struct Target {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

impl Target {
    fn new(device: &wgpu::Device, label: &str, width: u32, height: u32) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Self { texture, view }
    }
}

type Pool = Arc<Mutex<Vec<wgpu::Buffer>>>;

struct Recycle {
    buffer: wgpu::Buffer,
    pool: Pool,
}

impl Drop for Recycle {
    fn drop(&mut self) {
        self.buffer.unmap();
        if let Ok(mut available) = self.pool.try_lock()
            && available.len() < POOLED
        {
            available.push(self.buffer.clone());
        }
    }
}

enum Pixels {
    // Rust drops fields in declaration order. Release the view before unmapping.
    Mapped {
        view: wgpu::BufferView,
        _recycle: Recycle,
    },
    Packed(Vec<u8>),
}

/// A submitted frame. Its own submission fence lets the next pass run
/// without waiting for the entire device queue to become idle.
#[derive(Debug)]
pub struct PendingFrame {
    device: wgpu::Device,
    submission: wgpu::SubmissionIndex,
    mapping: mpsc::Receiver<bool>,
    mapped: Option<bool>,
    buffer: wgpu::Buffer,
    pool: Pool,
    row: u32,
}

impl PendingFrame {
    /// Whether [`PendingFrame::resolve`] would return without waiting for the GPU.
    pub fn is_ready(&mut self) -> bool {
        if self.mapped.is_none() {
            let _ = self.device.poll(wgpu::PollType::Poll);
            self.mapped = self.mapping.try_recv().ok();
        }
        self.mapped.is_some()
    }

    pub fn resolve(mut self) -> Result<ProgramFrame, RenderError> {
        if !self.is_ready() {
            self.device.poll(wgpu::PollType::Wait {
                submission_index: Some(self.submission.clone()),
                timeout: Some(std::time::Duration::from_secs(2)),
            })?;
        }
        if !self.is_ready() || self.mapped != Some(true) {
            return Err(RenderError::Readback);
        }
        let view = self
            .buffer
            .get_mapped_range(..)
            .map_err(|_| RenderError::Readback)?;
        let recycle = Recycle {
            buffer: self.buffer,
            pool: self.pool,
        };
        let stride = self
            .row
            .next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let pixels = if stride == self.row {
            Pixels::Mapped {
                view,
                _recycle: recycle,
            }
        } else {
            let mut bytes = Vec::with_capacity(view.len() / stride as usize * self.row as usize);
            for line in view.chunks_exact(stride as usize) {
                bytes.extend_from_slice(&line[..self.row as usize]);
            }
            drop(view);
            drop(recycle);
            Pixels::Packed(bytes)
        };
        Ok(ProgramFrame(Arc::new(pixels)))
    }
}

/// Read-only Program pixels. Both encoders can retain a frame independently.
#[derive(Clone)]
pub struct ProgramFrame(Arc<Pixels>);

impl std::fmt::Debug for ProgramFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProgramFrame")
            .field("bytes", &self.as_ref().len())
            .finish()
    }
}

impl AsRef<[u8]> for ProgramFrame {
    fn as_ref(&self) -> &[u8] {
        match self.0.as_ref() {
            Pixels::Mapped { view, .. } => view.as_ref(),
            Pixels::Packed(bytes) => bytes,
        }
    }
}

#[derive(Debug)]
pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: Pipeline,
    layers: wgpu::Buffer,
    layer_stride: u64,
    layer_group: wgpu::BindGroup,
    // Bound for layers without a texture; the shader always samples one.
    blank: FrameTexture,
    frames: HashMap<InputId, FrameTexture>,
    uploads: wgpu::util::StagingBelt,
    upload_commands: Option<wgpu::CommandEncoder>,
    program_readback: Pool,
    nv12: Option<nv12::Converter>,
    targets: [Target; 2],
    width: u32,
    height: u32,
}

impl Renderer {
    /// Opens the default GPU and allocates `width` x `height` outputs.
    pub fn new(width: u32, height: u32) -> Result<Self, RenderError> {
        let (device, queue) = pollster::block_on(open_gpu())?;
        Self::with_device(device, queue, width, height)
    }

    /// Uses an existing device, so a UI on the same device can draw the outputs directly.
    pub fn with_device(
        device: wgpu::Device,
        queue: wgpu::Queue,
        width: u32,
        height: u32,
    ) -> Result<Self, RenderError> {
        check_size(&device, width, height)?;

        let pipeline = Pipeline::new(&device);
        let layer_stride = (LAYER_SIZE as u64).next_multiple_of(u64::from(
            device.limits().min_uniform_buffer_offset_alignment,
        ));
        let layers = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("layers"),
            size: layer_stride * MAX_LAYERS as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layer_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("layer"),
            layout: &pipeline.layer_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &layers,
                    offset: 0,
                    size: std::num::NonZeroU64::new(LAYER_SIZE as u64),
                }),
            }],
        });
        let blank = FrameTexture::new(&device, &pipeline, 1, 1);
        blank.write(&queue, &[0, 0, 0, 0]);
        let targets = [
            Target::new(&device, "program", width, height),
            Target::new(&device, "preview", width, height),
        ];

        let chunk_size = (u64::from(width) * u64::from(height) * 4).min(8 * 1024 * 1024);
        Ok(Self {
            uploads: wgpu::util::StagingBelt::new(device.clone(), chunk_size),
            upload_commands: None,
            device,
            queue,
            pipeline,
            layers,
            layer_stride,
            layer_group,
            blank,
            frames: HashMap::new(),
            program_readback: Pool::default(),
            nv12: None,
            targets,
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

    /// Uploads the latest RGBA8 frame for an input. It is drawn instead of the
    /// input's generated source until removed.
    pub fn set_frame(
        &mut self,
        input: InputId,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Result<(), RenderError> {
        check_size(&self.device, width, height)?;
        let expected = width as usize * height as usize * 4;
        if rgba.len() != expected {
            return Err(RenderError::FrameLength {
                expected,
                actual: rgba.len(),
            });
        }
        let frame = match self.frames.get(&input) {
            Some(f) if f.size() == (width, height) => f,
            _ => {
                let f = FrameTexture::new(&self.device, &self.pipeline, width, height);
                self.frames.entry(input).insert_entry(f).into_mut()
            }
        };
        // Use reusable upload buffers for aligned video. Unaligned
        // images stay on the queue path, which handles row padding for us.
        let row = width * 4;
        if row.is_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) {
            let size = wgpu::BufferSize::new(u64::from(row) * u64::from(height))
                .expect("validated non-empty frame");
            let alignment = wgpu::BufferSize::new(u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT))
                .expect("positive row alignment");
            let slice = self.uploads.allocate(size, alignment);
            slice
                .get_mapped_range_mut()
                .map_err(|_| RenderError::Upload)?
                .copy_from_slice(rgba);
            let encoder = self.upload_commands.get_or_insert_with(|| {
                self.device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("upload and composite"),
                    })
            });
            encoder.copy_buffer_to_texture(
                wgpu::TexelCopyBufferInfo {
                    buffer: slice.buffer(),
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: slice.offset(),
                        bytes_per_row: Some(row),
                        rows_per_image: None,
                    },
                },
                frame.texture.as_image_copy(),
                frame.texture.size(),
            );
        } else {
            frame.write(&self.queue, rgba);
        }
        Ok(())
    }

    pub fn remove_frame(&mut self, input: InputId) {
        self.frames.remove(&input);
    }

    fn fill(&self, input: &Input) -> Option<Fill> {
        if let Some(frame) = self.frames.get(&input.id) {
            let (width, height) = frame.size();
            return Some(Fill::Texture { width, height });
        }
        match input.source {
            InputSource::Color { color } => Some(Fill::Color(color)),
            InputSource::TestPattern {
                pattern: TestPattern::ColorBars,
            } => Some(Fill::ColorBars),
            InputSource::Image { .. }
            | InputSource::Video { .. }
            | InputSource::ImageSequence { .. }
            | InputSource::Title { .. }
            | InputSource::Browser { .. }
            | InputSource::Stream { .. }
            | InputSource::Camera { .. }
            | InputSource::Audio { .. }
            | InputSource::AudioDevice { .. } => None,
        }
    }

    fn target(&self, output: Output) -> &Target {
        &self.targets[output as usize]
    }

    /// The `output` texture, for sampling on this renderer's device. RGBA8, sRGB encoded.
    pub fn output_view(&self, output: Output) -> &wgpu::TextureView {
        &self.target(output).view
    }

    /// Draws `composition` into `output` over black. Layers whose input is unknown, or has no frame yet, are skipped.
    /// Returns once the work is queued; call [`Renderer::wait`] to block until it is done.
    pub fn render(
        &mut self,
        output: Output,
        composition: &Composition,
        inputs: &[Input],
    ) -> Result<(), RenderError> {
        let encoder = self.draw(output, composition, inputs)?;
        self.queue.submit([encoder.finish()]);
        Ok(())
    }

    /// Submit the Program pass and its readback together on headless outputs.
    pub fn render_program_frame(
        &mut self,
        composition: &Composition,
        inputs: &[Input],
    ) -> Result<ProgramFrame, RenderError> {
        self.submit_program(composition, inputs)?.resolve()
    }

    /// Queue a readback without synchronizing the CPU with the GPU.
    pub fn submit_program(
        &mut self,
        composition: &Composition,
        inputs: &[Input],
    ) -> Result<PendingFrame, RenderError> {
        let encoder = self.draw(Output::Program, composition, inputs)?;
        Ok(self.submit_readback(Output::Program, encoder))
    }

    fn draw(
        &mut self,
        output: Output,
        composition: &Composition,
        inputs: &[Input],
    ) -> Result<wgpu::CommandEncoder, RenderError> {
        if composition.layers.len() > MAX_LAYERS {
            return Err(RenderError::TooManyLayers(composition.layers.len()));
        }
        let size = (self.width, self.height);
        let draws: Vec<(InputId, bool, [u8; LAYER_SIZE])> = composition
            .layers
            .iter()
            .filter_map(|layer| {
                let input = inputs.iter().find(|i| i.id == layer.input)?;
                let fill = self.fill(input)?;
                Some((
                    input.id,
                    input.key != Key::None || input.color != ColorCorrection::NEUTRAL,
                    layer::pack(layer, input.color, input.key, fill, size),
                ))
            })
            .collect();

        let stride = usize::try_from(self.layer_stride).expect("stride fits in usize");
        let mut staging = vec![0u8; stride * draws.len()];
        for (chunk, (_, _, uniform)) in staging.chunks_exact_mut(stride).zip(&draws) {
            chunk[..LAYER_SIZE].copy_from_slice(uniform);
        }
        if !staging.is_empty() {
            self.queue.write_buffer(&self.layers, 0, &staging);
        }

        let mut encoder = if let Some(uploads) = self.upload_commands.take() {
            self.uploads.finish_and_recall_on_submit(&uploads);
            uploads
        } else {
            self.device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("frame"),
                })
        };
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("composite"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.target(output).view,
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
            for (index, (input, look, _)) in (0u64..).zip(&draws) {
                let offset = u32::try_from(index * self.layer_stride)
                    .expect("layer buffer is smaller than 4 GiB");
                let frame = self.frames.get(input).unwrap_or(&self.blank);
                pass.set_pipeline(if *look {
                    &self.pipeline.look
                } else {
                    &self.pipeline.render
                });
                pass.set_bind_group(0, &self.layer_group, &[offset]);
                pass.set_bind_group(1, &frame.bind_group, &[]);
                pass.draw(0..4, 0..1);
            }
        }
        Ok(encoder)
    }

    /// Blocks until all queued GPU work has finished.
    pub fn wait(&self) -> Result<(), RenderError> {
        self.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(std::time::Duration::from_secs(2)),
        })?;
        Ok(())
    }

    /// Copies the last frame rendered into `output` to the CPU as tightly packed RGBA8 rows.
    pub fn read_pixels(&self, output: Output) -> Result<Vec<u8>, RenderError> {
        let pending = self.submit_readback(output, self.copy_encoder());
        Ok(pending.resolve()?.as_ref().to_vec())
    }

    /// Copy Program into a standalone byte vector.
    pub fn read_program(&mut self) -> Result<Vec<u8>, RenderError> {
        self.read_pixels(Output::Program)
    }

    /// Keep aligned readbacks mapped until the last encoder releases its frame.
    /// Odd widths need a packed copy because the GPU adds padding between rows.
    pub fn program_frame(&self) -> Result<ProgramFrame, RenderError> {
        self.capture_program().resolve()
    }

    /// Starts copying the last rendered program to the CPU without waiting for the GPU.
    pub fn capture_program(&self) -> PendingFrame {
        self.submit_readback(Output::Program, self.copy_encoder())
    }

    /// Fills the readback pools, so the first recorded frame does not wait for GPU memory.
    pub fn warm_readback(&self) -> Result<(), RenderError> {
        let mut frames: Vec<_> = (0..POOLED)
            .map(|_| self.submit_readback(Output::Program, self.copy_encoder()))
            .collect();
        frames.extend((0..POOLED).map_while(|_| self.submit_nv12()));
        let frames: Result<Vec<_>, _> = frames.into_iter().map(PendingFrame::resolve).collect();
        frames.map(drop)
    }

    fn readback_buffer(&self) -> wgpu::Buffer {
        let padded_row = (self.width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: u64::from(padded_row) * u64::from(self.height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        })
    }

    fn submit_readback(&self, output: Output, mut encoder: wgpu::CommandEncoder) -> PendingFrame {
        let buffer = self
            .program_readback
            .try_lock()
            .ok()
            .and_then(|mut pool| pool.pop())
            .unwrap_or_else(|| self.readback_buffer());
        let target = &self.target(output).texture;
        let row_bytes = self.width * 4;
        let padded_row = row_bytes.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row),
                    rows_per_image: None,
                },
            },
            target.size(),
        );
        self.map_submission(encoder, buffer, self.program_readback.clone(), row_bytes)
    }

    fn map_submission(
        &self,
        encoder: wgpu::CommandEncoder,
        buffer: wgpu::Buffer,
        pool: Pool,
        row_bytes: u32,
    ) -> PendingFrame {
        let submission = self.queue.submit([encoder.finish()]);
        let (tx, mapping) = mpsc::channel();
        buffer.map_async(wgpu::MapMode::Read, .., move |result| {
            let _ = tx.send(result.is_ok());
        });
        PendingFrame {
            device: self.device.clone(),
            submission,
            mapping,
            mapped: None,
            buffer,
            pool,
            row: row_bytes,
        }
    }

    fn copy_encoder(&self) -> wgpu::CommandEncoder {
        self.device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("readback"),
            })
    }
}

async fn open_gpu() -> Result<(wgpu::Device, wgpu::Queue), RenderError> {
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        })
        .await?;
    Ok(adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("mixora"),
            ..Default::default()
        })
        .await?)
}

fn check_size(device: &wgpu::Device, width: u32, height: u32) -> Result<(), RenderError> {
    let max = device.limits().max_texture_dimension_2d;
    if width == 0 || height == 0 || width > max || height > max {
        return Err(RenderError::InvalidSize { width, height });
    }
    Ok(())
}
