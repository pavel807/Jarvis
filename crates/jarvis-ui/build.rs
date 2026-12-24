// crates/jarvis-ui/build.rs
// jarvis-core copies audio.cpp beside the executable. The final Mach-O
// executable needs its own LC_RPATH when launched without Cargo.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        windows_icon();
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg-bin=jarvis-ui=-Wl,-rpath,@loader_path");
    }
}

fn windows_icon() {
    use std::{env, fs, path::PathBuf, process::Command};
    println!("cargo:rerun-if-changed=assets/app/Jarvis.ico");
    println!("cargo:rerun-if-env-changed=RC");
    println!("cargo:rerun-if-env-changed=WINDRES");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    // Keep resource paths relative, even for projects in non-ASCII directories.
    fs::copy("assets/app/Jarvis.ico", out.join("Jarvis.ico")).unwrap();
    fs::write(out.join("Jarvis.rc"), "1 ICON \"Jarvis.ico\"\n").unwrap();
    let msvc = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    let (var, tool, file) = if msvc {
        ("RC", "rc.exe", "Jarvis.res")
    } else {
        ("WINDRES", "windres", "Jarvis.o")
    };
    let mut rc = Command::new(env::var_os(var).unwrap_or_else(|| tool.into()));
    rc.current_dir(&out);
    if msvc {
        rc.args(["/nologo", "/fo", "Jarvis.res", "Jarvis.rc"]);
    } else {
        rc.args(["-i", "Jarvis.rc", "-O", "coff", "-o", "Jarvis.o"]);
    }
    match rc.status() {
        Ok(status) if status.success() => println!(
            "cargo:rustc-link-arg-bin=jarvis-ui={}",
            out.join(file).display()
        ),
        _ => println!(
            "cargo:warning=No Windows icon embedded. Set {var} to the path to {tool} and rebuild."
        ),
    }
}
