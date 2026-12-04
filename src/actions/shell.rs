//! Help with Terminal: explain and risk-check commands the user brings, explain
//! errors, inspect PATH and installed tools, and fix "command not found".
//! OSBox never invents commands here; it only reads, checks and (after Apply) runs
//! the user's own command.
use super::{done, files, journal, mac, Context, Outcome, Place};
use crate::process;
use serde_json::{json, Value};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum ShellAct {
    Explain(String),
    Safety(String),
    ExplainError(String),
    ShowPath,
    Which(String),
    OpenTerminal(Place),
    FixNotFound(String),
    AddPath { name: String, dir: PathBuf, line: String },
    Run(String),
    /// Interactive or long-running commands: opened in Apple's Terminal.
    RunInTerminal(String),
}

const COMMANDS: &str = include_str!("commands.tsv");
const ERRORS: &str = include_str!("errors.tsv");

fn table(data: &'static str) -> impl Iterator<Item = Vec<&'static str>> {
    data.lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(|l| l.split('\t').collect())
}

/// Whether OSBox's command table explains this program ("npm", "git").
pub fn known_command(name: &str) -> bool {
    meaning(name).is_some()
}

fn meaning(key: &str) -> Option<&'static str> {
    table(COMMANDS).find(|row| row[0] == key).map(|row| row[1])
}

// ---------- Recognising pasted commands ----------

/// Programs that are only ever commands, never the first word of an English
/// request. Typing one starts a command even without flags ("npm install").
const COMMAND_ONLY: &[&str] = &[
    "ls", "ll", "pwd", "df", "du", "cd", "cat", "grep", "egrep", "rg", "sed", "awk", "echo", "printf", "export", "source", "alias", "unset", "env", "chmod", "chown", "chflags", "rm", "rmdir", "mv", "cp", "mkdir", "ln", "tar", "gzip", "gunzip", "ditto", "xattr", "sudo", "su",
    "npm", "npx", "pnpm", "yarn", "bun", "bunx", "deno", "node", "nvm", "corepack", "brew", "pip", "pip3", "pipx", "python", "python3", "uv", "uvx", "conda", "poetry", "ruby", "gem", "bundle", "rails", "cargo", "rustc", "rustup", "swift", "xcodebuild", "xcrun", "xcode-select", "pod", "java", "javac", "mvn", "gradle", "dotnet", "php", "composer", "perl", "go",
    "curl", "wget", "ssh", "scp", "sftp", "rsync", "ssh-keygen", "ssh-add", "ping", "traceroute", "nslookup", "dig", "host", "ifconfig", "netstat", "lsof", "nc", "networksetup", "scutil", "dscacheutil",
    "ps", "top", "htop", "kill", "killall", "pkill", "pgrep", "launchctl", "defaults", "diskutil", "hdiutil", "tmutil", "pmset", "mdfind", "mdutil", "softwareupdate", "systemsetup", "csrutil", "nvram", "spctl", "codesign", "plutil", "sw_vers", "uname", "whoami", "uptime", "caffeinate", "osascript", "shortcuts", "zsh", "bash", "sh", "tmux", "vim", "vi", "nano", "emacs", "less", "head", "tail", "wc", "sort", "uniq", "xargs", "chsh",
    "docker", "kubectl", "terraform", "aws", "gcloud", "az", "gh", "git", "claude", "ollama", "jq", "ffmpeg", "sqlite3", "psql", "mysql", "redis-cli", "make", "cmake", "jupyter", "flask", "uvicorn",
];

/// Program names that are also English words: these start a command only with
/// shell syntax after them ("find . -name x", "open -a Safari", "say hi > f").
const ENGLISH_WORDS: &[&str] = &[
    "make", "go", "kill", "sort", "head", "tail", "top", "host", "less", "source", "ping", "find", "open", "say", "sleep", "date", "cal", "file", "test", "look", "which", "who", "man", "zip", "unzip", "touch", "cut", "join", "split", "paste", "time", "wait", "print", "type", "history", "clear", "yes", "stop", "start", "list", "show", "copy", "move", "rename", "lock", "units", "leave", "tr", "say",
];

/// Ones that are a complete command on their own.
const ALONE_OK: &[&str] = &["top", "make", "date", "cal", "history", "clear", "who"];

/// Words that mark a sentence about a tool rather than the tool's command line.
const SENTENCE_WORDS: &[&str] = &["in", "on", "of", "at", "all", "files", "folder", "some", "is", "isn't", "isnt", "not", "won't", "wont", "doesn't", "doesnt", "can't", "cant", "why", "how", "what", "my", "me", "i", "please", "broken", "working", "work", "stuck", "help", "should", "the", "a", "an", "for", "from", "with", "to", "it", "this", "that", "and", "you"];

/// Commands that do something useful with no arguments ("ls", "top"). Others
/// typed alone ("sed", "grep", "cp") only print a usage error, so OSBox explains
/// them instead of offering to run them.
pub fn runs_alone(cmd: &str) -> bool {
    matches!(
        cmd,
        "ls" | "ll" | "pwd" | "df" | "du" | "ps" | "top" | "htop" | "whoami" | "uptime" | "date" | "cal" | "history" | "env" | "printenv" | "clear"
            | "claude" | "node" | "python" | "python3" | "irb" | "sw_vers" | "uname" | "ifconfig" | "netstat" | "w" | "who" | "id" | "hostname" | "vim" | "vi"
            | "nano" | "emacs" | "zsh" | "bash" | "sh" | "tmux" | "make" | "caffeinate" | "lsof" | "sqlite3" | "psql" | "mysql" | "redis-cli" | "ollama" | "yes"
    )
}

/// Programs whose first argument is a subcommand word ("npm install").
const SUBCOMMAND_TOOLS: &[&str] = &[
    "npm", "npx", "pnpm", "yarn", "bun", "bunx", "deno", "brew", "pip", "pip3", "pipx", "uv", "uvx", "conda", "poetry", "gem", "bundle", "rails", "cargo", "rustup", "swift", "xcodebuild", "xcrun", "xcode-select", "pod", "mvn", "gradle", "dotnet", "go", "docker", "kubectl", "terraform", "aws", "gcloud", "az", "gh", "git", "claude", "ollama", "launchctl", "defaults", "diskutil", "hdiutil", "tmutil", "pmset", "networksetup", "softwareupdate", "scutil", "shortcuts", "sudo", "nvm", "corepack", "flask", "jupyter", "uvicorn", "node", "python", "python3",
];

const GIT_COMMANDS: &[&str] = &[
    "status", "log", "diff", "add", "commit", "push", "pull", "fetch", "clone", "init", "checkout", "switch", "branch", "merge", "rebase", "reset", "restore", "stash", "tag", "remote", "show", "blame", "config", "revert", "cherry-pick", "rm", "mv", "clean", "submodule", "worktree", "bisect", "reflog", "lfs", "archive", "describe", "shortlog", "grep",
];

const MAKE_TARGETS: &[&str] = &["install", "build", "test", "tests", "clean", "all", "dev", "run", "release", "lint", "check", "setup", "deps", "start", "serve", "docs"];

/// A file or path argument: "notes.txt", "./x", "~/a", "*.log", "src/".
fn file_like(w: &str) -> bool {
    // A quoted or escaped argument is code: echo 'hello', printf "done\n".
    if w.starts_with('\'') || w.starts_with('"') || w.contains('\\') {
        return true;
    }
    let w = w.trim_matches(|c| c == '"' || c == '\'');
    w.contains('/') || w.starts_with('~') || w.contains('*') || w.starts_with('$') || w.starts_with('-')
        || w.rsplit_once('.').is_some_and(|(stem, ext)| !stem.is_empty() && (1..=5).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric()) && ext.chars().any(|c| c.is_ascii_alphabetic()))
}

/// Flags or shell operators: things English requests don't contain.
/// Words that almost never appear in a command line but do in a description of
/// one: "npm install -g fails with EACCES", "git says detached HEAD".
const DESCRIBING_WORDS: &[&str] = &["fails", "failed", "failing", "fail", "says", "said", "doesn't", "doesnt", "won't", "wont", "isn't", "isnt", "can't", "cant", "why", "how", "keeps", "stopped", "broke", "hangs", "crashes", "gives", "giving", "shows", "showing", "called", "named", "mean", "means", "missing", "command", "will", "would", "should", "could"];

fn has_strong_syntax(text: &str) -> bool {
    text.split_whitespace().skip(1).any(|w| w.starts_with('-') && w.len() > 1 && !w.starts_with("--") || w.starts_with("--") && w.len() > 2)
        || ["|", "&&", "||", ";", ">", "<", "$(", "${", "`", "\n"].iter().any(|op| text.contains(op))
        || text.split_whitespace().skip(1).any(|w| w == ".")
}

/// Explicit command syntax: a real command line (a known program first) that
/// uses flags, pipes, redirects or paths. Such input is taken literally; a bare
/// word like "clear" or "ls" is an ordinary request for the model to read.
pub fn has_syntax(text: &str) -> bool {
    let t = text.trim();
    let t = t.strip_prefix("$ ").or_else(|| t.strip_prefix("% ")).unwrap_or(t);
    has_shell_syntax(t) && pasted_command(t).is_some()
}

