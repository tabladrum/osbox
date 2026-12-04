//! Settings, privacy, windows and keyboard: ACTIONS.md sections 5, 12, 17 and 24.
//! Interface used by actions/mod.rs: route → start (preview or run) → run.
//!
//! Preference changes go through `mac::set_default` (or `set_many` below for
//! settings stored under several keys), which reads the value back and journals
//! the old one so "undo" works. Settings macOS protects (Accessibility, Focus,
//! notifications…) open the exact System Settings page and say what to click.
use super::{
    done, files, journal, mac,
    router::{self, Req},
    undo_steps, Act, Context, Level, Outcome, Place,
};
use serde_json::Value;
use std::{
    ffi::{c_char, c_void, CStr},
    path::{Path, PathBuf},
    ptr::{addr_of, null},
    thread,
    time::Duration,
};

/// What to do with an on/off setting.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum Sw {
    On,
    Off,
    Toggle,
    Check,
}

/// More/less of something (screen scale, Dock size, pointer speed, key repeat).
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum Step {
    More,
    Less,
    Check,
}

/// Settings macOS doesn't let apps change: OSBox opens the page and says what to click.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum Guide {
    Focus,
    Contrast,
    PointerSize,
    Zoom,
    VoiceOver,
    LockPassword,
    BatteryPercent,
    LanguageRegion,
    Dictation,
    TextReplacements,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum DockChange {
    Check,
    AutoHide(bool),
    Size(Step),
    Magnify(bool),
    Position(#[serde(deserialize_with = "crate::actions::typed::static_str")] crate::actions::typed::Fixed),
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum CapsMap {
    Check,
    Nothing,
    Escape,
    Control,
    Normal,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum Action {
    // 5. Everyday settings
    DarkMode(Sw),
    NaturalScroll(Sw),
    TapToClick(Sw),
    ClickDesktop(Sw),
    ScreenScale(Step),
    /// None: the standard ~/Pictures/Screenshots folder.
    ScreenshotFolder(Option<Place>),
    ScreenshotWhere,
    /// None: report the current format.
    ScreenshotFormat(Option<String>),
    /// Index into PAGES.
    OpenPage(usize),
    Guide(Guide),
    /// Per-app notifications; the app name when given.
    Notifications(Option<String>),
    /// None: report the microphone level.
    MicLevel(Option<Level>),
    /// None: list outputs; Some(name): switch to it.
    SoundOutput(Option<String>),
    NightShift(Sw),
    Dock(DockChange),
    StageManager(Sw),
    PointerSpeed(Step),
    AlertSounds(Sw),
    AutoCorrect(Sw),
    SmartQuotes(Sw),
    Clock,
    /// Turn on network time; optionally set a time zone (validated name).
    ClockFix(Option<String>),
    /// None: report the colour.
    AccentColor(Option<String>),
    /// None: use the picture selected in Finder.
    Wallpaper(Option<PathBuf>),
    /// Minutes of inactivity; 0 = never; None = report.
    ScreenSaver(Option<u32>),
    HotCorners(Sw),
    ScrollBars(Sw),
    ClockSeconds(Sw),
    KeyRepeat(Step),
    StartupChime(Sw),
    // 12. Permissions and privacy (index into PERMS)
    PrivacyPage { perm: usize, app: Option<String> },
    PrivacyReset { perm: usize, app: Option<String> },
    PrivacyExplain(usize),
    // 17. Windows and desktop
    ShowDesktop,
    SideBySide(String, String),
    FindWindows(Option<String>),
    // 24. Keyboard, input and language
    /// None: which keyboard is in use; Some(language or layout name).
    Keyboard(Option<String>),
    Emoji,
    TypeChar(Option<String>),
    CapsLock(CapsMap),
    FnKeys(Sw),
}

/// Help topic: (title, words that select it in "help <topic>", examples).
pub const HELP: (&str, &[&str], &str) = (
    "Settings, privacy, windows and keyboard",
    &["settings", "privacy", "permission", "keyboard", "windows", "dock", "dark", "screen", "trackpad"],
    "Appearance and screen
  turn on dark mode · turn on night shift · make everything bigger · make text easier to read
  change wallpaper to ~/Pictures/beach.jpg · make highlights green · always show scroll bars
Trackpad, mouse and keyboard
  reverse my scrolling · turn on tap to click · make the pointer faster · bigger mouse pointer
  make keys repeat faster · make F1 F2 work as normal keys · make caps lock do nothing
  switch to Hindi keyboard · insert emoji · how do I type é · turn off auto-correct · turn off curly quotes
Desktop, Dock and windows
  hide the dock · make the dock smaller · turn off stage manager · turn off hot corners
  stop windows disappearing when I click the desktop · show my desktop
  put Safari and Notes side by side · I lost a window
Sound, screenshots and clock
  turn up my mic · play sound through my headphones · turn off the alert sounds
  save screenshots to a Screenshots folder · screenshots as JPG · show seconds in clock
  my clock is wrong · set time zone to London · start screen saver after 10 min · turn off the startup sound
Privacy and System Settings pages
  Zoom can't share my screen · reset camera permission for Zoom · what is full disk access
  open keyboard settings · don't disturb me · stop notifications from Slack · show battery percentage",
);

// ---------- Tables ----------

/// System Settings pages: (words, page id or URL, label).
const PAGES: &[(&[&str], &str, &str)] = &[
    (&["screen time"], "com.apple.Screen-Time-Settings.extension", "Screen Time"),
    (&["time machine", "backup", "backups"], "com.apple.Time-Machine-Settings.extension", "Time Machine"),
    (&["lock screen"], "com.apple.Lock-Screen-Settings.extension", "Lock Screen"),
    (&["control center", "menu bar"], "com.apple.ControlCenter-Settings.extension", "Control Center"),
    (&["touch id"], "com.apple.Touch-ID-Settings.extension", "Touch ID & Password"),
    (&["apple id", "apple account", "icloud"], "com.apple.systempreferences.AppleIDSettings", "Apple Account"),
    (&["startup disk"], "com.apple.Startup-Disk-Settings.extension", "Startup Disk"),
    (&["internet accounts", "email accounts", "mail accounts"], "com.apple.Internet-Accounts-Settings.extension", "Internet Accounts"),
    (&["login items", "login", "startup apps"], "com.apple.LoginItems-Settings.extension", "General › Login Items"),
    (&["software update", "update", "updates", "software"], "com.apple.Software-Update-Settings.extension", "General › Software Update"),
    (&["date", "time", "clock"], "com.apple.Date-Time-Settings.extension", "General › Date & Time"),
    (&["language", "region", "languages"], "com.apple.Localization-Settings.extension", "General › Language & Region"),
    (&["storage", "disk space"], "com.apple.settings.Storage", "General › Storage"),
    (&["sharing", "airdrop"], "com.apple.Sharing-Settings.extension", "General › Sharing"),
    (&["general"], "com.apple.systempreferences.GeneralSettings", "General"),
    (&["keyboard"], "com.apple.Keyboard-Settings.extension", "Keyboard"),
    (&["trackpad", "touchpad"], "com.apple.Trackpad-Settings.extension", "Trackpad"),
    (&["mouse"], "com.apple.Mouse-Settings.extension", "Mouse"),
    (&["display", "displays", "screen", "monitor", "resolution"], "com.apple.Displays-Settings.extension", "Displays"),
    (&["sound", "audio", "speaker", "speakers"], "com.apple.Sound-Settings.extension", "Sound"),
    (&["wifi"], "com.apple.wifi-settings-extension", "Wi-Fi"),
    (&["bluetooth"], "com.apple.BluetoothSettings", "Bluetooth"),
    (&["network", "internet", "vpn"], "com.apple.Network-Settings.extension", "Network"),
    (&["battery", "energy", "power"], "com.apple.Battery-Settings.extension", "Battery"),
    (&["appearance", "theme", "darkmode"], "com.apple.Appearance-Settings.extension", "Appearance"),
    (&["accessibility"], "com.apple.Accessibility-Settings.extension", "Accessibility"),
    (&["privacy", "security", "permissions"], "com.apple.settings.PrivacySecurity.extension", "Privacy & Security"),
    (&["notification", "notifications"], "com.apple.Notifications-Settings.extension", "Notifications"),
    (&["focus", "do not disturb"], "com.apple.Focus-Settings.extension", "Focus"),
    (&["dock", "desktop", "stage manager", "mission control", "hot corners"], "com.apple.Desktop-Settings.extension", "Desktop & Dock"),
    (&["wallpaper", "background"], "com.apple.Wallpaper-Settings.extension", "Wallpaper"),
    (&["printer", "printers", "scanner", "scanners", "print"], "com.apple.Print-Scan-Settings.extension", "Printers & Scanners"),
    (&["users", "user", "accounts", "groups"], "com.apple.Users-Groups-Settings.extension", "Users & Groups"),
    (&["spotlight", "search"], "com.apple.Spotlight-Settings.extension", "Spotlight"),
    (&["siri"], "com.apple.Siri-Settings.extension", "Siri"),
];

/// Privacy permissions: (tccutil services, Privacy anchor, label, words, plain explanation).
const PERMS: &[(&[&str], &str, &str, &[&str], &str)] = &[
    (
        &["ScreenCapture"],
        "Privacy_ScreenCapture",
        "Screen & System Audio Recording",
        &["share my screen", "share the screen", "share screen", "screen sharing", "screen share", "screen recording", "record my screen", "record the screen", "record screen", "see my screen", "screen capture"],
        "lets an app see what's on your screen. Video-call apps (Zoom, Teams, Meet in a browser) need it to share your screen, and recording apps need it to record. Only allow apps you trust: they can see everything on screen while it's on.",
    ),
    (
        &["Camera"],
        "Privacy_Camera",
        "Camera",
        &["camera", "webcam", "facetime camera"],
        "lets an app turn on your camera. The green light next to the camera is always on while any app uses it.",
    ),
    (
        &["Microphone"],
        "Privacy_Microphone",
        "Microphone",
        &["microphone", "mic", "hear me"],
        "lets an app hear you through the microphone. An orange dot appears in the menu bar while any app is listening.",
    ),
    (
        &["SystemPolicyAllFiles"],
        "Privacy_AllFiles",
        "Full Disk Access",
        &["full disk access", "full disk"],
        "lets an app read almost every file on your Mac, including Mail, Messages, Safari history and other apps' data. Backup, antivirus and some developer tools need it. Give it only to apps you really trust.",
    ),
    (
        &["Accessibility"],
        "Privacy_Accessibility",
        "Accessibility",
        &["accessibility"],
        "lets an app control your Mac: click buttons, type, and move or resize windows for you. Window managers, password managers, remote-support and automation apps need it. Only allow apps you trust.",
    ),
    (
        &["AppleEvents"],
        "Privacy_Automation",
        "Automation",
        &["automation", "control other apps", "control finder", "control system events"],
        "lets one app give commands to another app (for example, OSBox asking Finder which folder is open). macOS asks once for each pair of apps.",
    ),
    (
        &["ListenEvent"],
        "Privacy_ListenEvent",
        "Input Monitoring",
        &["input monitoring", "keystrokes", "monitor my keyboard", "monitor keyboard"],
        "lets an app see what keys you press, even in other apps. Keyboard tools and some games need it. Don't allow it for apps you don't recognise.",
    ),
    (
        &[],
        "Privacy_LocationServices",
        "Location Services",
        &["location services", "location", "my location"],
        "lets an app know where you are (from nearby Wi-Fi networks). Maps, Weather and Find My use it, and macOS needs it to show the Wi-Fi network name.",
    ),
    (
        &["AddressBook"],
        "Privacy_Contacts",
        "Contacts",
        &["contacts", "address book"],
        "lets an app read and change your contacts.",
    ),
    (
        &["Calendar"],
        "Privacy_Calendars",
        "Calendars",
        &["calendar", "calendars"],
        "lets an app read and add calendar events.",
    ),
    (
        &["Reminders"],
        "Privacy_Reminders",
        "Reminders",
        &["reminders"],
        "lets an app read and add reminders.",
    ),
    (
        &["Photos"],
        "Privacy_Photos",
        "Photos",
        &["photos", "photo library"],
        "lets an app see the pictures in your Photos library.",
    ),
    (
        &["SystemPolicyDesktopFolder", "SystemPolicyDocumentsFolder", "SystemPolicyDownloadsFolder"],
        "Privacy_FilesAndFolders",
        "Files & Folders",
        &["files and folders", "documents folder", "desktop folder", "downloads folder"],
        "lets an app open files in your Desktop, Documents and Downloads folders. macOS asks the first time an app looks there.",
    ),
    (
        &["BluetoothAlways"],
        "Privacy_Bluetooth",
        "Bluetooth",
        &["bluetooth"],
        "lets an app find and connect to Bluetooth devices itself (not needed for normal headphones or keyboards).",
    ),
    (
        &["DeveloperTool"],
        "Privacy_DevTools",
        "Developer Tools",
        &["developer tools", "developer tool"],
        "lets Terminal and similar apps run programs you build without macOS's extra security checks slowing them down.",
    ),
];

/// Accent colours: (name, AppleAccentColor, AppleHighlightColor).
const COLORS: &[(&str, i32, &str)] = &[
    ("graphite", -1, "0.847059 0.847059 0.862745 Graphite"),
    ("red", 0, "1.000000 0.733333 0.721569 Red"),
    ("orange", 1, "1.000000 0.874510 0.701961 Orange"),
    ("yellow", 2, "1.000000 0.937255 0.690196 Yellow"),
    ("green", 3, "0.752941 0.964706 0.678431 Green"),
    ("blue", 4, "0.698039 0.843137 1.000000 Blue"),
    ("purple", 5, "0.968627 0.831373 1.000000 Purple"),
    ("pink", 6, "1.000000 0.749020 0.823529 Pink"),
];

const SHOT_FORMATS: &[&str] = &["png", "jpg", "pdf", "heic", "tiff", "gif"];

/// System Settings key-repeat notches (lower = faster), as the sliders use them.
const KEY_REPEAT: &[i64] = &[120, 90, 60, 30, 12, 6, 2];
const KEY_DELAY: &[i64] = &[120, 94, 68, 35, 25, 15];

// ---------- Routing ----------

/// A question about the setting rather than a change ("is dark mode on?").
/// Unlike router::question, "show …" and "do not …" are commands here.
fn ask(r: &Req) -> bool {
    router::question(r) && !r.starts("show") && !r.starts("do not") && !r.starts("do the")
}

/// On/off words, ignoring "on" in "click on the desktop".
fn switch(r: &Req) -> Option<bool> {
    let on = r.w.iter().enumerate().any(|(i, w)| match w.as_str() {
        "enable" | "enabled" | "activate" | "start" => true,
        "on" => {
            let prev = i.checked_sub(1).and_then(|j| r.w.get(j)).map(String::as_str);
            let next = r.w.get(i + 1).map(String::as_str);
            matches!(prev, Some("turn" | "switch" | "put" | "it" | "back" | "keep" | "leave" | "them"))
                || !matches!(next, Some("the" | "my" | "a" | "an" | "this" | "that" | "your" | "screen" | "desktop" | "mac"))
        }
        _ => false,
    });
    let off = r.any(&["off", "disable", "disabled", "deactivate", "stop", "stopped"])
        || r.any_ph(&["don't want", "dont want", "do not want", "no more", "get rid of", "i hate", "go back to light", "back to normal"]);
    match (on, off) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        _ => None,
    }
}

/// Check / on / off / toggle for a setting; `bare` is used when nothing says which.
fn sw(r: &Req, bare: Sw) -> Sw {
    if ask(r) {
        return Sw::Check;
    }
    match switch(r) {
        Some(true) => Sw::On,
        Some(false) => Sw::Off,
        None if r.any(&["toggle", "flip", "reverse", "invert"]) => Sw::Toggle,
        None => bare,
    }
}

fn step(r: &Req, more: &[&str], less: &[&str]) -> Step {
    // A complaint asks for the opposite: "too fast" → slower, "too small" → bigger.
    if let Some(w) = r.after("too") {
        if more.contains(&w) {
            return Step::Less;
        }
        if less.contains(&w) {
            return Step::More;
        }
    }
    if r.any(less) {
        Step::Less
    } else if r.any(more) {
        Step::More
    } else {
        Step::Check
    }
}

/// Returns an action only for requests this area clearly owns.
pub fn route(r: &Req) -> Option<Action> {
    if r.w.is_empty() {
        return None;
    }
    route_page(r)
        .or_else(|| route_privacy(r))
        .or_else(|| route_windows(r))
        .or_else(|| route_keyboard(r))
        .or_else(|| route_appearance(r))
        .or_else(|| route_input_devices(r))
        .or_else(|| route_desktop(r))
        .or_else(|| route_sound(r))
        .or_else(|| route_typing(r))
        .or_else(|| route_guides(r))
        .or_else(|| route_clock(r))
}

/// The System Settings page a name means ("sound", "time zone"), as the rules read it.
pub fn page_index(text: &str) -> Option<usize> {
    page_for(&super::router::normalize(text))
}

fn page_for(r: &Req) -> Option<usize> {
    PAGES.iter().position(|(words, _, _)| words.iter().any(|w| r.ph(w)))
}

/// "open keyboard settings", "take me to the privacy settings", "sound settings".
fn route_page(r: &Req) -> Option<Action> {
    if !r.any(&["settings", "setting", "preferences", "preference", "prefs", "pane", "page"]) {
        return None;
    }
    let verb = r.any(&["open", "go", "take", "show", "bring", "find", "where", "where's", "launch"]);
    let short = r.w.len() <= 3;
    if !(verb || short) || r.any(&["reset", "change", "turn", "make", "set"]) {
        return None;
    }
    page_for(r).map(Action::OpenPage)
}

/// The app named in "Zoom can't share my screen", "reset camera for Zoom", "allow Slack to …".
fn app_in(r: &Req) -> Option<String> {
    let words: Vec<&str> = r.raw.split_whitespace().collect();
    let clean = |w: &str| {
        let w = w.trim_matches(|c: char| !c.is_alphanumeric() && c != '.' && c != '-');
        w.strip_suffix("'s").or_else(|| w.strip_suffix("’s")).unwrap_or(w).to_string()
    };
    let stop = |w: &str| {
        let l = w.to_lowercase();
        matches!(l.as_str(), "to" | "use" | "access" | "can't" | "can’t" | "cant" | "cannot" | "won't" | "won’t" | "wont" | "doesn't" | "doesn’t" | "doesnt" | "isn't" | "isn’t" | "is" | "has" | "needs" | "wants" | "keeps" | "permission" | "permissions" | "app" | "and" | "?")
    };
    let skip = ["my", "the", "a", "an", "i", "me", "it", "this", "that", "why", "how", "what", "mac", "computer", "everything", "all", "every", "apps"];
    // Recognize a complete installed/well-known app wherever it is named in a
    // permission request, including descriptive clauses before the reset verb.
    for start in (0..words.len()).filter(|_| r.any(&["reset", "access", "permission", "permissions", "allow", "allowed", "authorize"])) {
        for end in (start + 1..=(start + 4).min(words.len())).rev() {
            let name = words[start..end].iter().map(|w| clean(w)).collect::<Vec<_>>().join(" ");
            // A permission's own name ("photos", "contacts", "calendar") is the
            // permission, not the app, when it is followed by "permission"/"access".
            let next = words.get(end).map(|w| w.to_lowercase()).unwrap_or_default();
            let names_permission = matches!(next.as_str(), "permission" | "permissions" | "access") && PERMS.iter().any(|p| p.3.iter().any(|w| w.eq_ignore_ascii_case(&name)));
            if !skip.contains(&name.to_lowercase().as_str()) && !names_permission && (mac::known_native_app(&name) || mac::is_app_name(&name)) {
                return Some(name);
            }
        }
    }
    // Keep an explicitly named app even if it is not installed or recognized.
    // Resolution can fail later, but the target must never widen to all apps.
    for (i, word) in words.iter().enumerate() {
        if let Some(name) = word.strip_suffix("'s").or_else(|| word.strip_suffix("’s")) {
            if !skip.contains(&name.to_lowercase().as_str()) && !name.is_empty() {
                let start = (0..i).rev().find(|j| matches!(words[*j].to_lowercase().as_str(), "reset" | "for" | "of")).map_or(i, |j| j + 1);
                return Some(words[start..=i].iter().filter(|w| !matches!(w.to_lowercase().as_str(), "the" | "my")).map(|w| clean(w)).collect::<Vec<_>>().join(" "));
            }
        }
    }
    // After "for" / "allow" / "let" / "give".
    for key in ["for", "allow", "let", "give"] {
        if let Some(i) = words.iter().position(|w| w.eq_ignore_ascii_case(key)) {
            // The app's name ends where a permission's own words begin ("zoom screen recording").
            let perm_word = |w: &str| matches!(w.to_lowercase().as_str(), "screen" | "camera" | "microphone" | "mic" | "full" | "disk" | "accessibility" | "location" | "contacts" | "calendar" | "calendars" | "reminders" | "photos" | "files" | "folders" | "automation" | "input" | "bluetooth" | "notifications");
            let name: Vec<String> = words[i + 1..].iter().take_while(|w| !stop(w) && !perm_word(w)).take(3).map(|w| clean(w)).filter(|w| !w.is_empty()).collect();
            if let Some(first) = name.first() {
                if !skip.contains(&first.to_lowercase().as_str()) {
                    return Some(name.join(" "));
                }
            }
        }
    }
    // Before "can't" / "won't" / "doesn't" …
    let i = words.iter().position(|w| matches!(w.to_lowercase().as_str(), "can't" | "can’t" | "cant" | "cannot" | "won't" | "won’t" | "wont" | "doesn't" | "doesn’t" | "doesnt" | "isn't" | "isn’t"))?;
    let mut start = 0;
    if words.first().is_some_and(|w| w.eq_ignore_ascii_case("why")) {
        start = 1;
    }
    let name: Vec<String> = if i <= start {
        // "why can't Zoom use my camera": the app comes after.
        words[i + 1..].iter().take_while(|w| !stop(w)).take(3).map(|w| clean(w)).filter(|w| !w.is_empty()).collect()
    } else {
        words[start..i].iter().map(|w| clean(w)).filter(|w| !w.is_empty()).collect()
    };
    let first = name.first()?.to_lowercase();
    (!name.is_empty() && name.len() <= 3 && !skip.contains(&first.as_str())).then(|| name.join(" "))
}

/// The privacy permission a word or phrase names ("camera", "full disk access").
pub fn permission_index(text: &str) -> Option<usize> {
    perm_in(&super::router::normalize(text))
}

fn perm_in(r: &Req) -> Option<usize> {
    PERMS.iter().position(|p| p.3.iter().any(|w| r.ph(w)))
}

fn route_privacy(r: &Req) -> Option<Action> {
    let perm = perm_in(r)?;
    let words = r.any(&["permission", "permissions", "access", "allow", "allowed", "privacy", "blocked", "denied", "authorize"]);
    // "what is full disk access", "explain the accessibility permission"
    if (r.any_ph(&["what is", "what's", "whats", "what does", "explain", "why does", "why do", "what are", "meaning of", "tell me about"])) && (words || matches!(PERMS[perm].2, "Full Disk Access" | "Accessibility" | "Automation" | "Input Monitoring")) {
        return Some(Action::PrivacyExplain(perm));
    }
    if r.has("reset") && (words || app_in(r).is_some()) {
        return Some(Action::PrivacyReset { perm, app: app_in(r) });
    }
    let app = app_in(r);
    let problem = r.any(&["can't", "cant", "cannot", "won't", "wont", "doesn't", "doesnt", "isn't"]) || r.ph("not working");
    if words || (app.is_some() && problem) {
        // Plain "turn up my mic" etc. are not permission requests.
        return Some(Action::PrivacyPage { perm, app });
    }
    None
}

fn route_windows(r: &Req) -> Option<Action> {
    let t = r.s.trim();
    if matches!(t, "show my desktop" | "show desktop" | "show the desktop" | "hide all windows" | "hide all my windows" | "hide everything" | "hide every window" | "clear my screen" | "minimize everything" | "minimise everything" | "see my desktop" | "show me my desktop" | "show me the desktop" | "get to my desktop" | "go to my desktop") {
        return Some(Action::ShowDesktop);
    }
    if r.any_ph(&["side by side", "split screen", "split view", "next to each other", "half and half"]) {
        let (a, b) = two_apps(&r.raw)?;
        return Some(Action::SideBySide(a, b));
    }
    if r.any_ph(&["lost a window", "lost my window", "lost the window", "lost window", "window is off screen", "window off screen", "window offscreen", "window disappeared", "window has disappeared", "window went off", "can't find my window", "cant find my window", "can't find the window", "where's my window", "wheres my window", "where is my window", "bring back my window", "bring back the window", "bring my window back", "windows to the main screen", "window to the main screen", "find my window", "missing window"]) {
        return Some(Action::FindWindows(app_in(r).or_else(|| app_of_window(&r.raw))));
    }
    None
}

/// "Safari window is off screen" → Safari.
fn app_of_window(raw: &str) -> Option<String> {
    let words: Vec<&str> = raw.split_whitespace().collect();
    let i = words.iter().position(|w| w.to_lowercase().starts_with("window"))?;
    let prev = words.get(i.checked_sub(1)?)?;
    let l = prev.to_lowercase();
    (!matches!(l.as_str(), "a" | "the" | "my" | "lost" | "one" | "this" | "that" | "app" | "an")).then(|| prev.trim_matches(|c: char| !c.is_alphanumeric()).to_string()).filter(|s| !s.is_empty())
}

/// "put Safari and Notes side by side" → ("Safari", "Notes").
pub fn two_apps(raw: &str) -> Option<(String, String)> {
    let lower = raw.to_lowercase();
    let end = ["side by side", "split screen", "split view", "next to each other", "half and half"]
        .iter()
        .filter_map(|p| lower.find(p))
        .min()?;
    let mut text = raw[..end].trim().to_string();
    let mut tail = raw[end..].to_string();
    if text.split_whitespace().count() <= 1 {
        // "side by side: Safari and Notes" / "split screen with Safari and Notes"
        let t = tail.to_lowercase();
        let cut = ["side by side", "split screen", "split view", "next to each other", "half and half"].iter().find(|p| t.starts_with(**p)).map(|p| p.len()).unwrap_or(0);
        text = tail[cut..].to_string();
        tail.clear();
    }
    let _ = tail;
    let strip = ["put", "place", "arrange", "show", "open", "set", "make", "move", "have", "get", "with", "use", "for", "please", "can", "you", "could", "my", "the", ":", "apps", "windows", "window"];
    let words: Vec<String> = text
        .split(|c: char| c.is_whitespace() || c == ',' || c == '&' || c == '+')
        .filter(|w| !w.is_empty())
        .map(|w| w.trim_matches(|c: char| c == '"' || c == '\'' || c == '“' || c == '”' || c == ':' || c == '?').to_string())
        .filter(|w| !w.is_empty() && !strip.contains(&w.to_lowercase().as_str()))
        .collect();
    let split = words.iter().position(|w| w.eq_ignore_ascii_case("and"))?;
    let a = words[..split].join(" ");
    let b = words[split + 1..].join(" ");
    (!a.is_empty() && !b.is_empty() && a.split(' ').count() <= 4 && b.split(' ').count() <= 4).then_some((a, b))
}

/// Language names → ISO codes, for "switch to Hindi keyboard".
const LANGS: &[(&str, &str)] = &[
    ("english", "en"), ("hindi", "hi"), ("bengali", "bn"), ("bangla", "bn"), ("spanish", "es"), ("french", "fr"),
    ("german", "de"), ("italian", "it"), ("portuguese", "pt"), ("japanese", "ja"), ("chinese", "zh"),
    ("korean", "ko"), ("arabic", "ar"), ("russian", "ru"), ("greek", "el"), ("hebrew", "he"), ("turkish", "tr"),
    ("dutch", "nl"), ("swedish", "sv"), ("polish", "pl"), ("ukrainian", "uk"), ("thai", "th"),
    ("vietnamese", "vi"), ("tamil", "ta"), ("telugu", "te"), ("urdu", "ur"), ("punjabi", "pa"),
    ("gujarati", "gu"), ("marathi", "mr"), ("kannada", "kn"), ("malayalam", "ml"), ("persian", "fa"),
    ("farsi", "fa"), ("indonesian", "id"), ("czech", "cs"), ("danish", "da"), ("finnish", "fi"),
    ("norwegian", "nb"), ("hungarian", "hu"), ("romanian", "ro"),
];

fn route_keyboard(r: &Req) -> Option<Action> {
    if r.any_ph(&["caps lock", "capslock", "caps key", "caps-lock"]) {
        let map = if ask(r) {
            CapsMap::Check
        } else if r.any(&["escape", "esc"]) {
            CapsMap::Escape
        } else if r.any(&["control", "ctrl"]) {
            CapsMap::Control
        } else if r.any(&["nothing", "disable", "off", "ignore", "useless"]) || r.ph("do nothing") || r.ph("stop working") {
            CapsMap::Nothing
        } else if r.any(&["normal", "back", "restore", "reset", "default", "enable", "on"]) {
            CapsMap::Normal
        } else {
            CapsMap::Check
        };
        return Some(Action::CapsLock(map));
    }
    if r.any_ph(&["function keys", "function key", "fn keys", "fn key", "f1 f2", "f1", "f12", "standard function"]) && !r.ph("fn e") {
        let s = if ask(r) {
            Sw::Check
        } else if r.any(&["normal", "standard", "regular", "real", "proper", "always", "show"]) || r.ph("as f1") || r.ph("work as") {
            Sw::On
        } else if r.any(&["media", "brightness", "special", "shortcuts", "features"]) {
            Sw::Off
        } else {
            match switch(r) {
                Some(true) => Sw::On,
                Some(false) => Sw::Off,
                None => Sw::Check,
            }
        };
        return Some(Action::FnKeys(s));
    }
    if r.any(&["emoji", "emojis", "emoticon", "emoticons"]) || r.any_ph(&["character viewer", "symbols picker", "emoji picker"]) {
        // Making or removing your own emoji is Genmoji (Apple's guide); an emoji
        // on a folder is the folder's icon.
        if r.any(&["make", "create", "custom", "ai", "design", "new", "remove", "delete", "clear", "made", "created", "maker", "genmoji", "folder"]) || r.ph("into an emoji") {
            return None;
        }
        return Some(Action::Emoji);
    }
    if r.has("dictation") || r.any_ph(&["voice typing", "type with my voice", "type by talking", "speak instead of typing", "talk instead of typing", "speech to text"]) {
        return Some(Action::Guide(Guide::Dictation));
    }
    if r.any_ph(&["text replacement", "text replacements", "text shortcut", "text shortcuts", "text expansion", "typing shortcut", "type my address", "type my email", "expand to"]) {
        return Some(Action::Guide(Guide::TextReplacements));
    }
    let keyboard = r.any(&["keyboard", "keyboards", "layout"]) || r.any_ph(&["input source", "input language", "typing language", "type in"]);
    // "use keyboard as a mouse", "use my mac keyboard on my ipad": not an input source.
    if keyboard && !r.any(&["shortcut", "shortcuts", "settings", "light", "backlight", "brightness", "clean", "cleaning", "bluetooth", "connect", "pair", "repeat", "caps", "ipad", "iphone", "mouse", "only", "access", "navigate", "navigation", "control", "key", "keys"]) && !r.ph("as a") {
        if let Some((name, _)) = LANGS.iter().find(|(n, _)| r.has(n)) {
            return Some(Action::Keyboard(Some(name.to_string())));
        }
        for key in ["to", "use"] {
            if let Some(next) = r.after(key) {
                let mut words: Vec<&str> = r.w.iter().skip_while(|w| w.as_str() != key).skip(1).map(String::as_str).filter(|w| !matches!(*w, "the" | "my" | "a")).take_while(|w| !matches!(*w, "keyboard" | "layout" | "input")).collect();
                if words.is_empty() && next != "the" {
                    words.push(next);
                }
                if !words.is_empty() && words.len() <= 3 {
                    return Some(Action::Keyboard(Some(words.join(" "))));
                }
            }
        }
        if ask(r) || r.any_ph(&["which keyboard", "what keyboard", "current keyboard", "keyboard language"]) {
            return Some(Action::Keyboard(None));
        }
    }
    None
}

fn route_appearance(r: &Req) -> Option<Action> {
    if r.has("darkmode") || r.any_ph(&["dark theme", "dark appearance", "light mode", "light theme", "night theme"]) {
        if r.any(&["light"]) && !r.has("darkmode") {
            let s = match sw(r, Sw::On) {
                Sw::On => Sw::Off,
                Sw::Off => Sw::On,
                other => other,
            };
            return Some(Action::DarkMode(s));
        }
        return Some(Action::DarkMode(sw(r, Sw::On)));
    }
    if r.any_ph(&["night shift", "nightshift", "blue light", "night light", "warmer screen", "warmer colors", "warmer colours", "warm screen", "yellow screen", "screen warmer"]) {
        return Some(Action::NightShift(sw(r, Sw::On)));
    }
    if r.any_ph(&["accent color", "accent colour", "highlight color", "highlight colour", "highlights", "selection color", "selection colour"]) {
        if ask(r) {
            return Some(Action::AccentColor(None));
        }
        let color = COLORS.iter().find(|c| r.has(c.0)).map(|c| c.0.to_string()).or_else(|| (r.any(&["grey", "gray"])).then(|| "graphite".to_string()));
        return Some(Action::AccentColor(color));
    }
    if r.any_ph(&["scroll bar", "scroll bars", "scrollbar", "scrollbars"]) {
        let s = if ask(r) {
            Sw::Check
        } else if r.any(&["always", "visible", "keep", "stay"]) || switch(r) == Some(true) {
            Sw::On
        } else if r.any(&["hide", "automatic", "automatically", "auto", "scrolling"]) || switch(r) == Some(false) {
            Sw::Off
        } else {
            Sw::Check
        };
        return Some(Action::ScrollBars(s));
    }
    if r.any(&["wallpaper", "wallpapers"]) || r.any_ph(&["desktop background", "desktop picture", "desktop image", "background picture", "background image", "background photo"]) || (r.has("background") && picture_path(&r.raw).is_some()) {
        // "remove my photos from wallpaper options": a question for the guide.
        if r.any(&["settings", "options", "remove", "delete"]) {
            return None;
        }
        let path = picture_path(&r.raw);
        if path.is_none() && !r.any_ph(&["this photo", "this picture", "this image", "selected", "this one", "selection"]) && ask(r) {
            return Some(Action::OpenPage(PAGES.iter().position(|p| p.2 == "Wallpaper")?));
        }
        return Some(Action::Wallpaper(path));
    }
    if r.any_ph(&["easier to read", "hard to read", "hard to see", "increase contrast", "more contrast", "higher contrast", "reduce transparency", "less transparency", "transparency", "contrast", "gray text", "grey text", "faint text"])
        // The Magnifier app, printed text, subtitles and Safari Reader have their own pages.
        && !r.any(&["magnifier", "printed", "subtitles", "subtitle", "captions", "article", "articles"])
    {
        return Some(Action::Guide(Guide::Contrast));
    }
    // Pointer size before "make everything bigger".
    let pointer = r.any(&["pointer", "cursor", "arrow"]) || r.ph("mouse pointer");
    if pointer && (r.any(&["bigger", "larger", "smaller", "size", "huge", "tiny", "small", "big", "see", "find"]) || r.ph("can't see")) && !r.any(&["faster", "slower", "speed", "quicker", "sensitive", "sensitivity"]) {
        return Some(Action::Guide(Guide::PointerSize));
    }
    let what = r.any(&["everything", "text", "words", "letters", "icons", "ui", "things", "fonts", "font", "resolution", "interface", "menus", "stuff"]) || r.any_ph(&["the screen", "my screen", "screen size", "more space", "more room", "fit more"]);
    let other = r.any(&["dock", "pointer", "cursor", "mouse", "image", "photo", "picture", "pdf", "video", "file", "files", "window", "folder", "terminal", "browser", "safari", "chrome", "page", "website", "message", "email", "camera", "paper", "around", "front", "hover", "hovering", "point", "pointing", "typing", "printed", "book", "iphone", "messages", "desktop", "finder", "reader", "zoom", "icloud"]);
    // "enlarge the screen", "make the screen bigger": nothing in particular named,
    // so magnifying it (Zoom).
    let named = r.any(&["everything", "text", "words", "letters", "icons", "ui", "things", "fonts", "font", "resolution", "interface", "menus", "stuff"]);
    if r.has("magnify") && r.any(&["screen", "display"]) && !named {
        return Some(Action::Guide(Guide::Zoom));
    }
    if !named && !other && r.any_ph(&["the screen", "my screen"]) && r.any(&["bigger", "larger", "enlarge"]) {
        return Some(Action::Guide(Guide::Zoom));
    }
    if what && !other {
        let bigger = r.any(&["bigger", "larger", "enlarge", "huge", "magnify"]) || r.any_ph(&["too small", "is small", "are small", "so small", "tiny", "can't read", "cant read", "zoom in"]);
        let smaller = r.any(&["smaller", "shrink"]) || r.any_ph(&["too big", "too large", "more space", "more room", "fit more", "too huge"]);
        if smaller {
            return Some(Action::ScreenScale(Step::Less));
        }
        if bigger {
            return Some(Action::ScreenScale(Step::More));
        }
        if r.has("resolution") && ask(r) {
            return Some(Action::ScreenScale(Step::Check));
        }
    }
    if r.any(&["voiceover"]) || r.any_ph(&["voice over", "screen reader", "read the screen", "read my screen", "read screen aloud", "read the screen aloud"]) {
        return Some(Action::Guide(Guide::VoiceOver));
    }
    if r.any_ph(&["screen zoom", "zoom the screen", "zoom in on the screen", "zoom in on my screen", "zoom into the screen", "magnifier", "magnify the screen", "turn on zoom", "turn off zoom", "enable zoom", "disable zoom", "zoom on", "zoom off", "accessibility zoom"]) && !r.any(&["meeting", "call", "camera", "share", "app", "open", "launch", "update", "speak", "say"])
        // The Magnifier app (set up, photos, brightness, contrast) is Apple's guide.
        && !(r.has("magnifier") && r.any(&["set", "turn", "photo", "take", "brighten", "brightness", "contrast"]))
    {
        return Some(Action::Guide(Guide::Zoom));
    }
    None
}

/// A picture path in the request: "/Users/me/x.jpg", "~/Pictures/x.png" or a quoted path.
fn picture_path(raw: &str) -> Option<PathBuf> {
    // A path, or a picture's name ("beach.jpg", "Lake Sunset.heic") found at run time.
    let is_picture = |t: &str| t.rsplit_once('.').is_some_and(|(stem, ext)| !stem.is_empty() && files::kind_for("images").is_some_and(|k| k.exts.iter().any(|e| e.eq_ignore_ascii_case(ext))));
    let candidate = router::quoted(raw).filter(|q| q.starts_with('/') || q.starts_with("~/") || is_picture(q)).or_else(|| {
        raw.split_whitespace()
            .map(|t| t.trim_matches(|c| c == '"' || c == '\'' || c == '“' || c == '”' || c == ',' || c == '?'))
            .find(|t| t.starts_with('/') || t.starts_with("~/"))
            .map(String::from)
    }).or_else(|| files::spaced_names(raw, &is_picture).into_iter().next())?;
    Some(match candidate.strip_prefix("~/") {
        Some(rest) => files::home().join(rest),
        None => PathBuf::from(candidate),
    })
}

fn route_input_devices(r: &Req) -> Option<Action> {
    if r.any_ph(&["natural scrolling", "natural scroll", "scroll direction", "scrolling direction", "reverse scrolling", "reverse my scrolling", "reverse the scrolling", "scrolling is backwards", "scrolling backwards", "scrolling is reversed", "scrolling reversed", "scrolling is upside down", "scroll the other way", "scrolling the wrong way", "scrolls the wrong way", "invert scrolling", "flip scrolling"]) {
        let bare = if r.any(&["backwards", "reversed", "wrong", "upside", "other"]) || r.any(&["reverse", "invert", "flip"]) { Sw::Toggle } else { Sw::On };
        return Some(Action::NaturalScroll(sw(r, bare)));
    }
    if r.any_ph(&["tap to click", "tap-to-click", "tap the trackpad", "tap on the trackpad", "tapping to click", "tap instead of click", "tap to select", "tapclick"]) {
        return Some(Action::TapToClick(sw(r, Sw::On)));
    }
    // "stop websites tracking me", "head tracking": not pointer speed.
    let device = r.any(&["pointer", "cursor", "mouse", "trackpad", "touchpad"]);
    if device && !r.any(&["head", "touch", "location", "scroll", "scrolling"]) && r.any(&["faster", "slower", "slowly", "speed", "quicker", "quick", "slow", "fast", "sensitive", "sensitivity", "tracking"]) {
        // "mouse too sensitive": it moves too fast.
        let s = if r.any_ph(&["too sensitive", "too fast", "too quick"]) {
            Step::Less
        } else if r.any_ph(&["too slow", "too slowly", "way too slowly"]) { Step::More
        } else if ask(r) && !r.any(&["faster", "slower"]) { Step::Check } else { step(r, &["faster", "quicker", "quick", "fast", "more", "increase", "up"], &["slower", "slow", "less", "decrease", "down"]) };
        return Some(Action::PointerSpeed(s));
    }
    if r.any_ph(&["key repeat", "keys repeat", "repeat rate", "keyboard repeat", "repeat speed", "repeating keys", "key repeating", "holding a key", "hold a key", "keys repeat faster", "keys repeat slower"]) {
        let s = if ask(r) { Step::Check } else { step(r, &["faster", "quicker", "quick", "fast", "more", "increase", "shorter"], &["slower", "slow", "less", "decrease", "longer", "off", "stop"]) };
        return Some(Action::KeyRepeat(s));
    }
    None
}

fn route_desktop(r: &Req) -> Option<Action> {
    if r.any_ph(&["click the desktop", "click on the desktop", "click desktop", "clicking the desktop", "clicking on the desktop", "click on desktop", "clicking desktop", "click to show desktop", "windows disappear", "windows disappearing", "windows vanish", "windows go away", "windows move away"]) {
        // "stop windows disappearing" means turn the feature off.
        return Some(Action::ClickDesktop(sw(r, Sw::Off)));
    }
    // Only turning it on or off; its menu bar icon and options are questions for the guide.
    if r.any_ph(&["stage manager", "stagemanager"]) {
        if r.any(&["menu", "icon", "button", "bar", "options", "option", "settings", "recent", "groups", "group", "items", "shortcut", "customize", "customise", "show", "hide"]) {
            return None;
        }
        if r.any(&["on", "off", "toggle", "enable", "disable", "turn", "start", "stop", "rid", "remove", "use", "activate", "deactivate", "switch", "open", "close", "exit", "quit"]) || ask(r) || matches!(r.s.trim(), "stage manager" | "stagemanager") {
            return Some(Action::StageManager(sw(r, Sw::Toggle)));
        }
        return None;
    }
    if r.any_ph(&["hot corner", "hot corners", "hotcorners", "screen corners", "active corners"]) {
        // Setting up what each corner does is Apple's guide; on, off or a question here.
        let s = sw(r, Sw::Check);
        if matches!(s, Sw::Check) && !ask(r) {
            return None;
        }
        return Some(Action::HotCorners(s));
    }
    if r.has("dock") && !r.any(&["thunderbolt", "usb", "docking", "station", "hub", "settings", "window", "windows", "minimize", "minimise", "finder"]) {
        // Apps and files in the Dock (open, keep, add, remove, rearrange) and a
        // solid Dock background are Apple's guide, not the Dock's own settings.
        if r.any(&["app", "apps", "icon", "icons", "file", "files", "item", "items", "pin", "open", "options", "add", "remove", "rearrange", "keep", "take", "force", "solid", "transparent", "transparency"])
            && !r.any(&["bigger", "larger", "smaller", "size", "tiny", "big", "small", "shrink", "grow", "magnify", "magnification"])
        {
            return None;
        }
        let c = if r.any_ph(&["only show", "only appears", "only appear"]) && r.any(&["mouse", "pointer", "hover"]) {
            DockChange::AutoHide(true)
        } else if ask(r) && !r.any(&["hide", "bigger", "smaller"]) {
            DockChange::Check
        } else if r.any(&["left", "side"]) {
            DockChange::Position("left")
        } else if r.any(&["right"]) {
            DockChange::Position("right")
        } else if r.any(&["bottom"]) {
            DockChange::Position("bottom")
        } else if r.any(&["magnify", "magnification", "magnifying", "zoom", "enlarge"]) {
            DockChange::Magnify(switch(r) != Some(false))
        } else if r.any(&["bigger", "larger", "smaller", "size", "tiny", "big", "small", "shrink", "grow"]) {
            DockChange::Size(step(r, &["bigger", "larger", "big", "grow"], &["smaller", "tiny", "small", "shrink"]))
        } else if r.any(&["hide", "autohide", "auto-hide", "hiding", "disappear", "hidden"]) && !r.any_ph(&["stop hiding", "stop disappearing", "don't hide", "stop auto-hiding", "unhide", "keep showing"]) {
            DockChange::AutoHide(switch(r) != Some(false) || r.ph("auto hide") || r.has("hide"))
        } else if r.any(&["show", "visible", "unhide", "always", "back"]) || r.any_ph(&["stop hiding", "stop disappearing", "keep showing"]) {
            DockChange::AutoHide(false)
        } else {
            DockChange::Check
        };
        return Some(Action::Dock(c));
    }
    if r.any(&["screenshot", "screenshots", "screen-shots", "screencaps", "screencap"]) || r.ph("screen shots") {
        if let Some(f) = SHOT_FORMATS.iter().find(|f| r.has(f)).copied().or_else(|| r.has("jpeg").then_some("jpg")).or_else(|| r.has("tif").then_some("tiff")) {
            if !r.any(&["convert", "find", "search", "list", "open"]) {
                return Some(Action::ScreenshotFormat(Some(f.to_string())));
            }
        }
        if r.any(&["format", "type", "filetype"]) && ask(r) {
            return Some(Action::ScreenshotFormat(None));
        }
        if r.any(&["take", "capture", "grab", "find", "search", "show", "delete", "list", "open", "latest", "last", "recent"]) {
            return None;
        }
        if r.any(&["save", "saved", "store", "stored", "put", "location", "folder", "go", "goes", "land", "end"]) || r.any_ph(&["where do", "where are", "where does"]) {
            if ask(r) || r.any_ph(&["where do", "where are", "where does"]) {
                return Some(Action::ScreenshotWhere);
            }
            let place = router::place(r, &["to", "in", "into", "on"]).filter(|p| match p {
                Place::Path(path) => path.is_absolute(),
                Place::Here => true,
            });
            return Some(Action::ScreenshotFolder(place));
        }
    }
    if r.any_ph(&["screen saver", "screensaver", "screen-saver"]) && !r.any(&["password", "lock"]) {
        if r.any(&["never", "off", "disable", "stop"]) && !r.any(&["after", "minutes", "min", "mins"]) {
            return Some(Action::ScreenSaver(Some(0)));
        }
        let minutes = r.w.iter().find_map(|w| w.trim_end_matches(|c: char| c.is_alphabetic()).parse::<u32>().ok().filter(|_| !w.is_empty()));
        if let Some(m) = minutes {
            let m = if r.any(&["hour", "hours", "hr", "hrs"]) { m * 60 } else { m };
            return Some(Action::ScreenSaver(Some(m.min(600))));
        }
        // Only a question gets the current timing; "change my screen saver",
        // "start the screen saver now" are Apple's guide (OSBox can't pick one).
        if ask(r) || r.any(&["when", "status", "long"]) {
            return Some(Action::ScreenSaver(None));
        }
        return None;
    }
    if r.has("seconds") && r.any(&["clock", "time", "bar"]) {
        if !ask(r) && r.any(&["hide", "remove", "without", "no"]) {
            return Some(Action::ClockSeconds(Sw::Off));
        }
        return Some(Action::ClockSeconds(sw(r, Sw::On)));
    }
    None
}

fn route_sound(r: &Req) -> Option<Action> {
    // "Mike" written as a name is a person ("send Report.pdf to Mike").
    let mike = r.has("mike") && !r.raw.split_whitespace().any(|w| w.trim_matches(|c: char| !c.is_alphanumeric()) == "Mike");
    let mic = r.any(&["mic", "microphone"]) || mike || r.any_ph(&["input volume", "input level", "recording volume"]);
    // An iPhone, AirPods or Bluetooth mic, Mic Modes, the mic key, captions of the
    // mic: Continuity, settings and Apple's guide rather than the input level.
    let mic_elsewhere = r.any(&["iphone", "continuity", "airpods", "bluetooth", "mode", "modes", "spectrum", "better", "key", "caption", "captions"]);
    if mic && !mic_elsewhere && !r.any(&["permission", "access", "allow", "test", "record", "which", "switch", "contact", "contacts", "phone", "number", "email", "call", "text", "message"]) {
        if r.any_ph(&["too quiet", "too soft", "too low"]) {
            return Some(Action::MicLevel(Some(Level::Up(10))));
        }
        if r.any_ph(&["too loud", "too high"]) {
            return Some(Action::MicLevel(Some(Level::Down(10))));
        }
        if ask(r) && !r.w.iter().any(|w| router::number(w).is_some()) {
            return Some(Action::MicLevel(None));
        }
        let mut up: Vec<&str> = router::UP.to_vec();
        up.extend(["louder", "sensitive"]);
        return Some(Action::MicLevel(router::level(r, &up, router::DOWN)));
    }
    let output_words = ["headphones", "headphone", "airpods", "speakers", "speaker", "hdmi", "tv", "earbuds", "headset", "monitor", "display", "homepod", "beats"];
    let output = r.any_ph(&["sound output", "audio output", "output device", "sound through", "audio through", "play through", "play sound through", "play audio through", "sound out of", "sound to", "audio to", "sound come out", "sound comes out", "sound coming out", "coming from wrong", "coming from the wrong"])
        || (r.any(&["switch", "change", "use", "move", "send", "route", "select", "pick", "choose"]) && r.any(&output_words) && (r.any(&["sound", "audio", "output", "to", "my"]) || r.has("speakers") && r.any(&["usb", "monitor", "display", "external", "hdmi"])));
    // "change display to design and print mode", "tune the display": the display's picture, not sound.
    let picture = r.any(&["mode", "tune", "measurement", "calibrate", "calibration", "reference"]);
    if output && !picture && !r.any(&["volume", "louder", "quieter", "mute", "unmute", "bluetooth", "pair", "connect", "convert", "file", "m4a", "mp3", "wav", "aac", "flac", "ogg", "aiff", "export", "save"]) {
        if ask(r) && !r.any(&output_words) || r.any(&["list", "which", "options", "available"]) {
            return Some(Action::SoundOutput(None));
        }
        let target = ["through", "to", "use", "via", "of", "on", "select", "pick", "choose"].iter().find_map(|k| {
            let words: Vec<&str> = r.w.iter().skip_while(|w| w.as_str() != *k).skip(1).map(String::as_str).filter(|w| !matches!(*w, "the" | "my" | "a")).take_while(|w| !matches!(*w, "for" | "instead" | "please")).collect();
            (!words.is_empty() && words.len() <= 4).then(|| words.join(" "))
        });
        return Some(Action::SoundOutput(target.or_else(|| output_words.iter().find(|w| r.has(w)).map(|w| w.to_string()))));
    }
    if r.any_ph(&["alert sound", "alert sounds", "alert volume", "sound effects", "error sound", "error sounds", "system sounds", "system sound", "the beep", "beeps", "beeping", "ding sound", "alert noise", "warning sound", "funk sound", "boop"]) {
        let s = if ask(r) {
            Sw::Check
        } else if r.any(&["quiet", "silence", "silent", "mute", "annoying", "no"]) {
            Sw::Off
        } else {
            sw(r, Sw::Off)
        };
        return Some(Action::AlertSounds(s));
    }
    if r.any_ph(&["startup sound", "startup chime", "start up sound", "start-up sound", "boot sound", "boot chime", "startup noise", "chime when", "sound when it starts", "sound when i turn on", "sound at startup"]) {
        let s = if ask(r) { Sw::Check } else if r.any(&["silence", "mute", "quiet", "no"]) { Sw::Off } else { sw(r, Sw::Off) };
        return Some(Action::StartupChime(s));
    }
    None
}

fn route_typing(r: &Req) -> Option<Action> {
    if r.any(&["autocorrect", "auto-correct", "autocorrecting", "auto-correcting", "autocorrection", "auto-correction", "autocorrects"]) || r.any_ph(&["auto correct", "auto correcting", "spelling correction", "correcting my words", "correcting my spelling", "correct spelling automatically", "changing my words", "changes my words"]) {
        let bare = if r.any(&["stop", "annoying", "keeps", "changing", "changes"]) { Sw::Off } else { Sw::Check };
        return Some(Action::AutoCorrect(sw(r, bare)));
    }
    if r.any_ph(&["smart quotes", "curly quotes", "smart quote", "curly quote", "straight quotes", "smart dashes", "smart punctuation", "fancy quotes"]) {
        let bare = if r.ph("straight quotes") { Sw::Off } else { Sw::Check };
        return Some(Action::SmartQuotes(sw(r, bare)));
    }
    // "how do I type é" arrives as "type é".
    if r.any_ph(&["special character", "special characters", "accented letter", "accented letters", "accent marks", "accents", "type an accent", "type accents", "type symbols", "foreign letters"]) {
        return Some(Action::TypeChar(None));
    }
    if r.w.first().is_some_and(|w| matches!(w.as_str(), "type" | "typing" | "write" | "insert" | "enter")) && r.w.len() <= 5 {
        let rest: Vec<&str> = r.w[1..].iter().map(String::as_str).filter(|w| !matches!(*w, "a" | "an" | "the" | "sign" | "symbol" | "character" | "letter" | "mark" | "on" | "mac" | "my" | "keyboard")).collect();
        let joined = rest.join(" ");
        if rest.len() == 1 && rest[0].chars().count() == 1 && !rest[0].is_ascii() {
            return Some(Action::TypeChar(Some(rest[0].to_string())));
        }
        if SYMBOLS.iter().any(|(names, _)| names.contains(&joined.as_str())) {
            return Some(Action::TypeChar(Some(joined)));
        }
    }
    None
}

fn route_guides(r: &Req) -> Option<Action> {
    if r.any_ph(&["do not disturb", "don't disturb", "dont disturb", "dnd", "focus mode", "turn on focus", "turn off focus", "focus on", "focus off", "silence notifications", "pause notifications", "mute notifications", "quiet mode", "no notifications"]) {
        return Some(Action::Guide(Guide::Focus));
    }
    if r.any(&["notification", "notifications", "banners", "banner", "popups", "pop-ups"]) && r.any(&["stop", "off", "disable", "turn", "too", "annoying", "block", "less", "fewer", "from", "remove", "hide", "settings"]) && !r.any(&["git", "build", "script", "answer", "reply", "mark", "iphone"]) {
        let marker = if r.has("from") { "from" } else { "for" };
        let app = r.after(marker).map(|_| {
            let words: Vec<&str> = r.raw.split_whitespace().collect();
            let i = words.iter().position(|w| w.eq_ignore_ascii_case(marker)).unwrap_or(0);
            words[i + 1..].iter().take(3).map(|w| w.trim_matches(|c: char| !c.is_alphanumeric())).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
        }).filter(|a| !a.is_empty() && !matches!(a.to_lowercase().as_str(), "apps" | "all apps" | "everything" | "my mac"));
        return Some(Action::Notifications(app));
    }
    if r.has("password") && (r.any(&["sleep", "sleeping", "wake", "wakes", "waking", "immediately", "lock", "locks", "lid"]) || r.any_ph(&["screen saver", "screensaver"])) && !r.any(&["change", "forgot", "reset", "wifi", "new"]) {
        return Some(Action::Guide(Guide::LockPassword));
    }
    if r.any(&["battery"]) && (r.any(&["percentage", "percent", "%"]) || r.w.iter().any(|w| w.ends_with('%'))) && (r.any(&["show", "display", "see", "menu", "bar", "add", "put", "hide", "remove"]) || r.ph("menu bar")) {
        return Some(Action::Guide(Guide::BatteryPercent));
    }
    if r.any_ph(&["date format", "time format", "number format", "first day of the week", "first day of week", "24 hour", "24-hour", "12 hour", "12-hour", "day/month", "month/day", "temperature unit", "celsius", "fahrenheit", "language and region", "language & region", "change region", "my region", "mac language", "system language", "language of my mac", "change the language", "change my language", "change language", "measurement units", "metric"]) {
        return Some(Action::Guide(Guide::LanguageRegion));
    }
    None
}

/// "london" → a zone name `systemsetup -settimezone` accepts.
const ZONES: &[(&str, &str)] = &[
    ("london", "Europe/London"), ("uk", "Europe/London"), ("britain", "Europe/London"), ("paris", "Europe/Paris"),
    ("france", "Europe/Paris"), ("berlin", "Europe/Berlin"), ("germany", "Europe/Berlin"), ("madrid", "Europe/Madrid"),
    ("spain", "Europe/Madrid"), ("rome", "Europe/Rome"), ("italy", "Europe/Rome"), ("amsterdam", "Europe/Amsterdam"),
    ("moscow", "Europe/Moscow"), ("india", "Asia/Kolkata"), ("kolkata", "Asia/Kolkata"), ("delhi", "Asia/Kolkata"),
    ("mumbai", "Asia/Kolkata"), ("bangalore", "Asia/Kolkata"), ("ist", "Asia/Kolkata"), ("dhaka", "Asia/Dhaka"),
    ("bangladesh", "Asia/Dhaka"), ("dubai", "Asia/Dubai"), ("singapore", "Asia/Singapore"), ("tokyo", "Asia/Tokyo"),
    ("japan", "Asia/Tokyo"), ("china", "Asia/Shanghai"), ("beijing", "Asia/Shanghai"), ("shanghai", "Asia/Shanghai"),
    ("hong", "Asia/Hong_Kong"), ("sydney", "Australia/Sydney"), ("melbourne", "Australia/Melbourne"),
    ("auckland", "Pacific/Auckland"), ("new", "America/New_York"), ("eastern", "America/New_York"),
    ("est", "America/New_York"), ("toronto", "America/Toronto"), ("chicago", "America/Chicago"),
    ("central", "America/Chicago"), ("denver", "America/Denver"), ("mountain", "America/Denver"),
    ("phoenix", "America/Phoenix"), ("pacific", "America/Los_Angeles"), ("pst", "America/Los_Angeles"),
    ("california", "America/Los_Angeles"), ("seattle", "America/Los_Angeles"), ("los", "America/Los_Angeles"),
    ("sf", "America/Los_Angeles"), ("mexico", "America/Mexico_City"), ("sao", "America/Sao_Paulo"),
    ("utc", "GMT"), ("gmt", "GMT"),
];

/// A safe, existing zone name from the request, if one was given.
pub fn zone_in(r: &Req) -> Option<String> {
    for token in r.raw.split_whitespace() {
        let t = token.trim_matches(|c: char| !c.is_alphanumeric() && c != '/' && c != '_');
        if t.contains('/') && t.chars().all(|c| c.is_ascii_alphanumeric() || "/_-+".contains(c)) && !t.contains("..") {
            return Some(t.to_string());
        }
    }
    let after: Vec<&str> = r.w.iter().skip_while(|w| !matches!(w.as_str(), "to" | "zone" | "timezone" | "in")).map(String::as_str).collect();
    ZONES.iter().find(|(k, _)| after.contains(k)).map(|(_, z)| z.to_string())
}

fn route_clock(r: &Req) -> Option<Action> {
    let zone = r.any_ph(&["time zone", "timezone", "time-zone"]);
    let wrong = r.any_ph(&["clock is wrong", "time is wrong", "wrong time", "date is wrong", "wrong date", "clock is off", "clock is behind", "clock is ahead", "clock is slow", "clock is fast", "time is off", "fix my clock", "fix the clock", "fix the time", "set the time", "sync the time", "sync my clock", "set time automatically", "network time", "correct the time", "time is incorrect"]);
    if !zone && !wrong {
        return None;
    }
    if zone && !wrong && zone_in(r).is_none() && r.any(&["change", "set", "switch"]) {
        return PAGES.iter().position(|p| p.0.contains(&"date")).map(Action::OpenPage);
    }
    if zone && ask(r) && zone_in(r).is_none() {
        return Some(Action::Clock);
    }
    if wrong && ask(r) && !r.any(&["fix", "set", "sync"]) {
        return Some(Action::Clock);
    }
    Some(Action::ClockFix(zone_in(r)))
}

// ---------- Start / run ----------

/// First step: run read-only and reversible actions; return Outcome::Confirm for
/// ⚠️ (deletes/changes data), 🌐 (internet) and 🔐 (admin) actions.
pub fn start(a: Action, ctx: &Context) -> Result<Outcome, String> {
    let preview = match &a {
        Action::ClockFix(zone) => Some(format!(
            "OSBox will{} turn on “Set time and date automatically”, so your Mac takes the time from Apple's time server when it's online. macOS will ask for your Mac's password.{}",
            match zone {
                Some(z) => format!(" set your time zone to {z} and"),
                None => String::new(),
            },
            if zone.is_some() { " Say “undo” afterwards to go back to your old time zone." } else { "" }
        )),
        Action::StartupChime(Sw::On | Sw::Off | Sw::Toggle) => {
            let muted = startup_muted();
            let want_mute = match a {
                Action::StartupChime(Sw::Off) => true,
                Action::StartupChime(Sw::On) => false,
                _ => !muted,
            };
            Some(format!(
                "OSBox will turn the startup sound {} (it is {} now). This is stored in your Mac's firmware, so macOS will ask for your Mac's password. Say “undo” to change it back.",
                if want_mute { "off" } else { "on" },
                if muted { "off" } else { "on" }
            ))
        }
        Action::PrivacyReset { perm, app } => {
            let (_, _, label, _, _) = PERMS[*perm];
            if PERMS[*perm].0.is_empty() {
                None
            } else {
                Some(match app {
                    // Bind the exact app now, so Apply resets the one shown here.
                    Some(name) => {
                        let path = app_path(name)?;
                        let (id, shown) = bundle_id(&path.to_string_lossy())?;
                        let text = format!("OSBox will reset the {label} permission for {shown} ({id}). The next time {shown} needs it, macOS will ask again: click Allow (or Don't Allow). This can't be undone, but you can switch it back on in System Settings › Privacy & Security › {label}.");
                        return Ok(Outcome::Confirm { text, act: Act::Settings(Action::PrivacyReset { perm: *perm, app: Some(path.to_string_lossy().into_owned()) }) });
                    }
                    None => format!("OSBox will reset the {label} permission for every app. Each app will ask again the next time it needs it. This can't be undone; you'd allow each app again when asked."),
                })
            }
        }
        _ => None,
    };
    match preview {
        Some(text) => Ok(Outcome::Confirm { text, act: Act::Settings(a) }),
        None => run(a, ctx),
    }
}

/// Runs the action (after Apply when start asked for confirmation).
pub fn run(a: Action, ctx: &Context) -> Result<Outcome, String> {
    match a {
        Action::DarkMode(s) => dark_mode(s),
        Action::NaturalScroll(s) => bool_pref(&NATURAL, s),
        Action::TapToClick(s) => tap_to_click(s),
        Action::ClickDesktop(s) => bool_pref(&CLICK_DESKTOP, s),
        Action::ScreenScale(s) => screen_scale(s),
        Action::ScreenshotFolder(place) => screenshot_folder(place, ctx),
        Action::ScreenshotWhere => screenshot_where(),
        Action::ScreenshotFormat(f) => screenshot_format(f),
        Action::OpenPage(i) => {
            let (_, pane, label) = PAGES.get(i).ok_or("Unknown settings page.")?;
            mac::open_settings(pane, label)
        }
        Action::Guide(g) => guide(g),
        Action::Notifications(app) => {
            let who = app.clone().unwrap_or_else(|| "the app".into());
            let out = mac::open_settings("com.apple.Notifications-Settings.extension", "Notifications")?;
            Ok(add_text(out, &format!("macOS only lets you change this yourself: click {who} in the list, then turn off “Allow notifications” (or choose None as the alert style to keep them in Notification Center quietly). For quiet time for every app, say “don't disturb me”.")))
        }
        Action::MicLevel(l) => mic_level(l),
        Action::SoundOutput(name) => sound_output(name),
        Action::NightShift(s) => night_shift(s),
        Action::Dock(c) => dock(c),
        Action::StageManager(s) => bool_pref(&STAGE, s),
        Action::PointerSpeed(s) => pointer_speed(s),
        Action::AlertSounds(s) => alert_sounds(s),
        Action::AutoCorrect(s) => auto_correct(s),
        Action::SmartQuotes(s) => smart_quotes(s),
        Action::Clock => clock_check(),
        Action::ClockFix(zone) => clock_fix(zone),
        Action::AccentColor(c) => accent_color(c),
        // A picture named without its folder is looked up like any named file.
        Action::Wallpaper(Some(p)) if p.is_relative() => wallpaper(Some(super::storage::find_name(&p.to_string_lossy(), ctx)?)),
        Action::Wallpaper(p) => wallpaper(p),
        Action::ScreenSaver(m) => screen_saver(m),
        Action::HotCorners(s) => hot_corners(s),
        Action::ScrollBars(s) => scroll_bars(s),
        Action::ClockSeconds(s) => bool_pref(&SECONDS, s),
        Action::KeyRepeat(s) => key_repeat(s),
        Action::StartupChime(s) => startup_chime(s),
        Action::PrivacyPage { perm, app } => privacy_page(perm, app),
        Action::PrivacyReset { perm, app } => privacy_reset(perm, app),
        Action::PrivacyExplain(perm) => {
            let (_, _, label, _, text) = PERMS[perm];
            done(
                format!("{label} {text}\n\nTo see or change which apps have it: say “open {} permission settings”, or go to System Settings › Privacy & Security › {label}.", label.to_lowercase()),
                "Built-in explanation.",
            )
        }
        Action::ShowDesktop => show_desktop(),
        Action::SideBySide(a, b) => side_by_side(&a, &b),
        Action::FindWindows(app) => find_windows(app),
        Action::Keyboard(name) => keyboard(name),
        Action::Emoji => emoji(),
        Action::TypeChar(c) => done(type_help(c.as_deref()), "Built-in typing guide."),
        Action::CapsLock(m) => caps_lock(m),
        Action::FnKeys(s) => bool_pref(&FN_KEYS, s),
    }
}

/// The phrase to type for this action, used to answer "how do I …".
pub fn say_it(a: &Action) -> Option<String> {
    let onoff = |s: &Sw, on: &str, off: &str, check: &str| -> String {
        match s {
            Sw::On => on.to_string(),
            Sw::Off => off.to_string(),
            Sw::Toggle => on.to_string(),
            Sw::Check => check.to_string(),
        }
    };
    Some(match a {
        Action::DarkMode(s) => onoff(s, "turn on dark mode", "turn off dark mode", "is dark mode on"),
        Action::NaturalScroll(s) => onoff(s, "turn on natural scrolling", "turn off natural scrolling", "is natural scrolling on"),
        Action::TapToClick(s) => onoff(s, "turn on tap to click", "turn off tap to click", "is tap to click on"),
        Action::ClickDesktop(s) => onoff(s, "turn on click the desktop to show it", "stop windows disappearing when I click the desktop", "is click the desktop on"),
        Action::ScreenScale(Step::More) => "make everything bigger".into(),
        Action::ScreenScale(Step::Less) => "make everything smaller".into(),
        Action::ScreenScale(Step::Check) => "what is my screen resolution".into(),
        Action::ScreenshotFolder(_) => "save screenshots to a Screenshots folder".into(),
        Action::ScreenshotWhere => "where do my screenshots go".into(),
        Action::ScreenshotFormat(Some(f)) => format!("screenshots as {}", f.to_uppercase()),
        Action::ScreenshotFormat(None) => "what format are my screenshots".into(),
        Action::OpenPage(i) => format!("open {} settings", PAGES.get(*i)?.0.first()?),
        Action::Guide(g) => match g {
            Guide::Focus => "turn on focus mode",
            Guide::Contrast => "make text easier to read",
            Guide::PointerSize => "bigger mouse pointer",
            Guide::Zoom => "turn on screen zoom",
            Guide::VoiceOver => "turn on voiceover",
            Guide::LockPassword => "ask for password immediately after sleep",
            Guide::BatteryPercent => "show battery percentage",
            Guide::LanguageRegion => "change date format",
            Guide::Dictation => "turn on dictation",
            Guide::TextReplacements => "add a text replacement",
        }
        .into(),
        Action::Notifications(Some(app)) => format!("stop notifications from {app}"),
        Action::Notifications(None) => "stop notifications from an app".into(),
        Action::MicLevel(Some(Level::To(n))) => format!("microphone to {n}%"),
        Action::MicLevel(Some(Level::Down(_))) => "turn down my mic".into(),
        Action::MicLevel(_) => "turn up my mic".into(),
        Action::SoundOutput(Some(n)) => format!("play sound through {n}"),
        Action::SoundOutput(None) => "which sound output am I using".into(),
        Action::NightShift(s) => onoff(s, "turn on night shift", "turn off night shift", "is night shift on"),
        Action::Dock(c) => match c {
            DockChange::AutoHide(true) => "hide the dock".into(),
            DockChange::AutoHide(false) => "always show the dock".into(),
            DockChange::Size(Step::Less) => "make the dock smaller".into(),
            DockChange::Size(_) => "make the dock bigger".into(),
            DockChange::Magnify(on) => format!("turn {} dock magnification", if *on { "on" } else { "off" }),
            DockChange::Position(p) => format!("move the dock to the {p}"),
            DockChange::Check => "show my dock settings".into(),
        },
        Action::StageManager(s) => onoff(s, "turn on stage manager", "turn off stage manager", "is stage manager on"),
        Action::PointerSpeed(Step::Less) => "make the pointer slower".into(),
        Action::PointerSpeed(_) => "make the pointer faster".into(),
        Action::AlertSounds(s) => onoff(s, "turn on the alert sounds", "turn off the alert sounds", "how loud are alert sounds"),
        Action::AutoCorrect(s) => onoff(s, "turn on auto-correct", "turn off auto-correct", "is auto-correct on"),
        Action::SmartQuotes(s) => onoff(s, "turn on smart quotes", "turn off curly quotes", "are smart quotes on"),
        Action::Clock => "what is my time zone".into(),
        Action::ClockFix(Some(z)) => format!("set time zone to {z}"),
        Action::ClockFix(None) => "my clock is wrong".into(),
        Action::AccentColor(Some(c)) => format!("make highlights {c}"),
        Action::AccentColor(None) => "what is my accent color".into(),
        Action::Wallpaper(_) => "change wallpaper to this photo".into(),
        Action::ScreenSaver(Some(0)) => "turn off the screen saver".into(),
        Action::ScreenSaver(Some(m)) => format!("start screen saver after {m} min"),
        Action::ScreenSaver(None) => "when does my screen saver start".into(),
        Action::HotCorners(s) => onoff(s, "show my hot corners", "turn off hot corners", "show my hot corners"),
        Action::ScrollBars(s) => onoff(s, "always show scroll bars", "show scroll bars only when scrolling", "are scroll bars always shown"),
        Action::ClockSeconds(s) => onoff(s, "show seconds in clock", "hide seconds in clock", "does the clock show seconds"),
        Action::KeyRepeat(Step::Less) => "make keys repeat slower".into(),
        Action::KeyRepeat(_) => "make keys repeat faster".into(),
        Action::StartupChime(s) => onoff(s, "turn on the startup sound", "turn off the startup sound", "is the startup sound on"),
        Action::PrivacyPage { perm, app } => format!("{} can't use {}", app.clone().unwrap_or_else(|| "my app".into()), PERMS[*perm].2.to_lowercase()),
        Action::PrivacyReset { perm, app } => format!("reset {} permission for {}", PERMS[*perm].2.to_lowercase(), app.clone().unwrap_or_else(|| "Zoom".into())),
        Action::PrivacyExplain(perm) => format!("what is {}", PERMS[*perm].2.to_lowercase()),
        Action::ShowDesktop => "show my desktop".into(),
        Action::SideBySide(a, b) => format!("put {a} and {b} side by side"),
        Action::FindWindows(_) => "I lost a window".into(),
        Action::Keyboard(Some(n)) => format!("switch to {n} keyboard"),
        Action::Keyboard(None) => "which keyboard am I using".into(),
        Action::Emoji => "insert emoji".into(),
        Action::TypeChar(_) => return None,
        Action::CapsLock(m) => match m {
            CapsMap::Escape => "make caps lock work as escape",
            CapsMap::Control => "make caps lock work as control",
            CapsMap::Normal => "make caps lock normal again",
            _ => "make caps lock do nothing",
        }
        .into(),
        Action::FnKeys(s) => onoff(s, "make F1 F2 work as normal keys", "make F1 F2 control brightness and sound", "how do my function keys work"),
    })
}

// ---------- Preference helpers ----------

/// A yes/no preference.
struct Pref {
    domain: &'static str,
    key: &'static str,
    host: bool,
    /// Value macOS uses when the key was never set.
    default: bool,
    restart: Option<&'static str>,
    /// "Natural scrolling", used as "Natural scrolling is on/off".
    name: &'static str,
    on: &'static str,
    off: &'static str,
    /// Extra sentence after a change (e.g. "applies after log out").
    note: &'static str,
}

const LOGOUT: &str = "It takes full effect after you log out and back in (Apple menu › Log Out).";

const NATURAL: Pref = Pref {
    domain: "-g",
    key: "com.apple.swipescrolldirection",
    host: false,
    default: true,
    restart: None,
    name: "Natural scrolling",
    on: "on (content moves with your fingers, like a phone)",
    off: "off (content moves the way a scroll wheel does)",
    note: LOGOUT,
};
const CLICK_DESKTOP: Pref = Pref {
    domain: "com.apple.WindowManager",
    key: "EnableStandardClickToShowDesktop",
    host: false,
    default: true,
    restart: None,
    name: "Click wallpaper to reveal desktop",
    on: "on (clicking the desktop moves all windows aside)",
    off: "set to Only in Stage Manager (clicking the desktop no longer hides your windows)",
    note: "If it hasn't changed yet, log out and back in.",
};
const STAGE: Pref = Pref {
    domain: "com.apple.WindowManager",
    key: "GloballyEnabled",
    host: false,
    default: false,
    restart: None,
    name: "Stage Manager",
    on: "on",
    off: "off",
    note: "You can also switch it from Control Center in the menu bar.",
};
const SECONDS: Pref = Pref {
    domain: "com.apple.menuextra.clock",
    key: "ShowSeconds",
    host: false,
    default: false,
    restart: Some("ControlCenter"),
    name: "Seconds in the menu bar clock",
    on: "shown",
    off: "hidden",
    note: "",
};
const FN_KEYS: Pref = Pref {
    domain: "-g",
    key: "com.apple.keyboard.fnState",
    host: false,
    default: false,
    restart: None,
    name: "Function keys",
    on: "on: F1, F2 … work as normal keys; hold fn for brightness, sound and the other printed features",
    off: "off: the top row controls brightness, sound and so on; hold fn to get F1, F2 …",
    note: LOGOUT,
};
const AUTOHIDE: Pref = Pref {
    domain: "com.apple.dock",
    key: "autohide",
    host: false,
    default: false,
    restart: Some("Dock"),
    name: "Automatically hide the Dock",
    on: "on (move the pointer to the edge of the screen to show it)",
    off: "off (the Dock always shows)",
    note: "",
};
const MAGNIFY: Pref = Pref {
    domain: "com.apple.dock",
    key: "magnification",
    host: false,
    default: false,
    restart: Some("Dock"),
    name: "Dock magnification",
    on: "on",
    off: "off",
    note: "",
};

fn truthy(v: &str) -> bool {
    matches!(v.trim().to_lowercase().as_str(), "1" | "true" | "yes")
}

fn read_bool(domain: &str, key: &str, host: bool, default: bool) -> bool {
    mac::read_default(domain, key, host).map(|v| truthy(&v)).unwrap_or(default)
}

/// Adds sentences to a finished outcome's text.
fn add_text(out: Outcome, extra: &str) -> Outcome {
    match out {
        Outcome::Done { text, debug } if !extra.is_empty() => Outcome::Done { text: format!("{text}\n{extra}"), debug },
        other => other,
    }
}

const UNDO_HINT: &str = "Say “undo” to change it back.";

fn bool_pref(p: &Pref, s: Sw) -> Result<Outcome, String> {
    let current = read_bool(p.domain, p.key, p.host, p.default);
    let want = match s {
        Sw::Check => {
            return done(
                format!("{} is {}.", p.name, if current { p.on } else { p.off }),
                format!("defaults read {} {}", p.domain, p.key),
            )
        }
        Sw::On => true,
        Sw::Off => false,
        Sw::Toggle => !current,
    };
    if want == current && mac::read_default(p.domain, p.key, p.host).is_some() {
        return done(format!("{} is already {}. Nothing changed.", p.name, if current { p.on } else { p.off }), "No change needed.");
    }
    let label = format!("{} is now {}", p.name, if want { p.on } else { p.off });
    let out = mac::set_default(p.domain, p.key, "bool", if want { "true" } else { "false" }, p.restart, p.host, &label)?;
    Ok(add_text(out, &format!("{} {UNDO_HINT}", p.note).trim().to_string()))
}

/// One preference write in a group.
struct Write {
    domain: &'static str,
    key: &'static str,
    kind: &'static str,
    value: String,
    host: bool,
}

fn defaults_args(host: bool, rest: &[&str]) -> Vec<String> {
    let mut v = vec!["/usr/bin/defaults".to_string()];
    if host {
        v.push("-currentHost".into());
    }
    v.extend(rest.iter().map(|s| s.to_string()));
    v
}

fn normalized(kind: &str, value: &str) -> String {
    match (kind, value) {
        ("bool", "true" | "yes" | "1") => "1".into(),
        ("bool", _) => "0".into(),
        _ => value.to_string(),
    }
}

/// Writes several preferences as one change: reads each back and journals a
/// single undo that restores (or deletes) every key.
fn set_many(writes: &[Write], restart: Option<&str>, label: &str, note: &str) -> Result<Outcome, String> {
    let before: Vec<Option<String>> = writes.iter().map(|w| mac::read_default(w.domain, w.key, w.host)).collect();
    let mut trace = vec![];
    for w in writes {
        let args = defaults_args(w.host, &["write", w.domain, w.key, &format!("-{}", w.kind), &w.value]);
        mac::cmd(&args[0], &args[1..].iter().map(String::as_str).collect::<Vec<_>>())?;
        trace.push(args[1..].join(" "));
    }
    if let Some(app) = restart {
        let _ = mac::cmd("/usr/bin/killall", &[app]);
        trace.push(format!("killall {app}"));
    }
    for w in writes {
        let after = mac::read_default(w.domain, w.key, w.host).unwrap_or_default();
        if after != normalized(w.kind, &w.value) && after != w.value && !(w.kind == "float" && after.parse::<f64>().ok() == w.value.parse::<f64>().ok()) {
            return Err(format!("macOS didn't keep the setting {} (read back “{after}”).", w.key));
        }
    }
    let mut steps: Vec<Vec<String>> = writes
        .iter()
        .zip(&before)
        .map(|(w, b)| match b {
            Some(old) => defaults_args(w.host, &["write", w.domain, w.key, &format!("-{}", w.kind), old]),
            None => defaults_args(w.host, &["delete", w.domain, w.key]),
        })
        .collect();
    if let Some(app) = restart {
        steps.push(vec!["/usr/bin/killall".into(), app.into()]);
    }
    let refs: Vec<Vec<&str>> = steps.iter().map(|s| s.iter().map(String::as_str).collect()).collect();
    let slices: Vec<&[&str]> = refs.iter().map(Vec::as_slice).collect();
    journal::record("setting", label, undo_steps(&slices, false, "The setting is back to how it was."))?;
    done(format!("{label}.\n{} {UNDO_HINT}", note).replace("\n ", "\n"), trace.join("; "))
}

fn applescript_text(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Turns System Events UI-scripting errors into the Accessibility advice.
fn ax_error(e: String) -> String {
    if e.contains("-1719") || e.contains("-25211") || e.contains("assistive access") || e.contains("not allowed to send keystrokes") {
        "macOS hasn't allowed OSBox to move windows yet. Open System Settings › Privacy & Security › Accessibility, turn on OSBox, then ask again.".into()
    } else {
        mac::osa_error(e, "System Events")
    }
}

// ---------- 5. Everyday settings ----------

fn dark_script(on: bool) -> String {
    format!("tell application \"System Events\" to tell appearance preferences to set dark mode to {on}")
}

fn dark_mode(s: Sw) -> Result<Outcome, String> {
    let dark = mac::read_default("-g", "AppleInterfaceStyle", false).is_some_and(|v| v == "Dark");
    let auto = read_bool("-g", "AppleInterfaceStyleSwitchesAutomatically", false, false);
    let want = match s {
        Sw::Check => {
            let mode = if dark { "Dark mode is on" } else { "Dark mode is off (light mode)" };
            return done(
                format!("{mode}.{}", if auto { " Appearance is set to Auto, so it switches by time of day." } else { "" }),
                "defaults read -g AppleInterfaceStyle",
            );
        }
        Sw::On => true,
        Sw::Off => false,
        Sw::Toggle => !dark,
    };
    let asked = mac::osa(&dark_script(want));
    thread::sleep(Duration::from_millis(300));
    // Check the result from the preference itself (no permission needed): the switch
    // can go through even when the request timed out on macOS's permission question,
    // and then it must still be recorded so "undo" works.
    let now = mac::read_default("-g", "AppleInterfaceStyle", false).is_some_and(|v| v == "Dark");
    if now != want {
        return Err(match asked {
            Err(e) => mac::osa_error(e, "System Events"),
            Ok(_) => "macOS didn't switch the appearance. Try System Settings › Appearance.".into(),
        });
    }
    let label = format!("Turned dark mode {}", if want { "on" } else { "off" });
    journal::record(
        "setting",
        &label,
        undo_steps(&[&["/usr/bin/osascript", "-e", &dark_script(dark)]], false, "The appearance is back to how it was."),
    )?;
    done(
        format!("{label}.{} {UNDO_HINT}", if auto { " Automatic appearance switching remains enabled." } else { "" }),
        format!("osascript: {}", dark_script(want)),
    )
}

fn tap_to_click(s: Sw) -> Result<Outcome, String> {
    let current = read_bool("com.apple.AppleMultitouchTrackpad", "Clicking", false, false);
    let want = match s {
        Sw::Check => {
            return done(
                format!("Tap to click is {}.", if current { "on: a light tap on the trackpad clicks" } else { "off: you have to press the trackpad down to click" }),
                "defaults read com.apple.AppleMultitouchTrackpad Clicking",
            )
        }
        Sw::On => true,
        Sw::Off => false,
        Sw::Toggle => !current,
    };
    let v = if want { "true" } else { "false" };
    set_many(
        &[
            Write { domain: "com.apple.AppleMultitouchTrackpad", key: "Clicking", kind: "bool", value: v.into(), host: false },
            Write { domain: "com.apple.driver.AppleBluetoothMultitouch.trackpad", key: "Clicking", kind: "bool", value: v.into(), host: false },
            Write { domain: "-g", key: "com.apple.mouse.tapBehavior", kind: "int", value: if want { "1" } else { "0" }.into(), host: true },
        ],
        None,
        &format!("Turned tap to click {}", if want { "on" } else { "off" }),
        LOGOUT,
    )
}

fn mic_level(level: Option<Level>) -> Result<Outcome, String> {
    let current: u8 = mac::osa("input volume of (get volume settings)")
        .map_err(|e| mac::osa_error(e, "System Events"))?
        .parse()
        .map_err(|_| "This Mac has no microphone input that macOS can adjust right now.".to_string())?;
    let Some(level) = level else {
        return done(format!("Microphone level is {current}%."), "osascript: input volume of (get volume settings)");
    };
    let target = match level {
        Level::Up(n) => current.saturating_add(n).min(100),
        Level::Down(n) => current.saturating_sub(n),
        Level::To(n) => n.min(100),
    };
    mac::osa(&format!("set volume input volume {target}"))?;
    let now = mac::osa("input volume of (get volume settings)").unwrap_or_default();
    journal::record(
        "setting",
        &format!("Microphone level {current}% → {now}%"),
        undo_steps(&[&["/usr/bin/osascript", "-e", &format!("set volume input volume {current}")]], false, "The microphone level is back to how it was."),
    )?;
    done(format!("Microphone level is now {now}% (was {current}%). {UNDO_HINT}"), format!("osascript: set volume input volume {target}"))
}

fn alert_sounds(s: Sw) -> Result<Outcome, String> {
    let current: u8 = mac::osa("alert volume of (get volume settings)").map_err(|e| mac::osa_error(e, "System Events"))?.parse().unwrap_or(100);
    let target = match s {
        Sw::Check => {
            return done(
                if current == 0 { "Alert sounds are off.".to_string() } else { format!("Alert sounds are on, at {current}% of the main volume.") },
                "osascript: alert volume of (get volume settings)",
            )
        }
        Sw::On => 75,
        Sw::Off => 0,
        Sw::Toggle => if current == 0 { 75 } else { 0 },
    };
    if (target == 0) == (current == 0) && s != Sw::Toggle {
        return done(format!("Alert sounds are already {}. Nothing changed.", if current == 0 { "off" } else { "on" }), "No change needed.");
    }
    mac::osa(&format!("set volume alert volume {target}"))?;
    let now = mac::osa("alert volume of (get volume settings)").unwrap_or_default();
    let label = if target == 0 { "Turned off alert sounds".to_string() } else { format!("Turned alert sounds on ({now}%)") };
    journal::record(
        "setting",
        &label,
        undo_steps(&[&["/usr/bin/osascript", "-e", &format!("set volume alert volume {current}")]], false, "Alert sounds are back to how they were."),
    )?;
    done(
        format!("{label}. Music, videos and calls still play normally. {UNDO_HINT}"),
        format!("osascript: set volume alert volume {target}; read back {now}"),
    )
}

fn auto_correct(s: Sw) -> Result<Outcome, String> {
    let current = read_bool("-g", "NSAutomaticSpellingCorrectionEnabled", false, true);
    let want = match s {
        Sw::Check => return done(format!("Auto-correct is {}.", if current { "on" } else { "off" }), "defaults read -g NSAutomaticSpellingCorrectionEnabled"),
        Sw::On => true,
        Sw::Off => false,
        Sw::Toggle => !current,
    };
    let v = if want { "true" } else { "false" };
    set_many(
        &[
            Write { domain: "-g", key: "NSAutomaticSpellingCorrectionEnabled", kind: "bool", value: v.into(), host: false },
            Write { domain: "-g", key: "WebAutomaticSpellingCorrectionEnabled", kind: "bool", value: v.into(), host: false },
        ],
        None,
        &format!("Turned auto-correct {}", if want { "on" } else { "off" }),
        "Apps that are already open notice after you quit and reopen them. Spelling mistakes are still underlined.",
    )
}

fn smart_quotes(s: Sw) -> Result<Outcome, String> {
    let current = read_bool("-g", "NSAutomaticQuoteSubstitutionEnabled", false, true);
    let want = match s {
        Sw::Check => return done(format!("Smart (curly) quotes and dashes are {}.", if current { "on" } else { "off" }), "defaults read -g NSAutomaticQuoteSubstitutionEnabled"),
        Sw::On => true,
        Sw::Off => false,
        Sw::Toggle => !current,
    };
    let v = if want { "true" } else { "false" };
    set_many(
        &[
            Write { domain: "-g", key: "NSAutomaticQuoteSubstitutionEnabled", kind: "bool", value: v.into(), host: false },
            Write { domain: "-g", key: "NSAutomaticDashSubstitutionEnabled", kind: "bool", value: v.into(), host: false },
        ],
        None,
        &format!("Turned smart quotes and dashes {}", if want { "on" } else { "off: you'll get straight \" and ' quotes, which code needs" }),
        "Apps that are already open notice after you quit and reopen them.",
    )
}

fn shot_dir_default() -> PathBuf {
    files::home().join("Pictures/Screenshots")
}

fn screenshot_where() -> Result<Outcome, String> {
    let loc = mac::read_default("com.apple.screencapture", "location", false);
    let path = loc.as_deref().map(|l| PathBuf::from(l.trim_start_matches("file://"))).unwrap_or_else(|| files::home().join("Desktop"));
    let kind = mac::read_default("com.apple.screencapture", "type", false).unwrap_or_else(|| "png".into());
    done(
        format!(
            "Screenshots are saved to {} as {} files.{} To change it, say “save screenshots to a Screenshots folder”.",
            files::pretty(&path),
            kind.to_uppercase(),
            if loc.is_none() { " (That's the macOS default.)" } else { "" }
        ),
        "defaults read com.apple.screencapture location",
    )
}

fn screenshot_folder(place: Option<Place>, ctx: &Context) -> Result<Outcome, String> {
    let dir = match place {
        Some(p) => match &p {
            Place::Path(path) if !path.exists() => path.clone(),
            _ => files::resolve(&p, ctx)?.0,
        },
        None => shot_dir_default(),
    };
    let created = !dir.exists();
    if created {
        std::fs::create_dir_all(&dir).map_err(|e| format!("I couldn't create the folder {}: {e}", files::pretty(&dir)))?;
    }
    let shown = files::pretty(&dir);
    let out = mac::set_default(
        "com.apple.screencapture",
        "location",
        "string",
        &dir.to_string_lossy(),
        Some("SystemUIServer"),
        false,
        &format!("Screenshots now save to {shown}"),
    )?;
    Ok(add_text(out, &format!("{}{UNDO_HINT}", if created { format!("I created the folder {shown}. ") } else { String::new() })))
}

fn screenshot_format(f: Option<String>) -> Result<Outcome, String> {
    let current = mac::read_default("com.apple.screencapture", "type", false).unwrap_or_else(|| "png".into());
    let Some(f) = f else {
        return done(format!("Screenshots are saved as {} files.", current.to_uppercase()), "defaults read com.apple.screencapture type");
    };
    if !SHOT_FORMATS.contains(&f.as_str()) {
        return Err(format!("Screenshots can be saved as {}.", SHOT_FORMATS.iter().map(|s| s.to_uppercase()).collect::<Vec<_>>().join(", ")));
    }
    let out = mac::set_default("com.apple.screencapture", "type", "string", &f, Some("SystemUIServer"), false, &format!("Screenshots now save as {} files", f.to_uppercase()))?;
    Ok(add_text(out, UNDO_HINT))
}

fn guide(g: Guide) -> Result<Outcome, String> {
    let ax = "x-apple.systempreferences:com.apple.Accessibility-Settings.extension";
    let (pane, label, how): (String, &str, &str) = match g {
        Guide::Focus => (
            "com.apple.Focus-Settings.extension".into(),
            "Focus",
            "macOS only lets you switch Focus yourself: click Do Not Disturb and turn it on, or add a schedule. Quickest way next time: click Control Center (the two switches in the menu bar) › Focus.",
        ),
        Guide::Contrast => (
            format!("{ax}?Display"),
            "Accessibility › Display",
            "macOS protects these, so switch them yourself: turn on Increase contrast and Reduce transparency. For bigger text everywhere, say “make everything bigger”.",
        ),
        Guide::PointerSize => (
            format!("{ax}?Display"),
            "Accessibility › Display",
            "macOS protects this one: scroll to Pointer and drag Pointer size to the right. Tip: shaking the mouse makes the pointer big for a moment.",
        ),
        Guide::Zoom => (
            format!("{ax}?Zoom"),
            "Accessibility › Zoom",
            "Turn on “Use keyboard shortcuts to zoom”. Then Option-Command-8 turns zoom on or off, and Option-Command-= and Option-Command-minus zoom in and out.",
        ),
        Guide::VoiceOver => (
            format!("{ax}?VoiceOver"),
            "Accessibility › VoiceOver",
            "Switch VoiceOver on there. Anywhere, Command-F5 (or holding Command and pressing Touch ID three times) turns it on and off.",
        ),
        Guide::LockPassword => (
            "com.apple.Lock-Screen-Settings.extension".into(),
            "Lock Screen",
            "Set “Require password after screen saver begins or display is turned off” to Immediately. macOS asks for your password to change it.",
        ),
        Guide::BatteryPercent => (
            "com.apple.ControlCenter-Settings.extension".into(),
            "Control Center",
            "Scroll to Battery and turn on Show Percentage.",
        ),
        Guide::LanguageRegion => (
            "com.apple.Localization-Settings.extension".into(),
            "General › Language & Region",
            "Change Region, Date format, First day of week, Temperature and Number format there. To change your Mac's language, click + under Preferred Languages and drag it to the top (you'll need to restart).",
        ),
        Guide::Dictation => (
            "com.apple.Keyboard-Settings.extension".into(),
            "Keyboard",
            "Scroll to Dictation and switch it on. Then press the microphone key (F5) or press the Globe/fn key twice, and start talking.",
        ),
        Guide::TextReplacements => (
            "com.apple.Keyboard-Settings.extension".into(),
            "Keyboard",
            "Click Text Replacements…, then +. Type the short text (for example addr) under Replace and the full text under With. It works in most apps and syncs to your iPhone.",
        ),
    };
    let out = mac::open_settings(&pane, label)?;
    Ok(add_text(out, how))
}

// ---------- Screen scaling (CoreGraphics) ----------

type CFRef = *const c_void;
const UTF8: u32 = 0x0800_0100;

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(cf: CFRef);
    fn CFArrayGetCount(a: CFRef) -> isize;
    fn CFArrayGetValueAtIndex(a: CFRef, i: isize) -> CFRef;
    fn CFStringGetCString(s: CFRef, buf: *mut c_char, size: isize, enc: u32) -> u8;
    fn CFBooleanGetValue(b: CFRef) -> u8;
    fn CFEqual(a: CFRef, b: CFRef) -> u8;
    fn CFDictionaryCreate(alloc: CFRef, keys: *const CFRef, values: *const CFRef, n: isize, kcb: *const c_void, vcb: *const c_void) -> CFRef;
    static kCFBooleanTrue: CFRef;
    static kCFTypeDictionaryKeyCallBacks: u8;
    static kCFTypeDictionaryValueCallBacks: u8;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGMainDisplayID() -> u32;
    fn CGDisplayCopyDisplayMode(d: u32) -> CFRef;
    fn CGDisplayCopyAllDisplayModes(d: u32, opts: CFRef) -> CFRef;
    fn CGDisplayModeGetWidth(m: CFRef) -> usize;
    fn CGDisplayModeGetHeight(m: CFRef) -> usize;
    fn CGDisplayModeGetPixelWidth(m: CFRef) -> usize;
    fn CGDisplayModeGetRefreshRate(m: CFRef) -> f64;
    fn CGDisplayModeIsUsableForDesktopGUI(m: CFRef) -> bool;
    fn CGDisplayModeRelease(m: CFRef);
    fn CGBeginDisplayConfiguration(cfg: *mut CFRef) -> i32;
    fn CGConfigureDisplayWithDisplayMode(cfg: CFRef, d: u32, m: CFRef, opts: CFRef) -> i32;
    fn CGCompleteDisplayConfiguration(cfg: CFRef, option: u32) -> i32;
    fn CGCancelDisplayConfiguration(cfg: CFRef) -> i32;
    static kCGDisplayShowDuplicateLowResolutionModes: CFRef;
}

fn cf_string(s: CFRef) -> Option<String> {
    if s.is_null() {
        return None;
    }
    let mut buf = vec![0 as c_char; 1024];
    // SAFETY: s is a CFString; the buffer is 1024 bytes and NUL-terminated on success.
    unsafe {
        if CFStringGetCString(s, buf.as_mut_ptr(), buf.len() as isize, UTF8) == 0 {
            return None;
        }
        Some(CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned())
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mode {
    pub w: usize,
    pub h: usize,
    pub pw: usize,
    pub hz: f64,
}

/// Next screen size: `bigger` UI means fewer points across (lower "resolution").
/// Keeps the same Retina-ness, shape and (when possible) refresh rate.
pub fn pick_mode(cur: Mode, modes: &[Mode], bigger: bool) -> Option<usize> {
    let hidpi = cur.pw > cur.w;
    let ratio = cur.w as f64 / cur.h as f64;
    let fits = |m: &Mode| (m.pw > m.w) == hidpi && ((m.w as f64 / m.h as f64) - ratio).abs() < 0.02 && m.w >= 640;
    let mut best: Option<usize> = None;
    for (i, m) in modes.iter().enumerate() {
        if !fits(m) || (bigger && m.w >= cur.w) || (!bigger && m.w <= cur.w) {
            continue;
        }
        let better = match best {
            None => true,
            Some(b) => {
                let o = modes[b];
                if m.w != o.w {
                    if bigger { m.w > o.w } else { m.w < o.w }
                } else {
                    (m.hz - cur.hz).abs() < (o.hz - cur.hz).abs()
                }
            }
        };
        if better {
            best = Some(i);
        }
    }
    best
}

fn mode_of(m: CFRef) -> Mode {
    // SAFETY: m is a valid CGDisplayModeRef.
    unsafe {
        Mode {
            w: CGDisplayModeGetWidth(m),
            h: CGDisplayModeGetHeight(m),
            pw: CGDisplayModeGetPixelWidth(m),
            hz: CGDisplayModeGetRefreshRate(m),
        }
    }
}

fn current_mode() -> Option<(u32, Mode)> {
    // SAFETY: CoreGraphics calls on the main display; the copied mode is released.
    unsafe {
        let d = CGMainDisplayID();
        let m = CGDisplayCopyDisplayMode(d);
        if m.is_null() {
            return None;
        }
        let mode = mode_of(m);
        CGDisplayModeRelease(m);
        Some((d, mode))
    }
}

/// Lists usable modes and, when `bigger` is given, switches to the next one.
fn display_modes(display: u32, cur: Mode, bigger: Option<bool>) -> Result<(Vec<Mode>, Option<Mode>), String> {
    // SAFETY: the options dictionary, mode array and configuration are created and
    // released here; mode refs are used only while the array is alive.
    unsafe {
        let keys = [kCGDisplayShowDuplicateLowResolutionModes];
        let values = [kCFBooleanTrue];
        let opts = CFDictionaryCreate(null(), keys.as_ptr(), values.as_ptr(), 1, addr_of!(kCFTypeDictionaryKeyCallBacks) as *const c_void, addr_of!(kCFTypeDictionaryValueCallBacks) as *const c_void);
        let list = CGDisplayCopyAllDisplayModes(display, opts);
        if !opts.is_null() {
            CFRelease(opts);
        }
        if list.is_null() {
            return Err("macOS didn't list this display's sizes.".into());
        }
        let n = CFArrayGetCount(list);
        let mut refs = vec![];
        let mut modes = vec![];
        for i in 0..n {
            let m = CFArrayGetValueAtIndex(list, i);
            if CGDisplayModeIsUsableForDesktopGUI(m) {
                refs.push(m);
                modes.push(mode_of(m));
            }
        }
        let mut chosen = None;
        if let Some(bigger) = bigger {
            if let Some(i) = pick_mode(cur, &modes, bigger) {
                let mut cfg: CFRef = null();
                if CGBeginDisplayConfiguration(&mut cfg) != 0 {
                    CFRelease(list);
                    return Err("macOS refused to change the display.".into());
                }
                if CGConfigureDisplayWithDisplayMode(cfg, display, refs[i], null()) != 0 {
                    CGCancelDisplayConfiguration(cfg);
                    CFRelease(list);
                    return Err("macOS refused that display size.".into());
                }
                // 2 = kCGConfigurePermanently: keep it after restart.
                if CGCompleteDisplayConfiguration(cfg, 2) != 0 {
                    CFRelease(list);
                    return Err("macOS refused to change the display.".into());
                }
                chosen = Some(modes[i]);
            }
        }
        CFRelease(list);
        Ok((modes, chosen))
    }
}

fn screen_scale(s: Step) -> Result<Outcome, String> {
    let (display, cur) = current_mode().ok_or("I couldn't read the screen size.")?;
    let looks = |m: &Mode| format!("looks like {} × {}", m.w, m.h);
    let bigger = match s {
        Step::Check => {
            let (modes, _) = display_modes(display, cur, None)?;
            let more = pick_mode(cur, &modes, true).is_some();
            let less = pick_mode(cur, &modes, false).is_some();
            return done(
                format!(
                    "Your main screen {}.{}{}",
                    looks(&cur),
                    if more { " Say “make everything bigger” for larger text and icons." } else { " Text is already as big as this screen allows." },
                    if less { " Say “make everything smaller” for more space." } else { "" }
                ),
                format!("CGDisplayCopyDisplayMode: {}x{} px {} {}Hz", cur.w, cur.h, cur.pw, cur.hz),
            );
        }
        Step::More => true,
        Step::Less => false,
    };
    let (_, chosen) = display_modes(display, cur, Some(bigger))?;
    let Some(new) = chosen else {
        return done(
            if bigger {
                "Everything is already as big as this screen allows. For bigger text in some apps, press Command-plus inside the app; for zoom, say “turn on screen zoom”."
            } else {
                "This screen is already showing as much as it can."
            },
            "No other display size.",
        );
    };
    thread::sleep(Duration::from_millis(500));
    let now = current_mode().map(|(_, m)| m).unwrap_or(new);
    if now.w != new.w {
        return Err("macOS didn't switch the screen size. Try System Settings › Displays.".into());
    }
    let opposite = if bigger { "make everything smaller" } else { "make everything bigger" };
    let label = format!("Made everything {} (screen {}, was {} × {})", if bigger { "bigger" } else { "smaller" }, looks(&now), cur.w, cur.h);
    journal::record("setting", &label, Value::Null)?;
    done(
        format!("{label}. To go back, say “{opposite}”, or choose a size in System Settings › Displays."),
        format!("CGConfigureDisplayWithDisplayMode {}x{} → {}x{} (permanent)", cur.w, cur.h, now.w, now.h),
    )
}

// ---------- Sound output (CoreAudio) ----------

#[repr(C)]
struct Addr {
    sel: u32,
    scope: u32,
    elem: u32,
}

const fn fcc(s: &[u8; 4]) -> u32 {
    (s[0] as u32) << 24 | (s[1] as u32) << 16 | (s[2] as u32) << 8 | s[3] as u32
}

#[link(name = "CoreAudio", kind = "framework")]
extern "C" {
    fn AudioObjectGetPropertyDataSize(id: u32, a: *const Addr, qs: u32, q: *const c_void, size: *mut u32) -> i32;
    fn AudioObjectGetPropertyData(id: u32, a: *const Addr, qs: u32, q: *const c_void, size: *mut u32, data: *mut c_void) -> i32;
    fn AudioObjectSetPropertyData(id: u32, a: *const Addr, qs: u32, q: *const c_void, size: u32, data: *const c_void) -> i32;
}

const SYSTEM: u32 = 1;

fn default_output() -> Option<u32> {
    let a = Addr { sel: fcc(b"dOut"), scope: fcc(b"glob"), elem: 0 };
    let mut id = 0u32;
    let mut size = 4u32;
    // SAFETY: reads one AudioObjectID into `id`.
    let code = unsafe { AudioObjectGetPropertyData(SYSTEM, &a, 0, null(), &mut size, &mut id as *mut u32 as *mut c_void) };
    (code == 0).then_some(id)
}

/// Every device that can play sound: (id, name).
fn output_devices() -> Result<Vec<(u32, String)>, String> {
    let a = Addr { sel: fcc(b"dev#"), scope: fcc(b"glob"), elem: 0 };
    let mut size = 0u32;
    // SAFETY: standard CoreAudio property reads into correctly sized buffers.
    unsafe {
        if AudioObjectGetPropertyDataSize(SYSTEM, &a, 0, null(), &mut size) != 0 {
            return Err("macOS didn't list the sound devices.".into());
        }
        let mut ids = vec![0u32; size as usize / 4];
        if AudioObjectGetPropertyData(SYSTEM, &a, 0, null(), &mut size, ids.as_mut_ptr() as *mut c_void) != 0 {
            return Err("macOS didn't list the sound devices.".into());
        }
        let mut out = vec![];
        for id in ids {
            let streams = Addr { sel: fcc(b"stm#"), scope: fcc(b"outp"), elem: 0 };
            let mut n = 0u32;
            if AudioObjectGetPropertyDataSize(id, &streams, 0, null(), &mut n) != 0 || n == 0 {
                continue;
            }
            let name_addr = Addr { sel: fcc(b"lnam"), scope: fcc(b"glob"), elem: 0 };
            let mut s: CFRef = null();
            let mut sz = std::mem::size_of::<CFRef>() as u32;
            if AudioObjectGetPropertyData(id, &name_addr, 0, null(), &mut sz, &mut s as *mut CFRef as *mut c_void) == 0 && !s.is_null() {
                let name = cf_string(s).unwrap_or_else(|| format!("Device {id}"));
                CFRelease(s);
                out.push((id, name));
            }
        }
        Ok(out)
    }
}

/// Which device name best matches "headphones", "airpods", "macbook speakers"…
pub fn match_device(names: &[String], wanted: &str) -> Option<usize> {
    let w = wanted.to_lowercase();
    let lower: Vec<String> = names.iter().map(|n| n.to_lowercase()).collect();
    if let Some(i) = lower.iter().position(|n| *n == w || n.contains(&w)) {
        return Some(i);
    }
    let synonyms: &[&str] = if w.contains("headphone") || w.contains("earbud") || w.contains("headset") || w.contains("earphone") {
        &["headphone", "airpods", "beats", "buds", "headset", "earphone"]
    } else if w.contains("airpod") {
        &["airpods"]
    } else if w.contains("hdmi") || w.contains("tv") || w.contains("monitor") || w.contains("display") {
        &["hdmi", "tv", "display", "monitor", "lg", "dell", "samsung"]
    } else if w.contains("built") || w.contains("internal") || w.contains("mac") || w.contains("laptop") || w.contains("computer") || w == "speakers" || w == "speaker" {
        &["macbook", "imac", "built-in", "internal", "speakers"]
    } else {
        &[]
    };
    synonyms.iter().find_map(|s| lower.iter().position(|n| n.contains(s))).or_else(|| {
        w.split_whitespace().filter(|p| p.len() >= 3).find_map(|p| lower.iter().position(|n| n.contains(p)))
    })
}

fn sound_output(name: Option<String>) -> Result<Outcome, String> {
    let devices = output_devices()?;
    let current = default_output();
    let current_name = devices.iter().find(|d| Some(d.0) == current).map(|d| d.1.clone()).unwrap_or_else(|| "unknown".into());
    let list = devices.iter().map(|d| format!("  {}{}", d.1, if Some(d.0) == current { " (in use)" } else { "" })).collect::<Vec<_>>().join("\n");
    let Some(wanted) = name else {
        return done(format!("Sound is playing through {current_name}.\n\nSound outputs:\n{list}\n\nSay “play sound through <name>” to switch."), "CoreAudio default output device");
    };
    let names: Vec<String> = devices.iter().map(|d| d.1.clone()).collect();
    let Some(i) = match_device(&names, &wanted) else {
        return Err(format!("I couldn't find “{wanted}” among the sound outputs. If it's Bluetooth, make sure it's connected first.\n\nSound outputs:\n{list}"));
    };
    let (id, new_name) = devices[i].clone();
    if Some(id) == current {
        return done(format!("Sound is already playing through {new_name}."), "No change needed.");
    }
    let a = Addr { sel: fcc(b"dOut"), scope: fcc(b"glob"), elem: 0 };
    // SAFETY: writes one AudioObjectID.
    let code = unsafe { AudioObjectSetPropertyData(SYSTEM, &a, 0, null(), 4, &id as *const u32 as *const c_void) };
    if code != 0 {
        return Err(format!("macOS refused to switch to {new_name} (code {code})."));
    }
    thread::sleep(Duration::from_millis(200));
    if default_output() != Some(id) {
        return Err(format!("macOS didn't switch to {new_name}. Try System Settings › Sound."));
    }
    journal::record("setting", &format!("Sound output {current_name} → {new_name}"), Value::Null)?;
    done(
        format!("Sound now plays through {new_name} (was {current_name}). To switch back, say “play sound through {current_name}”."),
        format!("AudioObjectSetPropertyData kAudioHardwarePropertyDefaultOutputDevice = {id}"),
    )
}

// ---------- Night Shift (private CoreBrightness) ----------

#[link(name = "objc")]
extern "C" {
    fn objc_getClass(name: *const c_char) -> *mut c_void;
    fn sel_registerName(name: *const c_char) -> *mut c_void;
    fn objc_msgSend();
}

type Id = *mut c_void;

/// Creates a CBBlueLightClient, or None when this macOS doesn't have it.
fn blue_light_client() -> Option<Id> {
    // SAFETY: loads the system framework and sends alloc/init to its class.
    unsafe {
        let handle = libc::dlopen(c"/System/Library/PrivateFrameworks/CoreBrightness.framework/CoreBrightness".as_ptr(), libc::RTLD_LAZY);
        if handle.is_null() {
            return None;
        }
        let cls = objc_getClass(c"CBBlueLightClient".as_ptr());
        if cls.is_null() {
            return None;
        }
        let send: unsafe extern "C" fn(Id, Id) -> Id = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        let obj = send(send(cls, sel_registerName(c"alloc".as_ptr())), sel_registerName(c"init".as_ptr()));
        (!obj.is_null()).then_some(obj)
    }
}

fn release(obj: Id) {
    // SAFETY: obj came from alloc/init.
    unsafe {
        let send: unsafe extern "C" fn(Id, Id) -> Id = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        send(obj, sel_registerName(c"release".as_ptr()));
    }
}

/// Whether Night Shift is on now.
fn night_shift_read() -> Result<bool, String> {
    let client = blue_light_client().ok_or(NO_NIGHT_SHIFT)?;
    // Status struct: {BOOL active; BOOL enabled; BOOL sunSchedulePermitted; int mode; …} ≈ 40 bytes.
    let mut status = [0u64; 8];
    // SAFETY: getBlueLightStatus: fills a struct smaller than the 64-byte buffer.
    let ok = unsafe {
        let send: unsafe extern "C" fn(Id, Id, *mut c_void) -> bool = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        send(client, sel_registerName(c"getBlueLightStatus:".as_ptr()), status.as_mut_ptr() as *mut c_void)
    };
    release(client);
    if !ok {
        return Err(NO_NIGHT_SHIFT.into());
    }
    let bytes = status[0].to_ne_bytes();
    Ok(bytes[1] != 0)
}

const NO_NIGHT_SHIFT: &str = "This Mac doesn't offer Night Shift to OSBox (it may be an older model or an external display without it). Try System Settings › Displays › Night Shift.";

fn night_script(on: bool) -> String {
    format!(
        "ObjC.import('Foundation'); $.NSBundle.bundleWithPath('/System/Library/PrivateFrameworks/CoreBrightness.framework').load; var c = $.NSClassFromString('CBBlueLightClient').alloc.init; c.setEnabled({on}) ? 'ok' : 'failed'"
    )
}

fn night_shift(s: Sw) -> Result<Outcome, String> {
    let on = night_shift_read()?;
    let want = match s {
        Sw::Check => return done(format!("Night Shift is {}.", if on { "on: the screen uses warmer colours" } else { "off" }), "CBBlueLightClient getBlueLightStatus:"),
        Sw::On => true,
        Sw::Off => false,
        Sw::Toggle => !on,
    };
    if want == on {
        return done(format!("Night Shift is already {}. Nothing changed.", if on { "on" } else { "off" }), "No change needed.");
    }
    let client = blue_light_client().ok_or(NO_NIGHT_SHIFT)?;
    // SAFETY: setEnabled: takes one BOOL and returns BOOL.
    let ok = unsafe {
        let send: unsafe extern "C" fn(Id, Id, bool) -> bool = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        send(client, sel_registerName(c"setEnabled:".as_ptr()), want)
    };
    release(client);
    thread::sleep(Duration::from_millis(300));
    let now = night_shift_read()?;
    if !ok || now != want {
        let _ = mac::open_settings("com.apple.Displays-Settings.extension", "Displays");
        return Err("macOS didn't switch Night Shift, so I opened System Settings › Displays: click Night Shift… there.".into());
    }
    let label = format!("Turned Night Shift {}", if want { "on" } else { "off" });
    journal::record(
        "setting",
        &label,
        undo_steps(&[&["/usr/bin/osascript", "-l", "JavaScript", "-e", &night_script(on)]], false, "Night Shift is back to how it was."),
    )?;
    done(
        format!("{label}.{} {UNDO_HINT}", if want { " The screen now uses warmer colours, which are easier on the eyes at night." } else { "" }),
        "CBBlueLightClient setEnabled:",
    )
}

// ---------- Dock, pointer, keys, colours ----------

fn dock(c: DockChange) -> Result<Outcome, String> {
    match c {
        DockChange::Check => {
            let hide = read_bool("com.apple.dock", "autohide", false, false);
            let size = mac::read_default("com.apple.dock", "tilesize", false).unwrap_or_else(|| "48".into());
            let side = mac::read_default("com.apple.dock", "orientation", false).unwrap_or_else(|| "bottom".into());
            let mag = read_bool("com.apple.dock", "magnification", false, false);
            done(
                format!(
                    "Dock: on the {side}, icon size {size} (16 is smallest, 128 largest), {}, magnification {}.",
                    if hide { "hides automatically" } else { "always shown" },
                    if mag { "on" } else { "off" }
                ),
                "defaults read com.apple.dock",
            )
        }
        DockChange::AutoHide(on) => bool_pref(&AUTOHIDE, if on { Sw::On } else { Sw::Off }),
        DockChange::Magnify(on) => bool_pref(&MAGNIFY, if on { Sw::On } else { Sw::Off }),
        DockChange::Position(side) => {
            let out = mac::set_default("com.apple.dock", "orientation", "string", side, Some("Dock"), false, &format!("Moved the Dock to the {side} of the screen"))?;
            Ok(add_text(out, UNDO_HINT))
        }
        DockChange::Size(s) => {
            let current: i64 = mac::read_default("com.apple.dock", "tilesize", false).and_then(|v| v.parse::<f64>().ok()).map(|v| v as i64).unwrap_or(48);
            let new = match s {
                Step::More => (current + 16).min(128),
                Step::Less => (current - 16).max(16),
                Step::Check => return dock(DockChange::Check),
            };
            if new == current {
                return done(format!("The Dock is already as {} as it gets.", if s == Step::More { "big" } else { "small" }), "No change needed.");
            }
            let out = mac::set_default("com.apple.dock", "tilesize", "int", &new.to_string(), Some("Dock"), false, &format!("Made the Dock {} (icon size {current} → {new})", if s == Step::More { "bigger" } else { "smaller" }))?;
            Ok(add_text(out, UNDO_HINT))
        }
    }
}

/// Moves one notch along System Settings' slider values. `faster` moves toward
/// the end of the list (lower values mean faster here).
pub fn next_notch(list: &[i64], current: i64, faster: bool) -> i64 {
    let i = list.iter().enumerate().min_by_key(|(_, v)| (**v - current).abs()).map(|(i, _)| i).unwrap_or(0);
    let j = if faster { (i + 1).min(list.len() - 1) } else { i.saturating_sub(1) };
    list[j]
}

/// Pointer speed (0–3 slider) one step faster or slower.
pub fn next_speed(current: f64, faster: bool) -> f64 {
    let v = if faster { current + 0.5 } else { current - 0.5 };
    (v.clamp(0.0, 3.0) * 100.0).round() / 100.0
}

fn pointer_speed(s: Step) -> Result<Outcome, String> {
    let read = |key: &str| mac::read_default("-g", key, false).and_then(|v| v.parse::<f64>().ok());
    let mouse = read("com.apple.mouse.scaling").unwrap_or(1.0);
    let pad = read("com.apple.trackpad.scaling").unwrap_or(1.0);
    let faster = match s {
        Step::Check => {
            return done(
                format!("Pointer speed: trackpad {pad}, mouse {mouse} (0 is slowest, 3 is fastest)."),
                "defaults read -g com.apple.trackpad.scaling / com.apple.mouse.scaling",
            )
        }
        Step::More => true,
        Step::Less => false,
    };
    let (m, p) = (next_speed(mouse, faster), next_speed(pad, faster));
    if m == mouse && p == pad {
        return done(format!("The pointer is already as {} as macOS allows.", if faster { "fast" } else { "slow" }), "No change needed.");
    }
    set_many(
        &[
            Write { domain: "-g", key: "com.apple.mouse.scaling", kind: "float", value: m.to_string(), host: false },
            Write { domain: "-g", key: "com.apple.trackpad.scaling", kind: "float", value: p.to_string(), host: false },
        ],
        None,
        &format!("Made the pointer {} (trackpad {pad} → {p}, mouse {mouse} → {m})", if faster { "faster" } else { "slower" }),
        LOGOUT,
    )
}

fn key_repeat(s: Step) -> Result<Outcome, String> {
    let read = |key: &str, d: i64| mac::read_default("-g", key, false).and_then(|v| v.parse::<f64>().ok()).map(|v| v as i64).unwrap_or(d);
    let rate = read("KeyRepeat", 6);
    let delay = read("InitialKeyRepeat", 25);
    let faster = match s {
        Step::Check => {
            return done(
                format!("Key repeat: rate {rate}, delay {delay} (lower is faster; System Settings' fastest are 2 and 15)."),
                "defaults read -g KeyRepeat / InitialKeyRepeat",
            )
        }
        Step::More => true,
        Step::Less => false,
    };
    let (r2, d2) = (next_notch(KEY_REPEAT, rate, faster), next_notch(KEY_DELAY, delay, faster));
    if r2 == rate && d2 == delay {
        return done(format!("Keys already repeat as {} as System Settings allows.", if faster { "fast" } else { "slowly" }), "No change needed.");
    }
    set_many(
        &[
            Write { domain: "-g", key: "KeyRepeat", kind: "int", value: r2.to_string(), host: false },
            Write { domain: "-g", key: "InitialKeyRepeat", kind: "int", value: d2.to_string(), host: false },
        ],
        None,
        &format!("Made keys repeat {} (rate {rate} → {r2}, delay {delay} → {d2})", if faster { "faster" } else { "slower" }),
        LOGOUT,
    )
}

fn accent_color(c: Option<String>) -> Result<Outcome, String> {
    let current = mac::read_default("-g", "AppleAccentColor", false).and_then(|v| v.parse::<i32>().ok());
    let current_name = current.and_then(|n| COLORS.iter().find(|c| c.1 == n)).map(|c| c.0).unwrap_or("multicolor (the default)");
    let Some(name) = c else {
        return done(
            format!("Your accent color is {current_name}. Choices: {}.", COLORS.iter().map(|c| c.0).collect::<Vec<_>>().join(", ")),
            "defaults read -g AppleAccentColor",
        );
    };
    let (n, accent, highlight) = COLORS.iter().find(|c| c.0 == name).ok_or_else(|| format!("Choose one of: {}.", COLORS.iter().map(|c| c.0).collect::<Vec<_>>().join(", ")))?;
    set_many(
        &[
            Write { domain: "-g", key: "AppleAccentColor", kind: "int", value: accent.to_string(), host: false },
            Write { domain: "-g", key: "AppleHighlightColor", kind: "string", value: highlight.to_string(), host: false },
        ],
        None,
        &format!("Accent and highlight color set to {n} (was {current_name})"),
        "Apps pick it up when you reopen them; everything uses it after you log out and back in.",
    )
}

fn scroll_bars(s: Sw) -> Result<Outcome, String> {
    let current = mac::read_default("-g", "AppleShowScrollBars", false).unwrap_or_else(|| "Automatic".into());
    let value = match s {
        Sw::Check => {
            let text = match current.as_str() {
                "Always" => "Scroll bars are always shown.",
                "WhenScrolling" => "Scroll bars show only while you scroll.",
                _ => "Scroll bars are automatic: shown with a mouse, hidden with a trackpad until you scroll.",
            };
            return done(text, "defaults read -g AppleShowScrollBars");
        }
        Sw::On => "Always",
        Sw::Off => "Automatic",
        Sw::Toggle => if current == "Always" { "Automatic" } else { "Always" },
    };
    let label = if value == "Always" { "Scroll bars are now always shown" } else { "Scroll bars are back to automatic" };
    let out = mac::set_default("-g", "AppleShowScrollBars", "string", value, None, false, label)?;
    Ok(add_text(out, UNDO_HINT))
}

fn hot_corners(s: Sw) -> Result<Outcome, String> {
    const CORNERS: [(&str, &str); 4] = [("wvous-tl-corner", "top left"), ("wvous-tr-corner", "top right"), ("wvous-bl-corner", "bottom left"), ("wvous-br-corner", "bottom right")];
    let name = |v: i64| match v {
        2 => "Mission Control",
        3 => "Application windows",
        4 => "Desktop",
        5 => "Start screen saver",
        6 => "Disable screen saver",
        7 => "Dashboard",
        10 => "Put display to sleep",
        11 => "Launchpad",
        12 => "Notification Center",
        13 => "Lock screen",
        14 => "Quick Note",
        _ => "nothing",
    };
    let values: Vec<i64> = CORNERS.iter().map(|(k, _)| mac::read_default("com.apple.dock", k, false).and_then(|v| v.parse().ok()).unwrap_or(1)).collect();
    let active: Vec<String> = CORNERS.iter().zip(&values).filter(|(_, v)| **v > 1).map(|((_, n), v)| format!("{n}: {}", name(*v))).collect();
    match s {
        Sw::Off => {
            if active.is_empty() {
                return done("Hot corners are already all off.", "No change needed.");
            }
            let writes: Vec<Write> = CORNERS.iter().map(|(k, _)| Write { domain: "com.apple.dock", key: k, kind: "int", value: "1".into(), host: false }).collect();
            set_many(&writes, Some("Dock"), &format!("Turned off hot corners (were {})", active.join(", ")), "Moving the pointer into a corner does nothing now.")
        }
        Sw::On | Sw::Toggle => {
            let out = mac::open_settings("com.apple.Desktop-Settings.extension", "Desktop & Dock")?;
            Ok(add_text(out, "Scroll down and click Hot Corners… to choose what each corner does."))
        }
        Sw::Check => done(
            if active.is_empty() { "No hot corners are set.".to_string() } else { format!("Hot corners: {}. Say “turn off hot corners” to switch them all off.", active.join("; ")) },
            "defaults read com.apple.dock wvous-*-corner",
        ),
    }
}

fn screen_saver(minutes: Option<u32>) -> Result<Outcome, String> {
    let current = mac::read_default("com.apple.screensaver", "idleTime", true).and_then(|v| v.parse::<u32>().ok());
    let Some(m) = minutes else {
        return done(
            match current {
                Some(0) => "The screen saver never starts on its own.".to_string(),
                Some(s) => format!("The screen saver starts after {} minutes of no activity.", s / 60),
                None => "The screen saver uses the macOS default timing (about 20 minutes). To check exactly, see System Settings › Lock Screen.".to_string(),
            },
            "defaults -currentHost read com.apple.screensaver idleTime",
        );
    };
    let label = if m == 0 { "The screen saver no longer starts on its own".to_string() } else { format!("The screen saver now starts after {m} minute{} of no activity", if m == 1 { "" } else { "s" }) };
    let out = mac::set_default("com.apple.screensaver", "idleTime", "int", &(m * 60).to_string(), None, true, &label)?;
    Ok(add_text(out, &format!("If System Settings › Lock Screen still shows the old time, set it there. {UNDO_HINT}")))
}

// ---------- Wallpaper ----------

const PICTURE_TYPES: &[&str] = &["jpg", "jpeg", "png", "heic", "heif", "tif", "tiff", "gif", "bmp", "webp"];

fn wallpaper(path: Option<PathBuf>) -> Result<Outcome, String> {
    let path = match path {
        Some(p) => p,
        None => mac::osa("tell application \"Finder\" to get POSIX path of (item 1 of (get selection) as alias)")
            .map_err(|e| {
                if e.contains("-1743") || e.contains("Not authorized") {
                    mac::osa_error(e, "Finder")
                } else {
                    "Select a picture in Finder first, or type its path, e.g. “change wallpaper to ~/Pictures/beach.jpg”.".to_string()
                }
            })
            .map(PathBuf::from)?,
    };
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if !path.is_file() {
        return Err(format!("I couldn't find the picture {}.", files::pretty(&path)));
    }
    if !PICTURE_TYPES.contains(&ext.as_str()) {
        return Err(format!("{} isn't a picture OSBox can use as wallpaper (try JPG, PNG or HEIC).", files::pretty(&path)));
    }
    let old = mac::osa("tell application \"System Events\" to get picture of desktop 1").ok().filter(|p| Path::new(p).is_file());
    let set = |p: &str| format!("tell application \"System Events\" to tell every desktop to set picture to {}", applescript_text(p));
    let p = path.to_string_lossy().to_string();
    mac::osa(&set(&p)).map_err(|e| mac::osa_error(e, "System Events"))?;
    let now = mac::osa("tell application \"System Events\" to get picture of desktop 1").unwrap_or_default();
    if now != p {
        return Err("macOS didn't change the wallpaper. Try System Settings › Wallpaper.".into());
    }
    let label = format!("Wallpaper set to {}", files::pretty(&path));
    let undo = match &old {
        Some(o) => undo_steps(&[&["/usr/bin/osascript", "-e", &set(o)]], false, "The wallpaper is back to how it was."),
        None => Value::Null,
    };
    journal::record("setting", &label, undo)?;
    done(
        format!("{label} on every screen.{}", if old.is_some() { format!(" {UNDO_HINT}") } else { " Your old wallpaper was a built-in one; choose it again in System Settings › Wallpaper if you want it back.".into() }),
        format!("osascript: {}", set(&p)),
    )
}

// ---------- Clock, startup sound (admin) ----------

fn current_zone() -> Option<String> {
    let link = std::fs::read_link("/etc/localtime").ok()?;
    let s = link.to_string_lossy().to_string();
    s.split("zoneinfo/").nth(1).map(String::from)
}

fn clock_check() -> Result<Outcome, String> {
    let now = mac::cmd("/bin/date", &["+%A %e %B %Y, %H:%M"]).unwrap_or_default();
    let zone = current_zone().unwrap_or_else(|| "unknown".into());
    let auto = mac::read_default("/Library/Preferences/com.apple.timezone.auto", "Active", false).map(|v| truthy(&v));
    done(
        format!(
            "Your Mac says it's {now}, time zone {zone}.{} If that's wrong, say “my clock is wrong” and OSBox will turn on automatic time.",
            match auto {
                Some(true) => " The time zone is set automatically from your location.",
                Some(false) => " The time zone is set by hand.",
                None => "",
            }
        ),
        "date; readlink /etc/localtime",
    )
}

fn clock_fix(zone: Option<String>) -> Result<Outcome, String> {
    let old = current_zone();
    if let Some(z) = &zone {
        if z != "GMT" && (z.starts_with('/') || z.contains("..") || !Path::new("/usr/share/zoneinfo").join(z).is_file()) {
            return Err(format!("I don't know the time zone “{z}”. Try a city, like “set time zone to London”, or a name like Europe/London."));
        }
    }
    let mut line = "/usr/sbin/systemsetup -setusingnetworktime on".to_string();
    if let Some(z) = &zone {
        line.push_str(&format!(" && /usr/sbin/systemsetup -settimezone {}", crate::native::quote(z)));
    }
    mac::admin(&line, "OSBox wants to set your Mac's clock automatically.")?;
    let now_zone = current_zone();
    let now = mac::cmd("/bin/date", &["+%H:%M"]).unwrap_or_default();
    let mut text = format!("Automatic time is on. The clock now says {now}");
    if let Some(z) = &zone {
        text.push_str(&format!(", time zone {}", now_zone.clone().unwrap_or_else(|| z.clone())));
    }
    text.push('.');
    let undo = match (&zone, &old) {
        (Some(_), Some(o)) => {
            text.push_str(&format!(" {UNDO_HINT}"));
            undo_steps(&[&["/usr/sbin/systemsetup", "-settimezone", o]], true, "The time zone is back to how it was.")
        }
        _ => Value::Null,
    };
    text.push_str(" If the time is still wrong, check you're online: the Mac gets the time from Apple's time server.");
    journal::record("setting", &format!("Turned on automatic time{}", zone.as_deref().map(|z| format!(" and set time zone to {z}")).unwrap_or_default()), undo)?;
    done(text, format!("admin: {line}"))
}

fn startup_muted() -> bool {
    mac::cmd("/usr/sbin/nvram", &["StartupMute"]).map(|v| v.contains("%01")).unwrap_or(false)
}

fn startup_chime(s: Sw) -> Result<Outcome, String> {
    let muted = startup_muted();
    let mute = match s {
        Sw::Check => return done(format!("The startup sound is {}.", if muted { "off" } else { "on" }), "nvram StartupMute"),
        Sw::Off => true,
        Sw::On => false,
        Sw::Toggle => !muted,
    };
    if mute == muted {
        return done(format!("The startup sound is already {}. Nothing changed.", if muted { "off" } else { "on" }), "No change needed.");
    }
    let value = format!("StartupMute=%0{}", if mute { 1 } else { 0 });
    mac::admin(&format!("/usr/sbin/nvram {value}"), "OSBox wants to change your Mac's startup sound.")?;
    if startup_muted() != mute {
        return Err("macOS didn't keep the change. You can also use System Settings › Sound › Play sound on startup.".into());
    }
    let label = format!("Turned the startup sound {}", if mute { "off" } else { "on" });
    let back = format!("StartupMute=%0{}", if muted { 1 } else { 0 });
    journal::record("setting", &label, undo_steps(&[&["/usr/sbin/nvram", &back]], true, "The startup sound is back to how it was."))?;
    done(format!("{label}. You'll notice next time the Mac starts. {UNDO_HINT}"), format!("admin: nvram {value}"))
}

// ---------- 12. Permissions ----------

fn privacy_url(perm: usize) -> String {
    format!("x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?{}", PERMS[perm].1)
}

fn privacy_page(perm: usize, app: Option<String>) -> Result<Outcome, String> {
    let (_, anchor, label, _, _) = PERMS[perm];
    // Calendars and Reminders for OSBox itself: ask macOS directly, which shows the
    // Allow prompt and adds OSBox to the list.
    // "allow calendar access": the permission's own name isn't an app.
    let (_, _, _, words, _) = PERMS[perm];
    let app = app.filter(|a| { let a = a.to_lowercase(); !words.contains(&a.as_str()) && !matches!(a.as_str(), "calendar" | "calendars" | "reminders" | "reminder" | "contacts" | "access" | "it" | "me" | "my mac") });
    let for_osbox = app.as_deref().is_none_or(|a| a.eq_ignore_ascii_case("osbox"));
    if for_osbox && matches!(anchor, "Privacy_Calendars" | "Privacy_Reminders") {
        let reminders = anchor == "Privacy_Reminders";
        if super::apps::request_access(reminders) {
            return done(
                format!("OSBox can use your {}. Try “{}”.", if reminders { "reminders" } else { "calendar" }, if reminders { "what are my reminders" } else { "what's on my calendar today" }),
                "EventKit authorizationStatus",
            );
        }
        // Not allowed yet: the OSBox app asks macOS itself (it recognises this text).
        return done(
            if reminders { super::apps::REM_DENIED } else { super::apps::CAL_DENIED },
            "EventKit authorizationStatus: not allowed yet",
        );
    }
    let out = mac::open_settings(&privacy_url(perm), &format!("Privacy & Security › {label}"))?;
    let who = app.clone().unwrap_or_else(|| "the app".into());
    let restart = matches!(label, "Screen & System Audio Recording" | "Accessibility" | "Full Disk Access" | "Input Monitoring");
    // Only some lists have a + button; the rest show apps after they ask for access.
    let addable = matches!(anchor, "Privacy_Accessibility" | "Privacy_AllFiles" | "Privacy_ScreenCapture" | "Privacy_ListenEvent" | "Privacy_DevTools");
    let missing = if addable {
        format!("If {who} isn't listed, click + and choose it in Applications.")
    } else {
        format!("Apps appear here only after they ask for access: if {who} isn't listed, open {who}, use the feature once, and click Allow when macOS asks.")
    };
    let mut how = format!(
        "Find {who} in the list and switch it on. {missing}{}",
        if restart { format!(" Then quit {who} completely and reopen it: macOS applies this permission only after a restart of the app.") } else { String::new() }
    );
    if app.is_some() && !PERMS[perm].0.is_empty() {
        how.push_str(&format!("\nIf it's already on but still doesn't work, say “reset {} permission for {who}” so macOS asks again.", label.to_lowercase()));
    }
    Ok(add_text(out, &how))
}

/// The bundle ID of an installed app, e.g. Zoom → us.zoom.xos.
/// The app's location: an absolute path bound at preview time, or a name looked up.
fn app_path(app: &str) -> Result<PathBuf, String> {
    if app.starts_with('/') {
        let p = PathBuf::from(app);
        if p.extension().is_some_and(|e| e == "app") && p.is_dir() {
            return Ok(p);
        }
        return Err(format!("The app at {app} isn't there any more."));
    }
    mac::find_app(app).ok_or_else(|| format!("I couldn't find an app called “{app}” on this Mac."))
}

fn bundle_id(app: &str) -> Result<(String, String), String> {
    let path = app_path(app)?;
    let info = path.join("Contents/Info");
    let id = mac::cmd("/usr/bin/defaults", &["read", &info.to_string_lossy(), "CFBundleIdentifier"]).map_err(|_| format!("I couldn't read {app}'s app ID."))?;
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| app.to_string());
    Ok((id, name))
}

/// Bundle IDs are reverse-DNS names; refuse anything else before passing it on.
pub fn valid_bundle_id(id: &str) -> bool {
    !id.is_empty() && id.len() < 200 && id.contains('.') && id.chars().all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c))
}

fn privacy_reset(perm: usize, app: Option<String>) -> Result<Outcome, String> {
    let (services, _, label, _, _) = PERMS[perm];
    if services.is_empty() {
        return privacy_page(perm, app);
    }
    let target = match &app {
        Some(a) => {
            let (id, name) = bundle_id(a)?;
            if !valid_bundle_id(&id) {
                return Err(format!("{name} has an unusual app ID, so OSBox won't reset it."));
            }
            Some((id, name))
        }
        None => None,
    };
    let mut trace = vec![];
    for service in services {
        let mut args = vec!["reset", *service];
        if let Some((id, _)) = &target {
            args.push(id);
        }
        mac::cmd("/usr/bin/tccutil", &args).map_err(|e| format!("macOS refused to reset the permission: {e}"))?;
        trace.push(format!("tccutil {}", args.join(" ")));
    }
    let who = target.as_ref().map(|t| t.1.clone()).unwrap_or_else(|| "every app".into());
    journal::record("privacy", &format!("Reset the {label} permission for {who}"), Value::Null)?;
    done(
        format!(
            "Reset the {label} permission for {who}. {} macOS will ask again the next time it's needed: click Allow.",
            if target.is_some() { format!("Quit {who} completely and reopen it.") } else { "Quit and reopen the apps you use.".into() }
        ),
        trace.join("; "),
    )
}

// ---------- 17. Windows ----------

fn show_desktop() -> Result<Outcome, String> {
    let program = "/System/Applications/Mission Control.app/Contents/MacOS/Mission Control";
    if !Path::new(program).exists() {
        return Err("Mission Control isn't where macOS normally keeps it. Use the keyboard: press fn-F11 or Command-F3.".into());
    }
    std::process::Command::new(program).arg("1").spawn().map_err(|e| format!("I couldn't show the desktop: {e}"))?;
    done(
        "Moved all windows aside to show your desktop. Click any window's edge, or ask again, to bring them back.",
        format!("{program} 1"),
    )
}

/// Main screen's usable area in System Events coordinates: (left, top, width, height).
fn visible_frame() -> Result<(i64, i64, i64, i64), String> {
    let out = mac::jxa("ObjC.import('AppKit'); var s=$.NSScreen.mainScreen; var f=s.frame, v=s.visibleFrame; [Math.round(v.origin.x), Math.round(f.size.height-(v.origin.y+v.size.height)), Math.round(v.size.width), Math.round(v.size.height)].join(' ')")?;
    parse_frame(&out).ok_or_else(|| "I couldn't read the screen size.".into())
}

pub fn parse_frame(s: &str) -> Option<(i64, i64, i64, i64)> {
    let v: Vec<i64> = s.split_whitespace().filter_map(|n| n.parse::<f64>().ok().map(|f| f as i64)).collect();
    (v.len() == 4 && v[2] > 0 && v[3] > 0).then(|| (v[0], v[1], v[2], v[3]))
}

fn side_by_side(a: &str, b: &str) -> Result<Outcome, String> {
    let (ida, name_a) = bundle_id(a)?;
    let (idb, name_b) = bundle_id(b)?;
    if !valid_bundle_id(&ida) || !valid_bundle_id(&idb) {
        return Err("One of those apps has an unusual app ID, so OSBox won't move it.".into());
    }
    let (x, y, w, h) = visible_frame()?;
    let half = w / 2;
    let script = format!(
        "tell application id {ida} to activate
tell application id {idb} to activate
delay 0.6
tell application \"System Events\"
  set pa to first process whose bundle identifier is {ida}
  set pb to first process whose bundle identifier is {idb}
  if (count of windows of pa) is 0 then error \"{na} has no open window\"
  if (count of windows of pb) is 0 then error \"{nb} has no open window\"
  set position of window 1 of pa to {{{x}, {y}}}
  set size of window 1 of pa to {{{half}, {h}}}
  set position of window 1 of pb to {{{x2}, {y}}}
  set size of window 1 of pb to {{{half}, {h}}}
end tell",
        ida = applescript_text(&ida),
        idb = applescript_text(&idb),
        na = name_a.replace('"', ""),
        nb = name_b.replace('"', ""),
        x2 = x + half,
    );
    mac::osa(&script).map_err(|e| {
        if e.contains("has no open window") {
            format!("{} Open a window in it and ask again.", e.rsplit(':').next().unwrap_or(&e).trim())
        } else {
            ax_error(e)
        }
    })?;
    journal::record("windows", &format!("Put {name_a} and {name_b} side by side"), Value::Null)?;
    done(
        format!("Put {name_a} on the left and {name_b} on the right, each half the screen."),
        format!("System Events: window bounds {x},{y} {half}x{h} and {},{y}", x + half),
    )
}

fn find_windows(app: Option<String>) -> Result<Outcome, String> {
    let (x, y, w, h) = visible_frame()?;
    let (px, py) = (x + 40, y + 20);
    let script = match &app {
        Some(a) => {
            let (id, _) = bundle_id(a)?;
            if !valid_bundle_id(&id) {
                return Err("That app has an unusual app ID, so OSBox won't move it.".into());
            }
            format!(
                "tell application id {id} to activate
delay 0.4
tell application \"System Events\"
  set moved to 0
  set p to first process whose bundle identifier is {id}
  repeat with win in (every window of p)
    try
      set value of attribute \"AXMinimized\" of win to false
    end try
    try
      set position of win to {{{px}, {py}}}
      set {{ww, hh}} to size of win
      if ww > {w} or hh > {h} then set size of win to {{{w} - 80, {h} - 40}}
      set moved to moved + 1
    end try
  end repeat
  return moved
end tell",
                id = applescript_text(&id)
            )
        }
        None => format!(
            "tell application \"System Events\"
  set moved to 0
  repeat with p in (every process whose visible is true)
    repeat with win in (every window of p)
      try
        set {{wx, wy}} to position of win
        set {{ww, hh}} to size of win
        if wx + ww < {x} + 60 or wx > {x} + {w} - 60 or wy < {y} - 5 or wy > {y} + {h} - 40 then
          set position of win to {{{px}, {py}}}
          set moved to moved + 1
        end if
      end try
    end repeat
  end repeat
  return moved
end tell"
        ),
    };
    let moved: u32 = mac::osa(&script).map_err(ax_error)?.trim().parse().unwrap_or(0);
    let who = app.clone().unwrap_or_default();
    if moved == 0 {
        return done(
            if app.is_some() {
                format!("{who} has no windows open. Click its icon in the Dock, or press Command-N inside it for a new window.")
            } else {
                "Every window is already on your main screen. If a window is minimized, click the app in the Dock, or press Control-Down Arrow to see all its windows.".to_string()
            },
            "No windows moved.",
        );
    }
    journal::record("windows", &format!("Brought {moved} window(s) back onto the main screen"), Value::Null)?;
    done(
        format!("Brought {moved} window{} back to the top-left of your main screen{}.", if moved == 1 { "" } else { "s" }, if app.is_some() { format!(" ({who})") } else { String::new() }),
        "System Events: moved off-screen windows",
    )
}

// ---------- 24. Keyboard ----------

#[link(name = "Carbon", kind = "framework")]
extern "C" {
    fn TISCreateInputSourceList(props: CFRef, include_all: u8) -> CFRef;
    fn TISCopyCurrentKeyboardInputSource() -> CFRef;
    fn TISGetInputSourceProperty(src: CFRef, key: CFRef) -> CFRef;
    fn TISSelectInputSource(src: CFRef) -> i32;
    fn TISEnableInputSource(src: CFRef) -> i32;
    static kTISPropertyLocalizedName: CFRef;
    static kTISPropertyInputSourceID: CFRef;
    static kTISPropertyInputSourceCategory: CFRef;
    static kTISCategoryKeyboardInputSource: CFRef;
    static kTISPropertyInputSourceIsSelectCapable: CFRef;
    static kTISPropertyInputSourceIsEnabled: CFRef;
    static kTISPropertyInputSourceLanguages: CFRef;
}

#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub name: String,
    pub id: String,
    pub enabled: bool,
    pub langs: Vec<String>,
}

