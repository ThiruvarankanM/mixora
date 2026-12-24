use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use eframe::egui::{self, Color32, ColorImage, Pos2, Rect, Stroke, TextureHandle};
use mixora_engine::{Controller, LEVELS, Output, Scopes};

/// The shortest time between two looks at the picture.
const EVERY: Duration = Duration::from_millis(100);
const HISTOGRAM_HEIGHT: usize = 128;
// Added to the picture, so a trace on a line stays visible.
const LINES: Color32 = Color32::from_rgb_additive(70, 70, 78);
const NAMES: Color32 = Color32::from_rgb(170, 170, 178);
/// Where fully saturated colours sit at 75% brightness.
const TARGETS: [(&str, [f32; 3]); 6] = [
    ("R", [0.75, 0.0, 0.0]),
    ("M", [0.75, 0.0, 0.75]),
    ("B", [0.0, 0.0, 0.75]),
    ("C", [0.0, 0.75, 0.75]),
    ("G", [0.0, 0.75, 0.0]),
    ("Y", [0.75, 0.75, 0.0]),
];

struct Worker {
    asks: Sender<Output>,
    answer: Arc<Mutex<Option<Scopes>>>,
}

/// Waveform, vectorscope and histogram of a picture. They cost nothing while hidden.
pub struct Panel {
    output: Output,
    worker: Option<Worker>,
    waiting: bool,
    // Waveform, vectorscope and histogram.
    pictures: Option<[TextureHandle; 3]>,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            output: Output::Program,
            worker: None,
            waiting: false,
            pictures: None,
        }
    }
}

impl Panel {
    pub fn show(&mut self, ui: &mut egui::Ui, controller: impl FnOnce() -> Controller) {
        self.update(ui.ctx(), controller);
        ui.horizontal(|ui| {
            ui.label("Scopes of");
            ui.radio_value(&mut self.output, Output::Program, "Program");
            ui.radio_value(&mut self.output, Output::Preview, "Preview");
        });
        let Some([waveform, vectorscope, histogram]) = &self.pictures else {
            return;
        };
        let gap = ui.spacing().item_spacing.x;
        let area = ui.available_size();
        // The vectorscope is square, the others are half as wide again.
        let height = ((area.x - 2.0 * gap) / 4.0).min(area.y).max(1.0);
        let wide = egui::vec2(height * 1.5, height);
        ui.horizontal(|ui| {
            let (rect, painter) = plot(ui, waveform, "Waveform", wide);
            for quarter in 0..=4_u8 {
                let share = f32::from(quarter) / 4.0;
                let y = egui::lerp(rect.bottom()..=rect.top(), share);
                painter.hline(rect.x_range(), y, Stroke::new(1.0, LINES));
                if (1..4).contains(&quarter) {
                    name(
                        &painter,
                        egui::pos2(rect.left() + 2.0, y),
                        &format!("{}%", quarter * 25),
                    );
                }
            }
            let square = egui::Vec2::splat(height);
            let (rect, painter) = plot(ui, vectorscope, "Vectorscope", square);
            painter.hline(rect.x_range(), rect.center().y, Stroke::new(1.0, LINES));
            painter.vline(rect.center().x, rect.y_range(), Stroke::new(1.0, LINES));
            for (letter, rgb) in TARGETS {
                let at = place(rect, rgb);
                let around = Rect::from_center_size(at, egui::Vec2::splat(height * 0.05));
                let stroke = Stroke::new(1.0, LINES);
                painter.rect_stroke(around, 0.0, stroke, egui::StrokeKind::Middle);
                name(&painter, around.right_top(), letter);
            }
            plot(ui, histogram, "Histogram", wide);
        });
    }

    fn update(&mut self, ctx: &egui::Context, controller: impl FnOnce() -> Controller) {
        let worker = self
            .worker
            .get_or_insert_with(|| start(controller(), ctx.clone()));
        let answer = lock(&worker.answer).take();
        if let Some(scopes) = answer {
            self.waiting = false;
            let images = [waveform(&scopes), vectorscope(&scopes), histogram(&scopes)];
            let options = egui::TextureOptions::LINEAR;
            if let Some(pictures) = &mut self.pictures {
                for (picture, image) in pictures.iter_mut().zip(images) {
                    picture.set(image, options);
                }
            } else {
                self.pictures = Some(images.map(|i| ctx.load_texture("scope", i, options)));
            }
        }
        if !self.waiting {
            self.waiting = worker.asks.send(self.output).is_ok();
        }
    }
}

