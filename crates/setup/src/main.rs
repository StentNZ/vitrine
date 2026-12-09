//! `vitrine-setup.exe` — installs vitrine for the current user, without
//! administrator rights, from binaries embedded at build time.
//!
//! ```text
//! vitrine-setup.exe                       ask, install, offer to start the viewer
//! vitrine-setup.exe --quiet               install silently
//! uninstall.exe --uninstall [--quiet]     remove (registered in "Installed apps")
//! ```
//!
//! What it does is the same as `windows/install.ps1`: files into
//! `%LOCALAPPDATA%\Programs\Vitrine`, the Explorer thumbnail handler and the
//! "Open with" entry under `HKCU\Software\Classes`, a Start menu shortcut, plus
//! an entry in Settings → Apps for uninstalling.

#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

#[cfg(windows)]
mod setup;
#[cfg(windows)]
mod shell;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    setup::main()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("vitrine-setup is a Windows installer; on Linux use `make deb`.");
}
