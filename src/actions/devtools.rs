//! Terminal and git (remaining) and OSBox itself: ACTIONS.md sections 28 (rows not built yet) and 29.
//! Interface used by actions/mod.rs: route → start (preview or run) → run.
//!
//! Every git change records fixed undo steps (git -C <project> …) in the journal, and
//! anything that can lose work shows a preview first. Nothing here builds a shell
//! string from user text; user values are passed as separate arguments, or quoted
//! with `crate::native::quote` when the native admin prompt needs one line.
use super::{done, files, journal, mac, router::Req, shell, Act, Context, Outcome};
use crate::process;
use serde_json::{json, Value};
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

// =====================================================================
// Actions
// =====================================================================

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum Action {
    // ---- 28.1 Commands and the shell ----
    /// Programs started from Terminal, with how to stop them.
    Stuck,
    /// End one process the user picked (by number).
    StopProgram(u32),
    RepairProfile,
    /// Internal: comment out one failing line after Apply.
    CommentOut { file: PathBuf, line: usize },
    UndoProfile,
    SetEnv { name: String, value: String, secret: bool },
    ListEnv,
    MakeRunnable(String),
    NpmFix,
    Unquarantine(String),
    Background,
    SaveScript { name: String, commands: String },
    SearchHistory { term: Option<String>, yesterday: bool },
    SwitchShell(String),
    // ---- 28.2 Developer setup ----
    DevReport,
    InstallDevTools,
    Install(String),
    SshKey,
    TestGithub,
    DevSpace,
    DevClean(Clean),
    FindProject(Option<String>),
    NewProject(String),
    // ---- 28.3 Git (rows not in git.rs) ----
    Git(G),
    // ---- 28.4 Running local apps ----
    PortWho(u16),
    PortFree(u16),
    OpenLocal(Option<u16>),
    Phone(Option<u16>),
    Reachable(Option<u16>),
    HttpTest(String),
    CertCheck(String),
    // ---- 29 OSBox itself ----
    HistoryToday,
    Repeat,
    WhyNot(String),
    RestoreSettings(String),
}

/// Developer caches and build folders that are safe to delete (they are rebuilt).
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum Clean {
    DerivedData,
    DeviceSupport,
    Simulators,
    Npm,
    Yarn,
    Pip,
    Brew,
    Gradle,
    Pods,
    /// node_modules inside the working folder, or inside the project with this name.
    NodeModules(Option<String>),
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum Bisect {
    Start(Option<String>),
    Good,
    Bad,
    Stop,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum G {
    // Setup
    DefaultBranch(String),
    Editor(String),
    Keychain,
    IgnoreJunk,
    PullMode(bool),
    LineEndings,
    Alias(String, String),
    SignCommits,
    // Starting
    Clone { url: String, shallow: bool },
    IsRepo,
    // Seeing
    ShowCommit(Option<String>),
    FileHistory(String),
    Blame { file: String, from: Option<u32>, to: Option<u32> },
    Compare { base: Option<String>, other: Option<String> },
    Fetch,
    SearchCode(String),
    WhyIgnored(String),
    OldVersion { file: String, when: String },
    Contributors,
    Describe,
    RepoSize,
    // Saving
    Stage(Vec<String>),
    Unstage(Option<String>),
    Reword(String),
    AmendAdd(Option<String>),
    Untrack(String),
    Move(String, String),
    Remove(String),
    // Undoing
    Revert(Option<String>),
    RestoreDeleted(String),
    Reflog,
    RecoverAt(String),
    Clean,
    Squash(u32, Option<String>),
    RemoveSecret(Option<String>),
    CherryPick(String),
    Bisect(Bisect),
    // Branches
    RenameBranch { from: Option<String>, to: String },
    DeleteBranch(String),
    Detached,
    CleanMerged,
    WorktreeAdd(String),
    WorktreeList,
    WorktreeRemove(String),
    // Combining
    Merge { branch: String, into: Option<String> },
    UpdateFrom(Option<String>),
    Keep { mine: bool, file: Option<String> },
    Continue,
    // Remotes
    FixRejected,
    ForcePush,
    RemoteAdd(String),
    RemoteSet(String),
    Protocol(Option<bool>),
    RemoteRemove(Option<String>),
    SyncFork(Option<String>),
    DeleteRemoteBranch(String),
    // Stash
    StashShow(u32),
    StashDrop(u32),
    // Tags
    Tag { name: String, message: Option<String> },
    Tags,
    PushTags(Option<String>),
    DeleteTag { name: String, remote: bool },
    Zip(Option<String>),
    // Advanced
    Submodules,
    Lfs(Option<String>),
    Fsck,
    Tidy,
    Purge(String),
    Hooks,
    Sparse(Vec<String>),
    SparseOff,
    MakePatch,
    ApplyPatch(String),
}

/// Help topic: (title, words that select it in "help <topic>", examples).
pub const HELP: (&str, &[&str], &str) = (
    "Coding: Terminal, git, developer setup, local apps and OSBox itself",
    &["git", "coding", "code", "developer", "dev", "terminal", "port", "ssh", "github", "project", "osbox"],
    "Terminal
  my terminal is stuck · stop program 1234 · fix my zshrc · undo what I changed in zshrc
  save my api key: OPENAI_API_KEY=sk-… · list environment variables
  make deploy.sh runnable · fix npm global permission · allow this tool: ~/Downloads/tool
  what's running from terminal · search my command history for docker · use bash as my shell
  turn this into a script: npm install && npm run dev

Developer setup
  is my mac ready for coding · install developer tools · install node · install homebrew
  set up github access · test github access · what's using space from coding
  clear npm cache · delete derived data · where is my project called shop · create a project called MyApp

Git extras
  clone https://github.com/me/app · is this folder using git · new projects should use main
  don't open vim for commit messages · stop asking for my github password · stop committing DS_Store
  show commit abc1234 · history of app.js · who wrote line 20 of app.js · compare main and my branch
  am I up to date with github · find where \"apiKey\" appears in the code · why isn't app.log showing up
  show app.js as it was last week · who works on this project · why is my repo so big
  only include these files: a.js b.js · unstage app.js · change my commit message to \"Fix login\"
  I forgot to add app.js to my commit · stop tracking .env · rename old.js to new.js in git
  revert commit abc1234 · I deleted app.js, get it back · I lost my commits · recover commit abc1234
  delete files git doesn't know about · combine my last 3 commits · I committed my api key
  cherry-pick abc1234 · when did this stop working · rename master to main · delete the old-login branch
  delete merged branches · open the login branch in a second folder · merge login into main
  bring main's changes into my branch · keep my version of app.js · I fixed the conflicts, continue
  my push was rejected · force push · link this project to https://github.com/me/app
  use ssh for github · disconnect from github · sync my fork · delete the login branch on github
  what's in the stash · delete the stash · tag this as v1.0 · show tags · upload my tags
  zip up v1.0 · download the submodules · is my repo corrupted · make git faster
  remove secrets.txt from history · git hooks · only download the docs folder · make a patch

Local apps
  what's on port 3000 · free port 3000 · open my app in the browser · test my app on my iphone
  can other devices reach port 8080 · call this api: https://… · is example.com's ssl valid

OSBox
  show what you did today · do that again · why can't you turn on filevault · put my network settings back",
);

// =====================================================================
// Small shared helpers
// =====================================================================

fn confirm(text: impl Into<String>, a: Action) -> Result<Outcome, String> {
    Ok(Outcome::Confirm { text: text.into(), act: Act::DevTools(a) })
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn sv(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// Journal undo record that runs fixed commands (same format as `super::undo_steps`).
fn steps(list: Vec<Vec<String>>, admin: bool, done_text: &str) -> Value {
    json!({"kind": "steps", "steps": list, "admin": admin, "done": done_text})
}

fn backups() -> Result<PathBuf, String> {
    let dir = dirs::data_dir().ok_or("No Application Support folder")?.join("osbox").join("backups");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// Copies a file into OSBox's backup folder; None when the file doesn't exist yet.
fn backup_file(path: &Path) -> Result<Option<PathBuf>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let name = path.file_name().map(|n| n.to_string_lossy().trim_start_matches('.').to_string()).unwrap_or_else(|| "file".into());
    let copy = backups()?.join(format!("{name}-{}", now()));
    fs::copy(path, &copy).map_err(|e| format!("Couldn't back up {}: {e}", files::pretty(path)))?;
    Ok(Some(copy))
}

/// Undo step that puts a file back from its backup (or removes it if it was new).
fn restore_step(path: &Path, backup: &Option<PathBuf>) -> Vec<String> {
    match backup {
        Some(b) => vec!["/bin/cp".into(), b.display().to_string(), path.display().to_string()],
        None => vec!["/bin/rm".into(), "-f".into(), path.display().to_string()],
    }
}

fn append_line(path: &Path, text: &str) -> Result<(), String> {
    let mut content = fs::read_to_string(path).unwrap_or_default();
    if !content.is_empty() && !content.ends_with('\n') {
        content.push('\n');
    }
    content.push_str(text);
    if !text.ends_with('\n') {
        content.push('\n');
    }
    fs::write(path, content).map_err(|e| format!("Couldn't write {}: {e}", files::pretty(path)))
}

fn clip(text: &str, max_lines: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= max_lines {
        return text.trim_end().to_string();
    }
    format!("{}\n  …({} more lines)", lines[..max_lines].join("\n"), lines.len() - max_lines)
}

fn indent(text: &str) -> String {
    text.lines().map(|l| format!("  {l}")).collect::<Vec<_>>().join("\n")
}

fn user_name() -> String {
    std::env::var("USER").ok().filter(|u| !u.is_empty()).or_else(|| mac::cmd("/usr/bin/id", &["-un"]).ok()).unwrap_or_default()
}

fn uid() -> u32 {
    unsafe { libc::getuid() }
}

const BEGIN: &str = "__OSBOX_DEV_BEGIN__";

/// Runs a fixed script in the user's own login shell (their PATH). Never user text.
fn login_shell(script: &str, secs: u64) -> Result<process::Output, String> {
    let mut out = process::run(
        Command::new("/bin/zsh")
            .args(["-l", "-i", "-c", &format!("print -r -- {BEGIN}; {script}")])
            .current_dir(files::home())
            .env("TERM", "dumb")
            .env_remove("TERM_SESSION_ID")
            .env_remove("TERM_PROGRAM")
            .env_remove("SHELL_SESSION_DID_INIT"),
        Duration::from_secs(secs),
        262144,
    )?;
    match out.stdout.find(BEGIN) {
        Some(i) => out.stdout = out.stdout[i + BEGIN.len()..].trim_start_matches('\n').to_string(),
        None => return Err(format!("Your shell settings stopped Terminal from starting normally. Say “fix my zshrc”.\n{}", out.stderr.trim())),
    }
    Ok(out)
}

/// Full path of a program as the user's Terminal finds it.
fn tool_path(name: &str) -> Option<String> {
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
        return None;
    }
    login_shell(&format!("whence -p -- {name}"), 15).ok().map(|o| o.stdout.trim().to_string()).filter(|p| !p.is_empty())
}

fn developer_tools() -> bool {
    mac::cmd("/usr/bin/xcode-select", &["-p"]).is_ok()
}

fn brew_path() -> Option<String> {
    ["/opt/homebrew/bin/brew", "/usr/local/bin/brew"].iter().find(|p| Path::new(p).exists()).map(|p| p.to_string())
}

fn first_line(text: &str) -> String {
    text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string()
}

fn version_of(program: &str, args: &[&str]) -> Option<String> {
    let out = process::run(Command::new(program).args(args), Duration::from_secs(10), 8192).ok()?;
    let line = first_line(&format!("{}\n{}", out.stdout, out.stderr));
    (!line.is_empty()).then_some(line)
}

/// Folder sizes in bytes with `du -sk` (one call).
fn sizes(paths: &[PathBuf]) -> Vec<(PathBuf, u64)> {
    let existing: Vec<&PathBuf> = paths.iter().filter(|p| p.exists()).collect();
    if existing.is_empty() {
        return vec![];
    }
    let out = process::run(Command::new("/usr/bin/du").arg("-sk").args(&existing), Duration::from_secs(90), 262144);
    let mut result = vec![];
    if let Ok(out) = out {
        for line in out.stdout.lines() {
            if let Some((kb, path)) = line.split_once('\t') {
                if let Ok(kb) = kb.trim().parse::<u64>() {
                    result.push((PathBuf::from(path), kb * 1024));
                }
            }
        }
    }
    result
}

fn working_folder(ctx: &Context) -> PathBuf {
    ctx.cwd.clone().or_else(mac::finder_folder).unwrap_or_else(files::home)
}

/// A file the user named: absolute, ~/…, relative to the working folder, or in Downloads.
fn locate(name: &str, ctx: &Context) -> Option<PathBuf> {
    let p = if let Some(rest) = name.strip_prefix("~/") {
        files::home().join(rest)
    } else {
        PathBuf::from(name)
    };
    if p.is_absolute() {
        return p.exists().then_some(p);
    }
    let mut bases = vec![working_folder(ctx)];
    bases.extend(["Downloads", "Desktop", "Documents"].iter().map(|d| files::home().join(d)));
    bases.push(files::home());
    bases.into_iter().map(|b| b.join(&p)).find(|c| c.exists())
}

// =====================================================================
// Git plumbing
// =====================================================================

fn git_bin() -> Result<String, String> {
    if developer_tools() {
        return Ok("/usr/bin/git".into());
    }
    for path in ["/opt/homebrew/bin/git", "/usr/local/bin/git"] {
        if Path::new(path).exists() {
            return Ok(path.into());
        }
    }
    Err("Git isn't installed on this Mac. Say “install developer tools” to get it from Apple.".into())
}

fn git_out(dir: &Path, args: &[&str], secs: u64, limit: usize) -> Result<process::Output, String> {
    let git = PathBuf::from(git_bin()?);
    process::run(
        super::git::safe_git(&git, dir)?
            .args(args)
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/usr/local/bin")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_EDITOR", "true")
            .env("GIT_SEQUENCE_EDITOR", "true")
            .env("GIT_PAGER", "cat")
            .env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes -o ConnectTimeout=15")
            .env("LC_ALL", "C"),
        Duration::from_secs(secs),
        limit,
    )
}

fn explain_git(out: &process::Output) -> String {
    let message = format!("{}\n{}", out.stderr.trim(), out.stdout.trim()).trim().to_string();
    match shell::error_help(&message) {
        Some(help) => format!("Git said:\n{message}\n\n{help}"),
        None => format!("Git said:\n{message}"),
    }
}

/// Runs git; on failure, explains the error with OSBox's error table.
fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = git_out(dir, args, 90, 262144)?;
    if out.code == Some(0) {
        Ok(out.stdout.trim_end().to_string())
    } else {
        Err(explain_git(&out))
    }
}

/// One undo step: git -C <dir> args…
fn gstep(dir: &Path, args: &[&str]) -> Vec<String> {
    let mut v = vec![git_bin().unwrap_or_else(|_| "/usr/bin/git".into()), "-C".into(), dir.display().to_string()];
    v.extend(super::git::SAFE_CONFIG.iter().map(|a| a.to_string()));
    v.extend(args.iter().map(|a| a.to_string()));
    v
}

fn repo(ctx: &Context) -> Result<PathBuf, String> {
    let dir = working_folder(ctx);
    git(&dir, &["rev-parse", "--show-toplevel"]).map(PathBuf::from).map_err(|e| {
        if e.starts_with(super::git::REFUSED) {
            return e;
        }
        format!(
            "This folder ({}) isn't a git project. Open your project's folder in a Finder window, then ask again; or, to start tracking this folder, say “make this folder a git project”.",
            files::pretty(&dir)
        )
    })
}

fn head(dir: &Path) -> Option<String> {
    git(dir, &["rev-parse", "HEAD"]).ok()
}

fn current_branch(dir: &Path) -> Option<String> {
    git(dir, &["branch", "--show-current"]).ok().filter(|b| !b.is_empty())
}

fn branch_label(dir: &Path) -> String {
    current_branch(dir).unwrap_or_else(|| "(no branch: detached HEAD)".into())
}

fn in_progress(dir: &Path) -> Option<&'static str> {
    let git_dir = git(dir, &["rev-parse", "--absolute-git-dir"]).ok()?;
    let g = Path::new(&git_dir);
    if g.join("MERGE_HEAD").exists() {
        Some("merge")
    } else if g.join("rebase-merge").exists() || g.join("rebase-apply").exists() {
        Some("rebase")
    } else if g.join("CHERRY_PICK_HEAD").exists() {
        Some("cherry-pick")
    } else if g.join("REVERT_HEAD").exists() {
        Some("revert")
    } else {
        None
    }
}

fn bisecting(dir: &Path) -> bool {
    git(dir, &["rev-parse", "--absolute-git-dir"]).map(|g| Path::new(&g).join("BISECT_LOG").exists()).unwrap_or(false)
}

/// True when HEAD is already on a remote branch (GitHub has it).
fn pushed(dir: &Path) -> bool {
    git(dir, &["branch", "-r", "--contains", "HEAD"]).map(|s| !s.trim().is_empty()).unwrap_or(false)
}

fn describe_commit(dir: &Path, rev: &str) -> Result<String, String> {
    git(dir, &["log", "-1", "--date=relative", "--pretty=%h %s (%an, %ad)", rev, "--"])
}

fn upstream(dir: &Path) -> Option<String> {
    git(dir, &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"]).ok().filter(|u| !u.is_empty())
}

fn default_branch(dir: &Path) -> String {
    if let Ok(r) = git(dir, &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"]) {
        if let Some(b) = r.strip_prefix("origin/") {
            return b.to_string();
        }
    }
    for b in ["main", "master", "develop", "trunk"] {
        if git(dir, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{b}")]).is_ok() {
            return b.to_string();
        }
    }
    current_branch(dir).unwrap_or_else(|| "main".into())
}

fn conflicted(dir: &Path) -> Vec<String> {
    git(dir, &["diff", "--name-only", "--diff-filter=U"]).map(|s| s.lines().map(str::to_string).collect()).unwrap_or_default()
}

fn has_staged(dir: &Path) -> bool {
    git(dir, &["diff", "--cached", "--name-only"]).map(|s| !s.trim().is_empty()).unwrap_or(false)
}

fn has_changes(dir: &Path) -> bool {
    git(dir, &["status", "--porcelain", "--untracked-files=no"]).map(|s| !s.trim().is_empty()).unwrap_or(false)
}

/// Creates osbox/backup-<time> at HEAD so work can always be found again.
fn backup_branch(dir: &Path) -> Result<String, String> {
    let name = format!("osbox/backup-{}", now());
    git(dir, &["branch", &name, "HEAD"])?;
    Ok(name)
}

/// Path inside the project for a file name the user typed (tracked or present).
fn tracked_path(dir: &Path, name: &str) -> Option<String> {
    let name = name.trim_start_matches("./");
    if let Ok(list) = git(dir, &["ls-files", "--full-name", "--", name]) {
        if let Some(first) = list.lines().next() {
            return Some(first.to_string());
        }
    }
    let all = git(dir, &["ls-files"]).ok()?;
    let suffix = format!("/{name}");
    let found: Vec<&str> = all.lines().filter(|l| *l == name || l.ends_with(&suffix)).collect();
    if let Some(first) = found.first() {
        return Some(first.to_string());
    }
    dir.join(name).exists().then(|| name.to_string())
}

fn need_path(dir: &Path, name: &str) -> Result<String, String> {
    tracked_path(dir, name).ok_or_else(|| format!("I can't find “{name}” in this project. Check the spelling, or say “git status” to see its files."))
}

fn short_list(items: &[String], max: usize) -> String {
    let mut out: Vec<String> = items.iter().take(max).map(|i| format!("    {i}")).collect();
    if items.len() > max {
        out.push(format!("    …and {} more", items.len() - max));
    }
    out.join("\n")
}

/// After merge/rebase/cherry-pick/revert stopped: explain conflicts in plain words.
fn conflict_help(dir: &Path, what: &str, out: &process::Output) -> Result<Outcome, String> {
    let files_left = conflicted(dir);
    if files_left.is_empty() {
        return Err(explain_git(out));
    }
    done(
        format!(
            "The {what} stopped because both sides changed the same lines in {} file(s):\n{}\n\nFor each file you can say “keep my version of <file>” or “keep their version of <file>”, or edit the file and remove the <<<<<<< ======= >>>>>>> blocks. Then say “I fixed the conflicts, continue”. To give up, say “cancel the {}”.",
            files_left.len(),
            short_list(&files_left, 20),
            in_progress(dir).unwrap_or(what)
        ),
        format!("git {what}: conflicts"),
    )
}

fn global_get(key: &str) -> Option<String> {
    git(&files::home(), &["config", "--global", "--get", key]).ok().filter(|v| !v.is_empty())
}

/// Sets global git settings, reads them back and journals how to restore them.
fn set_globals(pairs: &[(&str, &str)], label: &str, mut extra_undo: Vec<Vec<String>>) -> Result<Outcome, String> {
    let home = files::home();
    let mut undo = vec![];
    for (key, value) in pairs {
        let before = global_get(key);
        git(&home, &["config", "--global", key, value])?;
        let after = global_get(key).unwrap_or_default();
        if after != *value {
            return Err(format!("Git didn't keep {key} (read back “{after}”)."));
        }
        undo.push(match before {
            Some(v) => gstep(&home, &["config", "--global", key, &v]),
            None => gstep(&home, &["config", "--global", "--unset", key]),
        });
    }
    undo.append(&mut extra_undo);
    journal::record("git", label, steps(undo, false, "Git setting restored."))?;
    let debug = pairs.iter().map(|(k, v)| format!("git config --global {k} {v}")).collect::<Vec<_>>().join("; ");
    done(format!("{label}. This applies to all your projects. Say “undo” to put it back."), debug)
}

// =====================================================================
// Text parsing helpers (pure)
// =====================================================================

/// Words of the original text with surrounding quotes and punctuation removed.
fn tokens(raw: &str) -> Vec<String> {
    raw.split_whitespace()
        .map(|t| t.trim_matches(|c: char| "\"'“”‘’`,;!?()[]".contains(c)).to_string())
        .map(|t| if t.ends_with('.') && !t.ends_with("..") && t.len() > 1 && !t[..t.len() - 1].contains('.') { t.trim_end_matches('.').to_string() } else { t })
        .filter(|t| !t.is_empty())
        .collect()
}

fn is_url(t: &str) -> bool {
    t.starts_with("http://") || t.starts_with("https://") || t.starts_with("git@") || t.starts_with("ssh://")
}

fn versionish(t: &str) -> bool {
    let rest = t.strip_prefix(['v', 'V']).unwrap_or(t);
    // "2019.docx" is a file, not a version.
    let file = rest.rsplit_once('.').is_some_and(|(_, ext)| ext.chars().any(|c| c.is_ascii_alphabetic()) && super::files::known_ext(ext));
    !file && !rest.is_empty() && rest.chars().next().is_some_and(|c| c.is_ascii_digit()) && rest.chars().all(|c| c.is_ascii_digit() || c == '.' || c == '-' || c.is_ascii_alphabetic()) && rest.contains('.')
}

fn shaish(t: &str) -> bool {
    let l = t.to_lowercase();
    if l == "head" || l.starts_with("head~") || l.starts_with("head^") {
        return true;
    }
    (7..=40).contains(&l.len()) && l.chars().all(|c| c.is_ascii_hexdigit()) && l.chars().any(|c| c.is_ascii_digit()) && l.chars().any(|c| c.is_ascii_alphabetic())
}

fn fileish(t: &str) -> bool {
    if t.is_empty() || is_url(t) || t.contains('@') || versionish(t) || t.ends_with('/') && t.len() < 2 {
        return false;
    }
    if t.contains('/') {
        return true;
    }
    if let Some(rest) = t.strip_prefix('.') {
        return rest.len() > 1 && rest.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    }
    match t.rsplit_once('.') {
        Some((stem, ext)) => !stem.is_empty() && (1..=10).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric()) && ext.chars().any(|c| c.is_ascii_alphabetic()),
        None => false,
    }
}

fn files_in(raw: &str) -> Vec<String> {
    tokens(raw).into_iter().filter(|t| fileish(t)).collect()
}

fn file_in(raw: &str) -> Option<String> {
    files_in(raw).into_iter().next()
}

fn sha_in(raw: &str) -> Option<String> {
    tokens(raw).into_iter().find(|t| shaish(t)).map(|t| if t.to_lowercase().starts_with("head") { t.to_uppercase() } else { t })
}

fn url_in(raw: &str) -> Option<String> {
    tokens(raw).into_iter().find(|t| is_url(t) || t.starts_with("github.com/") || t.starts_with("gitlab.com/")).map(|t| {
        if t.starts_with("github.com/") || t.starts_with("gitlab.com/") {
            format!("https://{t}")
        } else {
            t
        }
    })
}

fn word_number(w: &str) -> Option<u32> {
    Some(match w {
        "two" => 2,
        "three" => 3,
        "four" => 4,
        "five" => 5,
        "six" => 6,
        "seven" => 7,
        "eight" => 8,
        "nine" => 9,
        "ten" => 10,
        _ => return w.parse().ok(),
    })
}

/// Port number: after "port", or in localhost:3000 / :3000.
fn port_in(r: &Req) -> Option<u16> {
    for t in tokens(&r.raw) {
        let l = t.to_lowercase();
        for prefix in ["localhost:", "127.0.0.1:", "0.0.0.0:", ":"] {
            if let Some(rest) = l.split('/').find_map(|part| part.strip_prefix(prefix)) {
                if let Ok(p) = rest.parse::<u16>() {
                    return Some(p);
                }
            }
        }
    }
    if let Some(next) = r.after("port") {
        if let Ok(p) = next.parse::<u16>() {
            return (p >= 20).then_some(p);
        }
    }
    r.w.iter().find_map(|w| w.parse::<u16>().ok().filter(|p| *p >= 80))
}

/// The word after one of `keys` in the original text, skipping filler words.
fn name_after(raw: &str, keys: &[&str], skip: &[&str]) -> Option<String> {
    let words = tokens(raw);
    for key in keys {
        if let Some(i) = words.iter().position(|w| w.eq_ignore_ascii_case(key)) {
            let mut j = i + 1;
            while words.get(j).is_some_and(|w| skip.contains(&w.to_lowercase().as_str())) {
                j += 1;
            }
            if let Some(w) = words.get(j) {
                return Some(w.clone());
            }
        }
    }
    None
}

const FILLER: &[&str] = &["a", "an", "the", "my", "this", "that", "branch", "called", "named", "project", "folder", "new", "of", "file", "version", "tag"];

/// "a to b" in the original text: (word before " to ", word after).
/// "rename this branch to x" gives (None, x).
fn pair_around_to(raw: &str, start_key: &str) -> Option<(Option<String>, String)> {
    let words = tokens(raw);
    let lower: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
    let k = lower.iter().position(|w| w == start_key)?;
    let to = lower.iter().skip(k + 1).position(|w| w == "to" || w == "as")? + k + 1;
    let from = words[k + 1..to].iter().rev().find(|w| !FILLER.contains(&w.to_lowercase().as_str())).cloned();
    let target = words.get(to + 1..)?.iter().find(|w| !FILLER.contains(&w.to_lowercase().as_str()))?.clone();
    Some((from, target))
}

/// "NAME=value" or "NAME to value" or "NAME value" from the text after a colon.
fn env_pair(raw: &str) -> Option<(String, String)> {
    let text = super::router::after_colon(raw).unwrap_or_else(|| raw.to_string());
    let text = text.trim().trim_start_matches("export ").trim();
    let valid = |n: &str| !n.is_empty() && n.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && n.chars().any(|c| c.is_ascii_uppercase());
    for t in text.split_whitespace() {
        if let Some((n, _)) = t.split_once('=') {
            if valid(n) {
                let v = text[text.find(t)? + n.len() + 1..].trim().trim_matches(|c| c == '"' || c == '\'').to_string();
                return (!v.is_empty()).then(|| (n.to_string(), v));
            }
        }
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    let i = words.iter().position(|w| valid(w))?;
    let mut j = i + 1;
    if words.get(j).is_some_and(|w| w.eq_ignore_ascii_case("to") || w.eq_ignore_ascii_case("as") || *w == "=") {
        j += 1;
    }
    let value = words.get(j)?.trim_matches(|c| c == '"' || c == '\'').to_string();
    Some((words[i].to_string(), value))
}

fn looks_secret(name: &str) -> bool {
    let n = name.to_uppercase();
    ["KEY", "TOKEN", "SECRET", "PASSWORD", "PASSWD", "PASS", "CREDENTIAL", "AUTH", "PRIVATE"].iter().any(|h| n.contains(h))
}

/// Masks the value of secret-looking variables: sk-abc…xyz → sk-a••••••••.
fn mask(name: &str, value: &str) -> String {
    if looks_secret(name) || (value.len() >= 24 && !value.contains('/') && !value.contains(' ') && value.chars().any(|c| c.is_ascii_digit())) {
        let shown: String = value.chars().take(4).collect();
        format!("{shown}•••••••• (hidden, {} characters)", value.chars().count())
    } else {
        value.to_string()
    }
}

/// "/Users/me/.zshrc:12: command not found: foo" → (file, line, message).
fn profile_error(stderr: &str) -> Option<(PathBuf, usize, String)> {
    for line in stderr.lines() {
        let mut parts = line.splitn(3, ':');
        let (Some(file), Some(second), Some(rest)) = (parts.next(), parts.next(), parts.next()) else { continue };
        let name = Path::new(file.trim()).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        if ![".zshrc", ".zprofile", ".zshenv", ".zlogin", ".bash_profile", ".bashrc", ".profile"].contains(&name.as_str()) {
            continue;
        }
        // "file:12: msg" or "file:source:12: msg"
        let (num, msg) = match second.trim().parse::<usize>() {
            Ok(n) => (n, rest.trim().to_string()),
            Err(_) => {
                let mut more = rest.splitn(2, ':');
                match (more.next().and_then(|n| n.trim().parse::<usize>().ok()), more.next()) {
                    (Some(n), Some(m)) => (n, m.trim().to_string()),
                    _ => continue,
                }
            }
        };
        let path = if file.starts_with('/') { PathBuf::from(file.trim()) } else { files::home().join(name) };
        return Some((path, num, msg));
    }
    None
}

/// HTTPS ↔ SSH remote address for GitHub/GitLab/Bitbucket.
fn swap_url(url: &str, to_ssh: bool) -> Option<String> {
    if to_ssh {
        let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
        let rest = rest.split_once('@').map(|(_, r)| r).unwrap_or(rest);
        let (host, path) = rest.split_once('/')?;
        let path = path.trim_end_matches('/');
        let path = if path.ends_with(".git") { path.to_string() } else { format!("{path}.git") };
        Some(format!("git@{host}:{path}"))
    } else {
        let rest = url.strip_prefix("git@").or_else(|| url.strip_prefix("ssh://git@"))?;
        let (host, path) = rest.split_once([':', '/'])?;
        Some(format!("https://{host}/{}", path.trim_start_matches('/')))
    }
}

/// Parses `lsof -F pcun` output into (pid, command, uid, address).
fn parse_lsof(text: &str) -> Vec<(u32, String, u32, String)> {
    let mut out = vec![];
    let (mut pid, mut cmd, mut user) = (0u32, String::new(), 0u32);
    for line in text.lines() {
        let (tag, value) = line.split_at(line.len().min(1));
        match tag {
            "p" => pid = value.parse().unwrap_or(0),
            "c" => cmd = value.to_string(),
            "u" => user = value.parse().unwrap_or(0),
            "n" => {
                if !out.iter().any(|(p, _, _, a): &(u32, String, u32, String)| *p == pid && a == value) {
                    out.push((pid, cmd.clone(), user, value.to_string()));
                }
            }
            _ => {}
        }
    }
    out
}

fn port_of(addr: &str) -> Option<u16> {
    addr.rsplit(':').next()?.parse().ok()
}

fn local_only(addr: &str) -> bool {
    addr.starts_with("127.") || addr.starts_with("[::1]") || addr.starts_with("localhost")
}

/// Plain meaning of an HTTP status code.
fn status_meaning(code: u16) -> &'static str {
    match code {
        200..=299 => "it worked",
        301 | 302 | 307 | 308 => "the address moved; the answer says where (Location)",
        304 => "nothing changed since last time",
        400 => "the server didn't understand the request",
        401 => "you need to log in or send an API key",
        403 => "you're not allowed to see this (wrong key or no permission)",
        404 => "nothing at that address (check the path)",
        405 => "this address doesn't accept that kind of request (GET/POST)",
        408 | 504 => "the server took too long to answer",
        422 => "the server understood but the data you sent isn't valid",
        429 => "too many requests; wait and try again",
        500 => "the server crashed while answering (a bug on the server side)",
        502 | 503 => "the server is down or overloaded",
        _ => "see the answer below",
    }
}

/// zsh history line: ": 1700000000:0;command" → (time, command).
fn history_entry(line: &str) -> (Option<u64>, String) {
    if let Some(rest) = line.strip_prefix(": ") {
        if let Some((meta, cmd)) = rest.split_once(';') {
            let ts = meta.split(':').next().and_then(|t| t.trim().parse().ok());
            return (ts, cmd.to_string());
        }
    }
    (None, line.to_string())
}

fn host_in(raw: &str) -> Option<String> {
    for t in tokens(raw) {
        let t = t.trim_end_matches("'s").to_lowercase();
        let host = t.strip_prefix("https://").or_else(|| t.strip_prefix("http://")).unwrap_or(&t);
        let host = host.split('/').next().unwrap_or("").split(':').next().unwrap_or("");
        if host.contains('.') && !host.starts_with('.') && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') && host.rsplit('.').next().is_some_and(|tld| tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic())) {
            return Some(host.to_string());
        }
    }
    None
}

/// "last week" → "1 week ago" (for git --before), or a commit id as is.
fn when_in(r: &Req) -> Option<String> {
    if let Some(sha) = sha_in(&r.raw) {
        return Some(sha);
    }
    if r.has("yesterday") {
        return Some("1 day ago".into());
    }
    for (phrase, value) in [("last week", "1 week ago"), ("last month", "1 month ago"), ("last year", "1 year ago"), ("this morning", "12 hours ago")] {
        if r.ph(phrase) {
            return Some(value.into());
        }
    }
    for (i, w) in r.w.iter().enumerate() {
        if let Some(n) = word_number(w) {
            if let Some(unit) = r.w.get(i + 1) {
                let unit = unit.trim_end_matches('s');
                if ["day", "week", "month", "hour", "year"].contains(&unit) && r.w.get(i + 2).is_some_and(|a| a == "ago") {
                    return Some(format!("{n} {unit} ago"));
                }
            }
        }
    }
    None
}

// =====================================================================
// Routing
// =====================================================================

/// Returns an action only for requests this area clearly owns.
pub fn route(r: &Req) -> Option<Action> {
    route_osbox(r).or_else(|| route_ports(r)).or_else(|| route_git(r).map(Action::Git)).or_else(|| route_setup(r)).or_else(|| route_shell(r))
}