fn start(controller: Controller, ctx: egui::Context) -> Worker {
    let (asks, inbox) = mpsc::channel();
    let answer = Arc::default();
    let shared = Arc::clone(&answer);
    thread::Builder::new()
        .name("mixora-ui-scopes".into())
        .spawn(move || {
            for output in inbox {
                let Ok(scopes) = controller.scopes(output) else {
                    return;
                };
                *lock(&shared) = Some(scopes);
                ctx.request_repaint();
                thread::sleep(EVERY);
            }
        })
        .expect("spawning the scopes thread");
    Worker { asks, answer }
}

fn lock(answer: &Mutex<Option<Scopes>>) -> std::sync::MutexGuard<'_, Option<Scopes>> {
    answer.lock().unwrap_or_else(PoisonError::into_inner)
}

fn plot(
    ui: &mut egui::Ui,
    picture: &TextureHandle,
    name: &str,
    size: egui::Vec2,
) -> (Rect, egui::Painter) {
    let image = egui::Image::new((picture.id(), size)).alt_text(name);
    let rect = ui.add(image).on_hover_text(name).rect;
    (rect, ui.painter_at(rect))
}

fn name(painter: &egui::Painter, at: Pos2, text: &str) {
    let font = egui::FontId::proportional(10.0);
    painter.text(at, egui::Align2::LEFT_BOTTOM, text, font, NAMES);
}

/// Where a colour sits in the vectorscope, by BT.709.
fn place(rect: Rect, [r, g, b]: [f32; 3]) -> Pos2 {
    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let (cb, cr) = ((b - luma) / 1.8556, (r - luma) / 1.5748);
    rect.center() + egui::vec2(cb, -cr) * rect.size()
}

/// How bright a point and those around it are. Rare colours stay visible next to common ones,
/// and small ones do not vanish when the picture is drawn smaller.
fn glow(counts: &[Vec<u32>], x: usize, y: usize) -> f32 {
    let around = |at: usize, end: usize| at.saturating_sub(1)..(at + 3).min(end);
    let near = counts[around(x, counts.len())].iter();
    let most = near.flat_map(|row| &row[around(y, LEVELS)]).max();
    #[allow(clippy::cast_precision_loss)]
    let most = most.copied().unwrap_or(0) as f32;
    (most.ln_1p() / 4.0).min(1.0)
}

fn draw([width, height]: [usize; 2], color: impl Fn(usize, usize) -> Color32) -> ColorImage {
    let rows = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
    let pixels = rows.map(|(x, y)| color(x, y)).collect();
    ColorImage::new([width, height], pixels)
}

fn waveform(scopes: &Scopes) -> ColorImage {
    draw([scopes.waveform.len() / 2, LEVELS / 2], |x, y| {
        let light = glow(&scopes.waveform, 2 * x, LEVELS - 2 - 2 * y);
        shade([0.55, 1.0, 0.65].map(|part| part * light))
    })
}

fn vectorscope(scopes: &Scopes) -> ColorImage {
    draw([LEVELS / 2; 2], |x, y| {
        let (column, row) = (2 * x, LEVELS - 2 - 2 * y);
        let light = glow(&scopes.vectorscope, row, column);
        let [cb, cr] = [column, row].map(|at| level(at) - 0.5);
        let tint = [1.5748 * cr, -0.1873 * cb - 0.4681 * cr, 1.8556 * cb];
        shade(tint.map(|part| (0.6 + part) * light))
    })
}

fn histogram(scopes: &Scopes) -> ColorImage {
    let [_, colors @ ..] = &scopes.histogram;
    // Black and white bars must not flatten everything between them.
    let inner = colors.iter().flat_map(|counts| &counts[1..LEVELS - 1]);
    let most = inner.copied().max().unwrap_or(0).max(1);
    draw([LEVELS, HISTOGRAM_HEIGHT], |x, y| {
        let height = level(y * (LEVELS - 1) / (HISTOGRAM_HEIGHT - 1));
        shade(std::array::from_fn(|color| {
            let count = f64::from(colors[color][x]) / f64::from(most);
            if count.sqrt() > f64::from(1.0 - height) {
                0.85
            } else {
                0.0
            }
        }))
    })
}

fn level(at: usize) -> f32 {
    f32::from(u8::try_from(at).unwrap_or(u8::MAX)) / 255.0
}

fn shade(parts: [f32; 3]) -> Color32 {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let [r, g, b] = parts.map(|part| (part * 255.0) as u8);
    Color32::from_rgb(r, g, b)
}
