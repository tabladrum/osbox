//! Finding, listing and opening files and folders.
use super::{done, mac, Context, FileQuery, Outcome, Place, Sort};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub struct Kind {
    pub label: String,
    pub exts: Vec<String>,
    /// File name must contain one of these (lowercase), e.g. screenshots.
    pub name_has: Vec<String>,
}

fn kind(label: &str, exts: &[&str]) -> Kind {
    Kind {
        label: label.into(),
        exts: exts.iter().map(|e| e.to_string()).collect(),
        name_has: vec![],
    }
}

const IMAGES: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "heic", "heif", "webp", "tif", "tiff", "bmp", "dng", "raw", "cr2",
    "nef", "arw", "svg",
];

/// A file extension one of the known kinds of file uses ("docx", "heic").
pub fn known_ext(ext: &str) -> bool {
    let ext = ext.to_lowercase();
    ["pdf", "images", "videos", "audio", "documents", "spreadsheets", "presentations", "text", "archives", "code"]
        .iter()
        .filter_map(|w| kind_for(w))
        .any(|k| k.exts.iter().any(|e| *e == ext))
}

/// Maps one request word to a file kind.
pub fn kind_for(word: &str) -> Option<Kind> {
    Some(match word {
        "pdf" | "pdfs" => kind("PDF files", &["pdf"]),
        "image" | "images" | "photo" | "photos" | "picture" | "pictures" | "pics" | "pic" => {
            kind("images", IMAGES)
        }
        "screenshot" | "screenshots" => Kind {
            label: "screenshots".into(),
            exts: vec!["png".into(), "jpg".into(), "heic".into()],
            name_has: vec!["screenshot".into(), "screen shot".into()],
        },
        "video" | "videos" | "movie" | "movies" | "clips" => {
            kind("videos", &["mov", "mp4", "m4v", "mkv", "avi", "webm", "wmv"])
        }
        "audio" | "music" | "song" | "songs" | "recordings" => {
            kind("audio files", &["mp3", "m4a", "aac", "wav", "aiff", "aif", "flac", "ogg"])
        }
        "document" | "documents" | "docs" => kind(
            "documents",
            &["pdf", "doc", "docx", "pages", "rtf", "txt", "odt", "md"],
        ),
        "word" => kind("Word documents", &["doc", "docx"]),
        "spreadsheet" | "spreadsheets" | "excel" | "sheets" => {
            kind("spreadsheets", &["xls", "xlsx", "numbers", "csv", "ods"])
        }
        "presentation" | "presentations" | "slides" | "powerpoint" | "keynote" | "decks" => {
            kind("presentations", &["ppt", "pptx", "key", "odp"])
        }
        "text" => kind("text files", &["txt", "md", "rtf"]),
        "zip" | "zips" | "archive" | "archives" | "compressed" => {
            kind("archives", &["zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz"])
        }
        "installer" | "installers" | "dmg" | "dmgs" => kind("installers", &["dmg", "pkg"]),
        "code" | "source" => kind(
            "code files",
            &[
                "py", "js", "ts", "tsx", "jsx", "swift", "rs", "go", "java", "c", "cpp", "h", "rb",
                "php", "html", "css", "sh",
            ],
        ),
        "ebook" | "ebooks" | "epub" => kind("e-books", &["epub", "mobi"]),
        _ => return None,
    })
}

/// "txt files", ".md files": a literal extension.
pub fn extension_kind(word: &str) -> Option<Kind> {
    let ext = word.trim_start_matches('.');
    (!ext.is_empty() && ext.len() <= 6 && ext.chars().all(|c| c.is_ascii_alphanumeric()))
        .then(|| kind(&format!("{} files", ext.to_uppercase()), &[ext]))
}

pub fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