fn has_shell_syntax(text: &str) -> bool {
    has_strong_syntax(text) || text.split_whitespace().skip(1).any(|w| w.starts_with("./") || w.starts_with("../") || w.starts_with('/') || w.starts_with("~/") || w == "~")
}

/// The command when the whole request is a pasted command line ("df -h",
/// "cd app && npm run dev", "$ brew install node"), or None for English.
pub fn pasted_command(raw: &str) -> Option<String> {
    let text = raw.trim();
    // Copied from docs: "$ npm install" or "% ls".
    let text = text.strip_prefix("$ ").or_else(|| text.strip_prefix("% ")).unwrap_or(text).trim();
    if text.is_empty() || text.len() > 4000 {
        return None;
    }
    let first = text.split_whitespace().next()?;
    // Question words that happen to be programs (/usr/bin/what, /usr/bin/which).
    if matches!(first.to_lowercase().as_str(), "what" | "where" | "when" | "why" | "how" | "is" | "can" | "does" | "do" | "should" | "please") {
        return None;
    }
    let words: Vec<String> = text.split_whitespace().map(|w| w.to_lowercase()).collect();
    let syntax = has_shell_syntax(text);
    // A question about a command ("why does npm install fail?") is not the command.
    let sentence = text.ends_with('?') || words.iter().skip(1).filter(|w| SENTENCE_WORDS.contains(&w.trim_matches(|c: char| !c.is_alphanumeric() && c != '\''))).count() >= 2;
    let describing = words.iter().any(|w| DESCRIBING_WORDS.contains(&w.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'')));
    let sentence = sentence || describing;
    let path_program = (first.starts_with("./") || first.starts_with('/') || first.starts_with("~/")) && first.len() > 2;
    let assignment = first.contains('=') && !first.starts_with('=') && first.split('=').next().is_some_and(|n| n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
    let program = first.to_lowercase();
    let ok = if path_program || assignment {
        !text.ends_with('?')
    } else if ENGLISH_WORDS.contains(&program.as_str()) {
        (has_strong_syntax(text) && !sentence)
            || (words.len() == 1 && ALONE_OK.contains(&program.as_str()))
            // "touch notes.txt", "head log.txt": every argument is a file name.
            || (!sentence && words.len() > 1 && words[1..].iter().all(|w| file_like(w)))
            // "make install", "make build": a make target.
            || (program == "make" && words.len() == 2 && MAKE_TARGETS.contains(&words[1].as_str()))
    } else if COMMAND_ONLY.contains(&program.as_str()) {
        if syntax {
            !text.ends_with('?') && !describing
        } else if words.len() == 1 {
            // "claude", "ls", "pwd".
            true
        } else if SUBCOMMAND_TOOLS.contains(&program.as_str()) {
            // "npm install", "brew doctor"; git only with a real git command ("git gud" isn't).
            // "shortcuts app accessibility" is a question; the shortcuts tool has four commands.
            !sentence && (program != "git" || GIT_COMMANDS.contains(&words[1].as_str())) && (program != "shortcuts" || matches!(words[1].as_str(), "run" | "list" | "view" | "sign" | "help" | "--help" | "-h"))
        } else {
            // "cat notes.txt" is a command; "cat videos" and "echo chamber" are English.
            !sentence && words[1..].iter().any(|w| file_like(w))
        }
    } else {
        // Any other program on this Mac, with flags or operators: "open -a Safari".
        has_strong_syntax(text) && !sentence && crate::native::commands().iter().any(|c| c == first)
    };
    ok.then(|| text.to_string())
}

/// A pasted command that is clearly code (flags, operators, a path to a
/// program, an assignment, several lines): it runs before catalog routing.
pub fn clear_command(raw: &str) -> Option<String> {
    let cmd = pasted_command(raw)?;
    let first = cmd.split_whitespace().next().unwrap_or("");
    let mut w = cmd.split_whitespace();
    let (prog, verb) = (w.next().unwrap_or(""), w.next().unwrap_or(""));
    // "brew install node", "npm run build", "pip install requests": package-manager commands.
    let package_command = matches!(prog, "brew" | "npm" | "pnpm" | "yarn" | "bun" | "pip" | "pip3" | "pipx" | "gem" | "cargo" | "uv" | "conda" | "port")
        && matches!(verb, "install" | "i" | "add" | "remove" | "rm" | "uninstall" | "upgrade" | "update" | "run" | "test" | "ci" | "init" | "build" | "outdated" | "list" | "ls" | "info" | "search" | "doctor" | "cleanup" | "audit" | "exec" | "sync")
;
    let clear = package_command || has_strong_syntax(&cmd) || first.starts_with("./") || first.starts_with('/') || first.starts_with("~/") || (first.contains('=') && !first.starts_with('='));
    clear.then_some(cmd)
}

/// Why a command must run in Apple's Terminal rather than inside OSBox, which
/// shows output when the command finishes (and stops it after a minute).
pub fn needs_terminal(command: &str) -> Option<&'static str> {
    const KEYBOARD: &str = "It needs your keyboard, so OSBox opens it in Terminal.";
    const KEEPS_RUNNING: &str = "It keeps running until you stop it (press Control-C in Terminal), so OSBox opens it in Terminal.";
    const LONG: &str = "It can take several minutes and may ask questions, so OSBox opens it in Terminal where you can watch it.";
    const PASSWORD: &str = "It asks for your Mac password, so OSBox opens it in Terminal.";
    for part in command.split(['\n', ';', '|', '&']).map(str::trim).filter(|p| !p.is_empty()) {
        let words: Vec<&str> = part.split_whitespace().collect();
        let mut i = 0;
        while i < words.len() && (words[i].contains('=') || matches!(words[i], "env" | "time" | "nohup" | "exec" | "command" | "(" | "{")) {
            i += 1;
        }
        let Some(&prog) = words.get(i) else { continue };
        let prog = prog.rsplit('/').next().unwrap_or(prog);
        let args = &words[i + 1..];
        let has = |a: &str| args.contains(&a);
        let reason = match prog {
            "sudo" | "su" | "passwd" | "login" | "chsh" => Some(PASSWORD),
            "vim" | "vi" | "nano" | "emacs" | "less" | "more" | "man" | "ssh" | "sftp" | "ftp" | "telnet" | "tmux" | "screen" | "htop" | "read" | "ssh-keygen" => Some(KEYBOARD),
            "top" if !has("-l") => Some(KEEPS_RUNNING),
            "watch" | "caffeinate" | "jupyter" | "uvicorn" => Some(KEEPS_RUNNING),
            "tail" if has("-f") || has("-F") => Some(KEEPS_RUNNING),
            "ping" if !args.iter().any(|a| a.starts_with("-c")) => Some(KEEPS_RUNNING),
            "log" if has("stream") => Some(KEEPS_RUNNING),
            "python" | "python3" | "node" | "irb" | "ruby" | "psql" | "mysql" | "sqlite3" | "redis-cli" | "bun" | "deno" | "claude" | "ollama" | "php"
                if args.is_empty() || (prog == "python3" || prog == "python") && args.first() == Some(&"-i") =>
            {
                Some(KEYBOARD)
            }
            "claude" if !args.iter().any(|a| *a == "-p" || *a == "--print" || *a == "--version" || *a == "-v" || *a == "--help") => Some(KEYBOARD),
            "ollama" if has("run") => Some(KEYBOARD),
            "python" | "python3" if args.windows(2).any(|w| w == ["-m", "http.server"]) => Some(KEEPS_RUNNING),
            "flask" | "rails" if has("run") || has("s") || has("server") => Some(KEEPS_RUNNING),
            "npm" | "pnpm" | "yarn" | "bun" if args.first().is_some_and(|a| matches!(*a, "start" | "dev" | "serve" | "watch")) || (has("run") && args.iter().any(|a| matches!(*a, "dev" | "start" | "serve" | "watch" | "preview"))) => Some(KEEPS_RUNNING),
            "npx" | "bunx" | "pnpx" if args.iter().any(|a| matches!(*a, "dev" | "start" | "serve" | "vite" | "next")) => Some(KEEPS_RUNNING),
            "docker" if has("-it") || has("-ti") || (has("up") && !has("-d")) || has("attach") || has("exec") && has("-it") => Some(KEEPS_RUNNING),
            "npm" | "pnpm" | "yarn" | "bun" | "pip" | "pip3" | "pipx" | "brew" | "gem" | "cargo" | "softwareupdate" | "xcodebuild" | "pod" | "conda" | "uv" | "rustup"
                if args.iter().any(|a| matches!(*a, "install" | "i" | "add" | "upgrade" | "update" | "build" | "sync" | "--install")) =>
            {
                Some(LONG)
            }
            "curl" | "wget" if command.contains("| sh") || command.contains("| bash") || command.contains("|sh") || command.contains("|bash") => Some(LONG),
            _ => None,
        };
        if reason.is_some() {
            return reason;
        }
    }
    None
}

