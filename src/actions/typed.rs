//! Typed actions: building an action directly from the intent model's result
//! (operation plus argument spans), with no English sentence in between.
use serde::Deserialize;
use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

/// A fixed string inside an action (written as an alias so the serializer treats
/// it as an owned value rather than borrowing from its input).
pub type Fixed = &'static str;

/// Deserializes a string into a `&'static str` (a few action variants hold fixed
/// strings). Each distinct value is kept once for the life of the process.
pub fn static_str<'de, D: serde::Deserializer<'de>>(d: D) -> Result<&'static str, D::Error> {
    static SEEN: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let s = String::deserialize(d)?;
    let mut seen = SEEN.get_or_init(|| Mutex::new(HashSet::new())).lock().unwrap_or_else(|e| e.into_inner());
    if let Some(k) = seen.get(s.as_str()) {
        return Ok(k);
    }
    let leaked: &'static str = Box::leak(s.into_boxed_str());
    seen.insert(leaked);
    Ok(leaked)
}

use super::{Act, Routed};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};

/// One operation's typed template: the action as data, with holes that the
/// request's details fill. Built and verified by `osbox --derive-typed`
/// (tools/build-typed.py) and stored in typed.json.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Template {
    pub skeleton: Value,
    pub holes: Vec<Hole>,
    /// The operation's name covers actions that differ in a fixed choice (which
    /// task, mine or theirs, on or off). Its template is right for only one of
    /// them, so the interpreter acts on it only when the rules read the request
    /// the same way.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub confirm: bool,
    /// For such an operation: its other actions, each recognised by words that
    /// only its own wording has ("facetime" for a video call).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variants: Vec<Variant>,
    /// The variant words were checked against the examples the rules can read
    /// (tools/build-typed.py); untrusted: only the rules may build it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub trusted: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Variant {
    /// Words that pick this variant (any one of them in the request): seen in
    /// its examples and never in the other actions' examples.
    pub words: Vec<String>,
    /// The variant's action with the same holes; None when it differs by
    /// details the template doesn't hold (a printer, a line number): then
    /// only the operation's own parser can read the request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skeleton: Option<Value>,
}

/// Filler that never tells two variants apart.
const FILLER: &[&str] = &["the", "a", "an", "in", "of", "to", "for", "my", "me", "this", "that", "with", "and", "at", "it", "is", "be", "please", "file", "files", "i", "you", "can", "make"];

/// A wording's words, lowercased, without punctuation.
fn word_set(t: &str) -> Vec<String> {
    t.to_lowercase().split(|c: char| !(c.is_alphanumeric() || c == '\'')).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

/// Which skeleton the request asks for among an operation's variants: the
/// main one, a variant's, or none (a variant that needs the operation's own
/// parser, or two variants at once).
pub fn pick_skeleton<'a>(t: &'a Template, input: &str) -> Option<&'a Value> {
    // Not checked against the examples, or a variant no word tells apart:
    // the main action can't be trusted either.
    if !t.trusted || t.variants.iter().any(|v| v.words.is_empty()) {
        return None;
    }
    let have = word_set(input);
    let matched: Vec<&Variant> = t.variants.iter().filter(|v| v.words.iter().any(|w| have.contains(w))).collect();
    match matched.as_slice() {
        [] => Some(&t.skeleton),
        [one] => one.skeleton.as_ref(),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Hole {
    /// Where in the skeleton the value goes: object keys and array indices.
    pub path: Vec<Value>,
    /// The detail (slot) it comes from.
    pub slot: String,
    /// How the detail's words become a value (see `convert`).
    pub conv: String,
    /// The value when the request doesn't give this detail ("brighter" = +10),
    /// learned from wordings without it; None when the detail is required.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    /// For conv "choice": the fixed values the detail's words stand for,
    /// learned from the operation's examples ("90 degrees", "right" → 90).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub choices: BTreeMap<String, Value>,
}

/// The words a choice is looked up by: lowercase, no punctuation, no "the"/"my".
fn choice_key(t: &str) -> String {
    let cleaned: String = t.to_lowercase().chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '+' || c == '.' { c } else { ' ' }).collect();
    bare(cleaned.trim_matches('.'))
}

/// The fixed value a detail's words stand for: the whole words, or else the
/// longest known choice written inside them. Ambiguous or unknown: None.
pub fn choose(choices: &BTreeMap<String, Value>, text: &str) -> Option<Value> {
    let k = choice_key(text);
    if k.is_empty() {
        return None;
    }
    if let Some(v) = choices.get(&k) {
        return Some(v.clone());
    }
    let padded = format!(" {k} ");
    let found: Vec<(&String, &Value)> = choices.iter().filter(|(key, _)| !key.is_empty() && padded.contains(&format!(" {key} "))).collect();
    // A match inside a longer one ("90" in "90 degrees") is part of it; the
    // rest must agree ("left or right" has no single answer).
    let outer: Vec<&Value> = found.iter().filter(|(key, _)| !found.iter().any(|(other, _)| other.len() > key.len() && format!(" {other} ").contains(&format!(" {key} ")))).map(|f| f.1).collect();
    match outer.first() {
        Some(first) if outer.iter().all(|v| v == first) => Some((*first).clone()),
        _ => None,
    }
}

/// A hole's value from the detail's words (converters, or a learned choice).
fn fill(h: &Hole, text: &str, input: &str) -> Option<Value> {
    if h.conv == "choice" { choose(&h.choices, text) } else { convert(&h.conv, text, input) }
}

/// Why an action could not be built from a reading.
#[derive(Debug, Clone, PartialEq)]
pub enum BuildError {
    /// The operation has no typed template yet.
    Untyped,
    /// A required detail is missing from the request ("open" with no app).
    Missing(String),
    /// A detail could not be read as the kind of value the action needs.
    Invalid(String),
}