fn route_osbox(r: &Req) -> Option<Action> {
    if r.any_ph(&["what you did today", "you did today", "you changed today", "your changes today", "changes today", "osbox did today"]) {
        return Some(Action::HistoryToday);
    }
    let t = r.s.trim();
    if matches!(t, "do that again" | "do it again" | "again" | "repeat that" | "repeat" | "repeat the last thing" | "same again" | "do the same again" | "one more time") {
        return Some(Action::Repeat);
    }
    for key in ["why can't you", "why cant you", "why won't you", "why wont you", "why can't osbox", "why doesn't osbox", "why couldn't you", "why are you unable to"] {
        if let Some(i) = r.s.find(&format!(" {key} ")) {
            let topic = r.s[i + key.len() + 2..].trim().to_string();
            return Some(Action::WhyNot(topic));
        }
    }
    if r.any(&["settings", "setting"]) && r.any_ph(&["put my", "restore my", "put back my", "bring back my", "change back my"]) && (r.has("back") || r.has("restore")) {
        let topic = ["network", "proxy", "dns", "vpn", "location", "wifi", "finder", "dock", "display"].iter().find(|w| r.has(w)).unwrap_or(&"network").to_string();
        return Some(Action::RestoreSettings(topic));
    }
    None
}

fn route_ports(r: &Req) -> Option<Action> {
    // "use proxy proxy.company.com port 8080" is a proxy setting (network area).
    if r.any(&["proxy", "socks"]) {
        return None;
    }
    let port = port_in(r);
    if r.has("port") || r.ph("address already in use") || r.has("eaddrinuse") {
        if let Some(p) = port {
            if r.any(&["free", "kill", "stop", "close", "release", "clear", "end"]) {
                return Some(Action::PortFree(p));
            }
            if r.any(&["reach", "reachable", "access", "devices", "device", "network", "lan"]) {
                return Some(Action::Reachable(Some(p)));
            }
            if r.any(&["phone", "iphone", "ipad", "tablet", "android"]) {
                return Some(Action::Phone(Some(p)));
            }
            if r.any(&["browser", "open"]) && !r.any(&["what", "what's", "who", "which", "using"]) {
                return Some(Action::OpenLocal(Some(p)));
            }
            return Some(Action::PortWho(p));
        }
        if r.any_ph(&["what's on port", "port in use", "port is in use", "address already in use", "which port", "what ports", "open ports", "listening ports"]) {
            return Some(Action::PortWho(0));
        }
    }
    if r.has("localhost") && r.any(&["open", "browser", "show", "view"]) {
        return Some(Action::OpenLocal(port));
    }
    if r.any_ph(&["open my app in the browser", "open my app in browser", "open my local app", "open my website locally", "see my app in the browser", "view my app in the browser", "open the dev server", "open my dev server"]) {
        return Some(Action::OpenLocal(port));
    }
    if r.any(&["iphone", "phone", "ipad", "android"]) && r.any_ph(&["my app", "my website", "my site", "local app", "dev server", "localhost"]) && r.any(&["test", "open", "see", "view", "try", "check"]) {
        return Some(Action::Phone(port));
    }
    if r.any_ph(&["other devices reach", "reachable from other", "is my server reachable", "can my phone reach", "reach my server", "reach my app", "server reachable"]) {
        return Some(Action::Reachable(port));
    }
    if let Some(url) = tokens(&r.raw).into_iter().find(|t| t.starts_with("http://") || t.starts_with("https://")) {
        if r.any(&["api", "endpoint", "request", "curl", "call", "test", "ping", "hit"]) && !r.any(&["certificate", "ssl", "tls", "cert", "clone"]) {
            return Some(Action::HttpTest(url));
        }
    }
    if r.any(&["ssl", "tls", "certificate", "cert", "https"]) && r.any(&["valid", "check", "expired", "expire", "expires", "working", "ok", "broken", "secure", "trusted", "test"]) {
        if let Some(host) = host_in(&r.raw) {
            return Some(Action::CertCheck(host));
        }
    }
    None
}

fn route_git(r: &Req) -> Option<G> {
    let g = Some;
    let raw = &r.raw;
    let gitty = r.any(&["git", "commit", "commits", "branch", "branches", "repo", "repository", "github", "gitlab", "bitbucket", "remote", "origin", "upstream", "tag", "tags", "stash", "merge", "rebase", "staged", "staging"]);
    let project = gitty || r.any(&["project", "code", "codebase"]);

    // --- Setup and configuration ---
    if r.has("clone") && (url_in(raw).is_some() || project || r.any(&["it", "this"]) && r.any(&["quickly", "shallow", "history"])) || r.any_ph(&["download this repo", "download the repo", "download a repo", "download this project from github", "copy this repo"]) {
        let shallow = r.any(&["quickly", "quick", "shallow", "fast", "depth"]) || r.any_ph(&["no history", "without history", "latest only", "only the latest"]);
        return g(G::Clone { url: url_in(raw).unwrap_or_default(), shallow });
    }
    if r.any_ph(&["default branch", "new projects should use", "new repos should use", "start new projects on", "init.defaultbranch"])
        || (r.has("default") && r.has("new") && r.any(&["repos", "repositories", "projects"]) && r.any(&["make", "set", "use"])) {
        let name = ["main", "master", "trunk", "develop"].iter().find(|b| r.has(b)).unwrap_or(&"main").to_string();
        return g(G::DefaultBranch(name));
    }
    if (r.any_ph(&["commit message", "commit messages", "git editor", "editor for git", "git's editor", "core.editor"]) && r.any(&["vim", "vi", "editor", "nano", "textedit", "vscode", "code"])) && !r.any(&["change", "fix", "reword", "rename", "edit"]) || r.any_ph(&["get out of vim", "stuck in vim"]) && r.any(&["git", "commit"]) {
        let editor = if r.has("textedit") {
            "textedit"
        } else if r.any(&["vscode"]) || r.ph("vs code") || r.ph("visual studio code") {
            "vscode"
        } else if r.ph("use vim") {
            "vim"
        } else {
            "nano"
        };
        return g(G::Editor(editor.into()));
    }
    if r.any_ph(&["asking for my github password", "asking for my password", "remember my github password", "save my github login", "save my github password", "remember my github login", "credential helper", "save github login", "keychain for git", "github login in keychain"]) && !r.has("ssh") {
        return g(G::Keychain);
    }
    if r.any(&["ds_store", "ds_stores", "dsstore"]) || r.any_ph(&["global gitignore", "ignore mac junk", "mac junk files", "gitignore everywhere", "ignore everywhere"]) {
        return g(G::IgnoreJunk);
    }
    if r.has("pull") && r.any(&["should", "always", "default", "setting", "behaviour", "behavior", "prefer"]) && r.any(&["rebase", "merge"]) {
        return g(G::PullMode(r.has("rebase") && !r.ph("not rebase")));
    }
    if r.any_ph(&["line ending", "line endings", "crlf", "autocrlf", "lf will be replaced"]) {
        return g(G::LineEndings);
    }
    if r.has("git") && r.has("mean") && r.has("make") || r.any_ph(&["git alias", "git shortcut", "shortcut for git"]) {
        let words = tokens(raw);
        let lower: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
        if let (Some(gi), Some(mi)) = (lower.iter().position(|w| w == "git"), lower.iter().position(|w| w == "mean" || w == "for")) {
            if mi > gi + 1 {
                let name = lower[gi + 1].clone();
                let command = words[mi + 1..].join(" ");
                if !command.is_empty() {
                    return g(G::Alias(name, command));
                }
            }
        }
        return None;
    }
    if r.any_ph(&["sign my commits", "sign commits", "signed commits", "verified commits", "commit signing", "sign every commit"]) {
        return g(G::SignCommits);
    }
    if r.any_ph(&["is this folder using git", "is this a git project", "is this a git repo", "is this a repo", "is this folder a git", "is this project using git", "is git set up here", "does this folder use git", "is this tracked by git", "git rev-parse --show-toplevel"]) {
        return g(G::IsRepo);
    }

    // --- Stash (P4) and tags before generic commit words ---
    if r.has("stash") || r.any_ph(&["saved change", "saved changes", "put aside"]) {
        let n = r.w.iter().filter_map(|w| w.parse::<u32>().ok()).next().unwrap_or(0);
        if r.any(&["delete", "drop", "remove", "discard"]) && !r.any(&["restore", "apply", "pop", "unstash"]) {
            return g(G::StashDrop(n));
        }
        if r.any_ph(&["what's in", "whats in", "what is in", "look inside", "inside the stash", "inside that stash", "stash contents", "show stash contents", "contents of"]) || r.ph("stash show") {
            return g(G::StashShow(n));
        }
    }
    if r.any(&["tag", "tags", "release", "releases"]) || r.ph("mark this as") || r.ph("mark a version") {
        let name = tokens(raw).into_iter().find(|t| versionish(t)).or_else(|| super::router::quoted(raw));
        if r.any(&["delete", "remove", "drop", "untag"]) || r.ph("get rid of") {
            return name.map(|name| G::DeleteTag { remote: r.any(&["github", "remote", "everywhere", "origin", "gitlab"]), name });
        }
        if r.any(&["push", "upload", "publish", "send"]) {
            return g(G::PushTags(name));
        }
        if r.any_ph(&["show tags", "list tags", "list versions", "show versions", "all tags", "my tags", "which tags", "show releases", "list releases", "git tag -n"]) || r.s.trim() == "tags" {
            return g(G::Tags);
        }
        if r.any(&["zip", "archive", "export"]) {
            return g(G::Zip(name));
        }
        if let Some(name) = name {
            if r.any(&["tag", "mark", "label", "create", "make"]) {
                let message = super::router::quoted(raw).filter(|q| *q != name);
                return g(G::Tag { name, message });
            }
        }
    }
    if r.has("zip") && (r.has("git") || r.any(&["version", "release", "commit", "repo"]) || tokens(raw).iter().any(|t| versionish(t))) || r.ph("git archive") {
        return g(G::Zip(tokens(raw).into_iter().find(|t| versionish(t) || shaish(t))));
    }

    // --- Remotes ---
    if r.any_ph(&["push was rejected", "push rejected", "rejected push", "push got rejected", "push is rejected", "failed to push", "updates were rejected", "push failed", "can't push", "cannot push", "push doesn't work", "push isn't working"]) {
        return g(G::FixRejected);
    }
    if r.any_ph(&["force push", "force-push", "push --force", "push force", "force-with-lease", "push -f"]) {
        return g(G::ForcePush);
    }
    if r.any(&["fork"]) && r.any(&["sync", "update", "catch", "refresh", "upstream"]) {
        return g(G::SyncFork(url_in(raw)));
    }
    if (r.any(&["delete", "remove"]) && r.has("branch") && r.any(&["github", "gitlab", "remote", "origin", "online"])) || r.ph("push origin --delete") {
        return name_after(raw, &["branch", "delete", "remove"], &["the", "that", "a", "remote", "branch", "on", "called", "named", "from"])
            .filter(|n| !["on", "from", "github", "gitlab", "remote", "origin"].contains(&n.to_lowercase().as_str()))
            .or_else(|| {
                let w = tokens(raw);
                let i = w.iter().position(|x| x.eq_ignore_ascii_case("branch"))?;
                w.get(i.checked_sub(1)?).cloned().filter(|n| !FILLER.contains(&n.to_lowercase().as_str()))
            })
            .map(G::DeleteRemoteBranch);
    }
    if r.any(&["ssh", "https"]) && r.any(&["github", "gitlab", "remote", "git", "bitbucket"]) && r.any(&["use", "switch", "change", "convert"]) && !r.any(&["key", "keys"]) && url_in(raw).is_none() {
        let to_ssh = if r.has("ssh") && !r.ph("instead of ssh") && !r.ph("from ssh") { Some(true) } else if r.has("https") { Some(false) } else { None };
        return g(G::Protocol(to_ssh));
    }
    if r.any_ph(&["disconnect from github", "disconnect from gitlab", "disconnect from the remote", "remove the remote", "remove remote", "delete the remote", "git remote remove", "unlink from github", "unlink this project"]) {
        let name = name_after(raw, &["remote"], &["the", "remove"]).filter(|n| n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') && !["from", "on"].contains(&n.as_str()));
        return g(G::RemoteRemove(name));
    }
    if let Some(url) = url_in(raw) {
        if r.any(&["link", "connect", "add"]) && project && !r.any(&["change", "set", "update", "replace"]) {
            return g(G::RemoteAdd(url));
        }
        if r.any(&["change", "set", "update", "replace", "point"]) && r.any(&["url", "remote", "github", "origin", "address", "gitlab"]) {
            return g(G::RemoteSet(url));
        }
    }
    if r.any_ph(&["up to date with github", "up to date with gitlab", "up to date with the remote", "anything new on github", "anything new on gitlab", "new on github", "check github for updates", "check for updates on github", "ahead or behind", "am i behind", "am i ahead", "behind github", "git fetch", "fetch from github", "check the remote"]) {
        return g(G::Fetch);
    }

    // --- Conflicts and combining ---
    if (r.any(&["continue", "resume", "carry"]) && (gitty || r.any(&["conflicts", "conflict", "cherry-pick", "revert"]))) || r.any_ph(&["fixed the conflicts", "fixed the conflict", "resolved the conflicts", "resolved the conflict", "solved the conflicts", "fixed all conflicts", "fixed conflicts", "resolved conflicts", "done fixing conflicts"]) {
        return g(G::Continue);
    }
    if r.any_ph(&["keep my version", "keep mine", "use my version", "keep my changes in", "accept current", "accept mine", "keep ours", "use mine"]) {
        return g(G::Keep { mine: true, file: file_in(raw) });
    }
    if r.any_ph(&["keep their version", "keep theirs", "use their version", "accept incoming", "accept theirs", "take theirs", "keep the other version", "use theirs", "keep their changes"]) {
        return g(G::Keep { mine: false, file: file_in(raw) });
    }
    if r.any_ph(&["changes into my branch", "into my branch", "update my branch", "update this branch", "sync my branch", "rebase on", "rebase onto", "catch up with", "bring my branch up to date"]) && gitty && !r.ph("push") {
        let base = ["main", "master", "develop", "dev", "trunk"].iter().find(|b| r.has(b) || r.has(&format!("{b}'s"))).map(|b| b.to_string()).or_else(|| name_after(raw, &["from", "with", "on", "onto"], &["the", "latest"]).filter(|n| !["my", "branch"].contains(&n.to_lowercase().as_str())));
        return g(G::UpdateFrom(base.map(|b| b.trim_end_matches("'s").to_string())));
    }
    // "merge chapter 1.pdf and chapter 2.pdf": file names, never git branches.
    let names_files = raw.split_whitespace().any(|t| { let t = t.to_lowercase(); [".pdf", ".jpg", ".png", ".docx", ".mov", ".mp4", ".txt", ".csv", ".xlsx"].iter().any(|e| t.trim_end_matches(|c: char| !c.is_alphanumeric()).ends_with(e)) });
    if r.has("merge") && !names_files && files_in(raw).is_empty() && !r.any(&["pdf", "pdfs", "files", "file", "photos", "images", "videos", "documents", "folders", "contacts", "cells", "audio", "clips", "pages", "tracks", "commits", "commit", "folder", "contents", "windows", "window", "tabs", "tab", "calendars", "calendar", "layers", "shapes", "partition", "partitions", "volumes", "drives", "cells", "playlists", "libraries", "library", "accounts"]) && !r.any(&["conflict", "conflicts", "abort", "cancel", "stop", "stuck", "merged", "continue"]) && !r.ph("merge or rebase") {
        let words = tokens(raw);
        let lower: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
        let m = lower.iter().position(|w| w == "merge")?;
        let into_i = lower.iter().position(|w| w == "into");
        let end = into_i.unwrap_or(words.len());
        let branch = words.get(m + 1..end)?.iter().rev().find(|w| !["my", "the", "branch", "a", "changes", "from"].contains(&w.to_lowercase().as_str()))?.clone();
        let into = into_i.and_then(|i| words.get(i + 1..)?.iter().find(|w| !["my", "the", "branch"].contains(&w.to_lowercase().as_str())).cloned()).filter(|t| !["this", "here", "current"].contains(&t.to_lowercase().as_str()));
        return g(G::Merge { branch, into });
    }

    // --- Branches ---
    if r.ph("detached head") || r.has("detached") && gitty {
        return g(G::Detached);
    }
    if r.any_ph(&["merged branches", "branches already merged", "branches that are merged", "branches that were merged", "delete old branches", "clean up branches", "clean up my branches", "tidy up branches"]) {
        return g(G::CleanMerged);
    }
    // "copy a file to another folder" is Finder work: a worktree takes git words.
    if r.has("worktree") || r.has("worktrees") || (r.any_ph(&["second folder", "another folder", "two branches at once", "both branches at once", "separate folder"]) && r.any(&["branch", "branches", "git", "repo", "checkout", "worktree"])) {
        if r.any_ph(&["list worktrees", "show worktrees", "my worktrees", "git worktree list"]) || (r.has("worktrees") && !r.any(&["remove", "delete", "add"])) {
            return g(G::WorktreeList);
        }
        if r.any(&["remove", "delete", "close"]) {
            return name_after(raw, &["worktree", "folder", "remove", "delete"], &["the", "second", "worktree", "folder", "for", "of"]).map(G::WorktreeRemove);
        }
        let name = name_after(raw, &["open", "add", "checkout", "branch"], &["the", "a", "branch", "my", "worktree", "for", "other"]).filter(|n| !["in", "a", "second", "another"].contains(&n.to_lowercase().as_str()));
        return g(G::WorktreeAdd(name.unwrap_or_default()));
    }
    if r.has("rename") && (r.has("branch") || r.any(&["master", "main"])) && r.has("to") {
        let (from, to) = pair_around_to(raw, "rename")?;
        let from = from.filter(|f| !["branch", "this", "current", "it"].contains(&f.to_lowercase().as_str()));
        return g(G::RenameBranch { from, to });
    }
    if r.any(&["delete", "remove"]) && r.has("branch") && !r.any(&["file", "files"]) {
        let words = tokens(raw);
        let i = words.iter().position(|w| w.eq_ignore_ascii_case("branch"))?;
        let after = words.get(i + 1).filter(|w| !["on", "from", "please"].contains(&w.to_lowercase().as_str()));
        let before = i.checked_sub(1).and_then(|j| words.get(j)).filter(|w| !FILLER.contains(&w.to_lowercase().as_str()) && !["delete", "remove"].contains(&w.to_lowercase().as_str()));
        return after.or(before).cloned().map(G::DeleteBranch);
    }

    // --- Undoing and recovering ---
    if r.any(&["bisect"]) || r.any_ph(&["when did this stop working", "when did it stop working", "which commit broke", "what commit broke", "find the commit that broke", "find which commit broke", "when did this break", "when did it break"]) {
        if r.any(&["stop", "reset", "end", "finish", "quit", "done", "cancel"]) && !r.any_ph(&["stop working", "stopped working"]) {
            return g(G::Bisect(Bisect::Stop));
        }
        if r.any(&["good", "works", "worked", "working", "fine"]) && !r.any_ph(&["stop working", "stopped working", "it worked at", "worked at", "worked in", "was working at", "worked on"]) {
            return g(G::Bisect(Bisect::Good));
        }
        if r.any(&["bad", "broken", "broke", "fails", "failing"]) && r.has("bisect") {
            return g(G::Bisect(Bisect::Bad));
        }
        let good = name_after(raw, &["at", "in", "on"], &["the", "version", "commit", "tag"]).filter(|t| shaish(t) || versionish(t));
        return g(G::Bisect(Bisect::Start(good)));
    }
    if r.any_ph(&["this commit works", "this version works", "it works now", "this one works"]) {
        return g(G::Bisect(Bisect::Good));
    }
    if r.any_ph(&["this commit is broken", "this version is broken", "still broken", "this one is broken"]) {
        return g(G::Bisect(Bisect::Bad));
    }
    if r.has("cherry-pick") || r.ph("cherry pick") || (r.any_ph(&["bring that fix", "bring this fix", "bring that commit", "copy that commit", "copy this commit", "copy commit", "bring commit"]) && r.any(&["branch", "here"])) {
        return g(G::CherryPick(sha_in(raw).unwrap_or_default()));
    }
    if r.any_ph(&["committed my api key", "committed a secret", "committed my password", "committed a password", "committed my secret", "committed an api key", "committed my token", "committed a key", "committed my env", "committed my .env", "committed the env", "pushed my api key", "pushed a secret", "pushed my password", "secret in my commit", "api key in my commit"]) || (r.has("pushed") && r.any(&["secrets", "secret"]) && r.any(&["git", "github", "commit"])) {
        return g(G::RemoveSecret(file_in(raw)));
    }
    // "Automatic merge failed; fix conflicts and then commit": a conflict (git
    // routing shows it), not a squash.
    if ((r.any(&["squash", "combine", "merge"]) && r.any(&["commits", "commit"])) || r.ph("squash")) && !r.any(&["failed", "conflict", "conflicts"]) {
        let n = r.w.iter().filter_map(|w| word_number(w)).find(|n| (2..=50).contains(n));
        return g(G::Squash(n.unwrap_or(0), super::router::quoted(raw)));
    }
    if r.any_ph(&["lost my commits", "lost commits", "lost some commits", "lost a commit", "lost my commit", "commits went missing", "lost work", "lost my work", "recover lost", "lost my changes after", "git reflog", "reflog", "commits disappeared", "commits are gone", "my commit is gone", "find lost commits"]) {
        return g(G::Reflog);
    }
    if r.any(&["recover", "rescue", "resurrect"]) && r.has("commit") || r.ph("get back commit") {
        if let Some(sha) = sha_in(raw) {
            return g(G::RecoverAt(sha));
        }
    }
    // Only in a code project: "restore deleted file" for everyone else is the Trash.
    let code_context = r.any(&["git", "repo", "repository", "project", "code", "commit", "committed"]) || file_in(raw).is_some_and(|f| f.contains('.'));
    if code_context && r.has("deleted") && r.any(&["back", "restore", "recover", "undelete", "return"]) && !r.any(&["branch", "commit", "commits", "stash"]) {
        return g(G::RestoreDeleted(file_in(raw).unwrap_or_default()));
    }
    if r.any_ph(&["untracked files", "files git doesn't know", "files that git doesn't know", "git clean", "delete untracked", "remove untracked"]) && r.any(&["delete", "remove", "clean", "clear", "get"]) {
        return g(G::Clean);
    }
    if r.has("revert") && (gitty || sha_in(raw).is_some()) || r.any_ph(&["undo that commit", "undo a pushed commit", "undo the pushed commit", "undo a commit that's on github", "already on github", "already pushed"]) && r.any(&["undo", "revert"]) {
        return g(G::Revert(sha_in(raw)));
    }

    // --- Saving work ---
    if r.any_ph(&["commit message", "message of my commit", "message of the commit", "reword"]) && r.any(&["change", "fix", "edit", "rename", "reword", "correct", "amend", "typo"]) {
        let words = tokens(raw);
        let msg = super::router::quoted(raw).or_else(|| {
            let i = words.iter().rposition(|w| w.eq_ignore_ascii_case("to"))?;
            Some(words[i + 1..].join(" ")).filter(|m| !m.is_empty())
        });
        return g(G::Reword(msg.unwrap_or_default()));
    }
    if r.any_ph(&["forgot a file", "forgot to add", "forgot to include", "add to my last commit", "add to the previous commit", "add to my previous commit", "add it to the last commit", "amend the commit", "git commit --amend", "amend my commit", "amend"]) {
        return g(G::AmendAdd(file_in(raw)));
    }
    if r.any_ph(&["stop tracking", "untrack", "git rm --cached", "remove from git but keep", "remove it from git but keep", "keep it but remove from git"]) {
        return file_in(raw).map(G::Untrack);
    }
    // ("unshare a folder" is file sharing, never git.)
    if r.has("unstage") && !r.has("unshare") || r.any_ph(&["out of the commit", "out of the next commit", "out of staging", "remove from staging", "git restore --staged", "leave out of the commit"]) {
        return g(G::Unstage(file_in(raw)));
    }
    if r.any_ph(&["only include", "stage these", "stage this", "stage the", "git add", "add these files", "include these files", "include only"]) || (r.has("stage") && !files_in(raw).is_empty()) {
        let mut list = files_in(&super::router::after_colon(raw).unwrap_or_else(|| raw.clone()));
        list.retain(|f| f != "git");
        return g(G::Stage(list));
    }
    if (r.any(&["rename", "move"]) && (r.ph("in git") || r.ph("git mv") || r.any(&["tracked"]))) && files_in(raw).len() >= 2 || r.ph("git mv") {
        let f = files_in(raw);
        if f.len() >= 2 {
            return g(G::Move(f[0].clone(), f[1].clone()));
        }
        return None;
    }
    if r.any_ph(&["from history", "from all history", "from the history", "from git history", "out of history", "filter-repo", "from every commit"]) && r.any(&["remove", "delete", "erase", "purge", "scrub", "wipe"]) {
        return file_in(raw).map(G::Purge);
    }
    if (r.any(&["remove", "delete"]) && r.any_ph(&["from the project", "from my project", "from git", "from the repo", "from the repository", "git rm"])) || r.ph("git rm") {
        return file_in(raw).map(G::Remove);
    }

    // --- Seeing what's going on ---
    if (r.any_ph(&["show commit", "show the commit", "what's in commit", "whats in commit", "what is in commit", "what was in commit", "what changed in commit", "git show", "details of commit", "look at commit"]) || r.has("commit") && sha_in(raw).is_some() && r.any(&["show", "what", "what's", "see"])) && !r.any(&["revert", "recover"]) {
        return g(G::ShowCommit(sha_in(raw)));
    }
    if r.has("blame") || r.any_ph(&["who wrote", "who added this line", "who changed this line", "who changed line", "who changed lines"]) {
        let file = file_in(raw)?;
        let nums: Vec<u32> = r.w.iter().filter_map(|w| w.parse::<u32>().ok()).collect();
        let to = if nums.len() > 1 { Some(nums[1]) } else { None };
        return g(G::Blame { file, from: nums.first().copied(), to });
    }
    if let Some(file) = file_in(raw) {
        if (r.any_ph(&["history of", "file history", "who changed", "commits that changed", "commits touching", "git log"]) || gitty && r.any_ph(&["when was", "changes to", "log of"])) && !r.any(&["ignored", "deleted"]) {
            if r.any_ph(&["as it was", "as of", "old version", "older version", "previous version", "version from", "how it looked", "used to look"]) {
                return g(G::OldVersion { file, when: when_in(r).unwrap_or_else(|| "1 week ago".into()) });
            }
            return g(G::FileHistory(file));
        }
        if r.any_ph(&["as it was", "as of", "old version", "older version", "previous version", "version from", "how it looked", "used to look", "looked like"]) {
            return g(G::OldVersion { file, when: when_in(r).unwrap_or_else(|| "1 week ago".into()) });
        }
        if (r.any(&["ignored", "ignore"]) || r.any_ph(&["showing up", "show up", "isn't showing", "git doesn't see", "git can't see", "check-ignore"])) && !r.any(&["spotlight", "finder", "search", "icloud", "desktop", "dock", "photos", "music"]) {
            return g(G::WhyIgnored(file));
        }
    }
    if r.has("compare") && (gitty || r.any(&["main", "master", "develop"])) || r.any_ph(&["difference between", "different between", "differences between", "diff between"]) && (gitty || r.any(&["main", "master", "develop"])) {
        let words = tokens(raw);
        let lower: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
        let skip = ["my", "the", "branch", "branches", "and", "with", "to", "vs", "versus", "between", "compare", "what's", "different", "difference", "differences", "is", "what", "a", "this", "diff", "against", "of"];
        let names: Vec<String> = words.iter().zip(&lower).filter(|(_, l)| !skip.contains(&l.as_str())).map(|(w, _)| w.clone()).collect();
        let mentions_mine = lower.iter().any(|w| w == "my") || lower.iter().any(|w| w == "this");
        let (base, other) = match names.len() {
            0 => (None, None),
            1 if mentions_mine => (Some(names[0].clone()), None),
            1 => (Some(names[0].clone()), None),
            _ => (Some(names[0].clone()), Some(names[1].clone())),
        };
        return g(G::Compare { base, other });
    }
    if (r.any_ph(&["find where", "search the code", "search my code", "search code", "search the project", "where does", "where is"]) && r.any(&["appears", "appear", "used", "mentioned", "code", "project", "history"]) || r.any_ph(&["git grep", "git log -s", "when was it added", "when was this added", "who added"])) && (project || r.has("history")) {
        let term = super::router::quoted(raw).or_else(|| name_after(raw, &["for", "where"], &["the", "word", "text"]));
        return term.filter(|t| !["is", "does", "the"].contains(&t.as_str())).map(G::SearchCode);
    }
    if r.any_ph(&["who works on this project", "who works on this", "who contributed", "contributors", "who has worked on", "who worked on this project", "git shortlog", "who wrote this project", "who commits"]) {
        return g(G::Contributors);
    }
    if matches!(r.s.trim(), "what version is this" | "what version is this project" | "which version is this" | "what release is this" | "what version is this code") || r.any_ph(&["git describe", "current version label", "latest tag", "which tag am i on", "what tag is this"]) {
        return g(G::Describe);
    }
    if r.any(&["repo", "repository", "git"]) && r.any(&["big", "large", "huge", "size", "heavy", "bloated"]) && !r.any(&["file", "lfs", "storage"]) || r.any_ph(&["largest files in git", "big files in git", "git count-objects"]) {
        return g(G::RepoSize);
    }

    // --- Advanced ---
    if r.any(&["submodule", "submodules"]) || r.any_ph(&["sub-projects", "sub projects", "subprojects"]) {
        return g(G::Submodules);
    }
    if r.has("lfs") || r.any_ph(&["big file storage", "large file storage", "git large files"]) {
        return g(G::Lfs(tokens(raw).into_iter().find(|t| t.starts_with("*.") || t.contains('*'))));
    }
    if r.any(&["fsck"]) || (r.any(&["repo", "repository", "git"]) && r.any(&["corrupted", "corrupt", "broken", "damaged", "health", "healthy", "integrity"])) {
        return g(G::Fsck);
    }
    if r.any_ph(&["make git faster", "make git smaller", "git gc", "tidy up the repo", "tidy up my repo", "tidy up git", "optimize git", "optimise git", "clean up git", "git maintenance", "speed up git", "git is slow"]) {
        return g(G::Tidy);
    }
    if r.has("hooks") && (r.has("git") || r.has("commit")) || r.any_ph(&["runs when i commit", "run when i commit", "happens when i commit", "pre-commit", "precommit"]) {
        return g(G::Hooks);
    }
    if r.any_ph(&["sparse checkout", "sparse-checkout"]) && r.any(&["disable", "off", "stop", "full"]) || r.any_ph(&["show all folders again", "download all folders", "get all the folders back", "full checkout"]) {
        return g(G::SparseOff);
    }
    if r.any_ph(&["sparse checkout", "sparse-checkout"]) || (r.has("only") && r.any(&["download", "checkout", "get", "need", "want"]) && r.any(&["folder", "folders", "directory"]) && project) || r.any_ph(&["only download the", "only check out the"]) && r.any(&["folder", "folders"]) {
        let words = tokens(raw);
        let lower: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
        let mut list: Vec<String> = words.iter().filter(|w| w.contains('/') && !is_url(w)).map(|w| w.trim_end_matches('/').to_string()).collect();
        for (i, w) in lower.iter().enumerate() {
            if (w == "folder" || w == "folders" || w == "directory") && i > 0 {
                let cand = &words[i - 1];
                if !["the", "a", "only", "this", "and"].contains(&cand.to_lowercase().as_str()) && !list.contains(cand) {
                    list.push(cand.clone());
                }
            }
        }
        if let Some(after) = super::router::after_colon(raw) {
            list = after.split([' ', ',']).map(|s| s.trim().trim_end_matches('/').to_string()).filter(|s| !s.is_empty() && s != "and").collect();
        }
        return g(G::Sparse(list));
    }
    if r.any_ph(&["make a patch", "create a patch", "patch file of", "save a patch", "export a patch", "git format-patch", "make patch"]) {
        return g(G::MakePatch);
    }
    if r.any_ph(&["apply this patch", "apply the patch", "apply patch", "apply a patch", "git apply", "git am"]) {
        let file = super::router::after_colon(raw).filter(|f| !f.contains(' ') || f.starts_with('/')).or_else(|| tokens(raw).into_iter().find(|t| t.ends_with(".patch") || t.ends_with(".diff") || t.starts_with('/') || t.starts_with("~/")));
        return g(G::ApplyPatch(file.unwrap_or_default()));
    }
    None
}

fn route_setup(r: &Req) -> Option<Action> {
    if r.any_ph(&["ready for coding", "ready to code", "ready for programming", "ready for development", "developer setup", "dev setup", "check my setup", "coding setup", "set up for coding", "setup for coding", "check my dev", "check my developer", "development setup"]) && !r.any(&["install"]) {
        return Some(Action::DevReport);
    }
    if r.any_ph(&["install developer tools", "install the developer tools", "install command line tools", "install the command line tools", "install xcode command line tools", "install xcode tools", "xcode-select --install", "get developer tools", "install apple developer tools", "install dev tools"]) {
        return Some(Action::InstallDevTools);
    }
    if r.has("install") && !r.any(&["uninstall", "how", "npm", "pip"]) && r.w.len() <= 6 {
        // The tool is what comes after "install" ("brew install ffmpeg" is not
        // installing Homebrew).
        let at = r.w.iter().position(|w| w == "install").unwrap_or(0);
        let object: Vec<&str> = r.w[at + 1..].iter().map(String::as_str).filter(|w| !matches!(*w, "the" | "a" | "me" | "for" | "please")).collect();
        for (word, tool) in [("homebrew", "homebrew"), ("brew", "homebrew"), ("node", "node"), ("nodejs", "node"), ("node.js", "node"), ("python", "python"), ("python3", "python")] {
            if object.first() == Some(&word) {
                return Some(Action::Install(tool.into()));
            }
        }
    }
    if r.any_ph(&["test github access", "test my github access", "check github access", "test my github connection", "test github connection", "can i connect to github", "can i push to github", "can i push to my github", "do i have access to github", "does my ssh key work", "is my ssh key working", "check my ssh key", "test my ssh key", "ssh -t git@github.com", "does github know my key", "test ssh"]) {
        return Some(Action::TestGithub);
    }
    if r.any_ph(&["set up github access", "setup github access", "set up ssh", "ssh key", "ssh keys", "make an ssh key", "create an ssh key", "generate an ssh key", "new ssh key", "copy my ssh key", "show my ssh key", "my public key", "ssh-keygen"]) {
        return Some(Action::SshKey);
    }
    // Cleaning developer caches: specific targets first.
    if r.any(&["delete", "clear", "clean", "remove", "empty", "free", "wipe", "purge"]) {
        let target = if r.any_ph(&["derived data", "deriveddata", "xcode build", "xcode cache", "xcode caches"]) {
            Some(Clean::DerivedData)
        } else if r.any_ph(&["device support", "devicesupport"]) {
            Some(Clean::DeviceSupport)
        } else if r.any(&["simulator", "simulators", "simctl"]) {
            Some(Clean::Simulators)
        } else if r.ph("npm cache") || r.ph("npm caches") {
            Some(Clean::Npm)
        } else if r.ph("yarn cache") {
            Some(Clean::Yarn)
        } else if r.ph("pip cache") || r.ph("python cache") {
            Some(Clean::Pip)
        } else if r.ph("homebrew cache") || r.ph("brew cache") || r.ph("brew cleanup") || r.ph("homebrew downloads") {
            Some(Clean::Brew)
        } else if r.ph("gradle cache") || r.ph("gradle caches") {
            Some(Clean::Gradle)
        } else if r.ph("cocoapods cache") || r.ph("pods cache") {
            Some(Clean::Pods)
        } else if r.has("node_modules") || r.ph("node modules") {
            Some(Clean::NodeModules(name_after(&r.raw, &["in", "from", "of"], &["the", "my", "project", "folder", "called"]).filter(|n| !["this", "here"].contains(&n.to_lowercase().as_str()))))
        } else {
            None
        };
        if target.is_some() {
            return target.map(Action::DevClean);
        }
    }
    if r.any_ph(&["space from coding", "space used by coding", "developer space", "developer junk", "developer files", "dev space", "dev junk", "coding junk", "coding space", "clean developer", "clean up developer", "developer caches", "dev caches", "xcode is taking", "xcode taking", "node_modules taking", "node modules taking", "programming space", "space used by xcode", "space from xcode"]) || (r.any(&["node_modules", "xcode", "docker", "simulators"]) && r.any(&["space", "big", "gb", "storage", "size"])) {
        return Some(Action::DevSpace);
    }
    if r.has("project") && r.any_ph(&["where is my", "where's my", "wheres my", "find my", "lost my", "can't find my", "cannot find my", "lost project", "find project", "find the project", "where did my", "locate my", "list my projects", "show my projects", "all my projects", "where are my projects"]) || r.any_ph(&["list my projects", "show my projects", "where are my projects", "all my projects"]) {
        if r.any_ph(&["list my projects", "show my projects", "where are my projects", "all my projects"]) {
            return Some(Action::FindProject(None));
        }
        let name = name_after(&r.raw, &["called", "named"], &["the"]).or_else(|| name_after(&r.raw, &["project"], &["called", "named", "the", "folder"]).filter(|n| !["is", "folder", "went", "go"].contains(&n.to_lowercase().as_str())));
        return Some(Action::FindProject(name));
    }
    if r.any(&["create", "make", "start", "new", "set"]) && r.any(&["project", "project folder"]) && r.any(&["called", "named", "folder", "new", "create"]) && !r.any(&["git", "repo", "repository"]) && !r.any_ph(&["where is", "find"]) {
        if let Some(first) = name_after(&r.raw, &["called", "named"], &["the"]) {
            // "called Recipe Box": every word of the name, joined for a folder name.
            let words = tokens(&r.raw);
            let at = words.iter().position(|w| *w == first).unwrap_or(0);
            let name = words[at..].iter().map(|w| w.trim_matches(['"', '\'', '“', '”', '.', ','])).filter(|w| !w.is_empty()).take(5).collect::<Vec<_>>().join("-");
            return Some(Action::NewProject(if name.is_empty() { first } else { name }));
        }
        let words = tokens(&r.raw);
        if let Some(i) = words.iter().position(|w| w.eq_ignore_ascii_case("project")) {
            if let Some(n) = words.get(i + 1).filter(|w| !["folder", "for", "in", "here"].contains(&w.to_lowercase().as_str())) {
                return Some(Action::NewProject(n.clone()));
            }
        }
        return Some(Action::NewProject(String::new()));
    }
    None
}

fn route_shell(r: &Req) -> Option<Action> {
    if r.any_ph(&["terminal is stuck", "terminal is frozen", "terminal stuck", "terminal frozen", "stop the server", "stop my server", "stop the dev server", "stop my dev server", "terminal won't stop", "can't stop the server", "stuck in terminal", "stuck program", "stop a stuck program", "terminal isn't responding", "terminal not responding", "stuck in vim", "stuck in less", "quote>"]) {
        return Some(Action::Stuck);
    }
    if r.any(&["stop", "end", "kill", "quit"]) && r.any(&["program", "process", "pid", "task"]) {
        if let Some(pid) = r.w.iter().find_map(|w| w.parse::<u32>().ok()) {
            return Some(Action::StopProgram(pid));
        }
    }
    if r.any_ph(&["terminal shows errors", "terminal shows an error", "errors when it opens", "error when terminal opens", "errors when terminal opens", "fix my zshrc", "fix my zprofile", "broken zshrc", "zshrc is broken", "repair my shell", "repair shell profile", "repair my shell profile", "fix my shell profile", "shell profile", "zshrc errors", "zshrc error", "fix my terminal settings", "terminal settings are broken"]) && !r.any(&["undo", "restore"]) {
        return Some(Action::RepairProfile);
    }
    if r.any(&["zshrc", "zprofile", "bash_profile", "bashrc"]) && r.any(&["undo", "restore", "revert", "back"]) || r.any_ph(&["undo profile changes", "restore my shell profile", "undo my shell profile"]) {
        return Some(Action::UndoProfile);
    }
    if r.any_ph(&["list environment variables", "show environment variables", "what variables are set", "my environment variables", "show env", "list env", "env vars", "environment variables are set", "show my variables", "which variables are set"]) && !r.any(&["set", "save", "add"]) || r.any_ph(&["what variables are set", "which variables are set", "environment variables are set"]) {
        return Some(Action::ListEnv);
    }
    if r.any_ph(&["api key", "environment variable", "env variable", "env var", "my token", "access token", "secret key"]) && r.any(&["save", "set", "add", "store", "keep", "export", "put"]) {
        // "save my API key for my apps": no real name and value given, so ask for them.
        return match env_pair(&r.raw).filter(|(_, v)| r.raw.contains('=') || v.len() >= 8 || v.chars().any(|c| c.is_ascii_digit())) {
            Some((name, value)) => {
                let secret = looks_secret(&name) || r.any_ph(&["api key", "token", "secret", "password"]);
                Some(Action::SetEnv { name, value, secret })
            }
            None => Some(Action::SetEnv { name: String::new(), value: String::new(), secret: true }),
        };
    }
    if r.any_ph(&["chmod +x", "chmod x", "make it runnable", "make it executable", "make my script runnable", "make the script runnable", "make my script executable", "can't run my script", "cannot run my script", "script won't run"]) || (r.any(&["runnable", "executable"]) && r.any(&["make", "set"])) {
        let file = file_in(&r.raw).filter(|f| f != "+x");
        return Some(Action::MakeRunnable(file.unwrap_or_default()));
    }
    if r.has("npm") && (r.any(&["eacces", "permission", "permissions", "denied"]) || r.any_ph(&["install -g", "global install", "globally", "global permission", "global packages", "install g"])) && r.any(&["fix", "fails", "failed", "failing", "error", "doesn't", "won't", "can't", "eacces", "denied", "broken"]) {
        return Some(Action::NpmFix);
    }
    if r.any_ph(&["won't let me open", "will not let me open", "cannot be verified", "can't be verified", "unidentified developer", "quarantine", "blocked tool", "allow a blocked", "allow this tool", "allow this program", "is damaged and can't be opened", "can't be opened because", "macos blocked", "mac blocked", "gatekeeper blocked"]) {
        let target = super::router::after_colon(&r.raw).or_else(|| tokens(&r.raw).into_iter().find(|t| t.starts_with('/') || t.starts_with("~/") || fileish(t)));
        // With no file named and no developer wording, this is someone whose app won't
        // open: the plain guide (Apps › CantOpen) answers that, not this developer fix.
        if target.is_some() || r.any(&["quarantine", "tool", "script", "binary", "program", "command", "cli", "gatekeeper"]) {
            return Some(Action::Unquarantine(target.unwrap_or_default()));
        }
    }
    if r.any_ph(&["running from terminal", "started from terminal", "running in terminal", "background programs", "background processes", "launch agents", "launchagents", "running in the background from terminal", "what did i start in terminal", "programs from terminal"]) {
        return Some(Action::Background);
    }
    if r.any_ph(&["turn this into a script", "turn these into a script", "save this as a script", "save these commands", "save as a script", "make a script", "make this a script", "script i can rerun", "save commands as a script", "save this command"]) {
        let commands = super::router::after_colon(&r.raw).unwrap_or_default();
        let name = name_after(r.raw.split(':').next().unwrap_or(""), &["called", "named"], &["the"]).unwrap_or_else(|| "my-script".into());
        return Some(Action::SaveScript { name, commands });
    }
    if r.any_ph(&["command i ran", "command that i ran", "commands i ran", "shell history", "terminal history", "command history", "zsh history", "what was that command", "search my history", "search history for", "history for", "zsh_history"]) && !r.any(&["git", "file", "browser", "safari", "chrome"]) {
        let term = super::router::quoted(&r.raw).or_else(|| name_after(&r.raw, &["for", "with", "containing", "about", "mentioning"], &["the", "a", "command"]));
        return Some(Action::SearchHistory { term, yesterday: r.has("yesterday") });
    }
    let shell_word = ["zsh", "bash", "fish"].iter().find(|s| r.has(s)).map(|s| s.to_string());
    if let Some(sh) = shell_word {
        if r.any_ph(&["default shell", "my shell", "login shell", "switch to", "change to", "use", "chsh", "as my shell"]) && !r.any(&["error", "errors", "explain", "what"]) {
            return Some(Action::SwitchShell(sh));
        }
    }
    None
}

// =====================================================================
// start: previews for ⚠️ / 🌐 / 🔐 actions
// =====================================================================

/// First step: run read-only and reversible actions; return Outcome::Confirm for
/// ⚠️ (deletes/changes data), 🌐 (internet) and 🔐 (admin) actions.
/// True when the URL's host is localhost or 127.0.0.1 exactly.
fn is_local_url(url: &str) -> bool {
    let rest = url.strip_prefix("http://").or_else(|| url.strip_prefix("https://")).unwrap_or(url);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') {
        return false;
    }
    let host = authority.rsplit_once(':').map(|(h, port)| if port.chars().all(|c| c.is_ascii_digit()) { h } else { authority }).unwrap_or(authority);
    matches!(host.to_lowercase().as_str(), "localhost" | "127.0.0.1" | "[::1]")
}

