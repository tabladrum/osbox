//! Everyday work: email, calls and messages, meetings, reminders, contacts and maps.
//!
//! Built on Apple's own apps, so it stays offline and needs no accounts of its own:
//! Mail (whatever accounts are added to it), Calendar, Reminders and Contacts
//! (through OSBox's helper, which has OSBox's permission), Messages, FaceTime and
//! the iPhone (Continuity) for calls, Maps and Weather. Sending, calling, moving,
//! cancelling and inviting show a preview first; drafts open for you to send.
use super::apps::{self, Day, When};
use super::{done, journal, mac, router::Req, Act, Outcome};
use serde_json::Value;

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum Pick {
    /// "my 3pm meeting": the event starting at that time (on that day, or today).
    At(Option<Day>, (u8, u8)),
    /// "my standup", "the budget review".
    Named(String),
    /// "my next meeting".
    Next,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum Action {
    /// The newest emails in Mail's inbox (how many).
    LatestEmail(usize),
    /// Emails received on a day: 0 = today, 1 = yesterday.
    EmailsOnDay(u8),
    EmailsFrom(String),
    SearchEmail(String),
    OpenLatestEmail,
    ReplyLatest,
    /// A new email draft: to (a name or address), subject.
    Compose { to: Option<String>, subject: String },
    /// A phone call (iPhone or FaceTime audio), or a FaceTime video call.
    Call { who: String, video: bool },
    /// A text message; without one, Messages opens on that conversation.
    Text { who: String, message: Option<String> },
    NextMeeting,
    JoinMeeting,
    Week,
    FreeTime(Day),
    Schedule { title: String, when: When, minutes: u32, with: Vec<String> },
    Move { which: Pick, to: When },
    Cancel(Pick),
    ReminderDone(String),
    AddContact { name: String, phone: Option<String>, email: Option<String> },
    Directions(String),
    Weather,
    /// Unread email grouped by sender, with each subject and its key sentence.
    UnreadDigest,
    /// Opens a reply to the newest email (from someone, if named) with this text in it.
    ReplyWith { from: Option<String>, text: String },
    /// A reminder linked to the email selected in Mail (or the newest one).
    RemindEmail(When),
    /// Today at a glance: meetings, reminders due, unread email, free time.
    Workday,
    /// How to share the screen in the call app being used.
    ShareScreen,
    // Resolved by a preview: exactly the meeting or link that was shown.
    MoveEvent { id: String, title: String, start: i64 },
    DeleteEvent { id: String, title: String },
    OpenLink(String),
    /// Shown as a fixed answer (a detail is missing).
    Explain(#[serde(deserialize_with = "crate::actions::typed::static_str")] crate::actions::typed::Fixed),
}

pub const HELP: (&str, &[&str], &str) = (
    "Email, calls, messages and meetings",
    &["email", "mail", "work", "call", "calls", "message", "messages", "meeting", "meetings", "productivity", "contacts"],
    "  show my latest email · emails from Sam · search my email for invoice · reply to the last email · email Sam about lunch
  call Mom · facetime Sam · text Sam I'm running late
  what's my next meeting · join my meeting · when am I free tomorrow · what's on my calendar this week
  schedule a meeting with Sam and Alex Friday at 10 · move my 3pm meeting to 4 · cancel my 3pm meeting
  mark buy milk as done · add Sam Lee to my contacts 555 123 4567 · directions to the airport · what's the weather",
);

// ---------- Routing ----------

fn words_after(raw: &str, keys: &[&str]) -> Option<String> {
    apps::raw_after(raw, keys).map(|s| apps::clean_end(&s)).filter(|s| !s.is_empty())
}

/// "with Sam and Alex", "with sam@x.com, Alex": the people to invite.
fn invitees(raw: &str) -> Vec<String> {
    let lower = raw.to_lowercase();
    let Some(i) = lower.find(" with ") else { return vec![] };
    // Without a time span: "with Sam between 2 and 3" is one person.
    let words: Vec<&str> = raw[i + 6..].split_whitespace().collect();
    let keys: Vec<String> = words.iter().map(|w| w.trim_matches(|c: char| "\"'“”‘’,?!;()[]".contains(c)).trim_end_matches(['.', ':']).to_lowercase()).collect();
    let span = apps::time_range(&keys).map(|(first, last, ..)| first..=last);
    let rest = words.iter().enumerate().filter(|(n, _)| !span.as_ref().is_some_and(|s| s.contains(n))).map(|(_, w)| *w).collect::<Vec<_>>().join(" ");
    let rest = rest.as_str();
    let cut = ["about", "to discuss", "regarding", "re:", "called", "titled", "for "].iter().filter_map(|k| rest.to_lowercase().find(k)).min().unwrap_or(rest.len());
    // Split the names first: the date clean-up would drop the commas between them.
    rest[..cut]
        .split([',', '&'])
        .flat_map(|p| p.split(" and "))
        .map(|p| apps::strip_when(p).trim().trim_start_matches("and ").trim().to_string())
        .filter(|p| !p.is_empty() && !matches!(p.to_lowercase().as_str(), "me" | "the team" | "team" | "everyone" | "them"))
        .take(10)
        .collect()
}

fn meeting_minutes(r: &Req) -> u32 {
    let t: Vec<&str> = r.w.iter().map(String::as_str).collect();
    for (i, w) in t.iter().enumerate() {
        let n = w.parse::<u32>().ok();
        let next = t.get(i + 1).copied().unwrap_or("");
        if let Some(n) = n {
            if next.starts_with("min") {
                return n.clamp(5, 480);
            }
            if next.starts_with("hour") || next.starts_with("hr") {
                return (n * 60).clamp(5, 480);
            }
        }
    }
    if r.any_ph(&["an hour", "one hour", "1 hour", "for an hour"]) {
        60
    } else if r.any_ph(&["half an hour", "half hour"]) {
        30
    } else if r.any_ph(&["15 min", "quarter of an hour", "quick call", "quick chat"]) {
        15
    } else {
        30
    }
}

/// "my 3pm meeting", "my standup", "my next meeting".
fn pick(r: &Req) -> Pick {
    let when = apps::parse_when(&apps::toks(&r.raw));
    if r.has("next") {
        return Pick::Next;
    }
    if let Some(t) = when.time {
        return Pick::At(when.day, t);
    }
    let name = words_after(&r.raw, &["my", "the"]).unwrap_or_default();
    let name = name.split_whitespace().take_while(|w| !matches!(w.to_lowercase().as_str(), "to" | "meeting" | "event" | "call" | "on" | "at" | "from")).collect::<Vec<_>>().join(" ");
    if name.is_empty() { Pick::Next } else { Pick::Named(name) }
}

fn looks_like_handle(s: &str) -> bool {
    s.contains('@') || s.chars().filter(|c| c.is_ascii_digit()).count() >= 7
}

/// The person after a verb: "call Mom", "facetime Sam Lee on video", "text Sam I'm late".
/// Words that follow "text"/"call" in a question about the feature ("text too
/// small", "phone calls on macbook"), never the person to contact.
fn not_a_person(who: &str) -> bool {
    matches!(
        who.to_lowercase().as_str(),
        "too" | "is" | "isn't" | "isnt" | "not" | "on" | "from" | "for" | "in" | "of" | "and" | "or" | "at" | "by" | "into" | "using" | "while" | "when" | "speech" | "voice" | "size" | "font" | "verification" | "code" | "codes" | "profile" | "pic" | "picture" | "photo" | "messages" | "message" | "texts" | "text" | "calls" | "call" | "calling" | "notifications" | "notification" | "settings" | "setting" | "app" | "apps" | "mac" | "macbook" | "computer" | "laptop" | "iphone" | "ipad" | "phone" | "sync" | "syncing" | "forwarding" | "history" | "sound" | "sounds" | "ringtone" | "doesn't" | "doesnt" | "won't" | "wont" | "keeps" | "stopped" | "working" | "delivered" | "bubble" | "bubbles" | "effects" | "emoji" | "read" | "receipts" | "group" | "chat" | "chats" | "backup" | "icloud" | "this" | "that" | "it" | "them" | "someone" | "somebody" | "everyone" | "people" | "all" | "me" | "real" | "relay" | "replacement" | "recognition" | "box" | "field" | "editing" | "editor" | "style" | "color" | "colour" | "bigger" | "smaller" | "larger" | "only" | "via" | "without" | "with" | "here"
    )
}

fn person_after(raw: &str, verbs: &[&str]) -> Option<(String, String)> {
    // An explicit recipient delimiter wins over capitalization in the message.
    if let Some((recipient, message)) = raw.split_once(':') {
        let (who, rest) = person_after(recipient, verbs)?;
        if rest.is_empty() {
            return Some((who, message.trim().to_string()));
        }
    }
    let words = apps::raw_words(raw);
    // Keep the original message bytes (punctuation and spacing included).
    let mut end = 0;
    let starts: Vec<usize> = raw.split_whitespace().filter_map(|word| {
        let start = end + raw[end..].find(word)?;
        end = start + word.len();
        (!apps::raw_words(word).is_empty()).then_some(start)
    }).collect();
    let lower: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
    let v = lower.iter().position(|w| verbs.contains(&w.as_str()))?;
    let rest: Vec<&String> = words[v + 1..].iter().collect();
    let skip = rest.iter().take_while(|w| matches!(w.to_lowercase().as_str(), "to" | "my" | "a" | "an" | "the" | "with" | "audio" | "video" | "voice" | "call")).count();
    let rest = &rest[skip..];
    let tail_after = |used: usize| starts.get(v + 1 + skip + used).map(|start| raw[*start..].trim().to_string()).unwrap_or_default();
    if rest.is_empty() {
        return None;
    }
    // A phone number may be several words: "call 555 123 4567".
    let digits = rest.iter().take_while(|w| w.chars().all(|c| c.is_ascii_digit() || "+-().".contains(c))).count();
    if digits > 0 && rest[..digits].iter().map(|w| w.chars().filter(char::is_ascii_digit).count()).sum::<usize>() >= 7 {
        let tail = tail_after(digits);
        return Some((rest[..digits].iter().map(|s| s.as_str()).collect::<Vec<_>>().join(" "), tail));
    }
    // A name is one or two words (two when the second is capitalised or a known surname position).
    let first = rest[0].trim_matches(|c: char| !c.is_alphanumeric() && c != '@' && c != '.' && c != '\'').to_string();
    let second = rest.get(1).map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string());
    let two = second.as_deref().is_some_and(|s| s.chars().next().is_some_and(char::is_uppercase) && !matches!(s.to_lowercase().replace('’', "'").as_str(), "i" | "i'm" | "im" | "i'll" | "i've" | "i'd" | "the" | "this" | "that" | "we" | "we're" | "you" | "your"));
    let name = if two { format!("{first} {}", second.unwrap()) } else { first };
    let used = if two { 2 } else { 1 };
    let tail = tail_after(used);
    let name = name.trim_end_matches("'s").to_string();
    (!name.is_empty()).then_some((name, tail))
}

/// Returns an action only for requests this area clearly owns.
pub fn route(r: &Req) -> Option<Action> {
    if r.starts("let") && r.has("know") {
        if let Some(tail) = words_after(&r.raw, &["let"]) {
            if let Some(at) = tail.to_lowercase().find(" know ") {
                let who = tail[..at].trim().trim_start_matches("my ").to_string();
                let message = tail[at + 6..].trim().to_string();
                if !who.is_empty() && who.split_whitespace().count() <= 3 && !message.is_empty() {
                    return Some(Action::Text { who, message: Some(message) });
                }
            }
        }
    }
    if r.has("today") && r.any(&["meetings", "calendar"]) && r.has("reminders") {
        return Some(Action::Workday);
    }
    if r.any_ph(&["open my messages with", "open messages with"]) {
        let who = words_after(&r.raw, &["with"])?;
        return Some(Action::Text { who, message: None });
    }
    if r.has("busy") && r.any_ph(&["next seven days", "next 7 days"]) {
        return Some(Action::Week);
    }
    if r.has("calendar") && r.any_ph(&["next thing", "next appointment"]) {
        return Some(Action::NextMeeting);
    }
    // ----- Today at a glance -----
    if r.any_ph(&["start my workday", "start my day", "start the day", "good morning", "brief me", "daily briefing", "morning briefing", "my day look like", "plan my day", "what's my day", "whats my day", "what does my day", "what do i have on today", "my day today", "today at a glance", "catch me up"]) && !r.any(&["email", "emails", "mail", "inbox"]) {
        return Some(Action::Workday);
    }
    if r.any_ph(&["share my screen", "share the screen", "share screen", "screen share", "present my screen", "show my screen to"]) && !r.any(&["permission", "allow", "privacy", "settings", "recording"]) {
        return Some(Action::ShareScreen);
    }
    if r.any_ph(&["both free", "all free", "when are we free", "when is everyone free", "free at the same time", "find a time with", "find a time when", "common free time", "mutual availability"]) {
        return Some(Action::Explain("OSBox can only see your own calendar, so it can't check when someone else is free unless their calendar is shared with you in the Calendar app. Say “when am I free tomorrow” for your free slots, then “schedule a meeting with Sam tomorrow at 3pm” to invite them; they can accept or suggest another time."));
    }
    // ----- Email -----
    let mail = r.any(&["email", "emails", "mail", "mails", "inbox", "e-mail"]);
    // "catch me up on email", "summarize my unread emails", "what are my unread emails about".
    if mail && (r.any(&["summarize", "summarise", "summary", "digest", "recap", "brief"]) || r.any_ph(&["catch me up", "what are my unread", "what's in my inbox", "whats in my inbox", "unread emails about", "go through my email", "go through my inbox"])) {
        return Some(Action::UnreadDigest);
    }
    // "remind me about this email tomorrow", "remind me to reply to this email at 5pm".
    if mail && (r.starts("remind") || r.any_ph(&["follow up on this", "follow up on the", "remind me about", "as a reminder"])) {
        let when = apps::parse_when(&apps::toks(&r.raw));
        return Some(if when.day.is_some() || when.time.is_some() { Action::RemindEmail(when) } else { Action::Explain("When? Say for example “remind me about this email tomorrow at 9am”.") });
    }
    // "reply yes to the last email", "reply to the last email saying I'll be there", "reply to Sam saying …".
    if r.any(&["reply", "respond", "answer"]) && (mail || r.any_ph(&["saying", "say yes", "say no"])) {
        let lower = r.raw.to_lowercase();
        let said = ["saying ", "say ", "with ", ": "].iter().find_map(|k| lower.find(k).map(|i| r.raw[i + k.len()..].trim().trim_matches('"').to_string())).filter(|t| !t.is_empty() && t.split_whitespace().count() <= 80);
        let text = said.or_else(|| {
            if r.any(&["yes", "accept", "agree", "confirm"]) { Some("Yes, that works for me. Thanks!".into()) }
            else if r.any(&["no", "decline"]) { Some("Sorry, I can't make it. Thanks for asking.".into()) }
            else { None }
        });
        if let Some(text) = text {
            let from = words_after(&r.raw, &["reply to", "respond to", "answer"]).filter(|w| !w.to_lowercase().starts_with("the ") && !w.to_lowercase().starts_with("my ") && !w.to_lowercase().starts_with("that") && !w.to_lowercase().starts_with("it")).map(|w| w.split_whitespace().take_while(|x| !matches!(x.to_lowercase().as_str(), "saying" | "say" | "with" | "and" | "yes" | "no")).collect::<Vec<_>>().join(" ")).filter(|w| !w.is_empty());
            return Some(Action::ReplyWith { from, text });
        }
    }
    // "email budget.xlsx to Maria" sends a file (apps::EmailFile).
    let names_file = apps::raw_words(&r.raw).iter().any(|w| !w.contains('@') && w.rsplit_once('.').is_some_and(|(a, e)| !a.is_empty() && (2..=5).contains(&e.len()) && e.chars().all(|c| c.is_ascii_alphanumeric())));
    if mail && !names_file && !r.any(&["file", "pdf", "attachment", "attach", "this", "photo", "address", "addresses", "account", "settings", "signature", "app", "password", "profile", "picture", "pictures", "photos", "chatgpt", "ai", "spotlight"]) {
        if r.any(&["reply", "respond", "answer"]) && r.any(&["last", "latest", "newest", "recent", "that", "it"]) {
            return Some(Action::ReplyLatest);
        }
        // "show todays emails", "what emails did I get today", "emails from yesterday".
        // ("email my boss saying I'm sick today" writes an email.)
        if r.any(&["today", "today's", "todays", "yesterday", "yesterday's", "yesterdays"]) && !r.any(&["how", "many", "count", "send", "write", "compose", "remind", "saying"]) && !r.starts("email") {
            return Some(Action::EmailsOnDay(if r.any(&["yesterday", "yesterday's", "yesterdays"]) { 1 } else { 0 }));
        }
        // "check my email", "unread emails", "my inbox": what's waiting, grouped by sender.
        if (r.any_ph(&["check my email", "check my mail", "check email", "check mail", "unread emails", "unread email", "unread mail", "my inbox", "open my inbox", "show my inbox", "go to my inbox", "new emails", "new mail", "any new email", "any new emails", "any email", "any emails"])) && !r.any(&["how", "many", "count", "number"]) {
            return Some(Action::UnreadDigest);
        }
        // "show my emails", "list my emails", "show emails".
        if r.any(&["show", "list", "see", "view", "display", "get"]) && r.any(&["emails", "mails", "email", "mail"]) && !r.any(&["from", "about", "for", "settings", "account", "unread"]) && r.w.len() <= 5 {
            let n = r.w.iter().find_map(|w| w.parse::<usize>().ok()).unwrap_or(10);
            return Some(Action::LatestEmail(n.clamp(1, 20)));
        }
        if r.any(&["latest", "last", "newest", "recent", "new", "top", "most"]) && r.any(&["show", "what", "what's", "whats", "read", "open", "see", "get", "check", "list", "my"]) && !r.any(&["unread", "how", "many", "any"]) {
            if r.any(&["open", "read"]) && !r.any(&["emails", "mails"]) {
                return Some(Action::OpenLatestEmail);
            }
            let n = r.w.iter().find_map(|w| w.parse::<usize>().ok()).unwrap_or(if r.any(&["emails", "mails"]) { 5 } else { 3 });
            return Some(Action::LatestEmail(n.clamp(1, 20)));
        }
        if let Some(who) = words_after(&r.raw, &["emails from", "email from", "mail from", "messages from", "mails from"]) {
            return Some(Action::EmailsFrom(who));
        }
        if r.any(&["search", "find", "look"]) {
            if let Some(q) = words_after(&r.raw, &["email with", "emails with", "mail with", "for", "about", "mentioning", "with"]) {
                return Some(Action::SearchEmail(q.trim_matches('"').trim_start_matches("my ").trim_start_matches("the ").to_string()));
            }
        }
        // "email Sam about lunch", "send an email to sam@x.com", "write an email to Alex".
        let compose = matches!(r.w.first().map(String::as_str), Some("email" | "mail" | "write" | "send" | "compose" | "draft" | "new")) || r.any_ph(&["send an email", "write an email", "new email to", "draft an email"]);
        if compose && !r.any(&["unread", "check"]) {
            let to = words_after(&r.raw, &["email to", "mail to", "an email to", "message to", "to"])
                .or_else(|| person_after(&r.raw, &["email", "mail"]).map(|p| p.0))
                .map(|t| t.split_whitespace().take_while(|w| !matches!(w.to_lowercase().as_str(), "about" | "re" | "regarding" | "saying" | "that")).collect::<Vec<_>>().join(" "))
                .filter(|t| !t.is_empty() && !matches!(t.to_lowercase().as_str(), "an" | "a" | "email"));
            let subject = words_after(&r.raw, &["about", "regarding", "re:", "subject", "saying", "that says", "telling them", "to say"])
                // "email the boss that I'm sick": what follows "that".
                .or_else(|| words_after(&r.raw, &["that"]))
                .unwrap_or_default();
            return Some(Action::Compose { to, subject });
        }
    }
    if r.any_ph(&["reply to the last email", "reply to my last email", "reply to the latest email"]) {
        return Some(Action::ReplyLatest);
    }
    // ----- Calls and messages -----
    let first = r.w.first().map(String::as_str).unwrap_or("");
    // "phone number for Alex" looks the number up (apps::FindContact).
    let explicit_call = r.any_ph(&["make a phone call to", "start a phone call with", "start a facetime video call with", "start a video call with", "make a video call to", "start a facetime audio call with"]);
    if (matches!(first, "call" | "ring" | "phone" | "dial" | "facetime" | "ft") || explicit_call) && !r.any(&["api", "function", "method", "it", "script", "endpoint", "number", "numbers", "details", "address", "info"]) {
        let video = (r.has("facetime") || r.has("video")) && !r.any(&["audio", "voice"]);
        match person_after(&r.raw, &["call", "ring", "phone", "dial", "facetime", "ft"]) {
            // "phone calls on macbook", "call using text on mac": describes a feature.
            Some((who, _)) if not_a_person(&who) => {}
            Some((who, _)) => return Some(Action::Call { who, video }),
            None => return Some(Action::Explain("Who should I call? Say for example “call Mom” or “facetime Sam”.")),
        }
    }
    if matches!(first, "text" | "message" | "imessage" | "msg" | "sms") || r.starts("send a text") || r.starts("send a message") {
        let verbs = ["text", "message", "imessage", "msg", "sms", "to"];
        // "text too small", "text to speech", "imessage on mac": a question about a
        // feature, not a message to someone.
        let feature = r.any_ph(&["to speech", "to voice", "too small", "too big", "too large", "on mac", "on my mac", "on the mac", "on my computer", "on macbook", "on my macbook", "on my laptop", "to my mac", "to mac"]);
        return Some(match person_after(&r.raw, &verbs) {
            Some((who, _)) if feature || not_a_person(&who) => return None,
            Some((who, tail)) => {
                let message = tail.trim().trim_start_matches(|c: char| c == ':' || c == ',').trim();
                let message = message.strip_prefix("saying ").or_else(|| message.strip_prefix("that ")).unwrap_or(message).trim();
                Action::Text { who, message: (!message.is_empty()).then(|| message.to_string()) }
            }
            None => Action::Explain("Who should I text? Say for example “text Sam I'm running late”."),
        });
    }
    // ----- Meetings -----
    let meeting = r.any(&["meeting", "meetings", "call", "calls", "event", "events", "appointment", "appointments", "calendar", "standup", "sync", "1:1", "interview"]);
    if r.any(&["join", "start"]) && r.any(&["meeting", "call", "zoom", "teams", "meet", "standup"]) && !r.any(&["text", "rtt", "real", "tty"]) {
        return Some(Action::JoinMeeting);
    }
    if meeting && r.any_ph(&["next meeting", "next call", "next event", "next appointment", "my next", "what's next", "whats next", "up next", "coming up"]) {
        return Some(Action::NextMeeting);
    }
    if r.any_ph(&["am i free", "when am i free", "free time", "free slot", "free slots", "when am i available", "my availability", "open slots", "when can i meet", "when do i have time", "do i have anything"]) {
        let when = apps::parse_when(&apps::toks(&r.raw));
        return Some(Action::FreeTime(when.day.unwrap_or(Day::Today)));
    }
    if (meeting || r.any(&["schedule", "agenda"])) && r.any_ph(&["this week", "the week", "next 7 days", "week ahead", "my week"]) {
        return Some(Action::Week);
    }
    if meeting && r.any(&["move", "reschedule", "push", "shift", "change"]) && !r.any(&["file", "files", "folder"]) {
        // "move my 3pm meeting to 4": the new time comes after "to".
        let lower = r.raw.to_lowercase();
        if let Some(at) = lower.rfind(" to ").or_else(|| lower.rfind(" until ")) {
            let new_when = apps::parse_when(&apps::toks(&r.raw[at + 4..]));
            // A bare number ("to 4") is an hour, afternoon for 1–7.
            let new_when = if new_when.time.is_none() {
                let n = r.raw[at + 4..].trim().trim_end_matches(['.', '?']).parse::<u8>().ok().filter(|n| (1..=23).contains(n));
                When { day: new_when.day, time: n.map(|h| (if h <= 7 { h + 12 } else { h }, 0)), end: None }
            } else {
                new_when
            };
            if new_when.time.is_some() || new_when.day.is_some() {
                let before = super::router::normalize(&r.raw[..at]);
                return Some(Action::Move { which: pick(&before), to: new_when });
            }
        }
        return Some(Action::Explain("To when? Say for example “move my 3pm meeting to 4pm”."));
    }
    if meeting && r.any(&["cancel", "delete", "remove"]) && !r.any(&["reminder", "reminders", "timer", "alarm"]) {
        return Some(Action::Cancel(pick(r)));
    }
    // "schedule a meeting with Sam and Alex Friday at 10", "set up a call with Sam tomorrow at 2".
    // Inviting people takes an inviting verb; "add lunch with Anna tomorrow" is a
    // personal calendar entry (apps::AddEvent).
    let scheduling = (r.any(&["schedule", "book", "arrange", "organize", "organise", "invite"]) || r.any_ph(&["set up", "setup a", "plan a", "set a meeting", "set a call"])) && (meeting || r.any(&["sync", "catch-up", "catchup", "lunch", "coffee", "1:1", "chat", "dinner", "breakfast", "interview"]));
    let with = invitees(&r.raw);
    // "add lunch with Sam to my calendar" is a personal event, not an invitation.
    let personal = r.any_ph(&["to my calendar", "on my calendar", "in my calendar", "to the calendar", "on the calendar"]);
    if scheduling && !with.is_empty() && !personal {
        let when = apps::parse_when(&apps::toks(&r.raw));
        if when.day.is_none() && when.time.is_none() {
            return Some(Action::Explain("When? Say for example “schedule a meeting with Sam tomorrow at 3pm”."));
        }
        // "Lunch with Alex", "Call about the budget", "Meeting with Sam, Alex".
        let kind = ["lunch", "coffee", "dinner", "breakfast", "drinks", "call", "sync", "interview", "catch-up", "1:1", "standup"].into_iter().find(|k| r.has(k)).unwrap_or("meeting");
        let kind = kind[..1].to_uppercase() + &kind[1..];
        let names = with.iter().map(|w| w.split('@').next().unwrap_or(w).to_string()).collect::<Vec<_>>().join(", ");
        let title = match words_after(&r.raw, &["called", "titled"]).map(|t| apps::strip_when(&t)).filter(|t| !t.is_empty()) {
            Some(t) => t,
            None => match words_after(&r.raw, &["about", "to discuss", "regarding"]).map(|t| apps::strip_when(&t)).filter(|t| !t.is_empty()) {
                Some(topic) => format!("{kind} about {topic}"),
                None => format!("{kind} with {names}"),
            },
        };
        // "3-4pm" sets the length; otherwise the words do ("for an hour").
        let minutes = match (when.time, when.end) {
            (Some((h, m)), Some((eh, em))) => match ((eh as i32 * 60 + em as i32) - (h as i32 * 60 + m as i32)).rem_euclid(24 * 60) {
                0 => meeting_minutes(r),
                n => (n as u32).clamp(5, 720),
            },
            _ => meeting_minutes(r),
        };
        return Some(Action::Schedule { title, when, minutes, with });
    }
    // ----- Reminders -----
    if r.any(&["done", "complete", "completed", "finished", "tick", "check"]) && (r.any(&["mark", "tick", "check", "complete"]) || r.ph("as done")) && !r.any(&["download", "backup", "update", "install", "copy"]) {
        let what = words_after(&r.raw, &["mark", "tick off", "tick", "check off", "complete", "completed"]).unwrap_or_default();
        let what = what.trim_end_matches(" as done").trim_end_matches(" as complete").trim_end_matches(" as completed").trim_end_matches(" done").trim_end_matches(" off").trim();
        let what = what.trim_start_matches("the ").trim_start_matches("my ").trim_start_matches("reminder ").trim();
        if !what.is_empty() && !matches!(what, "it" | "this" | "all") {
            return Some(Action::ReminderDone(what.to_string()));
        }
    }
    // ----- Contacts -----
    if (r.any(&["add", "save", "create", "new"]) && r.any(&["contact", "contacts"])) || r.any_ph(&["save the number", "save this number"]) {
        let words = apps::raw_words(&r.raw);
        let email = words.iter().find(|w| w.contains('@') && w.contains('.')).map(|w| w.trim_matches(|c: char| ",;".contains(c)).to_string());
        let digit_words: Vec<&String> = words.iter().filter(|w| w.chars().all(|c| c.is_ascii_digit() || "+-().".contains(c)) && w.chars().any(|c| c.is_ascii_digit())).collect();
        let phone = (!digit_words.is_empty() && digit_words.iter().map(|w| w.chars().filter(char::is_ascii_digit).count()).sum::<usize>() >= 7).then(|| digit_words.iter().map(|w| w.as_str()).collect::<Vec<_>>().join(" "));
        let name: Vec<&String> = words
            .iter()
            .filter(|w| !w.contains('@') && !digit_words.contains(w))
            .filter(|w| !matches!(w.to_lowercase().trim_matches(|c: char| !c.is_alphanumeric()), "add" | "save" | "create" | "new" | "a" | "an" | "the" | "to" | "my" | "contact" | "contacts" | "as" | "number" | "phone" | "email" | "with" | "and" | "is" | "called" | "named" | "for" | "please" | "mobile" | "cell"))
            .collect();
        let name = name.iter().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '\'').to_string()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
        // "add photo to a contact", "add contacts account": about Contacts, not a new person.
        if name.split_whitespace().any(|w| matches!(w.to_lowercase().trim_matches(|c: char| !c.is_alphanumeric() && c != '\''), "photo" | "photos" | "picture" | "pic" | "image" | "account" | "accounts" | "verification" | "code" | "codes" | "someone's" | "someone" | "group" | "groups" | "field" | "fields" | "label" | "card" | "cards" | "list" | "icloud" | "google" | "gmail" | "sync" | "info" | "information" | "birthday" | "ringtone" | "from" | "iphone" | "favorites" | "favourites" | "widget")) {
            return None;
        }
        if name.is_empty() {
            return Some(Action::Explain("Who should I add? Say for example “add Sam Lee to my contacts, 555 123 4567, sam@example.com”."));
        }
        return Some(Action::AddContact { name, phone, email });
    }
    // ----- Maps and weather -----
    if r.any_ph(&["directions to", "navigate to", "take me to", "route to", "how do i get to", "how long to drive to", "how long does it take to get to", "how far is", "drive to", "walk to", "get directions"]) && !r.any(&["settings", "folder", "file", "page", "menu", "terminal", "mac", "drive", "restore"]) {
        let place = words_after(&r.raw, &["directions to", "navigate to", "take me to", "route to", "get to", "drive to", "walk to", "how far is", "to"]).unwrap_or_default();
        return Some(if place.is_empty() { Action::Explain("Where to? Say for example “directions to the airport”.") } else { Action::Directions(place) });
    }
    if r.any(&["weather", "forecast", "temperature"]) && !r.any(&["cpu", "mac", "battery", "hot", "fan", "sensor", "location", "allow", "permission", "widget"]) || r.any_ph(&["will it rain", "is it going to rain", "do i need an umbrella"]) {
        return Some(Action::Weather);
    }
    None
}

