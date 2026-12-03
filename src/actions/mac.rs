//! macOS backends for settings actions. Every setter reads the value back and
//! journals the previous value for undo.
use super::{done, journal, journal_entry, Level, Outcome};
use crate::process;
use serde_json::json;
use std::{
    ffi::CStr,
    net::Ipv4Addr,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
    thread,
    time::{Duration, Instant},
};

const PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

pub fn cmd(program: &str, args: &[&str]) -> Result<String, String> {
    let out = process::run(
        Command::new(program).args(args).env("PATH", PATH),
        Duration::from_secs(20),
        262144,
    )?;
    if out.code == Some(0) {
        Ok(out.stdout.trim().to_string())
    } else {
        let message = if out.stderr.trim().is_empty() {
            out.stdout.trim()
        } else {
            out.stderr.trim()
        };
        Err(message.to_string())
    }
}

pub fn osa(script: &str) -> Result<String, String> {
    cmd("/usr/bin/osascript", &["-e", script])
}

// ---------- Handing results to macOS's own windows ----------

/// Whether OSBox may open windows after an action (Finder, Preview, Settings…).
/// Test runs set OSBOX_NO_WINDOWS=1.
pub fn windows_allowed() -> bool {
    std::env::var("OSBOX_NO_WINDOWS").as_deref() != Ok("1")
}

/// Shows the items selected in a Finder window (one window when they share a
/// folder), so they can be opened, dragged into an email or uploaded.
pub fn reveal(paths: &[PathBuf]) -> bool {
    let paths: Vec<String> = paths.iter().filter(|p| p.exists()).take(50).map(|p| p.to_string_lossy().into_owned()).collect();
    if paths.is_empty() || !windows_allowed() {
        return false;
    }
    const REVEAL: &str = "on run argv
	set found to {}
	repeat with p in argv
		set end of found to (POSIX file (p as text) as alias)
	end repeat
	tell application \"Finder\"
		reveal found
		activate
	end tell
end run";
    let mut args = vec!["-e", REVEAL, "--"];
    args.extend(paths.iter().map(String::as_str));
    cmd("/usr/bin/osascript", &args).is_ok() || cmd("/usr/bin/open", &["-R", &paths[0]]).is_ok()
}

/// Opens a file in its usual app (a picture in Preview).
pub fn show_file(path: &Path) -> bool {
    windows_allowed() && path.exists() && open_path(path, false).is_ok()
}

/// Opens a System Settings page after an action, without replacing its answer.
pub fn show_settings(pane: &str) -> bool {
    let url = if pane.starts_with("x-apple") { pane.to_string() } else { format!("x-apple.systempreferences:{pane}") };
    windows_allowed() && cmd("/usr/bin/open", &[&url]).is_ok()
}

/// Opens an app by its bundle ID ("com.apple.DiskUtility").
pub fn open_bundle(id: &str) -> bool {
    windows_allowed() && cmd("/usr/bin/open", &["-b", id]).is_ok()
}

/// Paths of the items selected in the front Finder window. They are separated by
/// NUL, which can't appear in a file name, so names with line breaks stay whole.
pub fn finder_selection() -> Result<Vec<PathBuf>, String> {
    let script = "tell application \"Finder\"
	set out to \"\"
	repeat with i in (get selection as alias list)
		set out to out & POSIX path of i & (character id 0)
	end repeat
	return out
end tell";
    let text = osa(script).map_err(|e| osa_error(e, "Finder"))?;
    Ok(text
        .split('\0')
        .map(|l| l.trim_start_matches('\n'))
        .filter(|l| !l.is_empty() && *l != "\n")
        .map(|l| {
            let t = l.trim_end_matches('/');
            PathBuf::from(if t.is_empty() { "/" } else { t })
        })
        .collect())
}

/// Turns osascript errors into plain advice.
pub fn osa_error(error: String, app: &str) -> String {
    if error.contains("-1743") || error.contains("Not authorized") {
        format!("macOS has not allowed OSBox to control {app}. Open System Settings › Privacy & Security › Automation, find OSBox and turn on {app}. Then ask again.")
    } else if error.contains("-128") || error.contains("User canceled") {
        "Cancelled. Nothing changed.".into()
    } else if error.contains("Stopped the process group") || error.contains("took too long") {
        format!("macOS didn't answer in time. Check for a permission question about controlling {app}, or a busy app. If you want to allow access, use the dialog or System Settings › Privacy & Security › Automation. Check the current state before retrying; the requested change may already have happened.")
    } else {
        error
    }
}

fn adjust(level: Level, current: u8) -> u8 {
    match level {
        Level::Up(n) => current.saturating_add(n).min(100),
        Level::Down(n) => current.saturating_sub(n),
        Level::To(n) => n.min(100),
    }
}

// ---------- Volume ----------

fn volume_state() -> Result<(Option<u8>, bool), String> {
    let text = osa("get volume settings")?;
    let field = |name: &str| {
        text.split(", ")
            .find_map(|part| part.strip_prefix(name))
            .map(str::trim)
            .map(str::to_string)
    };
    let volume = field("output volume:").and_then(|v| v.parse::<u8>().ok());
    let muted = field("output muted:").is_some_and(|v| v == "true");
    Ok((volume, muted))
}

const NO_VOLUME: &str = "The current sound output doesn't let macOS control its volume (this happens with some HDMI displays and audio interfaces). Use the device's own volume buttons.";

pub fn volume_get() -> Result<Outcome, String> {
    let (volume, muted) = volume_state()?;
    let volume = volume.ok_or(NO_VOLUME)?;
    done(
        format!(
            "Volume is {volume}%{}.",
            if muted { ", but sound is muted" } else { "" }
        ),
        "osascript: get volume settings",
    )
}