pub fn start(a: Action, ctx: &Context) -> Result<Outcome, String> {
    match a {
        Action::StopProgram(pid) => {
            let (user, cmd) = process_info(pid)?;
            if user != user_name() || pid < 200 {
                return Err(format!("Process {pid} ({cmd}) belongs to macOS or another user, so OSBox won't stop it."));
            }
            confirm(format!("Stop this program?\n  {pid}  {cmd}\nOSBox asks it to quit; if it hasn't stopped after 3 seconds, OSBox ends it. Unsaved work in it is lost. This can't be undone, but you can start it again."), Action::StopProgram(pid))
        }
        Action::RepairProfile => repair_profile_preview(),
        Action::UndoProfile => {
            let (index, entry) = last_profile_change()?.ok_or("OSBox hasn't changed your shell settings files (~/.zshrc, ~/.zprofile), so there's nothing to restore.")?;
            let path = entry["undo"]["path"].as_str().unwrap_or("").to_string();
            let _ = index;
            confirm(format!("Put {} back to how it was before OSBox's change on {}?\n  Change: {}", files::pretty(Path::new(&path)), files::when(entry["time"].as_u64().unwrap_or(0)), entry["text"].as_str().unwrap_or("")), Action::UndoProfile)
        }
        Action::SetEnv { name, value, secret } => {
            if name.is_empty() || value.is_empty() {
                return Err("Tell me the name and value, like: save my api key: OPENAI_API_KEY=sk-…\n(Names use capital letters, numbers and _.)".into());
            }
            let text = if secret {
                format!("Save {name} for programs you start from Terminal?\n\nBecause it looks like a secret, OSBox stores the value in your login Keychain (encrypted), not as plain text. It adds this line to ~/.zshrc so new Terminal windows can read it:\n  export {name}=\"$(security find-generic-password -a \"$USER\" -s {name} -w 2>/dev/null)\"\n\nOSBox backs up ~/.zshrc first; “undo” removes the line and the Keychain item.")
            } else {
                format!("Add this line to ~/.zshrc so programs started from Terminal see it?\n  export {name}={}\nOSBox backs up ~/.zshrc first; “undo” puts it back.", crate::native::quote(&value))
            };
            confirm(text, Action::SetEnv { name, value, secret })
        }
        Action::NpmFix => npm_fix_preview(),
        Action::Unquarantine(target) => unquarantine_preview(&target, ctx),
        Action::SaveScript { name, commands } => {
            // A saved script runs with a double-click, so check it like "run this".
            let (level, check) = shell::verdict(&commands);
            if level >= 3 {
                return done(format!("{check}\n\nOSBox won't save this as a script."), "Risk check refused the commands.");
            }
            if commands.trim().is_empty() {
                return Err("Put the commands after a colon, like: turn this into a script: npm install && npm run dev".into());
            }
            let path = script_path(&name, ctx)?;
            confirm(format!("Create {} with these commands? Double-click it in Finder to run them again in Terminal.\n\n{}", files::pretty(&path), indent(&script_text(&working_folder(ctx), &commands))), Action::SaveScript { name, commands })
        }
        Action::SwitchShell(sh) => {
            let target = format!("/bin/{sh}");
            if !Path::new(&target).exists() {
                return Err(format!("{sh} isn't installed in /bin. macOS includes zsh and bash."));
            }
            let current = current_shell();
            if current == target {
                return done(format!("Your shell is already {sh}."), "dscl UserShell");
            }
            confirm(format!("Change your default shell from {current} to {target}? macOS asks for your password. New Terminal windows use it; your settings file becomes {}. “undo” switches back.", if sh == "bash" { "~/.bash_profile" } else { "~/.zshrc" }), Action::SwitchShell(sh))
        }
        Action::InstallDevTools => {
            if developer_tools() {
                return done(format!("Apple's developer tools are already installed ({}). Git, python3 and make are ready.", mac::cmd("/usr/bin/xcode-select", &["-p"]).unwrap_or_default()), "xcode-select -p");
            }
            confirm("Install Apple's Command Line Developer Tools (git, python3, make, compilers)? macOS shows Apple's own install window and downloads about 1 GB from Apple. It takes 5–20 minutes.", Action::InstallDevTools)
        }
        Action::Install(tool) => install_preview(&tool),
        Action::SshKey => ssh_preview(),
        Action::TestGithub => confirm("Test your GitHub connection? This contacts github.com over SSH (internet). Nothing is uploaded; GitHub only says whether it knows your key.", Action::TestGithub),
        Action::DevClean(target) => clean_preview(target, ctx),
        Action::NewProject(name) => {
            let path = project_path(&name, ctx)?;
            run(Action::NewProject(path.display().to_string()), ctx)
        }
        Action::PortFree(port) => port_free_preview(port),
        Action::HttpTest(url) => {
            // Only a URL whose host really is this Mac skips the internet preview
            // (not one that merely mentions "://localhost" somewhere, or uses a
            // user@host trick like http://localhost@example.com).
            if is_local_url(&url) {
                return run(Action::HttpTest(url), ctx);
            }
            confirm(format!("Send a GET request to {url}? This uses the internet and shows the answer (status, headers and the start of the body). Nothing else is sent."), Action::HttpTest(url))
        }
        Action::CertCheck(host) => confirm(format!("Check the security certificate of {host}? This connects to {host}:443 over the internet; nothing is sent besides the connection."), Action::CertCheck(host)),
        Action::RestoreSettings(topic) => {
            let (_, entry) = settings_entry(&topic)?.ok_or_else(|| format!("OSBox hasn't changed any {topic} settings that it can put back. Say “what did you change” to see the journal."))?;
            let admin = if entry["undo"]["admin"] == true { " macOS will ask for your password." } else { "" };
            confirm(format!("Put this back the way it was before?\n  {} — {}{admin}", files::when(entry["time"].as_u64().unwrap_or(0)), entry["text"].as_str().unwrap_or("")), Action::RestoreSettings(topic))
        }
        Action::Git(g) => git_start(g, ctx),
        other => run(other, ctx),
    }
}

/// Runs the action (after Apply when start asked for confirmation).
pub fn run(a: Action, ctx: &Context) -> Result<Outcome, String> {
    match a {
        Action::Stuck => stuck(),
        Action::StopProgram(pid) => stop_program(pid),
        Action::RepairProfile => repair_profile_preview(),
        Action::CommentOut { file, line } => comment_out(&file, line),
        Action::UndoProfile => undo_profile(),
        Action::SetEnv { name, value, secret } => set_env(&name, &value, secret),
        Action::ListEnv => list_env(),
        Action::MakeRunnable(file) => make_runnable(&file, ctx),
        Action::NpmFix => npm_fix(),
        Action::Unquarantine(target) => unquarantine(&target, ctx),
        Action::Background => background(),
        Action::SaveScript { name, commands } => save_script(&name, &commands, ctx),
        Action::SearchHistory { term, yesterday } => search_history(term.as_deref(), yesterday),
        Action::SwitchShell(sh) => switch_shell(&sh),
        Action::DevReport => dev_report(),
        Action::InstallDevTools => {
            mac::cmd("/usr/bin/xcode-select", &["--install"]).map_err(|e| if e.contains("already installed") { "The developer tools are already installed.".to_string() } else { e })?;
            journal::record("devtools", "Started installing Apple's developer tools", Value::Null)?;
            done("Apple's installer window is open. Click Install and accept the license; it takes 5–20 minutes. When it finishes, say “is my mac ready for coding” to check.", "xcode-select --install")
        }
        Action::Install(tool) => install(&tool),
        Action::SshKey => ssh_key(),
        Action::TestGithub => test_github(),
        Action::DevSpace => dev_space(ctx),
        Action::DevClean(target) => dev_clean(target, ctx),
        Action::FindProject(name) => find_project(name.as_deref()),
        Action::NewProject(path) => new_project(&path, ctx),
        Action::PortWho(port) => port_who(port),
        Action::PortFree(port) => port_free(port),
        Action::OpenLocal(port) => open_local(port),
        Action::Phone(port) => reach(port, true),
        Action::Reachable(port) => reach(port, false),
        Action::HttpTest(url) => http_test(&url),
        Action::CertCheck(host) => cert_check(&host),
        Action::HistoryToday => history_today(),
        Action::Repeat => repeat(),
        Action::WhyNot(topic) => done(why_not(&topic), "Built-in explanations."),
        Action::RestoreSettings(topic) => restore_settings(&topic),
        Action::Git(g) => git_run(g, ctx),
    }
}

/// The phrase to type for this action, used to answer "how do I …".
pub fn say_it(a: &Action) -> Option<String> {
    Some(match a {
        Action::Stuck => "my terminal is stuck".into(),
        Action::StopProgram(pid) => format!("stop program {pid}"),
        Action::RepairProfile | Action::CommentOut { .. } => "fix my zshrc".into(),
        Action::UndoProfile => "undo what I changed in zshrc".into(),
        Action::SetEnv { .. } => "save my api key: NAME=value".into(),
        Action::ListEnv => "list environment variables".into(),
        Action::MakeRunnable(f) if !f.is_empty() => format!("make {f} runnable"),
        Action::MakeRunnable(_) => "make my-script.sh runnable".into(),
        Action::NpmFix => "fix npm global permission".into(),
        Action::Unquarantine(_) => "allow this tool: <path to the tool>".into(),
        Action::Background => "what's running from terminal".into(),
        Action::SaveScript { .. } => "turn this into a script: <commands>".into(),
        Action::SearchHistory { .. } => "search my command history for <word>".into(),
        Action::SwitchShell(sh) => format!("use {sh} as my shell"),
        Action::DevReport => "is my mac ready for coding".into(),
        Action::InstallDevTools => "install developer tools".into(),
        Action::Install(t) => format!("install {t}"),
        Action::SshKey => "set up github access".into(),
        Action::TestGithub => "test github access".into(),
        Action::DevSpace => "what's using space from coding".into(),
        Action::DevClean(_) => "clean developer space".into(),
        Action::FindProject(Some(n)) => format!("where is my project called {n}"),
        Action::FindProject(None) => "list my projects".into(),
        Action::NewProject(n) => format!("create a project called {}", if n.is_empty() { "MyApp" } else { n }),
        Action::PortWho(p) => format!("what's on port {p}"),
        Action::PortFree(p) => format!("free port {p}"),
        Action::OpenLocal(_) => "open my app in the browser".into(),
        Action::Phone(_) => "test my app on my iphone".into(),
        Action::Reachable(_) => "can other devices reach port 3000".into(),
        Action::HttpTest(_) => "call this api: https://…".into(),
        Action::CertCheck(h) => format!("is {h}'s ssl valid"),
        Action::HistoryToday => "show what you did today".into(),
        Action::Repeat => "do that again".into(),
        Action::WhyNot(_) => "why can't you …".into(),
        Action::RestoreSettings(t) => format!("put my {t} settings back"),
        Action::Git(g) => git_say(g)?,
    })
}

fn git_say(g: &G) -> Option<String> {
    Some(match g {
        G::DefaultBranch(b) => format!("new projects should use {b}"),
        G::Editor(_) => "don't open vim for commit messages".into(),
        G::Keychain => "stop asking for my github password".into(),
        G::IgnoreJunk => "stop committing DS_Store".into(),
        G::PullMode(true) => "pull should rebase".into(),
        G::PullMode(false) => "pull should merge".into(),
        G::LineEndings => "fix line ending warnings".into(),
        G::Alias(a, c) => format!("make git {a} mean {c}"),
        G::SignCommits => "sign my commits".into(),
        G::Clone { .. } => "clone <address>".into(),
        G::IsRepo => "is this folder using git".into(),
        G::ShowCommit(_) => "show commit <id>".into(),
        G::FileHistory(f) => format!("history of {f}"),
        G::Blame { file, .. } => format!("who wrote line 10 of {file}"),
        G::Compare { .. } => "compare main and my branch".into(),
        G::Fetch => "am I up to date with github".into(),
        G::SearchCode(t) => format!("find where \"{t}\" appears in the code"),
        G::WhyIgnored(f) => format!("why isn't {f} showing up"),
        G::OldVersion { file, .. } => format!("show {file} as it was last week"),
        G::Contributors => "who works on this project".into(),
        G::Describe => "what version is this".into(),
        G::RepoSize => "why is my repo so big".into(),
        G::Stage(_) => "only include these files: a.js b.js".into(),
        G::Unstage(_) => "unstage <file>".into(),
        G::Reword(_) => "change my commit message to \"new message\"".into(),
        G::AmendAdd(_) => "I forgot to add <file> to my commit".into(),
        G::Untrack(f) => format!("stop tracking {f}"),
        G::Move(a, b) => format!("rename {a} to {b} in git"),
        G::Remove(f) => format!("remove {f} from the project"),
        G::Revert(_) => "revert commit <id>".into(),
        G::RestoreDeleted(_) => "I deleted <file>, get it back".into(),
        G::Reflog => "I lost my commits".into(),
        G::RecoverAt(s) => format!("recover commit {s}"),
        G::Clean => "delete files git doesn't know about".into(),
        G::Squash(n, _) => format!("combine my last {} commits", (*n).max(2)),
        G::RemoveSecret(_) => "I committed my api key".into(),
        G::CherryPick(_) => "cherry-pick <commit id>".into(),
        G::Bisect(_) => "when did this stop working".into(),
        G::RenameBranch { to, .. } => format!("rename this branch to {to}"),
        G::DeleteBranch(b) => format!("delete the {b} branch"),
        G::Detached => "git says detached HEAD".into(),
        G::CleanMerged => "delete merged branches".into(),
        G::WorktreeAdd(_) => "open <branch> in a second folder".into(),
        G::WorktreeList => "list worktrees".into(),
        G::WorktreeRemove(_) => "remove worktree <name>".into(),
        G::Merge { branch, .. } => format!("merge {branch}"),
        G::UpdateFrom(_) => "bring main's changes into my branch".into(),
        G::Keep { mine: true, .. } => "keep my version of <file>".into(),
        G::Keep { mine: false, .. } => "keep their version of <file>".into(),
        G::Continue => "I fixed the conflicts, continue".into(),
        G::FixRejected => "my push was rejected".into(),
        G::ForcePush => "force push".into(),
        G::RemoteAdd(_) => "link this project to <github address>".into(),
        G::RemoteSet(_) => "change the github url to <address>".into(),
        G::Protocol(_) => "use ssh for github".into(),
        G::RemoteRemove(_) => "disconnect from github".into(),
        G::SyncFork(_) => "sync my fork".into(),
        G::DeleteRemoteBranch(b) => format!("delete the {b} branch on github"),
        G::StashShow(_) => "what's in the stash".into(),
        G::StashDrop(_) => "delete the stash".into(),
        G::Tag { name, .. } => format!("tag this as {name}"),
        G::Tags => "show tags".into(),
        G::PushTags(_) => "upload my tags".into(),
        G::DeleteTag { name, .. } => format!("delete tag {name}"),
        G::Zip(_) => "zip up v1.0".into(),
        G::Submodules => "download the submodules".into(),
        G::Lfs(_) => "set up big file storage for *.psd".into(),
        G::Fsck => "is my repo corrupted".into(),
        G::Tidy => "make git faster".into(),
        G::Purge(f) => format!("remove {f} from history"),
        G::Hooks => "git hooks".into(),
        G::Sparse(_) => "only download the docs folder".into(),
        G::SparseOff => "show all folders again".into(),
        G::MakePatch => "make a patch".into(),
        G::ApplyPatch(_) => "apply this patch: <file>".into(),
    })
}

// =====================================================================
// 28.1 Commands and the shell
// =====================================================================

fn process_info(pid: u32) -> Result<(String, String), String> {
    let out = mac::cmd("/bin/ps", &["-p", &pid.to_string(), "-o", "user=,args="]).map_err(|_| format!("No program with number {pid} is running."))?;
    let line = out.trim();
    let (user, args) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    if user.is_empty() {
        return Err(format!("No program with number {pid} is running."));
    }
    Ok((user.to_string(), args.trim().chars().take(140).collect()))
}

/// (pid, tty, elapsed, command) for the user's processes attached to a Terminal window.
fn terminal_processes() -> Vec<(u32, String, String, String)> {
    let me = uid().to_string();
    let out = mac::cmd("/bin/ps", &["-U", &me, "-o", "pid=,tty=,etime=,args="]).unwrap_or_default();
    let mut list = vec![];
    for line in out.lines() {
        let mut parts = line.split_whitespace();
        let (Some(pid), Some(tty), Some(etime)) = (parts.next(), parts.next(), parts.next()) else { continue };
        let args: String = parts.collect::<Vec<_>>().join(" ");
        if tty == "??" || tty.is_empty() {
            continue;
        }
        let name = args.split_whitespace().next().unwrap_or("").rsplit('/').next().unwrap_or("").trim_start_matches('-');
        if ["zsh", "bash", "sh", "login", "fish", "ps", "tmux", "screen"].contains(&name) {
            continue;
        }
        if let Ok(pid) = pid.parse() {
            list.push((pid, tty.to_string(), etime.to_string(), args.chars().take(110).collect()));
        }
    }
    list
}

fn stuck() -> Result<Outcome, String> {
    let list = terminal_processes();
    let mut text = String::from("How to get unstuck in Terminal:\n  • A server or program keeps running: press Control-C.\n  • Text viewer (a “:” or “(END)” at the bottom, e.g. git log): press q.\n  • vim (git's message editor): press Esc, type :q! and press Return (or :wq to save).\n  • nano: press Control-X.\n  • A “quote>” or “dquote>” prompt: a quote is open; press Control-C and retype the command.\n");
    if list.is_empty() {
        text.push_str("\nNo programs are running from Terminal windows right now.");
    } else {
        text.push_str("\nPrograms running from Terminal windows:\n");
        for (pid, tty, etime, args) in list.iter().take(25) {
            text.push_str(&format!("  {pid:>6}  {tty:<8} running {etime:<12} {args}\n"));
        }
        text.push_str("\nTo end one, say “stop program <number>”, e.g. “stop program ");
        text.push_str(&format!("{}”.", list[0].0));
    }
    done(text, "ps -U <you> -o pid,tty,etime,args (tty ≠ ??)")
}

