//! Bounded child execution; terminate the process group on timeout or shutdown.
use std::{
    io::Read,
    os::unix::process::CommandExt,
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

static STOP: AtomicBool = AtomicBool::new(false);
extern "C" fn shutdown(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}
pub fn install_shutdown_handler() {
    unsafe {
        libc::signal(libc::SIGTERM, shutdown as *const () as libc::sighandler_t);
    }
}

#[derive(Debug)]
pub struct Output {
    pub stdout: String,
    pub stderr: String,
    pub code: Option<i32>,
    pub truncated: bool,
}

pub fn run(command: &mut Command, timeout: Duration, limit: usize) -> Result<Output, String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|e| e.to_string())?;
    let group = child.id() as i32;
    let (tx, rx) = mpsc::channel();
    fn drain(
        mut stream: impl Read + Send + 'static,
        tx: mpsc::Sender<(usize, Vec<u8>, bool)>,
        index: usize,
        limit: usize,
    ) {
        thread::spawn(move || {
            let mut result = Vec::new();
            let mut buffer = [0u8; 4096];
            let mut truncated = false;
            while let Ok(n) = stream.read(&mut buffer) {
                if n == 0 {
                    break;
                }
                let keep = n.min(limit.saturating_sub(result.len()));
                result.extend_from_slice(&buffer[..keep]);
                truncated |= keep < n;
            }
            let _ = tx.send((index, result, truncated));
        });
    }
    drain(child.stdout.take().unwrap(), tx.clone(), 0, limit);
    drain(child.stderr.take().unwrap(), tx, 1, limit);
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Err(e) => break Err(e.to_string()),
            _ => {}
        }
        if STOP.load(Ordering::Relaxed) || start.elapsed() > timeout {
            break Err(format!(
                "Stopped the process group after cancellation or the {} second limit. The script may have made partial changes; inspect the result before retrying.",
                timeout.as_secs()
            ));
        }
        thread::sleep(Duration::from_millis(20));
    };
    // A noninteractive request must not leave background children behind.
    unsafe {
        libc::kill(-group, libc::SIGKILL);
    }
    let _ = child.wait();
    let status = status?;
    let mut streams = [String::new(), String::new()];
    let mut truncated = false;
    for _ in 0..2 {
        match rx.recv_timeout(Duration::from_secs(1)) {
            Ok((index, bytes, cut)) => {
                streams[index] = String::from_utf8_lossy(&bytes).into_owned();
                truncated |= cut;
            }
            Err(_) => truncated = true,
        }
    }
    Ok(Output {
        stdout: streams[0].clone(),
        stderr: streams[1].clone(),
        code: status.code(),
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn captures_exit_status_and_both_streams_without_deadlock() {
        let output = run(
            Command::new("/bin/sh").args(["-c", "printf 'hello'; printf 'error' >&2; exit 7"]),
            Duration::from_secs(2),
            100,
        )
        .unwrap();
        assert_eq!(output.code, Some(7));
        assert_eq!(output.stdout, "hello");
        assert_eq!(output.stderr, "error");
        let output = run(
            Command::new("/bin/sh").args(["-c", "yes x | head -c 100000"]),
            Duration::from_secs(2),
            100,
        )
        .unwrap();
        assert_eq!(output.stdout.len(), 100);
        assert!(output.truncated);
    }
    #[test]
    fn timeout_terminates_children() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("should-not-exist");
        let result = run(
            Command::new("/bin/sh")
                .args(["-c", "(sleep 1; touch \"$1\") & wait", "test"])
                .arg(&marker),
            Duration::from_millis(100),
            100,
        );
        assert!(result.is_err());
        thread::sleep(Duration::from_millis(1100));
        assert!(!marker.exists());
    }
}
