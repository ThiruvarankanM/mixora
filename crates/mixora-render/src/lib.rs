//! GPU compositor: turns a [`Composition`] into pixels with wgpu.
//!
//! Runs headless (no window) on Metal, DX12 or Vulkan. Output is RGBA8.

mod custom;
mod gpu;
mod layer;
mod nv12;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, mpsc};

use mixora_core::{
    Blend, ColorCorrection, Composition, Input, InputId, InputSource, Key, Layer, Motion, Rect,
    Rgba, Room, Screen, TestPattern, Transform, TransitionKind, VirtualSet,
};
use thiserror::Error;

pub use custom::{Blender, Compiler};
use gpu::{FORMAT, FrameTexture, Pipeline, Shading};
use layer::{Fill, LAYER_SIZE};

/// Room for this many layers in a frame at first. It grows when more are drawn.
const INITIAL_LAYERS: u64 = 64;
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
    #[error("GPU poll failed: {0}")]
    Poll(#[from] wgpu::PollError),
    #[error("mapping a texture upload buffer failed")]
    Upload,
    #[error("reading the frame back failed")]
    Readback,
}

/// The images the renderer keeps: what is on air, what is cued next and the screens' own pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    Program,
    Preview,
    /// Counted from zero. Needs [`Renderer::add_screens`].
    Screen(usize),
}

impl Output {
    fn index(self) -> usize {
        match self {
            Self::Program => 0,
            Self::Preview => 1,
            Self::Screen(screen) => 2 + screen,
        }
    }
}

/// One part of a picture put together by [`Renderer::render_pieces`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Piece {
    Color(Rgba, Rect),
    /// Another output, scaled to the area.
    Output(Output, Rect),
    Input(Layer),
    /// The frame uploaded under this id, over the whole output.
    Frame(InputId),
}

/// Items of a title that move together, cut out of its picture.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub motion: Motion,
    pub run: Option<Run>,
    /// Where its top-left corner belongs in the output, in pixels. If it runs, `left` is
    /// where it belongs in the line.
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// A line that keeps running right to left through an area. All in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Run {
    pub left: f32,
    pub right: f32,
    /// Pixels a second.
    pub speed: f32,
    /// How far behind the start of the line it starts again.
    pub length: f32,
}

impl Run {
    /// Where each line in view starts after this many milliseconds. It stands still
    /// at the left without a time.
    #[allow(clippy::cast_possible_truncation)]
    fn starts(self, ran: Option<f64>) -> impl Iterator<Item = f32> {
        let length = f64::from(self.length.max(1.0));
        let left = f64::from(self.left);
        let first = ran.map_or(left, |ms| {
            let start = f64::from(self.right) - f64::from(self.speed) * ms / 1000.0;
            if start + length > left {
                start
            } else {
                left - (left - start) % length
            }
        });
        std::iter::successors(Some(first), move |start| Some(start + length))
            .map(|start| start as f32)
            .take_while(move |start| *start < self.right)
    }
}

#[derive(Debug)]
struct PartTexture {
    motion: Motion,
    run: Option<Run>,
    left: i32,
    top: i32,
    frame: FrameTexture,
}

#[derive(Debug)]
struct Target {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
}

impl Target {
    fn new(
        device: &wgpu::Device,
        pipeline: &Pipeline,
        label: &str,
        (width, height): (u32, u32),
    ) -> Self {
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
        let bind_group = pipeline.bind(device, &view);
        Self {
            texture,
            view,
            bind_group,
        }
    }
}

/// Values for every layer of a frame, across all its passes.
#[derive(Debug)]
struct LayerBuffer {
    buffer: wgpu::Buffer,
    group: wgpu::BindGroup,
}

impl LayerBuffer {
    fn new(device: &wgpu::Device, pipeline: &Pipeline, stride: u64, count: u64) -> Self {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("layers"),
            size: stride * count,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("layer"),
            layout: &pipeline.layer_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &buffer,
                    offset: 0,
                    size: std::num::NonZeroU64::new(LAYER_SIZE as u64),
                }),
            }],
        });
        Self { buffer, group }
    }
}