// ---------- Tokenizer ----------

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Word(String),
    Op(&'static str),
}

fn lex(input: &str) -> Tok_ {
    let chars: Vec<char> = input.chars().collect();
    let mut toks = Vec::new();
    let mut word = String::new();
    let mut has_word = false;
    let mut i = 0;
    let mut unclosed = false;
    let flush = |word: &mut String, has: &mut bool, toks: &mut Vec<Tok>| {
        if *has {
            toks.push(Tok::Word(std::mem::take(word)));
            *has = false;
        }
    };
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        match c {
            '\'' | '"' => {
                has_word = true;
                let quote = c;
                i += 1;
                while i < chars.len() && chars[i] != quote {
                    if quote == '"' && chars[i] == '\\' && i + 1 < chars.len() {
                        i += 1;
                    }
                    word.push(chars[i]);
                    i += 1;
                }
                if i >= chars.len() {
                    unclosed = true;
                }
            }
            '\\' if next.is_some() => {
                word.push(next.unwrap());
                has_word = true;
                i += 1;
            }
            '$' if next == Some('(') => {
                let mut depth = 0;
                while i < chars.len() {
                    word.push(chars[i]);
                    if chars[i] == '(' {
                        depth += 1;
                    } else if chars[i] == ')' {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    i += 1;
                }
                has_word = true;
            }
            ' ' | '\t' => flush(&mut word, &mut has_word, &mut toks),
            // zsh runs each line as its own command.
            '\n' | '\r' => {
                flush(&mut word, &mut has_word, &mut toks);
                toks.push(Tok::Op(";"));
            }
            '`' => {
                word.push('`');
                i += 1;
                while i < chars.len() && chars[i] != '`' {
                    word.push(chars[i]);
                    i += 1;
                }
                word.push('`');
                has_word = true;
            }
            '|' | '&' | ';' | '>' | '<' => {
                let two: String = [c, next.unwrap_or(' ')].iter().collect();
                if c == '>' && word == "2" {
                    word.clear();
                    has_word = false;
                    let op = if chars.get(i + 1) == Some(&'&') && chars.get(i + 2) == Some(&'1') {
                        i += 2;
                        "2>&1"
                    } else {
                        "2>"
                    };
                    toks.push(Tok::Op(op));
                } else {
                    flush(&mut word, &mut has_word, &mut toks);
                    let op = match two.as_str() {
                        "&&" => "&&",
                        "||" => "||",
                        ">>" => ">>",
                        "&>" => "&>",
                        _ => match c {
                            '|' => "|",
                            '&' => "&",
                            ';' => ";",
                            '>' => ">",
                            _ => "<",
                        },
                    };
                    if op.len() == 2 {
                        i += 1;
                    }
                    toks.push(Tok::Op(op));
                }
            }
            _ => {
                word.push(c);
                has_word = true;
            }
        }
        i += 1;
    }
    flush(&mut word, &mut has_word, &mut toks);
    Tok_ { toks, unclosed }
}

#[allow(non_camel_case_types)]
struct Tok_ {
    toks: Vec<Tok>,
    unclosed: bool,
}

#[derive(Debug, Default, Clone)]
struct Segment {
    /// The operator that joined this segment to the previous one.
    joined_by: Option<&'static str>,
    words: Vec<String>,
    redirects: Vec<(&'static str, String)>,
    background: bool,
}

fn segments(input: &str) -> (Vec<Segment>, bool) {
    let lexed = lex(input);
    let mut out = vec![Segment::default()];
    let mut iter = lexed.toks.into_iter().peekable();
    while let Some(tok) = iter.next() {
        let current = out.last_mut().unwrap();
        match tok {
            Tok::Word(w) => current.words.push(w),
            Tok::Op(op @ (">" | ">>" | "<" | "2>" | "&>")) => {
                if let Some(Tok::Word(target)) = iter.peek().cloned() {
                    iter.next();
                    current.redirects.push((op, target));
                }
            }
            Tok::Op("2>&1") => current.redirects.push(("2>&1", String::new())),
            Tok::Op("&") => {
                current.background = true;
                out.push(Segment {
                    joined_by: Some(";"),
                    ..Default::default()
                });
            }
            Tok::Op(op) => out.push(Segment {
                joined_by: Some(op),
                ..Default::default()
            }),
        }
    }
    out.retain(|s| !s.words.is_empty() || !s.redirects.is_empty());
    (out, lexed.unclosed)
}

/// Skips sudo/env/assignments and returns (prefix notes, command index).
fn command_start(words: &[String]) -> (Vec<String>, usize) {
    let mut notes = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let w = &words[i];
        if w == "sudo" {
            notes.push("sudo: run the rest as administrator (asks for your password). It can change anything on the Mac.".into());
            // sudo's own options: "sudo -u root diskutil …" still runs diskutil.
            while words.get(i + 1).is_some_and(|o| o.starts_with('-')) {
                let takes_value = matches!(words[i + 1].as_str(), "-u" | "-g" | "-U" | "-C" | "-h" | "-p" | "-r" | "-t" | "-D" | "-R" | "-T");
                i += if takes_value { 2 } else { 1 };
            }
        } else if matches!(w.as_str(), "(" | "{" | "!" | "then" | "do" | "else") {
            // Subshells, groups and control words: the command follows.
        } else if w == "env" || w == "nohup" || w == "time" || w == "exec" {
            notes.push(format!("{w}: runs the following command{}", match w.as_str() {
                "nohup" => " and keeps it running after Terminal closes",
                "time" => " and reports how long it took",
                _ => "",
            }));
        } else if w.contains('=') && !w.starts_with('-') && w.split('=').next().is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')) {
            let (name, value) = w.split_once('=').unwrap();
            notes.push(format!("{name}={value}: sets the variable {name} just for this command"));
        } else {
            break;
        }
        i += 1;
    }
    (notes, i)
}

fn base(word: &str) -> String {
    let word = word.trim_start_matches(['(', '{']);
    Path::new(word)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| word.to_string())
}

fn explain_flag(cmd: &str, sub: Option<&str>, flag: &str) -> Vec<String> {
    let lookup = |f: &str| {
        sub.and_then(|s| meaning(&format!("{cmd} {s} {f}")))
            .or_else(|| meaning(&format!("{cmd} {f}")))
    };
    if let Some(m) = lookup(flag) {
        return vec![format!("{flag}: {m}")];
    }
    if !flag.starts_with("--") && flag.len() > 2 {
        let letters: Vec<String> = flag[1..]
            .chars()
            .map(|c| {
                let f = format!("-{c}");
                match lookup(&f) {
                    Some(m) => format!("{f}: {m}"),
                    None => format!("{f}: an option of {cmd}"),
                }
            })
            .collect();
        return letters;
    }
    vec![format!("{flag}: an option of {cmd}")]
}

fn explain_segment(seg: &Segment, unknown: &mut Vec<String>) -> Vec<String> {
    let mut lines = Vec::new();
    let (notes, start) = command_start(&seg.words);
    lines.extend(notes.into_iter().map(|n| format!("   {n}")));
    let Some(first) = seg.words.get(start) else {
        return lines;
    };
    let cmd = base(first);
    let rest = &seg.words[start + 1..];
    let sub = rest.first().filter(|w| !w.starts_with('-')).map(String::as_str);
    let whole = seg.words[start..].join(" ");
    let (title, used_sub) = if let Some(m) = meaning(&whole) {
        (format!("{whole} — {m}"), rest.len())
    } else if let Some(m) = sub.and_then(|s| meaning(&format!("{cmd} {s}"))) {
        let main = meaning(&cmd).map(|m| format!(" ({m})")).unwrap_or_default();
        (format!("{cmd} {} — {m}{main}", sub.unwrap()), 1)
    } else if let Some(m) = meaning(&cmd) {
        (format!("{cmd} — {m}"), 0)
    } else if first.starts_with("./") || first.starts_with('/') || first.ends_with(".sh") {
        (format!("{first} — runs a program or script file. OSBox can't tell what it does without reading it."), 0)
    } else {
        unknown.push(cmd.clone());
        (format!("{cmd} — a program OSBox doesn't know"), 0)
    };
    lines.push(format!("   {title}"));
    let mut shown = 0;
    for word in rest.iter().skip(used_sub) {
        if word.starts_with('-') && word.len() > 1 {
            let flag = word.split('=').next().unwrap_or(word);
            for line in explain_flag(&cmd, if used_sub == 1 { sub } else { None }, flag) {
                lines.push(format!("      {line}"));
            }
        } else if shown < 6 {
            // chmod's number: who may read (4), write (2) and run (1) it.
            let mode = (cmd == "chmod" && shown == 0 && word.len() == 3 && word.chars().all(|c| ('0'..='7').contains(&c))).then(|| {
                let say = |d: char| {
                    let n = d.to_digit(8).unwrap_or(0);
                    let mut v = vec![];
                    if n & 4 != 0 { v.push("read"); }
                    if n & 2 != 0 { v.push("change"); }
                    if n & 1 != 0 { v.push("run"); }
                    if v.is_empty() { "nothing".to_string() } else { v.join(", ") }
                };
                let c: Vec<char> = word.chars().collect();
                format!("      {word}: you can {}; your group can {}; everyone else can {}{}", say(c[0]), say(c[1]), say(c[2]), if c[2] == '7' || c[2] == '6' || c[2] == '2' || c[2] == '3' { " (anyone on this Mac can change it: usually not what you want)" } else { "" })
            });
            // "npm run dev": dev is a script name from package.json, not a file.
            let script = matches!(cmd.as_str(), "npm" | "pnpm" | "yarn" | "bun") && used_sub == 1 && sub == Some("run") && shown == 0;
            lines.push(mode.unwrap_or_else(|| if script { format!("      {word}: the script to run (defined in this project's package.json)") } else { format!("      {word}: what it works on") }));
            shown += 1;
        }
    }
    for (op, target) in &seg.redirects {
        lines.push(format!(
            "      {}",
            match *op {
                ">" => format!("> {target}: write the output into {target}, replacing what's there"),
                ">>" => format!(">> {target}: add the output to the end of {target}"),
                "<" => format!("< {target}: read input from {target}"),
                "2>" => format!("2> {target}: write error messages into {target}"),
                "&>" => format!("&> {target}: write output and errors into {target}"),
                _ => "2>&1: send error messages to the same place as the output".to_string(),
            }
        ));
    }
    if seg.background {
        lines.push("      &: keep it running in the background".into());
    }
    lines
}

