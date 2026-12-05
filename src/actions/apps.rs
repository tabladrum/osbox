//! Apps, browser, media playback, personal apps and automation: ACTIONS.md sections 10, 11, 21, 22 and 26.
//! Interface used by actions/mod.rs: route → start (preview or run) → run.
//!
//! Everything that touches another app or a framework goes through osascript with the
//! user's text passed as script arguments (`on run argv` / `function run(argv)`), never
//! spliced into script source. LaunchServices, EventKit, Contacts and media keys are
//! reached from JavaScript for Automation, so no helper binary is needed.
use super::{done, files, journal, mac, router::Req, undo_steps, Act, Context, Outcome};
use crate::process;
use serde_json::{json, Value};
use std::{
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

// ---------- Types ----------

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum MediaKey {
    PlayPause,
    /// "play music": start music even when nothing is open yet.
    Start,
    Next,
    Previous,
}

/// Day part of a date the person typed.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum Day {
    Today,
    Tomorrow,
    /// 0 = Sunday … 6 = Saturday.
    Weekday(u8),
    /// Month (1–12), day of month.
    Date(u8, u8),
    /// "in 10 minutes": seconds from now.
    In(u64),
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, PartialEq, Default)]
pub struct When {
    pub day: Option<Day>,
    /// Hour (0–23), minute.
    pub time: Option<(u8, u8)>,
    /// When it ends, for a span like "12-1" or "from 7pm to 8pm".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<(u8, u8)>,
}

// Written like the derived form, with `end` only when there is one, so stored
// readings ("When { day: None, time: Some((16, 0)) }") keep their spelling.
impl std::fmt::Debug for When {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut s = f.debug_struct("When");
        s.field("day", &self.day).field("time", &self.time);
        if self.end.is_some() {
            s.field("end", &self.end);
        }
        s.finish()
    }
}

/// What a scheduled job does. Each maps to one fixed command.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum Task {
    EmptyTrash,
    DarkMode(bool),
    OpenApp(String),
    OpenWebsite(String),
    Shortcut(String),
    Notify(String),
}

/// When a scheduled job runs.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum Repeat {
    Daily(u8, u8),
    Weekdays(u8, u8),
    /// Weekday (0 = Sunday), hour, minute.
    Weekly(u8, u8, u8),
    /// Day of month, hour, minute.
    Monthly(u8, u8, u8),
    Hourly,
    AtLogin,
    OnMount,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum Action {
    // 10. Apps
    ListApps,
    AppVersion(String),
    Uninstall(String),
    DefaultAppGet(Vec<String>),
    DefaultAppSet { exts: Vec<String>, app: String },
    DefaultBrowserGet,
    DefaultBrowserSet(String),
    CantOpen(Option<String>),
    MacUpdates,
    // 11. Browser
    OpenWebsite(String),
    BrowserDownloads(Option<String>),
    /// Reads memory use; Apply quits and reopens the browser.
    BrowserSlow(Option<String>),
    ClearHistory(Option<String>),
    PrivateWindow(Option<String>),
    // 21. Music and media playback
    Media(MediaKey),
    NowPlaying,
    PlayPlaylist(String),
    AirPlay,
    // 22. Personal apps
    Timer { secs: u64, label: String },
    AlertAt { when: When, label: String },
    Agenda(Day),
    AddEvent { title: String, when: When },
    AddReminder { text: String, when: Option<When> },
    ShowReminders,
    NewNote(String),
    FindNote(String),
    FindContact(String),
    UnreadMail,
    /// file: a path, a file name, or None for the Finder selection. to: a name or address.
    EmailFile { file: Option<String>, to: Option<String> },
    // 26. Automation and schedules
    Schedule { task: Task, repeat: Repeat },
    ListAutomations,
    RemoveAutomation(String),
    RunShortcut(String),
    ListShortcuts,
    /// A fixed explanation (unsupported trigger, missing detail).
    Explain(#[serde(deserialize_with = "crate::actions::typed::static_str")] crate::actions::typed::Fixed),
}

/// Help topic: (title, words that select it in "help <topic>", examples).
pub const HELP: (&str, &[&str], &str) = (
    "Apps, browser, music, calendar, notes and automation",
    &["apps", "app", "browser", "music", "calendar", "reminders", "notes", "contacts", "mail", "timer", "automation", "schedule", "shortcuts"],
    "Apps
  what apps do I have · what version is Slack · uninstall Zoom
  open PDFs with Preview · what opens PDF files
  make Chrome my default browser · what is my default browser
  my app won't open · is my Mac up to date

Browser
  open google.com · where does Chrome save downloads · Safari is slow
  clear my browsing history · open a private window

Music
  pause the music · next song · previous song · what song is this
  play my Focus playlist · show my screen on the TV

Calendar, reminders, notes, contacts, mail
  set a timer for 10 minutes · alert me at 3pm
  what's on my calendar today · add dentist Friday 3pm
  remind me to call mom tomorrow · what are my reminders
  make a note: passport number 123 · find my note about passport
  what's John's phone number · do I have new email · email this PDF to Sarah

Automation
  empty trash every Sunday · dark mode at 8pm every day
  open Mail every weekday at 9am · what have I scheduled
  stop the Sunday trash job · run my Morning shortcut · what shortcuts do I have",
);

// ---------- Small text helpers ----------

/// Original words (case kept) without surrounding punctuation.
pub(super) fn raw_words(raw: &str) -> Vec<String> {
    raw.split_whitespace()
        .map(|w| w.trim_matches(|c: char| "\"'“”‘’,?!;()[]".contains(c)).trim_end_matches(['.', ':']).to_string())
        .filter(|w| !w.is_empty())
        .collect()
}

/// Lowercase tokens of the original text, keeping ':' so "15:30" survives.
pub(super) fn toks(raw: &str) -> Vec<String> {
    raw_words(&raw.replace(['’', '‘'], "'")).iter().map(|w| w.to_lowercase()).collect()
}

/// Text after the first occurrence of one of `keys` (lowercase, word-bounded) in the raw request.
pub(super) fn raw_after(raw: &str, keys: &[&str]) -> Option<String> {
    let lower = format!(" {} ", raw.to_ascii_lowercase());
    let padded = format!(" {raw} ");
    for key in keys {
        if let Some(i) = lower.find(&format!(" {key} ")) {
            let rest = padded[i + key.len() + 2..].trim().trim_matches(|c: char| c == ':' || c == '"' || c == '“' || c == '”').trim();
            if !rest.is_empty() {
                return Some(rest.to_string());
            }
        }
    }
    None
}

fn strip_prefix_words(words: &[String], drop: &[&str]) -> Vec<String> {
    let start = words.iter().position(|w| !drop.contains(&w.to_lowercase().as_str())).unwrap_or(words.len());
    words[start..].to_vec()
}

pub(super) fn clean_end(text: &str) -> String {
    text.trim().trim_end_matches(['?', '.', '!', ',']).trim().to_string()
}

const WEEKDAYS: [&str; 7] = ["sunday", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday"];
const MONTHS: [&str; 12] = ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];

fn weekday(word: &str) -> Option<u8> {
    let w = word.trim_end_matches('s');
    WEEKDAYS.iter().position(|d| *d == w || (w.len() >= 3 && *d == format!("{w}day")) ).map(|i| i as u8).or_else(|| {
        match w {
            "mon" => Some(1),
            "tue" | "tues" => Some(2),
            "wed" | "weds" => Some(3),
            "thu" | "thur" | "thurs" => Some(4),
            "fri" => Some(5),
            "sat" => Some(6),
            _ => None,
        }
    })
}

fn month(word: &str) -> Option<u8> {
    let w = word.trim_end_matches('.');
    MONTHS.iter().position(|m| *m == w || (w.len() >= 3 && w != "may" && m.starts_with(w) && w.len() <= 4)).map(|i| i as u8 + 1).or((w == "may").then_some(5))
}

fn ordinal(word: &str) -> Option<u8> {
    let n = word.trim_end_matches(|c: char| c.is_ascii_alphabetic()).parse::<u8>().ok()?;
    (1..=31).contains(&n).then_some(n)
}

fn small_number(word: &str) -> Option<f64> {
    if let Ok(n) = word.parse::<f64>() {
        return Some(n);
    }
    Some(match word {
        "a" | "an" | "one" => 1.0,
        "two" => 2.0,
        "three" => 3.0,
        "four" => 4.0,
        "five" => 5.0,
        "six" => 6.0,
        "seven" => 7.0,
        "eight" => 8.0,
        "nine" => 9.0,
        "ten" => 10.0,
        "eleven" => 11.0,
        "twelve" => 12.0,
        "fifteen" => 15.0,
        "twenty" => 20.0,
        "thirty" => 30.0,
        "forty" => 40.0,
        "forty-five" => 45.0,
        "fifty" => 50.0,
        "sixty" => 60.0,
        "ninety" => 90.0,
        _ => return None,
    })
}

fn unit_secs(word: &str) -> Option<u64> {
    Some(match word {
        "s" | "sec" | "secs" | "second" | "seconds" => 1,
        "m" | "min" | "mins" | "minute" | "minutes" => 60,
        "h" | "hr" | "hrs" | "hour" | "hours" => 3600,
        _ => return None,
    })
}

/// "10 minutes", "1h 30m", "half an hour", "90s" → seconds.
pub fn parse_duration(t: &[String]) -> Option<u64> {
    let mut total = 0f64;
    let mut found = false;
    let mut i = 0;
    while i < t.len() {
        let w = t[i].as_str();
        if w == "half" && t.get(i + 1).is_some_and(|n| n == "an" || n == "a") && t.get(i + 2).is_some_and(|n| n.starts_with("hour")) {
            total += 1800.0;
            found = true;
            i += 3;
            continue;
        }
        let digits: String = w.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
        let (n, unit) = if !digits.is_empty() && digits.len() < w.len() {
            (digits.parse::<f64>().ok(), Some(w[digits.len()..].to_string()))
        } else {
            (small_number(w), t.get(i + 1).cloned())
        };
        if let (Some(n), Some(unit)) = (n, unit) {
            if let Some(mult) = unit_secs(&unit) {
                total += n * mult as f64;
                found = true;
                i += if digits.len() < w.len() && !digits.is_empty() { 1 } else { 2 };
                continue;
            }
        }
        i += 1;
    }
    (found && total >= 1.0).then_some(total.round() as u64)
}

/// A clock time in one token (plus the next token for "3 pm"); `prev` allows "at 3".
fn clock_token(word: &str, next: &str, prev: &str) -> Option<(u8, u8)> {
    let mut body = word;
    let mut pm: Option<bool> = None;
    for (suffix, is_pm) in [("a.m", false), ("p.m", true), ("am", false), ("pm", true)] {
        if let Some(b) = word.strip_suffix(suffix) {
            if !b.is_empty() {
                body = b;
                pm = Some(is_pm);
                break;
            }
        }
    }
    if pm.is_none() {
        pm = match next {
            "am" | "a.m" => Some(false),
            "pm" | "p.m" => Some(true),
            _ => None,
        };
    }
    if body.is_empty() || !body.chars().all(|c| c.is_ascii_digit() || c == ':' || c == '.') || !body.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let sep = if body.contains(':') { Some(':') } else if pm.is_some() && body.contains('.') { Some('.') } else { None };
    let (h, m) = match sep {
        Some(s) => {
            let (h, m) = body.split_once(s)?;
            (h.parse::<u8>().ok()?, m.parse::<u8>().ok()?)
        }
        None => (body.parse::<u8>().ok()?, 0),
    };
    if h > 23 || m > 59 {
        return None;
    }
    match pm {
        Some(is_pm) => {
            if h == 0 || h > 12 {
                return None;
            }
            Some((h % 12 + if is_pm { 12 } else { 0 }, m))
        }
        None if sep.is_some() => Some((h, m)),
        None if prev == "at" || next == "o'clock" || next == "oclock" => {
            if h == 0 || h > 12 {
                return (h <= 23).then_some((h, 0));
            }
            // "at 3" means the afternoon; "at 9" the morning.
            Some((if (1..=7).contains(&h) { h + 12 } else { h }, 0))
        }
        None => None,
    }
}

pub fn parse_time(t: &[String]) -> Option<(u8, u8)> {
    // A span ("12-1", "from 12 to 1pm") starts at its first time.
    if let Some((.., start, _)) = time_range(t) {
        return Some(start);
    }
    for (i, w) in t.iter().enumerate() {
        match w.as_str() {
            "noon" | "midday" => return Some((12, 0)),
            "midnight" => return Some((0, 0)),
            _ => {}
        }
        let next = t.get(i + 1).map(String::as_str).unwrap_or("");
        let prev = i.checked_sub(1).and_then(|j| t.get(j)).map(String::as_str).unwrap_or("");
        if let Some((h, m)) = clock_token(w, next, prev) {
            // No am/pm written: "in the morning" / "tonight" decide ("at 7 in
            // the morning" is 7:00, not 19:00).
            let explicit = ["am", "pm", "a.m", "p.m"].iter().any(|x| w.ends_with(x) || next == *x);
            // (A 24-hour time like "22:30" is already past 12 and unaffected.)
            if !explicit {
                let has = |k: &str| t.iter().any(|x| x == k);
                if has("morning") && (13..=23).contains(&h) {
                    return Some((h - 12, m));
                }
                if (has("evening") || has("tonight") || has("night") || has("afternoon")) && (1..=11).contains(&h) {
                    return Some((h + 12, m));
                }
            }
            return Some((h, m));
        }
    }
    None
}

pub fn parse_day(t: &[String]) -> Option<Day> {
    for (i, w) in t.iter().enumerate() {
        match w.as_str() {
            "today" | "tonight" => return Some(Day::Today),
            "tomorrow" | "tmrw" => return Some(Day::Tomorrow),
            "in" => {
                let end = (i + 5).min(t.len());
                if let Some(s) = parse_duration(&t[i + 1..end]) {
                    return Some(Day::In(s));
                }
            }
            _ => {}
        }
        if let Some(m) = month(w) {
            let next = t.get(i + 1).and_then(|n| ordinal(n));
            let prev = i.checked_sub(1).and_then(|j| t.get(j)).and_then(|p| ordinal(p));
            if w == "may" && next.is_none() {
                continue;
            }
            if let Some(d) = next.or(prev) {
                return Some(Day::Date(m, d));
            }
        }
        if WEEKDAYS.iter().any(|d| w.trim_end_matches('s') == *d) {
            return weekday(w).map(Day::Weekday);
        }
    }
    None
}

pub fn parse_when(t: &[String]) -> When {
    When { day: parse_day(t), time: parse_time(t), end: time_range(t).map(|(.., end)| end) }
}

/// One side of a time span: hour, minute, am/pm if written (on the word or as
/// the next word), and whether the next word was used.
fn span_side(word: &str, next: &str) -> Option<(u8, u8, Option<bool>, bool)> {
    match word {
        "noon" | "midday" => return Some((12, 0, Some(true), false)),
        "midnight" => return Some((12, 0, Some(false), false)),
        _ => {}
    }
    let mut body = word;
    let mut pm = None;
    for (suffix, is_pm) in [("a.m", false), ("p.m", true), ("am", false), ("pm", true)] {
        if let Some(b) = word.strip_suffix(suffix) {
            if !b.is_empty() {
                body = b;
                pm = Some(is_pm);
                break;
            }
        }
    }
    let mut used = false;
    if pm.is_none() {
        pm = match next {
            "am" | "a.m" => Some(false),
            "pm" | "p.m" => Some(true),
            _ => None,
        };
        used = pm.is_some();
    }
    if body.is_empty() || !body.starts_with(|c: char| c.is_ascii_digit()) || !body.chars().all(|c| c.is_ascii_digit() || c == ':' || c == '.') {
        return None;
    }
    let (h, m) = match body.split_once([':', '.']) {
        Some((h, m)) if m.len() == 2 => (h.parse::<u8>().ok()?, m.parse::<u8>().ok()?),
        Some(_) => return None,
        None => (body.parse::<u8>().ok()?, 0),
    };
    if h > 23 || m > 59 || (pm.is_some() && !(1..=12).contains(&h)) {
        return None;
    }
    Some((h, m, pm, used))
}

/// A time span: "12-1", "7-8pm", "7pm to 8pm", "from 12 to 1pm", "between 11 and 1",
/// "3:30–4:15". Gives the words it covers (with a leading "from"/"between"), its
/// start and its end. A side without am/pm takes the reading that makes the
/// shortest span ("11-1pm" is 11am to 1pm); with neither written, the start reads
/// like "at 3" (afternoon for 1–7) unless the request says morning or evening.
pub(super) fn time_range(t: &[String]) -> Option<(usize, usize, (u8, u8), (u8, u8))> {
    let word = |i: usize| t.get(i).map(String::as_str).unwrap_or("");
    // "5 to 10 minutes" and "2-3 days" are amounts, not times.
    let amount = |w: &str| unit_secs(w).is_some() || matches!(w, "percent" | "%" | "times" | "of" | "people" | "pages" | "items" | "files" | "stars" | "years");
    let has = |k: &[&str]| t.iter().any(|w| k.contains(&w.as_str()));
    let morning = has(&["morning", "breakfast"]);
    let evening = has(&["evening", "tonight", "night", "afternoon", "dinner"]);
    for i in 0..t.len() {
        let before = if i == 0 { "" } else { word(i - 1) };
        let lead = matches!(before, "from" | "between");
        let first = if lead { i - 1 } else { i };
        // One word: "12-1", "7-8pm", "7pm-8pm".
        if let Some((a, b)) = word(i).split_once(['-', '–', '—']) {
            if let (Some(x), Some(y)) = (span_side(a, ""), span_side(b, word(i + 1))) {
                let last = i + y.3 as usize;
                if !amount(word(last + 1)) {
                    if let Some((s, e)) = span(x, y, morning, evening) {
                        return Some((first, last, s, e));
                    }
                }
            }
            continue;
        }
        // Words: "7pm to 8pm", "12 to 1", "7 - 8", "between 11 and 1".
        let Some(x) = span_side(word(i), word(i + 1)) else { continue };
        let c = i + 1 + x.3 as usize;
        let joined = matches!(word(c), "to" | "until" | "till" | "til" | "-" | "–" | "—") || (before == "between" && word(c) == "and");
        let Some(y) = joined.then(|| span_side(word(c + 1), word(c + 2))).flatten() else { continue };
        let last = c + 1 + y.3 as usize;
        // Plain numbers ("from 5 to 10") are a time only when both could be hours.
        let plain = x.2.is_none() && y.2.is_none() && !word(i).contains(':') && !word(c + 1).contains(':');
        if amount(word(last + 1)) || (plain && (!(1..=12).contains(&x.0) || !(1..=12).contains(&y.0))) {
            continue;
        }
        if let Some((s, e)) = span(x, y, morning, evening) {
            return Some((first, last, s, e));
        }
    }
    None
}

/// The start and end of a span from its two sides (see `time_range`).
fn span(a: (u8, u8, Option<bool>, bool), b: (u8, u8, Option<bool>, bool), morning: bool, evening: bool) -> Option<((u8, u8), (u8, u8))> {
    let hours = |h: u8, pm: Option<bool>| -> Vec<u8> {
        match pm {
            Some(p) => vec![h % 12 + if p { 12 } else { 0 }],
            None if h == 0 || h > 12 => vec![h],
            None => vec![h % 12, h % 12 + 12],
        }
    };
    let starts = if a.2.is_none() && b.2.is_none() && (1..=12).contains(&a.0) {
        vec![match a.0 {
            12 => 12,
            h if morning => h,
            h if evening || h <= 7 => h + 12,
            h => h,
        }]
    } else {
        hours(a.0, a.2)
    };
    let minutes = |h: u8, m: u8| h as i32 * 60 + m as i32;
    let mut best: Option<(i32, u8, u8)> = None;
    for &s in &starts {
        for e in hours(b.0, b.2) {
            let length = (minutes(e, b.1) - minutes(s, a.1)).rem_euclid(24 * 60);
            if length > 0 && best.is_none_or(|(l, ..)| length < l) {
                best = Some((length, s, e));
            }
        }
    }
    best.map(|(_, s, e)| ((s, a.1), (e, b.1)))
}

/// Removes date and time words ("tomorrow at 3pm", "in 10 minutes", "on Friday") from text.
pub(super) fn strip_when(text: &str) -> String {
    let words = raw_words(text);
    let lower: Vec<String> = words.iter().map(|w| w.to_lowercase().replace('’', "'")).collect();
    let mut gone = vec![false; words.len()];
    if let Some((first, last, ..)) = time_range(&lower) {
        for g in gone.iter_mut().take(last + 1).skip(first) {
            *g = true;
        }
    }
    let fixed = ["today", "tonight", "tomorrow", "tmrw", "noon", "midnight", "midday", "am", "pm", "a.m", "p.m", "o'clock", "oclock", "morning", "afternoon", "evening"];
    for i in 0..words.len() {
        let w = lower[i].as_str();
        let next = lower.get(i + 1).map(String::as_str).unwrap_or("");
        let prev = i.checked_sub(1).and_then(|j| lower.get(j)).map(String::as_str).unwrap_or("");
        if fixed.contains(&w)
            || WEEKDAYS.iter().any(|d| w.trim_end_matches('s') == *d)
            || (month(w).is_some() && (w != "may" || ordinal(next).is_some()))
            || clock_token(w, next, prev).is_some()
            || (ordinal(w).is_some() && (month(prev).is_some() || month(next).is_some()))
        {
            gone[i] = true;
        }
        if w == "in" {
            let end = (i + 3).min(words.len());
            if let Some(n) = (i + 1..end).find(|&j| unit_secs(&lower[j]).is_some()) {
                if parse_duration(&lower[i + 1..=n]).is_some() {
                    for g in gone.iter_mut().take(n + 1).skip(i) {
                        *g = true;
                    }
                }
            }
        }
    }
    // Connectors in front of removed words: "at", "on", "this", "next", "by", "the".
    for i in (0..words.len()).rev() {
        if !gone[i] && gone.get(i + 1) == Some(&true) && matches!(lower[i].as_str(), "at" | "on" | "this" | "next" | "by" | "the" | "for" | "from") {
            gone[i] = true;
        }
    }
    let kept: Vec<&str> = words.iter().zip(&gone).filter(|(_, g)| !**g).map(|(w, _)| w.as_str()).collect();
    let mut text = kept.join(" ");
    for lead in ["to ", "that ", "about ", "- "] {
        if text.to_lowercase().starts_with(lead) {
            text = text[lead.len()..].to_string();
        }
    }
    for tail in [" to", " at", " on", " for"] {
        if text.to_lowercase().ends_with(tail) {
            text.truncate(text.len() - tail.len());
        }
    }
    clean_end(&text)
}

// ---------- Local time ----------

pub(super) fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn local_tm(t: i64) -> libc::tm {
    // SAFETY: localtime_r only writes into the zeroed struct we pass.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        let tt = t as libc::time_t;
        libc::localtime_r(&tt, &mut tm);
        tm
    }
}

fn make_time(tm: &libc::tm) -> i64 {
    let mut copy = *tm;
    copy.tm_isdst = -1;
    // SAFETY: mktime normalises the struct we own.
    unsafe { libc::mktime(&mut copy) as i64 }
}

/// Days from weekday `cur` to the next `want` (0 = same day).
fn days_until(cur: u8, want: u8) -> u8 {
    (want + 7 - cur % 7) % 7
}