fn source_info(src: CFRef) -> Source {
    // SAFETY: src is a TISInputSourceRef; properties follow the Get rule (not owned).
    unsafe {
        let b = |key: CFRef| {
            let v = TISGetInputSourceProperty(src, key);
            !v.is_null() && CFBooleanGetValue(v) != 0
        };
        let langs_ref = TISGetInputSourceProperty(src, kTISPropertyInputSourceLanguages);
        let mut langs = vec![];
        if !langs_ref.is_null() {
            for i in 0..CFArrayGetCount(langs_ref) {
                if let Some(l) = cf_string(CFArrayGetValueAtIndex(langs_ref, i)) {
                    langs.push(l);
                }
            }
        }
        Source {
            name: cf_string(TISGetInputSourceProperty(src, kTISPropertyLocalizedName)).unwrap_or_default(),
            id: cf_string(TISGetInputSourceProperty(src, kTISPropertyInputSourceID)).unwrap_or_default(),
            enabled: b(kTISPropertyInputSourceIsEnabled),
            langs,
        }
    }
}

/// Keyboard layouts and input methods that can be selected; calls `f` while the
/// list is alive so it may select one.
fn with_sources<T>(f: impl FnOnce(&[(Source, CFRef)]) -> T) -> Result<T, String> {
    // SAFETY: the list is created here and released after `f` returns.
    unsafe {
        let list = TISCreateInputSourceList(null(), 1);
        if list.is_null() {
            return Err("macOS didn't list the keyboards.".into());
        }
        let mut items = vec![];
        for i in 0..CFArrayGetCount(list) {
            let src = CFArrayGetValueAtIndex(list, i);
            let cat = TISGetInputSourceProperty(src, kTISPropertyInputSourceCategory);
            let selectable = TISGetInputSourceProperty(src, kTISPropertyInputSourceIsSelectCapable);
            if cat.is_null() || CFEqual(cat, kTISCategoryKeyboardInputSource) == 0 || selectable.is_null() || CFBooleanGetValue(selectable) == 0 {
                continue;
            }
            items.push((source_info(src), src));
        }
        let out = f(&items);
        CFRelease(list);
        Ok(out)
    }
}

