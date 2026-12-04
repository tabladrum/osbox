//! Drives, printers, backups and security: ACTIONS.md sections 8, 9, 13 and 14.
//! Interface used by actions/mod.rs: route → start (preview or run) → run.
//!
//! Safety rules for this module:
//! - Erasing a drive always goes through a preview naming the exact drive, its size
//!   and every volume on it. The startup disk, internal disks, disk images and the
//!   Time Machine backup drive are refused, and the drive is checked again after Apply.
//! - Everything else that ends something (print jobs, browsers) shows a preview first.
use super::{
    done, files, journal, mac,
    router::{self, Req},
    undo_steps, Act, Context, Outcome,
};
use crate::process;
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum Action {
    /// "what drives are connected", "my USB isn't showing up"
    ListDrives,
    /// Drive name (None: the only external drive; Some("*"): all of them).
    Eject(Option<String>),
    WhyCantEject(Option<String>),
    WhyReadOnly(Option<String>),
    /// "which format works on Mac and Windows" (explanation only).
    FormatAdvice,
    /// Routed request; `start` turns it into a checked EraseDisk preview.
    FormatForBoth { drive: Option<String>, label: Option<String> },
    /// Built only by the format preview. Runs after Apply and checks the drive again.
    /// `id`: the partition and volume UUIDs seen at preview time, so a look-alike
    /// drive swapped in before Apply is refused.
    EraseDisk { disk: String, media: String, bytes: u64, label: String, scheme: String, id: String },
    CheckDrive(Option<String>),
    MacDiskHealth,
    ListPrinters,
    ClearPrintJobs,
    /// Printer name words (None: the default printer).
    FixPrinter(Option<String>),
    DefaultPrinter(String),
    /// `file`: a path or file name (None: the Finder selection or the newest download).
    /// `kind`: "pdf" or "image" when the request said so.
    PrintFile { file: Option<String>, copies: u8, printer: Option<String>, kind: Option<String> },
    PrinterSettings,
    ScamEscape,
    SecurityCheck,
    WhereFrom(Option<String>),
    BackupStatus,
    BackupNow,
    BackupSettings,
}

/// Help topic: (title, words that select it in "help <topic>", examples).
pub const HELP: (&str, &[&str], &str) = (
    "Drives, printers, backups and security",
    &["drive", "usb", "disk", "eject", "printer", "print", "backup", "time machine", "security", "virus", "scam"],
    "Drives
  what drives are connected · eject my USB · eject all drives
  it says disk in use · why can't I copy to my drive
  which format works on Mac and Windows · format my USB for both
  is my drive OK · is my SSD healthy

Printers
  what printers do I have · cancel all print jobs · fix my printer
  make Canon my default printer · print report.pdf twice · open printer settings

Safety and backups
  a website says I have a virus · is my Mac secure
  where did this download come from
  when was my last backup · back up now · set up backups

Erasing a drive always shows the drive's name and size first and waits for Apply. OSBox never erases your Mac's own disk.",
);

// ---------------------------------------------------------------------------
// Routing
// ---------------------------------------------------------------------------

/// Returns an action only for requests this area clearly owns.
pub fn route(r: &Req) -> Option<Action> {
    route_security(r)
        .or_else(|| route_backup(r))
        .or_else(|| route_printer(r))
        .or_else(|| route_drive(r))
}

fn route_security(r: &Req) -> Option<Action> {
    let threat = r.any(&["virus", "viruses", "infected", "malware", "hacked", "scam", "scammer", "scammers", "trojan", "spyware", "adware"]);
    let web = r.any(&[
        "website", "site", "page", "popup", "pop-up", "popups", "pop-ups", "pop", "browser", "safari", "chrome", "firefox", "edge",
        "says", "said", "saying", "warning", "alert", "call", "phone", "number", "tab", "window", "microsoft", "support", "beeping",
    ]);
    if (threat && web)
        || r.any_ph(&[
            "fake virus", "scam popup", "scam pop-up", "popup won't close", "popup wont close", "pop-up won't close", "pop up won't close",
            "website won't close", "page won't close", "can't close this website", "can't close the website", "can't close this page",
            "browser is locked", "browser locked", "safari is locked", "website is locked",
            "call apple support", "computer is locked", "mac is locked by", "call microsoft", "your computer has been locked", "says to call", "tech support number", "call this number",
        ])
    {
        return Some(Action::ScamEscape);
    }
    if r.any_ph(&["come from", "came from", "downloaded from", "where is this from", "where was this from", "source of this", "where did i get"])
        && !r.any(&["error", "errors", "command", "sound", "noise", "popup", "pop-up", "money", "charge", "email"])
        && (r.any(&["download", "downloaded", "file", "this", "it", "pdf", "app", "document", "installer", "dmg", "zip", "image", "photo"]) || file_slot(&r.raw).is_some())
    {
        return Some(Action::WhereFrom(file_slot(&r.raw)));
    }
    if threat
        || r.any(&["antivirus", "anti-virus", "filevault", "gatekeeper"]) && (router::question(r) || r.any(&["status", "check", "need"]))
        || r.ph("system integrity protection")
        || (r.has("sip") && router::question(r))
        || r.any_ph(&[
            "is my mac secure", "is my mac safe", "is my mac protected", "is my computer secure", "is my computer safe", "is my computer protected",
            "is my laptop secure", "security check", "check security", "check my security", "check my mac's security", "security status",
            "am i protected", "how secure is my mac", "mac secure", "mac protected", "secure enough", "safe from hackers",
        ])
    {
        return Some(Action::SecurityCheck);
    }
    None
}

fn route_backup(r: &Req) -> Option<Action> {
    let topic = r.any(&["backup", "backups", "backed", "timemachine"]) || r.ph("back up") || r.ph("time machine");
    if !topic {
        return None;
    }
    if r.any(&["iphone", "ipad", "phone", "snapshot", "snapshots", "local", "git", "code", "repo", "project", "commit", "icloud", "photos", "github", "database", "settings.json"]) && !r.ph("time machine") {
        return None;
    }
    // A backup disk that won't eject, or files to move off one: the drive itself.
    if r.any(&["eject", "unmount", "move"]) || r.ph("in use") {
        return None;
    }
    if r.any_ph(&[
        "set up backups", "set up backup", "setup backups", "setup backup", "set up time machine", "setup time machine", "time machine settings",
        "backup settings", "backups settings", "open time machine", "turn on time machine", "turn off time machine", "turn on backups",
        "turn off backups", "turn on automatic backups", "enable time machine", "disable time machine", "enable backups", "configure time machine",
        "change backup disk", "backup disk", "backup drive", "choose a backup disk", "start using time machine", "add a backup disk", "add backup disk",
    ]) {
        return Some(Action::BackupSettings);
    }
    if !router::question(r)
        && (r.any_ph(&[
            "back up now", "backup now", "start a backup", "start backup", "start the backup", "start backing up", "run a backup", "run backup",
            "make a backup", "do a backup", "back up my mac", "backup my mac", "back up my computer", "backup my computer", "back up my laptop",
            "back up everything", "back up my files", "backup my files", "run time machine", "start time machine",
        ]) || matches!(r.s.trim(), "back up" | "backup"))
    {
        return Some(Action::BackupNow);
    }
    if matches!(r.s.trim(), "time machine" | "backups" | "my backups") || router::question(r) || r.any(&["last", "latest", "when", "status", "working", "recent", "did", "check", "ever", "running", "progress", "date", "slow"]) {
        return Some(Action::BackupStatus);
    }
    None
}

fn route_printer(r: &Req) -> Option<Action> {
    if r.any_ph(&["send this to the printer", "send this to printer"]) || (r.has("printed") && r.has("copies") && r.has("file")) {
        return Some(Action::PrintFile { file: file_slot(&r.raw), copies: copies(r), printer: print_on(&r.raw), kind: None });
    }
    if r.starts("always print to") {
        let name = r.raw.split_whitespace().skip(3).take_while(|w| !w.eq_ignore_ascii_case("unless")).collect::<Vec<_>>().join(" ");
        let name = name.strip_prefix("the ").unwrap_or(&name).trim();
        if !name.is_empty() {
            return Some(Action::DefaultPrinter(name.into()));
        }
    }
    let printer = r.any(&["printer", "printers", "printing", "airprint"]) || r.any_ph(&["print job", "print jobs", "print queue"]);
    if r.any(&["share", "sharing", "scan", "scanner", "screen", "screenshot"]) && !r.ph("printers scanners") && !r.ph("printers and scanners") && !r.ph("scanner settings") {
        return None;
    }
    if r.any_ph(&[
        "printer settings", "printers settings", "printers scanners", "printers and scanners", "printer preferences", "scanner settings",
        "add a printer", "add printer", "add my printer", "add new printer", "add a new printer", "install printer", "install a printer",
        "install my printer", "set up a printer", "set up my printer", "set up the printer", "setup printer", "setup my printer", "connect a printer",
        "connect my printer", "connect to my printer", "connect to the printer", "printer driver", "printer drivers", "missing driver",
    ]) {
        return Some(Action::PrinterSettings);
    }
    // "remove a printer", "delete old printer" remove the printer itself (Printers settings);
    // "stop using … as default" is about the default printer.
    let jobs_meant = r.any(&["printing", "print", "job", "jobs", "queue"]) || r.any(&["cancel", "clear", "stop", "kill", "flush", "purge", "empty"]);
    if r.any(&["cancel", "clear", "delete", "remove", "stop", "kill", "flush", "purge", "empty"]) && !r.has("default") && (jobs_meant && r.any(&["printing", "print", "printer", "printers"]) || (r.any(&["job", "jobs", "queue"]) && !r.any(&["trash", "automation", "automations", "scheduled", "schedule", "dark", "backup", "sunday", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "daily", "weekly"])))
        || r.has("stuck") && (printer || r.has("print")) && r.any(&["job", "jobs", "queue", "document", "documents", "print"])
    {
        return Some(Action::ClearPrintJobs);
    }
    if printer && r.any(&["remove", "delete", "uninstall"]) {
        return Some(Action::PrinterSettings);
    }
    if r.has("default") && !router::question(r) && r.any(&["make", "set", "use", "change", "switch"]) {
        let hint = name_hint(&r.raw, PRINTER_WORDS);
        let other_app = r.any(&[
            "browser", "app", "apps", "mail", "email", "search", "engine", "web", "chrome", "safari", "firefox", "edge", "brave", "arc", "opera",
            "outlook", "gmail", "google", "bing", "duckduckgo", "vlc", "preview", "pages", "word", "acrobat", "reader", "spotify", "terminal",
            "shell", "zsh", "bash", "editor", "font", "language", "keyboard", "speaker", "speakers", "microphone", "mic", "output", "input", "camera",
            "git", "branch", "branches", "repo", "repos", "repository", "repositories",
        ]);
        if printer || (!other_app && hint.is_some() && r.any_ph(&["my default", "the default", "as default", "as my default", "as the default", "default one"])) {
            // "set default printer" without a name: show the printers to pick from.
            return Some(match hint.filter(|h| !h.trim().is_empty()) {
                Some(h) => Action::DefaultPrinter(h),
                None => Action::ListPrinters,
            });
        }
        return None;
    }
    if printer
        && (r.any(&["fix", "repair", "reset", "readd", "re-add", "reinstall", "reconnect", "troubleshoot", "offline", "unavailable", "paused"])
            || r.any_ph(&[
                "not working", "isn't working", "isnt working", "won't print", "wont print", "doesn't print", "doesnt print", "not printing",
                "stopped working", "doesn't work", "won't work", "will not print", "can't print", "cannot print", "not responding",
            ]))
        || r.any_ph(&["can't print", "cannot print", "won't print anything", "nothing prints", "nothing is printing"])
    {
        return Some(Action::FixPrinter(name_hint(&r.raw, PRINTER_WORDS)));
    }
    if r.starts("print") && !printer && !r.any_ph(&["to pdf", "as pdf", "as a pdf", "into a pdf", "into pdf", "to a pdf"]) && !r.any(&[
        "screen", "screenshot", "path", "directory", "working", "env", "environment", "variable", "variables", "hello", "statement", "function",
        "console", "log", "logs", "test", "python", "javascript", "js", "echo", "out", "stack", "trace", "version", "list", "contents",
    ]) {
        let slot = file_slot(&r.raw);
        if slot.is_some() || r.any(&["file", "pdf", "document", "doc", "page", "photo", "picture", "image", "this", "it", "that", "copy", "copies"]) {
            let kind = if r.has("pdf") {
                Some("pdf".to_string())
            } else if r.any(&["photo", "picture", "image", "photos", "pictures", "images"]) {
                Some("image".to_string())
            } else {
                None
            };
            return Some(Action::PrintFile { file: slot, copies: copies(r), printer: print_on(&r.raw), kind });
        }
        return None;
    }
    // Printer pools, a Windows (SMB) printer, a shared printer kept awake: Apple's
    // guide has the steps.
    if printer && (r.any(&["pool", "windows", "pc", "smb", "shared", "group", "combine", "whichever"]) || r.ph("next available")) {
        return None;
    }
    // Setting a printer up ("set up a new printer", "wireless printing", "printer
    // profile", "rename my printer"): the Printers & Scanners settings.
    if printer
        && (r.any(&["new", "adding", "airprint", "wireless", "wifi", "wi-fi", "network", "profile", "mobileconfig", "rename", "software", "update", "default", "compatible"])
            || r.any_ph(&["showing up", "show up", "works with", "work with"]))
        && !r.any_ph(&["what is my default", "what's my default", "which is my default", "is my default"])
    {
        return Some(Action::PrinterSettings);
    }
    if printer {
        return Some(Action::ListPrinters);
    }
    None
}

