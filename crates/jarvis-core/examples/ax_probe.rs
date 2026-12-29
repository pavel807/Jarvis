#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    use anyhow::ensure;
    for (code, hint) in [
        (-25211, "Универсальный доступ"),
        (-1743, "Автоматизация"),
        (-10004, "Автоматизация"),
        (-600, "не запущено"),
    ] {
        let error = jarvis_core::auto::ax::run_ax(&format!("error \"probe\" number {code}"))
            .expect_err("synthetic error")
            .to_string();
        println!("{code}: {error}");
        ensure!(
            error.contains(hint) && !error.contains(&code.to_string()),
            "wrong permission hint"
        );
    }
    Ok(())
}
#[cfg(not(target_os = "macos"))]
fn main() {}