fn alive(pid: u32) -> bool {
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

fn stop_program(pid: u32) -> Result<Outcome, String> {
    let (user, cmd) = process_info(pid)?;
    if user != user_name() || pid < 200 {
        return Err(format!("Process {pid} ({cmd}) isn't yours, so OSBox won't stop it."));
    }
    mac::cmd("/bin/kill", &["-TERM", &pid.to_string()])?;
    for _ in 0..30 {
        if !alive(pid) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let mut how = "asked it to quit";
    if alive(pid) {
        mac::cmd("/bin/kill", &["-KILL", &pid.to_string()])?;
        std::thread::sleep(Duration::from_millis(300));
        how = "it didn't quit, so OSBox ended it";
    }
    journal::record("process", &format!("Stopped program {pid} ({cmd})"), Value::Null)?;
    if alive(pid) {
        return Err(format!("{cmd} ({pid}) is still running. It may be stuck in the system; restarting the Mac will end it."));
    }
    done(format!("Stopped {cmd} ({how}). Start it again from Terminal when you need it."), format!("kill -TERM {pid}"))
}

const PROFILES: &[&str] = &[".zshenv", ".zprofile", ".zshrc", ".zlogin"];

fn repair_profile_preview() -> Result<Outcome, String> {
    let home = files::home();
    // 1. Syntax check each file without running it.
    for name in PROFILES {
        let path = home.join(name);
        if !path.exists() {
            continue;
        }
        let out = process::run(Command::new("/bin/zsh").arg("-n").arg(&path), Duration::from_secs(10), 16384)?;
        if out.code != Some(0) {
            let msg = out.stderr.trim().to_string();
            let line = msg.split(':').nth(1).and_then(|n| n.trim().parse::<usize>().ok());
            if let Some(line) = line {
                return offer_comment(&path, line, &msg);
            }
            return done(format!("{} has a mistake that stops it from loading:\n  {msg}\nOpen it with: open -e {}", files::pretty(&path), path.display()), "zsh -n");
        }
    }
    // 2. Trial start of a login shell, like opening a Terminal window.
    let out = process::run(
        Command::new("/bin/zsh").args(["-l", "-i", "-c", "exit"]).current_dir(&home).env("TERM", "dumb").env_remove("TERM_PROGRAM"),
        Duration::from_secs(20),
        65536,
    )?;
    let errors: Vec<&str> = out.stderr.lines().filter(|l| !l.contains("no job control") && !l.trim().is_empty()).collect();
    if errors.is_empty() {
        return done("Your shell settings load without errors (checked ~/.zshenv, ~/.zprofile, ~/.zshrc, ~/.zlogin). If Terminal still shows a message, paste it after “what does this error mean:”.", "zsh -n; zsh -l -i -c exit");
    }
    if let Some((path, line, msg)) = profile_error(&errors.join("\n")) {
        return offer_comment(&path, line, &msg);
    }
    done(format!("Terminal prints these messages when it starts, but OSBox can't tell which line causes them:\n{}\n\nPaste one after “what does this error mean:” for help.", indent(&errors.join("\n"))), "zsh -l -i -c exit")
}

fn offer_comment(path: &Path, line: usize, msg: &str) -> Result<Outcome, String> {
    let content = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let text = content.lines().nth(line.saturating_sub(1)).unwrap_or("").to_string();
    if text.trim().is_empty() || text.trim_start().starts_with('#') {
        return done(format!("{} line {line} causes: {msg}\nThat line is empty or already a comment, so the real problem is nearby. Open the file with: open -e {}", files::pretty(path), path.display()), "zsh check");
    }
    confirm(
        format!("Found the problem in {} line {line}:\n  {}\nError: {msg}\n\nFix: turn that line into a comment (put # in front) so Terminal skips it. OSBox backs up the file first; “undo” puts it back.", files::pretty(path), text.trim()),
        Action::CommentOut { file: path.to_path_buf(), line },
    )
}

fn comment_out(file: &Path, line: usize) -> Result<Outcome, String> {
    let content = fs::read_to_string(file).map_err(|e| e.to_string())?;
    let backup = backup_file(file)?;
    let mut lines: Vec<String> = content.lines().map(str::to_string).collect();
    let i = line.checked_sub(1).filter(|i| *i < lines.len()).ok_or("That line no longer exists; the file changed. Ask again.")?;
    lines[i] = format!("# (turned off by OSBox) {}", lines[i]);
    let mut text = lines.join("\n");
    if content.ends_with('\n') {
        text.push('\n');
    }
    fs::write(file, text).map_err(|e| e.to_string())?;
    journal::record("profile", &format!("Turned off line {line} in {}", files::pretty(file)), json!({"kind": "file", "path": file, "backup": backup}))?;
    let check = process::run(Command::new("/bin/zsh").args(["-l", "-i", "-c", "exit"]).current_dir(files::home()).env("TERM", "dumb"), Duration::from_secs(20), 65536)
        .map(|o| o.stderr.lines().filter(|l| !l.contains("no job control") && !l.trim().is_empty()).count())
        .unwrap_or(0);
    done(
        if check == 0 {
            format!("Fixed: line {line} of {} is now a comment and Terminal starts without errors. Open a new Terminal window to use it. “undo” restores the file.", files::pretty(file))
        } else {
            format!("Turned off line {line} of {}, but Terminal still prints {check} message(s) when it starts. Say “fix my zshrc” again to find the next one. “undo” restores the file.", files::pretty(file))
        },
        "backup; comment out line; zsh -l -i -c exit",
    )
}

fn journal_path() -> Result<PathBuf, String> {
    if let Ok(custom) = std::env::var("OSBOX_JOURNAL") {
        return Ok(PathBuf::from(custom));
    }
    Ok(dirs::data_dir().ok_or("No Application Support folder")?.join("osbox").join("journal.jsonl"))
}

fn journal_entries() -> Result<Vec<Value>, String> {
    match fs::read_to_string(journal_path()?) {
        Ok(text) => Ok(text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(e.to_string()),
    }
}

fn last_profile_change() -> Result<Option<(usize, Value)>, String> {
    Ok(journal_entries()?.into_iter().enumerate().rev().find(|(_, e)| {
        e["undone"] != true && e["undo"]["kind"] == "file" && e["undo"]["path"].as_str().is_some_and(|p| PROFILES.iter().chain([".bash_profile", ".bashrc"].iter()).any(|n| p.ends_with(n)))
    }))
}

fn undo_profile() -> Result<Outcome, String> {
    let (index, entry) = last_profile_change()?.ok_or("There is no OSBox change to your shell settings to undo.")?;
    let msg = shell::restore_file(&entry["undo"])?;
    journal::mark_undone(index)?;
    journal::record("undo", &format!("Undid: {}", entry["text"].as_str().unwrap_or("")), Value::Null)?;
    done(format!("{msg} Open a new Terminal window to use it."), "Copied the OSBox backup back.")
}

fn set_env(name: &str, value: &str, secret: bool) -> Result<Outcome, String> {
    let rc = files::home().join(".zshrc");
    let backup = backup_file(&rc)?;
    let mut undo = vec![restore_step(&rc, &backup)];
    if secret {
        let user = user_name();
        mac::cmd("/usr/bin/security", &["add-generic-password", "-U", "-a", &user, "-s", name, "-l", &format!("{name} (saved by OSBox)"), "-w", value])
            .map_err(|e| format!("The Keychain didn't accept it: {e}"))?;
        let check = mac::cmd("/usr/bin/security", &["find-generic-password", "-a", &user, "-s", name, "-w"]).unwrap_or_default();
        if check != value {
            return Err("The Keychain didn't keep the value. Nothing was added to ~/.zshrc.".into());
        }
        append_line(&rc, &format!("\n# {name} (saved by OSBox; the value is in your Keychain)\nexport {name}=\"$(security find-generic-password -a \"$USER\" -s {name} -w 2>/dev/null)\""))?;
        undo.push(sv(&["/usr/bin/security", "delete-generic-password", "-a", &user, "-s", name]));
    } else {
        append_line(&rc, &format!("\n# Added by OSBox\nexport {name}={}", crate::native::quote(value)))?;
    }
    journal::record("profile", &format!("Saved {name} for Terminal programs{}", if secret { " (value in Keychain)" } else { "" }), steps(undo, false, "Removed the variable again."))?;
    let seen = login_shell(&format!("print -r -- ${{+{name}}}"), 20).map(|o| o.stdout.trim() == "1").unwrap_or(false);
    done(
        format!(
            "Saved {name}{}. {}Programs started from a NEW Terminal window can read it (old windows don't see it). Apps opened from the Dock don't read Terminal settings. “undo” removes it.",
            if secret { " in your Keychain" } else { "" },
            if seen { "Checked: a new Terminal sees it. " } else { "" }
        ),
        "security add-generic-password; appended export line to ~/.zshrc",
    )
}

fn list_env() -> Result<Outcome, String> {
    let out = login_shell("env", 20)?;
    let mut rows: Vec<String> = out
        .stdout
        .lines()
        .filter_map(|l| l.split_once('='))
        .filter(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !n.starts_with("__") && *n != "_")
        .map(|(n, v)| {
            let v = if n == "PATH" { "(say “show my path”)".to_string() } else { mask(n, v) };
            format!("  {n} = {}", v.chars().take(100).collect::<String>())
        })
        .collect();
    rows.sort();
    done(format!("Variables a new Terminal window has ({}). Secret-looking values are hidden:\n{}", rows.len(), rows.join("\n")), "env in a login shell; values masked")
}

fn make_runnable(file: &str, ctx: &Context) -> Result<Outcome, String> {
    if file.is_empty() {
        return Err("Tell me which file, like “make deploy.sh runnable”.".into());
    }
    let path = locate(file, ctx).ok_or_else(|| format!("I can't find {file} in {} or Downloads.", files::pretty(&working_folder(ctx))))?;
    let meta = fs::metadata(&path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err(format!("{} is a folder, not a script.", files::pretty(&path)));
    }
    if meta.uid() != uid() {
        return Err(format!("{} belongs to another user or to macOS, so OSBox won't change it.", files::pretty(&path)));
    }
    let mode = meta.permissions().mode() & 0o7777;
    if mode & 0o100 != 0 {
        return done(format!("{} can already be run. Run it with ./{} in its folder.", files::pretty(&path), path.file_name().unwrap_or_default().to_string_lossy()), "mode already has u+x");
    }
    let start = fs::read(&path).map(|b| b.starts_with(b"#!")).unwrap_or(false);
    let new_mode = mode | 0o100 | ((mode & 0o044) >> 2);
    fs::set_permissions(&path, fs::Permissions::from_mode(new_mode)).map_err(|e| e.to_string())?;
    let after = fs::metadata(&path).map(|m| m.permissions().mode() & 0o7777).unwrap_or(0);
    journal::record("file", &format!("Made {} runnable", files::pretty(&path)), steps(vec![sv(&["/bin/chmod", &format!("{mode:o}"), &path.display().to_string()])], false, "The file is back to not runnable."))?;
    let mut text = format!("{} can now be run (permissions {mode:o} → {after:o}). In Terminal, go to its folder and type ./{}", files::pretty(&path), path.file_name().unwrap_or_default().to_string_lossy());
    if !start {
        text.push_str("\nNote: it doesn't start with a #! line (like #!/bin/zsh), so Terminal may not know which program should run it.");
    }
    done(text, format!("chmod {new_mode:o}"))
}

fn npm_fix_preview() -> Result<Outcome, String> {
    let npm = tool_path("npm").ok_or("npm isn't installed (or Terminal can't find it). Say “install node” first.")?;
    let prefix = login_shell("npm config get prefix", 30).map(|o| o.stdout.trim().to_string()).unwrap_or_default();
    let home = files::home().display().to_string();
    if prefix.starts_with(&home) || prefix.starts_with("/opt/homebrew") || prefix.contains(".nvm/") {
        return done(format!("npm already installs global packages into {prefix}, which you own, so “npm install -g” shouldn't need sudo. If it still fails, paste the error after “what does this error mean:”."), format!("{npm} config get prefix"));
    }
    confirm(format!("npm installs global packages into {} (owned by macOS), so “npm install -g” fails with EACCES.\n\nFix without sudo:\n  1. make the folder ~/.npm-global\n  2. npm config set prefix ~/.npm-global (saved in ~/.npmrc)\n  3. add export PATH=\"$HOME/.npm-global/bin:$PATH\" to ~/.zprofile\nOSBox backs up ~/.npmrc and ~/.zprofile; “undo” restores both. Reinstall your global tools afterwards (e.g. npm install -g <tool>).", if prefix.is_empty() { "/usr/local".into() } else { prefix }), Action::NpmFix)
}

fn npm_fix() -> Result<Outcome, String> {
    let npm = tool_path("npm").ok_or("npm isn't installed.")?;
    let home = files::home();
    let dir = home.join(".npm-global");
    fs::create_dir_all(dir.join("bin")).map_err(|e| e.to_string())?;
    let npmrc = home.join(".npmrc");
    let zprofile = home.join(".zprofile");
    let b1 = backup_file(&npmrc)?;
    let b2 = backup_file(&zprofile)?;
    let out = process::run(Command::new(&npm).args(["config", "set", "prefix", &dir.display().to_string()]).env("PATH", format!("{}:/usr/bin:/bin", Path::new(&npm).parent().unwrap_or(Path::new("/usr/local/bin")).display())), Duration::from_secs(60), 16384)?;
    if out.code != Some(0) {
        return Err(format!("npm didn't accept the change:\n{}", out.stderr.trim()));
    }
    append_line(&zprofile, "\n# Added by OSBox: npm global packages without sudo\nexport PATH=\"$HOME/.npm-global/bin:$PATH\"")?;
    journal::record("profile", "Set npm's global folder to ~/.npm-global", steps(vec![restore_step(&npmrc, &b1), restore_step(&zprofile, &b2)], false, "npm's global folder is back to before."))?;
    let now_prefix = login_shell("npm config get prefix", 30).map(|o| o.stdout.trim().to_string()).unwrap_or_default();
    done(format!("Done. npm now installs global packages into {now_prefix}. Open a new Terminal window, then run npm install -g again (no sudo). “undo” puts it back."), "npm config set prefix ~/.npm-global; PATH line in ~/.zprofile")
}

fn unquarantine_target(target: &str, ctx: &Context) -> Result<PathBuf, String> {
    if target.trim().is_empty() {
        return Err("Tell me which program, like “allow this tool: ~/Downloads/mytool” or “allow this tool: Some App”.".into());
    }
    if let Some(p) = locate(target, ctx) {
        return Ok(p);
    }
    mac::find_app(target).ok_or_else(|| format!("I can't find “{target}”. Drag it into the request box, or type its full path."))
}

fn unquarantine_preview(target: &str, ctx: &Context) -> Result<Outcome, String> {
    let path = unquarantine_target(target, ctx)?;
    let p = path.display().to_string();
    let flag = mac::cmd("/usr/bin/xattr", &["-p", "com.apple.quarantine", &p]).ok();
    let sig = process::run(Command::new("/usr/bin/codesign").args(["-dv", "--verbose=2", &p]), Duration::from_secs(20), 16384).map(|o| o.stderr).unwrap_or_default();
    let authority: Vec<&str> = sig.lines().filter(|l| l.starts_with("Authority=") || l.starts_with("TeamIdentifier=")).collect();
    let signed = if sig.contains("not signed") || authority.is_empty() { "NOT signed by a known developer".to_string() } else { format!("signed: {}", authority.join(", ")) };
    let verdict = process::run(Command::new("/usr/sbin/spctl").args(["-a", "-vv", "-t", "exec", &p]), Duration::from_secs(20), 8192).map(|o| first_line(&o.stderr)).unwrap_or_default();
    let Some(flag) = flag else {
        return done(format!("{} isn't blocked by the download check (no quarantine mark).\n  {signed}\n  Gatekeeper: {verdict}\nIf macOS still refuses, open System Settings › Privacy & Security and click “Open Anyway” near the bottom.", files::pretty(&path)), "xattr -p com.apple.quarantine");
    };
    let from = flag.split(';').nth(2).filter(|s| !s.is_empty()).unwrap_or("unknown app");
    confirm(
        format!("{} was downloaded with {from} and macOS blocks it until you allow it.\n  {signed}\n  Gatekeeper says: {verdict}\n\nOnly continue if you trust where it came from. OSBox removes the download mark (xattr -d com.apple.quarantine) so it can open. “undo” puts the mark back.", files::pretty(&path)),
        Action::Unquarantine(p),
    )
}

fn unquarantine(target: &str, ctx: &Context) -> Result<Outcome, String> {
    let path = unquarantine_target(target, ctx)?;
    let p = path.display().to_string();
    let flag = mac::cmd("/usr/bin/xattr", &["-p", "com.apple.quarantine", &p]).ok();
    let args: Vec<&str> = if path.is_dir() { vec!["-dr", "com.apple.quarantine", &p] } else { vec!["-d", "com.apple.quarantine", &p] };
    mac::cmd("/usr/bin/xattr", &args).map_err(|e| {
        if e.contains("not permitted") {
            "macOS didn't let OSBox change this app. Open System Settings › Privacy & Security › App Management, turn on OSBox, then ask again.".to_string()
        } else {
            e
        }
    })?;
    let still = mac::cmd("/usr/bin/xattr", &["-p", "com.apple.quarantine", &p]).is_ok();
    if still {
        return Err("The download mark is still there. Try System Settings › Privacy & Security › “Open Anyway”.".into());
    }
    let undo = match flag {
        Some(f) => steps(vec![sv(&["/usr/bin/xattr", "-w", "com.apple.quarantine", &f, &p])], false, "The download mark is back; macOS will ask again before opening it."),
        None => Value::Null,
    };
    journal::record("file", &format!("Allowed {} to open (removed the download mark)", files::pretty(&path)), undo)?;
    done(format!("{} can open now. If macOS still asks once, click Open. “undo” blocks it again.", files::pretty(&path)), format!("xattr -d com.apple.quarantine {p}"))
}

fn background() -> Result<Outcome, String> {
    let mut text = String::new();
    let list = terminal_processes();
    if list.is_empty() {
        text.push_str("No programs are running from Terminal windows.\n");
    } else {
        text.push_str("Running from Terminal windows:\n");
        for (pid, tty, etime, args) in list.iter().take(25) {
            text.push_str(&format!("  {pid:>6}  {tty:<8} {etime:<12} {args}\n"));
        }
    }
    let agents = mac::cmd("/bin/launchctl", &["list"]).unwrap_or_default();
    let mut rows: Vec<String> = agents
        .lines()
        .skip(1)
        .filter_map(|l| {
            let cols: Vec<&str> = l.split('\t').collect();
            let label = *cols.get(2)?;
            if label.starts_with("com.apple.") || label.starts_with("application.") || label.contains(".apple.") {
                return None;
            }
            let state = if cols[0] != "-" { format!("running ({})", cols[0]) } else { "waiting".to_string() };
            Some(format!("  {label} — {state}"))
        })
        .collect();
    rows.sort();
    if !rows.is_empty() {
        text.push_str(&format!("\nBackground helpers started by launchd for you (not Apple's):\n{}\n", rows.iter().take(40).cloned().collect::<Vec<_>>().join("\n")));
    }
    let la = files::home().join("Library/LaunchAgents");
    if let Ok(entries) = fs::read_dir(&la) {
        let names: Vec<String> = entries.flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.ends_with(".plist")).collect();
        if !names.is_empty() {
            text.push_str(&format!("\nStart-up files in ~/Library/LaunchAgents:\n{}\n", names.iter().map(|n| format!("  {n}")).collect::<Vec<_>>().join("\n")));
        }
    }
    text.push_str("\nTo end a Terminal program, say “stop program <number>”.");
    done(text, "ps (tty ≠ ??); launchctl list; ls ~/Library/LaunchAgents")
}

fn script_path(name: &str, ctx: &Context) -> Result<PathBuf, String> {
    let clean: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || "-_ ".contains(*c)).collect();
    let clean = if clean.trim().is_empty() { "my-script".to_string() } else { clean.trim().to_string() };
    let dir = ctx.cwd.clone().unwrap_or_else(|| files::home().join("Desktop"));
    let path = dir.join(format!("{clean}.command"));
    if path.exists() {
        return Err(format!("{} already exists. Pick another name: “turn this into a script called other-name: …”.", files::pretty(&path)));
    }
    Ok(path)
}

fn script_text(folder: &Path, commands: &str) -> String {
    let body = commands.replace(" && ", " &&\n").replace("; ", "\n");
    format!("#!/bin/zsh\n# Made by OSBox. Double-click to run in Terminal.\ncd {} || exit 1\n{}\n", crate::native::quote(&folder.display().to_string()), body.trim())
}

fn save_script(name: &str, commands: &str, ctx: &Context) -> Result<Outcome, String> {
    let path = script_path(name, ctx)?;
    fs::write(&path, script_text(&working_folder(ctx), commands)).map_err(|e| e.to_string())?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    journal::record("file", &format!("Created script {}", files::pretty(&path)), json!({"kind": "file", "path": path, "backup": null}))?;
    let shown = mac::reveal(std::slice::from_ref(&path));
    done(format!("Saved {}{}. Double-click it in Finder to run the commands in Terminal (the first time, macOS may ask you to confirm). “undo” deletes it.", files::pretty(&path), if shown { " (selected in Finder)" } else { "" }), "wrote .command file; chmod 755")
}

fn search_history(term: Option<&str>, yesterday: bool) -> Result<Outcome, String> {
    let path = files::home().join(".zsh_history");
    let bytes = fs::read(&path).map_err(|_| "There's no Terminal history yet (~/.zsh_history is missing).".to_string())?;
    let text = String::from_utf8_lossy(&bytes);
    let mut entries: Vec<(Option<u64>, String)> = vec![];
    for line in text.lines() {
        if let Some(last) = entries.last_mut() {
            if last.1.ends_with('\\') {
                last.1.push('\n');
                last.1.push_str(line);
                continue;
            }
        }
        entries.push(history_entry(line));
    }
    let now = now();
    let found: Vec<&(Option<u64>, String)> = entries
        .iter()
        .filter(|(_, c)| term.is_none_or(|t| c.to_lowercase().contains(&t.to_lowercase())))
        .filter(|(ts, _)| !yesterday || ts.is_some_and(|t| now.saturating_sub(t) < 3 * 86400))
        .collect();
    if found.is_empty() {
        return done(format!("No commands in your Terminal history{}.", term.map(|t| format!(" contain “{t}”")).unwrap_or_default()), "read ~/.zsh_history");
    }
    let rows: Vec<String> = found.iter().rev().take(25).rev().map(|(ts, c)| format!("  {}  {}", ts.map(files::when).unwrap_or_else(|| "      ".into()), mask_command(c).chars().take(160).collect::<String>())).collect();
    done(format!("{}{}:\n{}\n\nTo run one again, say “run this: <command>”.", if term.is_some() { "Matching commands" } else { "Your latest commands" }, if found.len() > 25 { format!(" (newest 25 of {})", found.len()) } else { String::new() }, rows.join("\n")), "read ~/.zsh_history")
}

/// Hides secret values typed on a command line (export TOKEN=…).
fn mask_command(cmd: &str) -> String {
    cmd.split(' ')
        .map(|w| match w.split_once('=') {
            Some((n, v)) if looks_secret(n) && !v.is_empty() => format!("{n}=••••"),
            _ => w.to_string(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn current_shell() -> String {
    let user = user_name();
    mac::cmd("/usr/bin/dscl", &[".", "-read", &format!("/Users/{user}"), "UserShell"]).ok().and_then(|s| s.split_whitespace().nth(1).map(str::to_string)).unwrap_or_else(|| "/bin/zsh".into())
}

fn switch_shell(sh: &str) -> Result<Outcome, String> {
    let user = user_name();
    let before = current_shell();
    let target = format!("/bin/{sh}");
    if !mac::cmd("/bin/cat", &["/etc/shells"]).unwrap_or_default().lines().any(|l| l.trim() == target) {
        return Err(format!("{target} isn't in /etc/shells, so macOS won't accept it."));
    }
    mac::admin(&format!("/usr/bin/chsh -s {} {}", crate::native::quote(&target), crate::native::quote(&user)), &format!("OSBox wants to change your default shell to {sh}."))?;
    let after = current_shell();
    if after != target {
        return Err(format!("macOS still reports {after} as your shell."));
    }
    journal::record("shell", &format!("Changed default shell from {before} to {target}"), steps(vec![sv(&["/usr/bin/chsh", "-s", &before, &user])], true, "Your default shell is back."))?;
    done(format!("Your default shell is now {target}. Close Terminal windows and open a new one. “undo” switches back (asks for your password)."), format!("chsh -s {target} {user}"))
}

// =====================================================================
// 28.2 Developer setup
// =====================================================================

fn dev_report() -> Result<Outcome, String> {
    let mut lines = vec!["Is this Mac ready for coding?".to_string()];
    let mut todo = vec![];
    let tick = |ok: bool| if ok { "✅" } else { "❌" };
    let clt = developer_tools();
    lines.push(format!("{} Apple developer tools {}", tick(clt), if clt { mac::cmd("/usr/bin/xcode-select", &["-p"]).unwrap_or_default() } else { "missing".into() }));
    if !clt {
        todo.push("install developer tools");
    }
    let git_v = if clt { version_of("/usr/bin/git", &["--version"]) } else { None };
    lines.push(format!("{} git {}", tick(git_v.is_some()), git_v.unwrap_or_else(|| "missing".into())));
    let brew = brew_path();
    lines.push(format!("{} Homebrew {}", tick(brew.is_some()), brew.as_ref().and_then(|b| version_of(b, &["--version"])).unwrap_or_else(|| "not installed (optional)".into())));
    let found = login_shell("for t in node npm python3 claude code; do print -r -- \"$t=$(whence -p $t)\"; done", 20).map(|o| o.stdout).unwrap_or_default();
    for (tool, label, args) in [("node", "Node.js", "--version"), ("npm", "npm", "--version"), ("python3", "Python", "--version"), ("claude", "Claude Code", "--version"), ("code", "VS Code command", "--version")] {
        let path = found.lines().find_map(|l| l.strip_prefix(&format!("{tool}="))).unwrap_or("").trim().to_string();
        let usable = !path.is_empty() && !(path.starts_with("/usr/bin/") && !clt);
        let v = if usable { version_of(&path, &[args]) } else { None };
        lines.push(format!("{} {label} {}", tick(usable), if usable { v.unwrap_or(path) } else { "not found".into() }));
        if !usable && tool == "node" {
            todo.push("install node");
        }
    }
    let name = global_get("user.name");
    let email = global_get("user.email");
    let identity = name.is_some() && email.is_some();
    lines.push(format!("{} git identity {}", tick(identity), if identity { format!("{} <{}>", name.unwrap_or_default(), email.unwrap_or_default()) } else { "not set".into() }));
    if !identity {
        todo.push("set my git name to Your Name");
    }
    let ssh = ["id_ed25519.pub", "id_ecdsa.pub", "id_rsa.pub"].iter().map(|k| files::home().join(".ssh").join(k)).find(|p| p.exists());
    lines.push(format!("{} SSH key for GitHub {}", tick(ssh.is_some()), ssh.as_ref().map(|p| files::pretty(p)).unwrap_or_else(|| "none".into())));
    if ssh.is_none() {
        todo.push("set up github access");
    }
    if let Ok(df) = mac::cmd("/bin/df", &["-k", &files::home().display().to_string()]) {
        if let Some(avail) = df.lines().nth(1).and_then(|l| l.split_whitespace().nth(3)).and_then(|v| v.parse::<u64>().ok()) {
            let ok = avail * 1024 > 20_000_000_000;
            lines.push(format!("{} Free disk space {}", if ok { "✅" } else { "⚠️" }, files::size(avail * 1024)));
            if !ok {
                todo.push("what's using space from coding");
            }
        }
    }
    if !todo.is_empty() {
        lines.push(format!("\nNext steps — say:\n{}", todo.iter().map(|t| format!("  {t}")).collect::<Vec<_>>().join("\n")));
    } else {
        lines.push("\nAll set.".into());
    }
    done(lines.join("\n"), "xcode-select -p; versions via login shell; git config --global; ~/.ssh; df")
}

fn install_preview(tool: &str) -> Result<Outcome, String> {
    let installed = match tool {
        "homebrew" => brew_path(),
        "python" => tool_path("python3").filter(|p| !p.starts_with("/usr/bin/") || developer_tools()),
        t => tool_path(t),
    };
    if let Some(path) = installed {
        return done(format!("{tool} is already installed at {path}."), "whence -p");
    }
    let text = match (tool, brew_path()) {
        ("homebrew", _) => {
            if !developer_tools() {
                return Err("Homebrew needs Apple's developer tools first. Say “install developer tools”, wait for it to finish, then ask again.".into());
            }
            "Install Homebrew? OSBox downloads Homebrew's official installer package from github.com/Homebrew/brew (internet), checks that it's signed by a verified developer, and installs it with macOS's password prompt.".to_string()
        }
        (t, Some(_)) => format!("Install {t} with Homebrew (brew install {})? This downloads it from the internet; no password is needed.", if t == "python" { "python" } else { "node" }),
        ("node", None) => "Install Node.js (the current LTS version)? OSBox downloads the official installer from nodejs.org (internet), checks its signature, and installs it with macOS's password prompt.".to_string(),
        ("python", None) => {
            if developer_tools() {
                return done("python3 already comes with Apple's developer tools on this Mac. Use the command python3 (not python).", "xcode-select -p");
            }
            return Err("The easiest way to get Python is Apple's developer tools: say “install developer tools”. It includes python3.".into());
        }
        _ => return Err(format!("OSBox can install Homebrew, Node.js and Python. For {tool}, use its official website.")),
    };
    confirm(text, Action::Install(tool.into()))
}

fn download(url: &str, dest: &Path) -> Result<(), String> {
    let out = process::run(Command::new("/usr/bin/curl").args(["-fsSL", "--max-time", "600", "-o"]).arg(dest).arg(url), Duration::from_secs(620), 4096)?;
    if out.code != Some(0) {
        return Err(format!("The download failed: {}", out.stderr.trim()));
    }
    Ok(())
}

fn fetch_text(url: &str) -> Result<String, String> {
    let out = process::run(Command::new("/usr/bin/curl").args(["-fsSL", "--max-time", "30", url]), Duration::from_secs(40), 4_000_000)?;
    if out.code != Some(0) {
        return Err(format!("Couldn't reach {url}: {}", out.stderr.trim()));
    }
    Ok(out.stdout)
}

fn install_pkg(pkg: &Path, what: &str) -> Result<(), String> {
    let p = pkg.display().to_string();
    let sig = process::run(Command::new("/usr/sbin/pkgutil").args(["--check-signature", &p]), Duration::from_secs(30), 16384)?;
    if !sig.stdout.contains("Developer ID Installer") || !sig.stdout.contains("signed by a developer certificate issued by Apple") {
        return Err(format!("The downloaded {what} installer isn't signed by a verified developer, so OSBox didn't install it."));
    }
    // Copy into a fresh root-owned folder, check the signature again there and
    // install that copy, all as administrator: nothing running as the user can
    // swap the package between the check and the install.
    let script = format!(
        "d=$(/usr/bin/mktemp -d /private/var/tmp/osbox-pkg.XXXXXX) || exit 1; /bin/cp -- {} \"$d/i.pkg\" && /usr/sbin/pkgutil --check-signature \"$d/i.pkg\" | /usr/bin/grep -q 'Developer ID Installer' && /usr/sbin/installer -pkg \"$d/i.pkg\" -target /; s=$?; /bin/rm -rf \"$d\"; exit $s",
        crate::native::quote(&p)
    );
    mac::admin(&script, &format!("OSBox wants to install {what}."))?;
    Ok(())
}

fn install(tool: &str) -> Result<Outcome, String> {
    // Private (0700), randomly named download folder, removed when done.
    let tmp_dir = tempfile::Builder::new().prefix("osbox-install-").tempdir().map_err(|e| e.to_string())?;
    let tmp = tmp_dir.path().to_path_buf();
    let result = (|| -> Result<String, String> {
        if let (Some(brew), true) = (brew_path(), tool != "homebrew") {
            let formula = if tool == "python" { "python" } else { "node" };
            let out = process::run(Command::new(&brew).args(["install", formula]).env("HOMEBREW_NO_AUTO_UPDATE", "1").env("NONINTERACTIVE", "1"), Duration::from_secs(1800), 65536)?;
            if out.code != Some(0) {
                return Err(format!("brew install {formula} failed:\n{}", clip(out.stderr.trim(), 15)));
            }
            return Ok(format!("brew install {formula}"));
        }
        match tool {
            "homebrew" => {
                let json: Value = serde_json::from_str(&fetch_text("https://api.github.com/repos/Homebrew/brew/releases/latest")?).map_err(|e| e.to_string())?;
                let url = json["assets"].as_array().and_then(|a| a.iter().find_map(|x| x["browser_download_url"].as_str().filter(|u| u.ends_with(".pkg")))).ok_or("Couldn't find Homebrew's installer package.")?.to_string();
                let pkg = tmp.join("Homebrew.pkg");
                download(&url, &pkg)?;
                install_pkg(&pkg, "Homebrew")?;
                Ok(url)
            }
            "node" => {
                let list: Value = serde_json::from_str(&fetch_text("https://nodejs.org/dist/index.json")?).map_err(|e| e.to_string())?;
                let version = list.as_array().and_then(|a| a.iter().find(|v| v["lts"].is_string() && v["files"].as_array().is_some_and(|f| f.iter().any(|x| x == "osx-arm64-tar" || x == "osx-x64-pkg")))).and_then(|v| v["version"].as_str()).ok_or("Couldn't find the current Node.js LTS version.")?.to_string();
                if !version.starts_with('v') || !version[1..].chars().all(|c| c.is_ascii_digit() || c == '.') {
                    return Err("Unexpected Node.js version label.".into());
                }
                let url = format!("https://nodejs.org/dist/{version}/node-{version}.pkg");
                let pkg = tmp.join("node.pkg");
                download(&url, &pkg)?;
                install_pkg(&pkg, &format!("Node.js {version}"))?;
                Ok(url)
            }
            _ => Err("Nothing to install.".into()),
        }
    })();
    let _ = fs::remove_dir_all(&tmp);
    let how = result?;
    journal::record("install", &format!("Installed {tool}"), Value::Null)?;
    let check = match tool {
        "homebrew" => brew_path(),
        "python" => tool_path("python3"),
        t => tool_path(t),
    };
    let mut text = match &check {
        Some(p) => format!("Installed {tool}: {p}."),
        None => format!("The {tool} installer finished, but a new Terminal can't find it yet."),
    };
    if tool == "homebrew" {
        text.push_str(" If Terminal says “brew: command not found”, say “brew: command not found” and OSBox adds it to your PATH.");
    }
    text.push_str(" Open a new Terminal window to use it. To remove it later, use its own uninstall instructions.");
    done(text, how)
}

fn ssh_paths() -> (PathBuf, PathBuf) {
    let dir = files::home().join(".ssh");
    (dir.join("id_ed25519"), dir.join("id_ed25519.pub"))
}

fn existing_pub_key() -> Option<PathBuf> {
    ["id_ed25519.pub", "id_ecdsa.pub", "id_rsa.pub"].iter().map(|k| files::home().join(".ssh").join(k)).find(|p| p.exists())
}

fn copy_to_clipboard(text: &str) -> bool {
    let safe: String = text.chars().filter(|c| *c != '"' && *c != '\\' && *c != '\n').collect();
    mac::osa(&format!("set the clipboard to \"{safe}\"")).is_ok()
}

fn ssh_preview() -> Result<Outcome, String> {
    if let Some(pubkey) = existing_pub_key() {
        let key = fs::read_to_string(&pubkey).map_err(|e| e.to_string())?;
        let copied = copy_to_clipboard(key.trim());
        return done(
            format!("You already have an SSH key: {}\n{}\n\nAdd it to GitHub: github.com › Settings › SSH and GPG keys › New SSH key, paste, Save. Then say “test github access”.", files::pretty(&pubkey), if copied { "Its public part is copied to the clipboard." } else { "Public part:" }),
            "read existing public key; copied to clipboard",
        );
    }
    let email = global_get("user.email").unwrap_or_else(|| format!("{}@mac", user_name()));
    confirm(format!("Create an SSH key for GitHub?\n  ssh-keygen -t ed25519 -C {email} -f ~/.ssh/id_ed25519\nOSBox asks you to choose a passphrase that protects the key; macOS remembers it in your Keychain, so you won't have to type it again. The private part stays on this Mac in ~/.ssh; OSBox copies the public part to the clipboard for you to paste into GitHub. OSBox also adds a github.com entry to ~/.ssh/config so the Mac uses this key, and GitHub's published host key to ~/.ssh/known_hosts. “undo” moves the new key to OSBox's backup folder."), Action::SshKey)
}

fn ssh_key() -> Result<Outcome, String> {
    if existing_pub_key().is_some() {
        return ssh_preview();
    }
    let (key, pubkey) = ssh_paths();
    let dir = key.parent().unwrap().to_path_buf();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    let email = global_get("user.email").unwrap_or_else(|| format!("{}@mac", user_name()));
    // The passphrase is typed on a private terminal, never passed as an argument.
    let passphrase = super::storage::ask_new_password("your SSH key (a passphrase; macOS remembers it in your Keychain)")?;
    let key_text = key.display().to_string();
    mac::run_with_tty("/usr/bin/ssh-keygen", &["-q", "-t", "ed25519", "-C", &email, "-f", &key_text], &dir, &passphrase, "passphrase", 2, 60)
        .map_err(|e| format!("Couldn't create the key: {e}"))?;
    // Store the passphrase in the Keychain (and the agent) so it isn't asked again.
    let remembered = mac::run_with_tty("/usr/bin/ssh-add", &["--apple-use-keychain", &key_text], &dir, &passphrase, "passphrase", 1, 30).is_ok();
    let mut undo = vec![];
    let known = dir.join("known_hosts");
    let known_text = fs::read_to_string(&known).unwrap_or_default();
    if !known_text.lines().any(|l| l.split([' ', ',']).next().is_some_and(|h| h == "github.com" || h == "[github.com]:22")) {
        let backup = backup_file(&known)?;
        append_line(&known, GITHUB_HOST_KEY)?;
        let _ = fs::set_permissions(&known, fs::Permissions::from_mode(0o600));
        undo.push(restore_step(&known, &backup));
    }
    let config = dir.join("config");
    let existing = fs::read_to_string(&config).unwrap_or_default();
    let backup = backup_file(&config)?;
    if !existing.to_lowercase().contains("host github.com") {
        append_line(&config, "\n# Added by OSBox\nHost github.com\n  AddKeysToAgent yes\n  UseKeychain yes\n  IdentityFile ~/.ssh/id_ed25519")?;
        let _ = fs::set_permissions(&config, fs::Permissions::from_mode(0o600));
        undo.push(restore_step(&config, &backup));
    }
    let store = backups()?.join(format!("ssh-key-{}", now()));
    fs::create_dir_all(&store).map_err(|e| e.to_string())?;
    undo.push(sv(&["/bin/mv", &key.display().to_string(), &pubkey.display().to_string(), &store.display().to_string()]));
    journal::record("ssh", "Created SSH key ~/.ssh/id_ed25519", steps(undo, false, "Moved the new SSH key to OSBox's backup folder."))?;
    let public = fs::read_to_string(&pubkey).map_err(|e| e.to_string())?;
    let copied = copy_to_clipboard(public.trim());
    done(
        format!(
            "Created your SSH key (~/.ssh/id_ed25519), protected by your passphrase{}.{}\n\nNow add it to GitHub:\n  1. Open github.com › Settings › SSH and GPG keys › New SSH key\n  2. Paste, give it a name like “My Mac”, click Add\n  3. Say “test github access”\n\nPublic part (safe to share):\n  {}",
            if remembered { ", which macOS has saved in your Keychain" } else { "; the first time you push, Terminal asks for it once and macOS remembers it" },
            if copied { " Its public part is copied to the clipboard." } else { "" },
            public.trim()
        ),
        "ssh-keygen -t ed25519; ~/.ssh/config Host github.com",
    )
}

/// GitHub's published SSH host key (SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU),
/// pinned so OSBox never trusts whatever key a network presents first.
const GITHUB_HOST_KEY: &str = "github.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl";

fn github_known_hosts() -> Result<PathBuf, String> {
    let dir = dirs::data_dir().ok_or("No Application Support folder")?.join("osbox");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join("github_known_hosts");
    fs::write(&file, format!("{GITHUB_HOST_KEY}\n")).map_err(|e| e.to_string())?;
    Ok(file)
}

fn test_github() -> Result<Outcome, String> {
    let known = github_known_hosts()?;
    let known_opt = format!("UserKnownHostsFile={}", known.display());
    let out = process::run(
        Command::new("/usr/bin/ssh").args([
            "-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=15", "-o", "StrictHostKeyChecking=yes", "-o", &known_opt, "-o", "GlobalKnownHostsFile=/dev/null", "-o", "HostKeyAlgorithms=ssh-ed25519", "git@github.com",
        ]),
        Duration::from_secs(30),
        16384,
    )?;
    let msg = format!("{}{}", out.stdout, out.stderr);
    if let Some(i) = msg.find("Hi ") {
        let who = msg[i + 3..].split('!').next().unwrap_or("").to_string();
        journal::record("ssh", "Tested GitHub access", Value::Null)?;
        return done(format!("GitHub knows your key: you're signed in as {who}. Pushing over SSH works."), "ssh -T git@github.com");
    }
    let advice = if msg.contains("Host key verification failed") || msg.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") {
        "The server that answered isn't GitHub: its key doesn't match GitHub's published key. This network may be intercepting connections, so don't push from it; try another network."
    } else if msg.contains("Permission denied") {
        if existing_pub_key().is_none() { "This Mac has no SSH key. Say “set up github access”." } else { "GitHub doesn't know this Mac's key yet. Say “copy my ssh key” and add it on github.com › Settings › SSH and GPG keys." }
    } else if msg.contains("timed out") || msg.contains("Could not resolve") {
        "Couldn't reach github.com. Check the internet connection (some networks block SSH; then use HTTPS: say “use https for github”)."
    } else {
        "See the message above."
    };
    done(format!("GitHub access didn't work.\n  {}\n{advice}", first_line(&msg)), "ssh -T git@github.com")
}

fn dev_caches() -> Vec<(Clean, &'static str, PathBuf)> {
    let h = files::home();
    vec![
        (Clean::DerivedData, "Xcode build files (DerivedData)", h.join("Library/Developer/Xcode/DerivedData")),
        (Clean::DeviceSupport, "Xcode iPhone support files", h.join("Library/Developer/Xcode/iOS DeviceSupport")),
        (Clean::Simulators, "iOS Simulators", h.join("Library/Developer/CoreSimulator")),
        (Clean::Npm, "npm download cache", h.join(".npm/_cacache")),
        (Clean::Yarn, "Yarn cache", h.join("Library/Caches/Yarn")),
        (Clean::Pip, "pip cache", h.join("Library/Caches/pip")),
        (Clean::Brew, "Homebrew downloads", h.join("Library/Caches/Homebrew")),
        (Clean::Gradle, "Gradle cache", h.join(".gradle/caches")),
        (Clean::Pods, "CocoaPods cache", h.join("Library/Caches/CocoaPods")),
    ]
}

fn say_clean(c: &Clean) -> &'static str {
    match c {
        Clean::DerivedData => "delete derived data",
        Clean::DeviceSupport => "delete device support files",
        Clean::Simulators => "delete old simulators",
        Clean::Npm => "clear npm cache",
        Clean::Yarn => "clear yarn cache",
        Clean::Pip => "clear pip cache",
        Clean::Brew => "clear homebrew cache",
        Clean::Gradle => "clear gradle cache",
        Clean::Pods => "clear cocoapods cache",
        Clean::NodeModules(_) => "delete node_modules in <project>",
    }
}

/// node_modules folders under the home folder (skips Library and hidden folders).
fn find_dirs(root: &Path, max_depth: usize, budget: usize, mut want: impl FnMut(&Path) -> bool) -> Vec<PathBuf> {
    let mut found = vec![];
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    let mut seen = 0;
    while let Some((dir, depth)) = stack.pop() {
        seen += 1;
        if seen > budget {
            break;
        }
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if !ft.is_dir() {
                continue;
            }
            let name = e.file_name().to_string_lossy().to_string();
            let path = e.path();
            if want(&path) {
                found.push(path);
                continue;
            }
            if depth + 1 >= max_depth || name.starts_with('.') || ["Library", "node_modules", "Applications", "Pictures", "Music", "Movies", "venv", "build", "dist", "target", "Pods", "DerivedData"].contains(&name.as_str()) || name.ends_with(".app") || name.ends_with(".photoslibrary") {
                continue;
            }
            stack.push((path, depth + 1));
        }
    }
    found
}

fn dev_space(ctx: &Context) -> Result<Outcome, String> {
    let caches = dev_caches();
    let paths: Vec<PathBuf> = caches.iter().map(|c| c.2.clone()).collect();
    let sized = sizes(&paths);
    let mut rows: Vec<(u64, String)> = vec![];
    for (clean, label, path) in &caches {
        if let Some((_, b)) = sized.iter().find(|(p, _)| p == path) {
            if *b > 50_000_000 {
                rows.push((*b, format!("  {:>9}  {label} — say “{}”", files::size(*b), say_clean(clean))));
            }
        }
    }
    let docker = files::home().join("Library/Containers/com.docker.docker/Data");
    let archives = files::home().join("Library/Developer/Xcode/Archives");
    for (b, label) in sizes(&[docker, archives]).into_iter().map(|(p, b)| (b, p)) {
        if b > 50_000_000 {
            let note = if label.to_string_lossy().contains("docker") { "Docker (images and containers) — clean it in Docker Desktop › Troubleshoot, or with docker system prune" } else { "Xcode Archives (old app builds you uploaded) — delete old ones in Xcode › Window › Organizer" };
            rows.push((b, format!("  {:>9}  {note}", files::size(b))));
        }
    }
    let modules = find_dirs(&files::home(), 6, 40000, |p| p.file_name().is_some_and(|n| n == "node_modules"));
    let mut module_sizes = sizes(&modules);
    module_sizes.sort_by(|a, b| b.1.cmp(&a.1));
    let total_modules: u64 = module_sizes.iter().map(|m| m.1).sum();
    rows.sort_by(|a, b| b.0.cmp(&a.0));
    let mut text = String::from("Space used by coding tools (all of it is rebuilt or re-downloaded when needed):\n");
    if rows.is_empty() && module_sizes.is_empty() {
        text.push_str("  Nothing big found.\n");
    }
    for (_, r) in &rows {
        text.push_str(r);
        text.push('\n');
    }
    if !module_sizes.is_empty() {
        text.push_str(&format!("\nnode_modules folders: {} in {} projects (npm install brings them back). Largest:\n", files::size(total_modules), module_sizes.len()));
        for (p, b) in module_sizes.iter().take(8) {
            text.push_str(&format!("  {:>9}  {}\n", files::size(*b), files::pretty(p.parent().unwrap_or(p))));
        }
        text.push_str("Say “delete node_modules in <project name>”.\n");
    }
    let _ = ctx;
    done(text, "du -sk on developer cache folders; node_modules search under home (depth 6)")
}

fn clean_paths(target: &Clean, ctx: &Context) -> Result<Vec<PathBuf>, String> {
    Ok(match target {
        Clean::NodeModules(project) => {
            let root = match project {
                Some(name) => find_projects(Some(name)).into_iter().next().ok_or_else(|| format!("I can't find a project called {name}."))?,
                None => working_folder(ctx),
            };
            if root == files::home() {
                return Err("Tell me which project, like “delete node_modules in shop”, or open the project folder in Finder first.".into());
            }
            find_dirs(&root, 5, 20000, |p| p.file_name().is_some_and(|n| n == "node_modules"))
        }
        Clean::Simulators => vec![files::home().join("Library/Developer/CoreSimulator/Caches")],
        other => dev_caches().into_iter().filter(|c| &c.0 == other).map(|c| c.2).collect(),
    })
}

fn clean_preview(target: Clean, ctx: &Context) -> Result<Outcome, String> {
    let paths = clean_paths(&target, ctx)?;
    let sized = sizes(&paths);
    let total: u64 = sized.iter().map(|s| s.1).sum();
    if sized.is_empty() && target != Clean::Simulators {
        return done("Nothing to clean: that folder doesn't exist or is empty.", "du");
    }
    let list = sized.iter().take(15).map(|(p, b)| format!("  {:>9}  {}", files::size(*b), files::pretty(p))).collect::<Vec<_>>().join("\n");
    let extra = match &target {
        Clean::Simulators => "\nAlso removes simulators that no longer work with your Xcode (xcrun simctl delete unavailable). Working simulators stay.",
        Clean::NodeModules(_) => "\nRun npm install in the project to get them back.",
        _ => "\nIt's rebuilt or re-downloaded automatically when needed.",
    };
    confirm(format!("Permanently delete these (about {}) to free space?\n{list}{extra}\nThis can't be undone, but nothing personal is lost.", files::size(total)), Action::DevClean(target))
}

fn dev_clean(target: Clean, ctx: &Context) -> Result<Outcome, String> {
    let paths = clean_paths(&target, ctx)?;
    let before: u64 = sizes(&paths).iter().map(|s| s.1).sum();
    let home = files::home();
    let mut failed = vec![];
    for p in &paths {
        if !p.starts_with(&home) || p == &home || p.components().count() < 4 {
            continue;
        }
        let r = match &target {
            Clean::NodeModules(_) => fs::remove_dir_all(p),
            _ => fs::read_dir(p).map(|entries| {
                for e in entries.flatten() {
                    let path = e.path();
                    let _ = if path.is_dir() { fs::remove_dir_all(&path) } else { fs::remove_file(&path) };
                }
            }),
        };
        if r.is_err() {
            failed.push(files::pretty(p));
        }
    }
    if target == Clean::Simulators && developer_tools() {
        let _ = process::run(Command::new("/usr/bin/xcrun").args(["simctl", "delete", "unavailable"]), Duration::from_secs(120), 16384);
    }
    let after: u64 = sizes(&paths).iter().map(|s| s.1).sum();
    journal::record("devtools", &format!("Deleted developer files ({}) freeing {}", say_clean(&target), files::size(before.saturating_sub(after))), Value::Null)?;
    let mut text = format!("Freed about {}.", files::size(before.saturating_sub(after)));
    if !failed.is_empty() {
        text.push_str(&format!(" Some items couldn't be removed (an app may be using them): {}", failed.join(", ")));
    }
    done(text, "removed cache folder contents")
}

const MARKERS: &[&str] = &[".git", "package.json", "Cargo.toml", "pyproject.toml", "requirements.txt", "go.mod", "Gemfile", "pubspec.yaml", "Package.swift", "composer.json", "CLAUDE.md"];

fn is_project(p: &Path) -> bool {
    MARKERS.iter().any(|m| p.join(m).exists())
        || fs::read_dir(p).map(|es| es.flatten().any(|e| e.file_name().to_string_lossy().ends_with(".xcodeproj"))).unwrap_or(false)
}

fn find_projects(name: Option<&str>) -> Vec<PathBuf> {
    let needle = name.map(|n| n.to_lowercase());
    let mut found = find_dirs(&files::home(), 6, 60000, |p| {
        let matches = needle.as_ref().is_none_or(|n| p.file_name().is_some_and(|f| f.to_string_lossy().to_lowercase().contains(n.as_str())));
        matches && is_project(p)
    });
    let mtime = |p: &PathBuf| fs::metadata(p).and_then(|m| m.modified()).ok();
    found.sort_by(|a, b| {
        let exact = |p: &PathBuf| needle.as_ref().is_some_and(|n| p.file_name().is_some_and(|f| f.to_string_lossy().to_lowercase() == *n));
        exact(b).cmp(&exact(a)).then(mtime(b).cmp(&mtime(a)))
    });
    found
}

fn find_project(name: Option<&str>) -> Result<Outcome, String> {
    let found = find_projects(name);
    if found.is_empty() {
        return done(
            match name {
                Some(n) => format!("I couldn't find a project folder named like “{n}” in your home folder (I looked for folders with .git, package.json, an Xcode project and similar). It may be in iCloud Drive or on another drive, or named differently: say “list my projects”."),
                None => "I couldn't find any project folders in your home folder.".into(),
            },
            "searched home (depth 6) for project markers",
        );
    }
    let rows: Vec<String> = found
        .iter()
        .take(20)
        .map(|p| {
            let kind = if p.join(".git").exists() { "git" } else { "" };
            let modified = fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| files::when(d.as_secs())).unwrap_or_default();
            format!("  {}  {}{}", files::pretty(p), modified, if kind.is_empty() { String::new() } else { format!(" · {kind}") })
        })
        .collect();
    if found.len() == 1 {
        let _ = mac::cmd("/usr/bin/open", &["-R", &found[0].display().to_string()]);
    }
    done(
        format!("{}:\n{}{}\n\nTo work on one, open it in Finder or say “Working folder: <path>”.", if name.is_some() { "Found" } else { "Your projects (newest first)" }, rows.join("\n"), if found.len() == 1 { "\nShown in Finder." } else { "" }),
        "searched home (depth 6) for .git/package.json/*.xcodeproj…",
    )
}

fn project_path(name: &str, ctx: &Context) -> Result<PathBuf, String> {
    if name.is_empty() {
        return Err("Give the project a name, like “create a project called MyApp”.".into());
    }
    if !name.chars().all(|c| c.is_alphanumeric() || "-_. ".contains(c)) || name.starts_with('.') {
        return Err("Use letters, numbers, - and _ in the project name.".into());
    }
    let base = ctx.cwd.clone().unwrap_or_else(|| files::home().join("Projects"));
    let path = base.join(name);
    if path.exists() {
        return Err(format!("{} already exists. Pick another name, or open it.", files::pretty(&path)));
    }
    Ok(path)
}

fn new_project(path: &str, ctx: &Context) -> Result<Outcome, String> {
    let path = if path.starts_with('/') { PathBuf::from(path) } else { project_path(path, ctx)? };
    if path.exists() {
        return Err(format!("{} already exists.", files::pretty(&path)));
    }
    fs::create_dir_all(&path).map_err(|e| e.to_string())?;
    journal::record("file", &format!("Created project folder {}", files::pretty(&path)), steps(vec![sv(&["/bin/rmdir", &path.display().to_string()])], false, "Removed the empty project folder."))?;
    let _ = mac::open_path(&path, false);
    done(format!("Created {} and opened it in Finder. Next: say “Working folder: {}” and “make this folder a git project”. “undo” removes it while it's still empty.", files::pretty(&path), path.display()), "mkdir; open")
}

// =====================================================================
// 28.4 Running local apps
// =====================================================================

fn listeners() -> Vec<(u32, String, u32, String)> {
    let out = process::run(Command::new("/usr/sbin/lsof").args(["-nP", "-iTCP", "-sTCP:LISTEN", "-Fpcun"]), Duration::from_secs(20), 262144).map(|o| o.stdout).unwrap_or_default();
    parse_lsof(&out)
}

const DEV_PORTS: &[u16] = &[3000, 5173, 8080, 8000, 4200, 3001, 4321, 8888, 5000, 4000, 5174, 8081, 1313, 9000];

fn airplay_note(cmd: &str, port: u16) -> &'static str {
    if cmd == "ControlCenter" && (port == 5000 || port == 7000) {
        "\nThat's macOS's AirPlay Receiver. To free the port, turn off System Settings › General › AirDrop & Handoff › AirPlay Receiver, or use a different port for your app."
    } else {
        ""
    }
}

