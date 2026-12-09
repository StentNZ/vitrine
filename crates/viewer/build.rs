//! Windows targets: embeds the application icon and version info into `vitrine.exe`
//! (natively or when cross-compiling with MinGW). Does nothing for other targets.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=windows.rc");
        println!("cargo:rerun-if-changed=../../data/icons/vitrine.ico");
        embed_resource::compile("windows.rc", embed_resource::NONE)
            .manifest_optional()
            .unwrap_or_else(|e| panic!("cannot compile windows.rc: {e}"));
    }
}
