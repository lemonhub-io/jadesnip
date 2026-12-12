use gtk::{cairo, gdk, gdk_pixbuf::Pixbuf, gio, glib, prelude::*};
use std::{cell::RefCell, path::PathBuf, rc::Rc};

#[derive(Clone, Copy)]
enum Ink {
    Pen,
    Highlighter,
}

struct Stroke {
    ink: Ink,
    path: Vec<(f64, f64)>,
}

impl Stroke {
    fn paint(&self, cr: &cairo::Context) -> Result<(), cairo::Error> {
        let Some((&(x, y), rest)) = self.path.split_first() else {
            return Ok(());
        };
        let (color, width) = match self.ink {
            Ink::Pen => ((1.0, 0.27, 0.35, 1.0), 4.0),
            Ink::Highlighter => ((1.0, 0.82, 0.19, 0.38), 19.0),
        };
        cr.set_source_rgba(color.0, color.1, color.2, color.3);
        cr.set_line_width(width);
        cr.set_line_join(cairo::LineJoin::Round);
        cr.set_line_cap(cairo::LineCap::Round);
        cr.move_to(x, y);
        if rest.is_empty() {
            cr.line_to(x + 0.01, y);
        }
        for &(x, y) in rest {
            cr.line_to(x, y);
        }
        cr.stroke()
    }
}

struct Canvas {
    source: Pixbuf,
    strokes: Vec<Stroke>,
    active: Option<Stroke>,
    ink: Ink,
}

impl Canvas {
    fn placement(&self, area: &gtk::DrawingArea) -> (f64, f64, f64) {
        let width = f64::from(self.source.width());
        let height = f64::from(self.source.height());
        let scale = (f64::from(area.allocated_width()) / width)
            .min(f64::from(area.allocated_height()) / height)
            .min(1.0);
        (
            (f64::from(area.allocated_width()) - width * scale) / 2.0,
            (f64::from(area.allocated_height()) - height * scale) / 2.0,
            scale,
        )
    }

    fn paint(&self, cr: &cairo::Context) -> Result<(), cairo::Error> {
        cr.rectangle(
            0.0,
            0.0,
            f64::from(self.source.width()),
            f64::from(self.source.height()),
        );
        cr.clip();
        cr.set_source_pixbuf(&self.source, 0.0, 0.0);
        cr.paint()?;
        for stroke in self.strokes.iter().chain(self.active.iter()) {
            stroke.paint(cr)?;
        }
        Ok(())
    }

    fn render(&self) -> Option<Pixbuf> {
        if self.strokes.is_empty() {
            return Some(self.source.clone());
        }
        let (width, height) = (self.source.width(), self.source.height());
        let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, width, height).ok()?;
        self.paint(&cairo::Context::new(&surface).ok()?).ok()?;
        gdk::pixbuf_get_from_surface(&surface, 0, 0, width, height)
    }
}

