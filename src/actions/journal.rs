//! Record of every change OSBox makes, with the previous state for undo.
//! Stored as JSON lines in ~/Library/Application Support/osbox/journal.jsonl.
use serde_json::{json, Value};
use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

const KEEP: usize = 200;

fn path() -> Result<PathBuf, String> {
    if let Ok(custom) = std::env::var("OSBOX_JOURNAL") {
        return Ok(PathBuf::from(custom));
    }
    Ok(dirs::data_dir()
        .ok_or("No Application Support folder")?
        .join("osbox")
        .join("journal.jsonl"))
}

fn load() -> Result<Vec<Value>, String> {
    let path = path()?;
    match fs::read_to_string(&path) {
        Ok(text) => Ok(text
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn save(entries: &[Value]) -> Result<(), String> {
    let path = path()?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let start = entries.len().saturating_sub(KEEP);
    let text: String = entries[start..]
        .iter()
        .map(|e| format!("{e}\n"))
        .collect();
    let temp = path.with_extension("tmp");
    fs::write(&temp, text).map_err(|e| e.to_string())?;
    fs::rename(&temp, &path).map_err(|e| e.to_string())
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `undo` is `Value::Null` when the change cannot be reversed.
pub fn record(action: &str, text: &str, undo: Value) -> Result<(), String> {
    let mut entries = load()?;
    entries.push(json!({"time": now(), "action": action, "text": text, "undo": undo, "undone": false}));
    save(&entries)
}

pub fn last_undoable() -> Result<Option<(usize, Value)>, String> {
    let entries = load()?;
    Ok(entries
        .iter()
        .enumerate()
        .rev()
        .find(|(_, e)| !e["undo"].is_null() && e["undone"] != true)
        .map(|(i, e)| (i, e.clone())))
}

pub fn mark_undone(index: usize) -> Result<(), String> {
    let mut entries = load()?;
    if let Some(entry) = entries.get_mut(index) {
        entry["undone"] = json!(true);
    }
    save(&entries)
}

pub fn describe(count: usize) -> Result<String, String> {
    let entries = load()?;
    if entries.is_empty() {
        return Ok("OSBox hasn't changed anything yet.".into());
    }
    let mut lines = vec![format!(
        "Last {} changes (newest first):",
        count.min(entries.len())
    )];
    for e in entries.iter().rev().take(count) {
        let when = super::files::when(e["time"].as_u64().unwrap_or(0));
        let note = if e["undone"] == true {
            " (undone)"
        } else if e["undo"].is_null() {
            ""
        } else {
            " (can undo)"
        };
        lines.push(format!(
            "  {when} — {}{note}",
            e["text"].as_str().unwrap_or("?")
        ));
    }
    lines.push("\nType “undo” to reverse the newest change marked “can undo”.".into());
    Ok(lines.join("\n"))
}
