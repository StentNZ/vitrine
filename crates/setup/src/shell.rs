//! Win32 UI and shell calls: message boxes, the Start menu shortcut, the
//! association-changed notification and a hidden helper process.
#![allow(unsafe_code)]

use std::ffi::OsStr;
use std::io;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;

use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile,
};
use windows::Win32::UI::Shell::{
    IShellLinkW, SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK, MB_YESNO, MESSAGEBOX_STYLE,
    MessageBoxW,
};
use windows::core::{HSTRING, Interface};

use crate::setup::APP_NAME;

fn message_box(text: &str, style: MESSAGEBOX_STYLE) -> bool {
    let title = format!("{APP_NAME} Setup");
    // SAFETY: both strings outlive the call; no owner window.
    unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(title), style) == IDYES }
}

pub fn ask(text: &str) -> bool {
    message_box(text, MB_YESNO | MB_ICONQUESTION)
}

pub fn info(text: &str) {
    message_box(text, MB_OK | MB_ICONINFORMATION);
}

pub fn error(text: &str) {
    message_box(text, MB_OK | MB_ICONERROR);
}

/// Creates (or replaces) a `.lnk` shortcut to `target`.
pub fn create_shortcut(
    lnk: &Path,
    target: &Path,
    workdir: &Path,
    description: &str,
) -> windows::core::Result<()> {
    // SAFETY: plain COM calls on this thread; all strings outlive the calls.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let target_h = HSTRING::from(target.as_os_str());
        link.SetPath(&target_h)?;
        link.SetWorkingDirectory(&HSTRING::from(workdir.as_os_str()))?;
        link.SetDescription(&HSTRING::from(description))?;
        link.SetIconLocation(&target_h, 0)?;
        link.cast::<IPersistFile>()?
            .Save(&HSTRING::from(lnk.as_os_str()), true)
    }
}

/// Tells Explorer that file associations changed (icons, handlers).
pub fn notify_assoc_changed() {
    // SAFETY: documented use with null items.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

/// Starts `program` with a raw (already quoted) command line, without a console window.
pub fn spawn_hidden(program: &str, raw_args: &OsStr) -> io::Result<()> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    Command::new(program)
        .raw_arg(raw_args)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(drop)
}

/// Sharp message boxes on scaled displays (there is no manifest saying so).
pub fn dpi_aware() {
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
    };
    // SAFETY: called once at startup, before any window exists.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}
