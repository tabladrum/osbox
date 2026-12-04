//! Files, storage, iCloud and Spotlight: ACTIONS.md sections 1 (beyond P1), 2, 3 and 15.
//! Interface used by actions/mod.rs: route → start (preview or run) → run.
//!
//! Safety rules in this module:
//! - "Delete" always means "move to the Trash" (NSFileManager trashItemAtURL), never rm.
//! - Moves, renames, copies and new files are journaled with the exact commands that
//!   put things back, so "undo" / "put those files back" work.
//! - User text never becomes shell code: paths go to programs as separate arguments
//!   (osascript `on run argv`, JXA `function run(argv)`, or plain argv).
//! - Large scans have a time and entry budget and say when results are partial.
use super::{
    done,
    files::{self, home, kind_for, named_place, pretty, size, when, Kind},
    journal, mac,
    router::{self, Req},
    Act, Context, FileQuery, Outcome, Place, Sort,
};
use crate::process;
use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    hash::Hasher,
    io::Read,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

/// Which files a request is about.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum Target {
    /// The items selected in the front Finder window ("these files", "this file").
    Selection,
    /// Paths typed in the request ("/Users/me/a.pdf", "~/Desktop/x").
    Paths(Vec<PathBuf>),
    /// File names typed in the request ("report.pdf"), looked up in the usual places.
    Names(Vec<String>),
    /// Files of one kind directly inside a folder ("these PDFs", "photos in Downloads").
    Kind(Kind, Place),
    /// A folder ("this folder", "my Downloads").
    Folder(Place),
    /// Old .dmg/.pkg installers in Downloads, Desktop and Documents.
    Installers,
}

/// "my Project Files folder", "the Taxes 2025 folder": an existing folder by name,
/// looked up in the front Finder window, home, Desktop, Documents and Downloads.
fn named_folder(raw: &str) -> Option<(String, Option<PathBuf>)> {
    let words: Vec<&str> = raw.split_whitespace().collect();
    let at = words.iter().position(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).eq_ignore_ascii_case("folder"))?;
    let mut start = at;
    while start > 0 {
        let w = words[start - 1].to_lowercase();
        if matches!(w.as_str(), "my" | "the" | "this" | "a" | "in" | "into" | "to" | "from" | "of" | "called" | "named") || start == 1 {
            break;
        }
        start -= 1;
    }
    let name = words[start..at].join(" ");
    let name = name.trim_matches(|c| c == '"' || c == '“' || c == '”' || c == '\'');
    if name.is_empty() || name.contains('/') || named_place(&name.to_lowercase()).is_some() {
        return None;
    }
    // Routing never asks other apps (Finder): only the usual folders.
    let bases = [home(), home().join("Desktop"), home().join("Documents"), home().join("Downloads")];
    let found = bases.into_iter().map(|b| b.join(name)).find(|p| p.is_dir());
    Some((name.to_string(), found))
}

/// Where moved or copied files go.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum Dest {
    Place(Place),
    /// An external drive, optionally by name ("my USB drive", "the drive called KINGSTON").
    Drive(Option<String>),
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum SortBy {
    Name,
    Modified,
    Created,
    Size,
    Kind,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum Action {
    // 1. Files
    FindText { text: String, kind: Option<Kind>, place: Option<Place> },
    RecentDownloads,
    Screenshots,
    RecentlyUsed,
    OpenFile(Target),
    /// "open this in Preview": the file(s) in a named app.
    OpenWith(Target, String),
    /// "duplicate this file": a copy next to it, as Finder's Duplicate makes.
    Duplicate(Target),
    /// "open a pdf", "view my latest pdf", "open the newest photo in downloads":
    /// the newest matching file (the Finder selection first when the request says "this").
    OpenRecent { kind: Option<Kind>, place: Option<Place>, selected: bool },
    Reveal(Target),
    Preview(Target),
    Info(Target),
    FolderSize(Target),
    Move { what: Target, to: Dest },
    Copy { what: Target, to: Dest },
    Rename { what: Target, to: String },
    NewFolder { name: String, place: Place },
    Trash(Target),
    PutBack,
    ShowExtensions(bool),
    ShowHidden(bool),
    OpenLibrary,
    TrashContents,
    RestoreFromTrash,
    Zip(Target),
    Unzip(Target),
    ConvertImages { what: Target, format: String },
    ResizeImages { what: Target, pixels: u32 },
    OrganizeDownloads,
    TidyDesktop,
    Duplicates { place: Place, kind: Option<Kind> },
    CopyPath(Target),
    CompareFiles(Target),
    CompareFolders(Target),
    Checksum { what: Target, expected: Option<String> },
    LockFolder(Target),
    ZipWithPassword(Target),
    /// status: false = path bar, true = status bar.
    FinderBar { status: bool, on: bool },
    /// Finder NewWindowTarget code: PfHm, PfDe, PfDo, PfAF, PfLo (Downloads).
    FinderNewWindow(String),
    /// FXPreferredViewStyle: Nlsv, icnv, clmv, glyv.
    FinderView(String),
    /// None removes all tags.
    Tag { what: Target, color: Option<String> },
    FindTag(String),
    Alias { what: Target, place: Place },
    SortView { place: Place, by: SortBy },
    SharedWithMe,
    // 2. Storage
    Overview,
    SpaceHogs,
    BiggestFiles,
    BigVideos,
    TrashSize,
    OldDownloads(u32),
    OldInstallers,
    SpaceFreed,
    Caches,
    PhoneBackups,
    PhotosLibrary,
    MailSize,
    MessagesSize,
    Snapshots,
    DeleteSnapshots,
    XcodeJunk,
    CleanXcode,
    StorageSettings,
    // 3. iCloud
    DesktopGone,
    CloudStatus(Target),
    KeepLocal(Target),
    ICloudSettings,
    // 15. Spotlight
    SpotlightStatus,
    RebuildIndex,
    IndexDrive(Option<String>),
    ExcludeFromSearch(Option<Target>),
}

/// Help topic: (title, words that select it in "help <topic>", examples).
pub const HELP: (&str, &[&str], &str) = (
    "Files, storage, iCloud and Spotlight",
    &["files", "storage", "space", "disk", "icloud", "spotlight", "search", "finder", "trash"],
    "Finding files
  what did I just download · where's my screenshot · what was I working on
  documents mentioning Acme · find duplicate photos · show my red-tagged files
Working with files (select them in Finder, or type a name or path)
  show me where report.pdf is · preview this file · when was this file created
  how big is this folder · move these PDFs to Documents · copy this folder to my USB drive
  rename these photos to Holiday · make a folder called Taxes 2026 · delete these files
  put those files back · zip this folder · unzip archive.zip · convert HEIC to JPG
  make these photos smaller for email · sort my downloads into folders by type · tidy my desktop
  copy the path of this file · are these two files the same · check this file's checksum
  lock this folder with a password · tag these red · put a shortcut to this folder on my desktop
Finder
  always show file extensions · show hidden files · show folder path in Finder
  make Finder open my Home folder · always use list view · sort Downloads by date · open my Library folder
Storage
  how much space do I have · what's taking up my storage · show my biggest files
  find big videos I can delete · how big is my Trash · what's in the Trash · downloads older than 6 months
  find old app installers · how much did I free up · how big are my caches
  are old iPhone backups using space · how big is my Photos library · list local backups using space
  how big is Xcode junk · clean Xcode junk · open storage settings
iCloud
  my desktop files are gone · is this file on my Mac or in iCloud · keep this folder on my Mac
  files shared with me · open iCloud settings
Spotlight
  search isn't finding anything · fix Spotlight · search my USB drive too · hide this folder from search",
);

const PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";
/// Entry and time budgets for big scans (like files.rs).
const MAX_ENTRIES: u64 = 3_000_000;
const SCAN_SECS: u64 = 40;
const MB: u64 = 1_000_000;

// ---------------------------------------------------------------------------
// Routing
// ---------------------------------------------------------------------------

/// Returns an action only for requests this area clearly owns.
pub fn route(r: &Req) -> Option<Action> {
    if r.w.is_empty() {
        return None;
    }
    route_spotlight(r)
        .or_else(|| route_icloud(r))
        .or_else(|| route_storage(r))
        .or_else(|| route_files(r))
}

fn route_spotlight(r: &Req) -> Option<Action> {
    let spot = r.any(&["spotlight", "index", "indexing", "reindex", "re-index", "mdutil"]);
    let search = spot || r.any(&["search", "searching"]);
    if !search {
        return None;
    }
    if r.any_ph(&["search privacy", "spotlight privacy", "exclude from spotlight", "exclude from search", "hide from spotlight", "hide from search", "keep out of search", "keep out of spotlight", "remove from search", "remove from spotlight", "stop indexing", "exclude this folder", "exclude a folder", "exclude the folder", "hide this folder from", "hide the folder from", "don't show this folder in search", "dont show this folder in search", "don't index", "dont index", "not show up in search", "out of search results"]) {
        let t = target(r).filter(|t| !matches!(t, Target::Selection | Target::Kind(..)));
        return Some(Action::ExcludeFromSearch(t));
    }
    let fix = r.any(&["fix", "rebuild", "reindex", "re-index", "repair", "reset", "refresh", "redo"]);
    let drive = r.any(&["usb", "drive", "external", "disk", "volume", "stick", "ssd"]) && !r.any(&["internal"]);
    if drive && (spot || r.any(&["too", "also", "include", "including"])) && !fix && !r.any(&["off", "stop", "disable"]) {
        return Some(Action::IndexDrive(drive_name(r)));
    }
    if fix && (spot || r.ph("search index") || r.any_ph(&["fix search", "fix the search", "fix mac search", "fix finder search"])) {
        return Some(Action::RebuildIndex);
    }
    if r.any_ph(&["is spotlight working", "spotlight status", "spotlight isn't", "spotlight is not", "spotlight not working", "spotlight doesn't", "spotlight does not", "spotlight won't", "spotlight can't", "spotlight cannot", "spotlight broken", "spotlight is broken", "search isn't finding", "search is not finding", "search isn't working", "search is not working", "search not working", "search doesn't work", "search doesn't find", "search does not find", "search can't find", "search won't find", "is search working", "search is broken", "is indexing on", "is spotlight indexing", "is spotlight on", "check spotlight", "spotlight finds nothing", "search finds nothing", "search shows nothing", "spotlight shows nothing", "spotlight isn't finding", "search isn't finding anything"]) {
        return Some(Action::SpotlightStatus);
    }
    None
}

fn route_icloud(r: &Req) -> Option<Action> {
    let cloud = r.any(&["icloud", "cloud"]);
    if r.any_ph(&["shared with me", "icloud shared", "shared icloud", "files shared", "folders shared", "shared folder", "shared folders", "shared files", "items shared", "things shared"]) && !r.any(&["network", "smb", "windows", "server", "nas"]) {
        return Some(Action::SharedWithMe);
    }
    if cloud && (r.any(&["settings", "preferences", "options"]) || r.any_ph(&["manage icloud", "icloud storage plan", "icloud account", "icloud plan"])) {
        return Some(Action::ICloudSettings);
    }
    if r.any_ph(&["desktop files are gone", "desktop files disappeared", "desktop files have disappeared", "desktop files vanished", "desktop is empty", "my desktop files", "desktop icons are gone", "desktop icons disappeared", "icons on my desktop", "where did my desktop", "where are my desktop", "lost my desktop", "desktop files missing", "documents are gone", "documents disappeared", "documents folder is empty", "where are my documents", "where did my documents", "files disappeared", "files have disappeared", "files are gone", "files vanished", "where did my files go", "files went missing", "files are missing", "desktop is blank", "my desktop is gone", "everything on my desktop"]) && !r.any(&["download", "downloads", "trash", "show", "list", "move", "tidy", "organize", "organise", "clean", "sort", "put"]) {
        return Some(Action::DesktopGone);
    }
    let where_words = r.any_ph(&["on my mac", "on this mac", "on the mac", "in icloud", "in the cloud", "only in", "offline", "locally", "local copy", "downloaded", "stored"]);
    if where_words && !r.any(&["last", "latest", "just", "recent", "recently", "thing", "app", "search", "spotlight"]) && (router::question(r) || r.any(&["which", "check", "whether"])) && (cloud || r.any(&["downloaded", "offline", "stored"])) {
        return Some(Action::CloudStatus(target(r).unwrap_or(Target::Selection)));
    }
    if !router::question(r)
        && (r.any(&["keep", "download", "pin", "make", "bring"]) || r.ph("get"))
        && (r.any_ph(&["on my mac", "on this mac", "on the mac", "offline", "locally", "keep downloaded", "from icloud", "from the cloud"]))
        && !r.any(&["github", "git", "app", "internet", "web", "website", "room", "space", "texts", "text", "messages", "imessage", "languages", "language", "translation", "translate", "iphone", "music", "songs", "voice", "voices", "maps"])
    {
        return Some(Action::KeepLocal(target(r).unwrap_or(Target::Selection)));
    }
    None
}

fn sizey(r: &Req) -> bool {
    r.any_ph(&["how big", "how large", "how much space", "how much storage", "how much room", "how much disk", "size of", "space does", "storage does", "using space", "use space", "uses space", "taking up", "take up", "takes up", "using up", "using storage", "using my", "eating"])
        || r.any(&["size", "space", "storage", "gb", "gigabytes"])
}

fn route_storage(r: &Req) -> Option<Action> {
    let q = router::question(r);
    if r.any(&["snapshot", "snapshots"]) || r.any_ph(&["local backups", "local backup", "local time machine", "time machine local"]) {
        if r.any(&["delete", "remove", "clear", "purge", "thin", "erase"]) || r.ph("get rid of") {
            return Some(Action::DeleteSnapshots);
        }
        return Some(Action::Snapshots);
    }
    if r.any(&["xcode", "deriveddata", "simulator", "simulators"]) || r.any_ph(&["derived data", "developer leftovers", "developer junk", "dev junk", "developer files", "developer caches", "device support", "build junk"]) {
        let junky = r.any(&["junk", "leftovers", "leftover", "derived", "deriveddata", "cache", "caches", "space", "clean", "cleanup", "simulators", "simulator", "storage", "big", "size", "data", "files", "support", "much"]);
        if !junky || r.any(&["install", "update", "download", "open", "launch"]) {
            return None;
        }
        if !q && (r.any(&["clean", "delete", "remove", "clear", "purge", "free", "trash", "cleanup", "wipe"]) || r.ph("get rid of")) {
            return Some(Action::CleanXcode);
        }
        return Some(Action::XcodeJunk);
    }
    // "restore deleted file", "I deleted a file by mistake", "get back my deleted photos":
    // the Trash is where deleted files go (git projects are handled earlier).
    if (r.has("deleted") || r.any_ph(&["by mistake", "by accident", "accidentally deleted"])) && r.any(&["restore", "recover", "undelete", "retrieve", "back", "mistake", "accident", "accidentally", "undo"]) && !r.any(&["branch", "commit", "stash", "email", "emails", "message", "messages", "note", "notes", "contact", "photos app", "password", "passwords", "backup", "backups"]) && !r.ph("time machine") {
        return Some(Action::RestoreFromTrash);
    }
    let trashy = r.any(&["trash", "rubbish", "trashcan"]) || r.ph("recycle bin");
    if trashy && !r.any(&["empty", "purge", "wipe", "move", "put", "send", "throw", "delete", "remove"]) {
        if r.any(&["restore", "recover", "undelete", "retrieve", "rescue"]) || r.any_ph(&["get back", "back from", "put back", "bring back", "out of the trash", "file back", "files back"]) {
            return Some(Action::RestoreFromTrash);
        }
        if r.any_ph(&["how big", "how large", "how much space", "how much is", "how much stuff", "trash size", "taking up", "using"]) || r.has("size") {
            return Some(Action::TrashSize);
        }
        if r.any_ph(&["what's in", "whats in", "what is in", "what's inside", "what is inside", "list", "contents", "see what", "look in", "look inside", "what did i delete", "what have i deleted", "items in", "files in", "show me the trash", "show the trash", "show trash", "show my trash"]) {
            return Some(Action::TrashContents);
        }
        return None;
    }
    if r.any(&["iphone", "ipad", "phone", "ios", "ipod"]) && r.any(&["backup", "backups"]) && !r.any(&["make", "create", "start", "now"]) {
        return Some(Action::PhoneBackups);
    }
    if (r.any_ph(&["photos library", "photo library", "photos app"]) || (r.has("photos") && r.has("library"))) && (sizey(r) || q) {
        return Some(Action::PhotosLibrary);
    }
    if r.any(&["mail", "email", "emails", "outlook"]) && (sizey(r) || r.has("attachments")) && !r.any(&["send", "write", "compose", "this"]) {
        return Some(Action::MailSize);
    }
    if r.any(&["messages", "imessage", "imessages", "texts", "whatsapp"]) && (sizey(r) || r.has("attachments")) && !r.any(&["send", "write"]) {
        return Some(Action::MessagesSize);
    }
    // Content Caching (sharing updates with other devices) is a different feature.
    if r.any(&["cache", "caches", "cached"]) && !r.any(&["safari", "chrome", "firefox", "browser", "dns", "edge", "brave", "npm", "pip", "brew", "yarn", "cargo", "content", "server", "update", "updates", "icloud", "ios", "iphone", "ipad", "devices", "device", "location", "external", "limit", "max", "share", "store", "volume", "caching"]) {
        return Some(Action::Caches);
    }
    if r.any_ph(&["how much did i free", "how much space did i free", "how much have i freed", "how much did i clear", "how much space did i clear", "space freed", "space i freed", "how much did that free", "how much did i save", "how much space did i save", "how much space did that free", "how much did i clean", "how much space have i freed", "how much space have i saved", "how much did i get back", "freed up so far"]) || (r.has("freed") && q) {
        return Some(Action::SpaceFreed);
    }
    let downloads = r.any(&["downloads", "download", "downloaded"]);
    // "delete old downloads" lists them and selects them in Finder, ready for
    // "delete these files" (OSBox never trashes the Downloads folder itself).
    if downloads && r.any(&["old", "older", "stale", "ancient", "months", "month", "year", "years"]) && !r.any(&["move"]) {
        return Some(Action::OldDownloads(months(r)));
    }
    if r.any(&["installer", "installers", "dmg", "dmgs", "pkg", "pkgs"]) && (r.any(&["old", "leftover", "leftovers", "unused"]) || r.ph("app installers")) && !r.any(&["delete", "remove", "trash", "clean", "bin", "move"]) {
        return Some(Action::OldInstallers);
    }
    let place = router::place(r, &["in", "inside", "from", "on", "under", "within", "of"]);
    let general = place.is_none() || place == Some(Place::Path(home()));
    let size_number = r.w.iter().any(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit())) && r.any(&["than", "over", "above"]);
    let bigword = r.any(&["big", "large", "huge", "biggest", "largest", "heavy", "heaviest", "massive"]);
    if r.any(&["video", "videos", "movie", "movies", "clips"]) && bigword && general && !size_number && !r.any(&["convert", "compress", "shrink", "play", "record"]) {
        return Some(Action::BigVideos);
    }
    if r.any_ph(&["biggest files", "largest files", "big files", "large files", "huge files", "biggest file", "largest file", "biggest things", "largest things", "biggest items", "largest items", "files taking the most", "files using the most"]) && general && !size_number && kind_in(r).is_none() {
        return Some(Action::BiggestFiles);
    }
    if r.any_ph(&["storage settings", "storage preferences", "storage management", "manage storage", "storage page", "open storage", "storage in settings", "storage in system settings", "storage panel", "storage pane"]) {
        return Some(Action::StorageSettings);
    }
    if r.any_ph(&["how big is", "how large is", "size of", "how much space does", "how much space is", "how much room does", "how much storage does", "how much space do", "what's taking up space in", "whats taking up space in", "what is taking up space in", "what's using space in", "what is using space in", "how much is in"]) && !r.any(&["mac", "computer", "disk", "drive", "ssd", "storage", "trash", "left", "free", "reduce", "shrink", "smaller", "decrease", "make"]) {
        if let Some(t) = target(r).filter(|t| !matches!(t, Target::Kind(..) | Target::Installers)) {
            return Some(Action::FolderSize(t));
        }
    }
    if r.any_ph(&["using space", "using my space", "using storage", "using my storage", "why is my mac full", "mac is full", "disk is full", "storage is full", "drive is full", "out of space", "running out of space", "run out of space", "storage full", "what's filling", "whats filling", "filling up", "free up space", "free up storage", "free up disk", "free some space", "free up some space", "clear space", "clear some space", "make space", "make room", "make some room", "clean up my mac", "clean my mac", "system data", "other storage", "where did my space go", "where is my space", "space hogs", "using my disk", "low on space", "low on storage", "not enough space", "not enough storage", "need more space", "need space"])
        || (r.any_ph(&["taking up", "takes up", "take up", "using the most", "using all", "eating", "hogging", "what's using", "whats using", "what is using", "what's taking", "whats taking", "what is taking"]) && r.any(&["space", "storage", "disk", "room", "gb", "drive", "ssd"]))
    {
        if r.any(&["coding", "code", "developer", "dev", "project", "projects", "node", "npm", "docker", "battery", "internet", "network", "bandwidth", "memory", "ram", "cpu"]) {
            return None;
        }
        // iCloud's own storage, downloaded voices, cleaning a Mac to give it away: Apple's guide.
        if r.any(&["icloud", "voices", "voice", "give", "sell", "selling"]) {
            return None;
        }
        return Some(Action::SpaceHogs);
    }
    if r.any_ph(&["how much space", "how much storage", "how much disk", "how much free", "free space", "space left", "storage left", "disk space", "space do i have", "storage do i have", "how full", "is my mac full", "is my disk full", "disk usage", "storage space", "available space", "space available", "how much room", "storage overview", "check storage", "check my storage", "check disk space", "storage status", "how much is left", "my storage", "drive space", "free storage", "remaining space", "space remaining", "storage remaining", "is my storage"]) {
        return Some(Action::Overview);
    }
    None
}

fn months(r: &Req) -> u32 {
    for (i, w) in r.w.iter().enumerate() {
        if let Ok(n) = w.parse::<u32>() {
            match r.w.get(i + 1).map(String::as_str) {
                Some("month" | "months") => return n.clamp(1, 120),
                Some("year" | "years") => return (n * 12).clamp(1, 120),
                Some("week" | "weeks") => return 1,
                _ => {}
            }
        }
    }
    if r.any_ph(&["a year", "one year", "last year"]) {
        12
    } else if r.any_ph(&["a month", "one month"]) {
        1
    } else {
        6
    }
}

