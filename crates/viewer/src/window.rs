//! The viewer window: header bar with the file name, and one of four pages —
//! empty (no file yet), loading, error, or the 3D view.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use crate::camera::Camera;
use crate::gl::{Frame, Renderer};
use crate::mesh::{self, MeshData, Vertex, group_thousands};

const PAGE_EMPTY: &str = "empty";
const PAGE_LOADING: &str = "loading";
const PAGE_ERROR: &str = "error";
const PAGE_MODEL: &str = "model";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragMode {
    Rotate,
    Pan,
}

#[derive(Debug, Default)]
struct State {
    renderer: Option<Renderer>,
    /// Vertices waiting for the GL context (uploaded on the next frame).
    pending: Option<Vec<Vertex>>,
    camera: Option<Camera>,
    /// Framing of the current model, restored on double click.
    home: Option<Camera>,
    /// Camera at the start of the current gesture.
    gesture_start: Option<(Camera, DragMode)>,
}

#[derive(Debug, Clone)]
pub struct Viewer {
    window: adw::ApplicationWindow,
    title: adw::WindowTitle,
    stack: gtk::Stack,
    error_page: adw::StatusPage,
    area: gtk::GLArea,
    state: Rc<RefCell<State>>,
}

impl Viewer {
    pub fn new(app: &adw::Application) -> Self {
        let title = adw::WindowTitle::new("Vitrine", "");
        let open_button = gtk::Button::builder()
            .icon_name("document-open-symbolic")
            .tooltip_text("Open…")
            .build();
        let header = adw::HeaderBar::builder().title_widget(&title).build();
        header.pack_start(&open_button);

        let area = gtk::GLArea::builder()
            .has_depth_buffer(true)
            .hexpand(true)
            .vexpand(true)
            .build();

        let open_pill = gtk::Button::builder()
            .label("Open…")
            .halign(gtk::Align::Center)
            .css_classes(["pill", "suggested-action"])
            .build();
        let empty_page = adw::StatusPage::builder()
            .icon_name(crate::APP_ID)
            .title("Vitrine")
            .description("Open a 3MF file or drop it here")
            .child(&open_pill)
            .build();
        let error_page = adw::StatusPage::builder()
            .icon_name("dialog-error-symbolic")
            .title("Cannot open the file")
            .build();
        let spinner = adw::Spinner::builder()
            .width_request(48)
            .height_request(48)
            .build();
        let loading_page = gtk::Box::builder()
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .build();
        loading_page.append(&spinner);

        let stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .build();
        stack.add_named(&empty_page, Some(PAGE_EMPTY));
        stack.add_named(&loading_page, Some(PAGE_LOADING));
        stack.add_named(&error_page, Some(PAGE_ERROR));
        stack.add_named(&area, Some(PAGE_MODEL));

        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&stack));

        let window = adw::ApplicationWindow::builder()
            .application(app)
            .default_width(960)
            .default_height(720)
            .content(&toolbar)
            .build();

        let viewer = Self {
            window,
            title,
            stack,
            error_page,
            area,
            state: Rc::default(),
        };
        viewer.setup_gl();
        viewer.setup_input();
        viewer.setup_keys();
        viewer.setup_drop();
        for button in [&open_button, &open_pill] {
            let v = viewer.clone();
            button.connect_clicked(move |_| v.choose_file());
        }
        let area = viewer.area.clone();
        adw::StyleManager::default().connect_dark_notify(move |_| area.queue_render());
        viewer
    }

    pub fn present(&self) {
        self.window.present();
    }

    /// Loads `file` on a worker thread and shows it.
    pub fn open(&self, file: &gio::File) {
        let name = file.basename().map_or_else(
            || file.uri().to_string(),
            |b| b.to_string_lossy().into_owned(),
        );
        self.title.set_title(&name);
        self.title.set_subtitle("");
        self.window.set_title(Some(&name));

        let Some(path) = file.path() else {
            self.show_error("Only local files are supported.");
            return;
        };
        self.stack.set_visible_child_name(PAGE_LOADING);

        let viewer = self.clone();
        glib::spawn_future_local(async move {
            match gio::spawn_blocking(move || mesh::load(&path)).await {
                Ok(Ok(mesh)) => viewer.show_mesh(mesh),
                Ok(Err(e)) => viewer.show_error(&e.to_string()),
                Err(_) => viewer.show_error("The file could not be read (internal error)."),
            }
        });
    }

    fn show_mesh(&self, mesh: MeshData) {
        let size = mesh.max - mesh.min;
        self.title.set_subtitle(&format!(
            "{:.1} × {:.1} × {:.1} mm · {} triangles",
            size.x,
            size.y,
            size.z,
            group_thousands(mesh.triangles)
        ));
        let camera = Camera::framing(mesh.min, mesh.max);
        {
            let mut st = self.state.borrow_mut();
            st.camera = Some(camera);
            st.home = Some(camera);
            st.pending = Some(mesh.vertices);
        }
        self.stack.set_visible_child_name(PAGE_MODEL);
        self.area.queue_render();
    }

    fn show_error(&self, message: &str) {
        log::warn!("{message}");
        self.error_page
            .set_description(Some(&glib::markup_escape_text(message)));
        self.stack.set_visible_child_name(PAGE_ERROR);
    }

    fn choose_file(&self) {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("3MF files"));
        filter.add_mime_type("model/3mf");
        filter.add_suffix("3mf");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let dialog = gtk::FileDialog::builder()
            .title("Open 3MF File")
            .modal(true)
            .filters(&filters)
            .default_filter(&filter)
            .build();
        let viewer = self.clone();
        dialog.open(Some(&self.window), gio::Cancellable::NONE, move |result| {
            if let Ok(file) = result {
                viewer.open(&file);
            }
        });
    }

    fn setup_gl(&self) {
        let state = Rc::clone(&self.state);
        let viewer = self.clone();
        self.area.connect_realize(move |area| {
            area.make_current();
            if let Some(e) = area.error() {
                viewer.show_error(&format!("OpenGL is not available: {e}"));
                return;
            }
            let gles = area
                .context()
                .is_some_and(|c| c.api().contains(gdk::GLAPI::GLES));
            match Renderer::new(gles) {
                Ok(renderer) => state.borrow_mut().renderer = Some(renderer),
                Err(e) => viewer.show_error(&format!("OpenGL initialisation failed: {e}")),
            }
        });

        let state = Rc::clone(&self.state);
        self.area.connect_unrealize(move |area| {
            area.make_current();
            if let Some(renderer) = state.borrow_mut().renderer.take() {
                renderer.destroy();
            }
        });

        let state = Rc::clone(&self.state);
        self.area.connect_render(move |area, _| {
            let mut st = state.borrow_mut();
            let st = &mut *st;
            let (Some(renderer), Some(camera)) = (st.renderer.as_mut(), st.camera) else {
                return glib::Propagation::Proceed;
            };
            if let Some(vertices) = st.pending.take() {
                renderer.upload(&vertices);
            }
            let scale = area.scale_factor();
            let (width, height) = (area.width() * scale, area.height() * scale);
            let background = if adw::StyleManager::default().is_dark() {
                [0.13, 0.13, 0.14]
            } else {
                [0.95, 0.95, 0.96]
            };
            renderer.draw(&Frame {
                width,
                height,
                view: camera.view(),
                projection: camera.projection(width as f32 / height.max(1) as f32),
                background,
            });
            glib::Propagation::Stop
        });
    }

    /// Applies `f` to the camera and redraws.
    fn update_camera(&self, f: impl FnOnce(&mut Camera, &mut State)) {
        let mut st = self.state.borrow_mut();
        if let Some(mut camera) = st.camera {
            f(&mut camera, &mut st);
            st.camera = Some(camera);
            self.area.queue_render();
        }
    }

    fn setup_input(&self) {
        // Drag: left button rotates; middle, right or Shift+left pans.
        let drag = gtk::GestureDrag::builder().button(0).build();
        let v = self.clone();
        drag.connect_drag_begin(move |g, _, _| {
            let shift = g
                .current_event_state()
                .contains(gdk::ModifierType::SHIFT_MASK);
            let mode = if g.current_button() == gdk::BUTTON_PRIMARY && !shift {
                DragMode::Rotate
            } else {
                DragMode::Pan
            };
            let mut st = v.state.borrow_mut();
            st.gesture_start = st.camera.map(|c| (c, mode));
        });
        let v = self.clone();
        drag.connect_drag_update(move |_, dx, dy| {
            let height = v.area.height() as f32;
            v.update_camera(|camera, st| {
                if let Some((start, mode)) = st.gesture_start {
                    *camera = start;
                    match mode {
                        DragMode::Rotate => camera.rotate(dx as f32, dy as f32),
                        DragMode::Pan => camera.pan(dx as f32, dy as f32, height),
                    }
                }
            });
        });
        self.area.add_controller(drag);

        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        let v = self.clone();
        scroll.connect_scroll(move |_, _, dy| {
            v.update_camera(|camera, _| camera.zoom(1.12f32.powf(dy as f32)));
            glib::Propagation::Stop
        });
        self.area.add_controller(scroll);

        // Touchpad / touchscreen pinch.
        let pinch = gtk::GestureZoom::new();
        let v = self.clone();
        pinch.connect_begin(move |_, _| {
            let mut st = v.state.borrow_mut();
            st.gesture_start = st.camera.map(|c| (c, DragMode::Rotate));
        });
        let v = self.clone();
        pinch.connect_scale_changed(move |_, scale| {
            v.update_camera(|camera, st| {
                if let Some((start, _)) = st.gesture_start {
                    *camera = start;
                    camera.zoom(1.0 / (scale as f32).max(0.01));
                }
            });
        });
        self.area.add_controller(pinch);

        let click = gtk::GestureClick::new();
        let v = self.clone();
        click.connect_pressed(move |_, n_press, _, _| {
            if n_press == 2 {
                v.update_camera(|camera, st| {
                    if let Some(home) = st.home {
                        *camera = home;
                    }
                });
            }
        });
        self.area.add_controller(click);
    }

    /// Quick-look style: Esc, Space, Q or Ctrl+W close the window.
    fn setup_keys(&self) {
        let keys = gtk::EventControllerKey::new();
        let window = self.window.clone();
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let ctrl = modifiers.contains(gdk::ModifierType::CONTROL_MASK);
            let close = matches!(key, gdk::Key::Escape | gdk::Key::space | gdk::Key::q)
                || (ctrl && matches!(key, gdk::Key::w));
            if close {
                window.close();
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        self.window.add_controller(keys);
    }

    fn setup_drop(&self) {
        let target = gtk::DropTarget::new(gio::File::static_type(), gdk::DragAction::COPY);
        let v = self.clone();
        target.connect_drop(move |_, value, _, _| match value.get::<gio::File>() {
            Ok(file) => {
                v.open(&file);
                true
            }
            Err(_) => false,
        });
        self.window.add_controller(target);
    }
}