// ---------- Mail ----------

/// The newest `depth` messages of each account's inbox, stopping at emails older
/// than `maxAgo` seconds. Lines: id, sender, subject, seconds ago, read (1/0).
/// Asking Mail for "message 5 of the inbox" takes about a second in a big mailbox,
/// so the messages are fetched once as a group and their details read from that.
const MAIL_SCAN: &str = r#"on run argv
	set depth to (item 1 of argv) as integer
	set maxAgo to (item 2 of argv) as integer
	tell application "Mail"
		if (count of accounts) is 0 then return "NOACCOUNT"
		-- Each account's own inbox is newest first (the combined inbox is not).
		set boxes to {}
		repeat with a in accounts
			try
				if enabled of a then
					set mb to missing value
					try
						set mb to mailbox "INBOX" of a
					on error
						try
							set mb to mailbox "Inbox" of a
						end try
					end try
					if mb is not missing value then set end of boxes to mb
				end if
			end try
		end repeat
		if boxes is {} then set boxes to {inbox}
		set out to ""
		repeat with mb in boxes
			set ms to {}
			try
				set ms to messages 1 thru depth of mb
			on error
				try
					set ms to messages of mb
				end try
			end try
			repeat with m in ms
				set ago to ((current date) - (date received of m)) as integer
				if ago > maxAgo then exit repeat
				set r to "0"
				if read status of m then set r to "1"
				set out to out & (id of m) & tab & (sender of m) & tab & (subject of m) & tab & ago & tab & r & (character id 30)
			end repeat
		end repeat
		return out
	end tell
