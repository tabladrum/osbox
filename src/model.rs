#[cfg(target_os = "linux")]
pub use crate::legacy::WEIGHTS as DATA;
#[cfg(target_os = "macos")]
pub const DATA: &str = include_str!("../training/generated/macos.model");
#[cfg(target_os = "windows")]
pub const DATA: &str = include_str!("../training/generated/windows.model");

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn active() -> Result<&'static osbox::language::ActiveModel, String> {
    use osbox::language::{installed_path, load_active, ActiveModel};
    use std::sync::OnceLock;
    static INSTANCE: OnceLock<Result<ActiveModel, String>> = OnceLock::new();
    INSTANCE
        .get_or_init(|| {
            let os = std::env::consts::OS;
            let path = installed_path(os)?;
            load_active(os, DATA, &path)
                .map_err(|e| format!("Model unavailable: {e}. Check {}", path.display()))
        })
        .as_ref()
        .map_err(Clone::clone)
}
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub fn predict(input: &str) -> Result<(&'static str, f64), String> {
    let m = &active()?.model;
    let c = m.rank(input);
    let label = m.classify(&c);
    if label == "reject" {
        return Err("I could not match the whole request. Type Help for examples.".into());
    }
    Ok((label, f64::from(c.score) / 1000.))
}
pub fn description() -> String {
    #[cfg(target_os = "linux")]
    {
        format!("bundled Linux classifier ({} bytes)", DATA.len())
    }
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        active()
            .map(|a| {
                format!(
                    "{} {} classifier ({} bytes)",
                    a.source, a.model.platform, a.bytes
                )
            })
            .unwrap_or_else(|e| e)
    }
}