pub fn volume_set(level: Level) -> Result<Outcome, String> {
    let (current, muted) = volume_state()?;
    let current = current.ok_or(NO_VOLUME)?;
    let target = adjust(level, current);
    let unmute = muted && target > 0 && !matches!(level, Level::Down(_));
    if target == current && !unmute {
        let edge = match level {
            Level::Up(_) => " That's the maximum.",
            Level::Down(_) => " That's the minimum.",
            Level::To(_) => "",
        };
        return done(
            format!("Volume is already {current}%.{edge}"),
            "No change needed.",
        );
    }
    osa(&format!("set volume output volume {target}"))?;
    if unmute {
        osa("set volume without output muted")?;
    }
    let (after, muted_after) = volume_state()?;
    let after = after.unwrap_or(target);
    let text = format!("Volume {current}% → {after}%");
    journal::record(
        "volume",
        &text,
        journal_entry("volume", json!({"volume": current, "muted": muted})),
    )?;
    done(
        format!(
            "{text}.{}",
            if unmute {
                " Sound was muted; it is now on."
            } else if muted_after {
                " Sound is still muted; say “unmute” to hear it."
            } else {
                ""
            }
        ),
        format!("osascript set volume output volume {target}; read back {after}"),
    )
}

pub fn volume_set_quiet(value: u8, muted: bool) -> Result<String, String> {
    osa(&format!("set volume output volume {value}"))?;
    mute_quiet(muted)?;
    Ok(format!(
        "Volume is {value}%{}.",
        if muted { " and muted" } else { "" }
    ))
}

pub fn mute(on: bool) -> Result<Outcome, String> {
    let (_, muted) = volume_state()?;
    if muted == on {
        return done(
            if on {
                "Sound is already muted."
            } else {
                "Sound is already on (not muted)."
            },
            "No change needed.",
        );
    }
    mute_quiet(on)?;
    let (volume, after) = volume_state()?;
    if after != on {
        return Err("macOS did not accept the change.".into());
    }
    let text = if on { "Muted sound" } else { "Unmuted sound" };
    journal::record("mute", text, journal_entry("mute", json!(muted)))?;
    let extra = match volume {
        Some(0) if !on => " Volume is at 0%; say “volume to 50%” to hear it.".to_string(),
        Some(v) if !on => format!(" Volume is {v}%."),
        _ => String::new(),
    };
    done(format!("{text}.{extra}"), "osascript set volume output muted")
}

pub fn mute_quiet(on: bool) -> Result<String, String> {
    osa(if on {
        "set volume with output muted"
    } else {
        "set volume without output muted"
    })?;
    Ok(if on { "Sound is muted." } else { "Sound is on." }.into())
}

// ---------- Brightness (built-in display, private DisplayServices API) ----------

type GetBrightness = unsafe extern "C" fn(u32, *mut f32) -> i32;
type SetBrightness = unsafe extern "C" fn(u32, f32) -> i32;

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGGetOnlineDisplayList(max: u32, displays: *mut u32, count: *mut u32) -> i32;
    fn CGDisplayIsBuiltin(display: u32) -> u32;
}

fn display_services() -> Option<(GetBrightness, SetBrightness)> {
    static FUNCTIONS: OnceLock<Option<(usize, usize)>> = OnceLock::new();
    let (get, set) = (*FUNCTIONS.get_or_init(|| unsafe {
        let handle = libc::dlopen(
            c"/System/Library/PrivateFrameworks/DisplayServices.framework/DisplayServices".as_ptr(),
            libc::RTLD_LAZY,
        );
        if handle.is_null() {
            return None;
        }
        let get = libc::dlsym(handle, c"DisplayServicesGetBrightness".as_ptr());
        let set = libc::dlsym(handle, c"DisplayServicesSetBrightness".as_ptr());
        (!get.is_null() && !set.is_null()).then_some((get as usize, set as usize))
    }))?;
    // SAFETY: symbols resolved above with the signatures DisplayServices exports.
    unsafe {
        Some((
            std::mem::transmute::<usize, GetBrightness>(get),
            std::mem::transmute::<usize, SetBrightness>(set),
        ))
    }
}

fn builtin_display() -> Option<u32> {
    let mut displays = [0u32; 16];
    let mut count = 0u32;
    unsafe {
        if CGGetOnlineDisplayList(16, displays.as_mut_ptr(), &mut count) != 0 {
            return None;
        }
        displays[..count as usize]
            .iter()
            .copied()
            .find(|d| CGDisplayIsBuiltin(*d) != 0)
    }
}

const NO_BRIGHTNESS: &str = "OSBox can change brightness only on a Mac's built-in screen, and none is active (the lid may be closed, or this Mac has only an external display). Use the display's own buttons, or System Settings › Displays.";

fn brightness_read() -> Result<(u32, f32), String> {
    let (get, _) = display_services().ok_or(
        "This version of macOS doesn't offer the brightness control OSBox uses. Use System Settings › Displays.",
    )?;
    let display = builtin_display().ok_or(NO_BRIGHTNESS)?;
    let mut value = 0f32;
    let code = unsafe { get(display, &mut value) };
    if code != 0 {
        return Err(format!("macOS refused to read the brightness (code {code})."));
    }
    Ok((display, value))
}

fn brightness_write(display: u32, value: f32) -> Result<f32, String> {
    let (_, set) = display_services().ok_or("Brightness control unavailable.")?;
    let code = unsafe { set(display, value.clamp(0.05, 1.0)) };
    if code != 0 {
        return Err(format!("macOS refused to change the brightness (code {code})."));
    }
    thread::sleep(Duration::from_millis(150));
    Ok(brightness_read()?.1)
}