/// The texture a quad samples.
#[derive(Clone, Copy)]
enum Picture {
    Blank,
    Frame(InputId),
    Group(InputId),
    /// A group before its effect.
    Raw(InputId),
    Part(InputId, usize),
    Output(Output),
    /// Both shots of a custom transition.
    Shots,
}

/// Where a pass draws.
#[derive(Clone, Copy)]
enum Place {
    Group(InputId),
    Raw(InputId),
    Shot(usize),
    Output,
}

/// One quad of a pass.
struct Draw {
    picture: Picture,
    pipeline: wgpu::RenderPipeline,
    values: [u8; LAYER_SIZE],
}

type Pool = Arc<Mutex<Vec<wgpu::Buffer>>>;

/// Buffers one recording reads its frames through, kept for reuse.
#[derive(Debug, Clone, Default)]
pub struct Readback(Pool);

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
    layers: LayerBuffer,
    layer_stride: u64,
    // Bound for layers without a texture; the shader always samples one.
    blank: FrameTexture,
    frames: HashMap<InputId, FrameTexture>,
    /// Titles whose items move, from back to front.
    parts: HashMap<InputId, Vec<PartTexture>>,
    /// Inputs made of several pictures, drawn before they are placed.
    groups: HashMap<InputId, Target>,
    effects: HashMap<InputId, Blender>,
    /// Pictures of inputs with an effect, before it.
    raw: HashMap<InputId, Target>,
    /// What moving effects go by.
    seconds: f32,
    uploads: wgpu::util::StagingBelt,
    upload_commands: Option<wgpu::CommandEncoder>,
    program_readback: Pool,
    small: Vec<(Target, Pool)>,
    /// Where inputs are drawn one after the other to be recorded.
    single: Option<Target>,
    nv12: Option<nv12::Converter>,
    blenders: HashMap<u8, Blender>,
    /// What a custom transition goes from and to.
    shots: Option<[Target; 2]>,
    /// By `Output::index`.
    targets: Vec<Target>,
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
        let layers = LayerBuffer::new(&device, &pipeline, layer_stride, INITIAL_LAYERS);
        let blank = FrameTexture::new(&device, &pipeline, 1, 1);
        blank.write(&queue, &[0, 0, 0, 0]);
        let targets = ["program", "preview"]
            .map(|label| Target::new(&device, &pipeline, label, (width, height)))
            .into();

        let chunk_size = (u64::from(width) * u64::from(height) * 4).min(8 * 1024 * 1024);
        Ok(Self {
            uploads: wgpu::util::StagingBelt::new(device.clone(), chunk_size),
            upload_commands: None,
            device,
            queue,
            pipeline,
            layers,
            layer_stride,
            blank,
            frames: HashMap::new(),
            parts: HashMap::new(),
            groups: HashMap::new(),
            effects: HashMap::new(),
            raw: HashMap::new(),
            seconds: 0.0,
            program_readback: Pool::default(),
            small: Vec::new(),
            single: None,
            nv12: None,
            blenders: HashMap::new(),
            shots: None,
            targets,
            width,
            height,
        })
    }

    /// Allocates a picture for every screen.
    pub fn add_screens(&mut self) {
        self.targets.resize_with(2 + Screen::COUNT, || {
            let size = (self.width, self.height);
            Target::new(&self.device, &self.pipeline, "screen", size)
        });
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn compiler(&self) -> Compiler {
        self.pipeline.compiler.clone()
    }

    /// Custom transitions without a blender are drawn as a fade.
    pub fn set_blender(&mut self, slot: u8, blender: Option<Blender>) {
        match blender {
            Some(blender) => self.blenders.insert(slot, blender),
            None => self.blenders.remove(&slot),
        };
    }

    /// Inputs without a ready effect are drawn as they are.
    pub fn set_effect(&mut self, input: InputId, effect: Option<Blender>) {
        match effect {
            Some(effect) => self.effects.insert(input, effect),
            None => self.effects.remove(&input),
        };
    }

    pub fn set_seconds(&mut self, seconds: f32) {
        self.seconds = seconds;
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
        check_length(width, height, rgba)?;
        self.parts.remove(&input);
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
        self.parts.remove(&input);
    }

    /// Uploads a title whose items move. They are drawn instead of the input's frame.
    pub fn set_parts(&mut self, input: InputId, parts: &[Part]) -> Result<(), RenderError> {
        for part in parts {
            check_size(&self.device, part.width, part.height)?;
            check_length(part.width, part.height, &part.rgba)?;
        }
        let textures = parts.iter().map(|part| {
            let (width, height) = (part.width, part.height);
            let frame = FrameTexture::new(&self.device, &self.pipeline, width, height);
            frame.write(&self.queue, &part.rgba);
            PartTexture {
                motion: part.motion,
                run: part.run,
                left: part.left,
                top: part.top,
                frame,
            }
        });
        let textures = textures.collect();
        self.parts.insert(input, textures);
        self.frames.remove(&input);
        Ok(())
    }

    fn is_group(&self, input: &Input) -> bool {
        !input.layers.is_empty()
            || input.source.mix().is_some()
            || input.source.virtual_set().is_some()
            || self.parts.contains_key(&input.id)
            || self.has_effect(input)
    }

    fn has_effect(&self, input: &Input) -> bool {
        input.effect.is_some() && self.effects.contains_key(&input.id)
    }

    /// The pass that turns the raw picture of `input` into the finished one.
    fn affected(&self, input: &Input) -> Option<Draw> {
        let amount = input.effect.as_ref()?.amount;
        let effect = self.effects.get(&input.id)?;
        let layer = Layer {
            opacity: amount,
            ..Layer::new(input.id)
        };
        // The time goes where a colour correction would.
        let time = ColorCorrection {
            brightness: self.seconds,
            ..ColorCorrection::NEUTRAL
        };
        Some(Draw {
            picture: Picture::Raw(input.id),
            pipeline: effect.0.clone(),
            ..self.quad(&layer, (time, Key::None), Fill::Group)
        })
    }

    fn groups_of<'a>(
        &self,
        shown: impl Iterator<Item = InputId>,
        inputs: &'a [Input],
    ) -> Vec<&'a Input> {
        let mut groups = Vec::new();
        for id in shown {
            self.collect_groups(id, inputs, &mut groups);
        }
        groups
    }

    /// Collects the inputs made of several pictures that `id` shows, each after the ones
    /// inside it. The show model does not allow loops.
    fn collect_groups<'a>(&self, id: InputId, inputs: &'a [Input], found: &mut Vec<&'a Input>) {
        if found.iter().any(|i| i.id == id) {
            return;
        }
        if let Some(input) = inputs.iter().find(|i| i.id == id)
            && self.is_group(input)
        {
            let mixed = input.source.mix().map(|mix| mix.layers(inputs));
            let mixed = mixed.into_iter().flatten().map(|l| l.input);
            for inner in mixed.chain(input.layers.iter().map(|l| l.input)) {
                self.collect_groups(inner, inputs, found);
            }
            found.push(input);
        }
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
            | InputSource::Pdf { .. }
            | InputSource::Video { .. }
            | InputSource::Playlist { .. }
            | InputSource::ImageSequence { .. }
            | InputSource::Title { .. }
            | InputSource::Browser { .. }
            | InputSource::Graphic { .. }
            | InputSource::Stream { .. }
            | InputSource::Camera { .. }
            | InputSource::Screen { .. }
            | InputSource::Window { .. }
            | InputSource::Guest { .. }
            | InputSource::Mix { .. }
            | InputSource::VirtualSet { .. }
            | InputSource::Replay { .. }
            | InputSource::Audio { .. }
            | InputSource::AudioDevice { .. } => None,
        }
    }

    fn shot(&self, index: usize) -> &Target {
        &self.shots.as_ref().expect("made before it is drawn")[index]
    }

    fn target(&self, output: Output) -> &Target {
        &self.targets[output.index()]
    }

    /// The `output` texture, for sampling on this renderer's device. RGBA8, sRGB encoded.
    pub fn output_view(&self, output: Output) -> &wgpu::TextureView {
        &self.target(output).view
    }

    /// Draws `composition` into `output` over black. Layers whose input is unknown, or has no frame yet, are skipped.
    /// Returns once the work is queued; call [`Renderer::wait`] to block until it is done.
    pub fn render(&mut self, output: Output, composition: &Composition, inputs: &[Input]) {
        let view = self.output_view(output).clone();
        let encoder = self.draw(&view, composition, inputs);
        self.queue.submit([encoder.finish()]);
    }

    /// Draws `pieces` into `output` over black, from the bottom up. Skips what has no picture yet.
    pub fn render_pieces(&mut self, output: Output, pieces: &[Piece], inputs: &[Input]) {
        let view = self.output_view(output).clone();
        let encoder = self.draw_pieces(&view, pieces, inputs);
        self.queue.submit([encoder.finish()]);
    }

    fn draw_pieces(
        &mut self,
        view: &wgpu::TextureView,
        pieces: &[Piece],
        inputs: &[Input],
    ) -> wgpu::CommandEncoder {
        let shown = pieces.iter().filter_map(|piece| match piece {
            Piece::Input(layer) => Some(layer.input),
            _ => None,
        });
        let groups = self.groups_of(shown, inputs);
        self.prepare_groups(&groups, inputs);
        let draws = pieces.iter().filter_map(|p| self.piece(p, inputs));
        let draws = draws.collect();
        self.encode(view, &groups, draws, inputs, &Composition::default())
    }

    /// Submit the Program pass and its readback together on headless outputs.
    pub fn render_program_frame(
        &mut self,
        composition: &Composition,
        inputs: &[Input],
    ) -> Result<ProgramFrame, RenderError> {
        self.submit_program(composition, inputs).resolve()
    }

    /// Queue a readback without synchronizing the CPU with the GPU.
    pub fn submit_program(&mut self, composition: &Composition, inputs: &[Input]) -> PendingFrame {
        let view = self.output_view(Output::Program).clone();
        let encoder = self.draw(&view, composition, inputs);
        self.submit_readback(Output::Program, encoder)
    }

    /// Draws a picture that is on no output and starts copying it to the CPU.
    pub fn submit_input(
        &mut self,
        composition: &Composition,
        inputs: &[Input],
        readback: &Readback,
    ) -> PendingFrame {
        self.submit_single(readback, |renderer, view| {
            renderer.draw(view, composition, inputs)
        })
    }

    /// Like [`Renderer::render_pieces`], for a picture that is on no output.
    pub fn submit_pieces(
        &mut self,
        pieces: &[Piece],
        inputs: &[Input],
        readback: &Readback,
    ) -> PendingFrame {
        self.submit_single(readback, |renderer, view| {
            renderer.draw_pieces(view, pieces, inputs)
        })
    }

    fn submit_single(
        &mut self,
        Readback(pool): &Readback,
        draw: impl FnOnce(&mut Self, &wgpu::TextureView) -> wgpu::CommandEncoder,
    ) -> PendingFrame {
        let size = (self.width, self.height);
        let target = self
            .single
            .take()
            .unwrap_or_else(|| Target::new(&self.device, &self.pipeline, "single", size));
        let encoder = draw(self, &target.view);
        let pending = self.read_back(&target.texture, pool, encoder);
        self.single = Some(target);
        pending
    }

    fn draw(
        &mut self,
        view: &wgpu::TextureView,
        composition: &Composition,
        inputs: &[Input],
    ) -> wgpu::CommandEncoder {
        let groups = self.groups_of(composition.inputs(), inputs);
        self.prepare_groups(&groups, inputs);
        let mut draws = self.blend(composition, inputs);
        let layers = composition.layers.iter();
        draws.extend(layers.filter_map(|l| self.place(l, inputs)));
        self.encode(view, &groups, draws, inputs, composition)
    }

    /// The transition below the layers of `composition`.
    fn blend(&mut self, composition: &Composition, inputs: &[Input]) -> Vec<Draw> {
        let Some(blend) = composition.blend else {
            return Vec::new();
        };
        let Some(blender) = self.blenders.get(&blend.slot) else {
            let layers = TransitionKind::Fade.layers(blend.from, blend.to, blend.progress);
            let draws = layers.iter().filter_map(|l| self.place(l, inputs));
            return draws.collect();
        };
        let size = (self.width, self.height);
        self.shots.get_or_insert_with(|| {
            ["from", "to"].map(|label| Target::new(&self.device, &self.pipeline, label, size))
        });
        let layer = Layer {
            opacity: blend.progress,
            ..Layer::new(blend.to.input)
        };
        let look = (ColorCorrection::NEUTRAL, Key::None);
        vec![Draw {
            picture: Picture::Shots,
            pipeline: blender.0.clone(),
            ..self.quad(&layer, look, Fill::Group)
        }]
    }

    /// The passes that draw both shots of a custom transition.
    fn shots(&self, composition: &Composition, inputs: &[Input]) -> Vec<(Place, Vec<Draw>)> {
        let ready = |blend: &Blend| self.blenders.contains_key(&blend.slot);
        let Some(blend) = composition.blend.filter(ready) else {
            return Vec::new();
        };
        let shots = [blend.from, Some(blend.to)].into_iter().enumerate();
        shots
            .map(|(index, layer)| {
                let draw = layer.and_then(|l| self.place(&l, inputs));
                (Place::Shot(index), draw.into_iter().collect())
            })
            .collect()
    }

    fn encode(
        &mut self,
        output: &wgpu::TextureView,
        groups: &[&Input],
        draws: Vec<Draw>,
        inputs: &[Input],
        composition: &Composition,
    ) -> wgpu::CommandEncoder {
        let mut passes: Vec<(Place, Vec<Draw>)> = Vec::new();
        for input in groups {
            let inside = self.inside(input, inputs, composition);
            if let Some(affected) = self.affected(input) {
                passes.push((Place::Raw(input.id), inside));
                passes.push((Place::Group(input.id), vec![affected]));
            } else {
                passes.push((Place::Group(input.id), inside));
            }
        }
        passes.extend(self.shots(composition, inputs));
        passes.push((Place::Output, draws));
        self.write_layers(passes.iter().flat_map(|(_, draws)| draws));

        let mut encoder = if let Some(uploads) = self.upload_commands.take() {
            self.uploads.finish_and_recall_on_submit(&uploads);
            uploads
        } else {
            self.device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("frame"),
                })
        };
        let mut offset = 0;
        for (place, draws) in &passes {
            let (view, clear) = match place {
                Place::Group(id) => (&self.groups[id].view, wgpu::Color::TRANSPARENT),
                Place::Raw(id) => (&self.raw[id].view, wgpu::Color::TRANSPARENT),
                Place::Shot(index) => (&self.shot(*index).view, wgpu::Color::BLACK),
                Place::Output => (output, wgpu::Color::BLACK),
            };
            self.run_pass(&mut encoder, view, clear, draws, &mut offset);
        }
        encoder
    }

    /// Makes room for the pictures of `groups` and frees those no longer needed.
    fn prepare_groups(&mut self, groups: &[&Input], inputs: &[Input]) {
        let mut kept = std::mem::take(&mut self.groups);
        kept.retain(|id, _| inputs.iter().any(|i| i.id == *id && self.is_group(i)));
        self.groups = kept;
        let mut raw = std::mem::take(&mut self.raw);
        raw.retain(|id, _| inputs.iter().any(|i| i.id == *id && self.has_effect(i)));
        self.raw = raw;
        for input in groups {
            if self.has_effect(input) {
                self.raw.entry(input.id).or_insert_with(|| {
                    let size = (self.width, self.height);
                    Target::new(&self.device, &self.pipeline, "raw", size)
                });
            }
            self.groups.entry(input.id).or_insert_with(|| {
                let size = (self.width, self.height);
                Target::new(&self.device, &self.pipeline, "group", size)
            });
        }
    }

    fn write_layers<'a>(&mut self, draws: impl Iterator<Item = &'a Draw>) {
        let stride = usize::try_from(self.layer_stride).expect("stride fits in usize");
        let mut staging = Vec::new();
        for draw in draws {
            staging.extend_from_slice(&draw.values);
            staging.resize(staging.len().next_multiple_of(stride), 0);
        }
        if staging.is_empty() {
            return;
        }
        if staging.len() as u64 > self.layers.buffer.size() {
            let count = (staging.len() / stride).next_power_of_two() as u64;
            self.layers = LayerBuffer::new(&self.device, &self.pipeline, self.layer_stride, count);
        }
        self.queue.write_buffer(&self.layers.buffer, 0, &staging);
    }

    /// A virtual set as its camera sees it.
    fn furnished(&self, set: VirtualSet, input: &Input, inputs: &[Input]) -> Vec<Draw> {
        let camera = input.transform;
        let scenery = |shading| Draw {
            picture: Picture::Blank,
            pipeline: self.pipeline.drawing(shading, false).clone(),
            values: layer::pack_room(set, camera, (self.width, self.height)),
        };
        let layers = |near: bool| {
            let layers = input.layers.iter();
            let layers = layers.filter(move |l| (l.distance < VirtualSet::DESK) == near);
            layers.filter_map(move |l| {
                let layer = Layer {
                    transform: l.transform.seen_by(camera, l.distance)?,
                    ..Layer::new(l.input)
                };
                self.place(&layer, inputs)
            })
        };
        let room = (set.room != Room::Empty).then(|| scenery(Shading::Room));
        let desk = set.desk.then(|| scenery(Shading::Desk));
        let behind = room.into_iter().chain(layers(false));
        behind.chain(desk).chain(layers(true)).collect()
    }

    /// The input's own picture with its layers on top.
    fn inside(&self, input: &Input, inputs: &[Input], composition: &Composition) -> Vec<Draw> {
        if let Some(set) = input.source.virtual_set() {
            return self.furnished(set, input, inputs);
        }
        let mut draws = if let Some(parts) = self.parts.get(&input.id) {
            let time = composition.moving.iter().find(|(id, _)| *id == input.id);
            let time = time.map_or(f32::INFINITY, |(_, time)| *time);
            let ran = composition.running.iter().find(|(id, _)| *id == input.id);
            self.moved(input, parts, time, ran.map(|(_, ms)| *ms))
        } else if let Some(mix) = input.source.mix() {
            let layers = mix.layers(inputs);
            layers
                .iter()
                .filter_map(|l| self.place(l, inputs))
                .collect()
        } else {
            let own = self.picture(&Layer::new(input.id), input);
            own.into_iter().collect()
        };
        let layers = input.layers.iter().filter_map(|l| {
            let layer = Layer {
                transform: l.transform,
                ..Layer::new(l.input)
            };
            self.place(&layer, inputs)
        });
        draws.extend(layers);
        draws
    }

    /// The parts of a title as they are `time` milliseconds after it came on, with lines
    /// that have been running for `ran` milliseconds.
    #[allow(clippy::cast_precision_loss)]
    fn moved(
        &self,
        input: &Input,
        parts: &[PartTexture],
        time: f32,
        ran: Option<f64>,
    ) -> Vec<Draw> {
        let (output_width, output_height) = (self.width as f32, self.height as f32);
        let mut draws = Vec::new();
        for (index, part) in parts.iter().enumerate() {
            let (width, height) = part.frame.size();
            let offset = part.left as f32;
            let (left, right) = part
                .run
                .map_or((offset, offset + width as f32), |run| (run.left, run.right));
            let area = Rect {
                left: left / output_width,
                top: part.top as f32 / output_height,
                right: right / output_width,
                bottom: (part.top as f32 + height as f32) / output_height,
            };
            let Some(step) = part.motion.step(time, area) else {
                continue;
            };
            let mut clip = step.clip;
            let places: Vec<f32> = if let Some(run) = part.run {
                clip.left = clip.left.max(area.left + step.x);
                clip.right = clip.right.min(area.right + step.x);
                let places = run.starts(ran).map(|start| start + offset);
                places
                    .filter(|x| x + width as f32 > left && *x < right)
                    .collect()
            } else {
                vec![left]
            };
            for x in places {
                let layer = Layer {
                    opacity: step.opacity,
                    transform: Transform {
                        x: (x + width as f32 / 2.0) / output_width - 0.5 + step.x,
                        y: f32::midpoint(area.top, area.bottom) - 0.5 + step.y,
                        ..Transform::IDENTITY
                    },
                    clip,
                    ..Layer::new(input.id)
                };
                let look = (input.color, input.key);
                draws.push(Draw {
                    picture: Picture::Part(input.id, index),
                    ..self.quad(&layer, look, Fill::Part { width, height })
                });
            }
        }
        draws
    }

    fn place(&self, layer: &Layer, inputs: &[Input]) -> Option<Draw> {
        let input = inputs.iter().find(|i| i.id == layer.input)?;
        if !self.is_group(input) {
            return self.picture(layer, input);
        }
        let look = (ColorCorrection::NEUTRAL, Key::None);
        Some(self.quad(layer, look, Fill::Group))
    }

    fn piece(&self, piece: &Piece, inputs: &[Input]) -> Option<Draw> {
        let look = (ColorCorrection::NEUTRAL, Key::None);
        // No input is involved, but every quad is a layer.
        let nothing = Layer::new(InputId(0));
        match *piece {
            Piece::Color(color, area) => {
                let layer = Layer {
                    transform: Transform {
                        crop: area,
                        ..Transform::IDENTITY
                    },
                    ..nothing
                };
                Some(self.quad(&layer, look, Fill::Color(color)))
            }
            Piece::Output(output, area) => {
                let layer = Layer {
                    transform: Transform::IDENTITY.within(area),
                    ..nothing
                };
                Some(Draw {
                    picture: Picture::Output(output),
                    ..self.quad(&layer, look, Fill::Group)
                })
            }
            Piece::Input(layer) => self.place(&layer, inputs),
            Piece::Frame(id) => {
                let (width, height) = self.frames.get(&id)?.size();
                Some(self.quad(&Layer::new(id), look, Fill::Texture { width, height }))
            }
        }
    }

    fn picture(&self, layer: &Layer, input: &Input) -> Option<Draw> {
        Some(self.quad(layer, (input.color, input.key), self.fill(input)?))
    }

    fn quad(&self, layer: &Layer, (color, key): (ColorCorrection, Key), fill: Fill) -> Draw {
        let shading = if fill == Fill::Group {
            Shading::Group
        } else if key != Key::None || color != ColorCorrection::NEUTRAL {
            Shading::Look
        } else {
            Shading::Plain
        };
        Draw {
            picture: if fill == Fill::Group {
                Picture::Group(layer.input)
            } else {
                Picture::Frame(layer.input)
            },
            pipeline: self.pipeline.drawing(shading, layer.add).clone(),
            values: layer::pack(layer, color, key, fill, (self.width, self.height)),
        }
    }

    fn run_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        clear: wgpu::Color,
        draws: &[Draw],
        offset: &mut u64,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("composite"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        for draw in draws {
            let picture = match draw.picture {
                Picture::Blank => &self.blank.bind_group,
                Picture::Frame(id) => &self.frames.get(&id).unwrap_or(&self.blank).bind_group,
                Picture::Group(id) => &self.groups[&id].bind_group,
                Picture::Raw(id) => &self.raw[&id].bind_group,
                Picture::Part(id, index) => &self.parts[&id][index].frame.bind_group,
                Picture::Output(output) => &self.target(output).bind_group,
                Picture::Shots => {
                    pass.set_bind_group(2, &self.shot(1).bind_group, &[]);
                    &self.shot(0).bind_group
                }
            };
            let start = u32::try_from(*offset).expect("layer buffer is smaller than 4 GiB");
            pass.set_pipeline(&draw.pipeline);
            pass.set_bind_group(0, &self.layers.group, &[start]);
            pass.set_bind_group(1, picture, &[]);
            pass.draw(0..4, 0..1);
            *offset += self.layer_stride;
        }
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

    /// Starts copying the last frame rendered into `output`.
    pub fn capture(&self, output: Output, Readback(pool): &Readback) -> PendingFrame {
        self.read_back(&self.target(output).texture, pool, self.copy_encoder())
    }

    /// Starts copying the last frame rendered into `output`, stretched to `width` x `height`.
    pub fn submit_small(&mut self, output: Output, width: u32, height: u32) -> PendingFrame {
        let size = (width, height);
        let layer = Layer::new(InputId(0));
        let look = (ColorCorrection::NEUTRAL, Key::None);
        let draws = [Draw {
            picture: Picture::Output(output),
            values: layer::pack(&layer, look.0, look.1, Fill::Group, size),
            ..self.quad(&layer, look, Fill::Group)
        }];
        self.write_layers(draws.iter());
        let same = |(target, _): &(Target, Pool)| {
            (target.texture.width(), target.texture.height()) == size
        };
        let index = self.small.iter().position(same).unwrap_or_else(|| {
            let target = Target::new(&self.device, &self.pipeline, "small", size);
            self.small.push((target, Pool::default()));
            self.small.len() - 1
        });
        let (target, pool) = &self.small[index];
        let mut encoder = self.copy_encoder();
        let black = wgpu::Color::BLACK;
        self.run_pass(&mut encoder, &target.view, black, &draws, &mut 0);
        self.read_back(&target.texture, pool, encoder)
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

    fn submit_readback(&self, output: Output, encoder: wgpu::CommandEncoder) -> PendingFrame {
        let texture = &self.target(output).texture;
        self.read_back(texture, &self.program_readback, encoder)
    }

    fn read_back(
        &self,
        texture: &wgpu::Texture,
        pool: &Pool,
        mut encoder: wgpu::CommandEncoder,
    ) -> PendingFrame {
        let row_bytes = texture.width() * 4;
        let padded_row = row_bytes.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let recycled = pool.try_lock().ok().and_then(|mut pool| pool.pop());
        let buffer = recycled.unwrap_or_else(|| {
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("readback"),
                size: u64::from(padded_row) * u64::from(texture.height()),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            })
        });
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row),
                    rows_per_image: None,
                },
            },
            texture.size(),
        );
        self.map_submission(encoder, buffer, pool.clone(), row_bytes)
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

fn check_length(width: u32, height: u32, rgba: &[u8]) -> Result<(), RenderError> {
    let expected = width as usize * height as usize * 4;
    let actual = rgba.len();
    if actual == expected {
        Ok(())
    } else {
        Err(RenderError::FrameLength { expected, actual })
    }
}

fn check_size(device: &wgpu::Device, width: u32, height: u32) -> Result<(), RenderError> {
    let max = device.limits().max_texture_dimension_2d;
    if width == 0 || height == 0 || width > max || height > max {
        return Err(RenderError::InvalidSize { width, height });
    }
    Ok(())
}
