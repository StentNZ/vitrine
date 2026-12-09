//! Install and uninstall steps.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};

use crate::shell;

pub const APP_NAME: &str = "Vitrine";
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Must match `CLSID_THUMBNAIL_PROVIDER` in crates/winthumb and windows/common.ps1.
const THUMB_CLSID: &str = "{BA505B3E-3F3E-49F2-9F9B-42DFD4EB99EA}";
/// Shell extension slot for `IThumbnailProvider` handlers.
const THUMB_SLOT: &str = "{E357FCCD-A995-4576-B01F-234630154E96}";
const PROG_ID: &str = "Vitrine.Model";
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Vitrine";
const CLASSES: &str = r"Software\Classes";
const UNINSTALLER: &str = "uninstall.exe";
const SHORTCUT: &str = "Vitrine.lnk";

#[cfg(payload)]
const PAYLOAD: &[(&str, &[u8])] = &[
    (
        "vitrine.exe",
        include_bytes!(concat!(env!("PAYLOAD_DIR"), "/vitrine.exe")),
    ),
    (
        "vitrine_thumbs.dll",
        include_bytes!(concat!(env!("PAYLOAD_DIR"), "/vitrine_thumbs.dll")),
    ),
    (
        "vitrine-thumbnailer.exe",
        include_bytes!(concat!(env!("PAYLOAD_DIR"), "/vitrine-thumbnailer.exe")),
    ),
];
#[cfg(not(payload))]
const PAYLOAD: &[(&str, &[u8])] = &[];

#[derive(Debug, Default)]
struct Args {
    uninstall: bool,
    quiet: bool,
    /// Internal: this is the temporary copy the uninstaller relaunched as.
    from_temp: bool,
}

fn parse_args() -> Args {
    let mut args = Args::default();
    for a in std::env::args_os().skip(1) {
        match a.to_string_lossy().to_ascii_lowercase().as_str() {
            "--uninstall" | "/uninstall" => args.uninstall = true,
            "--quiet" | "/quiet" | "/s" | "/silent" | "/verysilent" => args.quiet = true,
            "--from-temp" => args.from_temp = true,
            _ => {}
        }
    }
    args
}

pub fn main() -> ExitCode {
    shell::dpi_aware();
    let args = parse_args();
    let result = if args.uninstall {
        uninstall_flow(&args)
    } else {
        install_flow(&args)
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            if !args.quiet {
                shell::error(&e);
            }
            ExitCode::FAILURE
        }
    }
}

fn env_dir(var: &str) -> Result<PathBuf, String> {
    std::env::var_os(var)
        .map(PathBuf::from)
        .ok_or_else(|| format!("%{var}% is not set"))
}

fn install_dir() -> Result<PathBuf, String> {
    Ok(env_dir("LOCALAPPDATA")?.join(r"Programs\Vitrine"))
}

fn shortcut_path() -> Result<PathBuf, String> {
    Ok(env_dir("APPDATA")?
        .join(r"Microsoft\Windows\Start Menu\Programs")
        .join(SHORTCUT))
}

fn hkcu() -> RegKey {
    RegKey::predef(HKEY_CURRENT_USER)
}

fn key_exists(path: &str) -> bool {
    hkcu().open_subkey_with_flags(path, KEY_READ).is_ok()
}

// ---------------------------------------------------------------- install

fn install_flow(args: &Args) -> Result<(), String> {
    if PAYLOAD.is_empty() {
        return Err(
            "This installer was built without the program files. Build it with windows\\package.ps1."
                .into(),
        );
    }
    let dir = install_dir()?;
    let upgrade = dir.join("vitrine.exe").exists();
    if !args.quiet {
        let verb = if upgrade { "Update" } else { "Install" };
        let question = format!(
            "{verb} {APP_NAME} {VERSION} for the current user?\n\n\
             • Preview images for .3mf files in File Explorer\n\
             • A quick 3D viewer (Start menu and \"Open with\")\n\n\
             Location: {}\nNo administrator rights are needed.",
            dir.display()
        );
        if !shell::ask(&question) {
            return Ok(());
        }
    }

    // A thumbnail handler registered for the first time becomes visible to
    // Explorer's isolated thumbnail host only after the next sign-in.
    let first_registration = !key_exists(&format!(r"{CLASSES}\CLSID\{THUMB_CLSID}"));

    install(&dir).map_err(|e| format!("Installation failed: {e}"))?;

    if !args.quiet {
        let mut message = format!("{APP_NAME} {VERSION} is installed.\n\n");
        if first_registration {
            message.push_str(
                "Sign out of Windows and back in (or restart) to see .3mf previews in File Explorer.\n\n",
            );
        }
        message.push_str(
            "To open .3mf files with a double click: right-click a .3mf file → Open with → \
             Choose another app → Vitrine → Always.\n\nStart Vitrine now?",
        );
        if shell::ask(&message) {
            let _ = Command::new(dir.join("vitrine.exe")).spawn();
        }
    }
    Ok(())
}

