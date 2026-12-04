//! OSBox's trained intent model (tools/train-intent.py): a small text encoder
//! (MiniLM-L6, 22M parameters) that reads a request and gives
//!   - the action FAMILY it means ("Settings(DarkMode(On))", "OpenApp", "GUIDE",
//!     "NONE"), with a probability, and
//!   - the DETAIL words in it ("Safari" as `app`, "tomorrow at 8am" as `when`).
//! The family's template filled with those words is a fixed command that OSBox's
//! action code runs (see actions::route_fixing). Runs offline on the CPU through
//! Apple's Accelerate library: no extra dependencies, a few milliseconds a request.
//!
//! The model file sits in the common runtime's Resources folder, packaged with
//! either frontend. Development checkouts use target/intent/intent.bin.
//! OSBOX_INTENT_MODEL is an explicit override.
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;

#[link(name = "Accelerate", kind = "framework")]
extern "C" {
    fn cblas_sgemm(order: i32, ta: i32, tb: i32, m: i32, n: i32, k: i32, alpha: f32, a: *const f32, lda: i32, b: *const f32, ldb: i32, beta: f32, c: *mut f32, ldc: i32);
}
const ROW_MAJOR: i32 = 101;
const NO_TRANS: i32 = 111;
const TRANS: i32 = 112;

pub struct Model {
    hidden: usize,
    heads: usize,
    layers: usize,
    eps: f32,
    maxlen: usize,
    families: Vec<String>,
    tags: Vec<String>,
    /// family -> (template, slot names)
    templates: HashMap<String, (String, Vec<String>)>,
    vocab: HashMap<String, u32>,
    t: HashMap<String, Vec<f32>>,
}

#[derive(Debug, Clone)]
pub struct Prediction {
    pub family: String,
    pub prob: f32,
    /// The next most likely families.
    pub others: Vec<(String, f32)>,
    /// Detail name -> the words from the request.
    pub slots: Vec<(String, String)>,
    /// What the person wants done with the operation: probabilities of
    /// [perform, explain, prohibit]. None for models trained without it.
    pub behavior: Option<[f32; 3]>,
}

/// A compact logistic classifier trained on paired instruction and action
/// requests. The operation encoder and this classifier share the original text.
pub fn explanation_probability(text: &str) -> f32 {
    static MODE: OnceLock<(f32, HashMap<String, f32>)> = OnceLock::new();
    let (bias, weights) = MODE.get_or_init(|| serde_json::from_str(include_str!("request-mode.json")).expect("valid request mode weights"));
    // Politeness can precede either mode ("could you show me how to ...").
    let normalized = crate::actions::router::normalize(text);
    let words: Vec<_> = normalized.s.split_whitespace().take(6).collect();
    let logit = (1..=words.len()).filter_map(|n| weights.get(&words[..n].join(" "))).sum::<f32>() + bias;
    1.0 / (1.0 + (-logit).exp())
}

fn f16_to_f32(h: u16) -> f32 {
    let sign = ((h >> 15) as u32) << 31;
    let exp = ((h >> 10) & 0x1f) as u32;
    let frac = (h & 0x3ff) as u32;
    let bits = match exp {
        0 if frac == 0 => sign,
        0 => {
            // Subnormal: normalise.
            let mut e = 127 - 15 + 1;
            let mut f = frac;
            while f & 0x400 == 0 {
                f <<= 1;
                e -= 1;
            }
            sign | ((e as u32) << 23) | ((f & 0x3ff) << 13)
        }
        31 => sign | 0x7f80_0000 | (frac << 13),
        _ => sign | ((exp + 127 - 15) << 23) | (frac << 13),
    };
    f32::from_bits(bits)
}