fn route_drive(r: &Req) -> Option<Action> {
    if r.any_ph(&["google drive", "icloud drive", "one drive", "onedrive", "drive.google", "disk utility", "startup disk", "disk space", "disk usage", "test drive"]) && !r.any(&["eject", "health", "healthy"]) {
        return None;
    }
    let drive = r.any(&["usb", "drive", "drives", "disk", "disks", "stick", "thumbdrive", "flashdrive", "ssd", "hdd", "ntfs", "exfat", "fat32", "sdcard"])
        || r.any_ph(&["sd card", "memory card", "hard drive", "flash drive", "thumb drive", "external drive"]);
    let eject_word = r.any(&["eject", "unmount", "ejecting", "ejected"]);
    // Encryption (FileVault), the startup disk, a Mac's USB ports, a USB speaker:
    // not the connected drives.
    if r.any(&["encrypted", "encryption", "encrypt", "ports", "port", "speaker", "speakers", "starts", "start", "startup"]) && !eject_word {
        return None;
    }
    if r.any(&["space", "storage", "room", "usage", "clean", "cleanup", "free", "big", "large", "largest", "biggest"]) && !eject_word && !r.any_ph(&["read only", "storage health"]) && !r.has("read-only") {
        return None;
    }
    let hint = || name_hint(&r.raw, DRIVE_WORDS);
    // "it says disk in use", "why can't I eject"
    if matches!(r.s.trim(), "drives" | "disks" | "external drives" | "usb drives" | "my drives" | "my disks") {
        return Some(Action::ListDrives);
    }
    if (eject_word && r.any(&["can't", "cant", "cannot", "won't", "wont", "why", "unable", "fails", "failed", "doesn't", "couldn't", "wouldn't", "refuses"]))
        || (r.ph("in use") && (drive || eject_word))
        || r.any_ph(&["can't be ejected", "couldn't be ejected", "could not be ejected", "can't unmount", "couldn't unmount"])
    {
        return Some(Action::WhyCantEject(hint()));
    }
    // "disk not ejected properly": explain instead of ejecting.
    if eject_word && (r.has("properly") || r.any_ph(&["wasn't ejected", "was not ejected", "not ejected"])) {
        return Some(Action::WhyCantEject(None));
    }
    if eject_word || r.any_ph(&["safely remove", "safe to unplug", "safely unplug", "unplug safely", "remove safely"]) {
        if r.any(&["all", "everything"]) || (r.has("every") && drive) {
            return Some(Action::Eject(Some("*".into())));
        }
        return Some(Action::Eject(hint()));
    }
    let both = r.any_ph(&["for both", "mac and windows", "windows and mac", "mac and pc", "pc and mac", "both mac", "both computers"]);
    if r.any(&["format", "reformat", "erase", "wipe", "initialize", "initialise"]) && (drive || both) {
        let imperative = ["format", "reformat", "erase", "wipe", "initialize", "initialise"].iter().any(|v| r.starts(v));
        if r.any(&["which", "what", "best", "should", "difference"]) && !imperative {
            return Some(Action::FormatAdvice);
        }
        return Some(Action::FormatForBoth { drive: hint(), label: label_slot(&r.raw) });
    }
    if both && r.any(&["works", "work", "use", "format", "compatible"]) && router::question(r) {
        return Some(Action::FormatAdvice);
    }
    let health = r.any(&["ok", "okay", "healthy", "health", "failing", "dying", "broken", "corrupted", "corrupt", "damaged", "errors", "check", "verify", "fine", "scan", "test", "repair", "smart"])
        || r.ph("first aid");
    // "smart folder", "smart zoom": SMART status only next to a disk word.
    let smart_only = r.has("smart") && !r.any(&["disk", "drive", "ssd", "hd", "storage", "status", "health", "healthy"]);
    if health && !smart_only && !r.has("external") && (r.any(&["ssd", "internal", "smart", "built-in", "startup"]) || r.any_ph(&["macintosh hd", "mac's drive", "macs drive", "mac's disk", "mac's ssd", "my mac's storage", "mac storage health", "storage health", "my mac's hard drive"])) {
        return Some(Action::MacDiskHealth);
    }
    if health && drive {
        return Some(Action::CheckDrive(hint()));
    }
    if r.any_ph(&["read only", "read-only"]) || r.has("read-only") || r.has("ntfs") && drive
        || (drive && r.any_ph(&[
            "can't copy", "cannot copy", "cant copy", "can't write", "cannot write", "can't save", "cannot save", "won't let me copy", "won't let me save",
            "can't put", "cannot put", "can't drag", "can't move files", "won't copy", "doesn't let me", "not allowed to copy", "can't add files",
        ]))
        || (drive && r.any(&["locked", "readonly"]))
        || (drive
            && r.any(&["copy", "write", "save", "put", "drag", "move", "transfer", "paste"])
            && r.any(&["can't", "cannot", "cant", "won't", "wont", "unable", "doesn't", "not"]))
    {
        return Some(Action::WhyReadOnly(hint()));
    }
    if drive {
        let not_showing = r.any(&["showing", "appear", "appearing", "recognize", "recognise", "recognized", "recognised", "detect", "detected", "detecting", "mount", "mounted", "mounting", "see", "seen", "find"]);
        if r.any(&["files", "file", "folder", "folders", "documents", "photos", "videos", "pictures", "music", "movies", "open"]) && !not_showing {
            return None;
        }
        if router::question(r) || not_showing || r.any(&["list", "connected", "plugged", "attached", "which", "what", "show"]) {
            return Some(Action::ListDrives);
        }
    }
    None
}

/// Words that never name a drive or printer.
const COMMON_WORDS: &[&str] = &[
    "a", "an", "the", "my", "me", "i", "i'm", "it", "its", "it's", "this", "that", "these", "those", "your", "our", "all", "any", "some", "please",
    "now", "just", "so", "then", "and", "or", "but", "to", "from", "for", "on", "onto", "in", "into", "of", "with", "by", "at", "as", "off", "out",
    "up", "is", "are", "was", "be", "been", "being", "am", "do", "does", "did", "can", "could", "would", "will", "should", "may", "might", "must",
    "can't", "cant", "cannot", "won't", "wont", "don't", "dont", "doesn't", "doesnt", "isn't", "isnt", "wasn't", "couldn't", "wouldn't", "not", "no",
    "why", "what", "what's", "whats", "which", "how", "when", "where", "who", "there", "here", "still", "keeps", "keep", "says", "say", "said",
    "saying", "tells", "message", "error", "warning", "let", "lets", "let's", "want", "need", "get", "have", "has", "had", "new", "old", "one",
    "again", "anything", "everything", "thing", "named", "called", "name", "label", "labeled", "help", "osbox", "hey", "thanks", "thank", "you",
    "u", "check", "see", "show", "list", "find", "work", "working", "works", "ok", "okay", "fine", "good", "using", "use", "used", "right",
];

const DRIVE_WORDS: &[&str] = &[
    "eject", "ejecting", "ejected", "unmount", "safely", "safe", "remove", "unplug", "unplugging", "plug", "plugged", "usb", "usb-c", "stick",
    "thumb", "thumbdrive", "flash", "flashdrive", "drive", "drives", "disk", "disks", "external", "hard", "ssd", "hdd", "sd", "sdcard", "card",
    "memory", "pen", "volume", "storage", "device", "busy", "open", "app", "apps", "program", "read", "only", "read-only", "readonly", "write",
    "writing", "copy", "copying", "save", "saving", "put", "drag", "move", "files", "file", "stuff", "locked", "lock", "ntfs", "exfat", "fat32",
    "apfs", "format", "formatted", "formatting", "reformat", "erase", "wipe", "initialize", "initialise", "both", "mac", "macs", "mac's",
    "windows", "pc", "pcs", "computer", "computers", "verify", "test", "scan", "healthy", "health", "broken", "damaged", "corrupted",
    "corrupt", "failing", "dying", "dead", "repair", "fix", "errors", "first", "aid", "connected", "connect", "attached", "showing", "appear",
    "appearing", "recognize", "recognise", "recognized", "detect", "detected", "mounted", "whole", "entire", "allowed", "add", "operation",
    "permission", "permissions", "compatible", "work", "properly", "sure", "everyone",
];

const PRINTER_WORDS: &[&str] = &[
    "printer", "printers", "print", "printing", "printed", "fix", "repair", "reset", "re-add", "readd", "reinstall", "reconnect", "troubleshoot",
    "offline", "online", "unavailable", "paused", "default", "make", "set", "change", "switch", "jobs", "job", "queue", "stopped", "airprint",
    "wifi", "wireless", "network", "responding", "nothing", "anymore", "always", "instead",
];

fn is_common(word: &str, extra: &[&str]) -> bool {
    let w = word.to_lowercase().replace(['’', '‘'], "'");
    COMMON_WORDS.contains(&w.as_str()) || extra.contains(&w.as_str())
}

fn clean_token(t: &str) -> &str {
    t.trim_matches(|c: char| !c.is_alphanumeric())
}

/// The words of the request that could name a drive or printer: a quoted name,
/// otherwise every word that isn't a common or topic word.
fn name_hint(raw: &str, extra: &[&str]) -> Option<String> {
    if let Some(q) = router::quoted(raw) {
        return Some(q);
    }
    let lower = raw.to_lowercase();
    let cut = ["name it ", "call it ", "label it ", "named it "]
        .iter()
        .filter_map(|k| lower.find(k))
        .min()
        .unwrap_or(raw.len());
    let words: Vec<&str> = raw[..cut]
        .split_whitespace()
        .map(clean_token)
        .filter(|w| !w.is_empty() && !is_common(w, extra))
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// "name it PHOTOS", "call it Backup".
fn label_slot(raw: &str) -> Option<String> {
    let lower = raw.to_lowercase();
    for key in ["name it ", "call it ", "label it "] {
        if let Some(i) = lower.find(key) {
            let text: String = raw[i + key.len()..].trim().trim_matches(|c: char| !c.is_alphanumeric()).to_string();
            if !text.is_empty() {
                return Some(text);
            }
        }
    }
    None
}

/// A file named in the request: a path, a quoted name or a word like "report.pdf".
fn file_slot(raw: &str) -> Option<String> {
    for token in raw.split_whitespace() {
        let t = token.trim_matches(|c| c == '"' || c == '\'' || c == '“' || c == '”' || c == ',' || c == '?');
        if t.starts_with('/') || t.starts_with("~/") {
            return Some(t.trim_end_matches('.').to_string());
        }
    }
    if let Some(q) = router::quoted(raw) {
        return Some(q);
    }
    let is_file = |t: &str| {
        let Some((stem, ext)) = t.rsplit_once('.') else { return false };
        !stem.is_empty()
            && (1..=5).contains(&ext.len())
            && ext.chars().all(|c| c.is_ascii_alphanumeric())
            && ext.chars().any(|c| c.is_ascii_alphabetic())
            && !matches!(t.to_lowercase().as_str(), "e.g" | "i.e" | "etc")
    };
    let one = raw
        .split_whitespace()
        .map(|t| t.trim_matches(|c: char| c == '"' || c == '\'' || c == ',' || c == '?' || c == '!' || c == '“' || c == '”' || c == '(' || c == ')'))
        .map(|t| t.trim_end_matches('.'))
        .find(|t| is_file(t))?;
    // A name with spaces ("Boarding Pass.pdf") is read whole, as everywhere else.
    // Only words that read as part of a title ("Boarding", "2019"), not "was".
    let titled = |n: &str| n[..n.len() - one.len()].split_whitespace().all(|w| w.chars().next().is_some_and(|c| c.is_uppercase() || c.is_ascii_digit()));
    let whole = super::files::spaced_names(raw, &is_file).into_iter().find(|n| n.ends_with(one) && n.len() > one.len() && titled(n));
    Some(whole.unwrap_or_else(|| one.to_string()))
}

fn small_number(word: &str) -> Option<u8> {
    let n = match word {
        "one" | "once" | "single" => 1,
        "two" | "twice" | "double" => 2,
        "three" | "thrice" => 3,
        "four" => 4,
        "five" => 5,
        "six" => 6,
        "seven" => 7,
        "eight" => 8,
        "nine" => 9,
        "ten" => 10,
        w => w.trim_start_matches('x').parse::<u32>().ok().filter(|n| *n >= 1 && *n <= 99)? as u8,
    };
    Some(n)
}

/// "twice", "3 copies", "three times", "x2".
fn copies(r: &Req) -> u8 {
    if r.has("twice") {
        return 2;
    }
    if r.has("thrice") {
        return 3;
    }
    for (i, w) in r.w.iter().enumerate() {
        if let Some(next) = r.w.get(i + 1 + usize::from(r.w.get(i + 1).is_some_and(|w| w == "printed"))) {
            if matches!(next.as_str(), "copies" | "copy" | "times" | "x") {
                if let Some(n) = small_number(w) {
                    return n;
                }
            }
        }
        if w.starts_with('x') && w.len() <= 3 && w[1..].chars().all(|c| c.is_ascii_digit()) && w.len() > 1 {
            if let Some(n) = small_number(w) {
                return n;
            }
        }
    }
    1
}

/// "print it on the Canon" → "Canon".
fn print_on(raw: &str) -> Option<String> {
    let words: Vec<&str> = raw.split_whitespace().map(clean_token).collect();
    let i = words.iter().position(|w| matches!(w.to_lowercase().as_str(), "on" | "using" | "with"))?;
    let name: Vec<&str> = words[i + 1..]
        .iter()
        .copied()
        .take_while(|w| !matches!(w.to_lowercase().as_str(), "please" | "now" | "twice" | "copies" | "times"))
        .filter(|w| !w.is_empty() && !is_common(w, PRINTER_WORDS))
        .collect();
    let first = name.first()?.to_lowercase();
    if matches!(first.as_str(), "both" | "sides" | "side" | "paper" | "a4" | "letter" | "color" | "colour" | "black" | "page" | "pages") || first.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(name.join(" "))
}

// ---------------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------------

fn confirm(text: String, a: Action) -> Result<Outcome, String> {
    Ok(Outcome::Confirm { text, act: Act::Devices(a) })
}

/// First step: run read-only and reversible actions; return Outcome::Confirm for
/// ⚠️ (deletes/changes data), 🌐 (internet) and 🔐 (admin) actions.
pub fn start(a: Action, ctx: &Context) -> Result<Outcome, String> {
    match a {
        Action::FormatForBoth { drive, label } => format_preview(drive.as_deref(), label.as_deref()),
        Action::EraseDisk { ref media, bytes, ref disk, .. } => {
            let text = format!("Erase “{media}” ({}, device {disk})? Everything on it will be permanently deleted.", files::size(bytes));
            confirm(text, a)
        }
        Action::ClearPrintJobs => clear_jobs_preview(),
        Action::FixPrinter(hint) => fix_printer_preview(hint.as_deref()),
        Action::PrintFile { file, copies, printer, kind } => print_preview(file.as_deref(), copies, printer.as_deref(), kind.as_deref(), ctx),
        Action::ScamEscape => scam_preview(),
        other => run(other, ctx),
    }
}

/// Runs the action (after Apply when start asked for confirmation).
pub fn run(a: Action, ctx: &Context) -> Result<Outcome, String> {
    match a {
        Action::ListDrives => list_drives(),
        Action::Eject(hint) => eject(hint.as_deref()),
        Action::WhyCantEject(hint) => why_cant_eject(hint.as_deref()),
        Action::WhyReadOnly(hint) => why_read_only(hint.as_deref()),
        Action::FormatAdvice => format_advice(),
        // Never erases without the checked preview.
        Action::FormatForBoth { drive, label } => format_preview(drive.as_deref(), label.as_deref()),
        Action::EraseDisk { disk, media, bytes, label, scheme, id } => erase(&disk, &media, bytes, &label, &scheme, &id),
        Action::CheckDrive(hint) => check_drive(hint.as_deref()),
        Action::MacDiskHealth => mac_disk_health(),
        Action::ListPrinters => list_printers(),
        Action::ClearPrintJobs => clear_jobs(),
        Action::FixPrinter(hint) => fix_printer(hint.as_deref()),
        Action::DefaultPrinter(hint) => set_default_printer(&hint),
        Action::PrintFile { file, copies, printer, kind } => print_file(file.as_deref(), copies, printer.as_deref(), kind.as_deref(), ctx),
        Action::PrinterSettings => settings_page(
            "com.apple.Print-Scan-Settings.extension",
            "Printers & Scanners",
            "To add a printer, click “Add Printer, Scanner or Fax…”, pick it from the list and, under Use, choose “AirPrint” if it's offered: no driver download needed. To remove one, select it and click “Remove Printer…”.",
        ),
        Action::ScamEscape => scam_escape(),
        Action::SecurityCheck => security_check(),
        Action::WhereFrom(file) => where_from(file.as_deref(), ctx),
        Action::BackupStatus => backup_status(),
        Action::BackupNow => backup_now(),
        Action::BackupSettings => settings_page(
            "com.apple.Time-Machine-Settings.extension",
            "General › Time Machine",
            "Plug in an external drive, click “Add Backup Disk…” and choose it. Time Machine then backs up every hour while the drive is connected.",
        ),
    }
}

/// The phrase to type for this action, used to answer "how do I …".
pub fn say_it(a: &Action) -> Option<String> {
    Some(match a {
        Action::ListDrives => "what drives are connected".into(),
        Action::Eject(Some(h)) if h != "*" => format!("eject {h}"),
        Action::Eject(Some(_)) => "eject all drives".into(),
        Action::Eject(None) => "eject my USB".into(),
        Action::WhyCantEject(_) => "why can't I eject my drive".into(),
        Action::WhyReadOnly(_) => "why can't I copy to my drive".into(),
        Action::FormatAdvice => "which format works on Mac and Windows".into(),
        Action::FormatForBoth { .. } => "format my USB for both Mac and Windows".into(),
        Action::EraseDisk { .. } => return None,
        Action::CheckDrive(_) => "is my drive OK".into(),
        Action::MacDiskHealth => "is my SSD healthy".into(),
        Action::ListPrinters => "what printers do I have".into(),
        Action::ClearPrintJobs => "cancel all print jobs".into(),
        Action::FixPrinter(_) => "fix my printer".into(),
        Action::DefaultPrinter(n) if !n.is_empty() => format!("make {n} my default printer"),
        Action::DefaultPrinter(_) => "make <printer name> my default printer".into(),
        Action::PrintFile { file: Some(f), .. } => format!("print {f}"),
        Action::PrintFile { .. } => "print report.pdf twice".into(),
        Action::PrinterSettings => "open printer settings".into(),
        Action::ScamEscape => "a website says I have a virus".into(),
        Action::SecurityCheck => "is my Mac secure".into(),
        Action::WhereFrom(_) => "where did this download come from".into(),
        Action::BackupStatus => "when was my last backup".into(),
        Action::BackupNow => "back up now".into(),
        Action::BackupSettings => "set up backups".into(),
    })
}

fn settings_page(pane: &str, label: &str, what_to_do: &str) -> Result<Outcome, String> {
    match mac::open_settings(pane, label)? {
        Outcome::Done { debug, .. } => done(format!("Opened System Settings › {label}.\n{what_to_do}"), debug),
        other => Ok(other),
    }
}

/// Like mac::cmd but with a longer time limit (disk checks, erasing).
fn run_long(program: &str, args: &[&str], secs: u64) -> Result<String, String> {
    let out = process::run(
        Command::new(program).args(args).env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin"),
        Duration::from_secs(secs),
        1 << 20,
    )?;
    if out.code == Some(0) {
        Ok(out.stdout.trim().to_string())
    } else {
        let text = format!("{}\n{}", out.stdout.trim(), out.stderr.trim());
        Err(text.trim().to_string())
    }
}

// ---------------------------------------------------------------------------
// Drives
// ---------------------------------------------------------------------------

const DISKUTIL: &str = "/usr/sbin/diskutil";

/// `diskutil info` output as key/value pairs.
#[derive(Debug, Clone, Default, PartialEq)]
struct Info(Vec<(String, String)>);

impl Info {
    fn parse(text: &str) -> Info {
        Info(
            text.lines()
                .filter_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    let k = k.trim();
                    (!k.is_empty()).then(|| (k.to_string(), v.trim().to_string()))
                })
                .collect(),
        )
    }
    fn get(&self, key: &str) -> Option<&str> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str()).filter(|v| !v.is_empty())
    }
    fn yes(&self, key: &str) -> bool {
        self.get(key).is_some_and(|v| v.starts_with("Yes"))
    }
    fn bytes(&self, key: &str) -> Option<u64> {
        bytes_in(self.get(key)?)
    }
}

