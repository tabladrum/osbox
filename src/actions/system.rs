//! Performance, battery, About this Mac, accounts, emergencies: ACTIONS.md sections 4, 16, 25 and 30.
//! Interface used by actions/mod.rs: route → start (preview or run) → run.
//!
//! Everything here is read-only except: quit / force quit apps, sleep, display off, lock,
//! restart / shut down / log out, keep-awake and sleep timers (OSBox's own background
//! processes, journaled with undo), the repeating power schedule (🔐, `pmset repeat`),
//! relaunching Finder / Dock / menu bar and restarting the sound system (🔐).
use super::{done, files, journal, mac, router::Req, Act, Context, Outcome};
use serde_json::Value;
use std::{
    collections::HashMap,
    io::Read,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum PowerKind {
    Restart,
    ShutDown,
    LogOut,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum SchedKind {
    /// Turn the Mac off.
    ShutDown,
    /// Put the Mac to sleep.
    Sleep,
    /// Wake it, or start it if it is off.
    On,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub struct Sched {
    pub kind: SchedKind,
    pub hour: u8,
    pub minute: u8,
    /// pmset weekday letters: "MTWRFSU", "MTWRF" or "SU".
    pub days: String,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum Action {
    // 4. Performance, battery and power
    Slow,
    Quit(String),
    /// Quit every open app (asks first; apps with unsaved work ask to save).
    QuitAll,
    ForceQuit(String),
    RunningApps,
    BatteryLevel,
    BatteryHealth,
    Charger,
    BatteryDrain,
    Uptime,
    Heat,
    /// Minutes; None = until stopped (at most 24 hours).
    KeepAwake(Option<u32>),
    KeepAwakeStop,
    SleepNow,
    DisplayOff,
    Lock,
    Power(PowerKind),
    WhyRestart,
    Crashes,
    StartupApps,
    /// Minutes from now.
    SleepIn(u32),
    SleepTimerCancel,
    Schedule(Sched),
    ScheduleShow,
    ScheduleCancel,
    ChargeLimit,
    MemoryHistory,
    // 16. About this Mac
    Model,
    MacOs,
    MemoryStorage,
    Serial,
    Displays,
    Resolution,
    // 25. Accounts and users
    WhoAmI,
    IsAdmin,
    Users,
    ChangePassword,
    SavedPasswords,
    Guest,
    // 30. Emergency and recovery
    Frozen,
    FinderStuck,
    /// true: the menu bar; false: the Dock.
    DockStuck(bool),
    NoSound,
    SoundRestart,
    Camera,
    InputDevices,
    SafeMode,
    Reinstall,
}

/// Help topic: (title, words that select it in "help <topic>", examples).
pub const HELP: (&str, &[&str], &str) = (
    "Performance, battery, About this Mac, accounts, emergencies",
    &["battery", "slow", "power", "sleep", "about", "account", "frozen", "emergency", "performance"],
    "Speed and apps
  why is my mac slow · what apps are open · quit Chrome · Zoom is frozen · force quit Zoom
  which apps keep crashing · my mac restarted by itself · what's been using memory today

Battery and power
  how much battery · is my battery healthy · is my charger working · what's using battery
  why is my mac hot · when did I last restart · stop charging at 80%
  keep my mac awake for 2 hours · stop keeping my mac awake
  put my mac to sleep · sleep in 30 minutes · cancel the sleep timer
  turn off the screen · lock my mac · restart my mac · shut down · log out
  turn off every night at 11 · show my power schedule · cancel the power schedule
  what opens when I log in

About this Mac
  what mac do I have · what macOS am I on · how much ram do I have
  what's my serial number · what monitors are connected · change resolution

Accounts
  what's my account name · can I install things · what accounts are on this mac
  change my login password · show my saved passwords · let my friend use my mac

Emergencies
  everything is stuck · Finder isn't responding · the dock is frozen · menu bar is stuck
  my sound isn't working · restart the sound system · camera not working
  mouse not working · start in safe mode · reinstall macOS",
);

// ---------------------------------------------------------------------------
// Routing
// ---------------------------------------------------------------------------

const FROZEN_WORDS: &[&str] = &["frozen", "froze", "freezing", "freezes", "freeze", "unresponsive", "hung", "hanging", "beachball", "beachballing"];
const FROZEN_PHRASES: &[&str] = &[
    "not responding", "isn't responding", "isnt responding", "is stuck", "keeps getting stuck", "won't respond", "wont respond",
    "won't close", "wont close", "won't quit", "wont quit", "doesn't respond", "stopped responding", "spinning wheel", "spinning beach ball",
    "is not responding", "got stuck", "are stuck", "stuck on",
];
const BROKEN_PHRASES: &[&str] = &[
    "not working", "isn't working", "isnt working", "doesn't work", "doesnt work", "stopped working", "won't work", "wont work",
    "is broken", "not responding", "isn't responding", "stopped responding", "not detected", "won't connect", "keeps disconnecting",
    "is dead", "not showing up", "isn't showing up", "is lagging", "lagging",
];
/// Words in a "<name> is frozen" request that point at another area, not an app.
const NOT_APPS: &[&str] = &[
    "wifi", "internet", "network", "bluetooth", "printer", "print", "printing", "update", "updates", "download", "upload", "spotlight",
    "backup", "icloud", "sync", "git", "merge", "rebase", "keyboard", "mouse", "trackpad", "camera", "webcam", "sound", "audio",
    "microphone", "mic", "cursor", "installer", "install", "copy", "copying", "file", "files", "folder", "drive", "disk", "usb",
    "port", "server", "process", "command", "terminal", "time", "machine", "airdrop", "video", "music", "my", "page", "website",
    "brightness", "shortcut", "shortcuts", "vocal", "volume",
];
const WHOLE_MAC: &[&str] = &["mac", "computer", "laptop", "macbook", "imac", "everything", "it", "screen", "system", "all", "apps", "whole", "desktop", "pc", "machine", "nothing"];

fn frozen(r: &Req) -> bool {
    r.any(FROZEN_WORDS) || r.any_ph(FROZEN_PHRASES)
}

fn broken(r: &Req) -> bool {
    r.any_ph(BROKEN_PHRASES) || r.any(&["broken", "dead", "unresponsive"])
}

/// Words before "is frozen", "keeps freezing" …: the thing that is stuck.
fn subject(r: &Req) -> Vec<String> {
    let stops = ["is", "isn't", "isnt", "has", "keeps", "won't", "wont", "froze", "frozen", "not", "stopped", "hung", "doesn't", "seems", "are", "got", "just", "freezing", "freezes", "unresponsive", "crashed", "hanging", "beachballing", "beachball"];
    r.w.iter()
        .take_while(|w| !stops.contains(&w.as_str()))
        .filter(|w| !matches!(w.as_str(), "my" | "the" | "app" | "application" | "program" | "oh" | "help" | "hey" | "so"))
        .cloned()
        .collect()
}

/// App name after a verb ("quit Chrome", "force quit the Zoom app").
fn app_after(r: &Req, skip: usize) -> Option<String> {
    let rest: Vec<&str> = r.w[skip..]
        .iter()
        .map(String::as_str)
        .filter(|w| !matches!(*w, "the" | "app" | "application" | "program" | "my" | "out" | "of"))
        .collect();
    if rest.is_empty() || rest.len() > 4 {
        return None;
    }
    let installed = mac::app_prefix(&rest);
    let whole_app = installed.as_deref() == Some(rest.join(" ").as_str());
    if rest.iter().any(|w| (NOT_APPS.contains(w) && !whole_app) || matches!(*w, "all" | "everything" | "apps" | "windows" | "window" | "tab" | "tabs" | "pid") || w.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    // "chrome its frozen" → "chrome": the longest start that names an installed app.
    Some(installed.unwrap_or_else(|| rest.join(" ")))
}

/// "for 2 hours", "30 minutes", "an hour", "half an hour", "90 min". Minutes.
pub fn duration_minutes(r: &Req) -> Option<u32> {
    if r.ph("half an hour") || r.ph("half hour") {
        return Some(30);
    }
    if r.ph("an hour and a half") || r.ph("hour and a half") {
        return Some(90);
    }
    if r.ph("quarter of an hour") || r.ph("quarter hour") {
        return Some(15);
    }
    let words_num = |w: &str| -> Option<u32> {
        Some(match w {
            "a" | "an" | "one" => 1,
            "two" => 2,
            "three" => 3,
            "four" => 4,
            "five" => 5,
            "six" => 6,
            "eight" => 8,
            "ten" => 10,
            "twelve" => 12,
            "fifteen" => 15,
            "twenty" => 20,
            "thirty" => 30,
            "forty" => 40,
            "forty-five" => 45,
            "sixty" => 60,
            "ninety" => 90,
            _ => w.parse::<u32>().ok()?,
        })
    };
    for (i, w) in r.w.iter().enumerate() {
        // "30min", "2h", "2hrs"
        let digits: String = w.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() && digits.len() < w.len() {
            let n: u32 = digits.parse().ok()?;
            match &w[digits.len()..] {
                "m" | "min" | "mins" | "minute" | "minutes" => return Some(n),
                "h" | "hr" | "hrs" | "hour" | "hours" => return Some(n * 60),
                _ => {}
            }
        }
        let Some(n) = words_num(w) else { continue };
        match r.w.get(i + 1).map(String::as_str) {
            Some("minute" | "minutes" | "min" | "mins") => return Some(n),
            Some("hour" | "hours" | "hr" | "hrs") => return Some(n * 60),
            _ => {}
        }
    }
    None
}

/// Clock time in a request: "at 11", "11pm", "11:30 pm", "23:00", "7 in the morning".
/// Hours 1–11 without am/pm become PM when `evening` (shutdown, sleep) and AM otherwise.
pub fn clock_time(raw: &str, evening: bool) -> Option<(u8, u8)> {
    let lower = raw.to_lowercase().replace("a.m.", "am").replace("p.m.", "pm");
    let tokens: Vec<String> = lower
        .split_whitespace()
        .map(|t| t.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != ':').to_string())
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.iter().any(|t| t == "midnight") {
        return Some((0, 0));
    }
    if tokens.iter().any(|t| t == "noon" || t == "midday") {
        return Some((12, 0));
    }
    let night = ["night", "evening", "tonight", "pm", "nightly"].iter().any(|w| tokens.iter().any(|t| t == w || t.ends_with("pm")));
    let morning = ["morning", "am"].iter().any(|w| tokens.iter().any(|t| t == w || (t.ends_with("am") && t.chars().next().is_some_and(|c| c.is_ascii_digit()))));
    for (i, t) in tokens.iter().enumerate() {
        let after_at = i > 0 && matches!(tokens[i - 1].as_str(), "at" | "by" | "around");
        let (body, suffix) = if let Some(b) = t.strip_suffix("am") {
            (b, Some(false))
        } else if let Some(b) = t.strip_suffix("pm") {
            (b, Some(true))
        } else {
            (t.as_str(), None)
        };
        if body.is_empty() || !body.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            continue;
        }
        let (h, m) = match body.split_once(':') {
            Some((h, m)) => (h.parse::<u8>().ok()?, m.parse::<u8>().ok()?),
            None => (body.parse::<u8>().ok()?, 0),
        };
        let suffix = suffix.or_else(|| match tokens.get(i + 1).map(String::as_str) {
            Some("am") => Some(false),
            Some("pm") => Some(true),
            _ => None,
        });
        if !(after_at || suffix.is_some() || body.contains(':')) {
            continue;
        }
        if h > 23 || m > 59 {
            return None;
        }
        let pm = match suffix {
            Some(p) => p,
            None if h >= 13 || h == 0 || body.contains(':') && h >= 12 => false,
            None if night => true,
            None if morning => false,
            None => evening && (1..=11).contains(&h),
        };
        let h = match (h, pm) {
            (12, false) if suffix == Some(false) => 0,
            (12, _) => 12,
            (h, true) if h < 12 => h + 12,
            (h, _) => h,
        };
        return Some((h, m));
    }
    None
}

fn sched_days(r: &Req) -> String {
    if r.any(&["weekdays", "weekday", "workdays", "workday"]) || r.ph("work days") || r.ph("monday to friday") || r.ph("monday through friday") {
        "MTWRF".into()
    } else if r.any(&["weekends", "weekend"]) {
        "SU".into()
    } else {
        "MTWRFSU".into()
    }
}

/// Returns an action only for requests this area clearly owns.
pub fn route(r: &Req) -> Option<Action> {
    use Action::*;
    let q = super::router::question(r);
    let mac_word = r.any(&["mac", "computer", "laptop", "macbook", "imac", "machine"]);

    // ----- 30. Emergency and recovery -----
    if r.any_ph(&["safe mode", "safe boot", "safemode"]) {
        return Some(SafeMode);
    }
    if r.any_ph(&["reinstall macos", "reinstall mac os", "reinstall the os", "reinstall osx", "recovery mode", "macos recovery", "factory reset", "reset my mac to factory", "erase my mac", "wipe my mac", "start in recovery", "boot into recovery", "reinstall my mac"])
        // A keyboard or mouse in Recovery, its log or diagnostics file: Apple's guide.
        && !r.any(&["keyboard", "mouse", "trackpad", "bluetooth", "pair", "log", "diagnostics"])
    {
        return Some(Reinstall);
    }
    let sound_topic = r.any(&["sound", "audio", "speakers", "speaker"]) && !r.any(&["microphone", "mic", "input", "effects", "alert", "bluetooth", "airpods"]);
    if sound_topic && (r.any_ph(&["restart the sound", "restart sound", "restart audio", "restart the audio", "reset sound", "reset the sound", "reset audio", "restart coreaudio", "fix the sound system"]) || r.has("coreaudiod")) {
        return Some(SoundRestart);
    }
    if r.any(&["coreaudiod", "coreaudio"]) && r.any(&["restart", "reset", "kill"]) {
        return Some(SoundRestart);
    }
    if ((sound_topic && (broken(r) || r.any_ph(&["no sound", "no audio", "sound stopped", "audio stopped", "lost sound", "sound is gone", "sound went away", "sound doesn't come out", "nothing comes out"])))
        || r.any_ph(&["can't hear anything", "cant hear anything", "can't hear any", "i can't hear", "i cant hear", "no sound at all", "no sound coming", "sound not coming", "sound isn't coming", "sound isnt coming", "speakers dont work", "speakers don't work", "speakers not working", "speakers aren't working", "speakers arent working", "speaker not working", "no audio coming", "audio not working", "audio isn't working", "audio isnt working", "volume not working", "volume isn't working", "volume doesn't work", "mac is muted", "computer is muted"]))
        && !r.any(&["caption", "captions", "visually", "visual", "flash"])
    {
        return Some(NoSound);
    }
    if r.any(&["camera", "webcam", "facetime camera", "isight"]) && (broken(r) || r.any_ph(&["is black", "black screen", "shows black", "camera in use", "using my camera", "using the camera", "can't see me", "won't turn on", "not turning on"]) || r.any(&["fix"])) {
        return Some(Camera);
    }
    let input_dev = r.any(&["keyboard", "mouse", "trackpad", "touchpad", "magic"]);
    // An iPad and the Mac's mouse (Universal Control), the keyboard moving the
    // pointer or standing in for a broken mouse (Mouse Keys): Apple's guide.
    if input_dev && !r.any(&["shortcut", "shortcuts", "speed", "language", "layout", "backlight", "brightness", "scrolling", "settings", "ipad", "recovery"]) && !r.any_ph(&["use keyboard", "use the keyboard", "moving the mouse", "moves the mouse"]) && (broken(r) || frozen(r) || r.any(&["battery", "disconnected", "typing"]) || r.ph("not typing") || r.ph("not moving") || r.ph("won't move")) {
        return Some(InputDevices);
    }
    let restart_word = r.any(&["restart", "relaunch", "reset", "reboot", "reopen"]);
    if r.has("finder") && (frozen(r) || broken(r) || r.any(&["stuck", "crashed", "crashing"]) || restart_word) {
        return Some(FinderStuck);
    }
    let menu_bar = r.any_ph(&["menu bar", "menubar", "top bar", "status bar"]);
    if (menu_bar || r.has("dock")) && (frozen(r) || broken(r) || r.any(&["stuck", "disappeared", "vanished", "missing", "gone", "crashed"]) || restart_word) && !r.any(&["hide", "autohide", "size", "magnification", "position", "move", "add", "remove", "icon", "battery", "settings"]) {
        return Some(DockStuck(menu_bar));
    }
    // "force quit Zoom", "kill Chrome".
    if r.starts("force quit") || r.starts("force close") || r.starts("force-quit") || r.starts("forcequit") {
        let skip = if r.starts("force-quit") || r.starts("forcequit") { 1 } else { 2 };
        if r.w.len() == skip || r.ph("force quit menu") || r.ph("force quit window") {
            return Some(Frozen);
        }
        return app_after(r, skip).map(ForceQuit);
    }
    if r.starts("kill") && !r.raw.contains(':') && !r.raw.contains('-') {
        return app_after(r, 1).map(ForceQuit);
    }
    // "everything is stuck", "my mac is frozen", "Zoom is frozen".
    if frozen(r) || (r.has("stuck") && !r.any(&["git", "merge", "rebase", "update", "download", "printer", "print", "install", "installer", "copy"])) {
        let who = subject(r);
        let generic = who.is_empty() || who.iter().all(|w| WHOLE_MAC.contains(&w.as_str()) || matches!(w.as_str(), "apps" | "app" | "everything" | "whole" | "thing" | "every" | "single"));
        if r.any_ph(&["spinning wheel", "spinning beach ball", "beach ball", "nothing responds", "apps won't respond", "apps are not responding", "apps aren't responding", "nothing is responding", "nothing works"]) || generic {
            return Some(Frozen);
        }
        // "an app is not responding": no app named, so the general advice.
        if who.iter().all(|w| matches!(w.as_str(), "an" | "a" | "the" | "this" | "that" | "it" | "some" | "one")) {
            return Some(Frozen);
        }
        if who.len() <= 3 && !who.iter().any(|w| NOT_APPS.contains(&w.as_str())) {
            return Some(ForceQuit(who.join(" ")));
        }
        return None;
    }
    if r.any_ph(&["nothing responds", "nothing is responding", "apps won't respond", "apps wont respond", "mac won't respond", "computer won't respond", "mac stopped responding"]) {
        return Some(Frozen);
    }

    // ----- 4. Power schedule (before restart / shut down / sleep) -----
    let sched_verb = r.any_ph(&["turn off", "shut down", "shutdown", "power off", "switch off", "turn on", "start up", "startup", "power on", "switch on", "wake up", "wake", "go to sleep", "sleep", "turn itself off", "turn itself on"]) || (r.any(&["turn", "switch"]) && r.any(&["on", "off"]));
    let turn_on = r.any_ph(&["turn on", "start up", "startup", "power on", "switch on", "wake", "wake up", "turn itself on"]) || (r.any(&["turn", "switch"]) && r.has("on") && !r.has("off"));
    let repeating = r.any(&["every", "each", "daily", "nightly", "weekdays", "weekends", "weekday", "automatically"]) || r.ph("at night") || r.ph("in the morning");
    let power_schedule = r.any_ph(&["power schedule", "sleep schedule", "shutdown schedule", "startup schedule", "scheduled shutdown", "scheduled startup", "schedule shutdown", "schedule startup", "wake schedule"]);
    if power_schedule || (r.has("schedule") && (r.has("power") || sched_verb)) {
        if r.any(&["cancel", "remove", "delete", "clear", "stop"]) {
            return Some(ScheduleCancel);
        }
        if q || r.any(&["show", "see", "check", "view"]) {
            return Some(ScheduleShow);
        }
    }
    if r.any_ph(&["stop turning off", "stop shutting down", "stop waking", "stop turning on", "stop starting up"]) && repeating {
        return Some(ScheduleCancel);
    }
    if sched_verb && repeating && (mac_word || r.w.len() <= 8) && !r.any(&["wifi", "bluetooth", "screen", "display", "darkmode", "dark", "alarm", "reminder", "lights", "focus", "music", "backup"]) {
        let kind = if turn_on {
            SchedKind::On
        } else if r.has("sleep") && !r.any_ph(&["turn off", "shut down", "shutdown", "power off", "switch off"]) {
            SchedKind::Sleep
        } else {
            SchedKind::ShutDown
        };
        if let Some((hour, minute)) = clock_time(&r.raw, kind != SchedKind::On) {
            return Some(Schedule(Sched { kind, hour, minute, days: sched_days(r) }));
        }
    }

    // ----- Keep awake, sleep, lock, display -----
    let awake_phrase = r.any_ph(&["keep my mac awake", "keep the mac awake", "keep mac awake", "keep my computer awake", "keep it awake", "keep awake", "stay awake", "prevent sleep", "stop my mac from sleeping", "stop it from sleeping", "stop the mac from sleeping", "stop my computer from sleeping", "keep my screen on", "keep the screen on", "keep screen on", "keep the display on", "caffeinate", "no sleep", "prevent my mac from sleeping", "never sleep", "never go to sleep", "stop sleeping", "stop going to sleep", "keep my laptop awake", "keep the computer awake", "don't let my mac sleep", "dont let my mac sleep", "don't let it sleep", "dont let it sleep", "don't let the mac sleep", "don't let my computer sleep", "do not let my mac sleep"]);
    if !r.any(&["don't", "dont", "not"]) && (r.any_ph(&["stop keeping", "let my mac sleep", "let it sleep", "allow sleep", "let the mac sleep", "let my computer sleep", "cancel keep awake", "stop caffeinate", "stop staying awake", "can sleep again", "sleep normally"]) || (r.has("keep-awake") && r.any(&["cancel", "stop", "end"]))) && !r.ph("sleep in") {
        return Some(KeepAwakeStop);
    }
    // "keep my screen on longer" is the display's sleep time; "when plugged in" the Battery settings.
    if awake_phrase && !r.any(&["settings", "always", "plugged", "charger", "charging"]) && !(r.any(&["screen", "display"]) && duration_minutes(r).is_none()) {
        if r.any(&["cancel", "end"]) || r.ph("stop keeping") {
            return Some(KeepAwakeStop);
        }
        let mins = if r.any(&["forever", "indefinitely", "until", "always", "never"]) || r.ph("until i say") { None } else { Some(duration_minutes(r).unwrap_or(60)) };
        return Some(KeepAwake(mins));
    }
    let sleep_topic = r.has("sleep") && !r.any(&["display", "screen", "monitor", "settings", "schedule", "when", "after", "keep", "prevent", "never", "awake", "hard", "disk", "mode", "sounds", "focus", "app", "apps", "well", "better", "tracking", "battery", "won't", "wont", "doesn't", "isn't"]);
    if sleep_topic && r.any(&["timer"]) && r.any(&["cancel", "stop", "remove", "delete", "off", "clear"]) {
        return Some(SleepTimerCancel);
    }
    if r.any_ph(&["cancel the sleep", "cancel sleep", "stop the sleep timer", "cancel sleep timer"]) {
        return Some(SleepTimerCancel);
    }
    if sleep_topic && (r.ph("sleep in") || r.any(&["timer", "after"]) || r.ph("to sleep in")) {
        if let Some(m) = duration_minutes(r) {
            return Some(SleepIn(m.clamp(1, 24 * 60)));
        }
    }
    if sleep_topic
        && (r.any_ph(&["put my mac to sleep", "put the mac to sleep", "put my computer to sleep", "put it to sleep", "put mac to sleep", "put my laptop to sleep", "sleep now", "go to sleep", "sleep my mac", "make my mac sleep", "make it sleep", "sleep the mac", "sleep the computer", "mac to sleep", "computer to sleep"])
            || r.s.trim() == "sleep")
    {
        return Some(SleepNow);
    }
    let display = r.any(&["screen", "display", "displays", "monitor", "monitors"]) && !r.any(&["saver", "sharing", "time", "recording", "shot", "screenshot", "brightness", "brighter", "dimmer", "resolution", "mirror", "mirroring", "lock", "rotation", "keyboard", "zoom", "reader", "when", "idle", "after", "minutes", "automatically", "inactive"]);
    if display && (r.any_ph(&["turn off the screen", "turn the screen off", "turn off screen", "turn screen off", "screen off", "display off", "turn off the display", "turn the display off", "turn off display", "turn off my screen", "turn my screen off", "turn off the monitor", "turn off my monitor", "sleep the display", "sleep the screen", "put the display to sleep", "put the screen to sleep", "blank the screen", "black out the screen", "switch off the screen", "switch off only my screen", "switch the screen off"])) {
        return Some(DisplayOff);
    }
    if r.has("lock") && !r.any(&["settings", "password", "after", "timeout", "minutes", "caps", "file", "files", "folder", "note", "notes", "keychain", "rotation", "activation", "door", "app", "fn", "auto", "automatically", "when"]) {
        let rest: Vec<&str> = r.w.iter().map(String::as_str).filter(|w| !matches!(*w, "lock" | "my" | "the" | "this" | "it" | "up" | "screen" | "mac" | "computer" | "laptop" | "macbook" | "now" | "quickly" | "immediately" | "down")).collect();
        if rest.is_empty() && !q {
            return Some(Lock);
        }
    }
    // Restart / shut down / log out: only when the object is the Mac itself.
    let only_mac = |verbs: &[&str]| {
        let request = r.s.trim();
        let request = request.strip_suffix(" when i confirm").or_else(|| request.strip_suffix(" after i confirm")).unwrap_or(request);
        let command = request.split(" it's ").next().unwrap_or(request);
        command.split_whitespace().all(|w| verbs.contains(&w) || matches!(w, "my" | "the" | "this" | "mac" | "computer" | "laptop" | "macbook" | "imac" | "now" | "it" | "thing" | "system" | "whole" | "down" | "off" | "out" | "of" | "turn" | "power" | "immediately" | "machine" | "pc" | "please" | "a" | "account" | "user" | "switch"))
    };
    if r.any(&["restart", "reboot", "reboots"]) && only_mac(&["restart", "reboot"]) && !q {
        return Some(Power(PowerKind::Restart));
    }
    if (r.any_ph(&["shut down", "shutdown", "power off", "power down", "switch off"]) || (r.ph("turn off") && mac_word)) && only_mac(&["shut", "shutdown", "power", "turn", "switch"]) && !q {
        return Some(Power(PowerKind::ShutDown));
    }
    if r.any_ph(&["log out", "log off", "logout", "logoff", "sign out of my mac", "sign out of this mac", "sign out of my account", "log me out"]) && only_mac(&["log", "logout", "logoff", "sign", "me"]) && !q {
        return Some(Power(PowerKind::LogOut));
    }

    // ----- Battery and charging -----
    if r.any_ph(&["charge limit", "charging limit", "limit charging", "limit the charging", "stop charging at", "only charge to", "charge to 80", "charge up to", "optimized charging", "optimised charging", "limit my battery", "battery limit", "cap charging", "cap the battery"]) || (r.any(&["stop", "limit"]) && r.has("charging") && r.w.iter().any(|w| super::router::number(w).is_some())) {
        return Some(ChargeLimit);
    }
    // "dim the screen to save battery", "quit apps to save battery": the thing to do
    // is the first part; a hearing aid's battery is the hearing device's.
    let battery = r.any(&["battery", "batteries", "charge"]) && !r.any_ph(&["to save battery", "to save power", "to save energy", "to save the battery"]) && !r.any(&["hearing", "aid", "aids"]);
    if (mac_word && r.has("dies") && r.any(&["fast", "quickly"])) || (battery && r.any_ph(&["barely gets", "barely lasts", "only lasts", "doesn't get me through"])) {
        return Some(BatteryDrain);
    }
    if battery && (r.any(&["health", "healthy", "condition", "cycle", "cycles", "capacity", "replace", "replaced", "replacement", "replacing", "repair", "service", "old", "degraded", "worn", "wear"]) || r.any_ph(&["battery ok", "battery okay", "battery good", "battery fine"])) {
        return Some(BatteryHealth);
    }
    if r.any_ph(&["using battery", "using my battery", "using the battery", "draining", "drain", "drains", "eating battery", "eating my battery", "dies fast", "dies quickly", "battery hog", "battery hogs", "using so much battery", "battery going down", "battery goes down", "battery dying", "battery drops", "using power", "using energy", "energy impact", "uses the most battery", "using up my battery", "battery runs out"])
        || battery && (r.any_ph(&["last longer", "battery life", "battery usage", "battery history", "battery level over", "use battery", "uses battery", "running out", "doesn't last", "doesnt last", "don't last", "won't last"]) || matches!(r.s.trim(), "save battery" | "save my battery" | "save the battery"))
    {
        if !r.any(&["low", "saver", "mode"]) {
            return Some(BatteryDrain);
        }
    }
    if battery && (r.any_ph(&["won't charge", "wont charge", "doesn't charge", "doesnt charge", "not charge", "isn't charging", "will not charge"]) || r.any(&["won't", "wont"]) && r.has("charge")) {
        return Some(Charger);
    }
    // "battery options", "battery sleep options", "dim screen on battery": the
    // Battery settings, not the charge level.
    let battery_settings = battery && (r.any(&["settings", "setting", "preferences", "options", "advanced", "sleep", "optimize", "dim"]) || r.ph("on battery"));
    let battery = battery && !battery_settings && !r.any(&["dies", "happens"]);
    if r.any(&["charger", "charging", "adapter", "magsafe", "plugged", "unplugged"]) || r.any_ph(&["power cable", "power cord", "power supply", "is it charging"]) {
        // "is my cable plugged in" with no power word is the network cable.
        let network_cable = r.any(&["ethernet", "network", "lan", "internet"]) || (r.has("cable") && !r.any(&["charger", "charging", "power", "magsafe", "battery", "adapter"]));
        // "keep it awake when plugged in" is about sleep; an HDMI adapter is for a display.
        let elsewhere = r.any(&["sleep", "sleeping", "awake", "hdmi", "display", "monitor", "tv"]);
        if !network_cable && !elsewhere && !r.any(&["phone", "iphone", "ipad", "watch", "airpods", "case", "mouse", "keyboard", "trackpad"]) {
            return Some(Charger);
        }
    }
    if (battery && !r.any(&["mouse", "keyboard", "trackpad", "airpods", "iphone", "phone", "watch", "headphones", "bluetooth", "saver", "saving", "low", "mode", "icon", "percentage in", "menu"]))
        || r.any_ph(&["how much charge", "battery left", "how long will my battery last", "how long will the battery last", "power left"])
    {
        if !r.any(&["low", "saver", "saving", "mode", "show", "menu"]) || q {
            if !(r.any(&["low", "saver", "saving"]) && r.has("mode")) {
                return Some(BatteryLevel);
            }
        }
    }

    // ----- Performance -----
    if r.any(&["memory", "ram"]) && r.any(&["throughout", "history"]) {
        return Some(MemoryHistory);
    }
    if r.any(&["memory", "ram"]) && r.any(&["hogging", "filling"]) && !r.any(&["disk", "storage"]) {
        return Some(Slow);
    }
    if r.any(&["application", "applications", "apps", "programs"]) && r.any_ph(&["forever to react", "slow to respond"]) {
        return Some(Slow);
    }
    if r.any(&["programs", "applications", "apps"]) && r.any_ph(&["have going", "currently running", "running at the moment"]) {
        return Some(RunningApps);
    }
    if r.any_ph(&["been using memory", "been using ram", "memory over time", "memory history", "memory today", "ram today", "memory hogs", "memory hog", "using memory today", "using the most memory today", "memory usage today", "memory usage over time", "memory this week"]) {
        return Some(MemoryHistory);
    }
    if r.any_ph(&["keep crashing", "keeps crashing", "kept crashing", "crash history", "crash reports", "crash report", "crash logs", "crash log", "apps crashing", "app crashing", "apps crash", "what crashed", "which apps crash", "has crashed", "have crashed", "crashed recently", "keeps quitting", "keep quitting", "quits unexpectedly", "quit unexpectedly"]) && !r.has("finder") {
        return Some(Crashes);
    }
    if r.any_ph(&["restarted by itself", "restarted on its own", "restart by itself", "restarts by itself", "restarting by itself", "restarted itself", "keeps restarting", "kept restarting", "restarts on its own", "rebooted by itself", "rebooted itself", "unexpected restart", "random restart", "random restarts", "why did my mac restart", "why did my computer restart", "why did my mac reboot", "why did it restart", "kernel panic", "panic report", "shut down by itself", "shut down on its own", "turned off by itself", "turned off on its own", "shuts down by itself", "turns off by itself", "crashed and restarted", "restarted overnight", "restarted while", "restarted last night", "why did my mac shut down", "why did my mac turn off"]) {
        return Some(WhyRestart);
    }
    if r.any_ph(&["last restart", "last restarted", "last reboot", "last rebooted", "last turned on", "last started", "uptime", "been on for", "been running for", "how long has my mac been on", "how long has my mac been running", "how long has my computer been on", "how long has it been on", "since i restarted", "since my last restart", "since the last restart", "when did i restart", "when did my mac start", "should i restart"]) {
        return Some(Uptime);
    }
    if (r.any(&["hot", "overheating", "overheat", "overheats", "heat", "heating", "warm", "temperature", "thermal", "burning", "toasty", "fan", "fans"]) && !r.any(&["corner", "corners", "hotspot", "key", "keys", "keyboard", "shortcut"]))
        && (mac_word || r.any(&["fan", "fans", "overheating", "overheat", "overheats", "thermal", "temperature"]) || q)
        && !r.any(&["weather", "outside", "cpu", "water"]).then_some(()).is_some()
    {
        return Some(Heat);
    }
    if r.any_ph(&["login items", "login item", "startup apps", "startup items", "startup programs", "start up apps", "open at login", "opens at login", "open when i log in", "opens when i log in", "opens when i start", "open when i start", "open automatically", "opens automatically", "start automatically", "starts automatically", "launch at login", "launch at startup", "launches at startup", "apps that start", "apps that open", "programs that start", "when i turn on my mac", "when my mac starts", "start with my mac"]) {
        return Some(StartupApps);
    }
    if r.any_ph(&["what apps are open", "what apps are running", "what's running", "whats running", "what is running", "which apps are open", "what apps do i have open", "running apps", "open apps", "list apps that are open", "list running apps", "show running apps", "show open apps", "apps that are open", "apps that are running", "what programs are open", "what programs are running", "what's open", "whats open", "what is open", "what applications are open", "what applications are running", "list open apps"]) && !r.any(&["port", "ports", "server", "servers", "files", "file", "tabs", "windows", "network", "connections", "login", "startup", "say", "commands", "voice"]) {
        return Some(RunningApps);
    }
    // "open activity monitor" asks for the app itself, not OSBox's summary.
    if matches!(r.w.first().map(String::as_str), Some("open" | "launch" | "start" | "run")) && r.any_ph(&["activity monitor", "task manager"]) {
        return None;
    }
    if r.any_ph(&["slow", "slowing", "sluggish", "laggy", "so slow", "running slow", "slowed down", "using my cpu", "using cpu", "using the cpu", "cpu usage", "processor usage", "using memory", "using my memory", "using ram", "using my ram", "using the most memory", "using all my memory", "using all my ram", "using all the memory", "eating my memory", "eating memory", "memory usage", "ram usage", "using the most cpu", "what's using", "whats using", "activity monitor", "high cpu", "speed up my mac", "make my mac faster", "speed up my computer", "make my computer faster", "lagging", "out of memory", "memory pressure", "task manager"])
        && !r.any(&["internet", "wifi", "network", "download", "downloads", "connection", "website", "browser", "typing", "keyboard", "mouse", "trackpad", "pointer", "cursor", "key", "keys", "repeat", "dock", "disk", "storage", "space", "battery", "charging", "boot", "startup", "git", "spotlight", "printer", "bluetooth", "scroll", "scrolling", "port", "safari", "chrome", "firefox", "edge", "arc", "brave", "opera"])
        // A slow backup, a display slow to brighten, "slow down double click": not a slow Mac.
        && !r.any(&["backup", "backups", "time", "machine", "brighten", "bright", "brightness", "click", "double"])
    {
        return Some(Slow);
    }
    if r.any_ph(&["quit everything", "quit all apps", "quit all my apps", "close all apps", "close all my apps", "close everything", "quit all open apps", "close all open apps", "quit all the apps", "close all the apps", "quit every app", "close every app"]) || r.s.trim() == "quit all" {
        return Some(QuitAll);
    }
    // "close spotify": quitting an app by name (not "close the window" or "close the lid").
    if r.starts("close") && !r.any(&["window", "windows", "tab", "tabs", "lid", "finder", "door"]) {
        // (Well-known apps too, so "close spotify" says it isn't open rather than guessing.)
        if let Some(name) = app_after(r, 1).filter(|n| mac::is_app_name(n) || mac::find_app(n).is_some() || mac::well_known(n).is_some()) {
            return Some(Quit(name));
        }
    }
    if r.starts("quit") || r.starts("close app") || r.starts("close the app") {
        let name = app_after(r, 1)?;
        if matches!(name.as_str(), "osbox" | "vim" | "vi" | "nano" | "emacs" | "less" | "man" | "python" | "python3" | "node" | "ssh" | "top" | "htop" | "irb" | "sqlite3" | "mysql" | "psql" | "git" | "smoking" | "my job") {
            return None;
        }
        return Some(Quit(name));
    }

    // ----- 16. About this Mac -----
    if r.any(&["serial"]) && !r.any(&["airpods", "iphone", "phone", "ipad", "watch", "mouse", "keyboard", "charger", "battery", "adapter"]) {
        return Some(Serial);
    }
    if r.any_ph(&["change resolution", "change the resolution", "change my resolution", "change screen resolution", "set resolution", "set the resolution", "adjust resolution", "adjust the resolution", "make my monitor sharper", "make the monitor sharper", "make my screen sharper", "make the screen sharper", "make my display sharper", "sharper", "blurry", "fuzzy", "more space on my screen", "more space on screen", "more room on my screen", "fit more on my screen", "fit more on the screen", "scaled resolution", "higher resolution", "lower resolution", "make everything bigger on screen", "make everything smaller on screen", "make everything on screen bigger", "make everything on screen smaller", "make everything bigger", "make everything smaller", "make things bigger", "make things smaller"]) && !r.any(&["photo", "image", "picture", "video", "pdf", "text", "font", "webcam", "camera", "remote", "sharing", "background", "backgrounds", "facetime", "vision"]) {
        return Some(Resolution);
    }
    if (r.any(&["monitor", "monitors", "displays", "display", "screens", "screen"]) && (r.any(&["connected", "plugged", "attached", "list", "which", "external", "detected", "resolution", "resolutions", "refresh", "hz", "hertz"]) || r.any_ph(&["my monitors", "my displays", "my screens", "how many"])))
        && !r.any(&["off", "sleep", "bright", "brightness", "brighter", "dimmer", "screenshot", "recording", "saver", "time", "sharing", "mirror", "mirroring", "lock", "change", "set", "adjust", "arrange", "keyboard", "zoom", "black", "flickering", "flicker"])
        && q
    {
        return Some(Displays);
    }
    if r.any_ph(&["what's my screen resolution", "what is my screen resolution", "screen resolution", "display resolution", "monitor resolution"]) && !r.any(&["change", "set", "adjust", "make"]) {
        return Some(Displays);
    }
    let macos_word = r.any(&["macos", "osx", "os"]) || r.ph("mac os") || r.ph("os x") || r.ph("operating system");
    if macos_word && (q || r.any(&["version", "which", "running", "current"])) && !r.any(&["update", "updates", "upgrade", "install", "reinstall", "download", "beta", "latest", "newest", "compatible", "support", "supported"]) {
        return Some(MacOs);
    }
    if (r.any_ph(&["what version is my mac", "which version is my mac", "software version", "system version", "build number", "what version of mac", "which version of mac"])) && !r.any(&["update", "upgrade"]) {
        return Some(MacOs);
    }
    if (r.any(&["ram", "memory"]) && (r.any_ph(&["how much", "how many gb", "how many gigabytes", "how big", "amount of", "size of", "do i have", "does my mac have", "does this mac have", "is installed", "installed", "total", "my ram"]) || r.s.trim() == "ram"))
        && !r.any(&["using", "used", "uses", "free", "left", "available", "hog", "hogs", "eating", "today", "pressure", "leak", "photo", "photos", "card", "stick", "usb"])
    {
        return Some(MemoryStorage);
    }
    if r.any_ph(&["how big is my drive", "how big is my disk", "how big is my hard drive", "size of my drive", "size of my disk", "storage capacity", "how much storage does my mac have", "how much storage does this mac have", "total storage", "disk size", "drive size", "ssd size", "how big is my ssd"]) {
        return Some(MemoryStorage);
    }
    if r.any_ph(&["about this mac", "about my mac", "what mac do i have", "what mac is this", "which mac do i have", "which mac is this", "what kind of mac", "what type of mac", "what model is my mac", "what model mac", "mac model", "model of my mac", "model of mac", "what macbook", "which macbook", "what imac", "how old is my mac", "how old is this mac", "what year is my mac", "year is my mac", "when was my mac made", "what chip", "which chip", "what processor", "which processor", "what cpu", "intel or apple", "apple silicon or intel", "is my mac intel", "do i have an m1", "do i have apple silicon", "my mac specs", "mac specs", "specs of my mac", "my specs", "system info", "system information", "hardware info", "computer specs", "what computer do i have", "what laptop do i have", "which model is my mac", "my mac's model", "my macs model"]) {
        return Some(Model);
    }

    // ----- 25. Accounts and users -----
    if (r.has("guest") && !r.any(&["wifi", "network", "qr", "password", "internet"])) || r.any_ph(&["let my friend use my mac", "let someone use my mac", "let someone else use my mac", "let my friend use my computer", "let a friend use my mac", "let someone borrow my mac", "lend my mac", "friend use my mac", "kid use my mac", "someone else to use my mac"]) {
        return Some(Guest);
    }
    let pw = r.any(&["password", "passwords", "passcode"]);
    if pw && r.any(&["saved", "stored", "remembered", "keychain", "all", "my"]) && r.any(&["show", "see", "find", "view", "where", "open", "list", "manage", "look", "saved"]) && !r.any(&["wifi", "network", "change", "reset", "login", "forgot", "git", "github", "zip", "pdf"]) && r.any(&["passwords", "saved", "stored", "keychain"]) {
        return Some(SavedPasswords);
    }
    if r.any(&["keychain"]) && r.any(&["open", "show", "see", "where"]) || r.any_ph(&["open passwords", "passwords app", "open the passwords app", "password manager"]) {
        return Some(SavedPasswords);
    }
    if pw && r.any(&["change", "reset", "new", "update"]) && !r.any(&["wifi", "network", "email", "gmail", "apple", "icloud", "git", "github", "router", "website", "zip", "pdf", "keychain", "admin", "root", "sudo"]) && (r.any(&["login", "mac", "computer", "account", "user", "my", "laptop"])) {
        return Some(ChangePassword);
    }
    if r.any_ph(&["am i an admin", "am i admin", "am i the admin", "am i an administrator", "am i administrator", "do i have admin", "i have admin rights", "admin rights", "admin access", "administrator rights", "administrator access", "can i install things", "can i install apps", "can i install software", "can i install programs", "allowed to install", "is my account an admin", "is my account admin", "is my account an administrator", "standard user or admin", "admin or standard", "am i a standard user", "admin privileges", "administrator privileges"]) {
        return Some(IsAdmin);
    }
    if r.any_ph(&["what accounts are on", "which accounts are on", "what users are on", "which users are on", "list users", "list the users", "list accounts", "list user accounts", "user accounts", "who else uses this mac", "who else uses my mac", "who has an account", "other accounts", "other users", "how many users", "how many accounts", "all users", "all accounts on this mac", "show users", "show accounts", "accounts on this mac", "accounts on my mac", "users on this mac", "users on my mac"]) && !r.any(&["email", "mail", "internet", "google", "icloud", "add", "create", "delete", "remove", "git"]) {
        return Some(Users);
    }
    if r.any_ph(&["account name", "user name", "username", "my login name", "whoami", "who am i", "logged in as", "which account am i", "what account am i", "which user am i", "what user am i", "my short name", "my account", "short name", "home folder name", "my user"]) && !r.any(&["git", "github", "apple", "icloud", "email", "gmail", "google", "password", "delete", "change", "rename", "admin", "administrator", "install", "passkey", "passkeys", "sync", "syncs"]) {
        return Some(WhoAmI);
    }
    None
}

// ---------------------------------------------------------------------------
// Start and run
// ---------------------------------------------------------------------------

fn confirm(text: impl Into<String>, a: Action) -> Result<Outcome, String> {
    Ok(Outcome::Confirm { text: text.into(), act: Act::System(a) })
}

/// First step: run read-only and reversible actions; return Outcome::Confirm for
/// ⚠️ (deletes/changes data), 🌐 (internet) and 🔐 (admin) actions.
pub fn start(a: Action, ctx: &Context) -> Result<Outcome, String> {
    use Action::*;
    match a {
        ForceQuit(name) => {
            let apps = running_apps()?;
            let Some(app) = match_app(&apps, &name) else {
                return Err(not_running(&name, &apps));
            };
            confirm(
                format!("Force quit {}?\n\nForce quit closes it immediately. Anything you haven't saved in {} will be lost. You can open it again afterwards.", app.name, app.name),
                ForceQuit(app.name.clone()),
            )
        }
        QuitAll => {
            let all = running_apps()?;
            let apps = quittable(&all);
            if apps.is_empty() {
                return done("No other apps are open.", "NSWorkspace runningApplications");
            }
            confirm(
                format!("Quit these {} apps?\n\n  {}\n\nEach one closes normally: an app with unsaved work asks you to save first. Finder and the app you're using OSBox from stay open.", apps.len(), apps.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ")),
                QuitAll,
            )
        }
        Frozen => frozen_start(),
        SleepNow => confirm("Put your Mac to sleep now?\n\nYour apps and documents stay open. Press a key or click to wake it.", SleepNow),
        SleepIn(m) => confirm(
            format!("Put your Mac to sleep in {} (around {})?\n\nYour apps stay open. To cancel before then, say “cancel the sleep timer” or “undo”.", minutes_text(m), clock_in(m as u64 * 60)),
            SleepIn(m),
        ),
        Power(kind) => {
            let what = match kind {
                PowerKind::Restart => "Restart your Mac?\n\nAll apps close and the Mac starts again. Apps with unsaved work will ask you to save first.",
                PowerKind::ShutDown => "Shut down your Mac?\n\nAll apps close and the Mac turns off. Apps with unsaved work will ask you to save first.",
                PowerKind::LogOut => "Log out of your account?\n\nAll your apps close and the Mac goes back to the login screen. Apps with unsaved work will ask you to save first.",
            };
            confirm(what, Power(kind))
        }
        Schedule(s) => {
            let current = repeating_schedule();
            let replaced = if current.is_empty() {
                String::new()
            } else {
                format!("\n\nThis replaces the schedule you have now:\n  {}", current.join("\n  "))
            };
            confirm(
                format!("{}{replaced}\n\nmacOS asks for your administrator password. To remove it later, say “cancel the power schedule” or “undo”.{}", sched_text(&s), if s.kind == SchedKind::ShutDown { "\nIf an app has unsaved work at that time, the Mac may wait instead of shutting down." } else { "" }),
                Schedule(s),
            )
        }
        ScheduleCancel => {
            let current = repeating_schedule();
            if current.is_empty() {
                return done("Your Mac has no repeating power schedule, so there is nothing to cancel.", "pmset -g sched");
            }
            confirm(format!("Remove your Mac's repeating power schedule?\n  {}\n\nmacOS asks for your administrator password.", current.join("\n  ")), ScheduleCancel)
        }
        FinderStuck => confirm("Restart Finder?\n\nFinder closes and opens again by itself in a few seconds. Its windows close, and a copy that is in progress stops. Your files are not affected.", FinderStuck),
        DockStuck(menu) => confirm(
            if menu {
                "Restart the menu bar?\n\nThe menu bar and its icons disappear for a moment and come back by themselves. Your apps keep running."
            } else {
                "Restart the Dock?\n\nThe Dock disappears for a moment and comes back by itself. Your apps and windows keep running."
            },
            DockStuck(menu),
        ),
        SoundRestart => confirm("Restart the Mac's sound system?\n\nSound stops for a second and comes back. Apps that are playing sound may need to start playing again. macOS asks for your administrator password.", SoundRestart),
        other => run(other, ctx),
    }
}

/// Runs the action (after Apply when start asked for confirmation).
pub fn run(a: Action, _ctx: &Context) -> Result<Outcome, String> {
    use Action::*;
    match a {
        Slow => slow(),
        Quit(name) => quit(&name, false),
        QuitAll => {
            let all = running_apps()?;
            let apps = quittable(&all);
            let mut closed = vec![];
            for app in &apps {
                let script = format!("ObjC.import('AppKit'); var a = $.NSRunningApplication.runningApplicationWithProcessIdentifier({}); (a.isNil() ? 'gone' : (a.terminate ? 'ok' : 'refused'))", app.pid);
                if mac::jxa(&script).map(|a| a.trim() != "refused").unwrap_or(false) {
                    closed.push(app.name.clone());
                }
            }
            done(format!("Asked {} apps to quit: {}.\nAny app with unsaved work is waiting for you to save.", closed.len(), closed.join(", ")), "NSRunningApplication terminate for each open app")
        }
        ForceQuit(name) => quit(&name, true),
        RunningApps => list_running(),
        BatteryLevel => battery_level(),
        BatteryHealth => battery_health(),
        Charger => charger(),
        BatteryDrain => battery_drain(),
        Uptime => uptime(),
        Heat => heat(),
        KeepAwake(m) => keep_awake(m),
        KeepAwakeStop => keep_awake_stop(),
        SleepNow => {
            mac::cmd("/usr/bin/pmset", &["sleepnow"])?;
            journal::record("system", "Put the Mac to sleep", Value::Null)?;
            done("Your Mac is going to sleep. Press a key or click to wake it.", "pmset sleepnow")
        }
        SleepIn(m) => sleep_in(m),
        SleepTimerCancel => sleep_cancel(),
        DisplayOff => {
            mac::cmd("/usr/bin/pmset", &["displaysleepnow"])?;
            done("Turned the screen off. Move the mouse or press a key to turn it back on. Your apps keep running.", "pmset displaysleepnow")
        }
        Lock => lock(),
        Power(kind) => power(kind),
        WhyRestart => why_restart(),
        Crashes => crashes(),
        StartupApps => guide(
            "com.apple.LoginItems-Settings.extension",
            "General › Login Items & Extensions",
            &format!("The apps under “Open at Login” start every time you log in: select one and click the minus button to stop it. Apps under “Allow in the Background” can be switched off there too.{}", launch_agents_note()),
        ),
        Schedule(s) => schedule(&s),
        ScheduleShow => schedule_show(),
        ScheduleCancel => schedule_cancel(),
        ChargeLimit => guide(
            "com.apple.Battery-Settings.extension",
            "Battery",
            "Click the ⓘ next to Battery Health (or “Charging”) and choose a charge limit such as 80%, or turn on Optimized Battery Charging. Keeping the battery below 100% helps it last longer.",
        ),
        MemoryHistory => memory_history(),
        Model => model(),
        MacOs => macos(),
        MemoryStorage => memory_storage(),
        Serial => serial(),
        Displays => displays(),
        Resolution => {
            let now = display_list().ok().and_then(|d| d.into_iter().find(|x| x.main).or(None)).map(|d| format!(" Your main screen now looks like {}.", d.looks_like)).unwrap_or_default();
            guide(
                "com.apple.Displays-Settings.extension",
                "Displays",
                &format!("Select the screen, then pick “Larger Text” to make everything bigger or “More Space” to fit more. For the sharpest picture on an external monitor, choose the option marked Default.{now}"),
            )
        }
        WhoAmI => who_am_i(),
        IsAdmin => is_admin(),
        Users => users(),
        ChangePassword => guide(
            "com.apple.Touch-ID-Settings.extension",
            "Touch ID & Password",
            "Next to “Password”, click Change… and type your old password, then the new one twice. Your Mac's keychain password changes with it.",
        ),
        SavedPasswords => saved_passwords(),
        Guest => guide(
            "com.apple.Users-Groups-Settings.extension",
            "Users & Groups",
            "Click the ⓘ next to Guest User and turn on “Allow guests to log in to this computer”. Your friend then picks Guest User at the login screen, and everything they do is erased when they log out.",
        ),
        Frozen => frozen_start(),
        FinderStuck => relaunch(&["Finder"], "Finder"),
        DockStuck(true) => relaunch(&["SystemUIServer", "ControlCenter"], "The menu bar"),
        DockStuck(false) => relaunch(&["Dock"], "The Dock"),
        NoSound => no_sound(),
        SoundRestart => sound_restart(),
        Camera => camera(),
        InputDevices => input_devices(),
        SafeMode => done(safe_mode_text(apple_silicon()), "sysctl hw.optional.arm64"),
        Reinstall => done(reinstall_text(apple_silicon()), "sysctl hw.optional.arm64"),
    }
}

/// The phrase to type for this action, used to answer "how do I …".
pub fn say_it(a: &Action) -> Option<String> {
    use Action::*;
    Some(match a {
        Slow => "why is my mac slow".into(),
        Quit(n) => format!("quit {n}"),
        QuitAll => "quit all my apps".into(),
        ForceQuit(n) => format!("force quit {n}"),
        RunningApps => "what apps are open".into(),
        BatteryLevel => "how much battery".into(),
        BatteryHealth => "is my battery healthy".into(),
        Charger => "is my charger working".into(),
        BatteryDrain => "what's using battery".into(),
        Uptime => "when did I last restart".into(),
        Heat => "why is my mac hot".into(),
        KeepAwake(Some(m)) => format!("keep my mac awake for {}", minutes_text(*m)),
        KeepAwake(None) => "keep my mac awake until I say stop".into(),
        KeepAwakeStop => "stop keeping my mac awake".into(),
        SleepNow => "put my mac to sleep".into(),
        SleepIn(m) => format!("sleep in {}", minutes_text(*m)),
        SleepTimerCancel => "cancel the sleep timer".into(),
        DisplayOff => "turn off the screen".into(),
        Lock => "lock my mac".into(),
        Power(PowerKind::Restart) => "restart my mac".into(),
        Power(PowerKind::ShutDown) => "shut down my mac".into(),
        Power(PowerKind::LogOut) => "log out".into(),
        WhyRestart => "why did my mac restart".into(),
        Crashes => "which apps keep crashing".into(),
        StartupApps => "what opens when I log in".into(),
        Schedule(s) => format!(
            "{} every {} at {}",
            match s.kind {
                SchedKind::ShutDown => "turn off",
                SchedKind::Sleep => "sleep",
                SchedKind::On => "turn on",
            },
            match s.days.as_str() {
                "MTWRF" => "weekday",
                "SU" => "weekend day",
                _ => "day",
            },
            clock_text(s.hour, s.minute)
        ),
        ScheduleShow => "show my power schedule".into(),
        ScheduleCancel => "cancel the power schedule".into(),
        ChargeLimit => "stop charging at 80%".into(),
        MemoryHistory => "what's been using memory today".into(),
        Model => "what mac do I have".into(),
        MacOs => "what macOS am I on".into(),
        MemoryStorage => "how much ram do I have".into(),
        Serial => "what's my serial number".into(),
        Displays => "what monitors are connected".into(),
        Resolution => "change resolution".into(),
        WhoAmI => "what's my account name".into(),
        IsAdmin => "am I an admin".into(),
        Users => "what accounts are on this mac".into(),
        ChangePassword => "change my login password".into(),
        SavedPasswords => "show my saved passwords".into(),
        Guest => "let my friend use my mac".into(),
        Frozen => "everything is stuck".into(),
        FinderStuck => "restart Finder".into(),
        DockStuck(true) => "restart the menu bar".into(),
        DockStuck(false) => "restart the dock".into(),
        NoSound => "my sound isn't working".into(),
        SoundRestart => "restart the sound system".into(),
        Camera => "camera not working".into(),
        InputDevices => "mouse not working".into(),
        SafeMode => "start in safe mode".into(),
        Reinstall => "reinstall macOS".into(),
    })
}

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn minutes_text(m: u32) -> String {
    match (m / 60, m % 60) {
        (0, m) => format!("{m} minute{}", if m == 1 { "" } else { "s" }),
        (h, 0) => format!("{h} hour{}", if h == 1 { "" } else { "s" }),
        (h, m) => format!("{h} hour{} {m} minute{}", if h == 1 { "" } else { "s" }, if m == 1 { "" } else { "s" }),
    }
}

pub fn clock_text(hour: u8, minute: u8) -> String {
    let (h12, ampm) = match hour {
        0 => (12, "AM"),
        1..=11 => (hour, "AM"),
        12 => (12, "PM"),
        _ => (hour - 12, "PM"),
    };
    format!("{h12}:{minute:02} {ampm}")
}

/// Local time `secs` from now, e.g. "today 15:45".
fn clock_in(secs: u64) -> String {
    files::when(now_secs() + secs)
}

fn duration_text(secs: u64) -> String {
    let days = secs / 86400;
    let hours = (secs % 86400) / 3600;
    let mins = (secs % 3600) / 60;
    if days > 0 {
        format!("{days} day{} {hours} hour{}", if days == 1 { "" } else { "s" }, if hours == 1 { "" } else { "s" })
    } else if hours > 0 {
        format!("{hours} hour{} {mins} minute{}", if hours == 1 { "" } else { "s" }, if mins == 1 { "" } else { "s" })
    } else {
        format!("{mins} minute{}", if mins == 1 { "" } else { "s" })
    }
}

fn gb(bytes: u64) -> String {
    let g = bytes as f64 / 1e9;
    if g >= 100.0 {
        format!("{g:.0} GB")
    } else {
        format!("{g:.1} GB")
    }
}

fn mem_text(kb: u64) -> String {
    let b = kb as f64 * 1024.0;
    if b >= 1e9 {
        format!("{:.1} GB", b / 1e9)
    } else {
        format!("{:.0} MB", b / 1e6)
    }
}

/// Opens a Settings page and adds one sentence on what to click.
fn guide(pane: &str, label: &str, what: &str) -> Result<Outcome, String> {
    match mac::open_settings(pane, label)? {
        Outcome::Done { text, debug } => done(format!("{text}\n{what}"), debug),
        other => Ok(other),
    }
}

fn system_profiler(kind: &str) -> Result<Value, String> {
    let text = mac::cmd("/usr/sbin/system_profiler", &["-json", kind])?;
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("Couldn't read system information: {e}"))?;
    Ok(v[kind].clone())
}

fn sysctl(name: &str) -> Option<String> {
    mac::cmd("/usr/sbin/sysctl", &["-n", name]).ok()
}

fn apple_silicon() -> bool {
    sysctl("hw.optional.arm64").is_some_and(|v| v.trim() == "1")
}

/// Starts a detached background process in its own process group, so it keeps
/// running after OSBox's request finishes. A thread reaps it when it exits.
fn spawn_detached(program: &str, args: &[&str]) -> Result<u32, String> {
    let mut child = Command::new(program)
        .args(args)
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("Couldn't start it: {e}"))?;
    let pid = child.id();
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(pid)
}

/// pgrep pattern written so it never matches its own command line (the "[e]" trick).
fn running_marker(pattern: &str) -> bool {
    mac::cmd("/usr/bin/pgrep", &["-f", pattern]).is_ok_and(|s| !s.trim().is_empty())
}

fn stop_marker(pattern: &str) -> bool {
    mac::cmd("/usr/bin/pkill", &["-f", pattern]).is_ok()
}

fn data_dir() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| files::home().join("Library/Application Support")).join("osbox")
}