fn percent(value: f32) -> u8 {
    (value * 100.0).round().clamp(0.0, 100.0) as u8
}

pub fn brightness_get() -> Result<Outcome, String> {
    let (_, value) = brightness_read()?;
    done(
        format!("Screen brightness is {}%.", percent(value)),
        "DisplayServicesGetBrightness on the built-in display",
    )
}

pub fn brightness_set(level: Level) -> Result<Outcome, String> {
    let (display, before) = brightness_read()?;
    let current = percent(before);
    let target = adjust(level, current).max(5);
    if target == current {
        let edge = match level {
            Level::Up(_) => " That's the maximum.",
            Level::Down(_) => " That's the lowest OSBox goes, so the screen stays readable.",
            Level::To(_) => "",
        };
        return done(
            format!("Brightness is already {current}%.{edge}"),
            "No change needed.",
        );
    }
    let after = percent(brightness_write(display, f32::from(target) / 100.0)?);
    let text = format!("Brightness {current}% → {after}%");
    journal::record(
        "brightness",
        &text,
        journal_entry("brightness", json!(before)),
    )?;
    done(
        format!(
            "{text}.{}",
            if target == 5 && matches!(level, Level::Down(_) | Level::To(_)) {
                " (5% is the lowest OSBox goes, so the screen stays readable.)"
            } else {
                ""
            }
        ),
        format!("DisplayServicesSetBrightness {target}%; read back {after}%"),
    )
}

pub fn brightness_set_quiet(value: f32) -> Result<String, String> {
    let (display, _) = brightness_read()?;
    let after = brightness_write(display, value)?;
    Ok(format!("Brightness is {}%.", percent(after)))
}

// ---------- Wi-Fi ----------

/// (port name, device) pairs, e.g. ("Wi-Fi", "en0").
pub fn hardware_ports() -> Vec<(String, String)> {
    let text = cmd("/usr/sbin/networksetup", &["-listallhardwareports"]).unwrap_or_default();
    let mut ports = Vec::new();
    let mut name = None;
    for line in text.lines() {
        if let Some(n) = line.strip_prefix("Hardware Port: ") {
            name = Some(n.trim().to_string());
        } else if let (Some(d), Some(n)) = (line.strip_prefix("Device: "), name.take()) {
            ports.push((n, d.trim().to_string()));
        }
    }
    ports
}

fn wifi_device() -> Result<String, String> {
    hardware_ports()
        .into_iter()
        .find(|(n, _)| n == "Wi-Fi" || n == "AirPort")
        .map(|(_, d)| d)
        .ok_or_else(|| "This Mac has no Wi-Fi hardware.".into())
}

fn wifi_power(device: &str) -> Result<bool, String> {
    let text = cmd("/usr/sbin/networksetup", &["-getairportpower", device])?;
    Ok(text.trim_end().ends_with("On"))
}

fn wifi_network(device: &str) -> Option<String> {
    let summary = cmd("/usr/sbin/ipconfig", &["getsummary", device]).ok()?;
    summary
        .lines()
        .find_map(|l| l.trim().strip_prefix("SSID : "))
        .map(str::to_string)
}

pub fn wifi_get() -> Result<Outcome, String> {
    let device = wifi_device()?;
    if !wifi_power(&device)? {
        return done("Wi-Fi is off. Say “turn wifi on” to turn it on.", "networksetup -getairportpower");
    }
    let address = cmd("/usr/sbin/ipconfig", &["getifaddr", &device]).ok();
    let text = match (address, wifi_network(&device)) {
        (None, _) => "Wi-Fi is on but not connected to a network.".to_string(),
        (Some(ip), Some(name)) if name != "<redacted>" => {
            format!("Wi-Fi is on and connected to “{name}”. This Mac's address is {ip}.")
        }
        (Some(ip), _) => format!("Wi-Fi is on and connected. This Mac's address is {ip}. (macOS hides the network name unless OSBox has Location permission.)"),
    };
    done(text, format!("networksetup -getairportpower {device}; ipconfig getsummary"))
}

pub fn wifi_set(on: bool) -> Result<Outcome, String> {
    let device = wifi_device()?;
    let before = wifi_power(&device)?;
    if before == on {
        return done(
            format!("Wi-Fi is already {}.", if on { "on" } else { "off" }),
            "No change needed.",
        );
    }
    wifi_set_quiet(on)?;
    let text = format!("Turned Wi-Fi {}", if on { "on" } else { "off" });
    journal::record("wifi", &text, journal_entry("wifi", json!(before)))?;
    done(
        format!(
            "{text}.{}",
            if on {
                " It may take a few seconds to join your network."
            } else {
                " Say “turn wifi on” or “undo” to turn it back on."
            }
        ),
        format!("networksetup -setairportpower {device}; read back"),
    )
}

pub fn wifi_set_quiet(on: bool) -> Result<String, String> {
    let device = wifi_device()?;
    cmd(
        "/usr/sbin/networksetup",
        &["-setairportpower", &device, if on { "on" } else { "off" }],
    )?;
    for _ in 0..20 {
        if wifi_power(&device)? == on {
            return Ok(format!("Wi-Fi is {}.", if on { "on" } else { "off" }));
        }
        thread::sleep(Duration::from_millis(150));
    }
    Err("macOS did not change the Wi-Fi power. Try System Settings › Wi-Fi.".into())
}

// ---------- Low Power Mode ----------