fn registry() -> &'static HashMap<String, Template> {
    static R: OnceLock<HashMap<String, Template>> = OnceLock::new();
    R.get_or_init(|| {
        let mut all: HashMap<String, Template> = serde_json::from_str(include_str!("typed.json")).unwrap_or_default();
        for t in all.values_mut() {
            rehome(&mut t.skeleton, false);
            for v in t.variants.iter_mut() {
                if let Some(sk) = v.skeleton.as_mut() {
                    rehome(sk, false);
                }
            }
        }
        all
    })
}

pub fn template(op: &str) -> Option<&'static Template> {
    registry().get(op)
}

/// The converters: how a detail's words become a typed value. Each is small,
/// total and independent of the operation. Order matters only for derivation
/// (the first that reproduces the action wins).
pub const CONVERTERS: &[&str] = &[
    "input", "command", "notfound", "https", "exts", "text", "lower", "upper", "clean", "bare", "capital", "list", "int", "float", "seconds", "minutes", "time", "hour", "minute", "day", "when", "kind", "place", "path", "url", "domain", "unit", "currency", "permission", "page",
];

/// A detail's words as tokens for the date, time and duration readers.
fn tokens(t: &str) -> Vec<String> {
    super::apps::toks(t)
}

/// Without a leading "the", "my", "a"… and without sentence punctuation.
fn bare(t: &str) -> String {
    let cleaned: String = t.chars().filter(|c| !matches!(c, '"' | '“' | '”' | '.' | ',' | '!' | '?')).collect();
    let mut words: Vec<&str> = cleaned.split_whitespace().collect();
    while words.len() > 1 && matches!(words[0].to_lowercase().as_str(), "the" | "my" | "a" | "an" | "our" | "your") {
        words.remove(0);
    }
    words.join(" ")
}

/// `text` is the detail's own words; `input` the whole request (for values that
/// are the request itself, like a pasted error, or that code reads from it under
/// its own rules, like a command line).
pub fn convert(conv: &str, text: &str, input: &str) -> Option<Value> {
    let t = text.trim();
    match conv {
        "input" => return (!input.trim().is_empty()).then(|| json!(input.trim())),
        // The program a "command not found" message names.
        "notfound" => return super::shell::not_found_name(input).map(|c| json!(c)),
        // A command line, checked and cut out by the shell reader (quotes and
        // pipes kept exactly); the tagged words only if that finds nothing.
        "command" => return super::shell::pasted_command(input).or_else(|| super::shell::pasted_command(t)).map(|c| json!(c)),
        _ => {}
    }
    if t.is_empty() {
        return None;
    }
    let value = |v: Result<Value, serde_json::Error>| v.ok();
    match conv {
        "text" => Some(json!(t)),
        "lower" => Some(json!(t.to_lowercase())),
        "upper" => Some(json!(t.to_uppercase())),
        // Without quotes and sentence punctuation ("Dr. Patel" → "Dr Patel").
        "clean" => Some(json!(t.chars().filter(|c| !matches!(c, '"' | '“' | '”' | '.' | ',' | '!' | '?')).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" "))),
        "bare" => Some(json!(bare(t))),
        "capital" => {
            let mut c = t.chars();
            c.next().map(|f| json!(format!("{}{}", f.to_uppercase(), c.as_str().to_lowercase())))
        }
        "list" => Some(json!([bare(t)])),
        // A web address with its scheme: "github.com/me/app" → "https://github.com/me/app"
        "https" => {
            let lower = t.to_ascii_lowercase();
            // Addresses that already say how to reach them (a scheme, or git's
            // "git@host:path") are kept as written.
            if lower.starts_with("https://") || lower.starts_with("http://") || lower.contains("://") || (lower.starts_with("git@") && lower.contains(':')) {
                Some(json!(t))
            } else if !t.contains(char::is_whitespace) && t.split('/').next().is_some_and(|host| host.contains('.') && host.len() > 3) && t.contains('/') {
                Some(json!(format!("https://{t}")))
            } else {
                None
            }
        }
        // "pdfs", ".docx" → the file extension
        "exts" => {
            let lower = t.to_lowercase();
            let plain = lower.trim_start_matches('.');
            match super::files::kind_for(plain) {
                Some(k) if k.exts.len() == 1 => Some(json!(k.exts)),
                _ if !plain.is_empty() && plain.len() <= 5 && plain.chars().all(|c| c.is_ascii_alphanumeric()) => Some(json!([plain])),
                _ => None,
            }
        }
        "int" => first_number(t).filter(|n| n.fract() == 0.0 && *n >= 0.0).map(|n| json!(n as u64)),
        "float" => first_number(t).map(|n| json!(n)),
        // "45 seconds", "half an hour", "2 hours"
        "seconds" => super::apps::parse_duration(&tokens(t)).map(|s| json!(s)),
        "minutes" => super::apps::parse_duration(&tokens(t)).map(|s| json!(s / 60)),
        // "8pm" → [20, 0]
        "time" => super::apps::parse_time(&tokens(t)).map(|(h, m)| json!([h, m])),
        "hour" => super::apps::parse_time(&tokens(t)).map(|(h, _)| json!(h)),
        "minute" => super::apps::parse_time(&tokens(t)).map(|(_, m)| json!(m)),
        "day" => super::apps::parse_day(&tokens(t)).and_then(|d| value(serde_json::to_value(d))),
        // "tomorrow at 5pm" → day and time
        "when" => {
            let w = super::apps::parse_when(&tokens(t));
            (w.day.is_some() || w.time.is_some()).then(|| value(serde_json::to_value(w))).flatten()
        }
        // "pdfs", "photos" → a kind of file
        "kind" => {
            let lower = t.to_lowercase();
            super::files::kind_for(&lower).or_else(|| lower.split_whitespace().find_map(super::files::kind_for)).and_then(|k| value(serde_json::to_value(k)))
        }
        // "downloads", "my desktop", "~/Projects" → a place
        "place" => super::router::place(&super::router::normalize(&format!("in {t}")), &["in"]).and_then(|p| value(serde_json::to_value(p))),
        "path" => match super::router::place(&super::router::normalize(&format!("in {t}")), &["in"]) {
            Some(super::Place::Path(p)) => Some(json!(p)),
            _ => None,
        },
        // "youtube" → "https://youtube.com"; "amazon" → "amazon.com"
        "url" => super::apps::site_url(t).map(|u| json!(u)).or_else(|| super::network::site(t).map(|d| json!(format!("https://{d}")))),
        "domain" => super::network::site(t).map(|d| json!(d)),
        // "miles" → "mi"
        "unit" => super::media::unit(t).and_then(|u| u.names.first().map(|n| json!(n))),
        "currency" => super::media::currency(&t.to_lowercase()).map(|c| json!(c)),
        "permission" => super::settings::permission_index(t).map(|i| json!(i)),
        // "sound", "time zone" → the System Settings page
        "page" => super::settings::page_index(t).map(|i| json!(i)),
        _ => None,
    }
    .map(portable)
}