// ---------------------------------------------------------------------------
// Processes and apps
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Proc {
    pub pid: u32,
    pub cpu: f32,
    pub rss_kb: u64,
    pub path: String,
}

/// Parses `ps -Axo pid=,pcpu=,rss=,comm=` (the path may contain spaces).
pub fn parse_ps(text: &str) -> Vec<Proc> {
    text.lines()
        .filter_map(|line| {
            let mut rest = line.trim_start();
            let mut field = || {
                let end = rest.find(char::is_whitespace)?;
                let f = &rest[..end];
                rest = rest[end..].trim_start();
                Some(f)
            };
            let pid = field()?.parse().ok()?;
            let cpu = field()?.parse().ok()?;
            let rss_kb = field()?.parse().ok()?;
            let path = rest.trim().to_string();
            (!path.is_empty()).then_some(Proc { pid, cpu, rss_kb, path })
        })
        .collect()
}

fn processes() -> Result<Vec<Proc>, String> {
    Ok(parse_ps(&mac::cmd("/bin/ps", &["-Axo", "pid=,pcpu=,rss=,comm="])?))
}

/// "Google Chrome" for any process inside Google Chrome.app; otherwise the program name.
pub fn app_of(path: &str) -> String {
    if let Some(i) = path.find(".app/") {
        let before = &path[..i];
        return before.rsplit('/').next().unwrap_or(before).to_string();
    }
    if let Some(stripped) = path.strip_suffix(".app") {
        return stripped.rsplit('/').next().unwrap_or(stripped).to_string();
    }
    path.rsplit('/').next().unwrap_or(path).to_string()
}