/// "62.0 GB (62008590336 Bytes) (exactly …)" → 62008590336.
fn bytes_in(v: &str) -> Option<u64> {
    let rest = &v[v.find('(')? + 1..];
    let num: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    rest[num.len()..].trim_start().starts_with("Bytes").then(|| num.parse().ok()).flatten()
}

/// "disk4s2" → "disk4".
fn whole_of(id: &str) -> String {
    let id = id.trim().trim_start_matches("/dev/");
    let rest = id.strip_prefix("disk").unwrap_or(id);
    let n: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    format!("disk{n}")
}

/// The physical disk a volume lives on (APFS volumes sit in a synthesized container).
fn volume_whole(i: &Info) -> Option<String> {
    i.get("APFS Physical Store").or_else(|| i.get("Part of Whole")).or_else(|| i.get("Device Identifier")).map(whole_of)
}

fn info(target: &str) -> Result<Info, String> {
    mac::cmd(DISKUTIL, &["info", target]).map(|t| Info::parse(&t))
}

fn is_internal(volume: &Info, whole: &Info) -> bool {
    volume.get("Device Location") == Some("Internal") || whole.get("Device Location") == Some("Internal") || volume.get("Internal") == Some("Yes") || whole.get("Internal") == Some("Yes")
}

#[derive(Debug, Clone, PartialEq, Default)]
struct Drive {
    name: String,
    mount: Option<PathBuf>,
    dev: String,
    whole: String,
    fs: String,
    bytes: u64,
    free: Option<u64>,
    read_only: bool,
    locked: bool,
    image: bool,
    protocol: String,
}

fn drive_from(i: &Info, w: &Info, mount: Option<PathBuf>) -> Drive {
    let protocol = w.get("Protocol").or_else(|| i.get("Protocol")).unwrap_or("").to_string();
    Drive {
        name: i.get("Volume Name").or_else(|| w.get("Device / Media Name")).or_else(|| w.get("Media Name")).unwrap_or("Untitled").to_string(),
        mount,
        dev: i.get("Device Identifier").unwrap_or("").to_string(),
        whole: volume_whole(i).unwrap_or_default(),
        fs: i.get("File System Personality").or_else(|| i.get("Type (Bundle)")).unwrap_or("").to_string(),
        bytes: i.bytes("Volume Total Space").or_else(|| i.bytes("Disk Size")).or_else(|| w.bytes("Disk Size")).unwrap_or(0),
        free: i.bytes("Volume Free Space").or_else(|| i.bytes("Container Free Space")),
        read_only: i.yes("Volume Read-Only"),
        locked: i.yes("Media Read-Only") || w.yes("Media Read-Only"),
        image: protocol == "Disk Image" || w.yes("Virtual") && protocol.contains("Image"),
        protocol,
    }
}

/// Mounted volumes on external disks and disk images (never the Mac's own disk).
fn external_drives() -> Vec<Drive> {
    let mut out = vec![];
    let Ok(entries) = fs::read_dir("/Volumes") else { return out };
    for entry in entries.flatten() {
        let path = entry.path();
        if fs::symlink_metadata(&path).map(|m| m.file_type().is_symlink()).unwrap_or(true) {
            continue;
        }
        let Ok(i) = info(&path.to_string_lossy()) else { continue };
        if i.get("Mount Point") == Some("/") {
            continue;
        }
        let whole = volume_whole(&i).unwrap_or_default();
        let w = info(&whole).unwrap_or_default();
        if is_internal(&i, &w) {
            continue;
        }
        out.push(drive_from(&i, &w, Some(path)));
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

/// "/dev/disk4 (external, physical):" headers from `diskutil list`.
fn list_ids(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.strip_prefix("/dev/"))
        .filter_map(|l| l.split_whitespace().next())
        .map(str::to_string)
        .collect()
}

/// External disks with no mounted volume: macOS can't read them, or they need formatting.
fn unmounted_external(mounted: &[Drive]) -> Vec<Drive> {
    let text = mac::cmd(DISKUTIL, &["list", "external", "physical"]).unwrap_or_default();
    list_ids(&text)
        .into_iter()
        .filter(|id| !mounted.iter().any(|d| &d.whole == id))
        .filter_map(|id| {
            let w = info(&id).ok()?;
            if is_internal(&w, &w) {
                return None;
            }
            let mut d = drive_from(&w, &w, None);
            d.name = w.get("Device / Media Name").or_else(|| w.get("Media Name")).unwrap_or("Unnamed drive").to_string();
            d.whole = id.clone();
            d.dev = id;
            d.fs = String::new();
            Some(d)
        })
        .collect()
}

fn boot_whole() -> Result<String, String> {
    info("/").ok().as_ref().and_then(volume_whole).ok_or_else(|| "I couldn't work out which disk your Mac starts from, so I won't touch any disk.".to_string())
}

/// Plain description of a file system.
fn fs_plain(fs: &str) -> String {
    let f = fs.to_lowercase();
    if f.contains("ntfs") {
        "Windows format (NTFS): a Mac can read it but not copy to it".into()
    } else if f.contains("exfat") {
        "exFAT: works on Mac and Windows".into()
    } else if f.contains("fat") || f.contains("ms-dos") || f.contains("msdos") {
        "FAT32: works almost everywhere, but no single file over 4 GB".into()
    } else if f.contains("apfs") {
        "APFS: Mac only".into()
    } else if f.contains("hfs") || f.contains("mac os extended") || f.contains("journaled") {
        "Mac OS Extended: Mac only".into()
    } else if f.is_empty() {
        "unknown format".into()
    } else {
        fs.to_string()
    }
}

fn kind_of(d: &Drive) -> &'static str {
    let p = d.protocol.to_lowercase();
    if d.image {
        "disk image (an opened .dmg file)"
    } else if p.contains("usb") {
        "USB drive"
    } else if p.contains("thunderbolt") {
        "Thunderbolt drive"
    } else if p.contains("secure digital") || p.contains("sd") {
        "memory card"
    } else {
        "external drive"
    }
}

fn describe_drive(d: &Drive) -> String {
    let size = if d.bytes > 0 { format!("{} ", files::size(d.bytes)) } else { String::new() };
    match &d.mount {
        Some(_) => {
            let free = d.free.map(|f| format!(", {} free", files::size(f))).unwrap_or_default();
            let ro = if d.read_only && !d.fs.to_lowercase().contains("ntfs") { ", read-only" } else { "" };
            format!("“{}”: {size}{}, {}{free}{ro}", d.name, kind_of(d), fs_plain(&d.fs))
        }
        None => format!("“{}”: {size}{}, connected but not opened. macOS can't read its format, or it is damaged.", d.name, kind_of(d)),
    }
}

/// Picks the drive the person meant. None: the only one; otherwise ask.
fn pick_drive(drives: &[Drive], hint: Option<&str>, verb: &str) -> Result<Drive, String> {
    if drives.is_empty() {
        return Err("No external drive is connected. Plug it in and wait a few seconds. If it still doesn't appear, ask “what drives are connected”.".into());
    }
    let names = drives.iter().map(|d| format!("“{}”", d.name)).collect::<Vec<_>>().join(", ");
    let Some(h) = hint.map(|h| h.trim().to_lowercase()).filter(|h| !h.is_empty() && h != "*") else {
        if drives.len() == 1 {
            return Ok(drives[0].clone());
        }
        return Err(format!("Which drive should I {verb}? Connected: {names}. Say, for example, “{verb} {}”.", drives[0].name));
    };
    if matches!(h.as_str(), "image" | "dmg" | "disk image" | "installer") && !drives.iter().any(|d| d.name.to_lowercase().contains(&h)) {
        let images: Vec<Drive> = drives.iter().filter(|d| d.image).cloned().collect();
        return match images.len() {
            0 => Err("No disk image is open.".into()),
            _ => pick_drive(&images, None, verb),
        };
    }
    let exact: Vec<&Drive> = drives.iter().filter(|d| d.name.to_lowercase() == h).collect();
    if exact.len() == 1 {
        return Ok(exact[0].clone());
    }
    let close: Vec<&Drive> = drives
        .iter()
        .filter(|d| {
            let n = d.name.to_lowercase();
            n.contains(&h) || (n.len() >= 2 && h.contains(&n))
        })
        .collect();
    match close.len() {
        1 => Ok(close[0].clone()),
        0 => Err(format!("I can't find a drive called “{}”. Connected: {names}.", hint.unwrap_or_default())),
        _ => Err(format!("More than one drive matches “{}”: {}. Type its full name in quotes.", hint.unwrap_or_default(), close.iter().map(|d| format!("“{}”", d.name)).collect::<Vec<_>>().join(", "))),
    }
}

fn list_drives() -> Result<Outcome, String> {
    let drives = external_drives();
    let unread = unmounted_external(&drives);
    let mut text = String::new();
    if drives.is_empty() && unread.is_empty() {
        text.push_str("No external drives or memory cards are connected right now.\n");
        let usb = usb_devices();
        if !usb.is_empty() {
            text.push_str(&format!("\nmacOS does see these USB devices: {}. If your drive is one of them, it's getting power but has no readable storage: try another cable or port.\n", usb.join(", ")));
        }
        text.push_str("\nIf your drive isn't showing up:\n  1. Unplug it, wait 5 seconds and plug it in again, directly into the Mac (not through a hub).\n  2. Try another cable or port: many USB-C cables only charge.\n  3. Big hard drives may need their own power adapter.\n  4. If Finder still doesn't show it, open Disk Utility: if it's listed there as greyed out, it may need formatting.");
    } else {
        text.push_str("Connected drives:\n");
        for d in drives.iter().chain(unread.iter()) {
            text.push_str(&format!("  • {}\n", describe_drive(d)));
        }
        if !unread.is_empty() {
            text.push_str("\nA drive that is connected but not opened may be formatted for another system or damaged. If you don't need what's on it, “format my USB for both” makes it work on Mac and Windows (this erases it).");
        }
        if drives.iter().any(|d| d.fs.to_lowercase().contains("ntfs")) {
            text.push_str("\nWindows-format (NTFS) drives are read-only on a Mac: ask “why can't I copy to my drive”.");
        }
        text.push_str("\nTo unplug one safely, say “eject” and its name.");
    }
    done(text.trim_end(), "diskutil info /Volumes/*; diskutil list external physical")
}

/// Names of USB devices macOS sees (for "my drive isn't showing up").
fn usb_devices() -> Vec<String> {
    let Ok(text) = mac::cmd("/usr/sbin/system_profiler", &["SPUSBDataType", "-json"]) else { return vec![] };
    let Ok(v) = serde_json::from_str::<Value>(&text) else { return vec![] };
    fn walk(v: &Value, depth: usize, out: &mut Vec<String>) {
        if let Some(items) = v.get("_items").and_then(Value::as_array) {
            for item in items {
                if depth > 0 {
                    if let Some(name) = item.get("_name").and_then(Value::as_str) {
                        out.push(name.to_string());
                    }
                }
                walk(item, depth + 1, out);
            }
        }
    }
    let mut out = vec![];
    if let Some(buses) = v.get("SPUSBDataType").and_then(Value::as_array) {
        for bus in buses {
            walk(bus, 1, &mut out);
        }
    }
    out.retain(|n| !n.to_lowercase().contains("hub"));
    out.dedup();
    out
}

fn eject(hint: Option<&str>) -> Result<Outcome, String> {
    let drives = external_drives();
    let targets: Vec<Drive> = if hint == Some("*") {
        if drives.is_empty() {
            return done("There are no drives to eject: none are connected.", "diskutil info /Volumes/*");
        }
        drives.clone()
    } else {
        vec![pick_drive(&drives, hint, "eject")?]
    };
    let mut ejected: Vec<String> = vec![];
    let mut failed: Vec<String> = vec![];
    let mut debug = vec![];
    let mut seen: Vec<String> = vec![];
    for d in &targets {
        let target = if d.whole.is_empty() { d.dev.clone() } else { d.whole.clone() };
        if seen.contains(&target) {
            ejected.push(d.name.clone());
            continue;
        }
        seen.push(target.clone());
        debug.push(format!("diskutil eject {target}"));
        let others: Vec<String> = drives.iter().filter(|o| o.whole == d.whole && o.name != d.name).map(|o| format!("“{}”", o.name)).collect();
        match mac::cmd(DISKUTIL, &["eject", &target]) {
            Ok(_) => {
                let still = d.mount.as_ref().is_some_and(|m| m.exists());
                if still {
                    failed.push(format!("“{}” still shows as connected. Try again in a moment.", d.name));
                } else {
                    ejected.push(d.name.clone());
                    if !others.is_empty() {
                        ejected.push(format!("{} (on the same drive)", others.join(", ")));
                    }
                }
            }
            Err(e) => {
                let mut msg = format!("“{}” could not be ejected.", d.name);
                if let Some(m) = &d.mount {
                    msg.push(' ');
                    msg.push_str(&in_use_advice(&d.name, m));
                } else {
                    msg.push_str(&format!(" macOS said: {e}"));
                }
                failed.push(msg);
            }
        }
    }
    if !ejected.is_empty() {
        journal::record("eject", &format!("Ejected {}", ejected.join(", ")), Value::Null)?;
    }
    let mut text = String::new();
    if !ejected.is_empty() {
        text.push_str(&format!("Ejected {}. You can unplug it now. To use it again, unplug it and plug it back in.", ejected.iter().map(|n| if n.starts_with('“') { n.clone() } else { format!("“{n}”") }).collect::<Vec<_>>().join(", ")));
    }
    for f in &failed {
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(f);
    }
    if ejected.is_empty() && !failed.is_empty() {
        return Err(text);
    }
    done(text, debug.join("; "))
}