/// This Mac's home folder written as "~" in stored values, and back.
fn portable(v: Value) -> Value {
    v
}

const HOME: &str = "$HOME";

/// Replaces the home folder by a marker (when the registry is built) or the
/// marker by the home folder (when it is loaded), everywhere in a value.
fn rehome(v: &mut Value, to_marker: bool) {
    let home = dirs::home_dir().map(|h| h.to_string_lossy().into_owned()).unwrap_or_default();
    if home.is_empty() {
        return;
    }
    match v {
        Value::String(s) => {
            if to_marker && (s == &home || s.starts_with(&format!("{home}/"))) {
                *s = format!("{HOME}{}", &s[home.len()..]);
            } else if !to_marker && s.starts_with(HOME) {
                *s = format!("{home}{}", &s[HOME.len()..]);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| rehome(x, to_marker)),
        Value::Object(o) => o.values_mut().for_each(|x| rehome(x, to_marker)),
        _ => {}
    }
}

/// The first number written in the text, in digits ("30%", "1.5 hours") or as a
/// small number word ("five").
fn first_number(t: &str) -> Option<f64> {
    let mut cur = String::new();
    for c in t.chars().chain(std::iter::once(' ')) {
        if c.is_ascii_digit() || (c == '.' && !cur.is_empty() && !cur.contains('.')) {
            cur.push(c);
        } else if !cur.is_empty() {
            return cur.trim_end_matches('.').parse().ok();
        }
    }
    t.to_lowercase().split(|c: char| !(c.is_alphabetic() || c == '-')).find_map(|w| super::router::number(w).map(f64::from))
}

fn get<'a>(v: &'a Value, path: &[Value]) -> Option<&'a Value> {
    path.iter().try_fold(v, |v, key| match key {
        Value::String(k) => v.get(k.as_str()),
        Value::Number(i) => v.get(i.as_u64()? as usize),
        _ => None,
    })
}

fn set(v: &mut Value, path: &[Value], new: Value) -> bool {
    let Some((last, parents)) = path.split_last() else {
        *v = new;
        return true;
    };
    let mut cur = v;
    for key in parents {
        let next = match key {
            Value::String(k) => cur.get_mut(k.as_str()),
            Value::Number(i) => i.as_u64().and_then(|i| cur.get_mut(i as usize)),
            _ => None,
        };
        match next {
            Some(n) => cur = n,
            None => return false,
        }
    }
    match last {
        Value::String(k) => cur.as_object_mut().map(|o| o.insert(k.clone(), new)).is_some(),
        Value::Number(i) => i.as_u64().and_then(|i| cur.get_mut(i as usize)).map(|slot| *slot = new).is_some(),
        _ => false,
    }
}

/// Whether a value is a "which files" choice: the selected item, named files,
/// a folder or a kind of file (storage::Target, media::Src).
fn is_source(v: &Value) -> bool {
    match v {
        Value::String(s) => matches!(s.as_str(), "Selection" | "Selected" | "Installers"),
        Value::Object(o) if o.len() == 1 => matches!(o.keys().next().map(String::as_str), Some("Paths" | "Names" | "Given" | "Folder" | "Kind")),
        _ => false,
    }
}

fn erase_sources(v: &mut Value) {
    if is_source(v) || v.get("$").is_some() {
        *v = json!("§");
        return;
    }
    match v {
        Value::Array(a) => a.iter_mut().for_each(erase_sources),
        Value::Object(o) => o.values_mut().for_each(erase_sources),
        _ => {}
    }
}

/// The operation a family belongs to: families that differ only in which files
/// they act on ("zip the selected file", "zip this folder", "zip report.pdf") are
/// one operation, and code reads the files from the request.
pub fn group_of(family: &str) -> String {
    if !(family.starts_with("Storage(") || family.starts_with("Media(")) {
        return family.to_string();
    }
    const SOURCES: &[&str] = &["(Given)", "(Selected)", "(Selection)", "(Names)", "(Paths)", "(Installers)", "(Folder(Here))", "(Folder(Path))", "(Folder)", "(Kind(Kind))", "(Kind)", "(File)"];
    let mut key = family.to_string();
    while let Some(found) = SOURCES.iter().find(|t| key.contains(**t)) {
        key = key.replacen(found, "", 1);
    }
    key
}

