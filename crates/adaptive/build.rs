mod machining;
fn main() {
    println!("cargo:rerun-if-changed=machining.rs");
    machining::bake();
    // Preserve the usage descriptions even for a standalone Cargo launch.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=Info.plist");
        let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        for arg in [
            "-sectcreate",
            "__TEXT",
            "__info_plist",
            &format!("{dir}/Info.plist"),
        ] {
            println!("cargo:rustc-link-arg-bin=island=-Xlinker");
            println!("cargo:rustc-link-arg-bin=island={arg}");
        }
    }
}
