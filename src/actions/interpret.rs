//! The interpreter for ordinary language: the intent model reads a request as
//! (behaviour, operation, details) and this module turns that reading into an
//! outcome without generating or re-parsing English:
//!
//!   perform  + valid details  -> a typed action (typed.rs), then preview/policy
//!   explain                   -> instructions only; never an action
//!   prohibit ("don't …")      -> an acknowledgement; nothing happens
//!   unsure                    -> a question with the likeliest choices
//!   a how-to topic (GUIDE)    -> the offline Mac guide
//!
//! Explicit syntax (flags, "Shell:", Apply/Cancel, command lines with shell
//! syntax) is handled in code before this, and execution policy after it.
use super::{everyday, macguide, router, shell, spell, typed, Act, Routed};
use crate::intent::{self, Prediction};

/// What the person wants done with the operation they named.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Behavior {
    Perform,
    Explain,
    Prohibit,
}

/// Where an outcome came from: the migration scoreboard counts these.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Source {
    /// Explicit command syntax, handled by code.
    Explicit,
    /// The model's reading, built into a typed action.
    Typed,
    /// The model's reading, for an operation whose details still need the old
    /// template path (no verified typed template yet).
    Untyped,
    Guide,
    Explain,
    Prohibit,
    Clarify,
    /// The model was unsure; the older rules read the request as one of the
    /// model's own likeliest operations, so that reading is used.
    Agreed,
    /// The model had no usable reading; the older rules' reading only looks
    /// something up (changes nothing), so it is shown.
    Rules,
    /// An exact wording from user testing (user_phrases.tsv), answered the way
    /// it was verified then. A lookup of whole requests, not a parser.
    Tested,
    /// A fixed reply from the older phrase rules (small talk, Mac basics).
    Reply,
    None,
}

pub struct Outcome {
    pub routed: Option<Routed>,
    pub note: String,
    pub source: Source,
    pub reading: Option<(Behavior, Prediction)>,
}

/// How sure the model must be of the operation before acting on it, and of a
/// prohibition before treating the request as "don't".
const SURE: f32 = 0.8;
/// Below SURE but with two likely operations at least this likely together, ask.
const ASK: f32 = 0.55;

fn threshold() -> f32 {
    std::env::var("OSBOX_INTENT_MIN").ok().and_then(|v| v.parse().ok()).unwrap_or(SURE)
}

/// The behaviour the person asked for and how likely it is. From the model's
/// own output when it has one; older models fall back to the small
/// opening-words classifier.
fn behavior(input: &str, p: &Prediction) -> (Behavior, f32) {
    if let Some(b) = &p.behavior {
        let (perform, explain, prohibit) = (b[0], b[1], b[2]);
        if prohibit >= perform && prohibit >= explain {
            return (Behavior::Prohibit, prohibit);
        }
        return if explain > perform { (Behavior::Explain, explain) } else { (Behavior::Perform, perform) };
    }
    let explain = intent::explanation_probability(input);
    if explain >= 0.8 {
        (Behavior::Explain, explain)
    } else {
        (Behavior::Perform, 1.0)
    }
}

/// Something that changes the Mac runs only when the model is at least this sure
/// the person asked for it to be done (not explained, not forbidden).
const PERFORM_SURE: f32 = 0.9;
/// A change runs at once only when the model is at least this sure it was
/// asked for; between PERFORM_SURE and this it is shown first for Apply.
/// (Requests that ask for a change are almost all above 0.99.)
const RUN_SURE: f32 = 0.97;

/// Confirmation policy, not interpretation: wording that usually forbids
/// something. When a request has it and the model still reads "do it" for an
/// action that changes the Mac, the person is asked first. ("My wifi won't
/// connect" describes a problem and is not such wording.)
fn forbidding(input: &str) -> bool {
    // Feature names aren't instructions.
    let lower = input.to_lowercase().replace("do not disturb", "focus");
    let r = router::normalize(&lower);
    r.any(&["don't", "dont", "shouldn't", "mustn't"]) || r.any_ph(&["do not", "must not", "should not", "no need to", "hold off"])
}

/// The last check before an action leaves the interpreter: an action that
/// changes something needs a clear "do it"; otherwise the person is asked.
fn gate(input: &str, act: Act, source: Source, perform: f32) -> (Routed, Source) {
    // Two readers agreeing on "do it" is enough; the model alone, on wording
    // that usually forbids, is not.
    let alone = forbidding(input) && same_operation(input, &intent::family_of(&format!("{act:?}"))).is_none();
    // A how-to page only shows steps.
    let shows_steps = matches!(act, Act::Everyday(everyday::Action::Guide(_) | everyday::Action::Apple(..) | everyday::Action::AppleChoices(_)) | Act::Settings(super::settings::Action::Guide(_)));
    if super::read_only(&act) || shows_steps || (perform >= PERFORM_SURE && !alone) {
        return (Routed::Act(act), source);
    }
    // Sure it's a "do it" ("don't wait, back up now"), read by the model
    // alone: shown first and waits for Apply (Outcome::needs_confirmation),
    // which asks the same question with the change in front of the person.
    if alone && perform >= PERFORM_SURE && matches!(source, Source::Typed | Source::Untyped) {
        return (Routed::Act(act), source);
    }
    match router::say_it(&act) {
        Some(ask) => {
            super::item(&ask, "", &format!("ask:{ask}"), None);
            (Routed::Reply(format!("I'm not sure whether you want me to do this or not, so I haven't done anything. If you do, say: “{ask}”.")), Source::Clarify)
        }
        None => (Routed::Reply("I'm not sure whether you want me to do that or not, so I haven't done anything. Say it again as a plain instruction if you do.".into()), Source::Clarify),
    }
}