fn route_files(r: &Req) -> Option<Action> {
    let q = router::question(r);
    let first = r.w.first().map(String::as_str).unwrap_or("");
    if r.has("heic") && r.any(&["website", "site"]) && r.any_ph(&["won't accept", "doesn't accept", "cannot accept"]) {
        return Some(Action::ConvertImages { what: Target::Selection, format: "jpeg".into() });
    }
    if (r.any(&["photos", "pictures", "files"]) && r.has("same") && r.any(&["twice", "duplicates"]))
        || (r.has("files") && r.any_ph(&["repeated copies", "identical files"]) && r.any(&["check", "find", "search", "look"]))
    {
        let place = router::place(r, &["in", "on", "from", "check", "search"]).unwrap_or(Place::Here);
        let kind = if r.has("files") { None } else { kind_in(r) };
        return Some(Action::Duplicates { place, kind });
    }
    if r.any(&["download", "downloaded", "downloads"]) && r.any(&["last", "latest", "newest"]) && r.has("open") {
        return Some(Action::OpenRecent { kind: kind_in(r), place: Some(Place::Path(files::home().join("Downloads"))), selected: false });
    }
    if r.has("browser") && r.has("downloads") && r.any_ph(&["just save", "just saved"]) {
        return Some(Action::RecentDownloads);
    }
    if r.has("finder") && r.any_ph(&["can't see", "cannot see", "can't find"]) && r.raw.split_whitespace().any(|w| w.starts_with('.') && w.len() > 1) {
        return Some(Action::ShowHidden(true));
    }
    if r.has("file") && r.any(&["created", "modified"]) && r.has("date") {
        return Some(Action::Info(target(r).unwrap_or(Target::Selection)));
    }
    if r.has("zip") && r.has("open") && r.any(&["inside", "unpack", "extract"]) {
        return Some(Action::Unzip(if r.has("this") { Target::Selection } else { target(r)? }));
    }
    if first == "put" && r.has("new") && r.has("folder") {
        let words: Vec<&str> = r.raw.split_whitespace().collect();
        let start = words.iter().position(|w| w.eq_ignore_ascii_case("new"))? + 1;
        let end = words.iter().position(|w| w.eq_ignore_ascii_case("folder"))?;
        if end > start {
            let name = words[start..end].join(" ");
            let place = router::place(&strip_name(r, &name), &["in", "on", "inside"]).unwrap_or(Place::Here);
            return Some(Action::NewFolder { name, place });
        }
    }
    // Undo of OSBox's own file moves.
    if r.any_ph(&["put those files back", "put the files back", "put them back", "put these files back", "put my files back", "undo the move", "undo that move", "undo last move", "undo the last move", "undo my move", "move them back", "move those back", "move the files back", "move those files back", "undo the rename", "undo renaming", "undo the tidy", "undo tidy", "undo organize", "undo organise", "undo the sort", "unsort my downloads", "put my downloads back", "put my desktop back", "restore the files you moved", "undo the delete", "undo delete", "undelete those", "bring those files back", "bring the files back"]) && !r.any(&["password", "passwords", "note", "notes", "contact", "contacts", "email", "emails", "message", "messages", "photo", "photos", "event", "reminder", "app"]) {
        return Some(Action::PutBack);
    }
    // New folder.
    if r.any_ph(&["make a folder", "create a folder", "new folder", "make a new folder", "create a new folder", "make folder", "create folder", "add a folder", "add a new folder"]) && !r.any(&["shortcut", "alias", "smart", "updates", "itself", "automatically", "blue", "red", "green", "yellow", "purple", "orange", "pink", "color", "colour", "icon", "selection", "selected"]) && !r.ph("from files") {
        let name = slot_name(r, &["called", "named", "titled"]).unwrap_or_else(|| "New Folder".into());
        // "make a folder called test here": "here" says where, it isn't part of the name.
        let name = if router::quoted(&r.raw).is_some() { name } else {
            ["here", "in here", "in this folder", "right here", "please"].iter().find_map(|t| name.strip_suffix(&format!(" {t}"))).map(str::to_string).unwrap_or(name)
        };
        let place = router::place(&strip_name(r, &name), &["in", "inside", "on", "under", "within", "at"]).unwrap_or(Place::Here);
        return Some(Action::NewFolder { name, place });
    }
    if r.any_ph(&["copy the path", "copy path", "copy file path", "copy the file path", "copy its path", "copy the folder path", "copy folder path", "copy the location", "copy the full path", "copy full path", "path to clipboard", "path to the clipboard"]) {
        return Some(Action::CopyPath(target(r).unwrap_or(Target::Selection)));
    }
    if r.any(&["checksum", "sha256", "sha-256", "sha1", "sha-1", "md5", "sha512", "hash"]) || r.any_ph(&["verify download", "verify the download", "verify this download", "verify this file", "check the download", "is this download safe", "is this download genuine", "file is genuine", "file is authentic"]) {
        if r.any(&["password", "hashtag"]) {
            return None;
        }
        return Some(Action::Checksum { what: target(r).unwrap_or(Target::Selection), expected: expected_hash(&r.raw) });
    }
    let compare = r.any(&["compare", "comparing", "identical", "different", "difference", "differences", "differ", "diff"]) || r.any_ph(&["the same", "same file", "same files", "same folder", "same as"]);
    // "open file with a different app", "combine folders with the same name": not a comparison.
    if compare && !r.any(&["git", "commit", "branch", "branches", "price", "prices", "app", "combine", "merge", "name"]) && (r.any(&["files", "file", "folders", "folder", "these", "those", "directories", "documents"]) || !raw_paths(&r.raw).is_empty() || file_names(&r.raw).len() >= 2) {
        let t = target(r).unwrap_or(Target::Selection);
        if r.any(&["folders", "folder", "directories", "directory"]) {
            return Some(Action::CompareFolders(t));
        }
        return Some(Action::CompareFiles(t));
    }
    // Passwords, zip and disk images.
    let pw = r.any(&["password", "passcode", "encrypt", "encrypted", "lock", "locked", "password-protect", "password-protected", "protect"]);
    if pw && r.any(&["zip", "zipped", "archive", "compress"]) {
        return Some(Action::ZipWithPassword(target(&without(r, ZIP_WORDS)).unwrap_or(Target::Folder(Place::Here))));
    }
    // A locking word is needed: "which files here mention password" is a search.
    let locking = r.any(&["lock", "encrypt", "protect", "password-protect", "secure"]) || (r.any(&["password", "passcode"]) && r.any(&["add", "put", "set", "with", "behind"]));
    if pw && locking && r.any(&["folder", "folders", "disk", "image", "dmg", "vault", "this", "these", "files"]) && !r.any(&["screen", "mac", "computer", "account", "login", "wifi", "note", "notes", "pdf", "backup", "back", "virus", "viruses", "malware", "mention", "mentions", "mentioning", "containing", "contain", "contains", "which", "find", "search"]) && !q {
        return Some(Action::LockFolder(target(r).unwrap_or(Target::Folder(Place::Here))));
    }
    let extract_media = first == "extract" && r.any(&["text", "audio", "sound", "page", "pages", "images", "pictures", "words", "frame", "frames", "music"]);
    if !extract_media && !r.any(&["stack", "stacks", "window", "windows", "sidebar"]) && (matches!(first, "unzip" | "extract" | "decompress" | "unpack" | "unarchive" | "expand") || r.any_ph(&["open this zip", "open the zip", "open zip"])) {
        if let Some(t) = target(r) {
            return Some(Action::Unzip(t));
        }
        if r.any(&["zip", "archive", "this", "it"]) {
            return Some(Action::Unzip(Target::Selection));
        }
    }
    if (matches!(first, "zip" | "compress") || r.any_ph(&["make a zip", "make zip", "create a zip", "put in a zip", "into a zip", "zip up"])) && !versioned(r) {
        if r.any(&["video", "videos", "photo", "photos", "image", "images", "pdf"]) && !r.any(&["folder", "zip"]) {
            return None;
        }
        // "compress Big Video.mov": shrinking a video, PDF or photo, not zipping it.
        let names = file_names(&r.raw);
        if first == "compress" && !names.is_empty() && names.iter().all(|n| matches!(ext_of(Path::new(n)).as_deref(), Some("mov" | "mp4" | "m4v" | "avi" | "mkv" | "pdf" | "jpg" | "jpeg" | "png" | "heic"))) {
            return None;
        }
        return Some(Action::Zip(target(&without(r, ZIP_WORDS)).unwrap_or(Target::Folder(Place::Here))));
    }
    // Image conversion and resizing.
    if first == "convert" || first == "change" || first == "turn" || first == "save" {
        if let Some((left, right)) = split_to(&r.raw) {
            let (lr, rr) = (router::normalize(&left), router::normalize(&right));
            if let Some(format) = image_format(&rr) {
                // "turn this into a jpeg": the selected picture.
                let bare_this = lr.any(&["this", "these", "it", "them", "selected"]) && kind_in(&lr).is_none() && file_names(&left).is_empty() && format != "pdf";
                if is_image_target(&lr) || bare_this {
                    let what = target(&lr).unwrap_or(Target::Selection);
                    return Some(Action::ConvertImages { what, format });
                }
            }
        }
    }
    if (r.any(&["resize", "smaller", "shrink", "downsize", "downscale", "scale"]) || r.any_ph(&["reduce the size", "reduce size", "make smaller", "less big", "too big to email", "too large to email", "too big to send", "too big to attach", "too large to send"])) && is_image_target(r) && !r.any(&["text", "font", "window", "icons", "pointer", "cursor"]) {
        let pixels = r.w.iter().filter_map(|w| w.trim_end_matches("px").parse::<u32>().ok()).find(|n| (100..=10000).contains(n)).unwrap_or(1600);
        // "photos are too big to email": the selected photos, unless a folder is named.
        let what = match target(r) {
            Some(Target::Kind(_, Place::Here)) if router::place(r, &["in", "inside", "from", "on", "under", "within"]).is_none() => Target::Selection,
            Some(t) => t,
            None => Target::Selection,
        };
        return Some(Action::ResizeImages { what, pixels });
    }
    // Organizing.
    let downloads = r.any(&["downloads", "download"]);
    if downloads && (r.any(&["organize", "organise", "tidy", "declutter", "categorize", "categorise"]) || r.any_ph(&["into folders", "by type", "by file type", "clean up my downloads", "clean up downloads", "clean my downloads", "sort out my downloads", "sort out downloads"])) && !r.any(&["old", "older", "months"]) {
        return Some(Action::OrganizeDownloads);
    }
    if r.has("desktop") && (r.any(&["tidy", "declutter", "messy", "cluttered", "organize", "organise"]) || r.any_ph(&["everything on my desktop into", "move everything on my desktop", "put my desktop files", "desktop files into folders", "desktop into folders", "desktop into a folder"]) || r.any_ph(&["clean up my desktop", "clean up the desktop", "clean my desktop", "clean the desktop", "clear my desktop", "clear the desktop", "clear off my desktop", "clean up desktop", "clear desktop", "clean desktop"])) && !r.any(&["icons", "widgets", "wallpaper", "background", "stacks"]) {
        return Some(Action::TidyDesktop);
    }
    if (first == "sort" || first == "arrange" || r.any_ph(&["sort by", "sorted by", "order by", "arrange by"])) && !r.any(&["organize", "organise", "email", "emails", "mail", "messages", "notes", "reminders", "contacts", "songs", "music", "playlist", "tabs", "windows", "lines", "spreadsheet", "column", "rows", "photos", "array", "list"]) {
        if let Some(by) = sort_by(r) {
            let place = router::place(r, &["sort", "arrange", "in", "my", "the", "of"]).unwrap_or(Place::Here);
            // Desktop stacks are grouped from the desktop's View menu (Apple's guide).
            if !r.any(&["stack", "stacks"]) {
                return Some(Action::SortView { place, by });
            }
        }
    }
    if r.any(&["duplicate", "duplicates", "dupes", "duplicated", "dups"]) && !r.any(&["window", "tab", "line", "slide", "page", "layer"]) && !matches!(first, "duplicate") {
        let place = router::place(r, &["in", "inside", "from", "on", "under", "within", "of", "across"]).unwrap_or(Place::Here);
        return Some(Action::Duplicates { place, kind: kind_in(r) });
    }
    // Tags.
    let words: Vec<String> = r.w.iter().flat_map(|w| w.split('-').map(str::to_string).collect::<Vec<_>>()).collect();
    let color = words.iter().find_map(|w| tag_color(w));
    let tagword = words.iter().any(|w| matches!(w.as_str(), "tag" | "tags" | "tagged" | "label" | "labelled" | "labeled" | "untag"));
    if tagword && !versioned(r) && !r.any(&["git", "html", "photo", "people", "face", "faces", "location", "release", "version", "commit"]) {
        if (r.any(&["show", "find", "list", "which", "where", "see", "search", "display"]) || q) && !r.any(&["remove", "clear", "delete"]) {
            if let Some(c) = color {
                return Some(Action::FindTag(c));
            }
        }
        if r.any(&["remove", "clear", "delete", "untag"]) || words.iter().any(|w| w == "untag") {
            return Some(Action::Tag { what: target(r).unwrap_or(Target::Selection), color: None });
        }
        if let Some(c) = color {
            return Some(Action::Tag { what: target(r).unwrap_or(Target::Selection), color: Some(c) });
        }
    }
    // Alias on the desktop.
    // A desktop alias needs something to point at; "make a shortcut for accessibility",
    // "add a vocal shortcut" are other kinds of shortcut.
    let alias_of = r.has("alias") || (r.any(&["desktop", "file", "files", "folder", "folders", "this", "these", "selected", "document"]) || !file_names(&r.raw).is_empty() || !raw_paths(&r.raw).is_empty() || r.w.iter().any(|w| !matches!(w.as_str(), "mac" | "computer" | "everywhere" | "apps") && named_place(w).is_some()));
    if (r.any(&["alias", "shortcut", "shortcuts"]) && !r.any(&["keyboard", "key", "keys", "hotkey", "siri", "app", "command", "keystroke", "email", "mail", "vocal", "voice", "accessibility", "menu", "own", "custom", "describing", "press", "item", "items", "automation", "automate", "shortcuts app", "website", "safari"])) && alias_of && r.any(&["make", "create", "put", "add", "place", "new"]) {
        let desktop = Place::Path(home().join("Desktop"));
        let place = if r.has("desktop") {
            desktop
        } else {
            // "… in my Documents": the last named folder after on/in.
            let mut found = None;
            for (i, w) in r.w.iter().enumerate() {
                if matches!(w.as_str(), "on" | "in" | "into" | "inside") {
                    let next = r.w[i + 1..].iter().find(|x| !matches!(x.as_str(), "my" | "the"));
                    if let Some(p) = next.and_then(|n| named_place(n)) {
                        found = Some(Place::Path(p));
                    }
                }
            }
            found.unwrap_or(desktop)
        };
        let what = target(&without(r, &["desktop", "shortcut", "shortcuts", "alias"])).unwrap_or(Target::Selection);
        return Some(Action::Alias { what, place });
    }
    // Finder preferences.
    let set_words = |r: &Req| -> Option<bool> {
        if r.any(&["hide", "hidden", "stop", "remove", "off", "disable", "never", "don't", "dont"]) && !r.any(&["show", "always", "on"]) {
            Some(false)
        } else if r.any(&["show", "always", "on", "enable", "see", "display", "reveal", "unhide", "turn"]) {
            Some(true)
        } else {
            None
        }
    };
    if r.any_ph(&["file extensions", "filename extensions", "file name extensions", "file extension", "show extensions", "hide extensions", "extensions in finder", "show the extensions", "file endings", "file types at the end"]) && !r.any(&["chrome", "safari", "browser", "firefox", "vscode", "code"]) {
        if r.any(&["hide", "stop"]) || r.ph("don't show") {
            return Some(Action::ShowExtensions(false));
        }
        return set_words(r).map(Action::ShowExtensions);
    }
    if r.any_ph(&["hidden files", "hidden folders", "invisible files", "dot files", "dotfiles", "hidden items", "secret files"]) && !r.any(&["find", "search", "delete", "remove"]) {
        let on = !(r.any(&["hide", "conceal", "stop", "off", "disable"]) || r.any_ph(&["don't show", "dont show", "stop showing"]));
        return Some(Action::ShowHidden(on));
    }
    if r.any_ph(&["path bar", "pathbar", "folder path in finder", "full path in finder", "show path in finder", "path in finder", "path at the bottom", "breadcrumb", "breadcrumbs"]) {
        return set_words(r).or(Some(true)).map(|on| Action::FinderBar { status: false, on });
    }
    if r.ph("status bar") && (r.has("finder") || r.any_ph(&["free space in finder", "item count"])) && !r.any(&["safari", "chrome", "browser"]) {
        return set_words(r).or(Some(true)).map(|on| Action::FinderBar { status: true, on });
    }
    if r.has("finder") && (r.any_ph(&["new window", "new windows", "new finder window", "new finder windows", "finder open", "finder opens", "finder start", "finder starts", "finder show", "open to", "start in", "starts in", "start at", "open in", "opens in", "open my", "default folder", "first open"])) {
        let code = if r.any(&["desktop"]) {
            "PfDe"
        } else if r.any(&["documents"]) {
            "PfDo"
        } else if r.any(&["downloads"]) {
            "PfLo"
        } else if r.any(&["recents", "recent"]) {
            "PfAF"
        } else if r.any(&["home", "user"]) {
            "PfHm"
        } else {
            return None;
        };
        return Some(Action::FinderNewWindow(code.into()));
    }
    if r.any_ph(&["list view", "icon view", "icons view", "column view", "columns view", "gallery view"]) && (r.any(&["always", "default", "every", "all", "use", "make", "set", "switch", "prefer", "everywhere"]) || r.has("finder")) {
        let code = if r.ph("list view") {
            "Nlsv"
        } else if r.any_ph(&["column view", "columns view"]) {
            "clmv"
        } else if r.ph("gallery view") {
            "glyv"
        } else {
            "icnv"
        };
        return Some(Action::FinderView(code.into()));
    }
    if r.any_ph(&["library folder", "open library", "open my library", "show library", "show my library", "user library", "~/library", "go to library", "go to my library", "find my library", "where is my library", "where is the library"]) && !r.any(&["photos", "photo", "music", "itunes", "books", "calibre", "lightroom"]) {
        return Some(Action::OpenLibrary);
    }
    // Finding things.
    if r.any(&["screenshot", "screenshots", "screengrab", "screengrabs"]) || r.ph("screen shot") || r.ph("screen shots") || r.ph("screen recording") {
        if r.any(&["change", "set", "switch", "default", "instead"]) {
            return None; // screenshot settings belong to another area
        }
        if r.any(&["take", "capture", "grab", "record", "format", "save", "timer", "shortcut", "copy", "delay", "text", "ocr", "read", "translate", "as", "window", "jpg", "png", "pdf", "area", "annotate", "edit", "crop", "ask", "question"]) && !r.any(&["where", "where's", "wheres", "go", "went", "gone"]) {
            return None;
        }
        if !r.any(&["where", "where's", "wheres", "latest", "last", "recent", "recently", "find", "show", "list", "newest", "went", "go", "gone", "missing", "see", "my", "locate"]) {
            return None;
        }
        let place = router::place(r, &["in", "inside", "from", "on", "under", "within"]);
        if place.is_some() && !r.any(&["where", "where's", "wheres", "latest", "last", "recent"]) {
            return None; // "find screenshots on my desktop": P1 find by kind
        }
        return Some(Action::Screenshots);
    }
    if r.any_ph(&["just download", "just downloaded", "recent downloads", "recent download", "latest download", "latest downloads", "last download", "last downloaded", "recently downloaded", "where did my download", "where's my download", "wheres my download", "where is my download", "where did the download", "newest download", "newest downloads", "what did i download", "downloaded today", "my downloads go", "did my download go", "where do downloads go", "where do my downloads go", "the file i downloaded", "file i just downloaded", "the thing i downloaded", "thing i downloaded", "last thing i downloaded", "latest thing i downloaded", "what i downloaded"]) {
        return Some(Action::RecentDownloads);
    }
    if r.any_ph(&["what was i working on", "recently used", "recent files", "recent documents", "files i used", "files i opened", "files i was working on", "recently opened", "last opened", "what did i work on", "what have i been working on", "documents i opened", "files i've opened", "files ive opened", "last used", "what did i open"]) {
        return Some(Action::RecentlyUsed);
    }
    if let Some((text, kind, place)) = find_text(r) {
        return Some(Action::FindText { text, kind, place });
    }
    // Delete to Trash.
    let to_trash = r.any_ph(&["to the trash", "to trash", "in the trash", "into the trash", "in the bin", "to the bin"]);
    if (matches!(first, "delete" | "trash" | "remove" | "erase" | "bin") || r.any_ph(&["get rid of", "throw away", "throw out"]) || (to_trash && matches!(first, "move" | "put" | "send" | "throw" | "drag")))
        && !r.any(&["app", "apps", "application", "program", "account", "user", "snapshot", "snapshots", "line", "word", "text", "email", "emails", "message", "messages", "contact", "event", "reminder", "note", "printer", "wifi", "network", "history", "cookies", "password", "branch", "commit", "widget", "user", "project", "git", "repo", "repository", "change", "changes", "stash", "untracked", "tracked", "tag", "tags", "saved", "location", "locations", "gps", "metadata", "exif", "background", "watermark", "password", "duplicates", "formatting", "audio", "sound", "red", "noise", "page", "pages", "login", "startup", "junk", "cache", "caches", "wallpaper", "wallpapers", "iphone", "ipad", "synced", "playground", "object", "person", "someone", "something", "space", "spaces"])
    {
        let left = if to_trash { split_to(&r.raw).map(|(l, _)| router::normalize(&l)) } else { None };
        let src = left.as_ref().unwrap_or(r);
        let t = if src.any(&["installer", "installers", "dmg", "dmgs"]) && !src.any(&["this", "these", "selected"]) {
            Some(Target::Installers)
        } else {
            target(src)
        };
        if let Some(t) = t {
            if matches!(t, Target::Folder(Place::Here)) && !src.any_ph(&["this folder", "current folder"]) {
                return None;
            }
            // A whole folder only when it's clearly meant ("everything in my Downloads",
            // "delete the Downloads folder"); "delete icloud data" or "delete a desktop"
            // (a Space) is not that.
            let all = src.any(&["all", "every", "everything", "entire", "whole", "contents"]);
            if matches!(t, Target::Folder(Place::Path(_))) && !all && !src.any(&["folder", "folders"]) {
                return None;
            }
            // A whole kind only in the plural or with "all": "delete the pdfs in
            // Downloads", never "get rid of a document" or "remove something from a photo".
            if matches!(t, Target::Kind(..)) && !all && !src.any(&["files", "these", "those"]) && src.w.iter().any(|w| matches!(w.as_str(), "document" | "photo" | "picture" | "pic" | "image" | "song" | "video" | "movie" | "screenshot" | "spreadsheet" | "presentation" | "archive" | "recording" | "clip")) && !src.w.iter().any(|w| w.len() > 3 && w.ends_with('s') && files::kind_for(w).is_some()) {
                return None;
            }
            return Some(Action::Trash(t));
        }
        // Only what the person points at: "delete these files", "delete this".
        // "delete junk files" or "get rid of old files" names nothing in particular.
        if src.any(&["selected", "these", "those", "this", "them", "it"]) && !src.any(&["junk", "old", "unused", "unnecessary", "useless", "temporary", "temp", "all"]) {
            return Some(Action::Trash(Target::Selection));
        }
        return None;
    }
    // Move, copy, rename.
    // "back up photos to icloud" means iCloud Photos / Desktop & Documents in iCloud, not a copy.
    let cloud_backup = matches!(first, "backup" | "back") && r.any(&["icloud", "cloud"]);
    if matches!(first, "move" | "copy" | "transfer" | "backup" | "back" | "put") && !cloud_backup && !r.any(&["window", "windows", "dock", "menu", "cursor", "mouse", "text", "tab", "tabs", "app", "photo library", "clipboard"]) {
        let (left, right) = split_to(&r.raw)?;
        let (lr, rr) = (router::normalize(&left), router::normalize(&right));
        let what = target(&lr).or_else(|| lr.any(&["file", "files", "folder", "these", "those", "this", "it", "them", "selected"]).then_some(Target::Selection))?;
        let to = dest(&rr)?;
        if first == "move" || (first == "put" && !r.ph("put a copy")) {
            return Some(Action::Move { what, to });
        }
        return Some(Action::Copy { what, to });
    }
    if first == "rename" && !r.any(&["mac", "computer", "printer", "wifi", "network", "user", "account", "branch", "disk", "drive", "volume", "partition", "hotspot", "bluetooth", "device", "iphone", "airdrop"]) {
        let (left, right) = split_to(&r.raw)?;
        let lr = router::normalize(&left);
        let name = right.trim().trim_matches(|c| c == '"' || c == '“' || c == '”' || c == '\'' || c == '.' || c == '?').to_string();
        let name = series_base(&name);
        if name.is_empty() || name.contains('/') {
            return None;
        }
        let what = target(&lr).or_else(|| lr.any(&["file", "files", "folder", "these", "those", "this", "it", "them", "selected", "photos", "pictures"]).then_some(Target::Selection))?;
        return Some(Action::Rename { what, to: name });
    }
    // One file: reveal, preview, info, open.
    if r.any_ph(&["show me where", "show where", "show in finder", "show it in finder", "reveal", "where is the file", "where is this file", "find it in finder", "locate in finder", "which folder is", "what folder is", "folder this file is in", "folder it's in", "folder its in", "folder that this file is in", "file in finder", "files in finder", "this in finder", "it in finder"]) || (matches!(first, "where" | "where's" | "wheres") && !file_names(&r.raw).is_empty())
        // "show Resume Draft.docx in Finder"
        || (r.ph("in finder") && matches!(first, "show" | "find" | "locate" | "highlight") && !file_names(&r.raw).is_empty()) {
        let t = target(r).filter(|t| !matches!(t, Target::Kind(..) | Target::Folder(Place::Here))).or_else(|| (r.any(&["this", "file", "it", "these", "selected"]) || r.starts("reveal") || r.has("finder")).then_some(Target::Selection))?;
        return Some(Action::Reveal(t));
    }
    if (matches!(first, "preview" | "peek") || r.any_ph(&["quick look", "quicklook", "preview this", "preview the", "preview it", "peek at", "look inside this", "show a preview"])) && !r.any(&["app", "settings", "pane", "panel", "extensions", "extension"]) && r.w.len() > 1 {
        return Some(Action::Preview(target(r).unwrap_or(Target::Selection)));
    }
    if r.any_ph(&["when was", "file info", "info about", "information about", "details of", "details about", "get info", "how old is", "where did this file come from", "where was this downloaded", "where did this come from", "who made this file", "what kind of file", "what type of file", "what is this file", "what's this file", "whats this file", "file details", "info on this", "info for this"]) && (r.any(&["file", "this", "it", "folder", "document"]) || !file_names(&r.raw).is_empty() || !raw_paths(&r.raw).is_empty()) && !r.any(&["mac", "macos", "computer", "battery", "update"]) {
        return Some(Action::Info(target(r).filter(|t| !matches!(t, Target::Kind(..))).unwrap_or(Target::Selection)));
    }
    // "open this in Preview", "open these with TextEdit".
    if matches!(first, "open" | "view") && r.any(&["this", "these", "it", "them", "selected", "file", "files"]) {
        if let Some(app) = r.after("in").or_else(|| r.after("with")).filter(|a| mac::is_app_name(a)) {
            return Some(Action::OpenWith(target(r).filter(|t| !matches!(t, Target::Kind(..))).unwrap_or(Target::Selection), app.to_string()));
        }
    }
    if (matches!(first, "duplicate" | "dupe") && !r.any(&["display", "screen", "tv", "monitor", "displays", "mirror"])) || r.any_ph(&["make a copy of this", "make a copy of these", "copy this file here"]) {
        return Some(Action::Duplicate(target(r).filter(|t| !matches!(t, Target::Kind(..) | Target::Folder(_))).unwrap_or(Target::Selection)));
    }
    // Open or view a file: "view invoice.pdf", "open SOUTHERN TIER.pdf",
    // "open a pdf", "view this pdf", "open the newest photo in downloads".
    let view_verb = matches!(first, "open" | "view" | "display") || r.starts("look at") || (first == "read" && r.any(&["file", "pdf", "pdfs", "document", "doc"]));
    // Not "open PDF files with Preview" (the default app) or "read this to me" (aloud).
    let default_app = r.has("with") && (r.any(&["files", "always", "default"]) || r.after("with").is_some_and(mac::is_app_name));
    // "open word", "open code", "open the music app": an app, not a kind of file.
    let named_app = {
        let rest: Vec<&str> = r.w.iter().skip(1).map(String::as_str).filter(|w| !matches!(*w, "the" | "my" | "a" | "an" | "app" | "application" | "program" | "up")).collect();
        !rest.is_empty() && mac::is_app_name(&rest.join(" "))
    };
    let aloud = r.any_ph(&["to me", "aloud", "out loud"]);
    if view_verb && !default_app && !aloud && !named_app && !r.raw.contains(':') && !r.any(&["app", "application", "settings", "terminal", "website", "url", "link", "tab", "window"]) {
        let paths = raw_paths(&r.raw);
        if !paths.is_empty() && paths.iter().all(|p| p.is_file()) {
            return Some(Action::OpenFile(Target::Paths(paths)));
        }
        // The whole rest as one name, so spaces stay: "open SOUTHERN TIER.pdf".
        let rest = r.raw.trim().splitn(if r.starts("look at") { 3 } else { 2 }, char::is_whitespace).last().unwrap_or("").trim();
        let rest = rest.trim_matches(|c| c == '"' || c == '“' || c == '”' || c == '\'' || c == '?' || c == '!').trim_end_matches('.').trim();
        // "open up …", "pull up …": the particle isn't part of the name.
        let rest = rest.strip_prefix("up ").unwrap_or(rest).trim();
        // A full path with spaces, typed or dragged in ("~/My Files/a b.pdf", "/x/a\ b.pdf").
        let unescaped = rest.replace("\\ ", " ");
        let full = if let Some(t) = unescaped.strip_prefix("~/") { home().join(t) } else { PathBuf::from(&unescaped) };
        if full.is_absolute() && (full.is_file() || (!full.exists() && looks_like_file(&unescaped))) {
            // A missing file says so, with its exact path.
            return Some(Action::OpenFile(Target::Paths(vec![full])));
        }
        if paths.is_empty() && !rest.contains('/') && !router::quoted(&r.raw).is_some() && looks_like_file(rest) && rest.split_whitespace().count() > 1 {
            return Some(Action::OpenFile(Target::Names(vec![rest.to_string()])));
        }
        let names = file_names(&r.raw);
        if !names.is_empty() && paths.is_empty() {
            return Some(Action::OpenFile(Target::Names(names)));
        }
        // A kind of file, not a folder name ("open documents" is the folder).
        let kind = r.w.iter().filter(|w| named_place(w).is_none() || matches!(w.as_str(), "pdf" | "pdfs")).find_map(|w| kind_for(w));
        let selected = r.any(&["this", "these", "selected", "it"]);
        let generic = r.any(&["file", "document", "doc"]);
        if kind.is_some() || (generic && selected) {
            let place = router::place(r, &["in", "inside", "from", "on", "under"]).filter(|p| *p != Place::Here || r.any_ph(&["this folder", "current folder"]));
            return Some(Action::OpenRecent { kind, place, selected });
        }
    }
    None
}

/// "documents mentioning Acme", "files that contain the word invoice".
fn find_text(r: &Req) -> Option<(String, Option<Kind>, Option<Place>)> {
    const KEYS: &[&str] = &["mentioning", "that mention", "which mention", "that mentions", "which mentions", "that talk about", "talking about", "that talks about", "with the text", "with the word", "with the words", "with the phrase", "containing the text", "containing the word", "containing the words", "containing the phrase", "that contain the word", "that contain the text", "that contain the words", "that contains the word", "that say", "which say", "that says", "with the name of", "about the"];
    let lower = r.raw.to_lowercase();
    let key = KEYS.iter().filter(|k| r.ph(k)).max_by_key(|k| k.len())?;
    let at = lower.find(&format!("{key} "))? + key.len() + 1;
    let mut text = r.raw[at..].trim().to_string();
    if let Some(q) = router::quoted(&text) {
        text = q;
    } else {
        // Cut a trailing place: "Acme in my Downloads".
        let words: Vec<&str> = text.split_whitespace().collect();
        let mut keep = words.len();
        for (i, w) in words.iter().enumerate() {
            let lw = w.to_lowercase();
            if matches!(lw.as_str(), "in" | "inside" | "from" | "on" | "under") {
                let next = words.get(i + 1).map(|n| n.to_lowercase()).unwrap_or_default();
                let next2 = words.get(i + 2).map(|n| n.to_lowercase()).unwrap_or_default();
                let n = next.trim_matches(|c: char| !c.is_alphanumeric() && c != '/' && c != '~');
                if named_place(n).is_some() || matches!(n, "my" | "this" | "the" | "here") || n.starts_with('/') || n.starts_with('~') || named_place(next2.trim_matches(|c: char| !c.is_alphanumeric())).is_some() {
                    keep = i;
                    break;
                }
            }
        }
        text = words[..keep].join(" ");
    }
    let text = text.trim().trim_matches(|c: char| c == '?' || c == '.' || c == '!' || c == '"').trim().to_string();
    if text.is_empty() || text.len() > 200 {
        return None;
    }
    let before = router::normalize(&r.raw[..at.saturating_sub(key.len() + 1)]);
    let kind = kind_in(&before);
    let place = router::place(r, &["in", "inside", "from", "on", "under", "within"]).filter(|p| *p != Place::Path(home()));
    Some((text, kind, place))
}

fn sort_by(r: &Req) -> Option<SortBy> {
    if r.any(&["created", "creation"]) {
        Some(SortBy::Created)
    } else if r.any(&["date", "dates", "modified", "newest", "oldest", "recent", "time", "added"]) {
        Some(SortBy::Modified)
    } else if r.any(&["size", "biggest", "largest", "smallest"]) {
        Some(SortBy::Size)
    } else if r.any(&["kind", "type", "types"]) {
        Some(SortBy::Kind)
    } else if r.any(&["name", "names", "alphabetical", "alphabetically", "a-z"]) {
        Some(SortBy::Name)
    } else {
        None
    }
}

fn tag_color(word: &str) -> Option<String> {
    Some(
        match word {
            "red" => "Red",
            "orange" => "Orange",
            "yellow" => "Yellow",
            "green" => "Green",
            "blue" => "Blue",
            "purple" | "violet" => "Purple",
            "gray" | "grey" => "Gray",
            _ => return None,
        }
        .to_string(),
    )
}

/// "Holiday-1, 2, 3" → "Holiday"; "final.pdf" stays.
fn series_base(name: &str) -> String {
    let first = name.split(',').next().unwrap_or("").trim();
    let trimmed = first.trim_end_matches(|c: char| c.is_ascii_digit());
    if trimmed.len() < first.len() && (trimmed.ends_with('-') || trimmed.ends_with(' ') || trimmed.ends_with('_')) && name.contains(',') {
        return trimmed.trim_end_matches(['-', ' ', '_']).to_string();
    }
    first.to_string()
}

/// "v1.0", "2.3.1": a version or git tag, not a file.
fn versioned(r: &Req) -> bool {
    r.w.iter().any(|w| {
        let v = w.trim_start_matches('v');
        v.contains('.') && v.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    })
}

const ZIP_WORDS: &[&str] = &["zip", "zipped", "zips", "archive", "compress", "compressed"];

/// The request with some words removed (so "zip" in "zip this folder" isn't read as a file kind).
fn without(r: &Req, words: &[&str]) -> Req {
    let kept: Vec<&str> = r.raw.split_whitespace().filter(|w| !words.contains(&w.to_lowercase().trim_matches(|c: char| !c.is_alphanumeric()))).collect();
    router::normalize(&kept.join(" "))
}

/// Text slot after "called"/"named", quoted text first.
fn slot_name(r: &Req, keys: &[&str]) -> Option<String> {
    if let Some(q) = router::quoted(&r.raw) {
        return Some(q);
    }
    let raw_words: Vec<&str> = r.raw.split_whitespace().collect();
    let i = raw_words.iter().position(|w| keys.iter().any(|k| w.eq_ignore_ascii_case(k)))?;
    let mut rest: Vec<&str> = raw_words[i + 1..].to_vec();
    // Stop before " in <place>" / " on my desktop".
    if let Some(j) = rest.iter().position(|w| {
        let lw = w.to_lowercase();
        matches!(lw.as_str(), "in" | "on" | "inside" | "under")
    }) {
        let next = rest.get(j + 1).map(|w| w.to_lowercase()).unwrap_or_default();
        if named_place(&next).is_some() || matches!(next.as_str(), "my" | "the" | "this") || next.starts_with('/') || next.starts_with('~') {
            rest.truncate(j);
        }
    }
    let name = rest.join(" ").trim_matches(|c: char| c == '.' || c == '?' || c == '!' || c == '"').trim().to_string();
    (!name.is_empty() && !name.contains('/')).then_some(name)
}

/// The request without the slot text, so a name like "Downloads backup" isn't read as a place.
fn strip_name(r: &Req, name: &str) -> Req {
    router::normalize(&r.raw.replacen(name, " ", 1))
}

/// Splits "move X to Y" at the last " to ", " into " or " onto ".
fn split_to(raw: &str) -> Option<(String, String)> {
    let lower = raw.to_lowercase();
    let mut best: Option<(usize, usize)> = None;
    for key in [" to ", " into ", " onto ", " as "] {
        if let Some(i) = lower.rfind(key) {
            if best.is_none_or(|(b, _)| i > b) {
                best = Some((i, key.len()));
            }
        }
    }
    let (i, n) = best?;
    let (left, right) = (raw[..i].trim(), raw[i + n..].trim());
    (!left.is_empty() && !right.is_empty()).then(|| (left.to_string(), right.to_string()))
}

fn expand(t: &str) -> PathBuf {
    if let Some(rest) = t.strip_prefix("~/") {
        home().join(rest)
    } else if t == "~" {
        home()
    } else {
        PathBuf::from(t)
    }
}

/// Paths typed in the request: quoted ("~/My Files/a.pdf") or single tokens.
fn raw_paths(raw: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut rest = raw;
    while let Some(q) = router::quoted(rest) {
        if q.starts_with('/') || q.starts_with("~/") {
            out.push(expand(&q));
        }
        let Some(i) = rest.find(&q) else { break };
        // Skip past the name and its closing quote, which may be a multi-byte “”.
        let after = i + q.len();
        let skip = rest[after..].chars().next().map(char::len_utf8).unwrap_or(0);
        rest = &rest[after + skip..];
    }
    if !out.is_empty() {
        return out;
    }
    let clean = |t: &str| t.trim_matches(|c| c == '"' || c == '\'' || c == '“' || c == '”' || c == ',' || c == '?' || c == ';').replace("\\ ", " ");
    let tokens: Vec<&str> = raw.split_whitespace().collect();
    let mut i = 0;
    while i < tokens.len() {
        let t = clean(tokens[i]);
        if (t.starts_with('/') && t.len() > 1) || t.starts_with("~/") {
            // Names with spaces ("~/Trip Photos", "/x/a\ b.pdf"): take the longest
            // run of words that names something that exists.
            let mut best = (expand(t.trim_end_matches('.')), i);
            for j in i + 1..tokens.len() {
                let joined = clean(&tokens[i..=j].join(" "));
                let candidate = expand(joined.trim_end_matches('.'));
                if candidate.exists() {
                    best = (candidate, j);
                }
            }
            out.push(best.0);
            i = best.1 + 1;
            continue;
        }
        i += 1;
    }
    out
}