fn current_source() -> Option<String> {
    // SAFETY: Copy rule: the returned source is released.
    unsafe {
        let src = TISCopyCurrentKeyboardInputSource();
        if src.is_null() {
            return None;
        }
        let name = source_info(src).name;
        CFRelease(src);
        Some(name)
    }
}

/// Best keyboard for "hindi", "french", "dvorak", "U.S."… Enabled ones win ties.
pub fn pick_source(sources: &[Source], wanted: &str) -> Option<usize> {
    let w = wanted.to_lowercase();
    let code = LANGS.iter().find(|(n, _)| *n == w).map(|(_, c)| *c);
    let score = |s: &Source| -> i32 {
        let name = s.name.to_lowercase();
        let mut v = if name == w {
            100
        } else if name.starts_with(&w) {
            60
        } else if name.contains(&w) {
            50
        } else if code.is_some_and(|c| s.langs.first().is_some_and(|l| l == c || l.starts_with(&format!("{c}-")))) {
            40
        } else if code.is_some_and(|c| s.langs.iter().any(|l| l == c)) {
            20
        } else {
            return 0;
        };
        if s.enabled {
            v += 10;
        }
        // Prefer the plain layout ("Hindi") over variants ("Hindi – Transliteration").
        v - (s.name.len() as i32 / 8)
    };
    sources.iter().enumerate().map(|(i, s)| (i, score(s))).filter(|(_, sc)| *sc > 0).max_by_key(|(_, sc)| *sc).map(|(i, _)| i)
}

