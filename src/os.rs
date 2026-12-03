use std::{
    io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
pub fn root(name: &str) -> Result<PathBuf, String> {
    let path = match name {
        "downloads" => dirs::download_dir(),
        "documents" => dirs::document_dir(),
        "desktop" => dirs::desktop_dir(),
        _ => None,
    }
    .ok_or_else(|| format!("Your system has no configured {name} folder."))?;
    if !path.is_dir() {
        return Err(format!("Folder unavailable: {}", path.display()));
    }
    Ok(path)
}
fn run(path: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new(path)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "{} returned {}: {}",
            path.display(),
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}
#[cfg(target_os = "windows")]
fn system_tool(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))
        .join("System32")
        .join(name)
}
pub fn processes() -> Result<String, String> {
    #[cfg(target_os = "windows")]
    let output = run(&system_tool("tasklist.exe"), &["/FO", "TABLE"])?;
    #[cfg(not(target_os = "windows"))]
    let output = run(Path::new("/bin/ps"), &["-A", "-o", "pid=PID,comm=PROGRAM"])?;
    Ok(output.lines().take(81).collect::<Vec<_>>().join("\n"))
}
pub fn storage() -> Result<String, String> {
    let home = dirs::home_dir().ok_or("Home folder unavailable")?;
    let total = fs2::total_space(&home).map_err(|e| e.to_string())?;
    let free = fs2::available_space(&home).map_err(|e| e.to_string())?;
    Ok(format!(
        "{:.1} GiB available of {:.1} GiB on the volume containing {}.",
        free as f64 / 1073741824.,
        total as f64 / 1073741824.,
        home.display()
    ))
}
pub fn setting_name() -> &'static str {
    if cfg!(target_os = "linux") {
        "24-hour clock"
    } else {
        "filename extensions"
    }
}
pub fn setting_plan(on: bool) -> (PathBuf, Vec<&'static str>) {
    #[cfg(target_os = "macos")]
    {
        (
            "/usr/bin/defaults".into(),
            vec![
                "write",
                "NSGlobalDomain",
                "AppleShowAllExtensions",
                "-bool",
                if on { "true" } else { "false" },
            ],
        )
    }
    #[cfg(target_os = "windows")]
    {
        (
            system_tool("reg.exe"),
            vec![
                "add",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced",
                "/v",
                "HideFileExt",
                "/t",
                "REG_DWORD",
                "/d",
                if on { "0" } else { "1" },
                "/f",
            ],
        )
    }
    #[cfg(target_os = "linux")]
    {
        (
            "/usr/bin/gsettings".into(),
            vec![
                "set",
                "org.gnome.desktop.interface",
                "clock-format",
                if on { "24h" } else { "12h" },
            ],
        )
    }
}
pub fn setting_read() -> Result<String, String> {
    #[cfg(target_os = "macos")]
    {
        run(
            Path::new("/usr/bin/defaults"),
            &["read", "NSGlobalDomain", "AppleShowAllExtensions"],
        )
    }
    #[cfg(target_os = "windows")]
    {
        run(
            &system_tool("reg.exe"),
            &[
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced",
                "/v",
                "HideFileExt",
            ],
        )
    }
    #[cfg(target_os = "linux")]
    {
        run(
            Path::new("/usr/bin/gsettings"),
            &["get", "org.gnome.desktop.interface", "clock-format"],
        )
    }
}
pub fn set(on: bool) -> Result<String, String> {
    let (cmd, args) = setting_plan(on);
    run(&cmd, &args)?;
    let state = setting_read()
        .map_err(|e| format!("Write completed. Reading the saved preference failed: {e}"))?;
    #[cfg(target_os = "linux")]
    let verified = state.trim_matches('\'') == if on { "24h" } else { "12h" };
    #[cfg(target_os = "macos")]
    let verified = state == if on { "1" } else { "0" };
    #[cfg(target_os = "windows")]
    let verified = state.split_whitespace().last() == Some(if on { "0x0" } else { "0x1" });
    if !verified {
        return Err(format!("The desktop reported {state} after the write. The requested change could not be verified."));
    }
    Ok(format!("Saved {} preference. Read-back value: {state}. Your desktop may apply the change when its view refreshes.",setting_name()))
}
pub fn launch(url: &str) -> io::Result<()> {
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = Command::new(system_tool("rundll32.exe"));
        c.arg("url.dll,FileProtocolHandler");
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = Command::new("/usr/bin/open");
    #[cfg(target_os = "linux")]
    let mut cmd = Command::new("/usr/bin/xdg-open");
    cmd.arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
}

pub fn read_capability(label: &str) -> Result<String, String> {
    let (program, argv) = osbox::language::command(std::env::consts::OS, label)
        .ok_or_else(|| format!("Unknown OS capability: {label}"))?;
    #[cfg(target_os = "windows")]
    let path = system_tool(program);
    #[cfg(not(target_os = "windows"))]
    let path = PathBuf::from(program);
    run(&path, &argv)
}

pub fn train_desktop() -> Result<String, String> {
    let helper = std::env::current_exe().and_then(std::fs::canonicalize)
        .map_err(|e| e.to_string())?
        .with_file_name(if cfg!(windows) {
            "osbox-train.exe"
        } else {
            "osbox-train"
        });
    let mut command = Command::new(&helper);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let output = command
        .arg("--desktop")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Cannot start {}: {e}", helper.display()))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}