/// Apps with files open on the volume (only this user's apps are visible).
fn open_by(mount: &Path) -> Vec<String> {
    let Ok(out) = process::run(
        Command::new("/usr/sbin/lsof").args(["-Fpc", "--"]).arg(mount).env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin"),
        Duration::from_secs(20),
        1 << 20,
    ) else {
        return vec![];
    };
    parse_lsof(&out.stdout)
}

fn parse_lsof(text: &str) -> Vec<String> {
    let mut names: Vec<String> = vec![];
    for line in text.lines() {
        if let Some(c) = line.strip_prefix('c') {
            let n = friendly_process(c);
            if !names.contains(&n) {
                names.push(n);
            }
        }
    }
    names
}

fn friendly_process(name: &str) -> String {
    match name {
        "mds" | "mds_stores" | "mdworker" | "mdworker_shared" | "mdsync" => "Spotlight (macOS is indexing the drive)".into(),
        "QuickLookUIService" | "QuickLookSatellite" | "quicklookd" | "com.apple.quicklook.ThumbnailsAgent" => "Quick Look previews".into(),
        "zsh" | "bash" | "sh" | "fish" | "-zsh" | "-bash" => "Terminal (a window is inside a folder on the drive)".into(),
        "backupd" | "backupd-helper" => "Time Machine".into(),
        "fseventsd" => "macOS file tracking".into(),
        "photolibraryd" | "photoanalysisd" => "Photos".into(),
        other => other.to_string(),
    }
}

fn in_use_advice(name: &str, mount: &Path) -> String {
    let users = open_by(mount);
    if users.is_empty() {
        return format!(
            "Something is still using it, but it isn't one of your apps (often Spotlight or Time Machine reading the drive). Close any Finder windows and files from “{name}”, wait a minute, then say “eject {name}” again. If it still refuses, restart the Mac or shut it down before unplugging."
        );
    }
    let spotlight = users.iter().any(|u| u.starts_with("Spotlight"));
    let apps: Vec<&String> = users.iter().filter(|u| !u.starts_with("Spotlight")).collect();
    let mut text = format!("It is being used by: {}.", users.join(", "));
    if !apps.is_empty() {
        text.push_str(&format!(" Save your work and quit {} (or close the files from the drive), then say “eject {name}” again.", apps.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")));
    }
    if spotlight {
        text.push_str(" Spotlight usually finishes within a minute or two: wait, then try again.");
    }
    text
}

fn why_cant_eject(hint: Option<&str>) -> Result<Outcome, String> {
    let drives = external_drives();
    let targets: Vec<Drive> = match hint {
        Some(_) => vec![pick_drive(&drives, hint, "check")?],
        None if drives.is_empty() => {
            return done("No external drive is connected now, so nothing is blocking an eject. If you saw “disk not ejected properly”, the drive was unplugged before ejecting: next time say “eject my USB” first.", "diskutil info /Volumes/*");
        }
        None => drives.clone(),
    };
    let mut text = String::new();
    let mut debug = vec![];
    for d in &targets {
        let Some(m) = &d.mount else { continue };
        debug.push(format!("lsof -Fpc -- {}", m.display()));
        let users = open_by(m);
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        if users.is_empty() {
            text.push_str(&format!("“{}”: none of your apps has a file open on it now. Try “eject {}”. If it still says the disk is in use, a background part of macOS (often Spotlight) is reading it: wait a minute and try again.", d.name, d.name));
        } else {
            text.push_str(&format!("“{}”: {}", d.name, in_use_advice(&d.name, m)));
        }
    }
    done(text, debug.join("; "))
}

fn why_read_only(hint: Option<&str>) -> Result<Outcome, String> {
    let drives: Vec<Drive> = external_drives().into_iter().filter(|d| !d.image).collect();
    let targets = match hint {
        Some(_) => vec![pick_drive(&drives, hint, "check")?],
        None if drives.is_empty() => return Err("No external drive is connected. Plug it in, then ask again.".into()),
        None => drives,
    };
    let mut parts = vec![];
    for d in &targets {
        parts.push(read_only_reason(d));
    }
    done(parts.join("\n\n"), "diskutil info (File System Personality, Volume Read-Only, Media Read-Only)")
}

fn writable(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { return false };
    unsafe { libc::access(c.as_ptr(), libc::W_OK) == 0 }
}

fn read_only_reason(d: &Drive) -> String {
    let fs = d.fs.to_lowercase();
    let name = &d.name;
    if d.locked {
        return format!("“{name}” is locked by the drive itself. If it's an SD card, take it out, slide the small lock switch on its side up (away from “Lock”) and put it back. Some USB sticks have a similar switch.");
    }
    if fs.contains("ntfs") {
        return format!(
            "“{name}” is formatted for Windows (NTFS). A Mac can open and copy files FROM it, but can't copy files TO it.\n\nYour options:\n  1. If you don't need what's on it (or copy it to your Mac first), say “format my USB for both”: it becomes exFAT, which works on Mac and Windows. This erases the drive.\n  2. On a Windows PC, copy the files off and format it as exFAT there.\n  3. Install a third-party NTFS driver if you must keep it NTFS."
        );
    }
    if d.read_only {
        return format!("“{name}” ({}) was opened read-only. This usually means macOS found errors on it. Say “is my drive OK” to check it, and copy important files off it soon.", fs_plain(&d.fs));
    }
    let mut text = format!("“{name}” ({}) can be written to.", fs_plain(&d.fs));
    if let Some(m) = &d.mount {
        if !writable(m) {
            text = format!("“{name}” ({}) is writable, but your user account isn't allowed to write to its top folder. In Finder, select the drive, choose File › Get Info, and at the bottom set your name to “Read & Write” (click the lock first), or tick “Ignore ownership on this volume”.", fs_plain(&d.fs));
        }
    }
    if d.free.is_some_and(|f| f < 200_000_000) {
        text.push_str(&format!(" It's almost full: only {} free.", files::size(d.free.unwrap_or(0))));
    }
    if fs.contains("fat") && !fs.contains("exfat") {
        text.push_str(" Note: FAT32 can't hold a single file bigger than 4 GB. If a big video won't copy, that's why: “format my USB for both” switches it to exFAT (this erases the drive).");
    }
    text
}

fn format_advice() -> Result<Outcome, String> {
    let mut text = String::from(
        "Which format to choose:\n  • exFAT: works on Mac and Windows, any file size. Best for USB sticks and drives you share.\n  • APFS: Mac only. Best for a drive used only with Macs (and for Time Machine).\n  • FAT32 (MS-DOS): works with almost anything (cars, TVs, cameras), but no file over 4 GB.\n  • NTFS: Windows format. A Mac can read it but not write to it.",
    );
    let drives: Vec<Drive> = external_drives().into_iter().filter(|d| !d.image).collect();
    if !drives.is_empty() {
        text.push_str("\n\nYour connected drives:\n");
        for d in &drives {
            text.push_str(&format!("  • {}\n", describe_drive(d)));
        }
    }
    text.push_str("\nTo make a drive work on Mac and Windows, say “format my USB for both”. Formatting erases everything on the drive, so copy your files off first.");
    done(text.trim_end(), "diskutil info /Volumes/*")
}

/// exFAT volume names: letters, digits, spaces, - and _; at most 11 characters.
fn sanitize_label(name: &str) -> String {
    let cleaned: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_')).collect();
    // No leading "-": diskutil must never read the label as an option.
    let label: String = cleaned.trim().trim_start_matches(['-', '_']).chars().take(11).collect::<String>().trim().to_uppercase();
    if label.is_empty() {
        "USB".into()
    } else {
        label
    }
}

/// MBR works best with Windows and older devices, but only up to 2 TB.
fn scheme_for(bytes: u64) -> &'static str {
    if bytes > 2_199_023_255_552 {
        "GPT"
    } else {
        "MBR"
    }
}

/// Mount points of Time Machine backup disks.
fn backup_mounts() -> Vec<String> {
    let text = mac::cmd("/usr/bin/tmutil", &["destinationinfo"]).unwrap_or_default();
    parse_destinations(&text).into_iter().filter_map(|d| d.mount).collect()
}

/// Checks that a whole disk is safe to erase: external, physical, not the startup
/// disk and not the Time Machine disk. Returns (media name, size in bytes).
fn erase_target(disk: &str) -> Result<(String, u64), String> {
    if !disk.starts_with("disk") || disk != whole_of(disk) {
        return Err("I can only format a whole external drive.".into());
    }
    let boot = boot_whole()?;
    if disk == boot {
        return Err("That is your Mac's startup disk. OSBox never erases it.".into());
    }
    let w = info(disk).map_err(|e| format!("I couldn't read that drive ({e}). Nothing was changed."))?;
    if w.get("Device Location") != Some("External") && !w.get("Removable Media").is_some_and(|v| v.starts_with("Removable")) || is_internal(&w, &w) {
        return Err("That disk is inside your Mac. OSBox only formats external drives and memory cards.".into());
    }
    if w.get("Protocol") == Some("Disk Image") || w.yes("Virtual") {
        return Err("That is a disk image (a .dmg file), not a drive. Nothing was changed.".into());
    }
    if !w.yes("Whole") {
        return Err("I can only format a whole external drive.".into());
    }
    if let Some(store) = info("/").ok().and_then(|i| i.get("APFS Physical Store").map(whole_of)) {
        if store == disk {
            return Err("That disk holds macOS. OSBox never erases it.".into());
        }
    }
    if let Some(reason) = apfs_blocker(disk) {
        return Err(reason);
    }
    let tm = backup_mounts();
    if external_drives().iter().any(|d| d.whole == disk && d.mount.as_ref().is_some_and(|m| tm.iter().any(|t| Path::new(t) == m))) {
        return Err("That drive holds your Time Machine backups. OSBox won't erase it. If you really want to reuse it, remove it from Time Machine settings first.".into());
    }
    let media = w.get("Device / Media Name").or_else(|| w.get("Media Name")).unwrap_or("Unnamed drive").to_string();
    let bytes = w.bytes("Disk Size").ok_or("I couldn't read the drive's size, so I won't erase it.")?;
    Ok((media, bytes))
}

/// The APFS containers stored on a whole disk (from `diskutil apfs list`).
fn apfs_containers(disk: &str) -> Option<Vec<serde_json::Value>> {
    let plist = mac::cmd("/usr/sbin/diskutil", &["apfs", "list", "-plist"]).ok()?;
    let dir = tempfile::tempdir().ok()?;
    let file = dir.path().join("apfs.plist");
    std::fs::write(&file, plist).ok()?;
    let text = mac::cmd("/usr/bin/plutil", &["-convert", "json", "-r", "-o", "-", &file.to_string_lossy()]).ok()?;
    let data: serde_json::Value = serde_json::from_str(&text).ok()?;
    Some(
        data["Containers"]
            .as_array()?
            .iter()
            .filter(|c| c["PhysicalStores"].as_array().is_some_and(|stores| stores.iter().any(|s| s["DeviceIdentifier"].as_str().is_some_and(|d| whole_of(d) == disk))))
            .cloned()
            .collect(),
    )
}

/// Refuses to erase a disk holding a Time Machine backup or a locked (encrypted,
/// not unlocked) APFS volume, even when it isn't mounted: OSBox can't show
/// what would be lost, and a locked backup disk otherwise looks "unreadable".
fn apfs_blocker(disk: &str) -> Option<String> {
    for container in apfs_containers(disk)? {
        for volume in container["Volumes"].as_array().into_iter().flatten() {
            let name = volume["Name"].as_str().unwrap_or("a volume");
            let backup = volume["Roles"].as_array().is_some_and(|r| r.iter().any(|x| x == "Backup"));
            if backup {
                return Some(format!("This drive holds a Time Machine backup (“{name}”). OSBox won't erase it. If you really want to reuse it, remove it from Time Machine settings first, then erase it with Disk Utility."));
            }
            if volume["Locked"] == true {
                return Some(format!("“{name}” on this drive is encrypted and locked, so OSBox can't see what's on it (it may be a backup). Unlock it first: double-click it in Finder and enter its password. Nothing was changed."));
            }
        }
    }
    None
}

fn format_preview(hint: Option<&str>, label: Option<&str>) -> Result<Outcome, String> {
    let mounted: Vec<Drive> = external_drives().into_iter().filter(|d| !d.image).collect();
    let mut drives = mounted.clone();
    drives.extend(unmounted_external(&mounted));
    let d = pick_drive(&drives, hint, "format")?;
    let disk = d.whole.clone();
    let (media, bytes) = erase_target(&disk)?;
    let label = sanitize_label(label.unwrap_or(&d.name));
    let scheme = scheme_for(bytes).to_string();
    let volumes: Vec<String> = mounted
        .iter()
        .filter(|v| v.whole == disk)
        .map(|v| {
            let used = match (v.bytes, v.free) {
                (t, Some(f)) if t >= f => format!(", {} used", files::size(t - f)),
                _ => String::new(),
            };
            format!("“{}”{used}", v.name)
        })
        .collect();
    let on_it = if volumes.is_empty() { "whatever is on it (macOS can't read it now)".to_string() } else { volumes.join(", ") };
    let text = format!(
        "⚠️ ERASE THIS DRIVE?\n\nDrive: {media} ({}, {}, device {disk})\nNow on it: {on_it}\n\nEverything on this drive will be permanently deleted. This cannot be undone. Copy anything you want to keep onto your Mac first.\n\nAfterwards it will be one exFAT volume named “{label}” that works on both Mac and Windows. Your Mac's own disk is not touched.\n\nConfirm only if this is the right drive.",
        files::size(bytes),
        kind_of(&d),
    );
    let id = disk_identity(&disk);
    confirm(text, Action::EraseDisk { disk, media, bytes, label, scheme, id })
}

/// The drive's partition and volume UUIDs (random when it was formatted), so two
/// drives of the same model and size can be told apart.
fn disk_identity(disk: &str) -> String {
    fn collect(v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            serde_json::Value::Object(m) => {
                for (k, x) in m {
                    if (k == "DiskUUID" || k == "VolumeUUID" || k == "APFSVolumeUUID") && x.is_string() {
                        out.push(x.as_str().unwrap_or("").to_string());
                    } else {
                        collect(x, out);
                    }
                }
            }
            serde_json::Value::Array(a) => a.iter().for_each(|x| collect(x, out)),
            _ => {}
        }
    }
    let Some(text) = mac::cmd("/usr/sbin/diskutil", &["list", "-plist", disk]).ok().and_then(|plist| {
        let dir = tempfile::tempdir().ok()?;
        let file = dir.path().join("list.plist");
        std::fs::write(&file, plist).ok()?;
        mac::cmd("/usr/bin/plutil", &["-convert", "json", "-r", "-o", "-", &file.to_string_lossy()]).ok()
    }) else {
        return String::new();
    };
    let data: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    let mut ids = vec![];
    collect(&data["AllDisksAndPartitions"], &mut ids);
    for c in apfs_containers(disk).unwrap_or_default() {
        collect(&c["Volumes"], &mut ids);
    }
    ids.sort();
    ids.join(",")
}