fn looks_like_file(t: &str) -> bool {
    // A dotfile: ".zshrc", ".env".
    if t.len() > 2 && t.starts_with('.') && !t[1..].contains('.') && t[1..].chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return true;
    }
    let Some((stem, ext)) = t.rsplit_once('.') else { return false };
    !stem.is_empty()
        && !stem.ends_with('.')
        && (1..=6).contains(&ext.len())
        && ext.chars().all(|c| c.is_ascii_alphanumeric())
        && ext.chars().any(|c| c.is_ascii_alphabetic())
        // "2.5ghz" and "10.15" aren't files; "2019.docx" is (a known kind of file).
        && (!stem.chars().all(|c| c.is_ascii_digit() || c == '.') || super::files::known_ext(ext))
        && !t.contains("://")
        && !t.contains('@')
        && !t.to_lowercase().starts_with("www.")
        && !matches!(ext.to_lowercase().as_str(), "com" | "org" | "net" | "io" | "dev" | "app" | "ai" | "co" | "uk" | "gb" | "mb" | "kb" | "tb")
}

/// File names typed in the request: quoted names first, then tokens like "report.pdf".
fn file_names(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = raw;
    while let Some(q) = router::quoted(rest) {
        if !q.starts_with('/') && !q.starts_with('~') && looks_like_file(&q) {
            out.push(q.clone());
        }
        let Some(i) = rest.find(&q) else { break };
        // Skip past the name and its closing quote, which may be a multi-byte “”.
        let after = i + q.len();
        let skip = rest[after..].chars().next().map(char::len_utf8).unwrap_or(0);
        rest = &rest[after + skip..];
    }
    if !out.is_empty() {
        return out;
    }
    // Unquoted names keep their spaces: "move Corporate Reimbursement Form.docx to Documents".
    out.extend(files::spaced_names(raw, &|t: &str| looks_like_file(t) && !t.contains("'s")));
    out
}

const BARE_EXTS: &[&str] = &["heic", "heif", "jpg", "jpeg", "png", "gif", "tiff", "tif", "webp", "bmp", "raw", "dng", "mov", "mp4", "m4v", "mp3", "m4a", "wav", "docx", "doc", "xlsx", "xls", "pptx", "csv", "txt", "dmg", "pkg", "zip", "epub", "svg", "avif"];

/// The first file kind mentioned ("PDFs", "photos", "HEIC", "txt files"), skipping folder names.
fn kind_in(r: &Req) -> Option<Kind> {
    for (i, w) in r.w.iter().enumerate() {
        let before = i.checked_sub(1).and_then(|j| r.w.get(j)).map(String::as_str);
        if matches!(before, Some("in" | "from" | "inside" | "on" | "under" | "my" | "the" | "to" | "into")) && named_place(w).is_some() {
            continue;
        }
        if matches!(w.as_str(), "documents" | "pictures" | "music" | "movies") && r.w.get(i + 1).is_some_and(|n| n == "folder") {
            continue;
        }
        if let Some(k) = kind_for(w) {
            return Some(k);
        }
        let bare = w.trim_start_matches('.');
        if BARE_EXTS.contains(&bare) || (bare.ends_with('s') && BARE_EXTS.contains(&&bare[..bare.len() - 1])) {
            let ext = if BARE_EXTS.contains(&bare) { bare } else { &bare[..bare.len() - 1] };
            return files::extension_kind(ext).map(|mut k| {
                if matches!(ext, "jpg" | "jpeg") {
                    k.exts = vec!["jpg".into(), "jpeg".into()];
                }
                if matches!(ext, "tif" | "tiff") {
                    k.exts = vec!["tif".into(), "tiff".into()];
                }
                if matches!(ext, "heic" | "heif") {
                    k.exts = vec!["heic".into(), "heif".into()];
                }
                k
            });
        }
    }
    None
}

fn is_image_target(r: &Req) -> bool {
    kind_in(r).is_some_and(|k| k.exts.iter().any(|e| IMAGE_EXTS.contains(&e.as_str())))
        || r.any(&["image", "images", "photo", "photos", "picture", "pictures", "pics", "screenshot", "screenshots"])
        || file_names(&r.raw).iter().any(|n| ext_of(Path::new(n)).is_some_and(|e| IMAGE_EXTS.contains(&e.as_str())))
        || raw_paths(&r.raw).iter().any(|p| ext_of(p).is_some_and(|e| IMAGE_EXTS.contains(&e.as_str())))
}

/// Output format for "convert … to JPG": the sips format name.
fn image_format(r: &Req) -> Option<String> {
    r.w.iter().find_map(|w| {
        Some(
            match w.trim_start_matches('.') {
                "jpg" | "jpeg" | "jpgs" | "jpegs" => "jpeg",
                "png" | "pngs" => "png",
                "heic" | "heif" => "heic",
                "tiff" | "tif" => "tiff",
                "gif" | "gifs" => "gif",
                "bmp" => "bmp",
                "pdf" | "pdfs" => "pdf",
                _ => return None,
            }
            .to_string(),
        )
    })
}

/// What a request's source files are.
pub(super) fn target(r: &Req) -> Option<Target> {
    let paths = raw_paths(&r.raw);
    if !paths.is_empty() {
        return Some(Target::Paths(paths));
    }
    let names = file_names(&r.raw);
    if !names.is_empty() {
        return Some(Target::Names(names));
    }
    if r.any(&["installer", "installers"]) && r.any(&["old", "leftover", "leftovers", "unused"]) {
        return Some(Target::Installers);
    }
    // "zip my Project Files folder": a folder named before the word "folder".
    if let Some((name, dir)) = named_folder(&r.raw) {
        return Some(match dir {
            Some(d) => Target::Paths(vec![d]),
            // Not in the usual places: look it up by name (a clear error if missing),
            // never fall back to the current folder.
            None => Target::Names(vec![name]),
        });
    }
    // "the txt files in this folder" means those files, not the folder; a named
    // folder wins over "these", which otherwise means the Finder selection.
    if let Some(k) = kind_in(r) {
        let place = router::place(r, &["in", "inside", "from", "on", "under", "within"]);
        if place.is_none() && r.any(&["selected", "selection", "highlighted", "these", "those", "this", "that"]) {
            return Some(Target::Selection);
        }
        return Some(Target::Kind(k, place.unwrap_or(Place::Here)));
    }
    if r.any_ph(&["this folder", "current folder", "this directory", "current directory", "the folder i'm in", "folder i'm in"]) {
        return Some(Target::Folder(Place::Here));
    }
    if r.any(&["this", "these", "those", "them", "it", "selected", "selection", "highlighted", "that"]) && !r.any_ph(&["this mac", "this computer"]) {
        return Some(Target::Selection);
    }
    for (i, w) in r.w.iter().enumerate() {
        if let Some(p) = named_place(w) {
            let before = i.checked_sub(1).and_then(|j| r.w.get(j)).map(String::as_str);
            if matches!(w.as_str(), "mac" | "computer" | "everywhere" | "apps") && before != Some("home") {
                continue;
            }
            let _ = before;
            if w == "icloud" {
                return Some(Target::Folder(Place::Path(p)));
            }
            return Some(Target::Folder(Place::Path(p)));
        }
    }
    None
}

/// Where moved or copied files go.
fn dest(r: &Req) -> Option<Dest> {
    if let Some(p) = raw_paths(&r.raw).into_iter().next() {
        return Some(Dest::Place(Place::Path(p)));
    }
    if r.any(&["usb", "drive", "stick", "external", "thumb", "flash", "sd", "card", "volume", "disk", "ssd", "hdd"]) && !r.any(&["icloud", "google"]) {
        return Some(Dest::Drive(drive_name(r)));
    }
    if r.any_ph(&["this folder", "current folder", "here"]) {
        return Some(Dest::Place(Place::Here));
    }
    for w in &r.w {
        if matches!(w.as_str(), "mac" | "computer" | "everywhere") {
            continue;
        }
        if let Some(p) = named_place(w) {
            return Some(Dest::Place(Place::Path(p)));
        }
    }
    None
}

/// "the drive called KINGSTON", "my "Backup" disk".
fn drive_name(r: &Req) -> Option<String> {
    if let Some(q) = router::quoted(&r.raw) {
        return Some(q);
    }
    let raw: Vec<&str> = r.raw.split_whitespace().collect();
    let i = raw.iter().position(|w| matches!(w.to_lowercase().as_str(), "called" | "named"))?;
    raw.get(i + 1).map(|w| w.trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '_').to_string()).filter(|w| !w.is_empty())
}

/// A pasted checksum (32, 40, 64 or 128 hex characters).
fn expected_hash(raw: &str) -> Option<String> {
    raw.split(|c: char| !c.is_ascii_alphanumeric())
        .find(|t| matches!(t.len(), 32 | 40 | 64 | 128) && t.chars().all(|c| c.is_ascii_hexdigit()))
        .map(|t| t.to_lowercase())
}

// ---------------------------------------------------------------------------
// start / run
// ---------------------------------------------------------------------------

/// First step: run read-only and reversible actions; return Outcome::Confirm for
/// ⚠️ (deletes/changes data), 🌐 (internet) and 🔐 (admin) actions.
pub fn start(a: Action, ctx: &Context) -> Result<Outcome, String> {
    let confirm = |text: String, a: Action| Ok(Outcome::Confirm { text, act: Act::Storage(a) });
    match &a {
        Action::Move { what, to } | Action::Copy { what, to } => {
            let paths = resolve(what, ctx)?;
            if matches!(a, Action::Move { .. }) {
                guard(&paths)?;
            }
            let dir = resolve_dest(to, ctx)?;
            let verb = if matches!(a, Action::Move { .. }) { "Move" } else { "Copy" };
            let clashes = paths.iter().filter(|p| p.file_name().is_some_and(|n| dir.join(n).exists())).count();
            let mut text = format!("{verb} {} to {}?\n{}", count_items(paths.len()), pretty(&dir), list_preview(&paths, 12));
            if clashes > 0 {
                text.push_str(&format!("\n{clashes} of them already exist there and will be skipped (nothing is overwritten)."));
            }
            text.push_str(if verb == "Move" { "\nSay “put those files back” afterwards to undo." } else { "\nThe originals stay where they are." });
            confirm(text, a)
        }
        Action::Rename { what, to } => {
            let paths = resolve(what, ctx)?;
            guard(&paths)?;
            let plan = rename_plan(&paths, to)?;
            let lines: Vec<String> = plan.iter().take(15).map(|(a, b)| format!("  {}  →  {}", name_of(a), name_of(b))).collect();
            let more = if plan.len() > 15 { format!("\n  …and {} more", plan.len() - 15) } else { String::new() };
            confirm(format!("Rename {}?\n{}{more}\nSay “put those files back” to undo.", count_items(plan.len()), lines.join("\n")), a)
        }
        Action::Trash(what) => {
            let paths = resolve(what, ctx)?;
            guard(&paths)?;
            let total: u64 = paths.iter().map(|p| quick_size(p)).sum();
            confirm(
                format!(
                    "Move {} ({}) to the Trash?\n{}\nNothing is deleted for good: they stay in the Trash until you empty it, and “put those files back” returns them.",
                    count_items(paths.len()),
                    size(total),
                    list_preview(&paths, 12)
                ),
                a,
            )
        }
        Action::OrganizeDownloads => {
            let plan = organize_plan()?;
            if plan.is_empty() {
                return done("Your Downloads folder has no loose files to sort into folders.", "organize: nothing to move");
            }
            let mut by: Vec<(String, usize)> = Vec::new();
            for (_, folder) in &plan {
                match by.iter_mut().find(|(f, _)| f == folder) {
                    Some(e) => e.1 += 1,
                    None => by.push((folder.clone(), 1)),
                }
            }
            let lines: Vec<String> = by.iter().map(|(f, n)| format!("  {n} → Downloads/{f}")).collect();
            confirm(format!("Sort {} in Downloads into folders by type?\n{}\nOther files and existing folders stay where they are. Say “put those files back” to undo.", count_items(plan.len()), lines.join("\n")), a)
        }
        Action::TidyDesktop => {
            let (items, folder) = tidy_plan()?;
            if items.is_empty() {
                return done("Your Desktop is already tidy: there's nothing on it to move.", "tidy: empty desktop");
            }
            confirm(format!("Move {} from your Desktop into a new folder “{}” on the Desktop?\n{}\nSay “put those files back” to undo.", count_items(items.len()), name_of(&folder), list_preview(&items, 10)), a)
        }
        Action::LockFolder(what) => {
            let paths = resolve(what, ctx)?;
            let [folder] = paths.as_slice() else {
                return Err("Choose one folder to lock (select it in Finder or type its path).".into());
            };
            let out = unique(folder.parent().unwrap_or(Path::new("/")), &format!("{} (locked)", name_of(folder)), Some("dmg"), &|p| p.exists());
            confirm(format!("Make a password-protected copy of {} as “{}”?\nmacOS will ask you to type a new password twice. The copy is encrypted (AES-256) and opens only with that password. Your original folder stays as it is: once you've checked the locked copy opens, you can move the original to the Trash. If you forget the password, the locked copy can't be opened.", pretty(folder), name_of(&out)), a)
        }
        Action::DeleteSnapshots => {
            let snaps = snapshots().unwrap_or_default();
            if snaps.is_empty() {
                return done("There are no local Time Machine snapshots on this Mac, so there's nothing to remove.", "tmutil listlocalsnapshots /: none");
            }
            confirm(format!("Remove all {} local Time Machine snapshots?\nThese are temporary hourly copies kept on this Mac; your Time Machine backup disk is not touched. macOS asks for your administrator password. This can't be undone.", snaps.len()), a)
        }
        Action::CleanXcode => {
            let items = xcode_items();
            let sized = measure(&items.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>(), 20, 0).0;
            let total: u64 = sized.iter().map(|t| t.bytes).sum();
            if total == 0 && !xcode_installed() {
                return done("There's no Xcode build data on this Mac to clean.", "no Xcode folders");
            }
            let lines: Vec<String> = items.iter().zip(&sized).filter(|(_, t)| t.bytes > 0).map(|((_, label), t)| format!("  {label}: {}", size(t.bytes))).collect();
            confirm(format!("Move Xcode's rebuildable data ({}) to the Trash?\n{}\nXcode recreates these when it needs them (the next build is slower). Archives of released apps are kept. Unavailable simulators are deleted too.{}\nEmpty the Trash afterwards to free the space.", size(total), lines.join("\n"), if xcode_installed() { "" } else { " (Xcode isn't installed, so only folders are moved.)" }), a)
        }
        Action::RebuildIndex => confirm("Rebuild the Spotlight search index for your Mac's disk?\nmacOS asks for your administrator password. Searching will be incomplete for a while (often an hour or more) while your Mac re-reads every file; this is normal and nothing is deleted.".into(), a),
        Action::IndexDrive(name) => {
            let vol = pick_volume(name.as_deref())?;
            confirm(format!("Turn on Spotlight search for the drive “{}”?\nmacOS asks for your administrator password. Files on it appear in searches once indexing finishes. Say “undo” to turn it off again.", name_of(&vol)), a)
        }
        Action::ConvertImages { what, .. } | Action::ResizeImages { what, .. } => {
            let paths = images_only(resolve(what, ctx)?)?;
            if paths.len() > 10 {
                let verb = if matches!(a, Action::ConvertImages { .. }) { "Convert" } else { "Make smaller copies of" };
                return confirm(format!("{verb} {}?\n{}\nThe originals stay; new files are saved next to them.", count_items(paths.len()), list_preview(&paths, 8)), a);
            }
            run(a, ctx)
        }
        _ => run(a, ctx),
    }
}

/// Runs the action (after Apply when start asked for confirmation).
pub fn run(a: Action, ctx: &Context) -> Result<Outcome, String> {
    use Action::*;
    match a {
        FindText { text, kind, place } => find_text_run(&text, kind.as_ref(), place.as_ref(), ctx),
        RecentDownloads => recent_downloads(),
        Screenshots => screenshots(),
        RecentlyUsed => recently_used(),
        OpenFile(t) => open_files(&t, ctx),
        OpenWith(t, app) => open_with(&t, &app, ctx),
        Duplicate(t) => duplicate(&t, ctx),
        OpenRecent { kind, place, selected } => open_recent(kind, place, selected, ctx),
        Reveal(t) => reveal(&t, ctx),
        Preview(t) => preview(&t, ctx),
        Info(t) => info(&t, ctx),
        FolderSize(t) => folder_size(&t, ctx),
        Move { what, to } => move_or_copy(&what, &to, false, ctx),
        Copy { what, to } => move_or_copy(&what, &to, true, ctx),
        Rename { what, to } => rename(&what, &to, ctx),
        NewFolder { name, place } => new_folder(&name, &place, ctx),
        Trash(t) => trash(&t, ctx),
        PutBack => put_back(),
        ShowExtensions(on) => mac::set_default("NSGlobalDomain", "AppleShowAllExtensions", "bool", if on { "true" } else { "false" }, Some("Finder"), false, if on { "Finder now shows file extensions (like .pdf and .jpg) on every file name" } else { "Finder now hides file extensions where it can" }),
        ShowHidden(on) => mac::set_default("com.apple.finder", "AppleShowAllFiles", "bool", if on { "true" } else { "false" }, Some("Finder"), false, if on { "Finder now shows hidden files (they look faded). Tip: Command-Shift-. switches this in any Finder window" } else { "Finder hides hidden files again" }),
        OpenLibrary => {
            let lib = home().join("Library");
            mac::open_path(&lib, false)?;
            done("Opened your Library folder (~/Library) in Finder. It holds app settings and data: change things here only if you know what they are.", format!("open {}", lib.display()))
        }
        TrashContents => trash_contents(),
        RestoreFromTrash => {
            mac::open_path(&home().join(".Trash"), false)?;
            done("Opened the Trash. Select the file you want, then choose File › Put Back (or right-click it › Put Back) to return it to where it was. If OSBox moved it there, you can also say “put those files back”.", "open ~/.Trash")
        }
        Zip(t) => zip(&t, ctx),
        Unzip(t) => unzip(&t, ctx),
        ConvertImages { what, format } => convert_images(&what, &format, ctx),
        ResizeImages { what, pixels } => resize_images(&what, pixels, ctx),
        OrganizeDownloads => organize_downloads(),
        TidyDesktop => tidy_desktop(),
        Duplicates { place, kind } => duplicates(&place, kind.as_ref(), ctx),
        CopyPath(t) => copy_path(&t, ctx),
        CompareFiles(t) => compare_files(&t, ctx),
        CompareFolders(t) => compare_folders(&t, ctx),
        Checksum { what, expected } => checksum(&what, expected.as_deref(), ctx),
        LockFolder(t) => lock_folder(&t, ctx),
        ZipWithPassword(t) => zip_with_password(&t, ctx),
        FinderBar { status, on } => {
            let (key, what) = if status { ("ShowStatusBar", "status bar (item count and free space)") } else { ("ShowPathbar", "path bar (the folder path)") };
            mac::set_default("com.apple.finder", key, "bool", if on { "true" } else { "false" }, Some("Finder"), false, &format!("Finder windows now {} the {what} at the bottom", if on { "show" } else { "hide" }))
        }
        FinderNewWindow(code) => finder_new_window(&code),
        FinderView(code) => {
            let name = match code.as_str() {
                "Nlsv" => "list",
                "clmv" => "column",
                "glyv" => "gallery",
                _ => "icon",
            };
            let out = mac::set_default("com.apple.finder", "FXPreferredViewStyle", "string", &code, Some("Finder"), false, &format!("Finder now uses {name} view by default"))?;
            Ok(add_note(out, "Folders you already gave their own view keep it: in such a folder, choose View › Show View Options › Use as Defaults."))
        }
        Tag { what, color } => tag(&what, color.as_deref(), ctx),
        FindTag(color) => find_tag(&color),
        Alias { what, place } => alias(&what, &place, ctx),
        SortView { place, by } => sort_view(&place, by, ctx),
        SharedWithMe => shared_with_me(),
        Overview => overview(),
        SpaceHogs => space_hogs(),
        BiggestFiles => biggest_files(),
        BigVideos => big_videos(ctx),
        TrashSize => trash_size(),
        OldDownloads(m) => old_downloads(m),
        OldInstallers => old_installers(),
        SpaceFreed => space_freed(),
        Caches => caches(),
        PhoneBackups => phone_backups(),
        PhotosLibrary => photos_library(),
        MailSize => protected_size("Mail", &[home().join("Library/Mail"), home().join("Library/Containers/com.apple.mail")], "In Mail, large attachments can be removed with Message › Remove Attachments."),
        MessagesSize => protected_size("Messages", &[home().join("Library/Messages")], "In System Settings › General › Storage, click the ⓘ next to Messages to review and delete large attachments, or set Messages › Settings › Keep messages to 1 year."),
        Snapshots => list_snapshots(),
        DeleteSnapshots => delete_snapshots(),
        XcodeJunk => xcode_junk(),
        CleanXcode => clean_xcode(),
        StorageSettings => mac::open_settings("com.apple.settings.Storage", "General › Storage").map(|o| add_note(o, "It shows what uses space and recommendations like “Store in iCloud” and “Empty Trash Automatically”.")),
        DesktopGone => desktop_gone(),
        CloudStatus(t) => cloud_status(&t, ctx),
        KeepLocal(t) => keep_local(&t, ctx),
        ICloudSettings => mac::open_settings("com.apple.systempreferences.AppleIDSettings:icloud", "Apple Account › iCloud").map(|o| add_note(o, "Click iCloud Drive to see “Desktop & Documents Folders” and “Optimize Mac Storage”.")),
        SpotlightStatus => spotlight_status(),
        RebuildIndex => rebuild_index(),
        IndexDrive(name) => index_drive(name.as_deref()),
        ExcludeFromSearch(t) => exclude_from_search(t.as_ref(), ctx),
    }
}

/// The phrase to type for this action, used to answer "how do I …".
pub fn say_it(a: &Action) -> Option<String> {
    use Action::*;
    Some(
        match a {
            FindText { text, .. } => format!("documents mentioning {text}"),
            RecentDownloads => "what did I just download".into(),
            Screenshots => "where's my screenshot".into(),
            RecentlyUsed => "what was I working on".into(),
            OpenFile(_) => "open report.pdf (or select it in Finder and say “open this file”)".into(),
            OpenWith(..) => "open this in Preview".into(),
            Duplicate(_) => "duplicate this file".into(),
            OpenRecent { .. } => "open my latest pdf".into(),
            Reveal(_) => "show me where report.pdf is".into(),
            Preview(_) => "preview this file".into(),
            Info(_) => "when was this file created".into(),
            FolderSize(_) => "how big is this folder".into(),
            Move { .. } => "move these PDFs to Documents".into(),
            Copy { .. } => "copy this folder to my USB drive".into(),
            Rename { .. } => "rename these photos to Holiday".into(),
            NewFolder { .. } => "make a folder called Taxes 2026".into(),
            Trash(_) => "delete these files".into(),
            PutBack => "put those files back".into(),
            ShowExtensions(true) => "always show file extensions".into(),
            ShowExtensions(false) => "hide file extensions".into(),
            ShowHidden(true) => "show hidden files".into(),
            ShowHidden(false) => "hide hidden files".into(),
            OpenLibrary => "open my Library folder".into(),
            TrashContents => "what's in the Trash".into(),
            RestoreFromTrash => "get my file back from the Trash".into(),
            Zip(_) => "zip this folder".into(),
            Unzip(_) => "unzip this file".into(),
            ConvertImages { .. } => "convert HEIC to JPG".into(),
            ResizeImages { .. } => "make these photos smaller for email".into(),
            OrganizeDownloads => "sort my downloads into folders by type".into(),
            TidyDesktop => "tidy my desktop".into(),
            Duplicates { .. } => "find duplicate photos".into(),
            CopyPath(_) => "copy the path of this file".into(),
            CompareFiles(_) => "are these two files the same".into(),
            CompareFolders(_) => "what's different between these folders".into(),
            Checksum { .. } => "check this file's checksum".into(),
            LockFolder(_) => "lock this folder with a password".into(),
            ZipWithPassword(_) => "zip this folder with a password".into(),
            FinderBar { status: false, on } => if *on { "show folder path in Finder" } else { "hide the path bar in Finder" }.into(),
            FinderBar { status: true, on } => if *on { "show the status bar in Finder" } else { "hide the status bar in Finder" }.into(),
            FinderNewWindow(_) => "make Finder open my Home folder".into(),
            FinderView(_) => "always use list view".into(),
            Tag { color: Some(c), .. } => format!("tag these {}", c.to_lowercase()),
            Tag { color: None, .. } => "remove tags from these files".into(),
            FindTag(c) => format!("show my {}-tagged files", c.to_lowercase()),
            Alias { .. } => "put a shortcut to this folder on my desktop".into(),
            SortView { .. } => "sort Downloads by date".into(),
            SharedWithMe => "files shared with me".into(),
            Overview => "how much space do I have".into(),
            SpaceHogs => "what's taking up my storage".into(),
            BiggestFiles => "show my biggest files".into(),
            BigVideos => "find big videos I can delete".into(),
            TrashSize => "how big is my Trash".into(),
            OldDownloads(m) => format!("downloads older than {m} months"),
            OldInstallers => "find old app installers".into(),
            SpaceFreed => "how much did I free up".into(),
            Caches => "how big are my caches".into(),
            PhoneBackups => "are old iPhone backups using space".into(),
            PhotosLibrary => "how big is my Photos library".into(),
            MailSize => "how much space does Mail use".into(),
            MessagesSize => "are Messages photos using space".into(),
            Snapshots => "list local backups using space".into(),
            DeleteSnapshots => "remove local snapshots".into(),
            XcodeJunk => "how big is Xcode junk".into(),
            CleanXcode => "clean Xcode junk".into(),
            StorageSettings => "open storage settings".into(),
            DesktopGone => "my desktop files are gone".into(),
            CloudStatus(_) => "is this file on my Mac or in iCloud".into(),
            KeepLocal(_) => "keep this folder on my Mac".into(),
            ICloudSettings => "open iCloud settings".into(),
            SpotlightStatus => "is Spotlight working".into(),
            RebuildIndex => "fix Spotlight".into(),
            IndexDrive(_) => "search my USB drive too".into(),
            ExcludeFromSearch(_) => "hide this folder from search".into(),
        },
    )
}

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

fn add_note(o: Outcome, note: &str) -> Outcome {
    match o {
        Outcome::Done { text, debug } => Outcome::Done { text: format!("{text}\n{note}"), debug },
        other => other,
    }
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string())
}

fn ext_of(p: &Path) -> Option<String> {
    p.extension().and_then(|e| e.to_str()).map(|e| e.to_lowercase())
}

fn count_items(n: usize) -> String {
    if n == 1 { "1 item".into() } else { format!("{n} items") }
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn now() -> u64 {
    secs(SystemTime::now())
}

fn mtime(m: &fs::Metadata) -> u64 {
    m.modified().map(secs).unwrap_or(0)
}

/// Bytes a file or folder uses on disk (quick for files; folders get a short scan).
fn quick_size(p: &Path) -> u64 {
    match fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => measure(&[p.to_path_buf()], 10, 0).0.first().map(|t| t.bytes).unwrap_or(0),
        Ok(m) => m.len(),
        Err(_) => 0,
    }
}

fn list_preview(paths: &[PathBuf], max: usize) -> String {
    let mut lines: Vec<String> = paths.iter().take(max).map(|p| format!("  {}   ({})", name_of(p), pretty(p.parent().unwrap_or(Path::new("/"))))).collect();
    if paths.len() > max {
        lines.push(format!("  …and {} more", paths.len() - max));
    }
    lines.join("\n")
}

/// A name in `dir` that doesn't exist yet: "Name.ext", "Name 2.ext", …
fn unique(dir: &Path, stem: &str, ext: Option<&str>, exists: &dyn Fn(&Path) -> bool) -> PathBuf {
    let make = |n: usize| {
        let base = if n <= 1 { stem.to_string() } else { format!("{stem} {n}") };
        dir.join(match ext {
            Some(e) => format!("{base}.{e}"),
            None => base,
        })
    };
    // A symlink (even one pointing nowhere) also takes the name.
    (1..10_000).map(make).find(|p| !exists(p) && p.symlink_metadata().is_err()).unwrap_or_else(|| make(10_000))
}

fn osa_argv(script: &str, args: &[&str]) -> Result<String, String> {
    let mut all = vec!["-e", script];
    all.extend_from_slice(args);
    mac::cmd("/usr/bin/osascript", &all)
}

fn jxa_argv(script: &str, args: &[&str]) -> Result<String, String> {
    let mut all = vec!["-l", "JavaScript", "-e", script];
    all.extend_from_slice(args);
    mac::cmd("/usr/bin/osascript", &all)
}

/// Runs a program with a longer time limit than mac::cmd.
fn long(program: &str, args: &[&str], secs: u64, dir: Option<&Path>) -> Result<process::Output, String> {
    let mut c = Command::new(program);
    c.args(args).env("PATH", PATH);
    if let Some(d) = dir {
        c.current_dir(d);
    }
    process::run(&mut c, Duration::from_secs(secs), 1 << 20)
}

fn ok(o: process::Output) -> Result<String, String> {
    if o.code == Some(0) {
        Ok(o.stdout.trim().to_string())
    } else {
        Err(if o.stderr.trim().is_empty() { o.stdout.trim().to_string() } else { o.stderr.trim().to_string() })
    }
}

fn permission_advice(what: &str) -> String {
    format!("macOS protects {what}, so OSBox can't look inside yet. To allow it: System Settings › Privacy & Security › Full Disk Access, turn on OSBox, then ask again.")
}

// ---------- Choosing files ----------

fn finder_selection() -> Result<Vec<PathBuf>, String> {
    mac::finder_selection()
}

/// Finds a typed file name: the working folder, then Desktop, Downloads, Documents, home,
/// then Spotlight.
pub(super) fn find_name(name: &str, ctx: &Context) -> Result<PathBuf, String> {
    let lower = name.to_lowercase();
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok((here, _)) = files::resolve(&Place::Here, ctx) {
        dirs.push(here);
    }
    for d in ["Desktop", "Downloads", "Documents", ""] {
        dirs.push(home().join(d));
    }
    for dir in &dirs {
        if let Ok(entries) = fs::read_dir(dir) {
            for e in entries.flatten() {
                if e.file_name().to_string_lossy().to_lowercase() == lower {
                    return Ok(e.path());
                }
            }
        }
    }
    let found = mac::cmd("/usr/bin/mdfind", &["-onlyin", &s(&home()), "-name", name]).unwrap_or_default();
    let exact: Vec<PathBuf> = found
        .lines()
        .map(PathBuf::from)
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase() == lower))
        .filter(|p| !p.components().any(|c| c.as_os_str().to_string_lossy().starts_with('.')))
        .collect();
    match exact.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(format!("I couldn't find a file named “{name}”. Select it in Finder and say “this file”, or type its full path (drag the file into this box).")),
        many => Err(format!(
            "There are {} files named “{name}”:\n{}\nSelect the one you mean in Finder and say “this file”, or type its full path.",
            many.len(),
            many.iter().take(6).map(|p| format!("  {}", pretty(p))).collect::<Vec<_>>().join("\n")
        )),
    }
}

