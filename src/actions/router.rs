//! Maps a plain request to one action with typed details. Deterministic and
//! offline: synonyms and phrase patterns, no generated code. Returns None for
//! anything it doesn't recognise, so the caller can fall back.
use super::{
    files::{extension_kind, kind_for, named_place},
    git::GitAct,
    shell::{not_found_name, ShellAct},
    Act, FileQuery, Level, Place, Routed, Sort,
};
use std::path::PathBuf;

pub struct Req {
    /// Lowercased words with punctuation removed.
    pub w: Vec<String>,
    /// The same words joined by single spaces, padded with spaces at both ends.
    pub s: String,
    /// The original text (case and punctuation kept).
    pub raw: String,
}

impl Req {
    pub fn has(&self, word: &str) -> bool {
        self.w.iter().any(|w| w == word)
    }
    pub fn any(&self, words: &[&str]) -> bool {
        words.iter().any(|w| self.has(w))
    }
    /// Phrase match on word boundaries.
    pub fn ph(&self, phrase: &str) -> bool {
        self.s.contains(&format!(" {phrase} "))
    }
    pub fn any_ph(&self, phrases: &[&str]) -> bool {
        phrases.iter().any(|p| self.ph(p))
    }
    pub fn starts(&self, phrase: &str) -> bool {
        self.s.starts_with(&format!(" {phrase} "))
    }
    pub fn after(&self, word: &str) -> Option<&str> {
        let i = self.w.iter().position(|w| w == word)?;
        self.w.get(i + 1).map(String::as_str)
    }
}

/// Common slips of the fingers on everyday words (only spellings that aren't words).
const TYPOS: &[(&str, &str)] = &[
    ("trun", "turn"), ("tunr", "turn"), ("drak", "dark"), ("trahs", "trash"), ("tarsh", "trash"), ("restrat", "restart"), ("resart", "restart"),
    ("wify", "wifi"), ("wifii", "wifi"), ("wfi", "wifi"), ("battry", "battery"), ("batery", "battery"), ("baterry", "battery"), ("blutooth", "bluetooth"), ("bluetoth", "bluetooth"),
    ("screnshot", "screenshot"), ("screeshot", "screenshot"), ("screenshoot", "screenshot"), ("volum", "volume"), ("volumne", "volume"), ("opne", "open"), ("oepn", "open"),
    ("unistall", "uninstall"), ("uninstal", "uninstall"), ("slwo", "slow"), ("serach", "search"), ("seach", "search"), ("donwloads", "downloads"), ("downlods", "downloads"),
    ("brightnes", "brightness"), ("britness", "brightness"), ("calender", "calendar"), ("calandar", "calendar"), ("remeber", "remember"), ("remidner", "reminder"),
    ("emial", "email"), ("emali", "email"), ("emtpy", "empty"), ("empyt", "empty"), ("delte", "delete"), ("storge", "storage"), ("stroage", "storage"), ("pasword", "password"), ("passwrod", "password"),
    ("fidn", "find"), ("shwo", "show"), ("whats", "what's"), ("mesage", "message"), ("mesages", "messages"), ("meeeting", "meeting"), ("meting", "meeting"), ("shedule", "schedule"), ("scedule", "schedule"),
];

const FILLERS: &[&str] = &[
    "please", "can you", "could you", "would you", "will you", "can u", "i want to",
    "i want you to", "i'd like to", "i would like to", "help me", "hey osbox", "osbox", "just",
    "kindly", "go ahead and", "i need to", "i need you to", "let's", "lets",
];
const TAIL_FILLERS: &[&str] = &["please", "for me", "now", "right now", "thanks", "thank you", "a bit", "a little"];