fn erase(disk: &str, media: &str, bytes: u64, label: &str, scheme: &str, id: &str) -> Result<Outcome, String> {
    let (now_media, now_bytes) = erase_target(disk)?;
    if now_media != media || now_bytes != bytes || disk_identity(disk) != id {
        return Err(format!("The drive at {disk} is no longer “{media}” ({}). Nothing was erased. Ask again to see the current drive.", files::size(bytes)));
    }
    let label = sanitize_label(label);
    let scheme = if scheme == "GPT" { "GPT" } else { "MBR" };
    let debug = format!("diskutil eraseDisk ExFAT {label} {scheme} {disk}");
    if let Err(e) = run_long(DISKUTIL, &["eraseDisk", "ExFAT", &label, scheme, disk], 600) {
        let busy = e.contains("busy") || e.contains("in use") || e.contains("Unmount") || e.contains("dissented");
        return Err(if busy {
            format!("macOS couldn't format “{media}” because something is using it. Close files and windows from the drive, then try again. Nothing was erased.\n(macOS said: {})", e.lines().last().unwrap_or(""))
        } else {
            format!("Formatting “{media}” failed: {}. The drive may be damaged or write-protected (check for a lock switch).", e.lines().last().unwrap_or(&e))
        });
    }
    thread::sleep(Duration::from_secs(2));
    let mount = PathBuf::from("/Volumes").join(&label);
    let check = info(&mount.to_string_lossy()).ok();
    let fs = check.as_ref().and_then(|i| i.get("File System Personality")).unwrap_or("").to_string();
    journal::record("format", &format!("Erased “{media}” ({}) and formatted it as exFAT named “{label}”", files::size(bytes)), Value::Null)?;
    let text = if fs.to_lowercase().contains("exfat") {
        format!("Done. “{media}” is now an empty exFAT drive named “{label}”. It works on Mac and Windows. (Erasing can't be undone.)")
    } else {
        format!("“{media}” was erased and formatted as exFAT named “{label}”. I couldn't read it back yet: if it doesn't appear in Finder, unplug it and plug it in again.")
    };
    done(text, format!("{debug}; diskutil info {}", mount.display()))
}

fn check_drive(hint: Option<&str>) -> Result<Outcome, String> {
    let drives: Vec<Drive> = external_drives().into_iter().filter(|d| !d.image).collect();
    if drives.is_empty() && hint.is_none() {
        let mut unread = unmounted_external(&[]);
        if let Some(d) = unread.pop() {
            let opened = mac::open_bundle("com.apple.DiskUtility");
            return done(format!("“{}” is connected but macOS can't open it. It may be formatted for another device or damaged. {}Open Disk Utility, select it and click First Aid. If that fails and you don't need its contents, “format my USB for both” makes it usable again (this erases it).", d.name, if opened { "I've opened Disk Utility for you. " } else { "" }).replace("for you. Open Disk Utility, select", "for you: select"), "diskutil list external physical");
        }
        return match mac_disk_health()? {
            Outcome::Done { text, debug } => done(format!("No external drive is connected, so I checked your Mac's own disk.\n\n{text}"), debug),
            other => Ok(other),
        };
    }
    let d = pick_drive(&drives, hint, "check")?;
    let debug = format!("diskutil verifyVolume {}", d.dev);
    match run_long(DISKUTIL, &["verifyVolume", &d.dev], 1800) {
        Ok(out) => {
            let fine = out.contains("appears to be OK") || out.contains("exit code is 0") || out.to_lowercase().contains("no problems");
            let text = if fine {
                format!("“{}” looks healthy: macOS checked it and found no problems.", d.name)
            } else {
                let opened = mac::open_bundle("com.apple.DiskUtility");
                format!("macOS finished checking “{}”:\n{}{}", d.name, last_lines(&out, 4), if opened { "\n\nDisk Utility is open: select the drive and click First Aid to repair it." } else { "" })
            };
            done(text, debug)
        }
        Err(e) => {
            // The repair continues in Disk Utility.
            let opened = mac::open_bundle("com.apple.DiskUtility");
            let text = if e.contains("Permission denied") || e.contains("must be run as root") || e.contains("Ownership") {
                format!("macOS wouldn't let OSBox check “{}” without administrator rights. Open Disk Utility, select it and click First Aid.", d.name)
            } else {
                format!(
                    "macOS found problems on “{}”:\n{}\n\nCopy anything important off it now. Then open Disk Utility, select the drive and click First Aid to try a repair. If problems come back, the drive may be failing.",
                    d.name,
                    last_lines(&e, 4)
                )
            };
            let text = if opened { text.replace("Open Disk Utility, select", "Disk Utility is open: select").replace("Then open Disk Utility, select", "Then, in Disk Utility (now open), select") } else { text };
            done(text, debug)
        }
    }
}

fn last_lines(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    lines[lines.len().saturating_sub(n)..].iter().map(|l| format!("  {l}")).collect::<Vec<_>>().join("\n")
}

fn mac_disk_health() -> Result<Outcome, String> {
    let disk = boot_whole()?;
    let w = info(&disk)?;
    let media = w.get("Device / Media Name").or_else(|| w.get("Media Name")).unwrap_or("internal disk");
    let size = w.bytes("Disk Size").map(files::size).unwrap_or_default();
    let smart = w.get("SMART Status").unwrap_or("Not Supported");
    let verdict = smart_verdict(smart);
    done(format!("Your Mac's disk ({media}, {size}): {verdict}"), format!("diskutil info {disk} → SMART Status: {smart}"))
}

fn smart_verdict(smart: &str) -> String {
    match smart {
        "Verified" => "healthy. The disk's own self-check (SMART) reports no problems.".into(),
        s if s.contains("Fail") => "the disk's self-check (SMART) says it is FAILING. Back up everything now (say “back up now” or copy files to another drive) and contact Apple Support.".into(),
        _ => format!("the disk doesn't report a health status (“{smart}”). If you suspect problems, open Disk Utility and run First Aid."),
    }
}

// ---------------------------------------------------------------------------
// Printers
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Default)]
struct Printer {
    queue: String,
    desc: String,
    enabled: bool,
    printing: bool,
    reason: String,
    alerts: String,
}

impl Printer {
    fn name(&self) -> String {
        if self.desc.is_empty() {
            self.queue.replace('_', " ").trim().to_string()
        } else {
            self.desc.clone()
        }
    }
}

/// Parses `lpstat -l -p`.
fn parse_printers(text: &str) -> Vec<Printer> {
    let mut out: Vec<Printer> = vec![];
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("printer ") {
            let queue = rest.split_whitespace().next().unwrap_or("").to_string();
            let tail = rest[queue.len()..].to_string();
            out.push(Printer {
                queue,
                enabled: !tail.contains("disabled"),
                printing: tail.contains("now printing"),
                ..Default::default()
            });
        } else if let Some(p) = out.last_mut() {
            let t = line.trim();
            if let Some(v) = t.strip_prefix("Description:") {
                p.desc = v.trim().to_string();
            } else if let Some(v) = t.strip_prefix("Alerts:") {
                p.alerts = v.trim().to_string();
            } else if !t.is_empty() && !t.contains(':') && p.reason.is_empty() {
                p.reason = t.to_string();
            }
        }
    }
    out
}

fn printers() -> Result<Vec<Printer>, String> {
    match mac::cmd("/usr/bin/lpstat", &["-l", "-p"]) {
        Ok(text) => Ok(parse_printers(&text)),
        Err(e) if e.contains("No destinations") || e.trim().is_empty() => Ok(vec![]),
        Err(e) => Err(format!("I couldn't read the printer list: {e}")),
    }
}

fn parse_default(text: &str) -> Option<String> {
    text.lines().find_map(|l| l.split_once("destination:").map(|(_, n)| n.trim().to_string())).filter(|n| !n.is_empty())
}

fn default_printer() -> Option<String> {
    mac::cmd("/usr/bin/lpstat", &["-d"]).ok().and_then(|t| parse_default(&t))
}

/// (job id, printer queue) from `lpstat -o`.
fn parse_jobs(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| l.split_whitespace().next())
        .filter_map(|id| id.rsplit_once('-').map(|(q, _)| (id.to_string(), q.to_string())))
        .collect()
}

fn jobs() -> Vec<(String, String)> {
    mac::cmd("/usr/bin/lpstat", &["-o"]).map(|t| parse_jobs(&t)).unwrap_or_default()
}

fn alert_plain(alerts: &str) -> Option<String> {
    let a = alerts.to_lowercase();
    if a.is_empty() || a == "none" {
        return None;
    }
    let mut out = vec![];
    if a.contains("offline") {
        out.push("it says it's offline (turned off, asleep, or not on your network)");
    }
    if a.contains("media-empty") || a.contains("media-needed") {
        out.push("it's out of paper");
    }
    if a.contains("media-jam") || a.contains("jam") {
        out.push("there's a paper jam");
    }
    if a.contains("toner-low") || a.contains("marker-supply-low") || a.contains("ink-low") {
        out.push("ink or toner is low");
    }
    if a.contains("toner-empty") || a.contains("marker-supply-empty") {
        out.push("ink or toner is empty");
    }
    if a.contains("door-open") || a.contains("cover-open") {
        out.push("a door or cover is open");
    }
    Some(if out.is_empty() { format!("it reports: {alerts}") } else { out.join(", ") })
}

fn printer_state(p: &Printer) -> String {
    let mut s = if !p.enabled {
        format!("paused{}", if p.reason.is_empty() || p.reason == "reason unknown" { String::new() } else { format!(" ({})", p.reason) })
    } else if p.printing {
        "printing".into()
    } else {
        "ready".into()
    };
    if let Some(a) = alert_plain(&p.alerts) {
        s.push_str(&format!("; {a}"));
    }
    s
}

fn pick_printer(list: &[Printer], hint: Option<&str>) -> Result<Printer, String> {
    if list.is_empty() {
        return Err("No printers are set up on this Mac. Say “open printer settings” to add one.".into());
    }
    let names = list.iter().map(|p| format!("“{}”", p.name())).collect::<Vec<_>>().join(", ");
    let Some(h) = hint.map(|h| h.trim().to_lowercase()).filter(|h| !h.is_empty()) else {
        if list.len() == 1 {
            return Ok(list[0].clone());
        }
        if let Some(d) = default_printer() {
            if let Some(p) = list.iter().find(|p| p.queue == d) {
                return Ok(p.clone());
            }
        }
        return Err(format!("Which printer? You have: {names}."));
    };
    if let Some(p) = list.iter().find(|p| p.queue.to_lowercase() == h) {
        return Ok(p.clone());
    }
    let words: Vec<&str> = h.split_whitespace().filter(|w| w.len() >= 2).collect();
    let hits: Vec<&Printer> = list
        .iter()
        .filter(|p| {
            let hay = format!("{} {}", p.queue.replace('_', " "), p.desc).to_lowercase();
            !words.is_empty() && words.iter().all(|w| hay.contains(w))
        })
        .collect();
    match hits.len() {
        1 => Ok(hits[0].clone()),
        0 => Err(format!("I can't find a printer matching “{}”. You have: {names}.", hint.unwrap_or_default())),
        _ => Err(format!("More than one printer matches “{}”: {}. Use more of its name.", hint.unwrap_or_default(), hits.iter().map(|p| format!("“{}”", p.name())).collect::<Vec<_>>().join(", "))),
    }
}

fn list_printers() -> Result<Outcome, String> {
    let list = printers()?;
    if list.is_empty() {
        return done("No printers are set up on this Mac. Say “open printer settings” to add one: most Wi-Fi printers appear automatically (AirPrint).", "lpstat -l -p");
    }
    let default = default_printer();
    let pending = jobs();
    let mut text = String::from("Your printers:\n");
    for p in &list {
        let star = if default.as_deref() == Some(p.queue.as_str()) { " (default)" } else { "" };
        let waiting = pending.iter().filter(|(_, q)| q == &p.queue).count();
        let jobs_text = if waiting > 0 { format!(", {waiting} job{} waiting", if waiting == 1 { "" } else { "s" }) } else { String::new() };
        text.push_str(&format!("  • {}{star}: {}{jobs_text}\n", p.name(), printer_state(p)));
    }
    if !pending.is_empty() {
        text.push_str("\nStuck jobs? Say “cancel all print jobs”.");
    }
    if list.iter().any(|p| !p.enabled || p.alerts.contains("offline")) {
        text.push_str("\nA printer is paused or offline: check it's on and on the same Wi-Fi, then say “fix my printer”.");
    }
    done(text.trim_end(), "lpstat -l -p; lpstat -d; lpstat -o")
}

fn clear_jobs_preview() -> Result<Outcome, String> {
    let pending = jobs();
    if pending.is_empty() {
        return done("There are no print jobs waiting. If the printer still isn't printing, say “fix my printer”.", "lpstat -o");
    }
    let list = printers().unwrap_or_default();
    let name_of = |q: &str| list.iter().find(|p| p.queue == q).map(|p| p.name()).unwrap_or_else(|| q.replace('_', " "));
    let mut per: Vec<(String, usize)> = vec![];
    for (_, q) in &pending {
        match per.iter_mut().find(|(n, _)| n == q) {
            Some(e) => e.1 += 1,
            None => per.push((q.clone(), 1)),
        }
    }
    let summary = per.iter().map(|(q, n)| format!("{n} on {}", name_of(q))).collect::<Vec<_>>().join(", ");
    confirm(
        format!("Cancel all {} waiting print job{} ({summary})? The documents themselves are not deleted, but you'd need to print them again. Pages already sent to the printer may still come out.", pending.len(), if pending.len() == 1 { "" } else { "s" }),
        Action::ClearPrintJobs,
    )
}

fn clear_jobs() -> Result<Outcome, String> {
    let before = jobs().len();
    let result = mac::cmd("/usr/bin/cancel", &["-a"]);
    let after = jobs().len();
    journal::record("print", &format!("Cancelled {} print jobs", before.saturating_sub(after)), Value::Null)?;
    let text = match (after, result) {
        (0, _) => format!("Cancelled {before} print job{}. The queue is empty.", if before == 1 { "" } else { "s" }),
        (n, Err(e)) if e.contains("Forbidden") || e.contains("not-authorized") || e.contains("not authorized") => format!("Cancelled {} job(s); {n} belong to another user and need an administrator to cancel.", before.saturating_sub(n)),
        (n, _) => format!("Cancelled {} job(s), but {n} are still listed. Turn the printer off and on, then ask again.", before.saturating_sub(n)),
    };
    done(text, "cancel -a; lpstat -o")
}

fn printer_uri(queue: &str) -> Option<String> {
    let text = mac::cmd("/usr/bin/lpstat", &["-v", queue]).ok()?;
    text.lines().find_map(|l| l.split_once(": ").map(|(_, u)| u.trim().to_string())).filter(|u| !u.is_empty())
}

/// AirPrint (IPP Everywhere) setup works only for network printers that speak IPP.
fn airprint_ok(uri: &str) -> bool {
    let u = uri.to_lowercase();
    u.starts_with("ipp://") || u.starts_with("ipps://") || (u.starts_with("dnssd://") && (u.contains("._ipp.") || u.contains("._ipps.")))
}

fn fix_printer_preview(hint: Option<&str>) -> Result<Outcome, String> {
    let list = printers()?;
    let p = pick_printer(&list, hint)?;
    let uri = printer_uri(&p.queue).unwrap_or_default();
    let mut steps = vec!["turn its print queue back on and let it accept jobs"];
    if airprint_ok(&uri) {
        steps.push("set it up again with AirPrint at its network address (no driver needed)");
    }
    let text = format!(
        "Fix “{}”? It is {} now.\n\nOSBox will {}. macOS will ask for your administrator password. Waiting jobs are kept.{}\n\nFirst make sure the printer is switched on and on the same Wi-Fi as this Mac.",
        p.name(),
        printer_state(&p),
        steps.join(", then "),
        if airprint_ok(&uri) { " Special settings you chose for this printer (like default paper tray) may go back to normal." } else { "" },
    );
    confirm(text, Action::FixPrinter(Some(p.queue)))
}

