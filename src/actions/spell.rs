//! Spelling correction for requests OSBox didn't understand: "trun on drak mode",
//! "start soptify", "emtpy the tarsh". Used only when a request doesn't route as
//! typed. A word is corrected only when it is neither a word OSBox knows (vocab.txt,
//! built from the actions by tools/make-vocab.py) nor an English word (the Mac's own
//! /usr/share/dict/words), and exactly one known word is a likely slip away from it.
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

const VOCAB: &str = include_str!("vocab.txt");

/// OSBox's words and how often they appear (more common wins a tie).
fn vocab() -> &'static HashMap<&'static str, u32> {
    static V: OnceLock<HashMap<&'static str, u32>> = OnceLock::new();
    V.get_or_init(|| {
        VOCAB
            .lines()
            .filter_map(|l| l.split_once('\t'))
            .map(|(w, n)| (w, n.parse().unwrap_or(1)))
            .collect()
    })
}

/// English words (macOS's word list), lowercased.
fn english() -> &'static HashSet<String> {
    static E: OnceLock<HashSet<String>> = OnceLock::new();
    E.get_or_init(|| {
        ["/usr/share/dict/words", "/usr/share/dict/propernames"]
            .iter()
            .flat_map(|f| std::fs::read_to_string(f).unwrap_or_default().lines().map(str::to_lowercase).collect::<Vec<_>>())
            .collect()
    })
}

/// Words of installed apps' names ("spotify", "safari", "whatsapp").
fn app_words() -> &'static HashSet<String> {
    static A: OnceLock<HashSet<String>> = OnceLock::new();
    A.get_or_init(|| {
        super::mac::installed_apps()
            .into_iter()
            .flat_map(|(n, _)| n.split_whitespace().map(str::to_string).collect::<Vec<_>>())
            .filter(|w| w.len() >= 3 && w.chars().all(|c| c.is_ascii_alphabetic()))
            .collect()
    })
}

/// Whether a word needs no correction: a word OSBox or English knows, including
/// its plural and -ed / -ing forms.
fn known(w: &str) -> bool {
    let is = |x: &str| vocab().contains_key(x) || app_words().contains(x);
    if is(w) {
        return true;
    }
    for suffix in ["s", "es", "ed", "d", "ing", "er", "ly", "'s"] {
        if let Some(stem) = w.strip_suffix(suffix) {
            if stem.len() >= 3 && (is(stem) || (suffix == "ing" && is(&format!("{stem}e")))) {
                return true;
            }
        }
    }
    false
}

/// Neighbouring keys on a Mac keyboard: hitting the one next door is the
/// commonest slip, so it counts as half a mistake.
fn next_door(a: u8, b: u8) -> bool {
    const ROWS: [&[u8]; 3] = [b"qwertyuiop", b"asdfghjkl", b"zxcvbnm"];
    let at = |c: u8| ROWS.iter().enumerate().find_map(|(r, row)| row.iter().position(|k| *k == c).map(|p| (r as i32, p as i32)));
    match (at(a), at(b)) {
        (Some((r1, c1)), Some((r2, c2))) => (r1 - r2).abs() <= 1 && (c1 - c2).abs() <= 1 && (r1, c1) != (r2, c2),
        _ => false,
    }
}

/// Typing distance in half-mistakes: swapped neighbours or a key next door
/// cost 1; a wrong, missing or extra letter costs 2.
fn distance(a: &[u8], b: &[u8]) -> usize {
    let (n, m) = (a.len(), b.len());
    let mut d = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = 2 * i;
    }
    for j in 0..=m {
        d[0][j] = 2 * j;
    }
    for i in 1..=n {
        for j in 1..=m {
            let cost = if a[i - 1] == b[j - 1] { 0 } else if next_door(a[i - 1], b[j - 1]) { 1 } else { 2 };
            d[i][j] = (d[i - 1][j] + 2).min(d[i][j - 1] + 2).min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
            }
        }
    }
    d[n][m]
}