fn port_who(port: u16) -> Result<Outcome, String> {
    let all = listeners();
    let me = uid();
    if port == 0 {
        let mut rows: Vec<String> = all.iter().filter(|l| l.2 == me).map(|(pid, cmd, _, addr)| format!("  port {:<6} {cmd} ({pid}) {}", port_of(addr).unwrap_or(0), if local_only(addr) { "this Mac only" } else { "reachable from the network" })).collect();
        rows.dedup();
        return done(if rows.is_empty() { "None of your programs is waiting for connections on a port.".into() } else { format!("Your programs listening on ports:\n{}", rows.join("\n")) }, "lsof -iTCP -sTCP:LISTEN");
    }
    let hits: Vec<&(u32, String, u32, String)> = all.iter().filter(|l| port_of(&l.3) == Some(port)).collect();
    if hits.is_empty() {
        return done(format!("Nothing is using port {port} right now, so your app can start on it."), format!("lsof -iTCP:{port} -sTCP:LISTEN"));
    }
    let mut text = format!("Port {port} is in use by:\n");
    let mut seen = vec![];
    for (pid, cmd, user, addr) in &hits {
        if seen.contains(pid) {
            continue;
        }
        seen.push(*pid);
        let args = process_info(*pid).map(|p| p.1).unwrap_or_else(|_| cmd.clone());
        text.push_str(&format!("  {cmd} (number {pid}){} — {}\n    {args}\n", if *user == me { "" } else { ", owned by macOS or another user" }, if local_only(addr) { "only this Mac can connect" } else { "other devices can connect" }));
        text.push_str(airplay_note(cmd, port));
    }
    if hits.iter().any(|h| h.2 == me && h.1 != "ControlCenter") {
        text.push_str(&format!("\nProbably an old copy of your app still running. Say “free port {port}” to stop it."));
    }
    done(text, format!("lsof -nP -iTCP:{port} -sTCP:LISTEN"))
}

fn port_owners(port: u16) -> Vec<(u32, String, u32)> {
    let mut v: Vec<(u32, String, u32)> = listeners().into_iter().filter(|l| port_of(&l.3) == Some(port)).map(|l| (l.0, l.1, l.2)).collect();
    v.dedup_by_key(|x| x.0);
    v
}

fn port_free_preview(port: u16) -> Result<Outcome, String> {
    let owners = port_owners(port);
    if owners.is_empty() {
        return done(format!("Port {port} is already free."), "lsof");
    }
    let me = uid();
    let (mine, others): (Vec<_>, Vec<_>) = owners.into_iter().partition(|o| o.2 == me && o.1 != "ControlCenter");
    if mine.is_empty() {
        let cmd = others.first().map(|o| o.1.clone()).unwrap_or_default();
        return Err(format!("Port {port} is used by {cmd}, which belongs to macOS, so OSBox won't stop it.{}", airplay_note(&cmd, port)));
    }
    let list = mine.iter().map(|(pid, cmd, _)| format!("  {cmd} (number {pid}): {}", process_info(*pid).map(|p| p.1).unwrap_or_default())).collect::<Vec<_>>().join("\n");
    confirm(format!("Stop what's using port {port}?\n{list}\nOSBox asks it to quit, and ends it after 3 seconds if it doesn't. Unsaved work in it is lost; start your app again afterwards."), Action::PortFree(port))
}

fn port_free(port: u16) -> Result<Outcome, String> {
    let me = uid();
    let owners: Vec<(u32, String, u32)> = port_owners(port).into_iter().filter(|o| o.2 == me && o.1 != "ControlCenter").collect();
    if owners.is_empty() {
        return done(format!("Port {port} is free."), "lsof");
    }
    let mut stopped = vec![];
    for (pid, cmd, _) in &owners {
        let _ = mac::cmd("/bin/kill", &["-TERM", &pid.to_string()]);
        stopped.push(format!("{cmd} ({pid})"));
    }
    for _ in 0..30 {
        if owners.iter().all(|o| !alive(o.0)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    for (pid, _, _) in &owners {
        if alive(*pid) {
            let _ = mac::cmd("/bin/kill", &["-KILL", &pid.to_string()]);
        }
    }
    std::thread::sleep(Duration::from_millis(300));
    journal::record("process", &format!("Freed port {port} (stopped {})", stopped.join(", ")), Value::Null)?;
    let left = port_owners(port);
    if !left.is_empty() {
        return Err(format!("Port {port} is still in use by {}.", left[0].1));
    }
    done(format!("Port {port} is free now (stopped {}). Start your app again.", stopped.join(", ")), format!("kill -TERM; lsof -iTCP:{port}"))
}

/// The user's dev server port: the given one, else a common dev port that's listening.
fn guess_port(port: Option<u16>) -> Result<(u16, String), String> {
    let me = uid();
    let mine: Vec<(u32, String, u32, String)> = listeners().into_iter().filter(|l| l.2 == me && l.1 != "ControlCenter" && l.1 != "rapportd").collect();
    if let Some(p) = port {
        let addr = mine.iter().find(|l| port_of(&l.3) == Some(p)).map(|l| l.3.clone()).ok_or_else(|| format!("Nothing is running on port {p}. Start your app first (for example npm run dev), then ask again."))?;
        return Ok((p, addr));
    }
    for p in DEV_PORTS {
        if let Some(l) = mine.iter().find(|l| port_of(&l.3) == Some(*p)) {
            return Ok((*p, l.3.clone()));
        }
    }
    let ports: Vec<String> = mine.iter().filter_map(|l| port_of(&l.3)).filter(|p| *p >= 1024).map(|p| p.to_string()).collect();
    if ports.is_empty() {
        Err("I can't find your app running. Start it first (for example npm run dev), then ask again.".into())
    } else {
        Err(format!("Which port? Your programs listen on: {}. Say “open localhost:<port>”.", ports.join(", ")))
    }
}

fn open_local(port: Option<u16>) -> Result<Outcome, String> {
    let (p, _) = guess_port(port)?;
    let url = format!("http://localhost:{p}");
    mac::cmd("/usr/bin/open", &[&url])?;
    done(format!("Opened {url} in your browser."), format!("open {url}"))
}

fn lan_ip() -> Option<String> {
    ["en0", "en1", "en2", "en3"].iter().find_map(|i| mac::cmd("/usr/sbin/ipconfig", &["getifaddr", i]).ok().filter(|s| !s.is_empty()))
}

fn reach(port: Option<u16>, phone: bool) -> Result<Outcome, String> {
    let (p, addr) = guess_port(port)?;
    let ip = lan_ip();
    let fw = mac::cmd("/usr/libexec/ApplicationFirewall/socketfilterfw", &["--getglobalstate"]).unwrap_or_default();
    let block_all = mac::cmd("/usr/libexec/ApplicationFirewall/socketfilterfw", &["--getblockall"]).unwrap_or_default();
    let mut lines = vec![];
    if local_only(&addr) {
        lines.push(format!("❌ Your app on port {p} only accepts connections from this Mac ({addr}). Other devices can't reach it."));
        lines.push("   Fix: start it so it listens on all addresses, for example:\n     Vite: npm run dev -- --host\n     Next.js: npm run dev -- -H 0.0.0.0\n     Python: python3 -m http.server --bind 0.0.0.0\n     Others: set host to 0.0.0.0".into());
    } else {
        lines.push(format!("✅ Your app on port {p} accepts connections from other devices ({addr})."));
    }
    if block_all.to_lowercase().contains("enabled") && !block_all.to_lowercase().contains("disabled") {
        lines.push("❌ The firewall blocks all incoming connections. Turn off “Block all incoming connections” in System Settings › Network › Firewall › Options.".into());
    } else if fw.contains("enabled") {
        lines.push("⚠️ The firewall is on: the first time, macOS may ask whether to allow incoming connections for your app's program (node, python…). Click Allow.".into());
    } else {
        lines.push("✅ The firewall isn't blocking it.".into());
    }
    match &ip {
        Some(ip) => lines.push(format!("{} On your {} (same Wi-Fi network), open: http://{ip}:{p}", if phone { "📱" } else { "→" }, if phone { "iPhone or iPad" } else { "other devices" })),
        None => lines.push("❌ This Mac isn't connected to a local network, so other devices can't reach it.".into()),
    }
    if phone {
        lines.push("Tip: both devices must be on the same Wi-Fi; guest and office networks often block devices from seeing each other.".into());
    }
    done(lines.join("\n"), format!("lsof listen address; socketfilterfw --getglobalstate; ipconfig getifaddr; port {p}"))
}

fn http_test(url: &str) -> Result<Outcome, String> {
    if !(url.starts_with("http://") || url.starts_with("https://")) || url.contains(char::is_whitespace) {
        return Err("Give a full address starting with http:// or https://".into());
    }
    let out = process::run(Command::new("/usr/bin/curl").args(["-sS", "-i", "--max-time", "20", "-A", "OSBox", url]), Duration::from_secs(30), 200_000)?;
    if out.code != Some(0) {
        return Err(format!("The request didn't get an answer: {}", out.stderr.trim()));
    }
    let status = out.stdout.lines().find(|l| l.starts_with("HTTP/")).unwrap_or("").to_string();
    let code: u16 = status.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let (head, body) = out.stdout.split_once("\r\n\r\n").or_else(|| out.stdout.split_once("\n\n")).unwrap_or((&out.stdout, ""));
    let headers: Vec<&str> = head.lines().skip(1).filter(|l| ["content-type", "location", "www-authenticate", "retry-after"].iter().any(|h| l.to_lowercase().starts_with(h))).collect();
    let body: String = body.chars().take(2500).collect();
    journal::record("network", &format!("Sent a test request to {url}"), Value::Null)?;
    done(
        format!("Answer: {status}\nMeaning: {}\n{}\n\n{}", status_meaning(code), headers.join("\n"), if body.trim().is_empty() { "(empty body)".into() } else { body }),
        format!("curl -i --max-time 20 {url}"),
    )
}

fn cert_check(host: &str) -> Result<Outcome, String> {
    if !host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
        return Err("That doesn't look like a website name.".into());
    }
    let out = process::run(
        Command::new("/usr/bin/openssl").args(["s_client", "-connect", &format!("{host}:443"), "-servername", host]),
        Duration::from_secs(25),
        262144,
    )?;
    let text = format!("{}\n{}", out.stdout, out.stderr);
    let begin = text.find("-----BEGIN CERTIFICATE-----");
    let end = text.find("-----END CERTIFICATE-----");
    let (Some(b), Some(e)) = (begin, end) else {
        return Err(format!("Couldn't get a certificate from {host}: {}", first_line(&out.stderr)));
    };
    let pem = &text[b..e + "-----END CERTIFICATE-----".len()];
    let tmp = std::env::temp_dir().join(format!("osbox-cert-{}.pem", now()));
    fs::write(&tmp, pem).map_err(|e| e.to_string())?;
    let t = tmp.display().to_string();
    let info = mac::cmd("/usr/bin/openssl", &["x509", "-in", &t, "-noout", "-subject", "-issuer", "-startdate", "-enddate"]).unwrap_or_default();
    let expired = mac::cmd("/usr/bin/openssl", &["x509", "-in", &t, "-noout", "-checkend", "0"]).is_err();
    let soon = mac::cmd("/usr/bin/openssl", &["x509", "-in", &t, "-noout", "-checkend", "2592000"]).is_err();
    let _ = fs::remove_file(&tmp);
    let verify = text.lines().find(|l| l.trim_start().starts_with("Verify return code")).map(|l| l.trim().to_string()).unwrap_or_default();
    let trusted = verify.contains(": 0 (ok)");
    let field = |k: &str| info.lines().find_map(|l| l.strip_prefix(k)).unwrap_or("").trim().to_string();
    let verdict = if expired {
        "❌ The certificate has EXPIRED. Browsers will show a warning."
    } else if !trusted {
        "❌ The certificate isn't trusted (wrong name, self-signed or missing chain)."
    } else if soon {
        "⚠️ Valid, but it expires within 30 days."
    } else {
        "✅ Valid and trusted."
    };
    journal::record("network", &format!("Checked the certificate of {host}"), Value::Null)?;
    done(format!("{verdict}\n  For: {}\n  Issued by: {}\n  Valid until: {}\n  Check: {verify}", field("subject="), field("issuer="), field("notAfter=")), format!("openssl s_client -connect {host}:443; openssl x509 -checkend"))
}

// =====================================================================
// 29 OSBox itself
// =====================================================================

fn history_today() -> Result<Outcome, String> {
    let entries = journal_entries()?;
    let today: Vec<&Value> = entries.iter().filter(|e| files::when(e["time"].as_u64().unwrap_or(0)).starts_with("today")).collect();
    if today.is_empty() {
        return done("OSBox hasn't changed anything today.", "journal filtered to today");
    }
    let rows: Vec<String> = today
        .iter()
        .map(|e| {
            let note = if e["undone"] == true { " (undone)" } else if e["undo"].is_null() { "" } else { " (can undo)" };
            format!("  {} — {}{note}", files::when(e["time"].as_u64().unwrap_or(0)).trim_start_matches("today "), e["text"].as_str().unwrap_or("?"))
        })
        .collect();
    done(format!("What OSBox did today ({}):\n{}\n\n“undo” reverses the newest change marked “can undo”.", rows.len(), rows.join("\n")), "journal filtered to today")
}

fn repeat() -> Result<Outcome, String> {
    let entries = journal_entries()?;
    let last = entries.iter().rev().find(|e| e["action"] != "undo");
    match last {
        Some(e) => done(
            format!("The last thing OSBox did was: {} ({}).\nTo do it again, type the same request again — OSBox shows the preview first for anything that changes or deletes, so you can check it.", e["text"].as_str().unwrap_or("?"), files::when(e["time"].as_u64().unwrap_or(0))),
            "Read the last journal entry; OSBox doesn't replay actions without a new request.",
        ),
        None => done("OSBox hasn't done anything yet, so there's nothing to repeat.", "empty journal"),
    }
}

/// Why some things can't be automated, in plain words.
const WHY_NOT: &[(&[&str], &str)] = &[
    (&["filevault", "encrypt", "encryption"], "Apple only lets you turn on FileVault in System Settings › Privacy & Security › FileVault, because you must choose how to keep the recovery key. OSBox can open that page: say “open filevault settings”."),
    (&["sip", "system integrity"], "System Integrity Protection can only be changed from macOS Recovery (restart holding the power button). Turning it off makes the Mac less safe, so OSBox never does it."),
    (&["password", "passcode", "login password"], "macOS asks for your password in its own window, so OSBox never sees or stores it. Changing your login password is done in System Settings › Users & Groups."),
    (&["touch id", "fingerprint", "face id"], "Fingerprints can only be added in System Settings › Touch ID & Password, because you have to touch the sensor."),
    (&["apple id", "apple account", "icloud sign", "sign in to icloud", "sign out of icloud"], "Signing in or out of your Apple Account needs your password and sometimes a code on another device, so Apple only allows it in System Settings."),
    (&["camera", "microphone", "screen recording", "accessibility", "full disk", "permission", "permissions", "privacy"], "macOS requires YOU to grant privacy permissions (camera, microphone, screen recording, files…) by clicking in System Settings › Privacy & Security. No app is allowed to grant them to itself — that's what keeps malware out."),
    (&["wifi name", "network name", "ssid", "which wifi"], "Since macOS 14, apps need Location permission to read the Wi-Fi network name. Allow OSBox in System Settings › Privacy & Security › Location Services."),
    (&["pull request", "pull requests", "issues", "github actions", "actions"], "Pull requests, issues and GitHub Actions live on GitHub's website and need your GitHub account and GitHub's own tool (gh). OSBox covers git itself, which works offline."),
    (&["internet", "online", "search the web", "google", "chatgpt", "ai"], "OSBox works offline and never sends your requests anywhere. Only a few actions marked as using the internet (like pushing to GitHub) go online, and only after you click Apply."),
    (&["system files", "delete system", "system folder", "system data"], "macOS keeps its own files on a sealed, read-only volume. Nobody, not even an administrator, can delete them while the Mac is running, which keeps the system from breaking."),
    (&["erase", "reinstall", "factory reset", "wipe my mac"], "Erasing or reinstalling macOS is done from System Settings › General › Transfer or Reset, or from macOS Recovery. It's too destructive to run from a request."),
    (&["notification", "notifications", "focus", "do not disturb"], "Apple doesn't offer a supported command for Focus and most notification settings, so OSBox opens the right Settings page instead."),
    (&["bluetooth"], "macOS has no built-in command to switch Bluetooth on or off. OSBox uses a system framework when available, and otherwise opens System Settings › Bluetooth."),
    (&["app store", "buy", "purchase", "update apps"], "App Store purchases and many updates need your Apple Account, so they happen in the App Store app."),
    (&["sudo", "admin", "root", "administrator"], "OSBox never types sudo for you. When something needs administrator rights, macOS shows its own password window, so you always see exactly when it happens."),
    (&["kill", "force quit", "windowserver", "kernel", "system process"], "OSBox only stops programs that belong to you. Stopping macOS's own processes can log you out or freeze the Mac."),
    (&["delete", "remove", "rm -rf", "format"], "Anything that deletes or erases shows a preview first and waits for Apply. Some commands (like rm -rf / or erasing disks) are refused outright because one typo destroys data."),
];

fn why_not(topic: &str) -> String {
    let t = format!(" {} ", topic.to_lowercase());
    for (keys, reason) in WHY_NOT {
        if keys.iter().any(|k| t.contains(&format!(" {k} ")) || (k.contains(' ') && t.contains(k))) {
            return reason.to_string();
        }
    }
    if topic.trim().is_empty() {
        return "Tell me what you wanted, like “why can't you turn on FileVault”.".into();
    }
    format!("I don't have a fixed action for “{}” yet. Usually that means macOS doesn't allow apps to do it automatically (it needs your click in System Settings, your password, or a one-time permission), or it's not built yet. Say “help” to see what I can do, or ask “how do I …” for the right Settings page.", topic.trim())
}

fn settings_entry(topic: &str) -> Result<Option<(usize, Value)>, String> {
    let words: Vec<&str> = match topic {
        "network" => vec!["network", "proxy", "dns", "location", "vpn", "wi-fi", "wifi", "ethernet", "ipv6", "mtu", "firewall", "hosts"],
        t => vec![t],
    };
    Ok(journal_entries()?.into_iter().enumerate().rev().find(|(_, e)| {
        if e["undone"] == true || e["undo"].is_null() {
            return false;
        }
        let hay = format!("{} {}", e["action"].as_str().unwrap_or(""), e["text"].as_str().unwrap_or("")).to_lowercase();
        words.iter().any(|w| hay.contains(w))
    }))
}

fn restore_settings(topic: &str) -> Result<Outcome, String> {
    let (index, entry) = settings_entry(topic)?.ok_or_else(|| format!("There are no {topic} changes to put back."))?;
    let undo = &entry["undo"];
    let msg = match undo["kind"].as_str().unwrap_or("") {
        "defaults" => mac::restore_default(undo)?,
        "steps" => mac::run_steps(undo)?,
        "file" => shell::restore_file(undo)?,
        "git" => super::git::undo(undo)?,
        other => return Err(format!("OSBox can't put this kind of change back ({other}). Try “undo” right after the change.")),
    };
    journal::mark_undone(index)?;
    journal::record("undo", &format!("Restored: {}", entry["text"].as_str().unwrap_or("")), Value::Null)?;
    done(format!("Put back: {}\n{msg}", entry["text"].as_str().unwrap_or("")), "Ran the saved undo steps from the journal.")
}

// =====================================================================
// 28.3 Git: previews
// =====================================================================

fn gconfirm(text: impl Into<String>, g: G) -> Result<Outcome, String> {
    confirm(text, Action::Git(g))
}

fn pushed_warning(dir: &Path) -> &'static str {
    if pushed(dir) {
        "\n\n⚠️ This commit is already on GitHub. Changing it means your next push is rejected unless you say “force push”, and anyone who already downloaded it will have trouble. If others use this branch, use “revert” instead."
    } else {
        ""
    }
}

