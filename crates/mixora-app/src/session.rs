use std::error::Error;
use std::sync::Arc;

use eframe::egui;
use eframe::egui_wgpu::RenderState;
use eframe::wgpu;
use mixora_core::{Screen, Show};
use mixora_engine::{AudioMixer, Engine, EngineHandle};
use mixora_render::{Output, Renderer};

use crate::link::Link;

/// A running show: its engine, the link to it and the UI textures of its outputs.
#[derive(Debug)]
pub struct Session {
    pub link: Link,
    pub program: egui::TextureId,
    pub preview: egui::TextureId,
    pub screens: [egui::TextureId; Screen::COUNT],
    pub aspect: f32,
    // Dropping the handle stops the engine.
    engine: EngineHandle,
}

impl Session {
    pub fn start(
        gpu: &RenderState,
        ctx: &egui::Context,
        show: Show,
    ) -> Result<Self, Box<dyn Error + Send + Sync>> {
        gpu.device
            .on_uncaptured_error(Arc::new(|error| on_gpu_error(&error)));
        let format = show.format();
        let mut renderer = Renderer::with_device(
            gpu.device.clone(),
            gpu.queue.clone(),
            format.width,
            format.height,
        )?;
        renderer.add_screens();
        let (program, preview, screens) = {
            let mut ui_renderer = gpu.renderer.write();
            let mut register = |output| {
                ui_renderer.register_native_texture(
                    &gpu.device,
                    renderer.output_view(output),
                    wgpu::FilterMode::Linear,
                )
            };
            (
                register(Output::Program),
                register(Output::Preview),
                std::array::from_fn(|index| register(Output::Screen(index))),
            )
        };
        let audio = AudioMixer::new(true)
            .inspect_err(|e| eprintln!("audio is off: {e}"))
            .ok();
        let engine = Engine::with_parts(show, renderer, audio)?.start();
        let link = Link::start(engine.controller(), ctx.clone())?;
        #[allow(clippy::cast_precision_loss)]
        let aspect = format.width as f32 / format.height as f32;
        Ok(Self {
            link,
            program,
            preview,
            screens,
            aspect,
            engine,
        })
    }

    pub fn controller(&self) -> mixora_engine::Controller {
        self.engine.controller()
    }

    /// Stops the engine and releases the UI textures.
    pub fn close(self, gpu: &RenderState) {
        let mut ui_renderer = gpu.renderer.write();
        for texture in [self.program, self.preview].iter().chain(&self.screens) {
            ui_renderer.free_texture(texture);
        }
    }
}

// The engine submits from its own thread, so reconfiguring the window can fail while
// the GPU is busy; the next frame retries it.
fn on_gpu_error(error: &wgpu::Error) {
    let text = error.to_string();
    if text.contains("reconfiguring the Surface")
        || text.contains("not configured for presentation")
    {
        return;
    }
    panic!("wgpu error: {text}");
}
