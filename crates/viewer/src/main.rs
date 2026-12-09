//! `vitrine [FILE...]` — minimal 3MF viewer. No settings: open, look, close.
//!
//! Linux: GTK4 + libadwaita (`window.rs`). Windows: winit + WGL (`win.rs`).
//! Both share the camera, the mesh preparation and the OpenGL renderer.

// No console window behind the viewer when started from Explorer.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

mod camera;
mod gl;
mod mesh;
#[cfg(windows)]
mod win;
#[cfg(not(windows))]
mod window;

pub const APP_ID: &str = "io.github.stentnz.Vitrine";

#[cfg(not(windows))]
fn main() -> gtk::glib::ExitCode {
    use adw::prelude::*;
    use gtk::gio;

    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();

    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();

    // One window per file, all served by a single process.
    app.connect_open(|app, files, _| {
        for file in files {
            let viewer = window::Viewer::new(app);
            viewer.open(file);
            viewer.present();
        }
    });
    app.connect_activate(|app| window::Viewer::new(app).present());

    app.run()
}

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let files = std::env::args_os()
        .skip(1)
        .map(std::path::PathBuf::from)
        .collect();
    match win::run(files) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            win::error_box(None, &format!("Vitrine cannot start: {e}"));
            std::process::ExitCode::FAILURE
        }
    }
}
