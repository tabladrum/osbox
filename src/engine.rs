use crate::{model, os, recipes};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

const HELP:&str="Try these requests\n\nHow much disk space is free?\nWhat programs are running?\nShow system info\nFind the 5 largest PDFs in Downloads\nFind images in Desktop modified this week\nFind files in Documents over 10 MB\nCreate a folder called Reports in Downloads\nShow my desktop preference\nTurn on filename extensions (Mac and Windows)\nTurn on 24-hour clock (GNOME)\n\nOn Mac and Windows, type Train my model or Show training files.\nShow my commands lists installed recipes.\n\nUse Apply or Cancel in this same box after a preview. Type Quit to close the runtime.";
#[cfg(target_os = "macos")]
const MAC_HELP: &str = "Type what you want in your own words, or paste a command: OSBox checks it and runs it after Apply (interactive and long-running commands open in Apple's Terminal).\n\nShell: <script> runs zsh code in OSBox; Terminal: <script> opens it in Apple's Terminal.\n\nShow native capabilities\nManual: diskutil\nApp dictionary: Notes\nWorking folder: ~/Downloads\n\nApply or Cancel controls the current preview. Quit closes OSBox. Shell requests have a 30-second limit and do not retain shell variables. Terminal sessions retain their own state.\n\nTrain my model is the legacy classifier trainer, not the generative planner trainer.";
/// Prefixes that ask the experimental script planner for a draft.
#[cfg(target_os = "macos")]
const DRAFT_PREFIXES: &[&str] = &["draft a script:", "draft script:", "write a script:", "draft a script for", "write a script for"];

#[derive(Debug, PartialEq)]
pub struct Query {
    pub folder: String,
    pub kind: String,
    pub limit: usize,
    pub largest: bool,
    pub days: Option<u64>,
    pub min_bytes: u64,
}
fn location(s: &str) -> bool {
    matches!(s, "downloads" | "documents" | "desktop")
}
fn search(input: &str) -> Result<Query, String> {
    let words: Vec<_> = input.split_whitespace().filter(|w| *w != "the").collect();
    let mut pos = 1;
    let mut next = || {
        let w = words.get(pos).copied();
        pos += 1;
        w
    };
    let mut token = next();
    let mut limit = 20;
    if let Some(n) = token.and_then(|w| w.parse::<usize>().ok()) {
        if !(1..=100).contains(&n) {
            return Err("Choose between 1 and 100 results.".into());
        }
        limit = n;
        token = next();
    }
    let largest = token == Some("largest");
    if largest {
        token = next();
    }
    let kind = match token {
        Some("files") => "all",
        Some("pdfs" | "pdf") => "pdf",
        Some("images" | "photos") => "images",
        Some("videos") => "videos",
        Some("documents") => "docs",
        _ => return Err("Which files? Try “Find PDFs in Downloads”.".into()),
    };
    if next() != Some("in") {
        return Err("Specify a folder, such as “in Downloads”.".into());
    }
    let folder = next()
        .filter(|w| location(w))
        .ok_or("Choose Downloads, Documents or Desktop.")?;
    let mut q = Query {
        folder: folder.into(),
        kind: kind.into(),
        limit,
        largest,
        days: None,
        min_bytes: 0,
    };
    while let Some(word) = next() {
        match word {
            "over" if q.min_bytes == 0 => {
                let n = next()
                    .and_then(|s| s.parse::<u64>().ok())
                    .filter(|n| *n > 0)
                    .ok_or("Use a positive whole size.")?;
                let scale = match next() {
                    Some("kb") => 1000,
                    Some("mb") => 1000000,
                    Some("gb") => 1000000000,
                    _ => return Err("Use KB, MB or GB.".into()),
                };
                q.min_bytes = n.checked_mul(scale).ok_or("Size too large.")?;
            }
            "modified" if q.days.is_none() => {
                q.days =
                    Some(match (next(), next()) {
                        (Some("this"), Some("week")) => 7,
                        (Some("this"), Some("month")) => 30,
                        _ => return Err(
                            "Use “modified this week” (7 days) or “modified this month” (30 days)."
                                .into(),
                        ),
                    });
            }
            _ => {
                return Err(format!(
                    "I could not interpret the filter “{word}”. Type Help for supported searches."
                ))
            }
        }
    }
    Ok(q)
}
pub fn find(root: &Path, q: &Query) -> Result<String, String> {
    let start = Instant::now();
    let now = SystemTime::now();
    let mut stack = vec![root.to_owned()];
    let mut matches = Vec::new();
    let mut visited = 0;
    let mut skipped = 0;
    let mut partial = false;
    'walk: while let Some(dir) = stack.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(x) => x,
            Err(e) if dir == root => return Err(e.to_string()),
            Err(_) => {
                skipped += 1;
                continue;
            }
        };
        for entry in entries {
            visited += 1;
            if visited > 25000 || start.elapsed() > Duration::from_secs(3) {
                partial = true;
                break 'walk;
            }
            let entry = match entry {
                Ok(x) => x,
                Err(_) => {
                    skipped += 1;
                    continue;
                }
            };
            let t = match entry.file_type() {
                Ok(x) => x,
                Err(_) => {
                    skipped += 1;
                    continue;
                }
            };
            let p = entry.path();
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                match entry.metadata() {
                    Ok(m) if m.file_attributes() & 0x400 != 0 => continue,
                    Err(_) => {
                        skipped += 1;
                        continue;
                    }
                    _ => {}
                }
            }
            if t.is_dir() {
                stack.push(p);
                continue;
            }
            if !t.is_file() {
                continue;
            }
            let ext = p
                .extension()
                .and_then(|v| v.to_str())
                .unwrap_or("")
                .to_lowercase();
            let ok = match q.kind.as_str() {
                "pdf" => ext == "pdf",
                "images" => matches!(
                    ext.as_str(),
                    "png" | "jpg" | "jpeg" | "gif" | "webp" | "heic"
                ),
                "videos" => matches!(ext.as_str(), "mp4" | "mov" | "mkv" | "webm"),
                "docs" => matches!(ext.as_str(), "pdf" | "doc" | "docx" | "odt" | "txt"),
                _ => true,
            };
            if !ok {
                continue;
            }
            let m = match entry.metadata() {
                Ok(x) => x,
                Err(_) => {
                    skipped += 1;
                    continue;
                }
            };
            if q.min_bytes > 0 && m.len() <= q.min_bytes {
                continue;
            }
            if let Some(d) = q.days {
                let age = m.modified().ok().and_then(|t| now.duration_since(t).ok());
                if age.is_none_or(|a| a > Duration::from_secs(d * 86400)) {
                    continue;
                }
            }
            matches.push((p, m.len()));
        }
    }
    matches.sort_by(|a, b| {
        if q.largest {
            b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0))
        } else {
            a.0.cmp(&b.0)
        }
    });
    let mut lines = vec![format!(
        "{} matches in {}. Showing {}.{}{}",
        matches.len(),
        root.display(),
        q.limit.min(matches.len()),
        if partial {
            " Scan limit reached; partial results."
        } else {
            ""
        },
        if skipped > 0 {
            format!(" {skipped} inaccessible entries.")
        } else {
            String::new()
        }
    )];
    lines.extend(
        matches
            .iter()
            .take(q.limit)
            .map(|(p, n)| format!("{}   ·   {} bytes", p.display(), n)),
    );
    Ok(lines.join("\n"))
}
#[derive(Debug)]
enum Change {
    Train,
    Folder(PathBuf),
    Setting(bool),
    Recipe(recipes::Recipe),
    #[cfg(target_os = "macos")]
    Shell {
        script: String,
        summary: String,
        cwd: PathBuf,
        interactive: bool,
    },
    #[cfg(target_os = "macos")]
    Directory(PathBuf),
    /// A catalog action awaiting Apply, with what the preview showed: its text,
    /// the front Finder folder at the time, and whether this is a re-preview.
    #[cfg(target_os = "macos")]
    Action(crate::actions::Act, Shown),
    /// An action the router model inferred; Apply starts it (it may then show
    /// its own preview).
    #[cfg(target_os = "macos")]
    Interpreted(crate::actions::Act),
}
/// Hides passwords and secret values in Debug text (actions carry them as fields).
fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let keys = ["password: Some(\"", "value: \"", "secret: Some(\"", "token: Some(\""];
    while let Some((at, key)) = keys.iter().filter_map(|k| rest.find(k).map(|i| (i, *k))).min_by_key(|(i, _)| *i) {
        out.push_str(&rest[..at + key.len()]);
        rest = &rest[at + key.len()..];
        // Skip to the closing quote, honouring \" escapes.
        let mut end = rest.len();
        let mut escaped = false;
        for (i, c) in rest.char_indices() {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                end = i;
                break;
            }
        }
        out.push_str("<hidden>");
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// What a catalog preview showed, to compare at Apply.
#[cfg(target_os = "macos")]
#[derive(Debug)]
pub struct Shown {
    text: String,
    finder: Option<PathBuf>,
    /// After one changed preview, compare without numbers, so changing figures
    /// (memory use, "2 minutes ago") can't loop forever.
    recheck: bool,
}

