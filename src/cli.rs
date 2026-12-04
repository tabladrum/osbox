//! `o`: OSBox in the terminal, the command-line version of the ⌥Space bar.
//!
//!   o turn on dark mode          one request (previews ask before doing anything)
//!   o                            a conversation: type requests, a number opens a result
//!   o 3                          open result 3 of the last answer (o 3 finder: its button)
//!   o --json …  /  o --yes …     for scripts: JSON reply / confirm previews
//!   osbox install-command        invokes the independent CLI package's installer
//!
//! Requests run in this process with the same engine as the app. No
//! pending preview is applied without a typed "y", or --yes. Some reversible
//! catalog actions execute immediately and offer undo.
use crate::engine::Session;
use serde_json::{json, Value};
use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;

mod render;

/// Runs the command line when OSBox was started as `o` (or `osbox o …`,
/// `osbox install-command`). Returns the exit code, or None for other modes.
pub fn run() -> Option<i32> {
    let mut args: Vec<String> = std::env::args().collect();
    let invoked = args.first().and_then(|a| std::path::Path::new(a).file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
    args.remove(0);
    if args.first().map(String::as_str) == Some("install-command") {
        return Some(install_command(&args[1..]));
    }
    if invoked == "o" {
        return Some(main(args));
    }
    if args.first().map(String::as_str) == Some("o") {
        args.remove(0);
        return Some(main(args));
    }
    None
}

struct Style {
    on: bool,
}

impl Style {
    fn new() -> Style {
        Style { on: std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none() }
    }
    fn paint(&self, code: &str, text: &str) -> String {
        if self.on { format!("\x1b[{code}m{text}\x1b[0m") } else { text.to_string() }
    }
    fn bold(&self, t: &str) -> String { self.paint("1", t) }
    fn dim(&self, t: &str) -> String { self.paint("2", t) }
    fn green(&self, t: &str) -> String { self.paint("32", t) }
    fn yellow(&self, t: &str) -> String { self.paint("33", t) }
    fn red(&self, t: &str) -> String { self.paint("31", t) }
    fn cyan(&self, t: &str) -> String { self.paint("36", t) }
}

fn main(args: Vec<String>) -> i32 {
    if matches!(args.as_slice(), [flag] if flag == "--version" || flag == "-V") {
        println!("OSBox {}", env!("CARGO_PKG_VERSION"));
        return 0;
    }
    // In the terminal the numbered list is the result: no Finder, Preview or
    // Settings windows pop up unless you open a result (OSBOX_WINDOWS=1 allows them).
    if std::env::var_os("OSBOX_WINDOWS").is_none() {
        std::env::set_var("OSBOX_NO_WINDOWS", "1");
    }
    let mut json = false;
    let mut yes = false;
    let mut words = vec![];
    for a in args {
        match a.as_str() {
            "--json" => json = true,
            "--yes" | "-y" => yes = true,
            "--help" | "-h" => {
                print_help();
                return 0;
            }
            _ => words.push(a),
        }
    }
    let mut session = Session::default();
    // "this folder", git and commands apply to the folder the terminal is in.
    if let Ok(here) = std::env::current_dir() {
        session.set_working_directory(here);
    }
    let style = Style::new();
    if words.is_empty() {
        return conversation(&mut session, &style);
    }
    // "o 3", "o 3 finder": a result of the last answer.
    if let Ok(n) = words[0].parse::<usize>() {
        if words.len() <= 2 {
            return open_saved(n, words.get(1).map(String::as_str), &mut session, &style);
        }
    }
    let request = words.join(" ");
    if json {
        return json_request(&mut session, &request, yes);
    }
    request_once(&mut session, &request, yes, &style)
}

fn print_help() {
    println!(
        "o: OSBox in the terminal\n\n  o turn on dark mode          ask for something (previews ask y/N first)\n  o                            a conversation (q to quit, a number opens a result)\n  o 3                          open result 3 of the last answer; o 3 finder uses its button\n  o undo                       undo OSBox's last change\n  o --json …                   reply as JSON (previews are not applied)\n  o --yes …                    confirm previews without asking\n\nWords with ' or ? need quotes in zsh: o \"what's my ip?\""
    );
    println!("  o --version, -V              show the CLI version");
}

// ---------- One request ----------

fn ask(session: &mut Session, text: &str, ticket: &str) -> Value {
    let _ = crate::actions::take_items();
    let mut reply = session.ask(text, ticket);
    let items = crate::actions::take_items();
    if !items.is_empty() {
        reply["items"] = Value::Array(items);
    }
    reply
}

/// Keep explicit engine modes identical in human-readable and JSON requests.
fn request_text(request: &str) -> String {
    if ["shell:", "terminal:", "manual:", "app dictionary:", "working folder:"].iter().any(|p| request.to_lowercase().starts_with(p)) {
        request.to_string()
    } else {
        format!("Plan: {request}")
    }
}

#[cfg(test)]
mod request_tests {
    use super::request_text;

    #[test]
    fn explicit_modes_preserve_their_literal_payloads() {
        for request in ["Shell: printf '%s' 'a:b'", "Terminal: echo hello", "Manual: printf", "App dictionary: Safari", "Working folder: /tmp"] {
            assert_eq!(request_text(request), request);
        }
        assert_eq!(request_text("turn on dark mode"), "Plan: turn on dark mode");
    }
}

/// Asks, shows the answer, and if it's a preview asks "Verb? [y/N]".
fn request_once(session: &mut Session, request: &str, yes: bool, style: &Style) -> i32 {
    let text = request_text(request);
    let mut reply = ask(session, &text, "");
    if let Some(again) = permission_retry(&reply, style) {
        if again {
            reply = ask(session, &text, "");
        }
    }
    show(&reply, style);
    let Some(ticket) = reply["pending"].as_str().map(str::to_string) else {
        return reply_status(&reply);
    };
    let here = reply["run_here"].is_object() && std::io::stdout().is_terminal();
    let verb = if here { "Run" } else { reply["verb"].as_str().unwrap_or("Do it") };
    let confirmed = if yes {
        true
    } else if !std::io::stdin().is_terminal() {
        eprintln!("{}", style.dim("Not done: confirm in a terminal, or add --yes."));
        return 3;
    } else {
        let prompt = format!("{verb}? [y/N] ");
        print!("{}", if reply["danger"] == true { style.red(&prompt) } else { style.bold(&prompt) });
        let _ = std::io::stdout().flush();
        let mut answer = String::new();
        let _ = std::io::stdin().lock().read_line(&mut answer);
        matches!(answer.trim().to_lowercase().as_str(), "y" | "yes")
    };
    if !confirmed {
        let _ = ask(session, "Cancel", &ticket);
        println!("{}", style.dim("Cancelled. Nothing was changed."));
        return 0;
    }
    // A Terminal command, and we're already in a terminal: run it right here.
    if let (Some(cmd), true) = (reply["run_here"]["command"].as_str(), std::io::stdin().is_terminal() && std::io::stdout().is_terminal()) {
        let _ = ask(session, "Cancel", &ticket);
        let folder = reply["run_here"]["folder"].as_str().map(PathBuf::from).filter(|p| p.is_dir()).or_else(|| std::env::current_dir().ok()).unwrap_or_default();
        println!("{}", style.dim(&format!("Running here (Control-C stops it): {cmd}")));
        let status = std::process::Command::new("/bin/zsh").args(["-l", "-i", "-c", cmd]).current_dir(folder).status();
        return match status {
            Ok(s) if s.success() => 0,
            Ok(s) => {
                println!("{}", style.dim(&format!("It ended with an error (exit status {}). Copy the error lines above and paste them after: o", s.code().unwrap_or(-1))));
                s.code().unwrap_or(1)
            }
            Err(e) => {
                eprintln!("Couldn't start it: {e}");
                1
            }
        };
    }
    let done = ask(session, "Apply", &ticket);
    show(&done, style);
    // "Something changed since the preview": a new preview, never applied silently.
    if done["pending"].is_string() {
        eprintln!("{}", style.dim("Ask again to see what would happen now."));
        return 3;
    }
    reply_status(&done)
}

fn reply_status(reply: &Value) -> i32 {
    if reply["pending"].is_string() {
        3
    } else if let Some(code) = reply["exit_status"].as_i64() {
        if code == 0 { 0 } else { code.clamp(1, 255) as i32 }
    } else if reply["error"] == true || reply["text"].as_str().is_some_and(|t| t.starts_with("I can't do that yet") || t.starts_with("I don't know how to do that yet")) {
        1
    } else {
        0
    }
}

fn json_request(session: &mut Session, request: &str, yes: bool) -> i32 {
    let mut reply = ask(session, &request_text(request), "");
    if let (true, Some(ticket)) = (yes, reply["pending"].as_str().map(str::to_string)) {
        let preview = reply["text"].clone();
        reply = ask(session, "Apply", &ticket);
        reply["preview"] = preview;
    }
    save_items(&reply);
    println!("{}", serde_json::to_string_pretty(&reply).unwrap_or_default());
    reply_status(&reply)
}

/// Calendar, Reminders or Contacts need permission: from the terminal, macOS asks
/// for Terminal. Some(true) means it was allowed and the request should run again.
fn permission_retry(reply: &Value, style: &Style) -> Option<bool> {
    let text = reply["text"].as_str()?;
    let mode = if text.contains("permission to use your calendar") {
        "request-events"
    } else if text.contains("permission to use Reminders") {
        "request-reminders"
    } else if text.contains("permission to use your contacts") {
        "request-contacts"
    } else {
        return None;
    };
    let helper = std::env::current_exe().and_then(std::fs::canonicalize).ok()?.with_file_name("osbox-pim");
    if !helper.is_file() || !std::io::stdin().is_terminal() {
        return Some(false);
    }
    println!("{}", style.cyan("macOS will ask for access. Check the app named in the permission prompt, then choose whether to allow it."));
    let out = std::process::Command::new(helper).arg(mode).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim() == "OK")
}

