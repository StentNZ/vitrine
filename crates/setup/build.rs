//! Embeds the release binaries named in `VITRINE_SETUP_PAYLOAD` (a directory)
//! and, on Windows, the installer's icon and version info. (MinGW's default manifest
//! already requests asInvoker, so Windows does not elevate a "setup" exe.)

const PAYLOAD: &[&str] = &[
    "vitrine.exe",
    "vitrine_thumbs.dll",
    "vitrine-thumbnailer.exe",
];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=VITRINE_SETUP_PAYLOAD");
    println!("cargo::rustc-check-cfg=cfg(payload)");

    if let Ok(dir) = std::env::var("VITRINE_SETUP_PAYLOAD") {
        let dir = std::path::PathBuf::from(dir);
        for name in PAYLOAD {
            let file = dir.join(name);
            assert!(file.is_file(), "payload file missing: {}", file.display());
            println!("cargo:rerun-if-changed={}", file.display());
        }
        println!("cargo:rustc-cfg=payload");
        println!("cargo:rustc-env=PAYLOAD_DIR={}", dir.display());
    }

    // Windows targets only (natively or cross-compiled with MinGW).
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=setup.rc");
        println!("cargo:rerun-if-changed=../../data/icons/vitrine.ico");
        embed_resource::compile("setup.rc", embed_resource::NONE)
            .manifest_optional()
            .unwrap_or_else(|e| panic!("cannot compile setup.rc: {e}"));
    }
}