fn fix_printer(hint: Option<&str>) -> Result<Outcome, String> {
    let list = printers()?;
    let p = pick_printer(&list, hint)?;
    let uri = printer_uri(&p.queue).unwrap_or_default();
    if p.queue.starts_with('-') || p.queue.chars().any(char::is_control) {
        return Err(format!("The printer name “{}” looks unsafe to pass to the printing tools, so OSBox won't fix it automatically. Use System Settings › Printers & Scanners.", p.queue));
    }
    let q = crate::native::quote(&p.queue);
    let mut script = format!("/usr/sbin/cupsenable {q}; /usr/sbin/cupsaccept {q}");
    if airprint_ok(&uri) {
        script.push_str(&format!(" && /usr/sbin/lpadmin -p {q} -E -v {} -m everywhere", crate::native::quote(&uri)));
    }
    let result = mac::admin(&script, &format!("OSBox wants to reset the printer “{}”.", p.name()));
    let now = printers().ok().and_then(|l| l.into_iter().find(|x| x.queue == p.queue));
    journal::record("printer", &format!("Reset the printer “{}”", p.name()), Value::Null)?;
    match result {
        Ok(_) => {
            let state = now.as_ref().map(printer_state).unwrap_or_else(|| "unknown".into());
            done(
                format!("Reset “{}”. It is now: {state}.\nTry printing again. If it still says offline, turn the printer off and on, and check it's on the same Wi-Fi. If its network address changed, removing and re-adding it in “open printer settings” finds it again.", p.name()),
                format!("admin: {script}"),
            )
        }
        Err(e) if e.starts_with("Cancelled") => Err(e),
        Err(e) => Err({
            // The next step (remove and re-add the printer) happens in Printers & Scanners.
            let _ = mac::show_settings("com.apple.Print-Scan-Settings.extension");
            format!(
            "The queue for “{}” is back on, but macOS couldn't reach the printer to set it up again ({}). Check it's switched on and on the same Wi-Fi, then try again, or remove and re-add it in Printers & Scanners (now open in System Settings).",
            p.name(),
            e.lines().last().unwrap_or(&e)
        )
        }),
    }
}

fn set_default_printer(hint: &str) -> Result<Outcome, String> {
    let list = printers()?;
    if hint.trim().is_empty() {
        let names = list.iter().map(|p| format!("“{}”", p.name())).collect::<Vec<_>>().join(", ");
        return Err(format!("Which printer should be the default? You have: {names}. Say, for example, “make {} my default printer”.", list.first().map(|p| p.name()).unwrap_or_else(|| "Canon".into())));
    }
    let p = pick_printer(&list, Some(hint))?;
    let before = default_printer();
    if before.as_deref() == Some(p.queue.as_str()) {
        return done(format!("“{}” is already your default printer.", p.name()), "lpstat -d");
    }
    mac::cmd("/usr/bin/lpoptions", &["-d", &p.queue])?;
    let after = default_printer();
    if after.as_deref() != Some(p.queue.as_str()) {
        return Err(format!("macOS didn't keep the change (the default is still {}).", after.unwrap_or_else(|| "not set".into())));
    }
    let undo = match &before {
        Some(old) => undo_steps(&[&["/usr/bin/lpoptions", "-d", old]], false, "The previous default printer is back."),
        None => Value::Null,
    };
    journal::record("printer", &format!("Made “{}” the default printer", p.name()), undo)?;
    done(
        format!("“{}” is now your default printer. Say “undo” to switch back.\nIf apps still pick another one, open printer settings and set “Default printer” there (it may be set to “Last Printer Used”).", p.name()),
        format!("lpoptions -d {}; lpstat -d", p.queue),
    )
}

const PRINTABLE: &[&str] = &["pdf", "txt", "text", "jpg", "jpeg", "png", "gif", "tif", "tiff", "heic", "ps", "bmp"];
const IMAGES: &[&str] = &["jpg", "jpeg", "png", "gif", "tif", "tiff", "heic", "bmp", "webp"];

fn ext_of(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

fn kind_matches(p: &Path, kind: Option<&str>) -> bool {
    match kind {
        Some("pdf") => ext_of(p) == "pdf",
        Some("image") => IMAGES.contains(&ext_of(p).as_str()),
        _ => true,
    }
}

fn expand(spec: &str) -> PathBuf {
    if let Some(rest) = spec.strip_prefix("~/") {
        files::home().join(rest)
    } else {
        PathBuf::from(spec)
    }
}

fn finder_selection() -> Option<PathBuf> {
    mac::osa("tell application \"Finder\" to if (count of (get selection)) > 0 then POSIX path of (item 1 of (get selection) as alias)")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_file())
}

/// Files directly inside `dir`, newest first.
fn files_in(dir: &Path) -> Vec<(PathBuf, SystemTime)> {
    let mut out: Vec<(PathBuf, SystemTime)> = fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
                .filter_map(|e| {
                    let m = e.metadata().ok()?;
                    let p = e.path();
                    let partial = matches!(ext_of(&p).as_str(), "crdownload" | "download" | "part");
                    (m.is_file() && !partial).then(|| (p, m.modified().unwrap_or(UNIX_EPOCH)))
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| b.1.cmp(&a.1));
    out
}

/// A file from a path, a name looked up in the usual folders, the Finder selection,
/// or the newest download.
fn resolve_file(spec: Option<&str>, ctx: &Context, kind: Option<&str>) -> Result<PathBuf, String> {
    let home = files::home();
    let mut dirs: Vec<PathBuf> = vec![];
    if let Some(c) = &ctx.cwd {
        dirs.push(c.clone());
    }
    dirs.extend([home.join("Downloads"), home.join("Desktop"), home.join("Documents")]);
    match spec {
        Some(s) if s.starts_with('/') || s.starts_with("~/") => {
            let p = expand(s);
            if p.is_file() {
                Ok(p)
            } else {
                Err(format!("I can't find the file {}.", files::pretty(&p)))
            }
        }
        Some(name) => {
            let want = name.to_lowercase();
            for d in &dirs {
                if let Some((p, _)) = files_in(d).into_iter().find(|(p, _)| p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase() == want)) {
                    return Ok(p);
                }
            }
            for d in &dirs {
                if let Some((p, _)) = files_in(d).into_iter().find(|(p, _)| p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().contains(&want))) {
                    return Ok(p);
                }
            }
            Err(format!("I couldn't find a file called “{name}” in your working folder, Downloads, Desktop or Documents. Type its full path, or drag the file into this window."))
        }
        None => {
            if let Some(p) = finder_selection().filter(|p| kind_matches(p, kind)) {
                return Ok(p);
            }
            files_in(&home.join("Downloads"))
                .into_iter()
                .map(|(p, _)| p)
                .find(|p| kind_matches(p, kind))
                .ok_or_else(|| "Which file? Select it in Finder first, or type its name, for example “print report.pdf”.".to_string())
        }
    }
}

fn print_preview(file: Option<&str>, copies: u8, printer: Option<&str>, kind: Option<&str>, ctx: &Context) -> Result<Outcome, String> {
    let path = resolve_file(file, ctx, kind)?;
    if !PRINTABLE.contains(&ext_of(&path).as_str()) {
        return Err(format!("OSBox can print PDFs, pictures and plain text. To print “{}”, open it in its app and press Command-P.", path.file_name().unwrap_or_default().to_string_lossy()));
    }
    let list = printers()?;
    let p = pick_printer(&list, printer)?;
    let n = copies.clamp(1, 99);
    let text = format!(
        "Print “{}” ({}) on {}: {n} cop{}?{}",
        path.file_name().unwrap_or_default().to_string_lossy(),
        files::pretty(path.parent().unwrap_or(Path::new("/"))),
        p.name(),
        if n == 1 { "y" } else { "ies" },
        if p.enabled { String::new() } else { " Note: this printer is paused, so the job will wait until you say “fix my printer”.".into() }
    );
    confirm(text, Action::PrintFile { file: Some(path.to_string_lossy().into_owned()), copies: n, printer: Some(p.queue), kind: None })
}

fn print_file(file: Option<&str>, copies: u8, printer: Option<&str>, kind: Option<&str>, ctx: &Context) -> Result<Outcome, String> {
    let path = resolve_file(file, ctx, kind)?;
    if !PRINTABLE.contains(&ext_of(&path).as_str()) {
        return Err("OSBox can print PDFs, pictures and plain text. Open other documents in their app and press Command-P.".into());
    }
    let list = printers()?;
    let p = pick_printer(&list, printer)?;
    let n = copies.clamp(1, 99).to_string();
    let path_text = path.to_string_lossy().into_owned();
    let out = mac::cmd("/usr/bin/lp", &["-d", &p.queue, "-n", &n, "--", &path_text]).map_err(|e| format!("The print job wasn't accepted: {e}. Say “fix my printer” if this keeps happening."))?;
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    journal::record("print", &format!("Printed “{name}” ({n} copies) on {}", p.name()), Value::Null)?;
    done(
        format!("Sent “{name}” to {} ({n} cop{}). To stop it, say “cancel all print jobs”.", p.name(), if n == "1" { "y" } else { "ies" }),
        format!("lp -d {} -n {n} -- {path_text} → {out}", p.queue),
    )
}

// ---------------------------------------------------------------------------
// Safety and security
// ---------------------------------------------------------------------------

const BROWSERS: &[(&str, &str)] = &[
    ("com.apple.Safari", "Safari"),
    ("com.google.Chrome", "Google Chrome"),
    ("org.mozilla.firefox", "Firefox"),
    ("com.microsoft.edgemac", "Microsoft Edge"),
    ("com.brave.Browser", "Brave"),
    ("company.thebrowser.Browser", "Arc"),
    ("com.operasoftware.Opera", "Opera"),
    ("com.vivaldi.Vivaldi", "Vivaldi"),
];

const SCAM_TEXT: &str = "That message is a scam. Websites cannot see viruses on your Mac. The page is designed to scare you into calling a number, paying, or installing something.\n  • Don't call the number, don't pay, and don't install anything it offers.\n  • Your Mac is not infected because of this page.\n  • If you already gave someone remote access or payment details: disconnect from the internet, call your bank, and change your Apple Account password from another device.";

/// Running browsers as (bundle id, name). With `quit`, force-quits them.
fn browsers(quit: bool) -> Result<Vec<(String, String)>, String> {
    let ids = BROWSERS.iter().map(|(id, _)| format!("'{id}'")).collect::<Vec<_>>().join(",");
    let script = format!(
        "ObjC.import('AppKit'); var ids=[{ids}]; var apps=$.NSWorkspace.sharedWorkspace.runningApplications; var out=[]; for (var i=0;i<apps.count;i++){{ var a=apps.objectAtIndex(i); var b=ObjC.unwrap(a.bundleIdentifier); if (ids.indexOf(b)>=0) {{ out.push(b+'\\t'+ObjC.unwrap(a.localizedName)); if ({quit}) a.forceTerminate; }} }} out.join('\\n')"
    );
    let text = mac::jxa(&script)?;
    Ok(text
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect())
}

fn scam_preview() -> Result<Outcome, String> {
    let running = browsers(false).unwrap_or_default();
    if running.is_empty() {
        return done(format!("{SCAM_TEXT}\n\nNo web browser is open now, so the page is gone. When you open your browser again, if it offers to restore the old pages, say no."), "NSWorkspace runningApplications");
    }
    let names = running.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>().join(", ");
    confirm(
        format!("{SCAM_TEXT}\n\nTo get rid of the page, OSBox will force-quit {names}{}. Anything unsaved in those browsers (like a half-filled form) will be lost; your bookmarks and passwords are kept.", if running.iter().any(|(id, _)| id == "com.apple.Safari") { ", then open Safari again without the old pages" } else { "" }),
        Action::ScamEscape,
    )
}

fn scam_escape() -> Result<Outcome, String> {
    let closed = browsers(true)?;
    thread::sleep(Duration::from_millis(1500));
    let mut debug = vec!["forceTerminate browsers".to_string()];
    let mut reopened = false;
    if closed.iter().any(|(id, _)| id == "com.apple.Safari") {
        reopened = mac::cmd("/usr/bin/open", &["-F", "-b", "com.apple.Safari"]).is_ok();
        debug.push("open -F -b com.apple.Safari".into());
    }
    let names = closed.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>().join(", ");
    journal::record("scam", &format!("Force-quit {} to close a scam page", if names.is_empty() { "browsers" } else { &names }), Value::Null)?;
    let mut text = if closed.is_empty() { "No browser was open, so the page is gone.".to_string() } else { format!("Closed {names}.") };
    if reopened {
        text.push_str(" Safari is open again without the old pages.");
    }
    let others: Vec<&str> = closed.iter().filter(|(id, _)| id != "com.apple.Safari").map(|(_, n)| n.as_str()).collect();
    if !others.is_empty() {
        text.push_str(&format!(" When you open {} again, if it offers to “Restore” pages, close that offer.", others.join(" or ")));
    }
    text.push_str("\n\nIf scary pop-ups keep appearing even when the browser is closed, a website has notification permission: in Safari choose Settings › Websites › Notifications and remove any site you don't know. Say “is my Mac secure” for a quick check.");
    done(text, debug.join("; "))
}

/// "Display Name" = "macOS 27.2.1"; entries from SoftwareUpdate RecommendedUpdates.
fn parse_update_names(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.trim().strip_prefix("\"Display Name\" = "))
        .map(|v| v.trim_end_matches(';').trim().trim_matches('"').to_string())
        .filter(|v| !v.is_empty())
        .collect()
}

fn security_check() -> Result<Outcome, String> {
    let mut lines = vec![];
    let mut todo = vec![];
    let mut debug = vec![];
    let fv = mac::cmd("/usr/bin/fdesetup", &["status"]).unwrap_or_default();
    debug.push("fdesetup status".to_string());
    if fv.contains("FileVault is On") {
        lines.push("Good: FileVault is on. If your Mac is stolen, nobody can read your files.".to_string());
    } else if fv.contains("Encryption in progress") {
        lines.push("Good: FileVault is turning on (encrypting now).".to_string());
    } else if fv.contains("FileVault is Off") {
        lines.push("Check: FileVault is off. A thief could read your files.".to_string());
        todo.push("Turn on FileVault in System Settings › Privacy & Security › FileVault.");
    }
    let fw = mac::cmd("/usr/libexec/ApplicationFirewall/socketfilterfw", &["--getglobalstate"]).unwrap_or_default();
    debug.push("socketfilterfw --getglobalstate".to_string());
    if fw.contains("enabled") {
        lines.push("Good: the firewall is on.".to_string());
    } else if fw.contains("disabled") {
        lines.push("OK: the firewall is off (macOS's default; fine on a home network). Turn it on if you use public Wi-Fi.".to_string());
    }
    let gk = mac::cmd("/usr/sbin/spctl", &["--status"]).unwrap_or_else(|e| e);
    debug.push("spctl --status".to_string());
    if gk.contains("assessments enabled") {
        lines.push("Good: Gatekeeper is on. macOS checks apps before they open.".to_string());
    } else if gk.contains("disabled") {
        lines.push("Check: Gatekeeper is off, so any app can open without a check.".to_string());
        todo.push("Gatekeeper was turned off with a Terminal command. Ask an IT person to turn it back on (spctl --global-enable).");
    }
    let sip = mac::cmd("/usr/bin/csrutil", &["status"]).unwrap_or_default();
    debug.push("csrutil status".to_string());
    if sip.contains("status: enabled") {
        lines.push("Good: System Integrity Protection is on. Core macOS files are protected.".to_string());
    } else if sip.contains("disabled") {
        lines.push("Check: System Integrity Protection is off. Malware could change macOS itself.".to_string());
        todo.push("System Integrity Protection can only be turned back on from Recovery mode (csrutil enable). Ask an IT person if you didn't turn it off on purpose.");
    }
    let su = "/Library/Preferences/com.apple.SoftwareUpdate";
    let auto_install = mac::read_default(su, "AutomaticallyInstallMacOSUpdates", false);
    let security_responses = mac::read_default(su, "CriticalUpdateInstall", false);
    let pending = mac::read_default(su, "RecommendedUpdates", false).map(|t| parse_update_names(&t)).unwrap_or_default();
    debug.push(format!("defaults read {su}"));
    let version = mac::cmd("/usr/bin/sw_vers", &["-productVersion"]).unwrap_or_default();
    let os_updates: Vec<&String> = pending.iter().filter(|n| n.to_lowercase().contains("macos") || n.to_lowercase().contains("security")).collect();
    if os_updates.is_empty() {
        lines.push(format!("Good: no macOS update was waiting at the last check (you have macOS {version})."));
    } else {
        lines.push(format!("Check: an update is waiting: {}.", os_updates.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")));
        todo.push("Install it in System Settings › General › Software Update. Updates fix security holes.");
    }
    if auto_install.as_deref() == Some("0") || security_responses.as_deref() == Some("0") {
        lines.push("Check: automatic security updates are off.".to_string());
        todo.push("In System Settings › General › Software Update, click the ⓘ next to Automatic Updates and turn on “Install Security Responses and system files”.");
    }
    let mut text = format!("Security check:\n{}", lines.iter().map(|l| format!("  • {l}")).collect::<Vec<_>>().join("\n"));
    if todo.is_empty() {
        text.push_str("\n\nYour Mac's main protections are on. Macs don't need extra antivirus apps for most people: the built-in XProtect checks for known malware automatically.");
    } else {
        text.push_str(&format!("\n\nWhat to do:\n{}", todo.iter().map(|l| format!("  • {l}")).collect::<Vec<_>>().join("\n")));
        // Exactly one fix that's done in System Settings: open that page.
        let page = match todo.as_slice() {
            [one] if one.contains("FileVault") => Some("com.apple.settings.PrivacySecurity.extension"),
            [one] if one.contains("Software Update") => Some("com.apple.Software-Update-Settings.extension"),
            [a, b] if a.contains("Software Update") && b.contains("Software Update") => Some("com.apple.Software-Update-Settings.extension"),
            _ => None,
        };
        if page.is_some_and(mac::show_settings) {
            text.push_str("\n\nI opened that page in System Settings.");
        }
    }
    done(text, debug.join("; "))
}

/// Quoted strings from `mdls -name kMDItemWhereFroms`.
fn parse_where_froms(text: &str) -> Vec<String> {
    let mut out = vec![];
    let mut rest = text;
    while let Some(start) = rest.find('"') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('"') else { break };
        let s = &after[..end];
        if !s.is_empty() {
            out.push(s.to_string());
        }
        rest = &after[end + 1..];
    }
    out
}

/// "0083;6b0c457c;Chrome;UUID" → ("Chrome", seconds since 1970).
fn parse_quarantine(text: &str) -> (Option<String>, Option<u64>) {
    let parts: Vec<&str> = text.trim().split(';').collect();
    let time = parts.get(1).and_then(|h| u64::from_str_radix(h, 16).ok()).filter(|t| *t > 0);
    let agent = parts.get(2).map(|a| a.trim().to_string()).filter(|a| !a.is_empty()).map(|a| match a.as_str() {
        "sharingd" => "AirDrop".to_string(),
        "com.apple.Safari" => "Safari".to_string(),
        _ => a,
    });
    (agent, time)
}

fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.rsplit_once('@').map(|(_, h)| h).unwrap_or(host).trim_start_matches("www.").to_string()
}