pub fn open(
    app: &gtk::Application,
    image: &Pixbuf,
    saved_path: Option<PathBuf>,
) -> gtk::ApplicationWindow {
    let window = gtk::ApplicationWindow::new(app);
    window.set_title(crate::APP_NAME);
    window.set_icon_name(Some("camera-photo"));
    window.set_default_size(880, 600);

    let canvas = Rc::new(RefCell::new(Canvas {
        source: image.clone(),
        strokes: Vec::new(),
        active: None,
        ink: Ink::Pen,
    }));

    let layout = gtk::Box::new(gtk::Orientation::Vertical, 0);
    layout.style_context().add_class("editor");
    let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    toolbar.style_context().add_class("editor-bar");
    let draw = gtk::DrawingArea::new();
    draw.set_size_request(280, 180);
    draw.add_events(
        gdk::EventMask::BUTTON_PRESS_MASK
            | gdk::EventMask::BUTTON_RELEASE_MASK
            | gdk::EventMask::POINTER_MOTION_MASK,
    );

    draw.connect_draw(glib::clone!(@strong canvas => move |area, cr| {
        let canvas = canvas.borrow();
        let (x, y, scale) = canvas.placement(area);
        cr.translate(x, y);
        cr.scale(scale, scale);
        let _ = canvas.paint(cr);
        glib::Propagation::Stop
    }));
    draw.connect_button_press_event(glib::clone!(@strong canvas => move |area, event| {
        if event.button() == 1 {
            let mut canvas = canvas.borrow_mut();
            let (x, y, scale) = canvas.placement(area);
            let (px, py) = event.position();
            let point = ((px - x) / scale, (py - y) / scale);
            if point.0 >= 0.0 && point.1 >= 0.0 && point.0 < f64::from(canvas.source.width())
                && point.1 < f64::from(canvas.source.height())
            {
                canvas.active = Some(Stroke { ink: canvas.ink, path: vec![point] });
                area.queue_draw();
            }
        }
        glib::Propagation::Stop
    }));
    draw.connect_motion_notify_event(glib::clone!(@strong canvas => move |area, event| {
        let mut canvas = canvas.borrow_mut();
        let (x, y, scale) = canvas.placement(area);
        if let Some(stroke) = &mut canvas.active {
            let (px, py) = event.position();
            stroke.path.push(((px - x) / scale, (py - y) / scale));
            area.queue_draw();
        }
        glib::Propagation::Stop
    }));
    draw.connect_button_release_event(glib::clone!(@strong canvas => move |area, event| {
        let mut canvas = canvas.borrow_mut();
        if event.button() == 1 {
            if let Some(mut stroke) = canvas.active.take() {
                let (x, y, scale) = canvas.placement(area);
                let (px, py) = event.position();
                stroke.path.push(((px - x) / scale, (py - y) / scale));
                canvas.strokes.push(stroke);
                area.queue_draw();
            }
        }
        glib::Propagation::Stop
    }));

    let pen = gtk::RadioButton::with_label("画笔");
    let highlighter = gtk::RadioButton::with_label_from_widget(&pen, "荧光笔");
    for (button, ink) in [(&pen, Ink::Pen), (&highlighter, Ink::Highlighter)] {
        button.set_mode(false);
        button.connect_toggled(glib::clone!(@strong canvas => move |button| {
            if button.is_active() {
                canvas.borrow_mut().ink = ink;
            }
        }));
    }

    let status = gtk::Label::new(Some(if saved_path.is_some() {
        "原图已自动保存"
    } else {
        "已复制到剪贴板"
    }));
    status.set_halign(gtk::Align::Start);
    status.set_margin_start(14);
    status.set_margin_end(14);
    status.set_margin_top(8);
    status.set_margin_bottom(8);
    if let Some(path) = &saved_path {
        status.set_tooltip_text(Some(&path.to_string_lossy()));
    }

    let new = action(
        &window,
        "new",
        glib::clone!(@weak app => move || {
            app.activate_action("capture", None);
        }),
    );
    let undo = action(
        &window,
        "undo",
        glib::clone!(@strong canvas, @weak draw => move || {
            canvas.borrow_mut().strokes.pop();
            draw.queue_draw();
        }),
    );
    let copy = action(
        &window,
        "copy",
        glib::clone!(@strong canvas, @weak status => move || {
            if let Some(image) = canvas.borrow().render() {
                crate::copy_image(&image);
                status.set_text("已复制到剪贴板");
            } else {
                status.set_text("无法生成标注图片");
            }
        }),
    );
    let save = action(
        &window,
        "save",
        glib::clone!(@strong canvas, @weak window, @weak status => move || {
            let Some(image) = canvas.borrow().render() else {
                status.set_text("无法生成标注图片");
                return;
            };
            let dialog = gtk::FileChooserNative::new(
                Some("保存截图"), Some(&window), gtk::FileChooserAction::Save,
                Some("保存"), Some("取消"),
            );
            dialog.set_do_overwrite_confirmation(true);
            if let Some(path) = &saved_path {
                if let Some(folder) = path.parent() {
                    dialog.set_current_folder(folder);
                }
            }
            dialog.set_current_name("截图.png");
            if dialog.run() == gtk::ResponseType::Accept {
                if let Some(path) = dialog.filename() {
                    match image.savev(path, "png", &[]) {
                        Ok(()) => status.set_text("已保存 PNG"),
                        Err(error) => {
                            eprintln!("无法保存截图 {error}");
                            status.set_text("无法保存截图");
                        }
                    }
                }
            }
        }),
    );

    for (action, label, keys) in [
        (new, "新建截图", &["<Primary>n", "<Alt>n"][..]),
        (undo, "撤销", &["<Primary>z"][..]),
        (copy, "复制", &["<Primary>c"][..]),
        (save, "保存", &["<Primary>s"][..]),
    ] {
        let name = format!("win.{}", action.name());
        let button = gtk::Button::with_label(label);
        button.set_action_name(Some(&name));
        app.set_accels_for_action(&name, keys);
        toolbar.pack_start(&button, false, false, 0);
    }
    toolbar.pack_end(&highlighter, false, false, 0);
    toolbar.pack_end(&pen, false, false, 0);

    layout.pack_start(&toolbar, false, false, 0);
    layout.pack_start(&draw, true, true, 0);
    layout.pack_start(&status, false, false, 0);
    window.add(&layout);
    window.show_all();
    window
}

fn action(
    window: &gtk::ApplicationWindow,
    name: &str,
    callback: impl Fn() + 'static,
) -> gio::SimpleAction {
    let action = gio::SimpleAction::new(name, None);
    action.connect_activate(move |_, _| callback());
    window.add_action(&action);
    action
}