/// Seconds since 1970 for a typed date. Without a day, a time already past today means tomorrow.
pub(super) fn resolve(w: &When, default: (u8, u8), now: i64) -> i64 {
    if let Some(Day::In(s)) = w.day {
        return now + s as i64;
    }
    let (h, m) = w.time.unwrap_or(default);
    let mut tm = local_tm(now);
    tm.tm_hour = h as i32;
    tm.tm_min = m as i32;
    tm.tm_sec = 0;
    match w.day {
        None => {
            if make_time(&tm) <= now {
                tm.tm_mday += 1;
            }
        }
        Some(Day::Today) | Some(Day::In(_)) => {}
        Some(Day::Tomorrow) => tm.tm_mday += 1,
        Some(Day::Weekday(d)) => {
            let mut ahead = days_until(tm.tm_wday as u8, d);
            if ahead == 0 && make_time(&tm) <= now {
                ahead = 7;
            }
            tm.tm_mday += ahead as i32;
        }
        Some(Day::Date(mo, d)) => {
            tm.tm_mon = mo as i32 - 1;
            tm.tm_mday = d as i32;
            if make_time(&tm) < now - 86400 {
                tm.tm_year += 1;
            }
        }
    }
    make_time(&tm)
}

pub(super) fn start_of_day(offset: i64) -> i64 {
    let mut tm = local_tm(now());
    tm.tm_hour = 0;
    tm.tm_min = 0;
    tm.tm_sec = 0;
    tm.tm_mday += offset as i32;
    make_time(&tm)
}

pub fn clock(h: u8, m: u8) -> String {
    let (hh, half) = match h {
        0 => (12, "am"),
        1..=11 => (h, "am"),
        12 => (12, "pm"),
        _ => (h - 12, "pm"),
    };
    format!("{hh}:{m:02} {half}")
}

/// "Friday 5 December at 3:00 pm" (or "today at …", "tomorrow at …").
pub(super) fn format_time(t: i64) -> String {
    let tm = local_tm(t);
    let today = local_tm(now());
    let day_index = |x: &libc::tm| x.tm_year * 400 + x.tm_yday;
    let at = clock(tm.tm_hour as u8, tm.tm_min as u8);
    match day_index(&tm) - day_index(&today) {
        0 => format!("today at {at}"),
        1 => format!("tomorrow at {at}"),
        _ => format!(
            "{} {} {} at {at}",
            capitalize(WEEKDAYS[tm.tm_wday as usize % 7]),
            tm.tm_mday,
            capitalize(MONTHS[tm.tm_mon as usize % 12])
        ),
    }
}

/// Local month (1–12) and day of month.
pub(super) fn month_day(t: i64) -> (u8, u8) {
    let tm = local_tm(t);
    (tm.tm_mon as u8 + 1, tm.tm_mday as u8)
}

/// Local hour and minute.
pub(super) fn hour_min(t: i64) -> (u8, u8) {
    let tm = local_tm(t);
    (tm.tm_hour as u8, tm.tm_min as u8)
}

/// "today", "tomorrow" or "Friday 5 December".
pub(super) fn day_label(t: i64) -> String {
    let tm = local_tm(t);
    let today = local_tm(now());
    match (tm.tm_year * 400 + tm.tm_yday) - (today.tm_year * 400 + today.tm_yday) {
        0 => "today".into(),
        1 => "tomorrow".into(),
        _ => format!("{} {} {}", capitalize(WEEKDAYS[tm.tm_wday as usize % 7]), tm.tm_mday, capitalize(MONTHS[tm.tm_mon as usize % 12])),
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

pub(super) fn duration_text(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs % 3600 / 60, secs % 60);
    let mut parts = vec![];
    if h > 0 {
        parts.push(format!("{h} hour{}", if h == 1 { "" } else { "s" }));
    }
    if m > 0 {
        parts.push(format!("{m} minute{}", if m == 1 { "" } else { "s" }));
    }
    if s > 0 {
        parts.push(format!("{s} second{}", if s == 1 { "" } else { "s" }));
    }
    parts.join(" ")
}

// ---------- Running scripts ----------

/// Runs AppleScript ("as") or JavaScript ("js") with the user's values as arguments.
pub(super) fn script(lang: &str, source: &str, args: &[&str], secs: u64) -> Result<String, String> {
    let mut c = Command::new("/usr/bin/osascript");
    if lang == "js" {
        c.args(["-l", "JavaScript"]);
    }
    c.args(["-e", source, "--"]).args(args).env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin");
    let out = process::run(&mut c, Duration::from_secs(secs), 1 << 20)?;
    if out.code == Some(0) {
        Ok(out.stdout.trim().to_string())
    } else if out.code.is_none() {
        Err("It took too long and was stopped. If macOS showed a permission question, answer it and ask again.".into())
    } else {
        Err(if out.stderr.trim().is_empty() { out.stdout.trim().to_string() } else { out.stderr.trim().to_string() })
    }
}

/// Plain advice for osascript failures (Automation and Accessibility permissions).
pub(super) fn advice(error: String, app: &str) -> String {
    if error.contains("-1719") || error.contains("-25211") || error.contains("assistive access") || error.contains("not allowed to send keystrokes") {
        return "macOS needs your OK first: open System Settings › Privacy & Security › Accessibility, turn on OSBox, then ask again.".into();
    }
    if error.contains("-600") || error.contains("isn't running") {
        return format!("{app} isn't running.");
    }
    if error.contains("-1728") || error.contains("Can't get") {
        return format!("{app} couldn't find that.");
    }
    mac::osa_error(error, app)
}

pub(super) fn undo_cmds(steps: &[Vec<String>], message: &str) -> Value {
    let refs: Vec<Vec<&str>> = steps.iter().map(|s| s.iter().map(String::as_str).collect()).collect();
    let slices: Vec<&[&str]> = refs.iter().map(Vec::as_slice).collect();
    undo_steps(&slices, false, message)
}

/// [osascript, -l, JavaScript, -e, source, --, args…] as an undo step.
/// OSBox's own calendar/reminders/contacts helper (packaging/macos/pim.swift), next
/// to this program in the app. macOS counts it as part of OSBox, so the permission
/// given to OSBox applies to it; Apple's osascript is a separate program to macOS.
fn pim_helper() -> Option<PathBuf> {
    let exe = std::env::current_exe().and_then(std::fs::canonicalize).ok()?;
    let helper = exe.with_file_name("osbox-pim");
    helper.is_file().then_some(helper)
}

/// Runs a calendar/reminders command ("events", "add-event", …) through the helper,
/// or through the equivalent script when the helper isn't installed.
pub(super) fn cal(args: &[&str]) -> Result<String, String> {
    match pim_helper() {
        Some(helper) => {
            let out = process::run(Command::new(helper).args(args).env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin"), Duration::from_secs(60), 1 << 20)?;
            if out.code == Some(0) { Ok(out.stdout.trim().to_string()) } else { Err(out.stderr.trim().to_string()) }
        }
        None => script("js", CAL_JS, args, 120),
    }
}

/// An undo step for the calendar/reminders helper (or its script).
pub(super) fn cal_step(args: &[&str]) -> Vec<String> {
    match pim_helper() {
        Some(helper) => std::iter::once(helper.to_string_lossy().into_owned()).chain(args.iter().map(|a| a.to_string())).collect(),
        None => js_step(CAL_JS, args),
    }
}

fn js_step(source: &str, args: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = ["/usr/bin/osascript", "-l", "JavaScript", "-e", source, "--"].iter().map(|s| s.to_string()).collect();
    v.extend(args.iter().map(|s| s.to_string()));
    v
}

fn as_step(source: &str, args: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = ["/usr/bin/osascript", "-e", source, "--"].iter().map(|s| s.to_string()).collect();
    v.extend(args.iter().map(|s| s.to_string()));
    v
}

/// Running processes: (memory in KB, executable path).
fn processes() -> Vec<(u64, String)> {
    mac::cmd("/bin/ps", &["-axo", "rss=,comm="])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let l = l.trim_start();
            let (rss, comm) = l.split_once(' ')?;
            Some((rss.parse().ok()?, comm.trim().to_string()))
        })
        .collect()
}

fn is_running(app: &Path) -> bool {
    let prefix = format!("{}/Contents/", app.display());
    processes().iter().any(|(_, c)| c.starts_with(&prefix))
}

fn app_name(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn plist_value(app: &Path, key: &str) -> Option<String> {
    let info = app.join("Contents/Info.plist");
    mac::cmd("/usr/bin/plutil", &["-extract", key, "raw", "-o", "-", &info.to_string_lossy()]).ok().filter(|s| !s.is_empty())
}

fn need_app(name: &str) -> Result<PathBuf, String> {
    // An absolute path is one bound at preview time (see start): use exactly that app.
    if name.starts_with('/') {
        let p = PathBuf::from(name);
        if p.extension().is_some_and(|e| e == "app") && p.is_dir() {
            return Ok(p);
        }
        return Err(format!("The app at {name} isn't there any more."));
    }
    mac::find_app(name).ok_or_else(|| format!("I couldn't find an app called “{name}” on this Mac. Say “what apps do I have” to see the list."))
}

/// Opens an app with launch arguments (a new window or a settings page), without a shell.
fn open_with_args(app: &Path, args: &[&str]) -> Result<(), String> {
    let path = app.to_string_lossy();
    let mut argv = vec!["-na", path.as_ref(), "--args"];
    argv.extend_from_slice(args);
    mac::cmd("/usr/bin/open", &argv).map(|_| ())
}

fn settings_page(pane: &str, label: &str, advice: &str) -> Result<Outcome, String> {
    match mac::open_settings(pane, label)? {
        Outcome::Done { text, debug } => done(format!("{text}\n{advice}"), debug),
        other => Ok(other),
    }
}

// ---------- JavaScript for Automation sources ----------

/// LaunchServices: default app per file type and default browser.
/// argv: mode (type-get, type-set, type-setid, browser-get, browser-set, browser-setid), extension, app path or bundle id.
const LS_JS: &str = r#"ObjC.import('CoreServices'); ObjC.import('AppKit');
function s(ref) { try { var o = ObjC.castRefToObject(ref); return (o && !o.isNil()) ? o.js : ''; } catch (e) { return ''; } }
function appPath(id) { if (!id) return ''; var u = $.NSWorkspace.sharedWorkspace.URLForApplicationWithBundleIdentifier($(id)); return (u && !u.isNil()) ? u.path.js : ''; }
function bundleId(path) { var b = $.NSBundle.bundleWithPath($(path)); if (!b || b.isNil() || b.bundleIdentifier.isNil()) return ''; return b.bundleIdentifier.js; }
function run(argv) {
  var mode = argv[0], ext = argv[1] || '', value = argv[2] || '';
  if (mode.indexOf('browser') === 0) {
    var cur = s($.LSCopyDefaultHandlerForURLScheme($('https')));
    if (mode === 'browser-get') return cur + '\t' + appPath(cur);
    var id = mode === 'browser-set' ? bundleId(value) : value;
    if (!id) return 'ERR noapp';
    var all = ObjC.castRefToObject($.LSCopyAllHandlersForURLScheme($('https')));
    var ok = false;
    for (var i = 0; all && !all.isNil() && i < all.count; i++) { if (all.objectAtIndex(i).js.toLowerCase() === id.toLowerCase()) ok = true; }
    if (!ok) return 'ERR notbrowser';
    var a = $.LSSetDefaultHandlerForURLScheme($('http'), $(id));
    var b = $.LSSetDefaultHandlerForURLScheme($('https'), $(id));
    return 'SET\t' + cur + '\t' + id + '\t' + a + '\t' + b;
  }
  var uti = s($.UTTypeCreatePreferredIdentifierForTag($('public.filename-extension'), $(ext), $()));
  if (!uti || uti.indexOf('dyn.') === 0) return 'ERR unknown';
  var before = s($.LSCopyDefaultRoleHandlerForContentType($(uti), $.kLSRolesAll));
  if (mode === 'type-get') return uti + '\t' + before + '\t' + appPath(before);
  var id2 = mode === 'type-set' ? bundleId(value) : value;
  if (!id2) return 'ERR noapp';
  var st = $.LSSetDefaultRoleHandlerForContentType($(uti), $.kLSRolesAll, $(id2));
  var after = s($.LSCopyDefaultRoleHandlerForContentType($(uti), $.kLSRolesAll));
  return 'SET\t' + uti + '\t' + before + '\t' + after + '\t' + appPath(after) + '\t' + st;
}"#;

/// Moves one item to the Trash without asking where it went. (Asking for the
/// resulting URL crashes osascript on macOS 27, after the item has moved.)
const TRASH_JS: &str = r#"ObjC.import('Foundation');
function run(argv) {
  var ok = $.NSFileManager.defaultManager.trashItemAtURLResultingItemURLError($.NSURL.fileURLWithPath($(argv[0])), null, null);
  return ok ? 'OK' : 'ERR';
}"#;

/// Finder asks for the password itself when the app belongs to the system (App Store apps).
const TRASH_FINDER: &str = r#"on run argv
	tell application "Finder" to set t to delete (POSIX file (item 1 of argv) as alias)
	return POSIX path of (t as alias)
end run"#;

/// Media keys (play/pause 16, next 17, previous 18) through a system-defined event.
const MEDIA_JS: &str = r#"ObjC.import('Cocoa'); ObjC.import('CoreGraphics');
function key(code, down) {
  var flags = down ? 0xa00 : 0xb00;
  var data1 = (code << 16) | ((down ? 0xa : 0xb) << 8);
  var ev = $.NSEvent.otherEventWithTypeLocationModifierFlagsTimestampWindowNumberContextSubtypeData1Data2(14, $.NSMakePoint(0, 0), flags, 0, 0, $(), 8, data1, -1);
  $.CGEventPost(0, ev.CGEvent);
}
function run(argv) { var c = parseInt(argv[0], 10); key(c, true); key(c, false); return 'ok'; }"#;

/// Calendar and Reminders through EventKit.
/// argv: events START END · add-event TITLE START END ALLDAY · remove-event ID ·
/// reminders · add-reminder TITLE [DUE] · remove-reminder ID
const CAL_JS: &str = r#"ObjC.import('EventKit');
function spin(test, secs) { var end = Date.now() + secs * 1000; while (!test() && Date.now() < end) { $.NSRunLoop.currentRunLoop.runUntilDate($.NSDate.dateWithTimeIntervalSinceNow(0.1)); } }
function status(type) { return $.EKEventStore.authorizationStatusForEntityType(type); }
function access(store, type, write) {
  // Not decided yet: this helper doesn't ask (macOS may not show a prompt for it,
  // and it would wait). The OSBox app asks itself, then runs the request again.
  var st = status(type);
  return st === 3 || (write && st === 4);
}
function str(o) { try { if (!o || o.isNil()) return ''; return String(o.js).replace(/[\t\n\r]+/g, ' '); } catch (e) { return ''; } }
function errText(err) { try { return err[0].localizedDescription.js; } catch (e) { return 'unknown error'; } }
function date(n) { return $.NSDate.dateWithTimeIntervalSince1970(parseFloat(n)); }
function run(argv) {
  var mode = argv[0];
  var store = $.EKEventStore.alloc.init;
  var type = mode.indexOf('reminder') >= 0 ? 1 : 0;
  // "access-events" / "access-reminders": just ask macOS (shows its Allow prompt once).
  if (mode.indexOf('access') === 0) return access(store, type, false) ? 'OK' : 'DENIED';
  if (!access(store, type, mode.indexOf('add') === 0 || mode.indexOf('remove') === 0)) return 'DENIED';
  if (mode === 'events') {
    var list = store.eventsMatchingPredicate(store.predicateForEventsWithStartDateEndDateCalendars(date(argv[1]), date(argv[2]), $()));
    var out = [];
    for (var i = 0; i < list.count; i++) {
      var e = list.objectAtIndex(i);
      out.push([e.startDate.timeIntervalSince1970, e.endDate.timeIntervalSince1970, e.allDay ? 1 : 0, str(e.title), str(e.calendar.title), str(e.location)].join('\t'));
    }
    return out.join('\n');
  }
  if (mode === 'add-event') {
    var cal = store.defaultCalendarForNewEvents;
    if (!cal || cal.isNil()) return 'NOCAL';
    var ev = $.EKEvent.eventWithEventStore(store);
    ev.setTitle($(argv[1])); ev.setStartDate(date(argv[2])); ev.setEndDate(date(argv[3])); ev.setCalendar(cal);
    if (argv[4] === '1') ev.setAllDay(true);
    var err = Ref();
    if (!store.saveEventSpanCommitError(ev, 0, true, err)) return 'ERR ' + errText(err);
    return 'OK\t' + str(ev.eventIdentifier) + '\t' + str(cal.title);
  }
  if (mode === 'remove-event') {
    var old = store.eventWithIdentifier($(argv[1]));
    if (!old || old.isNil()) return 'GONE';
    var err2 = Ref();
    return store.removeEventSpanCommitError(old, 0, true, err2) ? 'OK' : 'ERR ' + errText(err2);
  }
  if (mode === 'reminders') {
    var result = null, finished = false;
    store.fetchRemindersMatchingPredicateCompletion(store.predicateForIncompleteRemindersWithDueDateStartingEndingCalendars($(), $(), $()), function (items) { result = items; finished = true; });
    spin(function () { return finished; }, 30);
    if (!finished) return 'TIMEOUT';
    if (!result || result.isNil()) return '';
    var lines = [], calendar = $.NSCalendar.currentCalendar;
    for (var j = 0; j < result.count; j++) {
      var r = result.objectAtIndex(j), due = '';
      if (!r.dueDateComponents.isNil()) { var d = calendar.dateFromComponents(r.dueDateComponents); if (!d.isNil()) due = d.timeIntervalSince1970; }
      lines.push([due, str(r.title), str(r.calendar.title)].join('\t'));
    }
    return lines.join('\n');
  }
  if (mode === 'add-reminder') {
    var rcal = store.defaultCalendarForNewReminders;
    if (!rcal || rcal.isNil()) return 'NOCAL';
    var rem = $.EKReminder.reminderWithEventStore(store);
    rem.setTitle($(argv[1])); rem.setCalendar(rcal);
    if (argv[2]) {
      var due2 = date(argv[2]);
      rem.setDueDateComponents($.NSCalendar.currentCalendar.componentsFromDate(4 | 8 | 16 | 32 | 64, due2));
      rem.addAlarm($.EKAlarm.alarmWithAbsoluteDate(due2));
    }
    var err3 = Ref();
    if (!store.saveReminderCommitError(rem, true, err3)) return 'ERR ' + errText(err3);
    return 'OK\t' + str(rem.calendarItemIdentifier) + '\t' + str(rcal.title);
  }
  if (mode === 'remove-reminder') {
    var item = store.calendarItemWithIdentifier($(argv[1]));
    if (!item || item.isNil()) return 'GONE';
    var err4 = Ref();
    return store.removeReminderCommitError(item, true, err4) ? 'OK' : 'ERR ' + errText(err4);
  }
  return 'ERR mode';
}"#;

/// Contacts framework: N name / P label number / E label address lines.
const CONTACTS_JS: &str = r#"ObjC.import('Contacts');
function spin(test, secs) { var end = Date.now() + secs * 1000; while (!test() && Date.now() < end) { $.NSRunLoop.currentRunLoop.runUntilDate($.NSDate.dateWithTimeIntervalSinceNow(0.1)); } }
function status() { return $.CNContactStore.authorizationStatusForEntityType(0); }
function str(o) { try { if (!o || o.isNil()) return ''; return String(o.js).replace(/[\t\n\r]+/g, ' '); } catch (e) { return ''; } }
function label(lv) { try { if (lv.label.isNil()) return ''; return str($.CNLabeledValue.localizedStringForLabel(lv.label)); } catch (e) { return ''; } }
function run(argv) {
  var store = $.CNContactStore.alloc.init;
  // Not decided yet: the OSBox app asks macOS itself, then runs this again.
  if (status() !== 3 && status() !== 4) return 'DENIED';
  var keys = $([$.CNContactGivenNameKey, $.CNContactFamilyNameKey, $.CNContactOrganizationNameKey, $.CNContactPhoneNumbersKey, $.CNContactEmailAddressesKey]);
  var err = Ref();
  var list = store.unifiedContactsMatchingPredicateKeysToFetchError($.CNContact.predicateForContactsMatchingName($(argv[0])), keys, err);
  if (!list || list.isNil()) return '';
  var out = [];
  for (var i = 0; i < list.count && i < 8; i++) {
    var c = list.objectAtIndex(i);
    var name = (str(c.givenName) + ' ' + str(c.familyName)).trim();
    if (!name) name = str(c.organizationName);
    out.push('N\t' + name);
    for (var j = 0; j < c.phoneNumbers.count; j++) { var p = c.phoneNumbers.objectAtIndex(j); out.push('P\t' + label(p) + '\t' + str(p.value.stringValue)); }
    for (var k = 0; k < c.emailAddresses.count; k++) { var m = c.emailAddresses.objectAtIndex(k); out.push('E\t' + label(m) + '\t' + str(m.value)); }
  }
  return out.join('\n');
}"#;

const NOTE_NEW: &str = r#"on run argv
	tell application "Notes"
		set n to make new note with properties {body:(item 1 of argv)}
		return id of n
	end tell
end run"#;

const NOTE_DELETE: &str = r#"on run argv
	tell application "Notes" to delete note id (item 1 of argv)
end run"#;

const NOTE_FIND: &str = r#"on run argv
	set q to item 1 of argv
	set out to ""
	tell application "Notes"
		set hits to (every note whose name contains q)
		if (count of hits) is 0 then set hits to (every note whose plaintext contains q)
		set n to 0
		repeat with h in hits
			set n to n + 1
			if n > 10 then exit repeat
			set p to plaintext of h
			if (length of p) > 140 then set p to text 1 thru 140 of p
			set out to out & (name of h) & (character id 31) & (name of container of h) & (character id 31) & p & (character id 30)
		end repeat
	end tell
	return out
end run"#;

const MAIL_UNREAD: &str = r#"tell application "Mail" to return unread count of inbox"#;

const MAIL_DRAFT: &str = r#"on run argv
	set f to POSIX file (item 1 of argv) as alias
	set addr to item 2 of argv
	set subj to item 3 of argv
	tell application "Mail"
		set m to make new outgoing message with properties {subject:subj, visible:true}
		if addr is not "" then
			tell m to make new to recipient at end of to recipients with properties {address:addr}
		end if
		tell content of m to make new attachment with properties {file name:f} at after last paragraph
		activate
	end tell
end run"#;

const FINDER_SELECTION: &str = r#"tell application "Finder"
	set s to selection
	if (count of s) is 0 then return ""
	return POSIX path of (item 1 of s as alias)
end tell"#;

const MUSIC_NOW: &str = r#"if application "Music" is running then
	tell application "Music"
		set s to player state as text
		if s is "stopped" then return "stopped"
		set t to current track
		return s & tab & (name of t) & tab & (artist of t) & tab & (album of t)
	end tell
end if
return "stopped""#;

const SPOTIFY_NOW: &str = r#"if application "Spotify" is running then
	tell application "Spotify"
		set s to player state as text
		if s is "stopped" then return "stopped"
		set t to current track
		return s & tab & (name of t) & tab & (artist of t) & tab & (album of t)
	end tell
end if
return "stopped""#;

const MUSIC_PLAYLIST: &str = r#"on run argv
	set q to item 1 of argv
	tell application "Music"
		set hits to (every user playlist whose name is q)
		if (count of hits) is 0 then set hits to (every user playlist whose name contains q)
		if (count of hits) is 0 then return ""
		play item 1 of hits
		return name of item 1 of hits
	end tell
end run"#;

const KEYSTROKE_PRIVATE: &str = r#"on run argv
	tell application id (item 1 of argv) to activate
	delay 0.6
	tell application "System Events" to keystroke "n" using {command down, shift down}
end run"#;

const QUIT_APP: &str = r#"on run argv
	tell application id (item 1 of argv) to quit
end run"#;

/// Waits, then shows a notification and an alert. Runs detached from OSBox.
const ALERT_AS: &str = r#"on run argv
	delay ((item 1 of argv) as number)
	display notification (item 3 of argv) with title (item 2 of argv) sound name "Glass"
	display alert (item 2 of argv) message (item 3 of argv) giving up after 600
end run"#;

const NOTIFY_AS: &str = r#"on run argv
	display notification (item 1 of argv) with title "OSBox" sound name "Glass"
end run"#;

// ---------- Routing ----------

/// Returns an action only for requests this area clearly owns.
pub fn route(r: &Req) -> Option<Action> {
    route_automation(r)
        .or_else(|| route_personal(r))
        .or_else(|| route_media(r))
        .or_else(|| route_browser(r))
        .or_else(|| route_apps(r))
}

const REMOVE_VERBS: &[&str] = &["stop", "remove", "delete", "cancel", "disable", "unschedule", "kill", "end"];
const AUTO_WORDS: &[&str] = &["job", "jobs", "automation", "automations", "schedules", "scheduled", "routine", "routines", "task", "tasks"];

fn route_automation(r: &Req) -> Option<Action> {
    let t = toks(&r.raw);
    // Shortcuts app (not keyboard shortcuts).
    // Keyboard and accessibility shortcuts are not the Shortcuts app.
    // "run shortcut Clean Up Desktop": the name's words don't make it a keyboard shortcut.
    let run_named = r.any_ph(&["run shortcut", "run the shortcut", "run my shortcut", "shortcut called", "shortcut named", "start the shortcut", "start shortcut"]) && !r.any(&["keyboard", "keystroke"]);
    if r.any(&["shortcut", "shortcuts"]) && (run_named || !r.any(&["keyboard", "key", "keys", "keystroke", "desktop", "dock", "accessibility", "menu", "menus", "conflicts", "spotlight", "vocal"])) {
        let listing = (r.any(&["what", "which", "list", "show", "all", "how"]) || r.any_ph(&["my shortcuts", "shortcuts do i have"])) && !r.any(&["mac", "program", "app", "work"]);
        if listing && !r.any(&["run", "start", "trigger", "launch", "execute"]) {
            return Some(Action::ListShortcuts);
        }
        if r.any(&["run", "start", "trigger", "launch", "execute", "do", "play"]) && !r.any(&["how", "work", "works"]) && parse_repeat(r).is_none() {
            return shortcut_name(&r.raw).map(Action::RunShortcut);
        }
    }
    let repeat = parse_repeat(r);
    let removing = r.any(REMOVE_VERBS) || r.ph("turn off") || r.ph("get rid of");
    if removing && (r.any(AUTO_WORDS) || (repeat.is_some() && !r.any(&["darkmode"]))) && !r.any(&["timer", "reminder", "reminders", "music", "song", "login", "startup", "launching", "opening", "open"]) {
        let skip: Vec<&str> = REMOVE_VERBS.iter().chain(AUTO_WORDS).chain(["the", "my", "a", "turn", "off", "get", "rid", "of", "that", "this", "please", "every", "each", "osbox"].iter()).copied().collect();
        let query: Vec<&str> = r.w.iter().map(String::as_str).filter(|w| !skip.contains(w)).collect();
        return Some(Action::RemoveAutomation(query.join(" ")));
    }
    if r.any_ph(&["what have i scheduled", "what did i schedule", "what's scheduled", "whats scheduled", "what is scheduled", "list my automations", "show my automations", "my automations", "list automations", "show automations", "scheduled jobs", "my schedules", "my scheduled", "what automations", "which automations", "my routines", "scheduled tasks"])
        && !r.any(&["today", "tomorrow", "calendar"])
    {
        return Some(Action::ListAutomations);
    }
    // Event triggers launchd can't watch without a helper.
    if (r.starts("when") || r.starts("whenever") || r.starts("every time") || r.starts("each time"))
        && r.any(&["plug", "plugged", "connect", "connected", "unplug", "unplugged", "disconnect", "join", "joins", "battery", "charger", "charging", "monitor", "display", "headphones", "airpods", "open", "opens", "close", "closes", "lid", "wake", "wakes", "sleep", "sleeps"])
        && repeat.is_none()
    {
        return Some(Action::Explain(EVENT_HELP));
    }
    let repeat = repeat?;
    if question(r) && !r.any(&["remind", "notify"]) {
        return None;
    }
    let task = parse_task(r, &t);
    // "daily usage report", "mac freezes at login", "voiceover at the login window":
    // no scheduling asked for, so not the schedule help either.
    let scheduling = r.any(&["schedule", "scheduled", "run", "every", "each", "turn", "open", "set", "empty", "make", "start", "remind", "automatically", "switch"]) && !r.ph("login window");
    if task.is_none() && !scheduling {
        return None;
    }
    Some(match task {
        Some(task) => Action::Schedule { task, repeat },
        None => Action::Explain(SCHEDULE_HELP),
    })
}

const SCHEDULE_HELP: &str = "I can run these on a schedule: empty the Trash, turn dark mode on or off, open an app or a website, run a Shortcut, or show a reminder. For example: “empty trash every Sunday”, “dark mode at 8pm every day”, “open Mail every weekday at 9am”, “run my Backup shortcut every night”, “remind me to stretch every hour”.";

const EVENT_HELP: &str = "OSBox can start an automation at a time, when you log in, or when a drive is plugged in (for example “when I plug in a drive, run my Backup shortcut”). Watching for a monitor, charger, headphones or Wi-Fi network needs a background helper that OSBox doesn't have yet. The Shortcuts app can do some of these: open Shortcuts › Automation.";

fn question(r: &Req) -> bool {
    super::router::question(r)
}

/// When a scheduled job repeats, from phrases like "every Sunday", "daily at 8pm", "at login".
pub fn parse_repeat(r: &Req) -> Option<Repeat> {
    if r.any_ph(&["at login", "at log in", "when i log in", "when i login", "every time i log in", "each time i log in", "on login", "at startup", "when my mac starts", "when i start my mac", "when i turn on my mac", "when my mac turns on"]) {
        return Some(Repeat::AtLogin);
    }
    if (r.any(&["when", "whenever"]) || r.ph("every time") || r.ph("each time"))
        && r.any(&["plug", "plugged", "connect", "connected", "insert", "inserted", "mount", "mounted", "attach"])
        && r.any(&["drive", "disk", "usb", "stick", "card", "ssd", "volume"])
    {
        return Some(Repeat::OnMount);
    }
    if r.any_ph(&["every hour", "each hour", "hourly", "once an hour"]) {
        return Some(Repeat::Hourly);
    }
    let t = toks(&r.raw);
    let default = if r.any(&["night", "nightly", "tonight"]) {
        (21, 0)
    } else if r.any(&["evening", "evenings"]) {
        (19, 0)
    } else if r.any(&["afternoon", "afternoons"]) {
        (15, 0)
    } else {
        (9, 0)
    };
    let (h, m) = super::system::clock_time(&r.raw, r.any(&["night", "nightly", "tonight", "evening", "evenings", "afternoon", "afternoons"]))
        .or_else(|| parse_time(&t)).unwrap_or(default);
    if r.any_ph(&["every weekday", "on weekdays", "weekdays", "every work day", "every workday", "monday to friday", "monday through friday", "on workdays"]) {
        return Some(Repeat::Weekdays(h, m));
    }
    for (i, w) in r.w.iter().enumerate() {
        let prev = i.checked_sub(1).and_then(|j| r.w.get(j)).map(String::as_str);
        if let Some(d) = WEEKDAYS.iter().position(|d| w == &format!("{d}s") || (w == d && matches!(prev, Some("every" | "each")))) {
            return Some(Repeat::Weekly(d as u8, h, m));
        }
    }
    if r.any_ph(&["every day", "everyday", "each day", "daily", "every morning", "every night", "every evening", "every afternoon", "each morning", "each night", "each evening", "nightly", "every single day", "every day at"]) {
        return Some(Repeat::Daily(h, m));
    }
    if r.any_ph(&["every week", "weekly", "once a week"]) {
        return Some(Repeat::Weekly(1, h, m));
    }
    if r.any_ph(&["every month", "monthly", "once a month"]) {
        return Some(Repeat::Monthly(1, h, m));
    }
    None
}

/// What a scheduled job should do.
fn parse_task(r: &Req, t: &[String]) -> Option<Task> {
    if r.any(&["trash", "bin"]) && r.any(&["empty", "emptying", "clear", "clean"]) {
        return Some(Task::EmptyTrash);
    }
    if r.has("darkmode") || r.ph("dark theme") || r.ph("night mode") {
        return Some(Task::DarkMode(!r.any(&["off", "disable", "stop", "deactivate"])));
    }
    if r.ph("light mode") || r.ph("light theme") {
        return Some(Task::DarkMode(r.any(&["off", "disable", "stop"])));
    }
    if r.any(&["shortcut"]) {
        return shortcut_name(&r.raw).map(Task::Shortcut);
    }
    if r.any(&["remind", "notify", "alert", "tell"]) && r.has("me") {
        let text = raw_after(&r.raw, &["remind me to", "remind me", "notify me to", "notify me", "alert me to", "alert me", "tell me to", "tell me"])?;
        let text = strip_repeat(&text);
        let text = strip_when(&text);
        return (!text.is_empty()).then_some(Task::Notify(text));
    }
    let verb = t.iter().position(|w| matches!(w.as_str(), "open" | "launch" | "start"))?;
    let stop = ["every", "each", "at", "on", "daily", "hourly", "weekly", "monthly", "nightly", "when", "whenever", "in", "weekdays"];
    let words = raw_words(&r.raw);
    let name: Vec<&str> = words
        .iter()
        .skip(verb + 1)
        .take_while(|w| !stop.contains(&w.to_lowercase().as_str()) && weekday(&w.to_lowercase()).is_none())
        .map(String::as_str)
        .filter(|w| !matches!(w.to_lowercase().as_str(), "the" | "my" | "app" | "website" | "site"))
        .collect();
    let name = name.join(" ");
    if name.is_empty() {
        return None;
    }
    if let Some(url) = website(&name) {
        return Some(Task::OpenWebsite(url));
    }
    Some(Task::OpenApp(name))
}

fn strip_repeat(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let cut = [" every ", " each ", " daily", " hourly", " weekly", " monthly", " nightly", " on weekdays", " weekdays", " at login", " when "]
        .iter()
        .filter_map(|k| format!("{lower} ").find(k))
        .min()
        .unwrap_or(text.len());
    let mut s = text[..cut.min(text.len())].to_string();
    for lead in ["every ", "each "] {
        if s.to_ascii_lowercase().starts_with(lead) {
            s = String::new();
        }
    }
    clean_end(&s)
}

/// "run my Morning shortcut", "run the shortcut called Morning", "run shortcut “Morning Routine”".
fn shortcut_name(raw: &str) -> Option<String> {
    if let Some(q) = super::router::quoted(raw) {
        return Some(q);
    }
    let words = raw_words(raw);
    let lower: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
    let i = lower.iter().position(|w| w.starts_with("shortcut"))?;
    let verb = lower.iter().position(|w| matches!(w.as_str(), "run" | "start" | "trigger" | "launch" | "execute" | "do" | "play")).unwrap_or(0);
    let filler = ["my", "the", "a", "called", "named", "shortcut", "shortcuts"];
    let stop = ["every", "each", "at", "on", "daily", "hourly", "weekly", "nightly", "when", "whenever", "weekdays", "in"];
    let pick = |range: std::ops::Range<usize>, trailing_schedule: bool| -> String {
        words[range]
            .iter()
            .skip_while(|w| filler.contains(&w.to_lowercase().as_str()))
            .take_while(|w| !trailing_schedule || !stop.contains(&w.to_lowercase().as_str()))
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" ")
    };
    let before = if i > verb { pick(verb + 1..i, false) } else { String::new() };
    let name = if before.is_empty() { pick(i + 1..words.len(), true) } else { before };
    (!name.is_empty()).then_some(name)
}

