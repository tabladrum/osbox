//! Optional small-model step for requests the phrase router doesn't recognise.
//! The bundled router model rewrites the request as one catalog phrase (or
//! "none"); the phrase router then checks that phrase like any typed request,
//! so the model can only ever select actions that exist.
use crate::process;
use std::{io::Write, path::PathBuf, process::Command, time::Duration};

pub const SYSTEM: &str = include_str!("../../training/router-system.txt");

fn paths() -> (PathBuf, PathBuf) {
    let exe = std::env::current_exe().and_then(std::fs::canonicalize).unwrap_or_default();
    let runtime = std::env::var_os("OSBOX_PLANNER_RUNTIME")
        .map(PathBuf::from)
        .unwrap_or_else(|| exe.with_file_name("osbox-infer"));
    // The full app bundles the model; the light app finds it where "Add language
    // model…" (or the osbox-model Homebrew cask) put it.
    let bundled = exe.parent().unwrap_or(&exe).join("../Resources/router.gguf");
    let added = dirs::data_dir().unwrap_or_default().join("osbox/router.gguf");
    let model = std::env::var_os("OSBOX_ROUTER_MODEL")
        .map(PathBuf::from)
        .unwrap_or_else(|| if bundled.is_file() || !added.is_file() { bundled } else { added });
    (runtime, model)
}

pub fn available() -> bool {
    let (runtime, model) = paths();
    runtime.is_file() && model.is_file()
}

/// Returns the catalog phrase the model chose, or None for "none" or failure.
pub fn rephrase(request: &str) -> Option<String> {
    let (runtime, model) = paths();
    let request: String = request.chars().take(600).collect();
    let prompt = format!(
        "<|im_start|>system\n{SYSTEM}<|im_end|>\n<|im_start|>user\n{request}<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n"
    );
    let mut file = tempfile::NamedTempFile::new().ok()?;
    file.write_all(prompt.as_bytes()).ok()?;
    let output = process::run(
        Command::new(runtime).arg("-m").arg(model).arg("-f").arg(file.path()).args([
            "-n", "48", "-c", "1024", "--temp", "0", "--seed", "42", "--no-conversation",
            "--no-display-prompt", "--simple-io", "--no-perf", "--verbosity", "0",
            "--log-colors", "off", "--offline", "--no-warmup",
        ]),
        Duration::from_secs(30),
        8192,
    )
    .ok()?;
    if output.code != Some(0) {
        return None;
    }
    let phrase = output
        .stdout
        .replace("[end of text]", "")
        .replace("<|im_end|>", "")
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())?
        .trim_matches(|c| c == '"' || c == '“' || c == '”')
        .to_string();
    (!phrase.eq_ignore_ascii_case("none") && phrase.len() <= 300).then_some(phrase)
}