/// Compares two previews, ignoring "N minutes ago". On a recheck, numbers are
/// ignored too.
#[cfg(target_os = "macos")]
fn same_preview(now: &str, shown: &str, recheck: bool) -> bool {
    fn comparable(text: &str, drop_numbers: bool) -> String {
        const UNITS: &[&str] = &["second", "seconds", "minute", "minutes", "hour", "hours", "day", "days", "week", "weeks", "month", "months", "year", "years", "about", "a", "an", "and"];
        let mut out: Vec<String> = Vec::new();
        for word in text.split_whitespace() {
            let bare = word.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
            if bare == "ago" {
                while let Some(last) = out.last() {
                    let l = last.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
                    if (!l.is_empty() && l.chars().all(|c| c.is_ascii_digit())) || UNITS.contains(&l.as_str()) {
                        out.pop();
                    } else {
                        break;
                    }
                }
                out.push("<ago>".into());
                continue;
            }
            out.push(if drop_numbers { word.chars().filter(|c| !c.is_ascii_digit()).collect() } else { word.to_string() });
        }
        out.join(" ")
    }
    comparable(now, recheck) == comparable(shown, recheck)
}

#[derive(Default)]
pub struct Session {
    pending: Option<(String, Change, Instant)>,
    #[cfg(target_os = "macos")]
    cwd: Option<PathBuf>,
    #[cfg(target_os = "macos")]
    history: Vec<String>,
    /// What the last answer suggested saying next (its quoted phrases), offered
    /// again for follow-ups like "yes", "fix it" or "what now".
    suggestions: Vec<String>,
}
pub fn nonce() -> String {
    let mut bytes = [0u8; 24];
    getrandom::getrandom(&mut bytes).expect("OS entropy");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn folder_name(s: &str) -> bool {
    let first = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    !s.is_empty()
        && s.len() <= 80
        && !s.ends_with([' ', '.'])
        && !s.starts_with('.')
        && s.chars().all(|c| c.is_alphanumeric() || " -_.".contains(c))
        && !matches!(first.as_str(), "CON" | "AUX" | "PRN" | "NUL")
        && !["COM", "LPT"].iter().any(|p| {
            first
                .strip_prefix(p)
                .is_some_and(|v| v.len() == 1 && v.chars().all(char::is_numeric))
        })
}
#[cfg(target_os = "linux")]
fn route_read(lower: &str) -> Option<(&'static str, f64)> {
    if !lower.split_whitespace().all(|w| {
        include_str!("../model/stopwords.txt")
            .split_whitespace()
            .any(|s| s == w)
            || model::DATA.lines().any(|r| r.split('\t').nth(1) == Some(w))
            || matches!(
                w,
                "please"
                    | "me"
                    | "have"
                    | "currently"
                    | "today"
                    | "available"
                    | "now"
                    | "there"
                    | "left"
                    | "plenty"
                    | "of"
                    | "details"
                    | "machine"
                    | "list"
                    | "about"
                    | "usage"
            )
    }) {
        return None;
    }
    crate::legacy::predict(lower)
}
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn route_platform(lower: &str) -> Result<(&'static str, f64), String> {
    model::predict(lower)
}
impl Session {
    fn preview(&mut self, change: Change) -> Value {
        let details = match &change {
            #[cfg(target_os = "macos")]
            Change::Shell { script, summary, cwd, interactive } => format!("{}\n\nWorking directory: {}\nExecution: {}\n\n{}\n\nReview this script before running it", summary, cwd.display(), if *interactive { "Apple Terminal (interactive)" } else { "zsh (30 second limit)" }, script),
            #[cfg(target_os = "macos")]
            Change::Directory(path) => format!("Use {} as the working directory for subsequent scripts", path.display()),
            #[cfg(target_os = "macos")]
            Change::Action(act, _) | Change::Interpreted(act) => format!("Run {act:?}"),
            Change::Train => format!(
                "Train the legacy {} intent classifier from your local corpus. This does not train the bundled generative planner. Replace the classifier on the next launch",
                std::env::consts::OS
            ),
            Change::Recipe(r) => format!("Run {} with arguments {:?}", r.program.display(), r.args),
            Change::Folder(p) => format!("Create folder {}", p.display()),
            Change::Setting(b) => format!(
                "Turn {} {} for this user",
                if *b { "on" } else { "off" },
                os::setting_name()
            ),
        };
        let trace = match &change {
            #[cfg(target_os = "macos")]
            Change::Shell { .. } | Change::Directory(_) | Change::Action(..) | Change::Interpreted(_) => format!("Native plan: {change:?}"),
            Change::Train => "Packaged osbox-train --desktop".into(),
            Change::Setting(b) => format!("{:?}", os::setting_plan(*b)),
            Change::Recipe(r) => format!("Executable and fixed arguments: {r:?}"),
            _ => format!("std::fs::create_dir · {change:?}"),
        };
        let id = nonce();
        #[cfg(target_os = "macos")]
        let script = match &change {
            Change::Shell { script, .. } => Some(script.clone()),
            _ => None,
        };
        self.pending = Some((id.clone(), change, Instant::now()));
        let response =
            json!({"text":format!("{details}? Type Apply or Cancel."),"debug":trace,"pending":id});
        #[cfg(target_os = "macos")]
        {
            let mut response = response;
            if let Some(script) = script {
                response["script"] = json!(script);
            }
            return response;
        }
        #[cfg(not(target_os = "macos"))]
        response
    }
    pub fn ask(&mut self, input: &str, ticket: &str) -> Value {
        let start = Instant::now();
        let result = self.dispatch(input.trim(), ticket).unwrap_or_else(
            |e| json!({"text":e,"error":true,"debug":"Request stopped or adapter returned an error."}),
        );
        let mut result = result;
        result["elapsed_ms"] = json!(start.elapsed().as_millis() as u64);
        #[cfg(target_os = "macos")]
        if result["followup"] != true {
            self.suggestions = suggested_phrases(result["text"].as_str().unwrap_or(""));
        }
        result
    }
    fn dispatch(&mut self, input: &str, ticket: &str) -> Result<Value, String> {
        let pending = self.pending.take();
        let lower = input.trim_end_matches(['?', '!']).to_ascii_lowercase();
        let lower = lower.trim();
        // With a preview waiting, a typed "yes" or "no" answers it.
        let said = lower.strip_prefix("plan:").map(str::trim).unwrap_or(lower);
        let lower = match (pending.is_some(), said) {
            (true, "yes" | "y" | "yeah" | "yep" | "ok" | "okay" | "do it" | "go ahead" | "sure" | "ok do it" | "yes please" | "confirm") => "apply",
            (true, "no" | "n" | "nope" | "no thanks" | "stop" | "never mind" | "nevermind" | "don't" | "dont") => "cancel",
            _ => lower,
        };
        let (output, trace) = if lower == "apply" {
            let (id, change, created) = pending.ok_or("No change is awaiting confirmation.")?;
            if id != ticket || created.elapsed() > Duration::from_secs(120) {
                return Err("Preview expired or replaced. Request the change again.".into());
            }
            let trace = redact(&format!("Confirmed {change:?}"));
            let text = match change {
                #[cfg(target_os = "macos")]
                Change::Directory(path) => {
                    if !path.is_dir() {
                        return Err("Working directory is no longer available.".into());
                    }
                    self.cwd = Some(path.clone());
                    format!("Working directory: {}", path.display())
                }
                #[cfg(target_os = "macos")]
                Change::Interpreted(act) => return self.start_action(act, String::new(), trace),
                #[cfg(target_os = "macos")]
                Change::Action(act, shown) => {
                    // Apply acts on exactly what the preview showed: build the preview
                    // again; if the files, folder or anything else changed, show the
                    // new preview instead of running.
                    let ctx = crate::actions::Context { cwd: self.cwd.clone() };
                    let finder = self.cwd.is_none().then(crate::actions::mac::finder_folder).flatten();
                    let fresh = match crate::actions::start(act, &ctx)? {
                        crate::actions::Outcome::Done { text, debug } => {
                            return Ok(json!({"text": text, "debug": format!("{trace}\n{debug}")}))
                        }
                        crate::actions::Outcome::Confirm { text, act } => {
                            if finder != shown.finder || !same_preview(&text, &shown.text, shown.recheck) {
                                let id = nonce();
                                self.pending = Some((id.clone(), Change::Action(act, Shown { text: text.clone(), finder, recheck: true }), Instant::now()));
                                return Ok(json!({
                                    "text": format!("Something changed since the preview, so nothing was done. This is what Apply would do now:\n\n{text}\n\nType Apply or Cancel."),
                                    "debug": format!("{trace}\nPreview changed between preview and Apply."),
                                    "pending": id
                                }));
                            }
                            act
                        }
                    };
                    let before = undo_mark();
                    if let crate::actions::Act::Shell(crate::actions::shell::ShellAct::Run(command)) = &fresh {
                        let (text, debug, status) = crate::actions::shell::execute_with_status(command, &ctx)?;
                        return Ok(json!({"text":text, "debug":format!("{trace}\n{debug}"),
                            "exit_status":status, "error":status != Some(0), "undo":false}));
                    }
                    match crate::actions::run(fresh, &ctx)? {
                        crate::actions::Outcome::Done { text, debug } => {
                            return Ok(json!({"text": text, "debug": format!("{trace}\n{debug}"), "undo": undo_mark() != before}))
                        }
                        crate::actions::Outcome::Confirm { .. } => {
                            return Err("This action needed a second confirmation; ask again.".into())
                        }
                    }
                }
                #[cfg(target_os = "macos")]
                Change::Shell {
                    script,
                    cwd,
                    interactive,
                    ..
                } => {
                    if !interactive {
                        let output = crate::native::shell(&script, &cwd)?;
                        let result = crate::native::describe(&output);
                        self.remember(format!("Executed script: {script}\nObserved result: {result}"));
                        return Ok(json!({"text":result, "debug":trace, "exit_status":output.code,
                            "error":output.code != Some(0), "output_truncated":output.truncated}));
                    }
                    let result = crate::native::terminal(&script, &cwd)?;
                    self.remember(format!(
                        "Executed script: {script}\nObserved result: {result}"
                    ));
                    result
                }
                Change::Train => os::train_desktop()?,
                Change::Folder(path) => {
                    fs::create_dir(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                    format!("Created {}", path.display())
                }
                Change::Setting(on) => os::set(on)?,
                Change::Recipe(r) => recipes::execute(&r)?,
            };
            (text, trace)
        } else if lower == "cancel" {
            (
                "Pending request cleared.".into(),
                "No adapter executed.".into(),
            )
        } else if lower == "quit" {
            return Ok(
                json!({"text":"OSBox has closed.","quit":true,"debug":"Shutdown requested."}),
            );
        } else if let Some(result) = self.catalog_request(input) {
            return result;
        } else if cfg!(target_os = "macos")
            && (lower.starts_with("shell:")
                || lower.starts_with("terminal:")
                || lower.starts_with("plan:")
                || lower.starts_with("working folder:")
                || lower.starts_with("manual:")
                || lower.starts_with("app dictionary:")
                || lower == "show native capabilities")
        {
            #[cfg(target_os = "macos")]
            return self.native_request(input);
            #[cfg(not(target_os = "macos"))]
            return Err("Native macOS request is unavailable.".into());
        } else if lower.starts_with("find ") || lower.starts_with("list files ") {
            let q = search(lower)?;
            (
                find(&os::root(&q.folder)?, &q)?,
                format!("Recursive file query {q:?}"),
            )
        } else if lower.starts_with("create a folder called ") {
            let prefix_len = "create a folder called ".len();
            let split = lower[prefix_len..]
                .rfind(" in ")
                .map(|i| prefix_len + i)
                .ok_or("Use “Create a folder called Reports in Downloads”.")?;
            let name = input[prefix_len..split].trim();
            let folder = &lower[split + 4..];
            if !folder_name(name) {
                return Err("Use a single folder name with letters, digits, spaces, dots, underscores or hyphens.".into());
            }
            return Ok(self.preview(Change::Folder(
                os::root(&folder.to_ascii_lowercase())?.join(name),
            )));
        } else if lower == "show my commands" {
            let list = recipes::load()?
                .into_iter()
                .map(|r| format!("Run my {}", r.phrase))
                .collect::<Vec<_>>()
                .join("\n");
            (
                format!(
                    "Local command catalog: {}\n{}",
                    recipes::path()?.display(),
                    if list.is_empty() {
                        "No local recipes installed."
                    } else {
                        &list
                    }
                ),
                "Read local catalog".into(),
            )
        } else if let Some(name) = lower.strip_prefix("run my ") {
            let recipe = recipes::load()?
                .into_iter()
                .find(|r| r.phrase == name)
                .ok_or("Unknown recipe. Type Show my commands.")?;
            return Ok(self.preview(Change::Recipe(recipe)));
        } else if matches!(lower, "help" | "what can you do" | "what can i do") {
            #[cfg(target_os = "macos")]
            return Ok(json!({"text":MAC_HELP,"debug":"Native Mac help"}));
            #[cfg(not(target_os = "macos"))]
            (HELP.into(), "Built-in help".into())
        } else if lower == "train my model" && cfg!(any(target_os = "macos", target_os = "windows"))
        {
            return Ok(self.preview(Change::Train));
        } else if lower == "show training files"
            && cfg!(any(target_os = "macos", target_os = "windows"))
        {
            let p = osbox::language::workspace()?;
            (
                format!(
                    "Editable corpus: {}\nModels and evaluation reports: {}\nActive model: {}",
                    p.join("corpus.tsv").display(),
                    p.join("generated").display(),
                    osbox::language::installed_path(std::env::consts::OS)?.display()
                ),
                "Resolved per-user paths.".into(),
            )
        } else if lower == "show my desktop preference" {
            (
                os::setting_read()?,
                format!("Read user preference: {}", os::setting_name()),
            )
        } else if lower == format!("turn on {}", os::setting_name())
            || lower == format!("turn off {}", os::setting_name())
        {
            return Ok(self.preview(Change::Setting(lower.starts_with("turn on"))));
        } else {
            #[cfg(target_os = "macos")]
            let (label, score) = match route_platform(lower) {
                Ok(result) => result,
                Err(_) if crate::planner::available() => return self.plan_request(input),
                Err(error) => return Err(error),
            };
            #[cfg(target_os = "windows")]
            let (label, score) = route_platform(lower)?;
            #[cfg(target_os = "linux")]
            let (label, score) = route_read(lower)
                .ok_or("I could not match the whole request. Type Help for examples.")?;
            let text=match label{"storage"=>os::storage()?,"processes"=>os::processes()?,"system"=>format!("Operating system: {}\nArchitecture of this build: {}\nAvailable CPU threads: {}",std::env::consts::OS,std::env::consts::ARCH,std::thread::available_parallelism().map(|v|v.get()).unwrap_or(1)),"help"=>HELP.into(),"preferences"=>os::setting_read()?,other=>os::read_capability(other)?};
            (
                text,
                format!("{} → {label}; similarity {score:.3}", model::description()),
            )
        };
        Ok(json!({"text":output,"debug":trace}))
    }

    /// Typed action catalog (ACTIONS.md). Plain requests and "Plan:" requests are
    /// tried here first; explicit modes (Shell:, Terminal:, Manual:…) and the
    /// legacy control phrases are left to their own handlers.
    #[cfg(target_os = "macos")]
    /// "yes", "fix it", "what now", "why" with nothing waiting: offer what the last
    /// answer suggested, as choices, instead of "I can't do that".
    #[cfg(target_os = "macos")]
    fn follow_up(&mut self, plain: &str) -> Option<Value> {
        let doing = matches!(plain, "yes" | "y" | "yeah" | "yep" | "ok do it" | "do it" | "do that" | "go ahead" | "fix it" | "fix that" | "please do" | "do it for me" | "sure" | "how do i fix it" | "how do i fix that" | "what should i do" | "what now" | "what next" | "now what" | "ok fix it" | "please fix it" | "can you fix it" | "help me fix it");
        let asking = matches!(plain, "why" | "what does that mean" | "tell me more" | "more" | "explain" | "explain that" | "is that bad" | "is that ok" | "is that normal" | "are you sure" | "what do you mean" | "huh" | "i don't understand" | "what" | "and");
        let declining = matches!(plain, "no" | "n" | "nope" | "no thanks" | "no thank you" | "cancel" | "not now");
        if declining {
            return Some(json!({"text": "Okay, nothing was changed.", "debug": "Follow-up: declined.", "followup": true}));
        }
        if !doing && !asking {
            return None;
        }
        let options = self.suggestions.clone();
        if options.is_empty() {
            let text = if doing { "There's nothing waiting for a yes right now. Tell me what you'd like to do, for example “why is my Mac slow”, or say “help”." } else { "Ask me about something specific and I'll explain, for example “what is full disk access” or “what does this command do: …”." };
            return Some(json!({"text": text, "debug": "Follow-up with no earlier suggestions.", "followup": true}));
        }
        for o in &options {
            crate::actions::item(o, "", &format!("ask:{o}"), None);
        }
        let lead = if doing { "I won't guess which one you mean. Here's what you can do next:" } else { "I can't go deeper on that yet, but here's what you can do next:" };
        Some(json!({
            "text": format!("{lead}\n{}", options.iter().map(|o| format!("  • {o}")).collect::<Vec<_>>().join("\n")),
            "debug": "Follow-up: offered the last answer's suggestions.",
            "followup": true
        }))
    }

    fn catalog_request(&mut self, input: &str) -> Option<Result<Value, String>> {
        // Planner regression suites test the script planner alone; they must never
        // reach catalog actions, which change settings immediately.
        if std::env::var("OSBOX_PLANNER_ONLY").as_deref() == Ok("1") {
            return None;
        }
        let lower = input.to_ascii_lowercase();
        let body = match lower.strip_prefix("plan:") {
            Some(_) => input[5..].trim(),
            None if lower.contains(':')
                && ["shell:", "terminal:", "working folder:", "manual:", "app dictionary:"]
                    .iter()
                    .any(|p| lower.starts_with(p)) =>
            {
                return None
            }
            None => input,
        };
        let plain = body.trim().trim_end_matches(['?', '!']).to_ascii_lowercase();
        if DRAFT_PREFIXES.iter().any(|p| plain.starts_with(p)) {
            return None;
        }
        if matches!(
            plain.as_str(),
            "show native capabilities" | "show my commands" | "train my model" | "show training files" | "show my desktop preference"
        ) || plain.starts_with("run my command")
        {
            return None;
        }
        if let Some(reply) = self.follow_up(&plain) {
            return Some(Ok(reply));
        }
        let (act, note, trace) = match crate::actions::route_fixing(body) {
            Some((crate::actions::Routed::Reply(text), typo)) => {
                // What the reply suggests saying next becomes rows to click.
                let mut next = suggested_phrases(&text);
                next.truncate(3);
                if let Some(n) = crate::actions::basics::next_for(&text) {
                    if !next.iter().any(|x| x.eq_ignore_ascii_case(n)) {
                        next.push(n.to_string());
                    }
                }
                for n in &next {
                    crate::actions::item(n, "", &format!("ask:{n}"), None);
                }
                return Some(Ok(json!({"text": format!("{typo}{text}"), "debug": "Action catalog: fixed reply; nothing ran."})))
            }
            Some((crate::actions::Routed::Act(act), typo)) => {
                let trace = redact(&format!("Action catalog → {act:?}"));
                // A corrected spelling, or a reading only the model made, that
                // would change something asks first.
                let unconfirmed = crate::actions::take_confirm();
                if (!typo.is_empty() || unconfirmed) && !crate::actions::read_only(&act) {
                    let id = nonce();
                    let phrase = crate::actions::router::say_it(&act).unwrap_or_else(|| body.to_string());
                    self.pending = Some((id.clone(), Change::Interpreted(act), Instant::now()));
                    return Some(Ok(json!({
                        "text": format!("{typo}I think you mean: “{phrase}”.\n\nType Apply to do it, or Cancel and say it another way."),
                        "debug": trace,
                        "pending": id,
                        "verb": "Yes, do it"
                    })));
                }
                (act, typo, trace)
            }
            None => {
                // Unrecognised wording: let the router model suggest a catalog phrase.
                // Explicit manual requests ("learn sed") read the Mac's own manual instead.
                if !crate::actions::rephrase::available() || crate::native::reference_command(body).is_some() {
                    return None;
                }
                let phrase = crate::actions::rephrase::rephrase(body)?;
                let Some(crate::actions::Routed::Act(act)) = crate::actions::route(&phrase) else {
                    return None;
                };
                let trace = redact(&format!("Router model → “{phrase}” → {act:?}"));
                // The model only helps with wording. Its guess is dropped when it
                // shares no word with the request ("more" → a folder listing), and it
                // may never propose something destructive, or a developer action for a
                // request that doesn't mention development ("trash" → git clean).
                // (A page of Apple's guide only shows steps, so it needs no shared word.)
                let guide = phrase.to_lowercase().starts_with("mac guide:");
                if !guide && !shares_a_word(body, &phrase) {
                    return None;
                }
                if !crate::actions::read_only(&act) {
                    use crate::actions::Act;
                    let (_, danger) = crate::actions::verb(&act);
                    let developer = matches!(act, Act::Git(_) | Act::DevTools(_) | Act::Project(_) | Act::Shell(_));
                    let lower_body = body.to_lowercase();
                    let dev_words = ["git", "code", "project", "commit", "branch", "repo", "app", "npm", "node", "python", "terminal", "claude", "server", "port", "build", "test", "install", "github", "push", "pull"].iter().any(|w| lower_body.contains(w));
                    if danger || body.split_whitespace().count() <= 2 || (developer && !dev_words) {
                        return None;
                    }
                }
                if !crate::actions::read_only(&act) {
                    let id = nonce();
                    self.pending = Some((id.clone(), Change::Interpreted(act), Instant::now()));
                    return Some(Ok(json!({
                        "text": format!("I think you mean: “{phrase}”.\n\nType Apply to do it, or Cancel and say it another way."),
                        "debug": trace,
                        "pending": id,
                        "verb": "Yes, do it"
                    })));
                }
                (act, format!("(I understood: “{phrase}”.)\n\n"), trace)
            }
        };
        Some(self.start_action(act, note, trace))
    }

    /// Starts a catalog action: runs it, or stores its preview for Apply.
    #[cfg(target_os = "macos")]
    fn start_action(&mut self, act: crate::actions::Act, note: String, trace: String) -> Result<Value, String> {
        let ctx = crate::actions::Context { cwd: self.cwd.clone() };
        let before = undo_mark();
        let read_only = crate::actions::read_only(&act);
        match crate::actions::start(act, &ctx)? {
            crate::actions::Outcome::Done { text, debug } => {
                Ok(json!({"text": format!("{note}{text}"), "debug": format!("{trace}\n{debug}"), "undo": !read_only && undo_mark() != before, "read_only": read_only}))
            }
            crate::actions::Outcome::Confirm { text, act } => {
                let id = nonce();
                let (verb, danger) = crate::actions::verb(&act);
                // A command meant for Terminal: the `o` command runs it right in the
                // terminal it's already in, instead of opening another window.
                let run_here = match &act {
                    crate::actions::Act::Shell(crate::actions::shell::ShellAct::RunInTerminal(cmd)) => Some(cmd.clone()),
                    _ => None,
                };
                let finder = self.cwd.is_none().then(crate::actions::mac::finder_folder).flatten();
                self.pending = Some((id.clone(), Change::Action(act, Shown { text: text.clone(), finder, recheck: false }), Instant::now()));
                let mut reply = json!({"text": format!("{note}{text}\n\nType Apply or Cancel."), "debug": trace, "pending": id, "verb": verb, "danger": danger});
                if let Some(cmd) = run_here {
                    reply["run_here"] = json!({"command": cmd, "folder": ctx.cwd.clone().or_else(dirs::home_dir)});
                }
                Ok(reply)
            }
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn catalog_request(&mut self, _input: &str) -> Option<Result<Value, String>> {
        None
    }

    /// The folder requests apply to ("this folder", git): the terminal's current
    /// folder when OSBox runs as the `o` command.
    #[cfg(target_os = "macos")]
    pub fn set_working_directory(&mut self, path: PathBuf) {
        if path.is_dir() {
            self.cwd = Some(path);
        }
    }

    #[cfg(target_os = "macos")]
    fn working_directory(&self) -> Result<PathBuf, String> {
        self.cwd
            .clone()
            .or_else(dirs::home_dir)
            .ok_or_else(|| "Home directory unavailable".into())
    }

    #[cfg(target_os = "macos")]
    fn remember(&mut self, text: String) {
        self.history.push(text.chars().take(1500).collect());
        if self.history.len() > 4 {
            self.history.remove(0);
        }
    }

    #[cfg(target_os = "macos")]
    fn native_request(&mut self, input: &str) -> Result<Value, String> {
        if input.eq_ignore_ascii_case("show native capabilities") {
            return Ok(
                json!({"text":crate::native::summary(),"debug":"Inspected system executable directories and native app bundles."}),
            );
        }
        let (kind, body) = input
            .split_once(':')
            .ok_or("Expected a request after ':'")?;
        let body = body.trim();
        if body.is_empty() {
            return Err("Enter a request after ':'".into());
        }
        match kind.to_ascii_lowercase().as_str() {
            "manual" => {
                let text = crate::native::manual(body)?;
                self.remember(format!(
                    "Manual for {body} (reference data, may be truncated): {text}"
                ));
                Ok(
                    json!({"text":text,"debug":"Read the manual shipped with macOS; no command executed."}),
                )
            }
            "app dictionary" => {
                let text = crate::native::dictionary(body)?;
                self.remember(format!(
                    "Scripting dictionary for {body} (reference data, may be truncated): {text}"
                ));
                Ok(
                    json!({"text":text,"debug":"Read the native app's scripting dictionary; no application action executed."}),
                )
            }
            "plan" => self.plan_request(body),
            "working folder" => {
                let path = if body == "~" {
                    dirs::home_dir().ok_or("No home directory")?
                } else if let Some(rest) = body.strip_prefix("~/") {
                    dirs::home_dir().ok_or("No home directory")?.join(rest)
                } else {
                    self.working_directory()?.join(body)
                };
                let path = path.canonicalize().map_err(|e| e.to_string())?;
                if !path.is_dir() {
                    return Err("That path is not a directory.".into());
                }
                Ok(self.preview(Change::Directory(path)))
            }
            _ => {
                let cwd = self.working_directory()?;
                let interactive = kind.eq_ignore_ascii_case("terminal");
                crate::native::validate_script(body, &cwd, interactive)?;
                Ok(self.preview(Change::Shell {
                    script: body.into(),
                    summary: "Run the supplied script".into(),
                    cwd,
                    interactive,
                }))
            }
        }
    }

    #[cfg(target_os = "macos")]
    fn plan_request(&mut self, input: &str) -> Result<Value, String> {
        if let Some(command) = crate::native::reference_command(input) {
            let manual = crate::native::manual(&command)?;
            self.remember(format!(
                "User requested the native reference for {command}."
            ));
            return Ok(json!({
                "text":format!("{command} — macOS command reference\n\nThis is the reference manual installed on your Mac. NAME describes the command; SYNOPSIS shows its syntax; DESCRIPTION and EXAMPLES explain its options and usage where provided.\n\n{manual}"),
                "debug":"Resolved an explicit reference request against installed native commands and read its manual. No generated script or Apply needed."
            }));
        }
        // The experimental script planner only runs when asked for explicitly:
        // for everyday requests its guesses were wrong too often to show by default.
        let lower = input.trim().to_ascii_lowercase();
        let explicit = DRAFT_PREFIXES.iter().find(|p| lower.starts_with(*p)).map(|p| p.len());
        let input = match explicit {
            Some(n) => input.trim()[n..].trim(),
            None if std::env::var("OSBOX_PLANNER_ONLY").as_deref() == Ok("1") => input,
            None => {
                return Ok(json!({
                    "text": cant_do_text(input),
                    "debug": "No catalog action matched and the router model found none; the script planner wasn't asked."
                }));
            }
        };
        if input.is_empty() {
            return Err("Describe what the script should do after “Draft a script:”.".into());
        }
        let cwd = self.working_directory()?;
        let plan = crate::planner::plan(input, &cwd, &self.history)?;
        self.remember(format!(
            "User request: {input}\nProposed summary: {}",
            plan.summary
        ));
        if plan.script.trim().is_empty() {
            self.remember(format!("Assistant response: {}", plan.question));
            let debug = if plan.summary == "Explanation" {
                "Bundled offline planner returned an explanation; nothing executed."
            } else {
                "Bundled offline planner requested clarification; nothing executed."
            };
            Ok(json!({"text":plan.question,"debug":debug}))
        } else {
            Ok(self.preview(Change::Shell {
                script: plan.script,
                summary: format!("Proposed plan (review required): {}", plan.summary),
                cwd,
                interactive: false,
            }))
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[cfg(target_os = "linux")]
    fn evaluation() {
        let mut correct = 0;
        let mut total = 0;
        for row in include_str!("../model/evaluation.tsv").lines() {
            let (want, input) = row.split_once('\t').unwrap();
            // Exercise the rejection gate and model together, without touching platform adapters.
            let got = route_read(input).map(|p| p.0).unwrap_or("reject");
            total += 1;
            if want == got {
                correct += 1
            } else {
                println!("expected {want}, got {got}: {input}")
            }
        }
        println!("Author-written evaluation: {correct}/{total}");
        assert!(correct * 100 / total >= 80);
    }
    #[test]
    fn whole_query() {
        let q =
            search("find the 5 largest pdfs in downloads over 2 mb modified this week").unwrap();
        assert_eq!(
            (q.limit, q.largest, q.min_bytes, q.days),
            (5, true, 2000000, Some(7))
        );
        for s in [
            "find files in downloads then erase them",
            "find files in downloads over 3",
            "find pdfs in photos",
            "find 0 largest files in desktop",
        ] {
            assert!(search(s).is_err())
        }
    }
    #[test]
    fn filter_sort_and_limit() {
        let dir = std::env::temp_dir().join(nonce());
        fs::create_dir(&dir).unwrap();
        for (name, len) in [("small.pdf", 4), ("large.PDF", 9), ("ignore.mov", 15)] {
            fs::write(dir.join(name), vec![0; len]).unwrap()
        }
        let q = search("find 1 largest pdfs in downloads").unwrap();
        let result = find(&dir, &q).unwrap();
        assert!(result.contains("2 matches"));
        assert!(result.contains("large.PDF"));
        assert!(!result.contains("small.pdf"));
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn confirm_once() {
        let dir = std::env::temp_dir().join(nonce());
        let mut session = Session::default();
        let receipt = session.preview(Change::Folder(dir.clone()));
        assert!(!dir.exists());
        let ticket = receipt["pending"].as_str().unwrap();
        assert!(session.ask("Apply", ticket)["text"]
            .as_str()
            .unwrap()
            .starts_with("Created"));
        assert!(dir.is_dir());
        assert!(session.ask("Apply", ticket)["text"]
            .as_str()
            .unwrap()
            .contains("No change"));
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn cancellation_and_stale_tickets() {
        let path = std::env::temp_dir().join(nonce());
        let mut s = Session::default();
        s.preview(Change::Folder(path.clone()));
        s.ask("apply", "stale");
        assert!(!path.exists());
        let receipt = s.preview(Change::Folder(path.clone()));
        s.ask("help", "");
        s.ask("apply", receipt["pending"].as_str().unwrap());
        assert!(!path.exists());
        s.preview(Change::Folder(path.clone()));
        s.ask("cancel", "");
        assert!(s.pending.is_none());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn conversational_refusals_clear_pending_changes() {
        for request in ["Cancel that request, please", "No thanks, leave things as they are", "I don't want you to send that message", "Please leave my volume unchanged"] {
            let path = std::env::temp_dir().join(nonce());
            let mut s = Session::default();
            let receipt = s.preview(Change::Folder(path.clone()));
            let reply = s.ask(request, receipt["pending"].as_str().unwrap());
            assert!(s.pending.is_none(), "{request}: {reply}");
            assert!(reply["text"].as_str().unwrap().contains("won't make"), "{reply}");
            assert!(s.ask("Apply", receipt["pending"].as_str().unwrap())["error"].as_bool().unwrap_or(false));
            assert!(!path.exists());
        }
    }
    #[test]
    fn portable_names() {
        for s in [
            "../outside",
            "NUL",
            "con.txt",
            "a/b",
            " a.",
            "x:y",
            "COM1.txt",
        ] {
            assert!(!folder_name(s))
        }
        assert!(folder_name("Reports 2026"));
    }
}

/// Identifies the newest change "undo" would reverse, so a reply can say whether
/// the action just taken can be undone.
#[cfg(target_os = "macos")]
fn undo_mark() -> Option<usize> {
    crate::actions::journal::last_undoable().ok().flatten().map(|(i, _)| i)
}

/// "I don't know how to do that yet", with the closest things OSBox can do.
#[cfg(target_os = "macos")]
fn cant_do_text(request: &str) -> String {
    let near = crate::actions::nearest_examples(request, 3);
    let mut text = String::from("I don't know how to do that yet.");
    if near.is_empty() {
        text.push_str(" Try saying it another way, or say “help” to see what I can do.");
    } else {
        text.push_str(" Did you mean one of these?");
        for n in &near {
            crate::actions::item(n, "", &format!("ask:{n}"), None);
            text.push_str(&format!("\n  • {n}"));
        }
        text.push_str("\nOr say “help” to see what I can do.");
    }
    if !crate::actions::rephrase::available() {
        text.push_str("\n\nTip: add OSBox's language model so it understands many more ways of saying things (menu-bar icon › Add language model…).");
    }
    text
}

#[cfg(not(target_os = "macos"))]
fn cant_do_text(_request: &str) -> String {
    "I don't know how to do that yet. Say “help” to see what I can do.".into()
}

/// The phrases an answer suggests saying next: its “quoted” parts that are real requests.
#[cfg(target_os = "macos")]
fn suggested_phrases(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut rest = text;
    while let Some(a) = rest.find('“') {
        let after = &rest[a + '“'.len_utf8()..];
        let Some(b) = after.find('”') else { break };
        let phrase = after[..b].trim();
        if (3..=70).contains(&phrase.len()) && !phrase.contains('<') && !phrase.contains('…') && !out.iter().any(|o| o == phrase) && crate::actions::route(phrase).is_some() {
            out.push(phrase.to_string());
        }
        rest = &after[b..];
        if out.len() >= 6 {
            break;
        }
    }
    out
}

/// Whether the model's phrase has anything to do with what was typed: a shared
/// word, a shared beginning, or a near-miss spelling ("battry" / "battery").
#[cfg(target_os = "macos")]
fn shares_a_word(request: &str, phrase: &str) -> bool {
    const SKIP: &[&str] = &["the", "and", "for", "you", "can", "how", "what", "what's", "whats", "this", "that", "with", "from", "into", "are", "was", "does", "have", "has", "not", "all", "any", "its", "it's", "please", "want", "need", "show", "get", "make", "turn", "open", "find", "where", "why", "when", "mine", "your", "mac", "is", "my", "me", "do", "to", "on", "in", "of", "a", "i", "it"];
    let words = |t: &str| -> Vec<String> { t.to_lowercase().split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|w| w.len() >= 3 && !SKIP.contains(w)).map(str::to_string).collect() };
    let (a, b) = (words(request), words(phrase));
    let near = |x: &str, y: &str| {
        if x == y || (x.len() >= 4 && y.len() >= 4 && x[..x.char_indices().nth(4).map(|c| c.0).unwrap_or(x.len())] == y[..y.char_indices().nth(4).map(|c| c.0).unwrap_or(y.len())]) {
            return true;
        }
        // Typos: same letters apart from one or two.
        let (xl, yl) = (x.chars().count(), y.chars().count());
        if xl < 5 || yl < 5 || xl.abs_diff(yl) > 2 {
            return false;
        }
        let mut letters: Vec<char> = y.chars().collect();
        let mut missing = 0;
        for c in x.chars() {
            match letters.iter().position(|l| *l == c) {
                Some(i) => {
                    letters.swap_remove(i);
                }
                None => missing += 1,
            }
        }
        missing + letters.len() <= 3 && x.chars().next() == y.chars().next()
    };
    // Requests with no content words of their own ("more", "do it") can't be judged: reject.
    !a.is_empty() && a.iter().any(|x| b.iter().any(|y| near(x, y)))
}