fn route_personal(r: &Req) -> Option<Action> {
    let t = toks(&r.raw);
    // Timer
    if r.any(&["timer", "countdown"]) && !r.any(&["sleep", "screen", "display", "shutdown", "lock"]) {
        if r.any(&["cancel", "stop", "remove"]) {
            return Some(Action::Explain("To cancel the timer OSBox just set, say “undo”. Older timers stop when you log out."));
        }
        return Some(match parse_duration(&t) {
            Some(secs) => Action::Timer { secs, label: timer_label(&r.raw) },
            None => Action::Explain("How long should the timer be? Say for example “set a timer for 10 minutes”."),
        });
    }
    // Alert at a time
    let alert_verb = (r.any(&["alert", "notify", "ping", "wake", "nudge", "buzz"]) && r.has("me")) || r.any(&["alarm"]);
    if alert_verb && !r.any(&["every", "daily", "remove", "delete", "sound", "volume"]) {
        let when = parse_when(&t);
        if when.time.is_some() || matches!(when.day, Some(Day::In(_))) {
            let label = raw_after(&r.raw, &["to", "that", "about"]).map(|s| strip_when(&s)).filter(|s| !s.is_empty()).unwrap_or_else(|| "Time's up".into());
            return Some(Action::AlertAt { when, label });
        }
        if r.any(&["alarm"]) {
            return Some(Action::Explain("What time? Say for example “set an alarm for 7am” or “alert me at 3pm”."));
        }
    }
    // Reminders
    let add_reminder = r.starts("remind me") || r.any_ph(&["add a reminder", "add reminder", "new reminder", "create a reminder", "set a reminder", "make a reminder", "add to my reminders", "add to reminders", "put a reminder"]);
    // "add buy milk to my reminders", "put call the vet on my reminders list"
    let added_to = (r.starts("add") || r.starts("put")) && r.any_ph(&["to my reminders", "to reminders", "on my reminders", "to the reminders", "in my reminders", "to my reminder list", "on my reminders list", "to my to-do list", "to my todo list"]);
    if added_to && !add_reminder {
        let lower = r.raw.to_lowercase();
        let end = [" to my", " to reminders", " to the reminders", " on my", " in my"].iter().filter_map(|k| lower.rfind(k)).max().unwrap_or(r.raw.len());
        let start = r.raw.find(char::is_whitespace).unwrap_or(0);
        let text = r.raw[start..end].trim().to_string();
        if !text.is_empty() {
            let when = parse_when(&t);
            let when = (when.day.is_some() || when.time.is_some()).then_some(when);
            return Some(Action::AddReminder { text: strip_when(&text), when });
        }
    }
    if add_reminder {
        let text = super::router::after_colon(&r.raw)
            .or_else(|| raw_after(&r.raw, &["remind me to", "remind me that", "remind me about", "remind me", "reminder to", "reminder for", "reminder that", "reminder:", "reminder", "reminders to", "reminders"]))
            .map(|s| strip_when(&s))
            .unwrap_or_default();
        if text.is_empty() {
            return Some(Action::Explain("What should I remind you about? Say for example “remind me to call mom tomorrow”."));
        }
        let when = parse_when(&t);
        let when = (when.day.is_some() || when.time.is_some()).then_some(when);
        return Some(Action::AddReminder { text, when });
    }
    if r.any_ph(&["my reminders", "show reminders", "list reminders", "what reminders", "what are my reminders", "my to do list", "my todo list", "my to-do list", "my to-dos", "my todos", "open reminders", "reminders do i have", "any reminders"]) && !r.any(&["add", "new", "create", "delete"]) {
        return Some(Action::ShowReminders);
    }
    // Calendar
    let cal_word = r.any(&["calendar", "agenda", "appointments", "appointment", "meetings", "meeting", "events", "event", "schedule"]);
    let add_verb = matches!(r.w.first().map(String::as_str), Some("add" | "put" | "schedule" | "create" | "book" | "new" | "make"));
    if add_verb && !r.any(&["reminder", "note", "contact", "printer", "account", "user", "widget", "dock", "folder", "file", "files", "login", "path"]) {
        let when = parse_when(&t);
        if (cal_word || (when.day.is_some() && when.time.is_some())) && (when.day.is_some() || when.time.is_some()) {
            let title = event_title(&r.raw);
            if !title.is_empty() {
                return Some(Action::AddEvent { title, when });
            }
        }
    }
    let month_view = r.any(&["month", "month's", "months", "january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"]) && !r.any(&["events", "event", "meetings", "meeting", "appointments", "appointment"]);
    if (cal_word && !month_view && (r.any(&["what", "what's", "whats", "show", "list", "check", "today", "tomorrow", "read", "any"]) || question(r)) && !add_verb && !r.any(&["schedules", "every", "settings"]))
        || r.any_ph(&["what do i have today", "what do i have tomorrow", "what's on today", "whats on today", "what's on tomorrow", "whats on tomorrow", "am i free today", "am i free tomorrow", "am i busy today", "am i busy tomorrow"])
    {
        if cal_word || r.any(&["today", "tomorrow"]) {
            // "on Monday", "on the 14th": that day; otherwise today or tomorrow.
            let day = match parse_day(&toks(&r.raw)) {
                Some(d @ (Day::Weekday(_) | Day::Date(..) | Day::Tomorrow)) => d,
                _ => Day::Today,
            };
            return Some(Action::Agenda(day));
        }
    }
    // Notes
    if r.any_ph(&["make a note", "new note", "take a note", "create a note", "add a note", "write a note", "jot down", "note down", "make note", "save a note", "write down", "quick note"]) || r.starts("note") || r.starts("note that") {
        let text = super::router::after_colon(&r.raw)
            .or_else(|| raw_after(&r.raw, &["note that", "note of", "note saying", "note:", "note", "jot down", "write down", "note down"]))
            .map(|s| clean_end(&s))
            .unwrap_or_default();
        if text.is_empty() {
            return Some(Action::Explain("What should the note say? Say for example “make a note: passport number 123”."));
        }
        return Some(Action::NewNote(text));
    }
    if r.any(&["note", "notes"]) && r.any(&["find", "search", "look", "which", "where", "show", "open", "get"]) && r.any(&["about", "for", "mentions", "mentioning", "with", "called", "named", "containing", "titled"]) && !r.any(&["file", "files", "folder", "here", "document", "documents"]) {
        let q = raw_after(&r.raw, &["about", "mentioning", "mentions", "containing", "called", "named", "titled", "with", "for"]).map(|s| clean_end(&s).trim_start_matches("the ").to_string()).unwrap_or_default();
        if !q.is_empty() {
            return Some(Action::FindNote(q));
        }
    }
    // Mail
    if r.any_ph(&["new email", "new emails", "new mail", "unread email", "unread emails", "unread mail", "unread mails", "check my email", "check my mail", "check email", "check mail", "any email", "any emails", "any mail", "emails today", "my inbox", "how many emails"]) && !r.any(&["send", "write", "compose", "address"]) {
        return Some(Action::UnreadMail);
    }
    // "send a file to another user on this mac", "send a file link to edit together": not an email.
    if r.any(&["email", "mail", "send"]) && r.has("to") && !r.any(&["trash", "bin", "github", "git", "back", "front", "printer", "phone", "iphone", "ipad", "airdrop", "dock", "link", "together", "collaborate", "computer", "user", "another", "viewing", "mac", "screen"]) {
        let fileish = r.any(&["this", "that", "file", "pdf", "document", "photo", "picture", "attachment", "selected", "it"]) || raw_words(&r.raw).iter().any(|w| w.contains('.') && !w.contains('@') && w.len() > 3) || r.raw.contains('/');
        if fileish && matches!(r.w.first().map(String::as_str), Some("email" | "mail" | "send" | "attach")) {
            let words = raw_words(&r.raw);
            let to_pos = words.iter().rposition(|w| w.eq_ignore_ascii_case("to") || w.eq_ignore_ascii_case("for"))?;
            let to: String = words[to_pos + 1..].join(" ");
            let file = words[1..to_pos]
                .iter()
                .find(|w| w.starts_with('/') || w.starts_with("~/") || (w.contains('.') && !w.ends_with('.') && w.len() > 3))
                .cloned();
            return Some(Action::EmailFile { file, to: (!to.is_empty()).then_some(clean_end(&to)) });
        }
    }
    // Contacts
    if r.any(&["contacts", "contact"]) && (r.raw.contains("'s") || r.raw.contains("’s")) && r.any(&["email", "phone", "address", "number"]) && !r.any(&["ip", "mac", "wifi", "network", "server"]) {
        if let Some(name) = contact_name(&r.raw) {
            return Some(Action::FindContact(name));
        }
    }
    if r.any(&["phone", "number", "email", "address", "contact", "cell", "mobile", "reach"]) && !r.any(&["ip", "mac", "wifi", "network", "git", "dns", "proxy", "server", "my", "new", "unread", "send", "web", "website", "port", "version", "serial", "model", "words", "word", "pages", "page", "characters", "lines", "files", "slides", "key", "verification", "verify", "confirm", "code", "photo", "picture", "pictures", "apple", "support", "sign", "forwarding", "brightness", "share", "nearby", "focus"]) {
        if let Some(name) = contact_name(&r.raw) {
            return Some(Action::FindContact(name));
        }
    }
    None
}

fn timer_label(raw: &str) -> String {
    raw_after(raw, &["called", "named", "labelled", "labeled"])
        .or_else(|| raw_after(raw, &["to"]).filter(|s| !s.chars().next().is_some_and(|c| c.is_ascii_digit())))
        .map(|s| clean_end(&s))
        .filter(|s| !s.is_empty() && parse_duration(&toks(s)).is_none())
        .unwrap_or_else(|| "Timer".into())
}

fn event_title(raw: &str) -> String {
    let words = raw_words(raw);
    // One verb ("add", "book"), then filler: "add Book Club" keeps "Book".
    let words = strip_prefix_words(&words, &["please", "can", "you", "could"]);
    let words = match words.first().map(|w| w.to_lowercase()) {
        Some(v) if matches!(v.as_str(), "add" | "put" | "schedule" | "create" | "book" | "make") => words[1..].to_vec(),
        _ => words,
    };
    event_name(&words.join(" "))
}

/// An event's name without the calendar or its time: "calendar lunch with Sam
/// 12-1" → "lunch with Sam". The model's reading of the name goes through it too.
pub(super) fn event_name(text: &str) -> String {
    let words = raw_words(text);
    let mut words = strip_prefix_words(&words, &["new", "an", "a", "event", "appointment:", "event:", "calendar", "calendar:", "called", "named", "for", "please"]);
    // "… to my calendar", "… on the calendar"
    if let Some(i) = words.iter().position(|w| w.eq_ignore_ascii_case("calendar")) {
        let mut j = i;
        while j > 0 && matches!(words[j - 1].to_lowercase().as_str(), "my" | "the" | "to" | "on" | "in" | "into") {
            j -= 1;
        }
        words.drain(j..=i);
    }
    strip_when(&words.join(" "))
}