/// Plain names for busy macOS background processes.
pub fn friendly(name: &str) -> String {
    let label = match name {
        "kernel_task" => "macOS itself (kernel_task: also slows the Mac down to cool it)",
        "WindowServer" => "drawing the screen (WindowServer)",
        "mds" | "mds_stores" | "mdworker" | "mdworker_shared" | "mdsync" => "Spotlight search indexing",
        "backupd" | "backupd-helper" => "Time Machine backup",
        "photoanalysisd" | "photolibraryd" | "mediaanalysisd" => "Photos analysing your pictures",
        "bird" | "cloudd" | "fileproviderd" => "iCloud syncing",
        "softwareupdated" | "softwareupdate" => "macOS software update",
        "XProtect" | "XprotectService" | "MRT" | "syspolicyd" => "macOS security scan",
        "coreaudiod" => "the sound system",
        "launchd" => "macOS startup manager (launchd)",
        "trustd" => "macOS certificate checks",
        "nsurlsessiond" => "background downloads",
        "com.apple.WebKit.WebContent" | "com.apple.WebKit.GPU" => "Safari or web content",
        _ => return name.to_string(),
    };
    label.to_string()
}

/// Sums CPU and memory per app (helpers count towards their app). Sorted by CPU.
pub fn by_app(procs: &[Proc]) -> Vec<(String, f32, u64)> {
    let mut map: HashMap<String, (f32, u64)> = HashMap::new();
    for p in procs {
        let name = app_of(&p.path);
        if matches!(name.as_str(), "ps" | "osbox" | "osascript" | "top" | "system_profiler") {
            continue;
        }
        let e = map.entry(name).or_default();
        e.0 += p.cpu;
        e.1 += p.rss_kb;
    }
    let mut v: Vec<_> = map.into_iter().map(|(n, (c, m))| (n, c, m)).collect();
    v.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    v
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunApp {
    pub name: String,
    pub pid: i32,
    pub bundle: String,
    pub active: bool,
}

const RUNNING_APPS_JS: &str = r#"ObjC.import("AppKit");
var a = $.NSWorkspace.sharedWorkspace.runningApplications; var out = [];
for (var i = 0; i < a.count; i++) { var x = a.objectAtIndex(i);
  if (x.activationPolicy != 0) continue;
  var n = x.localizedName; var b = x.bundleIdentifier;
  out.push((n.isNil() ? "" : n.js) + "\t" + x.processIdentifier + "\t" + (b.isNil() ? "" : b.js) + "\t" + x.isActive); }
out.join("\n")"#;

pub fn parse_running(text: &str) -> Vec<RunApp> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            let name = f.next()?.trim().to_string();
            let pid = f.next()?.trim().parse().ok()?;
            let bundle = f.next().unwrap_or("").to_string();
            let active = f.next().is_some_and(|x| x.trim() == "true");
            (!name.is_empty()).then_some(RunApp { name, pid, bundle, active })
        })
        .collect()
}

