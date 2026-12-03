use std::collections::{BTreeMap, HashSet};
pub const WEIGHTS: &str = include_str!("../model/weights.tsv");

/// Cosine similarity against one sparse centroid per intent.
pub fn predict(input: &str) -> Option<(&'static str, f64)> {
    let words: HashSet<_> = input
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| {
            !s.is_empty()
                && !include_str!("../model/stopwords.txt")
                    .split_whitespace()
                    .any(|w| w == *s)
        })
        .collect();
    if words.is_empty() {
        return None;
    }
    let mut classes = BTreeMap::new();
    for row in WEIGHTS.lines() {
        let mut cols = row.split('\t');
        let (label, word, weight) = (
            cols.next()?,
            cols.next()?,
            cols.next()?.parse::<f64>().ok()?,
        );
        let (dot, norm) = classes.entry(label).or_insert((0.0, 0.0));
        if words.contains(word) {
            *dot += weight;
        }
        *norm += weight * weight;
    }
    let mut ranked: Vec<_> = classes
        .into_iter()
        .map(|(label, (dot, norm))| (label, dot / (norm * words.len() as f64).sqrt()))
        .collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    let best = ranked[0];
    (best.1 >= 0.36 && best.1 - ranked[1].1 >= 0.11).then_some(best)
}