/// Returns (pmset key, low power on?). Newer macOS uses `powermode` (1 = low power).
fn low_power_state() -> Result<(&'static str, bool), String> {
    let text = cmd("/usr/bin/pmset", &["-g"])?;
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        match (parts.next(), parts.next()) {
            (Some("lowpowermode"), Some(v)) => return Ok(("lowpowermode", v == "1")),
            (Some("powermode"), Some(v)) => return Ok(("powermode", v == "1")),
            _ => {}
        }
    }
    Err("This Mac doesn't offer Low Power Mode.".into())
}

pub fn low_power_get() -> Result<Outcome, String> {
    let (_, on) = low_power_state()?;
    done(
        if on {
            "Low Power Mode is on."
        } else {
            "Low Power Mode is off."
        },
        "pmset -g",
    )
}

pub fn low_power_set(on: bool) -> Result<Outcome, String> {
    let (_, before) = low_power_state()?;
    if before == on {
        return done(
            format!("Low Power Mode is already {}.", if on { "on" } else { "off" }),
            "No change needed.",
        );
    }
    low_power_set_quiet(on)?;
    let text = format!("Turned Low Power Mode {}", if on { "on" } else { "off" });
    journal::record("lowpower", &text, journal_entry("lowpower", json!(before)))?;
    done(
        format!("{text} (on battery and on power adapter)."),
        "pmset -a via the macOS administrator prompt; read back",
    )
}

pub fn low_power_set_quiet(on: bool) -> Result<String, String> {
    let (key, _) = low_power_state()?;
    let script = format!(
        "do shell script \"/usr/bin/pmset -a {key} {}\" with administrator privileges with prompt \"OSBox wants to turn Low Power Mode {}.\"",
        u8::from(on),
        if on { "on" } else { "off" }
    );
    let command = format!("/usr/bin/pmset -a {key} {}", u8::from(on));
    let _ = script;
    admin(&command, &format!("OSBox wants to turn Low Power Mode {}.", if on { "on" } else { "off" }))?;
    if low_power_state()?.1 != on {
        return Err("macOS did not change Low Power Mode.".into());
    }
    Ok(format!("Low Power Mode is {}.", if on { "on" } else { "off" }))
}

// ---------- IP addresses ----------

fn default_interface() -> Option<String> {
    let text = cmd("/sbin/route", &["-n", "get", "default"]).ok()?;
    text.lines()
        .find_map(|l| l.trim().strip_prefix("interface: "))
        .map(str::to_string)
}

pub fn ip_local() -> Result<Outcome, String> {
    let mut found: Vec<(String, Ipv4Addr)> = Vec::new();
    unsafe {
        let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut list) != 0 {
            return Err("Could not read network interfaces.".into());
        }
        let mut item = list;
        while !item.is_null() {
            let entry = &*item;
            let flags = entry.ifa_flags as libc::c_int;
            if !entry.ifa_addr.is_null()
                && i32::from((*entry.ifa_addr).sa_family) == libc::AF_INET
                && flags & libc::IFF_UP != 0
                && flags & libc::IFF_LOOPBACK == 0
            {
                let address = &*(entry.ifa_addr as *const libc::sockaddr_in);
                let ip = Ipv4Addr::from(u32::from_be(address.sin_addr.s_addr));
                let name = CStr::from_ptr(entry.ifa_name).to_string_lossy().into_owned();
                found.push((name, ip));
            }
            item = entry.ifa_next;
        }
        libc::freeifaddrs(list);
    }
    if found.is_empty() {
        return done(
            "This Mac has no network address right now: it isn't connected to Wi-Fi or a cable.",
            "getifaddrs: no IPv4 interfaces up",
        );
    }
    let ports = hardware_ports();
    let main = default_interface();
    let mut lines = vec!["This Mac's address on your local network:".to_string()];
    found.sort_by_key(|(name, _)| (Some(name) != main.as_ref(), name.clone()));
    for (device, ip) in &found {
        let label = ports
            .iter()
            .find(|(_, d)| d == device)
            .map(|(n, _)| n.clone())
            .unwrap_or_else(|| {
                if device.starts_with("utun") || device.starts_with("ipsec") || device.starts_with("ppp") {
                    "VPN".into()
                } else if device.starts_with("bridge") {
                    "Shared network / virtual machines".into()
                } else {
                    "Network".into()
                }
            });
        let mut note = String::new();
        if Some(device) == main.as_ref() {
            note.push_str("  ← used for the internet");
        }
        if ip.is_link_local() {
            note.push_str("  (self-assigned: the network didn't give this Mac an address)");
        }
        lines.push(format!("  {ip}   {label} ({device}){note}"));
    }
    lines.push("\nYour public internet address is different. Say “what is my public ip” to look it up (uses the internet).".into());
    done(lines.join("\n"), "getifaddrs + networksetup -listallhardwareports + route get default")
}

pub fn ip_public() -> Result<Outcome, String> {
    let text = cmd(
        "/usr/bin/curl",
        &["-s", "--max-time", "8", "https://api.ipify.org"],
    )
    .map_err(|_| "Couldn't reach the internet to look up your public address. Say “is wifi on” to check the connection.".to_string())?;
    let ip: std::net::IpAddr = text
        .trim()
        .parse()
        .map_err(|_| "The lookup service gave an unexpected answer.".to_string())?;
    done(
        format!("Your public internet address is {ip}. Websites see this address. It belongs to your router or VPN, not only this Mac."),
        "curl https://api.ipify.org",
    )
}

// ---------- Trash ----------