fn model_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("OSBOX_INTENT_MODEL") {
        return Some(PathBuf::from(p));
    }
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let dir = exe.parent()?;
    // A packaged runtime must stand on its own. A missing packaged model must
    // never be silently borrowed from the source checkout used to compile it.
    if dir.join("../Resources/runtime.json").is_file() {
        return Some(dir.join("../Resources/intent.bin"));
    }
    [dir.join("../Resources/intent.bin"), dir.join("intent.bin"), dir.join("../../target/intent/intent.bin"), dir.join("../intent/intent.bin"), PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/target/intent/intent.bin"))]
        .into_iter()
        .find(|p| p.exists())
}

impl Model {
    fn load() -> Option<Model> {
        let bytes = std::fs::read(model_path()?).ok()?;
        if bytes.len() < 16 || &bytes[..8] != b"OSBXINT1" {
            return None;
        }
        let hlen = u64::from_le_bytes(bytes[8..16].try_into().ok()?) as usize;
        let header: Value = serde_json::from_slice(&bytes[16..16 + hlen]).ok()?;
        let data = &bytes[16 + hlen..];
        let cfg = &header["config"];
        let strings = |v: &Value| v.as_array().map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect::<Vec<_>>()).unwrap_or_default();
        let mut t = HashMap::new();
        for (name, info) in header["tensors"].as_object()? {
            let off = info["offset"].as_u64()? as usize;
            let len = info["bytes"].as_u64()? as usize;
            let raw = data.get(off..off + len)?;
            t.insert(name.clone(), raw.chunks_exact(2).map(|c| f16_to_f32(u16::from_le_bytes([c[0], c[1]]))).collect());
        }
        let mut templates = HashMap::new();
        for (fam, v) in header["templates"].as_object().cloned().unwrap_or_default() {
            templates.insert(fam, (v["template"].as_str().unwrap_or("").to_string(), strings(&v["slots"])));
        }
        let vocab = strings(&header["vocab"]).into_iter().enumerate().filter(|(_, w)| !w.is_empty()).map(|(i, w)| (w, i as u32)).collect();
        Some(Model {
            hidden: cfg["hidden_size"].as_u64()? as usize,
            heads: cfg["num_attention_heads"].as_u64()? as usize,
            layers: cfg["num_hidden_layers"].as_u64()? as usize,
            eps: cfg["layer_norm_eps"].as_f64().unwrap_or(1e-12) as f32,
            maxlen: header["maxlen"].as_u64().unwrap_or(48) as usize,
            families: strings(&header["families"]),
            tags: strings(&header["tags"]),
            templates,
            vocab,
            t,
        })
    }

    fn w(&self, name: &str) -> &[f32] {
        self.t.get(name).map(Vec::as_slice).unwrap_or(&[])
    }

    /// y[rows, out] = x[rows, in] · W[out, in]ᵀ + b
    fn linear(&self, x: &[f32], rows: usize, inp: usize, name: &str) -> Vec<f32> {
        let w = self.w(&format!("{name}.weight"));
        let b = self.w(&format!("{name}.bias"));
        let out = b.len();
        let mut y = vec![0.0f32; rows * out];
        for r in 0..rows {
            y[r * out..(r + 1) * out].copy_from_slice(b);
        }
        unsafe {
            cblas_sgemm(ROW_MAJOR, NO_TRANS, TRANS, rows as i32, out as i32, inp as i32, 1.0, x.as_ptr(), inp as i32, w.as_ptr(), inp as i32, 1.0, y.as_mut_ptr(), out as i32);
        }
        y
    }

    fn layer_norm(&self, x: &mut [f32], name: &str) {
        let g = self.w(&format!("{name}.weight"));
        let b = self.w(&format!("{name}.bias"));
        let h = self.hidden;
        for row in x.chunks_mut(h) {
            let mean = row.iter().sum::<f32>() / h as f32;
            let var = row.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / h as f32;
            let inv = 1.0 / (var + self.eps).sqrt();
            for (i, v) in row.iter_mut().enumerate() {
                *v = (*v - mean) * inv * g[i] + b[i];
            }
        }
    }

    /// The encoder: token ids -> one vector per token.
    fn encode(&self, ids: &[u32]) -> Vec<f32> {
        let (h, n) = (self.hidden, ids.len());
        let word = self.w("enc.embeddings.word_embeddings.weight");
        let pos = self.w("enc.embeddings.position_embeddings.weight");
        let typ = self.w("enc.embeddings.token_type_embeddings.weight");
        let mut x = vec![0.0f32; n * h];
        for (i, &id) in ids.iter().enumerate() {
            for j in 0..h {
                x[i * h + j] = word[id as usize * h + j] + pos[i * h + j] + typ[j];
            }
        }
        self.layer_norm(&mut x, "enc.embeddings.LayerNorm");
        let dh = h / self.heads;
        let scale = 1.0 / (dh as f32).sqrt();
        for l in 0..self.layers {
            let p = format!("enc.encoder.layer.{l}");
            let q = self.linear(&x, n, h, &format!("{p}.attention.self.query"));
            let k = self.linear(&x, n, h, &format!("{p}.attention.self.key"));
            let v = self.linear(&x, n, h, &format!("{p}.attention.self.value"));
            let mut ctx = vec![0.0f32; n * h];
            let mut scores = vec![0.0f32; n];
            for head in 0..self.heads {
                let o = head * dh;
                for i in 0..n {
                    let mut max = f32::MIN;
                    for j in 0..n {
                        let mut s = 0.0;
                        for d in 0..dh {
                            s += q[i * h + o + d] * k[j * h + o + d];
                        }
                        scores[j] = s * scale;
                        max = max.max(scores[j]);
                    }
                    let mut sum = 0.0;
                    for s in scores.iter_mut() {
                        *s = (*s - max).exp();
                        sum += *s;
                    }
                    for j in 0..n {
                        let a = scores[j] / sum;
                        for d in 0..dh {
                            ctx[i * h + o + d] += a * v[j * h + o + d];
                        }
                    }
                }
            }
            let attn = self.linear(&ctx, n, h, &format!("{p}.attention.output.dense"));
            for i in 0..x.len() {
                x[i] += attn[i];
            }
            self.layer_norm(&mut x, &format!("{p}.attention.output.LayerNorm"));
            let inter_size = self.w(&format!("{p}.intermediate.dense.bias")).len();
            let mut inter = self.linear(&x, n, h, &format!("{p}.intermediate.dense"));
            for v in inter.iter_mut() {
                *v = 0.5 * *v * (1.0 + erf(*v / std::f32::consts::SQRT_2));
            }
            let out = self.linear(&inter, n, inter_size, &format!("{p}.output.dense"));
            for i in 0..x.len() {
                x[i] += out[i];
            }
            self.layer_norm(&mut x, &format!("{p}.output.LayerNorm"));
        }
        x
    }

    pub fn predict(&self, text: &str) -> Option<Prediction> {
        self.predict_with(text, None)
    }

    /// Like `predict`, but operations that `group` maps to the same key are scored
    /// together (their probabilities add) and the likeliest member represents them.
    pub fn predict_with(&self, text: &str, group: Option<&dyn Fn(&str) -> String>) -> Option<Prediction> {
        let (pieces, spans) = self.tokenize(text);
        if pieces.is_empty() {
            return None;
        }
        let mut ids = vec![self.vocab.get("[CLS]").copied().unwrap_or(101)];
        ids.extend(pieces.iter().take(self.maxlen - 2));
        ids.push(self.vocab.get("[SEP]").copied().unwrap_or(102));
        let n = ids.len();
        let h = self.hidden;
        let x = self.encode(&ids);
        // Family: the mean of all token vectors, as in training.
        let mut pooled = vec![0.0f32; h];
        for i in 0..n {
            for j in 0..h {
                pooled[j] += x[i * h + j] / n as f32;
            }
        }
        let logits = self.linear(&pooled, 1, h, "fam");
        let max = logits.iter().cloned().fold(f32::MIN, f32::max);
        let exps: Vec<f32> = logits.iter().map(|v| (v - max).exp()).collect();
        let sum: f32 = exps.iter().sum();
        let mut ranked: Vec<(usize, f32)> = exps.iter().map(|e| e / sum).enumerate().collect();
        ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        if let Some(group) = group {
            // Add up each group's members; the member ranked first stands for it.
            let mut groups: Vec<(String, usize, f32)> = vec![];
            for (i, p) in &ranked {
                let key = group(&self.families[*i]);
                match groups.iter_mut().find(|g| g.0 == key) {
                    Some(g) => g.2 += p,
                    None => groups.push((key, *i, *p)),
                }
            }
            groups.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
            ranked = groups.into_iter().map(|g| (g.1, g.2)).collect();
        }
        // Details: a B-/I- tag per word piece, joined back into the request's own words.
        let tag_logits = self.linear(&x, n, h, "tag");
        let nt = self.tags.len();
        let chars: Vec<char> = text.chars().collect();
        let mut slots: Vec<(String, usize, usize)> = vec![];
        let mut prev_end: Option<usize> = None;
        let mut word_start = 0;
        for (i, span) in spans.iter().enumerate().take(n - 2) {
            let row = &tag_logits[(i + 1) * nt..(i + 2) * nt];
            let best = row.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal)).map(|b| b.0).unwrap_or(0);
            let tag = &self.tags[best];
            let inside = tag.starts_with("I-");
            let name = tag.strip_prefix("B-").or_else(|| tag.strip_prefix("I-"));
            let glued = prev_end == Some(span.0);
            if !glued {
                word_start = span.0;
            }
            prev_end = Some(span.1);
            match (name, slots.last_mut()) {
                // A piece of the same word ("con" + "fig.json") always joins the detail before it.
                (_, Some(last)) if glued && last.2 == span.0 && name.is_some() => last.2 = span.1,
                // Words of the same kind with only spaces between ("Microsoft" "Teams") join too.
                (Some(nm), Some(last)) if last.0 == nm && chars[last.2..span.0].iter().all(|c| c.is_whitespace()) => last.2 = span.1,
                // A continuation ("I-") of the detail that ended a word or two
                // earlier: the words between were missed, not a new detail
                // ("into an" … "GIF").
                (Some(nm), Some(last)) if inside && last.0 == nm && {
                    let gap: String = chars[last.2..word_start].iter().collect();
                    gap.split_whitespace().count() <= 2 && !gap.contains([',', ';', '.', ':']) && !gap.split_whitespace().any(|w| matches!(w.to_lowercase().as_str(), "and" | "or" | "to" | "from" | "into" | "then"))
                } => last.2 = span.1,
                // A detail never starts in the middle of a word.
                (Some(nm), _) => slots.push((nm.to_string(), word_start, span.1)),
                (None, Some(last)) if glued && last.2 == span.0 => last.2 = span.1,
                (None, _) => {}
            }
        }
        let slots = slots.into_iter().map(|(name, a, b)| (name, chars[a..b].iter().collect::<String>())).collect();
        let (top, prob) = ranked[0];
        // Behaviour head (perform / explain / prohibit), when the model has one.
        let behavior = self.t.contains_key("beh.weight").then(|| {
            let l = self.linear(&pooled, 1, h, "beh");
            let m = l.iter().cloned().fold(f32::MIN, f32::max);
            let e: Vec<f32> = l.iter().map(|v| (v - m).exp()).collect();
            let s: f32 = e.iter().sum();
            [e[0] / s, e.get(1).copied().unwrap_or(0.0) / s, e.get(2).copied().unwrap_or(0.0) / s]
        });
        Some(Prediction {
            family: self.families[top].clone(),
            prob,
            others: ranked[1..4.min(ranked.len())].iter().map(|(i, p)| (self.families[*i].clone(), *p)).collect(),
            slots,
            behavior,
        })
    }

    /// BERT's uncased word-piece tokenizer, keeping each piece's character span.
    fn tokenize(&self, text: &str) -> (Vec<u32>, Vec<(usize, usize)>) {
        let chars: Vec<char> = text.chars().collect();
        // Words: runs of letters/digits; each punctuation mark is a word of its own.
        let mut words: Vec<(usize, usize)> = vec![];
        let mut start = None;
        for (i, c) in chars.iter().enumerate() {
            let punct = c.is_ascii_punctuation() || (!c.is_alphanumeric() && !c.is_whitespace() && !c.is_control());
            if c.is_whitespace() || c.is_control() || punct {
                if let Some(s) = start.take() {
                    words.push((s, i));
                }
                if punct {
                    words.push((i, i + 1));
                }
            } else if start.is_none() {
                start = Some(i);
            }
        }
        if let Some(s) = start {
            words.push((s, chars.len()));
        }
        let unk = self.vocab.get("[UNK]").copied().unwrap_or(100);
        let (mut ids, mut spans) = (vec![], vec![]);
        for (a, b) in words {
            let word: String = chars[a..b].iter().map(|c| plain(*c)).collect::<String>().to_lowercase();
            let wc: Vec<char> = word.chars().collect();
            if wc.len() > 100 {
                ids.push(unk);
                spans.push((a, b));
                continue;
            }
            let mut pos = 0;
            let mut pieces = vec![];
            let mut ok = true;
            while pos < wc.len() {
                let mut end = wc.len();
                let mut found = None;
                while end > pos {
                    let mut piece: String = wc[pos..end].iter().collect();
                    if pos > 0 {
                        piece = format!("##{piece}");
                    }
                    if let Some(&id) = self.vocab.get(&piece) {
                        found = Some((id, end));
                        break;
                    }
                    end -= 1;
                }
                match found {
                    Some((id, e)) => {
                        // Character span: the lowercased word has the same length as the original here.
                        pieces.push((id, a + pos, a + e.min(b - a)));
                        pos = e;
                    }
                    None => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok {
                for (id, s, e) in pieces {
                    ids.push(id);
                    spans.push((s, e.min(b)));
                }
            } else {
                ids.push(unk);
                spans.push((a, b));
            }
        }
        (ids, spans)
    }

    /// The family's template and its blank names.
    pub fn template(&self, family: &str) -> Option<&(String, Vec<String>)> {
        self.templates.get(family)
    }
}

/// Accents off, as BERT's uncased tokenizer does ("café" -> "cafe").
fn plain(c: char) -> char {
    const FROM: &str = "àáâãäåèéêëìíîïòóôõöùúûüýÿñçÀÁÂÃÄÅÈÉÊËÌÍÎÏÒÓÔÕÖÙÚÛÜÝÑÇ";
    const TO: &str = "aaaaaaeeeeiiiiooooouuuuyyncAAAAAAEEEEIIIIOOOOOUUUUYNC";
    match FROM.chars().position(|f| f == c) {
        Some(i) => TO.chars().nth(i).unwrap_or(c),
        None => c,
    }
}

/// Error function (Abramowitz & Stegun 7.1.26; error below 1.5e-7).
fn erf(x: f32) -> f32 {
    let s = x.signum();
    let x = x.abs() as f64;
    let t = 1.0 / (1.0 + 0.327_591_1 * x);
    let y = 1.0 - (((((1.061_405_429 * t - 1.453_152_027) * t) + 1.421_413_741) * t - 0.284_496_736) * t + 0.254_829_592) * t * (-x * x).exp();
    s * y as f32
}

pub fn model() -> Option<&'static Model> {
    static M: OnceLock<Option<Model>> = OnceLock::new();
    M.get_or_init(Model::load).as_ref()
}