/// "John's phone number", "phone number for John Smith", "find contact Sarah".
fn contact_name(raw: &str) -> Option<String> {
    let words = raw_words(&raw.replace('’', "'"));
    for (i, w) in words.iter().enumerate() {
        if let Some(stem) = w.strip_suffix("'s").or_else(|| w.strip_suffix("s'")) {
            if stem.eq_ignore_ascii_case("what") || stem.eq_ignore_ascii_case("who") || stem.eq_ignore_ascii_case("it") || stem.eq_ignore_ascii_case("that") {
                continue;
            }
            let mut parts = vec![stem.to_string()];
            let mut j = i;
            while j > 0 && words[j - 1].chars().next().is_some_and(char::is_uppercase) && !matches!(words[j - 1].to_lowercase().as_str(), "what" | "what's" | "whats" | "find" | "get" | "show" | "give" | "is" | "i") {
                parts.insert(0, words[j - 1].clone());
                j -= 1;
            }
            return Some(parts.join(" "));
        }
    }
    let rest = raw_after(raw, &["contact info for", "contact details for", "number for", "phone for", "email for", "address for", "details for", "contact for", "find contact", "look up contact", "contact", "reach", "of"])?;
    let name = clean_end(&rest);
    let name: Vec<&str> = name.split_whitespace().filter(|w| !matches!(w.to_lowercase().as_str(), "the" | "my")).take(4).collect();
    let name = name.join(" ");
    (!name.is_empty() && name.len() < 60).then_some(name)
}

fn route_media(r: &Req) -> Option<Action> {
    if r.any(&["volume", "louder", "quieter", "mute", "unmute", "brightness", "convert", "video", "videos", "record", "recording"]) {
        return None;
    }
    if r.any_ph(&["what song is this", "what's playing", "whats playing", "what is playing", "what song is playing", "current song", "what am i listening to", "who sings this", "what's this song", "whats this song", "name of this song", "now playing", "which song is this", "what song is on"]) {
        return Some(Action::NowPlaying);
    }
    if r.has("playlist") && r.any(&["play", "start", "put", "shuffle"]) {
        let name = playlist_name(&r.raw)?;
        return Some(Action::PlayPlaylist(name));
    }
    let music = r.any(&["music", "song", "songs", "track", "tracks", "podcast", "playback", "spotify", "tune", "album"]);
    if r.any_ph(&["next song", "next track", "skip song", "skip this song", "skip track", "skip this track", "skip the song", "skip this", "play the next song", "play next song", "next podcast"]) || (r.has("skip") && music) {
        return Some(Action::Media(MediaKey::Next));
    }
    if r.any_ph(&["previous song", "previous track", "last song", "last track", "go back a song", "play the previous", "song before", "back one song", "play that again", "replay the song", "restart the song"]) {
        return Some(Action::Media(MediaKey::Previous));
    }
    let j = r.s.trim();
    if matches!(j, "play music" | "play some music" | "play my music" | "start playing music" | "start the music" | "start music" | "put on some music" | "put some music on" | "play songs" | "play some songs" | "play a song" | "play something" | "music" | "play my songs" | "start playing" | "play some tunes") {
        return Some(Action::Media(MediaKey::Start));
    }
    if matches!(j, "pause" | "resume" | "unpause" | "play" | "play pause" | "play/pause" | "pause it" | "resume playing" | "keep playing" | "stop playing")
        || (r.any(&["pause", "resume", "unpause", "play", "stop", "continue"]) && music && !question(r) && !r.any(&["iphone", "ipad", "explicit", "homepod", "airplay", "mac", "computer"]))
    {
        return Some(Action::Media(MediaKey::PlayPause));
    }
    if r.has("airplay") || r.any_ph(&["screen mirroring", "mirror my screen", "mirror screen", "mirror my mac", "show my screen on", "screen on the tv", "screen on my tv", "cast my screen", "cast to", "stream to my tv", "project my screen", "put my screen on", "mac on the tv", "mac on my tv"]) {
        return Some(Action::AirPlay);
    }
    None
}

fn playlist_name(raw: &str) -> Option<String> {
    if let Some(q) = super::router::quoted(raw) {
        return Some(q);
    }
    let words = raw_words(raw);
    let lower: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
    let p = lower.iter().position(|w| w == "playlist")?;
    let v = lower.iter().position(|w| matches!(w.as_str(), "play" | "start" | "put" | "shuffle")).unwrap_or(0);
    let filler = ["my", "the", "a", "on", "called", "named", "music", "in"];
    let pick = |range: std::ops::Range<usize>| words[range].iter().filter(|w| !filler.contains(&w.to_lowercase().as_str())).map(String::as_str).collect::<Vec<_>>().join(" ");
    let before = if p > v + 1 { pick(v + 1..p) } else { String::new() };
    let name = if before.is_empty() { pick(p + 1..words.len()) } else { before };
    (!name.is_empty()).then_some(name)
}

struct Browser {
    key: &'static str,
    name: &'static str,
    bundle: &'static str,
    /// Launch arguments for a private window; empty means the keyboard shortcut.
    private: &'static [&'static str],
    /// Settings page for clearing history; empty means menu guidance only.
    clear: &'static str,
    /// Chromium preferences file under ~/Library/Application Support.
    prefs: &'static str,
}

const BROWSERS: &[Browser] = &[
    Browser { key: "safari", name: "Safari", bundle: "com.apple.Safari", private: &[], clear: "", prefs: "" },
    Browser { key: "chrome", name: "Google Chrome", bundle: "com.google.Chrome", private: &["--incognito"], clear: "chrome://settings/clearBrowserData", prefs: "Google/Chrome/Default/Preferences" },
    Browser { key: "firefox", name: "Firefox", bundle: "org.mozilla.firefox", private: &["-private-window"], clear: "about:preferences#privacy", prefs: "" },
    Browser { key: "edge", name: "Microsoft Edge", bundle: "com.microsoft.edgemac", private: &["--inprivate"], clear: "edge://settings/clearBrowserData", prefs: "Microsoft Edge/Default/Preferences" },
    Browser { key: "brave", name: "Brave Browser", bundle: "com.brave.Browser", private: &["--incognito"], clear: "brave://settings/clearBrowserData", prefs: "BraveSoftware/Brave-Browser/Default/Preferences" },
    Browser { key: "arc", name: "Arc", bundle: "company.thebrowser.Browser", private: &[], clear: "", prefs: "Arc/User Data/Default/Preferences" },
    Browser { key: "vivaldi", name: "Vivaldi", bundle: "com.vivaldi.Vivaldi", private: &["--incognito"], clear: "vivaldi://settings/privacy", prefs: "Vivaldi/Default/Preferences" },
    Browser { key: "opera", name: "Opera", bundle: "com.operasoftware.Opera", private: &["--private"], clear: "opera://settings/clearBrowserData", prefs: "" },
];

fn browser_in(r: &Req) -> Option<String> {
    BROWSERS.iter().find(|b| r.has(b.key) || r.has(&format!("{}'s", b.key))).map(|b| b.key.to_string())
}

const FILE_EXTS: &[&str] = &[
    "pdf", "doc", "docx", "txt", "rtf", "md", "png", "jpg", "jpeg", "gif", "heic", "tiff", "webp", "svg", "mp3", "m4a", "wav", "aac", "mp4", "mov", "m4v", "avi", "mkv", "zip", "dmg", "pkg", "app", "pages", "numbers", "key", "xls", "xlsx", "csv", "ppt", "pptx", "html", "htm", "json", "xml", "js", "ts", "py", "rs", "sh", "swift", "c", "h", "cpp", "java", "rb", "go", "php", "css", "log", "plist", "yml", "yaml", "toml", "ini", "cfg", "conf", "epub", "psd", "sketch", "fig", "iso", "tar", "gz", "tgz", "rar", "7z", "ics", "vcf", "eml", "command", "lock", "env",
];

/// A web address typed by the person, normalised to https://… ; None for file names.
/// A website the way the rules open it: a full address, a domain, or a well-known
/// site's name ("youtube", "gmail").
pub fn site_url(name: &str) -> Option<String> {
    let lower = name.trim().to_lowercase();
    let words: Vec<&str> = lower.split_whitespace().filter(|w| !matches!(*w, "the" | "website" | "site" | "page" | "web" | "my" | "homepage")).collect();
    if let Some(url) = words.iter().find_map(|w| website(w)) {
        return Some(url);
    }
    if words.len() == 1 {
        return SITES.iter().find(|(k, _)| *k == words[0]).map(|(_, site)| format!("https://{site}"));
    }
    None
}

pub fn website(token: &str) -> Option<String> {
    let t = token.trim_matches(|c: char| "\"'“”,()<>".contains(c)).trim_end_matches(['.', '?', '!']);
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return (t.len() > 10 && !t.contains(char::is_whitespace)).then(|| t.to_string());
    }
    if t.contains("://") || t.starts_with('/') || t.starts_with('~') || t.contains('@') || t.contains(char::is_whitespace) {
        return None;
    }
    let host = lower.split('/').next()?.split(':').next()?;
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 || labels.iter().any(|l| l.is_empty() || !l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')) {
        return None;
    }
    let tld = labels.last()?;
    if tld.len() < 2 || !tld.chars().all(|c| c.is_ascii_alphabetic()) || FILE_EXTS.contains(tld) {
        return None;
    }
    Some(format!("https://{t}"))
}

const SITES: &[(&str, &str)] = &[
    ("youtube", "youtube.com"),
    ("google", "google.com"),
    ("gmail", "mail.google.com"),
    ("facebook", "facebook.com"),
    ("instagram", "instagram.com"),
    ("netflix", "netflix.com"),
    ("amazon", "amazon.com"),
    ("wikipedia", "wikipedia.org"),
    ("twitter", "x.com"),
    ("reddit", "reddit.com"),
    ("linkedin", "linkedin.com"),
    ("github", "github.com"),
    ("chatgpt", "chatgpt.com"),
    ("whatsapp", "web.whatsapp.com"),
];

fn route_browser(r: &Req) -> Option<Action> {
    let b = browser_in(r);
    if r.has("history") && r.any(&["download", "downloads"]) && (b.is_some() || r.has("browser")) && !r.any(&["clear", "delete", "erase", "remove", "wipe", "reset"]) {
        return Some(Action::Explain(if b.as_deref() == Some("safari") {
            "To see Safari's download history, open Safari and click the Show Downloads button in the toolbar; it appears when downloads are available. OSBox cannot open that browser panel directly. A file in your Downloads folder is not necessarily still listed in browser history."
        } else {
            "To see your browser's download history, open its Downloads list from the browser menu. OSBox cannot open that browser panel directly. A file in your Downloads folder is not necessarily still listed in browser history."
        }));
    }
    if r.any(&["private", "incognito", "inprivate"]) && r.any(&["window", "tab", "browsing", "mode", "browser"]) && !r.any(&["relay", "address", "wifi"]) {
        return Some(Action::PrivateWindow(b));
    }
    let clear_verb = r.any(&["clear", "delete", "erase", "wipe", "remove", "reset", "empty"]);
    let other_history = r.any(&["terminal", "shell", "bash", "zsh", "git", "command", "commands", "clipboard", "notification", "notifications", "spotlight", "call", "calls", "chat", "messages", "osbox", "journal", "location"]);
    if clear_verb && !other_history && (r.any(&["history", "cookies"]) || r.ph("browsing data") || (r.any(&["cache", "caches"]) && (b.is_some() || r.has("browser")))) {
        return Some(Action::ClearHistory(b));
    }
    if (b.is_some() || r.has("browser")) && (r.any(&["slow", "sluggish", "lagging", "laggy", "lag", "hanging", "crawling", "slower", "heavy"]) || r.any_ph(&["too much memory", "using a lot of memory", "so much memory"])) {
        return Some(Action::BrowserSlow(b));
    }
    if r.any(&["download", "downloads", "downloaded"]) && (b.is_some() || r.has("browser")) && r.any(&["where", "folder", "location", "save", "saves", "saved", "go", "goes", "put", "puts", "store", "stores"]) {
        return Some(Action::BrowserDownloads(b));
    }
    // Open a website.
    let first = r.w.first().map(String::as_str)?;
    if matches!(first, "open" | "go" | "visit" | "browse" | "load" | "show" | "take" | "launch") && !r.raw.contains(':') || r.raw.contains("://") {
        if let Some(url) = raw_words(&r.raw).iter().skip(1).find_map(|w| website(w)) {
            return Some(Action::OpenWebsite(url));
        }
        let rest: Vec<&str> = r.w[1..].iter().map(String::as_str).filter(|w| !matches!(*w, "to" | "the" | "website" | "site" | "page" | "web" | "me" | "up" | "in" | "my" | "homepage")).collect();
        if rest.len() == 1 {
            if let Some((_, site)) = SITES.iter().find(|(k, _)| *k == rest[0]) {
                let says_site = r.any(&["website", "site", "page", "homepage", "web", "browser"]) || matches!(first, "visit" | "browse" | "go" | "take");
                if says_site || (first != "launch" && !mac::known_native_app(rest[0]) && mac::find_app(rest[0]).is_none()) {
                    return Some(Action::OpenWebsite(format!("https://{site}")));
                }
            }
        }
    }
    None
}

/// File types named in a request: "PDFs" → pdf, "images" → jpg, png…
fn file_types(r: &Req) -> Vec<String> {
    let groups: &[(&[&str], &[&str])] = &[
        (&["images", "photos", "pictures", "image", "photo", "picture"], &["jpg", "jpeg", "png", "heic", "gif"]),
        (&["videos", "movies", "video", "movie"], &["mp4", "mov"]),
        (&["songs", "music", "audio"], &["mp3", "m4a"]),
        (&["spreadsheets", "spreadsheet"], &["xlsx", "csv"]),
        (&["presentations", "slides"], &["pptx"]),
        (&["webpages"], &["html"]),
    ];
    let mut out: Vec<String> = vec![];
    for w in &r.w {
        let w = w.trim_start_matches('.');
        let single = w.strip_suffix("'s").or_else(|| w.strip_suffix('s').filter(|s| s.len() >= 2 && FILE_EXTS.contains(s))).unwrap_or(w);
        if FILE_EXTS.contains(&single) && !matches!(single, "app" | "key" | "c" | "h" | "go" | "command" | "lock" | "env" | "fig" | "numbers" | "pages" | "log" | "ini" | "conf" | "cfg" | "ts" | "iso") {
            out.push(single.to_string());
        }
    }
    if r.ph("word documents") || r.ph("word files") || r.ph("word docs") {
        out.extend(["docx", "doc"].map(String::from));
    }
    if r.ph("text files") {
        out.push("txt".into());
    }
    if out.is_empty() {
        for (words, exts) in groups {
            if r.any(words) {
                out.extend(exts.iter().map(|s| s.to_string()));
                break;
            }
        }
    }
    out.dedup();
    out
}

fn route_apps(r: &Req) -> Option<Action> {
    // Default browser
    if r.any_ph(&["default browser", "main browser", "standard browser", "default web browser"]) {
        if r.any(&["make", "set", "use", "change", "switch", "want"]) && !question(r) || r.starts("make") {
            return Some(match browser_in(r) {
                Some(b) => Action::DefaultBrowserSet(b),
                None => match app_after(&r.raw, &["make", "set", "use", "to", "switch"]) {
                    Some(name) if !name.to_lowercase().contains("browser") => Action::DefaultBrowserSet(name),
                    _ => Action::Explain("Which browser? Say for example “make Chrome my default browser”."),
                },
            });
        }
        return Some(Action::DefaultBrowserGet);
    }
    // Default app for a file type
    let types = file_types(r);
    if !types.is_empty() && !r.any(&["find", "search", "convert", "delete", "remove", "compress", "merge", "combine", "list", "where"]) {
        let opener = r.any(&["open", "opens", "opening", "default", "always", "use"]);
        if opener && (r.any(&["with", "in", "using"]) || r.ph("default app for") || r.ph("default for")) && (r.any(&["always", "default", "make", "set", "change"]) || r.w.iter().any(|w| w.ends_with('s') && w.len() > 3 && FILE_EXTS.contains(&w.trim_end_matches('s'))) || r.any(&["files", "documents"])) {
            if let Some(app) = default_app_target(&r.raw) {
                if !question(r) {
                    return Some(Action::DefaultAppSet { exts: types, app });
                }
            }
        }
        if (r.any(&["what", "which", "whats", "what's"]) && r.any(&["opens", "open", "app", "default"])) || r.ph("default app for") {
            return Some(Action::DefaultAppGet(types));
        }
    }
    // Installed apps
    if r.any_ph(&["what apps do i have", "which apps do i have", "what apps are installed", "which apps are installed", "list my apps", "list apps", "list all apps", "list all my apps", "show my apps", "show all apps", "show all my apps", "installed apps", "apps installed", "list applications", "list installed", "show installed", "what applications", "all my apps", "what programs", "my installed", "apps on my mac", "apps do i have"]) && !r.any(&["uninstall", "remove", "delete", "startup", "login", "update", "updates"]) {
        return Some(Action::ListApps);
    }
    // macOS updates
    if r.any_ph(&["up to date", "software update", "software updates", "check for updates", "check for update", "any updates", "update macos", "update my mac", "macos update", "macos updates", "system update", "mac update", "updates available", "new version of macos", "latest macos", "latest version of macos", "update available"])
        && !r.any(&["git", "brew", "homebrew", "npm", "pip", "node", "python", "project", "repo", "branch", "code"])
        // Update options, what a new version brings, sharing updates on the network: elsewhere.
        && !r.any(&["options", "features", "changed", "share", "network", "caching"])
    {
        return Some(Action::MacUpdates);
    }
    // "App can't be opened"
    if r.any_ph(&["won't open", "wont open", "can't be opened", "cannot be opened", "cant be opened", "can't open", "cant open", "cannot open", "doesn't open", "does not open", "will not open", "unidentified developer", "is damaged", "open anyway", "not opening", "refuses to open", "app blocked", "was blocked", "won't launch", "wont launch", "can't launch", "won't start", "isn't opening", "keeps crashing on open", "unverified developer", "malicious software"])
        && !r.any(&["file", "files", "pdf", "document", "folder", "website", "port", "page", "attachment", "link", "zip", "photo", "image", "terminal", "lid", "door"])
        // "my Mac won't start properly": the Mac itself, not an app.
        && blocked_app_name(&r.raw).map_or(true, |n| !matches!(n.to_lowercase().as_str(), "mac" | "my mac" | "computer" | "macbook" | "laptop" | "imac"))
    {
        return Some(Action::CantOpen(blocked_app_name(&r.raw)));
    }
    // App version
    if r.has("version") && r.any_ph(&["what version is it", "which version is it"]) {
        let name = r.w.iter().find(|w| mac::known_native_app(w) || is_installed_name(w));
        if let Some(name) = name {
            return Some(Action::AppVersion(name.clone()));
        }
    }
    if r.any_ph(&["what version is", "which version is", "app version", "version of the app"]) || (r.has("version") && r.any(&["app", "installed"]) && !r.any(&["macos", "os"])) {
        let name = app_after(&r.raw, &["version is", "is", "of"]).or_else(|| raw_before(&r.raw, "app"))?;
        let name = name.trim_end_matches(" app").trim_end_matches(" installed").to_string();
        let says_app = r.any(&["app", "application"]);
        if !name.is_empty() && !["macos", "mac", "my mac", "this mac", "the app", "it"].contains(&name.to_lowercase().as_str()) && (says_app || is_installed_name(&name)) {
            return Some(Action::AppVersion(name));
        }
    }
    // "what version of Chrome", "chrome version": only for apps actually installed.
    if r.has("version") && !r.any(&["macos", "os", "osx"]) {
        let name = app_after(&r.raw, &["version of"]).or_else(|| raw_before(&r.raw, "version"));
        if let Some(name) = name {
            let name = name.trim().trim_start_matches("what ").trim_start_matches("the ").trim_end_matches('?').to_string();
            // "what version of chrome do i have": the app's name ends before "do i have".
            let name = [" do i have", " do i have installed", " is installed", " installed", " am i running", " am i using", " is this", " is it", " on my mac", " on this mac"].iter().fold(name, |n, t| n.strip_suffix(t).map(str::to_string).unwrap_or(n));
            // "check my mac version" is macOS; "large version of text" is Hover Text.
            let not_app = matches!(name.to_lowercase().as_str(), "mac" | "my mac" | "this mac" | "the mac" | "check my mac" | "text" | "large" | "show large");
            if !name.is_empty() && !not_app && name.split(' ').count() <= 4 && (is_installed_name(&name) || mac::find_app(&name.to_lowercase()).is_some()) {
                return Some(Action::AppVersion(name));
            }
        }
    }
    // Uninstall
    let hard = r.any(&["uninstall", "deinstall", "un-install"]);
    let soft = r.any(&["remove", "delete", "trash"]) || r.ph("get rid of");
    if (hard || soft) && !r.any(&["dock", "login", "startup", "menu", "widget", "extension", "files", "file", "folder", "duplicates", "history", "cookies", "cache", "caches", "account", "user", "printer", "network", "wifi", "profile", "password", "contact", "note", "event", "reminder", "photo", "photos", "background", "item", "items", "trash", "bin", "branch", "commit", "commits", "changes", "stash", "stashes", "line", "word", "text", "everything", "all", "voice", "voices", "speech", "list", "camera", "image", "images", "picture", "pictures", "playground"]) {
        let name = uninstall_name(r);
        if let Some(name) = name {
            let says_app = r.any(&["app", "application", "program", "apps"]);
            if hard || says_app || is_installed_name(&name) {
                return Some(Action::Uninstall(name));
            }
        }
    }
    None
}

/// An app name typed after one of `keys`, cut at "my default browser" and similar tails.
fn app_after(raw: &str, keys: &[&str]) -> Option<String> {
    let rest = raw_after(raw, keys)?;
    let words: Vec<String> = raw_words(&rest)
        .into_iter()
        .take_while(|w| !matches!(w.to_lowercase().as_str(), "my" | "as" | "the" | "default" | "browser" | "for" | "installed" | "on" | "app" | "application" | "instead" | "rather"))
        .collect();
    let name = words.join(" ");
    (!name.is_empty()).then_some(clean_end(&name))
}

fn raw_before(raw: &str, word: &str) -> Option<String> {
    let words = raw_words(raw);
    let i = words.iter().position(|w| w.eq_ignore_ascii_case(word))?;
    let start = words[..i].iter().rposition(|w| matches!(w.to_lowercase().as_str(), "the" | "my" | "is" | "of" | "what" | "which")).map(|p| p + 1).unwrap_or(0);
    let name = words[start..i].join(" ");
    (!name.is_empty()).then_some(name)
}

/// "open PDFs with Preview" → "Preview"; "make Preview the default for PDFs" → "Preview".
fn default_app_target(raw: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    for key in [" with ", " in ", " using "] {
        if let Some(i) = lower.rfind(key) {
            let rest = &raw[i + key.len()..];
            let words: Vec<String> = raw_words(rest).into_iter().take_while(|w| !matches!(w.to_lowercase().as_str(), "instead" | "rather")).filter(|w| !matches!(w.to_lowercase().as_str(), "the" | "app" | "application" | "by" | "default" | "always")).collect();
            let name = words.join(" ");
            if !name.is_empty() && !lower[i..].contains(" default") {
                return Some(clean_end(&name));
            }
        }
    }
    let words = raw_words(raw);
    let lower_words: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
    if let (Some(v), Some(d)) = (lower_words.iter().position(|w| matches!(w.as_str(), "make" | "set" | "use")), lower_words.iter().position(|w| w == "the" || w == "default" || w == "my" || w == "as")) {
        if d > v + 1 {
            return Some(words[v + 1..d].join(" "));
        }
    }
    None
}