pub fn trash_preview() -> String {
    let count = dirs::home_dir()
        .and_then(|h| std::fs::read_dir(h.join(".Trash")).ok())
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| e.file_name() != ".DS_Store")
                .count()
        });
    let what = match count {
        Some(0) => "The Trash looks empty already.".to_string(),
        Some(n) => format!("Permanently delete the {n} items in the Trash?"),
        None => "Permanently delete everything in the Trash?".to_string(),
    };
    format!("{what} This also empties the Trash on any connected drives, and anything put in the Trash before you confirm. It cannot be undone. The first time, macOS asks whether OSBox may control Finder: choose Allow.")
}

pub fn empty_trash() -> Result<Outcome, String> {
    osa("tell application \"Finder\" to empty trash").map_err(|e| osa_error(e, "Finder"))?;
    let left = osa("tell application \"Finder\" to count items of trash")
        .ok()
        .and_then(|s| s.parse::<u64>().ok());
    journal::record("trash", "Emptied the Trash", serde_json::Value::Null)?;
    done(
        match left {
            Some(0) | None => "The Trash is empty.".to_string(),
            Some(n) => format!("Emptied the Trash, but {n} items are still there (they may be in use or locked)."),
        },
        "Finder: empty trash; read back count",
    )
}

// ---------- Apps ----------

fn app_folders() -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = [
        "/Applications",
        "/Applications/Utilities",
        "/System/Applications",
        "/System/Applications/Utilities",
        "/System/Library/CoreServices/Applications",
    ]
    .iter()
    .map(PathBuf::from)
    .collect();
    if let Some(home) = dirs::home_dir() {
        folders.push(home.join("Applications"));
    }
    folders
}

pub fn installed_apps() -> Vec<(String, PathBuf)> {
    let mut apps = vec![(
        "finder".to_string(),
        PathBuf::from("/System/Library/CoreServices/Finder.app"),
    )];
    for folder in app_folders() {
        if let Ok(entries) = std::fs::read_dir(&folder) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().is_some_and(|e| e == "app") {
                    if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                        apps.push((stem.to_lowercase(), path.clone()));
                    }
                }
            }
        }
    }
    apps
}

fn alias(name: &str) -> &str {
    match name {
        "settings" | "system preferences" | "preferences" | "system prefs" | "control panel" => {
            "system settings"
        }
        "chrome" => "google chrome",
        "vs code" | "vscode" | "code" | "visual studio" => "visual studio code",
        "word" | "ms word" => "microsoft word",
        "excel" => "microsoft excel",
        "powerpoint" => "microsoft powerpoint",
        "outlook" => "microsoft outlook",
        "teams" => "microsoft teams",
        "task manager" => "activity monitor",
        "app store" | "appstore" => "app store",
        "facetime" => "facetime",
        "iterm" => "iterm",
        other => other,
    }
}

/// Whether a phrase is an app's name ("word", "visual studio code", "safari"),
/// as opposed to a kind of file. Exact names only, not substrings.
pub fn is_app_name(name: &str) -> bool {
    let lowered = name.trim().to_lowercase();
    if lowered.is_empty() {
        return false;
    }
    let wanted = alias(&lowered);
    wanted != lowered
        || matches!(lowered.as_str(), "visual studio code" | "microsoft word" | "microsoft excel" | "app store" | "activity monitor" | "disk utility")
        || installed_apps().iter().any(|(n, _)| n == wanted)
}

/// The longest leading part of `words` that names an installed app:
/// "chrome its frozen" → "chrome".
pub fn app_prefix(words: &[&str]) -> Option<String> {
    (1..=words.len().min(4)).rev().map(|n| words[..n].join(" ")).find(|name| find_app_exact(name))
}

fn find_app_exact(name: &str) -> bool {
    let lowered = name.to_lowercase();
    let wanted = alias(&lowered);
    installed_apps().iter().any(|(n, _)| n == wanted)
}

pub fn find_app(name: &str) -> Option<PathBuf> {
    let lowered = name.trim().to_lowercase();
    let wanted = alias(&lowered);
    let apps = installed_apps();
    let pick = |pred: &dyn Fn(&str) -> bool| {
        apps.iter()
            .filter(|(n, _)| pred(n))
            .min_by_key(|(n, _)| n.len())
            .map(|(_, p)| p.clone())
    };
    // An article or a short word ("an", "a", "the") never picks an app by prefix.
    let vague = wanted.len() < 3 || matches!(wanted, "the" | "app" | "apps" | "any" | "all" | "this" | "that" | "some" | "program" | "programs" | "application" | "applications" | "something" | "it's" | "its");
    pick(&|n| n == wanted)
        .or_else(|| (!vague).then(|| pick(&|n| n.starts_with(wanted))).flatten())
        .or_else(|| (wanted.len() >= 3).then(|| pick(&|n| n.contains(wanted))).flatten())
}

/// Apps people commonly ask for that don't come with the Mac: (name, where to get it).
const WELL_KNOWN: &[(&str, &str)] = &[
    ("spotify", "spotify.com/download"), ("zoom", "zoom.us/download"), ("slack", "slack.com/downloads"), ("google chrome", "google.com/chrome"), ("firefox", "firefox.com"),
    ("whatsapp", "the App Store"), ("discord", "discord.com/download"), ("notion", "notion.com/desktop"), ("visual studio code", "code.visualstudio.com"), ("cursor", "cursor.com"),
    ("microsoft word", "the App Store"), ("microsoft excel", "the App Store"), ("microsoft powerpoint", "the App Store"), ("microsoft teams", "microsoft.com/teams"), ("microsoft outlook", "the App Store"),
    ("telegram", "the App Store"), ("signal", "signal.org/download"), ("figma", "figma.com/downloads"), ("steam", "store.steampowered.com"), ("vlc", "videolan.org"), ("obs", "obsproject.com"),
    ("docker", "docker.com"), ("claude", "claude.ai/download"), ("chatgpt", "chatgpt.com/download"),
    ("dropbox", "dropbox.com/install"), ("skype", "skype.com"), ("word", "the App Store"), ("excel", "the App Store"), ("powerpoint", "the App Store"), ("teams", "microsoft.com/teams"), ("outlook", "the App Store"), ("chrome", "google.com/chrome"),
];