fn install(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    for (name, bytes) in PAYLOAD {
        write_replacing(&dir.join(name), bytes)?;
    }
    // Keep a copy of ourselves as the uninstaller.
    let me = std::fs::read(std::env::current_exe()?)?;
    write_replacing(&dir.join(UNINSTALLER), &me)?;
    remove_leftovers(dir);

    let exe = dir.join("vitrine.exe");
    let dll = dir.join("vitrine_thumbs.dll");
    register(dir, &exe, &dll)?;

    if let Ok(lnk) = shortcut_path()
        && let Err(e) = shell::create_shortcut(&lnk, &exe, dir, "Minimal viewer for 3MF files")
    {
        // Not fatal: everything else works without the Start menu entry.
        eprintln!("cannot create the Start menu shortcut: {e}");
    }
    shell::notify_assoc_changed();
    Ok(())
}

/// Writes `bytes` to `path`. A file in use (the DLL loaded by Explorer, a
/// running viewer) cannot be overwritten but can be renamed, so it is moved
/// aside and removed later by `remove_leftovers`.
fn write_replacing(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("new");
    std::fs::write(&tmp, bytes)?;
    if std::fs::rename(&tmp, path).is_ok() {
        return Ok(());
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let mut aside = path.as_os_str().to_owned();
    aside.push(format!(".old-{stamp}"));
    std::fs::rename(path, &aside)?;
    std::fs::rename(&tmp, path)
}

fn remove_leftovers(dir: &Path) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            let unfinished = Path::new(&name).extension().is_some_and(|x| x == "new");
            if name.contains(".old-") || unfinished {
                let _ = std::fs::remove_file(e.path()); // still in use: next time
            }
        }
    }
}

fn set_default(path: &str, value: &str) -> io::Result<RegKey> {
    let (key, _) = hkcu().create_subkey(path)?;
    key.set_value("", &value)?;
    Ok(key)
}

fn quoted(p: &Path) -> String {
    format!("\"{}\"", p.display())
}

fn register(dir: &Path, exe: &Path, dll: &Path) -> io::Result<()> {
    // Thumbnail handler (in-process COM server).
    let clsid = format!(r"{CLASSES}\CLSID\{THUMB_CLSID}");
    set_default(&clsid, "Vitrine thumbnail provider")?;
    let server = set_default(
        &format!(r"{clsid}\InprocServer32"),
        &dll.display().to_string(),
    )?;
    server.set_value("ThreadingModel", &"Apartment")?;
    for ext in [r".3mf", r"SystemFileAssociations\.3mf"] {
        set_default(
            &format!(r"{CLASSES}\{ext}\ShellEx\{THUMB_SLOT}"),
            THUMB_CLSID,
        )?;
    }

    // "Open with".
    let open = format!("{} \"%1\"", quoted(exe));
    let prog = set_default(&format!(r"{CLASSES}\{PROG_ID}"), "3MF model")?;
    prog.set_value("FriendlyTypeName", &"3MF model")?;
    set_default(
        &format!(r"{CLASSES}\{PROG_ID}\DefaultIcon"),
        &format!("{},0", quoted(exe)),
    )?;
    set_default(&format!(r"{CLASSES}\{PROG_ID}\shell\open\command"), &open)?;
    let (with, _) = hkcu().create_subkey(format!(r"{CLASSES}\.3mf\OpenWithProgids"))?;
    with.set_value(PROG_ID, &"")?;
    let (app, _) = hkcu().create_subkey(format!(r"{CLASSES}\Applications\vitrine.exe"))?;
    app.set_value("FriendlyAppName", &APP_NAME)?;
    set_default(
        &format!(r"{CLASSES}\Applications\vitrine.exe\shell\open\command"),
        &open,
    )?;
    let (types, _) = hkcu().create_subkey(format!(
        r"{CLASSES}\Applications\vitrine.exe\SupportedTypes"
    ))?;
    types.set_value(".3mf", &"")?;

    // Settings → Apps → Installed apps.
    let uninstaller = quoted(&dir.join(UNINSTALLER));
    let (un, _) = hkcu().create_subkey(UNINSTALL_KEY)?;
    un.set_value("DisplayName", &APP_NAME)?;
    un.set_value("DisplayVersion", &VERSION)?;
    un.set_value("Publisher", &"STNG")?;
    un.set_value("DisplayIcon", &format!("{},0", quoted(exe)))?;
    un.set_value("InstallLocation", &dir.display().to_string())?;
    un.set_value("UninstallString", &format!("{uninstaller} --uninstall"))?;
    un.set_value(
        "QuietUninstallString",
        &format!("{uninstaller} --uninstall --quiet"),
    )?;
    un.set_value("NoModify", &1u32)?;
    un.set_value("NoRepair", &1u32)?;
    un.set_value("EstimatedSize", &(dir_size_kb(dir)))?;
    Ok(())
}