fn blocked_app_name(raw: &str) -> Option<String> {
    let words = raw_words(&raw.replace('’', "'"));
    let lower: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
    if let Some(i) = lower.iter().position(|w| w == "blocked") {
        let name = words[i + 1..].iter().take_while(|w| !matches!(w.to_lowercase().as_str(), "saying" | "because" | "and" | "as" | "since")).cloned().collect::<Vec<_>>().join(" ");
        if !name.is_empty() && name.split_whitespace().count() <= 4 {
            return Some(name);
        }
    }
    let marker = lower.iter().position(|w| matches!(w.as_str(), "won't" | "wont" | "can't" | "cant" | "cannot" | "doesn't" | "does" | "will" | "is" | "isn't" | "refuses" | "keeps" | "was"))?;
    let skip = ["my", "the", "app", "application", "program", "this", "it", "i", "an", "a", "says", "said", "say", "message", "error", "popup", "pop-up", "apple"];
    let name: Vec<&str> = words[..marker].iter().filter(|w| !skip.contains(&w.to_lowercase().as_str())).map(String::as_str).collect();
    if !name.is_empty() {
        return Some(name.join(" "));
    }
    // "I can't open Zoom"
    let open = lower.iter().position(|w| w == "open" || w == "launch")?;
    let name: Vec<&str> = words[open + 1..].iter().filter(|w| !skip.contains(&w.to_lowercase().as_str())).map(String::as_str).collect();
    (!name.is_empty() && name.len() <= 4).then(|| name.join(" "))
}

fn uninstall_name(r: &Req) -> Option<String> {
    let words = raw_words(&r.raw);
    let lower: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
    let verb = lower.iter().position(|w| matches!(w.as_str(), "uninstall" | "deinstall" | "un-install" | "remove" | "delete" | "trash" | "rid"))?;
    let skip = ["the", "app", "application", "program", "my", "of", "this", "please", "completely", "fully", "apps"];
    let name: Vec<&str> = words[verb + 1..]
        .iter()
        .take_while(|w| !matches!(w.to_lowercase().as_str(), "from" | "off" | "on" | "for"))
        .filter(|w| !skip.contains(&w.to_lowercase().as_str()))
        .map(String::as_str)
        .collect();
    let name = name.join(" ");
    (!name.is_empty() && name.split(' ').count() <= 4).then_some(clean_end(&name))
}

/// True when `name` is (the start of) an installed app's name, so "remove Zoom" means the app.
fn is_installed_name(name: &str) -> bool {
    let n = name.to_lowercase();
    n.len() >= 3 && mac::find_app(&n).is_some_and(|p| app_name(&p).to_lowercase().starts_with(&n))
}

// ---------- start / run ----------

/// First step: run read-only and reversible actions; return Outcome::Confirm for
/// ⚠️ (deletes/changes data), 🌐 (internet) and 🔐 (admin) actions.
pub fn start(a: Action, ctx: &Context) -> Result<Outcome, String> {
    let confirm = |text: String, a: Action| Ok(Outcome::Confirm { text, act: Act::Apps(a) });
    match a {
        Action::Uninstall(ref name) => {
            let text = uninstall_preview(name)?;
            // Bind the exact app shown, so Apply can't pick a different match.
            let path = need_app(name)?;
            confirm(text, Action::Uninstall(path.to_string_lossy().into_owned()))
        }
        // A Shortcut can do anything (delete files, send messages), so show which one.
        Action::RunShortcut(ref name) => {
            let real = find_shortcut(name)?;
            confirm(
                format!("Run your Shortcut “{real}”? Shortcuts can change files, send messages or run scripts, so check this is the one you meant."),
                Action::RunShortcut(real),
            )
        }
        Action::MacUpdates => confirm(
            "Checking for macOS updates needs the internet: your Mac asks Apple's update server (the same check System Settings does). Nothing is downloaded or installed. It can take a minute.".into(),
            a,
        ),
        Action::BrowserSlow(ref key) => browser_slow_preview(key.as_deref(), a.clone()),
        Action::AddEvent { ref title, when } => {
            let start = resolve(&when, (9, 0), now());
            let note = if when.time.is_none() { " (no time given, so 9:00 am)" } else { "" };
            confirm(
                format!("Add “{title}” to your calendar for {}{note}?\nThe first time, macOS asks whether OSBox may use your calendar: choose Allow.", event_span(start, &when)),
                a,
            )
        }
        Action::EmailFile { ref file, ref to } => email_preview(file.as_deref(), to.as_deref(), ctx),
        Action::Schedule { ref task, repeat } => {
            let text = schedule_preview(task, repeat)?;
            confirm(text, a)
        }
        other => run(other, ctx),
    }
}

/// Runs the action (after Apply when start asked for confirmation).
pub fn run(a: Action, ctx: &Context) -> Result<Outcome, String> {
    match a {
        Action::ListApps => list_apps(),
        Action::AppVersion(name) => app_version(&name),
        Action::Uninstall(name) => uninstall(&name),
        Action::DefaultAppGet(exts) => default_app_get(&exts),
        Action::DefaultAppSet { exts, app } => default_app_set(&exts, &app),
        Action::DefaultBrowserGet => default_browser_get(),
        Action::DefaultBrowserSet(name) => default_browser_set(&name),
        Action::CantOpen(name) => cant_open(name.as_deref()),
        Action::MacUpdates => mac_updates(),
        Action::OpenWebsite(url) => open_website(&url),
        Action::BrowserDownloads(key) => browser_downloads(key.as_deref()),
        Action::BrowserSlow(key) => browser_restart(key.as_deref()),
        Action::ClearHistory(key) => clear_history(key.as_deref()),
        Action::PrivateWindow(key) => private_window(key.as_deref()),
        Action::Media(key) => media_key(key),
        Action::NowPlaying => now_playing(),
        Action::PlayPlaylist(name) => play_playlist(&name),
        Action::AirPlay => settings_page(
            "com.apple.Displays-Settings.extension",
            "Displays",
            "To show your screen on a TV: click Control Center in the menu bar (the two-switches icon), click Screen Mirroring and pick your TV or Apple TV. The TV must be on the same Wi-Fi. To stop, choose Stop Mirroring there.",
        ),
        Action::Timer { secs, label } => timer(secs, &label),
        Action::AlertAt { when, label } => alert_at(when, &label),
        Action::Agenda(day) => agenda(day),
        Action::AddEvent { title, when } => add_event(&title, when),
        Action::AddReminder { text, when } => add_reminder(&text, when),
        Action::ShowReminders => show_reminders(),
        Action::NewNote(text) => new_note(&text),
        Action::FindNote(q) => find_note(&q),
        Action::FindContact(name) => find_contact(&name),
        Action::UnreadMail => unread_mail(),
        Action::EmailFile { file, to } => email_file(file.as_deref(), to.as_deref(), ctx),
        Action::Schedule { task, repeat } => schedule(&task, repeat),
        Action::ListAutomations => list_automations(),
        Action::RemoveAutomation(q) => remove_automation(&q),
        Action::RunShortcut(name) => run_shortcut(&name),
        Action::ListShortcuts => list_shortcuts(),
        Action::Explain(text) => done(text, "Built-in explanation."),
    }
}

/// The phrase to type for this action, used to answer "how do I …".
pub fn say_it(a: &Action) -> Option<String> {
    Some(match a {
        Action::ListApps => "what apps do I have".into(),
        Action::AppVersion(n) => format!("what version is {n}"),
        Action::Uninstall(n) => format!("uninstall {n}"),
        Action::DefaultAppGet(e) => format!("what opens {} files", e.first()?.to_uppercase()),
        Action::DefaultAppSet { exts, app } => format!("open {} files with {app}", exts.first()?.to_uppercase()),
        Action::DefaultBrowserGet => "what is my default browser".into(),
        Action::DefaultBrowserSet(b) => format!("make {b} my default browser"),
        Action::CantOpen(_) => "my app won't open".into(),
        Action::MacUpdates => "is my Mac up to date".into(),
        Action::OpenWebsite(u) => format!("open {}", u.trim_start_matches("https://")),
        Action::BrowserDownloads(_) => "where does my browser save downloads".into(),
        Action::BrowserSlow(_) => "my browser is slow".into(),
        Action::ClearHistory(_) => "clear my browsing history".into(),
        Action::PrivateWindow(_) => "open a private window".into(),
        Action::Media(MediaKey::PlayPause) => "pause the music".into(),
        Action::Media(MediaKey::Start) => "play music".into(),
        Action::Media(MediaKey::Next) => "next song".into(),
        Action::Media(MediaKey::Previous) => "previous song".into(),
        Action::NowPlaying => "what song is this".into(),
        Action::PlayPlaylist(n) => format!("play my {n} playlist"),
        Action::AirPlay => "show my screen on the TV".into(),
        Action::Timer { .. } => "set a timer for 10 minutes".into(),
        Action::AlertAt { .. } => "alert me at 3pm".into(),
        Action::Agenda(_) => "what's on my calendar today".into(),
        Action::AddEvent { .. } => "add dentist Friday 3pm".into(),
        Action::AddReminder { .. } => "remind me to call mom tomorrow".into(),
        Action::ShowReminders => "what are my reminders".into(),
        Action::NewNote(_) => "make a note: …".into(),
        Action::FindNote(_) => "find my note about …".into(),
        Action::FindContact(_) => "what's John's phone number".into(),
        Action::UnreadMail => "do I have new email".into(),
        Action::EmailFile { .. } => "email this PDF to Sarah".into(),
        Action::Schedule { .. } => "empty trash every Sunday".into(),
        Action::ListAutomations => "what have I scheduled".into(),
        Action::RemoveAutomation(_) => "stop the Sunday trash job".into(),
        Action::RunShortcut(n) => format!("run my {n} shortcut"),
        Action::ListShortcuts => "what shortcuts do I have".into(),
        Action::Explain(_) => return None,
    })
}

// ---------- 10. Apps ----------

fn list_apps() -> Result<Outcome, String> {
    let home_apps = files::home().join("Applications");
    let mut mine: Vec<String> = vec![];
    let mut builtin = 0;
    for (_, path) in mac::installed_apps() {
        let p = path.to_string_lossy();
        if p.starts_with("/Applications/") || path.starts_with(&home_apps) {
            mine.push(app_name(&path));
        } else if p.starts_with("/System/Applications") {
            builtin += 1;
        }
    }
    mine.sort_by_key(|s| s.to_lowercase());
    mine.dedup();
    let mut text = format!("You have {} apps you installed (in Applications):\n", mine.len());
    for chunk in mine.chunks(4) {
        text.push_str(&format!("  {}\n", chunk.join(" · ")));
    }
    text.push_str(&format!("\nPlus {builtin} apps that come with macOS (Safari, Mail, Notes…).\nTo remove one, say “uninstall” and its name."));
    done(text, "Listed .app bundles in /Applications, ~/Applications and /System/Applications")
}

fn app_version(name: &str) -> Result<Outcome, String> {
    let path = need_app(name)?;
    let shown = app_name(&path);
    let short = plist_value(&path, "CFBundleShortVersionString");
    let build = plist_value(&path, "CFBundleVersion");
    let store = path.join("Contents/_MASReceipt").exists();
    let version = match (short, build) {
        (Some(s), Some(b)) if s != b => format!("{s} (build {b})"),
        (Some(s), _) => s,
        (None, Some(b)) => b,
        (None, None) => return done(format!("{shown} doesn't say which version it is."), format!("plutil -extract CFBundleShortVersionString {}", path.display())),
    };
    let source = if store { "It came from the App Store, which updates it: open App Store › Updates." } else { "Most apps update themselves: look in the app's menu for “Check for Updates”." };
    done(
        format!("{shown} is version {version}.\nInstalled at {}.\n{source}", path.display()),
        format!("plutil -extract CFBundleShortVersionString raw {}/Contents/Info.plist", path.display()),
    )
}

/// Data folders an app leaves in ~/Library (shown, never deleted).
fn leftovers(path: &Path) -> Vec<PathBuf> {
    let lib = files::home().join("Library");
    let name = app_name(path);
    let mut found = vec![lib.join("Application Support").join(&name)];
    if let Some(id) = plist_value(path, "CFBundleIdentifier") {
        found.extend([
            lib.join("Application Support").join(&id),
            lib.join("Caches").join(&id),
            lib.join("Preferences").join(format!("{id}.plist")),
            lib.join("Containers").join(&id),
            lib.join("Saved Application State").join(format!("{id}.savedState")),
        ]);
    }
    found.into_iter().filter(|p| p.exists()).collect()
}

fn check_removable(path: &Path) -> Result<(), String> {
    let shown = app_name(path);
    let id = plist_value(path, "CFBundleIdentifier").unwrap_or_default();
    if path.starts_with("/System") || id.starts_with("com.apple.") && !path.join("Contents/_MASReceipt").exists() || shown.eq_ignore_ascii_case("osbox") {
        return Err(format!("{shown} is part of macOS (or OSBox itself), so it can't be removed."));
    }
    if is_running(path) {
        return Err(format!("{shown} is open right now. Quit it first (say “quit {shown}”), then ask me to uninstall it again."));
    }
    Ok(())
}

fn uninstall_preview(name: &str) -> Result<String, String> {
    let path = need_app(name)?;
    check_removable(&path)?;
    let shown = app_name(&path);
    let size = mac::cmd("/usr/bin/du", &["-sk", &path.to_string_lossy()])
        .ok()
        .and_then(|o| o.split_whitespace().next().and_then(|k| k.parse::<u64>().ok()))
        .map(|kb| format!(" ({})", files::size(kb * 1024)))
        .unwrap_or_default();
    let mut text = format!("Move {shown}{size} to the Trash?\n  {}\nYou can get it back from the Trash (or say “undo”) until you empty it.", path.display());
    let left = leftovers(&path);
    if !left.is_empty() {
        text.push_str("\n\nIts settings and data stay where they are, in case you reinstall it:\n");
        for p in left {
            text.push_str(&format!("  {}\n", files::pretty(&p)));
        }
    }
    if path.join("Contents/_MASReceipt").exists() || path.parent().is_some_and(|p| p == Path::new("/Applications")) && !is_writable(&path) {
        text.push_str("\nmacOS may ask for your password because this app belongs to the system account.");
    }
    Ok(text)
}

fn is_writable(path: &Path) -> bool {
    let c = std::ffi::CString::new(path.to_string_lossy().as_bytes()).unwrap_or_default();
    // SAFETY: access() only reads the C string.
    unsafe { libc::access(c.as_ptr(), libc::W_OK) == 0 }
}

fn uninstall(name: &str) -> Result<Outcome, String> {
    let path = need_app(name)?;
    check_removable(&path)?;
    let shown = app_name(&path);
    let original = path.to_string_lossy().to_string();
    // Finder reports where the app went, so "undo" can move it back; it also asks
    // for the password itself for apps owned by the system (App Store apps).
    let mut trace = format!("Finder delete {original}");
    let trashed = match script("as", TRASH_FINDER, &[&original], 120) {
        Ok(out) if !out.is_empty() => Some(out),
        Err(e) if e.contains("-128") => return Err("Cancelled. Nothing was moved.".into()),
        _ => {
            trace.push_str("; fallback NSFileManager trashItemAtURL");
            match script("js", TRASH_JS, &[&original], 60) {
                Ok(out) if out == "OK" => None,
                Ok(_) | Err(_) if path.exists() => {
                    return Err(format!("{shown} is still in Applications; macOS didn't let me move it. Drag it to the Trash in Finder instead."))
                }
                _ => None,
            }
        }
    };
    if path.exists() {
        return Err(format!("{shown} is still in Applications; macOS didn't let me move it. Drag it to the Trash in Finder instead."));
    }
    let undo = match &trashed {
        Some(t) => undo_cmds(&[vec!["/bin/mv".into(), t.trim_end_matches('/').to_string(), original.clone()]], &format!("{shown} is back in Applications.")),
        None => serde_json::Value::Null,
    };
    let trashed = trashed.unwrap_or_else(|| "the Trash".into());
    journal::record("uninstall", &format!("Moved {shown} to the Trash"), undo)?;
    done(
        format!("Moved {shown} to the Trash. To get it back, say “undo” or open the Trash and choose Put Back. Emptying the Trash removes it for good."),
        format!("{trace} → {trashed}"),
    )
}

fn type_label(ext: &str) -> String {
    format!("{} files (.{ext})", ext.to_uppercase())
}

fn default_app_get(exts: &[String]) -> Result<Outcome, String> {
    let mut lines = vec![];
    for ext in exts {
        let out = script("js", LS_JS, &["type-get", ext, ""], 20)?;
        if out.starts_with("ERR") {
            lines.push(format!("macOS doesn't know the file type .{ext}."));
            continue;
        }
        let f: Vec<&str> = out.split('\t').collect();
        let app = f.get(2).filter(|p| !p.is_empty()).map(|p| app_name(Path::new(p))).unwrap_or_else(|| "no app set (macOS asks each time)".into());
        lines.push(format!("{} open with {app}.", type_label(ext)));
    }
    lines.push("To change it, say for example “open PDFs with Preview”.".into());
    done(lines.join("\n"), "LaunchServices LSCopyDefaultRoleHandlerForContentType")
}

fn default_app_set(exts: &[String], app: &str) -> Result<Outcome, String> {
    let path = need_app(app)?;
    let shown = app_name(&path);
    let path_s = path.to_string_lossy().to_string();
    let mut lines = vec![];
    let mut steps = vec![];
    let mut trace = vec![];
    for ext in exts {
        let out = script("js", LS_JS, &["type-set", ext, &path_s], 20)?;
        trace.push(format!(".{ext}: {out}"));
        if out == "ERR unknown" {
            lines.push(format!("macOS doesn't know the file type .{ext}; skipped."));
            continue;
        }
        if out.starts_with("ERR") {
            return Err(format!("I couldn't read {shown}'s app details, so nothing changed."));
        }
        let f: Vec<&str> = out.split('\t').collect();
        let before = f.get(2).copied().unwrap_or("");
        let after_path = f.get(4).copied().unwrap_or("");
        if !after_path.is_empty() && Path::new(after_path) == path || f.get(3).is_some_and(|id| !id.is_empty() && plist_value(&path, "CFBundleIdentifier").as_deref() == Some(*id)) {
            lines.push(format!("{} now open with {shown}.", type_label(ext)));
            if !before.is_empty() && f.get(3) != Some(&before) {
                steps.push(js_step(LS_JS, &["type-setid", ext, before]));
            }
        } else {
            lines.push(format!("macOS didn't accept {shown} for {} (it may not be able to open them).", type_label(ext)));
        }
    }
    if !steps.is_empty() {
        journal::record("default-app", &format!("Set {shown} as the app for {}", exts.join(", ")), undo_cmds(&steps, "The previous apps open those files again."))?;
        lines.push("Say “undo” to switch back.".into());
    }
    done(lines.join("\n"), format!("LaunchServices LSSetDefaultRoleHandlerForContentType; {}", trace.join("; ")))
}

fn default_browser_get() -> Result<Outcome, String> {
    let out = script("js", LS_JS, &["browser-get"], 20)?;
    let (id, path) = out.split_once('\t').unwrap_or((&out, ""));
    let name = if path.is_empty() { id.to_string() } else { app_name(Path::new(path)) };
    done(
        format!("Your default browser is {name}. Links you click in other apps open there.\nTo change it, say for example “make Chrome my default browser”."),
        format!("LSCopyDefaultHandlerForURLScheme(https) = {id}"),
    )
}

fn default_browser_set(name: &str) -> Result<Outcome, String> {
    let wanted = BROWSERS.iter().find(|b| b.key == name.to_lowercase()).map(|b| b.name.to_lowercase()).unwrap_or_else(|| name.to_lowercase());
    let path = need_app(&wanted)?;
    let shown = app_name(&path);
    let out = script("js", LS_JS, &["browser-set", "", &path.to_string_lossy()], 20)?;
    if out == "ERR notbrowser" {
        return Err(format!("{shown} isn't a web browser, so it can't be the default browser."));
    }
    if out.starts_with("ERR") {
        return Err(format!("I couldn't read {shown}'s app details, so nothing changed."));
    }
    let f: Vec<&str> = out.split('\t').collect();
    let (before, id) = (f.get(1).copied().unwrap_or(""), f.get(2).copied().unwrap_or(""));
    if before.eq_ignore_ascii_case(id) {
        return done(format!("{shown} is already your default browser."), out);
    }
    // macOS shows its own "Use … as default browser?" question; wait for the answer.
    let mut now_id = String::new();
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(1000));
        now_id = script("js", LS_JS, &["browser-get"], 20).unwrap_or_default().split('\t').next().unwrap_or("").to_string();
        if now_id.eq_ignore_ascii_case(id) {
            break;
        }
    }
    if now_id.eq_ignore_ascii_case(id) {
        if !before.is_empty() {
            journal::record("default-browser", &format!("Made {shown} the default browser"), undo_cmds(&[js_step(LS_JS, &["browser-setid", "", before])], "Your previous browser is the default again (macOS may ask you to confirm)."))?;
        }
        return done(format!("{shown} is now your default browser. Say “undo” to switch back (macOS will ask you to confirm)."), out);
    }
    done(
        format!("macOS is asking you to confirm: in the box that appeared, click “Use {shown}”. If you clicked “Keep”, nothing changed."),
        out,
    )
}

fn cant_open(name: Option<&str>) -> Result<Outcome, String> {
    let mut extra = String::new();
    if let Some(path) = name.and_then(mac::find_app) {
        let shown = app_name(&path);
        let quarantined = mac::cmd("/usr/bin/xattr", &["-p", "com.apple.quarantine", &path.to_string_lossy()]).is_ok();
        extra = if quarantined {
            format!("\n{shown} was downloaded from the internet and macOS is checking it. If it says the developer can't be verified, use Open Anyway below.")
        } else {
            format!("\n{shown} isn't marked as downloaded, so macOS isn't blocking it. If it quits right away, try restarting the Mac or reinstalling {shown}.")
        };
    }
    settings_page(
        "com.apple.settings.PrivacySecurity.extension",
        "Privacy & Security",
        &format!(
            "Try to open the app once, then scroll down to the Security section here. Next to “… was blocked to protect your Mac” click Open Anyway and enter your password. Only do this for apps from a source you trust.{extra}"
        ),
    )
}

fn mac_updates() -> Result<Outcome, String> {
    let current = mac::cmd("/usr/bin/sw_vers", &["-productVersion"]).unwrap_or_default();
    let out = process::run(Command::new("/usr/sbin/softwareupdate").arg("-l").env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin"), Duration::from_secs(240), 1 << 20)?;
    let all = format!("{}\n{}", out.stdout, out.stderr);
    if out.code.is_none() {
        return Err("Checking took too long. Try again later, or open System Settings › General › Software Update.".into());
    }
    let titles: Vec<String> = all
        .lines()
        .filter_map(|l| l.trim().strip_prefix("Title: "))
        .map(|t| t.split(", Size:").next().unwrap_or(t).replace(", Version:", " version").trim().to_string())
        .collect();
    let text = if all.contains("No new software available") {
        format!("Your Mac is up to date (macOS {current}).")
    } else if titles.is_empty() {
        if all.to_lowercase().contains("network") || all.to_lowercase().contains("internet") || all.contains("Can't connect") {
            return Err("I couldn't reach Apple's update server. Check your internet connection and try again.".into());
        }
        format!("macOS {current}. The update check didn't give a clear answer:\n{}", all.trim())
    } else {
        let opened = mac::show_settings("com.apple.Software-Update-Settings.extension");
        format!(
            "You're on macOS {current}. Available updates:\n{}\n{} Save your work first; some updates restart the Mac.",
            titles.iter().map(|t| format!("  • {t}")).collect::<Vec<_>>().join("\n"),
            if opened { "Software Update is open in System Settings: click Update Now there." } else { "To install, open System Settings › General › Software Update." }
        )
    };
    done(format!("{text}\nApp Store apps update separately: open App Store › Updates."), "softwareupdate -l")
}

// ---------- 11. Browser ----------

fn find_browser(key: Option<&str>) -> Result<&'static Browser, String> {
    if let Some(k) = key {
        return BROWSERS.iter().find(|b| b.key == k).ok_or_else(|| format!("I don't know the browser “{k}”."));
    }
    let out = script("js", LS_JS, &["browser-get"], 20)?;
    let id = out.split('\t').next().unwrap_or("");
    BROWSERS
        .iter()
        .find(|b| b.bundle.eq_ignore_ascii_case(id))
        .ok_or_else(|| format!("Your default browser ({id}) isn't one OSBox knows. Name the browser, for example “Safari”."))
}