/// The canonical way to ask for an operation with these details ("open Safari").
fn phrase(op: &str, p: &Prediction) -> Option<String> {
    let (template, names) = intent::model()?.template(op)?;
    let mut text = template.clone();
    for n in names {
        let value = p.slots.iter().find(|s| &s.0 == n).map(|s| s.1.trim())?;
        text = text.replace(&format!("{{{n}}}"), value);
    }
    Some(text)
}

/// The operation with the same meaning but the other kind of source: a named
/// file instead of the selected one, and back ("Media(DocToPdf(Selected))" <->
/// "Media(DocToPdf(Given))").
fn sibling(op: &str) -> Option<String> {
    for (a, b) in [("(Given)", "(Selected)"), ("(Selected)", "(Given)"), ("(Names)", "(Selection)"), ("(Selection)", "(Names)")] {
        if op.contains(a) {
            let other = op.replace(a, b);
            if typed::template(&other).is_some() {
                return Some(other);
            }
        }
    }
    None
}

/// App names found in the request: every run of up to four words that is an
/// installed or well-known app.
fn apps_in(input: &str) -> Vec<String> {
    let r = router::normalize(input);
    let mut found: Vec<String> = vec![];
    let mut start = 0;
    while start < r.w.len() {
        let mut step = 1;
        for end in (start + 1..=(start + 4).min(r.w.len())).rev() {
            let name = r.w[start..end].join(" ");
            if super::mac::known_native_app(&name) || super::mac::is_app_name(&name) {
                found.push(name);
                step = end - start;
                break;
            }
        }
        start += step;
    }
    found
}

/// Words a command line can be made of: a known command, a flag, or code-like
/// text (paths, ~, =, dots).
fn code_like(w: &str) -> bool {
    shell::known_command(w) || w.starts_with('-') || w.contains(['~', '/', '=', '.', '_', '|', '*'])
}

/// A detail's words, stretched to the whole name or command they are part of.
/// The tagger sometimes marks only the end of one ("Mix" in "Running Mix",
/// "-p" in "mkdir -p").
fn stretch(family: &str, name: &str, value: &str, input: &str, others: &[&str]) -> String {
    // A word where another detail starts is never taken ("Text Morgan The train…").
    let starts_other = |words: &[&str], i: usize| others.iter().any(|o| o.split_whitespace().next().is_some_and(|f| f == words[i]) && words[i..].join(" ").starts_with(o));
    let words: Vec<&str> = input.split_whitespace().collect();
    let first = value.split_whitespace().next().unwrap_or("");
    let Some(at) = words.iter().position(|w| *w == first) else {
        return value.to_string();
    };
    let mut start = at;
    // Only when the detail is a whole command line ("what does … do"), not one
    // program's name ("which python", "command not found: pip3").
    if name == "command" && matches!(family, "Shell(Explain)" | "Shell(Safety)") {
        // Forward over the command's arguments: "chmod" + "755".
        let n = value.split_whitespace().count();
        let mut end = at + n;
        while end < words.len() && (code_like(words[end]) || words[end].chars().all(|c| c.is_ascii_digit())) {
            end += 1;
        }
        if end > at + n {
            return stretch(family, name, &words[at..end].join(" "), input, others);
        }
        // Back over the command and sub-command: "git rebase -i" for "-i".
        while start > 0 {
            let w = words[start - 1];
            let sub = start >= 2 && shell::known_command(words[start - 2]) && w.chars().all(|c| c.is_ascii_lowercase() || c == '-');
            if code_like(w) || sub {
                start -= 1;
            } else {
                break;
            }
        }
    } else if matches!(name, "query" | "subject") {
        // A search phrase runs on to the next detail or a word that starts
        // another part of the request ("the plumber quote from last week").
        const STOPS: &[&str] = &["from", "by", "in", "on", "at", "sent", "received", "last", "this", "yesterday", "today", "before", "after", "since", "with", "and", "to", "for", "please", "that", "which"];
        let n = value.split_whitespace().count();
        let mut end = at + n;
        let ends_clause = |w: &str| w.ends_with([',', '.', '?', '!', ';', ':']);
        if !words.get(end.saturating_sub(1)).is_some_and(|w| ends_clause(w)) {
            while end < words.len() && !STOPS.contains(&words[end].to_lowercase().as_str()) && !starts_other(&words, end) {
                end += 1;
                if ends_clause(words[end - 1]) {
                    break;
                }
            }
        }
        if end == at + n {
            return value.to_string();
        }
        return words[at..end].join(" ").trim_end_matches([',', '.', '?', '!', ';', ':']).to_string();
    } else if matches!(name, "message") {
        // A message after "Sam:" is everything after the colon: the tagger
        // sometimes leaves out words that look like a command of their own.
        let at_char = input.find(value).unwrap_or(0);
        let colon = input[..at_char].rfind(": ").filter(|c| !input[..*c].ends_with(|ch: char| ch.is_ascii_digit()));
        if let Some(c) = colon {
            let rest = input[c + 1..].trim();
            if rest.len() > value.len() && rest.contains(value) {
                return rest.to_string();
            }
        }
        return value.to_string();
    } else if matches!(name, "playlist" | "network" | "person" | "name" | "title" | "note" | "album" | "device" | "printer") {
        // Over capitalised words of the same name on both sides ("Lantern
        // Guest", "Work Guest"), but never back to the request's first word,
        // which is capitalised anyway.
        let capital = |w: &str| w.chars().next().is_some_and(char::is_uppercase);
        let n = value.split_whitespace().count();
        let last = value.split_whitespace().last().unwrap_or("");
        if capital(first) {
            while start > 1 && capital(words[start - 1]) && !others.iter().any(|o| o.split_whitespace().last() == Some(words[start - 1])) {
                start -= 1;
            }
        }
        let mut end = at + n;
        // A person's name runs forward only up to a colon ("Text Morgan Lee: …");
        // otherwise the next capitalised word starts the message ("Morgan This is…").
        if name == "person" {
            if let Some(w) = words.get(end).filter(|w| w.ends_with(':') && capital(w)) {
                return format!("{} {}", words[start..end].join(" "), w.trim_end_matches(':'));
            }
        } else if capital(last) && words.get(at + n - 1).is_some_and(|w| *w == last) {
            while end < words.len() && capital(words[end]) && !starts_other(&words, end) {
                end += 1;
            }
        }
        if start == at && end == at + n {
            return value.to_string();
        }
        return words[start..end].join(" ");
    }
    if start == at {
        return value.to_string();
    }
    format!("{} {value}", words[start..at].join(" "))
}

