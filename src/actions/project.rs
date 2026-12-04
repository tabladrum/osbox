//! The coding project in the current folder: what it is, and how to run, test,
//! build and stop it, without knowing any commands.
//!
//! "run my app" looks at the folder (the terminal's folder for `o`, else the front
//! Finder window): package.json scripts, Cargo.toml, Python, Go, Swift or a plain
//! index.html, and proposes the right command as a normal previewed command.
use super::shell::ShellAct;
use super::{devtools, done, files, git::GitAct, mac, router::Req, Context, Outcome};
use std::path::{Path, PathBuf};

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum Action {
    /// What kind of project this is and what can be done with it.
    Info,
    Run,
    Test,
    Build,
    Install,
    /// Stop the server this project started (after a preview).
    Stop,
    /// Is the app's server running, and at which address?
    Running,
    /// Open the running app in the browser.
    Browser,
    /// Start Claude Code in this project (in Terminal).
    Claude,
    /// Open the project in an editor: "vs code", "cursor", "xcode", or the default.
    Editor(Option<String>),
    /// A fixed answer.
    Explain(#[serde(deserialize_with = "crate::actions::typed::static_str")] crate::actions::typed::Fixed),
}

pub const HELP: (&str, &[&str], &str) = (
    "Your coding project",
    &["project", "coding", "code", "app", "vibe", "claude", "dev", "develop"],
    "  what is this project · run my app · run the tests · install dependencies · build my app
  is my app running · show my app in the browser · stop my app
  start claude here · open this project in vs code
  what changed · save a checkpoint · undo what claude did · put my project on github
  (paste any error from Terminal or Claude and OSBox explains it)",
);

// ---------- Routing ----------

pub fn route(r: &Req) -> Option<Action> {
    if r.ph("dev server") && r.starts("is") && r.any(&["working", "running"]) {
        return Some(Action::Running);
    }
    if r.has("website") && r.has("locally") && r.any(&["running", "start", "run"]) {
        return Some(Action::Run);
    }
    let mine = r.any_ph(&["my app", "my project", "this project", "the project", "my code", "my site", "my website", "this app", "the app", "my server", "the server", "dev server", "this repo", "my program", "my game", "my api", "this code"]);
    let first = r.w.first().map(String::as_str).unwrap_or("");
    // Problems first: "my app won't start", "the server isn't working".
    if mine && r.any(&["won't", "wont", "doesn't", "doesnt", "isn't", "isnt", "not", "broken", "crashes", "crashed", "error", "errors", "fails", "failing", "stuck"]) && r.any(&["start", "run", "work", "working", "load", "loading", "open", "build", "compile", "broken", "crashes", "crashed", "error", "errors", "fails", "failing", "stuck"]) && !r.any(&["how", "port"]) {
        return Some(Action::Explain("Let's find out why. The fastest way:\n  1. Say “run my app”: it starts in Terminal, where the error appears.\n  2. Copy the red error lines and paste them here: OSBox explains them and offers the fix.\nCommon causes OSBox can fix directly: “install dependencies” (missing packages), “what's using port 3000” (the address is taken), “is my mac ready for coding” (a missing tool).\nIf Claude Code made the change that broke it, say “what changed”, or “undo what claude did”."));
    }
    if r.any_ph(&["what is this project", "what's this project", "whats this project", "what kind of project", "what type of project", "about this project", "describe this project", "project info", "project summary", "what is this folder", "what's in this project", "what can i do with this project", "explain this project", "tell me about this project", "tell me about my project"]) {
        return Some(Action::Info);
    }
    // Claude Code in this project.
    if r.has("claude") && (matches!(first, "start" | "open" | "launch" | "run" | "use") || r.any(&["here", "folder", "project"])) && !r.any(&["install", "uninstall", "update", "version", "missing", "found", "setup", "change", "changed", "did", "undo"]) {
        return Some(Action::Claude);
    }
    // Editors.
    let editor = [("vs code", "vs code"), ("vscode", "vs code"), ("visual studio code", "vs code"), ("cursor", "cursor"), ("xcode", "xcode"), ("zed", "zed"), ("sublime", "sublime text"), ("windsurf", "windsurf")].into_iter().find(|(w, _)| r.ph(w)).map(|(_, e)| e.to_string());
    if matches!(first, "open" | "edit" | "show") && (editor.is_some() && r.any(&["this", "project", "here", "folder", "in", "it"]) || r.any_ph(&["open my project", "open this project", "open the project", "open my code", "edit my code", "open the code"])) && !r.any(&["file", "settings", "claude"]) {
        return Some(Action::Editor(editor));
    }
    // Running, testing, building, installing.
    let run_verb = matches!(first, "run" | "start" | "launch" | "serve" | "boot" | "preview") || r.any_ph(&["how do i run", "how do i start", "how to run", "how to start", "start up", "spin up", "fire up", "get my app running", "get it running", "see my app", "try my app"]);
    if r.any(&["test", "tests"]) && (mine || matches!(first, "run" | "test") || r.ph("run tests")) && !r.any(&["speed", "internet", "github", "ssh", "microphone", "camera", "printer", "connection", "network", "iphone", "phone", "ipad", "device"]) {
        return Some(Action::Test);
    }
    if (matches!(first, "install" | "get" | "download" | "add") || r.ph("npm install")) && r.any_ph(&["dependencies", "the packages", "packages", "node modules", "node_modules", "requirements", "what it needs", "what the project needs", "the libraries"]) && r.w.len() <= 6 {
        return Some(Action::Install);
    }
    if matches!(first, "build" | "compile") && (mine || r.w.len() <= 3) && !r.any(&["cache", "caches", "folder"]) {
        return Some(Action::Build);
    }
    if (matches!(first, "stop" | "kill" | "quit" | "end" | "close" | "shut") || r.ph("turn off")) && (mine || r.any_ph(&["dev server", "local server", "localhost", "npm run dev"])) {
        return Some(Action::Stop);
    }
    if (mine || r.has("localhost")) && (r.any_ph(&["running", "is it up", "still up", "started", "localhost address", "local address", "what address", "what url", "which port", "what port"]) && (r.starts("is") || r.any(&["what", "what's", "whats", "which", "where"]))) {
        return Some(Action::Running);
    }
    if mine && r.any(&["browser", "safari", "chrome"]) && r.any(&["show", "open", "see", "view", "preview"]) || r.any_ph(&["open my app", "show my app", "see my app in", "view my app", "preview my app", "open my site", "show my site", "show my website"]) {
        return Some(Action::Browser);
    }
    if run_verb && (mine || r.any_ph(&["dev server", "local server", "it locally", "locally"])) && !r.any(&["tests", "test", "shortcut", "script:", "claude"]) {
        return Some(Action::Run);
    }
    if r.any(&["deploy", "publish", "host", "ship"]) && mine || r.any_ph(&["put my app online", "put my site online", "put it online", "make my app live", "go live"]) {
        return Some(Action::Explain("OSBox works offline, so it can't publish your app for you. The usual path:\n  1. Say “put my project on github” (OSBox walks you through it).\n  2. Connect that GitHub project to a host: Vercel or Netlify for websites and Node apps, GitHub Pages for plain HTML, Render or Fly.io for servers. They publish every time you say “push my work”.\nAsk Claude Code “deploy this to Vercel” and paste any command it suggests here: OSBox checks it before running."));
    }
    if r.has("github") && r.any(&["put", "upload", "publish", "add", "get", "move", "back", "backup"]) && (mine || r.any(&["it", "this"])) && !r.any(&["key", "access", "ssh"]) {
        return Some(Action::Explain("To put this project on GitHub:\n  1. “save my work” (OSBox makes it a git project first if it isn't one: “make this folder a git project”).\n  2. On github.com, click + › New repository, name it, and create it empty. Copy its address.\n  3. Say “link this project to <that address>”.\n  4. Say “push my work”. The first time, “set up github access” creates the key GitHub needs.\nAfter that, “push my work” uploads your saved changes."));
    }
    None
}

// ---------- Understanding the folder ----------

#[derive(Debug)]
struct Project {
    root: PathBuf,
    kind: &'static str,
    name: String,
    run: Option<String>,
    test: Option<String>,
    build: Option<String>,
    install: Option<String>,
    /// Packages not installed yet (node_modules or a virtualenv is missing).
    needs_install: bool,
    /// Runs until stopped (a server), so it belongs in Terminal.
    scripts: Vec<String>,
}

/// The name of the coding project a folder belongs to, if any.
pub fn name_of(dir: &Path) -> Option<String> {
    detect(dir).map(|p| p.name)
}

fn here(ctx: &Context) -> PathBuf {
    ctx.cwd.clone().or_else(mac::finder_folder).unwrap_or_else(files::home)
}

/// The project containing `start`: the nearest folder upwards with a project file.
fn detect(start: &Path) -> Option<Project> {
    let home = files::home();
    let mut dir = Some(start);
    while let Some(d) = dir {
        if let Some(p) = detect_in(d) {
            return Some(p);
        }
        // Never treat the home folder or anything above it as a project.
        if d == home || d.parent().is_none() {
            break;
        }
        dir = d.parent();
    }
    None
}

fn detect_in(d: &Path) -> Option<Project> {
    let has = |f: &str| d.join(f).exists();
    let name = d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "project".into());
    let base = |kind: &'static str| Project { root: d.to_path_buf(), kind, name: name.clone(), run: None, test: None, build: None, install: None, needs_install: false, scripts: vec![] };
    if has("package.json") {
        let json: serde_json::Value = std::fs::read_to_string(d.join("package.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let scripts: Vec<String> = json["scripts"].as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
        let pm = if has("pnpm-lock.yaml") { "pnpm" } else if has("yarn.lock") { "yarn" } else if has("bun.lockb") || has("bun.lock") { "bun" } else { "npm" };
        let script = |s: &str| scripts.iter().any(|x| x == s);
        let run = ["dev", "start", "serve", "preview"].into_iter().find(|s| script(s)).map(|s| if s == "start" && pm == "npm" { "npm start".to_string() } else { format!("{pm} run {s}") });
        let run = run.or_else(|| json["main"].as_str().map(|m| format!("node {m}"))).or_else(|| has("index.js").then(|| "node index.js".to_string()));
        let deps = json["dependencies"].as_object().is_some_and(|m| !m.is_empty()) || json["devDependencies"].as_object().is_some_and(|m| !m.is_empty());
        let framework = ["next", "vite", "react", "vue", "svelte", "astro", "express", "electron", "expo"].into_iter().find(|f| json["dependencies"][f].is_string() || json["devDependencies"][f].is_string());
        let kind = match framework {
            Some("next") => "Next.js (web app)",
            Some("vite") => "Vite (web app)",
            Some("react") => "React (web app)",
            Some("vue") => "Vue (web app)",
            Some("svelte") => "Svelte (web app)",
            Some("astro") => "Astro (website)",
            Some("express") => "Node.js server (Express)",
            Some("electron") => "Electron (desktop app)",
            Some("expo") => "Expo (phone app)",
            _ => "Node.js",
        };
        return Some(Project {
            name: json["name"].as_str().filter(|n| !n.is_empty()).map(str::to_string).unwrap_or_else(|| name.clone()),
            run,
            test: script("test").then(|| format!("{pm} test")),
            build: script("build").then(|| format!("{pm} run build")),
            install: Some(format!("{pm} install")),
            needs_install: deps && !has("node_modules"),
            scripts,
            ..base(kind)
        });
    }
    if has("Cargo.toml") {
        return Some(Project { run: Some("cargo run".into()), test: Some("cargo test".into()), build: Some("cargo build".into()), ..base("Rust") });
    }
    if has("manage.py") || has("pyproject.toml") || has("requirements.txt") || has("app.py") || has("main.py") {
        let venv = [".venv", "venv", "env"].into_iter().find(|v| d.join(v).join("bin/python").exists());
        // No virtual environment yet: installing creates .venv, so the app must run
        // with that Python (the system one wouldn't see the installed packages).
        let will_make_venv = venv.is_none() && (has("requirements.txt") || has("pyproject.toml"));
        let py = venv.map(|v| format!("{v}/bin/python")).unwrap_or_else(|| if will_make_venv { ".venv/bin/python".into() } else { "python3".into() });
        let run = if has("manage.py") {
            Some(format!("{py} manage.py runserver"))
        } else {
            ["app.py", "main.py", "run.py", "server.py"].into_iter().find(|f| has(f)).map(|f| format!("{py} {f}"))
        };
        let install = if has("requirements.txt") {
            Some(if venv.is_some() { format!("{py} -m pip install -r requirements.txt") } else { "python3 -m venv .venv && .venv/bin/python -m pip install -r requirements.txt".to_string() })
        } else if has("pyproject.toml") {
            Some(if venv.is_some() { format!("{py} -m pip install -e .") } else { "python3 -m venv .venv && .venv/bin/python -m pip install -e .".to_string() })
        } else {
            None
        };
        let tests = has("tests") || has("test") || has("pytest.ini");
        return Some(Project {
            run,
            test: if has("manage.py") { Some(format!("{py} manage.py test")) } else { tests.then(|| format!("{py} -m pytest")) },
            needs_install: install.is_some() && venv.is_none(),
            install,
            ..base(if has("manage.py") { "Python (Django web app)" } else { "Python" })
        });
    }
    if has("go.mod") {
        return Some(Project { run: Some("go run .".into()), test: Some("go test ./...".into()), build: Some("go build ./...".into()), ..base("Go") });
    }
    if has("Package.swift") {
        return Some(Project { run: Some("swift run".into()), test: Some("swift test".into()), build: Some("swift build".into()), ..base("Swift") });
    }
    if has("Gemfile") {
        return Some(Project { run: has("bin/rails").then(|| "bin/rails server".to_string()), install: Some("bundle install".into()), ..base("Ruby") });
    }
    if has("Makefile") {
        let text = std::fs::read_to_string(d.join("Makefile")).unwrap_or_default();
        let target = |t: &str| text.lines().any(|l| l.starts_with(&format!("{t}:")));
        return Some(Project {
            run: ["run", "dev", "start", "serve"].into_iter().find(|t| target(t)).map(|t| format!("make {t}")),
            test: target("test").then(|| "make test".to_string()),
            build: Some(if target("build") { "make build".into() } else { "make".into() }),
            ..base("Makefile project")
        });
    }
    if has("index.html") {
        return Some(Project { run: Some("python3 -m http.server 8000".into()), ..base("website (plain HTML)") });
    }
    None
}

/// Where OSBox remembers the last project it worked in, so "run my app" works from
/// the bar even when the project's folder isn't the front Finder window.
fn last_project_file() -> Option<PathBuf> {
    if std::env::var_os("OSBOX_JOURNAL").is_some() {
        // Test runs keep their own journal; they don't touch the remembered project.
        return None;
    }
    Some(dirs::data_dir()?.join("osbox").join("last-project.txt"))
}

fn need(ctx: &Context) -> Result<Project, String> {
    let dir = here(ctx);
    if let Some(p) = detect(&dir) {
        if let Some(file) = last_project_file() {
            let _ = std::fs::create_dir_all(file.parent().unwrap_or(&file));
            let _ = std::fs::write(file, p.root.to_string_lossy().as_bytes());
        }
        return Ok(p);
    }
    // Not in a project right now: the one worked in last.
    if let Some(p) = last_project_file().and_then(|f| std::fs::read_to_string(f).ok()).map(|t| PathBuf::from(t.trim())).filter(|d| d.is_dir()).and_then(|d| detect_in(&d)) {
        return Ok(p);
    }
    detect(&dir).ok_or_else(|| {
        format!(
            "{} doesn't look like a coding project (no package.json, Cargo.toml, Python files, go.mod or index.html here).\nOpen your project's folder (in Terminal: cd to it and use o there; in the app: open it in Finder), then ask again. To start a new one, say “create a new project called myapp”.",
            files::pretty(&dir)
        )
    })
}

/// A command as a normal previewed command, run from the project's folder.
fn command(p: &Project, cmd: &str, terminal: bool, ctx: &Context) -> Result<Outcome, String> {
    let full = if here(ctx) == p.root { cmd.to_string() } else { format!("cd {} && {cmd}", crate::native::quote(&p.root.to_string_lossy())) };
    let act = if terminal { ShellAct::RunInTerminal(full) } else { ShellAct::Run(full) };
    super::shell::start(act, ctx)
}

// ---------- Servers this project is running ----------

struct Server {
    pid: u32,
    name: String,
    port: u16,
}

/// Programs listening on a local port whose working folder is inside the project.
fn servers(root: &Path) -> Vec<Server> {
    let out = mac::cmd("/usr/sbin/lsof", &["-nP", "-iTCP", "-sTCP:LISTEN", "-Fpcn"]).unwrap_or_default();
    let mut found: Vec<Server> = vec![];
    let (mut pid, mut name) = (0u32, String::new());
    for line in out.lines() {
        match line.split_at(1.min(line.len())) {
            ("p", v) => pid = v.parse().unwrap_or(0),
            ("c", v) => name = v.to_string(),
            ("n", v) => {
                if let Some(port) = v.rsplit(':').next().and_then(|p| p.parse::<u16>().ok()) {
                    if pid != 0 && !found.iter().any(|s| s.pid == pid && s.port == port) {
                        found.push(Server { pid, name: name.clone(), port });
                    }
                }
            }
            _ => {}
        }
    }
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    found.retain(|s| {
        mac::cmd("/usr/sbin/lsof", &["-a", "-p", &s.pid.to_string(), "-d", "cwd", "-Fn"])
            .ok()
            .and_then(|o| o.lines().find_map(|l| l.strip_prefix('n').map(PathBuf::from)))
            .is_some_and(|cwd| cwd.starts_with(&root))
    });
    found.sort_by_key(|s| s.port);
    found.dedup_by_key(|s| s.port);
    found
}

// ---------- Actions ----------

pub fn start(a: Action, ctx: &Context) -> Result<Outcome, String> {
    match a {
        Action::Explain(text) => done(text, "Built-in guidance"),
        Action::Info => info(ctx),
        Action::Run => {
            let p = need(ctx)?;
            let Some(run) = p.run.clone() else {
                return Err(format!("I can see this is a {} project ({}), but not how it starts. Ask Claude Code “how do I run this project?” and paste the command here: OSBox checks it and runs it.", p.kind, p.name));
            };
            if let Some(s) = servers(&p.root).first() {
                super::item(&format!("http://localhost:{}", s.port), "your app, already running", &format!("url:http://localhost:{}", s.port), None);
                return done(format!("{} is already running at http://localhost:{} ({}). Say “show my app in the browser”, or “stop my app” to stop it.", p.name, s.port, s.name), "lsof: listening process in the project folder");
            }
            // Packages first, when they aren't installed yet.
            let cmd = match (&p.install, p.needs_install) {
                (Some(install), true) => format!("{install} && {run}"),
                _ => run,
            };
            command(&p, &cmd, true, ctx)
        }
        Action::Test => {
            let p = need(ctx)?;
            match &p.test {
                Some(t) => command(&p, t, true, ctx),
                None => Err(format!("{} ({}) has no tests set up that I can find. Ask Claude Code “add tests for this project”, then say “run the tests”.", p.name, p.kind)),
            }
        }
        Action::Build => {
            let p = need(ctx)?;
            match &p.build {
                Some(b) => command(&p, b, true, ctx),
                None => Err(format!("{} ({}) doesn't have a build step: just say “run my app”.", p.name, p.kind)),
            }
        }
        Action::Install => {
            let p = need(ctx)?;
            match &p.install {
                Some(i) => command(&p, i, true, ctx),
                None => Err(format!("{} ({}) manages its packages itself: they're fetched when you say “run my app” or “build my app”.", p.name, p.kind)),
            }
        }
        Action::Claude => {
            let p = need(ctx).ok();
            let installed = super::shell::which_path("claude").is_some();
            if !installed {
                return done("Claude Code isn't installed yet. Say “how do I install claude code” for the steps.", "whence claude: not found");
            }
            match p {
                Some(p) => command(&p, "claude", true, ctx),
                None => super::shell::start(ShellAct::RunInTerminal("claude".into()), ctx),
            }
        }
        Action::Stop => {
            // No project, or nothing of its own running: how to stop one in Terminal.
            let Ok(p) = need(ctx) else { return devtools::start(devtools::Action::Stuck, ctx) };
            let list = servers(&p.root);
            match list.as_slice() {
                [] => match devtools::start(devtools::Action::Stuck, ctx) {
                    Ok(Outcome::Done { text, debug }) => done(format!("Nothing from {} is running a server right now.\n\n{text}", p.name), debug),
                    other => other,
                },
                [one] => devtools::start(devtools::Action::StopProgram(one.pid), ctx),
                many => {
                    for s in many {
                        super::item(&format!("{} on port {}", s.name, s.port), &format!("program {}", s.pid), &format!("ask:stop program {}", s.pid), None);
                    }
                    done(format!("{} is running {} servers:\n{}\nSay “stop program <number>” for the one to stop.", p.name, many.len(), many.iter().map(|s| format!("  {} on port {} (program {})", s.name, s.port, s.pid)).collect::<Vec<_>>().join("\n")), "lsof")
                }
            }
        }
        Action::Running => {
            let p = need(ctx)?;
            let list = servers(&p.root);
            if list.is_empty() {
                return done(format!("{} isn't running. Say “run my app” to start it.", p.name), "lsof: no listening process in the project folder");
            }
            for s in &list {
                super::item(&format!("http://localhost:{}", s.port), &format!("{} · click to open in your browser", s.name), &format!("url:http://localhost:{}", s.port), None);
            }
            done(format!("{} is running:\n{}\nSay “show my app in the browser” or “stop my app”.", p.name, list.iter().map(|s| format!("  http://localhost:{}  ({})", s.port, s.name)).collect::<Vec<_>>().join("\n")), "lsof: listening processes in the project folder")
        }
        Action::Browser => {
            // Outside a project: the general "open my local app" action.
            let Ok(p) = need(ctx) else { return devtools::start(devtools::Action::OpenLocal(None), ctx) };
            match servers(&p.root).first() {
                Some(s) => {
                    let url = format!("http://localhost:{}", s.port);
                    mac::cmd("/usr/bin/open", &[&url])?;
                    done(format!("Opened {url} in your browser."), format!("open {url}"))
                }
                None if p.kind.starts_with("website") && p.root.join("index.html").exists() => {
                    mac::open_path(&p.root.join("index.html"), false)?;
                    done("Opened index.html in your browser.", "open index.html")
                }
                None => done(format!("{} isn't running yet, so there's nothing to show. Say “run my app” first; when it's up, ask again.", p.name), "lsof: no listening process"),
            }
        }
        Action::Editor(which) => {
            let root = need(ctx).map(|p| p.root).unwrap_or_else(|_| here(ctx));
            let order: Vec<String> = match which {
                Some(w) => vec![w],
                None => vec!["cursor".into(), "vs code".into(), "zed".into(), "xcode".into()],
            };
            for name in &order {
                if let Some(app) = mac::find_app(name) {
                    mac::cmd("/usr/bin/open", &["-a", &app.to_string_lossy(), &root.to_string_lossy()])?;
                    let shown = app.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                    return done(format!("Opened {} in {shown}.", files::pretty(&root)), format!("open -a {shown}"));
                }
            }
            if order.len() == 1 {
                return Err(format!("{} isn't installed on this Mac.", order[0]));
            }
            mac::open_path(&root, false)?;
            done(format!("You don't have a code editor installed (Cursor, VS Code, Zed or Xcode), so I opened {} in Finder. Claude Code doesn't need one: say “start claude here”.", files::pretty(&root)), "open folder in Finder")
        }
    }
}

fn info(ctx: &Context) -> Result<Outcome, String> {
    let p = need(ctx)?;
    let elsewhere = !here(ctx).starts_with(&p.root);
    let mut lines = vec![format!("{} — a {} project in {}{}", p.name, p.kind, files::pretty(&p.root), if elsewhere { " (the project you worked in last)" } else { "" })];
    let mut can = vec![];
    if let Some(r) = &p.run {
        can.push(format!("  “run my app”              {r}"));
    }
    if let Some(t) = &p.test {
        can.push(format!("  “run the tests”           {t}"));
    }
    if let Some(b) = &p.build {
        can.push(format!("  “build my app”            {b}"));
    }
    if let Some(i) = &p.install {
        can.push(format!("  “install dependencies”    {i}{}", if p.needs_install { "   ← not installed yet" } else { "" }));
    }
    if !can.is_empty() {
        lines.push(format!("What you can say (and the command OSBox runs):\n{}", can.join("\n")));
    }
    let extra: Vec<&String> = p.scripts.iter().filter(|s| !matches!(s.as_str(), "dev" | "start" | "test" | "build" | "serve" | "preview")).take(8).collect();
    if !extra.is_empty() {
        lines.push(format!("Other scripts: {} (paste “npm run <name>” to use one)", extra.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")));
    }
    match servers(&p.root).first() {
        Some(s) => lines.push(format!("Running now at http://localhost:{} ({}).", s.port, s.name)),
        None => lines.push("Not running right now.".into()),
    }
    // Git: saved state, in plain words.
    if p.root.join(".git").exists() {
        if let Ok(Outcome::Done { text, .. }) = super::git::run(GitAct::Status, &Context { cwd: Some(p.root.clone()) }) {
            let changed = text.lines().find(|l| l.contains("Changed since") || l.contains("New files") || l.contains("Nothing to save") || l.contains("up to date")).unwrap_or("").trim().to_string();
            lines.push(format!("Git: {}", if changed.is_empty() { "tracked. Say “git status” for details.".to_string() } else { format!("{changed} Say “what changed” or “save my work”.") }));
        }
    } else {
        lines.push("Not saved with git yet: say “make this folder a git project” so you can undo mistakes (yours or Claude's).".into());
    }
    lines.push("With Claude Code: “start claude here”, then “what changed” to review its edits and “undo what claude did” to throw them away.".into());
    done(lines.join("\n"), format!("Read project files in {}", p.root.display()))
}

pub fn say_it(a: &Action) -> Option<String> {
    Some(
        match a {
            Action::Info => "what is this project",
            Action::Run => "run my app",
            Action::Test => "run the tests",
            Action::Build => "build my app",
            Action::Install => "install dependencies",
            Action::Stop => "stop my app",
            Action::Running => "is my app running",
            Action::Browser => "show my app in the browser",
            Action::Claude => "start claude here",
            Action::Editor(_) => "open this project in vs code",
            Action::Explain(_) => return None,
        }
        .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in files {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        dir
    }

    #[test]
    fn understands_node_projects() {
        let d = scratch(&[("package.json", r#"{"name":"shop","scripts":{"dev":"vite","build":"vite build","test":"vitest"},"dependencies":{"vite":"5"}}"#)]);
        let p = detect(d.path()).unwrap();
        assert_eq!((p.kind, p.name.as_str()), ("Vite (web app)", "shop"));
        assert_eq!(p.run.as_deref(), Some("npm run dev"));
        assert_eq!(p.test.as_deref(), Some("npm test"));
        assert_eq!(p.build.as_deref(), Some("npm run build"));
        assert!(p.needs_install);
        // The lock file picks the package manager; a subfolder finds the project above it.
        std::fs::write(d.path().join("pnpm-lock.yaml"), "").unwrap();
        std::fs::create_dir_all(d.path().join("src/components")).unwrap();
        let p = detect(&d.path().join("src/components")).unwrap();
        assert_eq!(p.run.as_deref(), Some("pnpm run dev"));
        assert_eq!(p.root, d.path());
    }

    #[test]
    fn understands_other_projects() {
        assert_eq!(detect(scratch(&[("Cargo.toml", "")]).path()).unwrap().run.as_deref(), Some("cargo run"));
        let py = detect(scratch(&[("requirements.txt", "flask"), ("app.py", "")]).path()).unwrap();
        assert_eq!(py.run.as_deref(), Some(".venv/bin/python app.py"));
        assert!(py.needs_install && py.install.as_deref().unwrap().contains("venv"));
        assert_eq!(detect(scratch(&[("manage.py", "")]).path()).unwrap().kind, "Python (Django web app)");
        assert_eq!(detect(scratch(&[("index.html", "")]).path()).unwrap().run.as_deref(), Some("python3 -m http.server 8000"));
        assert!(detect(scratch(&[("notes.txt", "")]).path()).is_none());
    }
}