fn browser_path(b: &Browser) -> Result<PathBuf, String> {
    mac::find_app(&b.name.to_lowercase()).filter(|p| app_name(p).eq_ignore_ascii_case(b.name)).ok_or_else(|| format!("{} isn't installed on this Mac.", b.name))
}

fn open_website(url: &str) -> Result<Outcome, String> {
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return Err("I can only open web addresses (http or https).".into());
    }
    mac::cmd("/usr/bin/open", &[url])?;
    done(format!("Opened {url} in your browser."), format!("open {url}"))
}

fn browser_downloads(key: Option<&str>) -> Result<Outcome, String> {
    let b = find_browser(key)?;
    let home = files::home();
    let support = home.join("Library/Application Support");
    let standard = home.join("Downloads");
    let (folder, asks): (Option<PathBuf>, bool) = match b.key {
        "safari" => {
            let container = home.join("Library/Containers/com.apple.Safari/Data/Library/Preferences/com.apple.Safari");
            let p = mac::read_default("com.apple.Safari", "DownloadsPath", false).or_else(|| mac::read_default(&container.to_string_lossy(), "DownloadsPath", false));
            let asks = mac::read_default(&container.to_string_lossy(), "AlwaysPromptForDownloadFolder", false).is_some_and(|v| v == "1");
            (p.map(|p| PathBuf::from(p.replacen('~', &home.to_string_lossy(), 1))), asks)
        }
        "firefox" => firefox_downloads(&support.join("Firefox/Profiles")),
        _ if !b.prefs.is_empty() => {
            let text = std::fs::read_to_string(support.join(b.prefs)).ok();
            let json: Option<Value> = text.and_then(|t| serde_json::from_str(&t).ok());
            let dir = json.as_ref().and_then(|j| j["download"]["default_directory"].as_str()).map(PathBuf::from);
            let asks = json.as_ref().and_then(|j| j["download"]["prompt_for_download"].as_bool()).unwrap_or(false);
            (dir, asks)
        }
        _ => (None, false),
    };
    let text = match &folder {
        Some(f) => format!("{} saves downloads to {}.", b.name, files::pretty(f)),
        None => format!("{} saves downloads to {} (its standard folder; I couldn't see a different choice in its settings).", b.name, files::pretty(&standard)),
    };
    let asks = if asks { format!("\n{} is set to ask where to save each download.", b.name) } else { String::new() };
    let dir = folder.clone().unwrap_or_else(|| standard.clone());
    let opened = dir.is_dir() && mac::windows_allowed() && mac::finder_folder().is_none_or(|f| f != dir) && mac::open_path(&dir, false).is_ok();
    done(format!("{text}{asks}\n{} To change the folder, look in {}'s Settings for “Downloads”.", if opened { "That folder is open in Finder." } else { "To see them, say “open downloads”." }, b.name), format!("read {} download preference", b.name))
}

fn firefox_downloads(profiles: &Path) -> (Option<PathBuf>, bool) {
    let Ok(entries) = std::fs::read_dir(profiles) else { return (None, false) };
    for e in entries.flatten() {
        if let Ok(text) = std::fs::read_to_string(e.path().join("prefs.js")) {
            let pref = |key: &str| {
                text.lines().find(|l| l.contains(&format!("\"{key}\""))).and_then(|l| l.rsplit_once(',').map(|(_, v)| v.trim().trim_end_matches(");").trim().trim_matches('"').to_string()))
            };
            let asks = pref("browser.download.useDownloadDir").is_some_and(|v| v == "false");
            let dir = match pref("browser.download.folderList").as_deref() {
                Some("0") => Some(files::home().join("Desktop")),
                Some("2") => pref("browser.download.dir").map(PathBuf::from),
                _ => None,
            };
            if dir.is_some() || asks {
                return (dir, asks);
            }
        }
    }
    (None, false)
}

/// Memory used by a browser's processes, in KB, and how many there are.
fn browser_memory(app: &Path, b: &Browser) -> (u64, usize) {
    let prefix = format!("{}/", app.display());
    let mut total = 0;
    let mut count = 0;
    for (rss, comm) in processes() {
        if comm.starts_with(&prefix) || (b.key == "safari" && comm.contains("com.apple.WebKit.WebContent")) {
            total += rss;
            count += 1;
        }
    }
    (total, count)
}

fn browser_slow_preview(key: Option<&str>, a: Action) -> Result<Outcome, String> {
    let b = find_browser(key)?;
    let app = browser_path(b)?;
    let (kb, count) = browser_memory(&app, b);
    if count == 0 || !is_running(&app) {
        return done(
            format!("{} isn't open right now. If it's slow as soon as you open it: close tabs you don't need, turn off extensions you don't use, and restart the Mac if it has been on for weeks.", b.name),
            "ps -axo rss,comm",
        );
    }
    let total_mem = mac::cmd("/usr/sbin/sysctl", &["-n", "hw.memsize"]).ok().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    let share = if total_mem > 0 { format!(" (your Mac has {} in total)", files::size(total_mem)) } else { String::new() };
    let heavy = total_mem > 0 && kb * 1024 > total_mem / 4;
    Ok(Outcome::Confirm {
        text: format!(
            "{} is using {} of memory across {count} processes{share}.{}\n\nApply quits {} and opens it again, which frees that memory. Save anything you're typing first. Tabs come back only if {} is set to reopen them.",
            b.name,
            files::size(kb * 1024),
            if heavy { " That's a lot: many open tabs or a heavy website are the usual cause." } else { "" },
            b.name,
            b.name
        ),
        act: Act::Apps(a),
    })
}

fn browser_restart(key: Option<&str>) -> Result<Outcome, String> {
    let b = find_browser(key)?;
    let app = browser_path(b)?;
    script("as", QUIT_APP, &[b.bundle], 30).map_err(|e| advice(e, b.name))?;
    let mut closed = false;
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(500));
        if !is_running(&app) {
            closed = true;
            break;
        }
    }
    if !closed {
        return Err(format!("{} didn't quit (it may be asking you about open tabs or downloads). Answer it, or say “force quit {}”.", b.name, b.key));
    }
    mac::open_path(&app, true)?;
    journal::record("browser", &format!("Restarted {}", b.name), Value::Null)?;
    done(format!("Restarted {}. It should feel faster now. If it gets slow again soon, a particular website or extension is the likely cause.", b.name), format!("quit {}; open -a {}", b.bundle, app.display()))
}

fn clear_history(key: Option<&str>) -> Result<Outcome, String> {
    let b = find_browser(key)?;
    let app = browser_path(b)?;
    let how = match b.key {
        "safari" => "In the menu bar choose History › Clear History…, pick “all history” and click Clear History. That also removes cookies and the cache.",
        "firefox" => "On the page that opened, under History click Clear History…, pick a time range and click Clear Now.",
        "arc" => "Press Command-Shift-Delete (or use the Arc menu › Clear Browsing Data…), pick a time range and click Clear Data.",
        _ => "On the page that opened, pick a time range, tick Browsing history (and Cookies or Cached images if you want), then click Delete data.",
    };
    if b.clear.is_empty() {
        mac::open_path(&app, true)?;
    } else {
        open_with_args(&app, &[b.clear])?;
    }
    done(format!("Opened {}. {how}\nBrowsers don't let other apps clear history for you, so this last click is yours.", b.name), format!("open {} {}", app.display(), b.clear))
}

fn private_window(key: Option<&str>) -> Result<Outcome, String> {
    let b = find_browser(key)?;
    let app = browser_path(b)?;
    let word = match b.key {
        "chrome" | "brave" | "vivaldi" => "Incognito",
        "edge" => "InPrivate",
        _ => "private",
    };
    if b.private.is_empty() {
        script("as", KEYSTROKE_PRIVATE, &[b.bundle], 30).map_err(|e| advice(e, b.name))?;
    } else {
        open_with_args(&app, b.private)?;
    }
    done(
        format!("Opened a {word} window in {}. It doesn't save history or cookies after you close it, but websites and your network can still see what you visit.", b.name),
        format!("{} {}", app.display(), b.private.join(" ")),
    )
}

// ---------- 21. Music and media playback ----------

/// Starts Spotify if it's open. A separate script, because AppleScript can't even
/// read a script that mentions Spotify's terms when Spotify isn't installed.
const SPOTIFY_START: &str = r#"tell application "Spotify"
	play
	delay 1
	if player state is playing then return "Spotify" & tab & (name of current track) & tab & (artist of current track)
	return ""
end tell"#;

const MUSIC_START: &str = r#"tell application "Music"
	if player state is not playing then
		try
			play
		end try
		delay 1
		if player state is not playing then
			try
				play playlist 1
			end try
			delay 1
		end if
	end if
	if player state is playing then
		try
			return "Music" & tab & (name of current track) & tab & (artist of current track)
		end try
		return "Music" & tab & tab
	end if
	set n to 0
	try
		set n to count of tracks of library playlist 1
	end try
	activate
	return "NOTHING" & tab & n
end tell"#;

fn media_key(key: MediaKey) -> Result<Outcome, String> {
    if key == MediaKey::Start {
        let spotify_open = processes().iter().any(|(_, c)| c.ends_with("/Spotify.app/Contents/MacOS/Spotify"));
        let from_spotify = if spotify_open { script("as", SPOTIFY_START, &[], 30).unwrap_or_default() } else { String::new() };
        let out = if from_spotify.is_empty() { script("as", MUSIC_START, &[], 40).map_err(|e| advice(e, "Music"))? } else { from_spotify };
        let f: Vec<&str> = out.split('\t').collect();
        if f[0] == "NOTHING" {
            let empty = f.get(1).is_some_and(|n| n.trim() == "0");
            return done(
                if empty { "I opened Music, but your library has no songs yet, so there's nothing to play. Pick something in Music (Apple Music or Radio in its sidebar) and press Play; after that, “play music” and “pause the music” work from here." } else { "I opened Music but it didn't start playing. Click a song or playlist there; after that, “play music” and “pause the music” work from here." },
                "Music: play (nothing started)",
            );
        }
        let track = match (f.get(1).copied().unwrap_or(""), f.get(2).copied().unwrap_or("")) {
            ("", _) => String::new(),
            (name, "") => format!(": “{name}”"),
            (name, artist) => format!(": “{name}” by {artist}"),
        };
        return done(format!("Playing in {}{track}. Say “pause the music”, “next song” or “what's playing”.", f[0]), "Music/Spotify: play");
    }
    let (code, text) = match key {
        MediaKey::PlayPause => ("16", "Pressed Play/Pause: whatever was playing paused (or what was paused resumed)."),
        MediaKey::Next => ("17", "Skipped to the next track."),
        MediaKey::Previous => ("18", "Went back to the previous track."),
        MediaKey::Start => unreachable!("handled above"),
    };
    script("js", MEDIA_JS, &[code], 15).map_err(|e| advice(e, "System Events"))?;
    done(format!("{text} This works for Music, Spotify, podcasts and most video players."), format!("media key NX_KEYTYPE {code}"))
}

fn now_playing() -> Result<Outcome, String> {
    let running = |suffix: &str| processes().iter().any(|(_, c)| c.ends_with(suffix));
    let mut sources = vec![];
    if running("/Music.app/Contents/MacOS/Music") {
        sources.push(("Music", MUSIC_NOW));
    }
    if running("/Spotify.app/Contents/MacOS/Spotify") {
        sources.push(("Spotify", SPOTIFY_NOW));
    }
    if sources.is_empty() {
        return done("Neither Music nor Spotify is open, so nothing is playing there. (Music in a web browser can't be read.)", "ps: Music/Spotify not running");
    }
    for (app, src) in sources {
        let out = script("as", src, &[], 20).map_err(|e| advice(e, app))?;
        let f: Vec<&str> = out.split('\t').collect();
        if f.len() >= 3 && f[0] != "stopped" {
            let paused = if f[0] == "paused" { " (paused)" } else { "" };
            let album = f.get(3).filter(|a| !a.is_empty()).map(|a| format!(", from “{a}”")).unwrap_or_default();
            return done(format!("{app} is playing “{}” by {}{album}{paused}.", f[1], f[2]), format!("{app}: current track"));
        }
    }
    done("Nothing is playing in Music or Spotify right now.", "player state stopped")
}

fn play_playlist(name: &str) -> Result<Outcome, String> {
    let out = script("as", MUSIC_PLAYLIST, &[name], 60).map_err(|e| advice(e, "Music"))?;
    if out.is_empty() {
        return Err(format!("I couldn't find a playlist called “{name}” in the Music app."));
    }
    done(format!("Playing your “{out}” playlist in Music. Say “pause the music” to stop."), "Music: play user playlist")
}

// ---------- 22. Personal apps ----------

/// Starts the alert and returns a unique marker carried in its arguments. Undo
/// stops it with `pkill -f <marker>`, so a reused process number can't hit
/// another program.
fn spawn_alert(delay: u64, title: &str, text: &str) -> Result<String, String> {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let mark = format!("osbox-alert-{}-{nanos}", std::process::id());
    let child = Command::new("/usr/bin/osascript")
        .args(["-e", ALERT_AS, "--", &delay.to_string(), title, text, &mark])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("Couldn't start the timer: {e}"))?;
    std::thread::spawn(move || {
        let mut child = child;
        let _ = child.wait();
    });
    Ok(mark)
}

fn stop_alert(mark: &str) -> Vec<String> {
    vec!["/usr/bin/pkill".into(), "-f".into(), "--".into(), mark.into()]
}

fn timer(secs: u64, label: &str) -> Result<Outcome, String> {
    if secs > 24 * 3600 {
        return Err("Timers can be up to 24 hours. For later than that, say “remind me …” to use Reminders.".into());
    }
    let mark = spawn_alert(secs, "OSBox timer", &format!("{label}: {} is up.", duration_text(secs)))?;
    let end = format_time(now() + secs as i64);
    journal::record("timer", &format!("Set a {} timer", duration_text(secs)), undo_cmds(&[stop_alert(&mark)], "The timer is cancelled."))?;
    done(
        format!("Timer set for {} (rings {end}). You'll get a notification and a sound. Say “undo” to cancel it. It doesn't survive logging out or restarting.", duration_text(secs)),
        format!("osascript delay {secs} ({mark})"),
    )
}

fn alert_at(when: When, label: &str) -> Result<Outcome, String> {
    let at = resolve(&when, (9, 0), now());
    let secs = at - now();
    if secs <= 0 {
        return Err("That time has already passed.".into());
    }
    if secs > 7 * 24 * 3600 {
        return Err("That's more than a week away. Say “remind me …” instead: Reminders keeps it even if the Mac restarts.".into());
    }
    let mark = spawn_alert(secs as u64, "OSBox alert", label)?;
    journal::record("alert", &format!("Alert {} : {label}", format_time(at)), undo_cmds(&[stop_alert(&mark)], "The alert is cancelled."))?;
    done(
        format!("I'll alert you {} with “{label}”. Say “undo” to cancel. Keep the Mac on and logged in; for something important, say “remind me …” to use Reminders instead.", format_time(at)),
        format!("osascript delay {secs} ({mark})"),
    )
}

/// Whether OSBox may already use the calendar or reminders (asking is left to the
/// OSBox app, which shows macOS's Allow prompt).
pub fn request_access(reminders: bool) -> bool {
    cal(&[if reminders { "access-reminders" } else { "access-events" }]).is_ok_and(|o| o == "OK")
}

// The OSBox app recognises these and asks macOS for access itself (the Allow prompt).
pub const CAL_DENIED: &str = "OSBox needs your permission to use your calendar. If macOS doesn't ask, turn on OSBox in System Settings › Privacy & Security › Calendars, then ask again.";
pub const REM_DENIED: &str = "OSBox needs your permission to use Reminders. If macOS doesn't ask, turn on OSBox in System Settings › Privacy & Security › Reminders, then ask again.";

fn agenda(day: Day) -> Result<Outcome, String> {
    // Any day the person named: its last minute, counted in days from today.
    let offset = match day {
        Day::Today | Day::In(_) => 0,
        Day::Tomorrow => 1,
        other => ((resolve(&When { day: Some(other), time: Some((23, 59)), end: None }, (23, 59), now()) - start_of_day(0)) / 86400).max(0),
    };
    let (from, to) = (start_of_day(offset), start_of_day(offset + 1));
    let out = cal(&["events", &from.to_string(), &to.to_string()])?;
    if out == "DENIED" {
        return Err(CAL_DENIED.into());
    }
    const NAMES: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
    let named = format!("on {}", NAMES[local_tm(from + 3600).tm_wday.clamp(0, 6) as usize]);
    let word = match offset {
        0 => "today",
        1 => "tomorrow",
        _ => named.as_str(),
    };
    let mut events: Vec<(f64, String)> = out
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            let start = f.first()?.parse::<f64>().ok()?;
            let end = f.get(1)?.parse::<f64>().ok()?;
            let all_day = f.get(2) == Some(&"1");
            let title = f.get(3).filter(|t| !t.is_empty()).copied().unwrap_or("(no title)");
            let place = f.get(5).filter(|t| !t.is_empty()).map(|p| format!(" — {p}")).unwrap_or_default();
            let time = if all_day {
                "all day".to_string()
            } else {
                let (a, b) = (local_tm(start as i64), local_tm(end as i64));
                format!("{}–{}", clock(a.tm_hour as u8, a.tm_min as u8), clock(b.tm_hour as u8, b.tm_min as u8))
            };
            Some((if all_day { 0.0 } else { start }, format!("  {time}  {title}{place}")))
        })
        .collect();
    events.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    if events.is_empty() {
        return done(format!("Nothing on your calendar {word}."), "EventKit eventsMatchingPredicate");
    }
    super::work::event_items(from, to);
    done(
        format!("{} on your calendar {word}:\n{}", if events.len() == 1 { "1 event".to_string() } else { format!("{} events", events.len()) }, events.into_iter().map(|e| e.1).collect::<Vec<_>>().join("\n")),
        "EventKit eventsMatchingPredicate",
    )
}

fn add_event(title: &str, when: When) -> Result<Outcome, String> {
    let start = resolve(&when, (9, 0), now());
    let length = event_length(&when);
    let end = start + length;
    let out = cal(&["add-event", title, &start.to_string(), &end.to_string(), "0"])?;
    match out.as_str() {
        "DENIED" => return Err(CAL_DENIED.into()),
        "NOCAL" => return Err("You don't have a calendar to add events to. Open the Calendar app once to set one up.".into()),
        o if o.starts_with("ERR") => return Err(format!("Calendar didn't save it: {}", o.trim_start_matches("ERR "))),
        _ => {}
    }
    let f: Vec<&str> = out.split('\t').collect();
    let id = f.get(1).copied().unwrap_or("");
    let cal = f.get(2).copied().unwrap_or("your calendar");
    let undo = if id.is_empty() { Value::Null } else { undo_cmds(&[cal_step(&["remove-event", id])], "The event is removed from your calendar.") };
    journal::record("calendar", &format!("Added “{title}” to {cal}, {}", format_time(start)), undo)?;
    done(format!("Added “{title}” to your {cal} calendar for {}. Say “undo” to remove it.", event_span(start, &when)), format!("EventKit saveEvent ({id})"))
}

/// An event's length in seconds: to its end time ("12-1"), else one hour.
fn event_length(when: &When) -> i64 {
    match (when.time, when.end) {
        (Some((h, m)), Some((eh, em))) => match ((eh as i64 * 60 + em as i64) - (h as i64 * 60 + m as i64)).rem_euclid(24 * 60) {
            0 => 3600,
            minutes => minutes * 60,
        },
        _ => 3600,
    }
}

/// "tomorrow, 12:00 pm to 1:00 pm" when an end was given, else "tomorrow at
/// 7:00 pm (1 hour)".
fn event_span(start: i64, when: &When) -> String {
    let at = format_time(start);
    if when.end.is_none() || when.time.is_none() {
        return format!("{at} (1 hour)");
    }
    let end = local_tm(start + event_length(when));
    let day = at.rsplit_once(" at ").map_or(at.as_str(), |(day, _)| day);
    format!("{day}, {} to {}", clock(local_tm(start).tm_hour as u8, local_tm(start).tm_min as u8), clock(end.tm_hour as u8, end.tm_min as u8))
}

fn add_reminder(text: &str, when: Option<When>) -> Result<Outcome, String> {
    let due = when.map(|w| resolve(&w, (9, 0), now()));
    let due_arg = due.map(|d| d.to_string()).unwrap_or_default();
    let out = cal(&["add-reminder", text, &due_arg])?;
    match out.as_str() {
        "DENIED" => return Err(REM_DENIED.into()),
        "NOCAL" => return Err("You don't have a Reminders list yet. Open the Reminders app once to set one up.".into()),
        o if o.starts_with("ERR") => return Err(format!("Reminders didn't save it: {}", o.trim_start_matches("ERR "))),
        _ => {}
    }
    let f: Vec<&str> = out.split('\t').collect();
    let id = f.get(1).copied().unwrap_or("");
    let list = f.get(2).copied().unwrap_or("Reminders");
    let when_text = due.map(|d| format!(", {}", format_time(d))).unwrap_or_default();
    let undo = if id.is_empty() { Value::Null } else { undo_cmds(&[cal_step(&["remove-reminder", id])], "The reminder is removed.") };
    journal::record("reminder", &format!("Added reminder “{text}”{when_text}"), undo)?;
    let alert = if due.is_some() { " You'll get an alert then, on this Mac and your other Apple devices." } else { "" };
    done(format!("Added “{text}” to your {list} list{when_text}.{alert} Say “undo” to remove it."), format!("EventKit saveReminder ({id})"))
}

fn show_reminders() -> Result<Outcome, String> {
    let out = cal(&["reminders"])?;
    if out == "DENIED" {
        return Err(REM_DENIED.into());
    }
    if out == "TIMEOUT" {
        return Err("Reminders took too long to answer. Try again in a moment.".into());
    }
    let mut items: Vec<(f64, String)> = out
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            let title = f.get(1).filter(|t| !t.is_empty())?;
            let due = f.first().and_then(|d| d.parse::<f64>().ok());
            let when = due.map(|d| format!(" — {}", format_time(d as i64))).unwrap_or_default();
            let overdue = due.is_some_and(|d| (d as i64) < now()).then_some(" (overdue)").unwrap_or("");
            super::item(title, &format!("{}{overdue}", due.map(|d| format_time(d as i64)).unwrap_or_else(|| "no due date".into())), "path:/System/Applications/Reminders.app", Some(("Done", &format!("ask:mark {title} as done"))));
            Some((due.unwrap_or(f64::MAX), format!("  • {title}{when}{overdue}")))
        })
        .collect();
    if items.is_empty() {
        return done("You have no open reminders.", "EventKit incomplete reminders");
    }
    items.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let total = items.len();
    let shown: Vec<String> = items.into_iter().take(30).map(|i| i.1).collect();
    done(format!("You have {total} open reminder{}:\n{}", if total == 1 { "" } else { "s" }, shown.join("\n")), "EventKit incomplete reminders")
}

fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn new_note(text: &str) -> Result<Outcome, String> {
    let body: String = text.lines().map(|l| format!("<div>{}</div>", html_escape(l))).collect();
    let id = script("as", NOTE_NEW, &[&body], 60).map_err(|e| advice(e, "Notes"))?;
    let title: String = text.lines().next().unwrap_or("").chars().take(60).collect();
    let undo = if id.is_empty() { Value::Null } else { undo_cmds(&[as_step(NOTE_DELETE, &[&id])], "The note is moved to Recently Deleted in Notes.") };
    // Notes often hold private details; the journal records only that one was made.
    let _ = &title;
    journal::record("note", "Made a note", undo)?;
    done(format!("Saved a new note in Notes: “{title}”. Say “undo” to delete it."), format!("Notes: make new note ({id})"))
}

/// Shows the best match in Notes (skipping Recently Deleted).
const NOTE_SHOW: &str = r#"on run argv
	set q to item 1 of argv
	tell application "Notes"
		set hits to (every note whose name contains q)
		if (count of hits) is 0 then set hits to (every note whose plaintext contains q)
		repeat with h in hits
			if (name of container of h) is not "Recently Deleted" then
				show h
				activate
				return "ok"
			end if
		end repeat
	end tell
	return ""
end run"#;

fn find_note(q: &str) -> Result<Outcome, String> {
    let out = script("as", NOTE_FIND, &[q], 90).map_err(|e| advice(e, "Notes"))?;
    let hits: Vec<String> = out
        .split('\u{1e}')
        .filter_map(|rec| {
            let f: Vec<&str> = rec.split('\u{1f}').collect();
            let name = f.first().map(|s| s.trim()).filter(|s| !s.is_empty())?;
            let folder = f.get(1).copied().unwrap_or("");
            if folder == "Recently Deleted" {
                return None;
            }
            let snippet: String = f.get(2).copied().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ").chars().take(100).collect();
            Some(format!("  • {name} (in {folder})\n    {snippet}"))
        })
        .collect();
    if hits.is_empty() {
        return done(format!("No note mentions “{q}”."), "Notes: notes whose name or text contains");
    }
    let shown = mac::windows_allowed() && script("as", NOTE_SHOW, &[q], 30).is_ok_and(|o| o == "ok");
    done(
        format!("Notes about “{q}”:\n{}\n{}", hits.join("\n"), if shown { "The first one is open in Notes." } else { "Open the Notes app to see them in full." }),
        "Notes: notes whose name or text contains",
    )
}

pub const CONTACTS_DENIED: &str = "OSBox needs your permission to use your contacts. If macOS doesn't ask, turn on OSBox in System Settings › Privacy & Security › Contacts, then ask again.";

/// Contacts matching a name: (name, phones, emails).
pub(super) fn lookup_contacts(name: &str) -> Result<Vec<(String, Vec<(String, String)>, Vec<(String, String)>)>, String> {
    let out = match pim_helper() { Some(_) => cal(&["contact", name]), None => script("js", CONTACTS_JS, &[name], 120) }?;
    if out == "DENIED" {
        return Err(CONTACTS_DENIED.into());
    }
    let mut people: Vec<(String, Vec<(String, String)>, Vec<(String, String)>)> = vec![];
    for line in out.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        match (f.first().copied(), people.last_mut()) {
            (Some("N"), _) => people.push((f.get(1).copied().unwrap_or("").to_string(), vec![], vec![])),
            (Some("P"), Some(p)) => p.1.push((f.get(1).copied().unwrap_or("").to_string(), f.get(2).copied().unwrap_or("").to_string())),
            (Some("E"), Some(p)) => p.2.push((f.get(1).copied().unwrap_or("").to_string(), f.get(2).copied().unwrap_or("").to_string())),
            _ => {}
        }
    }
    Ok(people)
}

fn find_contact(name: &str) -> Result<Outcome, String> {
    let people = lookup_contacts(name)?;
    if people.is_empty() {
        return done(format!("No contact matches “{name}”."), "Contacts: predicateForContactsMatchingName");
    }
    let mut text = String::new();
    for (n, phones, emails) in &people {
        // Rows: click a number to call it (Text as the second button), an address to write.
        for (label, v) in phones {
            super::item(v, &format!("{n} · {}", if label.is_empty() { "phone" } else { label }), &format!("ask:call {v}"), Some(("Text", &format!("ask:message {v}"))));
        }
        for (label, v) in emails {
            super::item(v, &format!("{n} · {}", if label.is_empty() { "email" } else { label }), &format!("ask:send an email to {v}"), None);
        }
        text.push_str(&format!("{n}\n"));
        for (label, v) in phones {
            text.push_str(&format!("  phone{}: {v}\n", if label.is_empty() { String::new() } else { format!(" ({label})") }));
        }
        for (label, v) in emails {
            text.push_str(&format!("  email{}: {v}\n", if label.is_empty() { String::new() } else { format!(" ({label})") }));
        }
        if phones.is_empty() && emails.is_empty() {
            text.push_str("  no phone number or email saved\n");
        }
    }
    done(text.trim_end().to_string(), "Contacts: predicateForContactsMatchingName")
}

fn unread_mail() -> Result<Outcome, String> {
    let out = script("as", MAIL_UNREAD, &[], 60).map_err(|e| advice(e, "Mail"))?;
    let n: u64 = out.trim().parse().map_err(|_| format!("Mail answered “{out}”."))?;
    done(
        match n {
            0 => "No unread email in your Mail inbox.".to_string(),
            1 => "You have 1 unread email in Mail.".to_string(),
            _ => format!("You have {n} unread emails in Mail."),
        } + " (This counts the Mail app's inbox; webmail like Gmail in a browser isn't included unless it's added to Mail.)",
        "Mail: unread count of inbox",
    )
}

/// The file to attach: a typed path, a file name found nearby, or the Finder selection.
fn resolve_file(file: Option<&str>, ctx: &Context) -> Result<PathBuf, String> {
    if let Some(f) = file {
        let p = if let Some(rest) = f.strip_prefix("~/") { files::home().join(rest) } else { PathBuf::from(f) };
        if p.is_absolute() {
            return p.is_file().then_some(p.clone()).ok_or_else(|| format!("I couldn't find the file {}.", files::pretty(&p)));
        }
        let home = files::home();
        let mut places: Vec<PathBuf> = ctx.cwd.iter().cloned().collect();
        places.extend(["Desktop", "Downloads", "Documents"].iter().map(|d| home.join(d)));
        return places
            .iter()
            .map(|d| d.join(f))
            .find(|p| p.is_file())
            .ok_or_else(|| format!("I couldn't find “{f}” in your working folder, Desktop, Downloads or Documents. Select it in Finder and say “email this file to …”."));
    }
    let sel = script("as", FINDER_SELECTION, &[], 30).map_err(|e| advice(e, "Finder"))?;
    if sel.is_empty() {
        return Err("Select the file in Finder first, then ask again (or type its name, like “email report.pdf to Sarah”).".into());
    }
    let p = PathBuf::from(sel.trim_end_matches('/'));
    if p.is_dir() {
        return Err("The selected item is a folder. Select a file, or compress the folder first (right-click › Compress).".into());
    }
    Ok(p)
}

/// "Sarah" → her email from Contacts; an address stays as it is.
fn resolve_recipient(to: Option<&str>) -> Result<(String, String), String> {
    let Some(to) = to.map(str::trim).filter(|t| !t.is_empty()) else { return Ok((String::new(), "no one yet (you can type it in Mail)".into())) };
    if to.contains('@') {
        let addr = to.trim_matches(|c| c == '<' || c == '>').to_string();
        return Ok((addr.clone(), addr));
    }
    let people = lookup_contacts(to)?;
    match people.iter().find(|p| !p.2.is_empty()) {
        Some((name, _, emails)) => Ok((emails[0].1.clone(), format!("{name} <{}>", emails[0].1))),
        None => Ok((String::new(), format!("{to} (no email found in Contacts; type it in Mail)"))),
    }
}

fn email_preview(file: Option<&str>, to: Option<&str>, ctx: &Context) -> Result<Outcome, String> {
    let path = resolve_file(file, ctx)?;
    let (addr, shown) = resolve_recipient(to)?;
    let size = std::fs::metadata(&path).map(|m| files::size(m.len())).unwrap_or_default();
    let big = std::fs::metadata(&path).map(|m| m.len() > 20_000_000).unwrap_or(false);
    Ok(Outcome::Confirm {
        text: format!(
            "Create an email in Mail to {shown} with {} ({size}) attached?\nOSBox only writes the draft: you check it and press Send yourself.{}",
            // The full path (after following links), so it's clear which file is attached.
            std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone()).display(),
            if big { "\nThis file is large; many mail servers refuse attachments over 20 MB (Mail may offer Mail Drop)." } else { "" }
        ),
        act: Act::Apps(Action::EmailFile { file: Some(path.to_string_lossy().into_owned()), to: (!addr.is_empty()).then_some(addr).or(to.map(str::to_string)) }),
    })
}

fn email_file(file: Option<&str>, to: Option<&str>, ctx: &Context) -> Result<Outcome, String> {
    let path = resolve_file(file, ctx)?;
    let (addr, shown) = resolve_recipient(to)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    script("as", MAIL_DRAFT, &[&path.to_string_lossy(), &addr, &name], 60).map_err(|e| advice(e, "Mail"))?;
    journal::record("mail", &format!("Made a Mail draft to {shown} with {name}"), Value::Null)?;
    done(format!("Made an email to {shown} with {name} attached. It's open in Mail: check it and press Send. Nothing was sent."), "Mail: make new outgoing message with attachment")
}

// ---------- 26. Automation and schedules ----------

const LABEL_PREFIX: &str = "com.osbox.auto.";

fn agents_dir() -> PathBuf {
    files::home().join("Library/LaunchAgents")
}

fn osbox_dir() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| files::home().join("Library/Application Support")).join("osbox")
}

fn registry_path() -> PathBuf {
    osbox_dir().join("automations.json")
}

fn load_registry() -> Vec<Value> {
    std::fs::read_to_string(registry_path()).ok().and_then(|t| serde_json::from_str::<Vec<Value>>(&t).ok()).unwrap_or_default()
}

fn save_registry(entries: &[Value]) -> Result<(), String> {
    std::fs::create_dir_all(osbox_dir()).map_err(|e| e.to_string())?;
    std::fs::write(registry_path(), serde_json::to_string_pretty(entries).unwrap_or_default()).map_err(|e| e.to_string())
}

fn uid() -> u32 {
    // SAFETY: getuid has no preconditions.
    unsafe { libc::getuid() }
}

pub fn describe_task(task: &Task) -> String {
    match task {
        Task::EmptyTrash => "empty the Trash".into(),
        Task::DarkMode(true) => "turn dark mode on".into(),
        Task::DarkMode(false) => "turn dark mode off (light mode)".into(),
        Task::OpenApp(a) => format!("open {a}"),
        Task::OpenWebsite(u) => format!("open {}", u.trim_start_matches("https://")),
        Task::Shortcut(s) => format!("run the “{s}” shortcut"),
        Task::Notify(t) => format!("remind you: “{t}”"),
    }
}

pub fn describe_repeat(r: Repeat) -> String {
    match r {
        Repeat::Daily(h, m) => format!("every day at {}", clock(h, m)),
        Repeat::Weekdays(h, m) => format!("every weekday (Monday to Friday) at {}", clock(h, m)),
        Repeat::Weekly(d, h, m) => format!("every {} at {}", capitalize(WEEKDAYS[d as usize % 7]), clock(h, m)),
        Repeat::Monthly(d, h, m) => format!("on day {d} of every month at {}", clock(h, m)),
        Repeat::Hourly => "every hour".into(),
        Repeat::AtLogin => "each time you log in".into(),
        Repeat::OnMount => "each time a drive or disk is connected".into(),
    }
}

/// The fixed command a task runs.
fn task_args(task: &Task) -> Result<Vec<String>, String> {
    let osa = |s: &str| vec!["/usr/bin/osascript".to_string(), "-e".into(), s.to_string()];
    Ok(match task {
        Task::EmptyTrash => osa("tell application \"Finder\" to empty trash"),
        Task::DarkMode(on) => osa(&format!("tell application \"System Events\" to tell appearance preferences to set dark mode to {on}")),
        Task::OpenApp(name) => vec!["/usr/bin/open".into(), "-a".into(), need_app(name)?.to_string_lossy().into_owned()],
        Task::OpenWebsite(url) => vec!["/usr/bin/open".into(), url.clone()],
        Task::Shortcut(name) => vec!["/usr/bin/shortcuts".into(), "run".into(), find_shortcut(name)?],
        Task::Notify(text) => {
            let mut v = osa(NOTIFY_AS);
            v.extend(["--".into(), text.clone()]);
            v
        }
    })
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// launchd property list for a user agent (no shell: ProgramArguments is an array).
pub fn plist_xml(label: &str, args: &[String], repeat: Repeat) -> String {
    let mut x = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n");
    x.push_str(&format!("\t<key>Label</key>\n\t<string>{}</string>\n\t<key>ProgramArguments</key>\n\t<array>\n", xml_escape(label)));
    for a in args {
        x.push_str(&format!("\t\t<string>{}</string>\n", xml_escape(a)));
    }
    x.push_str("\t</array>\n");
    let cal = |pairs: &[(&str, u8)]| pairs.iter().map(|(k, v)| format!("<key>{k}</key><integer>{v}</integer>")).collect::<String>();
    match repeat {
        Repeat::Daily(h, m) => x.push_str(&format!("\t<key>StartCalendarInterval</key>\n\t<dict>{}</dict>\n", cal(&[("Hour", h), ("Minute", m)]))),
        Repeat::Weekly(d, h, m) => x.push_str(&format!("\t<key>StartCalendarInterval</key>\n\t<dict>{}</dict>\n", cal(&[("Weekday", d), ("Hour", h), ("Minute", m)]))),
        Repeat::Monthly(d, h, m) => x.push_str(&format!("\t<key>StartCalendarInterval</key>\n\t<dict>{}</dict>\n", cal(&[("Day", d), ("Hour", h), ("Minute", m)]))),
        Repeat::Weekdays(h, m) => {
            x.push_str("\t<key>StartCalendarInterval</key>\n\t<array>\n");
            for d in 1..=5 {
                x.push_str(&format!("\t\t<dict>{}</dict>\n", cal(&[("Weekday", d), ("Hour", h), ("Minute", m)])));
            }
            x.push_str("\t</array>\n");
        }
        Repeat::Hourly => x.push_str("\t<key>StartInterval</key>\n\t<integer>3600</integer>\n"),
        Repeat::AtLogin => x.push_str("\t<key>RunAtLoad</key>\n\t<true/>\n"),
        Repeat::OnMount => x.push_str("\t<key>StartOnMount</key>\n\t<true/>\n"),
    }
    x.push_str("</dict>\n</plist>\n");
    x
}

fn slug(text: &str) -> String {
    let s: String = text.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let s = s.split('-').filter(|p| !p.is_empty()).take(5).collect::<Vec<_>>().join("-");
    if s.is_empty() { "job".into() } else { s }
}

fn schedule_preview(task: &Task, repeat: Repeat) -> Result<String, String> {
    task_args(task)?;
    let mut text = format!(
        "{}, OSBox will {}.\nIt's saved as a background job in ~/Library/LaunchAgents, so it runs even when OSBox is closed (as long as you're logged in).",
        capitalize(&describe_repeat(repeat)),
        describe_task(task)
    );
    match task {
        Task::EmptyTrash => text.push_str("\nEmptying the Trash permanently deletes what's in it at that moment."),
        Task::DarkMode(_) => {}
        _ => {}
    }
    if matches!(task, Task::EmptyTrash | Task::DarkMode(_)) {
        text.push_str("\nThe first time it runs, macOS may ask whether “osascript” can control Finder or System Events: choose Allow.");
    }
    if repeat == Repeat::AtLogin {
        text.push_str("\nIt also runs once right away when it's set up.");
    }
    if repeat == Repeat::OnMount {
        text.push_str("\nmacOS starts it whenever any disk is mounted, including disk images you open.");
    }
    text.push_str("\nTo remove it later, say “what have I scheduled” or “stop the … job”.");
    Ok(text)
}

fn schedule(task: &Task, repeat: Repeat) -> Result<Outcome, String> {
    let args = task_args(task)?;
    let description = format!("{} {}", capitalize(&describe_task(task)), describe_repeat(repeat));
    let label = format!("{LABEL_PREFIX}{}-{}", slug(&describe_task(task)), now());
    let dir = agents_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Couldn't create {}: {e}", files::pretty(&dir)))?;
    let plist = dir.join(format!("{label}.plist"));
    std::fs::write(&plist, plist_xml(&label, &args, repeat)).map_err(|e| format!("Couldn't save the job: {e}"))?;
    let plist_s = plist.to_string_lossy().to_string();
    if let Err(e) = mac::cmd("/usr/bin/plutil", &["-lint", &plist_s]) {
        let _ = std::fs::remove_file(&plist);
        return Err(format!("The job file was not valid, so nothing was set up: {e}"));
    }
    let domain = format!("gui/{}", uid());
    if let Err(e) = mac::cmd("/bin/launchctl", &["bootstrap", &domain, &plist_s]) {
        let _ = std::fs::remove_file(&plist);
        return Err(format!("macOS didn't accept the job, so nothing was set up: {e}"));
    }
    let loaded = mac::cmd("/bin/launchctl", &["print", &format!("{domain}/{label}")]).is_ok();
    let mut reg = load_registry();
    reg.push(json!({"label": label, "text": description, "plist": plist_s, "created": now()}));
    save_registry(&reg)?;
    let undo = undo_cmds(
        &[vec!["/bin/rm".into(), "-f".into(), plist_s.clone()], vec!["/bin/launchctl".into(), "bootout".into(), format!("{domain}/{label}")]],
        "The scheduled job is removed.",
    );
    journal::record("schedule", &format!("Scheduled: {description}"), undo)?;
    done(
        format!("Done: {description}.{}\nSay “what have I scheduled” to see your jobs, or “undo” to remove this one.", if loaded { "" } else { " (macOS accepted it but hasn't listed it yet; it will load at next login.)" }),
        format!("wrote {plist_s}; launchctl bootstrap {domain}"),
    )
}

/// OSBox jobs that still exist: (label, description, plist path, loaded).
fn automations() -> Vec<(String, String, PathBuf)> {
    let reg = load_registry();
    let mut out: Vec<(String, String, PathBuf)> = vec![];
    if let Ok(entries) = std::fs::read_dir(agents_dir()) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if let Some(label) = Some(name.as_str()).filter(|n| n.starts_with(LABEL_PREFIX)).and_then(|n| n.strip_suffix(".plist")) {
                let text = reg.iter().find(|r| r["label"] == label).and_then(|r| r["text"].as_str()).unwrap_or(label).to_string();
                out.push((label.to_string(), text, e.path()));
            }
        }
    }
    out.sort();
    out
}

fn list_automations() -> Result<Outcome, String> {
    let jobs = automations();
    if jobs.is_empty() {
        return done("You have no OSBox automations. Try “empty trash every Sunday” or “dark mode at 8pm every day”.", "ls ~/Library/LaunchAgents/com.osbox.auto.*");
    }
    let domain = format!("gui/{}", uid());
    let lines: Vec<String> = jobs
        .iter()
        .map(|(label, text, _)| {
            let on = mac::cmd("/bin/launchctl", &["print", &format!("{domain}/{label}")]).is_ok();
            format!("  • {text}{}", if on { "" } else { " (not running; it loads at next login)" })
        })
        .collect();
    done(format!("Your OSBox automations:\n{}\nTo remove one, say “stop the … job” with a word from its description.", lines.join("\n")), "ls ~/Library/LaunchAgents/com.osbox.auto.*; launchctl print")
}

/// Index of the job whose description best matches the words in `query`.
pub fn best_match(query: &str, descriptions: &[String]) -> Result<usize, String> {
    let words: Vec<String> = query.to_lowercase().split_whitespace().map(|w| w.trim_end_matches('s').to_string()).filter(|w| w.len() > 1).collect();
    if descriptions.len() == 1 && words.is_empty() {
        return Ok(0);
    }
    let scores: Vec<usize> = descriptions
        .iter()
        .map(|d| {
            let d = d.to_lowercase();
            words.iter().filter(|w| d.contains(w.as_str())).count()
        })
        .collect();
    let best = scores.iter().copied().max().unwrap_or(0);
    let winners: Vec<usize> = scores.iter().enumerate().filter(|(_, s)| **s == best && best > 0).map(|(i, _)| i).collect();
    match winners.as_slice() {
        [one] => Ok(*one),
        _ => Err(format!(
            "Which one? Your automations:\n{}\nSay “stop the … job” with a word from the one you mean.",
            descriptions.iter().map(|d| format!("  • {d}")).collect::<Vec<_>>().join("\n")
        )),
    }
}

fn remove_automation(query: &str) -> Result<Outcome, String> {
    let jobs = automations();
    if jobs.is_empty() {
        return done("You have no OSBox automations to remove. (OSBox only removes jobs it created.)", "ls ~/Library/LaunchAgents/com.osbox.auto.*");
    }
    let texts: Vec<String> = jobs.iter().map(|j| j.1.clone()).collect();
    let i = best_match(query, &texts)?;
    let (label, text, plist) = &jobs[i];
    let domain = format!("gui/{}", uid());
    let _ = mac::cmd("/bin/launchctl", &["bootout", &format!("{domain}/{label}")]);
    let backup_dir = osbox_dir().join("removed-automations");
    std::fs::create_dir_all(&backup_dir).map_err(|e| e.to_string())?;
    let backup = backup_dir.join(plist.file_name().unwrap_or_default());
    std::fs::rename(plist, &backup).or_else(|_| std::fs::copy(plist, &backup).and_then(|_| std::fs::remove_file(plist))).map_err(|e| format!("Couldn't remove the job file: {e}"))?;
    let plist_s = plist.to_string_lossy().to_string();
    let undo = undo_cmds(
        &[vec!["/bin/mv".into(), backup.to_string_lossy().into_owned(), plist_s.clone()], vec!["/bin/launchctl".into(), "bootstrap".into(), domain.clone(), plist_s.clone()]],
        "The automation is back.",
    );
    journal::record("schedule", &format!("Removed automation: {text}"), undo)?;
    done(format!("Stopped and removed: {text}. Say “undo” to bring it back."), format!("launchctl bootout {domain}/{label}; moved {plist_s} to {}", backup.display()))
}

fn shortcuts() -> Result<Vec<String>, String> {
    let out = mac::cmd("/usr/bin/shortcuts", &["list"]).map_err(|e| format!("I couldn't read your Shortcuts: {e}"))?;
    Ok(out.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect())
}