/// Apps with a Dock icon (regular apps), via NSWorkspace. Needs no permission.
fn running_apps() -> Result<Vec<RunApp>, String> {
    Ok(parse_running(&mac::jxa(RUNNING_APPS_JS)?))
}

/// The open apps "quit everything" closes: not Finder, OSBox itself, or the
/// terminal or editor OSBox is being used from.
fn quittable(apps: &[RunApp]) -> Vec<&RunApp> {
    let host = std::env::var("TERM_PROGRAM").unwrap_or_default().to_lowercase();
    apps.iter()
        .filter(|a| {
            let n = a.name.to_lowercase();
            a.bundle != "com.apple.finder" && !n.starts_with("osbox") && !(matches!(n.as_str(), "terminal" | "iterm2" | "iterm" | "code" | "visual studio code" | "cursor" | "warp" | "ghostty") && !host.is_empty())
        })
        .collect()
}

/// Common nicknames for app names.
fn alias(name: &str) -> &str {
    match name {
        "chrome" => "google chrome",
        "zoom" => "zoom.us",
        "teams" => "microsoft teams",
        "word" => "microsoft word",
        "excel" => "microsoft excel",
        "powerpoint" => "microsoft powerpoint",
        "outlook" => "microsoft outlook",
        "vs code" | "vscode" | "visual studio code" => "code",
        "settings" | "system preferences" => "system settings",
        "itunes" => "music",
        "edge" => "microsoft edge",
        "docker" => "docker desktop",
        _ => name,
    }
}

pub fn match_app<'a>(apps: &'a [RunApp], wanted: &str) -> Option<&'a RunApp> {
    let wanted = wanted.trim().to_lowercase();
    let wanted = alias(&wanted).to_string();
    let lower = |a: &RunApp| a.name.to_lowercase();
    apps.iter()
        .find(|a| lower(a) == wanted)
        .or_else(|| apps.iter().find(|a| lower(a).starts_with(&wanted)))
        .or_else(|| (wanted.len() >= 3).then(|| apps.iter().find(|a| lower(a).contains(&wanted))).flatten())
        .or_else(|| (wanted.len() >= 3).then(|| apps.iter().find(|a| a.bundle.to_lowercase().contains(&wanted.replace(' ', "")))).flatten())
}

fn not_running(name: &str, apps: &[RunApp]) -> String {
    let mut names: Vec<&str> = apps.iter().map(|a| a.name.as_str()).collect();
    names.sort_unstable();
    format!(
        "I can't find an open app called “{name}”.{}",
        if names.is_empty() { String::new() } else { format!(" Open apps: {}.", names.join(", ")) }
    )
}

fn pid_alive(pid: i32) -> bool {
    mac::cmd("/bin/ps", &["-p", &pid.to_string(), "-o", "pid="]).is_ok_and(|s| !s.trim().is_empty())
}

fn quit(name: &str, force: bool) -> Result<Outcome, String> {
    let apps = running_apps()?;
    let Some(app) = match_app(&apps, name) else {
        return Err(not_running(name, &apps));
    };
    if app.bundle == "com.apple.finder" && force {
        return relaunch(&["Finder"], "Finder");
    }
    let script = format!(
        "ObjC.import('AppKit'); var a = $.NSRunningApplication.runningApplicationWithProcessIdentifier({}); (a.isNil() ? 'gone' : (a.{} ? 'ok' : 'refused'))",
        app.pid,
        if force { "forceTerminate" } else { "terminate" }
    );
    let answer = mac::jxa(&script)?;
    let trace = format!("NSRunningApplication {} pid {} ({})", if force { "forceTerminate" } else { "terminate" }, app.pid, app.name);
    if answer == "gone" {
        return done(format!("{} has already closed.", app.name), trace);
    }
    for _ in 0..10 {
        if !pid_alive(app.pid) {
            break;
        }
        thread::sleep(Duration::from_millis(300));
    }
    let still = pid_alive(app.pid);
    if force {
        if still {
            return Err(format!("{} didn't close. Press Option-Command-Esc, select it and click Force Quit. If the whole Mac is stuck, hold the power button for 10 seconds.", app.name));
        }
        journal::record("system", &format!("Force quit {}", app.name), Value::Null)?;
        return done(format!("Force quit {}. You can open it again whenever you like (say “open {}”).", app.name, app.name), trace);
    }
    if still {
        return done(
            format!("Asked {} to quit. It's still open: it may be asking you to save something, so look at its window. If it's frozen, say “force quit {}”.", app.name, app.name),
            trace,
        );
    }
    journal::record("system", &format!("Quit {}", app.name), Value::Null)?;
    done(format!("Quit {}.", app.name), trace)
}

fn list_running() -> Result<Outcome, String> {
    let apps = running_apps()?;
    if apps.is_empty() {
        return done("No apps are open apart from background services.", "NSWorkspace runningApplications");
    }
    let procs = processes().unwrap_or_default();
    let usage = by_app(&procs);
    let mut lines = vec![format!("{} apps are open:", apps.len())];
    let mut sorted = apps.clone();
    sorted.sort_by_key(|a| a.name.to_lowercase());
    for a in &sorted {
        let group = procs.iter().find(|p| p.pid as i32 == a.pid).map(|p| app_of(&p.path)).unwrap_or_else(|| a.name.clone());
        let mem = usage.iter().find(|(n, _, _)| *n == group).map(|(_, _, m)| format!(" — {}", mem_text(*m))).unwrap_or_default();
        lines.push(format!("  {}{}{}", a.name, if a.active { " (in front)" } else { "" }, mem));
    }
    lines.push("\nTo close one, say “quit” and its name, for example “quit Safari”.".into());
    done(lines.join("\n"), "NSWorkspace runningApplications; ps -Axo pid,pcpu,rss,comm")
}

/// Memory pressure: 1 normal, 2 warning, 4 critical.
fn memory_pressure() -> (u8, Option<String>) {
    let level = sysctl("kern.memorystatus_vm_pressure_level").and_then(|v| v.trim().parse().ok()).unwrap_or(1);
    let swap = sysctl("vm.swapusage").and_then(|s| parse_swap_used(&s));
    (level, swap)
}

/// "total = 4096.00M  used = 2647.69M  free = …" → "2.6 GB".
pub fn parse_swap_used(text: &str) -> Option<String> {
    let used = text.split("used = ").nth(1)?.split_whitespace().next()?;
    let mb: f64 = used.trim_end_matches('M').parse().ok()?;
    Some(if mb >= 1000.0 { format!("{:.1} GB", mb / 1000.0) } else { format!("{mb:.0} MB") })
}

fn boot_time() -> Option<u64> {
    parse_boottime(&sysctl("kern.boottime")?)
}

/// "{ sec = 1794713268, usec = 228095 } Sat Nov 14 …" → 1794713268.
pub fn parse_boottime(text: &str) -> Option<u64> {
    text.split("sec = ").nth(1)?.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

fn disk_free() -> Option<(u64, u64)> {
    let text = mac::cmd("/usr/sbin/diskutil", &["info", "/"]).ok()?;
    parse_disk(&text)
}

/// (total, free) bytes from `diskutil info /`.
pub fn parse_disk(text: &str) -> Option<(u64, u64)> {
    let bytes = |key: &str| -> Option<u64> {
        let line = text.lines().find(|l| l.trim_start().starts_with(key))?;
        let inside = line.split('(').nth(1)?;
        inside.split_whitespace().next()?.parse().ok()
    };
    let total = bytes("Container Total Space:").or_else(|| bytes("Disk Size:"))?;
    let free = bytes("Container Free Space:").or_else(|| bytes("Volume Free Space:"))?;
    Some((total, free))
}

fn slow() -> Result<Outcome, String> {
    let procs = processes()?;
    let usage = by_app(&procs);
    let mut lines = vec!["Here's what is using your Mac right now.".to_string(), "\nBusiest (processor):".into()];
    for (name, cpu, _) in usage.iter().filter(|u| u.1 >= 1.0).take(5) {
        lines.push(format!("  {} — {:.0}%{}", friendly(name), cpu, if *cpu >= 80.0 { " (very busy)" } else { "" }));
    }
    if usage.first().is_none_or(|u| u.1 < 1.0) {
        lines.push("  Nothing is busy right now.".into());
    }
    let mut by_mem = usage.clone();
    by_mem.sort_by(|a, b| b.2.cmp(&a.2));
    lines.push("\nUsing the most memory:".into());
    for (name, _, mem) in by_mem.iter().take(5) {
        lines.push(format!("  {} — {}", friendly(name), mem_text(*mem)));
    }
    let (pressure, swap) = memory_pressure();
    let total_ram = sysctl("hw.memsize").and_then(|v| v.trim().parse::<u64>().ok());
    lines.push(String::new());
    lines.push(match pressure {
        4 => "Memory: your Mac is very short of memory, which makes everything slow. Quit apps you aren't using (the ones at the top of the memory list).".into(),
        2 => "Memory: getting tight. Quitting an app or two you aren't using will help.".into(),
        _ => format!("Memory: fine{}.", total_ram.map(|t| format!(" ({} GB installed)", t / (1024 * 1024 * 1024))).unwrap_or_default()),
    });
    if let Some(s) = swap.filter(|_| pressure > 1) {
        lines.push(format!("macOS is using {s} of disk as extra memory."));
    }
    let mut tips = vec![];
    if let Some((name, cpu, _)) = usage.first().filter(|u| u.1 >= 80.0) {
        if friendly(name) != *name {
            if name == "kernel_task" {
                tips.push(format!("kernel_task at {cpu:.0}% usually means the Mac is hot and slowing itself down to cool off."));
            } else {
                tips.push(format!("{} is macOS doing background work. It finishes by itself; leaving the Mac on and plugged in lets it finish sooner.", friendly(name)));
            }
        } else if !matches!(name.as_str(), "kernel_task" | "WindowServer") {
            tips.push(format!("{} is working very hard. If you don't need it now, say “quit {}”; if it's stuck, say “{} is frozen”.", friendly(name), name, name));
        } else if name == "kernel_task" {
            tips.push(format!("kernel_task at {cpu:.0}% usually means the Mac is hot and slowing itself down to cool off."));
        }
    }
    if let Some(boot) = boot_time() {
        let up = now_secs().saturating_sub(boot);
        if up > 7 * 86400 {
            tips.push(format!("Your Mac has been on for {} without a restart. Restarting clears out memory and often speeds things up (say “restart my mac”).", duration_text(up)));
        }
    }
    if let Some((total, free)) = disk_free() {
        if total > 0 && free * 10 < total {
            tips.push(format!("Your disk is almost full ({} free). A nearly full disk slows the Mac down; say “what's taking up space”.", gb(free)));
        }
    }
    if !tips.is_empty() {
        lines.push("\nSuggestions:".into());
        lines.extend(tips.into_iter().map(|t| format!("  • {t}")));
    }
    done(lines.join("\n"), "ps -Axo pid,pcpu,rss,comm; sysctl kern.memorystatus_vm_pressure_level vm.swapusage kern.boottime; diskutil info /")
}

fn frozen_start() -> Result<Outcome, String> {
    let guidance = "If you can't click anything: press Option-Command-Esc to open Force Quit, pick the app and click Force Quit.\nIf even that doesn't respond, hold the power button for about 10 seconds until the Mac turns off, wait a moment, then turn it on again. You may lose unsaved work in open apps.";
    let apps = running_apps().unwrap_or_default();
    let procs = processes().unwrap_or_default();
    let usage = by_app(&procs);
    // Group name (from the .app folder) → the name the user sees in the Dock.
    let shown: HashMap<String, String> = apps
        .iter()
        .filter_map(|a| procs.iter().find(|p| p.pid as i32 == a.pid).map(|p| (app_of(&p.path), a.name.clone())))
        .collect();
    let worst = usage
        .iter()
        .filter(|(n, cpu, _)| *cpu >= 90.0 && shown.contains_key(n) && n != "Finder")
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(n, cpu, _)| (shown[n].clone(), *cpu));
    if let Some((name, cpu)) = worst {
        return confirm(
            format!("{name} is working very hard right now ({cpu:.0}% of a processor core), so it may be what's stuck. If a different app is frozen, cancel and say “force quit” and its name.\n\nForce quit {name}? Anything unsaved in {name} will be lost.\n\n{guidance}"),
            Action::ForceQuit(name.clone()),
        );
    }
    let (pressure, _) = memory_pressure();
    let mem_note = if pressure >= 2 {
        "Your Mac is short of memory, which can make every app stall. Quit apps you aren't using; say “why is my mac slow” to see which use the most.\n\n"
    } else {
        "No app is using an unusual amount of processor right now.\n\n"
    };
    done(format!("{mem_note}{guidance}\nTo force quit one app, say “force quit” and its name."), "ps; NSWorkspace runningApplications; sysctl kern.memorystatus_vm_pressure_level")
}