// ---------- Showing an answer ----------

fn show(reply: &Value, style: &Style) {
    let mut text = reply["text"].as_str().unwrap_or("No answer").to_string();
    for typed in ["Type Apply or Cancel.", "Type Apply to do it, or Cancel and say it another way.", "Confirm only if this is the right drive."] {
        text = text.replace(typed, "");
    }
    let text = if reply["run_here"].is_object() && std::io::stdout().is_terminal() {
        text.replacen("Open Terminal in ", "Run in ", 1).replacen(" and run:", ":", 1).replace(", so OSBox opens it in Terminal where you can watch it.", ", so it runs right here.").replace(", so OSBox opens it in Terminal.", ", so it runs right here.")
    } else {
        text
    };
    let text = text.trim_end().trim_start_matches('\n');
    let pending = reply["pending"].is_string();
    let items = reply["items"].as_array().cloned().unwrap_or_default();
    // The headline is the first line, or its first sentence when the line is long.
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    let (title, body) = if first.chars().count() <= 120 {
        (first.to_string(), rest.to_string())
    } else {
        match first.find(". ").or_else(|| first.find("? ")).filter(|i| *i <= 110) {
            Some(i) => (first[..=i].to_string(), format!("{}\n{rest}", first[i + 1..].trim())),
            None => (first.to_string(), rest.to_string()),
        }
    };
    let lower = text.to_lowercase();
    let icon = if lower.contains("🛑") || lower.starts_with("osbox can't help") {
        style.red("✕")
    } else if pending {
        if reply["danger"] == true { style.yellow("⚠") } else { style.cyan("?") }
    } else if lower.starts_with("i can't do that yet") || lower.starts_with("i couldn't") {
        style.dim("·")
    } else if lower.starts_with("okay, i won't") {
        style.yellow("⊘")
    } else if reply["undo"] == true {
        style.green("✓")
    } else {
        style.cyan("ℹ\u{FE0E}")
    };
    let title = strip_showing(&title);
    let title = render::title(title.trim(), style);
    match render::width().filter(|_| style.on) {
        Some(w) if w > 2 => {
            for (n, line) in render::wrap(&title, w - 2, Some(0)).iter().enumerate() {
                println!("{} {line}", if n == 0 { icon.as_str() } else { " " });
            }
        }
        _ => println!("{icon} {title}"),
    }
    // With numbered results, their lines in the text aren't repeated (nor a
    // heading over them), and the results come before the closing lines ("Total size…").
    let listed = |line: &str| {
        let t = line.trim_start();
        line.starts_with(' ') || line.starts_with('\t') || t.starts_with('•') || t.starts_with('●') || t.starts_with("📁") || t.starts_with("📄") || t.starts_with("Showing ")
    };
    let all: Vec<&str> = body.lines().collect();
    let body_lines: Vec<&str> = all
        .iter()
        .enumerate()
        .filter(|(n, line)| {
            items.is_empty() || !(listed(line) || (!line.trim().is_empty() && all[n + 1..].iter().find(|l| !l.trim().is_empty()).is_some_and(|l| listed(l))))
        })
        .map(|(_, line)| *line)
        .collect();
    if items.is_empty() {
        if style.on {
            for line in render::body(&body_lines, style) {
                println!("{line}");
            }
        } else {
            for line in &body_lines {
                println!("  {line}");
            }
        }
    }
    if !items.is_empty() {
        let width = items.iter().take(30).map(|i| i["label"].as_str().unwrap_or("").chars().count()).max().unwrap_or(0).min(48);
        for (n, item) in items.iter().take(30).enumerate() {
            let label: String = item["label"].as_str().unwrap_or("").chars().take(48).collect();
            let pad = width.saturating_sub(label.chars().count());
            let extra = item["extra"]["title"].as_str().map(|t| style.dim(&format!("  [{t}]"))).unwrap_or_default();
            println!("  {} {label}{}  {}{extra}", style.paint("1;36", &format!("{:>2}", n + 1)), " ".repeat(pad), style.dim(item["detail"].as_str().unwrap_or("")));
        }
        if items.len() > 30 {
            println!("  {}", style.dim(&format!("…and {} more", items.len() - 30)));
        }
        let closing: Vec<String> = body_lines.iter().filter(|l| !l.trim().is_empty()).map(|l| strip_showing(l).trim().to_string()).collect();
        if style.on {
            for line in render::body(&closing.iter().map(String::as_str).collect::<Vec<_>>(), style) {
                println!("{line}");
            }
        } else {
            for line in &closing {
                println!("  {line}");
            }
        }
        println!("  {}", style.dim(&format!("o 1 opens the first{}", if items.iter().any(|i| i["extra"].is_object()) { "; o 1 b uses its button (Show in Finder, Join, Text, Done)" } else { "" })));
        save_items(reply);
    }
    if reply["undo"] == true {
        println!("  {}", style.dim("o undo reverses this"));
    }
}

