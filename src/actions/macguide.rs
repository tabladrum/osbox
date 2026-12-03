//! OSBox's short offline guidance for tasks indexed from Apple's Mac User Guide
//! (tools/extract-mac-tasks.py and tools/build-macguide.py), searched when no fixed
//! action matches. The answer uses OSBox-authored wording, a button that
//! opens the exact System Settings page when Apple's page has one, and the next
//! closest tasks. Nothing here changes the Mac.
use super::{done, mac, Outcome};
use flate2::read::GzDecoder;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::OnceLock;

const DATA: &[u8] = include_bytes!("macguide.json.gz");

pub struct Task {
    pub task: String,
    pub topic: String,
    pub url: String,
    pub settings: String,
    pub steps: String,
    pub intro: String,
    pub say: Vec<String>,
}

struct Index {
    tasks: Vec<Task>,
    /// Per task: the word sets of its name, its page title and each everyday phrasing.
    names: Vec<Vec<HashSet<String>>>,
    /// Per task: word counts in the authored summary and search keywords.
    body: Vec<HashMap<String, u32>>,
    /// In how many tasks each word appears.
    df: HashMap<String, usize>,
}

const STOP: &[&str] = &[
    "the", "and", "for", "you", "your", "can", "how", "what", "this", "that", "with", "from", "are", "use", "using",
    "mac", "macbook", "want", "make", "get", "set", "into", "about", "does", "have", "has", "not", "all", "any", "its",
    "please", "need", "show", "change", "turn", "open", "see", "find", "way", "when", "where", "why", "who", "which",
    "will", "should", "could", "would", "there", "their", "them", "then", "than", "also", "just", "only", "some",
    "more", "most", "other", "such", "each", "own", "same", "one", "two", "off", "doesn", "don", "can't", "i'm",
];

/// Lowercase words without common words, with plurals and -ing/-ed reduced.
pub fn terms(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 2 && !STOP.contains(w) && w.chars().any(char::is_alphabetic))
        .map(stem)
        .collect()
}

fn stem(w: &str) -> String {
    for (suffix, keep) in [("ies", "y"), ("ing", ""), ("ed", ""), ("es", ""), ("s", "")] {
        if let Some(base) = w.strip_suffix(suffix) {
            if base.len() >= 3 && !(suffix == "s" && base.ends_with('s')) {
                return format!("{base}{keep}");
            }
        }
    }
    w.to_string()
}

fn index() -> &'static Index {
    static I: OnceLock<Index> = OnceLock::new();
    I.get_or_init(|| {
        let mut json = String::new();
        let _ = GzDecoder::new(DATA).read_to_string(&mut json);
        let rows: Vec<serde_json::Value> = serde_json::from_str(&json).unwrap_or_default();
        let s = |v: &serde_json::Value, k: &str| v[k].as_str().unwrap_or("").to_string();
        let tasks: Vec<Task> = rows
            .iter()
            .map(|v| Task {
                task: s(v, "task"),
                topic: s(v, "topic").trim_end_matches(" on Mac").to_string(),
                url: s(v, "url"),
                settings: s(v, "settings"),
                steps: s(v, "steps"),
                intro: s(v, "intro"),
                say: v["say"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            })
            .collect();
        let mut names = vec![];
        let mut body = vec![];
        let mut df: HashMap<String, usize> = HashMap::new();
        for (t, row) in tasks.iter().zip(&rows) {
            let mut sets: Vec<HashSet<String>> = vec![terms(&t.task).into_iter().collect(), terms(&t.topic).into_iter().collect()];
            sets.extend(t.say.iter().map(|p| terms(p).into_iter().collect()));
            let all: HashSet<&String> = sets.iter().flatten().collect();
            for w in all {
                *df.entry(w.clone()).or_default() += 1;
            }
            let mut counts: HashMap<String, u32> = HashMap::new();
            for w in terms(&format!("{} {} {}", t.steps, t.intro, s(row, "kw"))) {
                *counts.entry(w).or_default() += 1;
            }
            names.push(sets);
            body.push(counts);
        }
        Index { tasks, names, body, df }
    })
}

/// The task with exactly this name (case ignored): what the router model answers
/// as "mac guide: <task name>".
pub fn by_name(name: &str) -> Option<usize> {
    // Apple's titles use curly apostrophes and non-breaking spaces ("Apple\u{a0}Account").
    let plain = |t: &str| t.trim().trim_end_matches('.').to_lowercase().replace('’', "'").replace('\u{a0}', " ");
    let name = plain(name);
    index().tasks.iter().position(|t| plain(&t.task) == name)
}

pub fn task(i: usize) -> Option<&'static Task> {
    index().tasks.get(i)
}