pub fn predict(text: &str) -> Option<Prediction> {
    model()?.predict(text)
}

/// Whether the loaded model says what the person wants done with an operation
/// (perform / explain / prohibit). Models trained before that output don't.
pub fn reads_behavior() -> bool {
    model().is_some_and(|m| m.t.contains_key("beh.weight"))
}

/// The model's reading with same-operation variants scored together.
pub fn predict_ops(text: &str, group: &dyn Fn(&str) -> String) -> Option<Prediction> {
    model()?.predict_with(text, Some(group))
}

/// The action family of a routed action's Debug text: details collapsed
/// (`OpenApp("safari")` -> `OpenApp`), fixed choices kept (`Settings(DarkMode(On))`).
/// Same rule as tools/intentlib.py.
pub fn family_of(act: &str) -> String {
    if act.starts_with("Everyday(Apple(") || act.starts_with("Everyday(AppleChoices(") || act.starts_with("Everyday(Guide(") {
        return "GUIDE".into();
    }
    // Mark details: quoted strings and numbers.
    let mut shape = String::new();
    let mut chars = act.chars().peekable();
    let mut prev = ' ';
    while let Some(c) = chars.next() {
        if c == '"' {
            let mut esc = false;
            for d in chars.by_ref() {
                if esc {
                    esc = false;
                } else if d == '\\' {
                    esc = true;
                } else if d == '"' {
                    break;
                }
            }
            shape.push_str("<s>");
            prev = '>';
            continue;
        }
        if (c.is_ascii_digit() || (c == '-' && chars.peek().is_some_and(|n| n.is_ascii_digit()))) && !(prev.is_alphanumeric() || prev == '_') {
            while chars.peek().is_some_and(|n| n.is_ascii_digit() || *n == '.') {
                chars.next();
            }
            shape.push_str("<n>");
            prev = '>';
            continue;
        }
        shape.push(c);
        prev = c;
    }
    let first = [shape.find("<s>"), shape.find("<n>")].into_iter().flatten().min();
    let Some(i) = first else { return shape };
    // Constructor names down to the first detail; a struct variant ("Call { who: … }")
    // has a space before its brace, so its name is remembered across it.
    let mut path: Vec<String> = vec![];
    let mut name = String::new();
    let mut last = String::new();
    for c in shape[..i].chars() {
        if c.is_alphanumeric() || c == '_' {
            name.push(c);
        } else if c == '(' || c == '{' {
            let n = if name.is_empty() { std::mem::take(&mut last) } else { std::mem::take(&mut name) };
            if !n.is_empty() {
                path.push(n);
            }
            name.clear();
            last.clear();
        } else if c == ')' || c == '}' {
            path.pop();
            name.clear();
            last.clear();
        } else if c == ' ' {
            if !name.is_empty() {
                last = std::mem::take(&mut name);
            }
        } else {
            name.clear();
            last.clear();
        }
    }
    if path.is_empty() {
        return shape;
    }
    format!("{}{}", path.join("("), ")".repeat(path.len() - 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn families_match_the_python_tools() {
        assert_eq!(family_of(r#"OpenApp("safari")"#), "OpenApp");
        assert_eq!(family_of("Settings(DarkMode(On))"), "Settings(DarkMode(On))");
        assert_eq!(family_of(r#"Apps(AddReminder { text: "pay rent", when: Some(When { day: Some(Tomorrow), time: None }) })"#), "Apps(AddReminder)");
        assert_eq!(family_of(r#"Work(Call { who: "mom", video: false })"#), "Work(Call)");
        assert_eq!(family_of("Everyday(Guide(15))"), "GUIDE");
        assert_eq!(family_of("VolumeSet(To(30))"), "VolumeSet(To)");
        assert_eq!(family_of("Everyday(Apple(12, [3]))"), "GUIDE");
    }

    #[test]
    fn half_floats() {
        assert_eq!(f16_to_f32(0x3c00), 1.0);
        assert_eq!(f16_to_f32(0xc000), -2.0);
        assert!((f16_to_f32(0x3555) - 0.333_3).abs() < 1e-3);
    }
}