/// Top-level files of one kind in a folder.
fn kind_files(kind: &Kind, place: &Place, ctx: &Context) -> Result<Vec<PathBuf>, String> {
    let (dir, note) = files::resolve(place, ctx)?;
    let mut out: Vec<PathBuf> = fs::read_dir(&dir)
        .map_err(|_| permission_advice(&pretty(&dir)))?
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .map(|e| e.path())
        .filter(|p| ext_of(p).is_some_and(|x| kind.exts.contains(&x)))
        .filter(|p| kind.name_has.is_empty() || kind.name_has.iter().any(|n| name_of(p).to_lowercase().contains(n)))
        .collect();
    out.sort();
    if out.is_empty() {
        return Err(format!("There are no {} in {}{note}.", kind.label, pretty(&dir)));
    }
    Ok(out)
}

fn installers() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for d in ["Downloads", "Desktop", "Documents"] {
        let root = home().join(d);
        let mut stack = vec![(root, 0)];
        while let Some((dir, depth)) = stack.pop() {
            let Ok(entries) = fs::read_dir(&dir) else { continue };
            for e in entries.flatten() {
                let p = e.path();
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    continue;
                }
                let ext = ext_of(&p).unwrap_or_default();
                let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
                if matches!(ext.as_str(), "dmg" | "pkg" | "mpkg" | "iso" | "xip") {
                    out.push(p);
                } else if is_dir && depth < 3 && !matches!(ext.as_str(), "app" | "photoslibrary" | "bundle" | "framework") && name != "node_modules" {
                    stack.push((p, depth + 1));
                }
            }
        }
    }
    if let Ok(entries) = fs::read_dir("/Applications") {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with("Install macOS") && name.ends_with(".app") {
                out.push(e.path());
            }
        }
    }
    out
}

/// Turns a Target into existing paths.
fn resolve(t: &Target, ctx: &Context) -> Result<Vec<PathBuf>, String> {
    let paths = match t {
        Target::Selection => {
            let sel = finder_selection()?;
            if sel.is_empty() {
                return Err("Nothing is selected in Finder. Click the files (or folder) in a Finder window first, then ask again. You can also type a file name or drag the file into this box.".into());
            }
            sel
        }
        Target::Paths(ps) => {
            for p in ps {
                if fs::symlink_metadata(p).is_err() {
                    return Err(format!("{} doesn't exist. Check the spelling, or drag the file into this box to type its exact path.", pretty(p)));
                }
            }
            ps.clone()
        }
        Target::Names(ns) => ns.iter().map(|n| find_name(n, ctx)).collect::<Result<Vec<_>, _>>()?,
        Target::Kind(k, place) => kind_files(k, place, ctx)?,
        Target::Folder(place) => vec![files::resolve(place, ctx)?.0],
        Target::Installers => {
            let found = installers();
            if found.is_empty() {
                return Err("There are no app installers (.dmg or .pkg files) in your Downloads, Desktop or Documents.".into());
            }
            found
        }
    };
    Ok(paths)
}

/// Refuses to move, rename or trash the home folder, its standard folders, or system
/// locations: "delete my downloads" must never trash the Downloads folder itself.
fn guard(paths: &[PathBuf]) -> Result<(), String> {
    let h = home();
    for original in paths {
        // Compare the real location, case-insensitively (APFS ignores case):
        // "~/downloads" and "/System/Volumes/Data/Users/me/Desktop" are protected too.
        let real = original
            .parent()
            .and_then(|d| fs::canonicalize(d).ok())
            .and_then(|d| original.file_name().map(|n| d.join(n)))
            .unwrap_or_else(|| original.clone());
        let real_text = real.to_string_lossy().to_string();
        let real_text = real_text.strip_prefix("/System/Volumes/Data").unwrap_or(&real_text).to_lowercase();
        let p = &PathBuf::from(real_text.trim_end_matches('/'));
        let h = &PathBuf::from(h.to_string_lossy().to_lowercase());
        let special = p == h
            || ["desktop", "documents", "downloads", "pictures", "music", "movies", "library", "public", "applications"].iter().any(|d| p == &h.join(d))
            || p == &h.join("library/mobile documents/com~apple~clouddocs")
            || p.parent().is_none()
            || ["/applications", "/system", "/library", "/users", "/volumes", "/usr", "/bin", "/sbin", "/private", "/opt"].iter().any(|d| p == Path::new(d))
            || p.starts_with("/system");
        if special {
            return Err(format!("{} is one of your Mac's main folders, so OSBox won't move, rename or delete it. To clear it out, open it, select the files inside, and say “delete these files”.", pretty(original)));
        }
    }
    Ok(())
}

fn external_volumes() -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir("/Volumes") else { return vec![] };
    let mut v: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_dir() && !t.is_symlink()).unwrap_or(false))
        .map(|e| e.path())
        .filter(|p| !name_of(p).starts_with('.') && !name_of(p).starts_with("com.apple") && browsable(p))
        .collect();
    v.sort();
    v
}

/// False for hidden system mounts like /Volumes/Recovery (mounted "nobrowse").
fn browsable(p: &Path) -> bool {
    let Ok(c) = std::ffi::CString::new(s(p)) else { return false };
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(c.as_ptr(), &mut st) } != 0 {
        return false;
    }
    st.f_flags & (libc::MNT_DONTBROWSE as u32) == 0
}

fn pick_volume(name: Option<&str>) -> Result<PathBuf, String> {
    let vols = external_volumes();
    if let Some(n) = name {
        let n = n.to_lowercase();
        if let Some(v) = vols.iter().find(|v| name_of(v).to_lowercase() == n).or_else(|| vols.iter().find(|v| name_of(v).to_lowercase().contains(&n))) {
            return Ok(v.clone());
        }
    }
    match vols.as_slice() {
        [] => Err("I can't see an external drive. Plug it in and wait until it appears in Finder's sidebar, then ask again.".into()),
        [one] => Ok(one.clone()),
        many => Err(format!(
            "More than one drive is connected: {}. Say which one, e.g. “to the drive called {}”.",
            many.iter().map(|v| format!("“{}”", name_of(v))).collect::<Vec<_>>().join(", "),
            name_of(&many[0])
        )),
    }
}

fn resolve_dest(d: &Dest, ctx: &Context) -> Result<PathBuf, String> {
    match d {
        Dest::Place(Place::Path(p)) if !p.exists() => Err(format!("The folder {} doesn't exist. Say “make a folder called …” first, or pick another folder.", pretty(p))),
        Dest::Place(Place::Path(p)) if !p.is_dir() => Err(format!("{} is a file, not a folder.", pretty(p))),
        Dest::Place(place) => Ok(files::resolve(place, ctx)?.0),
        Dest::Drive(name) => pick_volume(name.as_deref()),
    }
}

// ---------- Undo records ----------

/// Moves each (now → before) pair back without overwriting anything, then removes the
/// listed folders if they are empty. Paths are positional arguments, not script text.
const MOVE_BACK: &str = "while [ $# -ge 2 ]; do if [ -e \"$1\" ] && [ ! -e \"$2\" ]; then /bin/mkdir -p \"$(/usr/bin/dirname \"$2\")\" && /bin/mv -n \"$1\" \"$2\"; fi; shift 2; done; exit 0";
const RMDIRS: &str = "for d in \"$@\"; do /bin/rmdir \"$d\" 2>/dev/null; done; exit 0";

fn move_back_undo(pairs: &[(PathBuf, PathBuf)], made_dirs: &[PathBuf], message: &str) -> Value {
    let mut back = vec!["/bin/sh".to_string(), "-c".into(), MOVE_BACK.into(), "osbox".into()];
    for (before, now) in pairs {
        back.push(s(now));
        back.push(s(before));
    }
    let mut steps = vec![back];
    if !made_dirs.is_empty() {
        let mut rm = vec!["/bin/sh".to_string(), "-c".into(), RMDIRS.into(), "osbox".into()];
        rm.extend(made_dirs.iter().map(|d| s(d)));
        steps.push(rm);
    }
    let refs: Vec<Vec<&str>> = steps.iter().map(|s| s.iter().map(String::as_str).collect()).collect();
    let slices: Vec<&[&str]> = refs.iter().map(|v| v.as_slice()).collect();
    super::undo_steps(&slices, false, message)
}

/// Moves files to the Trash with NSFileManager; prints "original<TAB>trashed path" or
/// "original<TAB>!error" per line.
const TRASH_JXA: &str = "function run(argv) {
  ObjC.import('Foundation');
  var fm = $.NSFileManager.defaultManager, out = [];
  for (var i = 0; i < argv.length; i++) {
    var u = $.NSURL.fileURLWithPath(argv[i]);
    var ok = fm.trashItemAtURLResultingItemURLError(u, null, null);
    out.push(argv[i] + (ok ? '\\t' : '\\t!could not move it to the Trash'));
  }
  return out.join('\\n');
}";

/// Finder moves items back out of the Trash (OSBox can't read ~/.Trash itself).
/// Arguments come in threes: trashed path, original folder, original name.
const PUT_BACK_OSA: &str = "on run argv
	set n to 0
	repeat with i from 1 to (count of argv) by 3
		try
			set src to (POSIX file (item i of argv)) as alias
			set dst to (POSIX file (item (i + 1) of argv)) as alias
			tell application \"Finder\"
				set moved to move src to dst
				if name of moved is not (item (i + 2) of argv) then set name of moved to (item (i + 2) of argv)
			end tell
			set n to n + 1
		end try
	end repeat
	return n
end run";

/// Undo record that moves new files OSBox made to the Trash.
fn trash_undo(paths: &[PathBuf], message: &str) -> Value {
    let mut step = vec!["/usr/bin/osascript".to_string(), "-l".into(), "JavaScript".into(), "-e".into(), TRASH_JXA.into()];
    step.extend(paths.iter().map(|p| s(p)));
    let v: Vec<&str> = step.iter().map(String::as_str).collect();
    super::undo_steps(&[v.as_slice()], false, message)
}

/// Moves paths to the Trash; returns (original, trashed) pairs and failures.
/// Finder's delete reports where each item went in the Trash, so "undo" can put
/// it back. (NSFileManager's resulting-URL form crashes osascript on macOS 27.)
const TRASH_FINDER: &str = "on run argv
  set out to {}
  repeat with p in argv
    set p to contents of p
    try
      tell application \"Finder\" to set t to delete (POSIX file p as alias)
      set end of out to p & tab & (POSIX path of (t as alias))
    on error m
      set end of out to p & tab & \"!\" & m
    end try
  end repeat
  set AppleScript's text item delimiters to linefeed
  return out as text
end run";

fn trash_paths(paths: &[PathBuf]) -> Result<(Vec<(PathBuf, PathBuf)>, Vec<String>), String> {
    let mut moved = Vec::new();
    let mut failed = Vec::new();
    for chunk in paths.chunks(100) {
        let args: Vec<String> = chunk.iter().map(|p| s(p)).collect();
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let mut all = vec!["-e", TRASH_FINDER];
        all.extend_from_slice(&refs);
        let out = match mac::cmd("/usr/bin/osascript", &all) {
            Ok(out) => out,
            Err(e) if e.contains("-128") => return Err("Cancelled. Nothing was moved.".into()),
            // Finder not allowed: move without a recorded location (Put Back still works).
            Err(_) => jxa_argv(TRASH_JXA, &refs)?,
        };
        for line in out.lines() {
            let (orig, res) = line.split_once('\t').unwrap_or((line, "!failed"));
            if let Some(err) = res.strip_prefix('!') {
                failed.push(format!("{}: {err}", name_of(Path::new(orig))));
            } else {
                moved.push((PathBuf::from(orig), PathBuf::from(res)));
            }
        }
    }
    Ok((moved, failed))
}

fn put_back_undo(moved: &[(PathBuf, PathBuf)]) -> Value {
    let mut step = vec!["/usr/bin/osascript".to_string(), "-e".into(), PUT_BACK_OSA.into()];
    for (orig, trashed) in moved {
        if trashed.as_os_str().is_empty() {
            continue;
        }
        step.push(s(trashed));
        step.push(s(orig.parent().unwrap_or(Path::new("/"))));
        step.push(name_of(orig));
    }
    let v: Vec<&str> = step.iter().map(String::as_str).collect();
    super::undo_steps(&[v.as_slice()], false, "Put the files back from the Trash where they were (any already emptied from the Trash can't come back). The first time, macOS asks whether OSBox may control Finder: choose Allow.")
}

// ---------------------------------------------------------------------------
// Size scanning
// ---------------------------------------------------------------------------

#[derive(Default, Clone, Debug)]
struct Tally {
    bytes: u64,
    files: u64,
    denied: u64,
    /// The root itself couldn't be read.
    blocked: bool,
    partial: bool,
}

/// Measures several files or folders with 8 threads sharing one queue of folders (so
/// one huge folder doesn't leave the other threads idle), within `secs` seconds and
/// MAX_ENTRIES entries. Sizes are allocated disk blocks. Also returns files of at
/// least `big_min` bytes, largest first (0 = don't collect).
fn measure(roots: &[PathBuf], secs: u64, big_min: u64) -> (Vec<Tally>, Vec<(u64, PathBuf)>) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    let n = roots.len();
    let bytes: Vec<AtomicU64> = (0..n).map(|_| AtomicU64::new(0)).collect();
    let counts: Vec<AtomicU64> = (0..n).map(|_| AtomicU64::new(0)).collect();
    let denied: Vec<AtomicU64> = (0..n).map(|_| AtomicU64::new(0)).collect();
    let mut tallies = vec![Tally::default(); n];
    let big = Mutex::new(Vec::new());
    let mut start: Vec<(usize, PathBuf, bool)> = Vec::new();
    for (i, root) in roots.iter().enumerate() {
        match fs::symlink_metadata(root) {
            Ok(m) if m.is_dir() => start.push((i, root.clone(), true)),
            Ok(m) => {
                let b = m.blocks() * 512;
                tallies[i].bytes = b;
                tallies[i].files = 1;
                if big_min > 0 && b >= big_min {
                    big.lock().unwrap().push((b, root.clone()));
                }
            }
            Err(_) => tallies[i].blocked = true,
        }
    }
    // Breadth-first, so every folder gets its top levels counted before the budget runs out.
    let queue = Mutex::new(std::collections::VecDeque::from(start));
    let active = AtomicU64::new(0);
    let seen = AtomicU64::new(0);
    let partial = std::sync::atomic::AtomicBool::new(false);
    let blocked: Vec<std::sync::atomic::AtomicBool> = (0..n).map(|_| std::sync::atomic::AtomicBool::new(false)).collect();
    thread::scope(|sc| {
        for _ in 0..8 {
            sc.spawn(|| loop {
                let job = {
                    let mut q = queue.lock().unwrap();
                    let job = q.pop_front();
                    if job.is_some() {
                        active.fetch_add(1, Ordering::SeqCst);
                    }
                    job
                };
                let Some((i, dir, is_root)) = job else {
                    if active.load(Ordering::SeqCst) == 0 || partial.load(Ordering::Relaxed) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(2));
                    continue;
                };
                let mut sub = Vec::new();
                match fs::read_dir(&dir) {
                    Ok(entries) => {
                        let (mut b_sum, mut f_sum) = (0u64, 0u64);
                        for entry in entries.flatten() {
                            if seen.fetch_add(1, Ordering::Relaxed) > MAX_ENTRIES || Instant::now() > deadline {
                                partial.store(true, Ordering::Relaxed);
                                break;
                            }
                            let Ok(m) = entry.metadata() else { continue };
                            let b = m.blocks() * 512;
                            b_sum += b;
                            if m.is_dir() {
                                sub.push((i, entry.path(), false));
                            } else {
                                f_sum += 1;
                                if big_min > 0 && b >= big_min {
                                    big.lock().unwrap().push((b, entry.path()));
                                }
                            }
                        }
                        bytes[i].fetch_add(b_sum, Ordering::Relaxed);
                        counts[i].fetch_add(f_sum, Ordering::Relaxed);
                    }
                    Err(_) => {
                        denied[i].fetch_add(1, Ordering::Relaxed);
                        if is_root {
                            blocked[i].store(true, Ordering::Relaxed);
                        }
                    }
                }
                if partial.load(Ordering::Relaxed) {
                    queue.lock().unwrap().clear();
                } else if !sub.is_empty() {
                    queue.lock().unwrap().extend(sub);
                }
                active.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    let partial = partial.load(Ordering::Relaxed);
    for (i, t) in tallies.iter_mut().enumerate() {
        t.bytes += bytes[i].load(Ordering::Relaxed);
        t.files += counts[i].load(Ordering::Relaxed);
        t.denied = denied[i].load(Ordering::Relaxed);
        t.blocked |= blocked[i].load(Ordering::Relaxed);
        t.partial = partial && roots[i].is_dir();
    }
    let mut big = big.into_inner().unwrap_or_default();
    big.sort_by(|a, b| b.0.cmp(&a.0));
    (tallies, big)
}

fn children(dir: &Path, hidden: bool) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else { return vec![] };
    let mut v: Vec<PathBuf> = entries.flatten().filter(|e| hidden || !e.file_name().to_string_lossy().starts_with('.')).map(|e| e.path()).collect();
    v.sort();
    v
}

/// (total, free for important use, free right now) in bytes.
fn disk() -> Option<(u64, u64, u64)> {
    let js = "ObjC.import('Foundation'); var u = $.NSURL.fileURLWithPath('/'); var d = ObjC.deepUnwrap(u.resourceValuesForKeysError($(['NSURLVolumeTotalCapacityKey','NSURLVolumeAvailableCapacityForImportantUsageKey','NSURLVolumeAvailableCapacityKey']), null)); [d.NSURLVolumeTotalCapacityKey, d.NSURLVolumeAvailableCapacityForImportantUsageKey, d.NSURLVolumeAvailableCapacityKey].join(' ')";
    if let Ok(out) = mac::jxa(js) {
        let v: Vec<u64> = out.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        if let [t, imp, avail] = v[..] {
            return Some((t, imp.max(avail), avail));
        }
    }
    let df = mac::cmd("/bin/df", &["-k", "/System/Volumes/Data"]).or_else(|_| mac::cmd("/bin/df", &["-k", "/"])).ok()?;
    parse_df(&df).map(|(t, _, a)| (t, a, a))
}

/// Parses `df -k` output: (total, used, available) in bytes.
fn parse_df(text: &str) -> Option<(u64, u64, u64)> {
    let line = text.lines().nth(1)?;
    let f: Vec<&str> = line.split_whitespace().collect();
    let n = |i: usize| f.get(i).and_then(|x| x.parse::<u64>().ok()).map(|k| k * 1024);
    Some((n(1)?, n(2)?, n(3)?))
}

fn baseline_path() -> Option<PathBuf> {
    if let Ok(custom) = std::env::var("OSBOX_JOURNAL") {
        return PathBuf::from(custom).parent().map(|p| p.join("storage-baseline.txt"));
    }
    dirs::data_dir().map(|d| d.join("osbox").join("storage-baseline.txt"))
}

fn read_baseline() -> Option<(u64, u64)> {
    let text = fs::read_to_string(baseline_path()?).ok()?;
    let mut it = text.split_whitespace().filter_map(|x| x.parse::<u64>().ok());
    Some((it.next()?, it.next()?))
}

/// Remembers today's free space so "how much did I free up" can compare later.
fn note_baseline(force: bool) {
    let fresh = read_baseline().is_some_and(|(t, _)| now().saturating_sub(t) < 12 * 3600);
    if fresh && !force {
        return;
    }
    if let (Some(path), Some((_, free, _))) = (baseline_path(), disk()) {
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let _ = fs::write(path, format!("{} {free}\n", now()));
    }
}

// ---------------------------------------------------------------------------
// 1. Files
// ---------------------------------------------------------------------------

fn listing(paths: &[(PathBuf, u64, u64)], root: Option<&Path>) -> Vec<String> {
    paths
        .iter()
        .map(|(p, bytes, t)| {
            let place = match root {
                Some(r) => p.parent().and_then(|x| x.strip_prefix(r).ok()).filter(|x| !x.as_os_str().is_empty()).map(|x| format!("   in {}/", x.display())).unwrap_or_default(),
                None => format!("   in {}", pretty(p.parent().unwrap_or(Path::new("/")))),
            };
            let shown = if *bytes == 0 && p.is_dir() { "folder".to_string() } else { size(*bytes) };
            let path = p.to_string_lossy();
            super::item(&name_of(p), &format!("{shown} · {} · {}", when(*t), pretty(p.parent().unwrap_or(Path::new("/")))), &format!("path:{path}"), Some(("Show in Finder", &format!("reveal:{path}"))));
            format!("  {}   {shown}   {}{place}", name_of(p), when(*t))
        })
        .collect()
}

fn with_meta(paths: impl IntoIterator<Item = PathBuf>) -> Vec<(PathBuf, u64, u64)> {
    paths.into_iter().filter_map(|p| fs::metadata(&p).ok().map(|m| (p, m.len(), mtime(&m)))).collect()
}

fn find_text_run(text: &str, kind: Option<&Kind>, place: Option<&Place>, ctx: &Context) -> Result<Outcome, String> {
    let root = match place {
        Some(p) => files::resolve(p, ctx)?.0,
        None => home(),
    };
    let out = long("/usr/bin/mdfind", &["-onlyin", &s(&root), text], 30, None).and_then(ok)?;
    let hits: Vec<PathBuf> = out
        .lines()
        .map(PathBuf::from)
        .filter(|p| !p.strip_prefix(&root).map(|r| r.components().any(|c| c.as_os_str().to_string_lossy().starts_with('.'))).unwrap_or(false))
        .filter(|p| !noisy(p))
        .filter(|p| kind.is_none_or(|k| ext_of(p).is_some_and(|e| k.exts.contains(&e))))
        .take(2000)
        .collect();
    let what = kind.map(|k| k.label.clone()).unwrap_or_else(|| "files".into());
    if hits.is_empty() {
        return done(
            format!("No {what} mentioning “{text}” in {}. Spotlight searches inside documents; if you're sure a file exists, say “is Spotlight working”.", pretty(&root)),
            format!("mdfind -onlyin {} {text:?}", root.display()),
        );
    }
    let mut rows = with_meta(hits.iter().cloned());
    rows.sort_by(|a, b| b.2.cmp(&a.2));
    let count = if hits.len() >= 2000 { "Over 2000".to_string() } else { hits.len().to_string() };
    // The same search as a Finder window: words inside documents, or in the name.
    let clean: String = text.chars().filter(|c| c.is_alphanumeric() || " -_.'".contains(*c)).collect::<String>().replace('\'', "");
    let mut query = format!("(kMDItemTextContent == \"{clean}\"cdw || kMDItemFSName == \"*{clean}*\"cd)");
    if let Some(k) = kind {
        query.push_str(&format!(" && ({})", k.exts.iter().map(|e| format!("kMDItemFSName == \"*.{e}\"c")).collect::<Vec<_>>().join(" || ")));
    }
    let shown = !clean.trim().is_empty() && files::show_query_in_finder(&[root.clone()], &query, &format!("Mentioning {}", clean.trim())).is_ok();
    let limit = if shown { 10 } else { 25 };
    let mut lines = vec![format!(
        "{count} {what} mention “{text}” in {}{} (newest first):",
        pretty(&root),
        if shown { "; they're open in a Finder window, double-click one to open it" } else { "" }
    )];
    lines.extend(listing(&rows[..rows.len().min(limit)], Some(&root)));
    if rows.len() > limit {
        lines.push(format!("  …and {} more.", rows.len() - limit));
    }
    done(lines.join("\n"), format!("mdfind -onlyin {} {text:?}", root.display()))
}

fn recent_downloads() -> Result<Outcome, String> {
    let dir = home().join("Downloads");
    let entries = fs::read_dir(&dir).map_err(|_| permission_advice("your Downloads folder"))?;
    let mut rows: Vec<(PathBuf, u64, u64)> = entries
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            let added = mtime(&m).max(m.ctime().max(0) as u64);
            Some((e.path(), if m.is_dir() { 0 } else { m.len() }, added))
        })
        .collect();
    if rows.is_empty() {
        return done("Your Downloads folder is empty. Some browsers ask where to save each download: check the browser's downloads list (Safari: ⌥⌘L, Chrome: ⇧⌘J).", "read_dir ~/Downloads");
    }
    rows.sort_by(|a, b| b.2.cmp(&a.2));
    let partial = rows.iter().take(10).filter(|(p, _, _)| matches!(ext_of(p).as_deref(), Some("download" | "crdownload" | "part" | "partial"))).count();
    let mut lines = vec!["Your most recent downloads (newest first), in ~/Downloads:".to_string()];
    lines.extend(listing(&rows[..rows.len().min(10)], Some(&dir)));
    if partial > 0 {
        lines.push(format!("{partial} of these are still downloading or were interrupted (they end in .download, .crdownload or .part)."));
    }
    let already = mac::finder_folder().is_some_and(|f| f == dir);
    if already {
        lines.push("They're in the Downloads window that's already open in Finder.".into());
    } else if mac::windows_allowed() && mac::open_path(&dir, false).is_ok() {
        lines.push("Your Downloads folder is open in Finder.".into());
    } else {
        lines.push("Say “show me where <name> is” to open it in Finder.".into());
    }
    done(lines.join("\n"), "read_dir ~/Downloads sorted by modified/changed time")
}

fn screenshots() -> Result<Outcome, String> {
    let loc = mac::read_default("com.apple.screencapture", "location", false).map(|l| expand(l.trim())).filter(|p| p.is_dir()).unwrap_or_else(|| home().join("Desktop"));
    let target = mac::read_default("com.apple.screencapture", "target", false).unwrap_or_default();
    let mut found: Vec<PathBuf> = Vec::new();
    let names = ["screenshot", "screen shot", "screen recording", "bildschirmfoto", "capture d", "captura de pantalla"];
    for dir in [loc.clone(), home().join("Desktop"), home().join("Pictures/Screenshots"), home().join("Documents"), home().join("Downloads")] {
        for p in children(&dir, false) {
            let n = name_of(&p).to_lowercase();
            if names.iter().any(|k| n.starts_with(k)) && !found.contains(&p) {
                found.push(p);
            }
        }
    }
    if let Ok(out) = mac::cmd("/usr/bin/mdfind", &["-onlyin", &s(&home()), "kMDItemIsScreenCapture == 1"]) {
        for p in out.lines().map(PathBuf::from).take(500) {
            if !found.contains(&p) && !p.starts_with(home().join("Library")) {
                found.push(p);
            }
        }
    }
    let mut rows = with_meta(found);
    rows.sort_by(|a, b| b.2.cmp(&a.2));
    let mut lines = vec![format!("New screenshots are saved to {}.", pretty(&loc))];
    if target.contains("clipboard") {
        lines.push("Note: your Mac is set to copy screenshots to the clipboard instead of saving a file; paste with ⌘V.".into());
    }
    if rows.is_empty() {
        lines.push("I couldn't find any screenshots. Press ⇧⌘5 to take one; holding Control while taking it copies it to the clipboard instead of saving a file.".into());
    } else {
        let shown = files::show_query_in_finder(&[home()], "kMDItemIsScreenCapture == 1", "Screenshots").is_ok();
        lines.push(format!("Your latest screenshots ({} found){}:", rows.len(), if shown { "; all of them are open in a Finder window" } else { "" }));
        lines.extend(listing(&rows[..rows.len().min(10)], None));
        lines.push("Say “show me where <name> is” to open one in Finder.".into());
    }
    done(lines.join("\n"), format!("defaults read com.apple.screencapture location → {}; mdfind kMDItemIsScreenCapture == 1", loc.display()))
}

/// Parses `mdls -raw` output for several files (values separated by NUL) into seconds.
fn parse_mdls_dates(raw: &str) -> Vec<Option<u64>> {
    raw.split('\0').map(|v| parse_iso_date(v.trim())).collect()
}

/// "2026-11-30 16:06:00 +0000" → Unix seconds (UTC).
fn parse_iso_date(v: &str) -> Option<u64> {
    let (date, rest) = v.split_once(' ')?;
    let time = rest.split_whitespace().next()?;
    let d: Vec<i64> = date.split('-').filter_map(|x| x.parse().ok()).collect();
    let t: Vec<i64> = time.split(':').filter_map(|x| x.parse().ok()).collect();
    let (&[y, m, day], &[hh, mm, ss]) = (&d[..], &t[..]) else { return None };
    // Days from civil (Howard Hinnant's algorithm).
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let secs = days * 86400 + hh * 3600 + mm * 60 + ss;
    (secs >= 0).then_some(secs as u64)
}

/// Build output, dependencies and app data: not "your files".
fn noisy(p: &Path) -> bool {
    p.starts_with(home().join("Library"))
        || p.components().any(|c| {
            let c = c.as_os_str().to_string_lossy();
            c.starts_with('.') || matches!(c.as_ref(), "target" | "node_modules" | "build" | "dist" | "DerivedData" | "__pycache__" | "venv" | "Caches" | "Pods" | "vendor")
        })
        || p.to_string_lossy().contains(".app/")
        || matches!(ext_of(p).as_deref(), Some("app" | "d" | "o" | "rlib" | "rmeta" | "pyc" | "lock" | "log" | "tmp"))
}

fn recently_used() -> Result<Outcome, String> {
    let used = long("/usr/bin/mdfind", &["-onlyin", &s(&home()), "kMDItemLastUsedDate >= $time.today(-7)"], 30, None).and_then(ok)?;
    let paths: Vec<PathBuf> = used.lines().map(PathBuf::from).filter(|p| !noisy(p) && p.is_file()).take(300).collect();
    let mut rows: Vec<(PathBuf, u64, u64)> = Vec::new();
    if !paths.is_empty() {
        let mut args = vec!["-raw".to_string(), "-name".into(), "kMDItemLastUsedDate".into()];
        args.extend(paths.iter().map(|p| s(p)));
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let dates = mac::cmd("/usr/bin/mdls", &refs).map(|o| parse_mdls_dates(&o)).unwrap_or_default();
        rows = paths
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let len = fs::metadata(p).map(|m| m.len()).unwrap_or(0);
                let t = dates.get(i).copied().flatten().unwrap_or_else(|| fs::metadata(p).map(|m| mtime(&m)).unwrap_or(0));
                (p.clone(), len, t)
            })
            .collect();
    }
    let mut heading = "Files you opened most recently (last 7 days):";
    if rows.len() < 5 {
        // Spotlight keeps "last opened" only for files opened from Finder; add recent edits.
        let changed = long("/usr/bin/mdfind", &["-onlyin", &s(&home()), "kMDItemFSContentChangeDate >= $time.today(-3)"], 30, None).and_then(ok).unwrap_or_default();
        let extra = with_meta(changed.lines().map(PathBuf::from).filter(|p| !noisy(p) && p.is_file() && !rows.iter().any(|r| &r.0 == p)).take(3000));
        rows.extend(extra);
        heading = "Files you opened or changed most recently:";
    }
    if rows.is_empty() {
        return done("I couldn't find files you opened or changed in the last few days. If that seems wrong, Spotlight may be off: say “is Spotlight working”.", "mdfind kMDItemLastUsedDate / kMDItemFSContentChangeDate");
    }
    rows.sort_by(|a, b| b.2.cmp(&a.2));
    let shown = files::show_query_in_finder(&[home()], "kMDItemLastUsedDate >= $time.today(-7)", "Opened in the last 7 days").is_ok();
    let mut lines = vec![heading.to_string()];
    if shown {
        lines[0].push_str(" (also open in a Finder window)");
    }
    lines.extend(listing(&rows[..rows.len().min(15)], None));
    done(lines.join("\n"), "mdfind kMDItemLastUsedDate >= $time.today(-7) (+ content changes); mdls kMDItemLastUsedDate")
}

