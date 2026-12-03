//! Discover Apple's system commands and apps. Discovery is not a coverage claim.
use crate::process;
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

pub const SYSTEM_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

pub fn commands() -> Vec<String> {
    let mut names = BTreeSet::new();
    for dir in SYSTEM_PATH.split(':') {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                if fs::metadata(entry.path())
                    .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
                {
                    names.insert(entry.file_name().to_string_lossy().into_owned());
                }
            }
        }
    }
    names.into_iter().collect()
}

pub fn apps() -> Vec<PathBuf> {
    let mut apps = Vec::new();
    for dir in ["/System/Applications", "/System/Applications/Utilities"] {
        if let Ok(entries) = fs::read_dir(dir) {
            apps.extend(
                entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.extension().is_some_and(|e| e == "app")),
            );
        }
    }
    for path in [
        "/System/Library/CoreServices/Finder.app",
        "/Applications/Safari.app",
    ] {
        if Path::new(path).is_dir() {
            apps.push(path.into());
        }
    }
    apps.sort();
    apps
}

pub fn inventory() -> Value {
    let version = Command::new("/usr/bin/sw_vers")
        .arg("-productVersion")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    let builtins = Command::new("/bin/zsh")
        .args(["-f", "-c", "print -rl -- ${(ok)builtins}"])
        .output()
        .ok()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    json!({"schema":1,"platform":"macos","version":version,"commands":commands(),"zsh_builtins":builtins,
        "apps":apps(),"coverage":"discovered; individual workflows require validation", "shell":"/bin/zsh",
        "excluded":"Third-party applications, Homebrew, and separately installed developer tools are outside the supported inventory. Some system command paths may be developer-tool stubs."})
}

pub fn summary() -> String {
    let inventory = inventory();
    format!("macOS {}\n{} system command paths, {} zsh builtins, {} native apps discovered.\n\nCommands\n{}\n\nNative apps\n{}\n\nDiscovery does not mean every workflow has been verified.\nUse Shell: <script> for a command preview. Use Terminal: <script> for an interactive session in Apple's Terminal.",
        inventory["version"].as_str().unwrap_or("unknown"), commands().len(), inventory["zsh_builtins"].as_array().map_or(0, Vec::len), apps().len(), commands().join(", "),
        apps().iter().map(|p| p.file_stem().unwrap().to_string_lossy()).collect::<Vec<_>>().join(", "))
}

fn looks_like_shell_question(script: &str) -> bool {
    // `what` is a real executable, so command lookup alone accepts ordinary
    // questions. Limit this hint to plain prose, preserving quoted operands,
    // explicit paths and compound code. `command what ...` disambiguates intent.
    let text = script.trim();
    if text.contains(['\n', '\r'])
        || !text
            .chars()
            .all(|c| c.is_alphanumeric() || c.is_whitespace() || c == '?')
    {
        return false;
    }
    let lower = text.to_lowercase();
    let mut words = lower.split_whitespace();
    matches!(words.next(), Some("what"))
        && matches!(words.next(), Some("is" | "are" | "does" | "do" | "can"))
}

pub fn validate_script(script: &str, cwd: &Path, interactive: bool) -> Result<(), String> {
    if looks_like_shell_question(script) {
        return Err(
            "This looks like a question, so no script is ready to run.\n\n\
             Ask OSBox in your own words instead, for example: Explain the shell.\n\n\
             Shell: and Terminal: accept code, such as: Shell: df -h\n\n\
             If you intended to use the literal what command, write: command what <files>"
                .into(),
        );
    }
    let syntax = process::run(
        Command::new("/bin/zsh")
            .args(["-f", "-n", "-c", script])
            .current_dir(cwd),
        Duration::from_secs(2),
        4096,
    )?;
    if syntax.code != Some(0) {
        return Err(format!(
            "The script has invalid zsh syntax:\n{}",
            syntax.stderr
        ));
    }

    // Only resolve a literal leading word. Do not evaluate expansions or try to
    // interpret compound shell grammar. zsh itself recognizes reserved words.
    let script = script.trim_start();
    let word = script.split_whitespace().next().unwrap_or("");
    let rest = script[word.len()..].trim_start();
    if word.is_empty()
        || !word
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_./-".contains(&b))
        || rest.starts_with('(')
    // function definition, including `name () { ... }`
    {
        return Ok(());
    }
    let mut command = Command::new("/bin/zsh");
    command.args([
        "-f",
        "-c",
        "whence -w -- \"$1\"",
        "osbox-script-check",
        word,
    ]);
    command.current_dir(cwd);
    if !interactive {
        command.env("PATH", SYSTEM_PATH);
    }
    let lookup = process::run(&mut command, Duration::from_secs(2), 4096)?;
    if lookup.code != Some(0) {
        return Err(format!(
            "No script is ready to run: '{word}' is not an available command.\n\n\
             Shell: and Terminal: accept code, such as: Shell: df -h\n\n\
             To have OSBox do it for you, Ask OSBox in your own words, \
             for example: How much disk space is free?"
        ));
    }
    Ok(())
}