fn keyboard(name: Option<String>) -> Result<Outcome, String> {
    let current = current_source().unwrap_or_else(|| "unknown".into());
    let Some(wanted) = name else {
        let enabled = with_sources(|items| items.iter().filter(|(s, _)| s.enabled).map(|(s, _)| s.name.clone()).collect::<Vec<_>>())?;
        return done(
            format!("You're typing with the {current} keyboard. Keyboards turned on: {}.\nSay “switch to <language> keyboard” to change.", enabled.join(", ")),
            "TISCopyCurrentKeyboardInputSource",
        );
    };
    let result = with_sources(|items| -> Result<(String, bool), String> {
        let infos: Vec<Source> = items.iter().map(|(s, _)| s.clone()).collect();
        let i = pick_source(&infos, &wanted).ok_or_else(|| format!("I couldn't find a “{wanted}” keyboard on this Mac. Add one in System Settings › Keyboard › Text Input › Edit…"))?;
        let (info, src) = &items[i];
        let added = !info.enabled;
        // SAFETY: src belongs to the live list.
        unsafe {
            if added && TISEnableInputSource(*src) != 0 {
                return Err(format!("macOS refused to add the {} keyboard.", info.name));
            }
            let code = TISSelectInputSource(*src);
            if code != 0 {
                return Err(format!("macOS refused to switch to {} (code {code}).", info.name));
            }
        }
        Ok((info.name.clone(), added))
    })??;
    let (new, added) = result;
    thread::sleep(Duration::from_millis(200));
    let now = current_source().unwrap_or_default();
    journal::record("setting", &format!("Keyboard {current} → {new}{}", if added { " (added it to your keyboards)" } else { "" }), Value::Null)?;
    done(
        format!(
            "Switched the keyboard to {new}{}.{} To switch back, say “switch to {current} keyboard”, or press Control-Space (or the Globe key).",
            if now == new || now.is_empty() { String::new() } else { format!(" (macOS reports {now})") },
            if added { format!(" I also added {new} to your keyboards; remove it in System Settings › Keyboard › Text Input if you don't need it.") } else { String::new() }
        ),
        format!("TISSelectInputSource {new}"),
    )
}

