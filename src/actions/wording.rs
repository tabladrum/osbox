//! Everyday wordings for OSBox's own commands (tools/build-wording.py): when a
//! request doesn't match a command's rules directly, the command whose known
//! wordings are closest to it (same method as the Mac guide search). The engine
//! shows what it understood and asks before anything that changes the Mac.
use super::macguide::terms;
use flate2::read::GzDecoder;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::OnceLock;

const DATA: &[u8] = include_bytes!("wording.json.gz");

struct Index {
    /// Every known wording, as typed (lowercase), and its command.
    exact: HashMap<String, String>,
    phrases: Vec<String>,
    /// Per command: the word sets of its own phrase and of each known wording.
    sets: Vec<Vec<HashSet<String>>>,
    df: HashMap<String, usize>,
}

fn index() -> &'static Index {
    static I: OnceLock<Index> = OnceLock::new();
    I.get_or_init(|| {
        let mut json = String::new();
        let _ = GzDecoder::new(DATA).read_to_string(&mut json);
        let rows: Vec<serde_json::Value> = serde_json::from_str(&json).unwrap_or_default();
        let mut by_phrase: HashMap<String, Vec<String>> = HashMap::new();
        let mut exact: HashMap<String, String> = HashMap::new();
        for r in &rows {
            if let (Some(say), Some(phrase)) = (r["say"].as_str(), r["phrase"].as_str()) {
                by_phrase.entry(phrase.to_string()).or_default().push(say.to_string());
                exact.insert(plain(say), phrase.to_string());
            }
        }
        let mut phrases: Vec<String> = by_phrase.keys().cloned().collect();
        phrases.sort();
        let mut sets = vec![];
        let mut df: HashMap<String, usize> = HashMap::new();
        for p in &phrases {
            let mut s: Vec<HashSet<String>> = vec![terms(p).into_iter().collect()];
            s.extend(by_phrase[p].iter().map(|w| terms(w).into_iter().collect()));
            let all: HashSet<&String> = s.iter().flatten().collect();
            for w in all {
                *df.entry(w.clone()).or_default() += 1;
            }
            sets.push(s);
        }
        Index { exact, phrases, sets, df }
    })
}

fn plain(t: &str) -> String {
    t.trim().trim_end_matches(['?', '.', '!']).to_lowercase().replace('’', "'").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The command for a wording OSBox knows word for word.
pub fn exact(request: &str) -> Option<String> {
    index().exact.get(&plain(request)).cloned()
}

/// The command phrase whose wordings best match the request, and how well (0–1.3).
pub fn closest(request: &str) -> Option<(String, f32)> {
    let ix = index();
    let q: HashSet<String> = terms(request).into_iter().collect();
    if q.is_empty() {
        return None;
    }
    let n = ix.phrases.len() as f32;
    let idf = |w: &String| ((n + 1.0) / (*ix.df.get(w).unwrap_or(&0) as f32 + 0.5)).ln();
    let q_weight: f32 = q.iter().map(idf).sum();
    let mut best: Option<(usize, f32)> = None;
    for (i, sets) in ix.sets.iter().enumerate() {
        let mut fits: Vec<f32> = sets
            .iter()
            .filter_map(|set| {
                let shared: f32 = q.intersection(set).map(idf).sum();
                if shared == 0.0 {
                    return None;
                }
                let whole: f32 = set.iter().map(idf).sum();
                let (p, r) = (shared / q_weight, shared / whole.max(1e-6));
                Some(2.0 * p * r / (p + r))
            })
            .collect();
        fits.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
        let score = fits.first().copied().unwrap_or(0.0) + 0.3 * fits.get(1).copied().unwrap_or(0.0);
        if score > best.map(|b| b.1).unwrap_or(0.0) {
            best = Some((i, score));
        }
    }
    best.map(|(i, s)| (ix.phrases[i].clone(), s))
}
