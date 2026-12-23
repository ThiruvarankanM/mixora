use std::thread;
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::composite::{ConnectionExt as _, Redirect};
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xfixes::{ConnectionExt as _, GetCursorImageReply};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ConnectionExt as _, ImageFormat, ImageOrder, MapState, Window,
};
use x11rb::rust_connection::RustConnection;

use super::{Picture, choose};
use crate::{DesktopSources, DesktopTarget, DesktopWindow};

const FRAME: Duration = Duration::from_nanos(1_000_000_000 / 30);
const PAUSE: Duration = Duration::from_millis(500);

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        _NET_CLIENT_LIST,
        _NET_WM_NAME,
        UTF8_STRING,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Area {
    x: i16,
    y: i16,
    width: u16,
    height: u16,
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

struct Desktop {
    connection: RustConnection,
    root: Window,
    atoms: Atoms,
}

impl Desktop {
    fn connect() -> Result<Self, String> {
        let (connection, screen) =
            x11rb::connect(None).map_err(|e| format!("no X11 desktop: {e}"))?;
        let setup = connection.setup();
        if setup.image_byte_order != ImageOrder::LSB_FIRST {
            return Err("this X11 desktop is on another kind of computer".into());
        }
        let root = setup.roots[screen].root;
        let atoms = Atoms::new(&connection)
            .map_err(text)?
            .reply()
            .map_err(text)?;
        // Servers answer the other requests of an extension only after its version is agreed on.
        connection
            .composite_query_version(0, 4)
            .map_err(text)?
            .reply()
            .map_err(text)?;
        connection
            .xfixes_query_version(5, 0)
            .map_err(text)?
            .reply()
            .map_err(text)?;
        Ok(Self {
            connection,
            root,
            atoms,
        })
    }

    /// The main screen comes first.
    fn screens(&self) -> Result<Vec<(String, Area)>, String> {
        let monitors = self
            .connection
            .randr_get_monitors(self.root, true)
            .map_err(text)?
            .reply()
            .map_err(text)?
            .monitors;
        let mut screens = Vec::new();
        for monitor in monitors {
            let name = self
                .connection
                .get_atom_name(monitor.name)
                .map_err(text)?
                .reply()
                .map_err(text)?
                .name;
            let area = Area {
                x: monitor.x,
                y: monitor.y,
                width: monitor.width,
                height: monitor.height,
            };
            let name = String::from_utf8_lossy(&name).into_owned();
            screens.push((!monitor.primary, (name, area)));
        }
        screens.sort_by_key(|(other, _)| *other);
        Ok(screens.into_iter().map(|(_, screen)| screen).collect())
    }

    fn windows(&self) -> Result<(Vec<Window>, Vec<DesktopWindow>), String> {
        let list = self
            .connection
            .get_property(
                false,
                self.root,
                self.atoms._NET_CLIENT_LIST,
                AtomEnum::WINDOW,
                0,
                u32::MAX,
            )
            .map_err(text)?
            .reply()
            .map_err(text)?;
        let windows = list.value32().into_iter().flatten();
        Ok(windows
            .filter_map(|window| {
                let title = self
                    .property(window, self.atoms._NET_WM_NAME, self.atoms.UTF8_STRING)
                    .or_else(|| {
                        self.property(window, AtomEnum::WM_NAME.into(), AtomEnum::ANY.into())
                    })?;
                let class =
                    self.property(window, AtomEnum::WM_CLASS.into(), AtomEnum::STRING.into());
                // Two names, each ending in a zero: this window's and the program's.
                let app = class
                    .and_then(|names| names.split('\0').nth(1).map(str::to_owned))
                    .unwrap_or_default();
                Some((window, DesktopWindow { app, title }))
            })
            .unzip())
    }

    /// `None` when it is empty, or the window has closed in the meantime.
    fn property(&self, window: Window, name: Atom, kind: Atom) -> Option<String> {
        let property = self
            .connection
            .get_property(false, window, name, kind, 0, 1024)
            .ok()?
            .reply()
            .ok()?;
        let text = String::from_utf8_lossy(&property.value).into_owned();
        (!text.is_empty()).then_some(text)
    }

    fn cursor(&self) -> Result<GetCursorImageReply, String> {
        self.connection
            .xfixes_get_cursor_image()
            .map_err(text)?
            .reply()
            .map_err(text)
    }
}

pub(super) fn sources() -> Result<DesktopSources, String> {
    let desktop = Desktop::connect()?;
    Ok(DesktopSources {
        screens: desktop
            .screens()?
            .into_iter()
            .map(|(name, _)| name)
            .collect(),
        windows: desktop.windows()?.1,
        asks: false,
    })
}

enum View {
    Screen(Area),
    Window(Window),
}

pub(crate) struct Grabber {
    desktop: Desktop,
    view: View,
    due: Instant,
}

impl Grabber {
    pub fn open(target: &DesktopTarget) -> Result<Self, String> {
        let desktop = Desktop::connect()?;
        let view = match target {
            DesktopTarget::Screen(name) => {
                let (_, area) = desktop
                    .screens()?
                    .into_iter()
                    .find(|(screen, _)| name.is_empty() || screen == name)
                    .ok_or("no such screen")?;
                View::Screen(area)
            }
            DesktopTarget::Window(window) => {
                let (ids, windows) = desktop.windows()?;
                let window = ids[choose(&windows, window)?];
                // Keeps the whole window in memory, also where others cover it.
                desktop
                    .connection
                    .composite_redirect_window(window, Redirect::AUTOMATIC)
                    .map_err(text)?
                    .check()
                    .map_err(text)?;
                View::Window(window)
            }
        };
        Ok(Self {
            desktop,
            view,
            due: Instant::now(),
        })
    }

    /// The next picture, or `None` while a window is minimized or changing its size.
    pub fn next(&mut self) -> Result<Option<Picture>, String> {
        thread::sleep(self.due.saturating_duration_since(Instant::now()));
        self.due = (self.due + FRAME).max(Instant::now());
        let (drawable, area, (left, top)) = match self.view {
            View::Screen(area) => (self.desktop.root, area, (area.x, area.y)),
            View::Window(window) => {
                let Some(area) = self.place(window)? else {
                    thread::sleep(PAUSE);
                    return Ok(None);
                };
                (window, area, (0, 0))
            }
        };
        let image = self
            .desktop
            .connection
            .get_image(
                ImageFormat::Z_PIXMAP,
                drawable,
                left,
                top,
                area.width,
                area.height,
                u32::MAX,
            )
            .map_err(text)?
            .reply();
        let (width, height) = (u32::from(area.width), u32::from(area.height));
        let mut bgra = match (image, &self.view) {
            (Ok(image), _) if !matches!(image.depth, 24 | 32) => {
                return Err(format!("{} bit colour is not supported", image.depth));
            }
            (Ok(image), _) => image.data,
            (Err(_), View::Window(_)) => return Ok(None),
            (Err(_), View::Screen(_)) => return Err("the screen has changed".into()),
        };
        if bgra.len() != width as usize * height as usize * 4 {
            return Err("this X11 desktop has an unusual picture format".into());
        }
        draw_cursor(&mut bgra, area, &self.desktop.cursor()?);
        Ok(Some(Picture {
            width,
            height,
            opaque: true,
            bgra,
        }))
    }

    /// Where the window is on the desktop, unless it cannot be seen now.
    fn place(&self, window: Window) -> Result<Option<Area>, String> {
        let closed = |_| "the window was closed".to_owned();
        let connection = &self.desktop.connection;
        let attributes = connection.get_window_attributes(window).map_err(text)?;
        let geometry = connection.get_geometry(window).map_err(text)?;
        let origin = connection
            .translate_coordinates(window, self.desktop.root, 0, 0)
            .map_err(text)?;
        let attributes = attributes.reply().map_err(closed)?;
        let geometry = geometry.reply().map_err(closed)?;
        let origin = origin.reply().map_err(closed)?;
        let area = Area {
            x: origin.dst_x,
            y: origin.dst_y,
            width: geometry.width,
            height: geometry.height,
        };
        Ok((attributes.map_state == MapState::VIEWABLE).then_some(area))
    }
}

/// Lays the pointer, whose colours are premultiplied, over a picture of `area`.
fn draw_cursor(bgra: &mut [u8], area: Area, cursor: &GetCursorImageReply) {
    let start = |at: i16, hot: u16, origin: i16| i32::from(at) - i32::from(hot) - i32::from(origin);
    let left = start(cursor.x, cursor.xhot, area.x);
    let top = start(cursor.y, cursor.yhot, area.y);
    let width = usize::from(area.width);
    let rows = cursor.cursor_image.chunks(usize::from(cursor.width).max(1));
    for (y, row) in (top..).zip(rows) {
        for (x, pixel) in (left..).zip(row) {
            let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else {
                continue;
            };
            if x >= width || y >= usize::from(area.height) {
                continue;
            }
            let [blue, green, red, alpha] = pixel.to_le_bytes();
            let at = (y * width + x) * 4;
            for (below, over) in bgra[at..at + 3].iter_mut().zip([blue, green, red]) {
                let seen = u16::from(*below) * (255 - u16::from(alpha)) / 255;
                *below = u8::try_from(seen).unwrap_or(u8::MAX).saturating_add(over);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pointer_is_drawn_and_cut_off_at_the_edge() {
        let area = Area {
            x: 10,
            y: 20,
            width: 2,
            height: 2,
        };
        let cursor = GetCursorImageReply {
            x: 11,
            y: 21,
            width: 2,
            height: 1,
            cursor_image: vec![0xffff_0000, 0xffff_0000],
            ..Default::default()
        };
        let mut picture = vec![100; 16];
        draw_cursor(&mut picture, area, &cursor);
        assert_eq!(picture[..12], [100; 12]);
        assert_eq!(picture[12..], [0, 0, 255, 100]);
    }
}