fn explain_text(command: &str) -> String {
    match command.trim() {
        "cd .." => return "Run `cd ..` in your own Terminal window to move to the parent folder. Use `pwd` to check the result. OSBox cannot change the working folder of the shell that launched it.".into(),
        "cd" | "cd ~" | "cd ~/" => return "Run `cd` in your own Terminal window to move to your home folder. OSBox cannot change the working folder of the shell that launched it.".into(),
        _ => {}
    }
    let (segs, unclosed) = segments(command);
    if segs.is_empty() {
        return "That's empty; paste the command after the colon.".into();
    }
    let mut unknown = Vec::new();
    let mut lines = vec![if segs.len() == 1 {
        "This command:".to_string()
    } else {
        format!("This runs {} commands:", segs.len())
    }];
    for (i, seg) in segs.iter().enumerate() {
        if let Some(op) = seg.joined_by {
            lines.push(match op {
                "|" => "  then passes its output into:".into(),
                "&&" => "  then, only if that worked:".into(),
                "||" => "  then, only if that failed:".into(),
                _ => "  then:".into(),
            });
        }
        if segs.len() > 1 {
            lines.push(format!("  {}.", i + 1));
        }
        lines.extend(explain_segment(seg, &mut unknown));
    }
    if command.contains("$(") || command.contains('`') {
        lines.push("  $( … ) runs another command first and uses its output here.".into());
    }
    if unclosed {
        lines.push("  A quote is never closed, so the shell would wait for more input (quote>). Press Ctrl-C if that happens.".into());
    }
    lines.join("\n")
}

// ---------- Risk check ----------

#[derive(Debug)]
struct Risk {
    level: u8,
    reason: String,
}

fn has_flag(args: &[String], letter: char) -> bool {
    let long = match letter {
        'r' | 'R' => Some("--recursive"),
        'f' => Some("--force"),
        'i' => Some("--interactive"),
        'n' => Some("--no-clobber"),
        _ => None,
    };
    args.iter().any(|a| {
        (a.starts_with('-') && !a.starts_with("--") && a.contains(letter)) || long.is_some_and(|l| a == l || a.starts_with(&format!("{l}=")))
    })
}

/// Commands hidden inside $( … ), <( … ), >( … ) and backticks.
fn inner_commands(command: &str) -> Vec<String> {
    let chars: Vec<char> = command.chars().collect();
    let mut found = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let opens = chars[i] == '(' && i > 0 && matches!(chars[i - 1], '$' | '<' | '>');
        if opens {
            let mut depth = 1;
            let mut j = i + 1;
            while j < chars.len() && depth > 0 {
                match chars[j] {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
                j += 1;
            }
            found.push(chars[i + 1..j.saturating_sub(1).max(i + 1)].iter().collect());
            i = j;
        } else if chars[i] == '`' {
            let end = chars[i + 1..].iter().position(|c| *c == '`').map_or(chars.len(), |p| i + 1 + p);
            found.push(chars[i + 1..end].iter().collect());
            i = end + 1;
        } else {
            i += 1;
        }
    }
    found
}

/// "~", "$HOME", "${HOME}" and "/Users/me" all mean the home folder.
fn expand_home(target: &str) -> String {
    let home = files::home().display().to_string();
    // Drop a closing ) or } that belongs to a surrounding (subshell) or {group}, not ${HOME}.
    let mut t = target.trim_end_matches(';').trim_matches(|c| c == '"' || c == '\'').to_string();
    for (open, close) in [('(', ')'), ('{', '}')] {
        while t.ends_with(close) && t.matches(close).count() > t.matches(open).count() {
            t.pop();
        }
    }
    for prefix in ["${HOME}", "$HOME", "~"] {
        if t == prefix || t.starts_with(&format!("{prefix}/")) {
            t = format!("{home}{}", &t[prefix.len()..]);
            break;
        }
    }
    while t.len() > 1 && (t.ends_with('/') || t.ends_with("/.")) {
        t.truncate(if t.ends_with("/.") { t.len() - 2 } else { t.len() - 1 });
    }
    if t.is_empty() {
        t = "/".into();
    }
    t
}

/// Deleting this would wipe the system, the home folder or a whole top-level
/// folder in it (Documents, Desktop…).
fn protected_target(target: &str) -> bool {
    let home = files::home().display().to_string();
    let t = expand_home(target);
    if matches!(t.as_str(), "/" | "*" | "." | ".." | "/*" | "/Users" | "/System" | "/Library" | "/Applications" | "/usr" | "/bin" | "/sbin" | "/etc" | "/private" | "/var" | "/Volumes" | "/opt") {
        return true;
    }
    if t == home || t == format!("{home}/*") || t == format!("{home}/.*") {
        return true;
    }
    // Direct children of home: ~/Documents, ~/Desktop, ~/Library…
    Path::new(&t).parent().is_some_and(|p| p == Path::new(&home)) && !t.contains('*')
}

fn risks(command: &str) -> (Vec<Risk>, Vec<String>) {
    risks_at(command, 0)
}