/// Kills a macOS UI process that launchd restarts at once (Finder, Dock, SystemUIServer).
fn relaunch(procs: &[&str], label: &str) -> Result<Outcome, String> {
    let mut ran = vec![];
    for p in procs {
        if mac::cmd("/usr/bin/killall", &[p]).is_ok() {
            ran.push(format!("killall {p}"));
        }
    }
    if ran.is_empty() {
        return Err(format!("{label} wasn't running, so there was nothing to restart. It normally starts by itself; if it doesn't come back, restart your Mac."));
    }
    let main = procs[0];
    let mut back = false;
    for _ in 0..16 {
        thread::sleep(Duration::from_millis(500));
        if mac::cmd("/usr/bin/pgrep", &["-x", main]).is_ok() {
            back = true;
            break;
        }
    }
    journal::record("system", &format!("Restarted {}", label.trim_start_matches("The ").to_string()), Value::Null)?;
    done(
        if back {
            format!("{label} restarted and is working again.")
        } else {
            format!("{label} was restarted but hasn't come back yet. Give it a few seconds; if it stays missing, restart your Mac.")
        },
        ran.join("; "),
    )
}

// ---------------------------------------------------------------------------
// Battery and power
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Batt {
    pub source: String,
    pub percent: u8,
    pub state: String,
    pub remaining: Option<String>,
}

/// Parses `pmset -g batt`. None on Macs without a battery.
pub fn parse_batt(text: &str) -> Option<Batt> {
    let source = text.lines().next()?.split('\'').nth(1).unwrap_or("").to_string();
    let line = text.lines().find(|l| l.contains("InternalBattery") || l.contains('%'))?;
    let after = line.split('\t').nth(1).unwrap_or(line);
    let mut parts = after.split(';').map(str::trim);
    let percent = parts.next()?.trim_end_matches('%').trim().rsplit(' ').next()?.parse().ok()?;
    let state = parts.next().unwrap_or("").to_string();
    let rest = parts.next().unwrap_or("");
    let remaining = rest
        .split_whitespace()
        .next()
        .filter(|t| t.contains(':') && t.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .and_then(|t| {
            let (h, m) = t.split_once(':')?;
            let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
            (h + m > 0).then(|| minutes_text(h * 60 + m))
        });
    Some(Batt { source, percent, state, remaining })
}

fn batt() -> Result<Option<Batt>, String> {
    Ok(parse_batt(&mac::cmd("/usr/bin/pmset", &["-g", "batt"])?))
}

const NO_BATTERY: &str = "This Mac has no battery (it's a desktop Mac), so it runs on mains power all the time.";

fn battery_level() -> Result<Outcome, String> {
    let Some(b) = batt()? else { return done(NO_BATTERY, "pmset -g batt") };
    let on_power = b.source.contains("AC");
    let state = match b.state.as_str() {
        "charging" => match &b.remaining {
            Some(r) => format!("charging, full in about {r}"),
            None => "charging".into(),
        },
        "discharging" => match &b.remaining {
            Some(r) => format!("on battery, about {r} left"),
            None => "on battery (macOS is still estimating how long it will last)".into(),
        },
        "charged" => "fully charged".into(),
        "finishing charge" => "almost full".into(),
        s if s.contains("not charging") => "plugged in but not charging (macOS may be holding the charge to protect the battery)".into(),
        s => s.to_string(),
    };
    let low = if b.percent <= 20 && !on_power { "\nThe battery is low: plug in soon, or say “turn power saver on” to make it last longer." } else { "" };
    done(format!("Battery: {}%, {state}.{low}", b.percent), "pmset -g batt")
}

fn battery_health() -> Result<Outcome, String> {
    let power = system_profiler("SPPowerDataType")?;
    let info = power.as_array().and_then(|a| a.iter().find(|x| x["_name"] == "spbattery_information")).cloned();
    let Some(info) = info else { return done(NO_BATTERY, "system_profiler SPPowerDataType") };
    let h = &info["sppower_battery_health_info"];
    let cycles = h["sppower_battery_cycle_count"].as_u64();
    let condition = h["sppower_battery_health"].as_str().unwrap_or("");
    let capacity = h["sppower_battery_health_maximum_capacity"].as_str().unwrap_or("");
    done(health_text(condition, capacity, cycles), "system_profiler -json SPPowerDataType")
}

pub fn health_text(condition: &str, capacity: &str, cycles: Option<u64>) -> String {
    let verdict = match condition {
        "Good" | "Normal" => "Your battery is healthy.",
        "Fair" => "Your battery is getting older but still fine for everyday use.",
        "Poor" | "Service Recommended" | "Replace Soon" | "Replace Now" | "Check Battery" => "Your battery is worn: macOS recommends having it serviced. Apple or an authorised repair shop can replace it.",
        "" => "macOS didn't report a battery condition.",
        _ => "",
    };
    let mut lines = vec![if verdict.is_empty() { format!("Battery condition: {condition}.") } else { verdict.to_string() }];
    if !capacity.is_empty() {
        lines.push(format!("It holds {capacity} of the charge it held when new (below 80% is when most people notice shorter battery life)."));
    }
    if let Some(c) = cycles {
        lines.push(format!("Charge cycles so far: {c} (Mac laptop batteries are designed for about 1,000)."));
    }
    lines.join("\n")
}

/// Key = value lines from `pmset -g adapter`.
pub fn parse_kv(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter_map(|l| l.split_once('=').map(|(k, v)| (k.trim().to_string(), v.trim().to_string())))
        .collect()
}

fn charger() -> Result<Outcome, String> {
    let b = batt()?;
    let adapter = parse_kv(&mac::cmd("/usr/bin/pmset", &["-g", "adapter"]).unwrap_or_default());
    let Some(b) = b else {
        return done("This is a desktop Mac with no battery: it's always on mains power. If it won't turn on, check the power cable at both ends and try another wall socket.", "pmset -g batt");
    };
    let plugged = b.source.contains("AC");
    let name = adapter.get("Adapter Name").or_else(|| adapter.get("Name")).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let watts = adapter.get("Wattage").cloned();
    let debug = "pmset -g batt; pmset -g adapter";
    if !plugged {
        return done(
            format!("Your Mac isn't getting power from a charger right now: it's running on battery ({}%).\nCheck that the cable is pushed in firmly at both ends and that the wall socket works. Try a different USB-C port or cable if you have one.", b.percent),
            debug,
        );
    }
    let what = match (&name, &watts) {
        (Some(n), Some(w)) => format!("a {n} ({w})"),
        (Some(n), None) => format!("a {n}"),
        (None, Some(w)) => format!("a {w} charger"),
        (None, None) => "a charger".into(),
    };
    let watts_n: u32 = watts.as_deref().unwrap_or("").trim_end_matches('W').trim().parse().unwrap_or(0);
    let state = match b.state.as_str() {
        "charging" | "finishing charge" => format!("Your charger is working: the Mac is connected to {what} and charging ({}%).", b.percent),
        "charged" => format!("Your charger is working: the Mac is connected to {what} and the battery is full."),
        s if s.contains("not charging") => format!(
            "The Mac is connected to {what}, but the battery isn't charging ({}%). That's usually on purpose: Optimized Battery Charging or a charge limit holds it below full to protect the battery. If it stays this way below 80%, try another cable or port.",
            b.percent
        ),
        _ => format!("The Mac is connected to {what} ({}%, {}).", b.percent, b.state),
    };
    let weak = if watts_n > 0 && watts_n < 30 { "\nThis charger is fairly weak; the battery may charge slowly or even drain while you work. Apple's own charger for your Mac charges faster." } else { "" };
    done(format!("{state}{weak}"), debug)
}

/// Parses the last sample of `top -l 2 -stats pid,power`: (pid, power).
pub fn parse_top_power(text: &str) -> Vec<(u32, f32)> {
    let last = text.rfind("PID").map(|i| &text[i..]).unwrap_or("");
    last.lines()
        .skip(1)
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            Some((f.next()?.parse().ok()?, f.next()?.parse().ok()?))
        })
        .collect()
}

fn battery_drain() -> Result<Outcome, String> {
    let top = mac::cmd("/usr/bin/top", &["-l", "2", "-s", "2", "-o", "power", "-stats", "pid,power", "-n", "25"])?;
    let samples = parse_top_power(&top);
    let procs = processes()?;
    let mut map: HashMap<String, f32> = HashMap::new();
    for (pid, power) in samples {
        if let Some(p) = procs.iter().find(|p| p.pid == pid) {
            let name = app_of(&p.path);
            if !matches!(name.as_str(), "top" | "ps" | "osbox" | "osascript") {
                *map.entry(name).or_default() += power;
            }
        }
    }
    let mut v: Vec<_> = map.into_iter().filter(|(_, p)| *p >= 1.0).collect();
    v.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let mut lines = vec!["Using the most energy right now (higher = drains the battery faster):".to_string()];
    if v.is_empty() {
        lines.push("  Nothing is using much energy at the moment.".into());
    }
    for (name, power) in v.iter().take(6) {
        lines.push(format!("  {} — {:.0}{}", friendly(name), power, if *power >= 50.0 { " (heavy)" } else { "" }));
    }
    if let Ok(Some(b)) = batt() {
        lines.push(format!("\nBattery: {}%, {}.", b.percent, if b.state.is_empty() { "unknown" } else { b.state.as_str() }));
    }
    lines.push("\nTips: quit apps you aren't using (say “quit” and the name), lower the screen brightness, and say “turn power saver on” to stretch the battery.".into());
    done(lines.join("\n"), "top -l 2 -s 2 -o power -stats pid,power; ps; pmset -g batt")
}

fn uptime() -> Result<Outcome, String> {
    let boot = boot_time().ok_or("Couldn't read when the Mac last started.")?;
    let up = now_secs().saturating_sub(boot);
    let advice = if up > 14 * 86400 {
        " That's a long time: restarting every week or so clears out memory and installs pending fixes. Say “restart my mac” when you're ready."
    } else if up > 7 * 86400 {
        " A restart soon would help keep things running smoothly."
    } else {
        " No need to restart for now."
    };
    done(format!("Your Mac last started {} — it has been on for {}.{advice}", files::when(boot), duration_text(up)), "sysctl kern.boottime")
}

/// (thermal warning recorded, CPU speed limit %) from `pmset -g therm`.
pub fn parse_therm(text: &str) -> (bool, Option<u32>) {
    let warning = text.lines().any(|l| l.to_lowercase().contains("thermal warning level") && !l.contains("No thermal warning"));
    let limit = text
        .lines()
        .find(|l| l.contains("CPU_Speed_Limit"))
        .and_then(|l| l.split('=').nth(1))
        .and_then(|v| v.trim().parse().ok());
    (warning, limit)
}

fn heat() -> Result<Outcome, String> {
    let therm = mac::cmd("/usr/bin/pmset", &["-g", "therm"]).unwrap_or_default();
    let (warning, limit) = parse_therm(&therm);
    let usage = by_app(&processes()?);
    let mut lines = vec![];
    if warning || limit.is_some_and(|l| l < 100) {
        lines.push(format!(
            "Your Mac is hot and is slowing itself down to cool off{}.",
            limit.filter(|l| *l < 100).map(|l| format!(" (running at {l}% speed)")).unwrap_or_default()
        ));
    } else {
        lines.push("macOS hasn't reported overheating: the temperature is within normal limits, even if it feels warm.".into());
    }
    let busy: Vec<_> = usage.iter().filter(|u| u.1 >= 30.0).take(4).collect();
    if busy.is_empty() {
        lines.push("No app is working hard right now.".into());
    } else {
        lines.push("Working hardest (this is what makes heat):".into());
        for (name, cpu, _) in busy {
            lines.push(format!("  {} — {:.0}%", friendly(name), cpu));
        }
    }
    lines.push("\nTo cool it down: quit apps you don't need, keep the vents clear (don't use a laptop on a bed or cushion), keep it out of the sun, and use the Apple charger.".into());
    done(lines.join("\n"), "pmset -g therm; ps -Axo pid,pcpu,rss,comm")
}

const AWAKE_MARK: &str = "osbox-keep-awake";
const AWAKE_PATTERN: &str = "osbox-keep-awak[e]";
const TIMER_MARK: &str = "osbox-sleep-timer";
const TIMER_PATTERN: &str = "osbox-sleep-time[r]";

fn keep_awake(minutes: Option<u32>) -> Result<Outcome, String> {
    let mins = minutes.unwrap_or(24 * 60).clamp(1, 24 * 60);
    let secs = (mins as u64 * 60).to_string();
    stop_marker(AWAKE_PATTERN);
    // caffeinate holds the "stay awake" assertion while the marked sleep runs.
    spawn_detached("/usr/bin/caffeinate", &["-d", "-i", "/bin/sh", "-c", "/bin/sleep \"$1\"", AWAKE_MARK, &secs])?;
    thread::sleep(Duration::from_millis(400));
    if !running_marker(AWAKE_PATTERN) {
        return Err("macOS didn't start the keep-awake timer.".into());
    }
    let until = clock_in(mins as u64 * 60);
    let text = match minutes {
        Some(m) => format!("Keeping the Mac awake for {}", minutes_text(m)),
        None => "Keeping the Mac awake until told to stop".into(),
    };
    journal::record(
        "system",
        &text,
        super::undo_steps(&[&["/bin/sh", "-c", "/usr/bin/pkill -f 'osbox-keep-awak[e]'; true"]], false, "Your Mac can sleep normally again."),
    )?;
    done(
        format!(
            "Your Mac and its screen will stay awake {}. Say “stop keeping my mac awake” (or “undo”) to end it sooner. Closing a laptop's lid still puts it to sleep.",
            match minutes {
                Some(_) => format!("until {until}"),
                None => format!("until you say stop (at most 24 hours, {until})"),
            }
        ),
        format!("caffeinate -d -i sh -c 'sleep {secs}' {AWAKE_MARK}"),
    )
}

fn keep_awake_stop() -> Result<Outcome, String> {
    if !running_marker(AWAKE_PATTERN) {
        return done("OSBox isn't keeping your Mac awake, so it already sleeps normally.", "pgrep -f osbox-keep-awake");
    }
    stop_marker(AWAKE_PATTERN);
    journal::record("system", "Stopped keeping the Mac awake", Value::Null)?;
    done("Done: your Mac will sleep normally again.", "pkill -f osbox-keep-awake")
}

fn sleep_in(minutes: u32) -> Result<Outcome, String> {
    let secs = (minutes as u64 * 60).to_string();
    stop_marker(TIMER_PATTERN);
    spawn_detached("/bin/sh", &["-c", "/bin/sleep \"$1\" && /usr/bin/pmset sleepnow", TIMER_MARK, &secs])?;
    thread::sleep(Duration::from_millis(300));
    if !running_marker(TIMER_PATTERN) {
        return Err("macOS didn't start the sleep timer.".into());
    }
    let at = clock_in(minutes as u64 * 60);
    journal::record(
        "system",
        &format!("Set a sleep timer for {}", minutes_text(minutes)),
        super::undo_steps(&[&["/bin/sh", "-c", "/usr/bin/pkill -f 'osbox-sleep-time[r]'; true"]], false, "The sleep timer is cancelled."),
    )?;
    done(
        format!("Your Mac will go to sleep in {} ({at}). Say “cancel the sleep timer” to stop it.", minutes_text(minutes)),
        format!("sh -c 'sleep {secs} && pmset sleepnow' {TIMER_MARK}"),
    )
}

fn sleep_cancel() -> Result<Outcome, String> {
    if !running_marker(TIMER_PATTERN) {
        return done("There's no sleep timer running.", "pgrep -f osbox-sleep-timer");
    }
    stop_marker(TIMER_PATTERN);
    journal::record("system", "Cancelled the sleep timer", Value::Null)?;
    done("Cancelled the sleep timer. Your Mac will sleep as usual.", "pkill -f osbox-sleep-timer")
}

const LOCK_JS: &str = r#"ObjC.import("Foundation");
var b = $.NSBundle.bundleWithPath("/System/Library/PrivateFrameworks/login.framework");
if (!b.isNil() && b.load) { ObjC.bindFunction("SACLockScreenImmediate", ["int", []]); $.SACLockScreenImmediate(); "ok" } else { "missing" }"#;

fn lock() -> Result<Outcome, String> {
    match mac::jxa(LOCK_JS) {
        Ok(s) if s.trim() == "ok" => {
            journal::record("system", "Locked the screen", Value::Null)?;
            done("Locked your Mac. Unlock it with your password or Touch ID.", "login.framework SACLockScreenImmediate")
        }
        _ => {
            mac::cmd("/usr/bin/pmset", &["displaysleepnow"])?;
            done(
                "Turned the screen off. It locks if your Mac asks for the password after the screen turns off (System Settings › Lock Screen). Next time you can press Control-Command-Q to lock straight away.",
                "pmset displaysleepnow (lock API unavailable)",
            )
        }
    }
}

fn power(kind: PowerKind) -> Result<Outcome, String> {
    let (verb, text) = match kind {
        PowerKind::Restart => ("restart", "Restarting your Mac. If an app asks to save your work, answer it and the restart continues."),
        PowerKind::ShutDown => ("shut down", "Shutting down your Mac. If an app asks to save your work, answer it and the shutdown continues."),
        PowerKind::LogOut => ("log out", "Logging out. If an app asks to save your work, answer it and logging out continues."),
    };
    journal::record("system", &format!("Asked the Mac to {verb}"), Value::Null)?;
    mac::osa(&format!("tell application \"System Events\" to {verb}")).map_err(|e| mac::osa_error(e, "System Events"))?;
    done(text, format!("osascript: tell application \"System Events\" to {verb}"))
}

// ----- Power schedule -----