/// Named places: "downloads", "desktop", "home"…
pub fn named_place(word: &str) -> Option<PathBuf> {
    let home = home();
    Some(match word {
        "downloads" | "download" => home.join("Downloads"),
        "documents" => home.join("Documents"),
        "desktop" => home.join("Desktop"),
        "pictures" => home.join("Pictures"),
        "music" => home.join("Music"),
        "movies" => home.join("Movies"),
        "home" | "computer" | "mac" | "everywhere" => home,
        "applications" | "apps" => PathBuf::from("/Applications"),
        "icloud" => home.join("Library/Mobile Documents/com~apple~CloudDocs"),
        _ => return None,
    })
}

pub fn resolve(place: &Place, ctx: &Context) -> Result<(PathBuf, String), String> {
    let (path, note) = match place {
        Place::Path(p) if p.is_relative() => {
            let (base, note) = resolve(&Place::Here, ctx)?;
            (base.join(p), note)
        }
        Place::Path(p) => (p.clone(), String::new()),
        Place::Here => {
            if let Some(cwd) = &ctx.cwd {
                (cwd.clone(), " (your working folder)".to_string())
            } else if let Some(front) = mac::finder_folder() {
                (front, " (the front Finder window)".to_string())
            } else {
                (
                    home(),
                    " (no Finder window was open)".to_string(),
                )
            }
        }
    };
    if !path.is_dir() {
        return Err(format!("The folder {} doesn't exist.", pretty(&path)));
    }
    Ok((path, note))
}

#[cfg(test)]
mod relative_place_tests {
    use super::*;

