//! Typed action catalog (see ACTIONS.md). The router maps a plain request to one
//! fixed action with typed slots; nothing here generates shell code. Each action
//! runs a vetted macOS command or API, reads the result back, and records the
//! previous state in the journal so "undo" works.
pub mod files;
pub mod storage;
pub mod system;
pub mod settings;
pub mod network;
pub mod devices;
pub mod apps;
pub mod basics;
pub mod everyday;
pub mod macguide;
pub mod wording;
pub mod work;
pub mod project;
pub mod media;
pub mod devtools;
pub mod git;
pub mod journal;
pub mod rephrase;
pub mod mac;
pub mod router;
pub mod shell;
pub mod spell;
pub mod typed;
pub mod interpret;

use serde_json::{json, Value};
use std::path::PathBuf;

pub use router::route;

/// Requested change in a 0–100 level (volume, brightness).
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum Level {
    Up(u8),
    Down(u8),
    To(u8),
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum Place {
    /// "this folder", "here": working folder, else the front Finder window, else home.
    Here,
    Path(PathBuf),
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum Sort {
    Newest,
    Largest,
    Name,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub struct FileQuery {
    pub kind: Option<files::Kind>,
    pub place: Place,
    pub name: Option<String>,
    pub sort: Sort,
    pub limit: usize,
    pub days: Option<u64>,
    pub min_bytes: u64,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum Act {
    VolumeGet,
    VolumeSet(Level),
    Mute(bool),
    BrightnessGet,
    BrightnessSet(Level),
    WifiGet,
    WifiSet(bool),
    LowPowerGet,
    LowPowerSet(bool),
    FindFiles(FileQuery),
    ListFolder(Place),
    OpenFolder(Place),
    IpLocal,
    IpPublic,
    EmptyTrash,
    OpenApp(String),
    Journal,
    Undo,
    /// None: overview of all topics; Some(word): one topic.
    Help(Option<String>),
    Shell(shell::ShellAct),
    Git(git::GitAct),
    Storage(storage::Action),
    System(system::Action),
    Settings(settings::Action),
    Network(network::Action),
    Devices(devices::Action),
    Apps(apps::Action),
    /// Email, calls, messages, meetings, reminders and contacts.
    Work(work::Action),
    /// The coding project in the current folder.
    Project(project::Action),
    Everyday(everyday::Action),
    Media(media::Action),
    DevTools(devtools::Action),
}

/// What the router decided.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum Routed {
    Act(Act),
    /// A direct reply without running anything (negation, clarification).
    Reply(String),
}

/// What running an action produced.
pub enum Outcome {
    Done { text: String, debug: String },
    /// Needs Apply: a ⚠️ or 🌐 action. `text` is the preview.
    Confirm { text: String, act: Act },
}

pub struct Context {
    /// Working folder the user chose explicitly, if any.
    pub cwd: Option<PathBuf>,
}

fn done(text: impl Into<String>, debug: impl Into<String>) -> Result<Outcome, String> {
    Ok(Outcome::Done {
        text: text.into(),
        debug: debug.into(),
    })
}

/// First step for every action: read-only actions and reversible settings run now;
/// destructive or internet actions return a preview for Apply.
pub fn start(act: Act, ctx: &Context) -> Result<Outcome, String> {
    match act {
        Act::EmptyTrash => Ok(Outcome::Confirm {
            text: mac::trash_preview(),
            act,
        }),
        Act::IpPublic => Ok(Outcome::Confirm {
            text: "Finding your public IP address needs the internet: OSBox will ask api.ipify.org, which sees only your IP address. Nothing else is sent.".into(),
            act,
        }),
        // Undo that replays stored commands, files, git or preferences shows exactly
        // what it will do first. Built-in settings (volume, brightness…) undo directly.
        Act::Undo => match journal::last_undoable()? {
            Some((_, entry)) if !matches!(entry["undo"]["kind"].as_str(), Some("volume" | "mute" | "brightness" | "wifi" | "lowpower")) => {
                let restore = &entry["undo"];
                let what = match restore["kind"].as_str().unwrap_or("") {
                    "steps" => format!("It will run:\n{}", mac::describe_steps(restore)),
                    "defaults" => format!(
                        "It will set the preference {} › {} back to {}.",
                        restore["domain"].as_str().unwrap_or("?"),
                        restore["key"].as_str().unwrap_or("?"),
                        restore["value"].as_str().map(|v| format!("“{v}”")).unwrap_or_else(|| "its default".into())
                    ),
                    "file" => format!(
                        "It will put the file {} back the way it was{}.",
                        restore["path"].as_str().unwrap_or("?"),
                        if restore["backup"].is_null() { " (by removing it)" } else { "" }
                    ),
                    "git" => format!("It will change the git project {} back.", restore["repo"].as_str().unwrap_or("?")),
                    other => format!("Undo type: {other}."),
                };
                Ok(Outcome::Confirm {
                    text: format!(
                        "Undo “{}” (from {})?\n\n{what}",
                        entry["text"].as_str().unwrap_or("the last change"),
                        files::when(entry["time"].as_u64().unwrap_or(0))
                    ),
                    act: Act::Undo,
                })
            }
            _ => run(Act::Undo, ctx),
        },
        Act::Shell(a) => shell::start(a, ctx),
        Act::Git(a) => git::start(a, ctx),
        Act::Storage(a) => storage::start(a, ctx),
        Act::System(a) => system::start(a, ctx),
        Act::Settings(a) => settings::start(a, ctx),
        Act::Network(a) => network::start(a, ctx),
        Act::Devices(a) => devices::start(a, ctx),
        Act::Apps(a) => apps::start(a, ctx),
        Act::Work(a) => work::start(a),
        Act::Project(a) => project::start(a, ctx),
        Act::Everyday(a) => everyday::start(a, ctx),
        Act::Media(a) => media::start(a, ctx),
        Act::DevTools(a) => devtools::start(a, ctx),
        other => run(other, ctx),
    }
}

/// Runs an action. For confirmed actions this is called after Apply.
pub fn run(act: Act, ctx: &Context) -> Result<Outcome, String> {
    match act {
        Act::VolumeGet => mac::volume_get(),
        Act::VolumeSet(level) => mac::volume_set(level),
        Act::Mute(on) => mac::mute(on),
        Act::BrightnessGet => mac::brightness_get(),
        Act::BrightnessSet(level) => mac::brightness_set(level),
        Act::WifiGet => mac::wifi_get(),
        Act::WifiSet(on) => mac::wifi_set(on),
        Act::LowPowerGet => mac::low_power_get(),
        Act::LowPowerSet(on) => mac::low_power_set(on),
        Act::FindFiles(q) => files::find(&q, ctx),
        Act::ListFolder(place) => files::list(&place, ctx),
        Act::OpenFolder(place) => files::open(&place, ctx),
        Act::IpLocal => mac::ip_local(),
        Act::IpPublic => mac::ip_public(),
        Act::EmptyTrash => mac::empty_trash(),
        Act::OpenApp(name) => match mac::find_app(&name) {
            // "open my resume": no such app, but maybe a file with that name.
            None => storage::open_by_words(name.trim_start_matches("my ").trim_start_matches("the "), ctx).unwrap_or_else(|| mac::open_app(&name)),
            Some(_) => mac::open_app(&name),
        },
        Act::Journal => done(journal::describe(15)?, "Read the OSBox journal."),
        Act::Undo => undo(),
        Act::Help(topic) => done(help(topic.as_deref()), "Built-in action list."),
        Act::Shell(a) => shell::run(a, ctx),
        Act::Git(a) => git::run(a, ctx),
        Act::Storage(a) => storage::run(a, ctx),
        Act::System(a) => system::run(a, ctx),
        Act::Settings(a) => settings::run(a, ctx),
        Act::Network(a) => network::run(a, ctx),
        Act::Devices(a) => devices::run(a, ctx),
        Act::Apps(a) => apps::run(a, ctx),
        Act::Work(a) => work::run(a),
        Act::Project(a) => project::start(a, ctx),
        Act::Everyday(a) => everyday::run(a, ctx),
        Act::Media(a) => media::run(a, ctx),
        Act::DevTools(a) => devtools::run(a, ctx),
    }
}

fn undo() -> Result<Outcome, String> {
    let Some((index, entry)) = journal::last_undoable()? else {
        return done(
            "There is nothing I can undo. Type “what did you change” to see recent actions.",
            "No reversible journal entry.",
        );
    };
    let restore = &entry["undo"];
    let outcome = match restore["kind"].as_str().unwrap_or("") {
        "volume" => mac::volume_set_quiet(
            restore["value"]["volume"].as_u64().unwrap_or(50) as u8,
            restore["value"]["muted"].as_bool().unwrap_or(false),
        )?,
        "mute" => mac::mute_quiet(restore["value"].as_bool().unwrap_or(false))?,
        "brightness" => mac::brightness_set_quiet(restore["value"].as_f64().unwrap_or(0.5) as f32)?,
        "wifi" => mac::wifi_set_quiet(restore["value"].as_bool().unwrap_or(true))?,
        "lowpower" => mac::low_power_set_quiet(restore["value"].as_bool().unwrap_or(false))?,
        "git" => git::undo(restore)?,
        "file" => shell::restore_file(restore)?,
        "defaults" => mac::restore_default(restore)?,
        "steps" => mac::run_steps(restore)?,
        other => return Err(format!("This journal entry cannot be undone ({other}).")),
    };
    journal::mark_undone(index)?;
    journal::record(
        "undo",
        &format!("Undid: {}", entry["text"].as_str().unwrap_or("last change")),
        Value::Null,
    )?;
    done(
        format!(
            "Undone: {}\n{}",
            entry["text"].as_str().unwrap_or("last change"),
            outcome
        ),
        "Restored the saved previous state from the journal.",
    )
}

pub fn journal_entry(kind: &str, value: Value) -> Value {
    json!({"kind": kind, "value": value})
}

/// Undo record that runs fixed commands: each step is [program, args…].
/// `done` is the message shown after undoing.
pub fn undo_steps(steps: &[&[&str]], admin: bool, done: &str) -> Value {
    json!({"kind": "steps", "steps": steps, "admin": admin, "done": done})
}

/// Actions that only read or show information: nothing on the Mac changes, nothing
/// goes to the internet, no password is needed. When the router model chose one it
/// runs without asking (everything else it chose needs Apply), and automated tests
/// may run these freely. Audited variant by variant (2026-12-02); when in doubt an
/// action is left out. Some may open a Finder or Settings window as a convenience,
/// which OSBOX_NO_WINDOWS=1 turns off.
pub fn read_only(act: &Act) -> bool {
    use apps::Action as A;
    use devices::Action as D;
    use devtools::{Action as T, G as TG};
    use git::GitAct as G;
    use media::Action as M;
    use network::Action as N;
    use project::Action as P;
    use settings::{Action as E, CapsMap, DockChange, Step, Sw};
    use shell::ShellAct as S;
    use storage::Action as F;
    use system::Action as Y;
    use work::Action as W;
    match act {
        Act::VolumeGet | Act::BrightnessGet | Act::WifiGet | Act::LowPowerGet | Act::FindFiles(_) | Act::ListFolder(_) | Act::IpLocal | Act::Journal | Act::Help(_) => true,
        Act::Shell(a) => matches!(a, S::Explain(_) | S::Safety(_) | S::ExplainError(_) | S::ShowPath | S::Which(_) | S::FixNotFound(_)),
        Act::Git(a) => matches!(a, G::Status | G::Branch | G::Log | G::Diff | G::Branches | G::StashList | G::Remotes | G::Conflicts | G::Identity),
        Act::Work(a) => matches!(
            a,
            W::NextMeeting | W::Week | W::FreeTime(_) | W::ShareScreen | W::Explain(_)
                // These read Mail (opening it if it's closed).
                | W::LatestEmail(_) | W::EmailsOnDay(_) | W::EmailsFrom(_) | W::SearchEmail(_) | W::UnreadDigest | W::Workday
        ),
        Act::Project(a) => matches!(a, P::Info | P::Running | P::Explain(_)),
        Act::Everyday(a) => everyday::read_only(a),
        Act::Storage(a) => matches!(
            a,
            F::Info(_) | F::FolderSize(_) | F::Duplicates { .. } | F::CompareFiles(_) | F::CompareFolders(_) | F::Checksum { .. }
                | F::TrashSize | F::Caches | F::PhoneBackups | F::PhotosLibrary | F::MailSize | F::MessagesSize
                | F::Snapshots | F::XcodeJunk | F::CloudStatus(_) | F::SpotlightStatus | F::Overview | F::SpaceHogs
                | F::FindText { .. } | F::RecentDownloads | F::Screenshots | F::RecentlyUsed | F::TrashContents | F::FindTag(_)
                | F::SharedWithMe | F::BiggestFiles | F::BigVideos | F::OldDownloads(_) | F::OldInstallers | F::DesktopGone
        ),
        Act::System(a) => matches!(
            a,
            Y::Slow | Y::RunningApps | Y::BatteryLevel | Y::BatteryHealth | Y::Charger | Y::BatteryDrain | Y::Uptime | Y::Heat
                | Y::WhyRestart | Y::Crashes | Y::ScheduleShow | Y::Model | Y::MacOs | Y::MemoryStorage | Y::Serial | Y::Displays
                | Y::WhoAmI | Y::IsAdmin | Y::Users | Y::Frozen | Y::InputDevices | Y::SafeMode | Y::Reinstall | Y::NoSound | Y::Camera
        ),
        Act::Settings(a) => matches!(
            a,
            E::DarkMode(Sw::Check) | E::NaturalScroll(Sw::Check) | E::TapToClick(Sw::Check) | E::ClickDesktop(Sw::Check)
                | E::ScreenScale(Step::Check) | E::ScreenshotWhere | E::ScreenshotFormat(None) | E::MicLevel(None) | E::SoundOutput(None)
                | E::NightShift(Sw::Check) | E::Dock(DockChange::Check | DockChange::Size(Step::Check)) | E::StageManager(Sw::Check)
                | E::PointerSpeed(Step::Check) | E::AlertSounds(Sw::Check) | E::AutoCorrect(Sw::Check) | E::SmartQuotes(Sw::Check)
                | E::Clock | E::AccentColor(None) | E::ScreenSaver(None) | E::HotCorners(Sw::Check) | E::ScrollBars(Sw::Check)
                | E::ClockSeconds(Sw::Check) | E::KeyRepeat(Step::Check) | E::StartupChime(Sw::Check) | E::PrivacyExplain(_)
                | E::Keyboard(None) | E::TypeChar(_) | E::CapsLock(CapsMap::Check) | E::FnKeys(Sw::Check)
        ),
        Act::Network(a) => matches!(
            a,
            N::WifiNetwork | N::WifiSignal | N::WifiSaved | N::WifiScan | N::WifiBand | N::WifiLinkSpeed | N::WifiSecurity
                | N::RouterIp | N::CableStatus | N::MacAddress | N::Adapters | N::EthernetSpeed | N::AdapterCheck
                | N::ProxyStatus | N::ProxyDetails | N::ProxyWho | N::ProxyPerLocation | N::ProxyPac(None)
                | N::DnsShow | N::HostsShow | N::VpnList | N::VpnStatus | N::VpnTrouble | N::LocList | N::LocCurrent | N::LocAuto
                | N::NetApps | N::DataPerApp | N::FirewallStatus | N::AllowedApps | N::Connections | N::Listening | N::LanDevices
                | N::NetDrives | N::ComputerName | N::RenameMac(None) | N::BluetoothStatus | N::BluetoothDevices | N::BluetoothBattery(_)
                | N::UniversalClipboard | N::SharingStatus | N::Profiles
        ),
        Act::Devices(a) => matches!(a, D::ListDrives | D::WhyCantEject(_) | D::WhyReadOnly(_) | D::FormatAdvice | D::MacDiskHealth | D::ListPrinters | D::WhereFrom(_) | D::SecurityCheck | D::BackupStatus),
        Act::Apps(a) => matches!(
            a,
            A::ListApps | A::AppVersion(_) | A::DefaultAppGet(_) | A::DefaultBrowserGet | A::NowPlaying | A::Agenda(_) | A::ShowReminders
                | A::FindContact(_) | A::ListAutomations | A::ListShortcuts | A::Explain(_) | A::UnreadMail | A::FindNote(_) | A::BrowserDownloads(_)
        ),
        Act::Media(a) => matches!(
            a,
            M::ClipboardShow | M::WordCount(_) | M::ChangeCase(_, Some(_)) | M::Calculate(_) | M::ConvertUnits(_, _, _) | M::TimeIn(_, _)
                | M::DateMath(_) | M::MonthCalendar(_, _) | M::Password(_, _) | M::Ocr(_) | M::ImageInfo(_) | M::MediaLength(_) | M::PageCount(_)
        ),
        Act::DevTools(a) => matches!(
            a,
            T::Stuck | T::ListEnv | T::Background | T::SearchHistory { .. } | T::DevReport | T::DevSpace | T::PortWho(_) | T::Phone(_)
                | T::Reachable(_) | T::HistoryToday | T::Repeat | T::WhyNot(_)
                | T::Git(
                    TG::IsRepo | TG::ShowCommit(_) | TG::FileHistory(_) | TG::Blame { .. } | TG::Compare { .. } | TG::SearchCode(_) | TG::WhyIgnored(_)
                        | TG::OldVersion { .. } | TG::Contributors | TG::Describe | TG::RepoSize | TG::Reflog | TG::Detached | TG::WorktreeList
                        | TG::StashShow(_) | TG::Tags | TG::Fsck | TG::Hooks
                )
        ),
        _ => false,
    }
}

/// The word for the confirm button ("Move to Trash", "Run", "Install") and whether
/// the action destroys something (the button is shown in red).
pub fn verb(act: &Act) -> (&'static str, bool) {
    let d = format!("{act:?}");
    let has = |w: &str| d.contains(w);
    match act {
        Act::Work(w) => match w {
            work::Action::Call { video: true, .. } => ("FaceTime", false),
            work::Action::Call { .. } => ("Call", false),
            work::Action::Text { .. } => ("Send", false),
            work::Action::OpenLink(_) | work::Action::JoinMeeting => ("Join", false),
            work::Action::Schedule { .. } => ("Schedule", false),
            work::Action::MoveEvent { .. } => ("Move", false),
            work::Action::DeleteEvent { .. } => ("Delete", true),
            _ => ("Apply", false),
        },
        Act::EmptyTrash => ("Empty Trash", true),
        // A risky command (⚠️) gets the red button.
        Act::Shell(shell::ShellAct::Run(c)) => ("Run", shell::verdict(c).0 >= 2),
        Act::Shell(shell::ShellAct::RunInTerminal(c)) => ("Open in Terminal", shell::verdict(c).0 >= 2),
        Act::Undo => ("Undo", false),
        _ if has("Erase") || has("Format") => ("Erase", true),
        _ if has("Uninstall") => ("Move to Trash", true),
        _ if has("Trash(") || has("TrashOld") || has("Delete") || has("Remove") || has("Clean") || has("Purge") => ("Move to Trash", true),
        _ if has("Reset") || has("Discard") || has("ForceQuit") || has("Kill") => ("Do it", true),
        _ if has("Install") => ("Install", false),
        _ if has("Push") => ("Push", false),
        _ if has("Save(") || has("Commit") => ("Save", false),
        _ if has("Zip") || has("Convert") || has("Resize") || has("Merge") || has("Compress") => ("Make it", false),
        _ if has("Move") => ("Move", false),
        _ if has("Copy") => ("Copy", false),
        _ if has("Rename") => ("Rename", false),
        _ if has("Restart") || has("Shutdown") || has("ShutDown") => ("Do it", true),
        _ => ("Apply", false),
    }
}

// ---------- Clickable results ----------

thread_local! {
    static ITEMS: std::cell::RefCell<Vec<Value>> = const { std::cell::RefCell::new(Vec::new()) };
    static CONFIRM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the last request's action must be shown and wait for Apply even if
/// it would normally run at once (see interpret::Outcome::needs_confirmation).
/// Reading it clears it.
pub fn take_confirm() -> bool {
    CONFIRM.with(|c| c.replace(false))
}

/// A clickable row shown under the answer. `open` says what a click does:
/// "url:…" (a web or app link), "path:…" (open a file), "reveal:…" (show it in
/// Finder), "mail:<id>" (open an email in Mail) or "ask:<request>" (ask OSBox).
/// `extra` is an optional second button (title, open).
pub fn item(label: &str, detail: &str, open: &str, extra: Option<(&str, &str)>) {
    let mut v = json!({"label": label, "detail": detail, "open": open});
    if let Some((title, what)) = extra {
        v["extra"] = json!({"title": title, "open": what});
    }
    ITEMS.with(|i| {
        let mut list = i.borrow_mut();
        if list.len() < 60 {
            list.push(v);
        }
    });
}

/// The rows collected while answering one request (and clears them).
pub fn take_items() -> Vec<Value> {
    ITEMS.with(|i| std::mem::take(&mut *i.borrow_mut()))
}

/// Help topics contributed by each area module.
pub const TOPICS: &[(&str, &[&str], &str)] = &[
    storage::HELP,
    system::HELP,
    settings::HELP,
    network::HELP,
    devices::HELP,
    apps::HELP,
    work::HELP,
    project::HELP,
    media::HELP,
    devtools::HELP,
];

/// The phrase to type for an action, used to answer "how do I …".
pub fn say_it(act: &Act) -> Option<String> {
    match act {
        Act::Storage(a) => storage::say_it(a),
        Act::System(a) => system::say_it(a),
        Act::Settings(a) => settings::say_it(a),
        Act::Network(a) => network::say_it(a),
        Act::Devices(a) => devices::say_it(a),
        Act::Apps(a) => apps::say_it(a),
        Act::Work(a) => work::say_it(a),
        Act::Project(a) => project::say_it(a),
        Act::Everyday(a) => everyday::say_it(a),
        Act::Media(a) => media::say_it(a),
        Act::DevTools(a) => devtools::say_it(a),
        _ => None,
    }
}

/// Requests owned by an area module, tried before the generic P1 routes.
pub fn route_areas(r: &router::Req) -> Option<Act> {
    // Permission settings are not map destinations, calls, or camera apps.
    if r.any(&["permission", "permissions", "access", "privacy"]) {
        if let Some(a @ (settings::Action::PrivacyPage { .. } | settings::Action::PrivacyReset { .. } | settings::Action::PrivacyExplain(_))) = settings::route(r) {
            return Some(Act::Settings(a));
        }
    }
    // Email, calls, messages and meetings come before the general app routes
    // ("call Mom" isn't opening an app; "move my 3pm meeting" isn't moving files).
    // Notes and reminders keep their text, so they're checked first.
    // ("remind me about this email" is an email reminder, handled here.)
    let writing = (r.starts("make a note") || r.starts("new note") || r.starts("note") || r.starts("take a note") || r.starts("remind me") || r.starts("add a reminder") || r.starts("create a note") || r.starts("write a note")) && !(r.starts("remind") && r.any(&["email", "mail", "e-mail"]));
    if !writing {
        if let Some(a) = work::route(r) {
            return Some(Act::Work(a));
        }
    }
    // Writing a note or reminder: the text may mention anything ("note: wifi password is…").
    if r.starts("make a note") || r.starts("new note") || r.starts("note") || r.starts("take a note") || r.starts("remind me") || r.starts("add a reminder") || r.starts("create a note") || r.starts("write a note") {
        if let Some(a) = apps::route(r) {
            return Some(Act::Apps(a));
        }
    }
    // QR codes: "make a qr code for https://…" isn't opening the website.
    if r.has("qr") && !r.any(&["wifi", "scan", "read"]) {
        if let Some(a) = media::route(r) {
            return Some(Act::Media(a));
        }
    }
    // "run shortcut Resize Images": the person's Shortcut, whatever its name says.
    if r.has("shortcut") && r.any(&["run", "start", "do", "use", "play"]) {
        if let Some(a @ apps::Action::RunShortcut(_)) = apps::route(r) {
            return Some(Act::Apps(a));
        }
    }
    // Apps that open by themselves at login: Login Items, not OSBox's schedules or
    // the Finder selection ("remove spotify from login items").
    let login_items = r.any_ph(&["login items", "login item", "open at login", "opens at login", "start at login", "starts at login", "opening at startup", "open at startup", "opens at startup", "start at startup", "starts at startup", "launch at login", "launch at startup", "startup items", "startup apps", "start up apps", "opening when i log in", "open when i start", "every time i start my mac", "every time i log in"]);
    if login_items && !r.any(&["daily", "weekdays", "schedule"]) {
        return Some(Act::System(system::Action::StartupApps));
    }
    // Scheduled requests: power schedules ("turn off every weekday at 6pm") are the
    // Mac's own power schedule in system; other repeats are automations in apps.
    if r.any(&["every", "daily", "weekdays", "weekends", "weekly", "monthly", "hourly", "whenever", "each", "nightly"]) || r.ph("at login") || r.ph("when i log in") {
        if let Some(a @ system::Action::Schedule(_)) = system::route(r) {
            return Some(Act::System(a));
        }
        if let Some(a) = apps::route(r) {
            return Some(Act::Apps(a));
        }
    }
    if r.any(&["note", "notes"]) && r.any(&["about", "titled", "mentioning"]) {
        if let Some(a @ apps::Action::FindNote(_)) = apps::route(r) {
            return Some(Act::Apps(a));
        }
    }
    if let Some(a) = storage::route(r) {
        return Some(Act::Storage(a));
    }
    if let Some(a) = system::route(r) {
        return Some(Act::System(a));
    }
    if let Some(a) = settings::route(r) {
        return Some(Act::Settings(a));
    }
    if let Some(a) = network::route(r) {
        return Some(Act::Network(a));
    }
    if let Some(a) = devices::route(r) {
        return Some(Act::Devices(a));
    }
    if let Some(a) = apps::route(r) {
        return Some(Act::Apps(a));
    }
    if let Some(a) = media::route(r) {
        return Some(Act::Media(a));
    }
    None
}

fn help(topic: Option<&str>) -> String {
    let topics: Vec<_> = TOPICS.iter().filter(|t| !t.2.is_empty()).collect();
    if let Some(word) = topic {
        let word = word.to_lowercase();
        if let Some(t) = topics.iter().find(|t| t.1.iter().any(|k| word.contains(k)) || t.0.to_lowercase().contains(&word)) {
            // Every example is a row to click (or a number to open in `o`).
            for example in t.2.lines().flat_map(|l| l.split(" · ")).map(str::trim).filter(|e| !e.is_empty() && !e.starts_with('(')).take(40) {
                item(example, "", &format!("ask:{example}"), None);
            }
            return format!("{}\n\n{}", t.0, t.2);
        }
    }
    for (label, detail, ask) in STARTERS {
        item(label, detail, &format!("ask:{ask}"), None);
    }
    let mut text = HELP.to_string();
    if !topics.is_empty() {
        text.push_str("\n\nMore examples by topic (say “help” and the topic):\n");
        for t in topics {
            let word = t.1.first().copied().unwrap_or("");
            item(&format!("help {word}"), t.0, &format!("ask:help {word}"), None);
            text.push_str(&format!("  help {word} — {}\n", t.0));
        }
    }
    text
}

/// Routes a request; when it doesn't route as typed, tries again with misspelt
/// words corrected. Returns what to show first ("(I read “trun” as “turn”.)").
/// How closely a request must match a command's known wordings (see wording.rs),
/// and how much a command may trail the best guide page and still be chosen.
/// Measured on 803 held-back requests: looser matching turned about as many
/// requests into wrong actions as it fixed, so only (near-)exact known wordings count.
const WORDING_MIN: f32 = 1.0;
const WORDING_EDGE: f32 = 0.0;

/// Guide pages: a best match below GUIDE_SURE whose runner-up (a different page)
/// scores within GUIDE_CLOSE of it is offered as a choice instead of shown.
/// Measured on 235 held-back how-to requests: confidently wrong pages fell from
/// 86 to 55, and the right page is shown or offered for 133 instead of 121.
pub(crate) const GUIDE_SURE: f32 = 1.2;
pub(crate) const GUIDE_CLOSE: f32 = 0.8;

/// How sure the intent model must be before its reading is used.
const INTENT_SURE: f32 = 0.8;

/// Wordings with a tested answer (src/actions/user_phrases.tsv): the rules answer
/// them, never the model. Adding a line there is the instant fix for a wording the
/// model gets wrong, with no retraining; the next training run learns it too.
pub(crate) fn pinned(input: &str) -> bool {
    use std::sync::OnceLock;
    static P: OnceLock<std::collections::HashSet<String>> = OnceLock::new();
    let plain = |t: &str| t.trim().trim_end_matches(['?', '.', '!']).to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
    P.get_or_init(|| {
        include_str!("user_phrases.tsv")
            .lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| l.split_once('\t'))
            .map(|(req, _)| plain(req))
            .collect()
    })
    .contains(&plain(input))
}

/// The trained intent model's reading of a request, as a routed action. `rules` is
/// what the hand-written rules make of the same request: when they land on the same
/// action family, their answer is used (they read details like multi-word file
/// names precisely); otherwise the model's family wins, with its template filled
/// from the detail words it found, accepted only if that routes back to the same
/// family. None when it isn't sure or can't fill the template.
fn route_by_model(input: &str, rules: &Option<Routed>, prediction: Option<&crate::intent::Prediction>) -> Option<Routed> {
    if std::env::var("OSBOX_INTENT").as_deref() == Ok("off") {
        return None;
    }
    // Questions about how to do something, fixed replies (small talk, Mac basics,
    // "don't…") and pasted commands or errors are answered as before.
    let lower = input.trim().to_lowercase();
    if ["how do i", "how to", "how can i", "how do you", "how would i", "how should i", "teach me", "show me how", "what is ", "what's ", "what are "].iter().any(|p| lower.starts_with(p)) {
        return None;
    }
    if lower.contains("where do i change") || lower.contains("where can i change") {
        return None;
    }
    match rules {
        Some(r @ Routed::Reply(_)) => return Some(r.clone()),
        Some(r @ Routed::Act(Act::Shell(_))) => return Some(r.clone()),
        Some(r @ Routed::Act(Act::Journal | Act::Undo)) => return Some(r.clone()),
        Some(r @ Routed::Act(Act::Apps(apps::Action::Explain(_))))
            if router::normalize(input).has("history") && router::normalize(input).any(&["download", "downloads"]) => return Some(r.clone()),
        Some(r @ Routed::Act(Act::Settings(settings::Action::Notifications(Some(_)))))
            if router::normalize(input).has("settings") => return Some(r.clone()),
        Some(r @ Routed::Act(Act::Storage(storage::Action::ShowHidden(false))))
            if router::normalize(input).has("conceal") => return Some(r.clone()),
        Some(r @ Routed::Act(Act::Storage(storage::Action::Duplicates { .. })))
            if router::normalize(input).any_ph(&["repeated copies", "identical files"]) => return Some(r.clone()),
        Some(r @ Routed::Act(Act::System(system::Action::KeepAwakeStop)))
            if router::normalize(input).has("keep-awake") => return Some(r.clone()),
        Some(r @ Routed::Act(Act::System(system::Action::Power(_))))
            if router::normalize(input).any_ph(&["when i confirm", "after i confirm"]) => return Some(r.clone()),
        Some(r @ Routed::Act(Act::Work(work::Action::Call { .. })))
            if ["start a facetime video call with", "start a video call with", "make a video call to", "start a facetime audio call with"].iter().any(|p| router::normalize(input).starts(p)) => return Some(r.clone()),
        Some(r @ Routed::Act(Act::Settings(settings::Action::PrivacyReset { app: Some(_), .. } | settings::Action::PrivacyPage { .. }))) => return Some(r.clone()),
        // A size threshold is part of the request, not just a generic disk scan.
        Some(r @ Routed::Act(Act::FindFiles(FileQuery { min_bytes, .. }))) if *min_bytes > 0 => return Some(r.clone()),
        Some(r @ Routed::Act(Act::Git(git::GitAct::Branches)))
            if router::normalize(input).has("branches") => return Some(r.clone()),
        Some(r @ Routed::Act(Act::System(system::Action::Slow | system::Action::MemoryHistory)))
            if router::normalize(input).any(&["memory", "ram"]) => return Some(r.clone()),
        Some(r @ Routed::Act(Act::System(system::Action::BatteryDrain)))
            if router::normalize(input).has("dies") || router::normalize(input).any_ph(&["barely gets", "barely lasts", "only lasts"]) => return Some(r.clone()),
        Some(r @ Routed::Act(Act::Storage(storage::Action::OpenRecent { .. })))
            if router::normalize(input).has("open") && router::normalize(input).any(&["download", "downloaded", "downloads"]) => return Some(r.clone()),
        Some(r @ Routed::Act(Act::Storage(storage::Action::RecentDownloads)))
            if router::normalize(input).any_ph(&["just save", "just saved"]) => return Some(r.clone()),
        Some(r @ Routed::Act(Act::Apps(apps::Action::FindContact(_))))
            if input.contains("'s") || input.contains("’s") => return Some(r.clone()),
        Some(r @ Routed::Act(Act::Media(media::Action::DocToPdf(_))))
            if router::normalize(input).has("pdf") && router::normalize(input).any(&["word", "docx"]) => return Some(r.clone()),
        Some(r @ Routed::Act(Act::Devices(devices::Action::PrintFile { .. })))
            if router::normalize(input).any(&["print", "printed", "printer"]) => return Some(r.clone()),
        Some(r @ Routed::Act(Act::Network(network::Action::NetApps)))
            if router::normalize(input).any(&["bandwidth", "data"]) => return Some(r.clone()),
        // These guides describe operations the action catalog cannot perform:
        // live camera status, call history, video trimming/GIF creation,
        // forgotten-password recovery and printing calendar events. A related
        // action is not a substitute.
        // Other guides can still yield to supported actions (e.g. opening Siri).
        Some(r @ Routed::Act(Act::Everyday(everyday::Action::Guide(41 | 63 | 64 | 88)))) => return Some(r.clone()),
        Some(r @ Routed::Act(Act::Everyday(everyday::Action::Guide(i))))
            if everyday::GUIDES.get(*i).is_some_and(|g| g.1 == "PDF to Word") => return Some(r.clone()),
        Some(r @ Routed::Act(Act::Everyday(everyday::Action::Guide(22))))
            if router::normalize(input).any(&["camera", "microphone", "mic", "green", "orange", "watching"]) => return Some(r.clone()),
        Some(r @ Routed::Act(Act::Everyday(everyday::Action::Guide(81))))
            if router::normalize(input).any(&["forgot", "forgotten", "remember"]) => return Some(r.clone()),
        _ => {}
    }
    if shell::pasted_command(input).is_some() || pinned(input) {
        return None;
    }
    let p = prediction?;
    let sure = std::env::var("OSBOX_INTENT_MIN").ok().and_then(|v| v.parse().ok()).unwrap_or(INTENT_SURE);
    if p.prob < sure || p.family == "NONE" {
        return None;
    }
    // A resolved website is an explicit destination, not an app-name slot.
    // Likewise a complete known app name must not become another operation. Broad
    // app-name guesses still allow the model to correct the rules.
    match (rules, p.family.as_str()) {
        (Some(Routed::Act(Act::Apps(apps::Action::OpenWebsite(_)))), "OpenApp") => return rules.clone(),
        (Some(Routed::Act(Act::OpenApp(name))), family)
            if (mac::known_native_app(name) || mac::is_app_name(name))
                && (family == "GUIDE" || router::normalize(input).any(&["open", "launch", "opened"]) || router::normalize(input).ph("to the front")) => return rules.clone(),
        // An unqualified drive check must not silently become an internal-disk
        // check. The original route asks which connected drive to inspect.
        (Some(Routed::Act(Act::Devices(devices::Action::CheckDrive(_)))), "Devices(MacDiskHealth)")
            if !router::normalize(input).any(&["mac", "mac's", "macs", "internal", "main", "startup", "system", "ssd", "smart"]) => return rules.clone(),
        (Some(Routed::Act(Act::DevTools(devtools::Action::Git(_)))), family)
            if family.starts_with("Devices(") && router::normalize(input).any(&["git", "repo", "repos", "repository", "repositories", "branch", "branches", "commits"]) => return rules.clone(),
        _ => {}
    }
    if matches!(rules, Some(Routed::Act(Act::Apps(apps::Action::AddReminder { .. })))) && p.family.starts_with("Work(RemindEmail") {
        return rules.clone();
    }
    let rules_family = match rules {
        Some(Routed::Act(a)) => Some(crate::intent::family_of(&format!("{a:?}"))),
        _ => None,
    };
    if rules_family.as_deref() == Some(p.family.as_str()) {
        return rules.clone();
    }
    if p.family == "GUIDE" {
        let found = macguide::search(input, 3);
        let (best, _) = *found.first()?;
        return Some(Routed::Act(Act::Everyday(everyday::Action::Apple(best, found.iter().skip(1).map(|f| f.0).collect()))));
    }
    let (template, names) = crate::intent::model()?.template(&p.family)?;
    let mut command = template.clone();
    for name in names {
        let value = p.slots.iter().find(|s| &s.0 == name).map(|s| s.1.trim().to_string()).or_else(|| {
            // The operation can be confident while its app tag is absent. A
            // unique complete app entity from the original request is still
            // usable; never substitute the template's example app or guess.
            if p.family != "OpenApp" || name != "app" { return None; }
            let r = router::normalize(input);
            let mut apps = std::collections::BTreeSet::new();
            let from = r.w.iter().rposition(|w| matches!(w.as_str(), "open" | "launch" | "start")).map_or(0, |i| i + 1);
            for start in from..r.w.len() {
                for end in (start + 1..=(start + 4).min(r.w.len())).rev() {
                    let app = r.w[start..end].join(" ");
                    if mac::known_native_app(&app) || mac::is_app_name(&app) {
                        apps.insert(app);
                        break;
                    }
                }
            }
            (apps.len() == 1).then(|| apps.into_iter().next()).flatten()
        })?;
        command = command.replace(&format!("{{{name}}}"), &value);
    }
    match route(&command)? {
        Routed::Act(mut a) if crate::intent::family_of(&format!("{a:?}")) == p.family => {
            // Source/destination variants are details, even though the model
            // labels encode them as separate families. Preserve the raw parser's
            // complete operands when both routes select the same file operation.
            if let Some(Routed::Act(original)) = rules {
                let same_operation = match (original, &a) {
                    (Act::Storage(left), Act::Storage(right)) => std::mem::discriminant(left) == std::mem::discriminant(right),
                    (Act::Media(left), Act::Media(right)) => std::mem::discriminant(left) == std::mem::discriminant(right),
                    _ => false,
                };
                if same_operation {
                    return rules.clone();
                }
            }
            restore_file_arguments(input, &mut a);
            Some(Routed::Act(a))
        }
        _ => None,
    }
}

// Family labels include the source variant (Given versus Selected). A model can
// pick the correct operation but its Selected template has no filename slot.
// Resolve explicit files from the original request after validating the template,
// without changing the selected operation or unrelated arguments.
pub(crate) fn restore_file_arguments(input: &str, action: &mut Act) {
    use media::{Action::*, Input, Src};
    let Act::Media(action) = action else { return };
    let source = match action {
        PageCount(s) | DocToPdf(s) | DocToText(s) | MergePdfs(s) | PdfText(s)
        | SplitPdf(s, _) | CompressPdf(s) | RotatePdf(s, _) | Ocr(s)
        | RotateImage(s, _) | ImageInfo(s) | CompressVideo(s) | ConvertVideo(s, _)
        | MediaLength(s) | StripLocation(s) | ExtractAudio(s) | ConvertAudio(s, _)
        | PlayAudio(s) | Thumbnail(s) => s,
        WordCount(Input::File(s)) | ReadAloud(Input::File(s)) | SpeechToFile(Input::File(s)) => s,
        _ => return,
    };
    let files = media::file_refs(input);
    if !files.is_empty() {
        *source = Src::Given(files);
    }
}

#[cfg(test)]
mod model_argument_tests {
    use super::*;
    use media::{Action as M, Input, Src};

    #[test]
    fn explicit_files_replace_model_selection_and_truncated_slots() {
        let mut action = Act::Media(M::DocToPdf(Src::Selected));
        restore_file_arguments("convert Quarterly Review.docx to pdf", &mut action);
        assert_eq!(action, Act::Media(M::DocToPdf(Src::Given(vec!["Quarterly Review.docx".into()]))));
        let mut action = Act::Media(M::RotatePdf(Src::Given(vec!["Review.pdf".into()]), 180));
        restore_file_arguments("rotate Quarterly Review.pdf 180 degrees", &mut action);
        assert_eq!(action, Act::Media(M::RotatePdf(Src::Given(vec!["Quarterly Review.pdf".into()]), 180)));
        let mut action = Act::Media(M::MergePdfs(Src::Selected));
        restore_file_arguments("merge \"Quarterly Review.pdf\" and \"Final Notes.pdf\"", &mut action);
        assert_eq!(action, Act::Media(M::MergePdfs(Src::Given(vec!["Quarterly Review.pdf".into(), "Final Notes.pdf".into()]))));
        let mut action = Act::Media(M::WordCount(Input::File(Src::Selected)));
        restore_file_arguments("count words in Quarterly Review.docx", &mut action);
        assert_eq!(action, Act::Media(M::WordCount(Input::File(Src::Given(vec!["Quarterly Review.docx".into()])))));
    }

    #[test]
    fn file_restoration_keeps_implicit_sources_and_text_inputs() {
        for mut action in [Act::Media(M::DocToPdf(Src::Selected)), Act::Media(M::WordCount(Input::Clipboard)), Act::Media(M::ReadAloud(Input::Text("readme.txt".into())))] {
            let before = action.clone();
            restore_file_arguments("convert this document to pdf", &mut action);
            assert_eq!(action, before);
        }
        let mut action = Act::Media(M::ReadAloud(Input::Text("readme.txt".into())));
        let before = action.clone();
        restore_file_arguments("read aloud the text readme.txt", &mut action);
        assert_eq!(action, before);
    }
}

/// Which reader handles ordinary language. "typed": the model's typed reading
/// (interpret.rs). "legacy": the phrase rules arbitrated against the model.
/// OSBOX_PIPELINE overrides; without a model, or with OSBOX_INTENT=off (the data
/// tools' rules-only mode), only the rules exist.
pub fn typed_pipeline() -> bool {
    if std::env::var("OSBOX_INTENT").as_deref() == Ok("off") || crate::intent::model().is_none() {
        return false;
    }
    match std::env::var("OSBOX_PIPELINE").as_deref() {
        Ok("typed") => true,
        Ok("legacy") => false,
        // An older model can't tell "do it" from "don't": it keeps the older reader.
        _ => DEFAULT_TYPED && crate::intent::reads_behavior(),
    }
}

/// The default reader for ordinary language (see `typed_pipeline`).
const DEFAULT_TYPED: bool = true;

pub fn route_fixing(input: &str) -> Option<(Routed, String)> {
    CONFIRM.with(|c| c.set(false));
    if typed_pipeline() {
        let outcome = interpret::interpret(input);
        CONFIRM.with(|c| c.set(outcome.needs_confirmation(input)));
        return outcome.routed.map(|r| (r, outcome.note));
    }
    route_legacy(input)
}

pub fn route_legacy(input: &str) -> Option<(Routed, String)> {
    let req = router::normalize(input);
    let prediction = (std::env::var("OSBOX_INTENT").as_deref() != Ok("off"))
        .then(|| crate::intent::predict(input)).flatten();
    let explain = crate::intent::explanation_probability(input) >= 0.8
        || ["how to", "how do i", "how can i", "how do you", "how would i", "how should i", "teach me", "show me how"].iter().any(|phrase| req.starts(phrase));
    if !explain {
        return resolve_request(input, prediction.as_ref());
    }
    let rules = route(input);
    if matches!(rules, Some(Routed::Act(Act::Everyday(everyday::Action::Apple(..) | everyday::Action::AppleChoices(_) | everyday::Action::Guide(_))))) {
        return rules.map(|r| (r, String::new()));
    }
    let threshold = std::env::var("OSBOX_INTENT_MIN").ok().and_then(|v| v.parse().ok()).unwrap_or(INTENT_SURE);
    // Preserve specific instructional answers and refusals from the catalog.
    if let Some(Routed::Reply(ref text)) = rules {
        if !text.starts_with("I can do that for you.") {
            return rules.map(|r| (r, String::new()));
        }
    }
    // A long lead-in can dilute the topic score. Trust a second reading of
    // the infinitive only when it agrees with the original top family.
    let focused = prediction.as_ref().filter(|p| p.prob < threshold).and_then(|original| {
        let lower = input.to_ascii_lowercase();
        let (prefix, _) = lower.split_once(" to ")?;
        let topic = input.get(prefix.len() + 4..)?;
        crate::intent::predict(topic).filter(|p| p.family == original.family && p.prob >= threshold)
    });
    if let Some(pred) = focused.as_ref().or(prediction.as_ref()).filter(|p| p.prob >= threshold) {
        if pred.family == "Git(Init)" {
            return Some((Routed::Reply("Open Terminal in your project folder and run `git init`. This creates a hidden .git directory. Run `git status` to check the result.".into()), String::new()));
        }
        if rules.is_none() {
            if let Some((phrase, slots)) = crate::intent::model().and_then(|m| m.template(&pred.family)) {
                let filled = slots.iter().try_fold(phrase.clone(), |text, name| {
                    let (_, value) = pred.slots.iter().find(|(slot, value)| slot == name && !value.trim().is_empty())?;
                    Some(text.replace(&format!("{{{name}}}"), value))
                });
                if let Some(phrase) = filled {
                    if matches!(route(&phrase), Some(Routed::Act(ref a)) if crate::intent::family_of(&format!("{a:?}")) == pred.family) {
                        return Some((Routed::Reply(format!("In OSBox, ask “{phrase}”.")), String::new()));
                    }
                }
            }
        }
    }
    let (route, note) = resolve_request(input, prediction.as_ref()).unwrap_or_else(|| (Routed::Reply("Which task would you like instructions for? Include the app or command name.".into()), String::new()));
    match route {
        Routed::Act(a) if !read_only(&a) => {
            let text = router::say_it(&a)
                .filter(|s| matches!(router::route(s), Some(Routed::Act(actual)) if actual == a))
                .map(|s| format!("In OSBox, ask “{s}”."))
                .unwrap_or_else(|| "Which part would you like instructions for?".into());
            Some((Routed::Reply(text), note))
        }
        other => Some((other, note)),
    }
}

fn resolve_request(input: &str, prediction: Option<&crate::intent::Prediction>) -> Option<(Routed, String)> {
    let as_typed = route(input);
    // Names in an OS warning are data, not vocabulary to spell-correct.
    if matches!(&as_typed, Some(Routed::Act(Act::Apps(apps::Action::CantOpen(Some(_))))))
        && router::normalize(input).any_ph(&["macos blocked", "mac blocked", "gatekeeper blocked"])
    {
        return as_typed.map(|r| (r, String::new()));
    }
    // Typos fixed first, so the model reads "start spotify", not "start soptify".
    let corrected = spell::correct_with(input, as_typed.is_none());
    let (text, note) = match &corrected {
        Some((fixed, changes)) => (fixed.as_str(), spell::note(changes)),
        None => (input, String::new()),
    };
    let rules_for_text = if corrected.is_some() { route(text) } else { as_typed.clone() };
    let corrected_prediction = corrected.as_ref().and_then(|_| prediction.and_then(|_| crate::intent::predict(text)));
    let prediction = corrected_prediction.as_ref().or(prediction);
    let fallback = std::env::var("OSBOX_INTENT").as_deref() == Ok("fallback");
    if !fallback {
        if let Some(r) = route_by_model(text, &rules_for_text, prediction) {
            return Some((r, note));
        }
    }
    let as_typed = route(input);
    // Rules first, the model only when the rules found no action.
    if fallback && !matches!(as_typed, Some(Routed::Act(ref a)) if !matches!(a, Act::Everyday(everyday::Action::Apple(..) | everyday::Action::AppleChoices(_)))) {
        if let Some(r) = route_by_model(text, &None, prediction) {
            return Some((r, note));
        }
    }
    // Pasted commands and errors are read exactly as they are.
    if matches!(as_typed, Some(Routed::Act(Act::Shell(_) | Act::Git(_)))) {
        return as_typed.map(|r| (r, String::new()));
    }
    // A misspelt word can also send a request to the wrong action ("tackpad too
    // slow" → slow Mac), so a confident correction is tried first.
    let corrected = spell::correct_with(input, as_typed.is_none());
    if let Some((fixed, changes)) = &corrected {
        if let Some(r) = route(fixed) {
            return Some((r, spell::note(changes)));
        }
    }
    if as_typed.is_some() {
        return as_typed.map(|r| (r, String::new()));
    }
    // "learn sed", "man grep": the Mac's own manual page answers that (engine).
    if crate::native::reference_command(input).is_some() {
        return None;
    }
    let wording = corrected.as_ref().map(|c| c.0.as_str()).unwrap_or(input);
    // One or two words with nothing specific in them ("no", "fix it", "what now"):
    // not a question for the guide (the engine handles follow-ups like these).
    if macguide::terms(wording).len() < 2 && wording.split_whitespace().count() <= 3 && !wording.chars().any(|c| c.is_ascii_digit()) {
        let one = macguide::terms(wording);
        if one.is_empty() || one.iter().all(|w| w.len() <= 4) {
            return None;
        }
    }
    let found = macguide::search(wording, 3);
    // One of OSBox's own commands, said another way: the command whose known
    // wordings are closest, when it fits better than any page of Apple's guide.
    let guide_score = found.first().map(|f| f.1).unwrap_or(0.0);
    // A wording OSBox knows word for word wins outright (the guide may know the
    // same wording, but OSBox can do the thing rather than explain it).
    if let Some(phrase) = wording::exact(wording) {
        if let Some(r) = route(&phrase) {
            return Some((r, format!("(I took this as “{phrase}”.)\n\n")));
        }
    }
    if let Some((phrase, score)) = wording::closest(wording) {
        if score >= WORDING_MIN && score + WORDING_EDGE >= guide_score {
            // A near wording may stand in for a lookup, never for a change
            // ("show the last 10 commits" is not "combine my last 3 commits").
            if let Some(Routed::Act(a)) = route(&phrase) {
                if read_only(&a) {
                    return Some((Routed::Act(a), format!("(I took this as “{phrase}”.)\n\n")));
                }
            }
        }
    }
    // Nothing OSBox does itself: Apple's own guide for it, offline.
    let (best, top) = *found.first()?;
    let note = corrected.map(|c| spell::note(&c.1)).unwrap_or_default();
    // Two different pages about equally likely: ask which, rather than guess.
    let close: Vec<usize> = found.iter().filter(|f| f.1 >= top * GUIDE_CLOSE).map(|f| f.0).collect();
    let pages: std::collections::HashSet<&str> = close.iter().filter_map(|i| macguide::task(*i)).map(|t| t.topic.as_str()).collect();
    if top < GUIDE_SURE && pages.len() > 1 {
        return Some((Routed::Act(Act::Everyday(everyday::Action::AppleChoices(close))), note));
    }
    let others = found.iter().skip(1).map(|f| f.0).collect();
    Some((Routed::Act(Act::Everyday(everyday::Action::Apple(best, others))), note))
}

/// The catalog examples closest to a request (by shared words), for "did you mean".
pub fn nearest_examples(request: &str, max: usize) -> Vec<String> {
    const SKIP: &[&str] = &["the", "and", "for", "you", "can", "how", "what", "this", "that", "with", "from", "are", "does", "have", "not", "all", "please", "want", "need", "mac", "is", "my", "me", "do", "to", "on", "in", "of", "a", "i", "it"];
    let words: Vec<String> = request.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() >= 3 && !SKIP.contains(w)).map(str::to_string).collect();
    if words.is_empty() {
        return vec![];
    }
    let mut scored: Vec<(usize, &str)> = vec![];
    let all = TOPICS.iter().map(|t| t.2).chain(std::iter::once(HELP));
    for example in all.flat_map(|text| text.lines()).flat_map(|l| l.split(" · ")).map(str::trim).filter(|e| e.len() >= 4 && e.len() <= 60 && !e.starts_with('(') && !e.ends_with(':')) {
        let lower = example.to_lowercase();
        let score = words.iter().filter(|w| lower.split(|c: char| !c.is_alphanumeric()).any(|e| e == w.as_str() || (e.len() >= 4 && w.len() >= 4 && e.is_char_boundary(4) && w.is_char_boundary(4) && e[..4] == w[..4]))).count();
        if score > 0 && !scored.iter().any(|s| s.1 == example) {
            scored.push((score, example));
        }
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.len().cmp(&b.1.len())));
    scored.into_iter().take(max).map(|s| s.1.to_string()).collect()
}

/// What a new person can try first: (what to say, what it does, the request).
const STARTERS: &[(&str, &str, &str)] = &[
    ("good morning", "today's meetings, reminders and unread email", "good morning"),
    ("why is my Mac slow", "what's using it right now, and what to do", "why is my Mac slow"),
    ("what's taking up my storage", "where the space went and what's safe to clear", "what's taking up my storage"),
    ("find my PDF files", "any kind of file, anywhere in your home folder", "find my PDF files"),
    ("show my latest email", "your newest emails; click one to open it", "show my latest email"),
    ("what's my next meeting", "time, place and the video link", "what's my next meeting"),
    ("what is this project", "your coding project: how to run, test and save it", "what is this project"),
    ("is my Mac ready for coding", "git, Node, Python, Claude Code: what's installed", "is my Mac ready for coding"),
    ("what did you change", "everything OSBox changed, newest first (undo reverses the last)", "what did you change"),
];

pub const HELP: &str = "Just say what you want in your own words. A few things to try:

Your Mac
  turn on dark mode · make the screen brighter · mute · turn wifi off
  why is my Mac slow · what's taking up my storage · is my Mac up to date
  my internet isn't working · my sound isn't working · force quit Safari

Files
  find my PDF files · find invoice.pdf · what did I just download
  open my latest PDF · zip this folder · make these photos smaller for email

Email, calendar and people
  good morning · show today's emails · reply yes to the last email
  what's my next meeting · when am I free tomorrow · schedule a meeting with Sam tomorrow at 3pm
  call Mom · text Sam I'm running late · remind me to call the bank at 5pm

Building apps (with Claude Code or another AI tool)
  what is this project · run my app · start claude here
  what changed · save a checkpoint · undo what claude did
  paste any error, or any command from a guide: OSBox explains it and checks it's safe before running

OSBox itself
  what did you change · undo · help

Safe by design: anything that deletes, sends or needs the internet shows you exactly what will happen first, and waits for your OK. “undo” reverses OSBox's last change.";