/// Drops "Showing 10 here (newest first):", which the numbered list replaces.
fn strip_showing(text: &str) -> String {
    match text.find("Showing ") {
        Some(i) if text[i..].contains("here") => {
            let end = text[i..].find("):").map(|j| i + j + 2).unwrap_or(text.len());
            format!("{}{}", &text[..i], &text[end..]).trim_end().to_string()
        }
        _ => text.to_string(),
    }
}

// ---------- Results of the last answer ----------

fn items_file() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("osbox").join("last-results.json"))
}

fn save_items(reply: &Value) {
    let Some(items) = reply["items"].as_array().filter(|i| !i.is_empty()) else { return };
    if let Some(path) = items_file() {
        let _ = std::fs::create_dir_all(path.parent().unwrap_or(&path));
        let _ = std::fs::write(&path, json!(items).to_string());
    }
}

fn open_saved(n: usize, button: Option<&str>, session: &mut Session, style: &Style) -> i32 {
    let items: Vec<Value> = items_file().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let Some(item) = n.checked_sub(1).and_then(|i| items.get(i)) else {
        eprintln!("There's no result {n}. Ask something first, for example: o find pdf files in downloads");
        return 1;
    };
    let what = match button {
        Some(_) => item["extra"]["open"].as_str(),
        None => item["open"].as_str(),
    };
    let Some(what) = what else {
        eprintln!("Result {n} has no second button.");
        return 1;
    };
    open_item(what, session, style)
}

