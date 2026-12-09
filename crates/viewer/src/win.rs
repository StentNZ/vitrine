//! The Windows viewer: one native window per file (winit), an OpenGL 3.3
//! context per window (WGL, through glutin), and the shared renderer.
//!
//! Same behaviour as the GTK window: left drag rotates; right, middle or
//! Shift+left drag pans; the wheel (or a touchpad pinch, which Windows sends as
//! Ctrl+wheel) zooms; double click restores the initial view; Esc, Space, Q or
//! Ctrl+W close the window. Ctrl+O, or a click on an empty window, opens a
//! file; files can be dropped onto any window. The title bar takes the place of
//! the GTK header: file name, model size and triangle count.

#![allow(unsafe_code)] // Win32 file dialog and message box only (see `shell`).

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::time::Instant;

use glam::Vec3;
use glutin::config::{Config, ConfigTemplateBuilder, GlConfig};
use glutin::context::{
    ContextApi, ContextAttributesBuilder, GlProfile, NotCurrentGlContext, PossiblyCurrentContext,
    PossiblyCurrentGlContext, Version,
};
use glutin::display::{GetGlDisplay, GlDisplay};
use glutin::prelude::GlSurface;
use glutin::surface::{Surface, SwapInterval, WindowSurface};
use glutin_winit::{DisplayBuilder, GlWindow};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows};
use winit::window::{Icon, Theme, Window, WindowAttributes, WindowId};

use crate::camera::Camera;
use crate::gl::{Frame, Renderer};
use crate::mesh::{self, MeshData, Vertex, group_thousands};

const APP_NAME: &str = "Vitrine";
const EMPTY_HINT: &str = "Vitrine — drop a .3mf file here or press Ctrl+O";
/// Pointer travel (logical px) below which a press-release counts as a click.
const CLICK_SLOP: f64 = 4.0;

/// Results of background work, delivered to the event loop.
#[derive(Debug)]
pub enum UserEvent {
    Loaded {
        window: WindowId,
        /// Ignore results of a load that a newer `open` superseded.
        generation: u64,
        result: Result<MeshData, String>,
    },
}

/// Runs the viewer until its last window closes.
///
/// # Errors
/// Fails if no event loop or OpenGL context can be created.
pub fn run(files: Vec<PathBuf>) -> Result<(), String> {
    let event_loop = EventLoop::<UserEvent>::with_user_event()
        .build()
        .map_err(|e| e.to_string())?;
    let mut app = App {
        proxy: event_loop.create_proxy(),
        initial: files,
        gl_config: None,
        windows: HashMap::new(),
        fatal: None,
    };
    event_loop.run_app(&mut app).map_err(|e| e.to_string())?;
    app.fatal.map_or(Ok(()), Err)
}

/// Shows a modal error message (also usable before any window exists).
pub fn error_box(parent: Option<&Window>, message: &str) {
    shell::message_box(parent.and_then(hwnd), message);
}