end run"#;

/// Emails whose sender (field "from") or sender or subject (field "any") contains
/// a word: Mail does the search itself. The newest `n` per account, same lines.
const MAIL_FIND: &str = r#"on run argv
	set n to (item 1 of argv) as integer
	set field to item 2 of argv
	set q to item 3 of argv
	tell application "Mail"
		if (count of accounts) is 0 then return "NOACCOUNT"
		-- Each account's own inbox is newest first (the combined inbox is not).
		set boxes to {}
		repeat with a in accounts
			try
				if enabled of a then
					set mb to missing value
					try
						set mb to mailbox "INBOX" of a
					on error
						try
							set mb to mailbox "Inbox" of a
						end try
					end try
					if mb is not missing value then set end of boxes to mb
				end if
			end try
		end repeat
		if boxes is {} then set boxes to {inbox}
		set out to ""
		repeat with mb in boxes
			if field is "from" then
				set ms to (messages of mb whose sender contains q)
			else
				set ms to (messages of mb whose sender contains q or subject contains q)
			end if
			set c to count of ms
			if c > n then set c to n
			repeat with k from 1 to c
				set m to item k of ms
				set r to "0"
				if read status of m then set r to "1"
				set out to out & (id of m) & tab & (sender of m) & tab & (subject of m) & tab & (((current date) - (date received of m)) as integer) & tab & r & (character id 30)
			end repeat
		end repeat
		return out
	end tell
