use crate::desktop::{self, Point, Rect, Selection};
use gtk::{cairo, gdk, gdk_pixbuf::Pixbuf, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

const GRAB_RETRY_INTERVAL: Duration = Duration::from_millis(25);
const GRAB_TIMEOUT: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub enum Mode {
    #[default]
    Rectangle,
    Lasso,
    Window,
    Fullscreen,
}

struct SelectionState {
    mode: Mode,
    points: Vec<Point>,
    hover: Option<Point>,
    windows: Vec<Rect>,
}

impl SelectionState {
    fn selection(&self) -> Option<Selection<'_>> {
        match self.mode {
            Mode::Rectangle => Some(Selection::Box(Rect::between(
                *self.points.first()?,
                *self.points.last()?,
            ))),
            Mode::Lasso => Some(Selection::Lasso(&self.points)),
            Mode::Window => self
                .windows
                .iter()
                .copied()
                .find(|rect| self.hover.is_some_and(|point| rect.contains(point)))
                .map(Selection::Box),
            Mode::Fullscreen => None,
        }
    }

    fn extend(&mut self, point: Point) {
        if self.points.is_empty() {
            return;
        }
        if self.mode != Mode::Lasso {
            self.points.truncate(1);
        }
        if self.points.last() != Some(&point) {
            self.points.push(point);
        }
    }
}

pub type CaptureResult = Result<Option<(Pixbuf, Mode)>, &'static str>;
type Finish = Rc<dyn Fn(CaptureResult)>;

fn choose(
    state: &RefCell<SelectionState>,
    area: &gtk::DrawingArea,
    image: &Pixbuf,
    mode: Mode,
    finish: &Finish,
) {
    if mode == Mode::Fullscreen {
        finish(Ok(Some((image.clone(), mode))));
        return;
    }
    {
        let mut state = state.borrow_mut();
        state.mode = mode;
        state.points.clear();
    }
    cursor(area, mode);
    area.queue_draw();
}

fn cursor(area: &gtk::DrawingArea, mode: Mode) {
    if let Some(window) = area.window() {
        let name = if mode == Mode::Window {
            "default"
        } else {
            "crosshair"
        };
        let cursor = gdk::Cursor::from_name(&window.display(), name);
        window.set_cursor(cursor.as_ref());
    }
}

fn paint(
    cr: &cairo::Context,
    image: &Pixbuf,
    selection: Option<Selection<'_>>,
) -> Result<(), cairo::Error> {
    cr.set_source_pixbuf(image, 0.0, 0.0);
    cr.paint()?;
    cr.set_source_rgba(0.03, 0.06, 0.10, 0.54);
    cr.paint()?;
    if let Some(selection) = selection {
        selection.path(cr);
        cr.set_fill_rule(cairo::FillRule::EvenOdd);
        cr.save()?;
        cr.clip_preserve();
        cr.set_source_pixbuf(image, 0.0, 0.0);
        cr.paint()?;
        cr.restore()?;
        cr.set_source_rgb(0.41, 0.94, 0.79);
        cr.set_line_width(2.0);
        cr.stroke()?;
    }
    Ok(())
}