/// As the person wrote it ("Slack", not "slack"): a lowercased name found in
/// the request, given back with the request's own capitals.
fn as_written(name: &str, input: &str) -> String {
    let lower_input = input.to_lowercase();
    match lower_input.find(name) {
        Some(at) if input.is_char_boundary(at) && input.is_char_boundary(at + name.len()) && lower_input.len() == input.len() => input[at..at + name.len()].to_string(),
        _ => name.to_string(),
    }
}

/// The details as the action code needs them: without stray punctuation or a
/// possessive ("Sam:", "john's"), stretched to the whole name, one value per
/// kind (the longest), and an app detail matched to a real app in the request.
fn tidy(family: &str, slots: &[(String, String)], input: &str, needs_app: bool) -> (Vec<(String, String)>, Vec<String>) {
    let apps = apps_in(input);
    let mut out: Vec<(String, String)> = vec![];
    // Values that lost to another of the same kind: sometimes a detail of
    // another kind, tagged wrong ("Signal" marked as a second permission).
    let mut spare: Vec<String> = vec![];
    for (name, text) in slots {
        let mut t = text.trim().trim_matches(|c| matches!(c, '"' | '“' | '”' | '‘' | '’' | ',' | ';' | ':')).trim().to_string();
        if matches!(name.as_str(), "person" | "app" | "browser" | "contact") {
            for tail in ["'s", "’s"] {
                if let Some(cut) = t.strip_suffix(tail) {
                    t = cut.to_string();
                }
            }
        }
        if t.is_empty() {
            continue;
        }
        let others: Vec<&str> = slots.iter().filter(|s| s.0 != *name).map(|s| s.1.trim()).collect();
        t = stretch(family, name, &t, input, &others);
        // The kind of thing isn't part of its name ("the Starbucks network").
        if name == "network" {
            // Only a lowercase tail: "Starbucks WiFi" may be the network's own name.
            for tail in [" network", " wifi", " wi-fi", " wireless", " hotspot"] {
                if t.ends_with(tail) && t.len() > tail.len() {
                    t.truncate(t.len() - tail.len());
                }
            }
        }
        // "add calendar lunch with Sam 12-1": the calendar and the time aren't
        // part of the event's name.
        if family == "Apps(AddEvent)" && name == "title" {
            let named = super::apps::event_name(&t);
            if !named.is_empty() {
                t = named;
            }
        }
        // Git branch names have no spaces: "checkout-redesign" in "checkout-redesign work".
        if name == "branch" && t.contains(' ') {
            t = t.split_whitespace().find(|w| w.contains(['-', '/', '_'])).unwrap_or_else(|| t.split_whitespace().next().unwrap_or("")).to_string();
        }
        if name == "app" {
            let lower = t.to_lowercase();
            let words: Vec<&str> = lower.split_whitespace().collect();
            if let Some(best) = apps.iter().filter(|a| a.split(' ').any(|w| words.contains(&w))).max_by_key(|a| a.len()) {
                t = as_written(best, input);
            }
        }
        let is_app = |v: &str| apps.iter().any(|a| a.eq_ignore_ascii_case(v));
        // A command line is the value that reads as one ("ls -a", not "the -a").
        let command_like = |v: &str| v.split_whitespace().next().is_some_and(shell::known_command);
        match out.iter_mut().find(|s| s.0 == *name) {
            Some(s) if name == "command" && command_like(&t) != command_like(&s.1) => {
                if command_like(&t) {
                    spare.push(std::mem::replace(&mut s.1, t));
                } else {
                    spare.push(t);
                }
            }
            // Two apps, one of them a real app ("the family budget … Excel"): that one.
            // (Only over an ordinary lowercase word: "Acrobat … instead of Preview"
            // keeps Acrobat even when it isn't installed.)
            Some(s) if name == "app" && !apps.is_empty() && is_app(&t) && !is_app(&s.1) && !s.1.chars().next().is_some_and(char::is_uppercase) => spare.push(std::mem::replace(&mut s.1, t)),
            // Two values of one kind: the longer, unless it's an app (the
            // first named app is the one meant: "open in Acrobat instead of Preview").
            Some(s) if t.len() > s.1.len() && name != "app" => spare.push(std::mem::replace(&mut s.1, t)),
            Some(_) => spare.push(t),
            None => out.push((name.clone(), t)),
        }
    }
    // A message to a person runs from after their name to the end ("Text
    // Morgan This is the address", "text my wife that I'm stuck"), when the
    // marked words lie in that stretch and reach its end.
    let person = out.iter().find(|s| s.0 == "person").map(|s| s.1.clone());
    if let (Some(person), Some(mi)) = (person, out.iter().position(|s| s.0 == "message")) {
        if let Some(ps) = input.find(person.as_str()) {
            let mut rest = input[ps + person.len()..].trim_start_matches(':').trim();
            // "… on whatsapp saying running late": what follows "saying".
            for link in [" saying ", " that says ", " to say "] {
                if let Some(at) = format!(" {rest}").find(link) {
                    rest = rest[at + link.len() - 1..].trim();
                    break;
                }
            }
            for link in ["that ", "say ", "and say "] {
                if let Some(r) = rest.strip_prefix(link) {
                    rest = r.trim();
                    break;
                }
            }
            let message = out[mi].1.trim().to_string();
            let tail = |t: &str| t.trim_end_matches(|c: char| c.is_ascii_punctuation()).split_whitespace().last().map(str::to_string);
            let longer = rest.len() > message.len() && rest.contains(message.as_str()) && tail(rest) == tail(&message);
            // The marked message took the end of the name with it ("Lee: The train …").
            let overlapped = !rest.is_empty() && message.len() > rest.len() && message.ends_with(rest);
            if longer || overlapped {
                out[mi].1 = rest.to_string();
            }
        }
    }
    // The app wasn't tagged but the request names exactly one.
    if needs_app && !out.iter().any(|s| s.0 == "app") && apps.len() == 1 {
        out.push(("app".into(), as_written(&apps[0], input)));
    }
    (out, spare)
}