fn shorten(url: &str) -> String {
    if url.chars().count() > 90 {
        format!("{}…", url.chars().take(90).collect::<String>())
    } else {
        url.to_string()
    }
}

fn where_from(file: Option<&str>, ctx: &Context) -> Result<Outcome, String> {
    let path = resolve_file(file, ctx, None)?;
    let p = path.to_string_lossy().into_owned();
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let froms = mac::cmd("/usr/bin/mdls", &["-name", "kMDItemWhereFroms", &p]).map(|t| parse_where_froms(&t)).unwrap_or_default();
    let (agent, time) = mac::cmd("/usr/bin/xattr", &["-p", "com.apple.quarantine", &p]).map(|t| parse_quarantine(&t)).unwrap_or((None, None));
    let mut text = format!("“{name}” ({})", files::pretty(path.parent().unwrap_or(Path::new("/"))));
    if froms.is_empty() && agent.is_none() {
        text.push_str(" has no download record. It was probably made on this Mac, copied from a drive, or unpacked from a zip file.");
        return done(text, format!("mdls -name kMDItemWhereFroms; xattr -p com.apple.quarantine {p}"));
    }
    match (&agent, time) {
        (Some(a), Some(t)) => {
            let w = files::when(t);
            let at = if w.starts_with(|c: char| c.is_ascii_digit()) { format!("on {w}") } else { w };
            text.push_str(&format!(" came to this Mac through {a}, {at}."));
        }
        (Some(a), None) => text.push_str(&format!(" came to this Mac through {a}.")),
        (None, _) => text.push_str(" was downloaded."),
    }
    if let Some(first) = froms.first() {
        text.push_str(&format!("\nWebsite: {}\nFull address: {}", host_of(first), shorten(first)));
        if let Some(page) = froms.get(1) {
            text.push_str(&format!("\nFrom the page: {}", shorten(page)));
        }
    }
    text.push_str("\n\nThis information travels with the file and can be faked (for example inside a zip or disk image), so treat it as a hint, not proof. If you don't recognise the website, or didn't download this yourself, don't open the file: move it to the Trash.");
    done(text, format!("mdls -name kMDItemWhereFroms; xattr -p com.apple.quarantine {p}"))
}

// ---------------------------------------------------------------------------
// Backups
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Default)]
struct Dest {
    name: String,
    kind: String,
    mount: Option<String>,
}

/// Parses `tmutil destinationinfo`.
fn parse_destinations(text: &str) -> Vec<Dest> {
    let mut out: Vec<Dest> = vec![];
    for line in text.lines() {
        let Some((k, v)) = line.split_once(':') else { continue };
        let (k, v) = (k.trim(), v.trim().to_string());
        match k {
            "Name" => out.push(Dest { name: v, ..Default::default() }),
            "Kind" => {
                if let Some(d) = out.last_mut() {
                    d.kind = v;
                }
            }
            "Mount Point" => {
                if let Some(d) = out.last_mut() {
                    d.mount = Some(v);
                }
            }
            _ => {}
        }
    }
    out
}

/// `tmutil status` "Key = value;" lines.
fn status_field(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let (k, v) = l.trim().split_once(" = ")?;
        (k.trim().trim_matches('"') == key).then(|| v.trim().trim_end_matches(';').trim().trim_matches('"').to_string())
    })
}

/// Seconds since 1970 for a UTC date and time.
fn epoch_utc(y: i64, m: i64, d: i64, hh: i64, mm: i64, ss: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    (era * 146097 + doe - 719468) * 86400 + hh * 3600 + mm * 60 + ss
}

/// All "YYYY-MM-DD HH:MM:SS +0000" dates in `defaults read` output, as epoch seconds.
fn find_dates(text: &str) -> Vec<u64> {
    let b = text.as_bytes();
    let mut out = vec![];
    let digit = |i: usize| b.get(i).is_some_and(|c| c.is_ascii_digit());
    let num = |s: usize, n: usize| text.get(s..s + n).and_then(|t| t.parse::<i64>().ok());
    let mut i = 0;
    while i + 25 <= b.len() {
        let shape = (0..4).all(|k| digit(i + k)) && b[i + 4] == b'-' && digit(i + 5) && digit(i + 6) && b[i + 7] == b'-' && digit(i + 8) && digit(i + 9)
            && b[i + 10] == b' ' && digit(i + 11) && digit(i + 12) && b[i + 13] == b':' && digit(i + 14) && digit(i + 15) && b[i + 16] == b':'
            && digit(i + 17) && digit(i + 18) && &b[i + 19..i + 25] == b" +0000";
        if shape {
            if let (Some(y), Some(mo), Some(d), Some(h), Some(mi), Some(s)) = (num(i, 4), num(i + 5, 2), num(i + 8, 2), num(i + 11, 2), num(i + 14, 2), num(i + 17, 2)) {
                let t = epoch_utc(y, mo, d, h, mi, s);
                if t > 0 {
                    out.push(t as u64);
                }
            }
            i += 25;
        } else {
            i += 1;
        }
    }
    out
}

/// "…/2026-11-29-101500.backup" (local time) from `tmutil latestbackup`.
fn backup_name_date(text: &str) -> Option<String> {
    let last = text.lines().last()?.trim().trim_end_matches('/');
    let name = last.rsplit('/').next()?.trim_end_matches(".backup").trim_end_matches(".previous");
    let b = name.as_bytes();
    if name.len() == 17 && b[4] == b'-' && b[7] == b'-' && b[10] == b'-' && name.chars().filter(|c| c.is_ascii_digit()).count() == 14 {
        Some(format!("{} {}:{}", &name[..10], &name[11..13], &name[13..15]))
    } else {
        None
    }
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn phase_plain(phase: &str) -> &'static str {
    match phase {
        "Starting" | "MountingBackupVol" | "MountingDiskImage" | "PreparingSourceVolumes" => "getting ready",
        "FindingChanges" | "FindingBackupVol" => "looking for changed files",
        "Copying" => "copying files",
        "ThinningPreBackup" | "ThinningPostBackup" | "DeletingOldBackups" => "making room by removing old backups",
        "Finishing" | "Stopping" => "finishing",
        _ => "working",
    }
}

fn backup_status() -> Result<Outcome, String> {
    let dest_text = mac::cmd("/usr/bin/tmutil", &["destinationinfo"]).unwrap_or_default();
    let dests = parse_destinations(&dest_text);
    if dests.is_empty() {
        let opened = mac::show_settings("com.apple.Time-Machine-Settings.extension");
        return done(
            format!("Time Machine isn't set up, so this Mac is not being backed up. Plug in an external drive (at least as big as your Mac's disk){}.", if opened { ", then click Add Backup Disk in the Time Machine settings I opened" } else { " and say “set up backups”" }),
            "tmutil destinationinfo",
        );
    }
    let mut text = format!(
        "Backup disk: {}.",
        dests.iter().map(|d| format!("“{}”{}", d.name, if d.kind == "Network" { " (on the network)" } else { "" })).collect::<Vec<_>>().join(", ")
    );
    let status = mac::cmd("/usr/bin/tmutil", &["status"]).unwrap_or_default();
    if status_field(&status, "Running").as_deref() == Some("1") {
        let pct = status_field(&status, "Percent").and_then(|p| p.parse::<f64>().ok()).filter(|p| *p >= 0.0).map(|p| if p <= 1.0 { p * 100.0 } else { p });
        let phase = status_field(&status, "BackupPhase").map(|p| phase_plain(&p)).unwrap_or("working");
        text.push_str(&format!("\nA backup is running now: {phase}{}.", pct.map(|p| format!(", {p:.0}% done")).unwrap_or_default()));
    }
    let prefs = mac::cmd("/usr/bin/defaults", &["read", "/Library/Preferences/com.apple.TimeMachine"]).unwrap_or_default();
    let mut debug = "tmutil destinationinfo; tmutil status; defaults read /Library/Preferences/com.apple.TimeMachine".to_string();
    match find_dates(&prefs).into_iter().max() {
        Some(t) => {
            let days = now_secs().saturating_sub(t) / 86400;
            text.push_str(&format!("\nLast backup: {}.", files::when(t)));
            if days >= 7 {
                text.push_str(&format!(" That's {days} days ago: connect your backup disk and say “back up now”."));
            }
        }
        None => {
            debug.push_str("; tmutil latestbackup");
            match mac::cmd("/usr/bin/tmutil", &["latestbackup"]).ok().as_deref().and_then(backup_name_date) {
                Some(d) => text.push_str(&format!("\nLast backup: {d}.")),
                None => text.push_str("\nI couldn't read the date of the last backup (macOS needs Full Disk Access for that, or the backup disk isn't connected). Click the Time Machine icon in the menu bar or open “set up backups” to see it."),
            }
        }
    }
    match prefs.lines().find_map(|l| l.trim().strip_prefix("AutoBackup = ").map(|v| v.trim_end_matches(';').trim().to_string())) {
        Some(v) if v == "0" => {
            let opened = mac::show_settings("com.apple.Time-Machine-Settings.extension");
            text.push_str(if opened { "\nAutomatic backups are OFF: turn them on in the Time Machine settings I opened (Options › Back up frequency)." } else { "\nAutomatic backups are OFF: turn them on in “set up backups”." });
        }
        Some(_) => text.push_str("\nAutomatic backups are on (every hour while the disk is connected)."),
        None => {}
    }
    done(text, debug)
}

fn backup_now() -> Result<Outcome, String> {
    let dests = parse_destinations(&mac::cmd("/usr/bin/tmutil", &["destinationinfo"]).unwrap_or_default());
    if dests.is_empty() {
        return done("Time Machine isn't set up yet, so there's nowhere to back up to. Plug in an external drive and say “set up backups”.", "tmutil destinationinfo");
    }
    let status = mac::cmd("/usr/bin/tmutil", &["status"]).unwrap_or_default();
    if status_field(&status, "Running").as_deref() == Some("1") {
        return done("A backup is already running. Say “when was my last backup” to see its progress.", "tmutil status");
    }
    if let Err(e) = mac::cmd("/usr/bin/tmutil", &["startbackup"]) {
        return Err(format!("Time Machine couldn't start a backup ({e}). Make sure your backup disk “{}” is connected, then try again.", dests[0].name));
    }
    thread::sleep(Duration::from_secs(3));
    let after = mac::cmd("/usr/bin/tmutil", &["status"]).unwrap_or_default();
    journal::record("backup", "Started a Time Machine backup", Value::Null)?;
    let text = if status_field(&after, "Running").as_deref() == Some("1") {
        format!("A backup to “{}” has started. You can keep working; say “when was my last backup” to check on it.", dests[0].name)
    } else {
        format!("I asked Time Machine to back up to “{}”, but it hasn't started yet. If your backup disk isn't connected, plug it in: the backup starts on its own.", dests[0].name)
    };
    done(text, "tmutil startbackup; tmutil status")
}

#[cfg(test)]
mod tests {
    use super::super::router::normalize;
    use super::*;

    /// Real-drive check, run by hand against a scratch disk image:
    /// OSBOX_TEST_DISK=diskN OSBOX_TEST_EXPECT=backup|locked|none cargo test -- --ignored apfs_blocker_real
    #[test]
    #[ignore]
    fn apfs_blocker_real_disk() {
        let disk = std::env::var("OSBOX_TEST_DISK").unwrap();
        let expect = std::env::var("OSBOX_TEST_EXPECT").unwrap();
        let got = apfs_blocker(&disk);
        println!("{disk}: {got:?}");
        match expect.as_str() {
            "backup" => assert!(got.unwrap().contains("Time Machine")),
            "locked" => assert!(got.unwrap().contains("locked")),
            _ => assert!(got.is_none()),
        }
    }

    #[test]
    #[ignore]
    fn disk_identity_print() {
        println!("ID={}", disk_identity(&std::env::var("OSBOX_TEST_DISK").unwrap()));
    }

    #[test]
    fn disk_identity_is_stable() {
        let boot = boot_whole().unwrap();
        let a = disk_identity(&boot);
        assert!(!a.is_empty());
        assert_eq!(a, disk_identity(&boot));
    }

    fn rt(s: &str) -> Option<Action> {
        route(&normalize(s))
    }