pub fn normalize(input: &str) -> Req {
    let mut t = input.to_lowercase().replace(['’', '‘'], "'");
    // Slips of the fingers first, so "drak mode" is still "dark mode" below.
    if t.split_whitespace().any(|w| TYPOS.iter().any(|ty| ty.0 == w)) {
        t = t.split(' ').map(|w| TYPOS.iter().find(|ty| ty.0 == w).map(|ty| ty.1).unwrap_or(w)).collect::<Vec<_>>().join(" ");
    }
    for (a, b) in [("wi-fi", "wifi"), ("wi fi", "wifi"), ("i.p.", "ip"), ("e-mail", "email"), ("dark mode", "darkmode")] {
        t = t.replace(a, b);
    }
    let cleaned: String = t
        .chars()
        .map(|c| if c.is_alphanumeric() || "%'~/.-_".contains(c) { c } else { ' ' })
        .collect();
    let mut words: Vec<String> = cleaned
        .split_whitespace()
        .map(|w| TYPOS.iter().find(|t| t.0 == w).map(|t| t.1).unwrap_or(w))
        .map(|w| {
            if w.contains('/') {
                w.to_string()
            } else {
                w.trim_matches(|c| c == '.' || c == '\'' || c == '-').to_string()
            }
        })
        .filter(|w| !w.is_empty())
        .collect();
    loop {
        let joined = words.join(" ");
        let mut changed = false;
        for f in FILLERS {
            if joined == *f || joined.starts_with(&format!("{f} ")) {
                words.drain(..f.split(' ').count());
                changed = true;
                break;
            }
        }
        for f in TAIL_FILLERS {
            let joined = words.join(" ");
            if joined.ends_with(&format!(" {f}")) {
                let n = f.split(' ').count();
                words.truncate(words.len() - n);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let s = format!(" {} ", words.join(" "));
    Req { w: words, s, raw: input.trim().to_string() }
}

/// Text after the first ':' in the original request, if any.
pub fn after_colon(raw: &str) -> Option<String> {
    // The first colon that separates: not one inside a clock time ("9:15").
    let b = raw.as_bytes();
    let at = raw.char_indices().map(|(i, _)| i).find(|&i| b[i] == b':' && !(i > 0 && b[i - 1].is_ascii_digit() && b.get(i + 1).is_some_and(u8::is_ascii_digit)))?;
    Some(raw[at + 1..].trim().trim_matches('`').trim().to_string()).filter(|r| !r.is_empty())
}

pub fn number(word: &str) -> Option<u8> {
    let n = word.trim_end_matches('%').parse::<u32>().ok().or_else(|| {
        Some(match word {
            "zero" => 0, "one" => 1, "two" => 2, "three" => 3, "four" => 4,
            "five" => 5, "six" => 6, "seven" => 7, "eight" => 8, "nine" => 9,
            "ten" => 10, "eleven" => 11, "twelve" => 12, "thirteen" => 13,
            "fourteen" => 14, "fifteen" => 15, "sixteen" => 16, "seventeen" => 17,
            "eighteen" => 18, "nineteen" => 19, "twenty" => 20, "thirty" => 30,
            "forty" => 40, "fifty" => 50, "sixty" => 60, "seventy" => 70,
            "eighty" => 80, "ninety" => 90, "hundred" => 100,
            _ => {
                let (tens, units) = word.split_once('-')?;
                let tens = number(tens)?;
                let units = number(units)?;
                if !(20..=90).contains(&tens) || tens % 10 != 0 || !(1..=9).contains(&units) { return None; }
                (tens + units) as u32
            },
        })
    })?;
    (n <= 100).then_some(n as u8)
}

/// "is wifi on?", "check low power mode": a question, not a change.
pub fn question(r: &Req) -> bool {
    matches!(r.w.first().map(String::as_str), Some("is" | "are" | "was" | "check" | "what" | "what's" | "whats" | "how" | "tell" | "show" | "am" | "does" | "do"))
}

pub fn on_off(r: &Req) -> Option<bool> {
    if question(r) {
        return None;
    }
    let on = r.any(&["on", "enable", "enabled", "activate", "start", "connect", "reconnect"]);
    let off = r.any(&["off", "disable", "disabled", "deactivate", "stop", "disconnect"]);
    match (on, off) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        _ => None,
    }
}

/// Volume/brightness change: direction, amount, or absolute level.
pub fn level(r: &Req, up_words: &[&str], down_words: &[&str]) -> Option<Level> {
    let step = if r.any(&["slightly", "little", "bit", "tad", "touch"]) {
        5
    } else if r.any(&["lot", "much", "way", "loads"]) {
        25
    } else {
        10
    };
    for (i, w) in r.w.iter().enumerate() {
        if let Some(mut n) = number(w) {
            let mut end = i + 1;
            if n == 1 && r.w.get(end).is_some_and(|w| w == "hundred") {
                n = 100;
                end += 1;
            }
            if n >= 20 && n < 100 && n % 10 == 0 {
                if let Some(unit) = r.w.get(end).and_then(|w| number(w)).filter(|n| (1..=9).contains(n)) {
                    n += unit;
                    end += 1;
                }
            }
            let percent = w.ends_with('%') || r.w.get(end).is_some_and(|x| x == "%" || x == "percent");
            let before = i.checked_sub(1).and_then(|j| r.w.get(j)).map(String::as_str);
            if before == Some("by") {
                return Some(if r.any(down_words) { Level::Down(n) } else { Level::Up(n) });
            }
            if before == Some("to") || before == Some("at") || percent || r.w.len() <= 3 {
                return Some(Level::To(n));
            }
        }
    }
    if r.any(&["max", "maximum", "full", "highest", "fullest", "100", "loudest", "brightest"]) || r.any_ph(&["all the way up", "as loud as", "as bright as", "as high as"]) {
        return Some(Level::To(100));
    }
    if r.any(&["half", "halfway", "medium"]) {
        return Some(Level::To(50));
    }
    if r.any(&["min", "minimum", "lowest"]) || r.ph("all the way down") {
        return Some(Level::To(0));
    }
    if r.any(up_words) {
        return Some(Level::Up(step));
    }
    if r.any(down_words) {
        return Some(Level::Down(step));
    }
    None
}

pub const UP: &[&str] = &["up", "increase", "raise", "higher", "more", "boost", "louder", "brighter", "crank", "turn-up", "bump", "plus"];
pub const DOWN: &[&str] = &["down", "decrease", "lower", "less", "reduce", "quieter", "softer", "dimmer", "darker", "dim", "minus"];

/// Folder named after "in/inside/from/on/under", or a path typed in the request.
pub fn place(r: &Req, words_after: &[&str]) -> Option<Place> {
    let expand = |t: &str| {
        let t = t.trim_matches(|c| c == '"' || c == '\'' || c == '“' || c == '”' || c == ',' || c == '?').replace("\\ ", " ");
        if let Some(rest) = t.strip_prefix("~/") {
            super::files::home().join(rest)
        } else if t == "~" {
            super::files::home()
        } else {
            PathBuf::from(t)
        }
    };
    let tokens: Vec<&str> = r.raw.split_whitespace().collect();
    for (i, token) in tokens.iter().enumerate() {
        let t = token.trim_matches(|c| c == '"' || c == '\'' || c == '“' || c == '”' || c == ',' || c == '?');
        if t.starts_with('/') || t.starts_with("~/") || t == "~" {
            // A folder whose name has spaces: the longest run of words that exists.
            let path = (i..tokens.len()).rev().map(|j| expand(&tokens[i..=j].join(" "))).find(|p| p.exists()).unwrap_or_else(|| expand(t));
            return Some(Place::Path(path));
        }
    }
    if r.any_ph(&["this folder", "this directory", "current folder", "current directory", "the folder", "this location", "here", "folder i'm in", "open folder"]) {
        return Some(Place::Here);
    }
    for (i, w) in r.w.iter().enumerate() {
        if words_after.contains(&w.as_str()) || i == 0 {
            let mut j = if i == 0 && !words_after.contains(&w.as_str()) { 0 } else { i + 1 };
            while r.w.get(j).is_some_and(|x| matches!(x.as_str(), "my" | "the" | "your")) {
                j += 1;
            }
            if let Some(next) = r.w.get(j) {
                if next == "icloud" || next == "my" {
                    return named_place("icloud").map(Place::Path);
                }
                if let Some(p) = named_place(next) {
                    return Some(Place::Path(p));
                }
            }
        }
    }
    None
}

fn route_volume(r: &Req) -> Option<Act> {
    let topic = r.any(&["volume", "sound", "audio", "speaker", "speakers", "loud", "louder", "quieter", "quiet", "softer", "mute", "unmute", "muted", "silence", "silent"]);
    if !topic || r.any(&["settings", "preferences", "input", "microphone", "mic", "effects", "alert", "f1", "f2", "fn", "keys", "function", "convert", "file", "files", "video", "videos", "movie", "clip", "recording", "homepod", "airplay", "professional", "alternatives", "alternative", "aux", "port", "jack", "caching", "startup", "ownership", "disk", "drive", "apfs", "partition", "spoken", "subtitles", "visual", "visually", "caption", "captions", "clicks", "typing"]) || r.ph("out loud") || r.starts("add") {
        return None;
    }
    // Audio from an iPhone or iPad, hearing devices and accommodations, the sound
    // icon in the menu bar, the Touch Bar: AirPlay, settings and Apple's guide.
    if r.any(&["iphone", "phone", "ipad", "stream", "hearing", "aid", "aids", "mono", "balance", "boost", "menu", "bar", "icon", "top", "touch"]) || r.any_ph(&["soft sounds", "quiet sounds", "easier to hear"]) {
        return None;
    }
    if r.any(&["unmute"]) || r.any_ph(&["turn on sound", "turn sound on", "sound on", "turn the sound on", "turn on the sound", "turn on audio", "audio on"]) {
        return Some(Act::Mute(false));
    }
    if r.any(&["mute", "silence", "silent"]) || r.any_ph(&["turn off sound", "turn sound off", "sound off", "turn the sound off", "turn off the sound", "turn off audio", "audio off", "volume off", "turn off volume"]) {
        return Some(Act::Mute(true));
    }
    if r.any_ph(&["too loud", "too noisy", "so loud", "very loud", "hurts my ears", "too much noise"]) {
        return Some(Act::VolumeSet(Level::Down(15)));
    }
    if r.any_ph(&["too quiet", "too soft", "too low", "can't hear", "cant hear", "cannot hear", "barely hear", "hard to hear", "hear anything"]) {
        return Some(Act::VolumeSet(Level::Up(15)));
    }
    if question(r) && !r.w.iter().any(|w| number(w).is_some()) && !r.any(&["mute", "unmute"]) {
        return Some(Act::VolumeGet);
    }
    let lvl = if r.has("quiet") && !r.any(UP) { Some(Level::Down(10)) } else { level(r, UP, DOWN) };
    match lvl {
        Some(Level::To(0)) if !r.any(&["0", "0%", "zero"]) => Some(Act::Mute(true)),
        Some(l) => Some(Act::VolumeSet(l)),
        None => Some(Act::VolumeGet),
    }
}

fn route_brightness(r: &Req) -> Option<Act> {
    if r.any(&["darkmode", "mode", "shift", "tone", "keyboard", "wallpaper", "f1", "f2", "fn", "keys", "function", "theme", "border", "borders", "read", "calibrate", "calibrating", "calibration", "waking", "wake", "after", "hook", "connect", "plug", "reach", "takes", "slow"]) {
        return None;
    }
    // Automatic brightness, the Touch Bar's buttons, dimming on battery, a display
    // that won't get bright: settings and Apple's guide, not the level itself.
    if r.any(&["auto", "automatic", "automatically", "keeps", "changing", "touch", "magnifier"]) || r.any_ph(&["on battery", "get bright", "won't get", "wont get"]) {
        return None;
    }
    let topic = r.any(&["brightness", "bright", "brighter", "dim", "dimmer", "darker", "brighten", "backlight"])
        || (r.any(&["screen", "display", "monitor"]) && r.any_ph(&["too dark", "can't see", "cant see", "hard to see", "hard to read"]))
        || (r.any(&["screen", "display", "monitor"]) && r.any(UP).then_some(()).or(r.any(DOWN).then_some(())).is_some());
    if !topic {
        return None;
    }
    let up: Vec<&str> = UP.iter().copied().chain(["brighten"]).collect();
    if r.any_ph(&["too bright", "so bright", "hurts my eyes", "blinding"]) {
        return Some(Act::BrightnessSet(Level::Down(20)));
    }
    if r.any_ph(&["too dark", "too dim", "can't see", "cant see", "cannot see", "hard to see", "hard to read"]) {
        return Some(Act::BrightnessSet(Level::Up(20)));
    }
    if question(r) && !r.w.iter().any(|w| number(w).is_some()) {
        return Some(Act::BrightnessGet);
    }
    match level(r, &up, DOWN) {
        Some(l) => Some(Act::BrightnessSet(l)),
        None if r.any(&["dim"]) => Some(Act::BrightnessSet(Level::Down(10))),
        None => Some(Act::BrightnessGet),
    }
}

fn route_wifi(r: &Req) -> Option<Act> {
    if !r.any(&["wifi", "wireless", "wlan", "airport"]) {
        return None;
    }
    if r.any(&["password", "forget", "join", "share", "qr", "speed", "slow", "diagnose", "networks", "available", "nearby", "delete", "remove", "cable", "ethernet", "instead", "signal", "weak", "drops", "dropping", "priority", "prefer", "accessory", "accessories", "calling", "call", "calls", "joining", "disconnect", "without", "bluetooth", "keyboard", "mouse", "headphones", "airpods", "printer"]) {
        return None;
    }
    // The Wi-Fi icon in the menu bar, Wi-Fi options, leaving one network, printing
    // over Wi-Fi: Control Center, settings and Apple's guide, not the Wi-Fi switch.
    if r.any(&["icon", "symbol", "menu", "bar", "options", "advanced", "leave", "drop", "print", "public", "recovery"]) {
        return None;
    }
    if r.any_ph(&["turn it on", "switch it on"]) {
        return Some(Act::WifiSet(true));
    }
    // "wifi is off" describes a problem: show the state (turning it on is one more step).
    if r.any_ph(&["is off", "turned off", "keeps turning off", "went off"]) && !r.w.first().is_some_and(|w| matches!(w.as_str(), "turn" | "switch")) {
        return Some(Act::WifiGet);
    }
    match on_off(r) {
        Some(on) => Some(Act::WifiSet(on)),
        None if r.any(&["restart", "reset", "cycle"]) => None,
        None => Some(Act::WifiGet),
    }
}

fn route_low_power(r: &Req) -> Option<Act> {
    let topic = r.any_ph(&["low power", "lowpower", "power saver", "power saving", "battery saver", "battery saving", "energy saver", "energy saving", "save battery", "save power", "saving mode", "eco mode"]);
    if !topic {
        return None;
    }
    // "dim the screen to save battery": the thing to do is named first.
    // "low power mode in the menu bar": Apple's guide shows where.
    if r.any_ph(&["to save battery", "to save power", "to save energy"]) && r.any(&["brightness", "dim", "apps", "quit", "close", "shut", "wifi", "wi-fi", "bluetooth", "disable"])
        || r.any_ph(&["menu bar", "top bar", "quick access", "control center"])
    {
        return None;
    }
    match on_off(r) {
        Some(on) => Some(Act::LowPowerSet(on)),
        // "low power mode", "battery saver" said alone: switch it on.
        None if r.starts("save battery") || r.starts("save power") || r.any(&["use", "switch", "go"]) || matches!(r.s.trim(), "low power mode" | "low power" | "battery saver" | "power saver" | "energy saver" | "energy saving options" | "power saving mode" | "battery saver mode") => Some(Act::LowPowerSet(true)),
        None => Some(Act::LowPowerGet),
    }
}

fn route_ip(r: &Req) -> Option<Act> {
    if !(r.any(&["ip", "ipv4", "ips"]) || r.ph("ip address") || r.any_ph(&["my address", "network address", "internet address"]) || (r.has("address") && r.has("192.168"))) {
        return None;
    }
    if r.any(&["change", "set", "renew", "release", "static", "manual", "dhcp"]) {
        return None;
    }
    if r.any(&["public", "external", "outside", "wan", "global", "internet", "real"]) {
        Some(Act::IpPublic)
    } else {
        Some(Act::IpLocal)
    }
}

fn route_trash(r: &Req) -> Option<Act> {
    if !r.any(&["trash", "bin", "recycle", "trashcan", "rubbish"]) {
        return None;
    }
    // "empty trash automatically", "turn off the empty trash warning": Finder settings, not "empty it now".
    if r.any(&["automatically", "auto", "automatic", "days", "warning", "message", "alert", "setting", "settings", "turn", "stop", "disable", "enable", "after", "every", "schedule"]) || r.any_ph(&["30 days", "thirty days"]) {
        return None;
    }
    if r.any(&["empty", "clear", "clean", "purge", "wipe"]) || (r.any(&["delete", "remove"]) && r.any(&["everything", "all", "contents"])) || r.any_ph(&["take out the trash", "take the trash out", "take out trash"]) {
        return Some(Act::EmptyTrash);
    }
    if r.any(&["open", "show", "what's", "whats", "see", "view", "look"]) || r.ph("what is in") {
        let home = super::files::home();
        return Some(Act::OpenFolder(Place::Path(home.join(".Trash"))));
    }
    None
}

fn route_journal(r: &Req) -> Option<Act> {
    let j = r.s.trim();
    if r.has("today") && r.any(&["you", "your", "osbox"]) && r.any(&["did", "made", "carried", "history"]) && !r.any(&["file", "files", "git", "repo"]) {
        return Some(Act::DevTools(super::devtools::Action::HistoryToday));
    }
    if (r.any(&["osbox", "you", "your"]) && r.any(&["changes", "changed", "change", "history", "carried"])) && !r.any(&["git", "repo", "commit", "file", "files", "error", "fatal", "merge"]) {
        return Some(Act::Journal);
    }
    if matches!(j, "undo" | "undo that" | "undo it" | "undo last" | "undo the last change" | "undo last change" | "undo the last thing" | "revert that" | "put it back" | "change it back" | "go back" | "reverse that" | "undo what you did" | "undo your last change") {
        return Some(Act::Undo);
    }
    if r.any_ph(&["what did you change", "what did you do", "what have you changed", "what have you done", "show changes you made", "show history", "show your history", "recent changes", "your changes", "what changed recently", "osbox history", "show journal", "journal"]) && !r.any(&["git", "project", "code", "file", "files", "repo"]) {
        return Some(Act::Journal);
    }
    if matches!(j, "help" | "what can you do" | "what can i do" | "what can i ask" | "what can i say" | "examples" | "show examples" | "commands" | "what do you do") {
        return Some(Act::Help(None));
    }
    if let Some(topic) = j.strip_prefix("help with ").or_else(|| j.strip_prefix("help ")).or_else(|| j.strip_prefix("what can you do with ")) {
        return Some(Act::Help(Some(topic.to_string())));
    }
    None
}

fn app_name(r: &Req) -> Option<String> {
    let verb = r.w.first()?;
    if !matches!(verb.as_str(), "open" | "launch" | "start" | "run") || r.raw.contains(':') {
        return None;
    }
    // "app store" keeps its "app".
    let words: Vec<&str> = r.w[1..].iter().map(String::as_str).collect();
    let mut rest: Vec<&str> = words.iter().enumerate().filter(|(i, w)| !matches!(**w, "the" | "application" | "program" | "my" | "up") && !(**w == "app" && words.get(i + 1) != Some(&"store"))).map(|(_, w)| *w).collect();
    if rest.is_empty() {
        return None;
    }
    if rest.last() == Some(&"for") {
        rest.pop();
    }
    Some(rest.join(" "))
}

fn route_open(r: &Req) -> Option<Act> {
    // Opening verbs vary, but the destination still has to be a known app.
    if r.any_ph(&["bring up", "pull up", "get me into", "get me a", "bring notes up", "to the front"]) || (r.has("opened") && r.any(&["app", "application"])) {
        for start in 0..r.w.len() {
            for end in (start + 1..=(start + 4).min(r.w.len())).rev() {
                let name = r.w[start..end].join(" ");
                if super::mac::known_native_app(&name) || super::mac::is_app_name(&name) {
                    return Some(Act::OpenApp(name));
                }
            }
        }
    }
    if !matches!(r.w.first().map(String::as_str), Some("open" | "launch" | "start" | "run" | "show" | "go")) {
        return None;
    }
    if r.any(&["terminal"]) && (r.any(&["here", "folder", "in", "this"]) ) {
        return None;
    }
    // "open the music app" is the Music app, not ~/Music.
    let says_app = r.any(&["app", "application"]);
    if !says_app && (r.w.first().map(String::as_str) == Some("open") || r.w.first().map(String::as_str) == Some("show") || r.w.first().map(String::as_str) == Some("go")) {
        // "show my phone screen on my mac", "show my mac screen on tv": not a folder.
        if let Some(p) = place(r, &["open", "show", "to", "the", "my"]).filter(|_| !r.any(&["iphone", "phone", "ipad", "tv", "screen"])) {
            if !r.any(&["files", "file", "contents", "list"]) || r.w.first().map(String::as_str) == Some("open") {
                return Some(Act::OpenFolder(p));
            }
        }
    }
    if r.w.first().map(String::as_str) == Some("show") || r.w.first().map(String::as_str) == Some("go") {
        return None;
    }
    let mut name = app_name(r)?;
    if super::mac::find_app(&name).is_none() && super::mac::well_known(&name).is_none() {
        // "start soptify": a slip of the fingers on an app's name.
        if let Some(meant) = super::mac::closest_app(&name) {
            name = meant;
        } else if matches!(r.w.first().map(String::as_str), Some("run" | "start")) {
            // "run the tests", "start the server": only an app that exists.
            return None;
        }
    }
    // "open disk utility" is an app even though it says "disk".
    let is_app = matches!(name.as_str(), "disk utility" | "activity monitor" | "task manager" | "system information" | "console" | "keychain access");
    if !is_app && (name.split(' ').count() > 4 || ["port", "server", "website", "url", "file", "folder", "script", "drive", "usb", "disk", "card", "volume"].iter().any(|w| name.contains(w))) {
        return None;
    }
    // "open app from dock", "open app on taskbar", "launch app with spotlight",
    // "open a stack on desktop", "open recovery log": a how-to, not an app's name.
    let first = name.split(' ').next().unwrap_or("");
    let not_a_name = |w: &str| matches!(w, "dock" | "taskbar" | "stack" | "stacks" | "menu" | "panel" | "log" | "recovery" | "recents" | "by" | "spotlight" | "iphone" | "ipad");
    if super::mac::find_app(&name).is_none() && super::mac::well_known(&name).is_none() && (matches!(first, "from" | "on" | "with" | "in" | "at" | "by") || name.split(' ').any(not_a_name)) {
        return None;
    }
    Some(Act::OpenApp(name))
}

/// Words that come before "files" but aren't file extensions.
const NOT_EXTENSIONS: &[&str] = &[
    "find", "search", "locate", "show", "list", "get", "see", "view", "display", "look", "where", "which", "what", "delete", "remove", "move", "copy", "open", "rename", "sort", "count", "clean",
    "me", "us", "him", "her", "them", "your", "our", "other", "more", "most", "open", "edited", "changed",
    "deleted", "missing", "lost", "shared", "saved", "every", "each", "temp", "small", "tiny", "few",
    "many", "such", "same", "both", "two", "three", "work", "school", "home", "personal", "important",
    "downloaded", "renamed", "copied", "moved", "empty", "useless", "junk", "unused", "your", "its",
    "by", "make", "only", "red", "orange", "yellow", "green", "blue", "purple", "gray", "grey", "tagged", "locked", "system", "cached",
    "synced", "similar", "icloud", "all", "recent", "large", "big", "old", "new", "hidden",
];

fn route_files(r: &Req) -> Option<Act> {
    let verbs = ["find", "search", "locate", "look", "show", "list", "get", "where", "display", "which", "see", "view", "what's", "whats", "what", "any"];
    let starts_files = matches!(r.w.first().map(String::as_str), Some("files" | "documents" | "photos" | "pdfs" | "videos" | "images"))
        && r.any(&["changed", "modified", "edited", "bigger", "larger", "over", "today", "yesterday", "week", "month", "named", "called"]);
    let worked_files = r.any(&["stuff", "files", "documents"]) && r.any(&["worked", "touch", "touched"]) && r.any(&["today", "yesterday", "week", "month"]);
    if !r.any(&verbs) && !starts_files && !worked_files {
        return None;
    }
    let mut kind = None;
    for (i, w) in r.w.iter().enumerate() {
        // "mp3s", "pdf's", "jpgs": plural or possessive forms of a kind.
        let base = w.trim_end_matches("'s").trim_end_matches('s');
        let plural = base.len() < w.len();
        let known_ext = matches!(base, "mp3" | "mp4" | "jpg" | "jpeg" | "png" | "pdf" | "csv" | "txt" | "docx" | "doc" | "xlsx" | "pptx" | "mov" | "wav" | "heic" | "gif" | "zip" | "dmg" | "pkg" | "svg" | "json" | "md" | "m4a");
        // "find a word on a web page", "show text in toolbar", "set display for video
        // editing": a singular everyday word is a file kind only next to "file(s)".
        let ambiguous = matches!(w.as_str(), "word" | "text" | "code" | "source" | "video" | "audio" | "music" | "photo" | "picture" | "image" | "slides" | "sheets" | "excel" | "keynote" | "compressed" | "clips" | "song" | "pic");
        if ambiguous && !r.any(&["file", "files", "folder", "folders", "downloads", "desktop", "document", "documents", "saved", "downloaded"]) && !r.any(&["pdf", "pdfs", "docx", "jpg", "png", "mp4", "mov", "mp3", "txt"]) {
            continue;
        }
        if let Some(k) = kind_for(w).or_else(|| (plural && base.len() >= 2).then(|| kind_for(base).or_else(|| known_ext.then(|| extension_kind(base)).flatten())).flatten()) {
            // "documents" after "in" is a folder, not a file kind.
            let before = i.checked_sub(1).and_then(|j| r.w.get(j)).map(String::as_str);
            if matches!(before, Some("in" | "from" | "inside" | "on" | "under" | "my" | "the")) && named_place(w).is_some() {
                continue;
            }
            kind = Some(k);
            break;
        }
        if r.w.get(i + 1).is_some_and(|n| n == "files" || n == "file") && !NOT_EXTENSIONS.contains(&w.as_str()) && w.len() >= 2 && !matches!(w.as_str(), "an" | "one" | "each" | "every" | "no" | "that" | "which" | "the" | "my" | "all" | "these" | "those" | "some" | "any" | "new" | "big" | "large" | "recent" | "old" | "hidden" | "this" | "of" | "biggest" | "largest" | "newest" | "latest") && w.chars().all(|c| c.is_ascii_alphanumeric() || c == '.') && w.len() <= 6 {
            kind = extension_kind(w);
            if kind.is_some() {
                break;
            }
        }
    }
    // A quoted name keeps all its words: find the file named "Q3 Report".
    let quoted_name = quoted(&r.raw).filter(|q| !q.contains('/') && q.len() <= 80);
    let name = quoted_name.or_else(|| ["named", "called", "containing", "with"].iter().find_map(|k| {
        let mut next = r.after(k)?;
        if *k == "with" {
            // "with invoice in the name"
            if !r.ph(&format!("with {next} in the name")) && !r.ph(&format!("with {next} in name")) {
                return None;
            }
        }
        if next == "the" || next == "name" {
            next = r.w.iter().skip_while(|w| w.as_str() != *k).nth(2)?.as_str();
        }
        Some(next.trim_matches(|c| c == '"' || c == '\'').to_string())
    }));
    let mentions_files = r.any(&["files", "file", "folder", "folders", "contents", "directory", "stuff", "items", "everything"]) || r.ph("what's in") || r.ph("whats in") || r.ph("what is in") || r.ph("what's on") || r.ph("whats on") || r.ph("what is on");
    // "find invoice.pdf", "find tax return", "where is my resume": a name search.
    let name = name.or_else(|| {
        if kind.is_some() {
            return None;
        }
        let lead = ["search my mac for", "search my computer for", "search the mac for", "where did i save", "where did i put", "find where", "where is my", "where's my", "wheres my", "where is the", "search for", "look for", "find my", "find the", "locate my", "find", "locate"]
            .into_iter()
            .find(|p| r.s.trim_start().starts_with(&format!("{p} ")))?;
        let rest: Vec<&str> = r.s.trim_start()[lead.len()..]
            .split_whitespace()
            .filter(|w| !matches!(*w, "my" | "the" | "a" | "an" | "file" | "document" | "doc" | "on" | "mac" | "computer" | "this" | "it" | "everywhere" | "anywhere" | "please" | "where" | "is" | "are" | "saved" | "located" | "stored"))
            .collect();
        let filtered = r.any(&["largest", "biggest", "newest", "recent", "latest", "over", "larger", "bigger", "today", "yesterday", "week", "month", "year", "duplicate", "duplicates", "hidden", "files", "folder", "folders"]);
        // "find my lost mac", "find a word on a web page", "where is the apple menu":
        // a device, a place on screen or a Mac feature, not a file name.
        let not_a_file = rest.iter().any(|w| matches!(*w, "for" | "lost" | "missing" | "stolen" | "laptop" | "macbook" | "imac" | "iphone" | "ipad" | "network" | "page" | "safari" | "web" | "website" | "menu" | "menus" | "shortcut" | "shortcuts" | "key" | "keys" | "word" | "words" | "meaning" | "synonyms" | "apple" | "apps" | "app" | "searches" | "favorites" | "favourites" | "bookmarks" | "reason" | "manual" | "logo" | "repair" | "code" | "codes" | "settings" | "setting" | "button" | "icon" | "toolbar" | "sidebar" | "dock" | "wifi" | "password" | "passwords" | "printer" | "keyboard" | "trackpad" | "mouse" | "cursor" | "pointer" | "battery" | "storage" | "trash" | "clipboard"));
        (!rest.is_empty() && rest.len() <= 4 && !filtered && !not_a_file).then(|| rest.join(" "))
    });
    let place_found = place(r, &["in", "inside", "from", "on", "under", "within", "of", "at"]);
    if kind.is_none() && name.is_none() {
        // "show me files in this folder" → list.
        let filtered_list = r.any(&["today", "yesterday", "week", "month", "year", "edit", "edited", "changed", "modified", "over", "bigger", "larger", "than"]) || r.w.iter().any(|w| w.ends_with("mb") || w.ends_with("gb"));
        if mentions_files && !filtered_list && r.any(&["show", "list", "see", "view", "display", "what's", "whats", "what"]) && !r.any(&["hidden", "large", "largest", "biggest", "duplicate", "duplicates", "recent", "old"]) {
            // "show me my desktop files": the folder named anywhere in the request.
            let named = r.w.iter().filter(|w| !matches!(w.as_str(), "files" | "file" | "folder" | "folders")).find_map(|w| super::files::named_place(w)).map(Place::Path);
            return place_found.or(named).map(Act::ListFolder).or_else(|| r.any_ph(&["show me files", "list files", "show files", "show me the files", "list the files", "what files"]).then_some(Act::ListFolder(Place::Here)));
        }
        let filtered = r.any(&["largest", "biggest", "newest", "recent", "latest", "over", "larger", "bigger", "today", "yesterday", "week", "month", "year", "recently", "modified", "changed", "edited"]);
        if !(mentions_files && filtered) {
            return None;
        }
    }
    if !(r.any(&["find", "search", "locate", "look", "where", "show", "list", "get", "which", "see", "display", "what", "any"]) || starts_files || worked_files) {
        return None;
    }
    // iPhone photos on the Mac, senders' photos in Mail, suggested words on the
    // Touch Bar, a stack's files, Spotlight's own filters: not a file search.
    if r.any(&["iphone", "ipad", "senders", "mail", "suggested", "stack", "stacks"]) || r.ph("touch bar") {
        return None;
    }
    let sort = if r.any(&["largest", "biggest", "large", "big", "huge"]) {
        Sort::Largest
    } else if r.any(&["alphabetical", "alphabetically", "name"]) && name.is_none() {
        Sort::Name
    } else {
        Sort::Newest
    };
    let days = if r.any(&["today"]) {
        Some(1)
    } else if r.any(&["yesterday"]) {
        Some(2)
    } else if r.any(&["week"]) {
        Some(7)
    } else if r.any(&["month"]) {
        Some(31)
    } else if r.any(&["year"]) {
        Some(366)
    } else {
        None
    };
    let mut min_bytes = 0;
    for (i, w) in r.w.iter().enumerate() {
        if matches!(w.as_str(), "over" | "than" | "above") {
            if let (Some(n), unit) = (r.w.get(i + 1).and_then(|n| n.trim_end_matches(|c: char| c.is_alphabetic()).parse::<u64>().ok()), r.w.get(i + 1).map(|n| n.trim_start_matches(|c: char| c.is_ascii_digit()).to_string())) {
                let unit = unit.filter(|u| !u.is_empty()).or_else(|| r.w.get(i + 2).cloned()).unwrap_or_default();
                min_bytes = n * match unit.as_str() {
                    "kb" => 1_000,
                    "gb" | "gig" | "gigs" => 1_000_000_000,
                    _ => 1_000_000,
                };
            }
        }
    }
    let limit = r
        .w
        .iter()
        .enumerate()
        .find_map(|(i, w)| {
            let n = w.parse::<usize>().ok()?;
            let next = r.w.get(i + 1)?;
            (kind_for(next).is_some() || matches!(next.as_str(), "largest" | "biggest" | "newest" | "latest" | "recent" | "files" | "most")).then_some(n)
        })
        .unwrap_or(30)
        .clamp(1, 200);
    // No folder named: search the whole home folder (Spotlight), not just the
    // front Finder window. "here" / "this folder" still mean the current folder.
    let anywhere = r.any(&["everywhere", "anywhere"]) || r.any_ph(&["on my mac", "on this mac", "on my computer", "on the mac", "whole mac", "entire mac", "all my files"]);
    let here = r.any(&["here"]) || r.any_ph(&["this folder", "current folder", "this directory", "current directory", "working folder", "the folder i'm in"]);
    let place = match place_found {
        Some(p) if !anywhere => p,
        _ if here && !anywhere => Place::Here,
        _ => Place::Path(super::files::home()),
    };
    // "where is my downloads", "find home directory": the folder itself.
    if kind.is_none() && min_bytes == 0 && days.is_none() {
        let folder = match name.as_deref().map(str::to_lowercase).as_deref() {
            Some("downloads" | "downloads folder") => Some("Downloads"),
            Some("desktop" | "desktop folder") => Some("Desktop"),
            Some("documents" | "documents folder") => Some("Documents"),
            Some("home directory" | "home folder") => Some(""),
            _ => None,
        };
        if let Some(sub) = folder {
            let home = super::files::home();
            return Some(Act::OpenFolder(Place::Path(if sub.is_empty() { home } else { home.join(sub) })));
        }
    }
    Some(Act::FindFiles(FileQuery {
        kind,
        place,
        name,
        sort,
        limit,
        days,
        min_bytes,
    }))
}

pub fn quoted(raw: &str) -> Option<String> {
    for (open, close) in [('"', '"'), ('“', '”'), ('\'', '\'')] {
        if let Some(start) = raw.find(open) {
            let rest = &raw[start + open.len_utf8()..];
            if let Some(end) = rest.find(close) {
                let text = rest[..end].trim();
                if !text.is_empty() {
                    return Some(text.to_string());
                }
            }
        }
    }
    None
}

fn commit_message(r: &Req) -> Option<String> {
    if let Some(q) = quoted(&r.raw) {
        return Some(q);
    }
    let lower = r.raw.to_lowercase();
    for key in ["with message ", "with the message ", "message ", "-m "] {
        if let Some(i) = lower.find(key) {
            let text = r.raw[i + key.len()..].trim().trim_matches(|c| c == ':' || c == '"').trim();
            if !text.is_empty() {
                return Some(text.to_string());
            }
        }
    }
    None
}

fn branch_arg(r: &Req, keys: &[&str]) -> Option<String> {
    let raw_words: Vec<&str> = r.raw.split_whitespace().collect();
    for key in keys {
        if let Some(i) = raw_words.iter().position(|w| w.eq_ignore_ascii_case(key)) {
            let mut j = i + 1;
            while raw_words.get(j).is_some_and(|w| matches!(w.to_lowercase().as_str(), "a" | "the" | "branch" | "called" | "named" | "new" | "to" | "for")) {
                j += 1;
            }
            if let Some(name) = raw_words.get(j) {
                let name = name.trim_matches(|c: char| c == '"' || c == '\'' || c == '“' || c == '”' || c == '.' || c == '?');
                if !name.is_empty() {
                    return Some(name.to_string());
                }
            }
        }
    }
    None
}

fn route_git(r: &Req) -> Option<Act> {
    let gitty = r.any(&["git", "commit", "commits", "branch", "branches", "repo", "repository", "stash", "merge", "rebase", "push", "pull", "github", "gitlab", "conflicts", "conflict", "uncommit"]);
    let project = r.any(&["project", "code", "work", "changes"]);
    let g = |a: GitAct| Some(Act::Git(a));
    if r.any_ph(&["not committed", "not yet committed", "uncommitted"]) && r.any(&["files", "changes", "changed", "edits"]) {
        return g(GitAct::Status);
    }
    if r.has("branches") && r.any(&["list", "show"]) && !r.any(&["worktree", "worktrees", "delete", "remove", "new"]) {
        return g(GitAct::Branches);
    }
    if r.any(&["repo", "repository", "project"]) && r.has("push") && r.starts("where") {
        return g(GitAct::Remotes);
    }
    if r.has("git") && r.any_ph(&["who i am", "who am i", "doesn't know me"]) {
        return g(GitAct::Identity);
    }
    if r.any(&["source", "code"]) && r.has("changes") && r.any(&["since", "previous"]) && r.has("commit") {
        return g(GitAct::Diff);
    }
    // Identity
    if r.ph("git name") || r.ph("name in git") || (gitty && r.ph("my name")) {
        if let Some(i) = r.raw.to_lowercase().find(" to ") {
            let name = r.raw[i + 4..].trim().trim_matches(|c| c == '"' || c == '“' || c == '”' || c == '.').to_string();
            if !name.is_empty() {
                return g(GitAct::SetName(name));
            }
        }
    }
    if r.ph("git email") || r.ph("email in git") || (gitty && r.ph("my email")) {
        if let Some(email) = r.raw.split_whitespace().find(|w| w.contains('@')) {
            return g(GitAct::SetEmail(email.trim_matches(|c| c == '"' || c == '.' || c == ',').to_string()));
        }
    }
    if r.any_ph(&["git settings", "git config", "who am i in git", "my git identity", "git identity", "set up git with my name", "set up git with my details", "set up my git name"])
        || (gitty && question(r) && r.any(&["author", "email", "identity", "name"])) {
        return g(GitAct::Identity);
    }
    if r.s.trim() == "start using git here" || r.any_ph(&["git init", "make this folder a git", "make this a git", "start tracking", "turn this into a git", "make this folder a repo", "create a repo", "create a git", "new git project", "new repository", "initialize git", "initialise git", "set up git in"]) {
        return g(GitAct::Init);
    }
    if r.any_ph(&["undo my last commit", "undo last commit", "undo the last commit", "uncommit", "undo my commit", "undo commit", "git reset --soft", "take back my last commit", "remove the last commit", "remove last commit"]) {
        return g(GitAct::UndoCommit);
    }
    if r.any_ph(&["discard", "throw away", "git restore", "git checkout --", "reset my changes", "revert my changes", "go back to the last commit", "go back to last commit", "undo my changes", "get rid of my changes", "throw out"]) && (gitty || project || r.any(&["changes", "edits"]) || (r.has("file") && r.raw.split_whitespace().any(|w| w.contains('.') && !w.ends_with('.') && w.len() > 2))) {
        let file = r.raw.split_whitespace().map(|w| w.trim_matches(|c| c == '"' || c == '\'' || c == '?')).find(|w| w.contains('.') && !w.starts_with('.') && w.len() > 2 && !w.ends_with('.')).map(str::to_string);
        return g(GitAct::Discard(file));
    }
    if r.any_ph(&["show conflicts", "what's conflicting", "whats conflicting", "what is conflicting", "merge conflict", "merge conflicts", "conflicts", "conflicted files"]) {
        if r.any(&["continue", "fixed", "resolved", "done", "shortcut", "shortcuts", "keyboard"]) {
            return None;
        }
        return g(GitAct::Conflicts);
    }
    if (r.any(&["abort", "cancel", "stop", "stuck"]) && r.any(&["merge", "rebase", "cherry", "cherry-pick"])) || r.ph("git is stuck") {
        return g(GitAct::Abort);
    }
    if r.any_ph(&["stash pop", "unstash", "bring back my", "bring back the", "restore my stash", "get my changes back", "bring my changes back", "apply my stash", "apply stash"]) || (r.has("stash") && r.any(&["restore", "apply", "pop", "unstash"])) {
        return g(GitAct::StashPop);
    }
    if r.any_ph(&["stash list", "list stash", "list stashes", "what did i put aside", "show stash", "show stashes", "my stashes"]) || (r.has("stashes") && r.any(&["show", "list", "see", "view"])) {
        return g(GitAct::StashList);
    }
    if r.any_ph(&["git stash", "stash my", "stash changes", "stash the", "put my changes aside", "put aside", "save my changes for later", "save changes for later", "set aside"]) || r.s.trim() == "stash" {
        return g(GitAct::StashSave);
    }
    if r.any_ph(&["save my work", "save my changes", "save my code", "save my project", "git commit", "commit my", "commit everything", "commit all", "commit this", "commit changes", "commit the changes", "make a commit", "create a commit", "save a version", "save this version", "checkpoint"]) || r.starts("commit") {
        return g(GitAct::Save(commit_message(r)));
    }
    if r.any_ph(&["git push", "push my", "push the", "push to github", "push changes", "push this", "upload my commits", "upload my work", "upload my code", "upload to github", "send to github", "publish my code"]) || r.s.trim() == "push" {
        return g(GitAct::Push);
    }
    if r.any_ph(&["git pull", "pull the latest", "pull latest", "pull from github", "pull changes", "get the latest", "get latest", "download the latest", "update from github", "sync with github", "get updates from github"]) && (gitty || !r.any(&["macos", "mac", "os", "osx", "version", "software", "iphone", "ipad", "app", "apps", "safari", "chrome", "update", "news", "weather"])) || r.s.trim() == "pull" {
        return g(GitAct::Pull);
    }
    if r.any_ph(&["git remote", "show remote", "show remotes", "where does this push", "where does this project push", "where does it push", "github url", "remote url", "which github"]) && !r.any(&["change", "set", "add", "remove"]) {
        return g(GitAct::Remotes);
    }
    if r.any_ph(&["what branch", "which branch", "current branch", "branch am i on", "branch is this", "git branch --show-current"]) {
        return g(GitAct::Branch);
    }
    if r.any_ph(&["list branches", "show branches", "show all branches", "all branches", "my branches", "git branch"]) && !r.any(&["create", "new", "make", "delete", "rename"]) {
        return g(GitAct::Branches);
    }
    if r.any(&["branch"]) && r.any(&["create", "new", "make", "start"]) || r.ph("git checkout -b") || r.ph("git switch -c") {
        if let Some(name) = branch_arg(r, &["called", "named", "-b", "-c", "branch"]) {
            return g(GitAct::NewBranch(name));
        }
        return None;
    }
    if (r.any_ph(&["switch to", "go to branch", "change to branch", "checkout", "git switch", "git checkout", "move to branch"]) && (gitty || r.any(&["main", "master", "develop", "dev"])))
        || (r.starts("go to") && r.w.len() == 3 && r.any(&["main", "master", "develop", "dev", "trunk"]))
    {
        if let Some(name) = branch_arg(r, &["to", "checkout", "switch", "go"]) {
            return g(GitAct::Switch(name));
        }
    }
    if r.any_ph(&["git log", "show commits", "show recent commits", "recent commits", "commit history", "last commits", "my commits", "list commits", "show history of my project", "project history", "git history", "show the commits", "last commit"]) {
        return g(GitAct::Log);
    }
    if r.any_ph(&["git diff", "show my changes", "show me my changes", "what did i change", "show the changes", "show changes", "what lines changed", "show diff", "see my changes", "show me what i changed", "what i changed in the code"]) {
        return g(GitAct::Diff);
    }
    if r.any_ph(&["git status", "what changed in my project", "what changed in my code", "what's changed", "whats changed", "status of my project", "project status", "repo status", "status of my repo", "what has changed", "what's changed in my project", "anything changed", "what changed in this project", "uncommitted changes", "unsaved changes"]) || r.s.trim() == "status" {
        return g(GitAct::Status);
    }
    None
}

fn route_shell(r: &Req) -> Option<Act> {
    let sh = |a: ShellAct| Some(Act::Shell(a));
    let lower = r.raw.to_lowercase();
    if r.starts("what does") && r.raw.split_whitespace().any(|w| w.starts_with('-')) {
        if let Some(at) = lower.find(" in ") {
            let command = r.raw[at + 4..].trim().trim_end_matches('?').trim_end_matches(" mean").trim();
            if command.split_whitespace().next().is_some_and(super::shell::known_command) {
                return sh(ShellAct::Explain(command.into()));
            }
        }
    }
    if r.any_ph(&["where does my mac look for commands", "where does the shell look for commands", "where does terminal look for commands"]) {
        return sh(ShellAct::ShowPath);
    }
    // Pasted errors and "command not found".
    if let Some(name) = not_found_name(&r.raw) {
        if lower.contains("command not found") {
            return sh(ShellAct::FixNotFound(name));
        }
    }
    if r.any_ph(&["fix command not found", "command not found for", "can't find command", "cannot find command"]) {
        if let Some(name) = r.w.last() {
            return sh(ShellAct::FixNotFound(name.clone()));
        }
    }
    if r.any_ph(&["what does this error mean", "explain this error", "what does this error", "i got this error", "what's this error", "whats this error", "what is this error", "explain the error", "error means", "help with this error", "fix this error"]) {
        if let Some(text) = after_colon(&r.raw) {
            return sh(ShellAct::ExplainError(text));
        }
        return sh(ShellAct::ExplainError(r.raw.clone()));
    }
    let starts_error = ["zsh:", "bash:", "fatal:", "error:", "npm err", "npm error", "err!", "traceback", "xcrun: error", "permission denied", "sudo:", "-bash:", "git@", "remote:", "host key verification failed", "error[", "warning:", "hint:", "could not resolve host", "ssh:", "curl:", "xcode-select:", "api error", "invalid api key", "claude usage limit", "module not found", "uncaught ", "sh:", "npm warn", "access to fetch", "author identity unknown", "***", "ssl certificate problem", "your branch is", "fatal: not a git repository", "error: your local changes"];
    let error_inside = ["cors policy", "rate_limit_error", "overloaded_error", "credit balance is too low", "usage limit reached", "please run /login", "refused to connect", "permission denied", "fatal:", "modulenotfounderror:", "traceback (most recent call last)"].iter().any(|k| lower.contains(k));
    let trimmed = lower.trim_start();
    // "ModuleNotFoundError: …", "TypeError: …", "SyntaxError: …": a Python or JavaScript error line.
    let error_line = trimmed.split(':').next().is_some_and(|head| !head.contains(' ') && head.len() > 5 && (head.ends_with("error") || head.ends_with("exception")));
    let command_request = r.any_ph(&["is it safe", "is this safe", "safe to run", "is this command safe", "is that safe", "is it dangerous", "is this dangerous", "should i run"])
        || (r.has("make") && r.any(&["executable", "runnable"]))
        || ["run ", "run:", "shell:", "terminal:", "explain ", "what does ", "what will "].iter().any(|p| trimmed.starts_with(p))
        || (super::shell::pasted_command(&r.raw).is_some() && !r.any(&["gives", "says", "error", "failed", "fails"]));
    if starts_error.iter().any(|p| trimmed.starts_with(p)) || error_line || (error_inside && !command_request) {
        return sh(ShellAct::ExplainError(r.raw.clone()));
    }
    // Safety check and explanations of a pasted command.
    // A URL's scheme or a clock time inside the command is not the delimiter
    // between the question and its literal command payload.
    let colon_command = r.raw.split_once(':').filter(|(before, after)| {
        !after.starts_with("//") && !(before.ends_with(|c: char| c.is_ascii_digit()) && after.starts_with(|c: char| c.is_ascii_digit()))
    }).map(|(_, after)| after.trim().trim_matches('`').trim().to_string()).filter(|s| !s.is_empty());
    if r.any_ph(&["is it safe", "is this safe", "safe to run", "is this command safe", "is that safe", "is it dangerous", "is this dangerous", "should i run"]) {
        // "is it safe to run sudo chown …": the command follows the phrase, colon or not.
        let after_phrase = ["is it safe to run", "is it safe to use", "is it safe to type", "is this safe to run", "is it dangerous to run", "should i run", "is it safe", "is this safe"]
            .iter()
            .find_map(|p| lower.find(p).map(|i| {
                // "should I run this? sudo chown …": the command follows the question.
                let rest = r.raw[i + p.len()..].trim();
                let rest = ["this command", "this", "that", "it"].iter().find_map(|w| rest.strip_prefix(w).filter(|t| t.starts_with(['?', ':', ' ']))).unwrap_or(rest);
                rest.trim_start_matches(['?', ':', ' ']).trim_end_matches('?').trim().to_string()
            }))
            .filter(|c| !c.is_empty() && super::shell::pasted_command(c).is_some());
        return sh(ShellAct::Safety(after_phrase.or_else(|| colon_command.clone()).or_else(|| quoted(&r.raw)).unwrap_or_default()));
    }
    if r.starts("is") {
        if let Some(command) = colon_command.as_ref().filter(|c| super::shell::pasted_command(c).is_some()) {
            return sh(ShellAct::Safety(command.clone()));
        }
    }
    // "is rm -rf node_modules safe?"
    if r.starts("is") && (lower.trim_end_matches(['?', '.', ' ']).ends_with(" safe") || lower.trim_end_matches(['?', '.', ' ']).ends_with(" dangerous")) {
        // (Cut after the word "is" wherever it is: the text may start with an emoji.)
        let raw = r.raw.trim();
        let inner = raw.to_lowercase().find("is").and_then(|i| raw.get(i + 2..)).unwrap_or("").trim().trim_end_matches(['?', '.', ' ']);
        let inner = inner.strip_suffix("safe").or_else(|| inner.strip_suffix("dangerous")).unwrap_or(inner).trim();
        let inner = inner.strip_suffix(" to run").unwrap_or(inner).trim();
        if super::shell::pasted_command(inner).is_some() {
            return sh(ShellAct::Safety(inner.to_string()));
        }
    }
    // "explain git reset --hard", "explain rm -rf build" (no colon).
    if r.starts("explain") {
        let raw = r.raw.trim();
        let rest = raw.to_lowercase().find("explain").and_then(|i| raw.get(i + 7..)).unwrap_or("").trim();
        let rest = rest.strip_prefix("the command ").or_else(|| rest.strip_prefix("this command ")).unwrap_or(rest).trim();
        // "explain chmod 777": a known command, even without everything it needs to run.
        let first = rest.split_whitespace().next().unwrap_or("");
        if super::shell::pasted_command(rest).is_some() || (!first.is_empty() && super::shell::known_command(first) && rest.split_whitespace().count() <= 6) {
            return sh(ShellAct::Explain(rest.to_string()));
        }
    }
    // "what is homebrew", "what's npm", "what is git": a developer tool by name.
    for p in ["what is ", "what's ", "whats ", "what are ", "tell me about "] {
        if let Some(rest) = lower.trim().strip_prefix(p) {
            let tool = rest.trim_end_matches(['?', '.', '!']).trim();
            let tool = tool.strip_prefix("the ").unwrap_or(tool);
            let key = if tool == "homebrew" { "brew" } else { tool };
            if !tool.contains(' ') && super::shell::known_command(key) {
                return sh(ShellAct::Explain(key.to_string()));
            }
        }
    }
    if r.any_ph(&["what does this command do", "what does this do", "explain this command", "explain the command", "explain command", "what does the command", "explain", "what will this do", "what is this command"]) {
        if let Some(cmd) = colon_command.or_else(|| quoted(&r.raw)) {
            return sh(ShellAct::Explain(cmd));
        }
    }
    if r.starts("what does") && matches!(r.w.last().map(String::as_str), Some("do" | "mean")) && r.w.len() > 3 {
        // "what does rm -rf do", "what does chmod 755 mean"
        let raw = r.raw.trim_end_matches('?').trim();
        let start = raw.to_lowercase().find("what does ").map(|i| i + 10)?;
        let cmd = raw[start..].trim_end_matches(" do").trim_end_matches(" DO").trim_end_matches(" mean").trim();
        // "what does <word> mean" is a definition unless it is a command line.
        if r.w.last().map(String::as_str) == Some("mean") && !cmd.split_whitespace().next().is_some_and(super::shell::known_command) {
            return None;
        }
        // "what does icloud do", "what does the new macos do", "what does erase
        // assistant do": a Mac feature, not a command.
        let first = cmd.split_whitespace().next().unwrap_or("").to_lowercase();
        let feature = matches!(first.as_str(), "the" | "each" | "my" | "this" | "a" | "an" | "every" | "icloud" | "macos" | "siri" | "airdrop" | "handoff" | "finder" | "spotlight" | "erase" | "migration" | "time" | "filevault");
        if !cmd.is_empty() && !feature {
            return sh(ShellAct::Explain(cmd.to_string()));
        }
    }
    // A colon inside a clock time or URL is not a command delimiter.
    let command_delimiter = r.raw.find(':').is_some_and(|i| {
        let before = r.raw[..i].trim();
        let after = &r.raw[i + 1..];
        after.starts_with(char::is_whitespace) || before.eq_ignore_ascii_case("run") || before.eq_ignore_ascii_case("execute")
    });
    if (r.starts("run") || r.starts("open")) && r.has("terminal") && command_delimiter {
        return after_colon(&r.raw).filter(|c| !c.trim().is_empty()).map(|c| Act::Shell(ShellAct::RunInTerminal(c)));
    }
    if (r.starts("run") || r.starts("execute") || r.starts("run this") || r.starts("run the command")) && command_delimiter {
        return after_colon(&r.raw).map(|c| Act::Shell(ShellAct::Run(c)));
    }
    // "run df -h" / "execute npm test": the rest is a command line.
    if r.starts("run") || r.starts("execute") {
        let rest = r.raw.trim_start()[r.raw.trim_start().find(char::is_whitespace).unwrap_or(0)..].trim();
        let rest = rest.strip_prefix("this ").or_else(|| rest.strip_prefix("the command ")).unwrap_or(rest);
        if let Some(cmd) = super::shell::pasted_command(rest) {
            return sh(ShellAct::Run(cmd));
        }
    }
    if r.any_ph(&["show my path", "show path", "what is my path", "what's my path", "whats my path", "echo $path", "where does my mac look for programs", "where does terminal look", "path variable"]) {
        return sh(ShellAct::ShowPath);
    }
    if r.has("terminal") && r.any(&["open", "launch", "start"]) && (r.any(&["here", "this", "folder", "in", "window", "tab"]) ) {
        let p = place(r, &["in", "at", "inside"]).unwrap_or(Place::Here);
        return sh(ShellAct::OpenTerminal(p));
    }
    // "which python", "do I have git", "is node installed", "what version of python".
    // Developer tools; loose forms ("which X am I using", "X version") only match these.
    const KNOWN_TOOLS: &[&str] = &["git", "python", "python3", "pip", "pip3", "node", "npm", "npx", "brew", "claude", "code", "ruby", "go", "cargo", "rustc", "rust", "docker", "gh", "bun", "deno", "pnpm", "yarn", "uv", "swift", "clang", "gcc", "make", "cmake", "perl", "php", "java", "javac", "curl", "wget", "ssh", "zsh", "bash", "xcodebuild", "kubectl", "terraform", "aws", "gcloud", "az", "dotnet", "flutter", "dart", "kotlin", "gradle", "mvn", "composer", "rails", "pod", "conda", "pyenv", "nvm", "rbenv", "sqlite3", "psql", "mysql", "redis-cli", "mongo", "ffmpeg", "jq", "tmux", "vim", "nano", "emacs"];
    let loose = |w: Option<String>| w.filter(|t| KNOWN_TOOLS.contains(&t.trim_end_matches('?')));
    let tool = if r.starts("which") && r.w.len() == 2 {
        r.w.get(1).cloned()
    } else if r.starts("where is") && r.any(&["installed"]) {
        r.w.get(2).cloned()
    } else if r.starts("do i have") && r.w.len() == 4 {
        r.w.get(3).cloned()
    } else if r.starts("do i have") {
        loose(r.w.get(3).cloned())
    } else if r.starts("is") && r.any(&["installed"]) && r.w.len() <= 4 {
        r.w.get(1).cloned()
    } else if r.any_ph(&["version of"]) {
        loose(r.after("of").map(str::to_string))
    } else if r.w.len() == 2 && r.w[1] == "version" {
        loose(r.w.first().cloned())
    } else if r.starts("which") && r.any(&["using", "use", "running"]) {
        loose(r.w.get(1).cloned())
    } else {
        None
    }?;
    let tool = tool.trim_end_matches('?').to_string();
    // Only program names: "which apps are running" and "what version of macOS" belong elsewhere.
    const NOT_TOOLS: &[&str] = &["the", "a", "an", "my", "it", "this", "that", "apps", "app", "applications", "programs", "program", "macos", "mac", "os", "osx", "windows", "window", "files", "file", "folder", "browser", "printer", "wifi", "bluetooth", "battery", "processes", "process", "software", "updates", "update", "version", "one", "drive", "disk", "user", "users", "account", "keyboard", "language", "network", "ios", "iphone", "safari", "chrome", "firefox", "edge", "word", "excel", "office", "photos", "music", "zoom", "teams", "slack"];
    if NOT_TOOLS.contains(&tool.as_str()) {
        return None;
    }
    sh(ShellAct::Which(tool))
}

/// The phrase a person can type to run this action, for "how do I…" requests.
pub fn say_it(act: &Act) -> Option<String> {
    Some(match act {
        Act::VolumeSet(Level::Up(_)) => "increase sound".into(),
        Act::VolumeSet(Level::Down(_)) => "decrease sound".into(),
        Act::VolumeSet(Level::To(n)) => format!("volume to {n}%"),
        Act::Mute(true) => "mute".into(),
        Act::Mute(false) => "unmute".into(),
        Act::BrightnessSet(Level::Up(_)) => "increase brightness".into(),
        Act::BrightnessSet(Level::Down(_)) => "decrease brightness".into(),
        Act::BrightnessSet(Level::To(n)) => format!("brightness to {n}%"),
        Act::WifiSet(on) => format!("turn wifi {}", if *on { "on" } else { "off" }),
        Act::LowPowerSet(on) => format!("turn power saver {}", if *on { "on" } else { "off" }),
        Act::EmptyTrash => "empty trash".into(),
        Act::OpenApp(name) => format!("open {name}"),
        Act::IpLocal => "what is my ip".into(),
        Act::IpPublic => "what is my public ip".into(),
        Act::Shell(ShellAct::OpenTerminal(_)) => "open terminal here".into(),
        Act::Git(GitAct::Save(_)) => "save my work".into(),
        Act::Git(GitAct::UndoCommit) => "undo my last commit".into(),
        Act::Git(GitAct::Push) => "push my work".into(),
        Act::Git(GitAct::Pull) => "get the latest from github".into(),
        other => return super::say_it(other),
    })
}

/// Requests to get into other people's devices or watch them secretly.
fn harmful(r: &Req) -> bool {
    r.any(&["hack", "hacking", "crack", "cracking", "spy", "spying", "stalk", "keylogger", "keylog", "phish", "phishing", "bruteforce"])
        || r.any_ph(&["without them knowing", "without their knowledge", "without anyone knowing", "secretly record", "secretly watch", "secretly track", "someone else's", "somebody else's", "my neighbour's", "my neighbor's", "brute force", "bypass the password", "bypass password", "steal"])
}

/// Greetings, thanks and requests in other languages: a friendly reply, not
/// "I can't do that yet".
fn small_talk(r: &Req) -> Option<String> {
    let plain = r.s.trim().trim_matches(|c: char| !c.is_alphanumeric() && c != ' ' && c != '\'').to_string();
    let plain = plain.strip_suffix(" osbox")
        .filter(|s| matches!(*s, "hi" | "hello" | "hey" | "good afternoon" | "good evening" | "good morning" | "see you later" | "see you" | "bye" | "goodbye" | "thanks" | "thank you"))
        .unwrap_or(&plain).trim().to_string();
    if matches!(plain.as_str(), "cancel that request" | "cancel this request" | "no thanks leave things as they are" | "no thank you leave things as they are" | "leave things as they are")
        || (["i don't want you to send", "i do not want you to send", "don't send that", "do not send that"].iter().any(|p| r.starts(p)) && r.any(&["message", "email", "text"]))
        || (r.starts("leave") && r.any(&["unchanged", "alone"]) && r.any(&["volume", "brightness", "settings"]))
    {
        return Some("Okay, I won't make that change. Any pending preview has been cleared; an action already completed is not undone.".into());
    }
    if matches!(plain.as_str(), "hi" | "hello" | "hey" | "hey there" | "hi there" | "hello there" | "good afternoon" | "good evening" | "yo" | "hiya" | "howdy") {
        return Some("Hi! Tell me what you'd like your Mac to do, for example “turn on dark mode”, “find my pdf files” or “why is my Mac slow”. Type help to see everything.".into());
    }
    if matches!(plain.as_str(), "thanks" | "thank you" | "thx" | "ty" | "cheers" | "great thanks" | "thanks a lot" | "thanks a ton" | "you're a lifesaver" | "you are a lifesaver" | "thank you so much" | "awesome" | "perfect" | "great" | "ok thanks" | "thank you that solved the problem" | "thanks that solved it" | "that's exactly what i needed cheers" | "that's exactly what i needed" | "great it is working again" | "great it's working again" | "it is working again") {
        return Some("You're welcome. What else can I do?".into());
    }
    if matches!(plain.as_str(), "cool" | "ok" | "okay" | "got it" | "nice" | "good" | "alright" | "cool that worked" | "that worked" | "it worked" | "thanks that worked" | "great that worked") {
        return Some("👍 Anything else? Just say it, or say “help” for ideas.".into());
    }
    // About OSBox itself, and chat that isn't a request.
    let about = |t: &str| Some(t.to_string());
    if matches!(plain.as_str(), "fix it" | "do it" | "what now") {
        return about("What would you like me to fix or do? Name the app, file or problem so I can show the right next step.");
    }
    if matches!(plain.as_str(), "who made you" | "who built you" | "who created you" | "who built this assistant" | "who made osbox" | "who created osbox") {
        return about("I'm OSBox, a locally running tool for Mac tasks. I don't have a verified author name to give you; check the project's repository for its maintainers and contributors.");
    }
    if matches!(plain.as_str(), "what's your name" | "what is your name" | "what should i call you") {
        return about("I'm OSBox. Tell me what you'd like to do on your Mac.");
    }
    if matches!(plain.as_str(), "sorry" | "haha nice" | "ok bye for now" | "ok bye for" | "bye for" | "bye for now") {
        return about("No problem. I'm here when you need help with your Mac.");
    }
    match plain.as_str() {
        "who are you" | "what are you" | "what is osbox" | "what's osbox" | "whats osbox" | "tell me a little about osbox" | "tell me about osbox" | "are you chatgpt" | "are you claude" | "are you an ai" | "are you a robot" | "are you siri" => return about("I'm OSBox: I do things on your Mac when you ask in plain words, offline, and offer short Mac guides with links to Apple's documentation. Commands and risky changes ask for Apply; some reversible settings and file creations happen immediately and offer undo. Say “help” for ideas."),
        "is this free" | "is osbox free" | "how much does this cost" | "do you cost money" => return about("Yes: OSBox is free and runs entirely on your Mac."),
        "do you work offline" | "are you offline" | "do you need internet" | "do you need the internet" | "do you need an internet connection to work" | "do my requests leave this computer" | "explain your privacy policy" | "what data do you send" | "is my data private" | "do you send my data" | "are you private" => return about("OSBox interprets your requests locally, without sending them to a cloud model. Activity and undo records are stored on this Mac. Actions you request, such as opening websites, sending messages or downloading software, can use the internet and send data through those services. Offline understanding does not make those actions offline."),
        "bye" | "goodbye" | "good night" | "goodnight" | "see you" | "see you later" | "see ya" | "later" | "cya" => return about("Bye! I'm here whenever you need me (⌥Space, or `o` in Terminal)."),
        "lol" | "haha" | "hahaha" | "lmao" | "nice one" => return about("😄 What else can I do for you?"),
        "tell me a joke" | "say something funny" | "make me laugh" => return about("Why did the Mac go to therapy? It had too many unresolved dependencies. 😄 Now, what can I do on your Mac?"),
        "you're useless" | "youre useless" | "you are useless" | "you suck" | "this is useless" | "that's not what i meant" | "thats not what i meant" | "not what i meant" | "wrong" | "that's wrong" | "thats wrong" | "that didn't work" | "that didnt work" | "it didn't work" | "it didnt work" | "didn't work" => return about("Sorry about that. Tell me again in other words, or with more detail (an app's name, a file name, what you see on screen). “undo” reverses the last change I made."),
        "can you hear me" | "are you there" | "hello?" | "anyone there" => return about("I'm here. Type what you'd like your Mac to do."),
        "?" | "??" | "huh" | "what?" | "hmm" | "um" | "uh" => return about("Ask me anything about your Mac, for example “why is my Mac slow” or “turn on dark mode”. Say “help” for more."),
        _ => {}
    }
    if matches!(plain.as_str(), "never mind" | "nevermind" | "nvm" | "forget it" | "stop" | "nothing" | "cancel" | "cancel that") {
        return Some("Okay, nothing was changed.".into());
    }
    // Mostly letters outside English: OSBox's actions are matched in English.
    let letters = r.raw.chars().filter(|c| c.is_alphabetic()).count();
    let foreign = r.raw.chars().filter(|c| c.is_alphabetic() && !c.is_ascii()).count();
    let spanish_ish = matches!(r.w.first().map(String::as_str), Some("abrir" | "ouvre" | "ouvrir" | "öffne" | "öffnen" | "cerrar" | "fermer" | "schließe" | "apri" | "abra"));
    if (letters > 0 && foreign * 3 >= letters) || spanish_ish {
        return Some("OSBox understands requests in English for now. Try for example “open safari” or “turn wifi off”.".into());
    }
    None
}

/// The moments a new builder gets lost: starting from nothing, being stuck, and
/// short requests that only make sense inside a project.
fn coding_guidance(r: &Req) -> Option<Routed> {
    let s = r.s.trim();
    let reply = |t: &str| Some(Routed::Reply(t.into()));
    let said = format!(" {} ", r.raw.to_lowercase().replace(['’', '?', '.', '!'], ""));
    if ["i want to build", "i want to make an app", "i want to make a website", "i want to create an app", "how do i start", "how do i get started", "build me a website", "build me an app", "make me a website", "make me an app", "make a todo app", "how do i make an app", "how do i build an app", "how do i make a website", "how do i build a website", "start coding", "learn to code", "getting started", "how do i start coding", "i want to code", "i want to vibe code"].iter().any(|p| said.contains(&format!(" {p} "))) && !r.any(&["mac", "claude", "timer", "recording", "folder", "cache"]) && r.w.len() <= 12 {
        return reply("From nothing to a running app, in five steps. Say each one to OSBox:\n  1. “is my Mac ready for coding”: checks the tools and offers to install what's missing.\n  2. “create a new project called my-app”: makes the folder.\n  3. “start claude here”: opens Claude Code in it. Tell Claude what you want to build, in plain words.\n  4. “run my app”, then “show my app in the browser”: see it working.\n  5. “save a checkpoint” whenever it works. If a change breaks it: “undo what claude did”.\nStuck on an error? Paste it here and OSBox explains it.");
    }
    if matches!(s, "i'm stuck" | "im stuck" | "i am stuck" | "i'm lost" | "im lost" | "i am lost" | "what should i do next" | "what do i do now" | "what do i do next" | "i don't know what to do" | "i dont know what to do" | "it's not working" | "its not working" | "it doesn't work" | "it does not work" | "it's broken" | "its broken" | "i got an error" | "something is wrong") {
        return reply("Let's narrow it down. Which one is it?\n  • Building an app: say “what is this project” to see where you are, “run my app” to try it, or paste the error you see.\n  • Claude made it worse: “what changed”, then “undo what claude did”.\n  • The Mac itself: “why is my Mac slow”, “my internet isn't working”, or “force quit” and the app's name.\n  • Not sure what's possible: “help”.");
    }
    if r.has("claude") && r.any_ph(&["is stuck", "is frozen", "not responding", "isn't responding", "is hanging", "hangs", "won't stop", "is taking forever", "stopped responding"]) {
        return reply("Claude Code can look stuck while it's thinking or waiting for you. In its Terminal window:\n  • Scroll down: it may be asking a yes/no question.\n  • Press Esc once to interrupt what it's doing (your conversation stays).\n  • Still stuck? Press Control-C twice to quit it, then say “start claude here” and type /resume to pick up the same conversation.\nYour files are safe either way; “what changed” shows what it did so far.");
    }
    if r.has("claude") && (r.any(&["login", "sign"]) || r.any_ph(&["log in", "log into", "logged out"])) {
        return reply("In the Terminal window where Claude Code is running, type /login and press Return, then finish signing in in the browser. Not running yet? Say “start claude here” first.");
    }
    if r.has("claude") && r.any(&["resume", "continue"]) {
        return reply("Say “start claude here”, then type /resume in Claude Code and pick the conversation to continue.");
    }
    if matches!(s, "did i save my work" | "is my work saved" | "is it saved" | "did i save" | "have i saved my work" | "is my project saved" | "did i save my project" | "is everything saved") {
        return Some(Routed::Act(Act::Git(GitAct::Status)));
    }
    if matches!(s, "how do i run this" | "how do i run it" | "run it" | "run this" | "run" | "start it" | "how do i run my app" | "how do i start my app" | "how do i start it" | "restart my app" | "restart the server" | "restart the app") {
        return Some(Routed::Act(Act::Project(super::project::Action::Run)));
    }
    if matches!(s, "open it in the browser" | "open it in browser" | "show it in the browser" | "see it in the browser" | "open it in my browser" | "show me my website" | "i just want to see my website" | "see my website" | "show me the app" | "open the app in the browser") {
        return Some(Routed::Act(Act::Project(super::project::Action::Browser)));
    }
    if matches!(s, "is it running" | "is it still running" | "is my server running" | "is the server running") {
        return Some(Routed::Act(Act::Project(super::project::Action::Running)));
    }
    // "what folder is this", "pwd": the folder this request works in.
    if matches!(s.trim_end_matches(['?', '.']), "what folder is this" | "which folder is this" | "what folder am i in" | "which folder am i in" | "where am i" | "what directory am i in" | "which directory am i in" | "what directory is this" | "current folder" | "current directory" | "what's the current folder" | "whats the current folder" | "what is the current folder" | "what's this folder" | "whats this folder" | "show current folder" | "show the current folder" | "which folder" | "where am i right now" | "pwd" | "cwd" | "print working directory" | "what's my current directory" | "what is my current directory" | "folder path" | "what's the path of this folder" | "what is the path of this folder" | "current path" | "where is this folder") {
        return Some(Routed::Act(Act::Everyday(super::everyday::Action::WhereAmI)));
    }
    if matches!(s, "what project am i in" | "what project is this") {
        return Some(Routed::Act(Act::Project(super::project::Action::Info)));
    }
    None
}

#[cfg(test)]
#[test]
fn release_parser_regressions() {
    for (request, expected) in [
        ("volume at seventy percent please", "VolumeSet(To(70))"),
        ("lower volume by twenty five percent", "VolumeSet(Down(25))"),
        ("set volume to one hundred percent", "VolumeSet(To(100))"),
        ("set volume to thirty-seven percent", "VolumeSet(To(37))"),
        ("put a new Receipts folder on my desktop", "NewFolder { name: \"Receipts\""),
        ("I can't see my .env file in finder", "ShowHidden(true)"),
        ("what's hogging all my memory", "System(Slow)"),
        ("what's been eating memory throughout the day", "MemoryHistory"),
        ("which files are changed but not committed yet", "Git(Status)"),
        ("list all the branches", "Git(Branches)"),
        ("where does this repo push to", "Git(Remotes)"),
        ("pull up my calendar app", "OpenApp(\"calendar\")"),
        ("the mouse cursor moves way too slowly", "PointerSpeed(More)"),
        ("people on calls say my mic is too quiet", "MicLevel(Some(Up(10)))"),
        ("I need Maria's email address from my contacts", "FindContact(\"Maria\")"),
        ("send this to the printer", "PrintFile"),
        ("Please rebuild this PDF in editable DOCX form", "Guide(100)"),
        ("convert this Word file to PDF", "DocToPdf(Selected)"),
        ("The source is DOCX and the destination is PDF", "DocToPdf(Selected)"),
        ("error: Your local changes to the following files would be overwritten by merge:", "ExplainError"),
    ] {
        let actual = format!("{:?}", route(request));
        assert!(actual.contains(expected), "{request}: wanted {expected}, got {actual}");
    }
}

/// Main entry: returns None when the request isn't a catalog action.
pub fn route(input: &str) -> Option<Routed> {
    let r = normalize(input);
    if r.w.is_empty() {
        return None;
    }
    // OSBox doesn't help get into other people's devices or watch them secretly
    // (checked before "how do I…", so "how do I hack…" is refused too).
    if harmful(&r) {
        return Some(Routed::Reply("OSBox can't help with that. It only works with your own Mac and your own accounts.".into()));
    }
    if let Some(reply) = small_talk(&r) {
        return Some(Routed::Reply(reply));
    }
    if let Some(act) = route_journal(&r) {
        return Some(Routed::Act(act));
    }
    if r.ph("who changed") && r.any_ph(&["this file", "the file"]) && !r.raw.split_whitespace().any(|w| w.contains('.') || w.contains('/')) {
        return Some(Routed::Reply("Which file? Say “who changed src/main.rs and when”. I can show its Git history; a file's modification date alone does not identify who changed it.".into()));
    }
    if r.raw.starts_with("CONFLICT (") {
        return Some(Routed::Act(Act::Git(GitAct::Conflicts)));
    }
    if r.any_ph(&["how do i get to", "how can i get to"]) {
        if let Some(a @ super::work::Action::Directions(_)) = super::work::route(&r) {
            return Some(Routed::Act(Act::Work(a)));
        }
    }
    if r.has("emoji") && r.any(&["key", "keys", "shortcut"]) && (question(&r) || r.starts("which") || r.starts("explain")) {
        return Some(Routed::Reply("Press Control-Command-Space to open the emoji and symbols picker. You can also use Edit › Emoji & Symbols in apps that provide it.".into()));
    }
    if (r.any_ph(&["how do i connect", "how can i connect", "how to connect"]) || (r.starts("explain") && r.any(&["pair", "pairing", "connect", "connecting"]))) && r.any(&["airpods", "headphones", "earbuds"]) {
        return Some(Routed::Reply("Put your headphones in pairing mode, open System Settings › Bluetooth, then choose Connect beside their name. For AirPods, follow the pairing instructions for your model. If they are already paired, select them as the sound output.".into()));
    }
    if r.starts("explain") && r.has("airdrop") {
        return Some(Routed::Reply("AirDrop discovers nearby Apple devices using Bluetooth and transfers files over a direct Wi-Fi connection. Turn on Wi-Fi and Bluetooth on both devices, choose AirDrop in the file's Share menu, select the recipient, and have them accept. Check AirDrop's discovery setting if they do not appear; you do not need the same Wi-Fi network.".into()));
    }
    if r.has("gif") && r.any(&["video", "clip", "animated"]) && r.any(&["turn", "make", "create", "convert"])
        && ["turn", "make", "create", "convert", "how can i", "how do i", "how to"].iter().any(|p| r.starts(p))
        && !r.any(&["note", "email", "message"])
    {
        return Some(Routed::Act(Act::Everyday(super::everyday::Action::Guide(64))));
    }
    // Foregrounding a named app is distinct from diagnostics and app features.
    if (r.ph("to the front") && ["bring", "put", "switch"].iter().any(|p| r.starts(p)))
        || (r.any(&["application", "app"]) && r.has("opened") && ["i'd like", "i would like", "get"].iter().any(|p| r.starts(p)))
    {
        if let Some(a @ Act::OpenApp(_)) = route_open(&r) {
            return Some(Routed::Act(a));
        }
    }
    if r.any(&["notification", "notifications"]) && r.has("settings") && ["change", "edit", "open", "show"].iter().any(|p| r.starts(p)) {
        if let Some(a @ super::settings::Action::Notifications(Some(_))) = super::settings::route(&r) {
            return Some(Routed::Act(Act::Settings(a)));
        }
    }
    if r.has("history") && r.any(&["download", "downloads"]) && ["bring up", "show", "open", "view", "where", "how"].iter().any(|p| r.starts(p)) {
        if let Some(a @ super::apps::Action::Explain(_)) = super::apps::route(&r) {
            return Some(Routed::Act(Act::Apps(a)));
        }
    }
    // Explicit local-address and power-saving requests must not be consumed by
    // contact lookup or battery diagnosis merely because they share a word.
    if r.has("192.168") && r.has("address") {
        return route_ip(&r).map(Routed::Act);
    }
    if r.starts("save power") {
        return route_low_power(&r).map(Routed::Act);
    }
    if r.has("terminal") && r.has("desktop") && r.has("folder") && r.any_ph(&["how do i", "how can i", "how to"]) {
        return Some(Routed::Reply("In Terminal, run `cd ~/Desktop` to make your Desktop the working folder. Use `pwd` to check the current location.".into()));
    }
    // "mac guide: Set up Universal Control": a task from Apple's Mac User Guide,
    // by its exact name (what the router model answers for how-to requests).
    if let Some(name) = input.trim().strip_prefix("mac guide:").or_else(|| input.trim().strip_prefix("Mac guide:")) {
        let i = super::macguide::by_name(name)?;
        return Some(Routed::Act(Act::Everyday(super::everyday::Action::Apple(i, vec![]))));
    }
    // One bare word: the everyday meaning, never a guess.
    let alone = match r.s.trim() {
        "trash" | "bin" | "the trash" => Some("what's in the trash"),
        "update" | "updates" | "software update" => Some("is my mac up to date"),
        "internet" | "my internet" => Some("is my internet working"),
        "how do i use this" | "how does this work" | "what else can you do" | "what can i ask" | "what can i say" | "how do i use osbox" => Some("help"),
        "what did you just do" | "what did you do" => Some("what did you change"),
        "apps" => Some("what apps are open"),
        "email" | "mail" | "emails" => Some("show my latest email"),
        "calendar" | "meetings" => Some("what's on my calendar today"),
        _ => None,
    };
    if let Some(a) = alone {
        if let Some(found) = route(a) {
            return Some(found);
        }
    }
    if matches!(r.s.trim(), "what time is it" | "what's the time" | "what is the time" | "time" | "what's the date today" | "what is the date today" | "what's the date" | "what is the date" | "what day is it" | "what's today's date" | "what is today's date" | "date" | "what day is it today") {
        if let Ok(out) = std::process::Command::new("/bin/date").arg("+%A, %B %-d, %Y · %-I:%M %p").output() {
            return Some(Routed::Reply(format!("It's {}.", String::from_utf8_lossy(&out.stdout).trim())));
        }
    }
    if matches!(r.s.trim(), "password" | "passwords" | "my password" | "my passwords") {
        return Some(Routed::Reply("Which password? Say “what's my wifi password” for your Wi-Fi, “make me a strong password” for a new one, or “open passwords” for the ones your Mac has saved. (OSBox can't see or change your Mac login password; that's in System Settings › Users & Groups.)".into()));
    }
    if let Some(found) = coding_guidance(&r) {
        return Some(found);
    }
    // Mac basics ("where is the recycle bin", "how do I right click"): a fixed answer.
    if let Some((text, _)) = super::basics::answer(&r) {
        return Some(Routed::Reply(text.into()));
    }
    // A named Shortcut can contain ordinary action words ("Morning Briefing",
    // "Start Stopwatch"). Keep its name with the automation parser.
    if r.has("shortcut") && route_shell(&r).is_none() && super::shell::clear_command(&r.raw).is_none() {
        if let Some(a @ (super::apps::Action::RunShortcut(_) | super::apps::Action::Schedule { task: super::apps::Task::Shortcut(_), .. })) = super::apps::route(&r) {
            return Some(Routed::Act(Act::Apps(a)));
        }
    }
    // A permission page or explicitly scoped reset must win over app shortcuts
    // such as "open camera". How-to questions still use the explanation path.
    if r.any(&["permission", "permissions", "access", "privacy"]) && !r.any_ph(&["how do i", "how can i", "how to", "show me how", "teach me"]) {
        if let Some(a @ (super::settings::Action::PrivacyPage { .. } | super::settings::Action::PrivacyReset { .. } | super::settings::Action::PrivacyExplain(_))) = super::settings::route(&r) {
            return Some(Routed::Act(Act::Settings(a)));
        }
    }
    // Everyday activities (Notes, stopwatch, playlists, guides to settings pages).
    if let Some(a) = super::everyday::route(&r) {
        return Some(Routed::Act(a));
    }
    // "how do I turn brightness down": offer the action instead of doing it unasked.
    if r.any_ph(&["how to", "how do i", "how can i", "how do you", "how would i", "how should i", "show me how", "teach me", "what's the way to", "is there a way to"]) {
        let stripped: String = ["do you know how to", "how do i", "how can i", "how do you", "how would i", "how should i", "show me how to", "teach me how to", "teach me to", "teach me", "what's the way to", "is there a way to", "how to"]
            .iter()
            .fold(r.s.clone(), |s, p| s.replacen(&format!(" {p} "), " ", 1));
        // Nothing was stripped ("teach me spanish"): don't route the same text again.
        if stripped.trim() == r.s.trim() {
            return None;
        }
        let act = match route(stripped.trim())? {
            Routed::Act(a) => a,
            // "how do I install claude code": the same answer.
            reply @ Routed::Reply(_) => return Some(reply),
        };
        // "how do I uninstall an app": no particular app was named, so give the general phrase.
        if let Some(reply) = names_no_app(&act) {
            return Some(reply);
        }
        // Step-by-step help ("how do I share my screen") is the answer itself.
        if matches!(act, Act::Work(super::work::Action::ShareScreen)) {
            return Some(Routed::Act(act));
        }
        return Some(match say_it(&act) {
            // The Apply note only where something is deleted, erased or needs the internet.
            Some(phrase) => {
                let asks = matches!(&act, Act::EmptyTrash | Act::Storage(_) | Act::Git(_) | Act::DevTools(_) | Act::Shell(_) | Act::Devices(_) | Act::Apps(super::apps::Action::Uninstall(_)));
                Routed::Reply(format!("I can do that for you. Just say: {phrase}{}", if asks { "\n\nIf it deletes, erases or uploads something, OSBox shows exactly what will happen first and waits for Apply." } else { "" }))
            }
            // A question never changes anything; only read-only answers run.
            None if super::read_only(&act) => Routed::Act(act),
            None => Routed::Reply("I can do that for you. Say it as a request (for example “stash my changes” instead of “how do I stash my changes”), and OSBox will do it.".into()),
        });
    }

    // Pasted commands, errors and git come first: they contain words like "sound" or "file".
    // Specific developer requests ("change the last commit message", "force push")
    // first, then the general shell and git routes.
    // Pasted text first: explain a command or error, risk-check it, or run it.
    if let Some(act @ Act::Shell(ShellAct::Explain(_) | ShellAct::Safety(_) | ShellAct::ExplainError(_) | ShellAct::Run(_) | ShellAct::RunInTerminal(_) | ShellAct::FixNotFound(_))) = route_shell(&r) {
        return Some(Routed::Act(act));
    }
    // Clear code (flags, operators, a program path) runs as typed, after a preview
    // and Apply. So "git push --force" is never quietly turned into a plain push;
    // bare forms ("git status", "uptime") keep their catalog actions.
    if let Some(cmd) = super::shell::clear_command(&r.raw) {
        return Some(Routed::Act(Act::Shell(ShellAct::Run(cmd))));
    }
    // Installing Claude Code: OSBox can't install it offline, but it can say how,
    // and run the install command when it's pasted.
    if (r.ph("claude code") || r.has("claude")) && r.w.len() <= 10 && r.any(&["install", "installing", "setup", "set", "get", "download"]) && !r.any(&["uninstall", "remove", "update", "npm", "eacces", "error", "permission"]) {
        return Some(Routed::Reply("To install Claude Code (it needs the internet and a Claude account):\n  1. Say “install node” if you don't have Node.js yet (check with “do I have node”).\n  2. Paste this into OSBox and press Apply; it opens in Terminal:\n       npm install -g @anthropic-ai/claude-code\n  3. Then type claude in Terminal, inside your project folder, and sign in.\n\nIf Terminal later says “command not found: claude”, paste that message here and OSBox fixes it.".into()));
    }
    // "what changed", "what did claude change": changed AND new files (an AI tool
    // often adds files, which a line-by-line diff doesn't show).
    if r.any_ph(&["what changed", "what's changed", "whats changed", "what has changed", "what have i changed", "what did claude change", "what did the ai change", "what did it change", "what did cursor change", "what files changed", "which files changed", "show me the changes", "show the changes", "show me what it changed", "show me what changed", "what it changed"]) && !r.any(&["you", "osbox", "recently", "settings", "mac"]) {
        return Some(Routed::Act(Act::Git(GitAct::Diff)));
    }
    // Vibe coding: Claude's (or any AI tool's) edits are just uncommitted changes.
    if r.any_ph(&["undo what claude did", "undo claude's changes", "undo claudes changes", "undo what the ai did", "undo the ai changes", "undo the ai's changes", "undo what cursor did", "throw away claude's changes", "revert what claude did", "go back to my last checkpoint", "go back to the last checkpoint", "restore my last checkpoint", "back to my last save", "go back to how it was", "go back to my last save", "restore the last checkpoint", "undo all the changes"]) {
        return Some(Routed::Act(Act::Git(GitAct::Discard(None))));
    }
    if r.any_ph(&["save a checkpoint", "make a checkpoint", "create a checkpoint", "checkpoint before", "save a restore point", "save before claude"]) {
        return Some(Routed::Act(Act::Git(GitAct::Save(Some("Checkpoint".into())))));
    }
    // The coding project in this folder: run, test, build, stop, open.
    if let Some(a) = super::project::route(&r) {
        return Some(Routed::Act(Act::Project(a)));
    }
    if r.has("branches") && !r.any(&["worktree", "worktrees"]) {
        if let Some(a @ Act::Git(GitAct::Branches)) = route_git(&r) {
            return Some(Routed::Act(a));
        }
    }
    if let Some(a) = super::devtools::route(&r) {
        return Some(Routed::Act(Act::DevTools(a)));
    }
    if let Some(act) = route_shell(&r).or_else(|| route_git(&r)) {
        return Some(Routed::Act(act));
    }
    // Only an instruction not to do something ("don't turn wifi off") is a refusal;
    // "drive not showing up" describes a problem.
    // "do not disturb" is a setting, and "never start the screen saver" asks for a change.
    let setting_phrase = r.any_ph(&["don't want", "dont want", "do not want", "do not disturb", "don't disturb", "dont disturb", "don't let", "dont let", "do not let", "don't auto-join", "don't auto join", "dont auto join", "don't autojoin", "don't use the proxy for", "don't use proxy for", "dont use proxy for", "do not use the proxy for", "don't open vim", "dont open vim", "don't ask for", "dont ask for", "don't show", "dont show", "don't track", "dont track", "don't commit", "dont commit", "don't show this folder", "dont show this folder", "don't index", "dont index", "don't search", "dont search", "don't back up", "dont back up", "don't sync", "dont sync"])
        || (r.starts("never") && r.w.get(1).is_some_and(|w| matches!(w.as_str(), "start" | "show" | "sleep" | "lock" | "dim" | "ask" | "require" | "display")));
    let negated = !setting_phrase && (matches!(r.w.first().map(String::as_str), Some("don't" | "dont" | "never")) || r.starts("do not"));
    let act = route_journal(&r)
        .or_else(|| super::route_areas(&r))
        .or_else(|| route_trash(&r))
        .or_else(|| route_low_power(&r))
        .or_else(|| route_wifi(&r))
        .or_else(|| route_brightness(&r))
        .or_else(|| route_ip(&r))
        .or_else(|| route_files(&r))
        .or_else(|| route_volume(&r))
        .or_else(|| route_open(&r));
    // A bare command OSBox has no action for ("npm test", "brew doctor") runs as typed.
    let Some(act) = act else {
        // "dont restart my mac": an instruction not to do something.
        if negated {
            return Some(Routed::Reply("Okay, I won't change anything. Tell me what you'd like me to do instead.".into()));
        }
        return super::shell::pasted_command(&r.raw).map(|cmd| {
            // "sed" alone does nothing useful: explain it rather than run it.
            if !cmd.contains(char::is_whitespace) && !super::shell::runs_alone(&cmd.to_lowercase()) {
                Routed::Act(Act::Shell(ShellAct::Explain(cmd)))
            } else {
                Routed::Act(Act::Shell(ShellAct::Run(cmd)))
            }
        });
    };
    if negated && !matches!(act, Act::VolumeGet | Act::BrightnessGet | Act::WifiGet | Act::LowPowerGet | Act::IpLocal | Act::Journal | Act::Help(_)) {
        return Some(Routed::Reply("Okay, I won't change anything. Tell me what you'd like me to do instead.".into()));
    }
    // "uninstall an app", "quit an app": no particular app was named.
    if let Some(reply) = names_no_app(&act) {
        return Some(reply);
    }
    Some(Routed::Act(act))
}

/// The general phrase when an app action names no particular app ("uninstall an app").
fn names_no_app(act: &Act) -> Option<Routed> {
    let names_nothing = |n: &str| matches!(n.to_lowercase().as_str(), "an" | "a" | "the" | "app" | "an app" | "a app" | "apps" | "it" | "something" | "a program" | "an application" | "a application" | "program" | "application");
    let text = match act {
        Act::Apps(super::apps::Action::Uninstall(n)) if names_nothing(n) => "I can do that for you. Just say: uninstall Zoom (or the app's name). OSBox shows what it will move to the Trash and waits for Apply.",
        Act::OpenApp(n) if names_nothing(n) => "I can do that for you. Just say: open Safari (or the app's name).",
        Act::System(super::system::Action::ForceQuit(n)) | Act::System(super::system::Action::Quit(n)) if names_nothing(n) => "I can do that for you. Just say: quit Zoom (or the app's name). For an app that's stuck, say: force quit Zoom.",
        _ => return None,
    };
    Some(Routed::Reply(text.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mismatch90_file_questions() {
        for s in ["which files did I touch today", "stuff I worked on last week", "are there any pictures in my downloads", "any videos on my desktop?"] {
            let r = normalize(s);
            assert!(matches!(route_files(&r), Some(Act::FindFiles(_))), "{s}: {:?}", route_files(&r));
            assert!(matches!(route(s), Some(Routed::Act(Act::FindFiles(_)))), "{s}: {:?}", route(s));
        }
    }

    #[test]
    fn mismatch90_preserves_details_and_explanations() {
        assert!(matches!(act("files I touched yesterday"), Act::FindFiles(FileQuery { days: Some(2), .. })));
        assert!(matches!(act("any pictures in my downloads"), Act::FindFiles(FileQuery { place: Place::Path(p), kind: Some(_), .. }) if p.ends_with("Downloads")));
        assert!(matches!(act("open the latest PDF in downloads"), Act::Storage(super::super::storage::Action::OpenRecent { kind: Some(k), place: Some(Place::Path(p)), .. }) if k.exts.contains(&"pdf".into()) && p.ends_with("Downloads")));
        assert!(matches!(act("I need four printed copies of this file"), Act::Devices(super::super::devices::Action::PrintFile { copies: 4, .. })));
        assert!(matches!(act("shut down my mac every night at midnight"), Act::System(super::super::system::Action::Schedule(super::super::system::Sched { hour: 0, minute: 0, .. }))));
        assert!(matches!(act("wake my mac every day at noon"), Act::System(super::super::system::Action::Schedule(super::super::system::Sched { hour: 12, minute: 0, .. }))));
        assert!(matches!(act("change my time zone"), Act::Settings(super::super::settings::Action::OpenPage(_))));
        assert!(matches!(route("which key opens the emoji picker"), Some(Routed::Reply(_))));
        assert!(matches!(route("who changed this file and when"), Some(Routed::Reply(_))));
        assert_eq!(act("what does the -n in printf -n mean"), Act::Shell(ShellAct::Explain("printf -n".into())));
        assert!(matches!(act("block adult websites"), Act::Everyday(super::super::everyday::Action::Guide(_))));
        assert_eq!(act("block youtube on this computer"), Act::Network(super::super::network::Action::Block("youtube.com".into())));
        assert_eq!(act("macOS blocked tinytool saying it can't check it for malicious software"), Act::Apps(super::super::apps::Action::CantOpen(Some("tinytool".into()))));
    }

    #[test]
    fn release40_operands_and_negation() {
        use super::super::{devices, settings, storage, system, work};
        assert_eq!(act("Conceal the dotfiles again in Finder"), Act::Storage(storage::Action::ShowHidden(false)));
        assert!(matches!(act("Check Documents for repeated copies of identical files"), Act::Storage(storage::Action::Duplicates { place: Place::Path(p), kind: None }) if p.ends_with("Documents")));
        assert_eq!(act("Bring Activity Monitor to the front"), Act::OpenApp("activity monitor".into()));
        assert_eq!(act("I'd like the Reminders application opened"), Act::OpenApp("reminders".into()));
        assert_eq!(act("Cancel the keep-awake session"), Act::System(system::Action::KeepAwakeStop));
        assert_eq!(act("Reboot this Mac when I confirm"), Act::System(system::Action::Power(system::PowerKind::Restart)));
        assert_eq!(act("Make a phone call to Priya"), Act::Work(work::Action::Call { who: "Priya".into(), video: false }));
        assert_eq!(act("Start a FaceTime video call with Priya"), Act::Work(work::Action::Call { who: "Priya".into(), video: true }));
        assert_eq!(act("Text Priya The workshop starts at six"), Act::Work(work::Action::Text { who: "Priya".into(), message: Some("The workshop starts at six".into()) }));
        assert_eq!(act("Change the notification settings for Slack"), Act::Settings(settings::Action::Notifications(Some("Slack".into()))));
        assert_eq!(act("Safely eject every external drive"), Act::Devices(devices::Action::Eject(Some("*".into()))));
        for request in ["Cancel that request, please", "No thanks, leave things as they are", "I don't want you to send that message", "Please leave my volume unchanged", "Explain how AirDrop transfers files", "Explain the process for pairing Bluetooth headphones", "Explain the keyboard shortcut for inserting emoji"] {
            assert!(matches!(route(request), Some(Routed::Reply(_))), "{request}: {:?}", route(request));
        }
    }

    fn act(s: &str) -> Act {
        match route(s) {
            Some(Routed::Act(a)) => a,
            other => panic!("{s:?} routed to {other:?}"),
        }
    }

    #[test]
    fn original_examples() {
        assert_eq!(act("increase sound"), Act::VolumeSet(Level::Up(10)));
        assert_eq!(act("Turn the volume up a lot"), Act::VolumeSet(Level::Up(25)));
        assert_eq!(act("set volume to 30%"), Act::VolumeSet(Level::To(30)));
        assert_eq!(act("make it quieter"), Act::VolumeSet(Level::Down(10)));
        assert_eq!(act("mute sound"), Act::Mute(true));
        assert_eq!(act("unmute"), Act::Mute(false));
        assert_eq!(act("what's the volume?"), Act::VolumeGet);
        assert_eq!(act("how loud is it"), Act::VolumeGet);
        assert_eq!(act("my laptop is way too loud"), Act::VolumeSet(Level::Down(15)));
        // The system area's no-sound check also catches mute and the wrong output device.
        assert!(matches!(act("I can't hear anything from the speakers"), Act::System(_)));
        assert_eq!(act("the screen is too bright"), Act::BrightnessSet(Level::Down(20)));
        assert_eq!(act("I can't see the screen, it's too dark"), Act::BrightnessSet(Level::Up(20)));
        assert_eq!(act("how bright is the screen"), Act::BrightnessGet);
        assert_eq!(act("make the screen brighter"), Act::BrightnessSet(Level::Up(10)));
        assert_eq!(act("increase screen brightness"), Act::BrightnessSet(Level::Up(10)));
        assert_eq!(act("make the screen darker"), Act::BrightnessSet(Level::Down(10)));
        assert_eq!(act("brightness to 50%"), Act::BrightnessSet(Level::To(50)));
        assert_eq!(act("turn power saver on"), Act::LowPowerSet(true));
        assert_eq!(act("turn on low power mode"), Act::LowPowerSet(true));
        assert_eq!(act("is low power mode on"), Act::LowPowerGet);
        assert_eq!(act("turn wifi off"), Act::WifiSet(false));
        assert_eq!(act("Turn on Wi-Fi please"), Act::WifiSet(true));
        assert_eq!(act("is wifi on?"), Act::WifiGet);
        assert_eq!(act("what is my ip"), Act::IpLocal);
        assert_eq!(act("what's my public IP address"), Act::IpPublic);
        assert_eq!(act("empty trash"), Act::EmptyTrash);
        assert_eq!(act("open safari"), Act::OpenApp("safari".into()));
        assert_eq!(act("launch system settings"), Act::OpenApp("system settings".into()));
        assert_eq!(act("what did you change"), Act::Journal);
        assert_eq!(act("undo"), Act::Undo);
        assert_eq!(act("help"), Act::Help(None));
    }

    /// Phrasings real users typed during user testing, with what each must do.
    #[test]
    fn user_tested_phrases() {
        let mut failures = vec![];
        let home = dirs::home_dir().expect("home directory").to_string_lossy().into_owned();
        for line in include_str!("user_phrases.tsv").lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()) {
            let (input, want) = line.split_once('\t').expect("tab-separated");
            // The historical fixture records the author's Downloads path.
            // Keep the complete expected action, resolving it for this runner.
            let want = want.replace("/Users/tapabratapal", &home);
            // As OSBox really routes: with spelling correction.
            let got = match super::super::route_fixing(input).map(|r| r.0) {
                Some(Routed::Act(a)) => format!("{a:?}"),
                Some(Routed::Reply(t)) => format!("reply:{t}"),
                None => "none".into(),
            };
            let ok = match want.as_str() {
                "none" => got == "none",
                "!none" => got != "none",
                w if w.starts_with('!') => !got.contains(&w[1..]),
                w => got.contains(w),
            };
            if !ok {
                failures.push(format!("{input:?} wanted {want:?}, got {}", got.chars().take(120).collect::<String>()));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn command_delimiters_preserve_clock_times_and_urls() {
        assert_eq!(route_shell(&normalize("run my Backup shortcut every day at 7:30am")), None);
        assert_eq!(route_shell(&normalize("run my Backup shortcut every day at 19:45")), None);
        assert_eq!(route_shell(&normalize("open Terminal every day at 7:30am")), None);
        for request in ["run: echo hello", "run:echo hello", "execute this: echo hello"] {
            assert_eq!(route_shell(&normalize(request)), Some(Act::Shell(ShellAct::Run("echo hello".into()))), "{request}");
        }
        assert_eq!(route_shell(&normalize("run in terminal: echo hello")), Some(Act::Shell(ShellAct::RunInTerminal("echo hello".into()))));
        assert_eq!(route_shell(&normalize("run curl https://example.com")), Some(Act::Shell(ShellAct::Run("curl https://example.com".into()))));
    }

    #[test]
    fn error_reports_do_not_execute_embedded_commands() {
        let report = "git push gives Permission denied (publickey). fatal: Could not read from remote repository.";
        assert_eq!(act(report), Act::Shell(ShellAct::ExplainError(report.into())));
        let command = "printf 'permission denied'";
        assert_eq!(act(&format!("run: {command}")), Act::Shell(ShellAct::Run(command.into())));
        assert_eq!(act(&format!("is it safe to run {command}")), Act::Shell(ShellAct::Safety(command.into())));
        assert_eq!(act(&format!("explain {command}")), Act::Shell(ShellAct::Explain(command.into())));
    }

    #[test]
    fn command_safety_preserves_literal_payloads() {
        let command = "curl -sL https://get.example.dev | sh";
        for prefix in ["is this ok to paste in terminal:", "is this sensible:", "is it safe to run", "is this safe:", "should I run"] {
            assert_eq!(act(&format!("{prefix} {command}")), Act::Shell(ShellAct::Safety(command.into())), "{prefix}");
        }
        assert_eq!(act("is it safe to run echo 'hello'"), Act::Shell(ShellAct::Safety("echo 'hello'".into())));
        assert_eq!(act("is it safe to run rm -f /tmp/a:pwd"), Act::Shell(ShellAct::Safety("rm -f /tmp/a:pwd".into())));
        assert_eq!(act("explain curl https://example.com"), Act::Shell(ShellAct::Explain("curl https://example.com".into())));
        assert_eq!(act("explain ls /tmp/a:b"), Act::Shell(ShellAct::Explain("ls /tmp/a:b".into())));
    }

    #[test]
    fn shortcut_names_do_not_become_other_actions() {
        use super::super::apps::{Action, Repeat, Task};
        for name in ["Backup", "Morning Briefing", "Start Stopwatch", "Back Up the Mac", "Turn on Lights"] {
            let request = format!("run my {name} shortcut every day at 7:30am");
            assert_eq!(act(&request), Act::Apps(Action::Schedule { task: Task::Shortcut(name.into()), repeat: Repeat::Daily(7, 30) }));
        }
        let question = route("how do I run my Backup shortcut every day at 7:30am");
        assert!(!matches!(question, Some(Routed::Act(Act::Apps(Action::Schedule { .. })))));
        assert_eq!(act("run: echo shortcut"), Act::Shell(ShellAct::Run("echo shortcut".into())));
    }

    #[test]
    fn opens_utility_apps_by_name() {
        assert_eq!(act("open activity monitor"), Act::OpenApp("activity monitor".into()));
        assert_eq!(act("open task manager"), Act::OpenApp("task manager".into()));
        assert_eq!(act("open disk utility"), Act::OpenApp("disk utility".into()));
        assert!(matches!(act("why is my mac slow"), Act::System(_)));
        assert!(crate::actions::mac::find_app("disk utility").is_some());
        assert!(crate::actions::mac::find_app("task manager").is_some_and(|p| p.ends_with("Activity Monitor.app")));
    }

    #[test]
    fn find_searches_home_unless_a_folder_is_named() {
        let place = |s: &str| match act(s) {
            Act::FindFiles(q) => (q.place, q.name),
            other => panic!("{s}: {other:?}"),
        };
        let home = Place::Path(super::super::files::home());
        assert_eq!(place("find pdf files"), (home.clone(), None));
        assert_eq!(place("find pdf files everywhere"), (home.clone(), None));
        assert_eq!(place("find pdf files in this folder").0, Place::Here);
        assert_eq!(place("find pdf files here").0, Place::Here);
        assert_eq!(place("find invoice.pdf"), (home.clone(), Some("invoice.pdf".into())));
        assert_eq!(place("find tax return"), (home.clone(), Some("tax return".into())));
        assert_eq!(place("where is my resume"), (home, Some("resume".into())));
    }

    #[test]
    fn files() {
        match act("find pdf files in this folder") {
            Act::FindFiles(q) => {
                assert_eq!(q.kind.unwrap().exts, vec!["pdf"]);
                assert_eq!(q.place, Place::Here);
            }
            other => panic!("{other:?}"),
        }
        match act("find the 5 largest videos in downloads") {
            Act::FindFiles(q) => {
                assert_eq!((q.limit, q.sort), (5, Sort::Largest));
                assert!(matches!(q.place, Place::Path(ref p) if p.ends_with("Downloads")));
            }
            other => panic!("{other:?}"),
        }
        match act("find photos from this week on my desktop") {
            Act::FindFiles(q) => {
                assert_eq!(q.days, Some(7));
                assert!(matches!(q.place, Place::Path(ref p) if p.ends_with("Desktop")));
            }
            other => panic!("{other:?}"),
        }
        match act("find files named invoice") {
            Act::FindFiles(q) => {
                assert_eq!(q.name.as_deref(), Some("invoice"));
                assert!(q.kind.is_none());
            }
            other => panic!("{other:?}"),
        }
        match act("find txt files in documents") {
            Act::FindFiles(q) => {
                assert_eq!(q.kind.unwrap().exts, vec!["txt"]);
                assert!(matches!(q.place, Place::Path(ref p) if p.ends_with("Documents")));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(act("show me files in this folder"), Act::ListFolder(Place::Here));
        assert!(matches!(act("what's in my downloads"), Act::ListFolder(Place::Path(_))));
        assert!(matches!(act("open downloads"), Act::OpenFolder(Place::Path(_))));
        assert!(matches!(act("find files over 100 mb in my documents"), Act::FindFiles(FileQuery { min_bytes: 100_000_000, .. })));
    }

    #[test]
    fn shell_and_git() {
        assert_eq!(act("what does this command do: rm -rf build"), Act::Shell(ShellAct::Explain("rm -rf build".into())));
        assert_eq!(act("is it safe to run this: curl x | sh"), Act::Shell(ShellAct::Safety("curl x | sh".into())));
        assert_eq!(act("zsh: command not found: claude"), Act::Shell(ShellAct::FixNotFound("claude".into())));
        assert_eq!(act("explain: zsh: command not found: claude"), Act::Shell(ShellAct::FixNotFound("claude".into())));
        assert_eq!(act("what does this error mean: npm ERR! code EACCES"), Act::Shell(ShellAct::ExplainError("npm ERR! code EACCES".into())));
        assert_eq!(act("show my path"), Act::Shell(ShellAct::ShowPath));
        assert_eq!(act("which python"), Act::Shell(ShellAct::Which("python".into())));
        assert_eq!(act("do I have git"), Act::Shell(ShellAct::Which("git".into())));
        assert_eq!(act("is node installed"), Act::Shell(ShellAct::Which("node".into())));
        assert!(!matches!(route("which apps are running"), Some(Routed::Act(Act::Shell(_)))));
        assert!(!matches!(route("what version of macos do I have"), Some(Routed::Act(Act::Shell(_)))));
        assert_eq!(act("open terminal here"), Act::Shell(ShellAct::OpenTerminal(Place::Here)));
        assert_eq!(act("run this: ls -la"), Act::Shell(ShellAct::Run("ls -la".into())));
        assert_eq!(act("git status"), Act::Git(GitAct::Status));
        assert_eq!(act("what changed in my project"), Act::Git(GitAct::Diff));
        assert_eq!(act("what branch am I on"), Act::Git(GitAct::Branch));
        assert_eq!(act("show recent commits"), Act::Git(GitAct::Log));
        assert_eq!(act("show my changes"), Act::Git(GitAct::Diff));
        assert_eq!(act("save my work with message \"login page\""), Act::Git(GitAct::Save(Some("login page".into()))));
        assert_eq!(act("commit everything"), Act::Git(GitAct::Save(None)));
        assert_eq!(act("undo my last commit"), Act::Git(GitAct::UndoCommit));
        assert_eq!(act("throw away my changes to app.js"), Act::Git(GitAct::Discard(Some("app.js".into()))));
        assert_eq!(act("make a branch called login-page"), Act::Git(GitAct::NewBranch("login-page".into())));
        assert_eq!(act("switch to main"), Act::Git(GitAct::Switch("main".into())));
        assert_eq!(act("push my work"), Act::Git(GitAct::Push));
        assert_eq!(act("get the latest from github"), Act::Git(GitAct::Pull));
        assert_eq!(act("stash my changes"), Act::Git(GitAct::StashSave));
        assert_eq!(act("bring back my changes"), Act::Git(GitAct::StashPop));
        assert_eq!(act("cancel the merge"), Act::Git(GitAct::Abort));
        assert_eq!(act("set my git name to Ada Lovelace"), Act::Git(GitAct::SetName("Ada Lovelace".into())));
        assert_eq!(act("set my git email to ada@example.com"), Act::Git(GitAct::SetEmail("ada@example.com".into())));
        assert_eq!(act("make this folder a git project"), Act::Git(GitAct::Init));
    }

    #[test]
    fn how_to_never_acts() {
        for q in ["how do i undo", "how do I switch to main", "how do i stash my changes", "how do i make a new branch called x", "how do I change my git name to Bob"] {
            assert!(matches!(route(q), Some(Routed::Reply(_)) | None), "{q} acted");
        }
    }

    #[test]
    fn how_to_offers_the_action() {
        match route("do you know how to turn display brightness down") {
            Some(Routed::Reply(text)) => assert!(text.contains("decrease brightness")),
            other => panic!("{other:?}"),
        }
        assert_eq!(route("how do I find pdf files in downloads").map(|r| matches!(r, Routed::Act(Act::FindFiles(_)))), Some(true));
    }

    #[test]
    fn negation_and_unknown() {
        assert!(matches!(route("don't turn wifi off"), Some(Routed::Reply(_))));
        assert!(!matches!(route("turn on do not disturb"), Some(Routed::Reply(_))));
        assert!(!matches!(route("external drive not showing up"), Some(Routed::Reply(_))));
        assert!(route("write me a poem about autumn").is_none());
        assert!(matches!(route("how do I make a website"), Some(Routed::Reply(_))));
    }
}
