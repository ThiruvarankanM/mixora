use mixora_core::{InputId, Layer, Rect, Rgba, ScreenSource, Tally, Tile, View};
use mixora_media::Level;
use mixora_render::{Output, Piece, RenderError};

use crate::{Engine, title_items};

/// Holds the picture of the multiview's names and clocks. Never the id of an input.
pub(crate) const LABELS: InputId = InputId(u32::MAX);

const RED: Rgba = Rgba([230, 30, 30, 255]);
const GREEN: Rgba = Rgba([40, 200, 70, 255]);
const YELLOW: Rgba = Rgba([240, 200, 40, 255]);
const GREY: Rgba = Rgba([70, 70, 70, 255]);
/// Border widths, as fractions of the output height.
const TALLY_WIDTH: f32 = 0.006;
const PLAIN_WIDTH: f32 = 0.001;
/// Bottom of the meters.
const QUIET_DB: f32 = -60.0;
/// Where a meter's colours end.
const METER: [(f32, Rgba); 3] = [(-18.0, GREEN), (-6.0, YELLOW), (0.0, RED)];

impl Engine {
    /// Draws the screens that show something other than program or preview themselves.
    pub(crate) fn draw_screens(&mut self) -> Result<(), RenderError> {
        let screens = *self.show.screens();
        for (index, screen) in screens.iter().enumerate() {
            if screen.display.is_none() {
                continue;
            }
            self.renderer.add_screens();
            let output = Output::Screen(index);
            let inputs = self.show.inputs();
            match screen.source {
                ScreenSource::Program | ScreenSource::Preview => {}
                ScreenSource::Input { input } => {
                    let picture = self.show.input_composition(input);
                    self.renderer.render(output, &picture, inputs)?;
                }
                ScreenSource::Black => self.renderer.render_pieces(output, &[], inputs),
                ScreenSource::Multiview => {
                    self.write_labels();
                    let pieces = self.multiview_pieces();
                    self.renderer
                        .render_pieces(output, &pieces, self.show.inputs());
                }
            }
        }
        Ok(())
    }

    /// Paints the names and clocks again if they read differently than before.
    fn write_labels(&mut self) {
        let labels = self.show.multiview_text(self.time);
        if self.titles.get(&LABELS) == Some(&labels) {
            return;
        }
        let format = self.show.format();
        self.loader.paint(
            LABELS,
            title_items(labels.clone()),
            format.width,
            format.height,
        );
        self.titles.insert(LABELS, labels);
    }

    fn multiview_pieces(&self) -> Vec<Piece> {
        let tiles = self.show.multiview_tiles();
        let mut pieces: Vec<_> = tiles.iter().filter_map(|t| self.picture(t)).collect();
        pieces.push(Piece::Frame(LABELS));
        if let Some(audio) = &self.audio
            && !self.show.multiview().hide_meters
        {
            for tile in &tiles {
                let level = match tile.view {
                    View::Program => audio.master_level(),
                    View::Input { input } => audio.level(input.0),
                    _ => continue,
                };
                pieces.extend(meter(tile.area, level));
            }
        }
        let format = self.show.format();
        #[allow(clippy::cast_precision_loss)]
        let shape = format.height as f32 / format.width as f32;
        // Drawn last, so a neighbour's plain border never covers a live one.
        let mut ordered: Vec<_> = tiles.iter().collect();
        ordered.sort_by_key(|t| t.tally.is_some());
        for tile in ordered {
            let (width, color) = match tile.tally {
                Some(Tally::Program) => (TALLY_WIDTH, RED),
                Some(Tally::Preview) => (TALLY_WIDTH, GREEN),
                None => (PLAIN_WIDTH, GREY),
            };
            pieces.extend(border(tile.area, (width * shape, width), color));
        }
        pieces
    }

    fn picture(&self, tile: &Tile) -> Option<Piece> {
        match tile.view {
            View::Program => Some(Piece::Output(Output::Program, tile.area)),
            View::Preview => Some(Piece::Output(Output::Preview, tile.area)),
            View::Input { input } => Some(Piece::Input(Layer {
                transform: self.show.input(input)?.transform.within(tile.area),
                clip: tile.area,
                ..Layer::new(input)
            })),
            View::Clock | View::Empty => None,
        }
    }
}

fn border(area: Rect, (across, down): (f32, f32), color: Rgba) -> [Piece; 4] {
    [
        Rect {
            bottom: area.top + down,
            ..area
        },
        Rect {
            top: area.bottom - down,
            ..area
        },
        Rect {
            right: area.left + across,
            ..area
        },
        Rect {
            left: area.right - across,
            ..area
        },
    ]
    .map(|edge| Piece::Color(color, edge))
}

/// A bar along the right side of `area`, as high as the sound is loud.
fn meter(area: Rect, level: Level) -> impl Iterator<Item = Piece> {
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    let bottom = area.bottom - height * 0.15;
    let y = move |db: f32| bottom - height * 0.8 * (db - QUIET_DB) / -QUIET_DB;
    let mut from = QUIET_DB;
    METER.into_iter().filter_map(move |(limit, color)| {
        let to = level.peak_db.min(limit);
        let part = Rect {
            left: area.right - width * 0.05,
            top: y(to),
            right: area.right - width * 0.025,
            bottom: y(from),
        };
        let visible = to > from;
        from = limit;
        visible.then_some(Piece::Color(color, part))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heights(peak_db: f32) -> Vec<(Rgba, f32, f32)> {
        let level = Level {
            peak_db,
            rms_db: peak_db,
        };
        let round = |v: f32| (v * 1000.0).round() / 1000.0;
        meter(Rect::FULL, level)
            .map(|piece| match piece {
                Piece::Color(color, area) => (color, round(area.top), round(area.bottom)),
                other => panic!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn meters_grow_with_the_sound_and_change_color() {
        assert_eq!(heights(Level::FLOOR_DB), []);
        assert_eq!(heights(-30.0), [(GREEN, 0.45, 0.85)]);
        let loud = [(GREEN, 0.29, 0.85), (YELLOW, 0.13, 0.29), (RED, 0.05, 0.13)];
        assert_eq!(heights(3.0), loud);
    }
}