fn git_start(g: G, ctx: &Context) -> Result<Outcome, String> {
    match g {
        // Scheduling background git work (hourly fetches) asks first.
        G::Tidy => {
            let dir = repo(ctx)?;
            Ok(Outcome::Confirm {
                text: format!("Tidy up {} and let git keep it tidy in the background? Git will run small maintenance jobs (including fetching from GitHub) about once an hour. “undo” turns that off.", files::pretty(&dir)),
                act: Act::DevTools(Action::Git(G::Tidy)),
            })
        }
        G::Clone { url, shallow } => {
            if url.is_empty() {
                return Err("Paste the project's address after “clone”, like: clone https://github.com/owner/project".into());
            }
            let dest = clone_dest(&url, ctx)?;
            gconfirm(format!("Download {url} into {}{}? This uses the internet.", files::pretty(&dest), if shallow { " (latest version only, no history — faster)" } else { "" }), G::Clone { url, shallow })
        }
        G::Fetch => {
            let dir = repo(ctx)?;
            let remotes = git(&dir, &["remote"])?;
            if remotes.trim().is_empty() {
                return Err("This project isn't connected to GitHub or another remote.".into());
            }
            gconfirm("Check GitHub (or your remote) for new commits? This uses the internet and only downloads information; your files don't change.", G::Fetch)
        }
        G::Reword(msg) => {
            let dir = repo(ctx)?;
            if msg.trim().is_empty() {
                return Err("Put the new message in quotes, like: change my commit message to \"Fix login button\"".into());
            }
            let last = describe_commit(&dir, "HEAD").map_err(|_| "This project has no commits yet.".to_string())?;
            gconfirm(format!("Change the message of the last commit?\n  {last}\n  new message: “{msg}”{}\n“undo” puts the old message back.", pushed_warning(&dir)), G::Reword(msg))
        }
        G::AmendAdd(file) => {
            let dir = repo(ctx)?;
            let last = describe_commit(&dir, "HEAD").map_err(|_| "This project has no commits yet.".to_string())?;
            let what = match &file {
                Some(f) => need_path(&dir, f)?,
                None => {
                    let st = git(&dir, &["status", "--porcelain"])?;
                    if st.trim().is_empty() {
                        return done("There are no changes to add to the last commit.", "git status: clean");
                    }
                    format!("all current changes ({} files)", st.lines().count())
                }
            };
            gconfirm(format!("Add {what} to the last commit?\n  {last}{}\n“undo” takes it back out.", pushed_warning(&dir)), G::AmendAdd(file))
        }
        G::Untrack(file) => {
            let dir = repo(ctx)?;
            let path = need_path(&dir, &file)?;
            if git(&dir, &["ls-files", "--error-unmatch", "--", &path]).is_err() {
                return done(format!("{path} isn't tracked by git (it's already left out). To be sure it stays out, it can go in .gitignore: say “why isn't {path} showing up”."), "git ls-files");
            }
            gconfirm(format!("Stop tracking {path}? The file stays on your Mac, but git forgets it and it's added to .gitignore so it isn't committed again.\nSay “save my work” afterwards to record that. If it held secrets that were pushed, also change those secrets.\n“undo” starts tracking it again."), G::Untrack(path))
        }
        G::Remove(file) => {
            let dir = repo(ctx)?;
            let path = need_path(&dir, &file)?;
            gconfirm(format!("Delete {path} from your Mac and from the project? It stays in the project's history, and “undo” brings it back."), G::Remove(path))
        }
        G::Revert(sha) => {
            let dir = repo(ctx)?;
            let rev = sha.clone().unwrap_or_else(|| "HEAD".into());
            let what = describe_commit(&dir, &rev).map_err(|_| format!("I can't find commit {rev}. Say “show recent commits” to see the ids."))?;
            if let Some(s) = in_progress(&dir) {
                return Err(format!("A {s} is in progress. Finish it or say “cancel the {s}” first."));
            }
            gconfirm(format!("Undo this commit safely by adding a new commit that reverses it?\n  {what}\nHistory stays intact, so this is safe even if it's on GitHub. Say “push my work” afterwards. “undo” removes the reversing commit."), G::Revert(sha))
        }
        G::Clean => {
            let dir = repo(ctx)?;
            let list = clean_list(&dir)?;
            if list.is_empty() {
                return done("There are no files git doesn't know about (ignored files like node_modules are left alone).", "git clean -n -d");
            }
            gconfirm(format!("Move these {} files and folders that git doesn't track to the Trash?\n{}\nIgnored files (like node_modules and .env) are left alone. To get one back, open the Trash and choose Put Back.", list.len(), short_list(&list, 30)), G::Clean)
        }
        G::Squash(n, msg) => {
            let dir = repo(ctx)?;
            if n < 2 {
                return Err("Say how many, like “combine my last 3 commits”.".into());
            }
            let total: u32 = git(&dir, &["rev-list", "--count", "HEAD"])?.trim().parse().unwrap_or(0);
            if n >= total {
                return Err(format!("This branch has only {total} commits; you can combine at most {}.", total.saturating_sub(1)));
            }
            if has_staged(&dir) {
                return Err("You have changes chosen for the next commit. Say “save my work” or “save my changes for later” first.".into());
            }
            let log = git(&dir, &["log", &format!("-{n}"), "--pretty=    %h %s"])?;
            let range_pushed = git(&dir, &["branch", "-r", "--contains", &format!("HEAD~{}", n - 1)]).map(|s| !s.trim().is_empty()).unwrap_or(false);
            gconfirm(format!("Combine these {n} commits into one?\n{log}\nMessage: {}{}\n“undo” splits them again.", msg.clone().map(|m| format!("“{m}”")).unwrap_or_else(|| "the messages joined together".into()), if range_pushed { "\n\n⚠️ Some are already on GitHub; you'd need “force push” afterwards." } else { "" }), G::Squash(n, msg))
        }
        G::RemoveSecret(file) => remove_secret_preview(file, ctx),
        G::CherryPick(sha) => {
            let dir = repo(ctx)?;
            if sha.is_empty() {
                let other = git(&dir, &["log", "--all", "--not", "HEAD", "-n", "10", "--pretty=    %h %s (%cr, %D)"]).unwrap_or_default();
                return Err(format!("Which commit? Say “cherry-pick <id>”. Recent commits on other branches:\n{}", if other.is_empty() { "    (none)".into() } else { other }));
            }
            let what = describe_commit(&dir, &sha).map_err(|_| format!("I can't find commit {sha}."))?;
            gconfirm(format!("Copy this commit onto branch {}?\n  {what}\n“undo” removes the copy.", branch_label(&dir)), G::CherryPick(sha))
        }
        G::RenameBranch { from, to } => {
            let dir = repo(ctx)?;
            let from_name = from.clone().or_else(|| current_branch(&dir)).ok_or("You're not on a branch (detached HEAD). Say which branch to rename.")?;
            git(&dir, &["check-ref-format", "--branch", &to]).map_err(|_| format!("“{to}” can't be a branch name. Use letters, numbers and dashes."))?;
            let remote = git(&dir, &["config", &format!("branch.{from_name}.remote")]).is_ok();
            gconfirm(format!("Rename branch {from_name} to {to}?{}\n“undo” renames it back.", if remote { "\nGitHub still has the old name: after renaming, say “push my work” to upload the new name, then “delete the <old> branch on github”." } else { "" }), G::RenameBranch { from: Some(from_name), to })
        }
        G::DeleteBranch(name) => {
            let dir = repo(ctx)?;
            git(&dir, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{name}")]).map_err(|_| format!("There's no branch called {name}. Say “show branches”."))?;
            if current_branch(&dir).as_deref() == Some(name.as_str()) {
                return Err(format!("You're on {name}. Switch to another branch first (say “go to main”)."));
            }
            let unmerged = git(&dir, &["log", "--oneline", &format!("HEAD..{name}"), "--not", "--remotes"]).unwrap_or_default();
            let warn = if unmerged.trim().is_empty() { "Its work is already in your current branch or on GitHub.".to_string() } else { format!("⚠️ It has {} commit(s) that aren't anywhere else:\n{}", unmerged.lines().count(), indent(&clip(&unmerged, 10))) };
            gconfirm(format!("Delete branch {name}?\n{warn}\nOSBox remembers where it pointed, so “undo” brings it back."), G::DeleteBranch(name))
        }
        G::CleanMerged => {
            let dir = repo(ctx)?;
            let list = merged_branches(&dir)?;
            if list.is_empty() {
                return done("No branches to clean up: none are fully merged (main, master, develop and your current branch are always kept).", "git branch --merged");
            }
            gconfirm(format!("Delete these {} branches? Their work is already in {}.\n{}\n“undo” recreates them.", list.len(), default_branch(&dir), short_list(&list, 30)), G::CleanMerged)
        }
        G::WorktreeRemove(name) => {
            let dir = repo(ctx)?;
            let path = worktree_path(&dir, &name)?;
            gconfirm(format!("Remove the second folder {}? Git refuses if it has unsaved changes, so nothing is lost. The branch itself stays.", files::pretty(&path)), G::WorktreeRemove(path.display().to_string()))
        }
        G::Merge { branch, into } => {
            let dir = repo(ctx)?;
            let current = current_branch(&dir).ok_or("You're not on a branch (detached HEAD). Say “go to main” first.")?;
            if let Some(target) = &into {
                if *target != current {
                    return Err(format!("You're on {current}. Say “go to {target}” first, then “merge {branch} into {target}”."));
                }
            }
            if branch == current {
                return Err(format!("You're already on {branch}. Say which branch to bring in."));
            }
            git(&dir, &["rev-parse", "--verify", "--quiet", &branch]).map_err(|_| format!("There's no branch called {branch}. Say “show branches”."))?;
            if let Some(s) = in_progress(&dir) {
                return Err(format!("A {s} is already in progress. Say “I fixed the conflicts, continue” or “cancel the {s}”."));
            }
            let incoming = git(&dir, &["log", "--oneline", &format!("HEAD..{branch}")]).unwrap_or_default();
            if incoming.trim().is_empty() {
                return done(format!("{current} already has everything from {branch}."), "git log HEAD..branch");
            }
            gconfirm(format!("Merge {branch} into {current}? It brings in {} commit(s):\n{}\nOSBox saves a backup branch first; “undo” goes back to before the merge.", incoming.lines().count(), indent(&clip(&incoming, 10))), G::Merge { branch, into })
        }
        G::UpdateFrom(base) => {
            let dir = repo(ctx)?;
            let base = base.unwrap_or_else(|| default_branch(&dir));
            let current = current_branch(&dir).ok_or("You're not on a branch (detached HEAD).")?;
            if base == current {
                return Err(format!("You're on {base} itself. To get the latest from GitHub, say “get the latest”."));
            }
            git(&dir, &["rev-parse", "--verify", "--quiet", &base]).map_err(|_| format!("There's no branch called {base}."))?;
            let incoming = git(&dir, &["log", "--oneline", &format!("HEAD..{base}")]).unwrap_or_default();
            if incoming.trim().is_empty() {
                return done(format!("{current} already has everything from {base}."), "git log");
            }
            let rebase = git(&dir, &["config", "--get", "pull.rebase"]).map(|v| v == "true").unwrap_or(false);
            gconfirm(format!("Bring {} new commit(s) from {base} into {current} ({})? OSBox saves a backup branch first; “undo” goes back.", incoming.lines().count(), if rebase { "rebase, as your pull setting says" } else { "merge" }), G::UpdateFrom(Some(base)))
        }
        G::Keep { mine, file } => {
            let dir = repo(ctx)?;
            let state = in_progress(&dir).ok_or("There's no merge or rebase in progress, so there's nothing to choose between.")?;
            let files_left = keep_files(&dir, &file)?;
            gconfirm(format!("Keep {} version of:\n{}\nThe {} side's changes to {} are dropped. (This is during a {state}.)", if mine { "YOUR" } else { "THEIR" }, short_list(&files_left, 20), if mine { "other" } else { "your" }, if files_left.len() == 1 { "this file" } else { "these files" }), G::Keep { mine, file })
        }
        G::FixRejected => {
            let dir = repo(ctx)?;
            let up = upstream(&dir).ok_or("This branch isn't linked to GitHub yet. Say “push my work” first.")?;
            if in_progress(&dir).is_some() {
                return Err("A merge or rebase is in progress. Finish or cancel it first.".into());
            }
            gconfirm(format!("Your push was rejected because {up} has commits you don't have yet. Fix: download them, combine them with yours (a merge), then push again. Uses the internet. OSBox saves a backup branch first; if both sides changed the same lines, it stops and explains."), G::FixRejected)
        }
        G::ForcePush => {
            let dir = repo(ctx)?;
            let up = upstream(&dir).ok_or("This branch isn't on GitHub yet; a normal “push my work” is enough.")?;
            let lost = git(&dir, &["log", "--oneline", "HEAD..@{u}"]).unwrap_or_default();
            gconfirm(format!("Force push replaces {up} with your version of the branch. Uses the internet.\n{}\nOSBox uses the safe form (--force-with-lease: it refuses if someone pushed since you last looked) and keeps a backup branch of GitHub's version.", if lost.trim().is_empty() { "GitHub has no commits you'd lose (as of the last check).".to_string() } else { format!("⚠️ These commits on GitHub would be replaced:\n{}", indent(&clip(&lost, 10))) }), G::ForcePush)
        }
        G::RemoteRemove(name) => {
            let dir = repo(ctx)?;
            let name = name.unwrap_or_else(|| "origin".into());
            let url = git(&dir, &["remote", "get-url", &name]).map_err(|_| format!("This project has no remote called {name}. Say “show remote”."))?;
            gconfirm(format!("Disconnect this project from {name} ({url})? Nothing on GitHub is deleted. “undo” reconnects it."), G::RemoteRemove(Some(name)))
        }
        G::SyncFork(url) => {
            let dir = repo(ctx)?;
            let existing = git(&dir, &["remote", "get-url", "upstream"]).ok();
            if existing.is_none() && url.is_none() {
                return Err("Tell me the original project's address once, like: sync my fork with https://github.com/original/project".into());
            }
            gconfirm(format!("Update your fork from the original project ({})? Downloads its latest commits (internet) and merges them into {}. OSBox saves a backup branch first.", existing.clone().or(url.clone()).unwrap_or_default(), branch_label(&dir)), G::SyncFork(url))
        }
        G::DeleteRemoteBranch(name) => {
            let dir = repo(ctx)?;
            let sha = git(&dir, &["rev-parse", "--verify", "--quiet", &format!("refs/remotes/origin/{name}")]).ok();
            gconfirm(format!("Delete branch {name} on GitHub (origin)? Uses the internet. Your own copy on this Mac stays.{}", if sha.is_some() { " OSBox remembers its last commit so “undo” can upload it again." } else { "" }), G::DeleteRemoteBranch(name))
        }
        G::StashDrop(n) => {
            let dir = repo(ctx)?;
            let list = git(&dir, &["stash", "list", "--pretty=%gd: %gs (%cr)"])?;
            let entry = list.lines().nth(n as usize).ok_or("There's no such saved change. Say “what did I put aside”.")?;
            gconfirm(format!("Delete this set-aside change?\n  {entry}\nOSBox remembers it, so “undo” brings it back."), G::StashDrop(n))
        }
        G::PushTags(name) => {
            let dir = repo(ctx)?;
            let tags = git(&dir, &["tag"])?;
            if tags.trim().is_empty() {
                return Err("This project has no tags yet. Say “tag this as v1.0”.".into());
            }
            gconfirm(format!("Upload {} to GitHub (origin)? Uses the internet.", name.clone().map(|n| format!("tag {n}")).unwrap_or_else(|| "all tags".into())), G::PushTags(name))
        }
        G::DeleteTag { name, remote } => {
            let dir = repo(ctx)?;
            git(&dir, &["rev-parse", "--verify", "--quiet", &format!("refs/tags/{name}")]).map_err(|_| format!("There's no tag called {name}. Say “show tags”."))?;
            gconfirm(format!("Delete tag {name}{}? The commits stay. “undo” recreates the tag on this Mac.", if remote { " here and on GitHub (uses the internet)" } else { " on this Mac" }), G::DeleteTag { name, remote })
        }
        G::Submodules => {
            let dir = repo(ctx)?;
            if !dir.join(".gitmodules").exists() {
                return done("This project has no sub-projects (submodules).", ".gitmodules missing");
            }
            gconfirm("Download all sub-projects (git submodule update --init --recursive)? This uses the internet.", G::Submodules)
        }
        G::Purge(file) => purge_preview(&file, ctx),
        G::ApplyPatch(file) => {
            let dir = repo(ctx)?;
            let path = patch_file(&file, ctx)?;
            let p = path.display().to_string();
            let check = git_out(&dir, &["apply", "--check", "--stat", &p], 60, 65536)?;
            if check.code != Some(0) {
                return Err(format!("This patch doesn't fit the current files:\n{}", check.stderr.trim()));
            }
            let stat = git(&dir, &["apply", "--stat", &p]).unwrap_or_default();
            gconfirm(format!("Apply {} to this project?\n{}\n“undo” reverses it.", files::pretty(&path), indent(&stat)), G::ApplyPatch(p))
        }
        other => git_run(other, ctx),
    }
}

fn clone_dest(url: &str, ctx: &Context) -> Result<PathBuf, String> {
    let name = url.trim_end_matches('/').rsplit(['/', ':']).next().unwrap_or("project").trim_end_matches(".git").to_string();
    if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || "-_.".contains(c)) {
        return Err("That doesn't look like a project address.".into());
    }
    let base = ctx.cwd.clone().unwrap_or_else(|| files::home().join("Projects"));
    let dest = base.join(&name);
    if dest.exists() {
        return Err(format!("{} already exists. Open it, or use another working folder.", files::pretty(&dest)));
    }
    Ok(dest)
}

fn clean_list(dir: &Path) -> Result<Vec<String>, String> {
    Ok(git(dir, &["clean", "-n", "-d"])?.lines().filter_map(|l| l.strip_prefix("Would remove ")).map(str::to_string).collect())
}

fn merged_branches(dir: &Path) -> Result<Vec<String>, String> {
    let base = default_branch(dir);
    let current = current_branch(dir).unwrap_or_default();
    Ok(git(dir, &["branch", "--merged", &base, "--format=%(refname:short)"])?
        .lines()
        .map(str::to_string)
        .filter(|b| *b != base && *b != current && !["main", "master", "develop", "dev", "trunk"].contains(&b.as_str()) && !b.starts_with("osbox/"))
        .collect())
}

fn worktree_path(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let list = git(dir, &["worktree", "list", "--porcelain"])?;
    let mut current: Option<PathBuf> = None;
    for line in list.lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            current = Some(PathBuf::from(p));
        } else if let Some(b) = line.strip_prefix("branch refs/heads/") {
            if let Some(p) = &current {
                if b == name || p.file_name().is_some_and(|f| f.to_string_lossy() == name || f.to_string_lossy().ends_with(&format!("-{name}"))) {
                    if p == dir {
                        return Err("That's your main project folder; it can't be removed this way.".into());
                    }
                    return Ok(p.clone());
                }
            }
        }
    }
    Err(format!("There's no second folder for “{name}”. Say “list worktrees”."))
}

fn keep_files(dir: &Path, file: &Option<String>) -> Result<Vec<String>, String> {
    let all = conflicted(dir);
    if all.is_empty() {
        return Err("No files have conflicts left. Say “I fixed the conflicts, continue”.".into());
    }
    Ok(match file {
        Some(f) => {
            let v: Vec<String> = all.into_iter().filter(|p| p == f || p.ends_with(&format!("/{f}"))).collect();
            if v.is_empty() {
                return Err(format!("{f} has no conflict. Say “show conflicts”."));
            }
            v
        }
        None => all,
    })
}

fn patch_file(file: &str, ctx: &Context) -> Result<PathBuf, String> {
    if file.is_empty() {
        return Err("Tell me the patch file, like: apply this patch: ~/Downloads/fix.patch".into());
    }
    locate(file, ctx).filter(|p| p.is_file()).ok_or_else(|| format!("I can't find the patch file {file}."))
}

fn remove_secret_preview(file: Option<String>, ctx: &Context) -> Result<Outcome, String> {
    let dir = repo(ctx)?;
    let in_last: Vec<String> = git(&dir, &["show", "--name-only", "--pretty=format:", "HEAD"])?.lines().filter(|l| !l.is_empty()).map(str::to_string).collect();
    let hints = [".env", "id_rsa", "id_ed25519", ".pem", ".key", "credentials", "secret", ".p12", "token"];
    let chosen: Vec<String> = match &file {
        Some(f) => in_last.iter().filter(|p| *p == f || p.ends_with(&format!("/{f}"))).cloned().collect(),
        None => in_last.iter().filter(|p| hints.iter().any(|h| p.to_lowercase().contains(h)) && !p.ends_with(".example") && !p.ends_with(".sample")).cloned().collect(),
    };
    if chosen.is_empty() {
        let shown = short_list(&in_last, 15);
        return Err(format!("Which file has the secret? The last commit contains:\n{shown}\nSay “I committed my api key in <file>”. If the key is inside a code file, delete it from the file, then say “I forgot to add <file> to my commit”."));
    }
    if pushed(&dir) {
        return done(
            format!("These files with secrets are in a commit that's already on GitHub:\n{}\n\n1. Change the secret NOW (make a new API key/password and delete the old one on the service's website). Anyone who saw the repository may have copied it, and removing it from git doesn't change that.\n2. Stop committing it: say “stop tracking {}”.\n3. To also erase it from history: say “remove {} from history”, then “force push”.", short_list(&chosen, 10), chosen[0], chosen[0]),
            "commit is on a remote branch",
        );
    }
    gconfirm(format!("Take these out of the last commit (it isn't on GitHub yet, so no one has seen it):\n{}\nThe files stay on your Mac and are added to .gitignore so they won't be committed again. “undo” puts them back in the commit.", short_list(&chosen, 10)), G::RemoveSecret(Some(chosen.join("\n"))))
}

fn purge_preview(file: &str, ctx: &Context) -> Result<Outcome, String> {
    let dir = repo(ctx)?;
    let ok = git_out(&dir, &["filter-repo", "--version"], 20, 4096).map(|o| o.code == Some(0)).unwrap_or(false);
    let path = tracked_path(&dir, file).or_else(|| {
        let log = git(&dir, &["log", "--all", "--pretty=format:", "--name-only"]).ok()?;
        log.lines().find(|l| *l == file || l.ends_with(&format!("/{file}"))).map(str::to_string)
    }).ok_or_else(|| format!("{file} isn't anywhere in this project's history."))?;
    if !ok {
        return done(
            format!("Removing {path} from all history needs the tool git-filter-repo, which isn't installed.\nInstall it with Homebrew (in Terminal: brew install git-filter-repo), then ask again. OSBox will make a full backup copy before rewriting.\nIf {path} held a secret, change that secret now; erasing history doesn't undo a leak."),
            "git filter-repo missing",
        );
    }
    gconfirm(format!("Erase {path} from EVERY commit in this project's history?\n• OSBox first saves a full backup copy of the project's history in its backup folder.\n• All commit ids change: you'll need “force push”, and anyone else must download the project again.\n• If it held a secret, change that secret too.\nThis is hard to reverse except from the backup."), G::Purge(path))
}

// =====================================================================
// 28.3 Git: running
// =====================================================================

fn record_git(text: &str, undo: Value) -> Result<(), String> {
    journal::record("git", text, undo)
}

