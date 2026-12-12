use gtk::{cairo, gdk, gdk_pixbuf::Pixbuf, prelude::*};
use x11rb::{connection::Connection, protocol::xproto::*};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

impl Point {
    pub fn new(x: f64, y: f64) -> Self {
        Self {
            x: x as i32,
            y: y as i32,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub fn between(a: Point, b: Point) -> Self {
        Self {
            x: a.x.min(b.x),
            y: a.y.min(b.y),
            width: (a.x - b.x).abs(),
            height: (a.y - b.y).abs(),
        }
    }

    pub fn intersect(self, other: Self) -> Option<Self> {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let width = (self.x + self.width).min(other.x + other.width) - x;
        let height = (self.y + self.height).min(other.y + other.height) - y;
        (width > 0 && height > 0).then_some(Self {
            x,
            y,
            width,
            height,
        })
    }

    pub fn contains(self, point: Point) -> bool {
        point.x >= self.x
            && point.y >= self.y
            && point.x < self.x + self.width
            && point.y < self.y + self.height
    }
}

pub enum Selection<'a> {
    Box(Rect),
    Lasso(&'a [Point]),
}

impl Selection<'_> {
    pub fn path(&self, cr: &cairo::Context) {
        match self {
            Self::Box(rect) => cr.rectangle(
                f64::from(rect.x),
                f64::from(rect.y),
                f64::from(rect.width),
                f64::from(rect.height),
            ),
            Self::Lasso(points) => {
                if let Some((first, rest)) = points.split_first() {
                    cr.move_to(f64::from(first.x), f64::from(first.y));
                    for point in rest {
                        cr.line_to(f64::from(point.x), f64::from(point.y));
                    }
                    cr.close_path();
                }
            }
        }
    }

    fn bounds(&self) -> Option<Rect> {
        match self {
            Self::Box(rect) => Some(*rect),
            Self::Lasso(points) if points.len() >= 3 => {
                let mut min = points[0];
                let mut max = min;
                for point in &points[1..] {
                    min.x = min.x.min(point.x);
                    min.y = min.y.min(point.y);
                    max.x = max.x.max(point.x);
                    max.y = max.y.max(point.y);
                }
                Some(Rect::between(min, max))
            }
            Self::Lasso(_) => None,
        }
    }
}

pub fn screen() -> Result<Pixbuf, &'static str> {
    let root = gdk::Screen::default()
        .and_then(|screen| screen.root_window())
        .ok_or("无法读取 X11 桌面")?;
    root.pixbuf(0, 0, root.width(), root.height())
        .ok_or("无法捕获桌面")
}

pub fn image_rect(image: &Pixbuf) -> Rect {
    Rect {
        x: 0,
        y: 0,
        width: image.width(),
        height: image.height(),
    }
}

pub fn snip(image: &Pixbuf, selection: Selection<'_>) -> Option<Pixbuf> {
    let bounds = selection.bounds()?.intersect(image_rect(image))?;
    if matches!(selection, Selection::Box(_)) {
        return image
            .new_subpixbuf(bounds.x, bounds.y, bounds.width, bounds.height)
            .copy();
    }

    let surface =
        cairo::ImageSurface::create(cairo::Format::ARgb32, bounds.width, bounds.height).ok()?;
    let cr = cairo::Context::new(&surface).ok()?;
    cr.translate(-f64::from(bounds.x), -f64::from(bounds.y));
    selection.path(&cr);
    cr.set_fill_rule(cairo::FillRule::EvenOdd);
    cr.set_source_pixbuf(image, 0.0, 0.0);
    cr.fill().ok()?;
    gdk::pixbuf_get_from_surface(&surface, 0, 0, bounds.width, bounds.height)
}

// Both Xfwm and GNOME expose the managed windows in bottom-to-top stacking order.
x11rb::atom_manager! {
    Atoms: AtomsCookie {
        _NET_CLIENT_LIST_STACKING,
        _NET_FRAME_EXTENTS,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_DESKTOP,
        _NET_WM_WINDOW_TYPE_DOCK,
    }
}

pub fn windows(bounds: Rect) -> Result<Vec<Rect>, Box<dyn std::error::Error>> {
    let (conn, screen_number) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen_number].root;
    let atoms = Atoms::new(&conn)?.reply()?;
    let clients = conn
        .get_property(
            false,
            root,
            atoms._NET_CLIENT_LIST_STACKING,
            AtomEnum::WINDOW,
            0,
            u32::MAX,
        )?
        .reply()?;
    let mut windows = Vec::new();

    for window in clients.value32().into_iter().flatten() {
        // Windows may close between reading the client list and requesting geometry.
        let rect = (|| -> Result<Rect, Box<dyn std::error::Error>> {
            if conn.get_window_attributes(window)?.reply()?.map_state != MapState::VIEWABLE {
                return Err("unmapped window".into());
            }
            let types = conn
                .get_property(
                    false,
                    window,
                    atoms._NET_WM_WINDOW_TYPE,
                    AtomEnum::ATOM,
                    0,
                    16,
                )?
                .reply()?;
            if types.value32().into_iter().flatten().any(|kind| {
                kind == atoms._NET_WM_WINDOW_TYPE_DESKTOP || kind == atoms._NET_WM_WINDOW_TYPE_DOCK
            }) {
                return Err("desktop or panel".into());
            }

            let size = conn.get_geometry(window)?.reply()?;
            let origin = conn.translate_coordinates(window, root, 0, 0)?.reply()?;
            let extents = conn
                .get_property(
                    false,
                    window,
                    atoms._NET_FRAME_EXTENTS,
                    AtomEnum::CARDINAL,
                    0,
                    4,
                )?
                .reply()?;
            let mut frame = [0; 4];
            if let Some(values) = extents.value32() {
                for (padding, value) in frame.iter_mut().zip(values) {
                    *padding = value.min(4096) as i32;
                }
            }
            let [left, right, top, bottom] = frame;
            Ok(Rect {
                x: i32::from(origin.dst_x) - left,
                y: i32::from(origin.dst_y) - top,
                width: i32::from(size.width) + left + right,
                height: i32::from(size.height) + top + bottom,
            })
        })();
        if let Some(rect) = rect.ok().and_then(|rect| rect.intersect(bounds)) {
            windows.push(rect);
        }
    }
    windows.reverse();
    Ok(windows)
}