fn emoji() -> Result<Outcome, String> {
    let palette = "/System/Library/Input Methods/CharacterPalette.app";
    let opened = Path::new(palette).exists() && mac::cmd("/usr/bin/open", &[palette]).is_ok();
    done(
        format!(
            "{}In the app where you're typing, click where the emoji should go, then press fn-E (the Globe key and E) or Control-Command-Space and pick one. Type a word like “heart” to search.",
            if opened { "Opened the Character Viewer: double-click an emoji to put it where your cursor is.\n" } else { "" }
        ),
        if opened { "open CharacterPalette.app" } else { "Built-in guidance." },
    )
}

/// (names, how to type it).
const SYMBOLS: &[(&[&str], &str)] = &[
    (&["euro", "€"], "€ — press Option-Shift-2"),
    (&["pound", "£", "pounds", "sterling"], "£ — press Option-3"),
    (&["yen", "¥"], "¥ — press Option-Y"),
    (&["cent", "¢"], "¢ — press Option-4"),
    (&["degree", "degrees", "°"], "° — press Option-Shift-8"),
    (&["copyright", "©"], "© — press Option-G"),
    (&["trademark", "tm", "™"], "™ — press Option-2"),
    (&["registered", "®"], "® — press Option-R"),
    (&["bullet", "•", "bullet point"], "• — press Option-8"),
    (&["em dash", "long dash", "—"], "— — press Option-Shift-minus"),
    (&["en dash", "–"], "– — press Option-minus"),
    (&["ellipsis", "…", "three dots"], "… — press Option-semicolon"),
    (&["section", "§"], "§ — press Option-6"),
    (&["infinity", "∞"], "∞ — press Option-5"),
    (&["not equal", "≠"], "≠ — press Option-equals"),
    (&["plus minus", "±", "plus or minus"], "± — press Option-Shift-equals"),
    (&["division", "divide", "÷"], "÷ — press Option-slash"),
    (&["pi", "π"], "π — press Option-P"),
    (&["inverted question", "¿", "upside down question mark"], "¿ — press Option-Shift-slash"),
    (&["inverted exclamation", "¡", "upside down exclamation mark"], "¡ — press Option-1"),
    (&["ß", "eszett", "sharp s"], "ß — press Option-S"),
    (&["ç", "cedilla", "c cedilla"], "ç — press Option-C (Option-Shift-C for Ç)"),
    (&["ñ", "tilde", "n tilde"], "ñ — hold down n and pick ñ, or press Option-N then n"),
    (&["umlaut", "ü", "ö", "ä"], "ü, ö, ä — press Option-U, then the letter"),
    (&["apple logo", "apple symbol", ""], " — press Option-Shift-K"),
];