    #[test]
    fn relative_paths_use_request_context() {
        let root = std::env::temp_dir().join(format!("osbox-relative-place-{}", std::process::id()));
        let cwd = root.join("project");
        let nested = cwd.join("nested");
        fs::create_dir_all(&nested).unwrap();
        let ctx = Context { cwd: Some(cwd.clone()) };
        assert_eq!(resolve(&Place::Here, &ctx).unwrap().0, cwd);
        assert_eq!(resolve(&Place::Path("nested".into()), &ctx).unwrap().0, nested);
        assert_eq!(resolve(&Place::Path("..".into()), &ctx).unwrap().0.canonicalize().unwrap(), root.canonicalize().unwrap());
        assert_eq!(resolve(&Place::Path(root.clone()), &ctx).unwrap().0, root);
        assert!(resolve(&Place::Path("missing".into()), &ctx).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}

/// Words that end a file name when reading backwards from its extension:
/// "trash old resume.pdf" → "old resume.pdf", "move Corporate Reimbursement Form.docx to …".
const NAME_STOPS: &[&str] = &[
    "the", "a", "an", "my", "this", "that", "these", "those", "file", "files", "document", "called", "named", "in", "into", "to", "from", "on", "at", "of", "for", "with", "and", "or", "as", "by", "then",
    "please", "pls", "can", "could", "you", "i", "want", "need", "me", "is", "how", "many", "much", "what", "where", "when", "who", "which", "are",
    "open", "view", "trash", "delete", "remove", "move", "copy", "rename", "convert", "compress", "zip", "unzip", "print", "email", "mail", "send", "share", "merge", "split",
    "rotate", "combine", "make", "turn", "change", "resize", "shrink", "extract", "read", "show", "find", "pages", "words", "count", "play", "preview", "get", "put", "info",
    "upload", "attach", "crop", "reveal", "tag", "lock", "unlock", "duplicate", "save", "export", "transcribe", "ocr", "look", "see", "display", "list", "check", "load", "edit",
    "compare", "diff", "vs", "versus", "between", "against",
];

/// File names typed without quotes may contain spaces. For each word that ends
/// in a file extension, the name runs back to the nearest stop word.
pub fn spaced_names(raw: &str, is_name: &dyn Fn(&str) -> bool) -> Vec<String> {
    let words: Vec<&str> = raw.split_whitespace().collect();
    let clean = |w: &str| w.trim_matches(|c: char| matches!(c, '"' | '\'' | '“' | '”' | ',' | '?' | '!' | ';' | ':' | '(' | ')')).trim_end_matches('.').to_string();
    let mut out = Vec::new();
    for (k, w) in words.iter().enumerate() {
        let last = clean(w);
        if last.contains('/') || last.starts_with('~') || !is_name(&last) {
            continue;
        }
        let mut start = k;
        // A title-cased name ("Lease Part 1.pdf") ends at the first lowercase
        // word before it ("join", "throw", "bring up").
        let titled = |w: &str| w.chars().next().is_some_and(|c| c.is_uppercase() || c.is_ascii_digit());
        // Only a capital starts a title; "chapter 1.pdf" is a lowercase name.
        let mut in_title = last.chars().next().is_some_and(char::is_uppercase);
        while start > 0 {
            let prev = clean(words[start - 1]);
            let lower = prev.to_lowercase();
            // A capitalised word mid-sentence belongs to the name ("rename My Notes.txt").
            let capital = start - 1 > 0 && prev.chars().next().is_some_and(char::is_uppercase);
            if prev.is_empty() || (NAME_STOPS.contains(&lower.as_str()) && !capital) || words[start - 1].ends_with(',') || words[start - 1].ends_with(':') || is_name(&prev) || prev.contains('/') {
                break;
            }
            if in_title && !titled(&prev) {
                break;
            }
            in_title |= capital;
            start -= 1;
        }
        let name = words[start..k].iter().map(|w| clean(w)).chain(std::iter::once(last)).collect::<Vec<_>>().join(" ");
        out.push(name);
    }
    out
}

/// "1 folder", "3 folders".
pub fn counted(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// "PDF files" → "PDF file", "images" → "image".
pub fn singular(label: &str) -> String {
    match label.rsplit_once(' ') {
        Some((head, last)) => format!("{head} {}", last.strip_suffix('s').unwrap_or(last)),
        None => label.strip_suffix('s').unwrap_or(label).to_string(),
    }
}

/// ~/Downloads instead of /Users/name/Downloads.
pub fn pretty(path: &Path) -> String {
    let home = home();
    match path.strip_prefix(&home) {
        Ok(rest) if rest.as_os_str().is_empty() => "your home folder".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

pub fn size(bytes: u64) -> String {
    let b = bytes as f64;
    if b < 1000.0 {
        format!("{bytes} bytes")
    } else if b < 1e6 {
        format!("{:.0} KB", b / 1e3)
    } else if b < 1e9 {
        format!("{:.1} MB", b / 1e6)
    } else {
        format!("{:.2} GB", b / 1e9)
    }
}

/// Local time: "today 14:05", "yesterday 09:12" or "2026-11-02".
pub fn when(secs: u64) -> String {
    fn local(secs: i64) -> libc::tm {
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        unsafe { libc::localtime_r(&(secs as libc::time_t), &mut tm) };
        tm
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let t = local(secs as i64);
    let today = local(now);
    let yesterday = local(now - 86400);
    let same = |a: &libc::tm, b: &libc::tm| a.tm_year == b.tm_year && a.tm_yday == b.tm_yday;
    if same(&t, &today) {
        format!("today {:02}:{:02}", t.tm_hour, t.tm_min)
    } else if same(&t, &yesterday) {
        format!("yesterday {:02}:{:02}", t.tm_hour, t.tm_min)
    } else {
        format!("{}-{:02}-{:02}", t.tm_year + 1900, t.tm_mon + 1, t.tm_mday)
    }
}

fn mtime(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

const BUNDLES: &[&str] = &[
    "app", "photoslibrary", "musiclibrary", "framework", "bundle", "xcarchive", "pkg", "plugin",
];

pub struct Hit {
    pub path: PathBuf,
    pub bytes: u64,
    pub modified: u64,
}

/// Matching files, sorted as the query asks, and how the search went.
pub struct Search {
    pub root: PathBuf,
    pub note: String,
    pub hits: Vec<Hit>,
    visited: usize,
    partial: bool,
    unreadable: usize,
    method: &'static str,
}

/// Whether one file matches the query; the same test for Spotlight results and
/// for the folder walk.
fn check(path: PathBuf, meta: &fs::Metadata, q: &FileQuery, words: &[String], cutoff: Option<u64>) -> Option<Hit> {
    let lower = path.file_name()?.to_string_lossy().to_lowercase();
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    if let Some(k) = &q.kind {
        if !k.exts.iter().any(|e| *e == ext) || (!k.name_has.is_empty() && !k.name_has.iter().any(|n| lower.contains(n))) {
            return None;
        }
    }
    // "tax return" finds Tax_Return_2024.pdf: every word, in any form.
    let squashed: String = lower.chars().filter(|c| c.is_alphanumeric()).collect();
    if !words.iter().all(|w| lower.contains(w.as_str()) || squashed.contains(w.as_str())) {
        return None;
    }
    let modified = mtime(meta);
    if (q.min_bytes > 0 && meta.len() < q.min_bytes) || cutoff.is_some_and(|c| modified < c) {
        return None;
    }
    Some(Hit { path, bytes: meta.len(), modified })
}

/// Spotlight search of the home folder: fast across all of it. None when
/// Spotlight isn't available, so the caller walks the folders instead.
/// The Spotlight query for a search (also used for the Finder window).
fn spotlight_query(q: &FileQuery, words: &[String]) -> Option<String> {
    let clean = |t: &str| t.chars().filter(|c| c.is_alphanumeric() || " -_.".contains(*c)).collect::<String>();
    let mut parts = vec![];
    if let Some(k) = &q.kind {
        let exts: Vec<String> = k.exts.iter().map(|e| format!("kMDItemFSName == \"*.{}\"c", clean(e))).collect();
        parts.push(format!("({})", exts.join(" || ")));
    }
    for w in words.iter().map(|w| clean(w)).filter(|w| !w.is_empty()) {
        parts.push(format!("kMDItemFSName == \"*{w}*\"cd"));
    }
    if let Some(d) = q.days {
        parts.push(format!("kMDItemFSContentChangeDate >= $time.now(-{})", d * 86400));
    }
    if q.min_bytes > 0 {
        parts.push(format!("kMDItemFSSize >= {}", q.min_bytes));
    }
    (!parts.is_empty()).then(|| parts.join(" && "))
}

fn spotlight(root: &Path, q: &FileQuery, words: &[String]) -> Option<Vec<PathBuf>> {
    let query = spotlight_query(q, words)?;
    let out = crate::process::run(
        std::process::Command::new("/usr/bin/mdfind").args(["-onlyin", &root.to_string_lossy(), &query]),
        Duration::from_secs(20),
        8 * 1024 * 1024,
    )
    .ok()?;
    if out.code != Some(0) {
        return None;
    }
    Some(out.stdout.lines().filter(|l| !l.is_empty()).map(PathBuf::from).collect())
}

/// Folders of downloaded packages and build output inside code projects: never
/// what someone means by "my files", and often huge.
fn junk_dir(parent: &Path, name: &str) -> bool {
    matches!(name, "node_modules" | "__pycache__" | "site-packages" | "bower_components" | "Pods" | "DerivedData" | ".build" | "venv" | ".venv" | "env" | "dist-packages")
        || (name == "target" && (parent.join("Cargo.toml").exists() || parent.join("pom.xml").exists() || parent.join("build.sbt").exists()))
        || (matches!(name, "build" | ".gradle") && (parent.join("build.gradle").exists() || parent.join("build.gradle.kts").exists() || parent.join("settings.gradle").exists() || parent.join("settings.gradle.kts").exists()))
        || (name == "out" && parent.join("pom.xml").exists())
        || (name == "pkg" && parent.file_name().is_some_and(|n| n == "go") && parent.join("pkg/mod").exists())
        || (matches!(name, "miniconda3" | "anaconda3" | "miniforge3") && parent == home())
        || (matches!(name, "build" | "dist" | ".next" | "out") && (parent.join("package.json").exists() || parent.join("Cargo.toml").exists() || parent.join("setup.py").exists() || parent.join("pyproject.toml").exists()))
        || (name == "vendor" && (parent.join("composer.json").exists() || parent.join("go.mod").exists() || parent.join("Gemfile").exists()))
}

/// Spotlight also indexes inside apps, libraries and hidden folders; leave those out.
fn ordinary(path: &Path, root: &Path) -> bool {
    let Ok(rel) = path.strip_prefix(root) else { return false };
    let mut comps = rel.components().peekable();
    if root == home() && comps.peek().is_some_and(|c| c.as_os_str() == "Library") {
        return false;
    }
    let n = rel.components().count();
    let mut parent = root.to_path_buf();
    rel.components().enumerate().all(|(i, c)| {
        let name = c.as_os_str().to_string_lossy();
        let ext = Path::new(&*name).extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        let last = i + 1 == n;
        let ok = !name.starts_with('.') && (last || (!BUNDLES.contains(&ext.as_str()) && !junk_dir(&parent, &name)));
        parent.push(&*name);
        ok
    })
}

pub fn search(q: &FileQuery, ctx: &Context) -> Result<Search, String> {
    let (root, note) = resolve(&q.place, ctx)?;
    let start = Instant::now();
    let skip_library = root == home();
    let cutoff = q.days.map(|d| {
        SystemTime::now()
            .checked_sub(Duration::from_secs(d * 86400))
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0)
    });
    let words: Vec<String> = q
        .name
        .as_ref()
        .map(|n| n.to_lowercase().split(|c: char| c.is_whitespace() || c == '_' || c == '-').filter(|w| !w.is_empty()).map(str::to_string).collect())
        .unwrap_or_default();
    let mut hits = Vec::new();
    let mut visited = 0usize;
    let mut partial = false;
    let mut unreadable = 0usize;
    let mut method = "Walked";
    // The whole home folder: Spotlight answers in a moment; a walk would stop early.
    let mut found = if root == home() { spotlight(&root, q, &words) } else { None };
    loop {
    if let Some(paths) = found.take().filter(|p| !p.is_empty()) {
        hits.clear();
        visited = 0;
        partial = false;
        method = "Spotlight";
        for path in paths {
            visited += 1;
            if !ordinary(&path, &root) {
                continue;
            }
            let Ok(meta) = fs::metadata(&path) else { continue };
            if meta.is_file() {
                hits.extend(check(path, &meta, q, &words, cutoff));
            }
        }
    } else {
        let mut stack = vec![root.clone()];
        'walk: while let Some(dir) = stack.pop() {
            let Ok(entries) = fs::read_dir(&dir) else {
                unreadable += 1;
                continue;
            };
            for entry in entries.flatten() {
                visited += 1;
                if visited > 150_000 || start.elapsed() > Duration::from_secs(8) {
                    partial = true;
                    break 'walk;
                }
                let file_name = entry.file_name().to_string_lossy().into_owned();
                if file_name.starts_with('.') {
                    continue;
                }
                let path = entry.path();
                let Ok(kind) = entry.file_type() else { continue };
                if kind.is_dir() {
                    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
                    let skip = BUNDLES.contains(&ext.as_str()) || junk_dir(&dir, &file_name) || (skip_library && dir == root && file_name == "Library");
                    if !skip {
                        stack.push(path);
                    }
                    continue;
                }
                if !kind.is_file() {
                    continue;
                }
                let Ok(meta) = entry.metadata() else { continue };
                hits.extend(check(path, &meta, q, &words, cutoff));
            }
        }
        // A very large folder: ask Spotlight for the complete answer instead.
        if partial && method == "Walked" {
            found = spotlight(&root, q, &words);
            if found.as_ref().is_some_and(|p| !p.is_empty()) {
                continue;
            }
        }
    }
    break;
    }
    match q.sort {
        Sort::Newest => hits.sort_by(|a, b| b.modified.cmp(&a.modified)),
        Sort::Largest => hits.sort_by(|a, b| b.bytes.cmp(&a.bytes)),
        Sort::Name => hits.sort_by(|a, b| a.path.cmp(&b.path)),
    }
    Ok(Search { root, note, hits, visited, partial, unreadable, method })
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Opens the same search as a live Finder search window (a macOS saved search),
/// where results can be opened, previewed, sorted and dragged.
pub fn show_in_finder(root: &Path, q: &FileQuery, title: &str) -> Result<(), String> {
    let words: Vec<String> = q.name.as_ref().map(|n| n.to_lowercase().split(|c: char| c.is_whitespace() || c == '_' || c == '-').filter(|w| !w.is_empty()).map(str::to_string).collect()).unwrap_or_default();
    let query = spotlight_query(q, &words).ok_or("This search can't be shown in Finder.")?;
    show_query_in_finder(&[root.to_path_buf()], &query, title)
}

/// Opens a Finder search window for a Spotlight query ("kMDItemIsScreenCapture == 1")
/// limited to one folder, titled `title`.
pub fn show_query_in_finder(roots: &[PathBuf], query: &str, title: &str) -> Result<(), String> {
    if !mac::windows_allowed() {
        return Err("Windows are off for this run.".into());
    }
    let scope: String = roots.iter().map(|r| format!("<string>{}</string>", xml(&r.to_string_lossy()))).collect();
    let query = xml(query);
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CompatibleVersion</key><integer>1</integer>
	<key>RawQuery</key><string>{query}</string>
	<key>RawQueryDict</key>
	<dict>
		<key>FinderFilesOnly</key><true/>
		<key>RawQuery</key><string>{query}</string>
		<key>SearchScopes</key><array>{scope}</array>
		<key>UserFilesOnly</key><true/>
	</dict>
	<key>SearchCriteria</key>
	<dict>
		<key>CurrentFolderPath</key><array>{scope}</array>
		<key>FXScopeArrayOfPaths</key><array>{scope}</array>
	</dict>
</dict>
</plist>
"#
    );
    // A private folder; old searches are replaced, so they don't pile up.
    let dir = std::env::temp_dir().join("osbox-searches");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
    if let Ok(old) = fs::read_dir(&dir) {
        for e in old.flatten() {
            let _ = fs::remove_file(e.path());
        }
    }
    let safe: String = title.chars().map(|c| if c == '/' || c == ':' { '-' } else { c }).take(80).collect();
    let file = dir.join(format!("{safe}.savedSearch"));
    fs::write(&file, plist).map_err(|e| e.to_string())?;
    mac::cmd("/usr/bin/open", &[&file.to_string_lossy()]).map(|_| ())
}

pub fn find(q: &FileQuery, ctx: &Context) -> Result<Outcome, String> {
    let Search { root, note, mut hits, visited, partial, unreadable, method } = search(q, ctx)?;
    let what = q
        .kind
        .as_ref()
        .map(|k| k.label.clone())
        .unwrap_or_else(|| "files".into());
    // "find my music / photos / documents" across the home folder means the person's
    // own files, not test data and assets inside coding projects.
    let personal = ["audio", "music", "image", "photo", "picture", "video", "movie", "document", "pdf", "word", "spreadsheet", "presentation"].iter().any(|k| what.to_lowercase().contains(k));
    let mut left_out = 0;
    if personal && q.name.is_none() && root == home() {
        let mut known: std::collections::HashMap<PathBuf, bool> = std::collections::HashMap::new();
        let before = hits.len();
        hits.retain(|h| {
            let mut dir = h.path.parent();
            let mut chain = vec![];
            let mut inside = false;
            while let Some(d) = dir.filter(|d| *d != root && d.starts_with(&root)) {
                if let Some(v) = known.get(d) {
                    inside = *v;
                    break;
                }
                chain.push(d.to_path_buf());
                if [".git", "package.json", "pom.xml", "Cargo.toml", "build.gradle", "go.mod", "pyproject.toml", "Package.swift", "Gemfile"].iter().any(|m| d.join(m).exists()) {
                    inside = true;
                    break;
                }
                dir = d.parent();
            }
            for c in chain {
                known.insert(c, inside);
            }
            !inside
        });
        left_out = before - hits.len();
    }
    let project_note = if left_out > 0 { format!(" ({left_out} more inside coding projects were left out; name a folder to search there, for example “in Projects”.)") } else { String::new() };
    if hits.is_empty() && left_out > 0 {
        let music = what.to_lowercase().contains("audio") || what.to_lowercase().contains("music");
        return done(
            format!("No {what} of your own in {}.{project_note}{}", pretty(&root), if music { "\nSongs from Apple Music or iTunes live in the Music app, not in folders: say “play music” or “open Music”." } else if what.to_lowercase().contains("photo") || what.to_lowercase().contains("image") { "\nPhotos from your iPhone live in the Photos app: say “open Photos”." } else { "" }),
            format!("{method}: {visited} entries under {}", root.display()),
        );
    }
    let named = q
        .name
        .as_ref()
        .map(|n| format!(" with “{n}” in the name"))
        .unwrap_or_default();
    let place = format!("{}{note}", pretty(&root));
    if hits.is_empty() {
        return done(
            format!(
                "No {what}{named} found in {place}, including its subfolders.{}",
                if partial { " The search stopped early because the folder is very large." } else { "" }
            ),
            format!("{method}: {visited} entries under {}", root.display()),
        );
    }
    let order = match q.sort {
        Sort::Newest => "newest first",
        Sort::Largest => "largest first",
        Sort::Name => "by name",
    };
    // The full results open as a Finder search window, where files can be opened,
    // previewed and dragged; OSBox keeps a short summary. Finder can't be told to
    // sort by size, so "largest" lists stay complete here.
    let folder = if root == home() { "Home".to_string() } else { root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Mac".into()) };
    let title = format!("{what}{} in {folder}", q.name.as_ref().map(|n| format!(" named {n}")).unwrap_or_default());
    let title = title[..1].to_uppercase() + &title[1..];
    // One match: just show that file; several: a Finder search window.
    // (The Finder window can't leave project files out, so it's skipped when some were.)
    let in_finder = if hits.len() == 1 { mac::reveal(&[hits[0].path.clone()]) } else { left_out == 0 && show_in_finder(&root, q, &title).is_ok() };
    let limit = if in_finder && q.sort != Sort::Largest { q.limit.min(10) } else { q.limit };
    let mut lines = vec![format!(
        "Found {} {}{named} in {place}, including subfolders.{} Showing {} here ({order}):",
        hits.len(),
        if hits.len() == 1 { singular(&what) } else { what.clone() },
        match (in_finder, hits.len()) {
            (true, 1) => " It's selected in Finder: double-click to open it, or press Space to preview it.",
            (true, _) => " They're open in a Finder window: double-click to open one, or press Space to preview it.",
            _ => "",
        },
        hits.len().min(limit)
    )];
    if !project_note.is_empty() {
        lines.push(project_note.trim().to_string());
    }
    let q = &FileQuery { limit, ..q.clone() };
    for hit in hits.iter().take(q.limit.max(20)) {
        let path = hit.path.to_string_lossy();
        super::item(&hit.path.file_name().unwrap_or_default().to_string_lossy(), &format!("{} · {} · {}", size(hit.bytes), when(hit.modified), pretty(hit.path.parent().unwrap_or(Path::new("/")))), &format!("path:{path}"), Some(("Show in Finder", &format!("reveal:{path}"))));
    }
    for hit in hits.iter().take(q.limit) {
        let parent = hit
            .path
            .parent()
            .and_then(|p| p.strip_prefix(&root).ok())
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| format!("   in {}/", p.display()))
            .unwrap_or_default();
        lines.push(format!(
            "  {}   {}   {}{parent}",
            hit.path.file_name().unwrap_or_default().to_string_lossy(),
            size(hit.bytes),
            when(hit.modified)
        ));
    }
    if hits.len() > q.limit {
        lines.push(format!("  …and {} more.", hits.len() - q.limit));
    }
    if partial {
        lines.push("The search stopped early because the folder is very large; results may be incomplete.".into());
    }
    if unreadable > 0 {
        lines.push(format!("{unreadable} folders couldn't be read (macOS privacy protection)."));
    }
    let total: u64 = hits.iter().map(|h| h.bytes).sum();
    lines.push(format!("Total size: {}.", size(total)));
    done(
        lines.join("\n"),
        format!("{method}: {visited} entries under {}; Finder window: {in_finder}; query {q:?}", root.display()),
    )
}

pub fn list(place: &Place, ctx: &Context) -> Result<Outcome, String> {
    let (root, note) = resolve(place, ctx)?;
    let entries = fs::read_dir(&root).map_err(|e| {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            format!("macOS doesn't let OSBox read {}. Allow it in System Settings › Privacy & Security › Files and Folders.", pretty(&root))
        } else {
            e.to_string()
        }
    })?;
    let mut folders = Vec::new();
    let mut files = Vec::new();
    let mut hidden = 0;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            hidden += 1;
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        let ext = entry
            .path()
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        if meta.is_dir() && !BUNDLES.contains(&ext.as_str()) {
            let count = fs::read_dir(entry.path()).map(|d| d.count()).ok();
            folders.push((name, count, mtime(&meta)));
        } else {
            files.push((name, meta.len(), mtime(&meta), meta.is_dir()));
        }
    }
    folders.sort_by_key(|f| f.0.to_lowercase());
    files.sort_by_key(|f| f.0.to_lowercase());
    let shown_root = pretty(&root);
    let shown_root = shown_root[..1].to_uppercase() + &shown_root[1..];
    let mut lines = vec![format!(
        "{}{note}: {}, {}{}",
        shown_root,
        counted(folders.len(), "folder", "folders"),
        counted(files.len(), "file", "files"),
        if hidden > 0 {
            format!(" ({} not shown)", counted(hidden, "hidden item", "hidden items"))
        } else {
            String::new()
        }
    )];
    const SHOW: usize = 200;
    for (name, count, modified) in folders.iter().take(SHOW) {
        let items = count.map(|c| format!("{c} items")).unwrap_or_else(|| "locked".into());
        let path = root.join(name);
        super::item(&format!("📁 {name}"), &format!("{items} · {}", when(*modified)), &format!("path:{}", path.display()), Some(("Show in Finder", &format!("reveal:{}", path.display()))));
        lines.push(format!("  📁 {name}   {items}   {}", when(*modified)));
    }
    for (name, bytes, modified, bundle) in files.iter().take(SHOW.saturating_sub(folders.len())) {
        let icon = if *bundle { "📦" } else { "📄" };
        let shown = if *bundle { String::new() } else { format!("   {}", size(*bytes)) };
        let path = root.join(name);
        super::item(&format!("{icon} {name}"), &format!("{} · {}", shown.trim(), when(*modified)), &format!("path:{}", path.display()), Some(("Show in Finder", &format!("reveal:{}", path.display()))));
        lines.push(format!("  {icon} {name}{shown}   {}", when(*modified)));
    }
    if folders.len() + files.len() > SHOW {
        lines.push(format!("  …and {} more.", folders.len() + files.len() - SHOW));
    }
    if folders.is_empty() && files.is_empty() {
        lines.push("  This folder is empty.".into());
    }
    done(lines.join("\n"), format!("read_dir {}", root.display()))
}

pub fn open(place: &Place, ctx: &Context) -> Result<Outcome, String> {
    let (root, _) = resolve(place, ctx)?;
    // App bundles and packages are folders too, but opening one launches it:
    // show it in Finder instead.
    let ext = root.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    if BUNDLES.contains(&ext.as_str()) || matches!(ext.as_str(), "mpkg" | "command" | "workflow") {
        mac::cmd("/usr/bin/open", &["-R", &root.to_string_lossy()])?;
        return done(format!("Showed {} in Finder (OSBox doesn't launch apps or installers this way).", pretty(&root)), "open -R");
    }
    mac::open_path(&root, false)?;
    done(
        format!("Opened {} in Finder.", pretty(&root)),
        format!("open {}", root.display()),
    )
}