fn open_files(t: &Target, ctx: &Context) -> Result<Outcome, String> {
    let paths = resolve(t, ctx)?;
    for p in paths.iter().take(20) {
        mac::open_path(p, false)?;
    }
    done(format!("Opened {}.", paths.iter().take(20).map(|p| name_of(p)).collect::<Vec<_>>().join(", ")), format!("open {:?}", paths))
}

fn open_recent(kind: Option<Kind>, place: Option<Place>, selected: bool, ctx: &Context) -> Result<Outcome, String> {
    let what = kind.as_ref().map(|k| k.label.trim_end_matches(" files").to_string()).unwrap_or_else(|| "file".into());
    // "view this pdf": what's selected in Finder, when it is that kind of file.
    if selected {
        let sel: Vec<PathBuf> = mac::finder_selection()
            .unwrap_or_default()
            .into_iter()
            .filter(|p| p.is_file() && kind.as_ref().is_none_or(|k| k.exts.iter().any(|e| p.extension().is_some_and(|x| x.to_string_lossy().eq_ignore_ascii_case(e)))))
            .collect();
        if !sel.is_empty() {
            return open_files(&Target::Paths(sel), ctx);
        }
        if kind.is_none() {
            return Err("Nothing is selected in Finder. Click the file in Finder, then say “open this file” again, or type its name, for example: open report.pdf".into());
        }
    }
    let q = FileQuery { kind: kind.clone(), place: place.clone().unwrap_or_else(|| Place::Path(home())), name: None, sort: Sort::Newest, limit: 6, days: None, min_bytes: 0 };
    let found = files::search(&q, ctx)?;
    let where_ = format!("{}{}", pretty(&found.root), found.note);
    let Some(newest) = found.hits.first() else {
        return Err(format!("I couldn't find any {what} files in {where_}. Select one in Finder and say “open this file”, or type its name, for example: open report.pdf"));
    };
    mac::open_path(&newest.path, false)?;
    let mut text = format!(
        "Opened {} — the newest {what} in {where_} ({}, in {}).",
        name_of(&newest.path),
        when(newest.modified),
        pretty(newest.path.parent().unwrap_or(Path::new("/")))
    );
    let others: Vec<String> = found.hits.iter().skip(1).take(5).map(|h| format!("  {}   {}", name_of(&h.path), when(h.modified))).collect();
    if !others.is_empty() {
        text.push_str(&format!("\n\nNot the one? Other recent ones:\n{}\nSay “open <name>”, or select it in Finder and say “open this file”.", others.join("\n")));
    }
    done(text, format!("newest of {} matches; open {}", found.hits.len(), newest.path.display()))
}

/// "open my resume" when no app has that name: open the newest file whose name
/// has those words.
pub fn open_by_words(words: &str, ctx: &Context) -> Option<Result<Outcome, String>> {
    // Only short names that read like a document's: never "a new terminal window".
    let list: Vec<&str> = words.split_whitespace().collect();
    if list.is_empty() || list.len() > 3 || list.iter().any(|w| matches!(w.to_lowercase().as_str(), "a" | "an" | "new" | "window" | "tab" | "app" | "program" | "website" | "page" | "folder")) {
        return None;
    }
    // Documents and pictures people open by name, not logs or code.
    const DOCS: &[&str] = &["pdf", "doc", "docx", "pages", "rtf", "txt", "odt", "xls", "xlsx", "numbers", "csv", "key", "ppt", "pptx", "jpg", "jpeg", "png", "heic", "gif", "mov", "mp4", "mp3", "m4a", "epub"];
    let q = FileQuery { kind: None, place: Place::Path(home()), name: Some(words.to_string()), sort: Sort::Newest, limit: 6, days: None, min_bytes: 0 };
    let mut found = files::search(&q, ctx).ok()?;
    found.hits.retain(|h| h.path.extension().is_some_and(|e| DOCS.contains(&e.to_string_lossy().to_lowercase().as_str())));
    let newest = found.hits.first()?;
    if let Err(e) = mac::open_path(&newest.path, false) {
        return Some(Err(e));
    }
    let mut text = format!("There's no app called “{words}”, so I opened the newest file with that in its name: {} ({}, in {}).", name_of(&newest.path), when(newest.modified), pretty(newest.path.parent().unwrap_or(Path::new("/"))));
    let others: Vec<String> = found.hits.iter().skip(1).take(5).map(|h| format!("  {}   {}", name_of(&h.path), when(h.modified))).collect();
    if !others.is_empty() {
        text.push_str(&format!("\n\nOther matches:\n{}\nSay “open <name>” to open another.", others.join("\n")));
    }
    Some(done(text, format!("no app named {words}; newest of {} name matches", found.hits.len())))
}

fn open_with(t: &Target, app: &str, ctx: &Context) -> Result<Outcome, String> {
    let paths = resolve(t, ctx)?;
    let app_path = mac::find_app(app).ok_or_else(|| format!("I couldn't find an app called “{app}”."))?;
    let mut args = vec!["-a".to_string(), s(&app_path)];
    args.extend(paths.iter().take(20).map(|p| s(p)));
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    mac::cmd("/usr/bin/open", &refs)?;
    done(format!("Opened {} in {}.", paths.iter().take(20).map(|p| name_of(p)).collect::<Vec<_>>().join(", "), name_of(&app_path).trim_end_matches(".app")), format!("open -a {}", app_path.display()))
}

/// Finder's Duplicate: "report copy.pdf" next to the original.
fn duplicate(t: &Target, ctx: &Context) -> Result<Outcome, String> {
    let paths = resolve(t, ctx)?;
    guard(&paths)?;
    let mut made = Vec::new();
    for p in paths.iter().take(50) {
        let parent = p.parent().unwrap_or(Path::new("/"));
        let stem = if p.is_dir() { name_of(p) } else { p.file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_else(|| name_of(p)) };
        let out = unique(parent, &format!("{stem} copy"), if p.is_dir() { None } else { ext_of(p) }.as_deref(), &|x| x.exists());
        long("/usr/bin/ditto", &[&s(p), &s(&out)], 600, None).and_then(ok)?;
        made.push(out);
    }
    journal::record("duplicate", &format!("Duplicated {}", count_items(made.len())), trash_undo(&made, "Moved the copies to the Trash."))?;
    let shown = mac::reveal(&made);
    done(
        format!("Made {}: {}.{} Say “undo” to move the copies to the Trash.", if made.len() == 1 { "a copy".to_string() } else { format!("{} copies", made.len()) }, made.iter().take(5).map(|p| name_of(p)).collect::<Vec<_>>().join(", "), if shown { " Selected in Finder." } else { "" }),
        "ditto <file> <file copy>",
    )
}

fn reveal(t: &Target, ctx: &Context) -> Result<Outcome, String> {
    let paths = resolve(t, ctx)?;
    let first = paths.first().ok_or("Nothing to show.")?;
    mac::cmd("/usr/bin/open", &["-R", &s(first)])?;
    done(format!("Showing {} in Finder. It's in {}.", name_of(first), pretty(first.parent().unwrap_or(Path::new("/")))), format!("open -R {}", first.display()))
}

fn preview(t: &Target, ctx: &Context) -> Result<Outcome, String> {
    let paths = resolve(t, ctx)?;
    let mut c = Command::new("/usr/bin/qlmanage");
    c.arg("-p").args(paths.iter().take(20)).env("PATH", PATH).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = c.spawn().map_err(|e| format!("Couldn't open Quick Look: {e}"))?;
    // Reap it when the preview window closes.
    thread::spawn(move || {
        let _ = child.wait();
    });
    done(format!("Showing a quick preview of {}. Close the preview window when you're done.", paths.iter().take(20).map(|p| name_of(p)).collect::<Vec<_>>().join(", ")), "qlmanage -p")
}

fn mdls_one(p: &Path, attr: &str) -> Option<String> {
    let v = mac::cmd("/usr/bin/mdls", &["-raw", "-name", attr, &s(p)]).ok()?;
    (v != "(null)" && !v.is_empty()).then_some(v)
}

fn info(t: &Target, ctx: &Context) -> Result<Outcome, String> {
    let paths = resolve(t, ctx)?;
    let p = paths.first().ok_or("Nothing selected.")?;
    let m = fs::metadata(p).map_err(|e| e.to_string())?;
    let mut lines = vec![format!("{}", name_of(p)), format!("  Where: {}", pretty(p.parent().unwrap_or(Path::new("/"))))];
    if let Some(kind) = mdls_one(p, "kMDItemKind") {
        lines.push(format!("  Kind: {kind}"));
    }
    if m.is_dir() {
        let t = measure(&[p.clone()], 15, 0).0.remove(0);
        lines.push(format!("  Size: {} ({} files){}", size(t.bytes), t.files, if t.partial { ", at least" } else { "" }));
    } else {
        lines.push(format!("  Size: {}", size(m.len())));
    }
    if let Ok(c) = m.created() {
        lines.push(format!("  Created: {}", when(secs(c))));
    }
    lines.push(format!("  Last changed: {}", when(mtime(&m))));
    if let Some(used) = mdls_one(p, "kMDItemLastUsedDate").and_then(|d| parse_iso_date(&d)) {
        lines.push(format!("  Last opened: {}", when(used)));
    }
    if let Some(from) = mdls_one(p, "kMDItemWhereFroms") {
        let urls: Vec<&str> = from.split('"').skip(1).step_by(2).filter(|u| !u.is_empty()).collect();
        if let Some(u) = urls.first() {
            lines.push(format!("  Downloaded from: {u}"));
        }
    }
    if paths.len() > 1 {
        lines.push(format!("({} more selected; showing the first.)", paths.len() - 1));
    }
    done(lines.join("\n"), format!("stat + mdls {}", p.display()))
}

fn folder_size(t: &Target, ctx: &Context) -> Result<Outcome, String> {
    let paths = resolve(t, ctx)?;
    if paths.len() == 1 && paths[0].is_dir() {
        let root = &paths[0];
        let kids = children(root, true);
        let (tallies, _) = measure(&kids, SCAN_SECS, 0);
        let total: u64 = tallies.iter().map(|t| t.bytes).sum();
        let files: u64 = tallies.iter().map(|t| t.files).sum();
        let partial = tallies.iter().any(|t| t.partial);
        let denied: u64 = tallies.iter().map(|t| t.denied).sum();
        let mut rows: Vec<(&PathBuf, &Tally)> = kids.iter().zip(&tallies).collect();
        rows.sort_by(|a, b| b.1.bytes.cmp(&a.1.bytes));
        let mut lines = vec![format!("{} uses {}{} ({} files).", pretty(root), if partial { "at least " } else { "" }, size(total), files)];
        let big: Vec<String> = rows.iter().filter(|(_, t)| t.bytes > 0).take(8).map(|(p, t)| format!("  {}   {}", name_of(p), size(t.bytes))).collect();
        if rows.len() > 1 && !big.is_empty() {
            lines.push("Biggest items inside:".into());
            lines.extend(big);
        }
        if partial {
            lines.push("The folder is very large, so I stopped counting early.".into());
        }
        if denied > 0 {
            lines.push(format!("{denied} folders inside are protected by macOS and weren't counted."));
        }
        return done(lines.join("\n"), format!("walked {} (allocated blocks)", root.display()));
    }
    let (tallies, _) = measure(&paths, SCAN_SECS, 0);
    let lines: Vec<String> = paths.iter().zip(&tallies).map(|(p, t)| format!("  {}   {}", name_of(p), size(t.bytes))).collect();
    let total: u64 = tallies.iter().map(|t| t.bytes).sum();
    done(format!("{}\nTotal: {}.", lines.join("\n"), size(total)), "measured selected items")
}

fn move_or_copy(what: &Target, to: &Dest, copy: bool, ctx: &Context) -> Result<Outcome, String> {
    let paths = resolve(what, ctx)?;
    if !copy {
        guard(&paths)?;
    }
    let dir = resolve_dest(to, ctx)?;
    let mut done_pairs: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut skipped = Vec::new();
    let mut failed = Vec::new();
    for p in &paths {
        let Some(name) = p.file_name() else { continue };
        let target = dir.join(name);
        if target.exists() || dir.starts_with(p) {
            skipped.push(name.to_string_lossy().into_owned());
            continue;
        }
        let result = if copy {
            long("/usr/bin/ditto", &[&s(p), &s(&target)], 3600, None).and_then(ok).map(|_| ())
        } else {
            fs::rename(p, &target).or_else(|e| if e.raw_os_error() == Some(libc::EXDEV) { long("/bin/mv", &["-n", &s(p), &s(&target)], 3600, None).and_then(ok).map(|_| ()).map_err(std::io::Error::other) } else { Err(e) }).map_err(|e| e.to_string())
        };
        match result {
            Ok(()) => done_pairs.push((p.clone(), target)),
            Err(e) => failed.push(format!("{}: {}", name.to_string_lossy(), e.lines().next().unwrap_or(""))),
        }
    }
    let verb = if copy { "Copied" } else { "Moved" };
    if !done_pairs.is_empty() {
        let text = format!("{verb} {} to {}", count_items(done_pairs.len()), pretty(&dir));
        let undo = if copy {
            trash_undo(&done_pairs.iter().map(|(_, t)| t.clone()).collect::<Vec<_>>(), "Moved the copies OSBox made to the Trash.")
        } else {
            move_back_undo(&done_pairs, &[], "Put the files back where they were.")
        };
        journal::record(if copy { "copy" } else { "move" }, &text, undo)?;
    }
    let mut lines = vec![format!("{verb} {} to {}.", count_items(done_pairs.len()), pretty(&dir))];
    if !skipped.is_empty() {
        lines.push(format!("Skipped {} that already exist there (nothing was overwritten): {}", skipped.len(), skipped.iter().take(5).cloned().collect::<Vec<_>>().join(", ")));
    }
    if !failed.is_empty() {
        lines.push(format!("Couldn't {} {}:\n  {}", if copy { "copy" } else { "move" }, failed.len(), failed.join("\n  ")));
    }
    if !done_pairs.is_empty() {
        // Show where they went, unless that folder is already the front Finder window.
        let targets: Vec<PathBuf> = done_pairs.iter().map(|(_, t)| t.clone()).collect();
        if mac::finder_folder().is_none_or(|f| f != dir) && mac::reveal(&targets) {
            lines.push(format!("They're selected in {} in Finder.", pretty(&dir)));
        }
        lines.push(if copy { "Say “undo” to move the copies to the Trash." } else { "Say “put those files back” to undo." }.into());
    }
    done(lines.join("\n"), format!("{} {} items → {}", if copy { "ditto" } else { "rename/mv -n" }, paths.len(), dir.display()))
}

/// (old, new) path pairs for a rename. One file: the new name (keeping its extension);
/// several: "Name-1.ext", "Name-2.ext"… in name order.
fn rename_plan(paths: &[PathBuf], to: &str) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    if to.contains('/') || to.contains(':') || to.trim().is_empty() {
        return Err("A file name can't contain / or :. Pick another name.".into());
    }
    let mut sorted = paths.to_vec();
    sorted.sort_by_key(|p| name_of(p).to_lowercase());
    let plan: Vec<(PathBuf, PathBuf)> = if sorted.len() == 1 {
        let p = &sorted[0];
        let new = if Path::new(to).extension().is_some() || p.is_dir() {
            to.to_string()
        } else {
            match ext_of(p) {
                Some(e) => format!("{to}.{}", p.extension().and_then(|x| x.to_str()).unwrap_or(&e)),
                None => to.to_string(),
            }
        };
        vec![(p.clone(), p.with_file_name(new))]
    } else {
        sorted
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let ext = p.extension().and_then(|x| x.to_str()).map(|e| format!(".{e}")).unwrap_or_default();
                (p.clone(), p.with_file_name(format!("{to}-{}{ext}", i + 1)))
            })
            .collect()
    };
    for (old, new) in &plan {
        if new.exists() && !new.as_os_str().eq_ignore_ascii_case(old.as_os_str()) {
            return Err(format!("“{}” already exists in {}. Pick another name.", name_of(new), pretty(new.parent().unwrap_or(Path::new("/")))));
        }
    }
    Ok(plan)
}

fn rename(what: &Target, to: &str, ctx: &Context) -> Result<Outcome, String> {
    let paths = resolve(what, ctx)?;
    guard(&paths)?;
    let plan = rename_plan(&paths, to)?;
    let mut done_pairs = Vec::new();
    let mut failed = Vec::new();
    for (old, new) in &plan {
        match fs::rename(old, new) {
            Ok(()) => done_pairs.push((old.clone(), new.clone())),
            Err(e) => failed.push(format!("{}: {e}", name_of(old))),
        }
    }
    if !done_pairs.is_empty() {
        let text = format!("Renamed {} to “{}…”", count_items(done_pairs.len()), to);
        journal::record("rename", &text, move_back_undo(&done_pairs, &[], "Gave the files their old names back."))?;
    }
    let mut lines = vec![format!("Renamed {}:", count_items(done_pairs.len()))];
    lines.extend(done_pairs.iter().take(10).map(|(a, b)| format!("  {}  →  {}", name_of(a), name_of(b))));
    if !failed.is_empty() {
        lines.push(format!("Couldn't rename:\n  {}", failed.join("\n  ")));
    }
    lines.push("Say “put those files back” to undo.".into());
    done(lines.join("\n"), "fs::rename")
}

fn new_folder(name: &str, place: &Place, ctx: &Context) -> Result<Outcome, String> {
    if name.contains('/') || name.contains(':') || name.starts_with('.') {
        return Err("A folder name can't contain / or : or start with a dot. Pick another name.".into());
    }
    let (dir, note) = files::resolve(place, ctx)?;
    let path = dir.join(name);
    if path.exists() {
        return done(format!("A folder named “{name}” already exists in {}{note}.", pretty(&dir)), "exists");
    }
    fs::create_dir(&path).map_err(|e| if e.kind() == std::io::ErrorKind::PermissionDenied { permission_advice(&pretty(&dir)) } else { e.to_string() })?;
    let text = format!("Made the folder “{name}” in {}", pretty(&dir));
    let p = s(&path);
    journal::record("new folder", &text, super::undo_steps(&[&["/bin/rmdir", &p]], false, "Removed the new folder (only while it was still empty)."))?;
    let shown = mac::finder_folder().is_none_or(|f| f != dir) && mac::reveal(std::slice::from_ref(&path));
    done(format!("{text}{note}.{} Say “undo” to remove it while it's still empty.", if shown { " It's selected in Finder." } else { "" }), format!("mkdir {}", path.display()))
}

fn trash(t: &Target, ctx: &Context) -> Result<Outcome, String> {
    let paths = resolve(t, ctx)?;
    guard(&paths)?;
    note_baseline(false);
    let (moved, failed) = trash_paths(&paths)?;
    if !moved.is_empty() {
        let text = format!("Moved {} to the Trash ({})", count_items(moved.len()), moved.iter().take(3).map(|(p, _)| name_of(p)).collect::<Vec<_>>().join(", "));
        journal::record("trash", &text, put_back_undo(&moved))?;
    }
    let mut lines = vec![format!("Moved {} to the Trash.", count_items(moved.len()))];
    if !failed.is_empty() {
        lines.push(format!("Couldn't move {}:\n  {}", failed.len(), failed.join("\n  ")));
    }
    if !moved.is_empty() {
        lines.push("They stay in the Trash until you empty it. Say “put those files back” to restore them.".into());
    }
    done(lines.join("\n"), "NSFileManager trashItemAtURL")
}

/// Undoes OSBox's last file change (move, rename, trash, tidy…), not other settings.
fn put_back() -> Result<Outcome, String> {
    const FILE_ACTIONS: &[&str] = &["move", "rename", "trash", "organize downloads", "tidy desktop", "copy"];
    let Some((index, entry)) = journal::last_undoable()? else {
        return done("I haven't moved any files that I can put back. Type “what did you change” to see recent actions.", "no undoable entry");
    };
    let action = entry["action"].as_str().unwrap_or("");
    if !FILE_ACTIONS.contains(&action) {
        return done(
            format!("My last change wasn't a file move: it was “{}”. Say “undo” if you want to reverse that.", entry["text"].as_str().unwrap_or(action)),
            "last undoable entry is not a file action",
        );
    }
    let message = mac::run_steps(&entry["undo"])?;
    journal::mark_undone(index)?;
    journal::record("undo", &format!("Undid: {}", entry["text"].as_str().unwrap_or("file change")), Value::Null)?;
    done(format!("Undone: {}\n{message}", entry["text"].as_str().unwrap_or("")), "ran journaled undo steps")
}

/// (name, bytes or None) for each Trash item, via the folder or Finder.
fn trash_items() -> Result<(Vec<(String, Option<u64>)>, bool), String> {
    let dir = home().join(".Trash");
    if let Ok(entries) = fs::read_dir(&dir) {
        let kids: Vec<PathBuf> = entries.flatten().filter(|e| e.file_name() != ".DS_Store").map(|e| e.path()).collect();
        let (t, _) = measure(&kids, 20, 0);
        return Ok((kids.iter().zip(t).map(|(p, t)| (name_of(p), Some(t.bytes))).collect(), true));
    }
    let script = "tell application \"Finder\"
	set out to \"\"
	repeat with i in (get items of trash)
		set sz to \"\"
		try
			set sz to (size of i) as string
		end try
		set out to out & (name of i) & tab & sz & linefeed
	end repeat
	return out
end tell";
    let out = long("/usr/bin/osascript", &["-e", script], 60, None).and_then(ok).map_err(|e| mac::osa_error(e, "Finder"))?;
    Ok((
        out.lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| {
                let (n, sz) = l.split_once('\t').unwrap_or((l, ""));
                (n.to_string(), sz.trim().replace(',', "").split('.').next().and_then(|x| x.parse::<f64>().ok()).map(|f| f as u64))
            })
            .collect(),
        false,
    ))
}

fn trash_contents() -> Result<Outcome, String> {
    let (mut items, direct) = trash_items()?;
    if items.is_empty() {
        return done("The Trash is empty.", "trash: 0 items");
    }
    items.sort_by(|a, b| b.1.unwrap_or(0).cmp(&a.1.unwrap_or(0)));
    let total: u64 = items.iter().filter_map(|i| i.1).sum();
    let mut lines = vec![format!("The Trash has {} using about {} (biggest first):", count_items(items.len()), size(total))];
    for (n, sz) in items.iter().take(40) {
        lines.push(format!("  {n}   {}", sz.map(size).unwrap_or_else(|| "size unknown".into())));
    }
    if items.len() > 40 {
        lines.push(format!("  …and {} more.", items.len() - 40));
    }
    if mac::windows_allowed() && mac::osa("tell application \"Finder\"\nopen trash\nactivate\nend tell").is_ok() {
        lines.push("The Trash is open in Finder: right-click an item › Put Back to restore it.".into());
    }
    lines.push("Say “get my file back from the Trash” to restore one, or “empty the trash” to free the space.".into());
    done(lines.join("\n"), if direct { "read_dir ~/.Trash" } else { "Finder: items of trash" })
}

fn trash_size() -> Result<Outcome, String> {
    let (items, direct) = trash_items()?;
    if items.is_empty() {
        return done("The Trash is empty, so it isn't using any space.", "trash: 0 items");
    }
    let total: u64 = items.iter().filter_map(|i| i.1).sum();
    let unknown = items.iter().filter(|i| i.1.is_none()).count();
    done(
        format!(
            "The Trash holds {} using {}{}. Say “empty the trash” to free that space, or “what's in the trash” to look first.",
            count_items(items.len()),
            if unknown > 0 { "at least " } else { "" },
            size(total)
        ),
        if direct { "measured ~/.Trash" } else { "Finder: size of items of trash" },
    )
}

fn zip(t: &Target, ctx: &Context) -> Result<Outcome, String> {
    let paths = resolve(t, ctx)?;
    let parent = paths[0].parent().unwrap_or(Path::new("/")).to_path_buf();
    let out = if paths.len() == 1 {
        let p = &paths[0];
        let stem = if p.is_dir() { name_of(p) } else { p.file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_else(|| name_of(p)) };
        let out = unique(&parent, &stem, Some("zip"), &|x| x.exists());
        long("/usr/bin/ditto", &["-c", "-k", "--sequesterRsrc", "--keepParent", &s(p), &s(&out)], 1800, None).and_then(ok)?;
        out
    } else {
        if paths.iter().any(|p| p.parent() != Some(parent.as_path())) {
            return Err("To zip several items together they need to be in the same folder. Put them in one folder and say “zip this folder”.".into());
        }
        let out = unique(&parent, "Archive", Some("zip"), &|x| x.exists());
        let mut args = vec!["-r".to_string(), "-q".into(), "-y".into(), s(&out)];
        // "./name": a file named "-m" must never be read as zip's "delete originals" option.
        args.extend(paths.iter().map(|p| format!("./{}", name_of(p))));
        args.extend(["-x".into(), "*.DS_Store".into()]);
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        long("/usr/bin/zip", &refs, 1800, Some(&parent)).and_then(ok)?;
        out
    };
    let bytes = fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
    journal::record("zip", &format!("Made {}", pretty(&out)), trash_undo(std::slice::from_ref(&out), "Moved the zip file to the Trash."))?;
    let shown = mac::reveal(std::slice::from_ref(&out));
    done(format!("Made “{}” ({}) in {}. It's ready to attach to an email or upload.{}", name_of(&out), size(bytes), pretty(&parent), if shown { " It's selected in Finder." } else { "" }), format!("ditto -c -k → {}", out.display()))
}

fn unzip(t: &Target, ctx: &Context) -> Result<Outcome, String> {
    let paths = resolve(t, ctx)?;
    let zips: Vec<&PathBuf> = paths.iter().filter(|p| ext_of(p).as_deref() == Some("zip")).collect();
    if zips.is_empty() {
        return Err("That isn't a .zip file. OSBox unzips .zip files; for .dmg files, double-click them in Finder.".into());
    }
    let mut made = Vec::new();
    for z in zips {
        let parent = z.parent().unwrap_or(Path::new("/"));
        let stem = z.file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_else(|| "Unzipped".into());
        // Like Archive Utility: a zip holding one folder or file unpacks as that item;
        // anything else goes into a new folder named after the zip. Never overwrites.
        let temp = unique(parent, &format!(".osbox-unzip-{}", std::process::id()), None, &|x| x.exists());
        long("/usr/bin/ditto", &["-x", "-k", &s(z), &s(&temp)], 1800, None).and_then(ok).map_err(|e| {
            let _ = fs::remove_dir_all(&temp);
            format!("Couldn't unzip {}: {e}", name_of(z))
        })?;
        let inside: Vec<PathBuf> = children(&temp, true).into_iter().filter(|p| name_of(p) != "__MACOSX").collect();
        let out = match inside.as_slice() {
            [one] => {
                let n = name_of(one);
                let (st, ex) = if one.is_dir() { (n.clone(), None) } else { (one.file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or(n.clone()), ext_of(one)) };
                let out = unique(parent, &st, ex.as_deref(), &|x| x.exists());
                fs::rename(one, &out).map_err(|e| e.to_string())?;
                let _ = fs::remove_dir_all(&temp);
                out
            }
            _ => {
                let out = unique(parent, &stem, None, &|x| x.exists());
                fs::rename(&temp, &out).map_err(|e| e.to_string())?;
                out
            }
        };
        made.push(out);
    }
    journal::record("unzip", &format!("Unzipped into {}", made.iter().map(|p| pretty(p)).collect::<Vec<_>>().join(", ")), trash_undo(&made, "Moved the unzipped folders to the Trash."))?;
    let shown = mac::reveal(&made);
    done(format!("Unzipped into {}. The .zip file is still there.{}", made.iter().map(|p| format!("“{}”", pretty(p))).collect::<Vec<_>>().join(", "), if shown { " It's selected in Finder." } else { "" }), "ditto -x -k")
}

const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "gif", "heic", "heif", "webp", "tif", "tiff", "bmp", "dng", "raw", "cr2", "cr3", "nef", "arw", "psd", "avif"];

fn images_only(paths: Vec<PathBuf>) -> Result<Vec<PathBuf>, String> {
    let imgs: Vec<PathBuf> = paths.into_iter().filter(|p| ext_of(p).is_some_and(|e| IMAGE_EXTS.contains(&e.as_str()))).collect();
    if imgs.is_empty() {
        return Err("None of those are photos or images I can convert (like .heic, .jpg, .png).".into());
    }
    Ok(imgs)
}

fn convert_images(what: &Target, format: &str, ctx: &Context) -> Result<Outcome, String> {
    let paths = images_only(resolve(what, ctx)?)?;
    let ext = match format {
        "jpeg" => "jpg",
        "tiff" => "tiff",
        other => other,
    };
    let mut made = Vec::new();
    let mut failed = Vec::new();
    for p in &paths {
        if ext_of(p).as_deref() == Some(ext) || (ext == "jpg" && ext_of(p).as_deref() == Some("jpeg")) {
            continue;
        }
        let parent = p.parent().unwrap_or(Path::new("/"));
        let stem = p.file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
        let out = unique(parent, &stem, Some(ext), &|x| x.exists());
        match long("/usr/bin/sips", &["-s", "format", format, &s(p), "--out", &s(&out)], 120, None).and_then(ok) {
            Ok(_) => made.push(out),
            Err(e) => failed.push(format!("{}: {}", name_of(p), e.lines().last().unwrap_or(""))),
        }
    }
    if made.is_empty() && failed.is_empty() {
        return done(format!("Those are already {} files.", ext.to_uppercase()), "nothing to convert");
    }
    if !made.is_empty() {
        journal::record("convert images", &format!("Made {} {} copies", made.len(), ext.to_uppercase()), trash_undo(&made, "Moved the converted copies to the Trash."))?;
    }
    let mut lines = vec![format!("Made {} {} {} next to the originals:", made.len(), ext.to_uppercase(), if made.len() == 1 { "copy" } else { "copies" })];
    lines.extend(made.iter().take(10).map(|p| format!("  {}", name_of(p))));
    if made.len() > 10 {
        lines.push(format!("  …and {} more", made.len() - 10));
    }
    if !failed.is_empty() {
        lines.push(format!("Couldn't convert {}:\n  {}", failed.len(), failed.join("\n  ")));
    }
    if mac::reveal(&made) {
        lines.push("The new copies are selected in Finder.".into());
    }
    lines.push("The originals are unchanged. Say “undo” to remove the copies.".into());
    done(lines.join("\n"), format!("sips -s format {format}"))
}