/// Plain letter behind an accented one: é → e.
pub fn base_letter(c: char) -> Option<char> {
    const MAP: &[(&str, char)] = &[
        ("àáâäãåāą", 'a'), ("èéêëēėę", 'e'), ("ìíîïīį", 'i'), ("òóôöõøō", 'o'), ("ùúûüū", 'u'),
        ("ýÿ", 'y'), ("çćč", 'c'), ("ñń", 'n'), ("śšß", 's'), ("źżž", 'z'), ("ł", 'l'),
    ];
    let lower = c.to_lowercase().next()?;
    MAP.iter().find(|(set, _)| set.contains(lower)).map(|(_, b)| *b)
}

pub fn type_help(what: Option<&str>) -> String {
    let general = "Accented letters: hold down the plain letter key (for example e) and a little menu appears; press the number under the letter you want.\nSymbols and emoji: press fn-E (Globe-E) or Control-Command-Space to open the Character Viewer, and search by name.";
    let Some(what) = what else {
        return format!("{general}\nCommon ones: Option-E then e gives é, Option-U then u gives ü, Option-N then n gives ñ, Option-C gives ç, Option-Shift-2 gives €.");
    };
    let w = what.trim().to_lowercase();
    if let Some((_, how)) = SYMBOLS.iter().find(|(names, _)| names.contains(&w.as_str())) {
        return format!("To type {how}.\n\n{general}");
    }
    let mut chars = what.trim().chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if let Some(b) = base_letter(c) {
            let dead = match c.to_lowercase().next().unwrap_or(c) {
                'é' | 'á' | 'í' | 'ó' | 'ú' => Some(format!("press Option-E, then {b}")),
                'è' | 'à' | 'ì' | 'ò' | 'ù' => Some(format!("press Option-` (the key left of 1), then {b}")),
                'ê' | 'â' | 'î' | 'ô' | 'û' => Some(format!("press Option-I, then {b}")),
                'ë' | 'ä' | 'ï' | 'ö' | 'ü' | 'ÿ' => Some(format!("press Option-U, then {b}")),
                'ñ' | 'ã' | 'õ' => Some(format!("press Option-N, then {b}")),
                'ç' => Some("press Option-C".into()),
                'ß' => Some("press Option-S".into()),
                'å' => Some("press Option-A".into()),
                'ø' => Some("press Option-O".into()),
                _ => None,
            };
            return format!(
                "To type {c}: hold down the {b} key until a small menu appears, then click {c} or press the number shown under it.{}\n(For a capital, hold Shift too.)",
                dead.map(|d| format!(" Or {d}.")).unwrap_or_default()
            );
        }
    }
    format!("To type {what}: press fn-E (Globe-E) or Control-Command-Space to open the Character Viewer, search for it by name, and double-click it.\n\n{general}")
}