const WEB_ONLY: &[(&str, &str)] = &[
    ("netflix", "netflix.com in your browser (there is no Mac app)"),
    ("youtube", "youtube.com in your browser (there is no Mac app)"),
];

/// A native app remains an app request when it is not installed yet.
pub fn known_native_app(name: &str) -> bool {
    let lowered = name.trim().to_lowercase();
    WELL_KNOWN.iter().any(|k| k.0 == lowered || k.0 == alias(&lowered))
}

/// Where to get a well-known app that isn't installed.
pub fn well_known(name: &str) -> Option<&'static str> {
    let lowered = name.trim().to_lowercase();
    WELL_KNOWN.iter().chain(WEB_ONLY).find(|k| k.0 == lowered || k.0 == alias(&lowered)).map(|k| k.1)
}

fn slip(a: &str, b: &str) -> bool {
    // One or two letters swapped, missing or extra ("soptify" / "spotify").
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len() < 5 || a.len().abs_diff(b.len()) > 1 || a[0] != b[0] {
        return false;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut prev = row[0];
        row[0] = i;
        for j in 1..=b.len() {
            let cur = row[j];
            row[j] = (prev + usize::from(a[i - 1] != b[j - 1])).min(row[j] + 1).min(row[j - 1] + 1);
            prev = cur;
        }
    }
    row[b.len()] <= 2
}

/// A misspelt app name: the installed or well-known app it most likely means.
pub fn closest_app(name: &str) -> Option<String> {
    let lowered = name.trim().to_lowercase();
    installed_apps().into_iter().map(|a| a.0).chain(WELL_KNOWN.iter().chain(WEB_ONLY).map(|k| k.0.to_string())).find(|n| *n != lowered && slip(&lowered, n))
}