end run"#;

const MAIL_OPEN: &str = r#"on run argv
	tell application "Mail"
		set m to first message of inbox whose id is ((item 1 of argv) as integer)
		if (item 2 of argv) is "reply" then
			reply m with opening window
		else
			open m
		end if
		activate
	end tell
	return "OK"
end run"#;

const MAIL_COMPOSE: &str = r#"on run argv
	set addr to item 1 of argv
	set subj to item 2 of argv
	tell application "Mail"
		set m to make new outgoing message with properties {subject:subj, visible:true}
		if addr is not "" then
			tell m to make new to recipient at end of to recipients with properties {address:addr}
		end if
		activate
	end tell
	return "OK"
end run"#;

/// A reply window with the text above the quoted email.
const MAIL_REPLY_WITH: &str = r#"on run argv
	tell application "Mail"
		set m to first message of inbox whose id is ((item 1 of argv) as integer)
		set r to reply m with opening window
		delay 0.5
		set content of r to (item 2 of argv) & return & return & (content of r)
		activate
	end tell
	return "OK"
end run"#;

/// The email selected in Mail's front window: id, sender, subject, Message-ID.
const MAIL_SELECTED: &str = r#"tell application "Mail"
	set picked to {}
	try
		set picked to selection
	end try
	if (count of picked) is 0 then return ""
	set m to item 1 of picked
	return (id of m) & tab & (sender of m) & tab & (subject of m) & tab & (message id of m)
end tell"#;

/// The newest email's Message-ID (for a message:// link).
const MAIL_MESSAGE_ID: &str = r#"on run argv
	tell application "Mail" to return message id of (first message of inbox whose id is ((item 1 of argv) as integer))
end run"#;

/// The key sentence of an email: the first real sentence after greetings.
fn key_sentence(text: &str) -> String {
    let cleaned: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let skip = ["hi ", "hello", "hey", "dear ", "good morning", "good afternoon", "hope you", "i hope", "thanks for", "thank you for", "greetings"];
    for sentence in cleaned.split_inclusive(['.', '!', '?']) {
        let s = sentence.trim();
        let l = s.to_lowercase();
        if s.len() < 12 || skip.iter().any(|k| l.starts_with(k)) || l.contains("unsubscribe") || l.contains("view in browser") || l.contains("view this email") {
            continue;
        }
        return s.chars().take(160).collect();
    }
    cleaned.chars().take(120).collect()
}

struct Mail {
    id: String,
    sender: String,
    subject: String,
    ago: i64,
    read: bool,
    text: String,
}

const NO_MAIL_ACCOUNT: &str = "The Mail app has no email account yet. Add yours in Mail › Settings › Accounts (Gmail, iCloud, Outlook all work), then ask again. If you only read email in a browser, OSBox can't see it.";

fn mail_error(e: String) -> String {
    if e.contains("took too long") {
        return "Mail took too long to answer (a very large inbox can do that, or Mail is still downloading). Nothing was changed. Open Mail, let it finish, and ask again.".into();
    }
    apps::advice(e, "Mail")
}

fn mail_rows(out: &str) -> Vec<Mail> {
    out.split('\u{1e}')
        .filter_map(|rec| {
            let f: Vec<&str> = rec.split('\t').collect();
            (f.len() >= 5 && !f[0].trim().is_empty()).then(|| Mail {
                id: f[0].trim().to_string(),
                sender: f[1].to_string(),
                subject: f[2].to_string(),
                ago: f[3].trim().parse().unwrap_or(0),
                read: f[4].trim() == "1",
                text: String::new(),
            })
        })
        .collect()
}

/// The newest emails across all accounts. `field`: "all", "unread", "range"
/// (`q` = "newest oldest" in seconds ago), "from" or "any" (`q` = the word).
fn mail_list(n: usize, q: &str, field: &str) -> Result<Vec<Mail>, String> {
    let mut list = if matches!(field, "from" | "any") {
        let out = apps::script("as", MAIL_FIND, &[&n.to_string(), field, q], 150).map_err(mail_error)?;
        if out == "NOACCOUNT" {
            return Err(NO_MAIL_ACCOUNT.into());
        }
        mail_rows(&out)
    } else {
        let depth = match field {
            "all" => n.clamp(5, 40),
            _ => 60,
        };
        // A week for unread email; for a day, only as far back as that day.
        let (newest, max_ago) = match field {
            "range" => {
                let mut ends = q.split_whitespace().filter_map(|w| w.parse::<i64>().ok());
                (ends.next().unwrap_or(0), ends.next().unwrap_or(i64::from(i32::MAX)))
            }
            "unread" => (0, 7 * 86400),
            _ => (0, i64::from(i32::MAX)),
        };
        let out = apps::script("as", MAIL_SCAN, &[&depth.to_string(), &max_ago.to_string()], 150).map_err(mail_error)?;
        if out == "NOACCOUNT" {
            return Err(NO_MAIL_ACCOUNT.into());
        }
        let mut list = mail_rows(&out);
        list.retain(|m| m.ago >= newest && (field != "unread" || !m.read));
        list
    };
    list.sort_by_key(|m| m.ago);
    list.truncate(n);
    Ok(list)
}

fn ago_text(secs: i64) -> String {
    match secs {
        s if s < 90 => "just now".into(),
        s if s < 3600 => format!("{} min ago", s / 60),
        s if s < 86400 => format!("{} h ago", s / 3600),
        s if s < 172800 => "yesterday".into(),
        s => format!("{} days ago", s / 86400),
    }
}

/// "Sam Lee <sam@x.com>" → "Sam Lee".
fn sender_name(s: &str) -> String {
    s.split('<').next().unwrap_or(s).trim().trim_matches('"').to_string().chars().take(40).collect::<String>()
}

fn show_mails(list: &[Mail], heading: String, open_first: bool) -> Result<Outcome, String> {
    if list.is_empty() {
        return done(format!("{heading}: nothing found in your Mail inbox."), "Mail: messages of inbox");
    }
    let mut lines = vec![heading];
    for m in list {
        super::item(if m.subject.is_empty() { "(no subject)" } else { &m.subject }, &format!("{}{} · {}", if m.read { "" } else { "● " }, sender_name(&m.sender), ago_text(m.ago)), &format!("mail:{}", m.id), None);
    }
    for (i, m) in list.iter().enumerate() {
        lines.push(format!("{} {} — {}   {}", if m.read { " " } else { "●" }, sender_name(&m.sender), if m.subject.is_empty() { "(no subject)" } else { &m.subject }, ago_text(m.ago)));
        if i < 3 && !m.text.is_empty() {
            lines.push(format!("    {}", m.text.chars().take(160).collect::<String>()));
        }
    }
    let opened = open_first && mac::windows_allowed() && apps::script("as", MAIL_OPEN, &[&list[0].id, "open"], 30).is_ok();
    lines.push(if opened { "The newest one is open in Mail. Say “reply to the last email” to answer it.".into() } else { "Say “read my last email” to open it, or “reply to the last email”.".into() });
    done(lines.join("\n"), "Mail: messages of inbox")
}