fn git_run(g: G, ctx: &Context) -> Result<Outcome, String> {
    match g {
        // ----- Setup -----
        G::DefaultBranch(name) => set_globals(&[("init.defaultBranch", &name)], &format!("New git projects will start on branch {name}"), vec![]),
        G::Editor(which) => {
            let (value, label) = match which.as_str() {
                "textedit" => ("open -W -n -a TextEdit", "TextEdit (close the window to finish)"),
                "vscode" => ("code --wait", "VS Code (close the tab to finish)"),
                "vim" => ("vim", "vim"),
                _ => ("nano", "nano (Control-X to finish)"),
            };
            if which == "vscode" && tool_path("code").is_none() {
                return Err("VS Code's “code” command isn't set up. In VS Code press Cmd-Shift-P and choose “Shell Command: Install 'code' command in PATH”, then ask again.".into());
            }
            set_globals(&[("core.editor", value)], &format!("Git will open {label} for commit messages"), vec![])
        }
        G::Keychain => set_globals(&[("credential.helper", "osxkeychain")], "Git will remember your GitHub login in the Keychain (enter it once, with a personal access token as the password)", vec![]),
        G::IgnoreJunk => {
            let file = global_get("core.excludesfile").map(|f| if let Some(r) = f.strip_prefix("~/") { files::home().join(r) } else { PathBuf::from(f) }).unwrap_or_else(|| files::home().join(".gitignore_global"));
            let existing = fs::read_to_string(&file).unwrap_or_default();
            let want = [".DS_Store", "._*", ".Spotlight-V100", ".Trashes", ".AppleDouble", ".LSOverride", ".DocumentRevisions-V100", ".fseventsd"];
            let missing: Vec<&str> = want.iter().copied().filter(|w| !existing.lines().any(|l| l.trim() == *w)).collect();
            let backup = backup_file(&file)?;
            if !missing.is_empty() {
                append_line(&file, &format!("# Mac junk (added by OSBox)\n{}", missing.join("\n")))?;
            }
            let shown = file.display().to_string();
            let shown = shown.replace(&files::home().display().to_string(), "~");
            let undo = if missing.is_empty() { vec![] } else { vec![restore_step(&file, &backup)] };
            let out = set_globals(&[("core.excludesfile", &shown)], "Git will ignore .DS_Store and other Mac junk in every project", undo)?;
            if let Outcome::Done { text, debug } = out {
                return done(format!("{text}\nFiles already committed stay tracked; to remove one, say “stop tracking .DS_Store”."), debug);
            }
            Ok(out)
        }
        G::PullMode(rebase) => set_globals(&[("pull.rebase", if rebase { "true" } else { "false" })], if rebase { "“get the latest” will put your commits on top of new ones (rebase)" } else { "“get the latest” will combine with a merge commit when needed" }, vec![]),
        G::LineEndings => set_globals(&[("core.autocrlf", "input")], "Git will store Mac/Linux line endings (fixes “LF will be replaced by CRLF” warnings)", vec![]),
        G::Alias(name, command) => {
            if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') || name.is_empty() {
                return Err("Shortcut names use letters and numbers, like st.".into());
            }
            let command = command.trim().trim_start_matches("git ").to_string();
            if command.starts_with('!') || command.contains([';', '|', '&', '`', '$']) {
                return Err("OSBox only makes shortcuts for git's own commands (like status or log --oneline).".into());
            }
            set_globals(&[(&format!("alias.{name}"), &command)], &format!("“git {name}” now means “git {command}”"), vec![])
        }
        G::SignCommits => {
            let key = existing_pub_key().ok_or("You need an SSH key first. Say “set up github access”, then ask again.")?;
            let shown = key.display().to_string();
            let out = set_globals(&[("gpg.format", "ssh"), ("user.signingkey", &shown), ("commit.gpgsign", "true")], "Git will sign every commit with your SSH key", vec![])?;
            if let Outcome::Done { text, debug } = out {
                return done(format!("{text}\nTo show “Verified” on GitHub, add the same key there as a Signing key: github.com › Settings › SSH and GPG keys › New SSH key › Key type: Signing key."), debug);
            }
            Ok(out)
        }
        // ----- Starting -----
        G::Clone { url, shallow } => {
            let dest = clone_dest(&url, ctx)?;
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let d = dest.display().to_string();
            let mut args = vec!["clone"];
            if shallow {
                args.extend(["--depth", "1"]);
            }
            args.extend(["--", url.as_str(), d.as_str()]);
            let parent = dest.parent().unwrap_or(Path::new("/")).to_path_buf();
            let out = git_out(&parent, &args, 900, 65536)?;
            if out.code != Some(0) {
                let mut e = explain_git(&out);
                if out.stderr.contains("could not read Username") || out.stderr.contains("Authentication failed") {
                    e.push_str("\n\nIf it's a private project, say “set up github access”, then clone the SSH address (git@github.com:…).");
                }
                return Err(e);
            }
            record_git(&format!("Downloaded {url} into {}", files::pretty(&dest)), Value::Null)?;
            let _ = mac::open_path(&dest, false);
            done(format!("Downloaded the project into {} and opened it in Finder. To work on it, say “Working folder: {}”.", files::pretty(&dest), dest.display()), format!("git clone{} {url}", if shallow { " --depth 1" } else { "" }))
        }
        G::IsRepo => {
            let dir = working_folder(ctx);
            match git(&dir, &["rev-parse", "--show-toplevel"]) {
                Ok(top) => done(format!("Yes. {} is part of the git project {} (branch {}).", files::pretty(&dir), files::pretty(Path::new(&top)), branch_label(Path::new(&top))), "git rev-parse --show-toplevel"),
                Err(_) => done(format!("No, {} isn't using git. Say “make this folder a git project” to start.", files::pretty(&dir)), "git rev-parse failed"),
            }
        }
        // ----- Seeing -----
        G::ShowCommit(sha) => {
            let dir = repo(ctx)?;
            let rev = sha.unwrap_or_else(|| "HEAD".into());
            let head_txt = git(&dir, &["show", "-s", "--date=format:%Y-%m-%d %H:%M", "--pretty=Commit %h by %an on %ad%n  %s%n%n%b", &rev, "--"]).map_err(|_| format!("I can't find commit {rev}."))?;
            let stat = git(&dir, &["show", "--stat", "--pretty=format:", &rev, "--"]).unwrap_or_default();
            let patch = git(&dir, &["show", "--no-color", "-U2", "--pretty=format:", &rev, "--"]).unwrap_or_default();
            done(format!("{}\n\nFiles changed:\n{}\n\nLines (+ added, - removed):\n{}", head_txt.trim(), stat.trim(), clip(&patch, 150)), format!("git show {rev}"))
        }
        G::FileHistory(file) => {
            let dir = repo(ctx)?;
            let path = need_path(&dir, &file)?;
            let log = git(&dir, &["log", "--follow", "-n", "25", "--date=relative", "--pretty=format:  %h  %<(14,trunc)%ad  %<(16,trunc)%an  %s", "--", &path])?;
            if log.trim().is_empty() {
                return done(format!("{path} hasn't been committed yet."), "git log --follow");
            }
            done(format!("Changes to {path} (newest first):\n{log}\n\nTo see one, say “show commit <id>”."), format!("git log --follow -- {path}"))
        }
        G::Blame { file, from, to } => {
            let dir = repo(ctx)?;
            let path = need_path(&dir, &file)?;
            let mut args = vec!["blame".to_string(), "--date=short".into()];
            if let Some(a) = from {
                let b = to.unwrap_or(a + 10).max(a);
                args.push("-L".into());
                args.push(format!("{a},{b}"));
            }
            args.push("--".into());
            args.push(path.clone());
            let refs: Vec<&str> = args.iter().map(String::as_str).collect();
            let out = git(&dir, &refs)?;
            let lines: Vec<String> = out.lines().map(|l| {
                // "abc1234 (Name 2026-01-01 12) code"
                match l.split_once(')') {
                    Some((meta, code)) => {
                        let (sha, rest) = meta.split_once(" (").unwrap_or((meta, ""));
                        format!("  {:<8} {:<30} │{}", sha.trim_start_matches('^').chars().take(8).collect::<String>(), rest.trim(), code)
                    }
                    None => format!("  {l}"),
                }
            }).collect();
            done(format!("Who last changed each line of {path}{}:\n{}", from.map(|a| format!(" (from line {a})")).unwrap_or_default(), clip(&lines.join("\n"), 80)), "git blame")
        }
        G::Compare { base, other } => {
            let dir = repo(ctx)?;
            let mut base = base.unwrap_or_else(|| default_branch(&dir));
            let mut other = other.or_else(|| current_branch(&dir)).unwrap_or_else(|| "HEAD".into());
            if base == other {
                let d = default_branch(&dir);
                if d != base {
                    other = base.clone();
                    base = d;
                } else {
                    return Err(format!("Say which two branches, like “compare main and login”. You're on {}.", branch_label(&dir)));
                }
            }
            for b in [&base, &other] {
                git(&dir, &["rev-parse", "--verify", "--quiet", b]).map_err(|_| format!("There's no branch called {b}. Say “show branches”."))?;
            }
            let only_other = git(&dir, &["log", "--oneline", "-n", "20", &format!("{base}..{other}")]).unwrap_or_default();
            let only_base = git(&dir, &["log", "--oneline", "-n", "20", &format!("{other}..{base}")]).unwrap_or_default();
            let stat = git(&dir, &["diff", "--stat", &format!("{base}...{other}")]).unwrap_or_default();
            done(
                format!(
                    "{other} compared with {base}:\n\nCommits only on {other} ({}):\n{}\n\nCommits only on {base} ({}):\n{}\n\nFiles {other} changed since it split from {base}:\n{}",
                    only_other.lines().count(),
                    if only_other.is_empty() { "  (none)".into() } else { indent(&only_other) },
                    only_base.lines().count(),
                    if only_base.is_empty() { "  (none)".into() } else { indent(&only_base) },
                    if stat.is_empty() { "  (none)".into() } else { clip(&stat, 40) }
                ),
                format!("git log {base}..{other}; git diff --stat {base}...{other}"),
            )
        }
        G::Fetch => {
            let dir = repo(ctx)?;
            let out = git_out(&dir, &["fetch", "--prune"], 120, 65536)?;
            if out.code != Some(0) {
                return Err(explain_git(&out));
            }
            record_git("Checked GitHub for updates (git fetch)", Value::Null)?;
            let Some(up) = upstream(&dir) else {
                return done("Downloaded the latest information, but this branch isn't linked to a branch on GitHub. Say “push my work” to link it.", "git fetch --prune");
            };
            let counts = git(&dir, &["rev-list", "--left-right", "--count", "HEAD...@{u}"])?;
            let mut it = counts.split_whitespace().map(|n| n.parse::<u64>().unwrap_or(0));
            let (ahead, behind) = (it.next().unwrap_or(0), it.next().unwrap_or(0));
            let text = match (ahead, behind) {
                (0, 0) => format!("You're up to date with {up}."),
                (a, 0) => format!("You have {a} commit(s) not on {up} yet. Say “push my work”."),
                (0, b) => format!("{up} has {b} new commit(s). Say “get the latest”."),
                (a, b) => format!("You and {up} both have new commits ({a} here, {b} there). Say “get the latest” to combine them, then “push my work”."),
            };
            done(text, "git fetch --prune; git rev-list --left-right --count HEAD...@{u}")
        }
        G::SearchCode(term) => {
            let dir = repo(ctx)?;
            let hits = git_out(&dir, &["grep", "-n", "-I", "-F", "--max-count=3", "-e", &term], 60, 262144)?;
            let hits = clip(hits.stdout.trim(), 40);
            let history = git(&dir, &["log", "-S", &term, "-n", "10", "--date=short", "--pretty=format:  %h  %ad  %an  %s"]).unwrap_or_default();
            done(
                format!("“{term}” in the current files:\n{}\n\nCommits that added or removed it (newest first):\n{}", if hits.is_empty() { "  (not found)".into() } else { indent(&hits) }, if history.is_empty() { "  (none)".into() } else { history }),
                format!("git grep -F {term}; git log -S {term}"),
            )
        }
        G::WhyIgnored(file) => {
            let dir = repo(ctx)?;
            let out = git_out(&dir, &["check-ignore", "-v", "--no-index", "--", &file], 30, 8192)?;
            if out.code == Some(0) {
                let line = out.stdout.trim();
                let (rule, _) = line.split_once('\t').unwrap_or((line, ""));
                let mut parts = rule.splitn(3, ':');
                let (src, num, pattern) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
                return done(format!("Git ignores {file} because of the rule “{pattern}” in {src} (line {num}). Ignored files never show up in git status and aren't committed. If you want it tracked, remove that line, or say “only include these files: {file}” (git add -f)."), "git check-ignore -v");
            }
            if git(&dir, &["ls-files", "--error-unmatch", "--", &file]).is_ok() {
                return done(format!("{file} isn't ignored; git already tracks it. It only shows in git status when it has changes."), "git ls-files");
            }
            let found = tracked_path(&dir, &file).is_some() || dir.join(&file).exists();
            done(if found { format!("{file} isn't ignored. It's a new file: git status lists it under new files, and “save my work” includes it.") } else { format!("There's no file called {file} in this project folder. Check its name and folder.") }, "git check-ignore -v")
        }
        G::OldVersion { file, when } => {
            let dir = repo(ctx)?;
            let path = need_path(&dir, &file)?;
            let rev = if shaish(&when) { when.clone() } else { git(&dir, &["rev-list", "-1", &format!("--before={when}"), "HEAD", "--", &path])? };
            if rev.trim().is_empty() {
                return done(format!("{path} didn't exist {when}."), "git rev-list --before");
            }
            let what = describe_commit(&dir, &rev).unwrap_or_default();
            let content = git(&dir, &["show", &format!("{rev}:{path}")]).map_err(|_| format!("{path} didn't exist at that point."))?;
            done(format!("{path} as of commit {what}:\n\n{}\n\nTo bring this version back, say “run this: git restore --source={} -- {path}”.", clip(&content, 150), &rev[..rev.len().min(8)]), format!("git show {rev}:{path}"))
        }
        G::Contributors => {
            let dir = repo(ctx)?;
            let list = git(&dir, &["shortlog", "-sn", "--no-merges", "HEAD"])?;
            done(format!("People who committed to this project (number of commits):\n{}", clip(&list, 30)), "git shortlog -sn HEAD")
        }
        G::Describe => {
            let dir = repo(ctx)?;
            match git(&dir, &["describe", "--tags", "--always", "--dirty"]) {
                Ok(d) => {
                    let plain = if let Some((tag, rest)) = d.split_once('-').filter(|_| d.matches('-').count() >= 2 && git(&dir, &["tag"]).map(|t| !t.is_empty()).unwrap_or(false)) {
                        format!("{d}\nThat means: version {tag}, plus {} commit(s) after it{}.", rest.split('-').next().unwrap_or("0"), if d.ends_with("-dirty") { ", plus unsaved changes" } else { "" })
                    } else if d.ends_with("-dirty") {
                        format!("{d} (with unsaved changes)")
                    } else {
                        d
                    };
                    done(format!("This version is: {plain}"), "git describe --tags --always --dirty")
                }
                Err(_) => done("This project has no commits yet.", "git describe"),
            }
        }
        G::RepoSize => {
            let dir = repo(ctx)?;
            let counts = git(&dir, &["count-objects", "-vH"])?;
            let field = |k: &str| counts.lines().find_map(|l| l.strip_prefix(k)).unwrap_or("0 bytes").to_string();
            let (loose, packed) = (field("size: "), field("size-pack: "));
            let pack = if loose.starts_with("0 ") { packed } else if packed.starts_with("0 ") { loose } else { format!("{packed} packed + {loose} not yet packed") };
            let objects = git_out(&dir, &["rev-list", "--objects", "--all"], 120, 50_000_000)?.stdout;
            let sizes_out = git_out(&dir, &["cat-file", "--batch-all-objects", "--batch-check=%(objectsize) %(objecttype) %(objectname)"], 120, 50_000_000)?.stdout;
            let mut blobs: Vec<(u64, String)> = sizes_out.lines().filter_map(|l| {
                let mut p = l.split(' ');
                let size = p.next()?.parse().ok()?;
                (p.next()? == "blob").then_some((size, p.next()?.to_string()))
            }).collect();
            blobs.sort_by(|a, b| b.0.cmp(&a.0));
            let names: std::collections::HashMap<&str, &str> = objects.lines().filter_map(|l| l.split_once(' ')).collect();
            let rows: Vec<String> = blobs.iter().take(10).map(|(s, sha)| format!("  {:>9}  {}", files::size(*s), names.get(sha.as_str()).copied().unwrap_or("(deleted or unnamed file)"))).collect();
            done(format!("The project's history takes {pack} (compressed).\nLargest files ever committed:\n{}\n\nFiles in this list stay in history even after you delete them. To erase one, say “remove <file> from history”. To keep big files out in future, say “set up big file storage”.", rows.join("\n")), "git count-objects -vH; cat-file --batch-all-objects")
        }
        // ----- Saving -----
        G::Stage(list) => {
            let dir = repo(ctx)?;
            if list.is_empty() {
                return Err("Name the files, like: only include these files: index.html style.css".into());
            }
            let paths: Vec<String> = list.iter().map(|f| tracked_path(&dir, f).unwrap_or_else(|| f.clone())).collect();
            let mut args = vec!["add", "--"];
            args.extend(paths.iter().map(String::as_str));
            git(&dir, &args)?;
            let has_head = head(&dir).is_some();
            let mut undo_args: Vec<&str> = if has_head { vec!["restore", "--staged", "--"] } else { vec!["rm", "--cached", "-q", "--"] };
            undo_args.extend(paths.iter().map(String::as_str));
            record_git(&format!("Chose {} for the next commit", paths.join(", ")), steps(vec![gstep(&dir, &undo_args)], false, "Those files are no longer chosen for the next commit."))?;
            let staged = git(&dir, &["diff", "--cached", "--name-only"]).unwrap_or_default();
            done(format!("Chosen for the next commit:\n{}\nTo commit just these, say “run this: git commit -m \"message\"” — note “save my work” includes ALL changes.", indent(&staged)), "git add -- files")
        }
        G::Unstage(file) => {
            let dir = repo(ctx)?;
            let staged: Vec<String> = git(&dir, &["diff", "--cached", "--name-only"])?.lines().map(str::to_string).collect();
            if staged.is_empty() {
                return done("Nothing is chosen for the next commit.", "git diff --cached");
            }
            let targets: Vec<String> = match &file {
                Some(f) => staged.iter().filter(|p| *p == f || p.ends_with(&format!("/{f}"))).cloned().collect(),
                None => staged.clone(),
            };
            if targets.is_empty() {
                return Err(format!("{} isn't chosen for the next commit. Chosen now:\n{}", file.unwrap_or_default(), short_list(&staged, 20)));
            }
            let mut args: Vec<&str> = if head(&dir).is_some() { vec!["restore", "--staged", "--"] } else { vec!["rm", "--cached", "-q", "--"] };
            args.extend(targets.iter().map(String::as_str));
            git(&dir, &args)?;
            let mut undo: Vec<&str> = vec!["add", "--"];
            undo.extend(targets.iter().map(String::as_str));
            record_git(&format!("Took {} out of the next commit", targets.join(", ")), steps(vec![gstep(&dir, &undo)], false, "Those files are chosen for the next commit again."))?;
            done(format!("Took out of the next commit (your edits are kept):\n{}", short_list(&targets, 20)), "git restore --staged")
        }
        G::Reword(msg) => {
            let dir = repo(ctx)?;
            let old = head(&dir).ok_or("No commits.")?;
            git(&dir, &["commit", "--amend", "--only", "-m", &msg])?;
            record_git(&format!("Changed the last commit message to “{msg}”"), steps(vec![gstep(&dir, &["reset", "--soft", &old])], false, "The old commit message is back."))?;
            done(format!("The last commit is now: {}", describe_commit(&dir, "HEAD").unwrap_or_default()), "git commit --amend --only -m")
        }
        G::AmendAdd(file) => {
            let dir = repo(ctx)?;
            let old = head(&dir).ok_or("No commits.")?;
            match &file {
                Some(f) => {
                    let p = need_path(&dir, f)?;
                    git(&dir, &["add", "--", &p])?;
                }
                None => {
                    git(&dir, &["add", "-A"])?;
                }
            }
            git(&dir, &["commit", "--amend", "--no-edit"])?;
            let files_now = git(&dir, &["show", "--stat", "--pretty=format:", "HEAD"]).unwrap_or_default();
            record_git("Added changes to the last commit", steps(vec![gstep(&dir, &["reset", "--soft", &old])], false, "The last commit is back to how it was; the added changes are still in your files."))?;
            done(format!("Added to the last commit. It now contains:\n{}", clip(&files_now, 25)), "git add; git commit --amend --no-edit")
        }
        G::Untrack(path) => {
            let dir = repo(ctx)?;
            git(&dir, &["rm", "-r", "--cached", "-q", "--", &path])?;
            let gi = dir.join(".gitignore");
            let backup = backup_file(&gi)?;
            let already = fs::read_to_string(&gi).unwrap_or_default().lines().any(|l| l.trim() == path || l.trim() == format!("/{path}"));
            let mut undo = vec![gstep(&dir, &["add", "-f", "--", &path])];
            if !already {
                append_line(&gi, &format!("/{path}"))?;
                undo.push(restore_step(&gi, &backup));
            }
            record_git(&format!("Stopped tracking {path} (kept the file)"), steps(undo, false, "Git tracks the file again."))?;
            done(format!("Git no longer tracks {path}; the file is still on your Mac{}. Say “save my work” to record this.", if already { "" } else { " and it's now in .gitignore" }), "git rm --cached; .gitignore")
        }
        G::Move(a, b) => {
            let dir = repo(ctx)?;
            let from = need_path(&dir, &a)?;
            let to = if b.contains('/') || !from.contains('/') { b.clone() } else { format!("{}/{b}", from.rsplit_once('/').map(|x| x.0).unwrap_or("")) };
            git(&dir, &["mv", "--", &from, &to])?;
            record_git(&format!("Renamed {from} to {to} in git"), steps(vec![gstep(&dir, &["mv", "--", &to, &from])], false, "The file has its old name again."))?;
            done(format!("Renamed {from} → {to}; git keeps its history. Say “save my work” to commit it."), "git mv")
        }
        G::Remove(path) => {
            let dir = repo(ctx)?;
            git(&dir, &["rm", "-r", "-q", "--", &path])?;
            record_git(&format!("Deleted {path} from the project"), steps(vec![gstep(&dir, &["restore", "--staged", "--worktree", "--source=HEAD", "--", &path])], false, "The file is back."))?;
            done(format!("Deleted {path}. Say “save my work” to commit that. “undo” brings it back."), "git rm")
        }
        // ----- Undoing -----
        G::Revert(sha) => {
            let dir = repo(ctx)?;
            let rev = sha.unwrap_or_else(|| "HEAD".into());
            let old = head(&dir).ok_or("No commits.")?;
            let out = git_out(&dir, &["revert", "--no-edit", &rev], 120, 65536)?;
            if out.code != Some(0) {
                return conflict_help(&dir, "revert", &out);
            }
            record_git(&format!("Reverted commit {rev}"), steps(vec![gstep(&dir, &["reset", "--keep", &old])], false, "The reversing commit is gone."))?;
            done(format!("Added a commit that reverses {rev}: {}\nSay “push my work” to put it on GitHub.", describe_commit(&dir, "HEAD").unwrap_or_default()), "git revert --no-edit")
        }
        G::RestoreDeleted(name) => {
            let dir = match repo(ctx) {
                Ok(d) => d,
                Err(_) => return Err(format!("{} isn't a git project, so git can't bring the file back. Look in the Trash (Finder › Go › Trash … ), or in Time Machine if you use it.", files::pretty(&working_folder(ctx)))),
            };
            if name.is_empty() {
                let deleted = git(&dir, &["ls-files", "--deleted"]).unwrap_or_default();
                let recent = git(&dir, &["log", "--diff-filter=D", "-n", "10", "--name-only", "--pretty=format:"]).unwrap_or_default();
                let mut list: Vec<String> = deleted.lines().chain(recent.lines()).filter(|l| !l.is_empty()).map(str::to_string).collect();
                list.dedup();
                return Err(format!("Which file? Say “I deleted <file>, get it back”. Recently deleted:\n{}", if list.is_empty() { "    (none found)".into() } else { short_list(&list, 15) }));
            }
            let suffix = format!("/{name}");
            let matches = |p: &str| p == name || p.ends_with(&suffix);
            let deleted_now: Vec<String> = git(&dir, &["ls-files", "--deleted"]).unwrap_or_default().lines().filter(|p| matches(p)).map(str::to_string).collect();
            let (path, source) = if let Some(p) = deleted_now.first() {
                (p.clone(), "HEAD".to_string())
            } else {
                let log = git(&dir, &["log", "--diff-filter=D", "--name-only", "--pretty=format:@%H"])?;
                let mut commit = String::new();
                let mut found = None;
                for line in log.lines() {
                    if let Some(c) = line.strip_prefix('@') {
                        commit = c.to_string();
                    } else if matches(line) {
                        found = Some((line.to_string(), format!("{commit}^")));
                        break;
                    }
                }
                found.ok_or_else(|| format!("{name} was never committed in this project, so git has no copy. Look in the Trash or Time Machine."))?
            };
            let abs = dir.join(&path);
            if abs.exists() {
                return done(format!("{path} is already there."), "file exists");
            }
            git(&dir, &["restore", &format!("--source={source}"), "--worktree", "--", &path])?;
            record_git(&format!("Restored deleted file {path}"), json!({"kind": "file", "path": abs, "backup": null}))?;
            done(format!("Restored {path} (the last saved version). Say “save my work” to keep it in the project."), format!("git restore --source={source} -- {path}"))
        }
        G::Reflog => {
            let dir = repo(ctx)?;
            let log = git(&dir, &["reflog", "-n", "30", "--date=relative", "--pretty=format:  %h  %<(15,trunc)%gd  %gs"])?;
            done(format!("Everything your project pointed to recently (newest first). Lost commits are almost always in here:\n{log}\n\nTo get one back, say “recover commit <id>”: OSBox makes a branch at that point, nothing is overwritten."), "git reflog -n 30")
        }
        G::RecoverAt(sha) => {
            let dir = repo(ctx)?;
            let kind = git(&dir, &["cat-file", "-t", &sha]).map_err(|_| format!("I can't find {sha}. Say “I lost my commits” to list what's recoverable."))?;
            if kind != "commit" {
                return Err(format!("{sha} isn't a commit."));
            }
            let short = git(&dir, &["rev-parse", "--short", &sha])?;
            let name = format!("recovered-{short}");
            git(&dir, &["branch", &name, &sha])?;
            record_git(&format!("Recovered commit {short} as branch {name}"), steps(vec![gstep(&dir, &["branch", "-D", &name])], false, "Removed the recovery branch."))?;
            done(format!("Saved it as branch {name}: {}\nSay “go to {name}” to look at it, or “merge {name}” to bring it into your branch.", describe_commit(&dir, &sha).unwrap_or_default()), "git branch recovered-<id> <id>")
        }
        G::Clean => {
            let dir = repo(ctx)?;
            let list = clean_list(&dir)?;
            if list.is_empty() {
                return done("Nothing to remove.", "git clean -n");
            }
            let paths: Vec<String> = list.iter().map(|p| dir.join(p.trim_end_matches('/')).display().to_string()).collect();
            let script = format!("ObjC.import('Foundation'); var fm = $.NSFileManager.defaultManager; var paths = {}; var n = 0; paths.forEach(function (p) {{ if (fm.trashItemAtURLResultingItemURLError($.NSURL.fileURLWithPath(p), null, null)) n++; }}); n", serde_json::to_string(&paths).map_err(|e| e.to_string())?);
            let moved = mac::jxa(&script)?;
            record_git(&format!("Moved {moved} untracked files from {} to the Trash", files::pretty(&dir)), Value::Null)?;
            let left = clean_list(&dir)?.len();
            done(format!("Moved {moved} files and folders to the Trash{}. To get one back, open the Trash and choose Put Back.", if left > 0 { format!(" ({left} couldn't be moved)") } else { String::new() }), "git clean -n -d; moved to Trash")
        }
        G::Squash(n, msg) => {
            let dir = repo(ctx)?;
            let old = head(&dir).ok_or("No commits.")?;
            let message = match msg {
                Some(m) => m,
                None => git(&dir, &["log", &format!("-{n}"), "--reverse", "--pretty=%s"])?.lines().collect::<Vec<_>>().join("; "),
            };
            let backup = backup_branch(&dir)?;
            git(&dir, &["reset", "--soft", &format!("HEAD~{n}")])?;
            git(&dir, &["commit", "-m", &message])?;
            record_git(&format!("Combined the last {n} commits"), steps(vec![gstep(&dir, &["reset", "--soft", &old]), gstep(&dir, &["branch", "-D", &backup])], false, "The commits are separate again."))?;
            done(format!("Combined {n} commits into one: {}\n(Backup of the old commits: branch {backup}.)", describe_commit(&dir, "HEAD").unwrap_or_default()), "git reset --soft HEAD~n; git commit")
        }
        G::RemoveSecret(list) => {
            let dir = repo(ctx)?;
            let files_list: Vec<String> = list.unwrap_or_default().lines().map(str::to_string).filter(|l| !l.is_empty()).collect();
            let old = head(&dir).ok_or("No commits.")?;
            let gi = dir.join(".gitignore");
            let backup = backup_file(&gi)?;
            for f in &files_list {
                git(&dir, &["rm", "--cached", "-q", "--", f])?;
                append_line(&gi, &format!("/{f}"))?;
            }
            git(&dir, &["add", "--", ".gitignore"])?;
            git(&dir, &["commit", "--amend", "--no-edit", "--allow-empty"])?;
            let mut reset_args = vec!["reset", "-q", old.as_str(), "--"];
            reset_args.extend(files_list.iter().map(String::as_str));
            reset_args.push(".gitignore");
            record_git("Took secret files out of the last commit", steps(vec![gstep(&dir, &["reset", "--soft", &old]), gstep(&dir, &reset_args), restore_step(&gi, &backup)], false, "The files are back in the last commit."))?;
            done(format!("Removed from the last commit and added to .gitignore:\n{}\nThe files are still on your Mac. Because it was never pushed, nobody else saw them.", short_list(&files_list, 10)), "git rm --cached; .gitignore; git commit --amend")
        }
        G::CherryPick(sha) => {
            let dir = repo(ctx)?;
            let old = head(&dir).ok_or("No commits.")?;
            let out = git_out(&dir, &["cherry-pick", &sha], 120, 65536)?;
            if out.code != Some(0) {
                return conflict_help(&dir, "cherry-pick", &out);
            }
            record_git(&format!("Copied commit {sha} onto {}", branch_label(&dir)), steps(vec![gstep(&dir, &["reset", "--keep", &old])], false, "The copied commit is gone."))?;
            done(format!("Copied it: {}", describe_commit(&dir, "HEAD").unwrap_or_default()), "git cherry-pick")
        }
        G::Bisect(step) => bisect(step, ctx),
        // ----- Branches -----
        G::RenameBranch { from, to } => {
            let dir = repo(ctx)?;
            let from = from.or_else(|| current_branch(&dir)).ok_or("Which branch?")?;
            git(&dir, &["branch", "-m", &from, &to])?;
            record_git(&format!("Renamed branch {from} to {to}"), steps(vec![gstep(&dir, &["branch", "-m", &to, &from])], false, "The branch has its old name again."))?;
            done(format!("Renamed branch {from} → {to}."), "git branch -m")
        }
        G::DeleteBranch(name) => {
            let dir = repo(ctx)?;
            let sha = git(&dir, &["rev-parse", &format!("refs/heads/{name}")])?;
            git(&dir, &["branch", "-D", &name])?;
            record_git(&format!("Deleted branch {name}"), steps(vec![gstep(&dir, &["branch", &name, &sha])], false, "The branch is back."))?;
            done(format!("Deleted branch {name} (it pointed to {}). “undo” brings it back.", &sha[..7.min(sha.len())]), "git branch -D")
        }
        G::Detached => {
            let dir = repo(ctx)?;
            if let Some(b) = current_branch(&dir) {
                return done(format!("You're on branch {b}, not in “detached HEAD”. All good."), "git branch --show-current");
            }
            let at = describe_commit(&dir, "HEAD").unwrap_or_default();
            let state = if bisecting(&dir) { "\nA bisect (bug search) is running; say “stop bisect” when finished." } else { "" };
            done(format!("“Detached HEAD” means you're looking at an old commit directly, not at a branch:\n  {at}{state}\nNew commits made here are easy to lose.\n• To keep working here, say “make a branch called my-fix” (keeps any changes).\n• To go back, say “go to {}”.", default_branch(&dir)), "git branch --show-current: empty")
        }
        G::CleanMerged => {
            let dir = repo(ctx)?;
            let list = merged_branches(&dir)?;
            let mut undo = vec![];
            let mut deleted = vec![];
            for b in &list {
                if let Ok(sha) = git(&dir, &["rev-parse", &format!("refs/heads/{b}")]) {
                    if git(&dir, &["branch", "-d", b]).is_ok() {
                        undo.push(gstep(&dir, &["branch", b, &sha]));
                        deleted.push(b.clone());
                    }
                }
            }
            record_git(&format!("Deleted {} merged branches", deleted.len()), steps(undo, false, "The branches are back."))?;
            done(format!("Deleted {} merged branches:\n{}", deleted.len(), short_list(&deleted, 30)), "git branch --merged; git branch -d")
        }
        G::WorktreeAdd(branch) => {
            let dir = repo(ctx)?;
            if branch.is_empty() {
                let b = git(&dir, &["branch", "--format=%(refname:short)"]).unwrap_or_default();
                return Err(format!("Which branch? Say “open <branch> in a second folder”. Branches:\n{}", indent(&b)));
            }
            let exists = git(&dir, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")]).is_ok() || git(&dir, &["rev-parse", "--verify", "--quiet", &format!("refs/remotes/origin/{branch}")]).is_ok();
            if !exists {
                return Err(format!("There's no branch called {branch}. Say “show branches”."));
            }
            if current_branch(&dir).as_deref() == Some(branch.as_str()) {
                return Err(format!("{branch} is already open in {}.", files::pretty(&dir)));
            }
            let repo_name = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "project".into());
            let safe: String = branch.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
            let path = dir.parent().unwrap_or(&dir).join(format!("{repo_name}-{safe}"));
            if path.exists() {
                return Err(format!("{} already exists.", files::pretty(&path)));
            }
            let p = path.display().to_string();
            git(&dir, &["worktree", "add", &p, &branch])?;
            record_git(&format!("Opened branch {branch} in a second folder {}", files::pretty(&path)), steps(vec![gstep(&dir, &["worktree", "remove", &p])], false, "Removed the second folder."))?;
            let _ = mac::open_path(&path, false);
            done(format!("Branch {branch} is now open in {} (shown in Finder). Changes there belong to {branch}; your main folder stays on {}. When done, say “remove worktree {branch}”.", files::pretty(&path), branch_label(&dir)), "git worktree add")
        }
        G::WorktreeList => {
            let dir = repo(ctx)?;
            done(format!("Folders for this project (path, commit, branch):\n{}", indent(&git(&dir, &["worktree", "list"])?)), "git worktree list")
        }
        G::WorktreeRemove(path) => {
            let dir = repo(ctx)?;
            let path = if path.starts_with('/') { PathBuf::from(path) } else { worktree_path(&dir, &path)? };
            git(&dir, &["worktree", "remove", &path.display().to_string()])?;
            record_git(&format!("Removed second folder {}", files::pretty(&path)), Value::Null)?;
            done(format!("Removed {}. The branch is still there.", files::pretty(&path)), "git worktree remove")
        }
        // ----- Combining -----
        G::Merge { branch, .. } => combine(ctx, &branch, false),
        G::UpdateFrom(base) => {
            let dir = repo(ctx)?;
            let base = base.unwrap_or_else(|| default_branch(&dir));
            let rebase = git(&dir, &["config", "--get", "pull.rebase"]).map(|v| v == "true").unwrap_or(false);
            combine(ctx, &base, rebase)
        }
        G::Keep { mine, file } => {
            let dir = repo(ctx)?;
            let state = in_progress(&dir).ok_or("Nothing is in progress.")?;
            let list = keep_files(&dir, &file)?;
            // During a rebase git's "ours" is the branch being rebased onto, so swap.
            let side = match (mine, state == "rebase") {
                (true, false) | (false, true) => "--ours",
                _ => "--theirs",
            };
            let mut undo = vec![];
            for f in &list {
                git(&dir, &["checkout", side, "--", f])?;
                git(&dir, &["add", "--", f])?;
                undo.push(gstep(&dir, &["update-index", "--unresolve", "--", f]));
                undo.push(gstep(&dir, &["checkout", "-m", "--", f]));
            }
            record_git(&format!("Kept {} version of {}", if mine { "my" } else { "their" }, list.join(", ")), steps(undo, false, "The conflict is back so you can choose again."))?;
            let left = conflicted(&dir);
            done(format!("Kept {} version of:\n{}\n{}", if mine { "your" } else { "their" }, short_list(&list, 20), if left.is_empty() { "No conflicts left. Say “I fixed the conflicts, continue”.".to_string() } else { format!("Still conflicting:\n{}", short_list(&left, 20)) }), format!("git checkout {side}; git add"))
        }
        G::Continue => {
            let dir = repo(ctx)?;
            let state = in_progress(&dir).ok_or("Nothing to continue: no merge, rebase, cherry-pick or revert is in progress.")?;
            let mut still = vec![];
            let mut fixed = vec![];
            for f in conflicted(&dir) {
                let text = fs::read_to_string(dir.join(&f)).unwrap_or_default();
                if text.lines().any(|l| l.starts_with("<<<<<<< ") || l.starts_with(">>>>>>> ") || l == "=======") {
                    still.push(f);
                } else {
                    fixed.push(f);
                }
            }
            if !still.is_empty() {
                return Err(format!("These files still have conflict markers (<<<<<<< ======= >>>>>>>):\n{}\nEdit them, or say “keep my version of <file>”.", short_list(&still, 20)));
            }
            if !fixed.is_empty() {
                let mut args = vec!["add", "--"];
                args.extend(fixed.iter().map(String::as_str));
                git(&dir, &args)?;
            }
            let out = git_out(&dir, &["-c", "core.editor=true", state, "--continue"], 120, 65536)?;
            if out.code != Some(0) {
                if !conflicted(&dir).is_empty() {
                    return conflict_help(&dir, state, &out);
                }
                return Err(explain_git(&out));
            }
            record_git(&format!("Finished the {state} after fixing conflicts"), Value::Null)?;
            let next = in_progress(&dir);
            done(match next { Some(s) => format!("Continued. The {s} is still going (more commits to apply); follow the next message."), None => format!("Done: the {state} is finished. {}", describe_commit(&dir, "HEAD").unwrap_or_default()) }, format!("git add; git {state} --continue"))
        }
        // ----- Remotes -----
        G::FixRejected => {
            let dir = repo(ctx)?;
            let backup = backup_branch(&dir)?;
            let out = git_out(&dir, &["pull", "--no-rebase", "--no-edit"], 180, 65536)?;
            if out.code != Some(0) {
                record_git(&format!("Started combining with GitHub (backup branch {backup})"), Value::Null)?;
                return conflict_help(&dir, "merge", &out);
            }
            let push = git_out(&dir, &["push"], 180, 65536)?;
            record_git(&format!("Fixed rejected push: merged GitHub's commits and pushed (backup branch {backup})"), Value::Null)?;
            if push.code != Some(0) {
                return Err(format!("Combined with GitHub's commits, but the push still failed.\n{}", explain_git(&push)));
            }
            done(format!("Fixed: combined GitHub's new commits with yours and uploaded. (Backup of before: branch {backup}.)"), "git pull --no-rebase; git push")
        }
        G::ForcePush => {
            let dir = repo(ctx)?;
            let up = upstream(&dir).ok_or("No upstream.")?;
            let name = format!("osbox/backup-remote-{}", now());
            git(&dir, &["branch", &name, "@{u}"])?;
            let out = git_out(&dir, &["push", "--force-with-lease"], 180, 65536)?;
            if out.code != Some(0) {
                let _ = git(&dir, &["branch", "-D", &name]);
                if out.stderr.contains("stale info") {
                    return Err("Someone pushed to GitHub since you last checked, so OSBox stopped (that's the safety check). Say “am I up to date with github” to look first.".into());
                }
                return Err(explain_git(&out));
            }
            record_git(&format!("Force-pushed to {up} (GitHub's previous version saved as {name})"), Value::Null)?;
            done(format!("Done: {up} now matches your branch. GitHub's previous version is saved here as branch {name}."), "git push --force-with-lease")
        }
        G::RemoteAdd(url) => {
            let dir = repo(ctx)?;
            if let Ok(existing) = git(&dir, &["remote", "get-url", "origin"]) {
                return Err(format!("This project is already linked to {existing}. To change it, say “change the github url to {url}”."));
            }
            git(&dir, &["remote", "add", "origin", &url])?;
            record_git(&format!("Linked the project to {url}"), steps(vec![gstep(&dir, &["remote", "remove", "origin"])], false, "The project is no longer linked."))?;
            done(format!("Linked to {url} as “origin”. Say “push my work” to upload your commits."), "git remote add origin")
        }
        G::RemoteSet(url) => {
            let dir = repo(ctx)?;
            let old = git(&dir, &["remote", "get-url", "origin"]).map_err(|_| "This project has no remote yet; say “link this project to <address>”.".to_string())?;
            git(&dir, &["remote", "set-url", "origin", &url])?;
            record_git(&format!("Changed the GitHub address to {url}"), steps(vec![gstep(&dir, &["remote", "set-url", "origin", &old])], false, "The old address is back."))?;
            done(format!("This project now pushes to {url} (was {old})."), "git remote set-url origin")
        }
        G::Protocol(to_ssh) => {
            let dir = repo(ctx)?;
            let old = git(&dir, &["remote", "get-url", "origin"]).map_err(|_| "This project isn't linked to GitHub.".to_string())?;
            let to_ssh = to_ssh.unwrap_or(old.starts_with("http"));
            let new = swap_url(&old, to_ssh).ok_or_else(|| format!("The address {old} is already {}.", if to_ssh { "SSH" } else { "HTTPS" }))?;
            git(&dir, &["remote", "set-url", "origin", &new])?;
            record_git(&format!("Switched the GitHub address to {}", if to_ssh { "SSH" } else { "HTTPS" }), steps(vec![gstep(&dir, &["remote", "set-url", "origin", &old])], false, "The old address is back."))?;
            let hint = if to_ssh && existing_pub_key().is_none() { "\nYou don't have an SSH key yet: say “set up github access”." } else { "" };
            done(format!("Now using {new}{hint}"), "git remote set-url origin")
        }
        G::RemoteRemove(name) => {
            let dir = repo(ctx)?;
            let name = name.unwrap_or_else(|| "origin".into());
            let url = git(&dir, &["remote", "get-url", &name])?;
            git(&dir, &["remote", "remove", &name])?;
            record_git(&format!("Disconnected from {name} ({url})"), steps(vec![gstep(&dir, &["remote", "add", &name, &url])], false, "The project is connected again."))?;
            done(format!("Disconnected from {url}. Nothing on GitHub changed."), "git remote remove")
        }
        G::SyncFork(url) => {
            let dir = repo(ctx)?;
            let mut undo = vec![];
            if git(&dir, &["remote", "get-url", "upstream"]).is_err() {
                let u = url.ok_or("Tell me the original project's address.")?;
                git(&dir, &["remote", "add", "upstream", &u])?;
                undo.push(gstep(&dir, &["remote", "remove", "upstream"]));
            }
            let out = git_out(&dir, &["fetch", "upstream"], 180, 65536)?;
            if out.code != Some(0) {
                return Err(explain_git(&out));
            }
            let head_ref = git(&dir, &["ls-remote", "--symref", "upstream", "HEAD"]).unwrap_or_default();
            let base = head_ref.lines().find_map(|l| l.strip_prefix("ref: refs/heads/")).and_then(|l| l.split_whitespace().next()).unwrap_or("main").to_string();
            let old = head(&dir).ok_or("No commits.")?;
            let backup = backup_branch(&dir)?;
            let m = git_out(&dir, &["merge", "--no-edit", &format!("upstream/{base}")], 120, 65536)?;
            if m.code != Some(0) {
                return conflict_help(&dir, "merge", &m);
            }
            undo.insert(0, gstep(&dir, &["reset", "--keep", &old]));
            record_git(&format!("Updated fork from upstream/{base} (backup {backup})"), steps(undo, false, "Back to before the fork update."))?;
            done(format!("Brought in the original project's latest {base}. Say “push my work” to update your fork on GitHub."), format!("git fetch upstream; git merge upstream/{base}"))
        }
        G::DeleteRemoteBranch(name) => {
            let dir = repo(ctx)?;
            let sha = git(&dir, &["rev-parse", "--verify", "--quiet", &format!("refs/remotes/origin/{name}")]).ok();
            let out = git_out(&dir, &["push", "origin", "--delete", &name], 120, 65536)?;
            if out.code != Some(0) {
                return Err(explain_git(&out));
            }
            let undo = sha.map(|s| steps(vec![gstep(&dir, &["push", "origin", &format!("{s}:refs/heads/{name}")])], false, "The branch is back on GitHub.")).unwrap_or(Value::Null);
            record_git(&format!("Deleted branch {name} on GitHub"), undo)?;
            done(format!("Deleted branch {name} on GitHub."), "git push origin --delete")
        }
        // ----- Stash -----
        G::StashShow(n) => {
            let dir = repo(ctx)?;
            let r = format!("stash@{{{n}}}");
            let stat = git(&dir, &["stash", "show", "--stat", "--include-untracked", &r]).map_err(|_| "There's no such saved change. Say “what did I put aside”.".to_string())?;
            let patch = git(&dir, &["stash", "show", "-p", "--no-color", &r]).unwrap_or_default();
            done(format!("Inside {r}:\n{stat}\n\n{}", clip(&patch, 120)), "git stash show -p")
        }
        G::StashDrop(n) => {
            let dir = repo(ctx)?;
            let r = format!("stash@{{{n}}}");
            let sha = git(&dir, &["rev-parse", &r])?;
            let msg = git(&dir, &["log", "-1", "--pretty=%gs", "-g", &r]).unwrap_or_else(|_| "Restored by OSBox".into());
            git(&dir, &["stash", "drop", &r])?;
            record_git(&format!("Deleted set-aside change {r}"), steps(vec![gstep(&dir, &["stash", "store", "-m", &msg, &sha])], false, "The set-aside change is back."))?;
            done("Deleted it. “undo” brings it back.", "git stash drop")
        }
        // ----- Tags -----
        G::Tag { name, message } => {
            let dir = repo(ctx)?;
            git(&dir, &["check-ref-format", &format!("refs/tags/{name}")]).map_err(|_| format!("“{name}” can't be a tag name."))?;
            let msg = message.unwrap_or_else(|| format!("Version {name}"));
            git(&dir, &["tag", "-a", &name, "-m", &msg])?;
            record_git(&format!("Tagged {} as {name}", branch_label(&dir)), steps(vec![gstep(&dir, &["tag", "-d", &name])], false, "The tag is removed."))?;
            done(format!("Marked the current commit as {name}. Say “upload my tags” to put it on GitHub."), "git tag -a")
        }
        G::Tags => {
            let dir = repo(ctx)?;
            let t = git(&dir, &["tag", "-n1", "--sort=-creatordate"])?;
            done(if t.is_empty() { "This project has no tags (version marks) yet. Say “tag this as v1.0”.".into() } else { format!("Versions (newest first):\n{}", indent(&clip(&t, 30))) }, "git tag -n")
        }
        G::PushTags(name) => {
            let dir = repo(ctx)?;
            let out = match &name {
                Some(n) => git_out(&dir, &["push", "origin", &format!("refs/tags/{n}")], 120, 65536)?,
                None => git_out(&dir, &["push", "origin", "--tags"], 120, 65536)?,
            };
            if out.code != Some(0) {
                return Err(explain_git(&out));
            }
            record_git(&format!("Uploaded {}", name.clone().map(|n| format!("tag {n}")).unwrap_or_else(|| "all tags".into())), Value::Null)?;
            done("Uploaded to GitHub.", "git push origin --tags")
        }
        G::DeleteTag { name, remote } => {
            let dir = repo(ctx)?;
            let sha = git(&dir, &["rev-parse", &format!("refs/tags/{name}")])?;
            git(&dir, &["tag", "-d", &name])?;
            let mut note = String::new();
            if remote {
                let out = git_out(&dir, &["push", "origin", "--delete", &format!("refs/tags/{name}")], 120, 65536)?;
                note = if out.code == Some(0) { " and on GitHub".into() } else { format!(" (GitHub: {})", first_line(&out.stderr)) };
            }
            record_git(&format!("Deleted tag {name}"), steps(vec![gstep(&dir, &["update-ref", &format!("refs/tags/{name}"), &sha])], false, "The tag is back on this Mac."))?;
            done(format!("Deleted tag {name} on this Mac{note}."), "git tag -d")
        }
        G::Zip(rev) => {
            let dir = repo(ctx)?;
            let rev = rev.or_else(|| git(&dir, &["describe", "--tags", "--abbrev=0"]).ok()).unwrap_or_else(|| "HEAD".into());
            git(&dir, &["rev-parse", "--verify", "--quiet", &format!("{rev}^{{commit}}")]).map_err(|_| format!("There's no version called {rev}. Say “show tags”."))?;
            let repo_name = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "project".into());
            let label: String = rev.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '-' }).collect();
            let mut out = files::home().join("Downloads").join(format!("{repo_name}-{label}.zip"));
            let mut i = 2;
            while out.exists() {
                out = files::home().join("Downloads").join(format!("{repo_name}-{label} ({i}).zip"));
                i += 1;
            }
            let o = out.display().to_string();
            git(&dir, &["archive", "--format=zip", &format!("--prefix={repo_name}-{label}/"), "-o", &o, &rev])?;
            let size = fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
            record_git(&format!("Exported {rev} as {}", files::pretty(&out)), json!({"kind": "file", "path": out, "backup": null}))?;
            let shown = mac::reveal(std::slice::from_ref(&out));
            done(format!("Saved {} ({}){}. It has the project's files at {rev}, without git history or ignored files.", files::pretty(&out), files::size(size), if shown { ", selected in Finder" } else { "" }), "git archive --format=zip")
        }
        // ----- Advanced -----
        G::Submodules => {
            let dir = repo(ctx)?;
            let out = git_out(&dir, &["submodule", "update", "--init", "--recursive"], 600, 65536)?;
            if out.code != Some(0) {
                return Err(explain_git(&out));
            }
            record_git("Downloaded sub-projects (submodules)", Value::Null)?;
            let status = git(&dir, &["submodule", "status", "--recursive"]).unwrap_or_default();
            done(format!("Sub-projects are downloaded:\n{}", indent(&status)), "git submodule update --init --recursive")
        }
        G::Lfs(pattern) => {
            let dir = repo(ctx)?;
            if git_out(&dir, &["lfs", "version"], 20, 4096).map(|o| o.code != Some(0)).unwrap_or(true) {
                return Err("Big file storage (Git LFS) isn't installed. Install it with Homebrew (brew install git-lfs), then ask again.".into());
            }
            git(&dir, &["lfs", "install", "--local"])?;
            let mut undo = vec![gstep(&dir, &["lfs", "uninstall", "--local"])];
            let mut text = "Big file storage (Git LFS) is on for this project.".to_string();
            if let Some(p) = pattern {
                git(&dir, &["lfs", "track", &p])?;
                undo.insert(0, gstep(&dir, &["lfs", "untrack", &p]));
                text.push_str(&format!(" Files matching {p} will be stored with LFS (recorded in .gitattributes). Say “save my work” to commit it."));
            } else {
                text.push_str(" Tell me which files, like “set up big file storage for *.psd”.");
            }
            record_git("Turned on Git LFS", steps(undo, false, "Git LFS is off again for this project."))?;
            let tracked = git(&dir, &["lfs", "track"]).unwrap_or_default();
            done(format!("{text}\n{}", tracked), "git lfs install --local; git lfs track")
        }
        G::Fsck => {
            let dir = repo(ctx)?;
            let out = git_out(&dir, &["fsck", "--no-progress", "--no-dangling"], 300, 65536)?;
            let problems: Vec<&str> = format!("{}\n{}", out.stdout, out.stderr).lines().filter(|l| !l.trim().is_empty() && !l.starts_with("Checking")).map(|_| "").collect();
            if out.code == Some(0) && problems.is_empty() {
                return done("The project's history is healthy: no damage found.", "git fsck --no-dangling");
            }
            done(format!("Git found problems:\n{}\n{}\n\nIf the project is on GitHub, the safest fix is to download a fresh copy (“clone <address>”) and copy over files you changed. Don't delete the damaged folder until that works.", indent(&clip(out.stdout.trim(), 30)), indent(&clip(out.stderr.trim(), 30))), "git fsck")
        }
        G::Tidy => {
            let dir = repo(ctx)?;
            let size = |d: &Path| git(d, &["count-objects", "-vH"]).ok().and_then(|c| c.lines().find_map(|l| l.strip_prefix("size-pack: ").map(str::to_string))).unwrap_or_else(|| "?".into());
            let before = size(&dir);
            let out = git_out(&dir, &["gc", "--quiet"], 600, 65536)?;
            if out.code != Some(0) {
                return Err(explain_git(&out));
            }
            let maint = git_out(&dir, &["maintenance", "start"], 60, 16384).map(|o| o.code == Some(0)).unwrap_or(false);
            record_git(&format!("Tidied up git in {}", files::pretty(&dir)), if maint { steps(vec![gstep(&dir, &["maintenance", "unregister"])], false, "Stopped scheduled git tidying for this project.") } else { Value::Null })?;
            done(format!("Tidied up: history size {before} → {}.{}", size(&dir), if maint { " Git will also keep it tidy in the background from now on." } else { "" }), "git gc; git maintenance start")
        }
        G::Purge(path) => {
            let dir = repo(ctx)?;
            let origin = git(&dir, &["remote", "get-url", "origin"]).ok();
            let name = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "project".into());
            let backup = backups()?.join(format!("{name}-before-purge-{}.git", now()));
            let b = backup.display().to_string();
            let d = dir.display().to_string();
            let out = git_out(&dir, &["clone", "--mirror", "--no-local", &d, &b], 600, 65536)?;
            if out.code != Some(0) {
                return Err(format!("Couldn't make the backup copy, so nothing was changed.\n{}", explain_git(&out)));
            }
            let run = git_out(&dir, &["filter-repo", "--invert-paths", "--path", &path, "--force"], 1200, 262144)?;
            if run.code != Some(0) {
                return Err(format!("git filter-repo failed. Your project is unchanged or can be restored from {}.\n{}", b, explain_git(&run)));
            }
            if let Some(u) = &origin {
                let _ = git(&dir, &["remote", "add", "origin", u]);
            }
            record_git(&format!("Erased {path} from all history (backup: {b})"), Value::Null)?;
            done(format!("Erased {path} from every commit. Full backup of the old history: {b}\nNext: say “force push” to replace GitHub's copy, and tell anyone else to download the project again. If it was a secret, change it."), "git clone --mirror (backup); git filter-repo --invert-paths --path")
        }
        G::Hooks => {
            let dir = repo(ctx)?;
            let hooks_path = git(&dir, &["config", "--get", "core.hooksPath"]).ok();
            let git_dir = git(&dir, &["rev-parse", "--git-path", "hooks"])?;
            let folder = match &hooks_path {
                Some(p) => dir.join(p),
                None => {
                    let g = PathBuf::from(&git_dir);
                    if g.is_absolute() { g } else { dir.join(g) }
                }
            };
            let mut active = vec![];
            if let Ok(entries) = fs::read_dir(&folder) {
                for e in entries.flatten() {
                    let n = e.file_name().to_string_lossy().to_string();
                    if !n.ends_with(".sample") && e.metadata().map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false) {
                        active.push(n);
                    }
                }
            }
            active.sort();
            let mut text = format!("Hooks folder: {}{}\n", files::pretty(&folder), if hooks_path.is_some() { " (set by core.hooksPath)" } else { "" });
            if active.is_empty() {
                text.push_str("Nothing runs automatically when you commit or push in this project.");
            } else {
                text.push_str(&format!("These run automatically:\n{}\n(pre-commit runs before each commit and can stop it; commit-msg checks the message; pre-push runs before uploading.)", active.iter().map(|a| format!("  {a}")).collect::<Vec<_>>().join("\n")));
            }
            if dir.join(".husky").exists() {
                text.push_str("\nThis project uses Husky (.husky folder) to manage its hooks.");
            }
            if dir.join(".pre-commit-config.yaml").exists() {
                text.push_str("\nThis project uses the pre-commit tool (.pre-commit-config.yaml).");
            }
            done(text, "core.hooksPath; ls .git/hooks")
        }
        G::Sparse(list) => {
            let dir = repo(ctx)?;
            if list.is_empty() {
                return Err("Which folders? Say “only download the docs folder”.".into());
            }
            let mut args = vec!["sparse-checkout", "set", "--"];
            args.extend(list.iter().map(String::as_str));
            git(&dir, &args)?;
            record_git(&format!("Limited the project to {}", list.join(", ")), steps(vec![gstep(&dir, &["sparse-checkout", "disable"])], false, "All folders are back."))?;
            done(format!("Now only these folders (plus files at the top level) are on your Mac: {}. Say “show all folders again” to undo.", list.join(", ")), "git sparse-checkout set")
        }
        G::SparseOff => {
            let dir = repo(ctx)?;
            git(&dir, &["sparse-checkout", "disable"])?;
            record_git("Showed all project folders again", Value::Null)?;
            done("All folders of the project are back.", "git sparse-checkout disable")
        }
        G::MakePatch => {
            let dir = repo(ctx)?;
            let name = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "project".into());
            let desk = files::home().join("Desktop");
            let diff = git(&dir, &["diff", "HEAD", "--binary"]).unwrap_or_default();
            let (path, what) = if !diff.trim().is_empty() {
                let mut p = desk.join(format!("{name}-changes.patch"));
                let mut i = 2;
                while p.exists() {
                    p = desk.join(format!("{name}-changes-{i}.patch"));
                    i += 1;
                }
                fs::write(&p, format!("{diff}\n")).map_err(|e| e.to_string())?;
                (p, "your uncommitted changes")
            } else {
                let out = git(&dir, &["format-patch", "-1", "HEAD", "-o", &desk.display().to_string()])?;
                (PathBuf::from(out.lines().last().unwrap_or("").trim()), "the last commit")
            };
            record_git(&format!("Saved a patch file {}", files::pretty(&path)), json!({"kind": "file", "path": path, "backup": null}))?;
            let shown = mac::reveal(std::slice::from_ref(&path));
            done(format!("Saved {what} as {}{}. Someone else can apply it with “apply this patch: <file>”.", files::pretty(&path), if shown { " (selected in Finder)" } else { "" }), "git diff HEAD --binary / git format-patch -1")
        }
        G::ApplyPatch(file) => {
            let dir = repo(ctx)?;
            let path = patch_file(&file, ctx)?;
            let p = path.display().to_string();
            git(&dir, &["apply", &p])?;
            record_git(&format!("Applied patch {}", files::pretty(&path)), steps(vec![gstep(&dir, &["apply", "-R", &p])], false, "The patch is reversed."))?;
            done("Applied. Say “show my changes” to review, then “save my work”.", "git apply --check; git apply")
        }
    }
}