pub fn open_app(name: &str) -> Result<Outcome, String> {
    let Some(path) = find_app(name) else {
        if let Some(source) = well_known(name) {
            let shown = name.trim();
            let shown = shown[..1].to_uppercase() + &shown[1..];
            return Err(format!("{shown} isn't installed on this Mac. Get it from {source}; once it's in your Applications folder, “open {name}” works.{}", if matches!(name.trim().to_lowercase().as_str(), "spotify") { " To listen now, say “play music” (the Music app)." } else { "" }));
        }
        let first = name.chars().next().unwrap_or(' ');
        let mut similar: Vec<String> = installed_apps()
            .into_iter()
            .filter(|(n, _)| n.starts_with(first))
            .filter_map(|(_, p)| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
            .collect();
        similar.sort();
        similar.dedup();
        similar.truncate(8);
        return Err(format!(
            "I couldn't find an app called “{name}” on this Mac.{}",
            if similar.is_empty() {
                String::new()
            } else {
                format!(" Apps starting with “{first}”: {}.", similar.join(", "))
            }
        ));
    };
    open_path(&path, true)?;
    let shown = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    done(format!("Opened {shown}."), format!("open -a {}", path.display()))
}

pub fn open_path(path: &Path, app: bool) -> Result<(), String> {
    let path = path.to_string_lossy();
    let args: Vec<&str> = if app { vec!["-a", &path] } else { vec![&path] };
    cmd("/usr/bin/open", &args).map(|_| ())
}

/// The folder in the front Finder window, if Finder has one open.
pub fn finder_folder() -> Option<PathBuf> {
    let script = "tell application \"Finder\" to if (count of Finder windows) > 0 then get POSIX path of (target of front Finder window as alias)";
    osa(script)
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
}

// ---------- Shared helpers for area modules ----------

fn applescript_string(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Runs a shell command as administrator through the native macOS password prompt.
/// `why` is shown in the prompt ("OSBox wants to …").
pub fn admin(command: &str, why: &str) -> Result<String, String> {
    let script = format!(
        "do shell script \"{}\" with administrator privileges with prompt \"{}\"",
        applescript_string(command),
        applescript_string(why)
    );
    // Five minutes: the person has to notice the prompt and type a password.
    let out = process::run(
        Command::new("/usr/bin/osascript").args(["-e", &script]).env("PATH", PATH),
        Duration::from_secs(300),
        262144,
    )?;
    if out.code == Some(0) {
        Ok(out.stdout.trim().to_string())
    } else {
        Err(osa_error(out.stderr.trim().to_string(), "System Events"))
    }
}

/// JavaScript for Automation: reaches Cocoa frameworks (PDFKit, Vision, CoreWLAN…)
/// through the ObjC bridge without a separate helper binary.
pub fn jxa(script: &str) -> Result<String, String> {
    cmd("/usr/bin/osascript", &["-l", "JavaScript", "-e", script])
}

/// Opens a System Settings page, e.g. "com.apple.Wi-Fi-Settings.extension".
pub fn open_settings(pane: &str, what: &str) -> Result<Outcome, String> {
    let url = if pane.starts_with("x-apple") {
        pane.to_string()
    } else {
        format!("x-apple.systempreferences:{pane}")
    };
    cmd("/usr/bin/open", &[&url])?;
    done(format!("Opened System Settings › {what}."), format!("open {url}"))
}

/// Reads a preference with `defaults read`; None if unset.
pub fn read_default(domain: &str, key: &str, current_host: bool) -> Option<String> {
    let mut args = vec![];
    if current_host {
        args.push("-currentHost");
    }
    args.extend(["read", domain, key]);
    cmd("/usr/bin/defaults", &args).ok()
}

/// Writes a preference, optionally restarts an app (Dock, Finder, SystemUIServer),
/// reads it back and journals the previous value so "undo" restores it.
/// `kind` is the defaults type: "bool", "int", "float" or "string".
pub fn set_default(
    domain: &str,
    key: &str,
    kind: &str,
    value: &str,
    restart: Option<&str>,
    current_host: bool,
    label: &str,
) -> Result<Outcome, String> {
    let before = read_default(domain, key, current_host);
    let mut args: Vec<String> = vec![];
    if current_host {
        args.push("-currentHost".into());
    }
    args.extend(["write", domain, key, &format!("-{kind}"), value].map(String::from));
    cmd("/usr/bin/defaults", &args.iter().map(String::as_str).collect::<Vec<_>>())?;
    if let Some(app) = restart {
        let _ = cmd("/usr/bin/killall", &[app]);
    }
    let after = read_default(domain, key, current_host).unwrap_or_default();
    let normalized = match (kind, value) {
        ("bool", "true" | "yes" | "1") => "1",
        ("bool", _) => "0",
        _ => value,
    };
    if after != normalized && after != value {
        return Err(format!("macOS didn't keep the setting (read back “{after}”)."));
    }
    journal::record(
        "setting",
        label,
        json!({"kind": "defaults", "domain": domain, "key": key, "type": kind, "value": before, "restart": restart, "current_host": current_host}),
    )?;
    done(
        format!("{label}.{}", if restart.is_some() { "" } else { " Some apps notice the change only after they restart." }),
        format!("defaults write {domain} {key} -{kind} {value}; read back {after}"),
    )
}

/// Restores a journaled preference.
pub fn restore_default(entry: &serde_json::Value) -> Result<String, String> {
    let domain = entry["domain"].as_str().ok_or("Missing domain")?;
    let key = entry["key"].as_str().ok_or("Missing key")?;
    let mut args: Vec<String> = vec![];
    if entry["current_host"] == true {
        args.push("-currentHost".into());
    }
    match entry["value"].as_str() {
        Some(v) => {
            let kind = entry["type"].as_str().unwrap_or("string");
            args.extend(["write", domain, key, &format!("-{kind}"), v].map(String::from));
        }
        None => args.extend(["delete", domain, key].map(String::from)),
    }
    cmd("/usr/bin/defaults", &args.iter().map(String::as_str).collect::<Vec<_>>())?;
    if let Some(app) = entry["restart"].as_str() {
        let _ = cmd("/usr/bin/killall", &[app]);
    }
    Ok("The setting is back to how it was.".into())
}

/// Runs the journaled list of commands that reverses a change.
/// Each step is [program, args…]; `admin` runs them through the password prompt.
/// Administrator undo steps may only use these programs, with these argument
/// shapes. The journal is an ordinary file; this keeps a planted entry from
/// turning "undo" into an arbitrary administrator command.
fn admin_step_allowed(argv: &[&str]) -> bool {
    let Some((program, args)) = argv.split_first() else { return false };
    match *program {
        "/usr/sbin/networksetup" | "/usr/libexec/ApplicationFirewall/socketfilterfw" | "/usr/sbin/scutil" | "/usr/sbin/sharing"
        | "/usr/sbin/systemsetup" | "/usr/sbin/scselect" | "/usr/bin/dscacheutil" | "/usr/sbin/cupsctl" => true,
        "/usr/bin/pmset" => args == ["repeat", "cancel"] || args.first().is_some_and(|a| *a == "-a"),
        "/usr/sbin/nvram" => args.len() == 1 && (args[0].starts_with("StartupMute") || args[0] == "-d"),
        "/usr/bin/mdutil" => args.len() == 3 && args[0] == "-i" && matches!(args[1], "on" | "off") && args[2].starts_with('/'),
        "/usr/bin/chsh" => args.len() == 3 && args[0] == "-s" && std::fs::read_to_string("/etc/shells").is_ok_and(|s| s.lines().any(|l| l == args[1])),
        "/usr/bin/killall" => args == ["-HUP", "mDNSResponder"],
        "/bin/cp" => {
            args.len() == 2
                && args[1] == "/etc/hosts"
                && args[0].strip_prefix("/etc/hosts.osbox-").is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        }
        "/usr/bin/defaults" => args.iter().any(|a| a.starts_with("/Library/Preferences/")) && matches!(args.first(), Some(&"write") | Some(&"delete")),
        _ => false,
    }
}

/// Plain-language list of the commands an undo record would run, for its preview.
pub fn describe_steps(entry: &serde_json::Value) -> String {
    let steps = entry["steps"].as_array().cloned().unwrap_or_default();
    let mut lines: Vec<String> = steps
        .iter()
        .filter_map(|s| s.as_array())
        .map(|s| {
            let text = s.iter().filter_map(|a| a.as_str()).map(crate::native::quote).collect::<Vec<_>>().join(" ");
            format!("  {}", text.chars().take(300).collect::<String>())
        })
        .collect();
    if entry["admin"] == true {
        lines.push("  (as administrator: macOS will ask for your password)".into());
    }
    lines.join("\n")
}

pub fn run_steps(entry: &serde_json::Value) -> Result<String, String> {
    let steps = entry["steps"].as_array().ok_or("Missing undo steps")?;
    if entry["admin"] == true {
        for step in steps {
            let argv: Vec<&str> = step.as_array().ok_or("Bad undo step")?.iter().filter_map(|a| a.as_str()).collect();
            if !admin_step_allowed(&argv) {
                return Err(format!(
                    "This undo record asks to run “{}” as administrator, which OSBox never records. The journal may have been changed by another program, so nothing was run.",
                    argv.join(" ").chars().take(200).collect::<String>()
                ));
            }
        }
    }
    for step in steps {
        let argv: Vec<&str> = step
            .as_array()
            .ok_or("Bad undo step")?
            .iter()
            .filter_map(|a| a.as_str())
            .collect();
        let (program, args) = argv.split_first().ok_or("Empty undo step")?;
        if entry["admin"] == true {
            let line = argv
                .iter()
                .map(|a| crate::native::quote(a))
                .collect::<Vec<_>>()
                .join(" ");
            admin(&line, "OSBox wants to undo its last change.")?;
        } else {
            cmd(program, args)?;
        }
    }
    Ok(entry["done"].as_str().unwrap_or("Reversed.").to_string())
}

/// Runs `program <args>` with a private pseudo-terminal as its controlling terminal
/// and types `answer` at each of its first `prompts` prompts (lines containing
/// `word`). Used so passwords never appear in the process list, as they would as
/// arguments (`zip -P`, `ssh-keygen -N`).
pub fn run_with_tty(program: &str, args: &[&str], dir: &Path, answer: &str, word: &str, prompts: usize, secs: u64) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    if answer.contains(['\n', '\r']) {
        return Err("The password can't contain a line break.".into());
    }
    let (mut master, mut slave): (libc::c_int, libc::c_int) = (-1, -1);
    // SAFETY: openpty writes two descriptors; the null pointers mean default settings.
    if unsafe { libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) } != 0 {
        return Err("couldn't open a private terminal".into());
    }
    // SAFETY: plain fcntl calls on descriptors we own.
    unsafe {
        // Neither end may leak into other programs started meanwhile; dup2 in the
        // child clears the flag on its own copies.
        libc::fcntl(master, libc::F_SETFD, libc::FD_CLOEXEC);
        libc::fcntl(slave, libc::F_SETFD, libc::FD_CLOEXEC);
        libc::fcntl(master, libc::F_SETFL, libc::fcntl(master, libc::F_GETFL) | libc::O_NONBLOCK);
    }
    let mut c = Command::new(program);
    // Tools prompt on stderr and read /dev/tty, so all three are the private terminal.
    c.args(args).current_dir(dir).env("PATH", PATH).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let tty = slave;
    // SAFETY: setsid and ioctl are async-signal-safe; this runs in the child before exec.
    unsafe {
        c.pre_exec(move || {
            if libc::setsid() < 0 || libc::ioctl(tty, libc::TIOCSCTTY as _, 0) < 0 || libc::dup2(tty, 0) < 0 || libc::dup2(tty, 1) < 0 || libc::dup2(tty, 2) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let spawned = c.spawn();
    // SAFETY: the parent no longer needs the terminal's child end.
    unsafe { libc::close(slave) };
    let mut child = match spawned {
        Ok(ch) => ch,
        Err(e) => {
            unsafe { libc::close(master) };
            return Err(e.to_string());
        }
    };
    let answer = format!("{answer}\n");
    let (mut seen, mut answered) = (String::new(), 0);
    let started = Instant::now();
    let status = loop {
        let mut buf = [0u8; 512];
        // SAFETY: reads into a local buffer from a descriptor we own.
        let n = unsafe { libc::read(master, buf.as_mut_ptr().cast(), buf.len()) };
        if n > 0 {
            seen.push_str(&String::from_utf8_lossy(&buf[..n as usize]));
            // One prompt per line ("Enter passphrase (empty for no passphrase):" is one).
            let prompts_seen = seen.split('\n').filter(|l| l.contains(word)).count();
            while answered < prompts.min(prompts_seen) {
                // Type only once the tool has switched echo off: earlier, the answer
                // would be echoed, then thrown away when the tool flushes the input.
                let wait = Instant::now();
                while echo_on(master) && wait.elapsed() < Duration::from_secs(5) {
                    thread::sleep(Duration::from_millis(10));
                }
                // SAFETY: writes from a local buffer to a descriptor we own.
                unsafe { libc::write(master, answer.as_ptr().cast(), answer.len()) };
                answered += 1;
            }
        }
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if started.elapsed() > Duration::from_secs(secs) => {
                let _ = child.kill();
                let _ = child.wait();
                unsafe { libc::close(master) };
                return Err(format!("stopped after {} minutes", secs / 60));
            }
            Ok(None) => {
                if n <= 0 {
                    thread::sleep(Duration::from_millis(30));
                }
            }
            Err(e) => {
                unsafe { libc::close(master) };
                return Err(e.to_string());
            }
        }
    };
    // SAFETY: closes our end once zip has finished.
    unsafe { libc::close(master) };
    if status.success() && answered == prompts {
        return Ok(());
    }
    // What the tool printed besides the prompts (its error message, if any); the
    // answer is never echoed, but is removed in case it was.
    let seen = seen.replace(answer.trim_end_matches('\n'), "****");
    let err: String = seen.lines().filter(|l| !l.contains(word) && !l.trim().is_empty()).collect::<Vec<_>>().join(" ");
    Err(if err.trim().is_empty() { format!("{} stopped ({status})", program.rsplit('/').next().unwrap_or(program)) } else { err.trim().lines().last().unwrap_or("").to_string() })
}

/// Whether the terminal behind a pty master still echoes typed input.
fn echo_on(master: libc::c_int) -> bool {
    // SAFETY: tcgetattr fills a zeroed termios struct for a descriptor we own.
    unsafe {
        let mut t: libc::termios = std::mem::zeroed();
        libc::tcgetattr(master, &mut t) == 0 && t.c_lflag & libc::ECHO != 0
    }
}