    #[test]
    fn drive_routes() {
        assert_eq!(rt("what drives are connected"), Some(Action::ListDrives));
        assert_eq!(rt("my USB isn't showing up"), Some(Action::ListDrives));
        assert_eq!(rt("list external drives"), Some(Action::ListDrives));
        assert_eq!(rt("eject my USB"), Some(Action::Eject(None)));
        assert_eq!(rt("safely remove the external drive"), Some(Action::Eject(None)));
        assert_eq!(rt("eject Kingston"), Some(Action::Eject(Some("Kingston".into()))));
        assert_eq!(rt("eject all drives"), Some(Action::Eject(Some("*".into()))));
        assert_eq!(rt("drives"), Some(Action::ListDrives));
        assert_eq!(rt("disk not ejected properly"), Some(Action::WhyCantEject(None)));
        assert_eq!(rt("my drive won't eject"), Some(Action::WhyCantEject(None)));
        assert_eq!(rt("why can't I copy files to my usb"), Some(Action::WhyReadOnly(None)));
        assert_eq!(rt("wipe my usb"), Some(Action::FormatForBoth { drive: None, label: None }));
        assert_eq!(rt("it says disk in use"), Some(Action::WhyCantEject(None)));
        assert_eq!(rt("why can't I eject my drive"), Some(Action::WhyCantEject(None)));
        assert_eq!(rt("can't copy to my drive"), Some(Action::WhyReadOnly(None)));
        assert_eq!(rt("my USB stick is read only"), Some(Action::WhyReadOnly(None)));
        assert_eq!(rt("which format for mac and windows"), Some(Action::FormatAdvice));
        assert_eq!(rt("what format should my usb drive be"), Some(Action::FormatAdvice));
        assert_eq!(rt("format my USB for both"), Some(Action::FormatForBoth { drive: None, label: None }));
        assert_eq!(rt("erase the drive \"SANDISK\" and name it PHOTOS"), Some(Action::FormatForBoth { drive: Some("SANDISK".into()), label: Some("PHOTOS".into()) }));
        assert_eq!(rt("is my drive OK"), Some(Action::CheckDrive(None)));
        assert_eq!(rt("check my external disk for errors"), Some(Action::CheckDrive(None)));
        assert_eq!(rt("is my SSD healthy"), Some(Action::MacDiskHealth));
        assert_eq!(rt("check the internal drive health"), Some(Action::MacDiskHealth));
    }

    #[test]
    fn printer_routes() {
        assert_eq!(rt("what printers do I have"), Some(Action::ListPrinters));
        assert_eq!(rt("list printers"), Some(Action::ListPrinters));
        assert_eq!(rt("cancel all print jobs"), Some(Action::ClearPrintJobs));
        assert_eq!(rt("clear the stuck print queue"), Some(Action::ClearPrintJobs));
        assert_eq!(rt("fix my printer"), Some(Action::FixPrinter(None)));
        assert_eq!(rt("my printer says offline"), Some(Action::FixPrinter(None)));
        assert_eq!(rt("make Canon my default"), Some(Action::DefaultPrinter("Canon".into())));
        assert_eq!(rt("set the default printer to HP"), Some(Action::DefaultPrinter("HP".into())));
        assert_eq!(
            rt("print this PDF twice"),
            Some(Action::PrintFile { file: None, copies: 2, printer: None, kind: Some("pdf".into()) })
        );
        assert_eq!(
            rt("print report.pdf 3 copies on the Canon"),
            Some(Action::PrintFile { file: Some("report.pdf".into()), copies: 3, printer: Some("Canon".into()), kind: None })
        );
        assert_eq!(rt("open printer settings"), Some(Action::PrinterSettings));
        assert_eq!(rt("add a printer"), Some(Action::PrinterSettings));
        assert_eq!(rt("stop printing"), Some(Action::ClearPrintJobs));
        assert_eq!(rt("my printer is not working"), Some(Action::FixPrinter(None)));
        assert_eq!(rt("what is my default printer"), Some(Action::ListPrinters));
    }

    #[test]
    fn security_and_backup_routes() {
        assert_eq!(rt("a website says I have a virus"), Some(Action::ScamEscape));
        assert_eq!(rt("scam pop-up won't close"), Some(Action::ScamEscape));
        assert_eq!(rt("is my Mac secure"), Some(Action::SecurityCheck));
        assert_eq!(rt("do I have a virus"), Some(Action::SecurityCheck));
        assert_eq!(rt("is filevault on"), Some(Action::SecurityCheck));
        assert_eq!(rt("where did this download come from"), Some(Action::WhereFrom(None)));
        assert_eq!(rt("where was invoice.pdf downloaded from"), Some(Action::WhereFrom(Some("invoice.pdf".into()))));
        assert_eq!(rt("when was my last backup"), Some(Action::BackupStatus));
        assert_eq!(rt("is time machine working"), Some(Action::BackupStatus));
        assert_eq!(rt("time machine"), Some(Action::BackupStatus));
        assert_eq!(rt("am i backed up"), Some(Action::BackupStatus));
        assert_eq!(rt("back up now"), Some(Action::BackupNow));
        assert_eq!(rt("start a backup"), Some(Action::BackupNow));
        assert_eq!(rt("set up backups"), Some(Action::BackupSettings));
        assert_eq!(rt("open time machine settings"), Some(Action::BackupSettings));
    }

    #[test]
    fn leaves_other_requests_alone() {
        for s in [
            "turn wifi off", "is wifi on", "increase sound", "mute", "brightness up", "turn on low power mode", "empty trash", "open downloads",
            "find pdf files in downloads", "find files named invoice", "show me files in this folder", "what is my ip", "public ip", "open safari",
            "what did you change", "undo", "help", "git status", "how much space do I have", "what's taking up my storage", "list local backups using space",
            "remove local snapshots", "what mac do I have", "is my firewall on", "turn on bluetooth", "take a screenshot", "print screen",
            "print hello world in python", "make chrome my default browser", "back up my iphone", "open google drive", "how big is my trash",
            "find big videos on my external drive", "show files on my usb", "open disk utility", "is my wifi secure", "print working directory",
            "print a test page", "set safari as my default browser", "where did my download go", "erase my mac", "copy files to usb",
        ] {
            assert_eq!(rt(s), None, "{s:?} should not be claimed by devices");
        }
    }

    #[test]
    fn full_router_still_routes_core_and_ours() {
        use super::super::{router::route as full, Routed};
        assert!(matches!(full("eject my USB"), Some(Routed::Act(Act::Devices(Action::Eject(None))))));
        assert!(matches!(full("turn wifi off"), Some(Routed::Act(Act::WifiSet(false)))));
        assert!(matches!(full("don't eject my usb"), Some(Routed::Reply(_))));
        match full("how do I eject my usb") {
            Some(Routed::Reply(t)) => assert!(t.contains("eject my USB")),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn diskutil_parsing() {
        let text = "   Device Identifier:         disk4s1\n   Volume Name:               KINGSTON\n   Mount Point:               /Volumes/KINGSTON\n   File System Personality:   NTFS\n   Disk Size:                 62.0 GB (62008590336 Bytes) (exactly 121110528 512-Byte-Units)\n   Volume Free Space:         10.5 GB (10500000000 Bytes) (exactly 1 512-Byte-Units)\n   Volume Read-Only:          Yes (read-only mount flag set)\n   Part of Whole:             disk4\n   Device Location:           External\n   Protocol:                  USB\n";
        let i = Info::parse(text);
        assert_eq!(i.get("Volume Name"), Some("KINGSTON"));
        assert_eq!(i.bytes("Disk Size"), Some(62008590336));
        assert!(i.yes("Volume Read-Only"));
        let d = drive_from(&i, &Info::default(), Some(PathBuf::from("/Volumes/KINGSTON")));
        assert_eq!((d.whole.as_str(), d.fs.as_str(), d.free), ("disk4", "NTFS", Some(10500000000)));
        assert!(read_only_reason(&d).contains("Windows (NTFS)"));
        assert!(describe_drive(&d).contains("62.01 GB USB drive"));
        assert_eq!(whole_of("disk4s2"), "disk4");
        assert_eq!(whole_of("/dev/disk12s1s1"), "disk12");
        assert_eq!(volume_whole(&Info::parse("APFS Physical Store: disk7s2\nPart of Whole: disk8")), Some("disk7".into()));
        assert_eq!(list_ids("/dev/disk4 (external, physical):\n   #: TYPE\n/dev/disk6 (external, physical):\n"), vec!["disk4", "disk6"]);
        assert_eq!(bytes_in("1.0 TB (1000204886016 Bytes)"), Some(1000204886016));
        assert_eq!(bytes_in("Yes"), None);
        assert!(is_internal(&Info::parse("Device Location: Internal"), &Info::default()));
    }

    #[test]
    fn drive_picking_and_format_helpers() {
        let a = Drive { name: "KINGSTON".into(), whole: "disk4".into(), ..Default::default() };
        let b = Drive { name: "Backup Photos".into(), whole: "disk5".into(), ..Default::default() };
        let both = vec![a.clone(), b.clone()];
        assert_eq!(pick_drive(&[a.clone()], None, "eject").unwrap().name, "KINGSTON");
        assert!(pick_drive(&both, None, "eject").unwrap_err().contains("Which drive"));
        assert_eq!(pick_drive(&both, Some("photos"), "eject").unwrap().name, "Backup Photos");
        assert!(pick_drive(&both, Some("sandisk"), "eject").is_err());
        assert!(pick_drive(&[], None, "eject").is_err());
        assert_eq!(sanitize_label("my photos/2024!"), "MY PHOTOS20");
        assert_eq!(sanitize_label("///"), "USB");
        assert_eq!(scheme_for(64_000_000_000), "MBR");
        assert_eq!(scheme_for(4_000_000_000_000), "GPT");
        assert_eq!(name_hint("eject my USB please", DRIVE_WORDS), None);
        assert_eq!(name_hint("format the drive called Lexar for both mac and windows", DRIVE_WORDS), Some("Lexar".into()));
        assert_eq!(label_slot("format my usb and call it Holiday"), Some("Holiday".into()));
        assert_eq!(parse_lsof("p123\ncPreview\nfcwd\np124\ncmds_stores\np125\ncPreview\n"), vec!["Preview".to_string(), "Spotlight (macOS is indexing the drive)".to_string()]);
        assert!(fs_plain("ExFAT").contains("Mac and Windows"));
        assert!(fs_plain("MS-DOS FAT32").contains("4 GB"));
        assert!(smart_verdict("Verified").starts_with("healthy"));
        assert!(smart_verdict("Failing").contains("FAILING"));
    }

    #[test]
    fn printer_parsing() {
        let text = "printer HP_Color_LaserJet is idle.  enabled since Tue Oct 13 19:42:22 2026\n\tForm mounted:\n\tDescription: HP Color LaserJet MFP\n\tAlerts: none\nprinter Canon_TS5000 disabled since Mon Nov 30 10:00:00 2026 -\n\tPaused\n\tDescription: Canon TS5000 series\n\tAlerts: offline-report\n";
        let list = parse_printers(text);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name(), "HP Color LaserJet MFP");
        assert!(list[0].enabled);
        assert!(!list[1].enabled);
        assert_eq!(list[1].reason, "Paused");
        assert!(printer_state(&list[1]).contains("offline"));
        assert_eq!(pick_printer(&list, Some("canon")).unwrap().queue, "Canon_TS5000");
        assert_eq!(pick_printer(&list, Some("hp")).unwrap().queue, "HP_Color_LaserJet");
        assert!(pick_printer(&list, Some("epson")).is_err());
        assert_eq!(parse_default("system default destination: HP_Color_LaserJet\n"), Some("HP_Color_LaserJet".into()));
        assert_eq!(parse_default("no system default destination"), None);
        assert_eq!(parse_jobs("Canon_TS5000-12   ada   10240   Mon Nov 30 10:00:00 2026\n"), vec![("Canon_TS5000-12".to_string(), "Canon_TS5000".to_string())]);
        assert!(airprint_ok("dnssd://HP%20Color._ipps._tcp.local./?uuid=1"));
        assert!(airprint_ok("ipp://192.168.1.20/ipp/print"));
        assert!(!airprint_ok("usb://Canon/TS5000?serial=1"));
        assert_eq!(alert_plain("none"), None);
        assert!(alert_plain("media-empty-error").unwrap().contains("paper"));
    }

    #[test]
    fn slot_helpers() {
        assert_eq!(copies(&normalize("print it twice")), 2);
        assert_eq!(copies(&normalize("print 4 copies of report.pdf")), 4);
        assert_eq!(copies(&normalize("print this three times")), 3);
        assert_eq!(copies(&normalize("print report.pdf")), 1);
        assert_eq!(file_slot("print ~/Desktop/a.pdf now"), Some("~/Desktop/a.pdf".into()));
        assert_eq!(file_slot("print \"My Report.pdf\""), Some("My Report.pdf".into()));
        assert_eq!(file_slot("print notes.txt."), Some("notes.txt".into()));
        assert_eq!(file_slot("print this pdf"), None);
        assert_eq!(print_on("print report.pdf on both sides"), None);
        assert_eq!(print_on("print it using the Brother"), Some("Brother".into()));
    }

    #[test]
    fn security_and_backup_parsing() {
        assert_eq!(parse_where_froms("kMDItemWhereFroms = (\n    \"https://example.com/a.zip\",\n    \"https://example.com/\"\n)"), vec!["https://example.com/a.zip".to_string(), "https://example.com/".to_string()]);
        assert!(parse_where_froms("kMDItemWhereFroms = (null)").is_empty());
        assert_eq!(parse_quarantine("0081;6b0c457c;Chrome;7F99"), (Some("Chrome".into()), Some(0x6b0c457c)));
        assert_eq!(parse_quarantine("0081;00000000;sharingd;"), (Some("AirDrop".into()), None));
        assert_eq!(host_of("https://www.example.com:443/path?q=1"), "example.com:443");
        assert_eq!(parse_update_names("(\n {\n \"Display Name\" = \"macOS 27.2.1\";\n \"Display Version\" = \"27.2.1\";\n }\n)"), vec!["macOS 27.2.1".to_string()]);
        let dests = parse_destinations("====\nName          : Backup\nKind          : Local\nMount Point   : /Volumes/Backup\nID            : 1234\n");
        assert_eq!(dests, vec![Dest { name: "Backup".into(), kind: "Local".into(), mount: Some("/Volumes/Backup".into()) }]);
        assert!(parse_destinations("tmutil: No destinations configured.").is_empty());
        let st = "Backup session status:\n{\n    BackupPhase = Copying;\n    Percent = \"0.25\";\n    Running = 1;\n}";
        assert_eq!(status_field(st, "Running").as_deref(), Some("1"));
        assert_eq!(status_field(st, "Percent").as_deref(), Some("0.25"));
        assert_eq!(phase_plain("Copying"), "copying files");
        assert_eq!(epoch_utc(1970, 1, 1, 0, 0, 0), 0);
        assert_eq!(epoch_utc(2026, 11, 30, 0, 0, 0), 1_795_996_800);
        assert_eq!(find_dates("SnapshotDates = (\n \"2026-11-29 10:00:00 +0000\",\n \"2026-11-30 00:00:00 +0000\"\n);").into_iter().max(), Some(1_795_996_800));
        assert_eq!(backup_name_date("/Volumes/.timemachine/x/2026-11-29-101500.backup"), Some("2026-11-29 10:15".into()));
        assert_eq!(backup_name_date("Failed to mount backup destination"), None);
    }

    #[test]
    fn say_it_phrases_route_back() {
        for a in [
            Action::ListDrives, Action::Eject(None), Action::WhyCantEject(None), Action::WhyReadOnly(None), Action::FormatAdvice,
            Action::FormatForBoth { drive: None, label: None }, Action::CheckDrive(None), Action::MacDiskHealth, Action::ListPrinters,
            Action::ClearPrintJobs, Action::FixPrinter(None), Action::PrinterSettings, Action::ScamEscape, Action::SecurityCheck,
            Action::WhereFrom(None), Action::BackupStatus, Action::BackupNow, Action::BackupSettings,
        ] {
            let phrase = say_it(&a).unwrap();
            assert_eq!(rt(&phrase), Some(a.clone()), "{phrase:?}");
        }
    }
}

#[cfg(test)]
mod erase_guard_tests {
    use super::*;

    #[test]
    fn labels_never_start_with_a_dash() {
        assert_eq!(sanitize_label("-X"), "X");
        assert_eq!(sanitize_label("--rm"), "RM");
        assert_eq!(sanitize_label("---"), "USB");
    }

    #[test]
    fn startup_disk_containers_are_not_blocked_by_role_check() {
        // disk0 is the internal disk here; its APFS volumes are System/Preboot,
        // not Backup, so the role check alone doesn't refuse it (other guards do).
        assert!(apfs_blocker("disk999").is_none());
    }
}