fn resize_images(what: &Target, pixels: u32, ctx: &Context) -> Result<Outcome, String> {
    let paths = images_only(resolve(what, ctx)?)?;
    let px = pixels.to_string();
    let mut made = Vec::new();
    let mut failed = Vec::new();
    let (mut before, mut after) = (0u64, 0u64);
    for p in &paths {
        let parent = p.parent().unwrap_or(Path::new("/"));
        let stem = p.file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
        let e = ext_of(p).unwrap_or_default();
        // Email-friendly: HEIC/RAW/TIFF copies become JPEG.
        let (ext, convert) = if matches!(e.as_str(), "jpg" | "jpeg" | "png" | "gif") { (e.clone(), false) } else { ("jpg".to_string(), true) };
        let out = unique(parent, &format!("{stem} (small)"), Some(&ext), &|x| x.exists());
        let mut args = vec!["-Z", &px];
        if convert {
            args.extend(["-s", "format", "jpeg"]);
        }
        let (sp, so) = (s(p), s(&out));
        args.extend([sp.as_str(), "--out", so.as_str()]);
        match long("/usr/bin/sips", &args, 120, None).and_then(ok) {
            Ok(_) => {
                before += fs::metadata(p).map(|m| m.len()).unwrap_or(0);
                after += fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
                made.push(out);
            }
            Err(e) => failed.push(format!("{}: {}", name_of(p), e.lines().last().unwrap_or(""))),
        }
    }
    if !made.is_empty() {
        journal::record("resize images", &format!("Made {} smaller copies", made.len()), trash_undo(&made, "Moved the smaller copies to the Trash."))?;
    }
    let mut lines = vec![format!("Made {} smaller {} (longest side at most {pixels} pixels): {} → {}.", made.len(), if made.len() == 1 { "copy" } else { "copies" }, size(before), size(after))];
    lines.extend(made.iter().take(10).map(|p| format!("  {}", name_of(p))));
    if !failed.is_empty() {
        lines.push(format!("Couldn't resize {}:\n  {}", failed.len(), failed.join("\n  ")));
    }
    let shown = mac::reveal(&made);
    lines.push(format!("The originals are unchanged; attach the “(small)” copies to your email.{}", if shown { " They're selected in Finder: drag them into the email." } else { "" }));
    done(lines.join("\n"), format!("sips -Z {pixels}"))
}

/// The Downloads subfolder a file belongs in, by extension.
fn category(ext: &str) -> Option<&'static str> {
    Some(match ext {
        e if IMAGE_EXTS.contains(&e) || matches!(e, "svg" | "ico") => "Images",
        "pdf" | "doc" | "docx" | "pages" | "rtf" | "txt" | "md" | "odt" | "xls" | "xlsx" | "numbers" | "csv" | "ods" | "ppt" | "pptx" | "key" | "odp" | "epub" | "mobi" => "Documents",
        "mov" | "mp4" | "m4v" | "mkv" | "avi" | "webm" | "wmv" => "Videos",
        "mp3" | "m4a" | "aac" | "wav" | "aiff" | "aif" | "flac" | "ogg" => "Music & Audio",
        "zip" | "rar" | "7z" | "tar" | "gz" | "tgz" | "bz2" | "xz" => "Archives",
        "dmg" | "pkg" | "mpkg" | "iso" | "xip" => "Installers",
        _ => return None,
    })
}

fn organize_plan() -> Result<Vec<(PathBuf, String)>, String> {
    let dir = home().join("Downloads");
    let entries = fs::read_dir(&dir).map_err(|_| permission_advice("your Downloads folder"))?;
    let mut plan: Vec<(PathBuf, String)> = entries
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .filter_map(|e| {
            let p = e.path();
            let folder = category(&ext_of(&p)?)?;
            Some((p, folder.to_string()))
        })
        .collect();
    plan.sort();
    Ok(plan)
}

fn organize_downloads() -> Result<Outcome, String> {
    let plan = organize_plan()?;
    let dir = home().join("Downloads");
    let mut made_dirs = Vec::new();
    let mut moved = Vec::new();
    let mut skipped = 0;
    for (p, folder) in &plan {
        let fdir = dir.join(folder);
        if !fdir.exists() {
            fs::create_dir(&fdir).map_err(|e| e.to_string())?;
            made_dirs.push(fdir.clone());
        }
        let target = fdir.join(p.file_name().unwrap_or_default());
        if target.exists() {
            skipped += 1;
            continue;
        }
        if fs::rename(p, &target).is_ok() {
            moved.push((p.clone(), target));
        }
    }
    if !moved.is_empty() || !made_dirs.is_empty() {
        journal::record("organize downloads", &format!("Sorted {} in Downloads into folders", count_items(moved.len())), move_back_undo(&moved, &made_dirs, "Put your downloads back where they were."))?;
    }
    let mut counts: Vec<(String, usize)> = Vec::new();
    for (_, t) in &moved {
        let f = name_of(t.parent().unwrap_or(Path::new("/")));
        match counts.iter_mut().find(|(n, _)| *n == f) {
            Some(c) => c.1 += 1,
            None => counts.push((f, 1)),
        }
    }
    let mut lines = vec![format!("Sorted {} in Downloads:", count_items(moved.len()))];
    lines.extend(counts.iter().map(|(f, n)| format!("  {n} → {f}")));
    if skipped > 0 {
        lines.push(format!("{skipped} were left in place because a file with the same name was already in the folder."));
    }
    if mac::finder_folder().is_none_or(|f| f != dir) && mac::windows_allowed() && mac::open_path(&dir, false).is_ok() {
        lines.push("Your Downloads folder is open in Finder.".into());
    }
    lines.push("Say “put those files back” to undo.".into());
    done(lines.join("\n"), "rename into ~/Downloads/<type>")
}

fn today() -> String {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let t = now() as libc::time_t;
    unsafe { libc::localtime_r(&t, &mut tm) };
    format!("{}-{:02}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday)
}

fn tidy_plan() -> Result<(Vec<PathBuf>, PathBuf), String> {
    let desk = home().join("Desktop");
    let entries = fs::read_dir(&desk).map_err(|_| permission_advice("your Desktop folder"))?;
    let items: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            !n.starts_with('.') && !n.starts_with("Desktop items ") && n != "$RECYCLE.BIN"
        })
        .map(|e| e.path())
        .collect();
    let folder = unique(&desk, &format!("Desktop items {}", today()), None, &|p| p.exists());
    Ok((items, folder))
}

fn tidy_desktop() -> Result<Outcome, String> {
    let (items, folder) = tidy_plan()?;
    if items.is_empty() {
        return done("Your Desktop is already tidy.", "tidy: empty");
    }
    fs::create_dir(&folder).map_err(|e| e.to_string())?;
    let mut moved = Vec::new();
    for p in &items {
        let target = folder.join(p.file_name().unwrap_or_default());
        if fs::rename(p, &target).is_ok() {
            moved.push((p.clone(), target));
        }
    }
    journal::record("tidy desktop", &format!("Moved {} from the Desktop into “{}”", count_items(moved.len()), name_of(&folder)), move_back_undo(&moved, std::slice::from_ref(&folder), "Put your Desktop back the way it was."))?;
    done(format!("Moved {} from your Desktop into the folder “{}” (on the Desktop). Say “put those files back” to undo.", count_items(moved.len()), name_of(&folder)), format!("rename into {}", folder.display()))
}

fn file_hash(p: &Path, budget: &mut u64) -> Option<u64> {
    let mut f = fs::File::open(p).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        *budget = budget.saturating_sub(n as u64);
        h.write(&buf[..n]);
    }
    Some(h.finish())
}

fn duplicates(place: &Place, kind: Option<&Kind>, ctx: &Context) -> Result<Outcome, String> {
    let (root, note) = files::resolve(place, ctx)?;
    let start = Instant::now();
    let skip_library = root == home();
    let mut by_size: HashMap<u64, Vec<PathBuf>> = HashMap::new();
    let mut stack = vec![root.clone()];
    let mut visited = 0u64;
    let mut partial = false;
    'walk: while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            visited += 1;
            if visited > 300_000 || start.elapsed() > Duration::from_secs(20) {
                partial = true;
                break 'walk;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let Ok(ft) = e.file_type() else { continue };
            let p = e.path();
            let ext = ext_of(&p).unwrap_or_default();
            if ft.is_dir() {
                let bundle = matches!(ext.as_str(), "app" | "photoslibrary" | "musiclibrary" | "framework" | "bundle" | "xcarchive" | "pkg" | "plugin");
                if !bundle && name != "node_modules" && !(skip_library && dir == root && name == "Library") {
                    stack.push(p);
                }
                continue;
            }
            if !ft.is_file() || kind.is_some_and(|k| !k.exts.contains(&ext)) {
                continue;
            }
            let Ok(m) = e.metadata() else { continue };
            if m.len() >= 1024 {
                by_size.entry(m.len()).or_default().push(p);
            }
        }
    }
    let mut budget: u64 = 6_000_000_000;
    let mut groups: Vec<(u64, Vec<PathBuf>)> = Vec::new();
    let mut sizes: Vec<(&u64, &Vec<PathBuf>)> = by_size.iter().filter(|(_, v)| v.len() > 1).collect();
    sizes.sort_by(|a, b| b.0.cmp(a.0));
    for (len, paths) in sizes {
        if budget == 0 || start.elapsed() > Duration::from_secs(60) {
            partial = true;
            break;
        }
        let mut by_hash: HashMap<u64, Vec<PathBuf>> = HashMap::new();
        for p in paths {
            if let Some(h) = file_hash(p, &mut budget) {
                by_hash.entry(h).or_default().push(p.clone());
            }
        }
        groups.extend(by_hash.into_values().filter(|v| v.len() > 1).map(|v| (*len, v)));
    }
    let what = kind.map(|k| k.label.clone()).unwrap_or_else(|| "files".into());
    if groups.is_empty() {
        return done(format!("No duplicate {what} found in {}{note}.{}", pretty(&root), if partial { " (I stopped early because there are many files.)" } else { "" }), format!("walked {visited} entries"));
    }
    groups.sort_by(|a, b| (b.0 * (b.1.len() as u64 - 1)).cmp(&(a.0 * (a.1.len() as u64 - 1))));
    let wasted: u64 = groups.iter().map(|(l, v)| l * (v.len() as u64 - 1)).sum();
    let mut lines = vec![format!("Found {} sets of identical {what} in {}{note}. Extra copies use {}:", groups.len(), pretty(&root), size(wasted))];
    for (len, v) in groups.iter().take(15) {
        lines.push(format!("  {} copies, {} each:", v.len(), size(*len)));
        for p in v.iter().take(4) {
            lines.push(format!("    {}", p.strip_prefix(&root).map(|x| x.display().to_string()).unwrap_or_else(|_| pretty(p))));
        }
    }
    if groups.len() > 15 {
        lines.push(format!("  …and {} more sets.", groups.len() - 15));
    }
    if partial {
        lines.push("I stopped early because there are many files; there may be more.".into());
    }
    lines.push("Identical means same size and same content. To remove copies, select the ones you don't need in Finder and say “delete these files”.".into());
    done(lines.join("\n"), format!("size + content hash; walked {visited} entries"))
}

const CLIPBOARD_JXA: &str = "function run(argv) {
  ObjC.import('AppKit');
  var pb = $.NSPasteboard.generalPasteboard;
  pb.clearContents;
  return pb.setStringForType($(argv.join('\\n')), 'public.utf8-plain-text') ? 'ok' : 'failed';
}";

fn copy_path(t: &Target, ctx: &Context) -> Result<Outcome, String> {
    let paths = resolve(t, ctx)?;
    let args: Vec<String> = paths.iter().map(|p| s(p)).collect();
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let r = jxa_argv(CLIPBOARD_JXA, &refs)?;
    if r != "ok" {
        return Err("macOS didn't accept the text on the clipboard. Try again.".into());
    }
    done(format!("Copied to the clipboard (paste with ⌘V):\n{}", args.join("\n")), "NSPasteboard setString")
}

fn two(t: &Target, ctx: &Context, what: &str) -> Result<(PathBuf, PathBuf), String> {
    let paths = resolve(t, ctx)?;
    match paths.as_slice() {
        [a, b] => Ok((a.clone(), b.clone())),
        _ => Err(format!("Choose exactly two {what}: select both in Finder (hold ⌘ while clicking), or type both paths.")),
    }
}

fn compare_files(t: &Target, ctx: &Context) -> Result<Outcome, String> {
    let (a, b) = two(t, ctx, "files")?;
    if a.is_dir() || b.is_dir() {
        return compare_folders(&Target::Paths(vec![a, b]), ctx);
    }
    let (la, lb) = (fs::metadata(&a).map(|m| m.len()).unwrap_or(0), fs::metadata(&b).map(|m| m.len()).unwrap_or(0));
    let out = long("/usr/bin/cmp", &[&s(&a), &s(&b)], 300, None)?;
    let text = match out.code {
        Some(0) => format!("Yes: “{}” and “{}” are exactly the same (byte for byte, {}).", name_of(&a), name_of(&b), size(la)),
        Some(1) => {
            let at = out.stdout.split("char ").nth(1).and_then(|x| x.split(|c: char| !c.is_ascii_digit()).next()).map(|n| format!(" They first differ at byte {n}.")).unwrap_or_default();
            format!("No: “{}” ({}) and “{}” ({}) are different.{at}", name_of(&a), size(la), name_of(&b), size(lb))
        }
        _ => return Err(format!("Couldn't compare them: {}", out.stderr.trim())),
    };
    done(text, "cmp")
}

/// Turns `diff -rq A B` lines into plain words.
fn describe_diff(out: &str, a: &Path, b: &Path) -> Vec<String> {
    let (na, nb) = (name_of(a), name_of(b));
    let rel = |p: &str, root: &Path| Path::new(p).strip_prefix(root).map(|x| x.display().to_string()).unwrap_or_else(|_| p.to_string());
    let mut lines = Vec::new();
    for l in out.lines() {
        if let Some(rest) = l.strip_prefix("Only in ") {
            if let Some((dir, name)) = rest.split_once(": ") {
                let (root, label) = if Path::new(dir).starts_with(a) { (a, &na) } else { (b, &nb) };
                let sub = rel(dir, root);
                let shown = if sub.is_empty() { name.to_string() } else { format!("{sub}/{name}") };
                lines.push(format!("  Only in “{label}”: {shown}"));
            }
        } else if let Some(rest) = l.strip_prefix("Files ") {
            if let Some((left, _)) = rest.split_once(" and ") {
                lines.push(format!("  Different: {}", rel(left, a)));
            }
        } else if l.starts_with("File ") || l.starts_with("Symbolic") {
            lines.push(format!("  {l}"));
        }
    }
    lines
}

fn compare_folders(t: &Target, ctx: &Context) -> Result<Outcome, String> {
    let (a, b) = two(t, ctx, "folders")?;
    let out = long("/usr/bin/diff", &["-rq", "-x", ".DS_Store", &s(&a), &s(&b)], 180, None)?;
    match out.code {
        Some(0) => done(format!("“{}” and “{}” have exactly the same files and contents.", name_of(&a), name_of(&b)), "diff -rq"),
        Some(1) => {
            let lines = describe_diff(&out.stdout, &a, &b);
            let mut text = vec![format!("{} differences between “{}” and “{}”:", lines.len(), name_of(&a), name_of(&b))];
            text.extend(lines.iter().take(50).cloned());
            if lines.len() > 50 {
                text.push(format!("  …and {} more.", lines.len() - 50));
            }
            done(text.join("\n"), "diff -rq")
        }
        _ => Err(format!("Couldn't compare the folders: {}", out.stderr.trim().lines().next().unwrap_or("unknown error"))),
    }
}

fn checksum(t: &Target, expected: Option<&str>, ctx: &Context) -> Result<Outcome, String> {
    let paths = resolve(t, ctx)?;
    let p = paths.iter().find(|p| p.is_file()).ok_or("Choose a file (not a folder) to check.")?;
    let (label, out) = match expected.map(str::len) {
        Some(32) => ("MD5", long("/sbin/md5", &["-q", &s(p)], 600, None).and_then(ok)?),
        Some(40) => ("SHA-1", long("/usr/bin/shasum", &["-a", "1", &s(p)], 600, None).and_then(ok)?),
        Some(128) => ("SHA-512", long("/usr/bin/shasum", &["-a", "512", &s(p)], 600, None).and_then(ok)?),
        _ => ("SHA-256", long("/usr/bin/shasum", &["-a", "256", &s(p)], 600, None).and_then(ok)?),
    };
    let sum = out.split_whitespace().next().unwrap_or("").to_lowercase();
    let text = match expected {
        Some(e) if e == sum => format!("✅ Match. The {label} checksum of “{}” is exactly the one you gave, so the file is complete and unchanged.\n{sum}", name_of(p)),
        Some(_) => format!("❌ No match. The {label} checksum of “{}” is different from the one you gave:\n  file:     {sum}\n  expected: {}\nThe download may be incomplete or not the official file. Download it again from the official site.", name_of(p), expected.unwrap_or("")),
        None => format!("The {label} checksum of “{}” is:\n{sum}\nCompare it with the one on the download page, or paste that one here: “check this file's checksum <code>”.", name_of(p)),
    };
    done(text, format!("{label} {}", p.display()))
}

/// Asks for a new password twice with a native macOS dialog (hidden typing).
pub(super) fn ask_new_password(what: &str) -> Result<String, String> {
    const ASK: &str = "on run argv
	return text returned of (display dialog (item 1 of argv) default answer \"\" with hidden answer buttons {\"Cancel\", \"OK\"} default button \"OK\" with title \"OSBox\" with icon note)
end run";
    let ask = |prompt: String| -> Result<String, String> {
        let out = long("/usr/bin/osascript", &["-e", ASK, &prompt], 300, None)?;
        if out.code == Some(0) {
            Ok(out.stdout.trim_end_matches('\n').to_string())
        } else {
            Err(mac::osa_error(out.stderr.trim().to_string(), "System Events"))
        }
    };
    let first = ask(format!("Type a new password for {what}:"))?;
    if first.is_empty() {
        return Err("The password was empty, so nothing was made.".into());
    }
    let second = ask("Type the same password again:".into())?;
    if first != second {
        return Err("The two passwords didn't match, so nothing was made. Try again.".into());
    }
    Ok(first)
}

/// Runs a program, writing `input` to its standard input (used for passwords, which
/// never appear in arguments).
fn run_with_input(program: &str, args: &[&str], input: &[u8], secs: u64) -> Result<(bool, String), String> {
    use std::io::Write;
    let mut child = Command::new(program).args(args).env("PATH", PATH).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input);
    }
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() > Duration::from_secs(secs) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("Stopped after {} minutes.", secs / 60));
            }
            Ok(None) => thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(e.to_string()),
        }
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    Ok((out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))))
}

fn lock_folder(t: &Target, ctx: &Context) -> Result<Outcome, String> {
    let paths = resolve(t, ctx)?;
    let [folder] = paths.as_slice() else {
        return Err("Choose one folder to lock.".into());
    };
    if !folder.is_dir() {
        return Err(format!("{} is a file. Put it in a folder, then lock the folder.", name_of(folder)));
    }
    let parent = folder.parent().unwrap_or(Path::new("/"));
    let out = unique(parent, &format!("{} (locked)", name_of(folder)), Some("dmg"), &|p| p.exists());
    let password = ask_new_password(&format!("“{}”", name_of(folder)))?;
    let vol = name_of(folder);
    let (success, msg) = run_with_input("/usr/bin/hdiutil", &["create", "-encryption", "AES-256", "-stdinpass", "-srcfolder", &s(folder), "-volname", &vol, "-format", "UDZO", &s(&out)], password.as_bytes(), 3600)?;
    if !success || !out.exists() {
        return Err(format!("macOS couldn't make the locked copy: {}", msg.trim().lines().last().unwrap_or("unknown error")));
    }
    journal::record("lock folder", &format!("Made the encrypted copy {}", pretty(&out)), trash_undo(std::slice::from_ref(&out), "Moved the locked copy to the Trash."))?;
    let shown = mac::reveal(std::slice::from_ref(&out));
    done(
        format!(
            "Made “{}” ({}) next to the folder{}. Double-click it and type the password to open it. Check that it opens; then you can move the original folder to the Trash so only the locked copy remains. The locked copy is read-only: to change its contents, make a new one.",
            name_of(&out),
            size(fs::metadata(&out).map(|m| m.len()).unwrap_or(0)),
            if shown { " (selected in Finder)" } else { "" }
        ),
        "hdiutil create -encryption AES-256 -stdinpass -srcfolder",
    )
}

fn zip_with_password(t: &Target, ctx: &Context) -> Result<Outcome, String> {
    let paths = resolve(t, ctx)?;
    let parent = paths[0].parent().unwrap_or(Path::new("/")).to_path_buf();
    if paths.iter().any(|p| p.parent() != Some(parent.as_path())) {
        return Err("To zip several items together they need to be in the same folder.".into());
    }
    let stem = if paths.len() == 1 { paths[0].file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_else(|| "Archive".into()) } else { "Archive".into() };
    let out = unique(&parent, &stem, Some("zip"), &|p| p.exists());
    let password = ask_new_password(&format!("“{}”", name_of(&out)))?;
    // `zip -e` asks for the password on a terminal; OSBox gives it a private one,
    // so the password never appears in the process list (as `-P` would).
    let mut args = vec!["-r".to_string(), "-q".into(), "-y".into(), "-e".into(), s(&out)];
    // "./name": a file named "-m" must never be read as zip's "delete originals" option.
    args.extend(paths.iter().map(|p| format!("./{}", name_of(p))));
    args.extend(["-x".into(), "*.DS_Store".into()]);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    mac::run_with_tty("/usr/bin/zip", &refs, &parent, &password, "password", 2, 1800).map_err(|e| format!("Couldn't make the zip: {e}"))?;
    journal::record("zip with password", &format!("Made the password-protected zip {}", pretty(&out)), trash_undo(std::slice::from_ref(&out), "Moved the zip file to the Trash."))?;
    let shown = mac::reveal(std::slice::from_ref(&out));
    done(
        format!("Made “{}” in {}{}. It asks for the password when opened. Zip passwords are basic protection, fine for email; for sensitive files say “lock this folder with a password” instead (strong encryption). Send the password separately, not in the same email.", name_of(&out), pretty(&parent), if shown { " (selected in Finder)" } else { "" }),
        "zip -r -e (password typed on a private terminal)",
    )
}


fn finder_new_window(code: &str) -> Result<Outcome, String> {
    let (label, path) = match code {
        "PfDe" => ("your Desktop", home().join("Desktop")),
        "PfDo" => ("your Documents folder", home().join("Documents")),
        "PfAF" => ("Recents", home()),
        "PfLo" => ("your Downloads folder", home().join("Downloads")),
        _ => ("your Home folder", home()),
    };
    if code == "PfLo" {
        let url = format!("file://{}/", s(&path));
        mac::set_default("com.apple.finder", "NewWindowTargetPath", "string", &url, None, false, "Saved Finder's new-window folder")?;
    }
    mac::set_default("com.apple.finder", "NewWindowTarget", "string", code, Some("Finder"), false, &format!("New Finder windows now open {label}"))
}

const TAGS_JXA: &str = "function run(argv) {
  ObjC.import('Foundation');
  var mode = argv[0], tag = argv[1], out = [];
  for (var i = 2; i < argv.length; i++) {
    var u = $.NSURL.fileURLWithPath(argv[i]), r = Ref(), old = [];
    u.getResourceValueForKeyError(r, 'NSURLTagNamesKey', null);
    try { old = ObjC.deepUnwrap(r[0]) || []; } catch (x) { old = []; }
    var next = mode === 'clear' ? [] : old.filter(function (t) { return t.split('\\n')[0] !== tag; }).concat([tag]);
    var ok = u.setResourceValueForKeyError($(next), 'NSURLTagNamesKey', null);
    out.push((ok ? 'ok' : 'fail') + '\\t' + JSON.stringify(old));
  }
  return out.join('\\n');
}";
const SET_TAGS_JXA: &str = "function run(argv) {
  ObjC.import('Foundation');
  $.NSURL.fileURLWithPath(argv[0]).setResourceValueForKeyError($(JSON.parse(argv[1])), 'NSURLTagNamesKey', null);
  return 'ok';
}";

fn tag(t: &Target, color: Option<&str>, ctx: &Context) -> Result<Outcome, String> {
    let paths = resolve(t, ctx)?;
    let mut args = vec![if color.is_some() { "add".to_string() } else { "clear".into() }, color.unwrap_or("").to_string()];
    args.extend(paths.iter().map(|p| s(p)));
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = jxa_argv(TAGS_JXA, &refs)?;
    let mut steps: Vec<Vec<String>> = Vec::new();
    let mut ok_count = 0;
    for (p, line) in paths.iter().zip(out.lines()) {
        let (status, old) = line.split_once('\t').unwrap_or(("fail", "[]"));
        if status == "ok" {
            ok_count += 1;
            steps.push(vec!["/usr/bin/osascript".into(), "-l".into(), "JavaScript".into(), "-e".into(), SET_TAGS_JXA.into(), s(p), old.to_string()]);
        }
    }
    let text = match color {
        Some(c) => format!("Tagged {} {c}", count_items(ok_count)),
        None => format!("Removed the tags from {}", count_items(ok_count)),
    };
    if ok_count > 0 {
        let refs: Vec<Vec<&str>> = steps.iter().map(|s| s.iter().map(String::as_str).collect()).collect();
        let slices: Vec<&[&str]> = refs.iter().map(|v| v.as_slice()).collect();
        journal::record("tag", &text, super::undo_steps(&slices, false, "The files have their old tags back."))?;
    }
    let tail = match color {
        Some(c) => format!(" Find them later with “show my {}-tagged files”.", c.to_lowercase()),
        None => String::new(),
    };
    done(format!("{text}.{tail}{}", if ok_count < paths.len() { format!(" {} couldn't be changed.", paths.len() - ok_count) } else { String::new() }), "NSURLTagNamesKey")
}

fn find_tag(color: &str) -> Result<Outcome, String> {
    let query = format!("kMDItemUserTags == \"{color}\"c");
    let out = long("/usr/bin/mdfind", &["-onlyin", &s(&home()), &query], 30, None).and_then(ok)?;
    let mut rows = with_meta(out.lines().map(PathBuf::from).filter(|p| !p.starts_with(home().join("Library"))).take(500));
    if rows.is_empty() {
        return done(format!("No files are tagged {color}. Select files in Finder and say “tag these {}” to tag them.", color.to_lowercase()), format!("mdfind {query}"));
    }
    rows.sort_by(|a, b| b.2.cmp(&a.2));
    let shown = files::show_query_in_finder(&[home()], &query, &format!("Tagged {color}")).is_ok();
    let mut lines = vec![format!("{} tagged {color}{} (newest first):", count_items(rows.len()), if shown { ", also open in a Finder window" } else { "" })];
    lines.extend(listing(&rows[..rows.len().min(40)], None));
    done(lines.join("\n"), format!("mdfind {query}"))
}

const ALIAS_OSA: &str = "on run argv
	set src to (POSIX file (item 1 of argv)) as alias
	set dst to (POSIX file (item 2 of argv)) as alias
	tell application \"Finder\"
		set a to make new alias file at dst to src
		return POSIX path of (a as alias)
	end tell
end run";

fn alias(t: &Target, place: &Place, ctx: &Context) -> Result<Outcome, String> {
    let paths = resolve(t, ctx)?;
    let (dir, _) = files::resolve(place, ctx)?;
    let mut made = Vec::new();
    for p in paths.iter().take(20) {
        let out = osa_argv(ALIAS_OSA, &[&s(p), &s(&dir)]).map_err(|e| mac::osa_error(e, "Finder"))?;
        made.push(PathBuf::from(out.trim().trim_end_matches('/')));
    }
    journal::record("alias", &format!("Made {} shortcut(s) in {}", made.len(), pretty(&dir)), trash_undo(&made, "Moved the shortcuts to the Trash."))?;
    done(format!("Put a shortcut (alias) to {} in {}. Double-click it to open the original; deleting the shortcut never deletes the original.", paths.iter().take(20).map(|p| format!("“{}”", name_of(p))).collect::<Vec<_>>().join(", "), pretty(&dir)), "Finder: make new alias file")
}

const SORT_OSA: &str = "on run argv
	set f to (POSIX file (item 1 of argv)) as alias
	set sortKey to item 2 of argv
	tell application \"Finder\"
		open f
		activate
		set w to front Finder window
		try
			if sortKey is \"name\" then set arrangement of icon view options of w to arranged by name
			if sortKey is \"modified\" then set arrangement of icon view options of w to arranged by modification date
			if sortKey is \"created\" then set arrangement of icon view options of w to arranged by creation date
			if sortKey is \"size\" then set arrangement of icon view options of w to arranged by size
			if sortKey is \"kind\" then set arrangement of icon view options of w to arranged by kind
		end try
		try
			if sortKey is \"name\" then set sort column of list view options of w to column id name column
			if sortKey is \"modified\" then set sort column of list view options of w to column id modification date column
			if sortKey is \"created\" then set sort column of list view options of w to column id creation date column
			if sortKey is \"size\" then set sort column of list view options of w to column id size column
			if sortKey is \"kind\" then set sort column of list view options of w to column id kind column
		end try
	end tell
	return \"ok\"
end run";

fn sort_view(place: &Place, by: SortBy, ctx: &Context) -> Result<Outcome, String> {
    let (dir, _) = files::resolve(place, ctx)?;
    let (key, label) = match by {
        SortBy::Name => ("name", "name"),
        SortBy::Modified => ("modified", "date (newest changes)"),
        SortBy::Created => ("created", "date created"),
        SortBy::Size => ("size", "size"),
        SortBy::Kind => ("kind", "kind"),
    };
    osa_argv(SORT_OSA, &[&s(&dir), key]).map_err(|e| mac::osa_error(e, "Finder"))?;
    journal::record("sort view", &format!("Sorted {} by {label} in Finder", pretty(&dir)), Value::Null)?;
    done(format!("Opened {} in Finder, sorted by {label}. To change it later, use View › Sort By (or click a column title in list view).", pretty(&dir)), "Finder: arrangement / sort column")
}

const SHARED_JXA: &str = "function run(argv) {
  ObjC.import('Foundation');
  var keys = ['NSURLUbiquitousItemIsSharedKey', 'NSURLUbiquitousSharedItemCurrentUserRoleKey', 'NSURLIsDirectoryKey'];
  var root = $.NSURL.fileURLWithPath(argv[0]);
  var en = $.NSFileManager.defaultManager.enumeratorAtURLIncludingPropertiesForKeysOptionsErrorHandler(root, $(keys), 6, null);
  var out = [], n = 0, x;
  while (n < 20000) {
    x = en.nextObject;
    if (!x || x.isNil()) break;
    n++;
    var d = ObjC.deepUnwrap(x.resourceValuesForKeysError($(keys), null)) || {};
    if (d.NSURLUbiquitousItemIsSharedKey) {
      var role = String(d.NSURLUbiquitousSharedItemCurrentUserRoleKey || '');
      out.push((role.indexOf('Owner') >= 0 ? 'owner' : 'participant') + '\\t' + ObjC.unwrap(x.path));
      if (d.NSURLIsDirectoryKey) en.skipDescendants;
    }
  }
  return out.join('\\n');
}";

