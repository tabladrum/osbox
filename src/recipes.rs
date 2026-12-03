//! Explicitly installed local recipes. Each maps one phrase to a fixed argv.
use serde_json::Value;
use std::{
    fs,
    io::{ErrorKind, Read},
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
#[derive(Debug, Clone)]
pub struct Recipe {
    pub phrase: String,
    pub program: PathBuf,
    pub args: Vec<String>,
}
pub fn path() -> Result<PathBuf, String> {
    Ok(dirs::config_dir()
        .ok_or("No config directory")?
        .join("osbox")
        .join("commands.json"))
}
pub fn load() -> Result<Vec<Recipe>, String> {
    let path = path()?;
    let file = match fs::File::open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e.to_string()),
    };
    let mut data = String::new();
    file.take(65537)
        .read_to_string(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() > 65536 {
        return Err("Recipe catalog exceeds 64 KiB.".into());
    }
    let catalog: Value =
        serde_json::from_str(&data).map_err(|e| format!("Invalid recipe catalog: {e}"))?;
    let mut recipes = Vec::<Recipe>::new();
    for item in catalog
        .as_array()
        .ok_or("Expected a JSON array of recipes.")?
    {
        let phrase = item["phrase"]
            .as_str()
            .ok_or("Missing recipe phrase")?
            .to_ascii_lowercase();
        if phrase.trim() != phrase
            || phrase.is_empty()
            || recipes.iter().any(|r| r.phrase == phrase)
        {
            return Err("Recipe phrases must be distinct and nonempty.".into());
        }
        let program = PathBuf::from(item["program"].as_str().ok_or("Missing program")?);
        if !program.is_absolute() {
            return Err("Use an absolute executable path in each recipe.".into());
        }
        let args = item["args"]
            .as_array()
            .ok_or("Expected an args array")?
            .iter()
            .map(|a| {
                a.as_str()
                    .map(str::to_owned)
                    .ok_or("Arguments must be strings")
            })
            .collect::<Result<_, _>>()?;
        recipes.push(Recipe {
            phrase,
            program,
            args,
        });
    }
    Ok(recipes)
}
pub fn execute(recipe: &Recipe) -> Result<String, String> {
    let mut child = Command::new(&recipe.program)
        .args(&recipe.args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let (tx, rx) = mpsc::channel();
    fn drain(
        mut stream: impl Read + Send + 'static,
        tx: mpsc::Sender<(usize, Vec<u8>)>,
        index: usize,
    ) {
        thread::spawn(move || {
            let mut buf = [0u8; 4096];
            let mut result = Vec::new();
            while let Ok(n) = stream.read(&mut buf) {
                if n == 0 {
                    break;
                }
                result.extend_from_slice(&buf[..n.min(8192 - result.len())]);
            }
            let _ = tx.send((index, result));
        });
    }
    drain(child.stdout.take().unwrap(), tx.clone(), 0);
    drain(child.stderr.take().unwrap(), tx, 1);
    let t = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if t.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("The command exceeded 10 seconds. Its direct process was stopped.".into());
        }
        thread::sleep(Duration::from_millis(25));
    };
    let mut streams = [String::new(), String::new()];
    for _ in 0..2 {
        if let Ok((idx, data)) = rx.recv_timeout(Duration::from_millis(250)) {
            streams[idx] = String::from_utf8_lossy(&data).into_owned();
        }
    }
    Ok(format!(
        "{} · {}\n{}\n{}",
        recipe.phrase, status, streams[0], streams[1]
    )
    .trim_end()
    .into())
}