fn find_shortcut(name: &str) -> Result<String, String> {
    let all = shortcuts()?;
    let want = name.to_lowercase();
    if let Some(s) = all.iter().find(|s| s.to_lowercase() == want) {
        return Ok(s.clone());
    }
    let close: Vec<&String> = all.iter().filter(|s| s.to_lowercase().contains(&want) || want.contains(&s.to_lowercase())).collect();
    match close.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(format!("You don't have a shortcut called “{name}”. Say “what shortcuts do I have” to see them.")),
        many => Err(format!("Several shortcuts match “{name}”: {}. Say the full name.", many.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "))),
    }
}

fn run_shortcut(name: &str) -> Result<Outcome, String> {
    // After Apply the name is the exact one shown in the preview.
    let real = shortcuts()?.into_iter().find(|s| s == name).ok_or_else(|| format!("The Shortcut “{name}” isn't there any more. Nothing was run."))?;
    let out = process::run(Command::new("/usr/bin/shortcuts").args(["run", &real]).env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin"), Duration::from_secs(300), 1 << 16)?;
    if out.code.is_none() {
        return Err(format!("The “{real}” shortcut ran for 5 minutes without finishing, so I stopped waiting."));
    }
    if out.code != Some(0) {
        return Err(format!("The “{real}” shortcut stopped with an error: {}", out.stderr.trim()));
    }
    journal::record("shortcut", &format!("Ran the “{real}” shortcut"), Value::Null)?;
    done(format!("Ran your “{real}” shortcut."), format!("shortcuts run {real}"))
}

fn list_shortcuts() -> Result<Outcome, String> {
    let all = shortcuts()?;
    if all.is_empty() {
        return done("You don't have any shortcuts yet. Open the Shortcuts app to make one, then say “run my … shortcut”.", "shortcuts list");
    }
    done(format!("Your shortcuts ({}):\n{}\nSay “run my … shortcut” to run one.", all.len(), all.iter().map(|s| format!("  • {s}")).collect::<Vec<_>>().join("\n")), "shortcuts list")
}

// ---------- Tests ----------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::router::normalize;

    fn rt(s: &str) -> Option<Action> {
        route(&normalize(s))
    }
    fn tk(s: &str) -> Vec<String> {
        toks(s)
    }

    #[test]
    fn native_apps_and_explicit_websites_are_distinct() {
        for name in ["whatsapp", "chatgpt"] {
            assert!(mac::known_native_app(name));
            assert_eq!(rt(&format!("open {name}")), None);
            assert_eq!(rt(&format!("launch {name}")), None);
            let url = if name == "whatsapp" { "https://web.whatsapp.com" } else { "https://chatgpt.com" };
            for request in [format!("visit {name}"), format!("open the {name} website"), format!("browse {name}")] {
                assert_eq!(rt(&request), Some(Action::OpenWebsite(url.into())), "{request}");
            }
        }
        assert!(!mac::known_native_app("youtube"));
        assert!(mac::well_known("youtube").is_some());
        assert_eq!(rt("open youtube"), Some(Action::OpenWebsite("https://youtube.com".into())));
        assert_eq!(mac::closest_app("youtub"), Some("youtube".into()));
    }

    #[test]
    fn apps_routes() {
        assert_eq!(rt("what apps do I have"), Some(Action::ListApps));
        assert_eq!(rt("list my apps"), Some(Action::ListApps));
        assert_eq!(rt("what version is the Slack app"), Some(Action::AppVersion("Slack".into())));
        assert_eq!(rt("what version is python"), None);
        assert_eq!(rt("Slack app version"), Some(Action::AppVersion("Slack".into())));
        assert_eq!(rt("uninstall Zoom"), Some(Action::Uninstall("Zoom".into())));
        assert_eq!(rt("delete the Zoom app from my mac"), Some(Action::Uninstall("Zoom".into())));
        assert_eq!(rt("open PDFs with Preview"), Some(Action::DefaultAppSet { exts: vec!["pdf".into()], app: "Preview".into() }));
        assert_eq!(rt("always open .txt files in BBEdit"), Some(Action::DefaultAppSet { exts: vec!["txt".into()], app: "BBEdit".into() }));
        assert_eq!(rt("what opens PDF files"), Some(Action::DefaultAppGet(vec!["pdf".into()])));
        assert_eq!(rt("default app for pdf"), Some(Action::DefaultAppGet(vec!["pdf".into()])));
        assert_eq!(rt("make Chrome my default browser"), Some(Action::DefaultBrowserSet("chrome".into())));
        assert_eq!(rt("set my default browser to firefox"), Some(Action::DefaultBrowserSet("firefox".into())));
        assert_eq!(rt("what is my default browser"), Some(Action::DefaultBrowserGet));
        assert_eq!(rt("my app won't open"), Some(Action::CantOpen(None)));
        assert_eq!(rt("Zoom can't be opened"), Some(Action::CantOpen(Some("Zoom".into()))));
        assert_eq!(rt("is my Mac up to date"), Some(Action::MacUpdates));
        assert_eq!(rt("check for updates"), Some(Action::MacUpdates));
    }

    #[test]
    fn browser_routes() {
        assert_eq!(rt("open google.com"), Some(Action::OpenWebsite("https://google.com".into())));
        assert_eq!(rt("go to https://example.com/path"), Some(Action::OpenWebsite("https://example.com/path".into())));
        assert_eq!(rt("open the youtube website"), Some(Action::OpenWebsite("https://youtube.com".into())));
        assert_eq!(rt("where does Chrome save downloads"), Some(Action::BrowserDownloads(Some("chrome".into()))));
        assert_eq!(rt("where do my browser downloads go"), Some(Action::BrowserDownloads(None)));
        assert_eq!(rt("Safari is slow"), Some(Action::BrowserSlow(Some("safari".into()))));
        assert_eq!(rt("my browser is really laggy"), Some(Action::BrowserSlow(None)));
        assert_eq!(rt("clear my browsing history"), Some(Action::ClearHistory(None)));
        assert_eq!(rt("delete chrome history and cookies"), Some(Action::ClearHistory(Some("chrome".into()))));
        assert_eq!(rt("open a private window"), Some(Action::PrivateWindow(None)));
        assert_eq!(rt("open an incognito tab in chrome"), Some(Action::PrivateWindow(Some("chrome".into()))));
    }

    #[test]
    fn media_routes() {
        assert_eq!(rt("pause the music"), Some(Action::Media(MediaKey::PlayPause)));
        assert_eq!(rt("resume"), Some(Action::Media(MediaKey::PlayPause)));
        assert_eq!(rt("next song"), Some(Action::Media(MediaKey::Next)));
        assert_eq!(rt("skip this track"), Some(Action::Media(MediaKey::Next)));
        assert_eq!(rt("previous song"), Some(Action::Media(MediaKey::Previous)));
        assert_eq!(rt("go back a song"), Some(Action::Media(MediaKey::Previous)));
        assert_eq!(rt("what song is this"), Some(Action::NowPlaying));
        assert_eq!(rt("what's playing"), Some(Action::NowPlaying));
        assert_eq!(rt("play my Focus playlist"), Some(Action::PlayPlaylist("Focus".into())));
        assert_eq!(rt("play the playlist called Road Trip"), Some(Action::PlayPlaylist("Road Trip".into())));
        assert_eq!(rt("show my screen on the TV"), Some(Action::AirPlay));
        assert_eq!(rt("airplay to my tv"), Some(Action::AirPlay));
    }

    #[test]
    fn personal_routes() {
        assert_eq!(rt("set a timer for 10 minutes"), Some(Action::Timer { secs: 600, label: "Timer".into() }));
        assert_eq!(rt("timer 1h 30m"), Some(Action::Timer { secs: 5400, label: "Timer".into() }));
        assert_eq!(rt("start a 5 minute timer for the pasta").map(|a| matches!(a, Action::Timer { secs: 300, .. })), Some(true));
        assert_eq!(rt("alert me at 3pm"), Some(Action::AlertAt { when: When { day: None, time: Some((15, 0)), end: None }, label: "Time's up".into() }));
        assert_eq!(rt("notify me at 15:30 to take a break"), Some(Action::AlertAt { when: When { day: None, time: Some((15, 30)), end: None }, label: "take a break".into() }));
        assert_eq!(rt("what's on my calendar today"), Some(Action::Agenda(Day::Today)));
        assert_eq!(rt("what do I have tomorrow"), Some(Action::Agenda(Day::Tomorrow)));
        assert_eq!(rt("add dentist Friday 3pm"), Some(Action::AddEvent { title: "dentist".into(), when: When { day: Some(Day::Weekday(5)), time: Some((15, 0)), end: None } }));
        assert_eq!(rt("put lunch with Sam on my calendar tomorrow at noon"), Some(Action::AddEvent { title: "lunch with Sam".into(), when: When { day: Some(Day::Tomorrow), time: Some((12, 0)), end: None } }));
        assert_eq!(rt("remind me to call mom tomorrow"), Some(Action::AddReminder { text: "call mom".into(), when: Some(When { day: Some(Day::Tomorrow), time: None, end: None }) }));
        assert_eq!(rt("add a reminder: buy milk"), Some(Action::AddReminder { text: "buy milk".into(), when: None }));
        assert_eq!(rt("remind me in 20 minutes to check the oven"), Some(Action::AddReminder { text: "check the oven".into(), when: Some(When { day: Some(Day::In(1200)), time: None, end: None }) }));
        assert_eq!(rt("what are my reminders"), Some(Action::ShowReminders));
        assert_eq!(rt("show my to do list"), Some(Action::ShowReminders));
        assert_eq!(rt("make a note: passport number X123"), Some(Action::NewNote("passport number X123".into())));
        assert_eq!(rt("take a note buy new tyres"), Some(Action::NewNote("buy new tyres".into())));
        assert_eq!(rt("find my note about passport"), Some(Action::FindNote("passport".into())));
        assert_eq!(rt("search notes for wifi password"), Some(Action::FindNote("wifi password".into())));
        assert_eq!(rt("what's John's phone number"), Some(Action::FindContact("John".into())));
        assert_eq!(rt("phone number for Sarah Lee"), Some(Action::FindContact("Sarah Lee".into())));
        assert_eq!(rt("do I have new email"), Some(Action::UnreadMail));
        assert_eq!(rt("any unread mail"), Some(Action::UnreadMail));
        assert_eq!(rt("email this PDF to Sarah"), Some(Action::EmailFile { file: None, to: Some("Sarah".into()) }));
        assert_eq!(rt("send report.pdf to bob@example.com"), Some(Action::EmailFile { file: Some("report.pdf".into()), to: Some("bob@example.com".into()) }));
    }

    #[test]
    fn automation_routes() {
        assert_eq!(rt("empty trash every Sunday"), Some(Action::Schedule { task: Task::EmptyTrash, repeat: Repeat::Weekly(0, 9, 0) }));
        assert_eq!(rt("empty the trash on sundays at 10pm"), Some(Action::Schedule { task: Task::EmptyTrash, repeat: Repeat::Weekly(0, 22, 0) }));
        assert_eq!(rt("dark mode at 8pm every day"), Some(Action::Schedule { task: Task::DarkMode(true), repeat: Repeat::Daily(20, 0) }));
        assert_eq!(rt("turn off dark mode every morning at 7am"), Some(Action::Schedule { task: Task::DarkMode(false), repeat: Repeat::Daily(7, 0) }));
        assert_eq!(rt("open Mail every weekday at 9am"), Some(Action::Schedule { task: Task::OpenApp("Mail".into()), repeat: Repeat::Weekdays(9, 0) }));
        assert_eq!(rt("remind me to stretch every hour"), Some(Action::Schedule { task: Task::Notify("stretch".into()), repeat: Repeat::Hourly }));
        assert_eq!(rt("open news.ycombinator.com at login"), Some(Action::Schedule { task: Task::OpenWebsite("https://news.ycombinator.com".into()), repeat: Repeat::AtLogin }));
        assert_eq!(rt("when I plug in a drive, run my Backup shortcut"), Some(Action::Schedule { task: Task::Shortcut("Backup".into()), repeat: Repeat::OnMount }));
        assert_eq!(rt("when I plug in my monitor, turn wifi off"), Some(Action::Explain(EVENT_HELP)));
        assert_eq!(rt("turn on bluetooth every day at 9"), Some(Action::Explain(SCHEDULE_HELP)));
        assert_eq!(rt("set volume to 20% every night"), Some(Action::Explain(SCHEDULE_HELP)));
        assert_eq!(rt("what have I scheduled"), Some(Action::ListAutomations));
        assert_eq!(rt("list my automations"), Some(Action::ListAutomations));
        assert_eq!(rt("stop the Sunday trash job"), Some(Action::RemoveAutomation("sunday trash".into())));
        assert_eq!(rt("remove the dark mode automation"), Some(Action::RemoveAutomation("darkmode".into())));
        assert_eq!(rt("run my Morning shortcut"), Some(Action::RunShortcut("Morning".into())));
        assert_eq!(rt("run the shortcut called Make GIF"), Some(Action::RunShortcut("Make GIF".into())));
        assert_eq!(rt("what shortcuts do I have"), Some(Action::ListShortcuts));
        assert_eq!(rt("list my shortcuts"), Some(Action::ListShortcuts));
    }

    #[test]
    fn leaves_other_requests_alone() {
        for s in [
            // Core P1
            "increase sound", "volume to 30%", "mute", "brighter", "brightness to 50%", "turn wifi off", "is wifi on",
            "turn power saver on", "find pdf files in this folder", "find files named invoice", "show me files in this folder",
            "open downloads", "what is my ip", "what is my public ip", "empty trash", "open safari", "launch slack",
            "help", "undo", "what did you change", "git status", "save my work", "push my work",
            // Other areas
            "turn on dark mode", "why is my mac slow", "quit chrome", "zoom is frozen", "turn bluetooth off",
            "how much storage do i have", "convert this image to png", "what's using my battery", "keyboard shortcuts for screenshots",
            "what opens when I log in", "find large files", "remove duplicates in downloads", "where did my download go",
            "clear my clipboard", "is my mac slow", "show hidden files",
        ] {
            assert_eq!(rt(s), None, "{s:?} should not be claimed by apps");
        }
    }

    #[test]
    fn time_parsing() {
        assert_eq!(parse_time(&tk("at 3pm")), Some((15, 0)));
        assert_eq!(parse_time(&tk("at 3 pm")), Some((15, 0)));
        assert_eq!(parse_time(&tk("at 12am")), Some((0, 0)));
        assert_eq!(parse_time(&tk("15:30")), Some((15, 30)));
        assert_eq!(parse_time(&tk("at 9:15 a.m.")), Some((9, 15)));
        assert_eq!(parse_time(&tk("at 3")), Some((15, 0)));
        assert_eq!(parse_time(&tk("at 9")), Some((9, 0)));
        assert_eq!(parse_time(&tk("noon")), Some((12, 0)));
        assert_eq!(parse_time(&tk("in 10 minutes")), None);
        assert_eq!(parse_day(&tk("on friday")), Some(Day::Weekday(5)));
        assert_eq!(parse_day(&tk("dec 5th")), Some(Day::Date(12, 5)));
        assert_eq!(parse_day(&tk("5 March")), Some(Day::Date(3, 5)));
        assert_eq!(parse_day(&tk("in 2 hours")), Some(Day::In(7200)));
        assert_eq!(parse_day(&tk("may I")), None);
        assert_eq!(parse_duration(&tk("for 10 minutes")), Some(600));
        assert_eq!(parse_duration(&tk("1 hour and 15 minutes")), Some(4500));
        assert_eq!(parse_duration(&tk("half an hour")), Some(1800));
        assert_eq!(parse_duration(&tk("90s")), Some(90));
        assert_eq!(parse_duration(&tk("a minute")), Some(60));
        assert_eq!(parse_duration(&tk("three")), None);
        assert_eq!(days_until(5, 5), 0);
        assert_eq!(days_until(6, 0), 1);
        assert_eq!(days_until(1, 5), 4);
        assert_eq!(clock(0, 5), "12:05 am");
        assert_eq!(clock(15, 0), "3:00 pm");
        assert_eq!(duration_text(5400), "1 hour 30 minutes");
    }

    #[test]
    fn time_spans_have_a_start_and_an_end() {
        let span = |s: &str| {
            let w = parse_when(&toks(s));
            (w.time, w.end)
        };
        let at = |h, m| Some((h, m));
        assert_eq!(span("lunch with Sam 12-1 tomorrow"), (at(12, 0), at(13, 0)));
        assert_eq!(span("lunch tomorrow 12 to 1"), (at(12, 0), at(13, 0)));
        assert_eq!(span("lunch tomorrow from 12 to 1pm"), (at(12, 0), at(13, 0)));
        assert_eq!(span("dinner tomorrow 7-8pm"), (at(19, 0), at(20, 0)));
        assert_eq!(span("dinner tomorrow 7-8"), (at(19, 0), at(20, 0)));
        assert_eq!(span("dinner from 7pm to 8pm"), (at(19, 0), at(20, 0)));
        assert_eq!(span("sync 11-1pm"), (at(11, 0), at(13, 0)));
        assert_eq!(span("dentist 3:30-4:15"), (at(15, 30), at(16, 15)));
        assert_eq!(span("standup 9:30–9:45am"), (at(9, 30), at(9, 45)));
        assert_eq!(span("party 11pm-1am"), (at(23, 0), at(1, 0)));
        assert_eq!(span("review between 2 and 3 tomorrow"), (at(14, 0), at(15, 0)));
        assert_eq!(span("run 8-9 in the morning"), (at(8, 0), at(9, 0)));
        assert_eq!(span("call 9am until 10"), (at(9, 0), at(10, 0)));
        assert_eq!(span("lunch noon to 1:30"), (at(12, 0), at(13, 30)));
        // One time, or amounts: no end.
        assert_eq!(span("dentist friday 3pm"), (at(15, 0), None));
        assert_eq!(span("in 5 to 10 minutes").1, None);
        assert_eq!(span("volume from 5 to 30").1, None);
        assert_eq!(span("chapters 2-3 of the book").1, None);
    }

    #[test]
    fn event_names_drop_the_calendar_and_the_time() {
        assert_eq!(event_name("calendar lunch with Sam 12-1"), "lunch with Sam");
        assert_eq!(event_name("lunch with Sam from 12 to 1pm"), "lunch with Sam");
        assert_eq!(event_name("dinner with John 7-8pm to my calendar"), "dinner with John");
        assert_eq!(event_name("Book Club"), "Book Club");
        assert_eq!(rt("add calendar lunch with Sam 12-1 tomorrow"), Some(Action::AddEvent { title: "lunch with Sam".into(), when: When { day: Some(Day::Tomorrow), time: Some((12, 0)), end: Some((13, 0)) } }));
    }

    #[test]
    fn events_last_until_their_end() {
        let w = |time, end| When { day: Some(Day::Tomorrow), time, end };
        assert_eq!(event_length(&w(Some((12, 0)), Some((13, 30)))), 5400);
        assert_eq!(event_length(&w(Some((23, 0)), Some((1, 0)))), 7200);
        assert_eq!(event_length(&w(Some((12, 0)), None)), 3600);
        let start = resolve(&w(Some((12, 0)), None), (9, 0), now());
        assert_eq!(event_span(start, &w(Some((12, 0)), None)), "tomorrow at 12:00 pm (1 hour)");
        assert_eq!(event_span(start, &w(Some((12, 0)), Some((13, 0)))), "tomorrow, 12:00 pm to 1:00 pm");
        assert_eq!(event_span(start, &w(Some((12, 0)), Some((14, 0)))), "tomorrow, 12:00 pm to 2:00 pm");
        // Stored readings keep their spelling when there is no end.
        assert_eq!(format!("{:?}", w(Some((12, 0)), None)), "When { day: Some(Tomorrow), time: Some((12, 0)) }");
        let back: When = serde_json::from_str(r#"{"day":"Tomorrow","time":[12,0]}"#).unwrap();
        assert_eq!(back.end, None);
    }

    #[test]
    fn resolve_times() {
        let base = now();
        let w = When { day: Some(Day::In(600)), time: None, end: None };
        assert_eq!(resolve(&w, (9, 0), base), base + 600);
        let t = resolve(&When { day: Some(Day::Tomorrow), time: Some((15, 0)), end: None }, (9, 0), base);
        assert!(t > base && t - base <= 2 * 86400 + 3600);
        assert_eq!(local_tm(t).tm_hour, 15);
        let n = resolve(&When { day: None, time: Some((local_tm(base).tm_hour as u8, 0)), end: None }, (9, 0), base);
        assert!(n > base - 3600 && n <= base + 86400);
        let f = resolve(&When { day: Some(Day::Weekday(5)), time: Some((15, 0)), end: None }, (9, 0), base);
        assert_eq!(local_tm(f).tm_wday, 5);
        assert!(f > base && f - base <= 7 * 86400 + 3600);
    }

    #[test]
    fn text_helpers() {
        assert_eq!(strip_when("call mom tomorrow at 3pm"), "call mom");
        assert_eq!(strip_when("in 10 minutes to check the oven"), "check the oven");
        assert_eq!(strip_when("dentist on Friday"), "dentist");
        assert_eq!(website("google.com"), Some("https://google.com".into()));
        assert_eq!(website("claude.ai"), Some("https://claude.ai".into()));
        assert_eq!(website("report.pdf"), None);
        assert_eq!(website("Zoom.app"), None);
        assert_eq!(website("bob@example.com"), None);
        assert_eq!(website("http://x.org/a?b=1"), Some("http://x.org/a?b=1".into()));
        assert_eq!(contact_name("what's John Smith's email"), Some("John Smith".into()));
        assert_eq!(shortcut_name("run “Morning Routine” shortcut"), Some("Morning Routine".into()));
        assert_eq!(playlist_name("play my Chill Vibes playlist"), Some("Chill Vibes".into()));
        assert_eq!(slug("Empty the Trash!"), "empty-the-trash");
        assert_eq!(html_escape("a<b & c"), "a&lt;b &amp; c");
        assert_eq!(xml_escape("\"<&>\""), "&quot;&lt;&amp;&gt;&quot;");
        let d = vec!["Empty the Trash every Sunday at 9:00 am".to_string(), "Turn dark mode on every day at 8:00 pm".to_string()];
        assert_eq!(best_match("sunday trash", &d), Ok(0));
        assert_eq!(best_match("dark", &d), Ok(1));
        assert!(best_match("bluetooth", &d).is_err());
        assert_eq!(describe_repeat(Repeat::Weekly(0, 9, 0)), "every Sunday at 9:00 am");
    }

    #[test]
    fn plist_is_valid() {
        let dir = tempfile::tempdir().unwrap();
        for repeat in [Repeat::Daily(20, 0), Repeat::Weekdays(9, 30), Repeat::Weekly(0, 9, 0), Repeat::Monthly(1, 9, 0), Repeat::Hourly, Repeat::AtLogin, Repeat::OnMount] {
            let xml = plist_xml("com.osbox.auto.test-1", &["/usr/bin/osascript".into(), "-e".into(), "display notification \"a & <b>\"".into()], repeat);
            let p = dir.path().join("t.plist");
            std::fs::write(&p, &xml).unwrap();
            assert!(mac::cmd("/usr/bin/plutil", &["-lint", &p.to_string_lossy()]).is_ok(), "{repeat:?}: {xml}");
        }
    }

    #[test]
    fn say_it_round_trips() {
        for a in [
            Action::ListApps,
            Action::DefaultBrowserGet,
            Action::Media(MediaKey::Next),
            Action::NowPlaying,
            Action::ShowReminders,
            Action::UnreadMail,
            Action::ListAutomations,
            Action::ListShortcuts,
            Action::AirPlay,
            Action::MacUpdates,
        ] {
            let phrase = say_it(&a).unwrap();
            assert_eq!(rt(&phrase), Some(a), "{phrase}");
        }
    }
}