fn shared_with_me() -> Result<Outcome, String> {
    let drive = home().join("Library/Mobile Documents/com~apple~CloudDocs");
    if !drive.is_dir() {
        return done("iCloud Drive isn't turned on for this Mac, so there are no shared iCloud files here. Say “open iCloud settings” to turn it on.", "no CloudDocs folder");
    }
    let out = long("/usr/bin/osascript", &["-l", "JavaScript", "-e", SHARED_JXA, &s(&drive)], 60, None).and_then(ok)?;
    let (mut mine, mut theirs) = (Vec::new(), Vec::new());
    for l in out.lines() {
        if let Some((role, p)) = l.split_once('\t') {
            let shown = Path::new(p).strip_prefix(&drive).map(|x| x.display().to_string()).unwrap_or_else(|_| p.to_string());
            if role == "owner" { mine.push(shown) } else { theirs.push(shown) }
        }
    }
    if mine.is_empty() && theirs.is_empty() {
        return done("Nothing in your iCloud Drive is shared right now. Files that others share with you appear in iCloud Drive (and in Finder's sidebar under Shared) once you accept the invitation.", "NSURLUbiquitousItemIsSharedKey scan");
    }
    let mut lines = Vec::new();
    if !theirs.is_empty() {
        lines.push(format!("Shared with you by others ({}):", theirs.len()));
        lines.extend(theirs.iter().take(40).map(|p| format!("  {p}")));
    }
    if !mine.is_empty() {
        lines.push(format!("Things you share with others ({}):", mine.len()));
        lines.extend(mine.iter().take(40).map(|p| format!("  {p}")));
    }
    let icloud = home().join("Library/Mobile Documents/com~apple~CloudDocs");
    if icloud.is_dir() && mac::windows_allowed() && mac::open_path(&icloud, false).is_ok() {
        lines.push("All of these are in iCloud Drive, which is open in Finder.".into());
    } else {
        lines.push("All of these are in iCloud Drive. Say “open icloud” to open it in Finder.".into());
    }
    done(lines.join("\n"), "NSURLUbiquitousItemIsSharedKey scan of iCloud Drive")
}

// ---------------------------------------------------------------------------
// 2. Storage
// ---------------------------------------------------------------------------

fn overview() -> Result<Outcome, String> {
    let (total, free, now_free) = disk().ok_or("I couldn't read the disk size.")?;
    note_baseline(false);
    let used = total.saturating_sub(free);
    let pct = if total > 0 { used * 100 / total } else { 0 };
    let mut lines = vec![format!("Your Mac's disk: {} free of {} ({}% used).", size(free), size(total), pct)];
    if free > now_free + 1_000_000_000 {
        lines.push(format!("{} of that is “purgeable”: space macOS frees automatically (old caches, local backups) when something needs it.", size(free - now_free)));
    }
    lines.push(
        match free {
            f if f < 10_000_000_000 => "That's very low: your Mac may slow down and updates can fail. Say “what's taking up my storage” to find what to remove.",
            f if f < 30_000_000_000 => "That's getting low. Say “what's taking up my storage” to see what uses space.",
            _ => "That's plenty of room.",
        }
        .to_string(),
    );
    done(lines.join("\n"), "NSURL volume capacity keys for / (df fallback)")
}

fn label_for(p: &Path) -> (String, Option<&'static str>) {
    let h = home();
    let lib = h.join("Library");
    let rel = |x: &str| p == lib.join(x);
    if rel("Caches") {
        ("App caches (Library/Caches)".into(), Some("how big are my caches"))
    } else if rel("Containers") {
        ("App data (Library/Containers)".into(), None)
    } else if rel("Group Containers") {
        ("Shared app data (Library/Group Containers)".into(), None)
    } else if rel("Application Support") {
        ("App support files, incl. iPhone backups (Library/Application Support)".into(), Some("are old iPhone backups using space"))
    } else if rel("Developer") {
        ("Xcode and developer tools (Library/Developer)".into(), Some("how big is Xcode junk"))
    } else if rel("Mail") {
        ("Mail (Library/Mail)".into(), Some("how much space does Mail use"))
    } else if rel("Messages") {
        ("Messages and attachments (Library/Messages)".into(), Some("are Messages photos using space"))
    } else if rel("Mobile Documents") {
        ("iCloud Drive, downloaded copies (Library/Mobile Documents)".into(), Some("is this file on my Mac or in iCloud"))
    } else if rel("CloudStorage") {
        ("Dropbox / Google Drive / OneDrive (Library/CloudStorage)".into(), None)
    } else if p == Path::new("/Applications") {
        ("Apps (/Applications)".into(), None)
    } else if p == h.join("Downloads") {
        ("Downloads".into(), Some("downloads older than 6 months"))
    } else if p == h.join("Pictures") {
        ("Pictures (incl. Photos library)".into(), Some("how big is my Photos library"))
    } else if p == h.join("Movies") {
        ("Movies".into(), Some("find big videos I can delete"))
    } else if p == h.join(".Trash") {
        ("Trash".into(), Some("empty the trash"))
    } else if p.parent() == Some(h.as_path()) && name_of(p).starts_with('.') {
        (format!("{} (hidden folder: app or developer tool data)", pretty(p)), None)
    } else {
        (pretty(p), None)
    }
}

fn space_hogs() -> Result<Outcome, String> {
    let h = home();
    note_baseline(false);
    let mut roots: Vec<PathBuf> = children(&h, true).into_iter().filter(|p| p != &h.join("Library") && name_of(p) != ".Trash" && p.is_dir()).collect();
    roots.extend(children(&h.join("Library"), false));
    roots.push(PathBuf::from("/Applications"));
    let (tallies, _) = measure(&roots, SCAN_SECS, 0);
    let partial = tallies.iter().any(|t| t.partial);
    let blocked: Vec<&PathBuf> = roots.iter().zip(&tallies).filter(|(_, t)| t.blocked).map(|(p, _)| p).collect();
    let mut rows: Vec<(String, u64, Option<&str>)> = Vec::new();
    let mut other_lib = 0u64;
    for (p, t) in roots.iter().zip(&tallies) {
        let (label, hint) = label_for(p);
        if p.starts_with(h.join("Library")) && hint.is_none() && t.bytes < 2_000_000_000 && !label.contains("Containers") {
            other_lib += t.bytes;
        } else {
            rows.push((label, t.bytes, hint));
        }
    }
    if other_lib > 0 {
        rows.push(("Other app settings and data (Library)".into(), other_lib, None));
    }
    rows.sort_by(|a, b| b.1.cmp(&a.1));
    let counted: u64 = rows.iter().map(|r| r.1).sum();
    let mut lines = Vec::new();
    if let Some((total, free, _)) = disk() {
        lines.push(format!("Disk: {} free of {}. Your files and apps below add up to {}{}:", size(free), size(total), if partial { "at least " } else { "" }, size(counted)));
    }
    for (label, bytes, hint) in rows.iter().filter(|r| r.1 >= 100 * MB).take(14) {
        lines.push(format!("  {:>9}  {label}{}", size(*bytes), hint.map(|h| format!("   → say “{h}”")).unwrap_or_default()));
    }
    lines.push("The rest of the used space is macOS itself and “System Data” (system files, local Time Machine backups, virtual memory). Say “list local backups using space” to check the backups.".into());
    if !blocked.is_empty() {
        lines.push(format!("macOS kept me out of {} protected folders (like Mail, Messages and Safari data). To include them, turn on OSBox in System Settings › Privacy & Security › Full Disk Access.", blocked.len()));
    }
    if partial {
        lines.push("You have a lot of files, so I stopped counting after 40 seconds; real sizes may be larger.".into());
    }
    lines.push("Say “show my biggest files” for single large files.".into());
    // Nearly full: Apple's own Storage page has one-click recommendations.
    if disk_used_fraction().is_some_and(|f| f >= 0.85) && mac::show_settings("com.apple.settings.Storage") {
        lines.push("Your disk is nearly full, so I opened System Settings › General › Storage: its Recommendations (like emptying the Trash automatically) can free space with one click.".into());
    }
    done(lines.join("\n"), format!("measured {} folders (allocated blocks)", roots.len()))
}

fn biggest_files() -> Result<Outcome, String> {
    let h = home();
    let roots: Vec<PathBuf> = children(&h, true).into_iter().filter(|p| name_of(p) != ".Trash").collect();
    let (tallies, big) = measure(&roots, SCAN_SECS, 50 * MB);
    let partial = tallies.iter().any(|t| t.partial);
    if big.is_empty() {
        return done("You have no single files bigger than 50 MB in your home folder.", "scan >= 50 MB");
    }
    let rows: Vec<(PathBuf, u64, u64)> = big.iter().take(25).map(|(b, p)| (p.clone(), *b, fs::symlink_metadata(p).map(|m| mtime(&m)).unwrap_or(0))).collect();
    let shown = files::show_query_in_finder(&[h.clone()], "kMDItemFSSize >= 50000000", "Files over 50 MB").is_ok();
    let mut lines = vec![format!("Your {} biggest files (of {} over 50 MB){}:", rows.len(), big.len(), if shown { "; files over 50 MB are also open in a Finder window (click the Size column to sort; Finder doesn't show app data in Library)" } else { "" })];
    lines.extend(listing(&rows, None));
    let in_lib = rows.iter().filter(|(p, _, _)| p.starts_with(h.join("Library")) || p.strip_prefix(&h).is_ok_and(|r| r.to_string_lossy().starts_with('.'))).count();
    if in_lib > 0 {
        lines.push(format!("{in_lib} of these are app or tool data (inside Library or a hidden folder starting with a dot): don't delete those by hand; remove them from the app that made them (for example, delete a model inside Ollama)."));
    }
    if partial {
        lines.push("I stopped after 40 seconds; there may be more.".into());
    }
    lines.push("To delete one, say “delete <full path>” or select it in Finder and say “delete these files”. It goes to the Trash first.".into());
    done(lines.join("\n"), "scan of home for files >= 50 MB")
}

fn big_videos(ctx: &Context) -> Result<Outcome, String> {
    let query = "kMDItemContentTypeTree == \"public.movie\" && kMDItemFSSize > 100000000";
    let found = long("/usr/bin/mdfind", &["-onlyin", &s(&home()), query], 30, None).and_then(ok).unwrap_or_default();
    let mut rows = with_meta(found.lines().map(PathBuf::from).filter(|p| !p.to_string_lossy().contains(".photoslibrary/")).take(1000));
    if rows.is_empty() {
        // Spotlight may be off: walk the folders directly.
        return files::find(&FileQuery { kind: kind_for("videos"), place: Place::Path(home()), name: None, sort: Sort::Largest, limit: 20, days: None, min_bytes: 100 * MB }, ctx)
            .map(|o| add_note(o, "To delete some, select them in Finder and say “delete these files” (they go to the Trash first)."));
    }
    rows.sort_by(|a, b| b.1.cmp(&a.1));
    let total: u64 = rows.iter().map(|r| r.1).sum();
    let shown = files::show_query_in_finder(&[home()], query, "Videos over 100 MB").is_ok();
    let mut lines = vec![format!("{} videos over 100 MB use {} (biggest first){}:", rows.len(), size(total), if shown { "; they're also open in a Finder window (click the Size column to sort)" } else { "" })];
    lines.extend(listing(&rows[..rows.len().min(20)], None));
    if rows.iter().any(|r| r.0.starts_with(home().join("Library/CloudStorage"))) {
        lines.push("Videos in Library/CloudStorage belong to Dropbox, Google Drive or OneDrive: deleting them there deletes them from that service too.".into());
    }
    lines.push("Videos inside your Photos library aren't listed: delete those in the Photos app. To delete one of these, select it in Finder and say “delete these files” (it goes to the Trash first).".into());
    done(lines.join("\n"), format!("mdfind {query}"))
}

fn old_downloads(months: u32) -> Result<Outcome, String> {
    let dir = home().join("Downloads");
    let cutoff = now().saturating_sub(months as u64 * 30 * 86400);
    let entries = fs::read_dir(&dir).map_err(|_| permission_advice("your Downloads folder"))?;
    let old: Vec<(PathBuf, u64)> = entries
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            let t = mtime(&m).max(m.ctime().max(0) as u64);
            (t < cutoff).then(|| (e.path(), t))
        })
        .collect();
    if old.is_empty() {
        return done(format!("Nothing in Downloads is older than {months} months."), "read_dir ~/Downloads");
    }
    let paths: Vec<PathBuf> = old.iter().map(|(p, _)| p.clone()).collect();
    let (tallies, _) = measure(&paths, 20, 0);
    let mut rows: Vec<(PathBuf, u64, u64)> = old.iter().zip(&tallies).map(|((p, t), s)| (p.clone(), s.bytes, *t)).collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1));
    let total: u64 = rows.iter().map(|r| r.1).sum();
    let mut lines = vec![format!("{} in Downloads haven't changed in over {months} months, using {} (biggest first):", count_items(rows.len()), size(total))];
    lines.extend(listing(&rows[..rows.len().min(25)], Some(&dir)));
    if rows.len() > 25 {
        lines.push(format!("  …and {} more.", rows.len() - 25));
    }
    // Selected in Downloads, so "delete these files" works on them straight away.
    if mac::reveal(&paths) {
        lines.push("They're selected in your Downloads window. To remove them, say “delete these files” (they go to the Trash), or Command-click to keep some out first.".into());
    } else {
        lines.push("To remove some, select them in Finder and say “delete these files” (they go to the Trash).".into());
    }
    done(lines.join("\n"), format!("~/Downloads items older than {months} months"))
}

fn old_installers() -> Result<Outcome, String> {
    let found = installers();
    if found.is_empty() {
        return done("No old app installers (.dmg or .pkg files) in Downloads, Desktop or Documents.", "installer scan");
    }
    let (tallies, _) = measure(&found, 20, 0);
    let mut rows: Vec<(PathBuf, u64, u64)> = found.iter().zip(&tallies).map(|(p, t)| (p.clone(), t.bytes, fs::symlink_metadata(p).map(|m| mtime(&m)).unwrap_or(0))).collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1));
    let total: u64 = rows.iter().map(|r| r.1).sum();
    let mut lines = vec![format!("{} use {}. Once an app is installed, its installer isn't needed:", if rows.len() == 1 { "1 app installer".to_string() } else { format!("{} app installers", rows.len()) }, size(total))];
    lines.extend(listing(&rows[..rows.len().min(30)], None));
    let places: Vec<PathBuf> = ["Downloads", "Desktop", "Documents"].iter().map(|d| home().join(d)).collect();
    if files::show_query_in_finder(&places, "(kMDItemFSName == \"*.dmg\"c || kMDItemFSName == \"*.pkg\"c || kMDItemFSName == \"*.iso\"c || kMDItemFSName == \"*.xip\"c)", "App installers").is_ok() {
        lines.push("They're also open in a Finder window.".into());
    }
    lines.push("Say “move old installers to the trash” to remove them all (you'll see the list first).".into());
    done(lines.join("\n"), "dmg/pkg/iso/xip in Downloads, Desktop, Documents; Install macOS apps")
}

fn space_freed() -> Result<Outcome, String> {
    let Some((_, free, _)) = disk() else { return Err("I couldn't read the disk size.".into()) };
    let Some((when_t, before)) = read_baseline() else {
        note_baseline(true);
        return done(format!("I've noted your free space now: {}. Clean up, then ask “how much did I free up” again.", size(free)), "baseline recorded");
    };
    let text = if free >= before {
        format!("You've freed {} since {} (free space went from {} to {}).", size(free - before), when(when_t), size(before), size(free))
    } else {
        format!("Free space went down by {} since {} ({} → {}). Files in the Trash still use space until you empty it.", size(before - free), when(when_t), size(before), size(free))
    };
    done(format!("{text}\nSay “how much space do I have” for the full picture."), "compare with stored baseline")
}

fn caches() -> Result<Outcome, String> {
    let dir = home().join("Library/Caches");
    let kids = children(&dir, false);
    let (tallies, _) = measure(&kids, 30, 0);
    let mut rows: Vec<(&PathBuf, u64)> = kids.iter().zip(&tallies).map(|(p, t)| (p, t.bytes)).collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1));
    let total: u64 = rows.iter().map(|r| r.1).sum();
    let mut lines = vec![format!("Your app caches use {} in ~/Library/Caches. Biggest:", size(total))];
    lines.extend(rows.iter().take(12).filter(|r| r.1 > 0).map(|(p, b)| format!("  {:>9}  {}", size(*b), name_of(p))));
    lines.push("Caches are temporary copies apps rebuild by themselves, and macOS trims them when space runs low. Deleting them frees space only until the apps refill them, so OSBox leaves them alone. A huge cache usually belongs to one app: clear it from that app's own settings.".into());
    done(lines.join("\n"), "measured ~/Library/Caches children")
}

fn plist_value(plist: &Path, key: &str) -> Option<String> {
    mac::cmd("/usr/bin/plutil", &["-extract", key, "raw", "-o", "-", &s(plist)]).ok().filter(|v| !v.is_empty())
}

fn phone_backups() -> Result<Outcome, String> {
    let dir = home().join("Library/Application Support/MobileSync/Backup");
    if !dir.exists() {
        return done("There are no iPhone or iPad backups on this Mac.", "no MobileSync/Backup");
    }
    let Ok(entries) = fs::read_dir(&dir) else {
        return done(format!("{}\nOr check without OSBox: connect your iPhone, select it in Finder's sidebar, and click Manage Backups.", permission_advice("iPhone backups")), "permission denied: MobileSync/Backup");
    };
    let backups: Vec<PathBuf> = entries.flatten().filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false)).map(|e| e.path()).collect();
    if backups.is_empty() {
        return done("There are no iPhone or iPad backups on this Mac.", "empty MobileSync/Backup");
    }
    let (tallies, _) = measure(&backups, 40, 0);
    let total: u64 = tallies.iter().map(|t| t.bytes).sum();
    let mut lines = vec![format!("{} iPhone/iPad backups use {}:", backups.len(), size(total))];
    for (p, t) in backups.iter().zip(&tallies) {
        let info = p.join("Info.plist");
        let name = plist_value(&info, "Device Name").unwrap_or_else(|| "Unknown device".into());
        let date = plist_value(&info, "Last Backup Date").map(|d| d.split('T').next().unwrap_or("").to_string()).unwrap_or_default();
        lines.push(format!("  {:>9}  {name}{}", size(t.bytes), if date.is_empty() { String::new() } else { format!(", last backed up {date}") }));
    }
    lines.push("To delete an old backup safely: connect any iPhone or open Finder, select the device in the sidebar, click Manage Backups, choose the old one and click Delete Backup. (Or System Settings › General › Storage › iOS Files.)".into());
    done(lines.join("\n"), "measured MobileSync/Backup")
}

fn photos_library() -> Result<Outcome, String> {
    let pics = home().join("Pictures");
    let libs: Vec<PathBuf> = children(&pics, false).into_iter().filter(|p| ext_of(p).as_deref() == Some("photoslibrary")).collect();
    if libs.is_empty() {
        return done("There's no Photos library in your Pictures folder.", "no *.photoslibrary");
    }
    let (tallies, _) = measure(&libs, 40, 0);
    let mut lines = Vec::new();
    for (p, t) in libs.iter().zip(&tallies) {
        lines.push(format!("{} uses {}{}{}.", name_of(p), if t.partial { "at least " } else { "" }, size(t.bytes), if t.denied > 0 { " (some parts are protected and weren't counted)" } else { "" }));
    }
    lines.push("To save space: in Photos › Settings › iCloud, choose “Optimize Mac Storage” (full-size originals stay in iCloud). In Photos, also check Recently Deleted: items there use space for 30 days.".into());
    done(lines.join("\n"), "measured Pictures/*.photoslibrary")
}

fn protected_size(app: &str, roots: &[PathBuf], tip: &str) -> Result<Outcome, String> {
    let existing: Vec<PathBuf> = roots.iter().filter(|p| p.exists()).cloned().collect();
    if existing.is_empty() {
        return done(format!("{app} isn't storing anything on this Mac."), "folders missing");
    }
    let (tallies, _) = measure(&existing, 40, 0);
    if tallies.iter().all(|t| t.blocked) {
        return done(format!("{}\nOr check without OSBox: System Settings › General › Storage lists how much {app} uses.", permission_advice(&format!("{app}'s data"))), "permission denied");
    }
    let total: u64 = tallies.iter().map(|t| t.bytes).sum();
    let partial = tallies.iter().any(|t| t.partial || t.denied > 0 || t.blocked);
    let mut lines = vec![format!("{app} uses {}{} on this Mac.", if partial { "at least " } else { "" }, size(total))];
    if app == "Messages" {
        let att = home().join("Library/Messages/Attachments");
        if att.exists() {
            let a = measure(std::slice::from_ref(&att), 30, 0).0.remove(0);
            lines.push(format!("Photos, videos and files people sent you: {}.", size(a.bytes)));
        }
    }
    lines.push(tip.to_string());
    done(lines.join("\n"), format!("measured {}", existing.iter().map(|p| pretty(p)).collect::<Vec<_>>().join(", ")))
}

fn snapshots() -> Result<Vec<String>, String> {
    let out = mac::cmd("/usr/bin/tmutil", &["listlocalsnapshots", "/"])?;
    Ok(parse_snapshots(&out))
}

fn parse_snapshots(out: &str) -> Vec<String> {
    out.lines().map(str::trim).filter(|l| l.starts_with("com.apple.")).map(str::to_string).collect()
}

/// "com.apple.TimeMachine.2026-11-30-101010.local" → "2026-11-30 10:10".
fn snapshot_date(name: &str) -> String {
    let parts: Vec<&str> = name.split('.').collect();
    parts
        .iter()
        .find(|p| p.len() == 17 && p.chars().nth(4) == Some('-'))
        .map(|d| format!("{} {}:{}", &d[..10], &d[11..13], &d[13..15]))
        .unwrap_or_else(|| name.to_string())
}

fn list_snapshots() -> Result<Outcome, String> {
    let snaps = snapshots().map_err(|e| format!("I couldn't list local backups: {e}"))?;
    if snaps.is_empty() {
        return done("There are no local Time Machine snapshots on this Mac, so they aren't using any space.", "tmutil listlocalsnapshots /");
    }
    let mut lines = vec![format!("{} local Time Machine snapshots are kept on this Mac:", snaps.len())];
    lines.extend(snaps.iter().take(30).map(|s| format!("  {}", snapshot_date(s))));
    lines.push("These are temporary copies Time Machine keeps while your backup disk isn't connected; they count as “System Data”. macOS deletes them by itself after 24 hours or when space runs low. To remove them now, say “remove local snapshots” (needs your password).".into());
    done(lines.join("\n"), "tmutil listlocalsnapshots /")
}

fn delete_snapshots() -> Result<Outcome, String> {
    note_baseline(false);
    mac::admin("/usr/bin/tmutil deletelocalsnapshots /", "OSBox wants to remove local Time Machine snapshots to free space.")?;
    let left = snapshots().map(|v| v.len()).unwrap_or(0);
    journal::record("delete snapshots", "Removed local Time Machine snapshots", Value::Null)?;
    done(
        if left == 0 { "Removed all local Time Machine snapshots. Their space is free now (it can take a minute to show).".to_string() } else { format!("Removed snapshots; {left} are still there (one may be in use by a backup running now).") },
        "tmutil deletelocalsnapshots / (admin)",
    )
}

fn xcode_installed() -> bool {
    children(Path::new("/Applications"), false).iter().any(|p| name_of(p).starts_with("Xcode") && ext_of(p).as_deref() == Some("app"))
}

/// Rebuildable developer folders with plain labels.
fn xcode_items() -> Vec<(PathBuf, String)> {
    let d = home().join("Library/Developer");
    vec![
        (d.join("Xcode/DerivedData"), "Build data (DerivedData)".to_string()),
        (d.join("Xcode/iOS DeviceSupport"), "iPhone debugging files (iOS DeviceSupport)".into()),
        (d.join("Xcode/watchOS DeviceSupport"), "Watch debugging files (watchOS DeviceSupport)".into()),
        (d.join("Xcode/tvOS DeviceSupport"), "Apple TV debugging files (tvOS DeviceSupport)".into()),
        (d.join("Xcode/visionOS DeviceSupport"), "Vision Pro debugging files (visionOS DeviceSupport)".into()),
        (d.join("CoreSimulator/Caches"), "Simulator caches".into()),
        (home().join("Library/Caches/com.apple.dt.Xcode"), "Xcode cache".into()),
    ]
}

fn xcode_junk() -> Result<Outcome, String> {
    let items = xcode_items();
    let mut paths: Vec<PathBuf> = items.iter().map(|(p, _)| p.clone()).collect();
    let d = home().join("Library/Developer");
    paths.push(d.join("Xcode/Archives"));
    paths.push(d.join("CoreSimulator/Devices"));
    let (tallies, _) = measure(&paths, 30, 0);
    let total: u64 = tallies.iter().map(|t| t.bytes).sum();
    if total == 0 {
        return done("There's no Xcode or simulator data on this Mac.", "no Library/Developer data");
    }
    let mut lines = vec!["Developer data on this Mac:".to_string()];
    let mut cleanable = 0;
    for (i, (p, t)) in paths.iter().zip(&tallies).enumerate() {
        if t.bytes == 0 {
            continue;
        }
        let label = items.get(i).map(|x| x.1.clone()).unwrap_or_else(|| if p.ends_with("Archives") { "App archives (kept: needed for crash reports)".into() } else { "Simulators (only unavailable ones are removed)".into() });
        if i < items.len() {
            cleanable += t.bytes;
        }
        lines.push(format!("  {:>9}  {label}", size(t.bytes)));
    }
    lines.push(format!("About {} can be safely cleaned. Say “clean Xcode junk” to move it to the Trash (you'll see a preview).", size(cleanable)));
    done(lines.join("\n"), "measured ~/Library/Developer folders")
}

fn clean_xcode() -> Result<Outcome, String> {
    note_baseline(false);
    let mut targets = Vec::new();
    for (p, _) in xcode_items() {
        targets.extend(children(&p, true));
    }
    let (moved, failed) = if targets.is_empty() { (vec![], vec![]) } else { trash_paths(&targets)? };
    let mut lines = vec![format!("Moved {} of Xcode's rebuildable data to the Trash.", count_items(moved.len()))];
    if !moved.is_empty() {
        journal::record("trash", &format!("Moved {} Xcode build folders to the Trash", moved.len()), put_back_undo(&moved))?;
    }
    if xcode_installed() {
        match long("/usr/bin/xcrun", &["simctl", "delete", "unavailable"], 300, None).and_then(ok) {
            Ok(_) => lines.push("Deleted simulators for iOS versions that are no longer installed.".into()),
            Err(e) => lines.push(format!("Couldn't remove unavailable simulators: {}", e.lines().next().unwrap_or(""))),
        }
    }
    if !failed.is_empty() {
        lines.push(format!("{} items couldn't be moved (Xcode may be open; quit it and try again).", failed.len()));
    }
    lines.push("Empty the Trash to actually free the space. Say “put those files back” to undo.".into());
    done(lines.join("\n"), "trash DerivedData/DeviceSupport/caches; xcrun simctl delete unavailable")
}

// ---------------------------------------------------------------------------
// 3. iCloud
// ---------------------------------------------------------------------------

fn desktop_gone() -> Result<Outcome, String> {
    let h = home();
    let drive = h.join("Library/Mobile Documents/com~apple~CloudDocs");
    let synced_desk = mac::read_default("com.apple.finder", "FXICloudDriveDesktop", false).as_deref() == Some("1");
    let synced_docs = mac::read_default("com.apple.finder", "FXICloudDriveDocuments", false).as_deref() == Some("1");
    let desk_items = children(&h.join("Desktop"), false).len();
    let mut lines = Vec::new();
    if synced_desk || synced_docs {
        lines.push("iCloud “Desktop & Documents Folders” is ON: your Desktop and Documents live in iCloud Drive. In Finder they're under iCloud in the sidebar (iCloud Drive › Desktop / Documents). With “Optimize Mac Storage”, older files may be in iCloud only; they download when you open them.".into());
    }
    let leftovers: Vec<PathBuf> = children(&drive, false)
        .into_iter()
        .filter(|p| {
            let n = name_of(p);
            (n.starts_with("Desktop") || n.starts_with("Documents")) && p.is_dir()
        })
        .collect();
    if !leftovers.is_empty() && !(synced_desk || synced_docs) {
        lines.push(format!(
            "Found {} in iCloud Drive: {}. When “Desktop & Documents Folders” is turned off, macOS leaves your files there instead of moving them back. Open iCloud Drive in Finder to get them, or move them back with “move … to desktop”.",
            if leftovers.len() == 1 { "a folder" } else { "folders" },
            leftovers.iter().map(|p| format!("“{}” ({} items)", name_of(p), children(p, false).len())).collect::<Vec<_>>().join(", ")
        ));
        // Show the "missing" files right away.
        if mac::reveal(&leftovers) {
            lines.push("They're selected in iCloud Drive in Finder.".into());
        }
    }
    let hide_icons = mac::read_default("com.apple.WindowManager", "StandardHideDesktopIcons", false).as_deref() == Some("1");
    let create_desktop_off = matches!(mac::read_default("com.apple.finder", "CreateDesktop", false).as_deref(), Some("0" | "false"));
    let stage = mac::read_default("com.apple.WindowManager", "GloballyEnabled", false).as_deref() == Some("1") && mac::read_default("com.apple.WindowManager", "HideDesktop", false).as_deref() == Some("1");
    if hide_icons || create_desktop_off {
        let opened = mac::show_settings("com.apple.Desktop-Settings.extension");
        lines.push(format!("Your Desktop has {desk_items} items but the Mac is set to hide desktop icons. Turn them back on in System Settings › Desktop & Dock › “Show Items: On Desktop”{}.", if opened { " (now open)" } else { "" }));
    } else if stage {
        lines.push("Stage Manager is on and set to hide desktop items. Click the desktop wallpaper to show them, or change it in System Settings › Desktop & Dock › Stage Manager.".into());
    }
    if let Some(v) = mac::read_default("com.apple.finder", "DesktopViewSettings", false) {
        if v.contains("GroupBy = Kind") || v.contains("GroupBy = Date") || v.contains("GroupBy = Tags") {
            lines.push("Desktop “Stacks” is on, so files are grouped into piles by type. Click a stack to open it, or right-click the desktop › Use Stacks to turn it off.".into());
        }
    }
    if lines.is_empty() {
        lines.push(format!("Your Desktop has {desk_items} items and iCloud isn't moving it. If files are missing, say “what's in the trash”, “what did I just download” or “find files named …” (that searches every folder)."));
    } else {
        lines.push(format!("Right now ~/Desktop shows {desk_items} items."));
    }
    done(lines.join("\n"), "FXICloudDriveDesktop/Documents, iCloud Drive leftovers, desktop icon settings")
}

