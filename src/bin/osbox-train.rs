//! Compile one platform model using only its training and calibration partitions.
use osbox::language::{features, labels, words, Model};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(Debug)]
struct Sample {
    split: String,
    label: String,
    text: String,
}
fn load(data: &str, target: &str) -> Result<Vec<Sample>, String> {
    let vocabulary = labels(target)?;
    let mut families = BTreeMap::new();
    let mut phrases = BTreeSet::new();
    let mut rows = Vec::new();
    let mut lines = data.lines();
    if lines.next() != Some("platform\tsplit\tfamily\tlabel\ttext") {
        return Err("Missing corpus header".into());
    }
    for (i, line) in lines.enumerate() {
        let f: Vec<_> = line.split('\t').collect();
        if f.len() != 5
            || f.iter().any(|s| s.trim().is_empty())
            || !matches!(f[0], "both" | "windows" | "macos")
            || !matches!(f[1], "train" | "dev" | "test" | "regression")
        {
            return Err(format!("Invalid corpus row {}", i + 2));
        }
        if f[0] != "both" && f[0] != target {
            continue;
        }
        if !vocabulary.contains(f[3]) {
            return Err(format!("Unknown {target} capability {}", f[3]));
        }
        if let Some(old) = families.insert(f[2], (f[1], f[3])) {
            if old != (f[1], f[3]) {
                return Err(format!("Family crosses partitions or labels: {}", f[2]));
            }
        }
        if !phrases.insert(words(f[4]).join(" ")) {
            return Err(format!("Duplicate phrase in {target}: {}", f[4]));
        }
        rows.push(Sample {
            split: f[1].into(),
            label: f[3].into(),
            text: f[4].into(),
        });
    }
    for split in ["train", "dev", "test"] {
        let seen: BTreeSet<_> = rows
            .iter()
            .filter(|s| s.split == split)
            .map(|s| s.label.clone())
            .collect();
        if seen != vocabulary {
            return Err(format!(
                "Incomplete label coverage in {target}/{split}: {:?}",
                vocabulary.difference(&seen).collect::<Vec<_>>()
            ));
        }
    }
    Ok(rows)
}
fn fit(rows: &[Sample], target: &str) -> Model {
    let mut counts: BTreeMap<String, BTreeMap<String, u32>> = BTreeMap::new();
    for s in rows.iter().filter(|s| s.split == "train") {
        let row = counts.entry(s.label.clone()).or_default();
        for f in features(&s.text) {
            *row.entry(f).or_default() += 1;
        }
    }
    let mut class_frequency = BTreeMap::new();
    for row in counts.values() {
        for f in row.keys() {
            *class_frequency.entry(f.clone()).or_insert(0u32) += 1;
        }
    }
    let mut weights = BTreeMap::new();
    for (label, row) in counts {
        let mut values = BTreeMap::new();
        for (f, n) in row {
            // Dampen repeated examples and features shared by many capabilities.
            let base = 32. * (n as f64).sqrt() / (class_frequency[&f] as f64).sqrt();
            let weight = if f.contains('~') { base * 0.65 } else { base };
            values.insert(f, weight.round().clamp(1., 255.) as u8);
        }
        weights.insert(label, values);
    }
    let mut model = Model {
        platform: target.into(),
        weights,
        threshold: 0,
        margin: 0,
    };
    let chosen = {
        let dev: Vec<_> = rows
            .iter()
            .filter(|s| s.split == "dev")
            .map(|s| (&s.label, model.rank(&s.text)))
            .collect();
        let mut best = None;
        for threshold in [100, 150, 200, 250, 300, 350, 400] {
            for margin in [0, 25, 50, 75, 100, 150] {
                let mut cost = 0;
                for (truth, c) in &dev {
                    let pred = if c.supported && c.score >= threshold && c.margin >= margin {
                        c.label
                    } else {
                        "reject"
                    };
                    if pred != truth.as_str() {
                        cost += if pred == "reject" { 1 } else { 5 };
                    }
                }
                let item = (
                    cost,
                    std::cmp::Reverse(threshold),
                    std::cmp::Reverse(margin),
                );
                if best.is_none_or(|old| item < old) {
                    best = Some(item);
                }
            }
        }
        best.unwrap()
    };
    model.threshold = chosen.1 .0;
    model.margin = chosen.2 .0;
    model
}
fn evaluate(model: &Model, samples: &[Sample], split: &str) -> Value {
    let mut confusion: BTreeMap<&str, BTreeMap<&str, usize>> = BTreeMap::new();
    let (mut total, mut correct, mut false_accept, mut missed, mut wrong_action) = (0, 0, 0, 0, 0);
    let mut errors = Vec::new();
    for s in samples.iter().filter(|s| s.split == split) {
        let c = model.rank(&s.text);
        let actual = model.classify(&c);
        *confusion
            .entry(&s.label)
            .or_default()
            .entry(actual)
            .or_default() += 1;
        total += 1;
        if actual == s.label {
            correct += 1
        } else {
            if s.label == "reject" {
                false_accept += 1
            } else if actual == "reject" {
                missed += 1
            } else {
                wrong_action += 1
            }
            errors.push(json!({"text":s.text,"expected":s.label,"actual":actual,"top_score":c.score,"margin":c.margin}));
        }
    }
    json!({"total":total,"correct":correct,"unsupported_accepted":false_accept,"supported_declined":missed,"wrong_supported_action":wrong_action,"confusion_expected_by_predicted":confusion,"errors":errors})
}
const USAGE:&str="osbox-train [--platform macos|windows|both] [--data corpus.tsv] [--out directory] [--check | --activate]\nosbox-train --platform macos|windows --predict 'question' [--out directory]\nDefault corpus is compiled into this trainer. Default output is training/generated in the current directory.";
fn train() -> Result<(), String> {
    let mut target = "both".to_string();
    let mut out = PathBuf::from("training/generated");
    let mut custom = None;
    let mut query = None;
    let mut desktop = false;
    let mut activate = false;
    let mut check = false;
    let mut args = env::args().skip(1);
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--help" | "-h" => {
                println!("{USAGE}");
                return Ok(());
            }
            "--desktop" => desktop = true,
            "--activate" => activate = true,
            "--check" => check = true,
            "--platform" => target = args.next().ok_or("Missing platform")?,
            "--out" => out = args.next().ok_or("Missing output directory")?.into(),
            "--data" => custom = Some(args.next().ok_or("Missing corpus path")?),
            "--predict" => query = Some(args.next().ok_or("Missing question")?),
            _ => return Err(format!("Unknown argument: {flag}\n{USAGE}")),
        }
    }
    if desktop {
        if env::args().count() != 2 || !matches!(env::consts::OS, "windows" | "macos") {
            return Err("--desktop is a standalone option for Mac and Windows.".into());
        }
        target = env::consts::OS.into();
        activate = true;
        let dir = osbox::language::workspace()?;
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = dir.join("corpus.tsv");
        seed_corpus(&path)?;
        println!("Training data: {}", path.display());
        custom = Some(
            path.to_str()
                .ok_or("Training path must be valid UTF-8")?
                .into(),
        );
        out = dir.join("generated");
    }
    let targets = match target.as_str() {
        "macos" | "windows" => vec![target.as_str()],
        "both" => vec!["macos", "windows"],
        _ => return Err("Expected macos, windows or both".into()),
    };
    if activate && (target != env::consts::OS || check || query.is_some()) {
        return Err(
            "Activation requires training only the current macos or windows platform.".into(),
        );
    }
    if let Some(q) = query {
        if targets.len() != 1 || check || custom.is_some() {
            return Err("Prediction requires one platform and an existing model.".into());
        }
        let data =
            fs::read_to_string(out.join(format!("{target}.model"))).map_err(|e| e.to_string())?;
        let m = Model::decode(&data, &target)?;
        let c = m.rank(&q);
        println!(
            "{}",
            json!({"platform":target,"intent":m.classify(&c),"candidate":c.label,"score":c.score,"margin":c.margin})
        );
        return Ok(());
    }
    let data = if let Some(p) = custom {
        fs::read_to_string(p).map_err(|e| e.to_string())?
    } else {
        include_str!("../../training/corpus.tsv").into()
    };
    let mut files = Vec::new();
    for target in targets {
        let samples = load(&data, target)?;
        let encoded = fit(&samples, target).encode();
        let m = Model::decode(&encoded, target)?;
        let test = evaluate(&m, &samples, "test");
        let report = json!({"platform":target,"schema":2,"model_bytes":encoded.len(),"threshold":m.threshold,"margin":m.margin,"train_examples":samples.iter().filter(|s|s.split=="train").count(),"dev":evaluate(&m,&samples,"dev"),"regression":evaluate(&m,&samples,"regression"),"test":test});
        println!(
            "{}: {} bytes, test {}/{}, false accepts {}, wrong supported actions {}",
            target,
            encoded.len(),
            test["correct"],
            test["total"],
            test["unsupported_accepted"],
            test["wrong_supported_action"]
        );
        files.push((format!("{target}.model"), encoded));
        files.push((
            format!("{target}.metrics.json"),
            serde_json::to_string_pretty(&report).unwrap() + "\n",
        ));
    }
    if !check {
        fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    }
    let mut active_bytes = None;
    for (name, body) in files {
        if activate && name.ends_with(".model") {
            active_bytes = Some(body.clone());
        }
        let path = out.join(name);
        if check {
            if fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))? != body.as_bytes() {
                return Err(format!("Training drift: {}", path.display()));
            }
        } else {
            write_output(&path, body.as_bytes())?
        }
    }
    if let Some(body) = active_bytes {
        if body.len() > 4194304 {
            return Err("Model exceeds the runtime size limit".into());
        }
        let path = osbox::language::installed_path(&target)?;
        fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        write_output(&path, body.as_bytes())?;
        println!(
            "Activated {}. Quit and reopen OSBox to load it.",
            path.display()
        );
    }
    Ok(())
}
fn seed_corpus(path: &Path) -> Result<(), String> {
    use std::io::{ErrorKind, Write};
    if path.try_exists().map_err(|e| e.to_string())? {
        return Ok(());
    }
    let mut file =
        tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(|e| e.to_string())?;
    file.write_all(include_bytes!("../../training/corpus.tsv"))
        .map_err(|e| e.to_string())?;
    match file.persist_noclobber(path) {
        Ok(_) => Ok(()),
        Err(e) if e.error.kind() == ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}
fn write_output(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut file =
        tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(|e| e.to_string())?;
    file.write_all(bytes)
        .and_then(|_| file.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    file.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}
fn main() -> ExitCode {
    match train() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const DATA: &str = include_str!("../../training/corpus.tsv");
    #[test]
    fn reproduces_bundled_bytes_and_test_text_cannot_change_weights() {
        for (p, bytes) in [
            (
                "macos",
                include_str!("../../training/generated/macos.model"),
            ),
            (
                "windows",
                include_str!("../../training/generated/windows.model"),
            ),
        ] {
            let mut rows = load(DATA, p).unwrap();
            assert_eq!(fit(&rows, p).encode(), bytes);
            for r in rows
                .iter_mut()
                .filter(|r| matches!(r.split.as_str(), "test" | "regression"))
            {
                r.text = "replacement probes".into()
            }
            assert_eq!(fit(&rows, p).encode(), bytes);
        }
    }
    #[test]
    fn rejects_leakage() {
        let crossed = format!("{DATA}both\ttest\tboth.storage.train.1\tstorage\tnew phrase\n");
        assert!(load(&crossed, "macos")
            .unwrap_err()
            .contains("Family crosses"));
        let duplicate =
            format!("{DATA}both\ttest\tunique\tstorage\tHOW MUCH DISK SPACE IS FREE?\n");
        assert!(load(&duplicate, "windows")
            .unwrap_err()
            .contains("Duplicate phrase"));
    }
    #[test]
    fn adapters_and_model_loading() {
        use osbox::language::{command, load_active};
        let tmp = tempfile::tempdir().unwrap();
        for (os, blob) in [
            (
                "macos",
                include_str!("../../training/generated/macos.model"),
            ),
            (
                "windows",
                include_str!("../../training/generated/windows.model"),
            ),
        ] {
            let path = tmp.path().join(os);
            let bundled = load_active(os, blob, &path).unwrap();
            assert_eq!(bundled.source, "bundled");
            for id in bundled.model.weights.keys().filter(|l| {
                !matches!(
                    l.as_str(),
                    "help" | "reject" | "storage" | "system" | "processes" | "preferences"
                )
            }) {
                assert!(command(os, id).is_some(), "Missing adapter for {id}");
            }
            fs::write(&path, blob).unwrap();
            assert_eq!(load_active(os, blob, &path).unwrap().source, "installed");
            fs::write(&path, "invalid").unwrap();
            assert!(load_active(os, blob, &path).is_err());
            let other = if os == "macos" { "windows" } else { "macos" };
            assert!(Model::decode(blob, other).is_err());
        }
    }
}