/// What opening a result does: the same as clicking it in the bar.
fn open_item(what: &str, session: &mut Session, style: &Style) -> i32 {
    let (kind, value) = what.split_once(':').unwrap_or(("", what));
    let run = |args: &[&str]| std::process::Command::new("/usr/bin/open").args(args).status().map(|s| s.success()).unwrap_or(false);
    let ok = match kind {
        "ask" => return request_once(session, value, false, style),
        "url" => run(&[value]),
        "path" => run(&[value]),
        "reveal" => run(&["-R", value]),
        "mail" if value.chars().all(|c| c.is_ascii_digit()) => std::process::Command::new("/usr/bin/osascript")
            .args(["-e", &format!("tell application \"Mail\"\nopen (first message of inbox whose id is {value})\nactivate\nend tell")])
            .status()
            .map(|s| s.success())
            .unwrap_or(false),
        _ => false,
    };
    if ok {
        println!("{}", style.dim("Opened."));
        0
    } else {
        eprintln!("Couldn't open that.");
        1
    }
}

// ---------- Conversation ----------

fn conversation(session: &mut Session, style: &Style) -> i32 {
    if !std::io::stdin().is_terminal() {
        // Piped requests: one per line.
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if !line.trim().is_empty() {
                request_once(session, line.trim(), false, style);
            }
        }
        return 0;
    }
    println!("{} {}", style.bold("OSBox"), style.dim("· say what you want, paste an error or command · a number opens a result · q quits"));
    loop {
        print!("{} ", style.paint("1;36", "o›"));
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        if std::io::stdin().lock().read_line(&mut line).unwrap_or(0) == 0 {
            println!();
            return 0;
        }
        let line = line.trim();
        match line {
            "" => continue,
            "q" | "quit" | "exit" | "bye" => return 0,
            "help" | "?" => {
                request_once(session, "help", false, style);
                continue;
            }
            _ => {}
        }
        let mut parts = line.split_whitespace();
        if let (Some(Ok(n)), rest) = (parts.next().map(str::parse::<usize>), parts.next()) {
            if line.split_whitespace().count() <= 2 {
                open_saved(n, rest, session, style);
                continue;
            }
        }
        request_once(session, line, false, style);
        println!();
    }
}

// ---------- Installing the `o` command ----------

/// Links `o` to this program in the first writable folder on PATH (preferring
/// ~/.local/bin and Homebrew's bin). Nothing else on the Mac changes.
fn install_command(args: &[String]) -> i32 {
    let me = match std::env::current_exe().and_then(std::fs::canonicalize) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Couldn't find OSBox itself: {e}");
            return 1;
        }
    };
    let installer = me.parent().and_then(|p| p.parent()).and_then(|p| p.parent())
        .map(|p| p.join("install.sh"));
    let Some(installer) = installer.filter(|p| p.is_file()) else {
        eprintln!("The CLI is installed independently from OSBox.app. Extract OSBox-cli.zip and run sh install.sh, or use the osbox-cli Homebrew formula. Remove a Homebrew installation with brew uninstall osbox-cli.");
        return 1;
    };
    match std::process::Command::new("/bin/sh").arg(installer).args(args).status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(e) => { eprintln!("Couldn't start the CLI installer: {e}"); 1 }
    }
}