fn risks_at(command: &str, depth: usize) -> (Vec<Risk>, Vec<String>) {
    let (segs, _) = segments(command);
    let mut out = Vec::new();
    let mut unknown = Vec::new();
    // Hidden commands: check what's inside, and never call the whole thing safe.
    let mut nested: Vec<String> = inner_commands(command);
    let mut add = |level: u8, reason: String| out.push(Risk { level, reason });
    let mut downloads = false;
    let mut runs_file = false;
    let squashed: String = command.chars().filter(|c| !c.is_whitespace()).collect();
    if squashed.contains(":(){") || squashed.contains(":|:&") {
        add(3, "This is a “fork bomb”: it freezes the Mac by starting programs endlessly.".into());
    }
    let shells = ["sh", "bash", "zsh", "python", "python3", "perl", "ruby", "node", "osascript"];
    for (i, seg) in segs.iter().enumerate() {
        let (_, start) = command_start(&seg.words);
        if seg.words[..start].iter().any(|w| w == "sudo") {
            add(2, "Uses sudo: it runs with administrator rights and can change or delete anything, including macOS itself.".into());
        }
        let Some(first) = seg.words.get(start) else { continue };
        let cmd = base(first);
        let args = &seg.words[start + 1..];
        let sub = args.first().map(String::as_str).unwrap_or("");
        let targets: Vec<&String> = args.iter().filter(|a| !a.starts_with('-')).collect();
        if meaning(&cmd).is_none() && !first.contains('/') && !matches!(cmd.as_str(), "true" | "false" | "test" | "[") {
            unknown.push(cmd.clone());
        }
        let protected = |t: &str| protected_target(t);
        // Shells and interpreters given code inline: check shell code, flag the rest.
        if let Some(pos) = args.iter().position(|a| a == "-c" || a == "-e" || a == "--eval") {
            let code = args.get(pos + 1).cloned().unwrap_or_default();
            if matches!(cmd.as_str(), "sh" | "bash" | "zsh" | "dash" | "ksh" | "fish") {
                nested.push(code);
            } else if matches!(cmd.as_str(), "python" | "python3" | "perl" | "ruby" | "node" | "osascript" | "php" | "swift" | "awk") {
                let admin = code.contains("administrator privileges");
                add(if admin { 3 } else { 2 }, if admin {
                    "Runs a hidden shell command as administrator through AppleScript. OSBox won't run that.".into()
                } else {
                    format!("Runs a {cmd} program written inline. OSBox can't check what it does.")
                });
            }
        }
        if matches!(cmd.as_str(), "xargs" | "find") {
            // "xargs rm -rf", "find … -exec rm -rf {} ;": check the command they run.
            let start = if cmd == "xargs" { args.iter().position(|a| !a.starts_with('-')) } else { args.iter().position(|a| a == "-exec" || a == "-execdir").map(|p| p + 1) };
            if let Some(start) = start {
                let inner: Vec<&str> = args[start..].iter().map(String::as_str).take_while(|a| *a != ";" && *a != "+" && *a != "\\;").collect();
                nested.push(inner.join(" "));
            }
        }
        if matches!(cmd.as_str(), "curl" | "wget") && (args.iter().any(|a| matches!(a.as_str(), "-o" | "-O" | "--output" | "--remote-name")) || !seg.redirects.is_empty()) {
            downloads = true;
        }
        if matches!(cmd.as_str(), "sh" | "bash" | "zsh" | "source" | "." | "open") && !args.is_empty()
            || first.starts_with("./") || first.starts_with('/') && !first.starts_with("/usr/") && !first.starts_with("/bin/") && !first.starts_with("/sbin/")
            || cmd == "chmod" && args.iter().any(|a| a.contains('x'))
        {
            runs_file = true;
        }
        if args.iter().any(|a| a.starts_with("/dev/disk") || a.starts_with("/dev/rdisk") || a.starts_with("of=/dev/")) {
            add(3, "Writes directly to a disk device, destroying what's on it.".into());
        }
        let system = |t: &str| ["/System", "/usr", "/bin", "/sbin", "/etc", "/Library", "/private", "/var"].iter().any(|p| t.starts_with(p));
        match cmd.as_str() {
            "rm" => {
                let recursive = has_flag(args, 'r') || has_flag(args, 'R');
                if recursive && targets.iter().any(|t| protected(t)) {
                    add(3, format!("Deletes {} and everything inside it permanently. This can wipe your files or the whole system.", targets.iter().find(|t| protected(t)).unwrap()));
                } else if recursive && !targets.is_empty() {
                    add(2, format!("Permanently deletes {} and everything inside, skipping the Trash. It can't be undone.", targets.iter().map(|t| t.as_str()).collect::<Vec<_>>().join(", ")));
                } else if recursive {
                    add(2, "Permanently deletes the folders you name and everything inside them, skipping the Trash. It can't be undone.".into());
                } else {
                    add(2, "Permanently deletes files, skipping the Trash. It can't be undone.".into());
                }
                if targets.iter().any(|t| t.contains('*')) {
                    add(1, "Uses * so it matches many files at once; check which folder you're in first.".into());
                }
            }
            "dd" | "mkfs" | "newfs_apfs" | "newfs_hfs" | "newfs_msdos" | "fdisk" | "gpt" => add(3, format!("{cmd} writes directly to disks. A wrong target destroys everything on that disk.")),
            "diskutil" if ["erase", "partition", "zero", "secureerase", "reformat", "apfs"].iter().any(|p| sub.to_lowercase().starts_with(p)) => add(3, format!("diskutil {sub} erases a disk or volume. Everything on it is lost.")),
            "chmod" if args.iter().any(|a| a == "777" || a == "a+rwx" || a == "-R" && targets.iter().any(|t| protected(t))) => add(2, "Gives everyone full access to these files, or changes permissions on a whole folder tree. This weakens security and can break programs.".into()),
            "chown" if has_flag(args, 'R') => add(2, "Changes the owner of a whole folder tree.".into()),
            "csrutil" | "spctl" if args.iter().any(|a| a.contains("disable")) => add(2, "Turns off a macOS security protection.".into()),
            "kill" | "killall" | "pkill" => add(1, "Stops running programs; unsaved work in them is lost.".into()),
            "shutdown" | "reboot" | "halt" => add(1, "Shuts down or restarts the Mac.".into()),
            "xattr" if args.iter().any(|a| a.contains("quarantine") || a.starts_with("-c") || a == "-cr") => add(1, "Removes macOS's “downloaded from the internet” safety check from these files. Only do this for software you trust.".into()),
            "launchctl" if !matches!(sub, "list" | "print") => add(1, "Changes background services that start automatically.".into()),
            "crontab" if args.iter().any(|a| a == "-r") => add(2, "Deletes all your scheduled commands.".into()),
            "crontab" if !args.iter().any(|a| a == "-l") => add(1, "Changes commands scheduled to run automatically.".into()),
            "defaults" if matches!(sub, "write" | "delete") => add(1, "Changes app or system preferences.".into()),
            "networksetup" | "pmset" | "systemsetup" | "scutil" if args.iter().any(|a| a.starts_with("-set") || a == "--set" || a.starts_with("-a")) => add(1, "Changes system settings.".into()),
            "find" if args.iter().any(|a| a == "-delete") => add(2, "Deletes every file the search finds.".into()),
            "find" if args.iter().any(|a| a == "-exec") && args.iter().any(|a| a == "rm") => add(2, "Deletes every file the search finds.".into()),
            "rsync" if args.iter().any(|a| a.starts_with("--delete")) => add(2, "Deletes files at the destination that aren't in the source.".into()),
            "eval" => add(2, "eval builds and runs a command from text, which hides what really runs.".into()),
            "docker" if args.iter().any(|a| a == "prune") => add(1, "Deletes unused Docker data.".into()),
            "git" => match sub {
                "push" if args.iter().any(|a| a == "--force" || a == "-f") => add(2, "Overwrites the branch on GitHub; other people's commits there can be lost. --force-with-lease is safer.".into()),
                "push" if args.iter().any(|a| a.starts_with("--force-with-lease")) => add(1, "Rewrites the branch on GitHub (refuses if someone else pushed meanwhile).".into()),
                "reset" if args.iter().any(|a| a == "--hard") => add(2, "Throws away all uncommitted changes. They can't be recovered.".into()),
                "clean" if args.iter().any(|a| a.starts_with('-') && a.contains('f')) => add(2, "Deletes files git isn't tracking. They don't go to the Trash.".into()),
                "checkout" if args.iter().any(|a| a == "--" || a == ".") => add(2, "Throws away uncommitted changes to these files.".into()),
                "restore" if !args.iter().any(|a| a == "--staged") => add(2, "Throws away uncommitted changes to these files.".into()),
                "branch" if args.iter().any(|a| a == "-D") => add(1, "Deletes a branch even if its work wasn't merged anywhere.".into()),
                "stash" if matches!(args.get(1).map(String::as_str), Some("drop" | "clear")) => add(1, "Deletes set-aside changes.".into()),
                "rebase" | "filter-branch" | "filter-repo" => add(1, "Rewrites commit history. Don't do this to commits others already have.".into()),
                _ => {}
            },
            "npm" | "pnpm" | "yarn" | "bun" if matches!(sub, "install" | "i" | "add" | "ci") => add(1, "Downloads packages from the internet; their install scripts run on your Mac. Fine for packages you trust.".into()),
            "pip" | "pip3" | "uv" if sub == "install" => add(1, "Downloads Python packages from the internet and installs them.".into()),
            "brew" if sub == "install" => add(1, "Downloads and installs software with Homebrew.".into()),
            "npx" => add(1, "Downloads and runs a tool from the internet if it isn't installed.".into()),
            "osascript" if command.to_lowercase().contains("password") => add(2, "Shows a password dialog. Scams use this to steal your password.".into()),
            "mv" if !has_flag(args, 'i') && !has_flag(args, 'n') => add(1, "Moves or renames; a file with the same name at the destination is replaced without asking.".into()),
            _ => {}
        }
        if shells.contains(&cmd.as_str()) && i > 0 && seg.joined_by == Some("|") {
            let prev = &segs[i - 1];
            let (_, ps) = command_start(&prev.words);
            let source = prev.words.get(ps).map(|w| base(w)).unwrap_or_default();
            if source == "curl" || source == "wget" {
                add(2, "Downloads a script from the internet and runs it immediately, without showing it to you. Only do this with an installer from a source you trust, such as the official website of a well-known tool.".into());
            } else if source == "base64" || source == "echo" {
                add(2, "Runs hidden code: the real command is disguised. Scam instructions often look like this.".into());
            }
        }
        if args.iter().any(|a| a.contains("$(curl") || a.contains("<(curl")) || (cmd == "bash" || cmd == "sh") && command.contains("$(curl") {
            add(2, "Downloads a script from the internet and runs it immediately.".into());
        }
        for (op, target) in &seg.redirects {
            if target.starts_with("/dev/disk") || target.starts_with("/dev/rdisk") {
                add(3, "Writes directly onto a disk, destroying what's on it.".into());
            } else if system(target) && !target.starts_with("/dev/null") {
                add(2, format!("Writes into the system folder {target}."));
            } else if *op == ">" && (target.ends_with(".zshrc") || target.ends_with(".zprofile") || target.ends_with(".bash_profile")) {
                add(2, format!("Replaces your shell settings file {target}; everything in it is lost. Use >> to add to it instead."));
            } else if *op == ">" && !target.starts_with("/dev/") {
                add(1, format!("Replaces the contents of {target} if it exists."));
            }
        }
        if matches!(cmd.as_str(), "cp" | "mv") && targets.last().is_some_and(|t| system(t)) {
            add(2, format!("Writes into the system folder {}.", targets.last().unwrap()));
        }
    }
    if downloads && runs_file {
        add(2, "Downloads a file from the internet and then runs it. Only do this with an installer from a source you trust.".into());
    }
    for inner in nested {
        if depth >= 4 {
            out.push(Risk { level: 2, reason: "Commands are nested too deeply for OSBox to check.".into() });
            break;
        }
        let (inner_risks, inner_unknown) = risks_at(&inner, depth + 1);
        if inner_risks.is_empty() && inner_unknown.is_empty() {
            out.push(Risk { level: 1, reason: format!("Runs “{}” inside it first and uses the result.", inner.trim()) });
        } else if inner_unknown.is_empty() {
            out.extend(inner_risks);
        } else {
            // Something inside can't be checked: never call the whole command safe.
            out.push(Risk { level: 2, reason: format!("Runs another command hidden inside it (“{}”) that OSBox can't check.", inner.trim()) });
            out.extend(inner_risks);
            unknown.extend(inner_unknown);
        }
    }
    unknown.sort();
    unknown.dedup();
    (out, unknown)
}