/// The tasks that best match a request, best first, with their scores (0–1.5).
/// A task scores by its closest name or phrasing: how much of the request's
/// meaning it covers and how much of it the request covers (rare words count
/// more), plus a little for its second-closest phrasing and authored guidance.
pub fn search(request: &str, max: usize) -> Vec<(usize, f32)> {
    let ix = index();
    // Floating-point sums must use a stable word order. Randomized HashSet
    // iteration can otherwise reorder equally relevant guide suggestions.
    let mut q = terms(request);
    q.sort();
    q.dedup();
    if q.is_empty() {
        return vec![];
    }
    let n = ix.tasks.len() as f32;
    let idf = |w: &String| ((n + 1.0) / (*ix.df.get(w).unwrap_or(&0) as f32 + 0.5)).ln();
    let q_weight: f32 = q.iter().map(idf).sum();
    let lower = request.trim().to_lowercase();
    let mut scored: Vec<(usize, f32)> = (0..ix.tasks.len())
        .filter_map(|i| {
            let mut fits: Vec<f32> = ix.names[i]
                .iter()
                .filter_map(|set| {
                    let shared: f32 = q.iter().filter(|w| set.contains(*w)).map(idf).sum();
                    if shared == 0.0 {
                        return None;
                    }
                    let mut words: Vec<_> = set.iter().collect();
                    words.sort();
                    let whole: f32 = words.into_iter().map(idf).sum();
                    let (p, r) = (shared / q_weight, shared / whole.max(1e-6));
                    Some(2.0 * p * r / (p + r))
                })
                .collect();
            fits.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
            let body: f32 = q.iter().filter_map(|w| ix.body[i].get(w).map(|c| idf(w) * (*c).min(3) as f32)).sum::<f32>() / (q_weight * 3.0);
            let mut score = fits.first().copied().unwrap_or(0.0) + 0.3 * fits.get(1).copied().unwrap_or(0.0) + 0.5 * body;
            if ix.tasks[i].say.iter().any(|p| *p == lower) || ix.tasks[i].task.to_lowercase() == lower {
                score += 1.0;
            }
            (score > 0.0).then_some((i, score))
        })
        .collect();
    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    // A weak best match is no answer: better "I don't know" than the wrong page.
    scored.into_iter().filter(|s| s.1 >= 0.45).take(max).collect()
}

/// Shows one task: OSBox's guidance, an Open button, and the closest other tasks.
pub fn show(i: usize, others: &[usize]) -> Result<Outcome, String> {
    let t = task(i).ok_or("That guide entry is missing.")?;
    let mut steps = t.steps.trim().to_string();
    if steps.len() < 60 && !t.intro.is_empty() {
        steps = format!("{}\n{steps}", t.intro.trim());
    }
    let steps: String = steps.lines().take(14).collect::<Vec<_>>().join("\n");
    if !t.settings.is_empty() {
        super::item("Open these settings", "System Settings", &format!("url:{}", t.settings), None);
    }
    super::item("Read it on Apple's site", &t.topic, &format!("url:{}", t.url), None);
    for o in others {
        if let Some(other) = task(*o) {
            super::item(&other.task, &other.topic, &format!("ask:mac guide: {}", other.task), None);
        }
    }
    let open_hint = if t.settings.is_empty() { "" } else { "\n\n(Click “Open these settings” to go straight there.)" };
    let _ = mac::windows_allowed();
    done(
        format!("{}\n\n{steps}{open_hint}\n\nOSBox guidance. Apple reference: “{}”.", t.task, t.topic),
        format!("Offline Mac User Guide: task {i}"),
    )
}

/// "Which of these do you mean?" with each task as a row to click.
pub fn choices(list: &[usize]) -> Result<Outcome, String> {
    let mut lines = vec!["I'm not sure which you mean. Pick one:".to_string()];
    for (n, i) in list.iter().enumerate() {
        if let Some(t) = task(*i) {
            super::item(&t.task, &t.topic, &format!("ask:mac guide: {}", t.task), None);
            lines.push(format!("  {}. {} ({})", n + 1, t.task, t.topic));
        }
    }
    lines.push("Or say it another way.".into());
    done(lines.join("\n"), "Offline Mac User Guide: close matches")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_apples_answers() {
        let top = |q: &str| search(q, 1).first().and_then(|(i, _)| task(*i)).map(|t| format!("{} / {}", t.task, t.topic)).unwrap_or_default().to_lowercase();
        assert!(top("turn on live captions").contains("caption"), "{}", top("turn on live captions"));
        assert!(top("use stacks on desktop").contains("stack"));
        assert!(top("restore a file from time machine").contains("time machine"));
        assert!(top("add a widget").contains("widget"));
        assert!(search("xyzzy plugh", 1).is_empty());
    }
}