pub fn open(
    app: &gtk::Application,
    image: Pixbuf,
    mode: Mode,
    callback: impl FnOnce(CaptureResult) + 'static,
) -> Result<(), &'static str> {
    let display = gdk::Display::default().ok_or("无法读取显示设备")?;
    let seat = display.default_seat().ok_or("无法读取输入设备")?;
    let bounds = desktop::image_rect(&image);
    let window = gtk::Window::new(gtk::WindowType::Popup);
    window.set_title(&format!("{} 选区", crate::APP_NAME));
    window.set_application(Some(app));
    window.move_(0, 0);

    let area = gtk::DrawingArea::new();
    area.set_size_request(bounds.width, bounds.height);
    area.add_events(
        gdk::EventMask::BUTTON_PRESS_MASK
            | gdk::EventMask::BUTTON_RELEASE_MASK
            | gdk::EventMask::POINTER_MOTION_MASK,
    );

    let pointer = seat
        .pointer()
        .map(|pointer| {
            let (_, x, y) = pointer.position();
            Point { x, y }
        })
        .unwrap_or(Point { x: 0, y: 0 });
    let monitor = display
        .monitor_at_point(pointer.x, pointer.y)
        .map(|monitor| monitor.geometry());

    let state = Rc::new(RefCell::new(SelectionState {
        mode,
        points: Vec::new(),
        hover: Some(pointer),
        windows: desktop::windows(bounds).unwrap_or_default(),
    }));

    let grabbed = Rc::new(Cell::new(false));
    let callback = RefCell::new(Some(callback));
    let finish: Finish = Rc::new({
        let window = window.downgrade();
        let seat = seat.clone();
        let grabbed = grabbed.clone();
        move |result| {
            if let Some(callback) = callback.borrow_mut().take() {
                if grabbed.replace(false) {
                    seat.ungrab();
                }
                if let Some(window) = window.upgrade() {
                    window.hide();
                    window.close();
                }
                callback(result);
            }
        }
    });

    let overlay = gtk::Overlay::new();
    overlay.add(&area);
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    bar.style_context().add_class("capture-bar");
    bar.set_halign(gtk::Align::Start);
    bar.set_valign(gtk::Align::End);
    bar.set_margin_start(monitor.as_ref().map_or(18, |rect| rect.x() + 18));
    bar.set_margin_bottom(monitor.map_or(18, |rect| bounds.height - rect.y() - rect.height() + 18));

    let modes = [
        ("矩形", "矩形截图 1", Mode::Rectangle),
        ("自由形状", "自由形状截图 2", Mode::Lasso),
        ("窗口", "窗口截图 3", Mode::Window),
        ("全屏", "全屏截图 4", Mode::Fullscreen),
    ];
    let mut buttons = Vec::new();
    for (label, hint, mode) in modes {
        let button = gtk::Button::with_label(label);
        button.set_tooltip_text(Some(hint));
        button.connect_clicked({
            let (state, area, image, finish) =
                (state.clone(), area.clone(), image.clone(), finish.clone());
            move |_| choose(&state, &area, &image, mode, &finish)
        });
        bar.pack_start(&button, false, false, 0);
        buttons.push((mode, button.downgrade()));
    }
    let status = gtk::Label::new(None);
    status.style_context().add_class("capture-hint");
    bar.pack_start(&status, false, false, 8);

    let cancel = gtk::Button::with_label("取消");
    cancel.set_tooltip_text(Some("取消截图 Esc"));
    cancel.connect_clicked({
        let finish = finish.clone();
        move |_| finish(Ok(None))
    });
    bar.pack_start(&cancel, false, false, 0);
    overlay.add_overlay(&bar);
    window.add(&overlay);

    area.connect_draw({
        let (state, image) = (state.clone(), image.clone());
        move |_, cr| {
            let state = state.borrow();
            for (mode, button) in &buttons {
                if let Some(button) = button.upgrade() {
                    let style = button.style_context();
                    if *mode == state.mode && !style.has_class("chosen") {
                        style.add_class("chosen");
                    } else if *mode != state.mode && style.has_class("chosen") {
                        style.remove_class("chosen");
                    }
                }
            }
            let hint = match state.mode {
                Mode::Rectangle => "拖动选择区域",
                Mode::Lasso => "拖动描出轮廓",
                Mode::Window if state.windows.is_empty() => "没有可选窗口",
                Mode::Window => "点击选择窗口",
                Mode::Fullscreen => "",
            };
            if status.text() != hint {
                status.set_text(hint);
            }
            let _ = paint(cr, &image, state.selection());
            gtk::glib::Propagation::Stop
        }
    });

    area.connect_button_press_event({
        let state = state.clone();
        move |area, event| {
            if event.button() == 1 {
                let (x, y) = event.position();
                let mut state = state.borrow_mut();
                state.points.clear();
                state.points.push(Point::new(x, y));
                area.queue_draw();
            }
            gtk::glib::Propagation::Stop
        }
    });
    area.connect_motion_notify_event({
        let state = state.clone();
        move |area, event| {
            let (x, y) = event.position();
            let mut state = state.borrow_mut();
            let point = Point::new(x, y);
            state.hover = Some(point);
            state.extend(point);
            area.queue_draw();
            gtk::glib::Propagation::Stop
        }
    });
    area.connect_button_release_event({
        let (state, image, finish) = (state.clone(), image.clone(), finish.clone());
        move |area, event| {
            if event.button() != 1 || state.borrow().points.is_empty() {
                return gtk::glib::Propagation::Proceed;
            }
            let result = {
                let mut state = state.borrow_mut();
                let (x, y) = event.position();
                let point = Point::new(x, y);
                state.hover = Some(point);
                state.extend(point);
                let result = state
                    .selection()
                    .and_then(|selection| desktop::snip(&image, selection));
                state.points.clear();
                result.map(|image| (image, state.mode))
            };
            if result.is_some() {
                finish(Ok(result));
            } else {
                area.queue_draw();
            }
            gtk::glib::Propagation::Stop
        }
    });

    window.connect_key_press_event({
        let finish = finish.clone();
        let grabbed = grabbed.clone();
        let area = area.downgrade();
        move |_, event| {
            use gdk::keys::constants as key;
            if !grabbed.get() {
                return glib::Propagation::Proceed;
            }
            let mode = match event.keyval() {
                key::Escape => {
                    finish(Ok(None));
                    return glib::Propagation::Stop;
                }
                key::_1 => Mode::Rectangle,
                key::_2 => Mode::Lasso,
                key::_3 => Mode::Window,
                key::_4 => Mode::Fullscreen,
                _ => return gtk::glib::Propagation::Proceed,
            };
            if let Some(area) = area.upgrade() {
                choose(&state, &area, &image, mode, &finish);
            }
            gtk::glib::Propagation::Stop
        }
    });

    overlay.set_sensitive(false);
    window.show_all();
    let Some(gdk_window) = window.window() else {
        window.close();
        return Err("无法显示截图选区");
    };
    // A desktop shortcut or mouse press can still own the seat while we map.
    let deadline = Instant::now() + GRAB_TIMEOUT;
    glib::timeout_add_local(GRAB_RETRY_INTERVAL, move || {
        if gdk_window.is_destroyed() {
            finish(Ok(None));
            return glib::ControlFlow::Break;
        }
        let status = seat.grab(
            &gdk_window,
            gdk::SeatCapabilities::ALL,
            true,
            None,
            None,
            None,
        );
        match status {
            gdk::GrabStatus::Success => {
                grabbed.set(true);
                overlay.set_sensitive(true);
                cursor(&area, mode);
            }
            gdk::GrabStatus::AlreadyGrabbed
            | gdk::GrabStatus::Frozen
            | gdk::GrabStatus::NotViewable
                if Instant::now() < deadline =>
            {
                return glib::ControlFlow::Continue;
            }
            _ => finish(Err("无法接管鼠标和键盘")),
        }
        glib::ControlFlow::Break
    });
    Ok(())
}