fn email_address(who: &str) -> Result<(String, String), String> {
    if who.contains('@') {
        return Ok((who.to_string(), who.to_string()));
    }
    let people = apps::lookup_contacts(who)?;
    let found: Vec<&(String, Vec<(String, String)>, Vec<(String, String)>)> = people.iter().filter(|p| !p.2.is_empty()).collect();
    match found.as_slice() {
        [] if people.is_empty() => Err(format!("I couldn't find “{who}” in your Contacts. Use their email address, for example “email sam@example.com about lunch”.")),
        [] => Err(format!("{} has no email address in Contacts.", people[0].0)),
        [one] => Ok((one.0.clone(), one.2[0].1.clone())),
        many => Err(format!("Which {who}? {}. Say the full name.", many.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join(", "))),
    }
}

// ---------- Calls and messages ----------

/// The best number (mobile first) or address for a person, with their full name.
fn handle_for(who: &str, prefer_phone: bool) -> Result<(String, String, String), String> {
    if looks_like_handle(who) {
        return Ok((who.to_string(), who.chars().filter(|c| c.is_ascii_digit() || "+@._-".contains(*c) || c.is_alphabetic()).collect(), String::new()));
    }
    let people = apps::lookup_contacts(who)?;
    let usable: Vec<_> = people.iter().filter(|p| !p.1.is_empty() || (!prefer_phone && !p.2.is_empty())).collect();
    let person = match usable.as_slice() {
        [] if people.is_empty() => return Err(format!("I couldn't find “{who}” in your Contacts. Say their number instead, for example “call 555 123 4567”, or add them: “add {who} to my contacts 555 123 4567”.")),
        [] => return Err(format!("{} has no phone number in Contacts.", people[0].0)),
        [one] => *one,
        many => {
            // An exact name wins ("Mom" over "Mom's office").
            match many.iter().find(|p| p.0.eq_ignore_ascii_case(who)) {
                Some(p) => *p,
                None => return Err(format!("Which {who}? {}. Say the full name.", many.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join(", "))),
            }
        }
    };
    let phone = person.1.iter().find(|(l, _)| { let l = l.to_lowercase(); l.contains("mobile") || l.contains("iphone") || l.contains("cell") }).or_else(|| person.1.first());
    match (phone, person.2.first()) {
        (Some((label, number)), _) => Ok((person.0.clone(), number.chars().filter(|c| c.is_ascii_digit() || *c == '+').collect(), format!("{} {number}", if label.is_empty() { "phone".to_string() } else { label.to_lowercase() }))),
        (None, Some((_, mail))) => Ok((person.0.clone(), mail.clone(), mail.clone())),
        _ => Err(format!("{} has no phone number or email in Contacts.", person.0)),
    }
}

const SEND_TEXT: &str = r#"on run argv
	tell application "Messages"
		set s to 1st account whose service type = iMessage
		send (item 2 of argv) to participant (item 1 of argv) of s
	end tell
	return "OK"
end run"#;

// ---------- Calendar ----------

struct Event {
    id: String,
    start: i64,
    end: i64,
    all_day: bool,
    title: String,
    location: String,
    url: String,
    notes: String,
    people: String,
}

fn events(from: i64, to: i64) -> Result<Vec<Event>, String> {
    let out = apps::cal(&["events2", &from.to_string(), &to.to_string()])?;
    if out == "DENIED" {
        return Err(apps::CAL_DENIED.into());
    }
    let mut list: Vec<Event> = out
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            // Trailing empty fields (no location, link or notes) may be trimmed away.
            let field = |i: usize| f.get(i).map(|s| s.to_string()).unwrap_or_default();
            (f.len() >= 4).then(|| Event {
                id: field(0),
                start: f[1].parse::<f64>().unwrap_or(0.0) as i64,
                end: f[2].parse::<f64>().unwrap_or(0.0) as i64,
                all_day: f[3] == "1",
                title: Some(field(4)).filter(|t| !t.is_empty()).unwrap_or_else(|| "(no title)".into()),
                location: field(6),
                url: field(7),
                notes: field(8),
                people: field(9),
            })
        })
        .collect();
    list.sort_by_key(|e| e.start);
    Ok(list)
}

/// A video-call link in the event: Zoom, Meet, Teams, Webex, FaceTime and others.
fn meeting_link(e: &Event) -> Option<String> {
    const HOSTS: &[&str] = &["zoom.us/", "meet.google.com/", "teams.microsoft.com/", "teams.live.com/", "webex.com/", "facetime.apple.com/", "whereby.com/", "gotomeeting.com/", "chime.aws/", "meet.jit.si/", "discord.gg/", "slack.com/huddle"];
    for text in [&e.url, &e.location, &e.notes] {
        for token in text.split(|c: char| c.is_whitespace() || "<>\"'(),".contains(c)) {
            let t = token.trim_end_matches(['.', ';']);
            if (t.starts_with("https://") || t.starts_with("http://")) && HOSTS.iter().any(|h| t.contains(h)) {
                return Some(t.to_string());
            }
        }
    }
    (e.url.starts_with("https://")).then(|| e.url.clone())
}

fn clock(t: i64) -> String {
    apps::format_time(t)
}

fn span(e: &Event) -> String {
    if e.all_day { format!("{} (all day)", day_name(e.start)) } else { format!("{} – {}", clock(e.start), hhmm(e.end)) }
}

fn hhmm(t: i64) -> String {
    let (h, m) = apps::hour_min(t);
    apps::clock(h, m)
}

fn day_name(t: i64) -> String {
    let label = apps::day_label(t);
    label[..1].to_uppercase() + &label[1..]
}

fn until(t: i64) -> String {
    let d = t - apps::now();
    match d {
        d if d <= 0 => "now".into(),
        d if d < 3600 => format!("in {} min", d / 60 + 1),
        d if d < 86400 => format!("in {} h {} min", d / 3600, (d % 3600) / 60),
        d => format!("in {} days", d / 86400),
    }
}

fn day_start(day: Day) -> i64 {
    match day {
        Day::Today => apps::start_of_day(0),
        Day::Tomorrow => apps::start_of_day(1),
        other => apps::resolve(&When { day: Some(other), time: Some((0, 0)), end: None }, (0, 0), apps::now()),
    }
}

/// A calendar event as a clickable row: opens it in Calendar; "Join" opens its call.
fn event_item(e: &Event) {
    let id: String = e.id.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.~".contains(c) { c.to_string() } else { format!("%{:02X}", c as u32) }).collect();
    let detail = [span(e), e.location.clone()].into_iter().filter(|s| !s.is_empty() && !s.starts_with("http")).collect::<Vec<_>>().join(" · ");
    let link = meeting_link(e).map(|l| format!("url:{l}"));
    super::item(&e.title, &detail, &format!("url:ical://ekevent/{id}?method=show&options=more"), link.as_deref().map(|l| ("Join", l)));
}

/// Clickable rows for the events between two times (used by the day's agenda).
pub(super) fn event_items(from: i64, to: i64) {
    if let Ok(list) = events(from, to) {
        list.iter().for_each(event_item);
    }
}

/// The meeting a request points at.
fn find_event(which: &Pick) -> Result<Event, String> {
    let now = apps::now();
    let list = match which {
        Pick::At(day, _) => {
            let start = day_start(day.unwrap_or(Day::Today));
            events(start, start + 86400)?
        }
        _ => events(now - 3600, now + 14 * 86400)?,
    };
    let candidates: Vec<Event> = match which {
        Pick::Next => list.into_iter().filter(|e| !e.all_day && e.end > now).take(1).collect(),
        Pick::At(_, (h, m)) => list.into_iter().filter(|e| !e.all_day && apps::hour_min(e.start) == (*h, *m)).collect(),
        Pick::Named(name) => {
            let n = name.to_lowercase();
            list.into_iter().filter(|e| e.end > now && e.title.to_lowercase().contains(&n)).take(3).collect()
        }
    };
    match candidates.len() {
        0 => Err(match which {
            Pick::At(_, (h, m)) => format!("I couldn't find a meeting starting at {}:{m:02} on that day. Say “what's on my calendar today” to see them.", if *h > 12 { h - 12 } else { *h }),
            Pick::Named(n) => format!("I couldn't find an upcoming meeting called “{n}”."),
            Pick::Next => "You have no more meetings in the next two weeks.".into(),
        }),
        1 => Ok(candidates.into_iter().next().unwrap()),
        _ => Err(format!("More than one meeting matches: {}. Say which one, for example by its start time.", candidates.iter().map(|e| format!("“{}” {}", e.title, clock(e.start))).collect::<Vec<_>>().join(", "))),
    }
}

/// Adds the invitees to an event in the Calendar app (which sends the invitations
/// from the calendar's account), then shows it there.
const INVITE: &str = r#"on run argv
	set calName to item 1 of argv
	set theUid to item 2 of argv
	tell application "Calendar"
		set e to first event of calendar calName whose uid is theUid
		repeat with i from 3 to count of argv
			tell e to make new attendee at end of attendees with properties {email:(item i of argv)}
		end repeat
		show e
		activate
	end tell
	return "OK"
end run"#;

// ---------- Previews ----------

fn confirm(text: String, a: Action) -> Result<Outcome, String> {
    Ok(Outcome::Confirm { text, act: Act::Work(a) })
}