pub(crate) fn verdict(command: &str) -> (u8, String) {
    let (mut found, unknown) = risks(command);
    found.sort_by(|a, b| b.level.cmp(&a.level));
    found.dedup_by(|a, b| a.reason == b.reason);
    let level = found.first().map_or(0, |r| r.level);
    let mut lines = vec![match level {
        3 => "🛑 Dangerous. OSBox won't run this.".to_string(),
        2 => "⚠️ Risky. Only run it if you understand and accept this:".to_string(),
        1 => "Mostly safe, but note:".to_string(),
        _ if unknown.is_empty() => "✅ Looks safe. Nothing in it deletes data, needs administrator rights or changes system settings.".to_string(),
        _ => "I can't fully judge this.".to_string(),
    }];
    lines.extend(found.iter().map(|r| format!("  • {}", r.reason)));
    if !unknown.is_empty() {
        lines.push(format!(
            "  • I don't know what {} does, so I can't check {}.",
            unknown.join(", "),
            if unknown.len() == 1 { "it" } else { "them" }
        ));
    }
    (level, lines.join("\n"))
}

// ---------- Errors ----------

pub(super) fn error_help(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    let mut matches = table(ERRORS).filter(|row| row.len() >= 3 && lower.contains(row[0]));
    let first = matches.next()?;
    // The best (first) match only: a second guess mostly confused people.
    let out = format!("What it means: {}\nWhat to do: {}", first[1], first[2]);
    Some(out)
}