fn sched_text(s: &Sched) -> String {
    let what = match s.kind {
        SchedKind::ShutDown => "Turn your Mac off",
        SchedKind::Sleep => "Put your Mac to sleep",
        SchedKind::On => "Turn your Mac on (or wake it)",
    };
    let days = match s.days.as_str() {
        "MTWRF" => "every weekday (Monday to Friday)",
        "SU" => "every Saturday and Sunday",
        _ => "every day",
    };
    format!("{what} {days} at {}.", clock_text(s.hour, s.minute))
}

pub fn pmset_repeat_args(s: &Sched) -> Vec<String> {
    let kind = match s.kind {
        SchedKind::ShutDown => "shutdown",
        SchedKind::Sleep => "sleep",
        SchedKind::On => "wakeorpoweron",
    };
    vec!["repeat".into(), kind.into(), s.days.clone(), format!("{:02}:{:02}:00", s.hour, s.minute)]
}

/// Lines of the "Repeating power events" section of `pmset -g sched`.
pub fn parse_repeating(text: &str) -> Vec<String> {
    let mut lines = vec![];
    let mut inside = false;
    for l in text.lines() {
        if l.to_lowercase().starts_with("repeating power events") {
            inside = true;
            continue;
        }
        if inside {
            if l.trim().is_empty() || !l.starts_with(char::is_whitespace) {
                break;
            }
            lines.push(l.trim().to_string());
        }
    }
    lines
}

fn repeating_schedule() -> Vec<String> {
    parse_repeating(&mac::cmd("/usr/bin/pmset", &["-g", "sched"]).unwrap_or_default())
}

fn valid_days(days: &str) -> bool {
    !days.is_empty() && days.chars().all(|c| "MTWRFSU".contains(c))
}

fn schedule(s: &Sched) -> Result<Outcome, String> {
    if s.hour > 23 || s.minute > 59 || !valid_days(&s.days) {
        return Err("That time doesn't look right. Try “turn off every night at 11 pm”.".into());
    }
    let args = pmset_repeat_args(s);
    let line = format!("/usr/bin/pmset {}", args.join(" "));
    mac::admin(&line, "OSBox wants to set your Mac's power schedule.")?;
    let now = repeating_schedule();
    if now.is_empty() {
        return Err("macOS didn't save the schedule.".into());
    }
    let text = sched_text(s);
    journal::record(
        "system",
        &format!("Power schedule: {}", text.trim_end_matches('.')),
        super::undo_steps(&[&["/usr/bin/pmset", "repeat", "cancel"]], true, "The repeating power schedule is removed."),
    )?;
    done(format!("Done. {text}\nmacOS now shows: {}\nSay “cancel the power schedule” or “undo” to remove it.", now.join("; ")), format!("{line} (admin); pmset -g sched"))
}

fn schedule_show() -> Result<Outcome, String> {
    let now = repeating_schedule();
    if now.is_empty() {
        return done("Your Mac has no repeating power schedule. To add one, say for example “turn off every night at 11”.", "pmset -g sched");
    }
    done(format!("Your Mac's repeating power schedule:\n  {}\nSay “cancel the power schedule” to remove it.", now.join("\n  ")), "pmset -g sched")
}

fn schedule_cancel() -> Result<Outcome, String> {
    mac::admin("/usr/bin/pmset repeat cancel", "OSBox wants to remove your Mac's power schedule.")?;
    if !repeating_schedule().is_empty() {
        return Err("macOS didn't remove the schedule.".into());
    }
    journal::record("system", "Removed the repeating power schedule", Value::Null)?;
    done("Removed the repeating power schedule. Your Mac won't turn on or off by itself any more.", "pmset repeat cancel (admin); pmset -g sched")
}

// ----- Restarts and crashes -----

/// "2026-10-26T02:53:38Z" → seconds since 1970 (UTC).
pub fn parse_iso(text: &str) -> Option<u64> {
    let (date, time) = text.trim_end_matches('Z').split_once('T')?;
    let mut d = date.split('-').map(|x| x.parse::<i64>());
    let (y, m, day) = (d.next()?.ok()?, d.next()?.ok()?, d.next()?.ok()?);
    let mut t = time.split(':').map(|x| x.split('.').next().unwrap_or("0").parse::<i64>());
    let (hh, mm, ss) = (t.next()?.ok()?, t.next()?.ok()?, t.next().and_then(Result::ok).unwrap_or(0));
    // Days from civil (Howard Hinnant).
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = if y2 >= 0 { y2 } else { y2 - 399 } / 400;
    let yoe = y2 - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    u64::try_from(days * 86400 + hh * 3600 + mm * 60 + ss).ok()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub name: String,
    pub time: u64,
    pub kind: &'static str,
}

/// First line of a .ips file: {"app_name": …, "bug_type": "309", …}.
pub fn classify_ips(header: &str, fallback_name: &str, time: u64) -> Option<Report> {
    let v: Value = serde_json::from_str(header.lines().next()?).ok()?;
    if v["is_simulated"] == 1 {
        return None;
    }
    let bug = v["bug_type"].as_str().unwrap_or("");
    let kind = match bug {
        "309" | "109" => "crash",
        "210" | "110" => "panic",
        _ => return None,
    };
    let name = v["app_name"].as_str().or_else(|| v["name"].as_str()).unwrap_or(fallback_name).to_string();
    Some(Report { name, time, kind })
}

fn read_head(path: &Path) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut buf = vec![0u8; 4096];
    let n = f.read(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf[..n]).into_owned())
}

fn reports(since: u64) -> Vec<Report> {
    let mut out = vec![];
    let home = files::home();
    for dir in [home.join("Library/Logs/DiagnosticReports"), home.join("Library/Logs/DiagnosticReports/Retired"), PathBuf::from("/Library/Logs/DiagnosticReports")] {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let path = e.path();
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let time = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
            if time < since {
                continue;
            }
            let lower = name.to_lowercase();
            if lower.ends_with(".panic") || lower.starts_with("kernel") && lower.contains("panic") {
                out.push(Report { name: "macOS (kernel panic)".into(), time, kind: "panic" });
                continue;
            }
            if !(lower.ends_with(".ips") || lower.ends_with(".crash")) {
                continue;
            }
            let fallback = name.split(['-', '_', '.']).next().unwrap_or(&name).to_string();
            if lower.ends_with(".crash") {
                out.push(Report { name: fallback, time, kind: "crash" });
            } else if let Some(r) = read_head(&path).and_then(|h| classify_ips(&h, &fallback, time)) {
                out.push(r);
            }
        }
    }
    out
}

fn crashes() -> Result<Outcome, String> {
    let since = now_secs().saturating_sub(30 * 86400);
    let list: Vec<Report> = reports(since).into_iter().filter(|r| r.kind == "crash").collect();
    if list.is_empty() {
        return done("No app has crashed in the last 30 days.", "~/Library/Logs/DiagnosticReports, /Library/Logs/DiagnosticReports (.ips crash reports)");
    }
    let mut map: HashMap<&str, (usize, u64)> = HashMap::new();
    for r in &list {
        let e = map.entry(r.name.as_str()).or_default();
        e.0 += 1;
        e.1 = e.1.max(r.time);
    }
    let mut v: Vec<_> = map.into_iter().collect();
    v.sort_by(|a, b| b.1 .0.cmp(&a.1 .0).then(b.1 .1.cmp(&a.1 .1)));
    let mut lines = vec![format!("Crashes in the last 30 days ({} in total):", list.len())];
    for (name, (count, last)) in v.iter().take(10) {
        lines.push(format!("  {name} — {count} time{}, last {}", if *count == 1 { "" } else { "s" }, files::when(*last)));
    }
    lines.push("\nIf one app keeps crashing: update it (or reinstall it), and restart your Mac. Names you don't recognise are usually background parts of macOS or developer tools.".into());
    done(lines.join("\n"), "~/Library/Logs/DiagnosticReports, /Library/Logs/DiagnosticReports (bug_type 309)")
}

fn why_restart() -> Result<Outcome, String> {
    let boot = boot_time().ok_or("Couldn't read when the Mac last started.")?;
    let mut lines = vec![format!("Your Mac last started {} (on for {}).", files::when(boot), duration_text(now_secs().saturating_sub(boot)))];
    let mut found = false;
    let panics: Vec<Report> = reports(now_secs().saturating_sub(30 * 86400)).into_iter().filter(|r| r.kind == "panic").collect();
    if let Some(last) = panics.iter().max_by_key(|r| r.time) {
        found = true;
        lines.push(format!(
            "macOS saved {} crash report{} for the whole system (a “kernel panic”) in the last 30 days, the latest {}. A panic makes the Mac restart by itself. Common causes: a faulty accessory or hub, old drivers or system add-ons, or a hardware problem. Unplug accessories and update macOS; if it keeps happening, contact Apple Support.",
            panics.len(),
            if panics.len() == 1 { "" } else { "s" },
            files::when(last.time)
        ));
    }
    if let Ok(history) = system_profiler("SPInstallHistoryDataType") {
        let updates: Vec<(String, u64)> = history
            .as_array()
            .map(|a| {
                a.iter()
                    .filter(|x| x["package_source"] == "package_source_apple")
                    .filter_map(|x| Some((x["_name"].as_str()?.to_string(), parse_iso(x["install_date"].as_str()?)?)))
                    .collect()
            })
            .unwrap_or_default();
        if let Some((name, when)) = updates.iter().filter(|(_, t)| t.abs_diff(boot) < 6 * 3600).max_by_key(|(_, t)| *t) {
            found = true;
            lines.push(format!("An Apple update ({name}) was installed {} — updates restart the Mac by themselves, often overnight.", files::when(*when)));
        }
    }
    if !found {
        lines.push("I found no crash report and no update around that time. Other causes: a power cut or the battery running flat, someone pressing the power button, or a scheduled restart (say “show my power schedule”).".into());
    }
    done(lines.join("\n"), "sysctl kern.boottime; DiagnosticReports panic reports; system_profiler SPInstallHistoryDataType")
}

fn launch_agents_note() -> String {
    let dir = files::home().join("Library/LaunchAgents");
    let n = std::fs::read_dir(dir).map(|d| d.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "plist")).count()).unwrap_or(0);
    if n > 0 {
        format!(" Your account also has {n} background helper{} that start at login (in ~/Library/LaunchAgents), usually installed by apps.", if n == 1 { "" } else { "s" })
    } else {
        String::new()
    }
}

// ----- Memory over time -----

const SAMPLER_MARK: &str = "osbox-memory-sampler";
const SAMPLER_PATTERN: &str = "osbox-memory-sample[r]";
const SAMPLER_SCRIPT: &str = "i=0; while [ \"$i\" -lt 144 ]; do t=$(/bin/date +%s); /bin/ps -Amxo rss=,comm= | /usr/bin/head -20 | /usr/bin/sed \"s|^|$t |\" >> \"$1\"; i=$((i+1)); /bin/sleep 600; done";

/// Parses sampler lines "time rss path" → per app (average KB, peak KB), sorted by average.
pub fn summarize_samples(text: &str, since: u64) -> (usize, Vec<(String, u64, u64)>) {
    let mut per_time: HashMap<u64, HashMap<String, u64>> = HashMap::new();
    for line in text.lines() {
        let mut rest = line.trim_start();
        let mut next = || {
            let end = rest.find(char::is_whitespace)?;
            let f = &rest[..end];
            rest = rest[end..].trim_start();
            Some(f)
        };
        let (Some(t), Some(kb)) = (next().and_then(|x| x.parse::<u64>().ok()), next().and_then(|x| x.parse::<u64>().ok())) else { continue };
        if t < since || rest.is_empty() {
            continue;
        }
        *per_time.entry(t).or_default().entry(app_of(rest.trim())).or_default() += kb;
    }
    let samples = per_time.len();
    let mut totals: HashMap<String, (u64, u64)> = HashMap::new();
    for apps in per_time.values() {
        for (name, kb) in apps {
            let e = totals.entry(name.clone()).or_default();
            e.0 += kb;
            e.1 = e.1.max(*kb);
        }
    }
    let mut v: Vec<_> = totals.into_iter().map(|(n, (sum, peak))| (n, sum / samples.max(1) as u64, peak)).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    (samples, v)
}

fn memory_history() -> Result<Outcome, String> {
    let dir = data_dir();
    let file = dir.join("memory-samples.txt");
    let since = now_secs().saturating_sub(86400);
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let (samples, summary) = summarize_samples(&text, since);
    let mut lines = vec![];
    let running = running_marker(SAMPLER_PATTERN);
    if !running {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        // Keep only the last day.
        let kept: String = text.lines().filter(|l| l.split_whitespace().next().and_then(|t| t.parse::<u64>().ok()).is_some_and(|t| t >= since)).map(|l| format!("{l}\n")).collect();
        std::fs::write(&file, kept).map_err(|e| e.to_string())?;
        let path = file.to_string_lossy().into_owned();
        spawn_detached("/bin/sh", &["-c", SAMPLER_SCRIPT, SAMPLER_MARK, &path])?;
        journal::record(
            "system",
            "Started measuring memory use every 10 minutes (for 24 hours)",
            super::undo_steps(&[&["/bin/sh", "-c", "/usr/bin/pkill -f 'osbox-memory-sample[r]'; true"]], false, "Stopped measuring memory use."),
        )?;
    }
    if samples >= 2 {
        let first = text.lines().filter_map(|l| l.split_whitespace().next()?.parse::<u64>().ok()).filter(|t| *t >= since).min().unwrap_or(since);
        lines.push(format!("Memory use since {} ({samples} measurements, every 10 minutes):", files::when(first)));
        for (name, avg, peak) in summary.iter().take(8) {
            lines.push(format!("  {} — about {} on average, up to {}", friendly(name), mem_text(*avg), mem_text(*peak)));
        }
        lines.push("\nApps near the top that you rarely use are worth quitting; if one keeps growing, restart it.".into());
    } else {
        lines.push("OSBox hasn't measured memory over time yet. It is now taking a measurement every 10 minutes for the next 24 hours (only on this Mac; say “undo” to stop). Ask again in an hour or so.".into());
        let usage = by_app(&processes()?);
        let mut by_mem = usage;
        by_mem.sort_by(|a, b| b.2.cmp(&a.2));
        lines.push("\nRight now:".into());
        for (name, _, mem) in by_mem.iter().take(6) {
            lines.push(format!("  {} — {}", friendly(name), mem_text(*mem)));
        }
    }
    done(lines.join("\n"), format!("{} (ps -Amxo rss,comm every 600 s)", files::pretty(&file)))
}

// ---------------------------------------------------------------------------
// About this Mac
// ---------------------------------------------------------------------------

fn hardware() -> Result<Value, String> {
    Ok(system_profiler("SPHardwareDataType")?.get(0).cloned().unwrap_or(Value::Null))
}

/// "MacBook Pro (14-inch, M5 Pro)" from the device tree (Apple silicon).
fn product_name() -> Option<String> {
    let text = mac::cmd("/usr/sbin/ioreg", &["-p", "IODeviceTree", "-r", "-n", "product", "-d", "1"]).ok()?;
    parse_product_name(&text)
}

pub fn parse_product_name(text: &str) -> Option<String> {
    let line = text.lines().find(|l| l.contains("\"product-name\""))?;
    let start = line.find("<\"")? + 2;
    let end = line[start..].find("\">")? + start;
    Some(line[start..end].trim_end_matches('\0').to_string()).filter(|s| !s.is_empty())
}

/// Rough years each Apple chip generation was sold in new Macs.
pub fn chip_years(chip: &str) -> Option<&'static str> {
    let c = chip.to_lowercase();
    [("m1", "2020–2022"), ("m2", "2022–2024"), ("m3", "2023–2024"), ("m4", "2024–2026"), ("m5", "2025–2026")]
        .iter()
        .find(|(k, _)| c.split_whitespace().any(|w| w == *k))
        .map(|(_, y)| *y)
}

pub fn macos_name(version: &str) -> Option<&'static str> {
    let mut parts = version.split('.');
    let major: u32 = parts.next()?.parse().ok()?;
    let minor: u32 = parts.next().and_then(|m| m.parse().ok()).unwrap_or(0);
    Some(match (major, minor) {
        (26, _) => "Tahoe",
        (15, _) => "Sequoia",
        (14, _) => "Sonoma",
        (13, _) => "Ventura",
        (12, _) => "Monterey",
        (11, _) => "Big Sur",
        (10, 15) => "Catalina",
        (10, 14) => "Mojave",
        (10, 13) => "High Sierra",
        _ => return None,
    })
}

fn macos_line() -> Option<String> {
    let v = mac::cmd("/usr/bin/sw_vers", &["-productVersion"]).ok()?;
    let build = mac::cmd("/usr/bin/sw_vers", &["-buildVersion"]).unwrap_or_default();
    let name = macos_name(&v).map(|n| format!(" {n}")).unwrap_or_default();
    Some(format!("macOS{name} {v}{}", if build.is_empty() { String::new() } else { format!(" (build {build})") }))
}

fn model() -> Result<Outcome, String> {
    let hw = hardware()?;
    let s = |k: &str| hw[k].as_str().unwrap_or("").trim().to_string();
    let name = product_name().unwrap_or_else(|| s("machine_name"));
    let chip = if s("chip_type").is_empty() { format!("{} {}", s("current_processor_speed"), s("cpu_type")).trim().to_string() } else { s("chip_type") };
    let mut lines = vec![format!("This is a {name}{}.", if s("machine_model").is_empty() { String::new() } else { format!(" (model {})", s("machine_model")) })];
    if let Some(years) = chip_years(&chip) {
        lines.push(format!("Macs with the {chip} chip were sold around {years}."));
    } else if !chip.is_empty() {
        lines.push(format!("Processor: {chip} (an Intel Mac)."));
    }
    if !s("physical_memory").is_empty() {
        lines.push(format!("Memory (RAM): {}.", s("physical_memory")));
    }
    if let Some((total, free)) = disk_free() {
        lines.push(format!("Storage: {} ({} free).", gb(total), gb(free)));
    }
    if let Some(os) = macos_line() {
        lines.push(format!("Software: {os}."));
    }
    if !s("model_number").is_empty() {
        lines.push(format!("Part number: {} (Apple's site can tell you the exact year from it).", s("model_number")));
    }
    done(lines.join("\n"), "system_profiler -json SPHardwareDataType; ioreg product-name; diskutil info /; sw_vers")
}

fn macos() -> Result<Outcome, String> {
    let line = macos_line().ok_or("Couldn't read the macOS version.")?;
    done(format!("Your Mac is running {line}.\nTo check for updates, open System Settings › General › Software Update."), "sw_vers")
}

fn memory_storage() -> Result<Outcome, String> {
    let ram = sysctl("hw.memsize").and_then(|v| v.trim().parse::<u64>().ok()).ok_or("Couldn't read the memory size.")?;
    let mut lines = vec![format!("Memory (RAM): {} GB.", ram / (1024 * 1024 * 1024))];
    if let Some((total, free)) = disk_free() {
        lines.push(format!("Storage: {} in total, {} free.", gb(total), gb(free)));
    }
    if apple_silicon() {
        lines.push("On this Mac the memory is built into the chip, so it can't be upgraded.".into());
    }
    done(lines.join("\n"), "sysctl hw.memsize; diskutil info /")
}