pub fn shell(script: &str, cwd: &Path) -> Result<process::Output, String> {
    process::run(
        Command::new("/bin/zsh")
            .args(["-f", "-o", "PIPE_FAIL", "-c", script])
            .current_dir(cwd)
            .env("PATH", SYSTEM_PATH),
        Duration::from_secs(30),
        65536,
    )
}

pub fn describe(output: &process::Output) -> String {
    format!(
        "Exit status: {}{}\n{}{}{}",
        output.code.map_or("signal".into(), |c| c.to_string()),
        if output.truncated {
            " (output truncated)"
        } else {
            ""
        },
        plain_overstrikes(&output.stdout),
        if output.stderr.is_empty() {
            ""
        } else {
            "\nStandard error:\n"
        },
        plain_overstrikes(&output.stderr)
    )
}

// Manual formatters express bold/underline as overlaid characters (N\bN,
// _\bN). NSTextView does not interpret those cursor movements. Normalize only
// the displayed text; captured process bytes and redirected files stay intact.
fn plain_overstrikes(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut line = Vec::new();
    let mut cursor: usize = 0;
    for ch in text.chars() {
        match ch {
            '\u{8}' => cursor = cursor.saturating_sub(1),
            '\n' => {
                result.extend(line.drain(..));
                result.push('\n');
                cursor = 0;
            }
            _ => {
                if cursor < line.len() {
                    // Preserve the visible letter for either underline order.
                    if ch != '_' || line[cursor] == '_' {
                        line[cursor] = ch;
                    }
                } else {
                    line.push(ch);
                }
                cursor += 1;
            }
        }
    }
    result.extend(line);
    result
}

// Recognize whole, explicit reference requests, then resolve the name against
// the installed inventory. This is not a list of special-cased command names.
// Requests with task arguments or additional instructions stay with the planner.
pub fn reference_command(request: &str) -> Option<String> {
    let normalized = request
        .trim_end_matches(['?', '.', '!'])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    let body = [
        "i want to learn ",
        "i would like to learn ",
        "teach me ",
        "learn ",
        "explain ",
        "show me the manual for ",
        "show the manual for ",
    ]
    .iter()
    .find_map(|prefix| normalized.strip_prefix(prefix))?;
    let body = body.strip_prefix("the ").unwrap_or(body);
    let body = body.strip_prefix("command ").unwrap_or(body);
    let body = body.strip_suffix(" command").unwrap_or(body);
    let body = body
        .strip_prefix('`')
        .and_then(|s| s.strip_suffix('`'))
        .unwrap_or(body);
    commands()
        .into_iter()
        .find(|name| name.eq_ignore_ascii_case(body))
}

pub fn terminal(script: &str, cwd: &Path) -> Result<String, String> {
    use std::io::Write;
    // Terminal owns this interactive session. The script deletes its launch file.
    let mut file = tempfile::Builder::new()
        .prefix("osbox-")
        .suffix(".command")
        .tempfile()
        .map_err(|e| e.to_string())?;
    writeln!(file, "#!/bin/zsh\n/bin/rm -- \"$0\"\ncd -- {} || exit\n{}\nprintf '\\nOSBox command finished. Interactive shell follows.\\n'\nexec /bin/zsh -l", quote(&cwd.to_string_lossy()), script).map_err(|e| e.to_string())?;
    file.as_file()
        .set_permissions(fs::Permissions::from_mode(0o700))
        .map_err(|e| e.to_string())?;
    let (_, path) = file.keep().map_err(|e| e.to_string())?;
    let result = Command::new("/usr/bin/open")
        .args(["-b", "com.apple.Terminal"])
        .arg(&path)
        .output()
        .map_err(|e| e.to_string());
    match result {
        Ok(output) if output.status.success() => Ok("Opened an interactive session in Apple's Terminal. Output and keyboard input stay in that window; OSBox has not verified the command's outcome.".into()),
        other => {
            let _ = fs::remove_file(path);
            Err(other.map(|o| String::from_utf8_lossy(&o.stderr).into_owned()).unwrap_or_else(|e| e))
        }
    }
}

pub fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