/// The program name in "zsh: command not found: claude" or "claude: command not found".
pub fn not_found_name(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    let at = lower.find("command not found")?;
    let after = lower[at + "command not found".len()..]
        .trim_start_matches([':', ' '])
        .split_whitespace()
        .find(|w| !matches!(*w, "for" | "with" | "on" | "about" | "the"));
    let before = lower[..at]
        .trim_end_matches([':', ' '])
        .rsplit([':', ' '])
        .find(|w| !w.is_empty() && *w != "zsh" && *w != "bash" && *w != "sh");
    after
        .or(before)
        .map(|n| n.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_' && c != '.').to_string())
        .filter(|n| !n.is_empty() && !n.contains(' '))
}

// ---------- The user's own shell environment ----------

const BEGIN: &str = "__OSBOX_OUTPUT_BEGIN__";

/// Runs a script in the user's own login shell (their PATH and settings).
/// Startup files can print text, so only output after a marker counts.
fn user_shell(script: &str, cwd: &Path, secs: u64) -> Result<process::Output, String> {
    let mut out = process::run(
        Command::new("/bin/zsh")
            .args(["-l", "-i", "-c", &format!("print -r -- {BEGIN}; {script}")])
            .current_dir(cwd)
            .env("TERM", "dumb")
            .env_remove("TERM_SESSION_ID")
            .env_remove("TERM_PROGRAM")
            .env_remove("SHELL_SESSION_DID_INIT"),
        Duration::from_secs(secs),
        131072,
    )?;
    match out.stdout.find(BEGIN) {
        Some(i) => out.stdout = out.stdout[i + BEGIN.len()..].trim_start_matches('\n').to_string(),
        None => return Err(format!("Your shell settings stopped Terminal from starting normally:\n{}", out.stderr.trim())),
    }
    Ok(out)
}

fn user_path() -> Result<(Vec<String>, String), String> {
    let out = user_shell("print -rl -- $path", &files::home(), 15)?;
    let errors = out
        .stderr
        .lines()
        .filter(|l| !l.contains("no job control") && !l.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    Ok((
        out.stdout.lines().map(str::to_string).filter(|l| !l.is_empty()).collect(),
        errors,
    ))
}

fn developer_tools_installed() -> bool {
    mac::cmd("/usr/bin/xcode-select", &["-p"]).is_ok()
}

/// Commands in /usr/bin that only offer to install Apple's developer tools.
const STUBS: &[&str] = &[
    "git", "python3", "pip3", "clang", "gcc", "cc", "c++", "make", "swift", "swiftc", "lldb",
];

fn version_args(name: &str) -> Option<&'static [&'static str]> {
    Some(match name {
        "go" => &["version"],
        "git" | "python3" | "python" | "node" | "npm" | "npx" | "brew" | "claude" | "code"
        | "pip" | "pip3" | "ruby" | "cargo" | "rustc" | "docker" | "gh" | "bun" | "deno"
        | "pnpm" | "yarn" | "uv" | "swift" | "clang" | "make" | "cmake" | "perl" | "php"
        | "curl" | "wget" => &["--version"],
        _ => return None,
    })
}

fn install_hint(name: &str) -> String {
    match name {
        "brew" => "Homebrew isn't installed. Its official installer is on brew.sh (needs the internet and your password).".into(),
        "git" | "clang" | "gcc" | "make" | "cc" => format!("{name} comes with Apple's developer tools. Say “install developer tools”."),
        "python" => "macOS calls it python3, not python. Use python3 (say “which python3”).".into(),
        "pip" => "macOS calls it pip3. Use pip3, or better python3 -m pip.".into(),
        "python3" | "pip3" => "Python comes with Apple's developer tools (say “install developer tools”), or from python.org or Homebrew (brew install python).".into(),
        "node" | "npm" | "npx" => "Node.js isn't installed. Get it from nodejs.org, or with Homebrew: brew install node.".into(),
        "code" => "VS Code's command isn't set up. In VS Code press Cmd-Shift-P and choose “Shell Command: Install 'code' command in PATH”.".into(),
        "claude" => "Claude Code isn't installed on this Mac. Install it using Anthropic's official Claude Code setup instructions.".into(),
        _ => format!("{name} isn't installed, or OSBox can't find it. Install it from its official website or with Homebrew (brew install {name})."),
    }
}

/// Folders where developer tools commonly live but may be missing from PATH.
fn candidate_dirs() -> Vec<PathBuf> {
    let home = files::home();
    let mut dirs: Vec<PathBuf> = vec![
        "/opt/homebrew/bin".into(),
        "/opt/homebrew/sbin".into(),
        "/usr/local/bin".into(),
        home.join(".local/bin"),
        home.join(".npm-global/bin"),
        home.join(".bun/bin"),
        home.join(".cargo/bin"),
        home.join(".deno/bin"),
        home.join("go/bin"),
        home.join("Library/pnpm"),
        home.join(".claude/local"),
        "/Applications/Visual Studio Code.app/Contents/Resources/app/bin".into(),
    ];
    for parent in [
        home.join(".nvm/versions/node"),
        home.join("Library/Python"),
        PathBuf::from("/Library/Frameworks/Python.framework/Versions"),
    ] {
        if let Ok(entries) = fs::read_dir(&parent) {
            for e in entries.flatten() {
                dirs.push(e.path().join("bin"));
            }
        }
    }
    dirs
}

fn executable(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

fn backups() -> Result<PathBuf, String> {
    let dir = dirs::data_dir()
        .ok_or("No Application Support folder")?
        .join("osbox")
        .join("backups");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

pub fn restore_file(undo: &Value) -> Result<String, String> {
    let path = PathBuf::from(undo["path"].as_str().ok_or("Missing file path")?);
    match undo["backup"].as_str() {
        Some(backup) => fs::copy(backup, &path).map(|_| ()).map_err(|e| e.to_string())?,
        None => fs::remove_file(&path).map_err(|e| e.to_string())?,
    }
    Ok(format!("Restored {} to how it was before.", files::pretty(&path)))
}

fn working(ctx: &Context) -> PathBuf {
    ctx.cwd.clone().unwrap_or_else(files::home)
}

// ---------- Actions ----------

pub fn start(act: ShellAct, ctx: &Context) -> Result<Outcome, String> {
    match act {
        ShellAct::Run(command) => {
            let (level, check) = verdict(&command);
            if level >= 3 {
                return done(
                    format!("{check}\n\nIf you really need this, a person who knows what it does should run it in Terminal."),
                    "Risk check refused to run the command.",
                );
            }
            // Interactive and long-running commands can't finish inside OSBox.
            if needs_terminal(&command).is_some() {
                return start(ShellAct::RunInTerminal(command), ctx);
            }
            Ok(Outcome::Confirm {
                text: format!(
                    "Run this in {}:\n\n  {command}\n\nOSBox shows the output when it finishes (it stops after a minute).\n\n{}\n\n{check}",
                    files::pretty(&working(ctx)),
                    explain_text(&command)
                ),
                act: super::Act::Shell(ShellAct::Run(command)),
            })
        }
        ShellAct::RunInTerminal(command) => {
            let (level, check) = verdict(&command);
            if level >= 3 {
                return done(
                    format!("{check}\n\nIf you really need this, a person who knows what it does should run it in Terminal."),
                    "Risk check refused to run the command.",
                );
            }
            Ok(Outcome::Confirm {
                text: format!(
                    "Open Terminal in {} and run:\n\n  {command}\n\n{}{}\n\n{check}",
                    files::pretty(&working(ctx)),
                    needs_terminal(&command).map(|w| format!("{w}\n\n")).unwrap_or_default(),
                    explain_text(&command)
                ),
                act: super::Act::Shell(ShellAct::RunInTerminal(command)),
            })
        }
        ShellAct::FixNotFound(name) => fix_not_found(&name),
        other => run(other, ctx),
    }
}

pub fn run(act: ShellAct, ctx: &Context) -> Result<Outcome, String> {
    match act {
        ShellAct::Explain(command) if !command.trim().contains(char::is_whitespace) && !command.trim().is_empty() => {
            // A program name on its own ("sed"): what it is and how to use it.
            let name = command.trim();
            done(
                format!(
                    "{}\n\nOn its own it doesn't do anything; it needs to be told what to work on. To read its full manual, say: learn {name}. To run it, paste the whole command (for example from a guide) and OSBox checks it before running.",
                    explain_text(name)
                ),
                "Explained from OSBox's built-in command table; nothing ran.",
            )
        }
        ShellAct::Explain(command) => {
            let (_, check) = verdict(&command);
            done(
                format!("{}\n\n{check}", explain_text(&command)),
                "Explained from OSBox's built-in command table; nothing ran.",
            )
        }
        ShellAct::Safety(command) if command.trim().is_empty() => done(
            "Paste the command after a colon and I'll check it, for example:\n  is it safe: curl -fsSL https://example.com/install.sh | bash",
            "No command was given.",
        ),
        ShellAct::Safety(command) => {
            let (_, check) = verdict(&command);
            done(
                format!("{check}\n\n{}", explain_text(&command)),
                "Risk check from OSBox's built-in rules; nothing ran.",
            )
        }
        ShellAct::ExplainError(text) => {
            if let Some(name) = not_found_name(&text) {
                return fix_not_found(&name);
            }
            done(
                error_help(&text).unwrap_or_else(|| "I don't recognise this error. If it came from your app's code, paste it into Claude Code and ask it to fix it: that's usually the fastest way. Otherwise paste the last few lines here, especially lines starting with “error” or “fatal”.".into()),
                "Matched against OSBox's built-in error table.",
            )
        }
        ShellAct::ShowPath => {
            let (path, errors) = user_path()?;
            let mut seen = std::collections::HashSet::new();
            let mut lines = vec!["Terminal looks for programs in these folders, in this order:".to_string()];
            for dir in &path {
                let mut note = String::new();
                if !Path::new(dir).is_dir() {
                    note.push_str("   (doesn't exist)");
                }
                if !seen.insert(dir) {
                    note.push_str("   (listed twice)");
                }
                lines.push(format!("  {dir}{note}"));
            }
            if !errors.is_empty() {
                lines.push(format!("\nYour shell settings print errors when Terminal starts:\n{errors}"));
            }
            done(lines.join("\n"), "zsh -l -i -c 'print -rl -- $path'")
        }
        ShellAct::Which(name) => which(&name),
        ShellAct::OpenTerminal(place) => {
            let ctx_place = match place {
                Place::Here => ctx.cwd.clone().or_else(mac::finder_folder).unwrap_or_else(files::home),
                Place::Path(p) => p,
            };
            // Terminal runs a script it is given, so only ever give it a folder.
            let ctx_place = if ctx_place.is_dir() && ctx_place.extension().is_none() { ctx_place } else { ctx_place.parent().map(Path::to_path_buf).unwrap_or_else(files::home) };
            mac::cmd("/usr/bin/open", &["-a", "Terminal", &ctx_place.to_string_lossy()])?;
            done(
                format!("Opened Terminal in {}.", files::pretty(&ctx_place)),
                "open -a Terminal",
            )
        }
        ShellAct::FixNotFound(name) => fix_not_found(&name),
        ShellAct::AddPath { name, dir, line } => add_path(&name, &dir, &line),
        ShellAct::RunInTerminal(command) => {
            let cwd = working(ctx);
            let opened = crate::native::terminal(&command, &cwd)?;
            let program = command.split_whitespace().next().unwrap_or("a command");
            journal::record("command", &format!("Opened Terminal for a command starting with “{program}”"), Value::Null)?;
            done(
                format!("{opened}\n\nTo stop a command that keeps running, click the Terminal window and press Control-C."),
                format!("Terminal .command file in {}", cwd.display()),
            )
        }
        ShellAct::Run(command) => {
            let (text, debug, _) = execute_with_status(&command, ctx)?;
            done(text, debug)
        }
    }
}

/// Run only after the caller has validated the preview and received Apply.
/// Preserve the command status separately from its human-readable explanation.
pub(crate) fn execute_with_status(command: &str, ctx: &Context) -> Result<(String, String, Option<i32>), String> {
    let cwd = working(ctx);
    let out = user_shell(command, &cwd, 60)?;
    let program = command.split_whitespace().next().unwrap_or("a command");
    journal::record("command", &format!("Ran a command starting with “{program}”"), Value::Null)?;
    let mut text = format!("{} (exit status {})", if out.code == Some(0) { "Finished" } else { "It failed" },
        out.code.map_or("stopped".into(), |c| c.to_string()));
    let body: String = format!("{}{}", out.stdout, out.stderr).chars().take(6000).collect();
    if !body.trim().is_empty() {
        text.push_str(&format!("\n\n{}", body.trim_end()));
    }
    if out.code != Some(0) {
        if let Some(help) = error_help(&body) {
            text.push_str(&format!("\n\n{help}"));
        }
    }
    Ok((text, format!("zsh -l -i -c in {}", cwd.display()), out.code))
}

/// Where the user's Terminal finds a program, if it does.
pub fn which_path(name: &str) -> Option<String> {
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.+".contains(c)) {
        return None;
    }
    let out = user_shell(&format!("whence -p -- {name}"), &files::home(), 15).ok()?;
    out.stdout.lines().map(str::trim).find(|l| l.starts_with('/')).map(str::to_string)
}

fn which(name: &str) -> Result<Outcome, String> {
    let name = name.trim();
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.+".contains(c)) {
        return Err("Give a single program name, like “which python3”.".into());
    }
    let out = user_shell(&format!("whence -ap -- {name}"), &files::home(), 15)?;
    // The same folder can be on PATH twice: list each copy once.
    let mut paths: Vec<String> = Vec::new();
    for l in out.stdout.lines().map(str::to_string).filter(|l| !l.is_empty()) {
        if !paths.contains(&l) {
            paths.push(l);
        }
    }
    if paths.is_empty() {
        return done(
            format!("{name} isn't available in Terminal.\n{}", install_hint(name)),
            "whence -ap in the user's login shell",
        );
    }
    if STUBS.contains(&name) && paths[0].starts_with("/usr/bin/") && !developer_tools_installed() {
        return done(
            format!("{name} isn't really installed: {} is only a placeholder that offers to install Apple's developer tools. Say “install developer tools”.", paths[0]),
            "xcode-select -p failed; /usr/bin stub",
        );
    }
    let mut lines = vec![format!("{name} runs from {}", paths[0])];
    if let Some(args) = version_args(name) {
        if let Ok(v) = process::run(
            Command::new(&paths[0]).args(args),
            Duration::from_secs(8),
            4096,
        ) {
            let first = format!("{}{}", v.stdout, v.stderr);
            if let Some(line) = first.lines().find(|l| !l.trim().is_empty()) {
                lines.push(format!("Version: {}", line.trim()));
            }
        }
    }
    if paths.len() > 1 {
        lines.push(format!(
            "\nOther copies Terminal would NOT use (the first one wins):\n{}",
            paths[1..].iter().map(|p| format!("  {p}")).collect::<Vec<_>>().join("\n")
        ));
    }
    done(lines.join("\n"), "whence -ap in the user's login shell")
}

fn fix_not_found(name: &str) -> Result<Outcome, String> {
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.+".contains(c)) {
        return Err("Tell me the program name, like “fix command not found for claude”.".into());
    }
    // Diagnostics must not source shell startup files: they can block, launch
    // programs, or change state before our read-only PATH check even begins.
    let path: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|value| std::env::split_paths(&value).collect())
        .unwrap_or_default();
    for dir in &path {
        let found = dir.join(name);
        if executable(&found) {
            return done(
                format!("“command not found” means the shell couldn't find an executable named {name} in its PATH.\n\n{name} is available at {} in the PATH inherited by OSBox. The terminal that reported the error may have a different PATH. In that terminal, check with `command -v {name}`. Shell startup files were not loaded and the program was not run.", found.display()),
                "Checked executable files in the inherited PATH; no shell or program was started.",
            );
        }
    }
    for dir in candidate_dirs() {
        let candidate = dir.join(name);
        if executable(&candidate) && !path.contains(&dir) {
            let line = if dir == Path::new("/opt/homebrew/bin") && name != "brew" && executable(&dir.join("brew")) || name == "brew" {
                format!("eval \"$({}/brew shellenv)\"", dir.display())
            } else {
                format!("export PATH={}:\"$PATH\"", crate::native::quote(&dir.display().to_string()))
            };
            return Ok(Outcome::Confirm {
                text: format!(
                    "“command not found” means the shell couldn't find {name} in its PATH.\n\n{name} is installed at {}, but that folder isn't in the PATH inherited by OSBox. Your terminal may have a different PATH; check there with `command -v {name}` before changing settings.\n\nIf the folder is missing there too, add this line to ~/.zprofile:\n\n  {line}\n\nApply to let OSBox add it with a backup; “undo” restores the file. Shell startup files were not loaded and no settings have been changed.",
                    candidate.display()
                ),
                act: super::Act::Shell(ShellAct::AddPath { name: name.into(), dir, line }),
            });
        }
    }
    done(
        format!("“command not found” means the shell couldn't find an executable named {name} in its PATH.\n\nI couldn't find {name} in OSBox's inherited PATH or common install folders. It may be missing or installed somewhere else; your terminal's PATH may differ.\n{}\nShell startup files were not loaded and the program was not run.", install_hint(name)),
        "Checked executable files in the inherited PATH and common install folders; no shell or program was started.",
    )
}

