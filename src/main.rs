mod desktop;
mod editor;
mod overlay;
mod shortcuts;

use gtk::{gdk, gdk_pixbuf::Pixbuf, gio, glib, prelude::*};
use overlay::{CaptureResult, Mode};
use std::{
    cell::{Cell, RefCell},
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
    rc::Rc,
    time::Duration,
};

const APP_ID: &str = "io.github.lemonhub_io.jadesnip";
const APP_NAME: &str = "JadeSnip";
const USAGE: &str = "jadesnip [--fullscreen | --preview | --setup-shortcuts | --quit]";
const SCREENSHOT_NOTICE: &str = "latest-screenshot";

#[derive(Default)]
struct State {
    mode: Cell<Mode>,
    capturing: Cell<bool>,
    editor: glib::WeakRef<gtk::ApplicationWindow>,
    latest: RefCell<Option<Shot>>,
    clipboard_hold: RefCell<Option<gio::ApplicationHoldGuard>>,
}

struct Shot {
    image: Pixbuf,
    path: Option<PathBuf>,
}

fn main() -> glib::ExitCode {
    let args: Vec<_> = std::env::args_os().collect();
    let command = args.get(1).and_then(|arg| arg.to_str());
    if args.len() == 2 && matches!(command, Some("--help" | "-h")) {
        println!("{USAGE}");
        return glib::ExitCode::SUCCESS;
    }
    if args.len() > 2
        || (args.len() == 2
            && !matches!(
                command,
                Some("--fullscreen" | "--preview" | "--setup-shortcuts" | "--quit")
            ))
    {
        eprintln!("用法 {USAGE}");
        return glib::ExitCode::from(2);
    }
    if std::env::var("XDG_SESSION_TYPE").as_deref() == Ok("wayland") {
        eprintln!("请登录 Zorin 的 X11 会话后运行 {APP_NAME}");
        return glib::ExitCode::FAILURE;
    }

    // GDK and EWMH must use the same desktop pixel coordinates.
    std::env::set_var("GDK_SCALE", "1");
    glib::set_application_name(APP_NAME);
    gdk::set_allowed_backends("x11");
    if gtk::init().is_err() {
        eprintln!("无法连接 X11 桌面");
        return glib::ExitCode::FAILURE;
    }

    if command == Some("--setup-shortcuts") {
        return match shortcuts::setup() {
            Ok(true) => glib::ExitCode::SUCCESS,
            Ok(false) => glib::ExitCode::FAILURE,
            Err(error) => {
                eprintln!("{error}");
                glib::ExitCode::FAILURE
            }
        };
    }

    let app = gtk::Application::new(Some(APP_ID), gio::ApplicationFlags::HANDLES_COMMAND_LINE);
    let state = Rc::new(State::default());
    app.connect_startup(|_| {
        let css = gtk::CssProvider::new();
        if css.load_from_data(include_bytes!("style.css")).is_ok() {
            if let Some(screen) = gdk::Screen::default() {
                gtk::StyleContext::add_provider_for_screen(
                    &screen,
                    &css,
                    gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
                );
            }
        }
    });

    let capture_action = gio::SimpleAction::new("capture", None);
    capture_action.connect_activate(glib::clone!(@weak app, @strong state => move |_, _| {
        begin(&app, &state, state.mode.get());
    }));
    app.add_action(&capture_action);

    let preview_action = gio::SimpleAction::new("preview", None);
    preview_action.connect_activate(glib::clone!(@weak app, @strong state => move |_, _| {
        show_preview(&app, &state);
    }));
    app.add_action(&preview_action);

    let dismiss_action = gio::SimpleAction::new("dismiss-screenshot", None);
    dismiss_action.connect_activate(glib::clone!(@weak app => move |_, _| {
        app.withdraw_notification(SCREENSHOT_NOTICE);
    }));
    app.add_action(&dismiss_action);

    app.connect_command_line(move |app, line| {
        match line.arguments().get(1).and_then(|arg| arg.to_str()) {
            Some("--quit") => {
                gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD).store();
                app.quit();
                0
            }
            Some("--preview") => i32::from(!show_preview(app, &state)),
            Some("--fullscreen") => {
                begin(app, &state, Mode::Fullscreen);
                0
            }
            _ => {
                begin(app, &state, state.mode.get());
                0
            }
        }
    });
    app.run()
}