fn dir_size_kb(dir: &Path) -> u32 {
    let bytes: u64 = std::fs::read_dir(dir).map_or(0, |it| {
        it.flatten()
            .filter_map(|e| e.metadata().ok())
            .map(|m| m.len())
            .sum()
    });
    u32::try_from(bytes / 1024).unwrap_or(u32::MAX)
}

// -------------------------------------------------------------- uninstall

fn uninstall_flow(args: &Args) -> Result<(), String> {
    let dir = install_dir()?;
    if !args.quiet
        && !args.from_temp
        && !shell::ask(&format!("Remove {APP_NAME} from this computer?"))
    {
        return Ok(());
    }

    // The uninstaller lives in the folder it deletes: continue from a copy in %TEMP%.
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    if !args.from_temp && me.parent() == Some(dir.as_path()) {
        let copy =
            std::env::temp_dir().join(format!("vitrine-uninstall-{}.exe", std::process::id()));
        std::fs::copy(&me, &copy).map_err(|e| format!("cannot start the uninstaller: {e}"))?;
        let mut cmd = Command::new(&copy);
        cmd.args(["--uninstall", "--from-temp"]);
        if args.quiet {
            cmd.arg("--quiet");
        }
        cmd.spawn()
            .map_err(|e| format!("cannot start the uninstaller: {e}"))?;
        return Ok(());
    }

    let leftovers = uninstall(&dir).map_err(|e| format!("Uninstall failed: {e}"))?;
    if !args.quiet {
        let mut message = format!("{APP_NAME} has been removed.");
        if leftovers {
            message.push_str("\n\nSome files were in use and will be deleted after you sign out.");
        }
        shell::info(&message);
    }
    if args.from_temp {
        schedule_self_delete(&me);
    }
    Ok(())
}

/// Returns whether some files could not be removed yet.
fn uninstall(dir: &Path) -> io::Result<bool> {
    let classes = hkcu().open_subkey(CLASSES)?;
    for key in [
        format!(r"CLSID\{THUMB_CLSID}"),
        format!(r".3mf\ShellEx\{THUMB_SLOT}"),
        format!(r"SystemFileAssociations\.3mf\ShellEx\{THUMB_SLOT}"),
        PROG_ID.to_owned(),
        r"Applications\vitrine.exe".to_owned(),
    ] {
        delete_tree(&classes, &key)?;
    }
    if let Ok(with) =
        classes.open_subkey_with_flags(r".3mf\OpenWithProgids", winreg::enums::KEY_SET_VALUE)
    {
        let _ = with.delete_value(PROG_ID);
    }
    delete_tree(&hkcu(), UNINSTALL_KEY)?;
    if let Ok(lnk) = shortcut_path() {
        let _ = std::fs::remove_file(lnk);
    }
    shell::notify_assoc_changed();

    if !dir.exists() {
        return Ok(false);
    }
    if std::fs::remove_dir_all(dir).is_ok() {
        return Ok(false);
    }
    // Files in use (Explorer's thumbnail host keeps the DLL loaded): move them
    // out of the way where possible, and delete the rest at the next sign-in.
    let trash = std::env::temp_dir().join(format!("vitrine-removed-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&trash);
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            if std::fs::remove_file(e.path()).is_err() {
                let _ = std::fs::rename(e.path(), trash.join(e.file_name()));
            }
        }
    }
    if std::fs::remove_dir(dir).is_ok() {
        return Ok(false);
    }
    let (run_once, _) =
        hkcu().create_subkey(r"Software\Microsoft\Windows\CurrentVersion\RunOnce")?;
    run_once.set_value(
        "vitrineCleanup",
        &format!("cmd /c rmdir /s /q {}", quoted(dir)),
    )?;
    Ok(true)
}

fn delete_tree(parent: &RegKey, path: &str) -> io::Result<()> {
    match parent.delete_subkey_all(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The temporary uninstaller copy deletes itself once it has exited.
fn schedule_self_delete(me: &Path) {
    let mut cmd = OsString::from("/c ping -n 3 127.0.0.1 >nul & del /f /q \"");
    cmd.push(me.as_os_str());
    cmd.push("\"");
    let _ = shell::spawn_hidden("cmd.exe", &cmd);
}