/// Merge (or rebase) another branch into the current one, with a backup branch.
fn combine(ctx: &Context, other: &str, rebase: bool) -> Result<Outcome, String> {
    let dir = repo(ctx)?;
    let old = head(&dir).ok_or("No commits.")?;
    let current = branch_label(&dir);
    let backup = backup_branch(&dir)?;
    let (what, out) = if rebase { ("rebase", git_out(&dir, &["rebase", other], 180, 65536)?) } else { ("merge", git_out(&dir, &["merge", "--no-edit", other], 180, 65536)?) };
    if out.code != Some(0) {
        record_git(&format!("Started to {what} {other} into {current} (backup {backup})"), Value::Null)?;
        return conflict_help(&dir, what, &out);
    }
    record_git(&format!("{} {other} into {current}", if rebase { "Rebased onto" } else { "Merged" }), steps(vec![gstep(&dir, &["reset", "--keep", &old]), gstep(&dir, &["branch", "-D", &backup])], false, "Back to before the merge."))?;
    done(format!("Brought {other} into {current}. {}\n(Backup of before: branch {backup}.) “undo” goes back.", describe_commit(&dir, "HEAD").unwrap_or_default()), format!("git {what} {other}"))
}

fn bisect(step: Bisect, ctx: &Context) -> Result<Outcome, String> {
    let dir = repo(ctx)?;
    let report = |out: &str| -> String {
        if out.contains("is the first bad commit") {
            let sha = out.split_whitespace().next().unwrap_or("");
            format!("Found it! The first broken commit is:\n  {}\nSay “show commit {}” to see what changed, then “stop bisect” to go back to your branch.", describe_commit(&dir, sha).unwrap_or_else(|_| sha.into()), &sha[..sha.len().min(8)])
        } else {
            let steps_left = out.lines().find(|l| l.starts_with("Bisecting:")).unwrap_or("").to_string();
            format!("Now at: {}\n{steps_left}\nTest your app now. Then say “bisect good” if it works, or “bisect bad” if it's broken.", describe_commit(&dir, "HEAD").unwrap_or_default())
        }
    };
    match step {
        Bisect::Start(None) => {
            let log = git(&dir, &["log", "-n", "15", "--date=relative", "--pretty=format:  %h  %<(14,trunc)%ad  %s%d"])?;
            done(format!("OSBox can find the commit that broke it by testing versions in between (git bisect).\nTell me a commit or version where it still worked, like “bisect: it worked at a1b2c3d”. Recent commits:\n{log}"), "git log")
        }
        Bisect::Start(Some(good)) => {
            if has_changes(&dir) {
                return Err("You have unsaved changes. Say “save my changes for later” first, so testing old versions doesn't mix them in.".into());
            }
            git(&dir, &["bisect", "start"])?;
            git(&dir, &["bisect", "bad", "HEAD"])?;
            let out = git_out(&dir, &["bisect", "good", &good], 60, 65536)?;
            if out.code != Some(0) {
                let _ = git(&dir, &["bisect", "reset"]);
                return Err(explain_git(&out));
            }
            record_git("Started a bug search (git bisect)", Value::Null)?;
            done(report(&out.stdout), "git bisect start; bad HEAD; good <ref>")
        }
        Bisect::Good | Bisect::Bad => {
            if !bisecting(&dir) {
                return Err("No bug search is running. Say “when did this stop working” to start one.".into());
            }
            let word = if step == Bisect::Good { "good" } else { "bad" };
            let out = git_out(&dir, &["bisect", word], 60, 65536)?;
            if out.code != Some(0) {
                return Err(explain_git(&out));
            }
            done(report(&out.stdout), format!("git bisect {word}"))
        }
        Bisect::Stop => {
            if !bisecting(&dir) {
                return done("No bug search is running.", "no BISECT_LOG");
            }
            git(&dir, &["bisect", "reset"])?;
            record_git("Finished the bug search (git bisect reset)", Value::Null)?;
            done(format!("Stopped the bug search. You're back on {}.", branch_label(&dir)), "git bisect reset")
        }
    }
}

// =====================================================================
// Tests (pure routing and parsing; nothing here touches the Mac)
// =====================================================================

#[cfg(test)]
mod tests {
    use super::super::{router, Routed};
    use super::*;

    #[test]
    fn only_real_local_urls_skip_the_internet_preview() {
        for local in ["http://localhost:3000/api", "http://127.0.0.1", "https://localhost/x?y=1", "http://[::1]:8080/"] {
            assert!(is_local_url(local), "{local}");
        }
        for remote in ["http://evil.com/?x=://localhost", "http://localhost@evil.com/", "http://localhost.evil.com/", "http://evil.com/#://127.0.0.1", "https://example.com"] {
            assert!(!is_local_url(remote), "{remote}");
        }
    }

    use std::cell::RefCell;

    thread_local! {
        static FAILS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    fn fail(msg: String) {
        FAILS.with(|f| f.borrow_mut().push(msg));
    }

    /// Compares and records mismatches, so one test run lists every routing miss.
    macro_rules! eq {
        ($a:expr, $b:expr) => {{
            let (a, b) = ($a, $b);
            if a != b {
                fail(format!("{:?}\n      expected {:?}", a, b));
            }
        }};
    }

    fn finish() {
        let fails = FAILS.with(|f| std::mem::take(&mut *f.borrow_mut()));
        assert!(fails.is_empty(), "routing mismatches:\n  {}", fails.join("\n  "));
    }

    fn dev(text: &str) -> Action {
        match router::route(text) {
            Some(Routed::Act(Act::DevTools(a))) => a,
            other => {
                fail(format!("{text:?} → {other:?}"));
                Action::WhyNot("<miss>".into())
            }
        }
    }

    fn git_of(text: &str) -> G {
        match dev(text) {
            Action::Git(g) => g,
            Action::WhyNot(m) if m == "<miss>" => G::Hooks,
            other => {
                fail(format!("{text:?} → {other:?}"));
                G::Hooks
            }
        }
    }

    fn not_dev(text: &str) {
        if let Some(Routed::Act(Act::DevTools(a))) = router::route(text) {
            panic!("{text:?} was claimed by devtools: {a:?}");
        }
    }

    #[test]
    fn shell_rows() {
        eq!(dev("my terminal is stuck"), Action::Stuck);
        eq!(dev("terminal is stuck"), Action::Stuck); // "stop the server" is the project's Stop (it falls back to this help)
        eq!(dev("stop program 4321"), Action::StopProgram(4321));
        eq!(dev("kill process 999"), Action::StopProgram(999));
        eq!(dev("my terminal shows errors when it opens"), Action::RepairProfile);
        eq!(dev("fix my .zshrc"), Action::RepairProfile);
        eq!(dev("undo what I changed in zshrc"), Action::UndoProfile);
        eq!(dev("restore my .zprofile"), Action::UndoProfile);
        eq!(dev("save my API key: OPENAI_API_KEY=sk-abc123"), Action::SetEnv { name: "OPENAI_API_KEY".into(), value: "sk-abc123".into(), secret: true });
        eq!(dev("set environment variable NODE_ENV to development"), Action::SetEnv { name: "NODE_ENV".into(), value: "development".into(), secret: false });
        assert!(matches!(dev("save my api key for my apps"), Action::SetEnv { name, .. } if name.is_empty()));
        eq!(dev("what variables are set"), Action::ListEnv);
        eq!(dev("list environment variables"), Action::ListEnv);
        eq!(dev("make deploy.sh runnable"), Action::MakeRunnable("deploy.sh".into()));
        eq!(dev("chmod +x build.sh"), Action::MakeRunnable("build.sh".into()));
        eq!(dev("npm install -g fails with EACCES"), Action::NpmFix);
        eq!(dev("fix npm global permission"), Action::NpmFix);
        eq!(dev("macOS won't let me open this tool: ~/Downloads/ffmpeg"), Action::Unquarantine("~/Downloads/ffmpeg".into()));
        eq!(dev("it says developer cannot be verified for mytool.app"), Action::Unquarantine("mytool.app".into()));
        eq!(dev("what's running from terminal"), Action::Background);
        eq!(dev("show launch agents"), Action::Background);
        eq!(dev("turn this into a script I can rerun: npm install && npm run dev"), Action::SaveScript { name: "my-script".into(), commands: "npm install && npm run dev".into() });
        eq!(dev("what was that command I ran yesterday"), Action::SearchHistory { term: None, yesterday: true });
        eq!(dev("search my history for docker"), Action::SearchHistory { term: Some("docker".into()), yesterday: false });
        eq!(dev("use bash as my shell"), Action::SwitchShell("bash".into()));
        eq!(dev("change my default shell to zsh"), Action::SwitchShell("zsh".into()));
        finish();
    }

    #[test]
    fn setup_rows() {
        eq!(dev("is my mac ready for coding"), Action::DevReport);
        eq!(dev("check my developer setup"), Action::DevReport);
        eq!(dev("install developer tools"), Action::InstallDevTools);
        eq!(dev("install xcode command line tools"), Action::InstallDevTools);
        eq!(dev("install node"), Action::Install("node".into()));
        eq!(dev("install homebrew"), Action::Install("homebrew".into()));
        eq!(dev("install python"), Action::Install("python".into()));
        eq!(dev("set up github access"), Action::SshKey);
        eq!(dev("make an ssh key"), Action::SshKey);
        eq!(dev("test github access"), Action::TestGithub);
        eq!(dev("does my ssh key work"), Action::TestGithub);
        eq!(dev("what's using space from coding"), Action::DevSpace);
        eq!(dev("clean developer space"), Action::DevSpace);
        eq!(dev("clear npm cache"), Action::DevClean(Clean::Npm));
        eq!(dev("delete xcode derived data"), Action::DevClean(Clean::DerivedData));
        eq!(dev("delete old simulators"), Action::DevClean(Clean::Simulators));
        eq!(dev("delete node_modules in shop"), Action::DevClean(Clean::NodeModules(Some("shop".into()))));
        eq!(dev("where is my project called shop"), Action::FindProject(Some("shop".into())));
        eq!(dev("I lost my project shop"), Action::FindProject(Some("shop".into())));
        eq!(dev("list my projects"), Action::FindProject(None));
        eq!(dev("create a project called MyApp"), Action::NewProject("MyApp".into()));
        eq!(dev("make a new project folder named Shop2"), Action::NewProject("Shop2".into()));
        finish();
    }

    #[test]
    fn git_setup_and_viewing() {
        eq!(git_of("clone https://github.com/me/app"), G::Clone { url: "https://github.com/me/app".into(), shallow: false });
        eq!(git_of("clone it quickly, no history: git@github.com:me/app.git"), G::Clone { url: "git@github.com:me/app.git".into(), shallow: true });
        eq!(git_of("is this folder using git"), G::IsRepo);
        eq!(git_of("new projects should use main"), G::DefaultBranch("main".into()));
        eq!(git_of("set the default branch to master"), G::DefaultBranch("master".into()));
        eq!(git_of("stop opening vim for commit messages"), G::Editor("nano".into()));
        eq!(git_of("use nano as the git editor"), G::Editor("nano".into()));
        eq!(git_of("use textedit as the git editor"), G::Editor("textedit".into()));
        eq!(git_of("stop asking for my github password"), G::Keychain);
        eq!(git_of("stop committing .DS_Store"), G::IgnoreJunk);
        eq!(git_of("set up a global gitignore"), G::IgnoreJunk);
        eq!(git_of("pull should rebase"), G::PullMode(true));
        eq!(git_of("pull should always merge"), G::PullMode(false));
        eq!(git_of("fix line ending warnings"), G::LineEndings);
        eq!(git_of("make git st mean status"), G::Alias("st".into(), "status".into()));
        eq!(git_of("sign commits"), G::SignCommits);
        eq!(git_of("turn on commit signing"), G::SignCommits);
        eq!(git_of("show commit abc1234"), G::ShowCommit(Some("abc1234".into())));
        eq!(git_of("what's in commit 9f8e7d6"), G::ShowCommit(Some("9f8e7d6".into())));
        eq!(git_of("who changed app.js and when"), G::FileHistory("app.js".into()));
        eq!(git_of("history of src/main.rs"), G::FileHistory("src/main.rs".into()));
        eq!(git_of("who wrote line 20 of app.js"), G::Blame { file: "app.js".into(), from: Some(20), to: None });
        eq!(git_of("blame app.js lines 10 to 30"), G::Blame { file: "app.js".into(), from: Some(10), to: Some(30) });
        eq!(git_of("what's different between main and my branch"), G::Compare { base: Some("main".into()), other: None });
        eq!(git_of("compare main and login"), G::Compare { base: Some("main".into()), other: Some("login".into()) });
        eq!(git_of("am I up to date with github"), G::Fetch);
        eq!(git_of("is there anything new on github"), G::Fetch);
        eq!(git_of("find where 'apiKey' appears in the project"), G::SearchCode("apiKey".into()));
        eq!(git_of("why isn't app.log showing up"), G::WhyIgnored("app.log".into()));
        eq!(git_of("is debug.log ignored"), G::WhyIgnored("debug.log".into()));
        eq!(git_of("show app.js as it was last week"), G::OldVersion { file: "app.js".into(), when: "1 week ago".into() });
        eq!(git_of("show index.html as it was 3 days ago"), G::OldVersion { file: "index.html".into(), when: "3 day ago".into() });
        eq!(git_of("who works on this project"), G::Contributors);
        eq!(git_of("what version is this"), G::Describe);
        eq!(git_of("why is my repo so big"), G::RepoSize);
        finish();
    }

    #[test]
    fn git_saving_and_undoing() {
        eq!(git_of("only include these files: index.html style.css"), G::Stage(vec!["index.html".into(), "style.css".into()]));
        eq!(git_of("stage app.js"), G::Stage(vec!["app.js".into()]));
        eq!(git_of("unstage app.js"), G::Unstage(Some("app.js".into())));
        eq!(git_of("take config.json out of the commit"), G::Unstage(Some("config.json".into())));
        eq!(git_of("change my commit message to \"Fix login\""), G::Reword("Fix login".into()));
        eq!(git_of("fix the commit message to Add header"), G::Reword("Add header".into()));
        eq!(git_of("I forgot to add app.js to my commit"), G::AmendAdd(Some("app.js".into())));
        eq!(git_of("amend my commit"), G::AmendAdd(None));
        eq!(git_of("stop tracking .env but keep it"), G::Untrack(".env".into()));
        eq!(git_of("rename old.js to new.js in git"), G::Move("old.js".into(), "new.js".into()));
        eq!(git_of("remove notes.txt from the project"), G::Remove("notes.txt".into()));
        eq!(git_of("revert commit abc1234"), G::Revert(Some("abc1234".into())));
        eq!(git_of("undo that commit, it's already on github"), G::Revert(None));
        eq!(git_of("I deleted app.js, get it back"), G::RestoreDeleted("app.js".into()));
        // Without a code file named, a deleted file is looked for in the Trash (storage).
        eq!(git_of("I deleted app.js, get it back"), G::RestoreDeleted("app.js".into()));
        eq!(git_of("I lost some commits"), G::Reflog);
        eq!(git_of("recover lost work"), G::Reflog);
        eq!(git_of("recover commit 1a2b3c4"), G::RecoverAt("1a2b3c4".into()));
        eq!(git_of("delete files git doesn't know about"), G::Clean);
        eq!(git_of("remove untracked files"), G::Clean);
        eq!(git_of("combine my last 3 commits"), G::Squash(3, None));
        eq!(git_of("squash the last two commits"), G::Squash(2, None));
        eq!(git_of("I committed my api key"), G::RemoveSecret(None));
        eq!(git_of("I committed my .env file"), G::RemoveSecret(Some(".env".into())));
        eq!(git_of("cherry-pick abc1234"), G::CherryPick("abc1234".into()));
        eq!(git_of("bring that fix abc1234 to this branch"), G::CherryPick("abc1234".into()));
        eq!(git_of("when did this stop working"), G::Bisect(Bisect::Start(None)));
        eq!(git_of("bisect: it worked at a1b2c3d"), G::Bisect(Bisect::Start(Some("a1b2c3d".into()))));
        eq!(git_of("bisect good"), G::Bisect(Bisect::Good));
        eq!(git_of("bisect bad"), G::Bisect(Bisect::Bad));
        eq!(git_of("stop bisect"), G::Bisect(Bisect::Stop));
        finish();
    }

    #[test]
    fn git_branches_remotes_tags() {
        eq!(git_of("rename master to main"), G::RenameBranch { from: Some("master".into()), to: "main".into() });
        eq!(git_of("rename this branch to login-v2"), G::RenameBranch { from: None, to: "login-v2".into() });
        eq!(git_of("delete the old-login branch"), G::DeleteBranch("old-login".into()));
        eq!(git_of("remove branch feature-x"), G::DeleteBranch("feature-x".into()));
        eq!(git_of("git says detached HEAD"), G::Detached);
        eq!(git_of("delete branches already merged"), G::CleanMerged);
        eq!(git_of("open the login branch in a second folder"), G::WorktreeAdd("login".into()));
        eq!(git_of("list worktrees"), G::WorktreeList);
        eq!(git_of("remove worktree login"), G::WorktreeRemove("login".into()));
        eq!(git_of("merge my feature into main"), G::Merge { branch: "feature".into(), into: Some("main".into()) });
        eq!(git_of("merge login"), G::Merge { branch: "login".into(), into: None });
        eq!(git_of("bring main's changes into my branch"), G::UpdateFrom(Some("main".into())));
        eq!(git_of("update my branch from develop"), G::UpdateFrom(Some("develop".into())));
        eq!(git_of("keep my version of this file"), G::Keep { mine: true, file: None });
        eq!(git_of("keep mine for app.js"), G::Keep { mine: true, file: Some("app.js".into()) });
        eq!(git_of("keep their version"), G::Keep { mine: false, file: None });
        eq!(git_of("I fixed the conflicts, continue"), G::Continue);
        eq!(git_of("continue the rebase"), G::Continue);
        eq!(git_of("my push was rejected"), G::FixRejected);
        eq!(git_of("force push"), G::ForcePush);
        eq!(git_of("link this project to https://github.com/me/app"), G::RemoteAdd("https://github.com/me/app".into()));
        eq!(git_of("change the github url to https://github.com/me/new"), G::RemoteSet("https://github.com/me/new".into()));
        eq!(git_of("use ssh for github"), G::Protocol(Some(true)));
        eq!(git_of("use https for github instead of ssh"), G::Protocol(Some(false)));
        eq!(git_of("disconnect from github"), G::RemoteRemove(None));
        eq!(git_of("update my fork from the original"), G::SyncFork(None));
        eq!(git_of("sync my fork with https://github.com/orig/app"), G::SyncFork(Some("https://github.com/orig/app".into())));
        eq!(git_of("delete that login branch on github"), G::DeleteRemoteBranch("login".into()));
        eq!(git_of("delete remote branch old-ui"), G::DeleteRemoteBranch("old-ui".into()));
        eq!(git_of("what's in that stash"), G::StashShow(0));
        eq!(git_of("delete the stash"), G::StashDrop(0));
        eq!(git_of("delete that saved change"), G::StashDrop(0));
        eq!(git_of("tag this as v1.0"), G::Tag { name: "v1.0".into(), message: None });
        eq!(git_of("show tags"), G::Tags);
        eq!(git_of("upload my tags"), G::PushTags(None));
        eq!(git_of("remove tag v1.0"), G::DeleteTag { name: "v1.0".into(), remote: false });
        eq!(git_of("zip up v1.0"), G::Zip(Some("v1.0".into())));
        eq!(git_of("download the sub-projects"), G::Submodules);
        eq!(git_of("set up big file storage for *.psd"), G::Lfs(Some("*.psd".into())));
        eq!(git_of("is my repo corrupted"), G::Fsck);
        eq!(git_of("make git faster"), G::Tidy);
        eq!(git_of("remove secrets.txt from history"), G::Purge("secrets.txt".into()));
        eq!(git_of("what runs when i commit"), G::Hooks);
        eq!(git_of("only download the docs folder"), G::Sparse(vec!["docs".into()]));
        eq!(git_of("show all folders again"), G::SparseOff);
        eq!(git_of("make a patch file of my changes"), G::MakePatch);
        eq!(git_of("apply this patch: ~/Downloads/fix.patch"), G::ApplyPatch("~/Downloads/fix.patch".into()));
        finish();
    }

    #[test]
    fn ports_and_osbox_rows() {
        eq!(dev("port 3000 is in use"), Action::PortWho(3000));
        eq!(dev("what's on port 8080"), Action::PortWho(8080));
        eq!(dev("stop whatever is on port 3000"), Action::PortFree(3000));
        eq!(dev("free port 5173"), Action::PortFree(5173));
        eq!(dev("open my local app"), Action::OpenLocal(None)); // "open my app in the browser" is the project's Browser (same fallback)
        eq!(dev("open localhost:3000"), Action::OpenLocal(Some(3000)));
        eq!(dev("test my app on my iphone"), Action::Phone(None));
        eq!(dev("can other devices reach port 8080"), Action::Reachable(Some(8080)));
        eq!(dev("is my server reachable"), Action::Reachable(None));
        eq!(dev("call this api: https://api.example.com/users"), Action::HttpTest("https://api.example.com/users".into()));
        eq!(dev("is example.com's ssl valid"), Action::CertCheck("example.com".into()));
        eq!(dev("check the certificate for https://shop.example.org"), Action::CertCheck("shop.example.org".into()));
        eq!(dev("show what you did today"), Action::HistoryToday);
        eq!(dev("do that again"), Action::Repeat);
        eq!(dev("why can't you turn on filevault"), Action::WhyNot("turn on filevault".into()));
        eq!(dev("put my network settings back"), Action::RestoreSettings("network".into()));
        eq!(dev("restore my dns settings"), Action::RestoreSettings("dns".into()));
        finish();
    }

    #[test]
    fn leaves_other_requests_alone() {
        for text in [
            "increase volume", "mute", "brightness to 50%", "turn wifi off", "is wifi on", "turn power saver on",
            "find pdf files in downloads", "find files named invoice", "show me files in this folder", "open downloads",
            "what is my ip", "what is my public ip", "empty trash", "open safari", "help", "undo", "what did you change",
            "git status", "save my work with message \"x\"", "push my work", "which python", "show my path",
            "what does this command do: ls -la", "open terminal here", "undo my last commit", "show recent commits",
            "turn on dark mode", "why is my mac slow", "eject my usb drive", "my printer is offline", "is bluetooth on",
            "convert this pdf to text", "take a screenshot", "merge these pdfs", "clone my disk to the external drive",
            "why isn't report.pdf showing up in spotlight", "connect to https://vpn.example.com", "my usb port 2 is broken",
            "catch up with my email", "when was report.pdf created",
        ] {
            not_dev(text);
        }
    }

    #[test]
    fn parsing_helpers() {
        assert!(shaish("abc1234") && shaish("HEAD~2") && !shaish("1234567") && !shaish("feature"));
        assert!(fileish("app.js") && fileish(".env") && fileish("src/main.rs") && !fileish("v1.0") && !fileish("https://x.com/a") && !fileish("hello"));
        assert!(versionish("v1.0") && versionish("2.3.1") && !versionish("app.js"));
        assert_eq!(swap_url("https://github.com/me/app", true).as_deref(), Some("git@github.com:me/app.git"));
        assert_eq!(swap_url("git@github.com:me/app.git", false).as_deref(), Some("https://github.com/me/app.git"));
        assert_eq!(swap_url("git@github.com:me/app.git", true), None);
        let lsof = "p123\ncnode\nu501\nf20\nn127.0.0.1:3000\np859\ncControlCenter\nu501\nf10\nn*:5000\nf11\nn*:5000\n";
        let parsed = parse_lsof(lsof);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0], (123, "node".into(), 501, "127.0.0.1:3000".into()));
        assert_eq!(port_of(&parsed[1].3), Some(5000));
        assert!(local_only("127.0.0.1:3000") && local_only("[::1]:5173") && !local_only("*:8080"));
        assert_eq!(history_entry(": 1700000000:0;git status"), (Some(1700000000), "git status".into()));
        assert_eq!(history_entry("ls -la"), (None, "ls -la".into()));
        assert_eq!(mask("OPENAI_API_KEY", "sk-1234567890"), "sk-1•••••••• (hidden, 13 characters)");
        assert_eq!(mask("HOME", "/Users/me"), "/Users/me");
        assert_eq!(mask_command("export GITHUB_TOKEN=abc && ls"), "export GITHUB_TOKEN=•••• && ls");
        assert_eq!(status_meaning(404), "nothing at that address (check the path)");
        let (p, line, msg) = profile_error("/Users/me/.zshrc:12: command not found: nvmx").unwrap();
        assert!(p.ends_with(".zshrc") && line == 12 && msg.contains("nvmx"));
        let (_, line, _) = profile_error("/Users/me/.zprofile:source:3: no such file or directory: x").unwrap();
        assert_eq!(line, 3);
        assert!(profile_error("random text").is_none());
        assert_eq!(env_pair("save my key: API_TOKEN=\"abc def\""), Some(("API_TOKEN".into(), "abc def".into())));
        assert_eq!(why_not("turn on filevault").contains("FileVault"), true);
        assert!(why_not("make coffee").contains("make coffee"));
        assert!(script_text(Path::new("/tmp/x y"), "npm i && npm start").contains("cd '/tmp/x y'"));
    }

    #[test]
    fn say_it_covers_actions() {
        assert_eq!(say_it(&Action::PortFree(3000)).as_deref(), Some("free port 3000"));
        assert_eq!(say_it(&Action::Git(G::Tidy)).as_deref(), Some("make git faster"));
        assert!(say_it(&Action::DevReport).is_some());
    }
}