fn begin(app: &gtk::Application, state: &Rc<State>, mode: Mode) {
    if state.capturing.replace(true) {
        return;
    }

    let editor = state.editor.upgrade().filter(|window| window.is_visible());
    if let Some(editor) = &editor {
        editor.hide();
    }
    let (app, state) = (app.clone(), state.clone());
    let hold = app.hold();
    // Give the window manager time to remove the editor from the desktop image.
    let delay = if editor.is_some() { 120 } else { 0 };
    glib::timeout_add_local_once(Duration::from_millis(delay), move || {
        let _hold = hold;
        let result = desktop::screen().and_then(|image| {
            if mode == Mode::Fullscreen {
                finish(&app, &state, editor.as_ref(), Ok(Some((image, mode))));
                return Ok(());
            }
            let (callback_app, state, editor) = (app.clone(), state.clone(), editor.clone());
            overlay::open(&app, image, mode, move |result| {
                finish(&callback_app, &state, editor.as_ref(), result);
            })
        });
        if let Err(error) = result {
            finish(&app, &state, editor.as_ref(), Err(error));
        }
    });
}

fn finish(
    app: &gtk::Application,
    state: &State,
    editor: Option<&gtk::ApplicationWindow>,
    result: CaptureResult,
) {
    state.capturing.set(false);
    let Ok(Some((image, mode))) = result else {
        if let Some(editor) = editor {
            editor.present();
        }
        if let Err(error) = result {
            eprintln!("{error}");
            let notice = gio::Notification::new(error);
            app.send_notification(Some("capture-error"), &notice);
        }
        return;
    };

    if mode != Mode::Fullscreen {
        state.mode.set(mode);
    }
    if let Some(previous) = state.editor.upgrade() {
        previous.close();
        state.editor.set(None);
    }
    copy_image(&image);
    state
        .clipboard_hold
        .borrow_mut()
        .get_or_insert_with(|| app.hold());

    let path = match autosave(&image) {
        Ok(path) => Some(path),
        Err(error) => {
            eprintln!("截图自动保存失败 {error}");
            None
        }
    };
    let saved = path.is_some();
    let notice = gio::Notification::new("截图已复制");
    notice.set_body(Some(if saved {
        "原图已自动保存"
    } else {
        "原图自动保存失败"
    }));
    notice.set_default_action("app.dismiss-screenshot");
    notice.add_button("打开预览", "app.preview");
    notice.add_button("忽略", "app.dismiss-screenshot");
    if let Some(thumbnail) = thumbnail(&image) {
        notice.set_icon(&thumbnail);
    }
    state.latest.replace(Some(Shot { image, path }));
    if editor.is_some() {
        show_preview(app, state);
    } else {
        app.send_notification(Some(SCREENSHOT_NOTICE), &notice);
    }
}

fn show_preview(app: &gtk::Application, state: &State) -> bool {
    if state.capturing.get() {
        return false;
    }
    if let Some(window) = state.editor.upgrade() {
        window.present();
        return true;
    }
    let latest = state.latest.borrow();
    let Some(shot) = latest.as_ref() else {
        eprintln!("当前会话还没有截图");
        return false;
    };
    app.withdraw_notification(SCREENSHOT_NOTICE);
    let window = editor::open(app, &shot.image, shot.path.clone());
    state.editor.set(Some(&window));
    window.present();
    true
}

fn thumbnail(image: &Pixbuf) -> Option<gio::BytesIcon> {
    let scale = (72.0 / f64::from(image.width().max(image.height()))).min(1.0);
    let width = (f64::from(image.width()) * scale).round().max(1.0) as i32;
    let height = (f64::from(image.height()) * scale).round().max(1.0) as i32;
    let scaled = image.scale_simple(width, height, gtk::gdk_pixbuf::InterpType::Bilinear)?;
    let data = scaled.save_to_bufferv("png", &[]).ok()?;
    Some(gio::BytesIcon::new(&glib::Bytes::from_owned(data)))
}

fn copy_image(image: &Pixbuf) {
    gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD).set_image(image);
}

fn autosave(image: &Pixbuf) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let folder = glib::user_special_dir(glib::UserDirectory::Pictures)
        .unwrap_or_else(|| glib::home_dir().join("Pictures"))
        .join("Screenshots");
    fs::create_dir_all(&folder)?;
    let timestamp = glib::DateTime::now_local()?.format("%Y-%m-%d_%H-%M-%S-%f")?;
    let path = folder.join(format!("Screenshot_{timestamp}.png"));
    let data = image.save_to_bufferv("png", &[])?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    if let Err(error) = file.write_all(&data) {
        drop(file);
        let _ = fs::remove_file(&path);
        return Err(error.into());
    }
    Ok(path)
}