/// Sets which files an action is about from the request itself: files and
/// folders it names, or "this file" / "this folder". The model chooses the
/// operation; which files is read by the same code that reads them everywhere.
pub fn resolve_sources(act: &mut Act, input: &str) {
    let Ok(mut v) = serde_json::to_value(&*act) else { return };
    let r = super::router::normalize(input);
    let area = v.as_object().and_then(|o| o.keys().next()).cloned().unwrap_or_default();
    // Only files and folders the request names replace the model's choice; a
    // kind of file ("archives" in "zip this folder") or "here" never does.
    let replacement = match area.as_str() {
        "Storage" => super::storage::target(&r).and_then(|t| {
            use super::storage::Target as T;
            let explicit = match &t {
                T::Selection => true,
                T::Folder(p) => !matches!(p, super::Place::Here),
                // A name that is already another detail ("rename this to
                // final.docx") is not the file being acted on.
                T::Paths(paths) => {
                    let text = v.to_string();
                    !paths.iter().any(|p| text.contains(&serde_json::to_string(&p.to_string_lossy()).unwrap_or_default()))
                }
                T::Names(_) => true,
                _ => false,
            };
            // A name that is already another detail ("rename this to
            // final.docx") is not a file being acted on.
            let t = match t {
                T::Names(names) => {
                    let text = v.to_string();
                    let kept: Vec<String> = names.into_iter().filter(|n| !text.contains(&serde_json::to_string(n).unwrap_or_default())).collect();
                    if kept.is_empty() { None } else { Some(T::Names(kept)) }
                }
                other => Some(other),
            };
            if explicit { t.and_then(|t| serde_json::to_value(t).ok()) } else { None }
        }),
        "Media" if !super::media::file_refs(input).is_empty() => serde_json::to_value(super::media::src(&r)).ok(),
        _ => None,
    };
    let mut changed = false;
    if let Some(new) = replacement {
        fn swap(v: &mut Value, new: &Value, done: &mut bool) {
            if *done {
                return;
            }
            if is_source(v) {
                *v = new.clone();
                *done = true;
                return;
            }
            match v {
                Value::Array(a) => a.iter_mut().for_each(|x| swap(x, new, done)),
                Value::Object(o) => o.values_mut().for_each(|x| swap(x, new, done)),
                _ => {}
            }
        }
        swap(&mut v, &new, &mut changed);
    }
    // Where: a "place" left at "here" takes the place the request names
    // ("on my desktop", "in Documents").
    if area == "Storage" {
        let inner = v.get_mut("Storage").and_then(|x| x.as_object_mut()).and_then(|o| o.values_mut().next()).and_then(|x| x.as_object_mut());
        if let Some(obj) = inner {
            if obj.get("place") == Some(&json!("Here")) {
                if let Some(p) = super::router::place(&r, &["in", "on", "into", "inside", "to"]).filter(|p| !matches!(p, super::Place::Here)) {
                    if let Ok(pv) = serde_json::to_value(p) {
                        obj.insert("place".into(), pv);
                        changed = true;
                    }
                }
            }
        }
    }
    if changed {
        if let Ok(a) = serde_json::from_value::<Act>(v) {
            *act = a;
        }
    }
}

/// Converters that read the whole request (their readers were written for whole
/// requests: "dark mode every afternoon at 3" needs "afternoon" to read "3").
const WHOLE_FIRST: &[&str] = &["when", "time", "hour", "minute", "day", "seconds", "minutes"];
/// Converters that may fall back to the whole request when the detail wasn't tagged.
const WHOLE_FALLBACK: &[&str] = &["kind", "permission", "unit", "currency", "place", "path", "int", "float", "url", "domain"];

/// Builds the action for an operation from the request's details. No English is
/// generated or parsed: the details go straight into the action's fields, and the
/// result must be a valid action or nothing is built.
pub fn build(op: &str, slots: &[(String, String)], input: &str) -> Result<Act, BuildError> {
    build_with(template(op).ok_or(BuildError::Untyped)?, slots, input)
}

fn build_with(t: &Template, slots: &[(String, String)], input: &str) -> Result<Act, BuildError> {
    // One name, several actions: the request's words pick which.
    let mut v = if t.confirm { pick_skeleton(t, input).ok_or(BuildError::Untyped)?.clone() } else { t.skeleton.clone() };
    for h in &t.holes {
        let conv = h.conv.as_str();
        let tagged = slots.iter().find(|s| s.0 == h.slot).map(|s| s.1.as_str());
        let value = if conv == "choice" {
            match tagged.and_then(|t| choose(&h.choices, t)).or_else(|| choose(&h.choices, input)) {
                Some(v) => Some(v),
                // A value the examples never showed: the operation's own parser reads it.
                None if tagged.is_some() => return Err(BuildError::Untyped),
                None => None,
            }
        } else if matches!(conv, "input" | "command") {
            convert(conv, tagged.unwrap_or(""), input)
        } else if WHOLE_FIRST.contains(&conv) {
            convert(conv, input, input).or_else(|| tagged.and_then(|t| convert(conv, t, input)))
        } else {
            tagged.and_then(|t| convert(conv, t, input)).or_else(|| WHOLE_FALLBACK.contains(&conv).then(|| convert(conv, input, input)).flatten())
        };
        let value = match (value, tagged, &h.default) {
            (Some(v), _, _) => v,
            (None, _, Some(d)) => d.clone(),
            (None, None, None) => return Err(BuildError::Missing(h.slot.clone())),
            (None, Some(_), None) => return Err(BuildError::Invalid(h.slot.clone())),
        };
        if !set(&mut v, &h.path, value) {
            return Err(BuildError::Invalid(h.slot.clone()));
        }
    }
    serde_json::from_value(v).map_err(|_| BuildError::Invalid(t.holes.first().map(|h| h.slot.clone()).unwrap_or_default()))
}