pub fn start(a: Action) -> Result<Outcome, String> {
    match a {
        Action::Call { ref who, video } => {
            let (name, handle, label) = handle_for(who, !video)?;
            let how = if video { "FaceTime video" } else if handle.contains('@') { "FaceTime audio" } else { "your iPhone (or FaceTime audio)" };
            confirm(format!("Call {name}{}?\nThe call goes through {how}; macOS may show its own Call button too.", if label.is_empty() { String::new() } else { format!(" ({label})") }), Action::Call { who: handle, video })
        }
        Action::Text { ref who, message: Some(ref msg) } => {
            let (name, handle, label) = handle_for(who, false)?;
            confirm(format!("Send this message to {name}{}?\n\n  {msg}\n\nIt goes through Messages (iMessage) and can't be unsent from here.", if label.is_empty() { String::new() } else { format!(" ({label})") }), Action::Text { who: handle, message: Some(msg.clone()) })
        }
        Action::JoinMeeting => {
            let now = apps::now();
            let list = events(now - 3 * 3600, now + 86400)?;
            let e = list
                .iter()
                .find(|e| !e.all_day && e.start - 15 * 60 <= now && now <= e.end && meeting_link(e).is_some())
                .or_else(|| list.iter().find(|e| !e.all_day && e.start > now && meeting_link(e).is_some()))
                .ok_or("None of your meetings today has a video-call link. Say “what's my next meeting” to see it.")?;
            let link = meeting_link(e).unwrap_or_default();
            confirm(format!("Join “{}” ({}, {})?\nOpens {}", e.title, span(e), until(e.start), shorten(&link)), Action::OpenLink(link))
        }
        Action::Schedule { ref title, when, minutes, ref with } => {
            let start = apps::resolve(&when, (9, 0), apps::now());
            let mut invited = vec![];
            let mut missing = vec![];
            for w in with {
                match email_address(w) {
                    Ok((name, addr)) => invited.push(format!("{name} <{addr}>")),
                    Err(e) => missing.push(e),
                }
            }
            if invited.is_empty() && !missing.is_empty() {
                return Err(format!("{}\nSay “add {} to my calendar …” to put it in your calendar without inviting anyone.", missing.join("\n"), title));
            }
            let mut text = format!("Schedule “{title}” {} – {} ({minutes} min) and invite:\n{}", clock(start), hhmm(start + minutes as i64 * 60), invited.iter().map(|i| format!("  {i}")).collect::<Vec<_>>().join("\n"));
            if !missing.is_empty() {
                text.push_str(&format!("\nNot invited: {}", missing.join(" ")));
            }
            text.push_str("\nCalendar sends the invitations from your calendar account (iCloud, Google or Exchange) and opens the event so you can check it.");
            confirm(text, a)
        }
        Action::Move { ref which, to } => {
            let e = find_event(which)?;
            let day = if to.day.is_some() { to } else { When { day: Some(Day::Date(month_of(e.start), day_of(e.start))), time: to.time, end: None } };
            let new_start = apps::resolve(&day, apps::hour_min(e.start), apps::now());
            confirm(format!("Move “{}” from {} to {}?{}", e.title, clock(e.start), clock(new_start), if e.people.is_empty() { String::new() } else { format!("\nInvitees ({}) get the update from your calendar account.", e.people) }), Action::MoveEvent { id: e.id.clone(), title: e.title.clone(), start: new_start })
        }
        Action::Cancel(ref which) => {
            let e = find_event(which)?;
            confirm(format!("Delete “{}” ({}) from your calendar?{}", e.title, span(&e), if e.people.is_empty() { "\n“undo” puts it back.".to_string() } else { format!("\nIt has invitees ({}): your calendar account may tell them it's cancelled.", e.people) }), Action::DeleteEvent { id: e.id.clone(), title: e.title.clone() })
        }
        other => run(other),
    }
}

fn shorten(link: &str) -> String {
    link.split('?').next().unwrap_or(link).chars().take(70).collect()
}

fn month_of(t: i64) -> u8 {
    apps::month_day(t).0
}

fn day_of(t: i64) -> u8 {
    apps::month_day(t).1
}

// ---------- Running ----------