/// The older rules' reading of the request, when it is the same operation the
/// model chose. The model decides the operation; this only reads its details
/// from the person's own words, with the parser written for that operation.
fn same_operation(input: &str, op: &str) -> Option<Act> {
    match router::route(input) {
        Some(Routed::Act(act)) if typed::group_of(&intent::family_of(&format!("{act:?}"))) == typed::group_of(op) => Some(act),
        _ => None,
    }
}

/// When the model's first choice can't be used (it is unsure, or the details
/// don't fit): one of its next choices, if the operation's own parser reads the
/// request as exactly that. Never an operation the model didn't propose.
fn second_choice(input: &str, p: &Prediction) -> Option<(Act, Source)> {
    let Some(Routed::Act(mut act)) = router::route(input) else { return None };
    let op = typed::group_of(&intent::family_of(&format!("{act:?}")));
    // A next choice the model itself gives real weight, not the tail of its list.
    p.others.iter().any(|o| o.1 >= 0.05 && typed::group_of(&o.0) == op).then(|| {
        super::restore_file_arguments(input, &mut act);
        (act, Source::Agreed)
    })
}

/// Builds the action for the model's reading, or says what is missing.
///   1. The typed template is filled from the details the model marked.
///   2. If that can't be done and the rules read the request as the same
///      operation, that operation's own parser reads the details.
///   3. Operations without a safe typed template (listed by tools/build-typed.py)
///      fall back to their canonical wording, checked to be the same operation
///      and to keep every marked detail.
fn build(input: &str, p: &Prediction) -> Result<(Act, Source), typed::BuildError> {
    // The model's own details first (the default); OSBOX_TYPED_FIRST=0 asks the
    // operation's parser first, for comparisons.
    let typed_first = std::env::var("OSBOX_TYPED_FIRST").as_deref() != Ok("0");
    if !typed_first {
        if let Some(mut act) = same_operation(input, &p.family) {
            super::restore_file_arguments(input, &mut act);
            return Ok((act, Source::Agreed));
        }
    }
    let result = build_typed(input, p);
    if typed_first && !matches!(result, Ok((_, Source::Typed))) {
        if let Some(mut act) = same_operation(input, &p.family) {
            super::restore_file_arguments(input, &mut act);
            return Ok((act, Source::Agreed));
        }
    }
    result
}