fn serial() -> Result<Outcome, String> {
    let hw = hardware()?;
    let serial = hw["serial_number"].as_str().filter(|s| !s.is_empty()).ok_or("macOS didn't report a serial number.")?;
    done(
        format!("Your Mac's serial number is {serial}.\nYou need it for repairs, warranty checks or insurance. Keep it private: don't post it online."),
        "system_profiler -json SPHardwareDataType",
    )
}

#[derive(Debug, Clone, PartialEq)]
pub struct Display {
    pub name: String,
    pub looks_like: String,
    pub pixels: String,
    pub main: bool,
    pub builtin: bool,
}

pub fn parse_displays(v: &Value) -> Vec<Display> {
    let mut out = vec![];
    for gpu in v.as_array().into_iter().flatten() {
        for d in gpu["spdisplays_ndrvs"].as_array().into_iter().flatten() {
            let s = |k: &str| d[k].as_str().unwrap_or("").to_string();
            let looks_like = s("_spdisplays_resolution");
            let pixels = s("_spdisplays_pixels");
            out.push(Display {
                name: s("_name"),
                looks_like: if looks_like.is_empty() { s("spdisplays_resolution") } else { looks_like },
                pixels,
                main: d["spdisplays_main"] == "spdisplays_yes",
                builtin: d["spdisplays_connection_type"] == "spdisplays_internal" || s("spdisplays_display_type").contains("built-in"),
            });
        }
    }
    out
}

fn display_list() -> Result<Vec<Display>, String> {
    Ok(parse_displays(&system_profiler("SPDisplaysDataType")?))
}

fn displays() -> Result<Outcome, String> {
    let list = display_list()?;
    if list.is_empty() {
        return done("No screen is connected (or the Mac's lid is closed with no monitor attached).", "system_profiler SPDisplaysDataType");
    }
    let external = list.iter().filter(|d| !d.builtin).count();
    let mut lines = vec![format!(
        "{} screen{} connected{}:",
        list.len(),
        if list.len() == 1 { "" } else { "s" },
        if external > 0 { format!(" ({external} external)") } else { String::new() }
    )];
    for d in &list {
        let name = if d.builtin && (d.name == "Color LCD" || d.name.is_empty()) { "Built-in screen".to_string() } else { d.name.clone() };
        lines.push(format!(
            "  {name}{} — looks like {}{}",
            if d.main { " (main, has the menu bar)" } else { "" },
            if d.looks_like.is_empty() { "unknown" } else { d.looks_like.as_str() },
            if d.pixels.is_empty() { String::new() } else { format!(", {} pixels", d.pixels) }
        ));
    }
    if external == 0 {
        lines.push("\nIf a monitor you plugged in isn't listed, check its cable and power, choose the right input on the monitor, and try another port or adapter.".into());
    }
    done(lines.join("\n"), "system_profiler -json SPDisplaysDataType")
}

// ---------------------------------------------------------------------------
// Accounts
// ---------------------------------------------------------------------------

fn who_am_i() -> Result<Outcome, String> {
    let short = mac::cmd("/usr/bin/id", &["-un"])?;
    let full = mac::cmd("/usr/bin/id", &["-F"]).unwrap_or_default();
    done(
        format!(
            "You're logged in as {}{}.\nYour home folder is {}.",
            if full.is_empty() { short.clone() } else { full.clone() },
            if full.is_empty() || full == short { String::new() } else { format!(" (account name “{short}”)") },
            files::home().display()
        ),
        "id -un; id -F",
    )
}

pub fn in_admin(groups: &str) -> bool {
    groups.split_whitespace().any(|g| g == "admin")
}

fn is_admin() -> Result<Outcome, String> {
    let groups = mac::cmd("/usr/bin/id", &["-Gn"])?;
    let user = mac::cmd("/usr/bin/id", &["-un"]).unwrap_or_default();
    done(
        if in_admin(&groups) {
            format!("Yes. Your account ({user}) is an administrator, so you can install apps and change system settings. macOS asks for your password each time.")
        } else {
            format!("No. Your account ({user}) is a standard account: you can use apps and install some from the App Store, but installing other software or changing system settings needs an administrator's name and password.")
        },
        "id -Gn",
    )
}

/// Real user accounts from `dscl . list /Users UniqueID`: uid ≥ 500, not "_" system accounts.
pub fn parse_users(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let name = f.next()?;
            let uid: i64 = f.next()?.parse().ok()?;
            (uid >= 500 && !name.starts_with('_')).then(|| name.to_string())
        })
        .collect()
}

fn users() -> Result<Outcome, String> {
    let list = parse_users(&mac::cmd("/usr/bin/dscl", &[".", "list", "/Users", "UniqueID"])?);
    let admins = mac::cmd("/usr/bin/dscl", &[".", "read", "/Groups/admin", "GroupMembership"]).unwrap_or_default();
    let admins: Vec<&str> = admins.split_whitespace().skip(1).collect();
    let me = mac::cmd("/usr/bin/id", &["-un"]).unwrap_or_default();
    let mut lines = vec![format!("{} account{} on this Mac:", list.len(), if list.len() == 1 { "" } else { "s" })];
    for u in &list {
        let real = mac::cmd("/usr/bin/dscl", &[".", "read", &format!("/Users/{u}"), "RealName"])
            .ok()
            .map(|t| t.trim_start_matches("RealName:").trim().to_string())
            .filter(|s| !s.is_empty() && s != u);
        lines.push(format!(
            "  {}{} — {}{}",
            real.as_deref().unwrap_or(u),
            real.as_ref().map(|_| format!(" ({u})")).unwrap_or_default(),
            if admins.contains(&u.as_str()) { "administrator" } else { "standard" },
            if *u == me { ", that's you" } else { "" }
        ));
    }
    if mac::read_default("/Library/Preferences/com.apple.loginwindow", "GuestEnabled", false).is_some_and(|v| v == "1") {
        lines.push("  Guest User — turned on".into());
    }
    lines.push("\nTo add or remove accounts, open System Settings › Users & Groups.".into());
    done(lines.join("\n"), "dscl . list /Users UniqueID; dscl . read /Groups/admin GroupMembership")
}

fn saved_passwords() -> Result<Outcome, String> {
    let app = Path::new("/System/Applications/Passwords.app");
    if app.exists() {
        mac::open_path(app, true)?;
        return done("Opened the Passwords app. Unlock it with Touch ID or your Mac password to see your saved passwords, passkeys and Wi-Fi passwords.", "open -a /System/Applications/Passwords.app");
    }
    guide("x-apple.systempreferences:com.apple.Passwords-Settings.extension", "Passwords", "Unlock with Touch ID or your password to see your saved passwords.")
}

// ---------------------------------------------------------------------------
// Emergencies
// ---------------------------------------------------------------------------

fn no_sound() -> Result<Outcome, String> {
    let mut found = vec![];
    let mut fixes = vec![];
    if let Ok(text) = mac::osa("get volume settings") {
        let muted = text.contains("output muted:true");
        let vol = text.split("output volume:").nth(1).and_then(|v| v.split(',').next()).and_then(|v| v.trim().parse::<u8>().ok());
        if muted {
            found.push("Sound is muted.".to_string());
            fixes.push("say “unmute”".to_string());
        }
        match vol {
            Some(0) => {
                found.push("The volume is at zero.".into());
                fixes.push("say “volume to 50%”".into());
            }
            Some(v) if v < 15 => {
                found.push(format!("The volume is very low ({v}%)."));
                fixes.push("say “increase sound”".into());
            }
            Some(v) if !muted => found.push(format!("Volume is {v}% and not muted.")),
            None if text.contains("missing value") => found.push("The current output doesn't let macOS set its volume: use the device's own volume buttons.".into()),
            _ => {}
        }
    }
    if let Ok(audio) = system_profiler("SPAudioDataType") {
        let out = audio
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|g| g["_items"].as_array().cloned().unwrap_or_default())
            .find(|d| d["coreaudio_default_audio_output_device"] == "spaudio_yes");
        if let Some(d) = out {
            let name = d["_name"].as_str().unwrap_or("an unknown device");
            let transport = d["coreaudio_device_transport"].as_str().unwrap_or("");
            let builtin = transport.contains("builtin");
            found.push(format!("Sound is going to: {name}."));
            if !builtin {
                // Sound goes elsewhere: the fix is one click in Sound › Output.
                let opened = mac::show_settings("com.apple.Sound-Settings.extension");
                fixes.push(format!("if you expected the Mac's own speakers, switch the output away from {name} in System Settings › Sound{} (or disconnect it)", if opened { ", which I opened" } else { "" }));
            }
            if transport.contains("virtual") {
                found.push(format!("{name} is a virtual device made by an app (for example a meeting or recording app), so nothing comes out of a real speaker."));
            }
        }
    }
    if mac::cmd("/usr/bin/pgrep", &["-x", "coreaudiod"]).is_err() {
        found.push("The Mac's sound system isn't running.".into());
    }
    fixes.push("if it's still silent, say “restart the sound system” (macOS asks for your password)".into());
    fixes.push("check the app itself: some apps have their own volume or mute button".into());
    done(
        format!("What I checked:\n  {}\n\nTry this:\n  • {}", found.join("\n  "), fixes.join("\n  • ")),
        "osascript get volume settings; system_profiler -json SPAudioDataType; pgrep coreaudiod",
    )
}

fn sound_restart() -> Result<Outcome, String> {
    mac::admin("/usr/bin/killall coreaudiod", "OSBox wants to restart the Mac's sound system.")?;
    let mut back = false;
    for _ in 0..10 {
        thread::sleep(Duration::from_millis(500));
        if mac::osa("get volume settings").is_ok() && mac::cmd("/usr/bin/pgrep", &["-x", "coreaudiod"]).is_ok() {
            back = true;
            break;
        }
    }
    journal::record("system", "Restarted the sound system", Value::Null)?;
    done(
        if back {
            "Restarted the sound system. Try playing something now. If an app still has no sound, quit it and open it again."
        } else {
            "Restarted the sound system, but it hasn't come back yet. Wait a few seconds; if there's still no sound, restart your Mac."
        },
        "killall coreaudiod (admin); pgrep coreaudiod",
    )
}

const CAMERA_APPS: &[&str] = &["zoom.us", "Microsoft Teams", "FaceTime", "Photo Booth", "Webex", "Cisco Webex Meetings", "Slack", "Discord", "Skype", "OBS", "Loom", "Google Chrome", "Safari", "Firefox", "Arc", "Microsoft Edge", "QuickTime Player", "WhatsApp", "Messenger", "Camo", "Signal"];

fn camera() -> Result<Outcome, String> {
    let cams = system_profiler("SPCameraDataType").unwrap_or(Value::Null);
    let names: Vec<String> = cams.as_array().into_iter().flatten().filter_map(|c| c["_name"].as_str().map(str::to_string)).collect();
    let mut lines = vec![];
    if names.is_empty() {
        lines.push("macOS doesn't see any camera. If you use an external webcam, unplug it and plug it in again (try another port). A built-in camera that's missing usually needs a restart.".into());
    } else {
        lines.push(format!("macOS sees: {}.", names.join(", ")));
    }
    let apps = running_apps().unwrap_or_default();
    let users: Vec<&str> = apps.iter().map(|a| a.name.as_str()).filter(|n| CAMERA_APPS.iter().any(|c| c.eq_ignore_ascii_case(n))).collect();
    if !users.is_empty() {
        lines.push(format!("Open apps that may be using the camera: {}. Quit the ones you aren't using and try again: say “quit” and the name.", users.join(", ")));
    }
    // When another app is holding the camera, quitting it is the fix: the privacy
    // page would only be noise. Otherwise permission is the likely cause.
    if users.is_empty() && !names.is_empty() && mac::show_settings("x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Camera") {
        lines.push("I opened Privacy & Security › Camera: make sure the app you want is switched on there. If you just switched it on, quit that app and open it again.".into());
    } else {
        lines.push("Also check System Settings › Privacy & Security › Camera: the app you want must be switched on there.".into());
    }
    lines.push("Still black? Restart your Mac; that resets the camera completely.".into());
    done(lines.join("\n"), "system_profiler -json SPCameraDataType; NSWorkspace runningApplications; open Privacy_Camera")
}

fn input_devices() -> Result<Outcome, String> {
    let bt = system_profiler("SPBluetoothDataType")?;
    let root = bt.get(0).cloned().unwrap_or(Value::Null);
    let state = root["controller_properties"]["controller_state"].as_str().unwrap_or("");
    let mut lines = vec![];
    if state.contains("off") {
        lines.push("Bluetooth is off, so wireless keyboards, mice and trackpads can't connect. Say “turn bluetooth on”, or plug the device in with its cable.".to_string());
    }
    let mut seen = 0;
    for (key, connected) in [("device_connected", true), ("device_not_connected", false)] {
        for entry in root[key].as_array().into_iter().flatten() {
            let Some((name, d)) = entry.as_object().and_then(|o| o.iter().next()) else { continue };
            let kind = d["device_minorType"].as_str().unwrap_or("");
            let lname = name.to_lowercase();
            let is_input = matches!(kind, "Keyboard" | "Mouse" | "Trackpad" | "Keyboard/Pointing") || ["keyboard", "mouse", "trackpad", "mx "].iter().any(|k| lname.contains(k));
            if !is_input {
                continue;
            }
            seen += 1;
            let battery = d["device_batteryLevelMain"].as_str().or_else(|| d["device_batteryLevel"].as_str()).map(|b| format!(", battery {b}")).unwrap_or_default();
            let low = d["device_batteryLevelMain"].as_str().or_else(|| d["device_batteryLevel"].as_str()).and_then(|b| b.trim_end_matches('%').parse::<u8>().ok()).is_some_and(|b| b <= 15);
            lines.push(format!(
                "  {name} — {}{battery}{}",
                if connected { "connected" } else { "not connected" },
                if low { " (low: charge it)" } else { "" }
            ));
        }
    }
    if seen == 0 {
        lines.push("I don't see any Bluetooth keyboard, mouse or trackpad paired with this Mac. Wired (USB) ones don't appear here.".into());
    } else {
        lines.insert(lines.len() - seen, "Your keyboards, mice and trackpads:".into());
    }
    lines.push("\nIf one is not connected: switch it off and on, charge it (or replace its batteries), then click it once or plug it in with a cable to reconnect. If it still won't connect, remove it in System Settings › Bluetooth and pair it again.".into());
    done(lines.join("\n"), "system_profiler -json SPBluetoothDataType")
}

pub fn safe_mode_text(apple_silicon: bool) -> String {
    let steps = if apple_silicon {
        "Your Mac has an Apple chip. To start in safe mode:\n  1. Shut down the Mac and wait 10 seconds.\n  2. Press and hold the power button until “Loading startup options” appears.\n  3. Click your startup disk (usually Macintosh HD).\n  4. Hold the Shift key and click “Continue in Safe Mode”.\n  5. Log in (you may need to log in twice)."
    } else {
        "Your Mac has an Intel processor. To start in safe mode:\n  1. Restart the Mac (or turn it on).\n  2. Immediately press and hold the Shift key.\n  3. Let go when you see the login window.\n  4. Log in (you may need to log in twice)."
    };
    format!("{steps}\n\n“Safe Boot” appears in the menu bar at the top of the login screen. Safe mode starts only the essentials, which helps find out whether an add-on or login item causes a problem. Restart normally to leave it.")
}

pub fn reinstall_text(apple_silicon: bool) -> String {
    let open = if apple_silicon {
        "Shut down the Mac, then press and hold the power button until “Loading startup options” appears. Click Options, then Continue."
    } else {
        "Restart the Mac and immediately hold Command-R until you see the Apple logo."
    };
    format!(
        "Reinstalling macOS keeps your files and apps, but back up first (Time Machine or iCloud) to be safe.\n\n  1. {open}\n  2. Choose your user and enter your password if asked.\n  3. Pick “Reinstall macOS” and follow the steps. It needs the internet and takes about an hour.\n\nTo erase everything instead (before selling or giving away the Mac), use System Settings › General › Transfer or Reset › Erase All Content and Settings. That deletes all your files, so back up first."
    )
}