fn walk(v: &Value, path: &mut Vec<Value>, out: &mut Vec<(Vec<Value>, Value)>) {
    out.push((path.clone(), v.clone()));
    match v {
        Value::Object(o) => {
            for (k, c) in o {
                path.push(json!(k));
                walk(c, path, out);
                path.pop();
            }
        }
        Value::Array(a) => {
            for (i, c) in a.iter().enumerate() {
                path.push(json!(i));
                walk(c, path, out);
                path.pop();
            }
        }
        _ => {}
    }
}

/// Derives and verifies one operation's typed template from its examples.
/// Input: {"family", "template" (the English one, used only here to learn what
/// action each example means), "slots": [names], "examples": [{"request", "slots"}]}.
/// Output: {"family", "typed": Template or null, "verified", "total", "why"}.
pub fn derive(row: &Value) -> Value {
    let family = row["family"].as_str().unwrap_or("");
    let english = row["template"].as_str().unwrap_or("");
    let names: Vec<String> = row["slots"].as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect()).unwrap_or_default();
    let fail = |why: &str, total: usize| json!({"family": family, "typed": null, "verified": 0, "total": total, "why": why});
    // What each example means: its slots in the English template, read by the
    // existing parser. (Only here, when the registry is built; never at run time.)
    let mut cases: Vec<(BTreeMap<String, String>, Value, String)> = vec![];
    let examples = row["examples"].as_array().cloned().unwrap_or_default();
    let mut unroutable = 0;
    for e in &examples {
        let slots: BTreeMap<String, String> = e["slots"].as_object().map(|o| o.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string())).collect()).unwrap_or_default();
        // An operation without details: any of its wordings shows its action.
        let mut text = if names.is_empty() { e["request"].as_str().unwrap_or(english).to_string() } else { english.to_string() };
        let mut complete = true;
        for n in &names {
            match slots.get(n) {
                Some(v) => text = text.replace(&format!("{{{n}}}"), v),
                None => complete = false,
            }
        }
        let act = match (complete, super::router::route(&text)) {
            (true, Some(Routed::Act(a))) if crate::intent::family_of(&format!("{a:?}")) == family => a,
            _ => {
                unroutable += 1;
                continue;
            }
        };
        cases.push((slots, serde_json::to_value(&act).unwrap_or(Value::Null), text));
    }
    if cases.is_empty() {
        return fail("no example's template routes to this operation", examples.len());
    }
    // For each slot, the places in the action whose value a converter reproduces
    // from the slot's words in at least 90% of the examples.
    let mut holes: Vec<Hole> = vec![];
    let need = (cases.len() * 9).div_ceil(10).max(1);
    for n in &names {
        let mut counts: BTreeMap<(String, String), (Vec<Value>, usize)> = BTreeMap::new();
        for (slots, act, routed) in &cases {
            let text = slots.get(n).map(String::as_str).unwrap_or("");
            let mut nodes = vec![];
            walk(act, &mut vec![], &mut nodes);
            for (path, value) in &nodes {
                for c in CONVERTERS {
                    if convert(c, text, routed).as_ref() == Some(value) {
                        let key = (serde_json::to_string(path).unwrap_or_default(), c.to_string());
                        counts.entry(key).or_insert_with(|| (path.clone(), 0)).1 += 1;
                    }
                }
            }
        }
        // Best converter per path (most examples; earlier converters win ties),
        // shallowest paths first so a whole value is preferred over its parts.
        let mut best: Vec<(Vec<Value>, String, usize)> = vec![];
        for ((_, conv), (path, count)) in &counts {
            if *count < need {
                continue;
            }
            let rank = |c: &str| CONVERTERS.iter().position(|x| *x == c).unwrap_or(99);
            match best.iter_mut().find(|b| &b.0 == path) {
                Some(b) if *count > b.2 || (*count == b.2 && rank(conv) < rank(&b.1)) => *b = (path.clone(), conv.clone(), *count),
                Some(_) => {}
                None => best.push((path.clone(), conv.clone(), *count)),
            }
        }
        // A plain-text reading that ties with a normalising one ("youtube.com" read
        // as text or as a website) is replaced by the normaliser when the
        // normaliser also reproduces the value from its bare form ("youtube").
        for b in best.iter_mut().filter(|b| matches!(b.1.as_str(), "text" | "clean" | "bare" | "lower" | "list")) {
            let key = serde_json::to_string(&b.0).unwrap_or_default();
            for alt in ["https", "url", "domain", "exts"] {
                if !counts.iter().any(|((p, c), (_, n))| c == alt && *n >= b.2 && *p == key) {
                    continue;
                }
                let mut ok = 0;
                for (slots, act, routed) in &cases {
                    let Some(text) = slots.get(n) else { continue };
                    let probe = text.trim_start_matches("https://").trim_start_matches("http://").trim_start_matches("www.");
                    let probe = probe.strip_suffix(".com").unwrap_or(probe);
                    if get(act, &b.0).is_some_and(|want| convert(alt, probe, routed).as_ref() == Some(want)) {
                        ok += 1;
                    }
                }
                if ok >= need {
                    b.1 = alt.to_string();
                    break;
                }
            }
        }
        best.sort_by_key(|b| b.0.len());
        for (path, conv, _) in best {
            if !holes.iter().any(|h| h.slot == *n && path.starts_with(&h.path)) {
                holes.push(Hole { path, slot: n.clone(), conv, default: None, choices: BTreeMap::new() });
            }
        }
        // No converter explains this detail: a fixed choice (an angle, a DNS
        // provider, a view) learned from the examples, at a single value of
        // the action that takes few distinct values and follows the words.
        // Times, dates and durations are read by their own parsers, never memorised.
        if !holes.iter().any(|h| h.slot == *n) && !matches!(n.as_str(), "when" | "time" | "date" | "newtime" | "duration" | "number") {
            let mut leaves: BTreeMap<String, (Vec<Value>, Vec<(String, Value)>)> = BTreeMap::new();
            for (slots, act, _) in &cases {
                let Some(text) = slots.get(n) else { continue };
                let mut nodes = vec![];
                walk(act, &mut vec![], &mut nodes);
                for (path, value) in nodes {
                    let scalar = matches!(value, Value::String(_) | Value::Number(_) | Value::Bool(_)) || value.as_array().is_some_and(|a| a.len() == 1 && !a[0].is_object() && !a[0].is_array());
                    if scalar && !path.is_empty() {
                        leaves.entry(serde_json::to_string(&path).unwrap_or_default()).or_insert_with(|| (path.clone(), vec![])).1.push((choice_key(text), value));
                    }
                }
            }
            let mut found: Option<(Vec<Value>, BTreeMap<String, Value>, usize)> = None;
            for (_, (path, pairs)) in leaves {
                let distinct: Vec<&Value> = pairs.iter().map(|p| &p.1).fold(vec![], |mut acc, v| {
                    if !acc.contains(&v) {
                        acc.push(v);
                    }
                    acc
                });
                // A value that never changes isn't this detail; one per example is a name, not a choice.
                if distinct.len() < 2 || distinct.len() > 16 || distinct.len() * 2 > pairs.len() {
                    continue;
                }
                let mut table: BTreeMap<String, BTreeMap<String, (Value, usize)>> = BTreeMap::new();
                for (k, v) in &pairs {
                    table.entry(k.clone()).or_default().entry(v.to_string()).or_insert_with(|| (v.clone(), 0)).1 += 1;
                }
                let choices: BTreeMap<String, Value> = table.iter().map(|(k, vs)| (k.clone(), vs.values().max_by_key(|x| x.1).map(|x| x.0.clone()).unwrap_or(Value::Null))).collect();
                let consistent = pairs.iter().filter(|(k, v)| choices.get(k) == Some(v)).count();
                if consistent >= need && found.as_ref().is_none_or(|f| consistent > f.2 || (consistent == f.2 && path.len() < f.0.len())) {
                    found = Some((path, choices, consistent));
                }
            }
            if let Some((path, choices, _)) = found {
                holes.push(Hole { path, slot: n.clone(), conv: "choice".into(), default: None, choices });
            }
        }
    }
    // The skeleton: the action with its holes blanked. It must be the same for
    // (nearly) every example, or details are being lost somewhere.
    let blank = |act: &Value| {
        let mut v = act.clone();
        for h in &holes {
            set(&mut v, &h.path, json!({"$": h.slot}));
        }
        v
    };
    let mut groups: Vec<(Value, usize)> = vec![];
    for (_, act, _) in &cases {
        let b = blank(act);
        match groups.iter_mut().find(|g| g.0 == b) {
            Some(g) => g.1 += 1,
            None => groups.push((b, 1)),
        }
    }
    groups.sort_by(|a, b| b.1.cmp(&a.1));
    let skeleton = groups[0].0.clone();
    // Defaults: what the action holds at a number's place when the wording gives
    // no number ("make it brighter"), if such wordings agree.
    let plain: Vec<Value> = row["plain"].as_array().cloned().unwrap_or_default();
    let mut defaults: Vec<(usize, Value)> = vec![];
    for (hi, h) in holes.iter().enumerate().filter(|(_, h)| matches!(h.conv.as_str(), "int" | "float" | "seconds" | "minutes")) {
        let mut seen: Vec<(Value, usize)> = vec![];
        let mut total = 0;
        for req in plain.iter().filter_map(|p| p.as_str()) {
            if fill(h, req, req).is_some() {
                continue;
            }
            if let Some(Routed::Act(a)) = super::router::route(req) {
                if crate::intent::family_of(&format!("{a:?}")) != family {
                    continue;
                }
                if let Some(v) = serde_json::to_value(&a).ok().as_ref().and_then(|j| get(j, &h.path)).cloned() {
                    total += 1;
                    match seen.iter_mut().find(|s| s.0 == v) {
                        Some(s) => s.1 += 1,
                        None => seen.push((v, 1)),
                    }
                }
            }
        }
        seen.sort_by(|a, b| b.1.cmp(&a.1));
        if let Some((v, n)) = seen.first() {
            // (Fixed choices get no default: their plain wordings can depend on
            // today's date, "next month", and don't show a stable value.)
            if total >= 2 && *n * 10 >= total * 7 {
                defaults.push((hi, v.clone()));
            }
        }
    }
    // Other actions under the same name (its other canonical wordings): if any
    // differs outside the holes, one template can't stand for the operation.
    let mut differs: Vec<String> = vec![];
    let mut variants: Vec<Variant> = vec![];
    let mut variant_shape: Vec<Value> = vec![];
    let main_words = word_set(english);
    for phrase in row["variants"].as_array().into_iter().flatten().filter_map(|p| p.as_str()) {
        if let Some(Routed::Act(a)) = super::router::route(phrase) {
            if crate::intent::family_of(&format!("{a:?}")) == family {
                let raw = blank(&serde_json::to_value(&a).unwrap_or(Value::Null));
                let mut b = raw.clone();
                let mut k = skeleton.clone();
                erase_sources(&mut b);
                erase_sources(&mut k);
                if b != k {
                    differs.push(phrase.to_string());
                    // Words of the variant's own details ("sam", "3", "canon")
                    // don't pick it; nor do the main wording's words or filler.
                    let mut leaves = vec![];
                    walk(&serde_json::to_value(&a).unwrap_or(Value::Null), &mut vec![], &mut leaves);
                    let detail_words: Vec<String> = leaves.iter().filter_map(|(_, v)| match v {
                        // An enum's name ("Sleep") is the choice itself, not a detail.
                        Value::String(s) if s.chars().next().is_some_and(char::is_uppercase) && s.chars().all(|c| c.is_ascii_alphanumeric()) && !phrase.contains(s.as_str()) => None,
                        Value::String(s) => Some(word_set(s)),
                        Value::Number(n) => Some(vec![n.to_string()]),
                        _ => None,
                    }).flatten().collect();
                    let words: Vec<String> = word_set(phrase).into_iter().filter(|w| !main_words.contains(w) && !FILLER.contains(&w.as_str()) && !detail_words.contains(w) && !w.chars().any(|c| c.is_ascii_digit()) && !matches!(w.as_str(), "am" | "pm")).collect();
                    // Fixed choices only, or also details the template lacks?
                    let (mut kb, mut bb) = (vec![], vec![]);
                    walk(&k, &mut vec![], &mut kb);
                    walk(&b, &mut vec![], &mut bb);
                    let phrase_words = word_set(phrase);
                    let carries_detail = bb.iter().filter(|(path, v)| !v.is_object() && !v.is_array() && kb.iter().find(|(p2, _)| p2 == path).map(|(_, kv)| kv) != Some(v)).any(|(_, v)| match v {
                        // An enum's name echoing a word ("Sleep" for "sleep") is a
                        // fixed choice; the wording's own text ("Canon") is a detail.
                        Value::String(s) => {
                            let identifier = s.chars().next().is_some_and(char::is_uppercase) && s.chars().all(|c| c.is_ascii_alphanumeric());
                            (!identifier || phrase.contains(s.as_str())) && word_set(s).iter().any(|w| w.len() > 1 && phrase_words.contains(w))
                        }
                        Value::Number(n) => phrase_words.contains(&n.to_string()),
                        _ => false,
                    });
                    let mut stored_v = raw.clone();
                    rehome(&mut stored_v, true);
                    variants.push(Variant { words, skeleton: if carries_detail { None } else { Some(stored_v) } });
                    variant_shape.push(b.clone());
                }
            }
        }
    }
    let mut stored = skeleton.clone();
    rehome(&mut stored, true);
    let mut final_holes = holes.clone();
    for (hi, v) in defaults {
        final_holes[hi].default = Some(v);
    }
    for v in variants.iter_mut() {
        v.words.sort();
        v.words.dedup();
    }
    // Learn each variant's words from the examples the rules read: words in
    // that variant's examples (at least twice, or in its own wording) and
    // never in another action's examples.
    if !variants.is_empty() {
        let mut main_shape = skeleton.clone();
        erase_sources(&mut main_shape);
        let mut counts: Vec<BTreeMap<String, usize>> = vec![BTreeMap::new(); variants.len() + 2];
        let mut seen: Vec<(usize, Vec<String>)> = vec![];
        for e in &examples {
            let Some(req) = e["request"].as_str() else { continue };
            let Some(Routed::Act(a)) = super::router::route(req) else { continue };
            if crate::intent::family_of(&format!("{a:?}")) != family {
                continue;
            }
            let mut c = blank(&serde_json::to_value(&a).unwrap_or(Value::Null));
            erase_sources(&mut c);
            let class = if c == main_shape { 0 } else { variant_shape.iter().position(|v| *v == c).map(|i| i + 1).unwrap_or(variants.len() + 1) };
            let mut ws = word_set(req);
            ws.sort();
            ws.dedup();
            for w in &ws {
                *counts[class].entry(w.clone()).or_default() += 1;
            }
            seen.push((class, ws));
        }
        // The main action's own words: in its examples, never in another's.

        for (i, v) in variants.iter_mut().enumerate() {
            let own = &counts[i + 1];
            // In any other action's example: not a telling word. (Explaining
            // such conflicts away with the main action's words, like "audio" in
            // "facetime audio call", was tried: from a few dozen examples it
            // learned incidental words like "on" and "computer".)
            let elsewhere = |w: &str| seen.iter().any(|(class, ws)| *class != i + 1 && ws.iter().any(|x| x == w));
            let mut words: Vec<String> = v.words.iter().filter(|w| !elsewhere(w)).cloned().collect();
            // Short words ("on", "to") are too common to tell actions apart.
            words.extend(own.iter().filter(|(w, n)| **n >= 2 && w.len() > 2 && !elsewhere(w) && !FILLER.contains(&w.as_str()) && !w.chars().any(|c| c.is_ascii_digit()) && !matches!(w.as_str(), "am" | "pm")).map(|(w, _)| w.clone()));
            words.sort();
            words.dedup();
            v.words = words;
        }
    }
    let mut typed = Template { skeleton: stored, holes: final_holes, confirm: !differs.is_empty(), variants, trusted: true };
    if typed.confirm {
        // Check the variant choice on every example the rules read as this
        // operation: the fixed parts of the action must match theirs.
        let mut live = typed.clone();
        rehome(&mut live.skeleton, false);
        for v in live.variants.iter_mut() {
            if let Some(sk) = v.skeleton.as_mut() {
                rehome(sk, false);
            }
        }
        let (mut n, mut agree) = (0, 0);
        for e in &examples {
            let Some(req) = e["request"].as_str() else { continue };
            let Some(Routed::Act(a)) = super::router::route(req) else { continue };
            if crate::intent::family_of(&format!("{a:?}")) != family {
                continue;
            }
            n += 1;
            let slots: Vec<(String, String)> = e["slots"].as_object().map(|o| o.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string())).collect()).unwrap_or_default();
            if let Ok(built) = build_with(&live, &slots, req) {
                let (mut x, mut y) = (blank(&serde_json::to_value(&built).unwrap_or(Value::Null)), blank(&serde_json::to_value(&a).unwrap_or(Value::Null)));
                erase_sources(&mut x);
                erase_sources(&mut y);
                agree += (x == y) as usize;
            }
        }
        typed.trusted = n >= 5 && agree * 10 >= n * 9;
    }
    // Verify: building from each example's details gives exactly its action.
    let mut verified = 0;
    for (slots, act, routed) in &cases {
        let mut v = skeleton.clone();
        let ok = holes.iter().all(|h| slots.get(&h.slot).and_then(|t| fill(h, t, routed)).is_some_and(|val| set(&mut v, &h.path, val)));
        if ok && &v == act && serde_json::from_value::<Act>(v).is_ok() {
            verified += 1;
        }
    }
    let unused: Vec<&String> = names.iter().filter(|n| !holes.iter().any(|h| &h.slot == *n)).collect();
    let total = examples.len();
    let good = verified * 10 >= cases.len() * 9;
    json!({
        "family": family,
        "typed": if good { serde_json::to_value(&typed).unwrap_or(Value::Null) } else { Value::Null },
        "verified": verified, "total": total, "unroutable": unroutable,
        "skeletons": groups.len(), "unused_slots": unused, "differs": differs,
        "why": if good { "" } else if groups.len() > 1 { "details change the action in ways no converter explains" } else { "a detail's value is not reproduced" },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slots(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn every_template_builds_an_action_or_names_what_is_missing() {
        // No operation's template may be malformed: with no details it either
        // builds (operations without details) or reports the missing detail.
        for (op, t) in registry() {
            match build(op, &[], "") {
                Ok(_) => {}
                Err(BuildError::Missing(_)) | Err(BuildError::Invalid(_)) => assert!(!t.holes.is_empty(), "{op}"),
                // Several actions under one name, not told apart by words: the rules build it.
                Err(BuildError::Untyped) => assert!(t.confirm, "{op} is in the registry but reported untyped"),
            }
        }
    }

    #[test]
    fn details_become_typed_values_without_an_english_round_trip() {
        assert_eq!(format!("{:?}", build("VolumeSet(To)", &slots(&[("number", "70")]), "volume to 70").unwrap()), "VolumeSet(To(70))");
        assert_eq!(format!("{:?}", build("VolumeSet(To)", &slots(&[("number", "seventy")]), "volume at seventy percent").unwrap()), "VolumeSet(To(70))");
        assert_eq!(format!("{:?}", build("OpenApp", &slots(&[("app", "Safari")]), "open Safari").unwrap()), "OpenApp(\"safari\")");
        assert_eq!(format!("{:?}", build("EmptyTrash", &[], "empty my trash").unwrap()), "EmptyTrash");
        // A command line is taken whole, exactly as typed.
        assert_eq!(format!("{:?}", build("Shell(Run)", &[], "ls -la | head").unwrap()), "Shell(Run(\"ls -la | head\"))");
    }

    #[test]
    fn a_learned_choice_reads_whole_words_and_never_guesses() {
        let choices: BTreeMap<String, Value> = [("90 degrees", json!(90)), ("right", json!(90)), ("left", json!(270)), ("upside down", json!(180))].into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        assert_eq!(choose(&choices, "90 degrees"), Some(json!(90)));
        assert_eq!(choose(&choices, "a quarter turn to the left"), Some(json!(270)));
        assert_eq!(choose(&choices, "Upside down!"), Some(json!(180)));
        // Unknown, or two different answers in one phrase: no value.
        assert_eq!(choose(&choices, "45 degrees"), None);
        assert_eq!(choose(&choices, "left or right"), None);
        // Inside another word is not a match ("bright" is not "right").
        assert_eq!(choose(&choices, "bright"), None);
    }

    #[test]
    fn web_and_git_addresses_keep_how_they_are_reached() {
        assert_eq!(convert("https", "github.com/me/shop", ""), Some(json!("https://github.com/me/shop")));
        assert_eq!(convert("https", "git@github.com:me/blog.git", ""), Some(json!("git@github.com:me/blog.git")));
        assert_eq!(convert("https", "ssh://git@host/repo", ""), Some(json!("ssh://git@host/repo")));
    }

    #[test]
    fn a_missing_or_unreadable_detail_is_reported_not_guessed() {
        assert!(matches!(build("OpenApp", &[], "open it"), Err(BuildError::Missing(s)) if s == "app"));
        assert!(matches!(build("VolumeSet(To)", &slots(&[("number", "loud")]), "make it loud"), Err(BuildError::Invalid(s)) if s == "number"));
        assert!(matches!(build("No(Such(Operation))", &[], "x"), Err(BuildError::Untyped)));
    }

    #[test]
    fn which_files_is_read_from_the_request_not_from_the_operation_variant() {
        // "Selected" and "Given" forms are one operation.
        assert_eq!(group_of("Media(ConvertVideo)"), group_of("Media(ConvertVideo(Given))"));
        assert_ne!(group_of("Media(DocToPdf(Selected))"), group_of("Media(ExtractAudio(Selected))"));
        let mut act = build("Media(DocToPdf(Selected))", &[], "convert Quarterly Review.docx to PDF").unwrap();
        resolve_sources(&mut act, "convert Quarterly Review.docx to PDF");
        assert_eq!(format!("{act:?}"), "Media(DocToPdf(Given([\"Quarterly Review.docx\"])))");
        let mut act = build("Media(DocToPdf(Selected))", &[], "convert this document to PDF").unwrap();
        resolve_sources(&mut act, "convert this document to PDF");
        assert_eq!(format!("{act:?}"), "Media(DocToPdf(Selected))");
    }
}