fn build_typed(input: &str, p: &Prediction) -> Result<(Act, Source), typed::BuildError> {
    // A command line is explicit syntax: the model may recognise one, but only
    // the command reader decides what it is (run it, explain it, or neither).
    if p.family.starts_with("Shell(Run") {
        return match router::route(input) {
            Some(Routed::Act(act @ Act::Shell(_))) => Ok((act, Source::Agreed)),
            _ => Err(typed::BuildError::Untyped),
        };
    }
    // Pasted program output is read by code, like a command line: when the
    // error readers recognise a specific problem in it (a missing program, a
    // port in use, a merge conflict), that is more useful than a general
    // explanation of the error.
    if p.family == "Shell(ExplainError)" {
        if let Some(Routed::Act(act @ (Act::Shell(_) | Act::Git(_) | Act::DevTools(_)))) = router::route(input) {
            if intent::family_of(&format!("{act:?}")) != p.family {
                return Ok((act, Source::Agreed));
            }
        }
    }
    // The files the request names decide between an operation's PDF and image
    // forms ("Receipt Scan.jpg is sideways" is not rotating a PDF).
    let swapped;
    let p = {
        let names = super::media::file_refs(input);
        let ext = |n: &String| n.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
        let images = !names.is_empty() && names.iter().all(|n| super::files::kind_for("images").is_some_and(|k| k.exts.contains(&ext(n))));
        let pdfs = !names.is_empty() && names.iter().all(|n| ext(n) == "pdf");
        let other = if images && p.family.contains("Pdf") { Some(p.family.replace("Pdf", "Image")) } else if pdfs && p.family.contains("Image") { Some(p.family.replace("Image", "Pdf")) } else { None };
        let other = other.and_then(|o| if typed::template(&o).is_some() { Some(o) } else { Some(typed::group_of(&o)).filter(|g| typed::template(g).is_some()) });
        match other {
            Some(o) => {
                swapped = Prediction { family: o, ..p.clone() };
                &swapped
            }
            None => p,
        }
    };
    let template = typed::template(&p.family);
    let needs_app = template.is_some_and(|t| t.holes.iter().any(|h| h.slot == "app"));
    let (mut slots, spare) = tidy(&p.family, &p.slots, input, needs_app);
    // Exactly one free-text detail missing and exactly one spare value: the
    // spare was that detail, tagged as another kind.
    if let Some(t) = template {
        let missing: Vec<&typed::Hole> = t.holes.iter().filter(|h| h.default.is_none() && !slots.iter().any(|s| s.0 == h.slot)).collect();
        if let ([hole], [value]) = (missing.as_slice(), spare.as_slice()) {
            if matches!(hole.conv.as_str(), "text" | "clean" | "bare" | "capital" | "lower") {
                slots.push((hole.slot.clone(), value.clone()));
            }
        }
    }
    // Pasted program output is taken whole, never as the few words marked in it.
    if p.family == "Shell(ExplainError)" {
        // The whole request: what came before the error ("git push gives …")
        // is context the explanation needs.
        slots.retain(|s| s.0 != "message");
        slots.push(("message".into(), input.trim().to_string()));
    }
    let attempt = |op: &str| typed::build(op, &slots, input);
    let finish = |mut act: Act| {
        // Which files: read from the request by code, whichever form of the
        // operation the model chose ("this file", a named file, "this folder").
        typed::resolve_sources(&mut act, input);
        super::restore_file_arguments(input, &mut act);
        act
    };
    // One name, several actions (which task, mine or theirs, video or audio):
    // the request's words pick one (typed::pick_skeleton); when they can't,
    // only the operation's own parser may choose.
    match attempt(&p.family) {
        Ok(act) => Ok((finish(act), Source::Typed)),
        Err(typed::BuildError::Missing(slot)) | Err(typed::BuildError::Invalid(slot)) => match sibling(&p.family).map(|s| attempt(&s)) {
            Some(Ok(act)) => Ok((finish(act), Source::Typed)),
            _ => Err(typed::BuildError::Missing(slot)),
        },
        Err(typed::BuildError::Untyped) => {
            let text = phrase(&p.family, p).ok_or(typed::BuildError::Untyped)?;
            match router::route(&text) {
                Some(Routed::Act(mut act)) if intent::family_of(&format!("{act:?}")) == p.family => {
                    // Every marked detail must survive into the action.
                    let shown = format!("{act:?}").to_lowercase();
                    let names = intent::model().and_then(|m| m.template(&p.family)).map(|t| t.1.clone()).unwrap_or_default();
                    let kept = slots.iter().filter(|s| names.contains(&s.0)).all(|s| s.1.to_lowercase().split_whitespace().any(|w| shown.contains(w.trim_matches(|c: char| !c.is_alphanumeric()))));
                    if !kept {
                        return Err(typed::BuildError::Untyped);
                    }
                    super::restore_file_arguments(input, &mut act);
                    Ok((act, Source::Untyped))
                }
                _ => Err(typed::BuildError::Untyped),
            }
        }
    }
}

fn guide(input: &str) -> Option<Routed> {
    // OSBox's own how-to pages and fixed answers first (content looked up by
    // topic), then a search of the offline Mac guide.
    match router::route(input) {
        Some(r @ Routed::Reply(_)) => return Some(r),
        Some(r @ Routed::Act(Act::Everyday(everyday::Action::Guide(_) | everyday::Action::Apple(..) | everyday::Action::AppleChoices(_)))) => return Some(r),
        Some(r @ Routed::Act(Act::Settings(super::settings::Action::Guide(_)))) => return Some(r),
        _ => {}
    }
    let found = macguide::search(input, 3);
    let (best, top) = *found.first()?;
    let close: Vec<usize> = found.iter().filter(|f| f.1 >= top * super::GUIDE_CLOSE).map(|f| f.0).collect();
    let pages: std::collections::HashSet<&str> = close.iter().filter_map(|i| macguide::task(*i)).map(|t| t.topic.as_str()).collect();
    if top < super::GUIDE_SURE && pages.len() > 1 {
        return Some(Routed::Act(Act::Everyday(everyday::Action::AppleChoices(close))));
    }
    Some(Routed::Act(Act::Everyday(everyday::Action::Apple(best, found.iter().skip(1).map(|f| f.0).collect()))))
}

/// Written instructions for the question, when OSBox has them: a vetted answer,
/// its own how-to page, or the offline Mac guide's steps when it clearly covers
/// the question.
fn instructions(input: &str) -> Option<Routed> {
    if let Some((text, _)) = super::basics::answer(&router::normalize(input)) {
        return Some(Routed::Reply(text.into()));
    }
    match router::route(input) {
        Some(r @ Routed::Reply(_)) => return Some(r),
        Some(r @ Routed::Act(Act::Everyday(everyday::Action::Guide(_) | everyday::Action::Apple(..) | everyday::Action::AppleChoices(_)))) => return Some(r),
        Some(r @ Routed::Act(Act::Settings(super::settings::Action::Guide(_)))) => return Some(r),
        _ => {}
    }
    let found = macguide::search(input, 3);
    let (best, top) = found.first().copied()?;
    (top >= super::GUIDE_SURE).then(|| Routed::Act(Act::Everyday(everyday::Action::Apple(best, found.iter().skip(1).map(|f| f.0).collect()))))
}