struct App {
    proxy: EventLoopProxy<UserEvent>,
    /// Files from the command line, opened once the loop is running.
    initial: Vec<PathBuf>,
    /// Pixel format shared by all windows; chosen with the first one.
    gl_config: Option<Config>,
    windows: HashMap<WindowId, Viewer>,
    fatal: Option<String>,
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if !self.windows.is_empty() || self.fatal.is_some() {
            return;
        }
        let files = std::mem::take(&mut self.initial);
        if files.is_empty() {
            match self.new_window(event_loop) {
                // Nothing to show yet: offer a file right away, like a double
                // click on the app's icon would suggest.
                Ok(id) => self.choose_file(id),
                Err(e) => self.fail(event_loop, e),
            }
        } else {
            for file in files {
                match self.new_window(event_loop) {
                    Ok(id) => self.open(id, &file),
                    Err(e) => return self.fail(event_loop, e),
                }
            }
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: UserEvent) {
        let UserEvent::Loaded {
            window,
            generation,
            result,
        } = event;
        let Some(viewer) = self.windows.get_mut(&window) else {
            return; // closed while loading
        };
        if viewer.generation != generation {
            return;
        }
        match result {
            Ok(mesh) => viewer.show_mesh(mesh),
            Err(message) => viewer.show_error(&message),
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(viewer) = self.windows.get_mut(&id) else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => self.close(event_loop, id),
            WindowEvent::Resized(size) => viewer.resize(size.width, size.height),
            WindowEvent::ScaleFactorChanged { .. } | WindowEvent::ThemeChanged(_) => {
                viewer.window.request_redraw();
            }
            WindowEvent::RedrawRequested => viewer.redraw(),
            WindowEvent::ModifiersChanged(m) => viewer.modifiers = m.state(),
            WindowEvent::KeyboardInput { event, .. } => match viewer.key(&event) {
                Some(Command::Close) => self.close(event_loop, id),
                Some(Command::Open) => self.choose_file(id),
                None => {}
            },
            WindowEvent::MouseInput { state, button, .. } => {
                if viewer.mouse_button(state, button) == Some(Command::Open) {
                    self.choose_file(id);
                }
            }
            WindowEvent::CursorMoved { position, .. } => viewer.cursor_moved(position),
            WindowEvent::CursorLeft { .. } => viewer.drag = None,
            WindowEvent::MouseWheel { delta, .. } => viewer.wheel(delta),
            WindowEvent::DroppedFile(path) => self.open(id, &path),
            _ => {}
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    Close,
    Open,
}

impl App {
    fn fail(&mut self, event_loop: &ActiveEventLoop, message: String) {
        self.fatal = Some(message);
        event_loop.exit();
    }

    fn close(&mut self, event_loop: &ActiveEventLoop, id: WindowId) {
        if let Some(viewer) = self.windows.remove(&id) {
            viewer.destroy();
        }
        if self.windows.is_empty() {
            event_loop.exit();
        }
    }

    fn new_window(&mut self, event_loop: &ActiveEventLoop) -> Result<WindowId, String> {
        // Icon resource 1 is embedded by build.rs (windows.rc).
        let icon = Icon::from_resource(1, None).ok();
        let attributes = WindowAttributes::default()
            .with_title(EMPTY_HINT)
            .with_inner_size(LogicalSize::new(960.0, 720.0))
            .with_min_inner_size(LogicalSize::new(240.0, 180.0))
            .with_window_icon(icon.clone())
            .with_taskbar_icon(icon);

        let window = if let Some(config) = &self.gl_config {
            glutin_winit::finalize_window(event_loop, attributes, config)
                .map_err(|e| format!("cannot create a window: {e}"))?
        } else {
            let template = ConfigTemplateBuilder::new()
                .with_depth_size(24)
                .with_transparency(false);
            let (window, config) = DisplayBuilder::new()
                .with_window_attributes(Some(attributes))
                .build(event_loop, template, pick_config)
                .map_err(|e| format!("OpenGL is not available: {e}"))?;
            self.gl_config = Some(config);
            window.ok_or("cannot create a window")?
        };
        let config = self.gl_config.as_ref().ok_or("no OpenGL configuration")?;
        let viewer = Viewer::new(window, config)?;
        let id = viewer.window.id();
        self.windows.insert(id, viewer);
        Ok(id)
    }

    fn choose_file(&mut self, id: WindowId) {
        let Some(viewer) = self.windows.get_mut(&id) else {
            return;
        };
        viewer.drag = None;
        if let Some(path) = shell::open_dialog(hwnd(&viewer.window)) {
            self.open(id, &path);
        }
    }

    /// Loads `path` on a worker thread; the result arrives as a `UserEvent`.
    fn open(&mut self, id: WindowId, path: &Path) {
        let Some(viewer) = self.windows.get_mut(&id) else {
            return;
        };
        viewer.generation += 1;
        viewer.name = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        viewer
            .window
            .set_title(&format!("{} — loading…", viewer.name));

        let proxy = self.proxy.clone();
        let generation = viewer.generation;
        let path = path.to_owned();
        std::thread::spawn(move || {
            let result = mesh::load(&path).map_err(|e| e.to_string());
            // Fails only if the event loop has already exited.
            let _ = proxy.send_event(UserEvent::Loaded {
                window: id,
                generation,
                result,
            });
        });
    }
}

/// Prefers a configuration without multisampling (the renderer does its own
/// MSAA off-screen) and with hardware acceleration.
fn pick_config(configs: Box<dyn Iterator<Item = Config> + '_>) -> Config {
    configs
        .reduce(|best, c| {
            let key = |c: &Config| (c.hardware_accelerated(), c.num_samples() == 0);
            if key(&c) > key(&best) { c } else { best }
        })
        .unwrap_or_else(|| unreachable!("glutin never offers an empty config list"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragMode {
    Rotate,
    Pan,
}

#[derive(Debug, Clone, Copy)]
struct Drag {
    mode: DragMode,
    start: PhysicalPosition<f64>,
    camera: Option<Camera>,
    /// Still within the click slop: releasing counts as a click.
    click: bool,
}

struct Viewer {
    window: Window,
    surface: Surface<WindowSurface>,
    context: PossiblyCurrentContext,
    renderer: Option<Renderer>,
    name: String,
    /// Incremented by every `open`, to drop results of superseded loads.
    generation: u64,
    pending: Option<Vec<Vertex>>,
    camera: Option<Camera>,
    home: Option<Camera>,
    drag: Option<Drag>,
    cursor: PhysicalPosition<f64>,
    modifiers: ModifiersState,
    last_click: Option<(Instant, PhysicalPosition<f64>)>,
}

impl Viewer {
    fn new(window: Window, config: &Config) -> Result<Self, String> {
        let display = config.display();
        let raw = window.window_handle().map_err(|e| e.to_string())?.as_raw();

        // Desktop OpenGL 3.3 core first, OpenGL ES 3.0 (e.g. ANGLE drivers) as fallback.
        let desktop = ContextAttributesBuilder::new()
            .with_profile(GlProfile::Core)
            .with_context_api(ContextApi::OpenGl(Some(Version::new(3, 3))))
            .build(Some(raw));
        let es = ContextAttributesBuilder::new()
            .with_context_api(ContextApi::Gles(Some(Version::new(3, 0))))
            .build(Some(raw));
        // SAFETY (inside glutin): `raw` belongs to `window`, which outlives the context.
        let (context, gles) = match unsafe { display.create_context(config, &desktop) } {
            Ok(c) => (c, false),
            Err(first) => match unsafe { display.create_context(config, &es) } {
                Ok(c) => (c, true),
                Err(_) => return Err(format!("OpenGL 3.3 is not available: {first}")),
            },
        };

        let surface_attributes = window
            .build_surface_attributes(glutin::surface::SurfaceAttributesBuilder::default())
            .map_err(|e| e.to_string())?;
        // SAFETY: the surface is dropped before the window (field order in `destroy`).
        let surface = unsafe { display.create_window_surface(config, &surface_attributes) }
            .map_err(|e| format!("cannot create an OpenGL surface: {e}"))?;
        let context = context
            .make_current(&surface)
            .map_err(|e| format!("cannot activate OpenGL: {e}"))?;
        if let Err(e) = surface.set_swap_interval(&context, SwapInterval::Wait(NonZeroU32::MIN)) {
            log::debug!("vsync unavailable: {e}");
        }

        // SAFETY: the context is current on this thread and the loader returns
        // entry points of that context (or null), as glow requires.
        let gl = unsafe {
            glow::Context::from_loader_function_cstr(|name| display.get_proc_address(name))
        };
        let renderer = Renderer::with_context(gl, gles)
            .map_err(|e| format!("OpenGL initialisation failed: {e}"))?;

        Ok(Self {
            window,
            surface,
            context,
            renderer: Some(renderer),
            name: String::new(),
            generation: 0,
            pending: None,
            camera: None,
            home: None,
            drag: None,
            cursor: PhysicalPosition::new(0.0, 0.0),
            modifiers: ModifiersState::empty(),
            last_click: None,
        })
    }

    fn make_current(&self) -> bool {
        match self.context.make_current(&self.surface) {
            Ok(()) => true,
            Err(e) => {
                log::warn!("cannot make the GL context current: {e}");
                false
            }
        }
    }

    /// Frees GPU resources while the context still exists.
    fn destroy(mut self) {
        if let Some(renderer) = self.renderer.take()
            && self.make_current()
        {
            renderer.destroy();
        }
    }

    fn show_mesh(&mut self, mesh: MeshData) {
        let size = mesh.max - mesh.min;
        self.window.set_title(&format!(
            "{} — {:.1} × {:.1} × {:.1} mm · {} triangles",
            self.name,
            size.x,
            size.y,
            size.z,
            group_thousands(mesh.triangles)
        ));
        let camera = Camera::framing(mesh.min, mesh.max);
        self.camera = Some(camera);
        self.home = Some(camera);
        self.pending = Some(mesh.vertices);
        self.window.request_redraw();
    }

    fn show_error(&mut self, message: &str) {
        log::warn!("{}: {message}", self.name);
        self.window
            .set_title(&format!("{} — cannot open the file", self.name));
        error_box(
            Some(&self.window),
            &format!("Cannot open “{}”.\n\n{message}", self.name),
        );
    }

    fn resize(&mut self, width: u32, height: u32) {
        if let (Some(w), Some(h)) = (NonZeroU32::new(width), NonZeroU32::new(height))
            && self.make_current()
        {
            self.surface.resize(&self.context, w, h);
        }
        self.window.request_redraw();
    }

    fn redraw(&mut self) {
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 || !self.make_current() {
            return;
        }
        let Some(renderer) = self.renderer.as_mut() else {
            return;
        };
        if let Some(vertices) = self.pending.take() {
            renderer.upload(&vertices);
        }
        let (width, height) = (size.width as i32, size.height as i32);
        let background = if self.window.theme() == Some(Theme::Dark) {
            [0.13, 0.13, 0.14]
        } else {
            [0.95, 0.95, 0.96]
        };
        // Without a model the camera is irrelevant; draw just the background.
        let camera = self
            .camera
            .unwrap_or_else(|| Camera::framing(Vec3::ZERO, Vec3::ONE));
        renderer.draw(&Frame {
            width,
            height,
            view: camera.view(),
            projection: camera.projection(width as f32 / height.max(1) as f32),
            background,
        });
        if let Err(e) = self.surface.swap_buffers(&self.context) {
            log::warn!("swap_buffers failed: {e}");
        }
    }

    /// Applies `f` to the camera and redraws.
    fn update_camera(&mut self, f: impl FnOnce(&mut Camera)) {
        if let Some(camera) = &mut self.camera {
            f(camera);
            self.window.request_redraw();
        }
    }

    fn key(&mut self, event: &KeyEvent) -> Option<Command> {
        if event.state != ElementState::Pressed {
            return None;
        }
        let ctrl = self.modifiers.control_key();
        match &event.logical_key {
            Key::Named(NamedKey::Escape | NamedKey::Space) => Some(Command::Close),
            Key::Character(c) if c.eq_ignore_ascii_case("q") && !ctrl => Some(Command::Close),
            Key::Character(c) if c.eq_ignore_ascii_case("w") && ctrl => Some(Command::Close),
            Key::Character(c) if c.eq_ignore_ascii_case("o") && ctrl && !event.repeat => {
                Some(Command::Open)
            }
            _ => None,
        }
    }

    fn mouse_button(&mut self, state: ElementState, button: MouseButton) -> Option<Command> {
        match state {
            ElementState::Pressed => {
                let mode = match button {
                    MouseButton::Left if !self.modifiers.shift_key() => DragMode::Rotate,
                    MouseButton::Left | MouseButton::Right | MouseButton::Middle => DragMode::Pan,
                    _ => return None,
                };
                self.drag = Some(Drag {
                    mode,
                    start: self.cursor,
                    camera: self.camera,
                    click: button == MouseButton::Left,
                });
                None
            }
            ElementState::Released => {
                let drag = self.drag.take()?;
                if !(drag.click && button == MouseButton::Left) {
                    return None;
                }
                if self.camera.is_none() {
                    return Some(Command::Open); // click on an empty window
                }
                self.click();
                None
            }
        }
    }

    /// Double click restores the initial framing.
    fn click(&mut self) {
        let now = Instant::now();
        let slop = CLICK_SLOP * self.window.scale_factor();
        let double = self.last_click.is_some_and(|(t, p)| {
            now.duration_since(t) <= shell::double_click_time()
                && (p.x - self.cursor.x).abs() <= slop
                && (p.y - self.cursor.y).abs() <= slop
        });
        if double {
            self.last_click = None;
            if let Some(home) = self.home {
                self.update_camera(|c| *c = home);
            }
        } else {
            self.last_click = Some((now, self.cursor));
        }
    }

    fn cursor_moved(&mut self, position: PhysicalPosition<f64>) {
        self.cursor = position;
        let Some(drag) = &mut self.drag else {
            return;
        };
        let scale = self.window.scale_factor();
        // Logical pixels, like GTK, so the speed does not depend on the display scale.
        let dx = ((position.x - drag.start.x) / scale) as f32;
        let dy = ((position.y - drag.start.y) / scale) as f32;
        if f64::from(dx.abs().max(dy.abs())) > CLICK_SLOP {
            drag.click = false;
        }
        let (Some(start), mode) = (drag.camera, drag.mode) else {
            return;
        };
        let height = (f64::from(self.window.inner_size().height) / scale) as f32;
        self.update_camera(|camera| {
            *camera = start;
            match mode {
                DragMode::Rotate => camera.rotate(dx, dy),
                DragMode::Pan => camera.pan(dx, dy, height),
            }
        });
    }

    fn wheel(&mut self, delta: MouseScrollDelta) {
        // Positive = away from the user = zoom in (GTK's `dy` has the opposite sign).
        let lines = match delta {
            MouseScrollDelta::LineDelta(_, y) => y,
            MouseScrollDelta::PixelDelta(p) => (p.y / 40.0) as f32,
        };
        self.update_camera(|camera| camera.zoom(1.12f32.powf(-lines)));
    }
}

fn hwnd(window: &Window) -> Option<isize> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

/// Thin wrappers over the Win32 shell UI.
mod shell {
    use std::path::PathBuf;
    use std::time::Duration;

    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoTaskMemFree,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
    };
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    use windows::core::{HSTRING, w};

    fn to_hwnd(handle: Option<isize>) -> Option<HWND> {
        handle.map(|h| HWND(h as *mut _))
    }

    /// Shows the system "Open" dialog; `None` if cancelled or unavailable.
    pub fn open_dialog(parent: Option<isize>) -> Option<PathBuf> {
        // SAFETY: plain COM calls on the UI thread; every returned string is
        // copied and then freed with the allocator COM documents for it.
        unsafe {
            // winit already initialised COM (OLE) on this thread; this only
            // makes sure, and its "already initialised" result is harmless.
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            let filters = [
                COMDLG_FILTERSPEC {
                    pszName: w!("3MF files"),
                    pszSpec: w!("*.3mf"),
                },
                COMDLG_FILTERSPEC {
                    pszName: w!("All files"),
                    pszSpec: w!("*.*"),
                },
            ];
            dialog.SetFileTypes(&filters).ok()?;
            dialog.SetTitle(w!("Open 3MF File")).ok()?;
            let options = dialog.GetOptions().ok()?;
            dialog
                .SetOptions(options | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM)
                .ok()?;
            dialog.Show(to_hwnd(parent)).ok()?; // Err also when cancelled
            let item = dialog.GetResult().ok()?;
            let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let path = name.to_string().ok();
            CoTaskMemFree(Some(name.0.cast()));
            path.map(PathBuf::from)
        }
    }

    pub fn message_box(parent: Option<isize>, message: &str) {
        // SAFETY: both strings outlive the call.
        unsafe {
            MessageBoxW(
                to_hwnd(parent),
                &HSTRING::from(message),
                &HSTRING::from(super::APP_NAME),
                MB_OK | MB_ICONERROR,
            );
        }
    }

    pub fn double_click_time() -> Duration {
        // SAFETY: no arguments, no preconditions.
        Duration::from_millis(u64::from(unsafe { GetDoubleClickTime() }))
    }
}