const CAPS: u64 = 0x7_0000_0039;

fn caps_json(dst: Option<u64>) -> String {
    match dst {
        Some(d) => format!("{{\"UserKeyMapping\":[{{\"HIDKeyboardModifierMappingSrc\":{CAPS},\"HIDKeyboardModifierMappingDst\":{d}}}]}}"),
        None => "{\"UserKeyMapping\":[]}".to_string(),
    }
}

fn caps_lock(m: CapsMap) -> Result<Outcome, String> {
    let current = mac::cmd("/usr/bin/hidutil", &["property", "--get", "UserKeyMapping"]).unwrap_or_default();
    let remapped = current.contains("HIDKeyboardModifierMappingSrc");
    let (dst, what) = match m {
        CapsMap::Check => {
            return done(
                if remapped {
                    "Some keys are remapped right now (Caps Lock may be one). Say “make caps lock normal again” to clear OSBox's remaps.".to_string()
                } else {
                    "Caps Lock works normally (no keys are remapped).".to_string()
                },
                "hidutil property --get UserKeyMapping",
            )
        }
        CapsMap::Nothing => (Some(0x7_0000_0000u64), "does nothing"),
        CapsMap::Escape => (Some(0x7_0000_0029), "works as Escape"),
        CapsMap::Control => (Some(0x7_0000_00E0), "works as Control"),
        CapsMap::Normal => (None, "works normally again"),
    };
    mac::cmd("/usr/bin/hidutil", &["property", "--set", &caps_json(dst)])?;
    let label = format!("Caps Lock now {what}");
    journal::record(
        "setting",
        &label,
        undo_steps(&[&["/usr/bin/hidutil", "property", "--set", &caps_json(None)]], false, "Caps Lock works normally again."),
    )?;
    done(
        format!("{label}. This lasts until the Mac restarts; for a permanent change use System Settings › Keyboard › Keyboard Shortcuts… › Modifier Keys. {UNDO_HINT}"),
        format!("hidutil property --set {}", caps_json(dst)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::router::{normalize, route as full_route};
    use crate::actions::Routed;

    fn a(s: &str) -> Option<Action> {
        route(&normalize(s))
    }

    fn full(s: &str) -> Option<Act> {
        match full_route(s) {
            Some(Routed::Act(a)) => Some(a),
            _ => None,
        }
    }

    #[test]
    fn dark_mode_and_night_shift() {
        assert_eq!(a("dark mode on"), Some(Action::DarkMode(Sw::On)));
        assert_eq!(a("turn on dark mode"), Some(Action::DarkMode(Sw::On)));
        assert_eq!(a("turn off dark mode"), Some(Action::DarkMode(Sw::Off)));
        assert_eq!(a("switch to light mode"), Some(Action::DarkMode(Sw::Off)));
        assert_eq!(a("is dark mode on?"), Some(Action::DarkMode(Sw::Check)));
        assert_eq!(a("turn on night shift"), Some(Action::NightShift(Sw::On)));
        assert_eq!(a("turn off night shift please"), Some(Action::NightShift(Sw::Off)));
        assert_eq!(a("is night shift on"), Some(Action::NightShift(Sw::Check)));
    }

    #[test]
    fn trackpad_and_desktop() {
        assert_eq!(a("reverse my scrolling"), Some(Action::NaturalScroll(Sw::Toggle)));
        assert_eq!(a("turn off natural scrolling"), Some(Action::NaturalScroll(Sw::Off)));
        assert_eq!(a("my scrolling is backwards"), Some(Action::NaturalScroll(Sw::Toggle)));
        assert_eq!(a("turn on tap to click"), Some(Action::TapToClick(Sw::On)));
        assert_eq!(a("enable tap-to-click"), Some(Action::TapToClick(Sw::On)));
        assert_eq!(a("stop windows disappearing when I click the desktop"), Some(Action::ClickDesktop(Sw::Off)));
        assert_eq!(a("turn off click on the desktop to show desktop"), Some(Action::ClickDesktop(Sw::Off)));
        assert_eq!(a("make the pointer faster"), Some(Action::PointerSpeed(Step::More)));
        assert_eq!(a("mouse is too fast, make it slower"), Some(Action::PointerSpeed(Step::Less)));
        assert_eq!(a("bigger mouse pointer"), Some(Action::Guide(Guide::PointerSize)));
        assert_eq!(a("I can't see the cursor, make it bigger"), Some(Action::Guide(Guide::PointerSize)));
    }

    #[test]
    fn screen_and_text() {
        assert_eq!(a("make everything bigger"), Some(Action::ScreenScale(Step::More)));
        assert_eq!(a("the text is too small"), Some(Action::ScreenScale(Step::More)));
        assert_eq!(a("make everything smaller"), Some(Action::ScreenScale(Step::Less)));
        assert_eq!(a("I want more space on my screen"), Some(Action::ScreenScale(Step::Less)));
        assert_eq!(a("make text easier to read"), Some(Action::Guide(Guide::Contrast)));
        assert_eq!(a("reduce transparency"), Some(Action::Guide(Guide::Contrast)));
        assert_eq!(a("turn on zoom"), Some(Action::Guide(Guide::Zoom)));
        assert_eq!(a("turn on voiceover"), Some(Action::Guide(Guide::VoiceOver)));
        assert_eq!(a("read the screen aloud"), Some(Action::Guide(Guide::VoiceOver)));
    }

    #[test]
    fn screenshots() {
        assert_eq!(a("save screenshots to a Screenshots folder"), Some(Action::ScreenshotFolder(None)));
        assert_eq!(a("save screenshots to downloads"), Some(Action::ScreenshotFolder(Some(Place::Path(files::home().join("Downloads"))))));
        assert_eq!(a("where do my screenshots go"), Some(Action::ScreenshotWhere));
        assert_eq!(a("screenshots as JPG"), Some(Action::ScreenshotFormat(Some("jpg".into()))));
        assert_eq!(a("save screenshots as png"), Some(Action::ScreenshotFormat(Some("png".into()))));
        assert_eq!(a("take a screenshot"), None);
    }

    #[test]
    fn pages_and_guides() {
        let kb = PAGES.iter().position(|p| p.2 == "Keyboard").unwrap();
        assert_eq!(a("reset photos permission for Canva"), Some(Action::PrivacyReset { perm: PERMS.iter().position(|p| p.2 == "Photos").unwrap(), app: Some("Canva".into()) }));
        assert_eq!(a("reset contacts permission for WhatsApp"), Some(Action::PrivacyReset { perm: PERMS.iter().position(|p| p.2 == "Contacts").unwrap(), app: Some("WhatsApp".into()) }));
        assert_eq!(a("open keyboard settings"), Some(Action::OpenPage(kb)));
        assert_eq!(a("keyboard settings"), Some(Action::OpenPage(kb)));
        let st = PAGES.iter().position(|p| p.2 == "Screen Time").unwrap();
        assert_eq!(a("take me to screen time settings"), Some(Action::OpenPage(st)));
        assert_eq!(a("turn on do not disturb"), Some(Action::Guide(Guide::Focus)));
        assert_eq!(a("don't disturb me"), Some(Action::Guide(Guide::Focus)));
        assert_eq!(a("focus mode"), Some(Action::Guide(Guide::Focus)));
        assert_eq!(a("stop notifications from Slack"), Some(Action::Notifications(Some("Slack".into()))));
        assert_eq!(a("too many notifications"), Some(Action::Notifications(None)));
        assert_eq!(a("ask for password immediately after sleep"), Some(Action::Guide(Guide::LockPassword)));
        assert_eq!(a("require password when the mac wakes"), Some(Action::Guide(Guide::LockPassword)));
        assert_eq!(a("show battery percentage"), Some(Action::Guide(Guide::BatteryPercent)));
        assert_eq!(a("show battery % in the menu bar"), Some(Action::Guide(Guide::BatteryPercent)));
        assert_eq!(a("change date format to day/month"), Some(Action::Guide(Guide::LanguageRegion)));
        assert_eq!(a("change my mac language"), Some(Action::Guide(Guide::LanguageRegion)));
    }

    #[test]
    fn sound() {
        assert_eq!(a("turn up my mic"), Some(Action::MicLevel(Some(Level::Up(10)))));
        assert_eq!(a("set microphone to 80%"), Some(Action::MicLevel(Some(Level::To(80)))));
        assert_eq!(a("what is my mic level"), Some(Action::MicLevel(None)));
        assert_eq!(a("play sound through my headphones"), Some(Action::SoundOutput(Some("headphones".into()))));
        assert_eq!(a("switch audio output to AirPods"), Some(Action::SoundOutput(Some("airpods".into()))));
        assert_eq!(a("which sound output am I using"), Some(Action::SoundOutput(None)));
        assert_eq!(a("turn off the alert sounds"), Some(Action::AlertSounds(Sw::Off)));
        assert_eq!(a("stop the beeps"), Some(Action::AlertSounds(Sw::Off)));
        assert_eq!(a("turn off the startup sound"), Some(Action::StartupChime(Sw::Off)));
        assert_eq!(a("turn on the startup chime"), Some(Action::StartupChime(Sw::On)));
    }

    #[test]
    fn dock_stage_corners() {
        assert_eq!(a("hide the dock"), Some(Action::Dock(DockChange::AutoHide(true))));
        assert_eq!(a("always show the dock"), Some(Action::Dock(DockChange::AutoHide(false))));
        assert_eq!(a("make the dock smaller"), Some(Action::Dock(DockChange::Size(Step::Less))));
        assert_eq!(a("move the dock to the left"), Some(Action::Dock(DockChange::Position("left"))));
        assert_eq!(a("turn on dock magnification"), Some(Action::Dock(DockChange::Magnify(true))));
        assert_eq!(a("turn off stage manager"), Some(Action::StageManager(Sw::Off)));
        assert_eq!(a("enable stage manager"), Some(Action::StageManager(Sw::On)));
        assert_eq!(a("turn off hot corners"), Some(Action::HotCorners(Sw::Off)));
        assert_eq!(a("what are my hot corners"), Some(Action::HotCorners(Sw::Check)));
    }

    #[test]
    fn typing_settings() {
        assert_eq!(a("stop auto-correcting my words"), Some(Action::AutoCorrect(Sw::Off)));
        assert_eq!(a("turn off autocorrect"), Some(Action::AutoCorrect(Sw::Off)));
        assert_eq!(a("turn off curly quotes"), Some(Action::SmartQuotes(Sw::Off)));
        assert_eq!(a("disable smart quotes"), Some(Action::SmartQuotes(Sw::Off)));
        assert_eq!(a("make keys repeat faster"), Some(Action::KeyRepeat(Step::More)));
        assert_eq!(a("slower key repeat"), Some(Action::KeyRepeat(Step::Less)));
    }

    #[test]
    fn appearance_misc() {
        assert_eq!(a("make highlights green"), Some(Action::AccentColor(Some("green".into()))));
        assert_eq!(a("change accent color to purple"), Some(Action::AccentColor(Some("purple".into()))));
        assert_eq!(a("always show scroll bars"), Some(Action::ScrollBars(Sw::On)));
        assert_eq!(a("hide scroll bars when not scrolling"), Some(Action::ScrollBars(Sw::Off)));
        assert_eq!(a("show seconds in clock"), Some(Action::ClockSeconds(Sw::On)));
        assert_eq!(a("hide the seconds in the menu bar clock"), Some(Action::ClockSeconds(Sw::Off)));
        assert_eq!(a("change wallpaper to this photo"), Some(Action::Wallpaper(None)));
        assert_eq!(a("set wallpaper to ~/Pictures/beach.jpg"), Some(Action::Wallpaper(Some(files::home().join("Pictures/beach.jpg")))));
        assert_eq!(a("start screen saver after 10 min"), Some(Action::ScreenSaver(Some(10))));
        assert_eq!(a("turn off the screen saver"), Some(Action::ScreenSaver(Some(0))));
        assert_eq!(a("when does my screen saver start"), Some(Action::ScreenSaver(None)));
    }

    #[test]
    fn clock() {
        assert_eq!(a("my clock is wrong"), Some(Action::ClockFix(None)));
        assert_eq!(a("set time zone to London"), Some(Action::ClockFix(Some("Europe/London".into()))));
        assert_eq!(a("change my timezone to Asia/Kolkata"), Some(Action::ClockFix(Some("Asia/Kolkata".into()))));
        assert_eq!(a("what is my time zone"), Some(Action::Clock));
    }

    #[test]
    fn privacy() {
        let sc = PERMS.iter().position(|p| p.1 == "Privacy_ScreenCapture").unwrap();
        let cam = PERMS.iter().position(|p| p.1 == "Privacy_Camera").unwrap();
        let fda = PERMS.iter().position(|p| p.1 == "Privacy_AllFiles").unwrap();
        assert_eq!(a("Zoom can't share my screen"), Some(Action::PrivacyPage { perm: sc, app: Some("Zoom".into()) }));
        assert_eq!(a("why can't Zoom use my camera"), Some(Action::PrivacyPage { perm: cam, app: Some("Zoom".into()) }));
        assert_eq!(a("allow Slack to use the camera"), Some(Action::PrivacyPage { perm: cam, app: Some("Slack".into()) }));
        assert_eq!(a("reset camera permission for Zoom"), Some(Action::PrivacyReset { perm: cam, app: Some("Zoom".into()) }));
        assert_eq!(a("reset screen recording permission"), Some(Action::PrivacyReset { perm: sc, app: None }));
        assert_eq!(a("what is full disk access"), Some(Action::PrivacyExplain(fda)));
        assert_eq!(a("explain the camera permission"), Some(Action::PrivacyExplain(cam)));
        // A mic level change isn't a permission request.
        assert_eq!(a("turn up my mic"), Some(Action::MicLevel(Some(Level::Up(10)))));
    }

    #[test]
    fn windows() {
        assert_eq!(a("show my desktop"), Some(Action::ShowDesktop));
        assert_eq!(a("hide all windows"), Some(Action::ShowDesktop));
        assert_eq!(a("put Safari and Notes side by side"), Some(Action::SideBySide("Safari".into(), "Notes".into())));
        assert_eq!(a("split screen Google Chrome and Visual Studio Code"), Some(Action::SideBySide("Google Chrome".into(), "Visual Studio Code".into())));
        assert_eq!(a("I lost a window"), Some(Action::FindWindows(None)));
        assert_eq!(a("my Safari window is off screen"), Some(Action::FindWindows(Some("Safari".into()))));
    }

    #[test]
    fn keyboard_and_input() {
        assert_eq!(a("switch to Hindi keyboard"), Some(Action::Keyboard(Some("hindi".into()))));
        assert_eq!(a("change keyboard language to French"), Some(Action::Keyboard(Some("french".into()))));
        assert_eq!(a("switch keyboard to dvorak"), Some(Action::Keyboard(Some("dvorak".into()))));
        assert_eq!(a("which keyboard am I using"), Some(Action::Keyboard(None)));
        assert_eq!(a("insert emoji"), Some(Action::Emoji));
        assert_eq!(a("open the emoji picker"), Some(Action::Emoji));
        assert_eq!(a("type é"), Some(Action::TypeChar(Some("é".into()))));
        assert_eq!(a("type a euro sign"), Some(Action::TypeChar(Some("euro".into()))));
        assert_eq!(a("how to type special characters"), Some(Action::TypeChar(None)));
        assert_eq!(a("turn on dictation"), Some(Action::Guide(Guide::Dictation)));
        assert_eq!(a("make 'addr' type my address"), Some(Action::Guide(Guide::TextReplacements)));
        assert_eq!(a("add a text replacement"), Some(Action::Guide(Guide::TextReplacements)));
        assert_eq!(a("make caps lock do nothing"), Some(Action::CapsLock(CapsMap::Nothing)));
        assert_eq!(a("make caps lock work as escape"), Some(Action::CapsLock(CapsMap::Escape)));
        assert_eq!(a("make F1 F2 work as normal keys"), Some(Action::FnKeys(Sw::On)));
        assert_eq!(a("use function keys as standard function keys"), Some(Action::FnKeys(Sw::On)));
    }

    #[test]
    fn full_router_reaches_settings() {
        assert_eq!(full("turn on dark mode"), Some(Act::Settings(Action::DarkMode(Sw::On))));
        assert_eq!(full("Zoom can't share my screen").is_some(), true);
        assert!(matches!(full("how do I type é"), Some(Act::Settings(Action::TypeChar(Some(_))))));
        // "how do I …" offers the phrase instead of acting.
        assert!(matches!(full_route("how do I turn on dark mode"), Some(Routed::Reply(_))));
        // Every say_it phrase must survive the core router's negation check too.
        for act in [Action::Guide(Guide::Focus), Action::ScreenSaver(Some(0)), Action::ClickDesktop(Sw::Off), Action::CapsLock(CapsMap::Nothing)] {
            let phrase = say_it(&act).unwrap();
            assert_eq!(full(&phrase), Some(Act::Settings(act)), "{phrase:?}");
        }
    }

    #[test]
    fn leaves_core_requests_alone() {
        for s in [
            "increase sound", "volume 50%", "mute", "unmute", "turn the volume up a lot",
            "increase screen brightness", "brightness to 50%", "decrease brightness",
            "turn wifi on", "turn wifi off", "is wifi on", "turn power saver on", "is low power mode on",
            "find pdf files in this folder", "find files named invoice", "show me files in this folder",
            "open downloads", "what is my ip", "what is my public ip", "empty trash", "open safari", "open zoom",
            "help", "undo", "what did you change", "git status", "what does this command do: ls",
            "open desktop", "show me files on my desktop",
        ] {
            assert_eq!(a(s), None, "{s:?} should not be claimed by settings");
        }
    }

    #[test]
    fn leaves_other_areas_alone() {
        for s in [
            "why is my mac slow", "my mac is full", "connect to bluetooth headphones", "my printer is offline",
            "eject my drive", "uninstall zoom", "convert this image to jpg", "take a screenshot",
            "find my screenshots", "translate this to spanish", "flush dns", "what's using my battery",
            "about this mac", "change my password", "how much battery do I have", "make this image smaller",
            "set an alarm", "what time is it",
        ] {
            assert_eq!(a(s), None, "{s:?} should not be claimed by settings");
        }
    }

    #[test]
    fn helpers() {
        assert_eq!(next_notch(KEY_REPEAT, 6, true), 2);
        assert_eq!(next_notch(KEY_REPEAT, 6, false), 12);
        assert_eq!(next_notch(KEY_REPEAT, 2, true), 2);
        assert_eq!(next_notch(KEY_DELAY, 25, true), 15);
        assert_eq!(next_speed(1.0, true), 1.5);
        assert_eq!(next_speed(2.9, true), 3.0);
        assert_eq!(next_speed(0.2, false), 0.0);
        assert_eq!(base_letter('é'), Some('e'));
        assert_eq!(base_letter('Ü'), Some('u'));
        assert_eq!(base_letter('x'), None);
        assert!(type_help(Some("é")).contains("Option-E"));
        assert!(type_help(Some("euro")).contains("Option-Shift-2"));
        assert!(valid_bundle_id("us.zoom.xos"));
        assert!(!valid_bundle_id("x; rm -rf /"));
        assert_eq!(parse_frame("0 33 1512 887"), Some((0, 33, 1512, 887)));
        assert_eq!(parse_frame("oops"), None);
        assert_eq!(two_apps("put Safari and Notes side by side"), Some(("Safari".into(), "Notes".into())));
        assert_eq!(caps_json(None), "{\"UserKeyMapping\":[]}");
        assert!(caps_json(Some(0x7_0000_0029)).contains("30064771129") && caps_json(Some(0x7_0000_0029)).contains("30064771113"));
        assert_eq!(applescript_text("a\"b"), "\"a\\\"b\"");
    }

    #[test]
    fn display_and_device_matching() {
        let cur = Mode { w: 1512, h: 982, pw: 3024, hz: 120.0 };
        let modes = [
            Mode { w: 1800, h: 1169, pw: 3600, hz: 120.0 },
            Mode { w: 1352, h: 878, pw: 2704, hz: 120.0 },
            Mode { w: 1352, h: 878, pw: 2704, hz: 60.0 },
            Mode { w: 1147, h: 745, pw: 2294, hz: 120.0 },
            Mode { w: 1512, h: 982, pw: 3024, hz: 120.0 },
            Mode { w: 3024, h: 1964, pw: 3024, hz: 120.0 },
        ];
        assert_eq!(pick_mode(cur, &modes, true), Some(1));
        assert_eq!(pick_mode(cur, &modes, false), Some(0));
        let names: Vec<String> = ["MacBook Pro Speakers", "Tapa's AirPods Pro", "LG HDR 4K"].iter().map(|s| s.to_string()).collect();
        assert_eq!(match_device(&names, "headphones"), Some(1));
        assert_eq!(match_device(&names, "airpods"), Some(1));
        assert_eq!(match_device(&names, "speakers"), Some(0));
        assert_eq!(match_device(&names, "tv"), Some(2));
        assert_eq!(match_device(&names, "zebra"), None);
        let srcs = vec![
            Source { name: "U.S.".into(), id: "com.apple.keylayout.US".into(), enabled: true, langs: vec!["en".into()] },
            Source { name: "Hindi – Transliteration".into(), id: "x".into(), enabled: false, langs: vec!["hi".into()] },
            Source { name: "Hindi".into(), id: "com.apple.keylayout.Hindi".into(), enabled: false, langs: vec!["hi".into()] },
            Source { name: "Dvorak".into(), id: "com.apple.keylayout.Dvorak".into(), enabled: false, langs: vec!["en".into()] },
        ];
        assert_eq!(pick_source(&srcs, "hindi"), Some(2));
        assert_eq!(pick_source(&srcs, "dvorak"), Some(3));
        assert_eq!(pick_source(&srcs, "english"), Some(0));
        assert_eq!(pick_source(&srcs, "klingon"), None);
    }

    #[test]
    fn say_it_round_trips() {
        for act in [
            Action::DarkMode(Sw::On), Action::NaturalScroll(Sw::Off), Action::TapToClick(Sw::On), Action::ScreenScale(Step::More),
            Action::NightShift(Sw::On), Action::Dock(DockChange::AutoHide(true)), Action::StageManager(Sw::Off),
            Action::AutoCorrect(Sw::Off), Action::HotCorners(Sw::Off), Action::KeyRepeat(Step::More), Action::Emoji,
            Action::CapsLock(CapsMap::Nothing), Action::ShowDesktop, Action::Guide(Guide::Focus),
        ] {
            let phrase = say_it(&act).unwrap();
            assert_eq!(a(&phrase), Some(act.clone()), "say_it phrase {phrase:?} must route back");
        }
    }

    /// Read-only probes of the private APIs on this Mac. Run with --ignored.
    #[test]
    #[ignore]
    fn probe_read_only() {
        println!("night shift: {:?}", night_shift_read());
        let (d, cur) = current_mode().unwrap();
        println!("display {d}: {cur:?}");
        let (modes, _) = display_modes(d, cur, None).unwrap();
        println!("{} modes; bigger → {:?}; smaller → {:?}", modes.len(), pick_mode(cur, &modes, true).map(|i| modes[i]), pick_mode(cur, &modes, false).map(|i| modes[i]));
        println!("outputs: {:?}, default {:?}", output_devices(), default_output());
        println!("keyboard: {:?}", current_source());
        let n = with_sources(|items| items.iter().map(|(s, _)| (s.name.clone(), s.enabled, s.langs.first().cloned())).collect::<Vec<_>>()).unwrap();
        println!("{} keyboards, hindi → {:?}", n.len(), with_sources(|items| { let infos: Vec<Source> = items.iter().map(|(s, _)| s.clone()).collect(); pick_source(&infos, "hindi").map(|i| infos[i].name.clone()) }).unwrap());
        println!("frame: {:?}", visible_frame());
        println!("zone: {:?}; startup muted: {}", current_zone(), startup_muted());
    }
}