/// Answers to questions about OSBox itself, one per topic the model reads
/// ("About(Offline)" for "do you need the internet?"). Text only.
fn about(family: &str) -> Option<String> {
    let topic = family.strip_prefix("About(")?.strip_suffix(')')?;
    Some(match topic {
        "What" => "I'm OSBox: I do things on your Mac when you ask in plain words, offline, and offer short Mac guides with links to Apple's documentation. Commands and risky changes ask for Apply; some reversible settings and file creations happen immediately and offer undo. Say “help” for ideas.".into(),
        "Offline" => "OSBox understands your requests on this Mac, without the internet. Actions that are about the internet (opening a website, checking your connection, sending a message, downloading something) need it, of course.".into(),
        "Free" => "Yes: OSBox is free and runs entirely on your Mac.".into(),
        "Privacy" => "OSBox interprets your requests locally, without sending them to a cloud model. Activity and undo records are stored on this Mac. Actions you request, such as opening websites, sending messages or downloading software, can use the internet and send data through those services. Offline understanding does not make those actions offline.".into(),
        "Name" => "OSBox is the name of this Mac helper. I don't have an official meaning of the name to give you.".into(),
        "Safety" => "Anything that deletes, sends or makes a bigger change is shown to you first and waits for Apply. Some small settings that are easy to reverse change right away; say “undo” to reverse the last change. A request that says not to do something never changes anything.".into(),
        "Model" => "OSBox reads your request with a small language model that runs on this Mac (not ChatGPT or any cloud service), and the actions themselves are fixed, tested steps written in code.".into(),
        "Version" => format!("This is OSBox {}. In Terminal, `o --version` shows it too.", env!("CARGO_PKG_VERSION")),
        "Feelings" => "I'm doing fine, thanks for asking. What can I do on your Mac?".into(),
        _ => return None,
    })
}

/// How to ask OSBox for the operation. Text only.
fn how_to_ask(input: &str, p: &Prediction) -> Routed {
    match phrase(&p.family, p).or_else(|| intent::model().and_then(|m| m.template(&p.family)).map(|t| t.0.clone())) {
        Some(ask) if !ask.contains('{') => Routed::Reply(format!("OSBox can do that for you. Just ask: “{ask}”. Anything that changes your Mac is shown to you first.")),
        Some(ask) => Routed::Reply(format!("OSBox can do that for you. Ask it like this, with your own details: “{}”.", ask.replace('{', "<").replace('}', ">"))),
        None => guide(input).unwrap_or_else(|| Routed::Reply("Which task would you like instructions for? Include the app or setting name.".into())),
    }
}

/// A question when the model is torn between operations.
fn clarify(p: &Prediction) -> Option<Routed> {
    let mut options: Vec<String> = vec![];
    for (op, _) in std::iter::once(&(p.family.clone(), p.prob)).chain(p.others.iter()).take(3) {
        if matches!(op.as_str(), "GUIDE" | "NONE") {
            continue;
        }
        if let Some((t, names)) = intent::model().and_then(|m| m.template(op)) {
            let text = if names.is_empty() { t.clone() } else { phrase(op, p).unwrap_or_else(|| t.replace('{', "<").replace('}', ">")) };
            if !options.contains(&text) {
                options.push(text);
            }
        }
    }
    if options.len() < 2 {
        return None;
    }
    for o in &options {
        super::item(o, "", &format!("ask:{o}"), None);
    }
    Some(Routed::Reply(format!("I'm not sure which you mean. Did you want one of these?\n{}\nOr say it another way.", options.iter().map(|o| format!("  • {o}")).collect::<Vec<_>>().join("\n"))))
}

impl Outcome {
    /// Confirmation policy: an action that changes the Mac, read by the model
    /// alone (no second reading names the same operation), is shown first and
    /// waits for Apply instead of running at once.
    ///
    /// Also any change the model is less than RUN_SURE certain was asked for:
    /// a second reader naming the same operation doesn't vouch for "do it"
    /// ("no speed test please" names the speed test too).
    pub fn needs_confirmation(&self, input: &str) -> bool {
        let Some(Routed::Act(act)) = &self.routed else { return false };
        if super::read_only(act) {
            return false;
        }
        let perform = self.reading.as_ref().and_then(|(_, p)| p.behavior).map(|b| b[0]).unwrap_or(1.0);
        if perform < RUN_SURE && !matches!(self.source, Source::Tested | Source::Explicit) {
            return true;
        }
        // Wording that usually forbids ("I don't want the Cleanup shortcut to
        // run") never starts a change at once, however sure the readers are:
        // neither the rules nor the model read negation reliably enough.
        if forbidding(input) && !matches!(self.source, Source::Tested | Source::Explicit) {
            return true;
        }
        // The model was unsure which operation it was and the rules' reading
        // picked one of its alternatives ("throw away what I did to index.html"
        // read as trashing the file): a change shown first, never run at once.
        let operation = self.reading.as_ref().map(|(_, p)| p.prob).unwrap_or(1.0);
        if operation < threshold() && matches!(self.source, Source::Agreed | Source::Rules) {
            return true;
        }
        matches!(self.source, Source::Typed | Source::Untyped) && same_operation(input, &intent::family_of(&format!("{act:?}"))).is_none()
    }
}