/// The known word a misspelt word most likely meant, if one clearly stands out.
fn best(word: &str) -> Option<String> {
    let w = word.as_bytes();
    // Short words allow one slip; longer words two (in half-mistakes).
    let max = if w.len() <= 5 { 2 } else { 4 };
    let starts_alike = |c: &[u8]| c[0] == w[0] || (c.len() > 1 && w.len() > 1 && c[0] == w[1] && c[1] == w[0]);
    let mut found: Vec<(usize, u32, String)> = vec![];
    let candidates = vocab().iter().map(|(k, n)| (k.to_string(), *n)).chain(app_words().iter().map(|a| (a.clone(), 20)));
    for (cand, count) in candidates {
        let c = cand.as_bytes();
        if c.len() < 3 || c.len().abs_diff(w.len()) > 2 || !starts_alike(c) || cand.contains('\'') {
            continue;
        }
        let d = distance(w, c);
        if d <= max {
            found.push((d, count, cand));
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    found.dedup_by(|a, b| a.2 == b.2);
    let first = found.first()?;
    // Two equally close words of similar weight: too unsure to pick one.
    if let Some(second) = found.get(1) {
        if second.0 == first.0 && second.1 * 3 > first.1 {
            return None;
        }
    }
    Some(first.2.clone())
}

/// The request with its misspelt words corrected, and what was changed
/// ("trun" → "turn"), or None when nothing looked misspelt.
#[cfg(test)]
pub fn correct(input: &str) -> Option<(String, Vec<(String, String)>)> {
    correct_with(input, true)
}

/// Which of these words the Mac's own spelling dictionary knows (the one behind
/// every app's red underlines: it knows "pasta", names and modern words that the
/// old word list lacks). One quick call for all of them; remembered afterwards.
fn real_words(words: &[String]) -> HashSet<String> {
    use std::sync::Mutex;
    static SEEN: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();
    let seen = SEEN.get_or_init(|| Mutex::new(HashMap::new()));
    let mut cache = seen.lock().unwrap_or_else(|e| e.into_inner());
    let ask: Vec<&String> = words.iter().filter(|w| !cache.contains_key(*w)).collect();
    if !ask.is_empty() {
        let js = format!(
            "ObjC.import('AppKit'); var sc=$.NSSpellChecker.sharedSpellChecker; sc.automaticallyIdentifiesLanguages=false; sc.setLanguage('en'); {}.map(function(w){{ var ok=function(x){{ return sc.checkSpellingOfStringStartingAt($(x),0).length==0; }}; return (ok(w) || ok(w.charAt(0).toUpperCase()+w.slice(1))) ? '1' : '0'; }}).join('')",
            serde_json::to_string(&ask).unwrap_or_default()
        );
        if let Ok(out) = super::mac::jxa(&js) {
            for (w, ok) in ask.iter().zip(out.trim().chars()) {
                cache.insert((*w).clone(), ok == '1');
            }
        }
    }
    // The old word list is only a fallback: it has many obscure words ("floder").
    words.iter().filter(|w| cache.get(*w).copied().unwrap_or_else(|| english().contains(*w))).cloned().collect()
}

/// `_english_too` is kept for callers; real English words are never changed now
/// that the Mac's English spelling dictionary decides what a real word is.
pub fn correct_with(input: &str, _english_too: bool) -> Option<(String, Vec<(String, String)>)> {
    // Quoted text, paths and commands are left exactly as typed.
    if input.contains(['"', '“', '/', '$', '|', '`', '=']) {
        return None;
    }
    let before_colon = input.split(':').next().unwrap_or(input);
    let unknown: Vec<String> = before_colon
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .map(str::to_lowercase)
        .filter(|w| w.len() >= 4 && w.chars().all(|c| c.is_ascii_alphabetic()) && !known(w))
        .collect();
    if unknown.is_empty() {
        return None;
    }
    let real = real_words(&unknown);
    let mut changes = vec![];
    let mut out = String::with_capacity(input.len());
    let mut word = String::new();
    let mut first = true;
    let after_colon = false; // (the loop stops at a colon)
    let mut flush = |word: &mut String, out: &mut String, changes: &mut Vec<(String, String)>| {
        if !word.is_empty() {
            let lower = word.to_lowercase();
            // A capitalised word after the first is usually a name or a file's name.
            let name = !first && word.chars().next().is_some_and(char::is_uppercase);
            first = false;
            let fixed = (!name && !after_colon && lower.len() >= 4 && lower.chars().all(|c| c.is_ascii_alphabetic()) && !known(&lower))
                .then(|| best(&lower))
                .flatten()
                // A real English word ("trun" is one, barely) is changed only into a
                // word OSBox uses a lot; rarer English words are left alone.
                // Real words and names ("pasta", "john") are never changed.
                .filter(|_| !real.contains(&lower));
            match fixed {
                Some(f) => {
                    changes.push((word.clone(), f.clone()));
                    out.push_str(&f);
                }
                None => out.push_str(word),
            }
            word.clear();
        }
    };
    for ch in input.chars() {
        if ch.is_alphanumeric() || ch == '\'' {
            word.push(ch);
        } else {
            flush(&mut word, &mut out, &mut changes);
            out.push(ch);
            // Text after a colon is pasted (an error, a command): left as it is.
            if ch == ':' {
                break;
            }
        }
    }
    if let Some(at) = input.find(':') {
        if out.len() <= at + 1 {
            out.push_str(&input[at + 1..]);
        }
    }
    flush(&mut word, &mut out, &mut changes);
    (!changes.is_empty()).then_some((out, changes))
}

/// "(I read “trun” as “turn”.)"
pub fn note(changes: &[(String, String)]) -> String {
    let parts: Vec<String> = changes.iter().map(|(a, b)| format!("“{a}” as “{b}”")).collect();
    format!("(I read {}.)\n\n", parts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corrects_slips_but_not_real_words() {
        let fixed = |s: &str| correct(s).map(|c| c.0);
        assert_eq!(fixed("trun on drak mode").as_deref(), Some("turn on dark mode"));
        assert_eq!(fixed("emtpy the tarsh").as_deref(), Some("empty the trash"));
        assert_eq!(fixed("restrat my mac").as_deref(), Some("restart my mac"));
        assert_eq!(fixed("turn off bluetoth").as_deref(), Some("turn off bluetooth"));
        assert_eq!(fixed("take a screnshot").as_deref(), Some("take a screenshot"));
        // Real words, names and commands stay as typed.
        assert_eq!(fixed("call Priya about the report"), None);
        assert_eq!(fixed("open ~/Documents/budgett.xlsx"), None);
        assert_eq!(fixed("turn on dark mode"), None);
    }
}