// ---------------------------------------------------------------------------
// Tests (pure parsing and routing; nothing here changes the Mac)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::router::{self, normalize};
    use crate::actions::Routed;
    use Action::*;

    fn r(s: &str) -> Option<Action> {
        route(&normalize(s))
    }

    fn full(s: &str) -> Option<Act> {
        match router::route(s) {
            Some(Routed::Act(a)) => Some(a),
            _ => None,
        }
    }

    #[test]
    fn performance_routes() {
        assert_eq!(r("why is my Mac slow"), Some(Slow));
        assert_eq!(r("my computer is running slow"), Some(Slow));
        assert_eq!(r("what's using my cpu"), Some(Slow));
        assert_eq!(r("quit Chrome"), Some(Quit("chrome".into())));
        assert_eq!(r("quit the Pages app"), Some(Quit("pages".into())));
        #[cfg(target_os = "macos")]
        {
            assert_eq!(r("quit Music"), Some(Quit("music".into())));
            assert_eq!(r("quit the Music app"), Some(Quit("music".into())));
            assert_eq!(app_after(&super::super::router::normalize("quit music downloads"), 1), None);
        }
        assert_eq!(r("Zoom is frozen"), Some(ForceQuit("zoom".into())));
        assert_eq!(r("google chrome isn't responding"), Some(ForceQuit("google chrome".into())));
        assert_eq!(r("force quit Zoom"), Some(ForceQuit("zoom".into())));
        assert_eq!(r("kill safari"), Some(ForceQuit("safari".into())));
        assert_eq!(r("kill port 3000"), None);
        assert_eq!(r("what apps are open"), Some(RunningApps));
        assert_eq!(r("show running apps"), Some(RunningApps));
        assert_eq!(r("how much battery"), Some(BatteryLevel));
        assert_eq!(r("what's my battery level"), Some(BatteryLevel));
        assert_eq!(r("is my battery healthy"), Some(BatteryHealth));
        assert_eq!(r("how many cycles does my battery have"), Some(BatteryHealth));
        assert_eq!(r("is my charger working"), Some(Charger));
        assert_eq!(r("is my mac charging"), Some(Charger));
        assert_eq!(r("what's using battery"), Some(BatteryDrain));
        assert_eq!(r("what is draining my battery"), Some(BatteryDrain));
        assert_eq!(r("when did I last restart"), Some(Uptime));
        assert_eq!(r("how long has my mac been on"), Some(Uptime));
        assert_eq!(r("why is my Mac hot"), Some(Heat));
        assert_eq!(r("my laptop is overheating"), Some(Heat));
        assert_eq!(r("fans are so loud"), Some(Heat));
    }

    #[test]
    fn power_routes() {
        assert_eq!(r("keep my Mac awake for 2 hours"), Some(KeepAwake(Some(120))));
        assert_eq!(r("keep the screen on for 30 minutes"), Some(KeepAwake(Some(30))));
        assert_eq!(r("stay awake"), Some(KeepAwake(Some(60))));
        assert_eq!(r("keep my mac awake until I say stop"), Some(KeepAwake(None)));
        assert_eq!(r("stop keeping my mac awake"), Some(KeepAwakeStop));
        assert_eq!(r("let my mac sleep again"), Some(KeepAwakeStop));
        assert_eq!(r("put my Mac to sleep"), Some(SleepNow));
        assert_eq!(r("sleep now"), Some(SleepNow));
        assert_eq!(r("sleep in 30 minutes"), Some(SleepIn(30)));
        assert_eq!(r("put my mac to sleep in an hour"), Some(SleepIn(60)));
        assert_eq!(r("cancel the sleep timer"), Some(SleepTimerCancel));
        assert_eq!(r("turn off the screen"), Some(DisplayOff));
        assert_eq!(r("turn my screen off"), Some(DisplayOff));
        assert_eq!(r("lock my Mac"), Some(Lock));
        assert_eq!(r("lock the screen"), Some(Lock));
        assert_eq!(r("lock screen settings"), None);
        assert_eq!(r("restart my Mac"), Some(Power(PowerKind::Restart)));
        assert_eq!(r("reboot the computer"), Some(Power(PowerKind::Restart)));
        assert_eq!(r("shut down"), Some(Power(PowerKind::ShutDown)));
        assert_eq!(r("turn off my mac"), Some(Power(PowerKind::ShutDown)));
        assert_eq!(r("log out"), Some(Power(PowerKind::LogOut)));
        assert_eq!(r("log me out"), Some(Power(PowerKind::LogOut)));
        assert_eq!(r("restart wifi"), None);
        assert_eq!(r("restart zoom"), None);
        assert_eq!(r("my Mac restarted by itself"), Some(WhyRestart));
        assert_eq!(r("why did my mac restart"), Some(WhyRestart));
        assert_eq!(r("which apps keep crashing"), Some(Crashes));
        assert_eq!(r("show crash reports"), Some(Crashes));
        assert_eq!(r("what opens when I log in"), Some(StartupApps));
        assert_eq!(r("show my login items"), Some(StartupApps));
        assert_eq!(r("stop charging at 80%"), Some(ChargeLimit));
        assert_eq!(r("set a charge limit"), Some(ChargeLimit));
        assert_eq!(r("what's been using memory today"), Some(MemoryHistory));
        assert_eq!(r("show memory hogs"), Some(MemoryHistory));
    }

    #[test]
    fn schedule_routes() {
        let s = |kind, hour, minute, days: &str| Some(Schedule(Sched { kind, hour, minute, days: days.into() }));
        assert_eq!(r("turn off every night at 11"), s(SchedKind::ShutDown, 23, 0, "MTWRFSU"));
        assert_eq!(r("shut down my mac every weekday at 10:30 pm"), s(SchedKind::ShutDown, 22, 30, "MTWRF"));
        assert_eq!(r("turn my mac on every morning at 7"), s(SchedKind::On, 7, 0, "MTWRFSU"));
        assert_eq!(r("sleep every night at 1am"), s(SchedKind::Sleep, 1, 0, "MTWRFSU"));
        assert_eq!(r("show my power schedule"), Some(ScheduleShow));
        assert_eq!(r("cancel the power schedule"), Some(ScheduleCancel));
    }

    #[test]
    fn about_routes() {
        assert_eq!(r("what Mac do I have"), Some(Model));
        assert_eq!(r("how old is my mac"), Some(Model));
        assert_eq!(r("what macOS am I on"), Some(MacOs));
        assert_eq!(r("which macos am I running"), Some(MacOs));
        assert_eq!(r("how much RAM do I have"), Some(MemoryStorage));
        assert_eq!(r("how much memory does my mac have"), Some(MemoryStorage));
        assert_eq!(r("what's my serial number"), Some(Serial));
        assert_eq!(r("show serial number"), Some(Serial));
        assert_eq!(r("what monitors are connected"), Some(Displays));
        assert_eq!(r("what's my screen resolution"), Some(Displays));
        assert_eq!(r("make my monitor sharper"), Some(Resolution));
        assert_eq!(r("change resolution"), Some(Resolution));
    }

    #[test]
    fn account_routes() {
        assert_eq!(r("what's my account name"), Some(WhoAmI));
        assert_eq!(r("who am I logged in as"), Some(WhoAmI));
        assert_eq!(r("can I install things"), Some(IsAdmin));
        assert_eq!(r("am I an admin"), Some(IsAdmin));
        assert_eq!(r("what accounts are on this Mac"), Some(Users));
        assert_eq!(r("list users"), Some(Users));
        assert_eq!(r("change my login password"), Some(ChangePassword));
        assert_eq!(r("change my mac password"), Some(ChangePassword));
        assert_eq!(r("show my saved passwords"), Some(SavedPasswords));
        assert_eq!(r("open the passwords app"), Some(SavedPasswords));
        assert_eq!(r("let my friend use my Mac"), Some(Guest));
        assert_eq!(r("turn on the guest account"), Some(Guest));
        assert_eq!(r("change my wifi password"), None);
    }

    #[test]
    fn emergency_routes() {
        assert_eq!(r("everything is stuck"), Some(Frozen));
        assert_eq!(r("my mac is frozen"), Some(Frozen));
        assert_eq!(r("spinning beach ball everywhere"), Some(Frozen));
        assert_eq!(r("Finder isn't responding"), Some(FinderStuck));
        assert_eq!(r("restart finder"), Some(FinderStuck));
        assert_eq!(r("the dock is frozen"), Some(DockStuck(false)));
        assert_eq!(r("menu bar is stuck"), Some(DockStuck(true)));
        assert_eq!(r("my sound isn't working"), Some(NoSound));
        assert_eq!(r("I can't hear anything"), Some(NoSound));
        assert_eq!(r("restart the sound system"), Some(SoundRestart));
        assert_eq!(r("camera not working"), Some(Camera));
        assert_eq!(r("my webcam is black"), Some(Camera));
        assert_eq!(r("mouse not working"), Some(InputDevices));
        assert_eq!(r("my keyboard stopped working"), Some(InputDevices));
        assert_eq!(r("start in safe mode"), Some(SafeMode));
        assert_eq!(r("reinstall macOS"), Some(Reinstall));
        assert_eq!(r("how do I get into recovery mode"), Some(Reinstall));
    }

    #[test]
    fn full_router_reaches_this_area() {
        assert_eq!(full("why is my mac slow"), Some(Act::System(Slow)));
        assert_eq!(full("Zoom is frozen"), Some(Act::System(ForceQuit("zoom".into()))));
        assert_eq!(full("how much battery"), Some(Act::System(BatteryLevel)));
        assert_eq!(full("my sound isn't working"), Some(Act::System(NoSound)));
        match router::route("how do I lock my mac") {
            Some(Routed::Reply(t)) => assert!(t.contains("lock my mac")),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn leaves_p1_and_other_areas_alone() {
        for p in [
            "increase sound", "volume to 30%", "mute", "unmute", "what's the volume", "brighter", "decrease brightness",
            "brightness to 50%", "turn wifi off", "turn on wi-fi", "is wifi on", "turn power saver on", "turn on low power mode",
            "is low power mode on", "turn low power mode off", "find pdf files in this folder", "find files named invoice",
            "show me files in this folder", "open downloads", "what is my ip", "what's my public ip", "empty trash",
            "open safari", "help", "undo", "what did you change", "git status", "show my path", "which python",
            // other areas
            "turn on dark mode", "connect to my wifi network", "what's taking up space", "empty my downloads folder",
            "is bluetooth on", "printer is offline", "convert this image to png", "uninstall zoom", "kill the process on port 3000",
            "show hidden files", "take a screenshot", "what is the weather", "translate hello",
        ] {
            assert_eq!(r(p), None, "{p:?} should not be claimed by the system area");
        }
        assert_eq!(full("turn power saver on"), Some(Act::LowPowerSet(true)));
        assert_eq!(full("is low power mode on"), Some(Act::LowPowerGet));
        assert_eq!(full("increase sound"), Some(Act::VolumeSet(crate::actions::Level::Up(10))));
    }

    #[test]
    fn durations_and_times() {
        let d = |s: &str| duration_minutes(&normalize(s));
        assert_eq!(d("for 2 hours"), Some(120));
        assert_eq!(d("for 45 minutes"), Some(45));
        assert_eq!(d("for half an hour"), Some(30));
        assert_eq!(d("for an hour"), Some(60));
        assert_eq!(d("90min"), Some(90));
        assert_eq!(d("for a while"), None);
        assert_eq!(clock_time("turn off at 11", true), Some((23, 0)));
        assert_eq!(clock_time("turn on at 7", false), Some((7, 0)));
        assert_eq!(clock_time("at 11:30 pm", false), Some((23, 30)));
        assert_eq!(clock_time("at 23:15", true), Some((23, 15)));
        assert_eq!(clock_time("every night at 12am", true), Some((0, 0)));
        assert_eq!(clock_time("at 12 noon", true), Some((12, 0)));
        assert_eq!(clock_time("every morning at 6", true), Some((6, 0)));
        assert_eq!(clock_time("every day", true), None);
        assert_eq!(clock_text(23, 0), "11:00 PM");
        assert_eq!(clock_text(0, 5), "12:05 AM");
        assert_eq!(minutes_text(90), "1 hour 30 minutes");
        assert_eq!(minutes_text(1), "1 minute");
    }

    #[test]
    fn schedule_args() {
        let s = Sched { kind: SchedKind::ShutDown, hour: 23, minute: 5, days: "MTWRF".into() };
        assert_eq!(pmset_repeat_args(&s), vec!["repeat", "shutdown", "MTWRF", "23:05:00"]);
        let on = Sched { kind: SchedKind::On, hour: 7, minute: 0, days: "MTWRFSU".into() };
        assert_eq!(pmset_repeat_args(&on)[1], "wakeorpoweron");
        assert!(valid_days("SU") && !valid_days("XYZ") && !valid_days(""));
        let text = "Repeating power events:\n  wakepoweron at 7:00AM every day\n  shutdown at 11:00PM weekdays only\n\nScheduled power events:\n [0]  wake at 11/30/2026 10:36:29 by 'x'\n";
        assert_eq!(parse_repeating(text), vec!["wakepoweron at 7:00AM every day", "shutdown at 11:00PM weekdays only"]);
        assert!(parse_repeating("Scheduled power events:\n [0]  wake at 11/30/2026").is_empty());
    }

    #[test]
    fn battery_parsing() {
        let t = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=24903779)\t72%; charging; 0:56 remaining present: true";
        assert_eq!(parse_batt(t), Some(Batt { source: "AC Power".into(), percent: 72, state: "charging".into(), remaining: Some("56 minutes".into()) }));
        let t = "Now drawing from 'Battery Power'\n -InternalBattery-0 (id=1)\t45%; discharging; (no estimate) present: true";
        let b = parse_batt(t).unwrap();
        assert_eq!((b.percent, b.state.as_str(), b.remaining), (45, "discharging", None));
        let t = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=1)\t80%; AC attached; not charging present: true";
        assert_eq!(parse_batt(t).unwrap().state, "AC attached");
        assert_eq!(parse_batt("Now drawing from 'AC Power'\n"), None);
        let kv = parse_kv(" Wattage = 68W\n Adapter Name = 70W USB-C Power Adapter \n");
        assert_eq!(kv.get("Wattage").map(String::as_str), Some("68W"));
        assert!(health_text("Normal", "99%", Some(84)).contains("healthy"));
        assert!(health_text("Service Recommended", "70%", Some(1200)).contains("serviced"));
        let top = "Processes: 1\nPID    POWER\n1 2.0\n\nProcesses: 2\nPID    POWER\n25814  63.6\n436    6.7\n";
        assert_eq!(parse_top_power(top), vec![(25814, 63.6), (436, 6.7)]);
        assert_eq!(parse_therm("Note: No thermal warning level has been recorded\n"), (false, None));
        assert_eq!(parse_therm("CPU_Speed_Limit \t= 70\n"), (false, Some(70)));
    }

    #[test]
    fn process_parsing() {
        let ps = "  123  45.0  204800 /Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Helper (Renderer).app/Contents/MacOS/Google Chrome Helper (Renderer)\n  124  5.0  102400 /Applications/Google Chrome.app/Contents/MacOS/Google Chrome\n    1   0.1   9000 /sbin/launchd\n   77  2.0   5000 kernel_task\n";
        let procs = parse_ps(ps);
        assert_eq!(procs.len(), 4);
        assert_eq!(procs[0].pid, 123);
        let g = by_app(&procs);
        assert_eq!(g[0].0, "Google Chrome");
        assert_eq!(g[0].1, 50.0);
        assert_eq!(g[0].2, 307200);
        assert_eq!(app_of("/System/Library/CoreServices/Finder.app/Contents/MacOS/Finder"), "Finder");
        assert_eq!(app_of("claude"), "claude");
        assert!(friendly("mds_stores").contains("Spotlight"));
        let apps = parse_running("Google Chrome\t15153\tcom.google.Chrome\tfalse\nzoom.us\t99\tus.zoom.xos\ttrue\nCode\t833\tcom.microsoft.VSCode\tfalse\n");
        assert_eq!(apps.len(), 3);
        assert!(apps[1].active);
        assert_eq!(match_app(&apps, "chrome").map(|a| a.pid), Some(15153));
        assert_eq!(match_app(&apps, "Zoom").map(|a| a.pid), Some(99));
        assert_eq!(match_app(&apps, "vs code").map(|a| a.pid), Some(833));
        assert_eq!(match_app(&apps, "photoshop"), None);
        assert_eq!(parse_swap_used("total = 4096.00M  used = 2647.69M  free = 1448.31M  (encrypted)"), Some("2.6 GB".into()));
        assert_eq!(parse_boottime("{ sec = 1794713268, usec = 228095 } Sat Nov 14 22:27:48 2026"), Some(1794713268));
        let samples = "100 2048 /Applications/Docker.app/Contents/MacOS/com.docker.backend\n100 1024 claude\n700 4096 /Applications/Docker.app/Contents/MacOS/com.docker.backend\n5 9999 old\n";
        let (n, v) = summarize_samples(samples, 50);
        assert_eq!(n, 2);
        assert_eq!(v[0], ("Docker".into(), 3072, 4096));
    }

    #[test]
    fn about_parsing() {
        assert_eq!(parse_product_name("      \"product-name\" = <\"MacBook Pro (14-inch, M5 Pro)\">\n"), Some("MacBook Pro (14-inch, M5 Pro)".into()));
        assert_eq!(chip_years("Apple M5 Pro"), Some("2025–2026"));
        assert_eq!(chip_years("Apple M1"), Some("2020–2022"));
        assert_eq!(chip_years("Intel Core i7"), None);
        assert_eq!(macos_name("15.2"), Some("Sequoia"));
        assert_eq!(macos_name("10.15.7"), Some("Catalina"));
        assert_eq!(macos_name("27.0.1"), None);
        let disk = "   Disk Size:                 994.6 GB (994610155520 Bytes) (exactly 1 512-Byte-Units)\n   Container Total Space:     994.6 GB (994610155520 Bytes) (exactly 1)\n   Container Free Space:      458.5 GB (458499244032 Bytes) (exactly 2)\n";
        assert_eq!(parse_disk(disk), Some((994610155520, 458499244032)));
        let v: Value = serde_json::from_str(r#"[{"_name":"Apple M5 Pro","spdisplays_ndrvs":[{"_name":"Color LCD","_spdisplays_pixels":"3024 x 1964","_spdisplays_resolution":"1512 x 982 @ 120.00Hz","spdisplays_main":"spdisplays_yes","spdisplays_connection_type":"spdisplays_internal"},{"_name":"DELL U2720Q","_spdisplays_resolution":"2560 x 1440 @ 60.00Hz"}]}]"#).unwrap();
        let d = parse_displays(&v);
        assert_eq!(d.len(), 2);
        assert!(d[0].main && d[0].builtin);
        assert!(!d[1].builtin);
        assert_eq!(parse_iso("1970-01-02T00:00:01Z"), Some(86401));
        assert_eq!(parse_iso("2026-10-26T02:53:38Z"), Some(1792983218));
        let ips = r#"{"app_name":"Zoom","timestamp":"2026-11-29","bug_type":"309","os_version":"macOS 27"}"#;
        assert_eq!(classify_ips(ips, "x", 5).map(|r| (r.name, r.kind)), Some(("Zoom".into(), "crash")));
        assert_eq!(classify_ips(r#"{"is_simulated":1,"app_name":"a","bug_type":"309"}"#, "x", 5), None);
        assert_eq!(classify_ips(r#"{"bug_type":"298"}"#, "x", 5), None);
        assert_eq!(classify_ips(r#"{"bug_type":"210"}"#, "kernel", 5).map(|r| r.kind), Some("panic"));
    }

    #[test]
    fn account_parsing() {
        assert!(in_admin("staff everyone localaccounts admin _lpadmin"));
        assert!(!in_admin("staff everyone _lpadmin"));
        let users = parse_users("_amavisd 83\ndaemon 1\nnobody -2\ntapa 501\nguestfriend 502\n_hidden 600\n");
        assert_eq!(users, vec!["tapa", "guestfriend"]);
        assert!(safe_mode_text(true).contains("power button"));
        assert!(safe_mode_text(false).contains("Shift"));
        assert!(reinstall_text(false).contains("Command-R"));
    }

    #[test]
    fn say_it_round_trips() {
        for a in [Slow, RunningApps, BatteryLevel, BatteryHealth, Charger, BatteryDrain, Uptime, Heat, KeepAwakeStop, SleepNow, SleepTimerCancel, DisplayOff, Lock, Power(PowerKind::Restart), Power(PowerKind::ShutDown), Power(PowerKind::LogOut), WhyRestart, Crashes, StartupApps, ScheduleShow, ScheduleCancel, ChargeLimit, MemoryHistory, Model, MacOs, MemoryStorage, Serial, Displays, Resolution, WhoAmI, IsAdmin, Users, ChangePassword, SavedPasswords, Guest, Frozen, FinderStuck, DockStuck(true), DockStuck(false), NoSound, SoundRestart, Camera, InputDevices, SafeMode, Reinstall, KeepAwake(Some(120)), SleepIn(30)] {
            let phrase = say_it(&a).unwrap();
            assert_eq!(r(&phrase), Some(a.clone()), "say_it phrase {phrase:?} should route back");
        }
        let s = Schedule(Sched { kind: SchedKind::ShutDown, hour: 23, minute: 0, days: "MTWRFSU".into() });
        assert_eq!(r(&say_it(&s).unwrap()), Some(s));
        assert_eq!(r(&say_it(&Quit("Safari".into())).unwrap()), Some(Quit("safari".into())));
    }
}