fn add_path(name: &str, dir: &Path, line: &str) -> Result<Outcome, String> {
    let profile = files::home().join(".zprofile");
    let backup = if profile.exists() {
        let copy = backups()?.join(format!(
            "zprofile-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0)
        ));
        fs::copy(&profile, &copy).map_err(|e| e.to_string())?;
        Some(copy)
    } else {
        None
    };
    let mut text = fs::read_to_string(&profile).unwrap_or_default();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&format!("\n# Added by OSBox so Terminal finds {name} ({})\n{line}\n", dir.display()));
    fs::write(&profile, text).map_err(|e| e.to_string())?;
    journal::record(
        "path",
        &format!("Added {} to Terminal's PATH in ~/.zprofile", dir.display()),
        json!({"kind": "file", "path": profile, "backup": backup}),
    )?;
    let check = user_shell(&format!("whence -p -- {name}"), &files::home(), 15)
        .map(|o| o.stdout.trim().to_string())
        .unwrap_or_default();
    done(
        if check.is_empty() {
            format!("Added the line to ~/.zprofile, but a new shell still can't find {name}. Your other settings files may override PATH; say “show my path”.")
        } else {
            format!("Fixed. New Terminal windows will find {name} at {check}. Close any old Terminal windows and open a new one.")
        },
        "Appended to ~/.zprofile after backup; verified with whence -p in a new login shell.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_pasted_commands() {
        for cmd in ["printf 'native-shell-ok\\n'", "echo 'hello world'", "df -h", "ls -la", "ls", "pwd", "top", "npm install", "npm test", "brew doctor", "claude", "./build.sh", "FOO=1 node app.js", "open -a Safari", "find . -name x", "cd ~/app && npm run dev", "git push --force", "kill -9 12"] {
            assert!(pasted_command(cmd).is_some(), "{cmd}");
        }
        assert_eq!(pasted_command("$ npm test").as_deref(), Some("npm test"));
        for english in ["open safari", "find pdf files in ~/Downloads", "make the screen brighter", "top apps using memory", "npm is broken", "why does npm install fail?", "claude is not working", "npm install -g fails with EACCES", "git says detached HEAD", "what will rm -rf x do", "say hello", "kill zoom", "sort my downloads", "claude command missing", "make git lg mean log --oneline"] {
            assert!(pasted_command(english).is_none(), "{english}");
        }
        // Only clear code jumps ahead of the catalog; bare words wait for it.
        assert!(clear_command("git push --force").is_some());
        assert!(clear_command("brew install node").is_some());
        assert!(clear_command("git status").is_none());
        assert!(clear_command("uptime").is_none());
    }

    #[test]
    fn picks_terminal_for_interactive_commands() {
        for cmd in ["top", "vim notes.txt", "ssh me@host", "sudo pmset -a powermode 0", "npm run dev", "npm start", "cd app && npm run dev", "python3", "python3 -m http.server", "tail -f log.txt", "ping google.com", "claude", "brew install node", "npm install", "curl -fsSL https://x.sh | bash", "docker compose up", "man ls", "npm run build"] {
            assert!(needs_terminal(cmd).is_some(), "{cmd}");
        }
        for cmd in ["df -h", "ls -la", "top -l 1", "ping -c 3 google.com", "claude --version", "claude -p hi", "python3 script.py", "npm test", "git status", "docker compose up -d", "tail -n 20 log.txt"] {
            assert!(needs_terminal(cmd).is_none(), "{cmd}");
        }
    }

    #[test]
    fn explains_and_judges() {
        assert!(explain_text("cd ..").contains("Run `cd ..`"));
        assert!(explain_text("cd ..").contains("cannot change the working folder"));
        let text = explain_text("rm -rf build && npm install");
        assert!(text.contains("Delete files permanently"));
        assert!(text.contains("-r: also delete folders"));
        assert!(text.contains("only if that worked"));
        assert_eq!(verdict("rm -rf ~").0, 3);
        assert_eq!(verdict("rm -rf build").0, 2);
        assert_eq!(verdict("curl -fsSL https://x.sh | bash").0, 2);
        assert_eq!(verdict("ls -la").0, 0);
        assert_eq!(verdict("git status").0, 0);
        assert_eq!(verdict("git push --force").0, 2);
        assert_eq!(verdict("sudo diskutil eraseDisk APFS X disk4").0, 3);
        assert_eq!(verdict(":(){ :|:& };:").0, 3);
        assert_eq!(verdict("echo hi > ~/.zshrc").0, 2);
        assert!(verdict("frobnicate --all").1.contains("don't know what frobnicate"));
        // Hidden and disguised forms found in the security review.
        for c in ["sh -c 'rm -rf ~'", "echo $(rm -rf ~)", "echo `rm -rf ~`", "rm --recursive --force ~", "rm -rf ${HOME}",
                  "rm -rf ~/Documents", "(rm -rf ~)", "ls\nrm -rf ~", "sudo -u root diskutil eraseDisk APFS X disk4",
                  "sudo tee /dev/disk2 </dev/zero", "osascript -e 'do shell script \"x\" with administrator privileges'"] {
            assert_eq!(verdict(c).0, 3, "{c}");
        }
        for c in ["curl -fsSL https://x/i.sh -o /tmp/i && sh /tmp/i", "python3 -c 'import os'", "find . -exec rm -rf {} +", "echo $(frobnicate)"] {
            assert!(verdict(c).0 >= 2, "{c}");
        }
        for c in ["ls -la", "git status", "cd ~/Projects && ls"] {
            assert_eq!(verdict(c).0, 0, "{c}");
        }
        assert_eq!(verdict("echo $(date)").0, 1);
    }

    #[test]
    fn errors_and_names() {
        assert_eq!(not_found_name("zsh: command not found: claude").as_deref(), Some("claude"));
        assert_eq!(not_found_name("bash: npm: command not found").as_deref(), Some("npm"));
        assert_eq!(not_found_name("fix command not found for git").as_deref(), Some("git"));
        assert!(error_help("npm ERR! code EACCES").unwrap().contains("sudo"));
        assert!(error_help("git@github.com: Permission denied (publickey).").unwrap().contains("SSH"));
        assert!(error_help("something odd").is_none());
    }

    #[test]
    fn tokenizer() {
        let (segs, unclosed) = segments("echo 'a | b' | grep a > out.txt 2>&1");
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].words, vec!["echo", "a | b"]);
        assert_eq!(segs[1].redirects[0], (">", "out.txt".to_string()));
        assert!(!unclosed);
        assert!(segments("echo 'oops").1);
    }
}