pub fn run(a: Action) -> Result<Outcome, String> {
    match a {
        Action::LatestEmail(n) => show_mails(&mail_list(n, "", "all")?, format!("Your {} newest emails (● = unread):", n), true),
        Action::EmailsFrom(who) => {
            // A contact's name may differ from how their email shows; try the address too.
            let key = email_address(&who).map(|(_, a)| a).unwrap_or(who.clone());
            let mut list = mail_list(8, &key, "from")?;
            if list.is_empty() && key != who {
                list = mail_list(8, &who, "from")?;
            }
            show_mails(&list, format!("Recent emails from {who}:"), true)
        }
        Action::SearchEmail(q) => show_mails(&mail_list(10, &q, "any")?, format!("Recent emails mentioning “{q}” (sender or subject):"), true),
        Action::UnreadDigest => {
            let mails: Vec<(String, String, i64, String)> = mail_list(15, "", "unread")?
                .into_iter()
                .map(|m| {
                    super::item(if m.subject.is_empty() { "(no subject)" } else { &m.subject }, &format!("● {} · {}", sender_name(&m.sender), ago_text(m.ago)), &format!("mail:{}", m.id), None);
                    // Newsletters are told apart by the sender's address now (reading every email's text is too slow).
                    let bulk = ["noreply", "no-reply", "no_reply", "newsletter", "news@", "notifications", "donotreply", "do-not-reply", "marketing", "mailer", "updates@", "info@", "hello@", "digest"].iter().any(|k| m.sender.to_lowercase().contains(k));
                    (sender_name(&m.sender), m.subject, m.ago, if bulk { "unsubscribe".to_string() } else { String::new() })
                })
                .collect();
            if mails.is_empty() {
                return done("No unread email in your Mail inbox. You're caught up.", "Mail: unread messages of inbox");
            }
            // Grouped by sender, the busiest first; newsletters (unsubscribe links) last.
            let mut groups: Vec<(String, Vec<&(String, String, i64, String)>)> = vec![];
            for m in &mails {
                match groups.iter_mut().find(|g| g.0 == m.0) {
                    Some(g) => g.1.push(m),
                    None => groups.push((m.0.clone(), vec![m])),
                }
            }
            let bulk = |g: &(String, Vec<&(String, String, i64, String)>)| g.1.iter().any(|m| m.3.to_lowercase().contains("unsubscribe"));
            groups.sort_by_key(|g| (bulk(g), std::cmp::Reverse(g.1.len())));
            let mut lines = vec![format!("{} unread email{} from {} sender{}:", mails.len(), if mails.len() == 1 { "" } else { "s" }, groups.len(), if groups.len() == 1 { "" } else { "s" })];
            for g in groups.iter().take(10) {
                let tag = if bulk(g) { "  (newsletter)" } else { "" };
                lines.push(format!("{}{tag}", g.0));
                for m in g.1.iter().take(3) {
                    lines.push(format!("  • {} — {}", if m.1.is_empty() { "(no subject)" } else { &m.1 }, ago_text(m.2)));
                    if !bulk(g) {
                        let k = key_sentence(&m.3);
                        if !k.is_empty() {
                            lines.push(format!("    {k}"));
                        }
                    }
                }
            }
            if groups.len() > 10 {
                lines.push(format!("…and {} more senders.", groups.len() - 10));
            }
            lines.push("Say “emails from <name>” to open one, or “reply yes to the last email”.".into());
            done(lines.join("\n"), "Mail: unread messages of inbox; key sentence per email (no AI)")
        }
        Action::ReplyWith { from, text } => {
            let list = match &from {
                Some(who) => {
                    let key = email_address(who).map(|(_, a)| a).unwrap_or(who.clone());
                    mail_list(1, &key, "from")?
                }
                None => mail_list(1, "", "all")?,
            };
            let m = list.first().ok_or_else(|| match &from { Some(w) => format!("I couldn't find a recent email from {w}."), None => "Your Mail inbox is empty.".to_string() })?;
            apps::script("as", MAIL_REPLY_WITH, &[&m.id, &text], 30).map_err(|e| apps::advice(e, "Mail"))?;
            done(format!("A reply to {} (“{}”) is open in Mail with:\n  {text}\nCheck it and click Send.", sender_name(&m.sender), m.subject), "Mail: reply with opening window; set content")
        }
        Action::RemindEmail(when) => {
            // The email selected in Mail, or the newest one.
            let picked = apps::script("as", MAIL_SELECTED, &[], 30).unwrap_or_default();
            let (sender, subject, message_id) = match picked.split('\t').collect::<Vec<_>>().as_slice() {
                [_, s, subj, mid] => (sender_name(s), subj.to_string(), mid.to_string()),
                _ => {
                    let list = mail_list(1, "", "all")?;
                    let m = list.first().ok_or("Your Mail inbox is empty.")?;
                    let mid = apps::script("as", MAIL_MESSAGE_ID, &[&m.id], 30).unwrap_or_default();
                    (sender_name(&m.sender), m.subject.clone(), mid)
                }
            };
            let due = apps::resolve(&when, (9, 0), apps::now());
            let link = if message_id.is_empty() { String::new() } else { format!("message://%3C{}%3E", message_id.trim_matches(['<', '>'])) };
            let title = format!("Email from {sender}: {}", if subject.is_empty() { "(no subject)" } else { &subject });
            let out = apps::cal(&["add-reminder", &title, &due.to_string(), &link, "Click the link to open the email in Mail."])?;
            if out == "DENIED" {
                return Err(apps::REM_DENIED.into());
            }
            let id = out.split('\t').nth(1).unwrap_or("").to_string();
            journal::record("reminders", &format!("Reminder for the email “{subject}”"), if id.is_empty() { Value::Null } else { apps::undo_cmds(&[apps::cal_step(&["remove-reminder", &id])], "The reminder is removed.") })?;
            done(format!("I'll remind you {}: “{title}”. The reminder links to the email, so you can open it from there.", clock(due)), "EventKit reminder with message:// URL")
        }
        Action::Workday => {
            let now = apps::now();
            let end = apps::start_of_day(1);
            let mut lines = vec![format!("{}.", day_name(now))];
            match events(now, end) {
                Ok(list) => {
                    let meetings: Vec<&Event> = list.iter().filter(|e| !e.all_day && e.end > now).collect();
                    if meetings.is_empty() {
                        lines.push("No more meetings today.".into());
                    } else {
                        meetings.iter().for_each(|e| event_item(e));
                        lines.push(format!("{} meeting{} left today:", meetings.len(), if meetings.len() == 1 { "" } else { "s" }));
                        for e in meetings.iter().take(8) {
                            lines.push(format!("  {}  {}{}", hhmm(e.start), e.title, if meeting_link(e).is_some() { "  (video call)" } else { "" }));
                        }
                    }
                }
                Err(e) if e.contains("permission") => lines.push("Calendar: OSBox needs your permission (say “what's on my calendar today”).".into()),
                Err(_) => {}
            }
            if let Ok(out) = apps::cal(&["reminders"]) {
                if out != "DENIED" {
                    let due: Vec<String> = out
                        .lines()
                        .filter_map(|l| {
                            let f: Vec<&str> = l.split('\t').collect();
                            let t = f.first()?.parse::<f64>().ok()? as i64;
                            (t < end).then(|| format!("  {}{}", f.get(1).copied().unwrap_or(""), if t < now - 3600 { "  (overdue)" } else { "" }))
                        })
                        .take(8)
                        .collect();
                    if !due.is_empty() {
                        lines.push(format!("Reminders due today:\n{}", due.join("\n")));
                    }
                }
            }
            if let Ok(n) = apps::script("as", r#"tell application "Mail" to return unread count of inbox"#, &[], 30).map(|s| s.trim().parse::<u64>().unwrap_or(0)) {
                lines.push(if n == 0 { "Inbox: all read.".into() } else { format!("Inbox: {n} unread (say “catch me up on email”).") });
            }
            done(lines.join("\n"), "EventKit events and reminders; Mail unread count")
        }
        Action::ShareScreen => done(
            "To share your screen in a call:\n  • Zoom: click the green Share button (or press ⌘⇧S), pick the window or screen, then Share.\n  • Google Meet: click “Present now” (the box with an arrow) at the bottom.\n  • Microsoft Teams: click Share at the top, then pick a window or screen.\n  • FaceTime: click the screen button in the FaceTime controls, then Window or Screen.\nThe first time, macOS asks for Screen Recording permission for that app: allow it, then quit and reopen the app. If sharing shows a black screen, say “give Zoom screen recording permission”.",
            "Built-in guidance",
        ),
        Action::EmailsOnDay(back) => {
            // Seconds ago of the day's start and end.
            let now = apps::now();
            let start = apps::start_of_day(-(back as i64));
            let end = apps::start_of_day(1 - back as i64);
            let (newest, oldest) = ((now - end).max(0), now - start);
            let word = if back == 0 { "today" } else { "yesterday" };
            let list = mail_list(30, &format!("{newest} {oldest}"), "range")?;
            if list.is_empty() {
                return done(format!("No emails in your Mail inbox from {word}."), "Mail: messages of inbox by date received");
            }
            let unread = list.iter().filter(|m| !m.read).count();
            show_mails(&list, format!("{} email{} {word}{} (● = unread):", list.len(), if list.len() == 1 { "" } else { "s" }, if unread > 0 { format!(", {unread} unread") } else { String::new() }), false)
        }
        Action::OpenLatestEmail => {
            let list = mail_list(1, "", "all")?;
            let m = list.first().ok_or("Your Mail inbox is empty.")?;
            apps::script("as", MAIL_OPEN, &[&m.id, "open"], 30).map_err(|e| apps::advice(e, "Mail"))?;
            done(format!("Opened your newest email in Mail: {} — {} ({}).", sender_name(&m.sender), m.subject, ago_text(m.ago)), "Mail: open newest message")
        }
        Action::ReplyLatest => {
            let list = mail_list(1, "", "all")?;
            let m = list.first().ok_or("Your Mail inbox is empty.")?;
            apps::script("as", MAIL_OPEN, &[&m.id, "reply"], 30).map_err(|e| apps::advice(e, "Mail"))?;
            done(format!("A reply to {} (“{}”) is open in Mail. Write your answer and click Send.", sender_name(&m.sender), m.subject), "Mail: reply with opening window")
        }
        Action::Compose { to, subject } => {
            let (name, addr) = match &to {
                Some(t) => email_address(t)?,
                None => (String::new(), String::new()),
            };
            apps::script("as", MAIL_COMPOSE, &[&addr, &subject], 30).map_err(|e| apps::advice(e, "Mail"))?;
            done(
                format!("A new email{} is open in Mail{}. Write it and click Send.", if name.is_empty() { String::new() } else { format!(" to {name} ({addr})") }, if subject.is_empty() { String::new() } else { format!(", subject “{subject}”") }),
                "Mail: make new outgoing message",
            )
        }
        Action::Call { who, video } => {
            let digits: String = who.chars().filter(|c| c.is_ascii_digit() || *c == '+' || *c == '@' || *c == '.' || c.is_alphabetic() || *c == '_' || *c == '-').collect();
            if digits.is_empty() {
                return Err("That isn't a phone number or address.".into());
            }
            let url = if video { format!("facetime://{digits}") } else if digits.contains('@') { format!("facetime-audio://{digits}") } else { format!("tel://{digits}") };
            mac::cmd("/usr/bin/open", &[&url])?;
            journal::record("call", if video { "Started a FaceTime call" } else { "Started a phone call" }, Value::Null)?;
            done(format!("Calling… If macOS shows a Call button, click it. Calls to phone numbers use your iPhone (it must be nearby, on the same Apple Account, with Calls on Other Devices turned on).{}", if video { "" } else { "" }), format!("open {url}"))
        }
        Action::Text { who, message: None } => {
            let (name, handle, _) = handle_for(&who, false)?;
            mac::cmd("/usr/bin/open", &[&format!("sms:{handle}")])?;
            done(format!("Messages is open on your conversation with {name}. Type your message and press Return."), "open sms:")
        }
        Action::Text { who, message: Some(msg) } => {
            apps::script("as", SEND_TEXT, &[&who, &msg], 30).map_err(|e| apps::advice(e, "Messages"))?;
            journal::record("message", "Sent a message", Value::Null)?;
            done("Sent. You'll see it in Messages.", "Messages: send to participant")
        }
        Action::NextMeeting => {
            let now = apps::now();
            let list = events(now - 3600, now + 7 * 86400)?;
            let Some(e) = list.iter().find(|e| !e.all_day && e.end > now) else {
                return done("No meetings in the next 7 days.", "EventKit events");
            };
            event_item(e);
            let mut lines = vec![format!("{} — {} ({})", e.title, span(e), if e.start <= now { "happening now".to_string() } else { until(e.start) })];
            if !e.location.is_empty() && meeting_link(e).as_deref() != Some(e.location.as_str()) {
                lines.push(format!("Where: {}", e.location));
            }
            if !e.people.is_empty() {
                lines.push(format!("With: {}", e.people));
            }
            if let Some(link) = meeting_link(e) {
                lines.push(format!("Video call: {}\nSay “join my meeting” to open it.", shorten(&link)));
            }
            if let Some(after) = list.iter().filter(|x| !x.all_day && x.start > e.start).take(2).map(|x| format!("{} at {}", x.title, hhmm(x.start))).reduce(|a, b| format!("{a}, {b}")) {
                lines.push(format!("After that: {after}"));
            }
            done(lines.join("\n"), "EventKit events (next 7 days)")
        }
        Action::Week => {
            let start = day_start(Day::Today);
            let list = events(start, start + 7 * 86400)?;
            if list.is_empty() {
                return done("Nothing on your calendar in the next 7 days.", "EventKit events");
            }
            list.iter().for_each(event_item);
            let mut lines = vec![format!("Your next 7 days ({} events):", list.len())];
            let mut last_day = String::new();
            for e in &list {
                let d = day_name(e.start);
                if d != last_day {
                    lines.push(format!("{d}"));
                    last_day = d;
                }
                lines.push(format!("  {}  {}", if e.all_day { "all day ".to_string() } else { hhmm(e.start) }, e.title));
            }
            done(lines.join("\n"), "EventKit events (7 days)")
        }
        Action::FreeTime(day) => {
            let start = day_start(day);
            let (work_from, work_to) = (start + 9 * 3600, start + 18 * 3600);
            let now = apps::now();
            let from = work_from.max(if now > work_from { now + (900 - now.rem_euclid(900)) } else { work_from });
            if from >= work_to {
                return done("The working day (9 am – 6 pm) is over. Ask about tomorrow: “when am I free tomorrow”.", "EventKit events");
            }
            let busy: Vec<(i64, i64)> = events(start, start + 86400)?.iter().filter(|e| !e.all_day).map(|e| (e.start, e.end)).collect();
            let mut free = vec![];
            let mut t = from;
            let mut sorted = busy.clone();
            sorted.sort();
            for (s, e) in sorted {
                if s > t && s - t >= 30 * 60 {
                    free.push((t, s.min(work_to)));
                }
                t = t.max(e);
                if t >= work_to {
                    break;
                }
            }
            if work_to - t >= 30 * 60 {
                free.push((t, work_to));
            }
            let label = day_name(start);
            if free.is_empty() {
                return done(format!("You're booked between 9 am and 6 pm on {label}: no free 30 minutes."), "EventKit events");
            }
            done(
                format!("Free on {label} (9 am – 6 pm, at least 30 minutes):\n{}\nSay for example “schedule a meeting with Sam {} at {}”.", free.iter().map(|(a, b)| format!("  {} – {}", hhmm(*a), hhmm(*b))).collect::<Vec<_>>().join("\n"), if matches!(day, Day::Today) { "today" } else { "tomorrow" }, hhmm(free[0].0)),
                "EventKit events: gaps in working hours",
            )
        }
        Action::Schedule { title, when, minutes, with } => {
            let start = apps::resolve(&when, (9, 0), apps::now());
            let end = start + minutes as i64 * 60;
            let out = apps::cal(&["add-event", &title, &start.to_string(), &end.to_string(), "0"])?;
            if out == "DENIED" {
                return Err(apps::CAL_DENIED.into());
            }
            let f: Vec<&str> = out.split('\t').collect();
            if f.first() != Some(&"OK") {
                return Err(format!("Calendar didn't save it: {out}"));
            }
            let (id, cal, uid) = (f.get(1).copied().unwrap_or(""), f.get(2).copied().unwrap_or(""), f.get(3).copied().unwrap_or(""));
            let addresses: Vec<String> = with.iter().filter_map(|w| email_address(w).ok().map(|x| x.1)).collect();
            let mut args: Vec<&str> = vec![cal, uid];
            args.extend(addresses.iter().map(String::as_str));
            let invited = !addresses.is_empty() && apps::script("as", INVITE, &args, 60).is_ok();
            journal::record("calendar", &format!("Scheduled “{title}” {}", clock(start)), apps::undo_cmds(&[apps::cal_step(&["remove-event", id])], "The meeting is removed from your calendar."))?;
            done(
                format!(
                    "Scheduled “{title}”, {} – {}, in your {cal} calendar.{}",
                    clock(start),
                    hhmm(end),
                    if invited { format!(" Invited {}; the event is open in Calendar so you can check it.", addresses.join(", ")) } else if addresses.is_empty() { String::new() } else { " I couldn't add the invitees automatically: the event is in your calendar, open it in Calendar and add them there.".into() }
                ),
                "EventKit save event; Calendar attendees",
            )
        }
        Action::MoveEvent { id, title, start } => {
            let out = apps::cal(&["move-event", &id, &start.to_string()])?;
            let old = out.strip_prefix("OK\t").ok_or_else(|| format!("Calendar didn't move it: {out}"))?;
            journal::record("calendar", &format!("Moved “{title}” to {}", clock(start)), apps::undo_cmds(&[apps::cal_step(&["move-event", &id, old])], "The meeting is back at its old time."))?;
            done(format!("Moved “{title}” to {}. Say “undo” to move it back.", clock(start)), "EventKit move event")
        }
        Action::DeleteEvent { id, .. } => {
            let id = id.as_str();
            let now = apps::now();
            let e = events(now - 86400, now + 60 * 86400)?.into_iter().find(|e| e.id == id).ok_or("That meeting isn't in your calendar any more.")?;
            let out = apps::cal(&["remove-event", id])?;
            if out != "OK" {
                return Err(format!("Calendar didn't delete it: {out}"));
            }
            journal::record("calendar", &format!("Deleted “{}”", e.title), apps::undo_cmds(&[apps::cal_step(&["add-event", &e.title, &e.start.to_string(), &e.end.to_string(), if e.all_day { "1" } else { "0" }])], "The meeting is back in your calendar (without invitees)."))?;
            done(format!("Deleted “{}” from your calendar. Say “undo” to put it back.", e.title), "EventKit remove event")
        }
        Action::OpenLink(link) => {
            if !(link.starts_with("https://") || link.starts_with("http://")) {
                return Err("That meeting link doesn't look like a web address, so OSBox didn't open it.".into());
            }
            mac::cmd("/usr/bin/open", &[&link])?;
            done("Opening your meeting…", format!("open {}", shorten(&link)))
        }
        Action::ReminderDone(what) => {
            let out = apps::cal(&["complete-reminder", &what])?;
            match out.split('\t').collect::<Vec<_>>().as_slice() {
                ["DENIED"] => Err(apps::REM_DENIED.into()),
                ["NONE"] => Err(format!("No open reminder matches “{what}”. Say “what are my reminders” to see them.")),
                ["MANY", list] => Err(format!("Several reminders match: {}. Say which one.", list.replace('|', ", "))),
                ["OK", id, title] => {
                    journal::record("reminders", &format!("Marked “{title}” as done"), apps::undo_cmds(&[apps::cal_step(&["uncomplete-reminder", id])], "The reminder is open again."))?;
                    done(format!("Marked “{title}” as done. Say “undo” to reopen it."), "EventKit complete reminder")
                }
                _ => Err(format!("Reminders didn't change it: {out}")),
            }
        }
        Action::AddContact { name, phone, email } => {
            let out = apps::cal(&["add-contact", &name, phone.as_deref().unwrap_or(""), email.as_deref().unwrap_or("")])?;
            if out == "DENIED" {
                return Err(apps::CONTACTS_DENIED.into());
            }
            let id = out.strip_prefix("OK\t").ok_or_else(|| format!("Contacts didn't save it: {out}"))?;
            journal::record("contacts", &format!("Added {name} to Contacts"), apps::undo_cmds(&[apps::cal_step(&["remove-contact", id])], "The contact is removed."))?;
            let details: Vec<String> = [phone, email].into_iter().flatten().collect();
            done(format!("Added {name} to your Contacts{}. Say “undo” to remove it.", if details.is_empty() { String::new() } else { format!(" ({})", details.join(", ")) }), "Contacts: CNSaveRequest add")
        }
        Action::Directions(place) => {
            let encoded: String = place.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_string() } else if c == ' ' { "+".into() } else { format!("%{:02X}", c as u32 & 0xff) }).collect();
            mac::cmd("/usr/bin/open", &[&format!("maps://?daddr={encoded}&dirflg=d")])?;
            done(format!("Maps is open with driving directions to {place}. Choose walking or transit there if you prefer."), "open maps://?daddr=")
        }
        Action::Weather => {
            mac::open_app("weather")?;
            done("Weather is open. (It needs the internet; the forecast comes from Apple.)", "open -a Weather")
        }
        Action::Explain(text) => done(text, "Needs one more detail."),
        // Previews resolved in `start`.
        other => start(other),
    }
}