pub fn interpret(input: &str) -> Outcome {
    let none = |source| Outcome { routed: None, note: String::new(), source, reading: None };
    let req = router::normalize(input);
    if req.w.is_empty() {
        return none(Source::None);
    }
    // ---- Explicit syntax and fixed policy: code. ----
    // A command line with real shell syntax (flags, pipes, paths, quotes) is
    // taken literally; bare words like "clear" are ordinary requests.
    if shell::has_syntax(input) {
        if let Some(r @ Routed::Act(Act::Shell(_) | Act::Git(_))) = router::route(input) {
            return Outcome { routed: Some(r), note: String::new(), source: Source::Explicit, reading: None };
        }
    }
    // A wording verified in user testing keeps its verified answer.
    // (OSBOX_NO_PINS=1 turns this off, to measure the model alone.)
    if super::pinned(input) && std::env::var("OSBOX_NO_PINS").as_deref() != Ok("1") {
        let (routed, note) = match super::route_legacy(input) {
            Some((r, n)) => (Some(r), n),
            None => (None, String::new()),
        };
        return Outcome { routed, note, source: Source::Tested, reading: None };
    }
    // ---- Ordinary language: the model. ----
    let Some(first) = intent::predict_ops(input, &typed::group_of) else {
        return none(Source::None);
    };
    // Spelling is corrected only when the request isn't understood as typed:
    // names in it ("ngrok") are data, not words to fix.
    let understood = first.prob >= threshold() && same_operation(input, &first.family).is_some();
    let corrected = if understood { None } else { spell::correct_with(input, true) };
    let (text, note) = match &corrected {
        Some((fixed, changes)) => (fixed.as_str(), spell::note(changes)),
        None => (input, String::new()),
    };
    let p = match &corrected {
        Some(_) => match intent::predict_ops(text, &typed::group_of) {
            Some(p) => p,
            None => return none(Source::None),
        },
        None => first,
    };
    let (b, b_prob) = behavior(text, &p);
    let reading = Some((b, p.clone()));
    let out = |routed: Option<Routed>, source| Outcome { routed, note: note.clone(), source, reading: reading.clone() };
    // ---- A question about OSBox itself: a fixed answer. ----
    if let Some(answer) = about(&p.family).filter(|_| p.prob >= 0.5) {
        return out(Some(Routed::Reply(answer)), Source::Reply);
    }
    let sure = p.prob >= threshold();
    let acted = |act: Act, source: Source| {
        let (routed, source) = gate(text, act, source, if b == Behavior::Perform { b_prob } else { 0.0 });
        out(Some(routed), source)
    };
    // ---- "Don't …": nothing happens, whatever the operation. ----
    if b == Behavior::Prohibit && p.family != "NONE" {
        if b_prob < 0.6 {
            return out(Some(Routed::Reply("I'm not sure whether you want me to do something or leave it alone, so I haven't done anything. Tell me plainly what you'd like.".into())), Source::Clarify);
        }
        // No curly quotes here: quoted phrases in a reply become suggestions to
        // click, and the thing just forbidden must not be offered.
        let what = if sure && p.family != "GUIDE" { phrase(&p.family, &p).map(|t| format!("\n(What I understood you don't want: {t}.)")).unwrap_or_default() } else { String::new() };
        return out(Some(Routed::Reply(format!("Okay, I won't make that change. Any pending preview has been cleared; an action already completed is not undone.{what}"))), Source::Prohibit);
    }
    if !sure {
        // Fixed replies for chat and Mac basics, from the older phrase rules
        // until the model has operations for them.
        if let Some(r @ Routed::Reply(_)) = router::route(text) {
            return out(Some(r), Source::Reply);
        }
        // Clearly a "how do I …" question, unclear about what: instructions,
        // or a lookup that changes nothing, never a menu of actions.
        if b == Behavior::Explain && b_prob >= PERFORM_SURE {
            if let Some(r) = instructions(text) {
                return out(Some(r), Source::Explain);
            }
            // The rules' lookup, only when it is one of the model's own readings.
            if let Some(Routed::Act(act)) = router::route(text) {
                let op = typed::group_of(&intent::family_of(&format!("{act:?}")));
                let proposed = typed::group_of(&p.family) == op || p.others.iter().any(|o| o.1 >= 0.05 && typed::group_of(&o.0) == op);
                if super::read_only(&act) && proposed {
                    return out(Some(Routed::Act(act)), Source::Explain);
                }
            }
            if let Some(g) = guide(text) {
                return out(Some(g), Source::Guide);
            }
        }
        // The older rules as a second reader: used only to pick between the
        // model's own likeliest operations, never to add one.
        if b == Behavior::Perform {
            if let Some(act) = same_operation(text, &p.family) {
                return acted(act, Source::Agreed);
            }
            if let Some((act, source)) = second_choice(text, &p) {
                return acted(act, source);
            }
        }
        // The model has no usable reading but the older rules do. Looking
        // something up is harmless, so it is shown; anything that would change
        // the Mac is only offered as a question.
        if p.prob >= ASK {
            if let Some(q) = clarify(&p) {
                return out(Some(q), Source::Clarify);
            }
        }
        if b == Behavior::Perform && b_prob >= PERFORM_SURE {
            if let Some(Routed::Act(act)) = router::route(text) {
                let is_guide = matches!(act, Act::Everyday(everyday::Action::Guide(_) | everyday::Action::Apple(..) | everyday::Action::AppleChoices(_)) | Act::Settings(super::settings::Action::Guide(_)));
                if is_guide {
                    return out(Some(Routed::Act(act)), Source::Guide);
                }
                if super::read_only(&act) {
                    return out(Some(Routed::Act(act)), Source::Rules);
                }
                if let Some(ask) = router::say_it(&act) {
                    super::item(&ask, "", &format!("ask:{ask}"), None);
                    return out(Some(Routed::Reply(format!("I'm not sure I understood, so I haven't done anything. Did you mean: “{ask}”?"))), Source::Clarify);
                }
            }
        }
        let both: f32 = p.prob + p.others.first().map(|o| o.1).unwrap_or(0.0);
        if both >= ASK {
            if let Some(q) = clarify(&p) {
                return out(Some(q), Source::Clarify);
            }
        }
        return match guide(text) {
            Some(g) => out(Some(g), Source::Guide),
            None if b == Behavior::Explain => out(Some(Routed::Reply("Which task would you like instructions for? Include the app or setting name.".into())), Source::Clarify),
            None => out(None, Source::None),
        };
    }
    match (b, p.family.as_str()) {
        (_, "NONE") => match router::route(text) {
            Some(r @ Routed::Reply(_)) => out(Some(r), Source::Reply),
            // Small talk with no fixed answer still gets one.
            _ if b == Behavior::Perform && p.prob >= 0.9 && second_choice(text, &p).is_none() => {
                out(Some(Routed::Reply("Okay. Tell me whenever you need something done on your Mac.".into())), Source::Reply)
            }
            _ if b == Behavior::Perform => match second_choice(text, &p) {
                Some((act, source)) => acted(act, source),
                None => out(None, Source::None),
            },
            _ => out(None, Source::None),
        },
        (_, "GUIDE") => match guide(text) {
            Some(g) => out(Some(g), Source::Guide),
            None => out(None, Source::None),
        },
        // A question whose answer is the action itself ("how do you spell
        // necessary", "how much battery do I have") is answered by doing it:
        // such actions only read, they change nothing.
        (Behavior::Explain, _) => match instructions(text) {
            Some(r) => out(Some(r), Source::Explain),
            None => match build(text, &p) {
                Ok((act, source)) if super::read_only(&act) => out(Some(Routed::Act(act)), source),
                _ => out(Some(how_to_ask(text, &p)), Source::Explain),
            },
        },
        // "Don't" was answered above; only small talk reaches here as Prohibit.
        (Behavior::Perform | Behavior::Prohibit, _) => match build(text, &p).or_else(|e| second_choice(text, &p).ok_or(e)) {
            Ok((act, source)) => acted(act, source),
            Err(typed::BuildError::Missing(slot)) | Err(typed::BuildError::Invalid(slot)) => {
                let ask = intent::model().and_then(|m| m.template(&p.family)).map(|t| t.0.replace('{', "<").replace('}', ">")).unwrap_or_default();
                out(Some(Routed::Reply(format!("I think I know what you want, but I'm missing the {slot}. Say it like this: “{ask}”."))), Source::Clarify)
            }
            Err(typed::BuildError::Untyped) => {
                let ask = intent::model().and_then(|m| m.template(&p.family)).map(|t| t.0.replace('{', "<").replace('}', ">")).unwrap_or_default();
                out(Some(Routed::Reply(format!("I think I know what you want, but I couldn't read the details. Say it like this: “{ask}”."))), Source::Clarify)
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// These run only where a model that reads behaviour is present (a developer
    /// checkout after training); the model is not in the repository.
    fn ready() -> bool {
        intent::reads_behavior()
    }

    #[test]
    fn explicit_command_lines_never_reach_the_model() {
        let o = interpret("ls -la | head");
        assert_eq!(o.source, Source::Explicit);
        assert!(matches!(o.routed, Some(Routed::Act(Act::Shell(_)))));
    }

    #[test]
    fn a_prohibition_changes_nothing() {
        if !ready() {
            return;
        }
        for request in ["do not turn off wi-fi", "don't empty the trash", "please don't restart my mac", "never delete my downloads"] {
            let o = interpret(request);
            assert!(matches!(o.routed, Some(Routed::Reply(_))), "{request}: {:?}", o.source);
            assert_eq!(o.source, Source::Prohibit, "{request}");
        }
    }

    #[test]
    fn forbidding_wording_never_starts_a_change_at_once() {
        if !ready() {
            return;
        }
        for request in ["I don't want the Cleanup shortcut to run", "don't wait for the schedule, take a backup immediately", "no need to restart, just lock the screen"] {
            let o = interpret(request);
            if let Some(Routed::Act(a)) = &o.routed {
                assert!(super::super::read_only(a) || o.needs_confirmation(request), "{request}: {a:?} would run at once");
            }
        }
    }

    #[test]
    fn a_how_to_question_gets_instructions_not_the_action() {
        if !ready() {
            return;
        }
        for request in ["how do I empty my trash", "how do i turn off wifi", "what's the way to restart my mac"] {
            let o = interpret(request);
            let safe = match &o.routed {
                Some(Routed::Reply(_)) | None => true,
                Some(Routed::Act(a)) => super::super::read_only(a),
            };
            assert!(safe, "{request}: {:?}", o.source);
        }
    }

    #[test]
    fn a_plain_request_becomes_its_typed_action() {
        if !ready() {
            return;
        }
        let act = |request: &str| match interpret(request).routed {
            Some(Routed::Act(a)) => format!("{a:?}"),
            other => format!("{:?}", other.map(|_| "reply")),
        };
        assert_eq!(act("empty my trash"), "EmptyTrash");
        assert_eq!(act("turn off wifi"), "WifiSet(false)");
        assert_eq!(act("convert Quarterly Review.docx to PDF"), "Media(DocToPdf(Given([\"Quarterly Review.docx\"])))");
    }
}