const CLOUD_JXA: &str = "function run(argv) {
  ObjC.import('Foundation');
  var keys = ['NSURLIsUbiquitousItemKey', 'NSURLUbiquitousItemDownloadingStatusKey', 'NSURLIsDirectoryKey'];
  var fm = $.NSFileManager.defaultManager, mode = argv[0];
  var r = {files: 0, cloud: 0, local: 0, missing: 0, requested: 0, notcloud: 0, sample: []};
  function one(u, d) {
    r.files++;
    if (!d.NSURLIsUbiquitousItemKey) { r.notcloud++; return; }
    r.cloud++;
    var st = String(d.NSURLUbiquitousItemDownloadingStatusKey || '');
    if (st.indexOf('NotDownloaded') >= 0) {
      r.missing++;
      if (r.sample.length < 10) r.sample.push(ObjC.unwrap(u.lastPathComponent));
      if (mode === 'download') { if (fm.startDownloadingUbiquitousItemAtURLError(u, null)) r.requested++; }
    } else { r.local++; }
  }
  function look(u) { return ObjC.deepUnwrap(u.resourceValuesForKeysError($(keys), null)) || {}; }
  for (var i = 1; i < argv.length; i++) {
    var u = $.NSURL.fileURLWithPath(argv[i]), d = look(u);
    if (d.NSURLIsDirectoryKey) {
      var en = fm.enumeratorAtURLIncludingPropertiesForKeysOptionsErrorHandler(u, $(keys), 6, null), n = 0, x;
      while (n < 20000) {
        x = en.nextObject;
        if (!x || x.isNil()) break;
        n++;
        var e = look(x);
        if (!e.NSURLIsDirectoryKey) one(x, e);
      }
    } else { one(u, d); }
  }
  return JSON.stringify(r);
}";

fn cloud_scan(paths: &[PathBuf], download: bool) -> Result<Value, String> {
    let mut args = vec![if download { "download".to_string() } else { "status".into() }];
    args.extend(paths.iter().map(|p| s(p)));
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut all = vec!["-l", "JavaScript", "-e", CLOUD_JXA];
    all.extend(refs);
    let out = long("/usr/bin/osascript", &all, 120, None).and_then(ok)?;
    serde_json::from_str(&out).map_err(|e| format!("Unexpected answer from macOS: {e}"))
}

fn cloud_status(t: &Target, ctx: &Context) -> Result<Outcome, String> {
    let paths = resolve(t, ctx)?;
    let r = cloud_scan(&paths, false)?;
    let n = |k: &str| r[k].as_u64().unwrap_or(0);
    let what = if paths.len() == 1 { format!("“{}”", name_of(&paths[0])) } else { count_items(paths.len()) };
    let text = if n("cloud") == 0 {
        format!("{what} {} on this Mac only; {} not in iCloud Drive.", if paths.len() == 1 && n("files") <= 1 { "is" } else { "are" }, if n("files") <= 1 { "it's" } else { "they're" })
    } else if n("missing") == 0 {
        format!("{what}: all {} files are downloaded on this Mac and also kept in iCloud.", n("cloud"))
    } else {
        let sample: Vec<String> = r["sample"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
        format!(
            "{what}: {} of {} files are in iCloud only (not on this Mac right now){}. They download when you open them (needs internet). Say “keep this folder on my Mac” to download them now.",
            n("missing"),
            n("cloud"),
            if sample.is_empty() { String::new() } else { format!(", e.g. {}", sample.join(", ")) }
        )
    };
    done(text, "NSURLUbiquitousItemDownloadingStatusKey")
}

fn keep_local(t: &Target, ctx: &Context) -> Result<Outcome, String> {
    let paths = resolve(t, ctx)?;
    let r = cloud_scan(&paths, true)?;
    let n = |k: &str| r[k].as_u64().unwrap_or(0);
    let text = if n("cloud") == 0 {
        "Those files aren't in iCloud Drive, so they're already only on this Mac.".to_string()
    } else if n("missing") == 0 {
        format!("All {} files are already downloaded on this Mac.", n("cloud"))
    } else {
        format!("Started downloading {} files from iCloud (needs internet; big files take a while). On macOS 15 or later, right-click the folder in Finder › Keep Downloaded so “Optimize Mac Storage” never removes them again.", n("requested"))
    };
    done(text, "NSFileManager startDownloadingUbiquitousItemAtURL")
}

// ---------------------------------------------------------------------------
// 15. Spotlight
// ---------------------------------------------------------------------------

/// Plain-language line for one volume's `mdutil -s` output.
fn describe_mdutil(out: &str) -> &'static str {
    let l = out.to_lowercase();
    if l.contains("indexing enabled") {
        "search indexing is on"
    } else if l.contains("indexing disabled") {
        "search indexing is OFF"
    } else if l.contains("indexing and searching disabled") || l.contains("search disabled") {
        "search is turned off"
    } else if l.contains("error") || l.contains("unknown") {
        "search index status unknown (may need a rebuild)"
    } else {
        "search status unclear"
    }
}

fn spotlight_status() -> Result<Outcome, String> {
    let main = mac::cmd("/usr/bin/mdutil", &["-s", "/System/Volumes/Data"]).or_else(|_| mac::cmd("/usr/bin/mdutil", &["-s", "/"])).unwrap_or_else(|e| e);
    let state = describe_mdutil(&main);
    let mut lines = vec![format!("Your Mac's disk: {state}.")];
    for v in external_volumes() {
        let o = mac::cmd("/usr/bin/mdutil", &["-s", &s(&v)]).unwrap_or_else(|e| e);
        lines.push(format!("Drive “{}”: {}.", name_of(&v), describe_mdutil(&o)));
    }
    if state == "search indexing is on" {
        lines.push("Spotlight is running. If it still misses files you know exist, say “fix Spotlight” to rebuild the index (needs your password; results are incomplete for an hour or so while it rebuilds). Also check System Settings › Spotlight › Search Privacy: folders listed there are never searched. Meanwhile “find files named …” searches folders directly.".into());
    } else {
        lines.push("Say “fix Spotlight” to turn it back on and rebuild the index (needs your password).".into());
    }
    done(lines.join("\n"), format!("mdutil -s: {}", main.replace('\n', " ")))
}

fn rebuild_index() -> Result<Outcome, String> {
    mac::admin("/usr/bin/mdutil -i on / && /usr/bin/mdutil -E /", "OSBox wants to rebuild the Spotlight search index.")?;
    journal::record("spotlight", "Rebuilt the Spotlight search index", Value::Null)?;
    let st = mac::cmd("/usr/bin/mdutil", &["-s", "/"]).unwrap_or_default();
    done(format!("Spotlight is rebuilding its index ({}). Searches will be incomplete for a while (often an hour or more, longer with many files). You can keep using your Mac.", describe_mdutil(&st)), "mdutil -i on / ; mdutil -E / (admin)")
}

fn index_drive(name: Option<&str>) -> Result<Outcome, String> {
    let vol = pick_volume(name)?;
    let p = s(&vol);
    mac::admin(&format!("/usr/bin/mdutil -i on {}", crate::native::quote(&p)), "OSBox wants to turn on Spotlight search for a drive.")?;
    let st = mac::cmd("/usr/bin/mdutil", &["-s", &p]).unwrap_or_else(|e| e);
    let text = format!("Turned on Spotlight search for “{}”", name_of(&vol));
    journal::record("spotlight", &text, super::undo_steps(&[&["/usr/bin/mdutil", "-i", "off", &p]], true, "Spotlight no longer searches that drive."))?;
    done(format!("{text} ({}). Its files show up in searches once indexing finishes. Say “undo” to turn it off.", describe_mdutil(&st)), format!("mdutil -i on {p} (admin)"))
}

fn exclude_from_search(t: Option<&Target>, ctx: &Context) -> Result<Outcome, String> {
    let folder = match t {
        Some(t) => resolve(t, ctx)?.into_iter().next(),
        None => None,
    };
    mac::open_settings("com.apple.Spotlight-Settings.extension", "Spotlight")?;
    if let Some(f) = &folder {
        let _ = mac::cmd("/usr/bin/open", &["-R", &s(f)]);
    }
    done(
        format!(
            "Opened System Settings › Spotlight. Click “Search Privacy…”, then the + button and choose {} (or drag it into the list). macOS doesn't let apps change this list themselves.",
            folder.as_ref().map(|f| format!("“{}”{}", name_of(f), " — it's shown in Finder now"))
                .unwrap_or_else(|| "the folder".into())
        ),
        "open Spotlight settings",
    )
}

// ---------------------------------------------------------------------------
// Tests (pure parsing and routing; nothing here touches the Mac)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_key_passphrase_goes_through_a_private_terminal() {
        let dir = std::env::temp_dir().join(format!("osbox-keytest-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        mac::run_with_tty("/usr/bin/ssh-keygen", &["-q", "-t", "ed25519", "-C", "t@mac", "-f", "k"], &dir, "long pass phrase", "passphrase", 2, 60).unwrap();
        let check = |pw: &str| Command::new("/usr/bin/ssh-keygen").args(["-y", "-P", pw, "-f", "k"]).current_dir(&dir).output().unwrap().status.success();
        assert!(check("long pass phrase"));
        assert!(!check(""));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn zip_password_goes_through_a_private_terminal() {
        let dir = std::env::temp_dir().join(format!("osbox-ziptest-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("note.txt"), "secret text").unwrap();
        mac::run_with_tty("/usr/bin/zip", &["-q", "-e", "out.zip", "./note.txt"], &dir, "pa ss\"wörd", "password", 2, 60).unwrap();
        let check = |pw: &str| Command::new("/usr/bin/unzip").args(["-P", pw, "-t", "out.zip"]).current_dir(&dir).output().unwrap().status.success();
        assert!(check("pa ss\"wörd"));
        assert!(!check("wrong"));
        let _ = fs::remove_dir_all(&dir);
    }
    use crate::actions::{Act as A, Routed};

    fn r(s: &str) -> Option<Action> {
        route(&router::normalize(s))
    }
    fn is(s: &str, f: impl Fn(&Action) -> bool) {
        let got = r(s);
        assert!(got.as_ref().is_some_and(&f), "{s:?} routed to {got:?}");
    }
    fn full(s: &str) -> Option<Routed> {
        router::route(s)
    }

    #[test]
    fn files_routes() {
        is("documents mentioning Acme", |a| matches!(a, Action::FindText { text, kind: Some(_), .. } if text == "Acme"));
        is("find files that mention \"project falcon\" in my downloads", |a| matches!(a, Action::FindText { text, place: Some(_), .. } if text == "project falcon"));
        is("what did I just download", |a| *a == Action::RecentDownloads);
        is("where did my download go?", |a| *a == Action::RecentDownloads);
        is("where's my screenshot", |a| *a == Action::Screenshots);
        is("show my latest screenshot", |a| *a == Action::Screenshots);
        is("what was I working on", |a| *a == Action::RecentlyUsed);
        is("show recently used files", |a| *a == Action::RecentlyUsed);
        is("open report.pdf", |a| matches!(a, Action::OpenFile(Target::Names(n)) if n == &vec!["report.pdf".to_string()]));
        is("view report.pdf", |a| matches!(a, Action::OpenFile(Target::Names(n)) if n == &vec!["report.pdf".to_string()]));
        is("open SOUTHERN TIER.pdf", |a| matches!(a, Action::OpenFile(Target::Names(n)) if n == &vec!["SOUTHERN TIER.pdf".to_string()]));
        is("view a pdf file", |a| matches!(a, Action::OpenRecent { kind: Some(_), place: None, selected: false }));
        is("view this pdf", |a| matches!(a, Action::OpenRecent { kind: Some(_), selected: true, .. }));
        is("open the newest pdf in downloads", |a| matches!(a, Action::OpenRecent { kind: Some(_), place: Some(_), .. }));
        is("open \"Tax Return 2025.pdf\"", |a| matches!(a, Action::OpenFile(Target::Names(_))));
        is("show me where this file is", |a| *a == Action::Reveal(Target::Selection));
        is("where is invoice.pdf", |a| matches!(a, Action::Reveal(Target::Names(_))));
        is("preview this file", |a| *a == Action::Preview(Target::Selection));
        is("quick look at notes.txt", |a| matches!(a, Action::Preview(Target::Names(_))));
        is("when was this file created", |a| *a == Action::Info(Target::Selection));
        is("get info about budget.xlsx", |a| matches!(a, Action::Info(Target::Names(_))));
        is("how big is this folder", |a| *a == Action::FolderSize(Target::Folder(Place::Here)));
        is("how big is my downloads folder", |a| matches!(a, Action::FolderSize(Target::Folder(Place::Path(p))) if p.ends_with("Downloads")));
        // "these PDFs" is the Finder selection; a named folder means all of them there.
        is("move these PDFs to Documents", |a| matches!(a, Action::Move { what: Target::Selection, to: Dest::Place(Place::Path(p)) } if p.ends_with("Documents")));
        is("move the PDFs in this folder to Documents", |a| matches!(a, Action::Move { what: Target::Kind(k, Place::Here), .. } if k.exts == vec!["pdf"]));
        is("delete the txt files in this folder", |a| matches!(a, Action::Trash(Target::Kind(k, Place::Here)) if k.exts == vec!["txt"]));
        is("move the selected files to my desktop", |a| matches!(a, Action::Move { what: Target::Selection, .. }));
        is("copy this folder to my USB drive", |a| matches!(a, Action::Copy { what: Target::Folder(Place::Here), to: Dest::Drive(None) }));
        is("copy these files to the drive called KINGSTON", |a| matches!(a, Action::Copy { to: Dest::Drive(Some(n)), .. } if n == "KINGSTON"));
        is("rename photos to Holiday-1, 2, 3", |a| matches!(a, Action::Rename { to, .. } if to == "Holiday"));
        is("rename report.pdf to final.pdf", |a| matches!(a, Action::Rename { what: Target::Names(_), to } if to == "final.pdf"));
        is("make a folder called Taxes 2026", |a| matches!(a, Action::NewFolder { name, place: Place::Here } if name == "Taxes 2026"));
        is("create a new folder named Invoices on my desktop", |a| matches!(a, Action::NewFolder { name, place: Place::Path(p) } if name == "Invoices" && p.ends_with("Desktop")));
        is("delete these files", |a| *a == Action::Trash(Target::Selection));
        is("move old.docx to the trash", |a| matches!(a, Action::Trash(Target::Names(_))));
        is("delete old installers", |a| *a == Action::Trash(Target::Installers));
        is("put those files back", |a| *a == Action::PutBack);
        is("undo the move", |a| *a == Action::PutBack);
        is("always show file extensions", |a| *a == Action::ShowExtensions(true));
        is("hide file extensions", |a| *a == Action::ShowExtensions(false));
        is("show hidden files", |a| *a == Action::ShowHidden(true));
        is("stop showing hidden files", |a| *a == Action::ShowHidden(false));
        is("open my Library folder", |a| *a == Action::OpenLibrary);
        is("what's in the Trash", |a| *a == Action::TrashContents);
        is("list the trash contents", |a| *a == Action::TrashContents);
        is("get my file back from the Trash", |a| *a == Action::RestoreFromTrash);
        is("restore a file from the trash", |a| *a == Action::RestoreFromTrash);
        is("zip this folder to send", |a| *a == Action::Zip(Target::Folder(Place::Here)));
        is("compress these files", |a| *a == Action::Zip(Target::Selection));
        is("unzip archive.zip", |a| matches!(a, Action::Unzip(Target::Names(_))));
        is("extract this zip", |a| *a == Action::Unzip(Target::Selection));
        is("convert HEIC to JPG", |a| matches!(a, Action::ConvertImages { what: Target::Kind(k, Place::Here), format } if format == "jpeg" && k.exts.contains(&"heic".to_string())));
        is("convert these photos to png", |a| matches!(a, Action::ConvertImages { format, .. } if format == "png"));
        is("make these photos smaller for email", |a| matches!(a, Action::ResizeImages { pixels: 1600, .. }));
        is("resize the images in downloads to 1200 pixels", |a| matches!(a, Action::ResizeImages { pixels: 1200, what: Target::Kind(..) }));
        is("sort my downloads into folders by type", |a| *a == Action::OrganizeDownloads);
        is("organize my downloads", |a| *a == Action::OrganizeDownloads);
        is("tidy my desktop", |a| *a == Action::TidyDesktop);
        is("clean up my desktop", |a| *a == Action::TidyDesktop);
        is("find duplicate photos", |a| matches!(a, Action::Duplicates { kind: Some(_), .. }));
        is("find duplicates in my documents", |a| matches!(a, Action::Duplicates { place: Place::Path(p), kind: None } if p.ends_with("Documents")));
        is("copy the path of this file", |a| *a == Action::CopyPath(Target::Selection));
        is("copy path of ~/Desktop/a.txt", |a| matches!(a, Action::CopyPath(Target::Paths(_))));
        is("are these two files the same", |a| *a == Action::CompareFiles(Target::Selection));
        is("compare a.txt and b.txt", |a| matches!(a, Action::CompareFiles(Target::Names(n)) if n.len() == 2));
        is("what's different between these folders", |a| *a == Action::CompareFolders(Target::Selection));
        is("compare these two folders", |a| *a == Action::CompareFolders(Target::Selection));
        is("check this file's checksum", |a| matches!(a, Action::Checksum { what: Target::Selection, expected: None }));
        is("verify download setup.dmg sha256 3a7bd3e2360a3d29eea436fcfb7e44c735d117c42d1c1835420b6b9942dd4f1b", |a| matches!(a, Action::Checksum { expected: Some(e), what: Target::Names(_) } if e.len() == 64));
        is("lock this folder with a password", |a| *a == Action::LockFolder(Target::Folder(Place::Here)));
        is("password protect these files", |a| *a == Action::LockFolder(Target::Selection));
        is("zip with password", |a| *a == Action::ZipWithPassword(Target::Folder(Place::Here)));
        is("make a password protected zip of this folder", |a| *a == Action::ZipWithPassword(Target::Folder(Place::Here)));
        is("show folder path in Finder", |a| *a == Action::FinderBar { status: false, on: true });
        is("hide the path bar", |a| *a == Action::FinderBar { status: false, on: false });
        is("show the status bar in finder", |a| *a == Action::FinderBar { status: true, on: true });
        is("make Finder open my Home folder", |a| *a == Action::FinderNewWindow("PfHm".into()));
        is("new finder windows should open downloads", |a| *a == Action::FinderNewWindow("PfLo".into()));
        is("always use list view", |a| *a == Action::FinderView("Nlsv".into()));
        is("make finder use column view", |a| *a == Action::FinderView("clmv".into()));
        is("tag these red", |a| *a == Action::Tag { what: Target::Selection, color: Some("Red".into()) });
        is("remove tags from these files", |a| *a == Action::Tag { what: Target::Selection, color: None });
        is("show my red-tagged files", |a| *a == Action::FindTag("Red".into()));
        is("find files tagged blue", |a| *a == Action::FindTag("Blue".into()));
        is("put a shortcut to this folder on my desktop", |a| matches!(a, Action::Alias { what: Target::Folder(Place::Here), place: Place::Path(p) } if p.ends_with("Desktop")));
        is("make an alias of report.pdf", |a| matches!(a, Action::Alias { what: Target::Names(_), .. }));
        is("sort Downloads by date", |a| matches!(a, Action::SortView { place: Place::Path(p), by: SortBy::Modified } if p.ends_with("Downloads")));
        is("sort this folder by size", |a| *a == Action::SortView { place: Place::Here, by: SortBy::Size });
        is("files in my iCloud shared folder", |a| *a == Action::SharedWithMe);
        is("what files are shared with me", |a| *a == Action::SharedWithMe);
    }

    #[test]
    fn storage_routes() {
        is("how much space do I have", |a| *a == Action::Overview);
        is("how much free space is left on my mac", |a| *a == Action::Overview);
        is("what's taking up my storage", |a| *a == Action::SpaceHogs);
        is("my mac is full", |a| *a == Action::SpaceHogs);
        is("show my biggest files", |a| *a == Action::BiggestFiles);
        is("what are the largest files on my mac", |a| *a == Action::BiggestFiles);
        is("find big videos I can delete", |a| *a == Action::BigVideos);
        is("show large movies", |a| *a == Action::BigVideos);
        is("how big is my Trash", |a| *a == Action::TrashSize);
        is("how much space is the trash using", |a| *a == Action::TrashSize);
        is("downloads older than 6 months", |a| *a == Action::OldDownloads(6));
        is("show old downloads from over a year ago", |a| *a == Action::OldDownloads(12));
        is("find old app installers", |a| *a == Action::OldInstallers);
        is("are there leftover dmg files", |a| *a == Action::OldInstallers);
        is("how much did I free up", |a| *a == Action::SpaceFreed);
        is("how much space have I freed", |a| *a == Action::SpaceFreed);
        is("how big are my caches", |a| *a == Action::Caches);
        is("show cache sizes", |a| *a == Action::Caches);
        is("are old iPhone backups using space", |a| *a == Action::PhoneBackups);
        is("how big are my ipad backups", |a| *a == Action::PhoneBackups);
        is("how big is my Photos library", |a| *a == Action::PhotosLibrary);
        is("how much space does the photo library use", |a| *a == Action::PhotosLibrary);
        is("how much space does Mail use", |a| *a == Action::MailSize);
        is("how big are my email attachments", |a| *a == Action::MailSize);
        is("are Messages photos using space", |a| *a == Action::MessagesSize);
        is("how much storage do imessage attachments take", |a| *a == Action::MessagesSize);
        is("list local backups using space", |a| *a == Action::Snapshots);
        is("show time machine snapshots", |a| *a == Action::Snapshots);
        is("remove local snapshots", |a| *a == Action::DeleteSnapshots);
        is("delete time machine snapshots", |a| *a == Action::DeleteSnapshots);
        is("clean Xcode junk", |a| *a == Action::CleanXcode);
        is("delete derived data", |a| *a == Action::CleanXcode);
        is("how big is xcode junk", |a| *a == Action::XcodeJunk);
        is("how much space do simulators use", |a| *a == Action::XcodeJunk);
        is("open storage settings", |a| *a == Action::StorageSettings);
        is("manage storage", |a| *a == Action::StorageSettings);
    }

    #[test]
    fn icloud_and_spotlight_routes() {
        is("my desktop files are gone", |a| *a == Action::DesktopGone);
        is("where did my files go", |a| *a == Action::DesktopGone);
        is("is this file on my Mac or in iCloud", |a| *a == Action::CloudStatus(Target::Selection));
        is("which files in this folder are only in icloud", |a| matches!(a, Action::CloudStatus(_)));
        is("keep this folder on my Mac", |a| *a == Action::KeepLocal(Target::Folder(Place::Here)));
        is("download these files from icloud", |a| *a == Action::KeepLocal(Target::Selection));
        is("open iCloud settings", |a| *a == Action::ICloudSettings);
        is("manage icloud", |a| *a == Action::ICloudSettings);
        is("search isn't finding anything", |a| *a == Action::SpotlightStatus);
        is("is spotlight working", |a| *a == Action::SpotlightStatus);
        is("fix Spotlight", |a| *a == Action::RebuildIndex);
        is("rebuild the search index", |a| *a == Action::RebuildIndex);
        is("search my USB drive too", |a| *a == Action::IndexDrive(None));
        is("turn on spotlight for the drive called Backup", |a| *a == Action::IndexDrive(Some("Backup".into())));
        is("hide this folder from search", |a| *a == Action::ExcludeFromSearch(Some(Target::Folder(Place::Here))));
        is("exclude a folder from spotlight", |a| *a == Action::ExcludeFromSearch(None));
    }

    #[test]
    fn end_to_end_reaches_storage() {
        for s in ["how much space do I have", "tidy my desktop", "fix spotlight", "convert HEIC to JPG", "what's in the trash", "how do I always show file extensions"] {
            match full(s) {
                Some(Routed::Act(A::Storage(_))) => {}
                Some(Routed::Reply(t)) if s.starts_with("how do") => assert!(t.contains("always show file extensions"), "{t}"),
                other => panic!("{s:?} → {other:?}"),
            }
        }
    }

    #[test]
    fn leaves_p1_and_other_areas_alone() {
        for s in [
            "increase sound", "mute", "brightness to 50%", "turn wifi off", "is wifi on", "turn on low power mode",
            "find pdf files in this folder", "find files named invoice", "show me files in this folder", "open downloads",
            "find the 5 largest videos in downloads", "find files over 100 mb in my documents", "files I changed yesterday",
            "find photos from this week on my desktop", "what is my ip", "public ip", "empty trash", "empty the trash", "open safari",
            "help", "undo", "what did you change", "git status", "show my changes", "save my work", "what does this command do: rm -rf x",
            "turn on dark mode", "why is my mac slow", "eject my usb drive", "take a screenshot", "uninstall zoom", "convert this docx to pdf",
            "connect to wifi", "set my keyboard shortcut", "quit chrome", "clear safari cache", "open terminal here", "make a git branch called x",
            "show battery health", "move the window to the left", "copy this text",
        ] {
            assert!(r(s).is_none(), "{s:?} was claimed as {:?}", r(s));
        }
        assert!(matches!(full("empty the trash"), Some(Routed::Act(A::EmptyTrash))));
        assert!(matches!(full("find files named invoice"), Some(Routed::Act(A::FindFiles(_)))));
        assert!(matches!(full("open downloads"), Some(Routed::Act(A::OpenFolder(_)))));
    }

    #[test]
    fn parsing_helpers() {
        assert_eq!(split_to("move these PDFs to Documents"), Some(("move these PDFs".into(), "Documents".into())));
        assert_eq!(split_to("rename a to b"), Some(("rename a".into(), "b".into())));
        assert_eq!(split_to("zip it"), None);
        assert_eq!(series_base("Holiday-1, 2, 3"), "Holiday");
        assert_eq!(series_base("final.pdf"), "final.pdf");
        assert_eq!(series_base("Trip 2026"), "Trip 2026");
        assert!(looks_like_file("report.pdf") && looks_like_file("My Notes.txt"));
        assert!(!looks_like_file("1.5") && !looks_like_file("apple.com") && !looks_like_file("ada@x.io") && !looks_like_file("1.5gb") && !looks_like_file("file."));
        assert_eq!(file_names("compare a.txt and \"b c.txt\""), vec!["b c.txt".to_string()]);
        assert_eq!(file_names("compare a.txt and b.txt?"), vec!["a.txt".to_string(), "b.txt".to_string()]);
        assert_eq!(raw_paths("open \"~/My Files/a b.pdf\" now"), vec![home().join("My Files/a b.pdf")]);
        assert_eq!(raw_paths("open /tmp/x.txt"), vec![PathBuf::from("/tmp/x.txt")]);
        assert_eq!(expected_hash("check 3A7BD3E2360A3D29EEA436FCFB7E44C735D117C42D1C1835420B6B9942DD4F1B"), Some("3a7bd3e2360a3d29eea436fcfb7e44c735d117c42d1c1835420b6b9942dd4f1b".into()));
        assert_eq!(expected_hash("md5 d41d8cd98f00b204e9800998ecf8427e").map(|h| h.len()), Some(32));
        assert_eq!(expected_hash("no hash here 1234"), None);
        assert_eq!(tag_color("grey"), Some("Gray".into()));
        assert_eq!(category("heic"), Some("Images"));
        assert_eq!(category("xlsx"), Some("Documents"));
        assert_eq!(category("dmg"), Some("Installers"));
        assert_eq!(category("exe"), None);
        assert_eq!(image_format(&router::normalize("to JPG")), Some("jpeg".into()));
        assert_eq!(months(&router::normalize("downloads older than 3 months")), 3);
        assert_eq!(months(&router::normalize("downloads older than 2 years")), 24);
    }

    #[test]
    fn formatting_helpers() {
        let taken = |p: &Path| p.ends_with("a.zip") || p.ends_with("a 2.zip");
        assert_eq!(unique(Path::new("/x"), "a", Some("zip"), &taken), PathBuf::from("/x/a 3.zip"));
        assert_eq!(unique(Path::new("/x"), "b", None, &taken), PathBuf::from("/x/b"));
        assert_eq!(parse_iso_date("1970-01-02 00:00:00 +0000"), Some(86400));
        assert_eq!(parse_iso_date("2026-11-30 16:06:00 +0000"), Some(1_796_054_760));
        assert_eq!(parse_mdls_dates("2026-11-30 16:06:00 +0000\0(null)"), vec![Some(1_796_054_760), None]);
        assert_eq!(parse_df("Filesystem 1024-blocks Used Available Capacity\n/dev/disk3s5 1000 400 600 40% /"), Some((1_024_000, 409_600, 614_400)));
        assert_eq!(snapshot_date("com.apple.TimeMachine.2026-11-30-101010.local"), "2026-11-30 10:10");
        assert_eq!(parse_snapshots("Snapshots for disk /:\ncom.apple.TimeMachine.2026-11-30-101010.local\n"), vec!["com.apple.TimeMachine.2026-11-30-101010.local".to_string()]);
        assert_eq!(describe_mdutil("/:\n\tIndexing enabled."), "search indexing is on");
        assert_eq!(describe_mdutil("/Volumes/X:\n\tIndexing disabled."), "search indexing is OFF");
        let diff = "Only in /a/x: new.txt\nFiles /a/f.txt and /b/f.txt differ\nOnly in /b: extra";
        assert_eq!(describe_diff(diff, Path::new("/a"), Path::new("/b")), vec!["  Only in “a”: x/new.txt", "  Different: f.txt", "  Only in “b”: extra"]);
        let plan = rename_plan(&[PathBuf::from("/nonexistent-osbox/b.jpg"), PathBuf::from("/nonexistent-osbox/a.JPG")], "Holiday").unwrap();
        assert_eq!(plan[0].1, PathBuf::from("/nonexistent-osbox/Holiday-1.JPG"));
        assert_eq!(plan[1].1, PathBuf::from("/nonexistent-osbox/Holiday-2.jpg"));
        assert_eq!(rename_plan(&[PathBuf::from("/nonexistent-osbox/r.pdf")], "final").unwrap()[0].1, PathBuf::from("/nonexistent-osbox/final.pdf"));
        assert!(rename_plan(&[PathBuf::from("/nonexistent-osbox/r.pdf")], "a/b").is_err());
        assert!(guard(&[home().join("Downloads")]).is_err());
        assert!(guard(&[home()]).is_err());
        assert!(guard(&[PathBuf::from("/System/Library/x")]).is_err());
        assert!(guard(&[home().join("Downloads/a.pdf")]).is_ok());
        let undo = move_back_undo(&[(PathBuf::from("/old/a"), PathBuf::from("/new/a"))], &[PathBuf::from("/new")], "ok");
        assert_eq!(undo["kind"], "steps");
        assert_eq!(undo["steps"][0][4], "/new/a");
        assert_eq!(undo["steps"][0][5], "/old/a");
        assert_eq!(undo["steps"][1][4], "/new");
    }

    #[test]
    fn every_action_has_a_phrase() {
        for a in [Action::Overview, Action::PutBack, Action::RebuildIndex, Action::TidyDesktop, Action::FindTag("Red".into())] {
            let phrase = say_it(&a).unwrap();
            assert_eq!(r(&phrase).as_ref(), Some(&a), "{phrase}");
        }
    }
}

/// How full the startup disk is (0.0–1.0), counting space macOS can free as available.
fn disk_used_fraction() -> Option<f64> {
    let path = std::ffi::CString::new("/System/Volumes/Data").ok()?;
    // SAFETY: statvfs fills a zeroed struct for a valid C path.
    let st = unsafe {
        let mut st: libc::statvfs = std::mem::zeroed();
        (libc::statvfs(path.as_ptr(), &mut st) == 0).then_some(st)?
    };
    let total = st.f_blocks as f64 * st.f_frsize as f64;
    let free = st.f_bavail as f64 * st.f_frsize as f64;
    (total > 0.0).then(|| 1.0 - free / total)
}