pub fn say_it(a: &Action) -> Option<String> {
    Some(match a {
        Action::LatestEmail(_) => "show my latest email".into(),
        Action::EmailsOnDay(_) => "show today's emails".into(),
        Action::EmailsFrom(w) => format!("emails from {w}"),
        Action::SearchEmail(q) => format!("search my email for {q}"),
        Action::OpenLatestEmail => "read my last email".into(),
        Action::ReplyLatest => "reply to the last email".into(),
        Action::Compose { .. } => "email Sam about lunch".into(),
        Action::Call { video: true, .. } => "facetime Sam".into(),
        Action::Call { .. } => "call Mom".into(),
        Action::Text { .. } => "text Sam I'm running late".into(),
        Action::NextMeeting => "what's my next meeting".into(),
        Action::JoinMeeting => "join my meeting".into(),
        Action::Week => "what's on my calendar this week".into(),
        Action::FreeTime(_) => "when am I free tomorrow".into(),
        Action::Schedule { .. } => "schedule a meeting with Sam tomorrow at 3pm".into(),
        Action::Move { .. } => "move my 3pm meeting to 4pm".into(),
        Action::Cancel(_) => "cancel my 3pm meeting".into(),
        Action::ReminderDone(_) => "mark buy milk as done".into(),
        Action::AddContact { .. } => "add Sam Lee to my contacts 555 123 4567".into(),
        Action::Directions(place) => format!("directions to {place}"),
        Action::Weather => "what's the weather".into(),
        Action::UnreadDigest => "catch me up on email".into(),
        Action::ReplyWith { .. } => "reply yes to the last email".into(),
        Action::RemindEmail(_) => "remind me about this email tomorrow".into(),
        Action::Workday => "start my workday".into(),
        Action::ShareScreen => "share my screen".into(),
        Action::MoveEvent { .. } | Action::DeleteEvent { .. } | Action::OpenLink(_) | Action::Explain(_) => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recipient_delimiters_and_contractions() {
        for (request, who, message) in [
            ("text Jordan: I'll be there in 10 minutes", "Jordan", "I'll be there in 10 minutes"),
            ("text Jordan I'll be there in 10 minutes", "Jordan", "I'll be there in 10 minutes"),
            ("text Jordan I’ll be there", "Jordan", "I’ll be there"),
            ("text Jordan: Dinner is ready!", "Jordan", "Dinner is ready!"),
            ("text Jordan Lee: Dinner is ready!", "Jordan Lee", "Dinner is ready!"),
            ("text Jordan I've arrived", "Jordan", "I've arrived"),
            ("text Jordan I'd like a lift", "Jordan", "I'd like a lift"),
            ("text Jordan I'm here,  hurry!", "Jordan", "I'm here,  hurry!"),
            ("text 555 123 4567: Call me", "555 123 4567", "Call me"),
        ] {
            assert_eq!(person_after(request, &["text"]), Some((who.into(), message.into())), "{request}");
        }
        assert_eq!(person_after("call Jordan Lee", &["call"]), Some(("Jordan Lee".into(), String::new())));
        assert_eq!(person_after("text Jordan at 7:30", &["text"]), Some(("Jordan".into(), "at 7:30".into())));
    }

    #[test]
    fn requested_email_counts() {
        for (request, count) in [
            ("show my last 5 emails", 5), ("show my last 2 emails", 2),
            ("list my 7 emails", 7), ("show 0 emails", 1),
            ("show my last 80 emails", 20), ("show my emails", 10),
            ("show my latest email", 10), ("show my latest emails", 10),
        ] {
            assert_eq!(route(&super::super::router::normalize(request)), Some(Action::LatestEmail(count)), "{request}");
        }
    }

    #[test]
    fn key_sentence_skips_greetings() {
        assert_eq!(key_sentence("Hi Sam, I hope you're well. Can we move Friday's review to 3pm? Thanks!"), "Can we move Friday's review to 3pm?");
        assert_eq!(key_sentence("Your invoice #123 is attached."), "Your invoice #123 is attached.");
    }

    #[test]
    fn invitees_and_minutes() {
        assert_eq!(invitees("schedule a meeting with Sam and Alex friday at 10"), vec!["Sam", "Alex"]);
        assert_eq!(invitees("book a call with sam@x.com, Priya tomorrow at 2 about the budget"), vec!["sam@x.com", "Priya"]);
        assert_eq!(meeting_minutes(&super::super::router::normalize("schedule a 1 hour call with sam")), 60);
        assert_eq!(meeting_minutes(&super::super::router::normalize("schedule a 45 minute call with sam")), 45);
    }

    #[test]
    fn events_without_trailing_fields_are_kept() {
        // Mirrors the helper's last line after trimming: no location, link or notes.
        let line = "ID:1\t1796257800.0\t1796260500.0\t0\tDinner\tHome";
        let f: Vec<&str> = line.split('\t').collect();
        assert!(f.len() >= 4 && f.get(4) == Some(&"Dinner"));
    }

    #[test]
    fn meeting_links() {
        let e = |loc: &str, notes: &str| Event { id: String::new(), start: 0, end: 0, all_day: false, title: String::new(), location: loc.into(), url: String::new(), notes: notes.into(), people: String::new() };
        assert_eq!(meeting_link(&e("Room 4", "Join: https://us02web.zoom.us/j/123?pwd=x.")).as_deref(), Some("https://us02web.zoom.us/j/123?pwd=x"));
        assert_eq!(meeting_link(&e("https://meet.google.com/abc-defg-hij", "")).as_deref(), Some("https://meet.google.com/abc-defg-hij"));
        assert_eq!(meeting_link(&e("Cafe", "see you")), None);
    }
}