pub fn manual(name: &str) -> Result<String, String> {
    if !commands().iter().any(|command| command == name) {
        return Err("Choose a system command from Show native capabilities.".into());
    }
    let output = process::run(
        Command::new("/usr/bin/man")
            .args(["-M", "/usr/share/man", "-P", "/bin/cat", name])
            .env("MANWIDTH", "90")
            .env("TERM", "dumb"),
        Duration::from_secs(5),
        65536,
    )?;
    if output.code != Some(0) {
        return Err(format!(
            "No bundled manual is available for {name}. {}",
            output.stderr
        ));
    }
    let mut text = plain_overstrikes(&output.stdout);
    if output.truncated {
        text.push_str("\n[Manual truncated at 64 KiB]");
    }
    Ok(text)
}

pub fn dictionary(name: &str) -> Result<String, String> {
    let app = apps()
        .into_iter()
        .find(|path| {
            path.file_stem()
                .is_some_and(|stem| stem.to_string_lossy().eq_ignore_ascii_case(name))
        })
        .ok_or("Choose a native app from Show native capabilities.")?;
    let output = process::run(
        Command::new("/usr/bin/sdef").arg(app),
        Duration::from_secs(5),
        65536,
    )?;
    if output.code != Some(0) {
        return Err(format!(
            "This app does not expose a readable scripting dictionary: {}",
            output.stderr
        ));
    }
    Ok(format!(
        "{}{}",
        output.stdout,
        if output.truncated {
            "\n[Dictionary truncated at 64 KiB]"
        } else {
            ""
        }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn questions_do_not_become_what_command_previews() {
        for question in [
            "what is shell",
            "What IS a shell?",
            "  what are shell commands  ",
            "what does zsh do?",
        ] {
            assert!(looks_like_shell_question(question), "{question}");
        }
        for script in [
            "what program",
            "what is.txt",
            "what 'is' shell",
            "command what is shell",
            "/usr/bin/what is shell",
            "printf 'what is shell'",
            "what is shell; printf done",
            "what is shell\nprintf done",
            "who am i",
            "which shell",
        ] {
            assert!(!looks_like_shell_question(script), "{script}");
        }
    }
    #[test]
    fn manual_overstrikes_render_as_plain_text() {
        assert_eq!(
            plain_overstrikes("N\x08NA\x08AM\x08ME\x08E\n_\x08s_\x08e_\x08d\n"),
            "NAME\nsed\n"
        );
        assert_eq!(
            plain_overstrikes("x\x08_ é\x08é\n\x08next_line\n"),
            "x é\nnext_line\n"
        );
        assert_eq!(
            plain_overstrikes("plain_under_score\tα\n"),
            "plain_under_score\tα\n"
        );
        assert_eq!(plain_overstrikes("X\x08Y\x08Z"), "Z");
    }
    #[test]
    fn reference_requests_resolve_inventory_without_swallowing_tasks() {
        for (request, name) in [
            ("I want to learn sed command", "sed"),
            ("Teach me the awk command", "awk"),
            ("Explain `grep` command?", "grep"),
            ("Show me the manual for tar", "tar"),
            ("Learn the command sort", "sort"),
        ] {
            assert_eq!(reference_command(request).as_deref(), Some(name));
        }
        for request in [
            "Use sed to replace red with green",
            "Learn sed and awk",
            "Explain sed then delete files",
            "Learn $(touch marker)",
            "Learn not-a-system-command",
            "Run sed",
        ] {
            assert_eq!(reference_command(request), None, "{request}");
        }
    }
    #[test]
    fn shell_composes_and_preserves_quoted_paths() {
        let dir = tempfile::tempdir().unwrap();
        let output = shell(
            "printf 'b\\na\\n' | sort > 'two words.txt'; cat 'two words.txt'",
            dir.path(),
        )
        .unwrap();
        assert_eq!(output.code, Some(0));
        assert_eq!(output.stdout, "a\nb\n");
        assert_eq!(
            fs::read_to_string(dir.path().join("two words.txt")).unwrap(),
            "a\nb\n"
        );
        assert_ne!(shell("false | cat", dir.path()).unwrap().code, Some(0));
    }
    #[test]
    fn discovers_native_tools_without_homebrew() {
        let names = commands();
        assert!(names.contains(&"osascript".into()));
        assert!(names.contains(&"ls".into()));
        assert!(names.contains(&"tar".into())); // /usr/bin/tar is a native executable symlink.
        assert!(apps().iter().any(|p| p.ends_with("Finder.app")));
        assert!(!apps()
            .iter()
            .any(|p| p.to_string_lossy().contains("Google Chrome")));
    }
}
