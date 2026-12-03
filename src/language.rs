//! Shared feature extraction, compact model interchange, and inference.
use std::collections::{BTreeMap, BTreeSet};
pub const CATALOG: &str = include_str!("../training/capabilities.tsv");
pub fn labels(platform: &str) -> Result<BTreeSet<String>, String> {
    if !matches!(platform, "macos" | "windows") {
        return Err(format!("Unknown model target {platform}"));
    }
    let mut labels = BTreeSet::new();
    for row in CATALOG.lines().skip(1) {
        let mut fields = row.split('\t');
        let target = fields.next().unwrap();
        if target == "both" || target == platform {
            labels.insert(fields.next().unwrap().to_string());
        }
    }
    labels.insert("reject".into());
    Ok(labels)
}
pub fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}
const STOP:&str="a all am an and are as at be by can current currently do does for from give have how i in is it left me my of on or please right show tell that the there these this to up what which with you about already any at called currently does exactly find get have how me much nearly now of our please right see should some there today use using where would";
pub fn features(text: &str) -> BTreeSet<String> {
    let tokens: Vec<_> = words(text)
        .into_iter()
        .filter(|w| !STOP.split_whitespace().any(|s| s == w))
        .collect();
    let mut out: BTreeSet<_> = tokens.iter().cloned().collect();
    for pair in tokens.windows(2) {
        out.insert(format!("{}~{}", pair[0], pair[1]));
    }
    out
}
#[derive(Clone, Debug)]
pub struct Model {
    pub platform: String,
    pub threshold: u16,
    pub margin: u16,
    pub weights: BTreeMap<String, BTreeMap<String, u8>>,
}
#[derive(Clone, Debug)]
pub struct Candidate<'a> {
    pub label: &'a str,
    pub score: u16,
    pub margin: u16,
    pub supported: bool,
}
impl Model {
    pub fn rank(&self, text: &str) -> Candidate<'_> {
        // The learned surface dispatches read-only operations. Negation and
        // mutation verbs outside explicit grammars must abstain before scoring.
        let tokens = words(text);
        let blocked = tokens.iter().any(|w| {
            matches!(
                w.as_str(),
                "not"
                    | "never"
                    | "don"
                    | "delete"
                    | "deleting"
                    | "remove"
                    | "removing"
                    | "erase"
                    | "format"
                    | "kill"
                    | "terminate"
                    | "stop"
                    | "disable"
                    | "enable"
                    | "disconnect"
                    | "rename"
                    | "change"
                    | "set"
                    | "switch"
                    | "install"
                    | "uninstall"
                    | "reset"
                    | "reboot"
                    | "email"
                    | "send"
                    | "hide"
                    | "clear"
                    | "turn"
                    | "shutdown"
            )
        });
        let fs = features(text);
        let mut scores = Vec::new();
        let unigram_count = fs.iter().filter(|f| !f.contains('~')).count();
        let known = fs
            .iter()
            .filter(|f| !f.contains('~') && self.weights.values().any(|c| c.contains_key(*f)))
            .count();
        for (label, row) in &self.weights {
            let norm: u64 = row.values().map(|w| u64::from(*w).pow(2)).sum();
            let dot: u64 = fs
                .iter()
                .filter_map(|f| row.get(f))
                .map(|w| u64::from(*w))
                .sum();
            let score =
                (1000. * dot as f64 / (norm as f64 * fs.len().max(1) as f64).sqrt()).round() as u16;
            scores.push((label.as_str(), score));
        }
        scores.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        let (label, score) = scores[0];
        Candidate {
            label,
            score,
            margin: score - scores[1].1,
            supported: !blocked && known > 0 && known * 4 >= unigram_count * 3,
        }
    }
    pub fn classify<'a>(&self, c: &Candidate<'a>) -> &'a str {
        if c.supported && c.score >= self.threshold && c.margin >= self.margin {
            c.label
        } else {
            "reject"
        }
    }
    pub fn encode(&self) -> String {
        let mut out = format!(
            "OSBOX2\t{}\t{}\t{}\n",
            self.platform, self.threshold, self.margin
        );
        for (label, row) in &self.weights {
            for (feature, w) in row {
                out.push_str(&format!("{label}\t{feature}\t{w}\n"));
            }
        }
        out
    }
    pub fn decode(data: &str, platform: &str) -> Result<Self, String> {
        let mut lines = data.lines();
        let h: Vec<_> = lines.next().unwrap_or("").split('\t').collect();
        if h.len() != 4 || h[0] != "OSBOX2" || h[1] != platform {
            return Err("Incompatible model header".into());
        }
        let number = |s: &str| {
            s.parse::<u16>()
                .ok()
                .filter(|x| *x <= 1000)
                .ok_or("Invalid threshold")
        };
        let mut model = Self {
            platform: platform.into(),
            threshold: number(h[2])?,
            margin: number(h[3])?,
            weights: BTreeMap::new(),
        };
        let expected = labels(platform)?;
        for line in lines {
            let f: Vec<_> = line.split('\t').collect();
            if f.len() != 3 || !expected.contains(f[0]) || f[1].is_empty() {
                return Err("Invalid weight row".into());
            }
            let w = f[2]
                .parse::<u8>()
                .ok()
                .filter(|w| *w > 0)
                .ok_or("Invalid feature weight")?;
            if model
                .weights
                .entry(f[0].into())
                .or_default()
                .insert(f[1].into(), w)
                .is_some()
            {
                return Err("Duplicate weight".into());
            }
        }
        if model.weights.keys().cloned().collect::<BTreeSet<_>>() != expected {
            return Err("Missing capability labels".into());
        }
        Ok(model)
    }
}
pub fn command(platform: &str, label: &str) -> Option<(&'static str, Vec<&'static str>)> {
    for row in CATALOG.lines().skip(1) {
        let f: Vec<_> = row.split('\t').collect();
        if f.len() == 4
            && (f[0] == platform || f[0] == "both")
            && f[1] == label
            && f[2] != "builtin"
        {
            return Some((f[2], f[3].split('|').filter(|a| !a.is_empty()).collect()));
        }
    }
    None
}
pub fn installed_path(platform: &str) -> Result<std::path::PathBuf, String> {
    Ok(dirs::config_dir()
        .ok_or("User configuration directory unavailable")?
        .join("osbox")
        .join("models")
        .join(format!("{platform}.model")))
}

pub struct ActiveModel {
    pub model: Model,
    pub source: &'static str,
    pub bytes: usize,
}
pub fn load_active(
    platform: &str,
    bundled: &str,
    path: &std::path::Path,
) -> Result<ActiveModel, String> {
    use std::io::{ErrorKind, Read};
    let mut buffer = String::new();
    let (source, text) = match std::fs::File::open(path) {
        Ok(file) => {
            file.take(4_194_305)
                .read_to_string(&mut buffer)
                .map_err(|e| e.to_string())?;
            if buffer.len() > 4_194_304 {
                return Err("Installed model exceeds 4 MiB".into());
            }
            ("installed", buffer.as_str())
        }
        Err(e) if e.kind() == ErrorKind::NotFound => ("bundled", bundled),
        Err(e) => return Err(format!("Cannot read {}: {e}", path.display())),
    };
    Ok(ActiveModel {
        model: Model::decode(text, platform)?,
        source,
        bytes: text.len(),
    })
}

pub fn workspace() -> Result<std::path::PathBuf, String> {
    Ok(dirs::config_dir()
        .ok_or("User configuration directory unavailable")?
        .join("osbox")
        .join("training"))
}
