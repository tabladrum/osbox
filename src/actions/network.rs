//! Network, Bluetooth and sharing: ACTIONS.md sections 6, 7 and 23.
//! Interface used by actions/mod.rs: route → start (preview or run) → run.
//!
//! Wi-Fi on/off/status and local/public IP are P1 (mac.rs); this module never
//! claims those requests. Every change reads back the new state and is journaled
//! with the commands that reverse it. Admin changes run through the native macOS
//! password prompt; internet checks (🌐) and admin changes (🔐) ask for Apply first.
use super::{done, files, journal, mac, router::Req, Act, Context, Outcome, Place};
use serde_json::Value;
use std::{
    net::Ipv4Addr,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::Duration,
};

const NETWORKSETUP: &str = "/usr/sbin/networksetup";
const FIREWALL: &str = "/usr/libexec/ApplicationFirewall/socketfilterfw";
const PATH_ENV: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum Action {
    // 6.1 Wi-Fi
    WifiRestart,
    WifiNetwork,
    WifiJoin { name: String, password: Option<String>, hidden: bool },
    WifiPassword(Option<String>),
    WifiSignal,
    WifiSaved,
    WifiScan,
    WifiForget(String),
    WifiPrefer(String),
    WifiBand,
    WifiLinkSpeed,
    WifiSecurity,
    WifiReport,
    WifiDiagnostics,
    WifiAutoJoin,
    WifiPrivateAddress,
    WifiLowData,
    WifiQr(Option<String>),
    // 6.2 Internet isn't working
    Diagnose,
    RenewIp,
    CaptivePage,
    SpeedTest,
    SiteUp(String),
    Ping(String),
    TraceRoute(String),
    PacketLoss,
    // 6.3 IP addresses and adapters
    RouterIp,
    RouterPage,
    CableStatus,
    MacAddress,
    Adapters,
    EthernetSpeed,
    AdapterCheck,
    ServiceFirst(String),
    ServiceEnable { service: String, on: bool },
    StaticIp { ip: String, service: Option<String> },
    AutoIp(Option<String>),
    Ipv6 { on: bool, service: Option<String> },
    // 6.4 Proxy
    ProxyStatus,
    ProxyDetails,
    ProxySet { host: Option<String>, port: Option<u16>, user: Option<String>, password: Option<String> },
    ProxySocks { host: String, port: u16 },
    ProxyPac(Option<String>),
    ProxyAutoDiscover(bool),
    ProxyBypass(Vec<String>),
    ProxyOff,
    ProxyWho,
    ProxyDev,
    ProxyTest,
    ProxyPerLocation,
    // 6.5 DNS and hosts
    FlushDns,
    DnsShow,
    DnsSet(Vec<String>),
    DnsReset,
    Lookup(String),
    DnsProblem,
    HostsShow,
    Block(String),
    Unblock(String),
    SearchDomains(Vec<String>),
    EncryptedDns,
    // 6.6 VPN
    VpnList,
    VpnConnect(Option<String>),
    VpnDisconnect(Option<String>),
    VpnStatus,
    VpnTrouble,
    VpnApp(String),
    VpnAdd,
    // 6.7 Network locations
    LocList,
    LocCurrent,
    LocSwitch(String),
    LocCreate(String),
    LocAuto,
    // 6.8 Security and privacy
    NetApps,
    DataPerApp,
    FirewallStatus,
    FirewallSet(bool),
    Stealth(bool),
    AllowedApps,
    BlockIncoming(String),
    Connections,
    Listening,
    LanDevices,
    SharingStatus,
    RemoteLogin(bool),
    Profiles,
    PublicWifiSafe,
    PrivateRelay,
    // 6.9 Local network and shared folders
    ConnectShare(Option<String>),
    NetDrives,
    DisconnectDrive(Option<String>),
    FindServices,
    ComputerName,
    RenameMac(Option<String>),
    ReconnectAtLogin,
    ShareFolder(Place),
    InternetSharing,
    Hotspot,
    // 7 Bluetooth
    BluetoothStatus,
    BluetoothSet(bool),
    BluetoothDevices,
    BluetoothBattery(Option<String>),
    BluetoothRepair,
    // 23 Sharing and other devices
    AirDrop(Option<PathBuf>),
    AirDropVisibility,
    ScreenSharing,
    FindMy,
    UniversalClipboard,
    Sidecar,
}

/// Help topic: (title, words that select it in "help <topic>", examples).
pub const HELP: (&str, &[&str], &str) = (
    "Network, Bluetooth and sharing",
    &["network", "internet", "wifi", "bluetooth", "proxy", "dns", "vpn", "firewall", "sharing", "airdrop"],
    "Internet problems
  my internet isn't working · reset my wifi · get a new ip · how fast is my internet
  the hotel wifi login page isn't showing · is amazon down or is it me · ping google.com
  where is my connection slowing down · my video calls keep dropping

Wi-Fi
  what wifi am I on · connect to HomeWiFi password secret123 · what's my wifi password
  is my wifi signal weak · which wifi networks are saved · what wifi networks are around
  forget the hotel wifi · am I on 5 GHz · how fast is my wifi connection · is this wifi safe
  full wifi diagnosis · let my guest scan the wifi

Addresses and adapters
  what's my router's ip · open my router settings · is my cable plugged in · what's my mac address
  what network connections does my Mac have · is my ethernet gigabit · use ethernet instead of wifi
  set a fixed ip 192.168.1.50 · go back to automatic ip · turn off ipv6

Proxy, DNS and VPN
  is a proxy on · show my proxy settings · use proxy proxy.company.com port 8080 · turn off the proxy
  what dns am I using · use cloudflare dns · reset dns to default · flush dns · what ip is google.com
  show my hosts file · block facebook.com · unblock facebook.com
  what VPNs do I have · connect work vpn · turn off vpn · am I on vpn

Network setups, security and sharing
  what network setups do I have · switch to Office network settings · create a Home setup
  what's using my internet · is my firewall on · turn on firewall · hide my Mac on public wifi
  who is my Mac talking to · is anything open to the network · what devices are on my network
  what am I sharing · turn off remote login · I'm on airport wifi, make me safe
  connect to my NAS · what network drives are connected · find printers and TVs on my network · rename my Mac to Studio

Bluetooth and other devices
  is bluetooth on · what's connected by bluetooth · how much battery do my AirPods have
  AirDrop this to my iPhone · where's my phone · copy from iPhone doesn't paste on Mac · use my iPad as a second screen",
);

// =====================================================================
// Routing
// =====================================================================

/// Returns an action only for requests this area clearly owns.
pub fn route(r: &Req) -> Option<Action> {
    if r.any(&["bandwidth", "data", "internet", "network"]) && r.any(&["app", "apps", "program"]) {
        if let Some(a @ Action::NetApps) = route_security(r) {
            return Some(a);
        }
    }
    route_diagnosis(r)
        .or_else(|| route_share(r))
        .or_else(|| route_vpn(r))
        .or_else(|| route_location(r))
        .or_else(|| route_proxy(r))
        .or_else(|| route_dns(r))
        .or_else(|| route_security(r))
        .or_else(|| route_adapters(r))
        .or_else(|| route_wifi(r))
        .or_else(|| route_bluetooth(r))
        .or_else(|| route_devices(r))
}

fn wifi_word(r: &Req) -> bool {
    r.any(&["wifi", "wireless", "wlan", "ssid"])
}

fn route_diagnosis(r: &Req) -> Option<Action> {
    use Action::*;
    let safe_words = r.any(&["safe", "safer", "secure", "protect", "protected"]);
    if safe_words && r.any(&["public", "airport", "cafe", "coffee", "hotel", "café", "free"]) && !r.ph("is this wifi") {
        return Some(PublicWifiSafe);
    }
    if r.any_ph(&["speed test", "internet speed", "how fast is my internet", "how fast is the internet", "how fast is my connection", "test my internet speed", "internet slow", "internet is slow", "internet so slow", "slow internet", "internet is really slow", "download speed", "upload speed", "my bandwidth"]) || r.has("speedtest") {
        return Some(SpeedTest);
    }
    if (r.any_ph(&["packet loss", "calls keep dropping", "call keeps dropping", "video calls", "zoom keeps", "keeps dropping", "keeps cutting out", "keeps disconnecting", "unstable connection", "connection is unstable", "connection unstable"]) || r.any(&["jitter", "laggy"]))
        // Background blur, a dark camera, captions on calls; Sidecar or iPhone Mirroring dropping.
        && !r.any(&["blur", "background", "camera", "captions", "caption", "dark", "sidecar", "mirroring", "phone"])
    {
        return Some(PacketLoss);
    }
    if r.any_ph(&["login page", "log in page", "sign in page", "sign-in page", "wifi login", "captive portal", "hotel wifi login", "accept the terms"]) || r.has("captive") {
        return Some(CaptivePage);
    }
    if r.any_ph(&["new ip", "renew ip", "renew my ip", "renew the ip", "renew dhcp", "renew lease", "renew the lease", "refresh my ip", "release and renew", "self-assigned", "self assigned"]) {
        return Some(RenewIp);
    }
    if r.has("traceroute") || r.any_ph(&["trace route", "trace the route", "where is my connection slowing", "where is my connection slow", "where does my connection slow", "where is the internet slowing"]) {
        return Some(TraceRoute(host(r).unwrap_or_else(|| "apple.com".into())));
    }
    if (r.starts("ping") && !r.any(&["me", "us", "them", "him", "her", "later", "tomorrow"])) || r.any(&["reachable", "unreachable"]) || r.any_ph(&["can i reach", "can my mac reach"]) {
        if let Some(h) = host(r).or_else(|| r.after("ping").filter(|w| plain_name(w)).map(str::to_string)).or_else(|| word_after_is(r)) {
            let h = if h == "router" || h == "gateway" { h } else { site(&h)? };
            return Some(Ping(h));
        }
        return None;
    }
    let broken = r.any_ph(&[
        "internet isn't working", "internet is not working", "internet not working", "internet doesn't work",
        "internet does not work", "internet is down", "internet down", "no internet", "internet is broken",
        "internet stopped working", "can't connect to the internet", "cannot connect to the internet",
        "can't get online", "cannot get online", "not connected to the internet", "fix my internet",
        "fix the internet", "fix my connection", "diagnose my internet", "diagnose my connection",
        "diagnose the internet", "internet problem", "internet problems", "connection problem",
        "check my internet", "check my connection", "check the internet", "troubleshoot my internet",
        "troubleshoot the internet", "is my internet working", "is the internet working", "am i online",
        "am i connected to the internet", "connected but no internet", "websites aren't loading",
        "nothing loads", "internet won't work", "internet wont work", "lost internet", "offline",
        "internet isnt working", "internet isn't connecting", "cant connect to the internet", "cant get online", "internet doesnt work",
        "internet keeps dropping", "internet keeps disconnecting", "wifi keeps dropping", "wifi keeps disconnecting", "wifi isnt working",
        "wifi isn't working", "wifi not working", "wifi doesnt work", "wifi doesn't work", "wifi won't connect", "wifi wont connect",
        "safari wont load", "safari won't load",
    ]) || (r.any(&["internet", "connection", "online"]) && r.any(&["slow", "slower", "sluggish", "laggy", "terrible", "awful", "bad", "unusable", "crawling"]) && !r.any(&["download", "downloads", "speed", "test", "printer"])) || (r.any_ph(&["get online", "go online", "get on the internet"]) && r.any(&["can't", "cant", "cannot", "unable", "won't", "why"]));
    // "fix my wifi connection", "wi-fi troubleshooter", "wi-fi icon has an
    // exclamation mark": something's wrong with the Wi-Fi.
    let wifi_trouble = wifi_word(r)
        && (r.any(&["fix", "troubleshoot", "troubleshooter", "exclamation", "grey", "gray", "greyed", "grayed"]) || r.any_ph(&["test my", "looks different", "what's wrong", "whats wrong"]))
        && !r.any(&["password", "printer", "menu", "bar", "hide", "add", "show"]);
    if (broken || wifi_trouble) && !r.any(&["printer", "printers", "printing", "print"]) {
        return Some(Diagnose);
    }
    if r.has("down") && (r.any_ph(&["or is it me", "or just me", "for everyone", "down right now", "is it down"]) || r.starts("is")) {
        match host(r).or_else(|| word_after_is(r)) {
            Some(h) if !["internet", "wifi", "network", "it", "my", "the", "connection"].contains(&h.as_str()) => return Some(SiteUp(site(&h)?)),
            _ => return Some(Diagnose),
        }
    }
    if r.any_ph(&["website up", "site up", "website down", "site down"]) {
        return host(r).and_then(|h| site(&h)).map(SiteUp);
    }
    None
}

fn route_wifi(r: &Req) -> Option<Action> {
    use Action::*;
    let wifi = wifi_word(r);
    let networkish = wifi || r.any(&["network", "networks", "hotspot"]);
    if networkish && r.has("name") && super::router::question(r) && !r.any(&["change", "rename", "set"]) {
        return Some(WifiNetwork);
    }
    if wifi && r.has("stop") && r.has("joining") {
        if let Some(tail) = raw_after(&r.raw, &["joining"]) {
            let end = tail.to_lowercase().find(" wifi").unwrap_or(tail.len());
            let name = clean_name(&tail[..end]);
            if !name.is_empty() && !matches!(name.to_lowercase().as_str(), "this" | "that" | "my" | "the" | "current") {
                return Some(WifiForget(name));
            }
        }
    }
    if r.any(&["password", "passcode", "key", "pasword", "passwrd", "pword", "passowrd", "pw"]) && (wifi || r.ph("network password")) && !r.has("proxy") {
        if r.any(&["share", "guest", "qr", "scan"]) {
            return Some(WifiQr(wifi_name_after(r, &["password for", "for"])));
        }
        if r.starts("connect") || r.starts("join") {
            // "connect to HomeWiFi password x" handled below.
        } else {
            return Some(WifiPassword(wifi_name_after(r, &["password for", "for", "of"])));
        }
    }
    if ((r.has("qr") && (wifi || r.any(&["guest", "guests", "network"]))) || r.ph("let my guest") || r.ph("guest scan") || (r.has("share") && wifi)) && !r.any(&["internet", "ethernet"]) {
        return Some(WifiQr(None));
    }
    if networkish && r.any(&["saved", "remembered", "known", "preferred", "stored"]) && !r.any(&["forget", "remove", "delete", "prefer"]) {
        return Some(WifiSaved);
    }
    if r.has("forget") && (networkish || r.ph("forget the")) && !r.any(&["bluetooth", "airpods", "headphones", "device"]) {
        let name = wifi_name_after(r, &["forget the", "forget my", "forget"])?;
        return Some(WifiForget(name));
    }
    if r.any(&["prefer", "prioritize", "prioritise", "priority"]) && networkish && !r.any(&["ethernet", "cable", "wired"]) {
        let name = wifi_name_after(r, &["prefer my", "prefer the", "prefer", "prioritize my", "prioritize", "prioritise", "priority to", "priority for"]).unwrap_or_default();
        return Some(WifiPrefer(name));
    }
    if networkish && (r.any(&["nearby", "around", "available", "scan", "visible"]) || r.ph("can i see") || r.ph("in range")) {
        return Some(WifiScan);
    }
    if r.has("hidden") && r.any(&["connect", "join", "network"]) {
        let text = raw_after(&r.raw, &["hidden network", "hidden wifi", "hidden"])?;
        let (name, password) = split_password(&text);
        let name = clean_name(&name);
        return (!name.is_empty()).then_some(WifiJoin { name, password, hidden: true });
    }
    if (r.starts("connect to") || r.starts("join") || r.starts("connect me to") || r.starts("switch to wifi")) && !r.has("recovery") {
        let text = raw_after(&r.raw, &["connect me to", "connect to", "join", "switch to"])?;
        let (name, password) = split_password(&text);
        let quoted = super::router::quoted(&r.raw).is_some();
        let lname = name.to_lowercase();
        let looks_wifi = networkish || quoted || lname.contains("wifi") || lname.contains("wi-fi") || lname.contains("wlan") || lname.contains("5g") || lname.contains("guest") || name.ends_with("Net") || password.is_some();
        let other = ["vpn", "nas", "server", "share", "printer", "bluetooth", "airpods", "headphones", "iphone", "ipad", "tv", "internet", "drive", "speaker", "display", "monitor", "github", "database", "port", "localhost"];
        if looks_wifi && !other.iter().any(|w| lname.split_whitespace().any(|x| x == *w)) {
            let explicit_name = ["called ", "named "].iter().filter_map(|key| name.to_lowercase().find(key).map(|at| name[at + key.len()..].trim().to_string())).next();
            let name = explicit_name.or_else(|| super::router::quoted(&r.raw)).unwrap_or_else(|| clean_name(&name));
            // "join the network called Starbucks WiFi"
            let name = ["called ", "named ", "network called ", "network named "].iter().find_map(|p| name.strip_prefix(p)).map(str::to_string).unwrap_or(name);
            let automatic = ["automatically", "auto", "automatic", "by itself", "on its own"].iter().any(|w| name.to_lowercase().ends_with(w));
            // "connect to wi-fi", "join a wireless network", "connect to my home wifi":
            // no network named, so show the ones nearby to pick from.
            if matches!(name.to_lowercase().as_str(), "wi-fi" | "wireless" | "home" | "network" | "a network" | "wireless network" | "a wireless network") && password.is_none() {
                return Some(WifiScan);
            }
            if !name.is_empty() && name.to_lowercase() != "wifi" && !automatic {
                return Some(WifiJoin { name, password, hidden: false });
            }
        }
        return None;
    }
    if !wifi && !r.any_ph(&["network am i", "am i on 5", "5 ghz", "5ghz", "2.4 ghz", "2.4ghz", "6 ghz", "6ghz"]) {
        return None;
    }
    if r.any(&["restart", "reset", "reboot", "cycle", "reconnect"]) || r.any_ph(&["off and on", "off and back on", "turn off and on"]) {
        return Some(WifiRestart);
    }
    if r.any(&["diagnostics", "diagnostic"]) && !r.any(&["full", "report", "detailed"]) {
        return Some(WifiDiagnostics);
    }
    if r.any(&["diagnosis", "report", "detailed", "details", "info", "information"]) || r.ph("full wifi") {
        return Some(WifiReport);
    }
    if r.any(&["auto-join", "autojoin"]) || r.any_ph(&["auto join", "automatically join", "join automatically", "connect automatically", "automatically connect"]) {
        return Some(WifiAutoJoin);
    }
    if r.any_ph(&["private address", "private wifi address", "private mac", "rotating address", "private wi-fi address"]) {
        return Some(WifiPrivateAddress);
    }
    if r.any_ph(&["low data", "less data", "data saver", "save data"]) {
        return Some(WifiLowData);
    }
    if r.any(&["signal", "strength", "weak", "bars", "reception", "strong"]) || r.any_ph(&["wifi is slow", "slow wifi", "wifi slow", "wifi so slow", "bad wifi", "wifi is too slow", "wifi too slow", "wifi is terrible", "wifi is awful", "wifi is bad"]) {
        return Some(WifiSignal);
    }
    if r.any(&["ghz", "band", "channel", "5ghz", "2.4ghz", "6ghz"]) {
        return Some(WifiBand);
    }
    if r.any(&["fast", "speed", "rate", "mbps"]) && r.any(&["connection", "link", "rate", "mbps", "wifi"]) {
        return Some(WifiLinkSpeed);
    }
    if r.any(&["safe", "secure", "security", "encrypted", "encryption", "wpa", "wpa2", "wpa3", "protected"]) {
        return Some(WifiSecurity);
    }
    if r.any(&["which", "what", "what's", "whats", "name", "called"]) && !r.any(&["on", "off"]) || r.any_ph(&["wifi am i on", "network am i on", "am i connected to", "wifi name", "name of my wifi", "name of the wifi", "network name", "connected to which", "which wifi am i on", "what wifi am i on"]) {
        return Some(WifiNetwork);
    }
    None
}

fn route_adapters(r: &Req) -> Option<Action> {
    use Action::*;
    let router_word = r.any(&["router", "router's", "routers", "gateway", "modem"]);
    if router_word {
        if r.any(&["settings", "admin", "page", "login", "configure", "setup", "open", "manage", "control"]) {
            return Some(RouterPage);
        }
        if r.any(&["ip", "address", "what", "what's", "whats", "which", "find"]) {
            return Some(RouterIp);
        }
    }
    if r.any_ph(&["mac address", "hardware address", "physical address", "ethernet address", "wifi address"]) {
        return Some(MacAddress);
    }
    if r.any_ph(&["network connections does my mac have", "network connections do i have", "network adapters", "network interfaces", "network ports", "list adapters", "list my adapters", "network hardware", "what adapters"]) {
        return Some(Adapters);
    }
    let ether = r.any(&["ethernet", "lan", "wired"]) || r.ph("network cable");
    if r.any(&["adapter", "dongle", "dock", "hub"]) && (ether || r.has("network")) && r.any(&["not", "isn't", "isnt", "detected", "recognized", "recognised", "working", "broken", "see", "dead", "showing"]) {
        return Some(AdapterCheck);
    }
    if (ether || r.has("cable")) && r.any(&["plugged", "unplugged", "connected", "attached", "in", "working"]) && super::router::question(r) && !r.any(&["speed", "fast", "gigabit"]) {
        return Some(CableStatus);
    }
    if ether && r.any(&["gigabit", "speed", "fast", "mbps", "1000", "2.5g", "10g"]) {
        return Some(EthernetSpeed);
    }
    if r.ph("instead of") && (ether || wifi_word(r) || r.has("cable")) {
        let before = r.s.split(" instead of ").next().unwrap_or("");
        let first = if before.contains("wifi") { "wifi" } else if before.contains("thunderbolt") { "thunderbolt" } else { "ethernet" };
        return Some(ServiceFirst(first.into()));
    }
    if r.any(&["prefer", "priority", "prioritize", "prioritise", "first"]) && (ether || r.has("cable")) || ether && wifi_word(r) && r.has("before") {
        return Some(ServiceFirst("ethernet".into()));
    }
    // "make wi-fi the main connection".
    if wifi_word(r) && !ether && r.any_ph(&["main connection", "primary connection", "first choice", "the main one"]) {
        return Some(ServiceFirst("wifi".into()));
    }
    if r.any(&["ipv6", "ip6"]) {
        if let Some(on) = super::router::on_off(r) {
            return Some(Ipv6 { on, service: service_hint(r) });
        }
        return None;
    }
    let ip_word = r.any(&["ip", "address"]);
    if ip_word && r.any(&["fixed", "static", "manual", "permanent"]) {
        let ip = ipv4s(r).into_iter().next()?;
        return Some(StaticIp { ip, service: service_hint(r) });
    }
    if (ip_word || r.has("dhcp")) && r.any(&["automatic", "automatically", "dhcp", "auto"]) && r.any(&["back", "go", "use", "set", "switch", "return", "reset", "make"]) {
        return Some(AutoIp(service_hint(r)));
    }
    if (ether || r.ph("thunderbolt bridge") || r.ph("usb lan")) && !wifi_word(r) && !r.any(&["wake", "waking"]) {
        if let Some(on) = super::router::on_off(r) {
            let service = if r.ph("thunderbolt bridge") { "thunderbolt" } else { "ethernet" };
            return Some(ServiceEnable { service: service.into(), on });
        }
    }
    None
}

fn route_proxy(r: &Req) -> Option<Action> {
    use Action::*;
    if !r.any(&["proxy", "proxies", "pac", "wpad"]) {
        return None;
    }
    if r.any(&["npm", "git", "terminal", "pip", "yarn", "brew", "homebrew", "curl", "developer", "pnpm", "cli"]) || r.ph("dev tools") || r.ph("command line") {
        return Some(ProxyDev);
    }
    if r.any(&["test", "working", "works", "work"]) && super::router::question(r) || r.ph("test the proxy") || r.ph("test my proxy") {
        return Some(ProxyTest);
    }
    if r.any_ph(&["at work", "at home", "per location", "each location", "at the office", "in the office"]) {
        return Some(ProxyPerLocation);
    }
    if r.any(&["didn't", "didnt", "unwanted", "who", "someone", "something", "changed", "malware", "adware", "keeps", "hijacked", "suspicious", "strange", "weird"]) {
        return Some(ProxyWho);
    }
    if r.any(&["bypass", "exceptions", "exception", "except", "exclude"]) || r.any_ph(&["local addresses", "for local", "not use the proxy for", "don't use the proxy for", "skip the proxy"]) {
        let mut domains: Vec<String> = r.w.iter().filter(|w| looks_domain(w) || w.parse::<Ipv4Addr>().is_ok() || w.starts_with("*.")).cloned().collect();
        if domains.is_empty() {
            domains = DEFAULT_BYPASS.iter().map(|s| s.to_string()).collect();
        }
        return Some(ProxyBypass(domains));
    }
    if r.any(&["detect", "discover", "discovery", "wpad"]) || r.any_ph(&["automatic proxy", "proxy automatically", "auto proxy"]) {
        return Some(ProxyAutoDiscover(super::router::on_off(r) != Some(false)));
    }
    if r.any(&["pac", "script", "auto-config", "autoconfig"]) || r.ph("config url") {
        return Some(ProxyPac(url_in(&r.raw)));
    }
    let (host_word, port) = proxy_target(r);
    if r.has("socks") {
        return Some(ProxySocks { host: host_word.unwrap_or_else(|| "localhost".into()), port: port.unwrap_or(1080) });
    }
    if super::router::on_off(r) == Some(false) || r.any(&["remove", "clear", "disable", "kill"]) || r.ph("get rid of") || r.ph("no proxy") {
        return Some(ProxyOff);
    }
    let (user, password) = credentials(r);
    if host_word.is_some() || port.is_some() || user.is_some() || r.any(&["username", "login"]) {
        return Some(ProxySet { host: host_word, port, user, password });
    }
    if r.any(&["settings", "details", "show", "configuration", "config", "server", "address"]) {
        return Some(ProxyDetails);
    }
    Some(ProxyStatus)
}

const DEFAULT_BYPASS: &[&str] = &["*.local", "169.254/16", "localhost", "127.0.0.1", "10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16"];

fn route_dns(r: &Req) -> Option<Action> {
    use Action::*;
    let dns = r.any(&["dns", "nameserver", "nameservers", "resolver"]);
    if r.any_ph(&["private dns", "encrypted dns", "dns over https", "secure dns", "dns over tls"]) || r.has("doh") {
        return Some(EncryptedDns);
    }
    if r.any_ph(&["hosts file", "etc/hosts", "/etc/hosts"]) || r.has("/etc/hosts") {
        return Some(HostsShow);
    }
    if r.has("unblock") {
        return host(r).or_else(|| r.after("unblock").map(str::to_string)).and_then(|h| site(&h)).map(Unblock);
    }
    if r.has("block") && !r.any(&["incoming", "app", "connections", "ads", "popups", "pop-ups", "cookies", "trackers", "caller", "number", "contact", "sender", "email"]) {
        if r.any(&["adult", "explicit", "inappropriate"]) && r.any(&["content", "websites", "sites"]) {
            return None;
        }
        // A bare word is a website only when it's called one or is a well-known site:
        // "block apps at night", "block background noise" are not websites.
        let says_site = r.any(&["website", "websites", "site", "sites", "domain", "url", "web"]);
        let known = |w: &str| matches!(w, "facebook" | "youtube" | "tiktok" | "instagram" | "twitter" | "reddit" | "netflix" | "twitch" | "snapchat" | "pinterest" | "linkedin" | "discord" | "tumblr" | "roblox" | "amazon" | "ebay" | "espn" | "hulu" | "x" | "threads" | "9gag" | "imgur" | "quora" | "fortnite" | "steam" | "whatsapp" | "telegram");
        let h = host(r).or_else(|| r.after("block").filter(|w| !matches!(*w, "a" | "the" | "this" | "website" | "websites" | "site" | "sites") && (says_site || known(w))).map(str::to_string)).or_else(|| r.after("website").map(str::to_string))?;
        return site(&h).map(Block);
    }
    if r.any_ph(&["search domain", "search domains"]) {
        let domains: Vec<String> = r.w.iter().filter(|w| looks_domain(w) || w.ends_with(".local") || w.ends_with(".lan")).cloned().collect();
        return Some(SearchDomains(domains));
    }
    if (dns && r.any(&["flush", "clear", "purge", "refresh"]) && r.any(&["cache", "dns"])) || r.any_ph(&["websites won't load", "websites wont load", "websites don't load", "pages won't load", "web pages won't load", "sites won't load"]) {
        return Some(FlushDns);
    }
    if r.any_ph(&["some sites won't open", "some sites wont open", "some websites won't open", "some sites don't open", "some websites don't load", "some sites don't load", "is dns the problem", "dns problem", "dns not working", "dns is broken", "dns broken", "dns isn't working", "dns error"]) {
        return Some(DnsProblem);
    }
    if dns && r.any(&["reset", "default", "automatic", "auto", "original", "router's", "provider"]) && !r.any(&["cloudflare", "google", "quad9", "opendns"]) {
        return Some(DnsReset);
    }
    let provider = dns_provider(r);
    let ips = ipv4s(r);
    if (dns && (provider.is_some() || !ips.is_empty())) || (provider.is_some() && r.any(&["use", "switch", "set", "change"])) || (r.starts("use") && !ips.is_empty() && r.w.len() <= 4 && !r.any(&["proxy", "ip", "address"])) {
        let servers = provider.map(|p| p.iter().map(|s| s.to_string()).collect()).unwrap_or(ips);
        return Some(DnsSet(servers));
    }
    let lookup_phrase = r.any_ph(&["what ip is", "what's the ip of", "ip of", "ip address of", "look up", "lookup", "nslookup", "resolve"]) || r.has("dig");
    if lookup_phrase {
        if let Some(h) = host(r) {
            return Some(Lookup(h));
        }
    }
    if dns {
        return Some(DnsShow);
    }
    None
}

fn route_vpn(r: &Req) -> Option<Action> {
    use Action::*;
    let vendors = ["nordvpn", "expressvpn", "surfshark", "protonvpn", "mullvad", "tunnelblick", "globalprotect", "anyconnect", "forticlient", "windscribe", "tailscale", "wireguard", "openvpn", "cyberghost", "pia", "zscaler", "warp"];
    if let Some(v) = r.w.iter().find(|w| vendors.contains(&w.as_str())) {
        return Some(VpnApp(v.clone()));
    }
    if r.ph("proton vpn") || r.ph("cisco vpn") || r.ph("cisco secure client") {
        return Some(VpnApp(if r.has("proton") { "proton vpn" } else { "cisco" }.into()));
    }
    if !r.any(&["vpn", "vpns"]) {
        return None;
    }
    if r.any(&["setup", "add", "new", "configure", "install", "create"]) || r.ph("set up") {
        return Some(VpnAdd);
    }
    if r.any(&["since", "sites", "websites", "breaks", "breaking", "broke", "slow"]) || r.any_ph(&["don't work", "doesn't work", "not working", "won't load", "stopped working"]) {
        return Some(VpnTrouble);
    }
    if r.has("vpns") || r.any_ph(&["list vpn", "list my vpn", "vpn connections", "do i have"]) {
        return Some(VpnList);
    }
    if r.any(&["am", "connected"]) && super::router::question(r) || r.starts("is") || r.any(&["status"]) {
        return Some(VpnStatus);
    }
    let name = vpn_name(r);
    match super::router::on_off(r) {
        Some(true) => Some(VpnConnect(name)),
        Some(false) => Some(VpnDisconnect(name)),
        None if r.any(&["use", "start"]) => Some(VpnConnect(name)),
        None => Some(VpnStatus),
    }
}

fn route_location(r: &Req) -> Option<Action> {
    use Action::*;
    let topic = r.any_ph(&["network setup", "network setups", "network location", "network locations", "network settings", "network profile"]) || r.any(&["setup", "setups"]) && r.any(&["home", "office", "work", "proxy", "network"]) || r.any(&["location", "locations"]) && r.has("network");
    if !topic {
        return None;
    }
    if r.ph("when i join") || r.ph("automatically switch") || r.ph("auto switch") || r.ph("auto-switch") {
        return Some(LocAuto);
    }
    if r.any(&["create", "make", "new", "add"]) {
        let name = raw_after(&r.raw, &["called", "named"]).map(|t| first_word(&t)).or_else(|| {
            let i = r.w.iter().position(|w| matches!(w.as_str(), "setup" | "location" | "profile"))?;
            let w = r.w.get(i.checked_sub(1)?)?;
            (!matches!(w.as_str(), "a" | "new" | "network" | "the")).then(|| raw_word(&r.raw, w))
        })?;
        return Some(LocCreate(name));
    }
    if r.any(&["switch", "change", "use", "activate", "go"]) && r.has("to") || r.starts("use") {
        let text = raw_after(&r.raw, &["switch to", "change to", "go to", "use"])?;
        let name = text.split_whitespace().take_while(|w| !matches!(w.to_lowercase().as_str(), "network" | "setup" | "location" | "settings" | "profile")).collect::<Vec<_>>().join(" ");
        let name = name.trim_start_matches("the ").trim_start_matches("my ").trim().to_string();
        return (!name.is_empty()).then_some(LocSwitch(name));
    }
    if r.any(&["active", "current", "using", "which"]) && !r.any(&["setups", "locations"]) {
        return Some(LocCurrent);
    }
    if r.any(&["setups", "locations", "list", "have"]) {
        return Some(LocList);
    }
    None
}

fn route_security(r: &Req) -> Option<Action> {
    use Action::*;
    if r.any_ph(&["private relay", "icloud relay"]) {
        return Some(PrivateRelay);
    }
    if r.has("stealth") || r.any_ph(&["hide my mac", "hide this mac", "make my mac invisible", "invisible on"]) {
        return Some(Stealth(super::router::on_off(r) != Some(false)));
    }
    if r.any_ph(&["most data", "data used", "data usage", "how much data", "used the most"]) {
        return Some(DataPerApp);
    }
    if (r.any(&["bandwidth", "network", "internet", "data"]) && r.any(&["app", "apps", "program"]) && r.any(&["eating", "hogging", "using", "consuming"])) || r.any_ph(&["using my internet", "using the internet", "using internet", "using my bandwidth", "using bandwidth", "using my network", "using the network", "eating my bandwidth", "apps use the internet", "apps using the internet", "network activity"]) {
        return Some(NetApps);
    }
    if r.any_ph(&["block incoming", "stop incoming", "block connections"]) {
        let name = raw_after(&r.raw, &["connections for", "connections to", "for", "to"]).map(|t| clean_app(&t)).filter(|n| !n.is_empty() && !matches!(n.as_str(), "this app" | "app" | "this"))?;
        return Some(BlockIncoming(name));
    }
    if r.any_ph(&["accept connections", "incoming connections", "allowed apps", "apps allowed", "firewall apps", "allowed through"]) {
        return Some(AllowedApps);
    }
    if r.has("firewall") {
        if r.any(&["apps", "allowed", "list"]) {
            return Some(AllowedApps);
        }
        // Letting one app through is the firewall's Options (Apple's guide);
        // "set up firewall" turns it on.
        if r.any(&["allow", "through"]) && r.any(&["app", "an"]) {
            return None;
        }
        if r.ph("set up") || r.ph("setup") {
            return Some(FirewallSet(true));
        }
        return Some(match super::router::on_off(r) {
            Some(on) => FirewallSet(on),
            None => FirewallStatus,
        });
    }
    if r.any_ph(&["talking to", "open connections", "active connections", "connected to right now", "connections right now", "what is my mac connected to", "what's my mac connected to"]) {
        return Some(Connections);
    }
    if r.any_ph(&["open to the network", "open ports", "listening ports", "ports open", "ports are open", "listening on", "anything open", "what ports", "which ports"]) {
        return Some(Listening);
    }
    if r.any(&["printers", "printer", "tvs", "tv", "chromecast", "airplay", "speakers", "bonjour", "services"]) && r.any(&["network", "wifi", "lan"]) && r.any(&["find", "discover", "browse", "show", "what", "which", "list", "see"]) {
        return Some(FindServices);
    }
    if r.any_ph(&["on my network", "on my wifi", "on the network", "on our network", "on our wifi", "on my home network", "connected to my wifi", "connected to my network", "using my wifi"]) && (r.any(&["who", "who's", "whos", "devices", "device", "anyone", "someone", "what", "how", "many", "stealing"])) {
        return Some(LanDevices);
    }
    if r.any_ph(&["remote login", "ssh server", "ssh access", "allow ssh"]) {
        return Some(match super::router::on_off(r) {
            Some(on) => RemoteLogin(on),
            None => SharingStatus,
        });
    }
    if r.any_ph(&["remotely accessing", "remote access to my mac", "someone controlling my mac", "someone connected to my mac", "is someone in my mac", "someone accessing my mac", "is my mac being watched", "is someone watching my screen", "someone remote", "hacker on my mac", "remotely controlling"]) {
        return Some(SharingStatus);
    }
    if r.any_ph(&["what am i sharing", "what is my mac sharing", "what is this mac sharing", "what's my mac sharing", "sharing services", "what is shared", "what's shared", "sharing status", "is sharing on", "which sharing", "what sharing"]) {
        return Some(SharingStatus);
    }
    if r.any_ph(&["configuration profile", "configuration profiles", "controlling my network", "controlling my mac", "managing my mac", "device management", "is my mac managed", "profiles installed", "installed profiles", "mdm"]) {
        return Some(Profiles);
    }
    None
}

fn route_share(r: &Req) -> Option<Action> {
    use Action::*;
    let nas = (r.any(&["nas", "smb", "afp", "synology", "qnap"]) || (r.has("server") && !r.any(&["dns", "proxy", "vpn", "dhcp", "mail", "web", "game"]))) || r.any_ph(&["shared folder", "network drive", "network drives", "network share", "file server", "network folder"]) || r.raw.contains("smb://") || r.raw.contains("afp://");
    if nas {
        if r.any_ph(&["every time", "at login", "when i log in", "on login", "each time", "automatically"]) {
            return Some(ReconnectAtLogin);
        }
        if r.any(&["disconnect", "unmount", "eject"]) {
            let name = raw_after(&r.raw, &["network drive", "network share", "disconnect the", "disconnect my", "disconnect", "unmount the", "unmount", "eject the", "eject"]).map(|t| clean_name(&t)).filter(|n| !matches!(n.to_lowercase().as_str(), "nas" | "network drive" | "share" | "server" | "drive" | ""));
            return Some(DisconnectDrive(name));
        }
        if r.any(&["connect", "open", "mount", "access", "reach", "map", "get"]) && !r.any(&["what", "which", "list", "connected"]) || r.raw.contains("smb://") {
            return Some(ConnectShare(share_target(&r.raw)));
        }
        if r.any(&["what", "which", "list", "show", "connected", "mounted"]) {
            return Some(NetDrives);
        }
    }
    // "plug in iphone to share internet": the iPhone shares (Personal Hotspot).
    let phone_shares = r.any(&["iphone", "phone"]) && !r.any(&["mac", "computer"]);
    if r.any_ph(&["internet sharing", "share my internet", "share my ethernet", "share my connection", "share internet"]) && !phone_shares
        || r.has("hotspot") && (r.has("nat64") || r.any_ph(&["mac into", "mac a hotspot", "mac as a hotspot"]))
    {
        return Some(InternetSharing);
    }
    // A USB hotspot's settings, whether it's connected, the phone's number or the
    // whole phone on the Mac (iPhone Mirroring): Apple's guide.
    let hotspot_guide = r.has("number") || r.any_ph(&["hotspot settings", "hotspot connected"]) || r.ph("on my mac") && !r.any(&["internet", "data", "tether", "tethering", "hotspot", "wifi"]);
    if (r.any(&["hotspot", "tether", "tethering"]) || r.any_ph(&["phone's internet", "iphone's internet", "phones internet", "phone internet", "iphone internet", "use my phone", "internet from my phone", "internet from my iphone"]) || phone_shares && r.ph("share internet")) && !hotspot_guide {
        return Some(Hotspot);
    }
    if r.has("share") && r.any(&["folder", "directory"]) && r.any(&["mac", "network", "computer", "pc", "windows", "other"]) {
        let place = super::router::place(r, &["share"]).unwrap_or(Place::Here);
        return Some(ShareFolder(place));
    }
    if r.starts("rename") && r.any(&["mac", "computer", "macbook", "imac"]) || r.any_ph(&["computer name to", "mac's name to", "name my mac", "change my mac's name", "change my computer name", "change the computer name", "change the name of my computer", "change the name of my mac"]) {
        let name = raw_after(&r.raw, &[" to ", "called", "named"]).map(|t| t.trim_matches(|c: char| c == '"' || c == '“' || c == '”').trim().to_string()).filter(|n| !n.is_empty());
        return Some(RenameMac(name));
    }
    if r.any_ph(&["computer name", "my mac's name", "name of my mac", "name of this mac", "my mac called", "this mac called"]) && super::router::question(r) {
        return Some(ComputerName);
    }
    None
}

fn route_bluetooth(r: &Req) -> Option<Action> {
    use Action::*;
    let bt = r.any(&["bluetooth", "bt"]);
    let gadget = r.any(&["airpods", "headphones", "earbuds", "headset", "beats", "earphones", "buds"]) || r.any_ph(&["magic mouse", "magic keyboard", "magic trackpad", "wireless mouse", "wireless keyboard", "bluetooth mouse", "bluetooth keyboard"]);
    if !bt && !gadget {
        return None;
    }
    // Pairing in macOS Recovery, a USB keyboard, Bluetooth in the menu bar,
    // hearing devices: Apple's guide.
    if r.any(&["recovery", "usb", "menu", "bar", "hearing", "aid", "aids"]) {
        return None;
    }
    if r.any(&["re-pair", "repair", "pair", "pairing", "unpair", "forget", "reconnect"]) || r.any_ph(&["won't connect", "wont connect", "doesn't connect", "not connecting", "keep disconnecting", "keeps disconnecting"]) {
        return Some(BluetoothRepair);
    }
    if r.any(&["battery", "charge", "charged", "power", "percent", "%"]) && gadget || r.any(&["battery"]) && bt {
        let name = ["airpods", "headphones", "earbuds", "beats", "mouse", "keyboard", "trackpad", "headset"].iter().find(|w| r.has(w)).map(|w| w.to_string());
        return Some(BluetoothBattery(name));
    }
    if bt {
        if let Some(on) = super::router::on_off(r) {
            return Some(BluetoothSet(on));
        }
        if r.any(&["connected", "paired", "devices", "device", "list", "which", "what", "what's", "whats", "show"]) {
            return Some(BluetoothDevices);
        }
        return Some(BluetoothStatus);
    }
    if r.any(&["connected", "paired"]) && super::router::question(r) {
        return Some(BluetoothDevices);
    }
    None
}

fn route_devices(r: &Req) -> Option<Action> {
    use Action::*;
    if r.has("airdrop") {
        // "turn airdrop on/off": who can send to this Mac, not sending a file.
        let switch = r.any(&["on", "off", "enable", "disable", "activate", "deactivate"]) && !r.any(&["this", "file", "photo", "these", "send", "share"]);
        if switch || r.any(&["visible", "visibility", "discoverable", "everyone", "contacts", "receive", "receiving", "see", "find", "hidden", "show"]) {
            return Some(AirDropVisibility);
        }
        let path = super::router::quoted(&r.raw).map(|q| expand_home(&q)).or_else(|| r.raw.split_whitespace().find(|t| t.starts_with('/') || t.starts_with("~/")).map(expand_home));
        return Some(AirDrop(path));
    }
    if r.any_ph(&["screen sharing", "share my screen", "see my screen", "control my mac", "remote desktop", "view my screen", "screen share"]) {
        // The Screen Sharing app itself (open, quit) and what to do inside it
        // (virtual display, clipboard, files, accessibility, toolbar) aren't the
        // Sharing settings; "control my Mac with the keyboard" is Full Keyboard Access.
        let in_app = r.any(&["app", "open", "launch", "start", "end", "quit", "close"]) && !r.any(&["turn", "enable", "allow", "settings", "let"]);
        if in_app || r.ph("view options") || r.any(&["virtual", "clipboard", "file", "files", "transfer", "send", "accessibility", "voiceover", "zoom", "toolbar", "button", "display", "full", "keyboard"]) {
            return None;
        }
        return Some(ScreenSharing);
    }
    let lost = ["phone", "iphone", "ipad", "airpods", "watch", "device", "devices"];
    if r.any_ph(&["where's my", "where is my", "lost my", "locate my", "find my"]) && lost.iter().any(|w| r.has(w)) || r.ph("find my app") {
        return Some(FindMy);
    }
    // "copy between mac and ipad with mouse" (Universal Control), "copy files with
    // iPhone Mirroring", "copy movies to my iPad" (syncing): not the clipboard.
    if r.ph("universal clipboard") || r.has("handoff") || (r.any(&["copy", "paste", "copied", "pasting"]) && r.any(&["iphone", "ipad", "phone"]) && !r.any(&["mouse", "mirroring", "movies", "music", "files", "photos"])) {
        return Some(UniversalClipboard);
    }
    if r.has("sidecar") || (r.has("ipad") && r.any(&["second", "screen", "display", "monitor", "extend"])) {
        return Some(Sidecar);
    }
    None
}

// ---------- Slot helpers (pure) ----------

fn looks_domain(w: &str) -> bool {
    let w = w.trim_end_matches(['.', ',', '?', '!']);
    if w.parse::<Ipv4Addr>().is_ok() || !w.contains('.') || w.starts_with('.') || w.contains("..") {
        return false;
    }
    let tld = w.rsplit('.').next().unwrap_or("");
    tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic()) && w.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

/// A site or address named in the request: a domain, an IPv4 address or a URL.
fn host(r: &Req) -> Option<String> {
    if let Some(u) = url_in(&r.raw) {
        return site(&u);
    }
    r.w.iter().map(|w| w.trim_end_matches(['.', ',', '?', '!'])).find(|w| looks_domain(w) || w.parse::<Ipv4Addr>().is_ok()).map(str::to_string)
}

fn plain_name(w: &str) -> bool {
    !w.is_empty() && w.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') && !["the", "a", "my", "it", "this", "that", "is"].contains(&w)
}

/// "is amazon down" → "amazon".
fn word_after_is(r: &Req) -> Option<String> {
    let mut i = r.w.iter().position(|w| w == "is")? + 1;
    while r.w.get(i).is_some_and(|w| matches!(w.as_str(), "the" | "my" | "a")) {
        i += 1;
    }
    r.w.get(i).filter(|w| plain_name(w) || looks_domain(w)).cloned()
}

/// Normalizes a site name: strips scheme, path and "www.", adds ".com" to a bare word.
pub(super) fn site(text: &str) -> Option<String> {
    let mut t = text.trim().to_lowercase();
    for p in ["https://", "http://"] {
        if let Some(rest) = t.strip_prefix(p) {
            t = rest.to_string();
        }
    }
    t = t.split(['/', '?', '#']).next().unwrap_or("").trim_end_matches('.').to_string();
    if let Some(rest) = t.strip_prefix("www.") {
        t = rest.to_string();
    }
    if t.parse::<Ipv4Addr>().is_ok() {
        return Some(t);
    }
    if !t.contains('.') {
        if !plain_name(&t) {
            return None;
        }
        t.push_str(".com");
    }
    looks_domain(&t).then_some(t)
}

fn url_in(raw: &str) -> Option<String> {
    raw.split_whitespace()
        .map(|t| t.trim_matches(|c| c == '"' || c == '\'' || c == '“' || c == '”' || c == ',' || c == ')' || c == '('))
        .find(|t| t.starts_with("http://") || t.starts_with("https://"))
        .map(|t| t.trim_end_matches(['.', '?', '!']).to_string())
}

fn ipv4s(r: &Req) -> Vec<String> {
    r.w.iter().map(|w| w.trim_end_matches(['.', ','])).filter(|w| w.parse::<Ipv4Addr>().is_ok()).map(str::to_string).collect()
}

fn service_hint(r: &Req) -> Option<String> {
    if wifi_word(r) {
        Some("wifi".into())
    } else if r.any(&["ethernet", "wired", "lan", "cable"]) {
        Some("ethernet".into())
    } else if r.has("thunderbolt") {
        Some("thunderbolt".into())
    } else {
        None
    }
}

fn dns_provider(r: &Req) -> Option<&'static [&'static str]> {
    if r.has("cloudflare") {
        Some(&["1.1.1.1", "1.0.0.1"])
    } else if r.has("google") && r.has("dns") {
        Some(&["8.8.8.8", "8.8.4.4"])
    } else if r.has("quad9") {
        Some(&["9.9.9.9", "149.112.112.112"])
    } else if r.has("opendns") {
        Some(&["208.67.222.222", "208.67.220.220"])
    } else {
        None
    }
}

/// Proxy host and port: "proxy.company.com port 8080", "10.0.0.1:3128", "localhost 1080".
fn proxy_target(r: &Req) -> (Option<String>, Option<u16>) {
    let mut host_found = None;
    let mut port = r.after("port").and_then(|p| p.parse::<u16>().ok());
    for w in &r.w {
        let w = w.trim_end_matches(['.', ',']);
        let (h, p) = match w.rsplit_once(':') {
            Some((h, p)) if p.parse::<u16>().is_ok() => (h, p.parse::<u16>().ok()),
            _ => (w, None),
        };
        let h = h.trim_start_matches("http://").trim_start_matches("https://");
        if host_found.is_none() && (looks_domain(h) || h.parse::<Ipv4Addr>().is_ok() || h == "localhost") {
            host_found = Some(h.to_string());
            if p.is_some() {
                port = p;
            }
        }
    }
    if port.is_none() {
        port = r.w.iter().find_map(|w| w.parse::<u16>().ok().filter(|p| *p >= 80));
    }
    (host_found, port)
}

/// "user alice password s3cret" (case kept from the original text).
fn credentials(r: &Req) -> (Option<String>, Option<String>) {
    let words: Vec<&str> = r.raw.split_whitespace().collect();
    let pick = |keys: &[&str]| {
        words.iter().position(|w| keys.contains(&w.to_lowercase().trim_end_matches(':')))
            .and_then(|i| words.get(i + 1))
            .map(|w| w.trim_matches(|c| c == '"' || c == '\'' || c == ',').to_string())
            .filter(|w| !matches!(w.to_lowercase().as_str(), "and" | "is" | "my" | "the"))
    };
    (pick(&["user", "username", "login"]), pick(&["password", "pass", "pw"]))
}

fn vpn_name(r: &Req) -> Option<String> {
    let skip = ["connect", "to", "my", "the", "vpn", "turn", "on", "off", "start", "stop", "use", "disconnect", "from", "enable", "disable", "reconnect", "activate", "deactivate", "and", "a"];
    let words: Vec<&str> = r.w.iter().map(String::as_str).filter(|w| !skip.contains(w)).collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// Finds `phrase` in the original text (any case) and returns what follows it.
fn raw_after(raw: &str, phrases: &[&str]) -> Option<String> {
    let lower = raw.to_lowercase();
    let same = lower.len() == raw.len();
    for p in phrases {
        let mut from = 0;
        while let Some(i) = lower[from..].find(p).map(|i| i + from) {
            let before_ok = i == 0 || p.starts_with(' ') || !lower[..i].chars().last().is_some_and(char::is_alphanumeric);
            let end = i + p.len();
            let after_ok = p.ends_with(' ') || !lower[end..].chars().next().is_some_and(char::is_alphanumeric);
            if before_ok && after_ok {
                let rest = if same { &raw[end..] } else { &lower[end..] };
                let rest = rest.trim().trim_end_matches(['?', '!', '.']).trim();
                let rest = rest.strip_suffix(" please").unwrap_or(rest).trim();
                if !rest.is_empty() {
                    return Some(rest.to_string());
                }
            }
            from = end;
        }
    }
    None
}

fn raw_word(raw: &str, lower_word: &str) -> String {
    raw.split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '_'))
        .find(|w| w.to_lowercase() == lower_word)
        .unwrap_or(lower_word)
        .to_string()
}

fn first_word(text: &str) -> String {
    text.trim_matches(|c: char| c == '"' || c == '“' || c == '”').split_whitespace().next().unwrap_or("").trim_matches(|c: char| c == '"' || c == '“' || c == '”' || c == ',').to_string()
}

/// "connect to HomeWiFi password abc" → ("HomeWiFi", Some("abc")).
fn split_password(text: &str) -> (String, Option<String>) {
    let lower = text.to_lowercase();
    for key in [" with password ", " with the password ", " using password ", " password is ", " password: ", " password ", " pw ", " pass "] {
        if let Some(i) = lower.find(key) {
            let name = text[..i].to_string();
            let pass = text[i + key.len()..].trim().trim_matches(|c| c == '"' || c == '\'' || c == '“' || c == '”').to_string();
            return (name, (!pass.is_empty()).then_some(pass));
        }
    }
    (text.to_string(), None)
}

/// Strips quotes and filler around a network or drive name ("the hotel wifi" → "hotel").
fn clean_name(text: &str) -> String {
    let mut t = text.trim().trim_matches(|c| c == '"' || c == '\'' || c == '“' || c == '”').trim().to_string();
    loop {
        let lower = t.to_lowercase();
        let before = t.len();
        for p in ["the ", "my ", "a ", "network ", "wifi ", "wi-fi "] {
            if lower.starts_with(p) {
                t = t[p.len()..].trim().to_string();
                break;
            }
        }
        let lower = t.to_lowercase();
        for s in [" wifi network", " wi-fi network", " wifi", " wi-fi", " network", " wireless", " please", " now"] {
            if lower.ends_with(s) && t.len() > s.len() {
                t = t[..t.len() - s.len()].trim().to_string();
                break;
            }
        }
        if t.len() == before {
            break;
        }
    }
    t.trim_matches(|c| c == '"' || c == '\'' || c == '“' || c == '”').trim().to_string()
}

fn wifi_name_after(r: &Req, phrases: &[&str]) -> Option<String> {
    if let Some(q) = super::router::quoted(&r.raw) {
        return Some(q);
    }
    let name = clean_name(&raw_after(&r.raw, phrases)?);
    let generic = ["wifi", "wi-fi", "network", "this", "it", "this network", "current", "", "my", "home", "our"];
    let lower = name.to_lowercase();
    if generic.contains(&lower.as_str()) || lower.starts_with("this ") || lower.starts_with("current") {
        return None;
    }
    // "the hotel wifi" is kept; "home" alone usually means the current network.
    Some(name)
}

fn clean_app(text: &str) -> String {
    let t = text.trim().trim_matches(|c| c == '"' || c == '“' || c == '”').trim();
    let t = t.strip_prefix("the ").unwrap_or(t);
    let t = t.strip_suffix(" app").unwrap_or(t);
    t.trim().to_string()
}

fn share_target(raw: &str) -> Option<String> {
    for token in raw.split_whitespace() {
        let t = token.trim_matches(|c| c == '"' || c == '\'' || c == '“' || c == '”' || c == ',');
        let lower = t.to_lowercase();
        if ["smb://", "afp://", "nfs://", "cifs://"].iter().any(|p| lower.starts_with(p)) {
            return Some(t.to_string());
        }
        let host_part = t.split('/').next().unwrap_or("");
        if host_part.parse::<Ipv4Addr>().is_ok() || (looks_domain(host_part) && !lower.starts_with("http")) || host_part.to_lowercase().ends_with(".local") {
            return Some(format!("smb://{t}"));
        }
    }
    None
}

fn expand_home(t: &str) -> PathBuf {
    let t = t.trim_matches(|c| c == '"' || c == '\'' || c == '“' || c == '”' || c == ',');
    match t.strip_prefix("~/") {
        Some(rest) => files::home().join(rest),
        None => PathBuf::from(t),
    }
}

// =====================================================================
// Start / run / say_it
// =====================================================================

/// First step: run read-only and reversible actions; return Outcome::Confirm for
/// ⚠️ (deletes/changes data), 🌐 (internet) and 🔐 (admin) actions.
pub fn start(a: Action, ctx: &Context) -> Result<Outcome, String> {
    match preview(&a, ctx) {
        Some(text) => Ok(Outcome::Confirm { text, act: Act::Network(a) }),
        None => run(a, ctx),
    }
}

const ADMIN: &str = "macOS will ask for your Mac's password (the one you log in with).";
const NET: &str = "This uses the internet.";

fn preview(a: &Action, ctx: &Context) -> Option<String> {
    use Action::*;
    let svc = |hint: &Option<String>| service_name(hint.as_deref()).unwrap_or_else(|_| "your main connection".into());
    Some(match a {
        // Contacting another computer or a VPN uses the network: ask first.
        ConnectShare(Some(t)) => format!("Connect to {t}? Finder will contact that computer and may send it your user name. Only connect to computers you trust."),
        VpnConnect(n) => format!("Connect the VPN{}? Your internet traffic will go through it.", n.as_ref().map(|n| format!(" “{n}”")).unwrap_or_default()),
        WifiRestart => "Turn Wi-Fi off and back on? Your Mac disconnects for about 10 seconds, so calls and downloads will pause.".into(),
        WifiJoin { name, hidden, .. } => format!("Join the Wi-Fi network “{name}”{}? Your Mac will leave its current network. If the name or password is wrong, it may end up with no Wi-Fi; say “reset my wifi” or pick a network from the Wi-Fi menu.", if *hidden { " (hidden network)" } else { "" }),
        WifiPassword(_) => format!("Show the saved Wi-Fi password? {ADMIN} Nothing is changed."),
        WifiForget(name) => format!("Forget the Wi-Fi network “{name}”? Your Mac stops joining it automatically and the saved password is removed. This can't be undone: you'll need the password to join again. {ADMIN}"),
        WifiReport => format!("Collect a detailed Wi-Fi report with Apple's wdutil tool? {ADMIN} Nothing is changed."),
        WifiQr(_) => format!("Make a QR code your guest can scan to join Wi-Fi? It contains the Wi-Fi password, so only show it to people you trust. {ADMIN}"),
        Diagnose => "Check your connection step by step: Wi-Fi or cable, address from the router, the router itself, the internet, website names, login pages, proxy and VPN. The internet checks send a tiny test to 1.1.1.1 (Cloudflare) and captive.apple.com. Nothing is changed.".into(),
        RenewIp => format!("Ask the router for a new address? Your connection pauses for a few seconds. {ADMIN}"),
        CaptivePage => format!("Open captive.apple.com in your browser so the Wi-Fi login page can appear? {NET}"),
        SpeedTest => format!("Run Apple's speed test (networkQuality)? It takes about 20 seconds and downloads/uploads test data from Apple's servers. {NET}"),
        SiteUp(h) => format!("Check whether {h} is up: look up its address and request its home page. {NET}"),
        Ping(h) => format!("Send 4 small test messages (ping) to {h}?{}", if h == "router" || h == "gateway" { "" } else { " This uses the internet." }),
        TraceRoute(h) => format!("Trace the path from your Mac to {h} (traceroute)? Takes up to a minute. {NET}"),
        PacketLoss => format!("Test your connection for 30 seconds: one ping per second to your router and to 1.1.1.1, to find dropouts. {NET}"),
        ServiceFirst(s) => format!("Make {} the first choice for internet, ahead of the other connections? {ADMIN} “undo” restores the old order.", svc(&Some(s.clone()))),
        ServiceEnable { service, on } => format!("Turn {} {}? {ADMIN} “undo” reverses it.", svc(&Some(service.clone())), if *on { "on" } else { "off" }),
        StaticIp { ip, service } => format!("Give {} the fixed address {ip}? If the address is wrong or already used, this connection stops working until you say “go back to automatic ip”. {ADMIN}", svc(service)),
        AutoIp(service) => format!("Set {} back to an automatic address from the router (DHCP)? {ADMIN}", svc(service)),
        Ipv6 { on, service } => format!("Turn IPv6 {} for {}? {ADMIN}", if *on { "on (automatic)" } else { "off" }, svc(service)),
        ProxySet { host, port, user, .. } => format!("Send web traffic through the proxy {}{}{}? This affects browsers and most apps. {ADMIN} “undo” restores your current proxy settings.", host.clone().unwrap_or_else(|| "you use now".into()), port.map(|p| format!(" port {p}")).unwrap_or_default(), if user.is_some() { " with your login" } else { "" }),
        ProxySocks { host, port } => format!("Use the SOCKS proxy {host} port {port}? {ADMIN}"),
        ProxyPac(Some(u)) => format!("Use the proxy script (PAC) at {u}? {ADMIN}"),
        ProxyPac(None) => return None,
        ProxyAutoDiscover(on) => format!("Turn {} automatic proxy discovery? {ADMIN}", if *on { "on" } else { "off" }),
        ProxyBypass(d) => format!("Don't use the proxy for: {}? {ADMIN}", d.join(", ")),
        ProxyOff => format!("Turn off every proxy setting (web, secure web, SOCKS, script and auto-discovery) for {}? The current settings are saved, so “undo” puts them back. {ADMIN}", svc(&None)),
        ProxyDev => "Make Terminal tools (npm, git, curl, pip) use the same proxy as macOS? OSBox adds HTTP_PROXY/HTTPS_PROXY lines to ~/.zprofile (backup kept) and sets git's http.proxy. “undo” reverses both.".into(),
        ProxyTest => format!("Test your proxy: fetch a small Apple test page through the proxy and directly, and compare. {NET}"),
        FlushDns => format!("Clear your Mac's memory of website addresses (DNS cache)? Harmless; it fixes many “site won't load” problems. {ADMIN}"),
        DnsSet(s) => format!("Use the DNS servers {} for {}? {ADMIN} “undo” restores the current ones.", s.join(", "), svc(&None)),
        DnsReset => format!("Go back to the DNS servers your router provides for {}? {ADMIN} “undo” restores the current ones.", svc(&None)),
        Lookup(h) => format!("Look up the address of {h}? {NET}"),
        DnsProblem => format!("Test whether website names are the problem: reach 1.1.1.1 by number, then look up a few names. {NET}"),
        Block(s) => format!("Block {s} (and www.{s}) on this Mac by adding it to /etc/hosts? Apps on this Mac won't reach it until you say “unblock {s}”. A backup is kept, so “undo” works too. {ADMIN}"),
        Unblock(s) => format!("Remove {s} from the blocked sites in /etc/hosts? A backup is kept. {ADMIN}"),
        SearchDomains(d) if !d.is_empty() => format!("Use the search domains {} for {}? {ADMIN}", d.join(", "), svc(&None)),
        LocSwitch(n) => format!("Switch to the network setup “{n}”? Your connection may pause briefly. “undo” switches back."),
        LocCreate(n) => format!("Create a new network setup called “{n}” (with no proxy, using all your connections)? It isn't switched on until you say “switch to {n} network settings”. {ADMIN}"),
        FirewallSet(on) => format!("Turn the firewall {}? {ADMIN}", if *on { "on" } else { "off" }),
        Stealth(on) => format!("Turn stealth mode {}? {}{ADMIN}", if *on { "on" } else { "off" }, if *on { "Your Mac will stop answering pings and probes from other devices. " } else { "" }),
        BlockIncoming(app) => format!("Block incoming network connections to {app}? It can still connect out. {ADMIN}"),
        RemoteLogin(on) => format!("Turn Remote Login (SSH) {}? {ADMIN}", if *on { "on: people with an account on this Mac can log in to it over the network" } else { "off" }),
        PublicWifiSafe => format!("Make this Mac safer on public Wi-Fi: turn on the firewall and stealth mode, then check what you're sharing and whether a VPN is on. {ADMIN} “undo” restores the firewall settings."),
        RenameMac(Some(n)) => format!("Rename this Mac to “{n}”? Other devices will see the new name on the network and in AirDrop. {ADMIN}"),
        ShareFolder(p) => {
            let path = files::resolve(p, ctx).map(|(p, _)| files::pretty(&p)).unwrap_or_else(|_| "this folder".into());
            format!("Share {path} with other computers on your network (File Sharing must be on)? {ADMIN}")
        }
        DisconnectDrive(_) => "Disconnect the network drive? Close any files open from it first.".into(),
        _ => return None,
    })
}

/// Runs the action (after Apply when start asked for confirmation).
pub fn run(a: Action, ctx: &Context) -> Result<Outcome, String> {
    use Action::*;
    match a {
        WifiRestart => wifi_restart(),
        WifiNetwork => wifi_network(),
        WifiJoin { name, password, hidden } => wifi_join(&name, password.as_deref(), hidden),
        WifiPassword(name) => wifi_password(name),
        WifiSignal => wifi_signal(),
        WifiSaved => wifi_saved(),
        WifiScan => wifi_scan(),
        WifiForget(name) => wifi_forget(&name),
        WifiPrefer(name) => wifi_prefer(&name),
        WifiBand => wifi_band(),
        WifiLinkSpeed => wifi_link_speed(),
        WifiSecurity => wifi_security(),
        WifiReport => wifi_report(),
        WifiDiagnostics => open_app_path("/System/Library/CoreServices/Applications/Wireless Diagnostics.app", "Opened Wireless Diagnostics. Click Continue to start; when it finishes it saves a report to the Desktop (or /var/tmp) that you can send to IT."),
        WifiAutoJoin => guide("com.apple.wifi-settings-extension", "Wi-Fi", "Click Details… next to the network, then turn “Automatically join this network” on or off and click OK."),
        WifiPrivateAddress => guide("com.apple.wifi-settings-extension", "Wi-Fi", "Click Details… next to the network, set “Private Wi-Fi address” to Off (or Fixed/Rotating), then click OK."),
        WifiLowData => guide("com.apple.wifi-settings-extension", "Wi-Fi", "Click Details… next to the network, turn on “Low Data Mode” and click OK."),
        WifiQr(name) => wifi_qr(name),
        Diagnose => diagnose(),
        RenewIp => renew_ip(),
        CaptivePage => {
            mac::cmd("/usr/bin/open", &["http://captive.apple.com"])?;
            done("Opened captive.apple.com in your browser. If the Wi-Fi needs a login, its page should appear now: accept the terms or sign in. If you just see “Success”, this Wi-Fi doesn't need a login.", "open http://captive.apple.com")
        }
        SpeedTest => speed_test(),
        SiteUp(h) => site_up(&h),
        Ping(h) => ping_site(&h),
        TraceRoute(h) => trace_route(&h),
        PacketLoss => packet_loss(),
        RouterIp => router_ip(),
        RouterPage => router_page(),
        CableStatus => cable_status(),
        MacAddress => mac_address(),
        Adapters => adapters(),
        EthernetSpeed => ethernet_speed(),
        AdapterCheck => adapter_check(),
        ServiceFirst(s) => service_first(&s),
        ServiceEnable { service, on } => service_enable(&service, on),
        StaticIp { ip, service } => static_ip(&ip, service.as_deref()),
        AutoIp(service) => auto_ip(service.as_deref()),
        Ipv6 { on, service } => ipv6(on, service.as_deref()),
        ProxyStatus => proxy_status(),
        ProxyDetails => proxy_details(),
        ProxySet { host, port, user, password } => proxy_set(host, port, user, password),
        ProxySocks { host, port } => proxy_socks(&host, port),
        ProxyPac(url) => proxy_pac(url),
        ProxyAutoDiscover(on) => proxy_auto_discover(on),
        ProxyBypass(d) => proxy_bypass(&d),
        ProxyOff => proxy_off(),
        ProxyWho => proxy_who(),
        ProxyDev => proxy_dev(),
        ProxyTest => proxy_test(),
        ProxyPerLocation => proxy_per_location(),
        FlushDns => flush_dns(),
        DnsShow => dns_show(),
        DnsSet(s) => dns_set(&s),
        DnsReset => dns_set(&[]),
        Lookup(h) => lookup(&h),
        DnsProblem => dns_problem(),
        HostsShow => hosts_show(),
        Block(s) => block_site(&s),
        Unblock(s) => unblock_site(&s),
        SearchDomains(d) => search_domains(&d),
        EncryptedDns => guide("com.apple.Profiles-Settings.extension", "General › Device Management", "Encrypted (private) DNS on a Mac comes as a profile: download it from your DNS provider (for example Cloudflare, NextDNS or Quad9), then double-click it here and click Install."),
        VpnList => vpn_list(),
        VpnConnect(n) => vpn_connect(n.as_deref(), true),
        VpnDisconnect(n) => vpn_connect(n.as_deref(), false),
        VpnStatus => vpn_status(),
        VpnTrouble => vpn_trouble(),
        VpnApp(v) => vpn_app(&v),
        VpnAdd => guide("com.apple.NetworkExtensionSettingsUI.NESettingsUIExtension", "VPN", "Click “Add VPN Configuration” and enter the details from your IT team; if they gave you a profile file or an app (Cisco, GlobalProtect, FortiClient…), install that instead."),
        LocList => loc_list(),
        LocCurrent => loc_current(),
        LocSwitch(n) => loc_switch(&n),
        LocCreate(n) => loc_create(&n),
        LocAuto => done("OSBox can't switch network setups automatically yet: macOS only tells apps the Wi-Fi name when they have Location permission, and a background watcher isn't built. For now, say “switch to Office network settings” when you arrive, and “switch to Automatic network settings” when you leave.", "Not available: needs a background helper."),
        NetApps => net_apps(true),
        DataPerApp => net_apps(false),
        FirewallStatus => firewall_status(),
        FirewallSet(on) => firewall_set(on),
        Stealth(on) => stealth_set(on),
        AllowedApps => allowed_apps(),
        BlockIncoming(app) => block_incoming(&app),
        Connections => connections(),
        Listening => listening(),
        LanDevices => lan_devices(),
        SharingStatus => sharing_status(),
        RemoteLogin(on) => remote_login(on),
        Profiles => profiles(),
        PublicWifiSafe => public_wifi_safe(),
        PrivateRelay => guide("com.apple.systempreferences.AppleIDSettings", "Apple Account", "Click iCloud, then Private Relay, to see whether it's on and turn it on or off (it needs iCloud+)."),
        ConnectShare(t) => connect_share(t),
        NetDrives => net_drives(),
        DisconnectDrive(n) => disconnect_drive(n.as_deref()),
        FindServices => find_services(),
        ComputerName => computer_name(),
        RenameMac(n) => rename_mac(n),
        ReconnectAtLogin => guide("com.apple.LoginItems-Settings.extension", "General › Login Items", "Connect to the drive first, then click + under “Open at Login” and choose the drive (it's under Locations in the sidebar); it will reconnect each time you log in."),
        ShareFolder(p) => share_folder(&p, ctx),
        InternetSharing => guide("com.apple.Sharing-Settings.extension", "General › Sharing", "Click the ⓘ next to Internet Sharing, choose the connection to share (for example Ethernet) and the device to share to (Wi-Fi), then turn it on."),
        Hotspot => guide("com.apple.wifi-settings-extension", "Wi-Fi", "Your iPhone appears under “Personal Hotspot” in this list (or in the Wi-Fi menu in the menu bar) when it's nearby, unlocked and signed in to the same Apple Account: click it to connect."),
        BluetoothStatus => bluetooth_status(),
        BluetoothSet(on) => bluetooth_set(on),
        BluetoothDevices => bluetooth_devices(),
        BluetoothBattery(n) => bluetooth_battery(n.as_deref()),
        BluetoothRepair => guide("com.apple.BluetoothSettings", "Bluetooth", "Click ⓘ next to the device and choose “Forget This Device”, then put the device in pairing mode (for AirPods: hold the case button until the light flashes white) and click Connect when it appears."),
        AirDrop(path) => airdrop(path),
        AirDropVisibility => airdrop_visibility(),
        ScreenSharing => guide("com.apple.Sharing-Settings.extension", "General › Sharing", "Turn on Screen Sharing; the other person connects with the address shown under its ⓘ. For help from someone far away, use FaceTime's or Messages' screen sharing instead."),
        FindMy => open_app_path("/System/Applications/FindMy.app", "Opened Find My. Click Devices to see your iPhone, iPad and AirPods on the map, and play a sound on a device to find it nearby."),
        UniversalClipboard => universal_clipboard(),
        Sidecar => guide("com.apple.Displays-Settings.extension", "Displays", "Click the + button (Add Display) and choose your iPad under “Mirror or extend to”; both devices must use the same Apple Account with Bluetooth, Wi-Fi and Handoff on."),
    }
}

/// The phrase to type for this action, used to answer "how do I …".
pub fn say_it(a: &Action) -> Option<String> {
    use Action::*;
    Some(match a {
        WifiRestart => "reset my wifi".into(),
        WifiNetwork => "what wifi am I on".into(),
        WifiJoin { name, hidden: false, .. } => format!("connect to {name} password <the password>"),
        WifiJoin { name, hidden: true, .. } => format!("connect to hidden network {name} password <the password>"),
        WifiPassword(_) => "what's my wifi password".into(),
        WifiSignal => "is my wifi signal weak".into(),
        WifiSaved => "which wifi networks are saved".into(),
        WifiScan => "what wifi networks are around".into(),
        WifiForget(n) => format!("forget the {n} wifi"),
        WifiQr(_) => "let my guest scan the wifi".into(),
        Diagnose => "my internet isn't working".into(),
        RenewIp => "get a new ip".into(),
        SpeedTest => "how fast is my internet".into(),
        RouterIp => "what's my router's ip".into(),
        RouterPage => "open my router settings".into(),
        MacAddress => "what's my mac address".into(),
        ServiceFirst(_) => "use ethernet instead of wifi".into(),
        StaticIp { ip, .. } => format!("set a fixed ip {ip}"),
        AutoIp(_) => "go back to automatic ip".into(),
        ProxyStatus => "is a proxy on".into(),
        ProxyOff => "turn off the proxy".into(),
        ProxySet { .. } => "use proxy proxy.company.com port 8080".into(),
        FlushDns => "flush dns".into(),
        DnsShow => "what dns am I using".into(),
        DnsSet(_) => "use cloudflare dns".into(),
        DnsReset => "reset dns to default".into(),
        Block(s) => format!("block {s}"),
        Unblock(s) => format!("unblock {s}"),
        VpnConnect(n) => format!("connect {} vpn", n.clone().unwrap_or_else(|| "work".into())),
        VpnDisconnect(_) => "turn off vpn".into(),
        LocSwitch(n) => format!("switch to {n} network settings"),
        FirewallSet(on) => format!("turn {} firewall", if *on { "on" } else { "off" }),
        Stealth(true) => "hide my Mac on public wifi".into(),
        RemoteLogin(on) => format!("turn {} remote login", if *on { "on" } else { "off" }),
        PublicWifiSafe => "I'm on public wifi, make me safe".into(),
        ConnectShare(_) => "connect to my NAS".into(),
        RenameMac(_) => "rename my Mac to <new name>".into(),
        BluetoothSet(on) => format!("turn bluetooth {}", if *on { "on" } else { "off" }),
        BluetoothDevices => "what's connected by bluetooth".into(),
        BluetoothBattery(_) => "how much battery do my AirPods have".into(),
        AirDrop(_) => "AirDrop this to my iPhone".into(),
        _ => return None,
    })
}

// =====================================================================
// Shared helpers
// =====================================================================

struct RunOut {
    ok: bool,
    stdout: String,
    stderr: String,
}

/// Runs a fixed program (absolute path) with a custom time limit and keeps the
/// output even when the exit code is not 0 (ping, curl).
fn exec(program: &str, args: &[&str], secs: u64) -> Result<RunOut, String> {
    let out = crate::process::run(Command::new(program).args(args).env("PATH", PATH_ENV), Duration::from_secs(secs), 1 << 20)?;
    Ok(RunOut { ok: out.code == Some(0), stdout: out.stdout.trim().to_string(), stderr: out.stderr.trim().to_string() })
}

fn exec_ok(program: &str, args: &[&str], secs: u64) -> Result<String, String> {
    let out = exec(program, args, secs)?;
    if out.ok {
        Ok(out.stdout)
    } else {
        Err(if out.stderr.is_empty() { out.stdout } else { out.stderr })
    }
}

fn applescript_string(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Runs commands as administrator through the native macOS password prompt.
/// Each step is [program, args…]; every value is shell-quoted. Allows 5 minutes
/// for the person to type their password.
fn admin(steps: &[Vec<String>], why: &str) -> Result<String, String> {
    let line = shell_line(steps);
    let script = format!(
        "do shell script \"{}\" with administrator privileges with prompt \"{}\" without altering line endings",
        applescript_string(&line),
        applescript_string(why)
    );
    exec_ok("/usr/bin/osascript", &["-e", &script], 300).map_err(|e| admin_error(mac::osa_error(e, "System Events")))
}

fn admin_error(e: String) -> String {
    if e.contains("Stopped the process group") {
        "The password prompt timed out. Nothing changed. Ask again when you're ready.".into()
    } else {
        e
    }
}

fn shell_line(steps: &[Vec<String>]) -> String {
    steps
        .iter()
        .map(|s| s.iter().map(|a| crate::native::quote(a)).collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join(" && ")
}

fn argv(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| s.to_string()).collect()
}

fn ns(parts: &[&str]) -> Vec<String> {
    let mut v = vec![NETWORKSETUP.to_string()];
    v.extend(parts.iter().map(|s| s.to_string()));
    v
}

fn undo_value(steps: &[Vec<String>], admin: bool, message: &str) -> Value {
    let borrowed: Vec<Vec<&str>> = steps.iter().map(|s| s.iter().map(String::as_str).collect()).collect();
    let slices: Vec<&[&str]> = borrowed.iter().map(Vec::as_slice).collect();
    super::undo_steps(&slices, admin, message)
}

/// Runs admin steps, then journals them with the steps that reverse them.
fn admin_change(steps: Vec<Vec<String>>, why: &str, text: &str, undo: Vec<Vec<String>>, undo_message: &str) -> Result<(), String> {
    admin(&steps, why)?;
    let record = if undo.is_empty() { Value::Null } else { undo_value(&undo, true, undo_message) };
    journal::record("network", text, record)
}

fn guide(pane: &str, label: &str, sentence: &str) -> Result<Outcome, String> {
    mac::open_settings(pane, label)?;
    done(format!("Opened System Settings › {label}. {sentence}"), format!("open x-apple.systempreferences:{pane}"))
}

fn open_app_path(path: &str, text: &str) -> Result<Outcome, String> {
    if !Path::new(path).exists() {
        return Err(format!("This Mac doesn't have {}.", Path::new(path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()));
    }
    mac::open_path(Path::new(path), true)?;
    done(text, format!("open -a {path}"))
}

fn networksetup(args: &[&str]) -> Result<String, String> {
    mac::cmd(NETWORKSETUP, args)
}

// ---------- Interfaces, services and routes ----------

struct Port {
    name: String,
    device: String,
    mac: String,
}

fn ports() -> Vec<Port> {
    let text = networksetup(&["-listallhardwareports"]).unwrap_or_default();
    parse_ports(&text)
}

fn parse_ports(text: &str) -> Vec<Port> {
    let mut out = Vec::new();
    let (mut name, mut device) = (None, None);
    for line in text.lines() {
        if let Some(n) = line.strip_prefix("Hardware Port: ") {
            name = Some(n.trim().to_string());
        } else if let Some(d) = line.strip_prefix("Device: ") {
            device = Some(d.trim().to_string());
        } else if let Some(m) = line.strip_prefix("Ethernet Address: ") {
            if let (Some(n), Some(d)) = (name.take(), device.take()) {
                out.push(Port { name: n, device: d, mac: m.trim().to_string() });
            }
        }
    }
    out
}

fn is_ethernet_port(name: &str) -> bool {
    let n = name.to_lowercase();
    (n.contains("ethernet") || n.contains("lan") || n.contains("10/100") || n.contains("gigabit")) && !n.contains("bridge")
}

fn wifi_device() -> Result<String, String> {
    mac::hardware_ports()
        .into_iter()
        .find(|(n, _)| n == "Wi-Fi" || n == "AirPort")
        .map(|(_, d)| d)
        .ok_or_else(|| "This Mac has no Wi-Fi hardware.".into())
}

fn wifi_power() -> Option<bool> {
    let device = wifi_device().ok()?;
    networksetup(&["-getairportpower", &device]).ok().map(|t| t.trim_end().ends_with("On"))
}

/// (gateway, interface) of the default route.
fn default_route() -> (Option<String>, Option<String>) {
    let text = mac::cmd("/sbin/route", &["-n", "get", "default"]).unwrap_or_default();
    parse_route(&text)
}

fn parse_route(text: &str) -> (Option<String>, Option<String>) {
    let field = |k: &str| text.lines().find_map(|l| l.trim().strip_prefix(k)).map(|v| v.trim().to_string());
    (field("gateway:"), field("interface:"))
}

/// Network services in priority order: (name, device, enabled).
fn services() -> Vec<(String, Option<String>, bool)> {
    let text = networksetup(&["-listnetworkserviceorder"]).unwrap_or_default();
    parse_service_order(&text)
}

fn parse_service_order(text: &str) -> Vec<(String, Option<String>, bool)> {
    let mut out: Vec<(String, Option<String>, bool)> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("(Hardware Port:") {
            if let Some(last) = out.last_mut() {
                last.1 = rest.split("Device:").nth(1).map(|d| d.trim().trim_end_matches(')').trim().to_string()).filter(|d| !d.is_empty());
            }
        } else if line.starts_with('(') {
            if let Some((tag, name)) = line.split_once(") ") {
                out.push((name.trim().to_string(), None, tag != "(*"));
            }
        }
    }
    out
}

/// Picks the network service for a hint ("wifi", "ethernet", "thunderbolt"),
/// else the one carrying the internet, else Wi-Fi.
fn service_name(hint: Option<&str>) -> Result<String, String> {
    let list = services();
    if list.is_empty() {
        return Err("Couldn't read this Mac's network connections.".into());
    }
    let find = |pred: &dyn Fn(&str) -> bool| list.iter().find(|(n, _, _)| pred(&n.to_lowercase())).map(|(n, _, _)| n.clone());
    match hint {
        Some("wifi") => find(&|n| n.contains("wi-fi") || n.contains("airport")).ok_or_else(|| "This Mac has no Wi-Fi connection.".into()),
        Some("ethernet") => find(&|n| (n.contains("ethernet") || n.contains("lan") || n.contains("10/100")) && !n.contains("bridge"))
            .ok_or_else(|| "I don't see an Ethernet connection on this Mac. If you use a USB or Thunderbolt adapter, plug it in and ask again.".into()),
        Some("thunderbolt") => find(&|n| n.contains("thunderbolt")).ok_or_else(|| "This Mac has no Thunderbolt network connection.".into()),
        _ => {
            let (_, iface) = default_route();
            if let Some(iface) = iface {
                if let Some((n, _, _)) = list.iter().find(|(_, d, _)| d.as_deref() == Some(iface.as_str())) {
                    return Ok(n.clone());
                }
            }
            find(&|n| n.contains("wi-fi")).or_else(|| list.first().map(|s| s.0.clone())).ok_or_else(|| "No network connection found.".into())
        }
    }
}

fn ifconfig(device: &str) -> String {
    mac::cmd("/sbin/ifconfig", &[device]).unwrap_or_default()
}

/// (cable connected, media description) from ifconfig output.
fn link_state(text: &str) -> (bool, Option<String>) {
    let active = text.lines().any(|l| l.trim() == "status: active");
    let media = text.lines().find_map(|l| l.trim().strip_prefix("media: ")).map(str::to_string);
    (active, media)
}

/// "autoselect (1000baseT <full-duplex>)" → Some(1000) Mbit/s.
fn media_speed(media: &str) -> Option<u32> {
    let inside = media.split('(').nth(1)?.to_lowercase();
    let token = inside.split_whitespace().next()?;
    let number = token.split("base").next()?;
    if let Some(g) = number.strip_suffix('g') {
        return g.parse::<f32>().ok().map(|g| (g * 1000.0) as u32);
    }
    number.parse().ok()
}

fn ping_once(target: &str) -> bool {
    exec("/sbin/ping", &["-c", "1", "-t", "2", target], 5).map(|o| o.ok).unwrap_or(false)
}

/// (sent, received, loss %, avg ms, stddev ms) from ping output.
fn parse_ping(text: &str) -> (u32, u32, f32, Option<f32>, Option<f32>) {
    let mut sent = 0;
    let mut received = 0;
    let mut loss = 100.0;
    let mut avg = None;
    let mut dev = None;
    for line in text.lines() {
        if line.contains("packets transmitted") {
            let nums: Vec<f32> = line.split(|c: char| !c.is_ascii_digit() && c != '.').filter_map(|t| t.parse().ok()).collect();
            if nums.len() >= 3 {
                sent = nums[0] as u32;
                received = nums[1] as u32;
                loss = nums[2];
            }
        }
        if let Some(stats) = line.split(" = ").nth(1).filter(|_| line.contains("round-trip") || line.contains("rtt")) {
            let v: Vec<f32> = stats.trim_end_matches(" ms").split('/').filter_map(|t| t.trim().parse().ok()).collect();
            avg = v.get(1).copied();
            dev = v.get(3).copied();
        }
    }
    (sent, received, loss, avg, dev)
}

// ---------- Wi-Fi (CoreWLAN through JXA) ----------

const WLAN_JS: &str = r#"ObjC.import("CoreWLAN");
var i=$.CWWiFiClient.sharedWiFiClient.interface;
if(!i||i.isNil()){JSON.stringify({none:true})}else{
var c=i.wlanChannel;var s=i.ssid;
JSON.stringify({power:!!i.powerOn,ssid:(s.isNil()?null:s.js),rssi:Number(i.rssiValue),noise:Number(i.noiseMeasurement),rate:Number(i.transmitRate),channel:(c.isNil()?0:Number(c.channelNumber)),band:(c.isNil()?0:Number(c.channelBand)),width:(c.isNil()?0:Number(c.channelWidth)),security:Number(i.security),phy:Number(i.activePHYMode),device:i.interfaceName.js})}"#;

const SCAN_JS: &str = r#"ObjC.import("CoreWLAN");
var i=$.CWWiFiClient.sharedWiFiClient.interface;
var set=i.scanForNetworksWithNameError($(),null);
if(set.isNil()){"[]"}else{JSON.stringify(set.allObjects.js.map(function(n){var s=n.ssid;var c=n.wlanChannel;
return {ssid:(s.isNil()?null:s.js),rssi:Number(n.rssiValue),band:(c.isNil()?0:Number(c.channelBand)),open:!!n.supportsSecurity(0)}}))}"#;

/// What macOS shows instead of a real hardware address to apps without Local Network access.
const REDACTED_MAC: &str = "02:00:00:00:00:00";
const LOCAL_NETWORK_HINT: &str = "macOS hid the local network details from OSBox. To allow it: System Settings › Privacy & Security › Local Network, turn on OSBox (or the app you run OSBox from). Then ask again.";

const LOCATION_HINT: &str = "macOS hides Wi-Fi network names from apps without Location permission. To allow it: System Settings › Privacy & Security › Location Services, turn on OSBox (or the app you run OSBox from). Then ask again.";

#[derive(Debug, Default)]
struct Wlan {
    power: bool,
    ssid: Option<String>,
    rssi: i32,
    noise: i32,
    rate: f64,
    channel: i64,
    band: i64,
    width: i64,
    security: i64,
    phy: i64,
}

fn wlan() -> Result<Wlan, String> {
    let text = mac::jxa(WLAN_JS).map_err(|e| format!("Couldn't read the Wi-Fi details ({e})."))?;
    parse_wlan(&text)
}

fn parse_wlan(text: &str) -> Result<Wlan, String> {
    let v: Value = serde_json::from_str(text).map_err(|_| "Unexpected Wi-Fi details from macOS.".to_string())?;
    if v["none"] == true {
        return Err("This Mac has no Wi-Fi hardware.".into());
    }
    Ok(Wlan {
        power: v["power"].as_bool().unwrap_or(false),
        ssid: v["ssid"].as_str().map(str::to_string),
        rssi: v["rssi"].as_i64().unwrap_or(0) as i32,
        noise: v["noise"].as_i64().unwrap_or(0) as i32,
        rate: v["rate"].as_f64().unwrap_or(0.0),
        channel: v["channel"].as_i64().unwrap_or(0),
        band: v["band"].as_i64().unwrap_or(0),
        width: v["width"].as_i64().unwrap_or(0),
        security: v["security"].as_i64().unwrap_or(-1),
        phy: v["phy"].as_i64().unwrap_or(0),
    })
}

/// Wi-Fi must be on and joined; returns the details or a plain explanation.
fn wlan_connected() -> Result<Wlan, String> {
    let w = wlan()?;
    if !w.power {
        return Err("Wi-Fi is off. Say “turn wifi on” first.".into());
    }
    if w.rssi == 0 && w.channel == 0 {
        return Err("Wi-Fi is on but not connected to a network. Pick one from the Wi-Fi menu, or say “what wifi networks are around”.".into());
    }
    Ok(w)
}

fn band_name(band: i64) -> &'static str {
    match band {
        1 => "2.4 GHz",
        2 => "5 GHz",
        3 => "6 GHz",
        _ => "an unknown band",
    }
}

fn width_mhz(width: i64) -> u32 {
    match width {
        1 => 20,
        2 => 40,
        3 => 80,
        4 => 160,
        5 => 320,
        _ => 0,
    }
}

fn phy_name(phy: i64) -> &'static str {
    match phy {
        1 => "802.11a",
        2 => "802.11b",
        3 => "802.11g",
        4 => "Wi-Fi 4 (802.11n)",
        5 => "Wi-Fi 5 (802.11ac)",
        6 => "Wi-Fi 6 (802.11ax)",
        7 => "Wi-Fi 7 (802.11be)",
        _ => "unknown Wi-Fi standard",
    }
}

/// (name, verdict) for CoreWLAN's CWSecurity values.
fn security_name(code: i64) -> (&'static str, &'static str) {
    match code {
        0 => ("open (no password)", "Not safe for private things: anyone nearby can see unencrypted traffic. Websites with https (the lock icon) are still protected; use a VPN for extra safety."),
        1 | 6 => ("WEP", "Unsafe: WEP can be cracked in minutes. Treat it like an open network and ask the owner to switch to WPA2 or WPA3."),
        2 | 3 | 7 | 8 => ("WPA", "Weak: the original WPA is outdated. Fine for browsing https sites, but the network owner should switch to WPA2 or WPA3."),
        4 | 5 => ("WPA2 Personal", "Safe: WPA2 encrypts your traffic. On a shared password network (café, hotel) other guests can still be on it with you, so keep the firewall on."),
        9 | 10 => ("WPA2 Enterprise", "Safe: enterprise Wi-Fi gives each person their own login."),
        11 | 13 => ("WPA3 Personal", "Very safe: WPA3 is the newest Wi-Fi security."),
        12 => ("WPA3 Enterprise", "Very safe: WPA3 Enterprise is the strongest Wi-Fi security."),
        14 | 15 => ("Enhanced Open (OWE)", "Encrypted, but anyone can join: better than an open network, but use https sites and keep the firewall on."),
        _ => ("unknown", "macOS didn't say which security this network uses."),
    }
}

/// "good / fair / poor" from signal (RSSI) and noise in dBm.
fn signal_verdict(rssi: i32, noise: i32) -> (&'static str, String) {
    let snr = rssi - noise;
    let quality = if rssi >= -60 && snr >= 25 {
        "good"
    } else if rssi >= -70 && snr >= 15 {
        "fair"
    } else {
        "poor"
    };
    let advice = match quality {
        "good" => "The signal is strong, so slowness (if any) is more likely the router or the internet provider. Say “how fast is my internet” to test.".to_string(),
        "fair" => "Usable, but walls and distance are reducing it. Moving closer to the router, or away from microwaves and thick walls, will help.".to_string(),
        _ => "The signal is weak. Move closer to the router, remove obstacles, or add a mesh/extender. Calls and video will suffer at this level.".to_string(),
    };
    (quality, advice)
}

fn wifi_restart() -> Result<Outcome, String> {
    let device = wifi_device()?;
    mac::wifi_set_quiet(false)?;
    thread::sleep(Duration::from_secs(2));
    mac::wifi_set_quiet(true)?;
    let mut address = None;
    for _ in 0..30 {
        thread::sleep(Duration::from_millis(500));
        address = mac::cmd("/usr/sbin/ipconfig", &["getifaddr", &device]).ok().filter(|a| !a.is_empty());
        if address.is_some() {
            break;
        }
    }
    journal::record("network", "Restarted Wi-Fi (off and on)", Value::Null)?;
    done(
        match address {
            Some(ip) if ip.starts_with("169.254.") => format!("Restarted Wi-Fi. It reconnected but the router didn't give an address ({ip}). Say “get a new ip” or restart the router."),
            Some(ip) => format!("Restarted Wi-Fi. It's back on and connected (address {ip})."),
            None => "Restarted Wi-Fi. It's on but hasn't rejoined a network yet. Give it a few more seconds, or pick your network from the Wi-Fi menu.".into(),
        },
        format!("networksetup -setairportpower {device} off/on; ipconfig getifaddr {device}"),
    )
}

fn current_ssid() -> Option<String> {
    wlan().ok().and_then(|w| w.ssid).or_else(|| {
        let device = wifi_device().ok()?;
        let summary = mac::cmd("/usr/sbin/ipconfig", &["getsummary", &device]).ok()?;
        summary.lines().find_map(|l| l.trim().strip_prefix("SSID : ")).map(str::to_string).filter(|s| s != "<redacted>")
    })
}

fn wifi_network() -> Result<Outcome, String> {
    let w = wlan_connected()?;
    let band = band_name(w.band);
    match current_ssid() {
        Some(name) => done(format!("You're on the Wi-Fi network “{name}” ({band}, channel {}).", w.channel), "CoreWLAN interface ssid"),
        None => done(format!("You're connected to Wi-Fi ({band}, channel {}), but {LOCATION_HINT}", w.channel), "CoreWLAN ssid is nil (no Location permission)"),
    }
}

fn wifi_join(name: &str, password: Option<&str>, hidden: bool) -> Result<Outcome, String> {
    let device = wifi_device()?;
    if wifi_power() == Some(false) {
        mac::wifi_set_quiet(true)?;
    }
    let previous = current_ssid();
    let mut args = vec!["-setairportnetwork", device.as_str(), name];
    if let Some(p) = password {
        args.push(p);
    }
    let out = exec(NETWORKSETUP, &args, 40)?;
    let message = format!("{} {}", out.stdout, out.stderr);
    if !out.ok || message.contains("Could not find") || message.contains("Failed") || message.contains("Error") {
        return Err(if message.contains("Could not find") {
            format!("I couldn't find a Wi-Fi network called “{name}”. Check the exact name (capital letters matter){}; say “what wifi networks are around” to see nearby names.", if hidden { "" } else { ", or if it's hidden say “connect to hidden network …”" })
        } else if password.is_none() {
            format!("Couldn't join “{name}”. It probably needs a password: say “connect to {name} password …”.")
        } else {
            format!("Couldn't join “{name}”: the password may be wrong, or the network may be out of range. ({})", message.trim())
        });
    }
    let mut address = None;
    for _ in 0..20 {
        thread::sleep(Duration::from_millis(500));
        address = mac::cmd("/usr/sbin/ipconfig", &["getifaddr", &device]).ok().filter(|a| !a.is_empty());
        if address.is_some() {
            break;
        }
    }
    let undo = match &previous {
        Some(p) if p != name => undo_value(&[ns(&["-setairportnetwork", &device, p])], false, &format!("Rejoined “{p}”.")),
        _ => Value::Null,
    };
    journal::record("network", &format!("Joined Wi-Fi “{name}”"), undo)?;
    done(
        match address {
            Some(ip) => format!("Joined “{name}”. This Mac's address is {ip}.{}", previous.filter(|p| p != name).map(|p| format!(" Say “undo” to go back to “{p}”.")).unwrap_or_default()),
            None => format!("Asked macOS to join “{name}”, but it has no address yet. If nothing happens in a few seconds, check the password."),
        },
        format!("networksetup -setairportnetwork {device} <name> [password]"),
    )
}

fn saved_networks() -> Result<Vec<String>, String> {
    let device = wifi_device()?;
    let text = networksetup(&["-listpreferredwirelessnetworks", &device])?;
    Ok(text.lines().skip(1).map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
}

/// Matches a typed name against saved networks: exact (any case), then contains.
fn match_saved(name: &str, saved: &[String]) -> Option<String> {
    let lower = name.to_lowercase();
    saved.iter().find(|s| s.to_lowercase() == lower).or_else(|| {
        let hits: Vec<&String> = saved.iter().filter(|s| s.to_lowercase().contains(&lower)).collect();
        (hits.len() == 1).then(|| hits[0])
    }).cloned()
}

fn resolve_network(name: Option<String>) -> Result<String, String> {
    match name {
        Some(n) => {
            let saved = saved_networks().unwrap_or_default();
            Ok(match_saved(&n, &saved).unwrap_or(n))
        }
        None => current_ssid().ok_or_else(|| format!("Which network? Say for example “what's the wifi password for HomeWiFi”. ({LOCATION_HINT})")),
    }
}

fn keychain_password(name: &str) -> Result<String, String> {
    let out = exec("/usr/bin/security", &["find-generic-password", "-D", "AirPort network password", "-a", name, "-w", "/Library/Keychains/System.keychain"], 180)?;
    if out.ok && !out.stdout.is_empty() {
        return Ok(out.stdout);
    }
    // Only Wi-Fi passwords: without -D, any login-keychain item whose account
    // matches the network name (e.g. a network called "Chrome") would be shown.
    let fallback = exec("/usr/bin/security", &["find-generic-password", "-D", "AirPort network password", "-wa", name], 180)?;
    if fallback.ok && !fallback.stdout.is_empty() {
        return Ok(fallback.stdout);
    }
    let err = format!("{} {}", out.stderr, fallback.stderr);
    Err(if err.contains("could not be found") {
        format!("This Mac has no saved password for “{name}” (it may be an open network, or it was joined with a profile or account login).")
    } else if err.contains("User canceled") || err.contains("cancel") {
        "Cancelled. Nothing was shown.".into()
    } else {
        format!("macOS didn't release the password ({}).", err.trim())
    })
}

fn wifi_password(name: Option<String>) -> Result<Outcome, String> {
    let name = resolve_network(name)?;
    let password = keychain_password(&name)?;
    done(
        format!("The password for “{name}” is:\n\n  {password}\n\nTip: say “let my guest scan the wifi” to show it as a QR code instead."),
        "security find-generic-password -D \"AirPort network password\" -a <name> -w System.keychain",
    )
}

fn wifi_signal() -> Result<Outcome, String> {
    let w = wlan_connected()?;
    let (quality, advice) = signal_verdict(w.rssi, w.noise);
    done(
        format!("Wi-Fi signal is {quality} (strength {} dBm, noise {} dBm; closer to 0 is stronger).\n{advice}", w.rssi, w.noise),
        "CoreWLAN rssiValue / noiseMeasurement",
    )
}

fn wifi_saved() -> Result<Outcome, String> {
    let list = saved_networks()?;
    if list.is_empty() {
        return done("This Mac has no saved Wi-Fi networks.", "networksetup -listpreferredwirelessnetworks");
    }
    done(
        format!("This Mac remembers {} Wi-Fi networks (it joins them automatically, top first):\n{}\n\nTo remove one, say “forget the <name> wifi”.", list.len(), list.iter().map(|n| format!("  • {n}")).collect::<Vec<_>>().join("\n")),
        "networksetup -listpreferredwirelessnetworks",
    )
}

fn wifi_scan() -> Result<Outcome, String> {
    if wifi_power() == Some(false) {
        return done("Wi-Fi is off, so I can't look for networks. Say “turn wifi on” first.", "networksetup -getairportpower");
    }
    let text = mac::jxa(SCAN_JS).map_err(|e| format!("The Wi-Fi scan failed ({e}). Try again in a few seconds."))?;
    let list: Vec<Value> = serde_json::from_str(&text).unwrap_or_default();
    let mut best: Vec<(String, i64, i64, bool)> = Vec::new();
    let mut hidden_names = 0;
    for n in &list {
        let Some(ssid) = n["ssid"].as_str().filter(|s| !s.is_empty()) else {
            hidden_names += 1;
            continue;
        };
        let rssi = n["rssi"].as_i64().unwrap_or(-100);
        match best.iter_mut().find(|b| b.0 == ssid) {
            Some(b) if b.1 < rssi => *b = (ssid.into(), rssi, n["band"].as_i64().unwrap_or(0), n["open"] == true),
            Some(_) => {}
            None => best.push((ssid.into(), rssi, n["band"].as_i64().unwrap_or(0), n["open"] == true)),
        }
    }
    if best.is_empty() {
        return done(
            if hidden_names > 0 { format!("I found {hidden_names} networks, but {LOCATION_HINT}") } else { "No Wi-Fi networks found nearby.".into() },
            "CoreWLAN scanForNetworksWithName",
        );
    }
    best.sort_by_key(|b| -b.1);
    let lines: Vec<String> = best.iter().take(25).map(|(s, rssi, band, open)| {
        let bars = if *rssi >= -60 { "strong" } else if *rssi >= -70 { "good" } else if *rssi >= -80 { "weak" } else { "very weak" };
        format!("  • {s}  ({bars}, {}{})", band_name(*band), if *open { ", open: no password" } else { "" })
    }).collect();
    done(
        format!("Wi-Fi networks nearby, strongest first:\n{}\n\nTo join one, say “connect to <name> password <password>”.", lines.join("\n")),
        "CoreWLAN scanForNetworksWithName",
    )
}

fn wifi_forget(name: &str) -> Result<Outcome, String> {
    let device = wifi_device()?;
    let saved = saved_networks()?;
    let Some(exact) = match_saved(name, &saved) else {
        return Err(format!("“{name}” isn't one of this Mac's saved networks. Say “which wifi networks are saved” to see them."));
    };
    admin_change(
        vec![ns(&["-removepreferredwirelessnetwork", &device, &exact])],
        &format!("OSBox wants to forget the Wi-Fi network {exact}."),
        &format!("Forgot Wi-Fi network “{exact}”"),
        vec![],
        "",
    )?;
    let still = saved_networks().unwrap_or_default().contains(&exact);
    if still {
        return Err(format!("macOS still lists “{exact}”. Remove it in System Settings › Wi-Fi › Advanced…"));
    }
    done(format!("Forgot “{exact}”. Your Mac won't join it automatically any more. This can't be undone; to rejoin you'll need its password."), "networksetup -removepreferredwirelessnetwork (admin); read back list")
}

fn wifi_prefer(name: &str) -> Result<Outcome, String> {
    let saved = saved_networks().unwrap_or_default();
    let shown = if name.is_empty() { None } else { match_saved(name, &saved).or_else(|| Some(name.to_string())) };
    let order = if saved.is_empty() { String::new() } else { format!("\n\nCurrent order: {}.", saved.join(", ")) };
    mac::open_settings("com.apple.wifi-settings-extension", "Wi-Fi")?;
    done(
        format!(
            "Opened System Settings › Wi-Fi. macOS no longer lets you reorder networks by hand; it prefers the one you joined most recently and the stronger signal. To make it pick {}, click Details… on the other network and turn off “Automatically join this network”.{order}",
            shown.map(|s| format!("“{s}”")).unwrap_or_else(|| "your preferred network".into())
        ),
        "Guidance; networksetup -listpreferredwirelessnetworks",
    )
}

fn wifi_band() -> Result<Outcome, String> {
    let w = wlan_connected()?;
    let width = width_mhz(w.width);
    let tip = match w.band {
        1 => " 2.4 GHz reaches further through walls but is slower and more crowded. If your router also offers 5 GHz, it's usually faster near the router.",
        2 | 3 => " That's the faster band; it's best within a room or two of the router.",
        _ => "",
    };
    done(
        format!("You're on {}, channel {}{}.{tip}", band_name(w.band), w.channel, if width > 0 { format!(", {width} MHz wide") } else { String::new() }),
        "CoreWLAN wlanChannel",
    )
}

fn wifi_link_speed() -> Result<Outcome, String> {
    let w = wlan_connected()?;
    done(
        format!("Your Mac's Wi-Fi link to the router runs at {:.0} Mbit/s using {}. That's the radio speed between the Mac and the router; your internet speed is usually lower. Say “how fast is my internet” to measure it.", w.rate, phy_name(w.phy)),
        "CoreWLAN transmitRate / activePHYMode",
    )
}

fn wifi_security() -> Result<Outcome, String> {
    let w = wlan_connected()?;
    let (name, verdict) = security_name(w.security);
    let net = current_ssid().map(|s| format!("“{s}”")).unwrap_or_else(|| "This network".into());
    done(format!("{net} uses {name} security. {verdict}"), "CoreWLAN security")
}

fn wifi_report() -> Result<Outcome, String> {
    let text = admin(&[argv(&["/usr/bin/wdutil", "info"])], "OSBox wants to read a detailed Wi-Fi report.")?;
    let keys = ["SSID", "BSSID", "Security", "PHY Mode", "Channel", "RSSI", "Noise", "Tx Rate", "Country Code", "IPv4 Address", "Router", "DNS", "Power", "Op Mode", "NSS", "MCS"];
    let lines: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|l| keys.iter().any(|k| l.starts_with(k)))
        .take(30)
        .map(|l| format!("  {l}"))
        .collect();
    done(
        format!("Detailed Wi-Fi report (from Apple's wdutil):\n{}\n\nOSBox reads this for you: say “is my wifi signal weak” or “am I on 5 GHz” for a plain answer.", if lines.is_empty() { text.lines().take(40).collect::<Vec<_>>().join("\n") } else { lines.join("\n") }),
        "wdutil info (admin)",
    )
}

/// Escapes a value for the WIFI: QR format.
fn qr_escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if matches!(c, '\\' | ';' | ',' | ':' | '"') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn wifi_qr_payload(ssid: &str, password: Option<&str>) -> String {
    match password {
        Some(p) => format!("WIFI:T:WPA;S:{};P:{};;", qr_escape(ssid), qr_escape(p)),
        None => format!("WIFI:T:nopass;S:{};;", qr_escape(ssid)),
    }
}

// The payload (it holds the Wi-Fi password) comes from the environment, not the
// arguments, so other accounts can't read it with `ps`.
const QR_JS: &str = r#"function run(argv){ObjC.import("CoreImage");ObjC.import("AppKit");ObjC.import("Foundation");
var d=$.NSProcessInfo.processInfo.environment.objectForKey("OSBOX_QR_PAYLOAD").dataUsingEncoding($.NSUTF8StringEncoding);
var f=$.CIFilter.filterWithName("CIQRCodeGenerator");f.setValueForKey(d,"inputMessage");f.setValueForKey($("M"),"inputCorrectionLevel");
var q=f.outputImage;var n=q.extent.size.width;var t=$.NSAffineTransform.transform;t.translateXByYBy(48,48);t.scaleBy(12);
var s=$.CIFilter.filterWithName("CIAffineTransform");s.setValueForKey(q,"inputImage");s.setValueForKey(t,"inputTransform");
var side=n*12+96;var bg=$.CIImage.imageWithColor($.CIColor.whiteColor).imageByCroppingToRect({origin:{x:0,y:0},size:{width:side,height:side}});
var rep=$.NSBitmapImageRep.alloc.initWithCIImage(s.outputImage.imageByCompositingOverImage(bg));
var png=rep.representationUsingTypeProperties($.NSBitmapImageFileTypePNG,$());return png.writeToFileAtomically(argv[0],true);}"#;

fn write_qr(payload: &str, path: &Path) -> Result<(), String> {
    let path_text = path.to_string_lossy();
    let out = crate::process::run(
        Command::new("/usr/bin/osascript").args(["-l", "JavaScript", "-e", QR_JS, &path_text]).env("OSBOX_QR_PAYLOAD", payload),
        Duration::from_secs(20),
        16384,
    )?;
    if out.code != Some(0) || out.stdout.trim() != "true" || !path.exists() {
        return Err("Couldn't create the QR code image.".into());
    }
    Ok(())
}

fn wifi_qr(name: Option<String>) -> Result<Outcome, String> {
    let ssid = resolve_network(name)?;
    let open = wlan().map(|w| w.security == 0).unwrap_or(false) && current_ssid().as_deref() == Some(ssid.as_str());
    let password = if open { None } else { Some(keychain_password(&ssid)?) };
    // A private folder; the image is deleted once Preview has it on screen.
    let dir = std::env::temp_dir().join("osbox-qr");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
    if let Ok(old) = std::fs::read_dir(&dir) {
        for e in old.flatten() {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let path = dir.join(format!("wifi-qr-{nanos}.png"));
    write_qr(&wifi_qr_payload(&ssid, password.as_deref()), &path)?;
    mac::open_path(&path, false)?;
    let gone = path.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(20));
        let _ = std::fs::remove_file(gone);
    });
    done(
        format!("Opened a QR code for “{ssid}”. Your guest points their phone camera at it and taps the Wi-Fi notice to join. The image contains the password; close the window when you're done. OSBox deletes the image file itself after a few seconds, so it isn't left on disk."),
        format!("CoreImage CIQRCodeGenerator → {}", path.display()),
    )
}

// ---------- 6.2 Diagnosis ----------

struct Check {
    ok: bool,
    text: String,
}

fn check(ok: bool, text: impl Into<String>) -> Check {
    Check { ok, text: text.into() }
}

/// Plain summary of the proxy/VPN situation (step 7), if anything is on.
fn proxy_vpn_notes() -> Vec<String> {
    let mut notes = Vec::new();
    let proxies = proxy_flags(&mac::cmd("/usr/sbin/scutil", &["--proxy"]).unwrap_or_default());
    if !proxies.is_empty() {
        notes.push(format!("A proxy is turned on ({}). This often breaks home internet if it was meant for an office. Say “turn off the proxy” to test without it.", proxies.join(", ")));
    }
    let vpns: Vec<Vpn> = vpn_entries().into_iter().filter(|v| v.connected).collect();
    if !vpns.is_empty() {
        notes.push(format!("A VPN is connected ({}). If the VPN's server has trouble, everything does. Say “turn off vpn” to test without it.", vpns.iter().map(|v| v.name.clone()).collect::<Vec<_>>().join(", ")));
    }
    notes
}

/// A Wi-Fi login page is the blocker: open it straight away (the same page
/// "the hotel wifi login page isn't showing" opens).
fn captive_next() -> String {
    if mac::windows_allowed() && mac::cmd("/usr/bin/open", &["http://captive.apple.com"]).is_ok() {
        "This Wi-Fi needs you to log in or accept terms. I opened its login page in your browser: sign in or accept the terms there.".into()
    } else {
        "This Wi-Fi needs you to log in or accept terms. Say “the hotel wifi login page isn't showing” and OSBox opens it.".into()
    }
}

fn diagnose() -> Result<Outcome, String> {
    let mut steps: Vec<Check> = Vec::new();
    let mut trace = vec![];
    let finish = |steps: Vec<Check>, verdict: String, trace: Vec<&str>| {
        let lines: Vec<String> = steps.iter().map(|c| format!("  {} {}", if c.ok { "✓" } else { "✗" }, c.text)).collect();
        done(format!("{}\n\n{verdict}", lines.join("\n")), trace.join("; "))
    };
    // 1. Connected at all?
    let (gateway, iface) = default_route();
    trace.push("route -n get default");
    let ports = ports();
    let label_for = |dev: &str| ports.iter().find(|p| p.device == dev).map(|p| p.name.clone()).unwrap_or_else(|| if dev.starts_with("utun") || dev.starts_with("ipsec") { "VPN".into() } else { dev.to_string() });
    let Some(iface) = iface else {
        let wifi_on = wifi_power();
        trace.push("networksetup -getairportpower");
        let ether_active = ports.iter().filter(|p| is_ethernet_port(&p.name)).any(|p| link_state(&ifconfig(&p.device)).0);
        let verdict = match wifi_on {
            Some(false) if !ether_active => {
                steps.push(check(false, "Wi-Fi is off and no cable is connected."));
                "Wi-Fi is off. Say “turn wifi on”, then wait a few seconds.".to_string()
            }
            _ if ether_active => {
                steps.push(check(false, "A network cable is plugged in, but it isn't giving internet."));
                "The cable is connected but the Mac got no route to the internet. Check the router end of the cable, then say “get a new ip”.".to_string()
            }
            _ => {
                steps.push(check(false, "Wi-Fi is on but not connected to any network."));
                "Your Mac isn't connected to a network. Click the Wi-Fi icon in the menu bar and choose your network, or say “connect to <name> password <password>”.".to_string()
            }
        };
        return finish(steps, verdict, trace);
    };
    let via = label_for(&iface);
    steps.push(check(true, format!("Connected using {via} ({iface}).")));
    // 2. Address from the router?
    let address = mac::cmd("/usr/sbin/ipconfig", &["getifaddr", &iface]).ok().filter(|a| !a.is_empty());
    trace.push("ipconfig getifaddr");
    match &address {
        Some(a) if a.starts_with("169.254.") => {
            steps.push(check(false, format!("The router didn't give your Mac an address (it made up {a} itself).")));
            return finish(steps, "Your router didn't give your Mac an address. Say “get a new ip” to ask again; if that fails, restart the router (unplug it for 30 seconds).".into(), trace);
        }
        Some(a) => steps.push(check(true, format!("Got the address {a} from the network."))),
        None if iface.starts_with("utun") || iface.starts_with("ipsec") || iface.starts_with("ppp") => steps.push(check(true, "Traffic goes through a VPN.")),
        None => {
            steps.push(check(false, "No network address."));
            return finish(steps, "Your Mac has no network address. Say “get a new ip”, or “reset my wifi”.".into(), trace);
        }
    }
    // 3. Router reachable? (Some routers ignore pings, so this is only a hint.)
    let router_ok = gateway.as_deref().filter(|g| g.parse::<Ipv4Addr>().is_ok()).map(ping_once);
    trace.push("ping -c 1 <router>");
    // 4. Internet reachable by number?
    let internet = ping_once("1.1.1.1") || ping_once("8.8.8.8");
    trace.push("ping -c 1 1.1.1.1 / 8.8.8.8");
    match router_ok {
        Some(true) => steps.push(check(true, format!("Your router ({}) answers.", gateway.clone().unwrap_or_default()))),
        Some(false) if internet => steps.push(check(true, "Your router doesn't answer test messages, but that's normal for some routers.")),
        _ => {}
    }
    // 6 (early). A login page can block everything, including step 4.
    let captive = exec("/usr/bin/curl", &["-s", "-m", "5", "-L", "--max-redirs", "3", "http://captive.apple.com/hotspot-detect.html"], 10).ok();
    trace.push("curl http://captive.apple.com/hotspot-detect.html");
    let captive_text = captive.as_ref().map(|o| o.stdout.clone()).unwrap_or_default();
    let login_page = !captive_text.is_empty() && !captive_text.contains("Success");
    if !internet {
        if login_page {
            steps.push(check(false, "This Wi-Fi shows a login page before letting you online."));
            return finish(steps, captive_next(), trace);
        }
        let mut verdict = if router_ok == Some(false) {
            steps.push(check(false, "Your Mac can't reach your router."));
            "Your Mac can't reach your router. Move closer to it, say “reset my wifi”, or restart the router (unplug for 30 seconds).".to_string()
        } else {
            steps.push(check(false, "The internet can't be reached past your router."));
            "Your router works but the internet beyond it is down. This is most likely your internet provider: restart the router/modem, and if that doesn't help, check your provider's outage page from your phone.".to_string()
        };
        for note in proxy_vpn_notes() {
            verdict.push_str(&format!("\n\nAlso: {note}"));
        }
        return finish(steps, verdict, trace);
    }
    steps.push(check(true, "The internet answers (1.1.1.1)."));
    // 5. Website names (DNS)?
    let names = mac::cmd("/usr/bin/dscacheutil", &["-q", "host", "-a", "name", "apple.com"]).unwrap_or_default();
    trace.push("dscacheutil -q host -a name apple.com");
    if !names.contains("ip_address") && !names.contains("ipv6_address") {
        steps.push(check(false, "Website names can't be looked up (DNS)."));
        return finish(steps, "The internet works but website names don't. Say “flush dns”; if that doesn't help, say “use cloudflare dns”.".into(), trace);
    }
    steps.push(check(true, "Website names work (DNS)."));
    // 6. Login page?
    if login_page {
        steps.push(check(false, "This Wi-Fi is showing a login page."));
        return finish(steps, captive_next(), trace);
    }
    if captive.is_some_and(|o| o.ok) {
        steps.push(check(true, "No login page is blocking you."));
    }
    // 7. Proxy or VPN?
    let notes = proxy_vpn_notes();
    trace.push("scutil --proxy; scutil --nc list");
    if notes.is_empty() {
        steps.push(check(true, "No proxy or VPN in the way."));
        return finish(steps, "Everything looks fine from this Mac. If one website or app still fails, the problem is probably on its side: say “is <site> down”. For slowness, say “how fast is my internet”.".into(), trace);
    }
    steps.push(check(false, "A proxy or VPN is in the way."));
    finish(steps, notes.join("\n"), trace)
}

fn renew_ip() -> Result<Outcome, String> {
    let (_, iface) = default_route();
    let device = iface.filter(|d| d.starts_with("en")).map(Ok).unwrap_or_else(wifi_device)?;
    admin_change(vec![argv(&["/usr/sbin/ipconfig", "set", &device, "DHCP"])], "OSBox wants to ask your router for a new address.", &format!("Asked the router for a new address on {device}"), vec![], "")?;
    let mut address = None;
    for _ in 0..20 {
        thread::sleep(Duration::from_millis(500));
        address = mac::cmd("/usr/sbin/ipconfig", &["getifaddr", &device]).ok().filter(|a| !a.is_empty());
        if address.as_deref().is_some_and(|a| !a.starts_with("169.254.")) {
            break;
        }
    }
    done(
        match address {
            Some(a) if a.starts_with("169.254.") => format!("Asked again, but the router still didn't answer (self-assigned {a}). Restart the router: unplug it for 30 seconds."),
            Some(a) => format!("Done. The router gave this Mac the address {a}."),
            None => "Asked the router for a new address; none has arrived yet. Wait a few seconds and say “my internet isn't working” to check.".into(),
        },
        format!("ipconfig set {device} DHCP (admin); ipconfig getifaddr"),
    )
}

fn speed_test() -> Result<Outcome, String> {
    let out = exec_ok("/usr/bin/networkQuality", &["-c", "-M", "25"], 60).map_err(|e| format!("The speed test couldn't run ({e}). Check that you're online: say “my internet isn't working”."))?;
    let v: Value = serde_json::from_str(&out).map_err(|_| "The speed test gave an unexpected answer.".to_string())?;
    let mbps = |k: &str| v[k].as_f64().map(|b| b / 1_000_000.0);
    let down = mbps("dl_throughput");
    let up = mbps("ul_throughput");
    let rpm = v["responsiveness"].as_f64().or_else(|| v["dl_responsiveness"].as_f64());
    let verdict = match down {
        Some(d) if d >= 100.0 => "Fast: enough for 4K video and big downloads.",
        Some(d) if d >= 25.0 => "Good: fine for HD video calls and streaming.",
        Some(d) if d >= 5.0 => "Slow: video calls and streaming may stutter.",
        Some(_) => "Very slow: expect trouble with video and large downloads.",
        None => "",
    };
    let fmt = |x: Option<f64>| x.map(|x| format!("{x:.0} Mbit/s")).unwrap_or_else(|| "unknown".into());
    done(
        format!(
            "Download: {}\nUpload: {}{}\n\n{verdict}",
            fmt(down),
            fmt(up),
            rpm.map(|r| format!("\nResponsiveness: {r:.0} round-trips per minute ({})", if r >= 1000.0 { "high: snappy" } else if r >= 300.0 { "medium" } else { "low: video calls may lag" })).unwrap_or_default()
        ),
        "networkQuality -c -M 25",
    )
}

fn site_up(host: &str) -> Result<Outcome, String> {
    let names = mac::cmd("/usr/bin/dscacheutil", &["-q", "host", "-a", "name", host]).unwrap_or_default();
    let resolves = names.contains("ip_address") || host.parse::<Ipv4Addr>().is_ok();
    let code = exec("/usr/bin/curl", &["-s", "-o", "/dev/null", "-m", "10", "-L", "--max-redirs", "5", "-w", "%{http_code}", &format!("https://{host}")], 15).map(|o| o.stdout).unwrap_or_default();
    let code: u16 = code.trim().parse().unwrap_or(0);
    let me_online = ping_once("1.1.1.1");
    let text = if !me_online {
        "Your own internet isn't working, so I can't tell. Say “my internet isn't working” to find out why.".to_string()
    } else if !resolves {
        format!("{host} can't be found by name. Either the address is misspelled, or its name servers are down. Other sites work for you, so it's not your internet.")
    } else if (200..400).contains(&code) {
        format!("{host} is up (it answered with code {code}). If it doesn't load for you, try a private window or say “flush dns”.")
    } else if code == 0 {
        format!("{host} isn't answering right now, but your internet works: it's likely down for everyone, or blocking this network.")
    } else if code >= 500 {
        format!("{host} is having problems on its side (error {code}). It's not you: try again later.")
    } else {
        format!("{host} answered, but with code {code} (it may block automated checks). Your internet works, so if the site fails in your browser, it's probably on their side.")
    };
    done(text, format!("dscacheutil -q host {host}; curl -w %{{http_code}} https://{host}; ping 1.1.1.1"))
}

fn ping_target(host: &str) -> Result<String, String> {
    if host == "router" || host == "gateway" {
        default_route().0.ok_or_else(|| "Your Mac has no router right now (not connected).".into())
    } else {
        Ok(host.to_string())
    }
}

fn ping_site(host: &str) -> Result<Outcome, String> {
    let target = ping_target(host)?;
    let out = exec("/sbin/ping", &["-c", "4", "-t", "10", &target], 15)?;
    let (sent, received, loss, avg, _) = parse_ping(&out.stdout);
    let text = if out.stderr.contains("Unknown host") || out.stderr.contains("cannot resolve") {
        format!("“{target}” can't be found by name. Check the spelling, or say “my internet isn't working”.")
    } else if received == 0 {
        format!("{target} didn't answer any of {sent} test messages. Some sites block these tests, so try opening it in the browser; if that fails too, say “my internet isn't working”.")
    } else {
        format!("{target} is reachable: {received} of {sent} answered{}, average {}.", if loss > 0.0 { format!(" ({loss:.0}% lost)") } else { String::new() }, avg.map(|a| format!("{a:.0} ms")).unwrap_or_else(|| "unknown".into()))
    };
    done(text, format!("ping -c 4 {target}"))
}

fn trace_route(host: &str) -> Result<Outcome, String> {
    let out = exec("/usr/sbin/traceroute", &["-n", "-m", "20", "-w", "2", "-q", "1", host], 60)?;
    let hops = parse_traceroute(&out.stdout);
    if hops.is_empty() {
        return Err(format!("Couldn't trace the route to {host}. {}", out.stderr.lines().last().unwrap_or("")));
    }
    let mut lines = Vec::new();
    let mut prev = 0.0;
    let mut jump = None;
    for (n, addr, ms) in &hops {
        let who = match n {
            1 => " (your router)",
            2 => " (your provider)",
            _ => "",
        };
        match ms {
            Some(ms) => {
                if jump.is_none() && *ms - prev > 50.0 && *n > 1 {
                    jump = Some((*n, *ms - prev));
                }
                prev = *ms;
                lines.push(format!("  {n:>2}. {addr}{who}  {ms:.0} ms"));
            }
            None => lines.push(format!("  {n:>2}. (no answer; normal for some routers){who}")),
        }
    }
    let verdict = match jump {
        Some((1, _)) | None if hops.first().and_then(|h| h.2).is_some_and(|ms| ms > 30.0) => "The first step, to your own router, is already slow: the problem is your Wi-Fi or router. Move closer, or say “is my wifi signal weak”.".to_string(),
        Some((2, d)) => format!("The delay starts between your router and your provider (+{d:.0} ms): likely your internet provider or modem."),
        Some((n, d)) => format!("The delay starts at step {n} (+{d:.0} ms), out on the internet: not your Mac or Wi-Fi."),
        None => "No big slowdown along the way.".into(),
    };
    done(format!("Path from your Mac to {host}:\n{}\n\n{verdict}", lines.join("\n")), format!("traceroute -n -m 20 -w 2 -q 1 {host}"))
}

fn parse_traceroute(text: &str) -> Vec<(u32, String, Option<f32>)> {
    let mut hops = Vec::new();
    for line in text.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        let Some(n) = parts.first().and_then(|p| p.parse::<u32>().ok()) else { continue };
        if parts.get(1) == Some(&"*") {
            hops.push((n, "*".into(), None));
        } else if let (Some(addr), Some(ms)) = (parts.get(1), parts.get(2).and_then(|m| m.parse::<f32>().ok())) {
            hops.push((n, addr.to_string(), Some(ms)));
        }
    }
    hops
}

fn packet_loss() -> Result<Outcome, String> {
    let gateway = default_route().0;
    let router = gateway.clone().filter(|g| g.parse::<Ipv4Addr>().is_ok()).map(|g| thread::spawn(move || exec("/sbin/ping", &["-c", "30", "-i", "1", "-t", "35", &g], 45).map(|o| o.stdout).unwrap_or_default()));
    let internet = exec("/sbin/ping", &["-c", "30", "-i", "1", "-t", "35", "1.1.1.1"], 45).map(|o| o.stdout).unwrap_or_default();
    let router = router.and_then(|h| h.join().ok());
    let (_, ireceived, iloss, iavg, ijit) = parse_ping(&internet);
    let rstats = router.as_deref().map(parse_ping);
    let mut lines = vec![format!("Internet (1.1.1.1): {iloss:.0}% lost, average {}, jitter {}", iavg.map(|a| format!("{a:.0} ms")).unwrap_or_else(|| "–".into()), ijit.map(|j| format!("{j:.0} ms")).unwrap_or_else(|| "–".into()))];
    if let Some((_, rreceived, rloss, ravg, rjit)) = rstats {
        if rreceived > 0 {
            lines.insert(0, format!("Your router: {rloss:.0}% lost, average {}, jitter {}", ravg.map(|a| format!("{a:.0} ms")).unwrap_or_else(|| "–".into()), rjit.map(|j| format!("{j:.0} ms")).unwrap_or_else(|| "–".into())));
        }
    }
    let local_bad = rstats.is_some_and(|(_, rr, rl, _, rj)| rr > 0 && (rl >= 2.0 || rj.unwrap_or(0.0) > 20.0));
    let verdict = if ireceived == 0 {
        "Nothing got through to the internet. Say “my internet isn't working”.".to_string()
    } else if local_bad {
        "The drops happen between your Mac and your router: it's the Wi-Fi. Move closer to the router, use a cable for calls, or say “is my wifi signal weak”.".into()
    } else if iloss >= 2.0 || ijit.unwrap_or(0.0) > 30.0 {
        "Your Wi-Fi is fine, but the connection beyond your router drops or wobbles: likely your internet provider. Restart the modem/router; if it continues, contact your provider.".into()
    } else {
        "No dropouts in 30 seconds: your connection looks stable right now. If calls still drop, the problem may be the call service or the other person's connection.".into()
    };
    done(format!("{}\n\n{verdict}", lines.join("\n")), "ping -c 30 router and 1.1.1.1")
}

// ---------- 6.3 Addresses and adapters ----------

fn router_ip() -> Result<Outcome, String> {
    match default_route().0 {
        Some(g) => done(format!("Your router's address is {g}. Say “open my router settings” to open its admin page."), "route -n get default"),
        None => done("Your Mac isn't connected to a network, so there's no router address right now.", "route -n get default: no route"),
    }
}

fn router_page() -> Result<Outcome, String> {
    let g = default_route().0.filter(|g| g.parse::<Ipv4Addr>().is_ok()).ok_or("Your Mac isn't connected to a router right now.")?;
    mac::cmd("/usr/bin/open", &[&format!("http://{g}")])?;
    done(format!("Opened http://{g}, your router's admin page. The login is usually printed on a sticker on the router. (If you're on a VPN or a big office network, this may be a different device.)"), format!("open http://{g}"))
}

fn ethernet_ports() -> Vec<Port> {
    ports().into_iter().filter(|p| is_ethernet_port(&p.name)).collect()
}

fn cable_status() -> Result<Outcome, String> {
    let ports = ethernet_ports();
    if ports.is_empty() {
        return done("This Mac has no Ethernet port or adapter connected. If you use a USB-C/Thunderbolt Ethernet adapter, plug it in and ask again.", "networksetup -listallhardwareports");
    }
    let lines: Vec<String> = ports.iter().map(|p| {
        let (active, media) = link_state(&ifconfig(&p.device));
        if active {
            format!("  • {} ({}): cable connected{}", p.name, p.device, media.as_deref().and_then(media_speed).map(|s| format!(" at {} Mbit/s", s)).unwrap_or_default())
        } else {
            format!("  • {} ({}): no cable detected", p.name, p.device)
        }
    }).collect();
    done(format!("Ethernet:\n{}\n\nIf a cable is plugged in but shows as not detected, check both ends, try another cable, or a different port on the router.", lines.join("\n")), "ifconfig <device> status/media")
}

fn mac_address() -> Result<Outcome, String> {
    let ports = ports();
    let mut lines = Vec::new();
    for p in ports.iter().filter(|p| p.name == "Wi-Fi" || is_ethernet_port(&p.name)) {
        let current = ifconfig(&p.device).lines().find_map(|l| l.trim().strip_prefix("ether ")).map(|s| s.trim().to_string());
        let note = match &current {
            Some(c) if p.name == "Wi-Fi" && !c.eq_ignore_ascii_case(&p.mac) && !c.is_empty() && c != REDACTED_MAC => format!("\n      using {c} right now (Private Wi-Fi address for this network)"),
            _ => String::new(),
        };
        lines.push(format!("  • {}: {}{note}", p.name, p.mac));
    }
    if lines.is_empty() {
        return Err("Couldn't read the network hardware.".into());
    }
    let private = lines.iter().any(|l| l.contains("right now"));
    done(
        format!("MAC (hardware) addresses:\n{}{}", lines.join("\n"), if private { "\n\nIf a router or IT team asks for this Mac's Wi-Fi address, give the one “using … right now”: that's what this network sees." } else { "" }),
        "networksetup -listallhardwareports; ifconfig ether",
    )
}

fn adapters() -> Result<Outcome, String> {
    let order = services();
    let ports = ports();
    let (_, main) = default_route();
    let mut lines = Vec::new();
    for (name, device, enabled) in &order {
        let state = match device {
            Some(d) => {
                let (active, _) = link_state(&ifconfig(d));
                let ip = mac::cmd("/usr/sbin/ipconfig", &["getifaddr", d]).ok().filter(|a| !a.is_empty());
                let mut s = if !enabled { "turned off".to_string() } else if let Some(ip) = ip { format!("connected, {ip}") } else if active { "connected, no address".into() } else { "not connected".into() };
                if main.as_deref() == Some(d.as_str()) {
                    s.push_str(", used for the internet");
                }
                format!("{s} ({d})")
            }
            None => if *enabled { "virtual connection".into() } else { "turned off".into() },
        };
        lines.push(format!("  {}. {name}: {state}", lines.len() + 1));
    }
    if lines.is_empty() {
        lines = ports.iter().map(|p| format!("  • {} ({})", p.name, p.device)).collect();
    }
    done(format!("Network connections, in the order macOS prefers them:\n{}", lines.join("\n")), "networksetup -listnetworkserviceorder; ifconfig; ipconfig getifaddr")
}

fn ethernet_speed() -> Result<Outcome, String> {
    let ports = ethernet_ports();
    let active: Vec<(String, Option<u32>, String)> = ports.iter().filter_map(|p| {
        let (on, media) = link_state(&ifconfig(&p.device));
        on.then(|| (p.name.clone(), media.as_deref().and_then(media_speed), media.unwrap_or_default()))
    }).collect();
    let Some((name, speed, media)) = active.first() else {
        return done("No Ethernet cable is connected right now, so there's no speed to read. Plug in the cable and ask again.", "ifconfig media");
    };
    let text = match speed {
        Some(s) if *s >= 1000 => format!("{name} is running at {} ({s} Mbit/s). That's gigabit or faster.", if *s >= 1000 { format!("{} Gbit/s", *s as f32 / 1000.0) } else { String::new() }),
        Some(s) => format!("{name} is running at only {s} Mbit/s, not gigabit. Usually that's an old or damaged cable (try a Cat5e/Cat6 cable), a slow adapter, or a 100 Mbit port on the router."),
        None => format!("{name} is connected, but macOS reports the speed as “{media}”."),
    };
    done(text, "ifconfig media")
}

fn adapter_check() -> Result<Outcome, String> {
    let ports = ethernet_ports();
    let usb = mac::cmd("/usr/sbin/system_profiler", &["SPUSBHostDataType"]).or_else(|_| mac::cmd("/usr/sbin/system_profiler", &["SPUSBDataType"])).unwrap_or_default();
    let usb_net: Vec<String> = usb.lines().map(str::trim).filter(|l| l.ends_with(':') && ["ethernet", "lan", "network", "ax88", "rtl81", "dock", "hub"].iter().any(|k| l.to_lowercase().contains(k))).map(|l| l.trim_end_matches(':').to_string()).collect();
    let mut text = if ports.is_empty() {
        "macOS doesn't see any Ethernet adapter right now.".to_string()
    } else {
        let lines: Vec<String> = ports.iter().map(|p| {
            let (active, _) = link_state(&ifconfig(&p.device));
            format!("  • {} ({}): {}", p.name, p.device, if active { "detected, cable connected" } else { "detected, no cable signal" })
        }).collect();
        format!("macOS sees these Ethernet adapters:\n{}", lines.join("\n"))
    };
    if !usb_net.is_empty() {
        text.push_str(&format!("\n\nOn USB: {}.", usb_net.join(", ")));
    }
    text.push_str("\n\nIf yours is missing: unplug and replug it, try another port (avoid unpowered hubs), and check the maker's website: some adapters (older Realtek/ASIX models) need a driver. If it's detected but has no cable signal, try another cable or router port.");
    done(text, "networksetup -listallhardwareports; system_profiler SPUSBHostDataType")
}

fn service_first(hint: &str) -> Result<Outcome, String> {
    let first = service_name(Some(hint))?;
    let order: Vec<String> = services().into_iter().map(|s| s.0).collect();
    if order.first() == Some(&first) {
        return done(format!("{first} is already the first choice."), "networksetup -listnetworkserviceorder");
    }
    let mut new_order = vec![first.clone()];
    new_order.extend(order.iter().filter(|s| **s != first).cloned());
    let mut set = vec![NETWORKSETUP.to_string(), "-ordernetworkservices".into()];
    set.extend(new_order.iter().cloned());
    let mut undo = vec![NETWORKSETUP.to_string(), "-ordernetworkservices".into()];
    undo.extend(order.iter().cloned());
    admin_change(vec![set], &format!("OSBox wants to make {first} your first choice for internet."), &format!("Made {first} the first choice for internet"), vec![undo], "The connection order is back to how it was.")?;
    let after: Vec<String> = services().into_iter().map(|s| s.0).collect();
    if after.first() != Some(&first) {
        return Err("macOS didn't change the order.".into());
    }
    done(format!("{first} is now the first choice. When it's connected, your Mac uses it for the internet; otherwise it falls back to {}. Say “undo” to restore the old order.", after.get(1).cloned().unwrap_or_default()), "networksetup -ordernetworkservices (admin); read back")
}

fn service_enabled(name: &str) -> Option<bool> {
    networksetup(&["-getnetworkserviceenabled", name]).ok().map(|t| t.trim() == "Enabled")
}

fn service_enable(hint: &str, on: bool) -> Result<Outcome, String> {
    let name = service_name(Some(hint))?;
    if service_enabled(&name) == Some(on) {
        return done(format!("{name} is already {}.", if on { "on" } else { "off" }), "networksetup -getnetworkserviceenabled");
    }
    let state = if on { "on" } else { "off" };
    let back = if on { "off" } else { "on" };
    admin_change(
        vec![ns(&["-setnetworkserviceenabled", &name, state])],
        &format!("OSBox wants to turn {name} {state}."),
        &format!("Turned {name} {state}"),
        vec![ns(&["-setnetworkserviceenabled", &name, back])],
        &format!("{name} is {back} again."),
    )?;
    if service_enabled(&name) != Some(on) {
        return Err(format!("macOS didn't turn {name} {state}."));
    }
    done(format!("Turned {name} {state}. Say “undo” to turn it back {back}."), "networksetup -setnetworkserviceenabled (admin); read back")
}

struct IpInfo {
    manual: bool,
    ip: Option<String>,
    mask: Option<String>,
    router: Option<String>,
    v6_off: bool,
}

fn parse_info(text: &str) -> IpInfo {
    let field = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)).map(|v| v.trim().to_string()).filter(|v| !v.is_empty() && v != "none");
    IpInfo {
        manual: text.lines().next().is_some_and(|l| l.starts_with("Manual")),
        ip: field("IP address: "),
        mask: field("Subnet mask: "),
        router: field("Router: "),
        v6_off: field("IPv6: ").is_some_and(|v| v == "Off"),
    }
}

fn ip_info(service: &str) -> Result<IpInfo, String> {
    Ok(parse_info(&networksetup(&["-getinfo", service])?))
}

fn restore_ip_steps(service: &str, before: &IpInfo) -> Vec<Vec<String>> {
    match (before.manual, &before.ip, &before.mask, &before.router) {
        (true, Some(ip), Some(mask), Some(router)) => vec![ns(&["-setmanual", service, ip, mask, router])],
        (true, Some(ip), Some(mask), None) => vec![ns(&["-setmanual", service, ip, mask])],
        _ => vec![ns(&["-setdhcp", service])],
    }
}

fn static_ip(ip: &str, hint: Option<&str>) -> Result<Outcome, String> {
    let addr: Ipv4Addr = ip.parse().map_err(|_| format!("“{ip}” isn't a valid address. Use four numbers like 192.168.1.50."))?;
    if addr.is_loopback() || addr.is_multicast() || addr.is_broadcast() || addr.is_unspecified() || addr.is_link_local() {
        return Err(format!("{ip} can't be used as this Mac's address."));
    }
    let service = service_name(hint)?;
    let before = ip_info(&service)?;
    let mask = before.mask.clone().unwrap_or_else(|| "255.255.255.0".into());
    let router = before.router.clone().or_else(|| default_route().0).ok_or("I need to know your router's address first: connect normally, then ask again.")?;
    admin_change(
        vec![ns(&["-setmanual", &service, ip, &mask, &router])],
        &format!("OSBox wants to give {service} the fixed address {ip}."),
        &format!("Set {service} to the fixed address {ip}"),
        restore_ip_steps(&service, &before),
        "The address setting is back to how it was.",
    )?;
    let after = ip_info(&service)?;
    if after.ip.as_deref() != Some(ip) {
        return Err(format!("macOS didn't keep the address (it reports {}).", after.ip.unwrap_or_else(|| "none".into())));
    }
    done(format!("{service} now always uses {ip} (mask {mask}, router {router}). If the internet stops working, the address may be taken: say “undo” or “go back to automatic ip”."), "networksetup -setmanual (admin); -getinfo")
}

fn auto_ip(hint: Option<&str>) -> Result<Outcome, String> {
    let service = service_name(hint)?;
    let before = ip_info(&service)?;
    if !before.manual {
        return done(format!("{service} already gets its address automatically from the router."), "networksetup -getinfo");
    }
    admin_change(
        vec![ns(&["-setdhcp", &service])],
        &format!("OSBox wants to set {service} back to an automatic address."),
        &format!("Set {service} back to an automatic address"),
        restore_ip_steps(&service, &before),
        "The fixed address is back.",
    )?;
    thread::sleep(Duration::from_secs(2));
    let after = ip_info(&service)?;
    done(format!("{service} gets its address automatically again{}. Say “undo” to bring back the fixed address.", after.ip.map(|i| format!(" (now {i})")).unwrap_or_default()), "networksetup -setdhcp (admin); -getinfo")
}

fn ipv6(on: bool, hint: Option<&str>) -> Result<Outcome, String> {
    let service = service_name(hint)?;
    let before = ip_info(&service)?;
    if before.v6_off == !on {
        return done(format!("IPv6 is already {} for {service}.", if on { "on" } else { "off" }), "networksetup -getinfo");
    }
    let (set, back) = if on { ("-setv6automatic", "-setv6off") } else { ("-setv6off", "-setv6automatic") };
    admin_change(vec![ns(&[set, &service])], &format!("OSBox wants to turn IPv6 {} for {service}.", if on { "on" } else { "off" }), &format!("Turned IPv6 {} for {service}", if on { "on" } else { "off" }), vec![ns(&[back, &service])], "IPv6 is back to how it was.")?;
    let after = ip_info(&service)?;
    if after.v6_off == on {
        return Err("macOS didn't change the IPv6 setting.".into());
    }
    done(format!("IPv6 is now {} for {service}. Say “undo” to reverse it.", if on { "on (automatic)" } else { "off" }), format!("networksetup {set} (admin)"))
}

// ---------- 6.4 Proxy ----------

/// Names of the proxy types switched on in `scutil --proxy` output.
fn proxy_flags(text: &str) -> Vec<String> {
    let on = |key: &str| text.lines().any(|l| l.trim().strip_prefix(key).is_some_and(|v| v.trim() == ": 1"));
    let value = |key: &str| text.lines().find_map(|l| l.trim().strip_prefix(key).and_then(|v| v.trim().strip_prefix(": ")).map(|v| v.trim().to_string()));
    let mut out = Vec::new();
    if on("HTTPEnable") {
        out.push(format!("web proxy {}:{}", value("HTTPProxy").unwrap_or_default(), value("HTTPPort").unwrap_or_default()));
    }
    if on("HTTPSEnable") {
        out.push(format!("secure web proxy {}:{}", value("HTTPSProxy").unwrap_or_default(), value("HTTPSPort").unwrap_or_default()));
    }
    if on("SOCKSEnable") {
        out.push(format!("SOCKS proxy {}:{}", value("SOCKSProxy").unwrap_or_default(), value("SOCKSPort").unwrap_or_default()));
    }
    if on("ProxyAutoConfigEnable") {
        out.push(format!("proxy script {}", value("ProxyAutoConfigURLString").unwrap_or_default()));
    }
    if on("ProxyAutoDiscoveryEnable") {
        out.push("automatic proxy discovery".into());
    }
    out
}

fn proxy_status() -> Result<Outcome, String> {
    let flags = proxy_flags(&mac::cmd("/usr/sbin/scutil", &["--proxy"])?);
    done(
        if flags.is_empty() {
            "No proxy is on. Your Mac connects to the internet directly.".to_string()
        } else {
            format!("Yes, a proxy is on: {}.\n\nIf you're not on a company network and didn't set this up, say “proxy I didn't set” or “turn off the proxy”.", flags.join("; "))
        },
        "scutil --proxy",
    )
}

#[derive(Debug, Default, PartialEq)]
struct ProxyState {
    enabled: bool,
    server: String,
    port: String,
    auth: bool,
}

fn parse_proxy(text: &str) -> ProxyState {
    let field = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)).map(|v| v.trim().to_string()).unwrap_or_default();
    ProxyState { enabled: field("Enabled: ") == "Yes", server: field("Server: "), port: field("Port: "), auth: field("Authenticated Proxy Enabled: ") == "1" }
}

fn proxy_get(kind: &str, service: &str) -> ProxyState {
    parse_proxy(&networksetup(&[&format!("-get{kind}proxy"), service]).unwrap_or_default())
}

/// Steps that put one proxy type back to `before`.
fn proxy_restore(kind: &str, service: &str, before: &ProxyState) -> Vec<Vec<String>> {
    let mut steps = Vec::new();
    if !before.server.is_empty() && before.port != "0" {
        steps.push(ns(&[&format!("-set{kind}proxy"), service, &before.server, &before.port]));
    }
    if !before.enabled || steps.is_empty() {
        steps.push(ns(&[&format!("-set{kind}proxystate"), service, if before.enabled { "on" } else { "off" }]));
    }
    steps
}

fn pac_get(service: &str) -> (Option<String>, bool) {
    let text = networksetup(&["-getautoproxyurl", service]).unwrap_or_default();
    let url = text.lines().find_map(|l| l.strip_prefix("URL: ")).map(|u| u.trim().to_string()).filter(|u| u != "(null)" && !u.is_empty());
    let enabled = text.lines().any(|l| l.trim() == "Enabled: Yes");
    (url, enabled)
}

fn discovery_get(service: &str) -> bool {
    networksetup(&["-getproxyautodiscovery", service]).unwrap_or_default().trim().ends_with("On")
}

fn bypass_get(service: &str) -> Vec<String> {
    let text = networksetup(&["-getproxybypassdomains", service]).unwrap_or_default();
    if text.starts_with("There aren't any") {
        return vec![];
    }
    text.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
}

fn describe_proxy(label: &str, p: &ProxyState) -> String {
    if p.enabled {
        format!("  • {label}: ON, {}:{}{}", p.server, p.port, if p.auth { " (with login)" } else { "" })
    } else {
        format!("  • {label}: off")
    }
}

fn proxy_details() -> Result<Outcome, String> {
    let service = service_name(None)?;
    let (pac, pac_on) = pac_get(&service);
    let bypass = bypass_get(&service);
    let lines = [
        describe_proxy("Web (HTTP)", &proxy_get("web", &service)),
        describe_proxy("Secure web (HTTPS)", &proxy_get("secureweb", &service)),
        describe_proxy("SOCKS", &proxy_get("socksfirewall", &service)),
        format!("  • Proxy script (PAC): {}", if pac_on { format!("ON, {}", pac.unwrap_or_default()) } else { "off".into() }),
        format!("  • Automatic discovery: {}", if discovery_get(&service) { "ON" } else { "off" }),
        format!("  • Not used for: {}", if bypass.is_empty() { "(nothing)".into() } else { bypass.join(", ") }),
    ];
    done(format!("Proxy settings for {service}:\n{}", lines.join("\n")), "networksetup -getwebproxy/-getsecurewebproxy/-getsocksfirewallproxy/-getautoproxyurl/-getproxyautodiscovery/-getproxybypassdomains")
}

fn proxy_set(host: Option<String>, port: Option<u16>, user: Option<String>, password: Option<String>) -> Result<Outcome, String> {
    let service = service_name(None)?;
    let web = proxy_get("web", &service);
    let secure = proxy_get("secureweb", &service);
    let host = host.or_else(|| (!web.server.is_empty()).then(|| web.server.clone())).ok_or("Which proxy? Say for example “use proxy proxy.company.com port 8080”.")?;
    let port = port.map(|p| p.to_string()).or_else(|| (web.port != "0" && !web.port.is_empty()).then(|| web.port.clone())).unwrap_or_else(|| "8080".into());
    if user.is_some() != password.is_some() {
        return Err("For a proxy login, give both: “proxy user alice password s3cret”.".into());
    }
    let mut steps = Vec::new();
    for kind in ["web", "secureweb"] {
        let mut s = ns(&[&format!("-set{kind}proxy"), &service, &host, &port]);
        if let (Some(u), Some(p)) = (&user, &password) {
            s.extend(["on".to_string(), u.clone(), p.clone()]);
        }
        steps.push(s);
    }
    let mut undo = proxy_restore("web", &service, &web);
    undo.extend(proxy_restore("secureweb", &service, &secure));
    admin_change(steps, &format!("OSBox wants to set the web proxy to {host}:{port}."), &format!("Set the web proxy to {host}:{port} on {service}"), undo, "The proxy settings are back to how they were.")?;
    let after = proxy_get("web", &service);
    if !after.enabled || after.server != host {
        return Err("macOS didn't keep the proxy setting.".into());
    }
    done(
        format!("Web traffic on {service} now goes through {host}:{port}{}. Say “is my proxy working” to test it, or “undo” to go back.{}", if user.is_some() { " with your login" } else { "" }, if web.auth { " (A previous proxy login can't be restored by undo.)" } else { "" }),
        "networksetup -setwebproxy/-setsecurewebproxy (admin); read back",
    )
}

fn proxy_socks(host: &str, port: u16) -> Result<Outcome, String> {
    let service = service_name(None)?;
    let before = proxy_get("socksfirewall", &service);
    let port_text = port.to_string();
    admin_change(
        vec![ns(&["-setsocksfirewallproxy", &service, host, &port_text])],
        &format!("OSBox wants to use the SOCKS proxy {host}:{port}."),
        &format!("Set the SOCKS proxy to {host}:{port} on {service}"),
        proxy_restore("socksfirewall", &service, &before),
        "The SOCKS proxy setting is back to how it was.",
    )?;
    let after = proxy_get("socksfirewall", &service);
    if !after.enabled {
        return Err("macOS didn't turn on the SOCKS proxy.".into());
    }
    done(format!("{service} now uses the SOCKS proxy {host}:{port}. Make sure the proxy (for example an SSH tunnel) is running, or the internet will stop working. Say “undo” to reverse."), "networksetup -setsocksfirewallproxy (admin); read back")
}

fn proxy_pac(url: Option<String>) -> Result<Outcome, String> {
    let url = url.ok_or("Add the script's address, for example: “use this proxy script URL http://wpad.company.com/proxy.pac”.")?;
    if url.chars().any(char::is_whitespace) {
        return Err("That script address has spaces in it; check it and try again.".into());
    }
    let service = service_name(None)?;
    let (old, was_on) = pac_get(&service);
    let undo = match old {
        Some(u) => {
            let mut s = vec![ns(&["-setautoproxyurl", &service, &u])];
            if !was_on {
                s.push(ns(&["-setautoproxystate", &service, "off"]));
            }
            s
        }
        None => vec![ns(&["-setautoproxystate", &service, "off"])],
    };
    admin_change(vec![ns(&["-setautoproxyurl", &service, &url])], "OSBox wants to use a proxy script.", &format!("Set the proxy script to {url} on {service}"), undo, "The proxy script setting is back to how it was.")?;
    let (after, on) = pac_get(&service);
    if !on || after.as_deref() != Some(url.as_str()) {
        return Err("macOS didn't keep the proxy script setting.".into());
    }
    done(format!("{service} now uses the proxy script {url}. Say “undo” to reverse."), "networksetup -setautoproxyurl (admin); read back")
}

fn proxy_auto_discover(on: bool) -> Result<Outcome, String> {
    let service = service_name(None)?;
    let before = discovery_get(&service);
    if before == on {
        return done(format!("Automatic proxy discovery is already {}.", if on { "on" } else { "off" }), "networksetup -getproxyautodiscovery");
    }
    let (state, back) = if on { ("on", "off") } else { ("off", "on") };
    admin_change(vec![ns(&["-setproxyautodiscovery", &service, state])], &format!("OSBox wants to turn automatic proxy discovery {state}."), &format!("Turned automatic proxy discovery {state} on {service}"), vec![ns(&["-setproxyautodiscovery", &service, back])], "Automatic proxy discovery is back to how it was.")?;
    if discovery_get(&service) != on {
        return Err("macOS didn't change automatic proxy discovery.".into());
    }
    done(format!("Automatic proxy discovery is now {state} for {service}. Say “undo” to reverse."), "networksetup -setproxyautodiscovery (admin); read back")
}

fn proxy_bypass(domains: &[String]) -> Result<Outcome, String> {
    let service = service_name(None)?;
    let before = bypass_get(&service);
    let mut list = before.clone();
    for d in domains {
        if !list.contains(d) {
            list.push(d.clone());
        }
    }
    if list == before {
        return done(format!("The proxy already skips {}.", domains.join(", ")), "networksetup -getproxybypassdomains");
    }
    let mut set = ns(&["-setproxybypassdomains", &service]);
    set.extend(list.iter().cloned());
    let mut undo = ns(&["-setproxybypassdomains", &service]);
    if before.is_empty() {
        undo.push("Empty".into());
    } else {
        undo.extend(before.iter().cloned());
    }
    admin_change(vec![set], "OSBox wants to change which addresses skip the proxy.", &format!("Proxy now skips {}", domains.join(", ")), vec![undo], "The proxy exceptions are back to how they were.")?;
    done(format!("The proxy is now skipped for: {}. Say “undo” to reverse.", bypass_get(&service).join(", ")), "networksetup -setproxybypassdomains (admin); read back")
}

fn proxy_off() -> Result<Outcome, String> {
    let service = service_name(None)?;
    let web = proxy_get("web", &service);
    let secure = proxy_get("secureweb", &service);
    let socks = proxy_get("socksfirewall", &service);
    let (pac, pac_on) = pac_get(&service);
    let disc = discovery_get(&service);
    if !web.enabled && !secure.enabled && !socks.enabled && !pac_on && !disc {
        return done(format!("All proxies are already off for {service}."), "networksetup -get*proxy");
    }
    let steps = vec![
        ns(&["-setwebproxystate", &service, "off"]),
        ns(&["-setsecurewebproxystate", &service, "off"]),
        ns(&["-setsocksfirewallproxystate", &service, "off"]),
        ns(&["-setautoproxystate", &service, "off"]),
        ns(&["-setproxyautodiscovery", &service, "off"]),
    ];
    let mut undo = Vec::new();
    if web.enabled {
        undo.push(ns(&["-setwebproxystate", &service, "on"]));
    }
    if secure.enabled {
        undo.push(ns(&["-setsecurewebproxystate", &service, "on"]));
    }
    if socks.enabled {
        undo.push(ns(&["-setsocksfirewallproxystate", &service, "on"]));
    }
    if pac_on {
        match &pac {
            Some(u) => undo.push(ns(&["-setautoproxyurl", &service, u])),
            None => undo.push(ns(&["-setautoproxystate", &service, "on"])),
        }
    }
    if disc {
        undo.push(ns(&["-setproxyautodiscovery", &service, "on"]));
    }
    admin_change(steps, "OSBox wants to turn off all proxies.", &format!("Turned off all proxies on {service}"), undo, "The proxy settings are back on as before.")?;
    let left = proxy_flags(&mac::cmd("/usr/sbin/scutil", &["--proxy"]).unwrap_or_default());
    done(
        if left.is_empty() {
            format!("All proxies are off for {service}. Your Mac now connects directly. Say “undo” to turn them back on.")
        } else {
            format!("Turned off the proxies on {service}, but macOS still reports: {}. A configuration profile may be setting it: say “is anything controlling my network settings”.", left.join("; "))
        },
        "networksetup -set*proxystate off (admin); scutil --proxy",
    )
}

fn proxy_who() -> Result<Outcome, String> {
    let flags = proxy_flags(&mac::cmd("/usr/sbin/scutil", &["--proxy"]).unwrap_or_default());
    let user_profiles = mac::cmd("/usr/bin/profiles", &["list"]).unwrap_or_default();
    let count = user_profiles.lines().filter(|l| l.contains("profileIdentifier")).count();
    let enrollment = mac::cmd("/usr/bin/profiles", &["status", "-type", "enrollment"]).unwrap_or_default();
    let managed = enrollment.lines().any(|l| l.contains("MDM enrollment: Yes"));
    let mut text = if flags.is_empty() {
        "No proxy is on right now.".to_string()
    } else {
        format!("Proxy settings in use: {}.", flags.join("; "))
    };
    text.push_str(&format!(
        "\n\nWho could have set it:\n  • A configuration profile: {}\n  • Device management (MDM): {}\n  • An app: VPN apps, ad-blockers, antivirus and “free VPN/download helper” apps often add a proxy.",
        if count == 0 { "none installed for your account".into() } else { format!("{count} installed for your account (see System Settings › General › Device Management)") },
        if managed { "yes: your organisation manages this Mac and may set the proxy" } else { "no" }
    ));
    if !flags.is_empty() {
        text.push_str("\n\nIf you don't recognise it: say “turn off the proxy”, then remove any app you don't trust. If it comes back, a profile or app is resetting it.");
    }
    done(text, "scutil --proxy; profiles list; profiles status -type enrollment")
}

fn backup_dir() -> Result<PathBuf, String> {
    let dir = dirs::data_dir().ok_or("No Application Support folder")?.join("osbox").join("backups");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn timestamp() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// A proxy host as macOS stores it: a name or address, never shell syntax.
fn plain_host(host: &str) -> bool {
    !host.is_empty() && host.len() <= 253 && host.chars().all(|c| c.is_ascii_alphanumeric() || ".-:[]_".contains(c))
}

fn proxy_profile_lines(web: &str, secure: &str) -> String {
    let (w, sec) = (crate::native::quote(web), crate::native::quote(secure));
    format!(
        "\n# Added by OSBox: Terminal tools use the macOS proxy\nexport HTTP_PROXY={w}\nexport HTTPS_PROXY={sec}\nexport http_proxy={w}\nexport https_proxy={sec}\nexport NO_PROXY='localhost,127.0.0.1,.local'\nexport no_proxy='localhost,127.0.0.1,.local'\n"
    )
}

fn proxy_dev() -> Result<Outcome, String> {
    let service = service_name(None)?;
    let web = proxy_get("web", &service);
    let secure = proxy_get("secureweb", &service);
    // The values go into a shell file, so only a plain host name and port are used.
    if [&web, &secure].iter().any(|p| p.enabled && !p.server.is_empty() && (!plain_host(&p.server) || !p.port.chars().all(|c| c.is_ascii_digit()))) {
        return Err("The proxy address set in macOS has unusual characters, so OSBox won't copy it into Terminal's settings. Check it in System Settings › Network › Details › Proxies.".into());
    }
    let pick = |p: &ProxyState| (p.enabled && !p.server.is_empty()).then(|| format!("http://{}:{}", p.server, p.port));
    let Some(web_url) = pick(&web).or_else(|| pick(&secure)) else {
        let (pac, on) = pac_get(&service);
        return Err(if on {
            format!("macOS uses a proxy script ({}), which Terminal tools can't read. Ask IT for the proxy's address and port, then say “use proxy <address> port <number>”.", pac.unwrap_or_default())
        } else {
            "macOS has no web proxy set, so there's nothing to copy. Set one first: “use proxy proxy.company.com port 8080”.".into()
        });
    };
    let secure_url = pick(&secure).unwrap_or_else(|| web_url.clone());
    let profile = files::home().join(".zprofile");
    let existing = std::fs::read_to_string(&profile).unwrap_or_default();
    if existing.contains(&format!("HTTP_PROXY={}", crate::native::quote(&web_url))) || existing.contains(&format!("HTTP_PROXY=\"{web_url}\"")) {
        return done(format!("Terminal tools already use {web_url} (set in ~/.zprofile)."), "read ~/.zprofile");
    }
    let mut undo: Vec<Vec<String>> = Vec::new();
    if profile.exists() {
        let backup = backup_dir()?.join(format!("zprofile-{}", timestamp()));
        std::fs::copy(&profile, &backup).map_err(|e| e.to_string())?;
        undo.push(vec!["/bin/cp".into(), backup.to_string_lossy().into_owned(), profile.to_string_lossy().into_owned()]);
    } else {
        undo.push(vec!["/bin/rm".into(), "-f".into(), profile.to_string_lossy().into_owned()]);
    }
    let mut text = existing.clone();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&proxy_profile_lines(&web_url, &secure_url));
    std::fs::write(&profile, text).map_err(|e| e.to_string())?;
    let has_git = mac::cmd("/usr/bin/xcode-select", &["-p"]).is_ok();
    let mut git_note = String::new();
    if has_git {
        let old = mac::cmd("/usr/bin/git", &["config", "--global", "--get", "http.proxy"]).ok().filter(|s| !s.is_empty());
        if mac::cmd("/usr/bin/git", &["config", "--global", "http.proxy", &web_url]).is_ok() {
            undo.push(match old {
                Some(o) => argv(&["/usr/bin/git", "config", "--global", "http.proxy", &o]),
                None => argv(&["/usr/bin/git", "config", "--global", "--unset", "http.proxy"]),
            });
            git_note = " git uses it too (git config --global http.proxy).".into();
        }
    }
    journal::record("network", &format!("Made Terminal tools use the proxy {web_url}"), undo_value(&undo, false, "Terminal tools no longer use the proxy."))?;
    done(
        format!("Done. New Terminal windows send npm, curl, pip and other tools through {web_url}.{git_note} Close old Terminal windows and open a new one. Say “undo” to reverse."),
        "appended HTTP(S)_PROXY to ~/.zprofile (backup kept); git config --global http.proxy",
    )
}

fn proxy_test() -> Result<Outcome, String> {
    let service = service_name(None)?;
    let web = proxy_get("web", &service);
    let (pac, pac_on) = pac_get(&service);
    let url = "http://captive.apple.com/hotspot-detect.html";
    let direct = exec("/usr/bin/curl", &["-s", "-m", "8", "--noproxy", "*", url], 12).map(|o| o.stdout.contains("Success")).unwrap_or(false);
    if !web.enabled || web.server.is_empty() {
        return done(
            format!(
                "No web proxy is set{}. Direct connection: {}.",
                if pac_on { format!(" (a proxy script is in use: {}; OSBox can't test scripts directly)", pac.unwrap_or_default()) } else { String::new() },
                if direct { "works" } else { "doesn't work" }
            ),
            "curl direct",
        );
    }
    let proxy = format!("http://{}:{}", web.server, web.port);
    let via = exec("/usr/bin/curl", &["-s", "-m", "8", "-x", &proxy, url], 12).ok();
    let via_ok = via.as_ref().is_some_and(|o| o.stdout.contains("Success"));
    let text = match (via_ok, direct) {
        (true, _) => format!("The proxy {proxy} works: pages load through it."),
        (false, true) => format!("The proxy {proxy} is NOT working, but the internet works without it. If you're not on the network that needs this proxy, say “turn off the proxy”."),
        (false, false) => format!("Neither the proxy {proxy} nor a direct connection works. Say “my internet isn't working” to check the connection first."),
    };
    done(text, format!("curl -x {proxy} vs --noproxy"))
}

fn proxy_per_location() -> Result<Outcome, String> {
    let list = networksetup(&["-listlocations"]).unwrap_or_default();
    let current = networksetup(&["-getcurrentlocation"]).unwrap_or_default();
    done(
        format!(
            "macOS does this with “network setups” (called Locations): each one keeps its own proxy settings.\n\n  1. Say “create a Office setup”\n  2. Say “switch to Office network settings”, then “use proxy proxy.company.com port 8080”\n  3. At home, say “switch to Automatic network settings” (no proxy)\n\nYour setups now: {} (active: {}).",
            list.lines().collect::<Vec<_>>().join(", "),
            current.trim()
        ),
        "networksetup -listlocations; -getcurrentlocation",
    )
}

// ---------- 6.5 DNS and hosts ----------

fn flush_dns() -> Result<Outcome, String> {
    admin_change(
        vec![argv(&["/usr/bin/dscacheutil", "-flushcache"]), argv(&["/usr/bin/killall", "-HUP", "mDNSResponder"])],
        "OSBox wants to clear the DNS cache.",
        "Cleared the DNS cache",
        vec![],
        "",
    )?;
    done("Cleared your Mac's DNS cache: it will look up website addresses fresh. Reload the page that wasn't working (you may need to quit and reopen the browser).", "dscacheutil -flushcache; killall -HUP mDNSResponder (admin)")
}

fn dns_label(ip: &str) -> &'static str {
    match ip {
        "1.1.1.1" | "1.0.0.1" | "2606:4700:4700::1111" | "2606:4700:4700::1001" => " (Cloudflare)",
        "8.8.8.8" | "8.8.4.4" | "2001:4860:4860::8888" | "2001:4860:4860::8844" => " (Google)",
        "9.9.9.9" | "149.112.112.112" => " (Quad9)",
        "208.67.222.222" | "208.67.220.220" => " (OpenDNS)",
        _ => "",
    }
}

/// Nameservers of the first (default) resolver in `scutil --dns`.
fn parse_scutil_dns(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_first = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("resolver #") {
            if in_first {
                break;
            }
            in_first = t == "resolver #1";
        } else if in_first {
            if let Some(v) = t.strip_prefix("nameserver[").and_then(|r| r.split_once(": ")).map(|(_, v)| v.trim().to_string()) {
                out.push(v);
            }
        }
    }
    out
}

fn manual_dns(service: &str) -> Vec<String> {
    let text = networksetup(&["-getdnsservers", service]).unwrap_or_default();
    if text.starts_with("There aren't any") {
        vec![]
    } else {
        text.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
    }
}

fn dns_show() -> Result<Outcome, String> {
    let service = service_name(None)?;
    let used = parse_scutil_dns(&mac::cmd("/usr/sbin/scutil", &["--dns"])?);
    let manual = manual_dns(&service);
    let list = used.iter().map(|s| format!("  • {s}{}", dns_label(s))).collect::<Vec<_>>().join("\n");
    let source = if manual.is_empty() { "They come automatically from your router or network." } else { "You (or an app) set them by hand on this connection. Say “reset dns to default” to go back to automatic." };
    done(
        if used.is_empty() { "Your Mac has no DNS servers right now (it's probably offline).".to_string() } else { format!("Your Mac looks up website names using:\n{list}\n\n{source}") },
        "scutil --dns; networksetup -getdnsservers",
    )
}

fn dns_set(servers: &[String]) -> Result<Outcome, String> {
    for s in servers {
        if s.parse::<std::net::IpAddr>().is_err() {
            return Err(format!("“{s}” isn't a DNS server address."));
        }
    }
    let service = service_name(None)?;
    let before = manual_dns(&service);
    if before == servers {
        return done(if servers.is_empty() { format!("{service} already uses automatic DNS.") } else { format!("{service} already uses {}.", servers.join(", ")) }, "networksetup -getdnsservers");
    }
    let mut set = ns(&["-setdnsservers", &service]);
    if servers.is_empty() {
        set.push("Empty".into());
    } else {
        set.extend(servers.iter().cloned());
    }
    let mut undo = ns(&["-setdnsservers", &service]);
    if before.is_empty() {
        undo.push("Empty".into());
    } else {
        undo.extend(before.iter().cloned());
    }
    let label = if servers.is_empty() { "automatic DNS from the router".to_string() } else { servers.iter().map(|s| format!("{s}{}", dns_label(s))).collect::<Vec<_>>().join(", ") };
    admin_change(vec![set], "OSBox wants to change your DNS servers.", &format!("Set DNS on {service} to {label}"), vec![undo], "DNS servers are back to how they were.")?;
    if manual_dns(&service) != servers {
        return Err("macOS didn't keep the DNS setting.".into());
    }
    done(format!("{service} now uses {label}. Say “undo” to go back."), "networksetup -setdnsservers (admin); read back")
}

fn lookup(host: &str) -> Result<Outcome, String> {
    let text = mac::cmd("/usr/bin/dscacheutil", &["-q", "host", "-a", "name", host]).unwrap_or_default();
    let mut v4: Vec<String> = text.lines().filter_map(|l| l.strip_prefix("ip_address: ")).map(str::to_string).collect();
    let mut v6: Vec<String> = text.lines().filter_map(|l| l.strip_prefix("ipv6_address: ")).map(str::to_string).collect();
    v4.dedup();
    v6.dedup();
    if v4.is_empty() && v6.is_empty() {
        return done(format!("{host} couldn't be found. Check the spelling; if every site fails, say “some sites won't open”."), format!("dscacheutil -q host -a name {host}"));
    }
    done(
        format!("{host} is at {}{}.", v4.join(", "), if v6.is_empty() { String::new() } else { format!(" (IPv6: {})", v6.join(", ")) }),
        format!("dscacheutil -q host -a name {host}"),
    )
}

fn dns_problem() -> Result<Outcome, String> {
    let by_number = ping_once("1.1.1.1") || ping_once("8.8.8.8");
    let names = ["apple.com", "google.com", "wikipedia.org"];
    let resolved: Vec<&str> = names.iter().copied().filter(|n| mac::cmd("/usr/bin/dscacheutil", &["-q", "host", "-a", "name", n]).is_ok_and(|t| t.contains("ip_address"))).collect();
    let text = match (by_number, resolved.len()) {
        (false, _) => "Your Mac can't reach the internet at all, so it isn't only DNS. Say “my internet isn't working”.".to_string(),
        (true, 0) => "Yes, DNS is the problem: the internet works by number, but no website names can be looked up. Say “flush dns”, and if that doesn't help, “use cloudflare dns”.".into(),
        (true, n) if n < names.len() => format!("DNS partly works ({n} of {} names found). Say “flush dns”; if it continues, “use cloudflare dns”.", names.len()),
        _ => "DNS works fine: names and the internet both work. If some sites still fail, they may be down (“is <site> down”), blocked in your hosts file (“show my hosts file”), or affected by a proxy or VPN.".into(),
    };
    done(text, "ping 1.1.1.1; dscacheutil -q host apple.com/google.com/wikipedia.org")
}

fn hosts_show() -> Result<Outcome, String> {
    let text = std::fs::read_to_string("/etc/hosts").map_err(|e| e.to_string())?;
    let entries = hosts_entries(&text);
    let defaults = ["localhost", "broadcasthost"];
    let custom: Vec<&(String, String)> = entries.iter().filter(|(_, h)| !defaults.contains(&h.as_str())).collect();
    done(
        if custom.is_empty() {
            "Your hosts file has only the standard entries (localhost). Nothing is blocked or redirected.".to_string()
        } else {
            format!(
                "Your hosts file redirects these names:\n{}\n\n0.0.0.0 or 127.0.0.1 means the site is blocked on this Mac. Say “unblock <site>” to remove one.",
                custom.iter().map(|(ip, h)| format!("  • {h} → {ip}{}", if ip == "0.0.0.0" || ip == "127.0.0.1" || ip == "::1" { " (blocked)" } else { "" })).collect::<Vec<_>>().join("\n")
            )
        },
        "read /etc/hosts",
    )
}

/// (address, name) pairs from a hosts file, ignoring comments.
fn hosts_entries(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        let mut parts = line.split_whitespace();
        if let Some(ip) = parts.next() {
            for name in parts {
                out.push((ip.to_string(), name.to_string()));
            }
        }
    }
    out
}

fn valid_site(s: &str) -> Result<(), String> {
    if looks_domain(s) && s.len() < 200 {
        Ok(())
    } else {
        Err(format!("“{s}” doesn't look like a website name (for example facebook.com)."))
    }
}

fn hosts_backup_steps() -> (String, Vec<Vec<String>>) {
    let backup = format!("/etc/hosts.osbox-{}", timestamp());
    let undo = vec![argv(&["/bin/cp", &backup, "/etc/hosts"]), argv(&["/usr/bin/dscacheutil", "-flushcache"]), argv(&["/usr/bin/killall", "-HUP", "mDNSResponder"])];
    (backup, undo)
}

fn block_site(site: &str) -> Result<Outcome, String> {
    valid_site(site)?;
    let current = std::fs::read_to_string("/etc/hosts").unwrap_or_default();
    if hosts_entries(&current).iter().any(|(ip, h)| h == site && (ip == "0.0.0.0" || ip == "127.0.0.1")) {
        return done(format!("{site} is already blocked on this Mac."), "read /etc/hosts");
    }
    let (backup, undo) = hosts_backup_steps();
    let line = format!(
        "{} && {{ [ -z \"$(/usr/bin/tail -c1 /etc/hosts)\" ] || echo >> /etc/hosts; }} && printf '%s\\n' {} {} >> /etc/hosts && /usr/bin/dscacheutil -flushcache && /usr/bin/killall -HUP mDNSResponder",
        shell_line(&[argv(&["/bin/cp", "/etc/hosts", &backup])]),
        crate::native::quote(&format!("0.0.0.0 {site} # blocked by OSBox")),
        crate::native::quote(&format!("0.0.0.0 www.{site} # blocked by OSBox")),
    );
    admin_raw(&line, &format!("OSBox wants to block {site} on this Mac."))?;
    journal::record("network", &format!("Blocked {site} in /etc/hosts"), undo_value(&undo, true, &format!("{site} is no longer blocked.")))?;
    let after = std::fs::read_to_string("/etc/hosts").unwrap_or_default();
    if !hosts_entries(&after).iter().any(|(_, h)| h == site) {
        return Err("macOS didn't save the change to /etc/hosts.".into());
    }
    done(format!("Blocked {site} and www.{site} on this Mac. Quit and reopen your browser for it to take effect (browsers using “secure DNS” may ignore it). Say “unblock {site}” or “undo” to reverse."), "append to /etc/hosts (admin, backup kept); flush DNS")
}

/// Runs a fixed shell line as administrator (only for lines built from quoted values).
fn admin_raw(line: &str, why: &str) -> Result<String, String> {
    let script = format!("do shell script \"{}\" with administrator privileges with prompt \"{}\"", applescript_string(line), applescript_string(why));
    exec_ok("/usr/bin/osascript", &["-e", &script], 300).map_err(|e| admin_error(mac::osa_error(e, "System Events")))
}

fn unblock_site(site: &str) -> Result<Outcome, String> {
    valid_site(site)?;
    let current = std::fs::read_to_string("/etc/hosts").unwrap_or_default();
    let matches = |h: &str| h == site || h == format!("www.{site}");
    if !hosts_entries(&current).iter().any(|(_, h)| matches(h)) {
        return done(format!("{site} isn't in your hosts file, so this Mac isn't blocking it. If it still won't open, it may be blocked by your router, a browser extension, Screen Time or a parental control app."), "read /etc/hosts");
    }
    let (backup, undo) = hosts_backup_steps();
    let escaped = site.replace('.', "\\.");
    // Only OSBox's own block lines; other entries for the same name are kept.
    let pattern = format!("/^0\\.0\\.0\\.0[[:space:]]+(www\\.)?{escaped}[[:space:]]+# blocked by OSBox$/d");
    let steps = vec![
        argv(&["/bin/cp", "/etc/hosts", &backup]),
        argv(&["/usr/bin/sed", "-i", "", "-E", &pattern, "/etc/hosts"]),
        argv(&["/usr/bin/dscacheutil", "-flushcache"]),
        argv(&["/usr/bin/killall", "-HUP", "mDNSResponder"]),
    ];
    admin_change(steps, &format!("OSBox wants to unblock {site}."), &format!("Unblocked {site} in /etc/hosts"), undo, &format!("{site} is blocked again."))?;
    let after = std::fs::read_to_string("/etc/hosts").unwrap_or_default();
    if hosts_entries(&after).iter().any(|(_, h)| matches(h)) {
        return Err(format!("{site} is still in /etc/hosts; it may be listed in an unusual way. Say “show my hosts file”."));
    }
    done(format!("Unblocked {site}. Quit and reopen your browser. Say “undo” to block it again."), "sed -i '' /etc/hosts (admin, backup kept); flush DNS")
}

fn search_domains(domains: &[String]) -> Result<Outcome, String> {
    let service = service_name(None)?;
    let text = networksetup(&["-getsearchdomains", &service]).unwrap_or_default();
    let before: Vec<String> = if text.starts_with("There aren't any") { vec![] } else { text.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect() };
    if domains.is_empty() {
        return done(
            if before.is_empty() { format!("{service} has no search domains. To add one, say “add company.local search domain”.") } else { format!("Search domains on {service}: {}.", before.join(", ")) },
            "networksetup -getsearchdomains",
        );
    }
    let mut list = before.clone();
    for d in domains {
        if !list.contains(d) {
            list.push(d.clone());
        }
    }
    let mut set = ns(&["-setsearchdomains", &service]);
    set.extend(list.iter().cloned());
    let mut undo = ns(&["-setsearchdomains", &service]);
    if before.is_empty() {
        undo.push("Empty".into());
    } else {
        undo.extend(before.iter().cloned());
    }
    admin_change(vec![set], "OSBox wants to change your search domains.", &format!("Added search domain {} on {service}", domains.join(", ")), vec![undo], "Search domains are back to how they were.")?;
    done(format!("Search domains on {service}: {}. Short names like “intranet” now also try those domains. Say “undo” to reverse.", list.join(", ")), "networksetup -setsearchdomains (admin)")
}

// ---------- 6.6 VPN ----------

#[derive(Debug, PartialEq)]
struct Vpn {
    name: String,
    status: String,
    connected: bool,
    kind: String,
}

fn vpn_entries() -> Vec<Vpn> {
    parse_vpns(&mac::cmd("/usr/sbin/scutil", &["--nc", "list"]).unwrap_or_default())
}

fn parse_vpns(text: &str) -> Vec<Vpn> {
    let mut out = Vec::new();
    for line in text.lines() {
        let Some(open) = line.find('(') else { continue };
        let Some(close) = line[open..].find(')').map(|c| c + open) else { continue };
        let status = line[open + 1..close].to_string();
        let (Some(q1), Some(q2)) = (line.find('"'), line.rfind('"')) else { continue };
        if q2 <= q1 {
            continue;
        }
        let name = line[q1 + 1..q2].to_string();
        let kind = line[q2 + 1..].trim().trim_matches(|c| c == '[' || c == ']').to_string();
        out.push(Vpn { connected: status == "Connected", name, status, kind });
    }
    out
}

fn vpn_list() -> Result<Outcome, String> {
    let list = vpn_entries();
    if list.is_empty() {
        return done("No VPNs are set up in macOS. If you use a VPN app (NordVPN, Cisco, GlobalProtect…), it may manage its own connection: open the app. To add a company VPN, say “set up my company VPN”.", "scutil --nc list");
    }
    done(
        format!("VPNs on this Mac:\n{}\n\nSay “connect <name> vpn” or “turn off vpn”.", list.iter().map(|v| format!("  • {}: {}{}", v.name, v.status.to_lowercase(), if v.kind.is_empty() { String::new() } else { format!(" ({})", v.kind) })).collect::<Vec<_>>().join("\n")),
        "scutil --nc list",
    )
}

fn pick_vpn<'a>(list: &'a [Vpn], name: Option<&str>, connecting: bool) -> Result<&'a Vpn, String> {
    if list.is_empty() {
        return Err("No VPNs are set up in macOS. If you use a VPN app, open it instead (for example “connect NordVPN”).".into());
    }
    if let Some(n) = name {
        let n = n.to_lowercase();
        let hits: Vec<&Vpn> = list.iter().filter(|v| v.name.to_lowercase().contains(&n) || n.contains(&v.name.to_lowercase())).collect();
        return match hits.len() {
            1 => Ok(hits[0]),
            0 => Err(format!("No VPN called “{n}”. Your VPNs: {}.", list.iter().map(|v| v.name.as_str()).collect::<Vec<_>>().join(", "))),
            _ => Err(format!("Several VPNs match “{n}”: {}. Say the full name.", hits.iter().map(|v| v.name.as_str()).collect::<Vec<_>>().join(", "))),
        };
    }
    let candidates: Vec<&Vpn> = if connecting { list.iter().collect() } else { list.iter().filter(|v| v.connected || v.status == "Connecting").collect() };
    match candidates.len() {
        1 => Ok(candidates[0]),
        0 if !connecting => Err("No VPN is connected right now.".into()),
        _ => Err(format!("Which VPN? You have: {}. Say for example “connect {} vpn”.", list.iter().map(|v| v.name.as_str()).collect::<Vec<_>>().join(", "), list[0].name)),
    }
}

fn vpn_connect(name: Option<&str>, on: bool) -> Result<Outcome, String> {
    let list = vpn_entries();
    if on && name.is_some() && !list.iter().any(|v| v.name.to_lowercase().contains(&name.unwrap_or_default().to_lowercase())) {
        if let Some(app) = name.and_then(mac::find_app) {
            mac::open_path(&app, true)?;
            return done(format!("“{}” isn't a VPN set up in macOS, so I opened the {} app: connect from there.", name.unwrap_or_default(), app.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()), "open -a <vpn app>");
        }
    }
    let vpn = pick_vpn(&list, name, on)?;
    if vpn.connected == on {
        return done(format!("{} is already {}.", vpn.name, if on { "connected" } else { "disconnected" }), "scutil --nc list");
    }
    let verb = if on { "start" } else { "stop" };
    mac::cmd("/usr/sbin/scutil", &["--nc", verb, &vpn.name]).map_err(|e| format!("macOS couldn't {verb} {}: {e}", vpn.name))?;
    let mut status = String::new();
    for _ in 0..24 {
        thread::sleep(Duration::from_millis(500));
        status = mac::cmd("/usr/sbin/scutil", &["--nc", "status", &vpn.name]).unwrap_or_default().lines().next().unwrap_or("").to_string();
        if (on && status == "Connected") || (!on && status == "Disconnected") {
            break;
        }
    }
    let back = if on { "stop" } else { "start" };
    journal::record("network", &format!("{} VPN “{}”", if on { "Connected" } else { "Disconnected" }, vpn.name), undo_value(&[argv(&["/usr/sbin/scutil", "--nc", back, &vpn.name])], false, &format!("VPN “{}” is {} again.", vpn.name, if on { "disconnected" } else { "connected" })))?;
    done(
        match (on, status.as_str()) {
            (true, "Connected") => format!("Connected to {}. Say “turn off vpn” to disconnect.", vpn.name),
            (false, "Disconnected") => format!("Disconnected from {}.", vpn.name),
            (true, s) => format!("Asked {} to connect; it's “{}”. If it asks for a password or code, enter it in the window that appears.", vpn.name, s.to_lowercase()),
            (false, s) => format!("Asked {} to disconnect; it's “{}”.", vpn.name, s.to_lowercase()),
        },
        format!("scutil --nc {verb} <name>; scutil --nc status"),
    )
}

fn vpn_status() -> Result<Outcome, String> {
    let list = vpn_entries();
    let on: Vec<&Vpn> = list.iter().filter(|v| v.connected).collect();
    let (_, iface) = default_route();
    let tunnel = iface.as_deref().is_some_and(|i| i.starts_with("utun") || i.starts_with("ipsec") || i.starts_with("ppp"));
    let text = if !on.is_empty() {
        format!("Yes, you're on VPN: {}.", on.iter().map(|v| v.name.as_str()).collect::<Vec<_>>().join(", "))
    } else if tunnel {
        "Your internet traffic goes through a VPN tunnel, probably from a VPN app (it isn't one of the VPNs set up in macOS).".into()
    } else {
        "No, you're not on a VPN.".into()
    };
    done(text, "scutil --nc list; route -n get default")
}

fn vpn_trouble() -> Result<Outcome, String> {
    let list = vpn_entries();
    let on: Vec<&Vpn> = list.iter().filter(|v| v.connected).collect();
    let (_, iface) = default_route();
    let dns = parse_scutil_dns(&mac::cmd("/usr/sbin/scutil", &["--dns"]).unwrap_or_default());
    let all_through = iface.as_deref().is_some_and(|i| i.starts_with("utun") || i.starts_with("ipsec") || i.starts_with("ppp"));
    if on.is_empty() && !all_through {
        return done("No VPN is connected right now, so it isn't the cause at the moment. Connect it and ask again while the problem happens.", "scutil --nc list");
    }
    done(
        format!(
            "While on VPN{}:\n  • All internet traffic goes through the VPN: {}\n  • Website names are looked up by: {}\n\nWhat to try: turn the VPN off (“turn off vpn”) and reload the site. If it works then, the VPN blocks or slows it: ask your VPN provider/IT to allow it, or use “split tunnel” if they offer it. If the sites fail only by name, say “flush dns”.",
            if on.is_empty() { String::new() } else { format!(" ({})", on.iter().map(|v| v.name.as_str()).collect::<Vec<_>>().join(", ")) },
            if all_through { "yes" } else { "no (only company addresses use it)" },
            if dns.is_empty() { "unknown".into() } else { dns.iter().map(|d| format!("{d}{}", dns_label(d))).collect::<Vec<_>>().join(", ") }
        ),
        "scutil --nc list; route -n get default; scutil --dns",
    )
}

fn vpn_app(vendor: &str) -> Result<Outcome, String> {
    let names: &[&str] = match vendor {
        "nordvpn" => &["nordvpn"],
        "expressvpn" => &["expressvpn"],
        "surfshark" => &["surfshark"],
        "protonvpn" | "proton vpn" => &["proton vpn", "protonvpn"],
        "mullvad" => &["mullvad vpn", "mullvad"],
        "tunnelblick" => &["tunnelblick"],
        "globalprotect" => &["globalprotect"],
        "anyconnect" | "cisco" => &["cisco secure client", "cisco anyconnect secure mobility client", "cisco"],
        "forticlient" => &["forticlient"],
        "windscribe" => &["windscribe"],
        "tailscale" => &["tailscale"],
        "wireguard" => &["wireguard"],
        "openvpn" => &["openvpn connect", "openvpn"],
        "cyberghost" => &["cyberghost vpn", "cyberghost"],
        "pia" => &["private internet access"],
        "zscaler" => &["zscaler"],
        "warp" => &["cloudflare warp"],
        other => return Err(format!("I don't know the VPN app “{other}”.")),
    };
    let Some(path) = names.iter().find_map(|n| mac::find_app(n)) else {
        return Err(format!("The {vendor} app isn't installed on this Mac. Download it from the provider's website or the App Store, then ask again."));
    };
    mac::open_path(&path, true)?;
    let shown = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    done(format!("Opened {shown}. VPN apps manage their own connection: click Connect (or Quick Connect) in its window or in its menu bar icon. Say “am I on vpn” afterwards to check."), format!("open -a {}", path.display()))
}

// ---------- 6.7 Locations ----------

fn locations() -> Vec<String> {
    networksetup(&["-listlocations"]).unwrap_or_default().lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
}

fn current_location() -> Option<String> {
    networksetup(&["-getcurrentlocation"]).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn loc_list() -> Result<Outcome, String> {
    let list = locations();
    let current = current_location().unwrap_or_default();
    done(
        format!("Your network setups (macOS calls them Locations):\n{}\n\nSay “switch to <name> network settings” to change.", list.iter().map(|l| format!("  • {l}{}", if *l == current { "  ← active" } else { "" })).collect::<Vec<_>>().join("\n")),
        "networksetup -listlocations; -getcurrentlocation",
    )
}

fn loc_current() -> Result<Outcome, String> {
    let current = current_location().ok_or("Couldn't read the active network setup.")?;
    done(format!("The active network setup is “{current}”{}.", if current == "Automatic" { " (the standard one)" } else { "" }), "networksetup -getcurrentlocation")
}

fn loc_switch(name: &str) -> Result<Outcome, String> {
    let list = locations();
    let lower = name.to_lowercase();
    let target = list.iter().find(|l| l.to_lowercase() == lower).or_else(|| list.iter().find(|l| l.to_lowercase().starts_with(&lower))).cloned().ok_or_else(|| format!("There's no network setup called “{name}”. You have: {}. Say “create a {name} setup” to make one.", list.join(", ")))?;
    let previous = current_location().unwrap_or_else(|| "Automatic".into());
    if previous == target {
        return done(format!("“{target}” is already active."), "networksetup -getcurrentlocation");
    }
    let admin_used = match mac::cmd("/usr/sbin/scselect", &[&target]) {
        Ok(_) => false,
        Err(_) => {
            admin(&[ns(&["-switchtolocation", &target])], &format!("OSBox wants to switch to the {target} network setup."))?;
            true
        }
    };
    thread::sleep(Duration::from_millis(800));
    let undo = if admin_used { ns(&["-switchtolocation", &previous]) } else { argv(&["/usr/sbin/scselect", &previous]) };
    journal::record("network", &format!("Switched network setup from “{previous}” to “{target}”"), undo_value(&[undo], admin_used, &format!("Back on the “{previous}” network setup.")))?;
    let now = current_location().unwrap_or_default();
    if now != target {
        return Err(format!("macOS still shows “{now}” as active."));
    }
    done(format!("Switched to “{target}”. Say “undo” to go back to “{previous}”."), if admin_used { "networksetup -switchtolocation (admin)" } else { "scselect <name>" })
}

fn loc_create(name: &str) -> Result<Outcome, String> {
    if name.trim().is_empty() || name.len() > 60 {
        return Err("Give the setup a short name, for example “create a Home setup”.".into());
    }
    if locations().iter().any(|l| l.eq_ignore_ascii_case(name)) {
        return done(format!("A network setup called “{name}” already exists. Say “switch to {name} network settings” to use it."), "networksetup -listlocations");
    }
    admin_change(
        vec![ns(&["-createlocation", name, "populate"])],
        &format!("OSBox wants to create the {name} network setup."),
        &format!("Created network setup “{name}”"),
        vec![ns(&["-deletelocation", name])],
        &format!("Deleted the “{name}” network setup."),
    )?;
    if !locations().iter().any(|l| l == name) {
        return Err("macOS didn't create the setup.".into());
    }
    done(format!("Created the network setup “{name}” with all your connections and no proxy. It isn't active yet: say “switch to {name} network settings”, then change its proxy or DNS. “undo” deletes it."), "networksetup -createlocation <name> populate (admin)")
}

// ---------- 6.8 Security and privacy ----------

/// Per-process (name, bytes in, bytes out) from one nettop CSV block.
fn parse_nettop(text: &str, last_block: bool) -> Vec<(String, u64, u64)> {
    let blocks: Vec<&str> = text.split(",bytes_in,bytes_out,").collect();
    let block = if last_block { blocks.last().copied().unwrap_or("") } else { blocks.get(1).copied().unwrap_or("") };
    let mut totals: Vec<(String, u64, u64)> = Vec::new();
    for line in block.lines() {
        let cols: Vec<&str> = line.split(',').collect();
        if cols.len() < 3 || cols[0].is_empty() {
            continue;
        }
        let name = cols[0].rsplit_once('.').map(|(n, pid)| if pid.chars().all(|c| c.is_ascii_digit()) { n } else { cols[0] }).unwrap_or(cols[0]);
        let (i, o) = (cols[1].trim().parse::<u64>().unwrap_or(0), cols[2].trim().parse::<u64>().unwrap_or(0));
        match totals.iter_mut().find(|t| t.0 == name) {
            Some(t) => {
                t.1 += i;
                t.2 += o;
            }
            None => totals.push((name.to_string(), i, o)),
        }
    }
    totals.sort_by_key(|t| std::cmp::Reverse(t.1 + t.2));
    totals
}

fn friendly_process(name: &str) -> String {
    match name {
        "mDNSResponder" => "mDNSResponder (macOS name lookups)".into(),
        "apsd" => "apsd (Apple notifications)".into(),
        "nsurlsessiond" => "nsurlsessiond (background downloads: updates, iCloud)".into(),
        "cloudd" | "bird" => format!("{name} (iCloud sync)"),
        "softwareupdated" => "softwareupdated (macOS updates)".into(),
        "photolibraryd" | "cloudphotod" => format!("{name} (iCloud Photos)"),
        "com.apple.WebKit.Networking" => "Safari / web views".into(),
        "trustd" => "trustd (security certificate checks)".into(),
        other => other.to_string(),
    }
}

fn net_apps(now: bool) -> Result<Outcome, String> {
    let args: &[&str] = if now { &["-P", "-L", "2", "-d", "-s", "1", "-n", "-x", "-J", "bytes_in,bytes_out"] } else { &["-P", "-L", "1", "-n", "-x", "-J", "bytes_in,bytes_out"] };
    let text = mac::cmd("/usr/bin/nettop", args).map_err(|e| format!("Couldn't read network activity ({e})."))?;
    let rows: Vec<(String, u64, u64)> = parse_nettop(&text, now).into_iter().filter(|r| r.1 + r.2 > 0).take(10).collect();
    if rows.is_empty() {
        return done(if now { "Nothing is using the network right now." } else { "No app has used the network yet." }, "nettop");
    }
    let lines: Vec<String> = rows.iter().map(|(n, i, o)| {
        if now {
            format!("  • {}: ↓ {}/s  ↑ {}/s", friendly_process(n), files::size(*i), files::size(*o))
        } else {
            format!("  • {}: ↓ {}  ↑ {}", friendly_process(n), files::size(*i), files::size(*o))
        }
    }).collect();
    done(
        if now {
            format!("Using the network right now (last second):\n{}", lines.join("\n"))
        } else {
            format!("Most data used, since each app started:\n{}\n\n(↓ downloaded, ↑ uploaded. Apps you quit are no longer counted.)", lines.join("\n"))
        },
        format!("nettop {}", args.join(" ")),
    )
}

fn firewall_state() -> (Option<bool>, Option<bool>) {
    let global = mac::cmd(FIREWALL, &["--getglobalstate"]).ok().map(|t| t.contains("enabled") || t.contains("State = 1") || t.contains("State = 2"));
    let stealth = mac::cmd(FIREWALL, &["--getstealthmode"]).ok().map(|t| t.contains(" on") || t.contains("enabled"));
    (global, stealth)
}

fn firewall_status() -> Result<Outcome, String> {
    let (global, stealth) = firewall_state();
    let global = global.ok_or("Couldn't read the firewall state.")?;
    done(
        format!(
            "The firewall is {}.{}",
            if global { "on: apps must be allowed before others can connect to them" } else { "off. That's the macOS default and usually fine at home; on public Wi-Fi say “turn on firewall”" },
            match stealth { Some(true) => " Stealth mode is on (your Mac ignores probes).", Some(false) if global => " Stealth mode is off.", _ => "" }
        ),
        "socketfilterfw --getglobalstate --getstealthmode",
    )
}

fn firewall_set(on: bool) -> Result<Outcome, String> {
    let (before, _) = firewall_state();
    if before == Some(on) {
        return done(format!("The firewall is already {}.", if on { "on" } else { "off" }), "socketfilterfw --getglobalstate");
    }
    let (state, back) = if on { ("on", "off") } else { ("off", "on") };
    admin_change(vec![argv(&[FIREWALL, "--setglobalstate", state])], &format!("OSBox wants to turn the firewall {state}."), &format!("Turned the firewall {state}"), vec![argv(&[FIREWALL, "--setglobalstate", back])], &format!("The firewall is {back} again."))?;
    if firewall_state().0 != Some(on) {
        return Err("macOS didn't change the firewall. Use System Settings › Network › Firewall.".into());
    }
    done(format!("The firewall is now {state}. Say “undo” to reverse."), "socketfilterfw --setglobalstate (admin); read back")
}

fn stealth_set(on: bool) -> Result<Outcome, String> {
    let (_, before) = firewall_state();
    if before == Some(on) {
        return done(format!("Stealth mode is already {}.", if on { "on" } else { "off" }), "socketfilterfw --getstealthmode");
    }
    let (state, back) = if on { ("on", "off") } else { ("off", "on") };
    admin_change(vec![argv(&[FIREWALL, "--setstealthmode", state])], &format!("OSBox wants to turn stealth mode {state}."), &format!("Turned stealth mode {state}"), vec![argv(&[FIREWALL, "--setstealthmode", back])], &format!("Stealth mode is {back} again."))?;
    let (global, after) = firewall_state();
    if after != Some(on) {
        return Err("macOS didn't change stealth mode.".into());
    }
    done(
        format!("Stealth mode is now {state}.{} Say “undo” to reverse.", if on && global == Some(false) { " Note: the firewall itself is off; say “turn on firewall” for full protection." } else { "" }),
        "socketfilterfw --setstealthmode (admin); read back",
    )
}

/// (app path, allowed) from `socketfilterfw --listapps`.
fn parse_listapps(text: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mut pending: Option<String> = None;
    for line in text.lines() {
        let t = line.trim();
        if let Some((num, path)) = t.split_once(" : ") {
            if num.trim().chars().all(|c| c.is_ascii_digit()) {
                pending = Some(path.trim().to_string());
                continue;
            }
        }
        if let Some(path) = pending.take() {
            out.push((path, !t.to_lowercase().contains("block")));
        }
    }
    out
}

fn allowed_apps() -> Result<Outcome, String> {
    let apps = parse_listapps(&mac::cmd(FIREWALL, &["--listapps"])?);
    let (global, _) = firewall_state();
    if apps.is_empty() {
        return done("No apps are listed in the firewall.", "socketfilterfw --listapps");
    }
    let name = |p: &str| Path::new(p).file_name().map(|s| s.to_string_lossy().trim_end_matches(".app").to_string()).unwrap_or_else(|| p.to_string());
    done(
        format!(
            "Apps the firewall knows about:\n{}{}",
            apps.iter().map(|(p, ok)| format!("  • {}: {}", name(p), if *ok { "can accept incoming connections" } else { "blocked" })).collect::<Vec<_>>().join("\n"),
            if global == Some(false) { "\n\nThe firewall is off right now, so these rules don't apply." } else { "" }
        ),
        "socketfilterfw --listapps",
    )
}

fn block_incoming(app: &str) -> Result<Outcome, String> {
    let path = mac::find_app(&app.to_lowercase()).ok_or_else(|| format!("I couldn't find an app called “{app}”."))?;
    let p = path.to_string_lossy().into_owned();
    admin_change(
        vec![argv(&[FIREWALL, "--add", &p]), argv(&[FIREWALL, "--blockapp", &p])],
        &format!("OSBox wants to block incoming connections to {app}."),
        &format!("Blocked incoming connections to {app}"),
        vec![argv(&[FIREWALL, "--unblockapp", &p])],
        &format!("{app} can accept incoming connections again."),
    )?;
    let (global, _) = firewall_state();
    done(
        format!("Blocked incoming connections to {}. It can still connect out normally.{} Say “undo” to reverse.", path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(), if global != Some(true) { " The firewall is off, so this takes effect only when you say “turn on firewall”." } else { "" }),
        "socketfilterfw --add --blockapp (admin)",
    )
}

/// (app, remote address) pairs from `lsof +c 0 -nP -iTCP -sTCP:ESTABLISHED`.
fn parse_lsof_connections(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in text.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        let Some(name_col) = cols.iter().find(|c| c.contains("->")) else { continue };
        let remote = name_col.split("->").nth(1).unwrap_or("").to_string();
        let app = cols.first().unwrap_or(&"").replace("\\x20", " ");
        if !out.contains(&(app.clone(), remote.clone())) {
            out.push((app, remote));
        }
    }
    out
}

fn connections() -> Result<Outcome, String> {
    let text = exec("/usr/sbin/lsof", &["+c", "0", "-nP", "-iTCP", "-sTCP:ESTABLISHED"], 20)?.stdout;
    let conns = parse_lsof_connections(&text);
    if conns.is_empty() {
        return done("None of your apps have open internet connections right now.", "lsof -iTCP -sTCP:ESTABLISHED");
    }
    let mut apps: Vec<(String, Vec<String>)> = Vec::new();
    for (app, remote) in conns {
        let host = remote.rsplit_once(':').map(|(h, _)| h.trim_matches(|c| c == '[' || c == ']').to_string()).unwrap_or(remote);
        match apps.iter_mut().find(|a| a.0 == app) {
            Some(a) => {
                if !a.1.contains(&host) {
                    a.1.push(host);
                }
            }
            None => apps.push((app, vec![host])),
        }
    }
    apps.sort_by_key(|a| std::cmp::Reverse(a.1.len()));
    let lines: Vec<String> = apps.iter().take(15).map(|(a, hosts)| {
        let shown: Vec<&str> = hosts.iter().take(4).map(String::as_str).collect();
        format!("  • {a}: {}{}", shown.join(", "), if hosts.len() > 4 { format!(" and {} more", hosts.len() - 4) } else { String::new() })
    }).collect();
    done(
        format!("Your apps are talking to:\n{}\n\n(Addresses are servers; most belong to Apple, Google, Amazon or Microsoft clouds. System services running as root aren't shown.)", lines.join("\n")),
        "lsof +c 0 -nP -iTCP -sTCP:ESTABLISHED",
    )
}

/// Listening TCP ports reachable from the network (not only this Mac).
/// Listening ports, or None when macOS hid them (no listener at all, not even
/// this Mac's own services, means the list was withheld).
fn listen_ports() -> Option<(Vec<u16>, Vec<u16>)> {
    let (open, local) = parse_listening(&mac::cmd("/usr/sbin/netstat", &["-an", "-p", "tcp"]).ok()?);
    (!open.is_empty() || !local.is_empty()).then_some((open, local))
}

fn parse_listening(text: &str) -> (Vec<u16>, Vec<u16>) {
    let mut open = Vec::new();
    let mut local = Vec::new();
    for line in text.lines().filter(|l| l.contains("LISTEN")) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        let Some(addr) = cols.get(3) else { continue };
        let Some((host, port)) = addr.rsplit_once('.') else { continue };
        let Ok(port) = port.parse::<u16>() else { continue };
        let loopback = host.starts_with("127.") || host == "::1" || host.starts_with("fe80::1%lo0");
        let list = if loopback { &mut local } else { &mut open };
        if !list.contains(&port) {
            list.push(port);
        }
    }
    open.sort();
    local.sort();
    (open, local)
}

fn port_label(port: u16) -> Option<&'static str> {
    Some(match port {
        22 => "Remote Login (SSH)",
        88 => "Kerberos (sharing sign-in)",
        445 => "File Sharing (SMB)",
        548 => "File Sharing (AFP)",
        631 => "Printer Sharing",
        3283 => "Remote Management",
        5900 => "Screen Sharing",
        7000 | 7100 => "AirPlay Receiver",
        3000 | 5173 | 8000 | 8080 | 4200 | 5000 => "a local development server",
        _ => return None,
    })
}

fn listening() -> Result<Outcome, String> {
    let Some((open, _)) = listen_ports() else {
        return Err(format!("I couldn't read which ports are open. {LOCAL_NETWORK_HINT}"));
    };
    let names = exec("/usr/sbin/lsof", &["+c", "0", "-nP", "-iTCP", "-sTCP:LISTEN"], 20).map(|o| o.stdout).unwrap_or_default();
    let owner = |port: u16| -> Option<String> {
        names.lines().skip(1).find(|l| l.split_whitespace().any(|c| c.ends_with(&format!(":{port}")))).and_then(|l| l.split_whitespace().next()).map(|s| s.replace("\\x20", " "))
    };
    if open.is_empty() {
        return done("Nothing on this Mac accepts connections from the network.", "netstat -an -p tcp");
    }
    let lines: Vec<String> = open.iter().map(|p| {
        let who = port_label(*p).map(str::to_string).or_else(|| owner(*p)).unwrap_or_else(|| "a system service".into());
        format!("  • port {p}: {who}")
    }).collect();
    let (fw, _) = firewall_state();
    done(
        format!(
            "Open to the network:\n{}\n\n{}",
            lines.join("\n"),
            if fw == Some(true) { "The firewall is on, so only apps you've allowed actually accept these connections." } else { "The firewall is off. On public Wi-Fi, say “turn on firewall” or “I'm on public wifi, make me safe”." }
        ),
        "netstat -an -p tcp; lsof -iTCP -sTCP:LISTEN",
    )
}

/// (ip, mac, interface) from `arp -a -n`, skipping broadcast, multicast and this Mac.
fn parse_arp(text: &str) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        if line.contains("incomplete") || line.contains("permanent") {
            continue;
        }
        let ip = line.split('(').nth(1).and_then(|r| r.split(')').next()).unwrap_or("");
        let mac = line.split(" at ").nth(1).and_then(|r| r.split_whitespace().next()).unwrap_or("");
        let iface = line.split(" on ").nth(1).and_then(|r| r.split_whitespace().next()).unwrap_or("");
        let Ok(addr) = ip.parse::<Ipv4Addr>() else { continue };
        if addr.is_multicast() || addr.is_broadcast() || ip.ends_with(".255") || mac == "ff:ff:ff:ff:ff:ff" || mac.starts_with("1:0:5e") || mac.starts_with("01:00:5e") {
            continue;
        }
        out.push((ip.to_string(), mac.to_string(), iface.to_string()));
    }
    out
}

fn lan_devices() -> Result<Outcome, String> {
    let devices = parse_arp(&mac::cmd("/usr/sbin/arp", &["-a", "-n"])?);
    let gateway = default_route().0;
    if devices.is_empty() {
        return done(format!("I don't see other devices. Either this Mac hasn't talked to any recently, or {}", LOCAL_NETWORK_HINT.replacen("macOS hid", "macOS hides", 1)), "arp -a -n");
    }
    let lines: Vec<String> = devices.iter().map(|(ip, mac, _)| format!("  • {ip}  ({mac}){}", if gateway.as_deref() == Some(ip.as_str()) { "  ← your router" } else { "" })).collect();
    done(
        format!(
            "Devices your Mac has seen on this network recently ({}):\n{}\n\nThis isn't a full list (phones that are asleep may not show). To see every device and its name, open your router's admin page (“open my router settings”). If you see devices you don't recognise, change your Wi-Fi password on the router. Say “find printers and TVs on my network” for named devices.",
            devices.len(),
            lines.join("\n")
        ),
        "arp -a -n",
    )
}

/// Sharing services and whether each is on, read without admin rights.
/// Port-based entries are None when macOS hid the listening ports.
fn sharing_services() -> Vec<(&'static str, Option<bool>)> {
    let open = listen_ports().map(|p| p.0);
    let has = |p: u16| open.as_ref().map(|o| o.contains(&p));
    let either = |a: Option<bool>, b: Option<bool>| a.zip(b).map(|(a, b)| a || b);
    let printers = mac::cmd("/usr/sbin/cupsctl", &[]).unwrap_or_default().contains("_share_printers=1");
    let nat = mac::cmd("/usr/bin/defaults", &["read", "/Library/Preferences/SystemConfiguration/com.apple.nat", "NAT"]).unwrap_or_default();
    let internet = nat.lines().any(|l| l.trim().trim_end_matches(';') == "Enabled = 1");
    vec![
        ("File Sharing", either(has(445), has(548))),
        ("Screen Sharing", has(5900)),
        ("Remote Login (SSH)", has(22)),
        ("Remote Management", has(3283)),
        ("AirPlay Receiver", either(has(7000), has(7100))),
        ("Printer Sharing", Some(printers)),
        ("Internet Sharing", Some(internet)),
    ]
}

fn sharing_status() -> Result<Outcome, String> {
    let services = sharing_services();
    let on: Vec<&str> = services.iter().filter(|s| s.1 == Some(true)).map(|s| s.0).collect();
    // Something is shared: open the page where it's switched off.
    let opened = !on.is_empty() && mac::show_settings("com.apple.Sharing-Settings.extension");
    let off: Vec<&str> = services.iter().filter(|s| s.1 == Some(false)).map(|s| s.0).collect();
    let unknown: Vec<&str> = services.iter().filter(|s| s.1.is_none()).map(|s| s.0).collect();
    done(
        format!(
            "{}\nOff: {}.{}\n\nTo change these, {} System Settings › General › Sharing{}.",
            if on.is_empty() && unknown.is_empty() { "Your Mac isn't sharing anything with the network.".to_string() } else if on.is_empty() { "Nothing I could check is shared.".to_string() } else { format!("Sharing ON: {}.", on.join(", ")) },
            off.join(", "),
            if unknown.is_empty() { String::new() } else { format!("\nCouldn't check: {}. {LOCAL_NETWORK_HINT}", unknown.join(", ")) },
            if opened { "use" } else { "open" },
            if on.contains(&"Remote Login (SSH)") { ", or say “turn off remote login”" } else { "" }
        ),
        "netstat -an (ports 22/445/548/3283/5900/7000); cupsctl; com.apple.nat",
    )
}

fn remote_login(on: bool) -> Result<Outcome, String> {
    let before = sharing_services().iter().find(|s| s.0 == "Remote Login (SSH)").and_then(|s| s.1);
    if before == Some(on) {
        return done(format!("Remote Login is already {}.", if on { "on" } else { "off" }), "netstat port 22");
    }
    let (state, back) = if on { ("on", "off") } else { ("off", "on") };
    let result = admin_change(
        vec![argv(&["/usr/sbin/systemsetup", "-setremotelogin", "-f", state])],
        &format!("OSBox wants to turn Remote Login {state}."),
        &format!("Turned Remote Login (SSH) {state}"),
        vec![argv(&["/usr/sbin/systemsetup", "-setremotelogin", "-f", back])],
        &format!("Remote Login is {back} again."),
    );
    if let Err(e) = result {
        if e.contains("Full Disk Access") {
            mac::open_settings("com.apple.Sharing-Settings.extension", "General › Sharing")?;
            return done(format!("macOS only lets apps with Full Disk Access change Remote Login, so I opened System Settings › General › Sharing: turn Remote Login {state} there."), "systemsetup needs Full Disk Access");
        }
        return Err(e);
    }
    thread::sleep(Duration::from_millis(800));
    let after = sharing_services().iter().find(|s| s.0 == "Remote Login (SSH)").and_then(|s| s.1);
    done(
        if after == Some(on) { format!("Remote Login is now {state}. Say “undo” to reverse.") } else { format!("Asked macOS to turn Remote Login {state}; check System Settings › General › Sharing.") },
        "systemsetup -setremotelogin (admin); netstat port 22",
    )
}

fn profiles() -> Result<Outcome, String> {
    let user = mac::cmd("/usr/bin/profiles", &["list"]).unwrap_or_default();
    let ids: Vec<String> = user.lines().filter_map(|l| l.split("profileIdentifier:").nth(1)).map(|s| s.trim().to_string()).collect();
    let enrollment = mac::cmd("/usr/bin/profiles", &["status", "-type", "enrollment"]).unwrap_or_default();
    let mdm = enrollment.lines().any(|l| l.contains("MDM enrollment: Yes"));
    let screen_time = ids.iter().filter(|i| i.contains("digital_health") || i.contains("screentime")).count();
    let mut text = format!(
        "Device management (MDM): {}\nProfiles for your account: {}",
        if mdm { "YES: an organisation manages this Mac and can set network, proxy, VPN and Wi-Fi settings." } else { "no." },
        if ids.is_empty() { "none.".to_string() } else { format!("{}{}", ids.len(), if screen_time > 0 { format!(" ({screen_time} are Screen Time restrictions, which are normal)") } else { String::new() }) }
    );
    let other: Vec<&String> = ids.iter().filter(|i| !(i.contains("digital_health") || i.contains("screentime"))).collect();
    if !other.is_empty() {
        text.push_str(&format!("\n  {}", other.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n  ")));
    }
    // Profiles other than Screen Time: open the page where they're removed.
    let opened = (!other.is_empty() || mdm) && mac::show_settings("com.apple.Profiles-Settings.extension");
    text.push_str(&format!("\n\nSystem-wide profiles are listed in System Settings › General › Device Management{}. Remove a profile you don't recognise there (unless it's from your employer or school).", if opened { " (now open)" } else { "" }));
    done(text, "profiles list; profiles status -type enrollment")
}

fn public_wifi_safe() -> Result<Outcome, String> {
    let (fw, stealth) = firewall_state();
    let mut steps = Vec::new();
    let mut undo = Vec::new();
    if fw != Some(true) {
        steps.push(argv(&[FIREWALL, "--setglobalstate", "on"]));
        undo.push(argv(&[FIREWALL, "--setglobalstate", "off"]));
    }
    if stealth != Some(true) {
        steps.push(argv(&[FIREWALL, "--setstealthmode", "on"]));
        undo.push(argv(&[FIREWALL, "--setstealthmode", "off"]));
    }
    if !steps.is_empty() {
        admin_change(steps, "OSBox wants to turn on the firewall and stealth mode for public Wi-Fi.", "Turned on firewall and stealth mode for public Wi-Fi", undo, "Firewall and stealth mode are back to how they were.")?;
    }
    let (fw_after, stealth_after) = firewall_state();
    let sharing: Vec<&str> = sharing_services().into_iter().filter(|s| s.1 == Some(true)).map(|s| s.0).collect();
    let vpn_on = vpn_entries().iter().any(|v| v.connected) || default_route().1.is_some_and(|i| i.starts_with("utun"));
    let security = wlan().ok().filter(|w| w.power && w.channel != 0).map(|w| security_name(w.security).0);
    let mut lines = vec![
        format!("  {} Firewall {}", if fw_after == Some(true) { "✓" } else { "✗" }, if fw_after == Some(true) { "on" } else { "still off" }),
        format!("  {} Stealth mode {}", if stealth_after == Some(true) { "✓" } else { "✗" }, if stealth_after == Some(true) { "on" } else { "still off" }),
        if sharing.is_empty() { "  ✓ Nothing is shared with the network".into() } else { format!("  ✗ Still shared: {} (turn off in System Settings › General › Sharing)", sharing.join(", ")) },
        if vpn_on { "  ✓ VPN is on".into() } else { "  • No VPN: fine for https websites; use one for extra privacy if you have it".into() },
    ];
    if let Some(s) = security {
        lines.push(format!("  • This Wi-Fi uses {s} security"));
    }
    done(format!("Public Wi-Fi protection:\n{}\n\nSay “undo” later at home to put the firewall back how it was.", lines.join("\n")), "socketfilterfw (admin); sharing ports; scutil --nc list")
}

// ---------- 6.9 Local network and shared folders ----------

/// Bonjour browse for a few seconds: (service type, instance name).
fn bonjour(types: &[&str], secs: u32) -> Vec<(String, String)> {
    // Fixed program and service types only; no user text reaches the shell.
    let script = format!(
        "p=''; for t in {}; do /usr/bin/dns-sd -B $t local. & p=\"$p $!\"; done; sleep {secs}; kill $p",
        types.join(" ")
    );
    let text = exec("/bin/sh", &["-c", &script], u64::from(secs) + 5).map(|o| o.stdout).unwrap_or_default();
    parse_dns_sd(&text)
}

fn parse_dns_sd(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.get(1) != Some(&"Add") || cols.len() < 7 {
            continue;
        }
        let kind = cols[5].trim_end_matches('.').to_string();
        let name = cols[6..].join(" ");
        if !out.contains(&(kind.clone(), name.clone())) {
            out.push((kind, name));
        }
    }
    out
}

fn connect_share(target: Option<String>) -> Result<Outcome, String> {
    let Some(url) = target else {
        let found = bonjour(&["_smb._tcp", "_afpovertcp._tcp"], 2);
        let me = mac::cmd("/usr/sbin/scutil", &["--get", "ComputerName"]).unwrap_or_default();
        let names: Vec<String> = found.into_iter().map(|f| f.1).filter(|n| *n != me).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        let network = "/System/Library/CoreServices/Finder.app/Contents/Applications/Network.app";
        if Path::new(network).exists() {
            let _ = mac::open_path(Path::new(network), true);
        }
        return done(
            if names.is_empty() {
                "I opened Finder's Network window, but found no file servers advertising on this network. If you know the address, say “connect to smb://192.168.1.20/photos” (ask whoever set up the NAS).".to_string()
            } else {
                format!("File servers on your network: {}.\nI opened Finder's Network window: double-click one and sign in. Or say “connect to smb://<name>.local/<folder>”.", names.join(", "))
            },
            "dns-sd -B _smb._tcp; open Network",
        );
    };
    if url.chars().any(|c| c.is_whitespace() || c == '"' || c == '\'') {
        return Err("That address has spaces or quotes in it; use %20 for spaces.".into());
    }
    mac::cmd("/usr/bin/open", &[&url]).map_err(|e| format!("Couldn't open {url} ({e})."))?;
    done(format!("Connecting to {url}. Finder asks for the user name and password of the NAS or shared computer; tick “Remember this password” to skip it next time. It then appears under Locations in Finder."), format!("open {url}"))
}

/// (server URL, mount point) for network mounts in `mount` output.
fn parse_mounts(text: &str) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let Some((source, rest)) = line.split_once(" on ") else { continue };
        let Some((point, kind)) = rest.split_once(" (") else { continue };
        let fs = kind.split(',').next().unwrap_or("").trim_end_matches(')').to_string();
        if ["smbfs", "afpfs", "nfs", "webdav", "ftp"].contains(&fs.as_str()) {
            out.push((source.to_string(), point.to_string(), fs));
        }
    }
    out
}

fn share_url(source: &str, fs: &str) -> String {
    let scheme = match fs {
        "afpfs" => "afp",
        "nfs" => "nfs",
        _ => "smb",
    };
    let s = source.trim_start_matches("//");
    let s = s.split_once('@').map(|(_, h)| h).unwrap_or(s);
    format!("{scheme}://{s}")
}

fn net_drives() -> Result<Outcome, String> {
    let mounts = parse_mounts(&mac::cmd("/sbin/mount", &[])?);
    if mounts.is_empty() {
        return done("No network drives are connected. Say “connect to my NAS” to connect one.", "mount");
    }
    done(
        format!("Connected network drives:\n{}", mounts.iter().map(|(s, p, fs)| format!("  • {} ({}) at {p}", share_url(s, fs), fs.trim_end_matches("fs").to_uppercase())).collect::<Vec<_>>().join("\n")),
        "mount",
    )
}

fn disconnect_drive(name: Option<&str>) -> Result<Outcome, String> {
    let mounts = parse_mounts(&mac::cmd("/sbin/mount", &[])?);
    let chosen: Vec<&(String, String, String)> = match name {
        Some(n) => {
            let n = n.to_lowercase();
            mounts.iter().filter(|(s, p, _)| s.to_lowercase().contains(&n) || p.to_lowercase().contains(&n)).collect()
        }
        None => mounts.iter().collect(),
    };
    let (source, point, fs) = match chosen.as_slice() {
        [one] => *one,
        [] => return done(if mounts.is_empty() { "No network drives are connected.".to_string() } else { format!("No connected network drive matches that. Connected: {}.", mounts.iter().map(|m| m.1.as_str()).collect::<Vec<_>>().join(", ")) }, "mount"),
        many => return Err(format!("Which one? Connected: {}. Say “disconnect <name>”.", many.iter().map(|m| m.1.as_str()).collect::<Vec<_>>().join(", "))),
    };
    mac::cmd("/usr/sbin/diskutil", &["unmount", point]).map_err(|e| if e.contains("busy") || e.contains("in use") { format!("{point} is in use: close files and apps using it, then try again.") } else { e })?;
    let url = share_url(source, fs);
    journal::record("network", &format!("Disconnected network drive {url}"), undo_value(&[argv(&["/usr/bin/open", &url])], false, &format!("Reconnecting {url}.")))?;
    done(format!("Disconnected {point}. Say “undo” to reconnect it."), format!("diskutil unmount {point}"))
}

fn find_services() -> Result<Outcome, String> {
    let types = [
        ("_airplay._tcp", "AirPlay (Apple TV, Macs, speakers)"),
        ("_ipp._tcp", "Printers"),
        ("_googlecast._tcp", "Chromecast / Google TV"),
        ("_smb._tcp", "File sharing (computers, NAS)"),
        ("_hap._tcp", "HomeKit accessories"),
        ("_spotify-connect._tcp", "Spotify speakers"),
        ("_raop._tcp", "AirPlay speakers"),
    ];
    let found = bonjour(&types.iter().map(|t| t.0).collect::<Vec<_>>(), 3);
    if found.is_empty() {
        return done("No devices announced themselves on this network in 3 seconds. Some networks (hotels, offices) hide devices from each other.", "dns-sd -B");
    }
    let mut lines = Vec::new();
    for (kind, label) in types {
        let mut names: Vec<String> = found.iter().filter(|f| f.0 == kind).map(|f| f.1.split('@').next_back().unwrap_or(&f.1).to_string()).collect();
        names.sort();
        names.dedup();
        if !names.is_empty() {
            lines.push(format!("{label}:\n{}", names.iter().map(|n| format!("  • {n}")).collect::<Vec<_>>().join("\n")));
        }
    }
    done(format!("Found on your network:\n\n{}", lines.join("\n\n")), "dns-sd -B (Bonjour) for 3 seconds")
}

fn computer_name() -> Result<Outcome, String> {
    let name = mac::cmd("/usr/sbin/scutil", &["--get", "ComputerName"])?;
    let local = mac::cmd("/usr/sbin/scutil", &["--get", "LocalHostName"]).unwrap_or_default();
    done(format!("This Mac is called “{name}” (on the local network: {local}.local). Say “rename my Mac to <name>” to change it."), "scutil --get ComputerName/LocalHostName")
}

/// "Anna's MacBook Pro" → "Annas-MacBook-Pro".
fn local_host_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if (c == ' ' || c == '-' || c == '_') && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-').chars().take(63).collect::<String>();
    if out.is_empty() { "Mac".into() } else { out }
}

fn rename_mac(name: Option<String>) -> Result<Outcome, String> {
    let Some(name) = name.filter(|n| !n.trim().is_empty()) else {
        return computer_name().map(|o| match o {
            Outcome::Done { text, debug } => Outcome::Done { text: format!("{text}\n\nTo rename it, say for example: rename my Mac to Studio"), debug },
            other => other,
        });
    };
    if name.len() > 63 || name.chars().any(|c| c.is_control()) {
        return Err("Use a shorter name without special characters.".into());
    }
    let old = mac::cmd("/usr/sbin/scutil", &["--get", "ComputerName"])?;
    let old_local = mac::cmd("/usr/sbin/scutil", &["--get", "LocalHostName"]).unwrap_or_else(|_| local_host_name(&old));
    let local = local_host_name(&name);
    admin_change(
        vec![argv(&["/usr/sbin/scutil", "--set", "ComputerName", &name]), argv(&["/usr/sbin/scutil", "--set", "LocalHostName", &local])],
        &format!("OSBox wants to rename this Mac to {name}."),
        &format!("Renamed this Mac from “{old}” to “{name}”"),
        vec![argv(&["/usr/sbin/scutil", "--set", "ComputerName", &old]), argv(&["/usr/sbin/scutil", "--set", "LocalHostName", &old_local])],
        &format!("This Mac is called “{old}” again."),
    )?;
    let after = mac::cmd("/usr/sbin/scutil", &["--get", "ComputerName"]).unwrap_or_default();
    if after != name {
        return Err("macOS didn't keep the new name.".into());
    }
    done(format!("This Mac is now called “{name}” ({local}.local on the network). Say “undo” to go back to “{old}”."), "scutil --set ComputerName/LocalHostName (admin)")
}

fn share_folder(place: &Place, ctx: &Context) -> Result<Outcome, String> {
    let (path, _) = files::resolve(place, ctx)?;
    if !path.is_dir() {
        return Err(format!("{} isn't a folder.", files::pretty(&path)));
    }
    let p = path.to_string_lossy().into_owned();
    let list = mac::cmd("/usr/sbin/sharing", &["-l"]).unwrap_or_default();
    if list.lines().any(|l| l.trim() == format!("path:\t\t{p}") || l.trim().strip_prefix("path:").map(str::trim) == Some(p.as_str())) {
        return done(format!("{} is already shared.", files::pretty(&path)), "sharing -l");
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Shared".into());
    admin_change(
        vec![argv(&["/usr/sbin/sharing", "-a", &p, "-S", &name])],
        &format!("OSBox wants to share the folder {name}."),
        &format!("Shared the folder {}", files::pretty(&path)),
        vec![argv(&["/usr/sbin/sharing", "-r", &name])],
        &format!("{name} is no longer shared."),
    )?;
    let file_sharing_on = sharing_services().iter().any(|s| s.0 == "File Sharing" && s.1 != Some(false));
    let local = mac::cmd("/usr/sbin/scutil", &["--get", "LocalHostName"]).unwrap_or_default();
    done(
        format!(
            "Shared {} as “{name}”.{} On the other Mac: Finder › Go › Connect to Server, then smb://{local}.local and sign in with this Mac's user name and password. Say “undo” to stop sharing it.",
            files::pretty(&path),
            if file_sharing_on { "" } else { " File Sharing itself is off: turn it on in System Settings › General › Sharing." }
        ),
        "sharing -a (admin)",
    )
}

// ---------- 7 Bluetooth ----------

fn bluetooth_info() -> Result<Value, String> {
    let text = mac::cmd("/usr/sbin/system_profiler", &["SPBluetoothDataType", "-json"])?;
    let v: Value = serde_json::from_str(&text).map_err(|_| "Couldn't read Bluetooth information.".to_string())?;
    Ok(v["SPBluetoothDataType"][0].clone())
}

fn bluetooth_on(info: &Value) -> Option<bool> {
    info["controller_properties"]["controller_state"].as_str().map(|s| s == "attrib_on")
}

/// (name, details) of devices in a system_profiler section.
fn bt_devices(info: &Value, key: &str) -> Vec<(String, Value)> {
    info[key].as_array().map(|a| a.iter().filter_map(|d| d.as_object()).flat_map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone()))).collect()).unwrap_or_default()
}

fn bt_battery_text(d: &Value) -> Option<String> {
    let parts: Vec<String> = [("device_batteryLevelMain", ""), ("device_batteryLevel", ""), ("device_batteryLevelLeft", "left "), ("device_batteryLevelRight", "right "), ("device_batteryLevelCase", "case ")]
        .iter()
        .filter_map(|(k, label)| d[*k].as_str().map(|v| format!("{label}{v}")))
        .collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

fn bluetooth_status() -> Result<Outcome, String> {
    let info = bluetooth_info()?;
    let on = bluetooth_on(&info).ok_or("This Mac has no Bluetooth.")?;
    let connected = bt_devices(&info, "device_connected").len();
    done(
        if on { format!("Bluetooth is on{}.", if connected > 0 { format!(", with {connected} device{} connected", if connected == 1 { "" } else { "s" }) } else { String::new() }) } else { "Bluetooth is off. Say “turn bluetooth on”.".into() },
        "system_profiler SPBluetoothDataType",
    )
}

fn bluetooth_set(on: bool) -> Result<Outcome, String> {
    let info = bluetooth_info()?;
    if bluetooth_on(&info) == Some(on) {
        return done(format!("Bluetooth is already {}.", if on { "on" } else { "off" }), "system_profiler SPBluetoothDataType");
    }
    let warn = if !on && bt_devices(&info, "device_connected").iter().any(|(_, d)| matches!(d["device_minorType"].as_str(), Some("Keyboard" | "Mouse" | "Trackpad"))) {
        " Careful: your keyboard, mouse or trackpad is connected by Bluetooth and will stop working."
    } else {
        ""
    };
    mac::open_settings("com.apple.BluetoothSettings", "Bluetooth")?;
    done(
        format!("Opened System Settings › Bluetooth: click the Bluetooth switch at the top to turn it {}.{warn} (macOS doesn't let apps switch Bluetooth directly; you can also use Control Center in the menu bar.)", if on { "on" } else { "off" }),
        "open Bluetooth settings (no public API to switch Bluetooth)",
    )
}

fn bluetooth_devices() -> Result<Outcome, String> {
    let info = bluetooth_info()?;
    if bluetooth_on(&info) == Some(false) {
        return done("Bluetooth is off, so nothing is connected. Say “turn bluetooth on”.", "system_profiler SPBluetoothDataType");
    }
    let connected = bt_devices(&info, "device_connected");
    let paired = bt_devices(&info, "device_not_connected");
    let line = |(n, d): &(String, Value)| {
        let kind = d["device_minorType"].as_str().map(|k| format!(" ({})", k.to_lowercase())).unwrap_or_default();
        let battery = bt_battery_text(d).map(|b| format!(", battery {b}")).unwrap_or_default();
        format!("  • {n}{kind}{battery}")
    };
    let mut text = if connected.is_empty() { "No Bluetooth devices are connected right now.".to_string() } else { format!("Connected by Bluetooth:\n{}", connected.iter().map(line).collect::<Vec<_>>().join("\n")) };
    if !paired.is_empty() {
        text.push_str(&format!("\n\nPaired but not connected:\n{}", paired.iter().map(line).collect::<Vec<_>>().join("\n")));
    }
    done(text, "system_profiler SPBluetoothDataType -json")
}

fn bluetooth_battery(filter: Option<&str>) -> Result<Outcome, String> {
    let info = bluetooth_info()?;
    let mut all = bt_devices(&info, "device_connected");
    all.extend(bt_devices(&info, "device_not_connected"));
    let wanted = |n: &str, d: &Value| match filter {
        None => true,
        Some(f @ ("airpods" | "beats")) => n.to_lowercase().contains(f),
        Some("headphones" | "earbuds" | "headset") => d["device_minorType"].as_str() == Some("Headphones") || n.to_lowercase().contains("airpods") || n.to_lowercase().contains("buds"),
        Some(f) => n.to_lowercase().contains(f) || d["device_minorType"].as_str().is_some_and(|k| k.eq_ignore_ascii_case(f)),
    };
    let lines: Vec<String> = all.iter().filter(|(n, d)| wanted(n, d)).filter_map(|(n, d)| bt_battery_text(d).map(|b| format!("  • {n}: {b}"))).collect();
    if lines.is_empty() {
        return done(
            format!("I can't see a battery level{}. macOS reports it only while the device is connected (for AirPods: take them out of the case or open the lid near the Mac).", filter.map(|f| format!(" for your {f}")).unwrap_or_default()),
            "system_profiler SPBluetoothDataType -json",
        );
    }
    done(format!("Battery:\n{}", lines.join("\n")), "system_profiler SPBluetoothDataType -json")
}

// ---------- 23 Sharing and other devices ----------

fn finder_selection() -> Option<PathBuf> {
    let script = "tell application \"Finder\" to if (count of (selection as list)) > 0 then get POSIX path of (item 1 of (selection as list) as alias)";
    mac::osa(script).ok().filter(|s| !s.is_empty()).map(PathBuf::from).filter(|p| p.exists())
}

fn airdrop(path: Option<PathBuf>) -> Result<Outcome, String> {
    let file = path.filter(|p| p.exists()).or_else(finder_selection);
    let airdrop_app = "/System/Library/CoreServices/Finder.app/Contents/Applications/AirDrop.app";
    if let Some(f) = &file {
        mac::cmd("/usr/bin/open", &["-R", &f.to_string_lossy()])?;
    }
    if Path::new(airdrop_app).exists() {
        mac::open_path(Path::new(airdrop_app), true)?;
    }
    done(
        match &file {
            Some(f) => format!("Opened the AirDrop window and showed {} in Finder. Drag the file onto your iPhone's picture in the AirDrop window (iPhone unlocked, Wi-Fi and Bluetooth on). Tip: in Finder you can also right-click › Share › AirDrop.", files::pretty(f)),
            None => "Opened the AirDrop window. Drag any file onto your iPhone's picture to send it (iPhone unlocked, Wi-Fi and Bluetooth on). Tip: select a file in Finder first and say “AirDrop this to my iPhone”.".into(),
        },
        "open -R <file>; open AirDrop.app",
    )
}

fn airdrop_visibility() -> Result<Outcome, String> {
    let mode = mac::read_default("com.apple.sharingd", "DiscoverableMode", false).unwrap_or_else(|| "Contacts Only".into());
    mac::open_settings("com.apple.AirDrop-Handoff-Settings.extension", "General › AirDrop & Handoff")?;
    done(
        format!("AirDrop is set to receive from: {mode}. I opened System Settings › General › AirDrop & Handoff: change “AirDrop” to “Everyone for 10 Minutes” so a non-contact can find you, or “No One” to hide."),
        "defaults read com.apple.sharingd DiscoverableMode; open AirDrop & Handoff settings",
    )
}

fn universal_clipboard() -> Result<Outcome, String> {
    let wifi = wifi_power();
    let bt = bluetooth_info().ok().and_then(|i| bluetooth_on(&i));
    let handoff_value = |key: &str| mac::cmd("/usr/bin/defaults", &["-currentHost", "read", "com.apple.coreservices.useractivityd", key]).ok().map(|v| v.trim() != "0");
    let handoff = handoff_value("ActivityAdvertisingAllowed").unwrap_or(true) && handoff_value("ActivityReceivingAllowed").unwrap_or(true);
    // MobileMeAccounts isn't present on every macOS version: unknown rather than "no".
    let icloud = mac::cmd("/usr/bin/defaults", &["read", "MobileMeAccounts", "Accounts"]).ok().map(|t| t.contains("AccountID"));
    let mark = |ok: Option<bool>| match ok {
        Some(true) => "✓",
        Some(false) => "✗",
        None => "?",
    };
    let lines = [
        format!("  {} Wi-Fi on", mark(wifi)),
        format!("  {} Bluetooth on", mark(bt)),
        format!("  {} Handoff allowed on this Mac", mark(Some(handoff))),
        format!("  {} Signed in to iCloud", mark(icloud)),
    ];
    let mut fixes = Vec::new();
    if wifi == Some(false) {
        fixes.push("say “turn wifi on”");
    }
    if bt == Some(false) {
        fixes.push("turn Bluetooth on (“turn bluetooth on”)");
    }
    if !handoff {
        fixes.push("turn on “Allow Handoff between this Mac and your iCloud devices” in System Settings › General › AirDrop & Handoff");
    }
    if icloud == Some(false) {
        fixes.push("sign in to iCloud in System Settings with the same Apple Account as your iPhone");
    }
    done(
        format!(
            "Universal Clipboard check (this Mac):\n{}\n\n{}On the iPhone: same Apple Account, Wi-Fi and Bluetooth on, and Settings › General › AirPlay & Continuity › Handoff on. Keep the devices within about 10 m, and paste within 2 minutes of copying.",
            lines.join("\n"),
            if fixes.is_empty() { String::new() } else { format!("To fix: {}.\n\n", fixes.join("; ")) }
        ),
        "networksetup -getairportpower; system_profiler SPBluetoothDataType; defaults -currentHost read com.apple.coreservices.useractivityd; MobileMeAccounts",
    )
}

// =====================================================================
// Tests (pure: routing and parsing; nothing here changes the Mac)
// =====================================================================

#[cfg(test)]
mod tests {
    use super::Action::*;
    use super::*;
    use crate::actions::router::{normalize, route as full_route};
    use crate::actions::Routed;

    fn r(s: &str) -> Option<Action> {
        route(&normalize(s))
    }

    #[test]
    fn explicitly_named_networks_keep_the_complete_ssid() {
        for name in ["CoffeeShop", "Office WiFi", "Starbucks WiFi"] {
            for marker in ["called", "named"] {
                assert_eq!(r(&format!("join the network {marker} {name}")), Some(WifiJoin { name: name.into(), password: None, hidden: false }));
            }
        }
        assert!(!matches!(r("connect to the vpn network"), Some(WifiJoin { .. })));
        assert!(!matches!(r("connect to the bluetooth speaker"), Some(WifiJoin { .. })));
    }

    fn is(s: &str, expected: Action) {
        assert_eq!(r(s), Some(expected), "{s:?}");
    }

    #[test]
    fn wifi_rows() {
        is("reset my wifi", WifiRestart);
        is("restart wi-fi", WifiRestart);
        is("what wifi am I on", WifiNetwork);
        is("which wifi network am i connected to", WifiNetwork);
        is("connect to HomeWiFi", WifiJoin { name: "HomeWiFi".into(), password: None, hidden: false });
        is("connect to HomeWiFi password Secret123", WifiJoin { name: "HomeWiFi".into(), password: Some("Secret123".into()), hidden: false });
        is("join wifi \"Cafe Guest\"", WifiJoin { name: "Cafe Guest".into(), password: None, hidden: false });
        is("what's my wifi password", WifiPassword(None));
        is("show the wifi password for GucciPucci", WifiPassword(Some("GucciPucci".into())));
        is("is my wifi signal weak", WifiSignal);
        is("wifi is slow", WifiSignal);
        is("which wifi networks are saved", WifiSaved);
        is("show remembered wifi networks", WifiSaved);
        is("what wifi networks are around", WifiScan);
        is("scan for available wifi networks", WifiScan);
        is("connect to hidden network Office5G password abc", WifiJoin { name: "Office5G".into(), password: Some("abc".into()), hidden: true });
        is("forget the hotel wifi", WifiForget("hotel".into()));
        is("forget wifi network \"Hilton Honors\"", WifiForget("Hilton Honors".into()));
        is("prefer my 5G network", WifiPrefer("5G".into()));
        is("am I on 5 GHz", WifiBand);
        is("what wifi channel am i on", WifiBand);
        is("how fast is my wifi connection", WifiLinkSpeed);
        is("wifi link speed", WifiLinkSpeed);
        is("is this wifi safe", WifiSecurity);
        is("what security does my wifi use", WifiSecurity);
        is("full wifi diagnosis", WifiReport);
        is("detailed wifi report", WifiReport);
        is("run wifi diagnostics", WifiDiagnostics);
        is("don't auto-join this wifi network", WifiAutoJoin);
        is("turn off private address for this wifi", WifiPrivateAddress);
        is("use less data on this wifi", WifiLowData);
        is("let my guest scan the wifi", WifiQr(None));
        is("share my wifi password as a qr code", WifiQr(None));
    }

    #[test]
    fn diagnosis_rows() {
        is("my internet isn't working", Diagnose);
        is("no internet", Diagnose);
        is("why can't I get online", Diagnose);
        is("is the internet down", Diagnose);
        is("get a new IP", RenewIp);
        is("my mac has a self-assigned ip", RenewIp);
        is("the hotel wifi login page isn't showing", CaptivePage);
        is("how fast is my internet", SpeedTest);
        is("run a speed test", SpeedTest);
        is("is amazon down or is it me", SiteUp("amazon.com".into()));
        is("is github.com down", SiteUp("github.com".into()));
        is("is google reachable", Ping("google.com".into()));
        is("ping 1.1.1.1", Ping("1.1.1.1".into()));
        is("where is my connection slowing down", TraceRoute("apple.com".into()));
        is("traceroute bbc.co.uk", TraceRoute("bbc.co.uk".into()));
        is("my video calls keep dropping", PacketLoss);
        is("check for packet loss", PacketLoss);
    }

    #[test]
    fn adapter_rows() {
        is("what's my router's IP", RouterIp);
        is("what is my gateway address", RouterIp);
        is("open my router settings", RouterPage);
        is("is my cable plugged in", CableStatus);
        is("is the ethernet cable connected", CableStatus);
        is("what's my MAC address", MacAddress);
        is("what network connections does my Mac have", Adapters);
        is("list network adapters", Adapters);
        is("is my ethernet gigabit", EthernetSpeed);
        is("my ethernet adapter isn't working", AdapterCheck);
        is("use ethernet instead of wifi", ServiceFirst("ethernet".into()));
        is("prioritize the ethernet cable", ServiceFirst("ethernet".into()));
        is("disable ethernet", ServiceEnable { service: "ethernet".into(), on: false });
        is("turn on thunderbolt bridge", ServiceEnable { service: "thunderbolt".into(), on: true });
        is("set a fixed IP 192.168.1.50", StaticIp { ip: "192.168.1.50".into(), service: None });
        is("use static ip address 10.0.0.5 on ethernet", StaticIp { ip: "10.0.0.5".into(), service: Some("ethernet".into()) });
        is("go back to automatic IP", AutoIp(None));
        is("use dhcp on wifi", AutoIp(Some("wifi".into())));
        is("turn off IPv6", Ipv6 { on: false, service: None });
        is("enable ipv6 on wifi", Ipv6 { on: true, service: Some("wifi".into()) });
    }

    #[test]
    fn proxy_rows() {
        is("is a proxy on", ProxyStatus);
        is("am I using a proxy", ProxyStatus);
        is("show my proxy settings", ProxyDetails);
        is("use proxy proxy.company.com port 8080", ProxySet { host: Some("proxy.company.com".into()), port: Some(8080), user: None, password: None });
        is("set web proxy to 10.0.0.1:3128", ProxySet { host: Some("10.0.0.1".into()), port: Some(3128), user: None, password: None });
        is("proxy needs my username alice and password s3cret", ProxySet { host: None, port: None, user: Some("alice".into()), password: Some("s3cret".into()) });
        is("use SOCKS proxy on port 1080", ProxySocks { host: "localhost".into(), port: 1080 });
        is("use this proxy script URL http://wpad.corp.com/proxy.pac", ProxyPac(Some("http://wpad.corp.com/proxy.pac".into())));
        is("detect proxy automatically", ProxyAutoDiscover(true));
        is("don't use the proxy for local addresses", ProxyBypass(DEFAULT_BYPASS.iter().map(|s| s.to_string()).collect()));
        is("bypass the proxy for intranet.corp.com", ProxyBypass(vec!["intranet.corp.com".into()]));
        is("turn off the proxy", ProxyOff);
        is("remove all proxies", ProxyOff);
        is("proxy I didn't set", ProxyWho);
        is("something keeps changing my proxy", ProxyWho);
        is("make npm and git use the proxy", ProxyDev);
        is("is my proxy working", ProxyTest);
        is("proxy at work, none at home", ProxyPerLocation);
    }

    #[test]
    fn dns_rows() {
        is("websites won't load", FlushDns);
        is("flush dns cache", FlushDns);
        is("what DNS am I using", DnsShow);
        is("show dns servers", DnsShow);
        is("use Cloudflare DNS", DnsSet(vec!["1.1.1.1".into(), "1.0.0.1".into()]));
        is("use 8.8.8.8", DnsSet(vec!["8.8.8.8".into()]));
        is("set dns to 9.9.9.9", DnsSet(vec!["9.9.9.9".into()]));
        is("reset DNS to default", DnsReset);
        is("what IP is google.com", Lookup("google.com".into()));
        is("look up apple.com", Lookup("apple.com".into()));
        is("some sites won't open", DnsProblem);
        is("is dns the problem", DnsProblem);
        is("show my hosts file", HostsShow);
        is("block facebook on this Mac", Block("facebook.com".into()));
        is("block www.tiktok.com", Block("tiktok.com".into()));
        is("unblock facebook", Unblock("facebook.com".into()));
        is("add company.local search domain", SearchDomains(vec!["company.local".into()]));
        is("use private DNS", EncryptedDns);
    }

    #[test]
    fn vpn_and_location_rows() {
        is("what VPNs do I have", VpnList);
        is("connect work VPN", VpnConnect(Some("work".into())));
        is("turn on the vpn", VpnConnect(None));
        is("turn off VPN", VpnDisconnect(None));
        is("disconnect from the office vpn", VpnDisconnect(Some("office".into())));
        is("am I on VPN", VpnStatus);
        is("is the vpn connected", VpnStatus);
        is("since VPN some sites don't work", VpnTrouble);
        is("connect NordVPN", VpnApp("nordvpn".into()));
        is("open globalprotect", VpnApp("globalprotect".into()));
        is("set up my company VPN", VpnAdd);
        is("what network setups do I have", LocList);
        is("list network locations", LocList);
        is("which network setup is active", LocCurrent);
        is("switch to Office network settings", LocSwitch("Office".into()));
        is("change to Home network location", LocSwitch("Home".into()));
        is("create a Home setup with no proxy", LocCreate("Home".into()));
        is("make a new network location called Lab", LocCreate("Lab".into()));
        is("use Office settings when I join OfficeWiFi network setup", LocAuto);
    }

    #[test]
    fn security_rows() {
        is("what's using my internet", NetApps);
        is("which apps use the internet", NetApps);
        is("which app used the most data", DataPerApp);
        is("is my firewall on", FirewallStatus);
        is("turn on firewall", FirewallSet(true));
        is("disable the firewall", FirewallSet(false));
        is("hide my Mac on public wifi", Stealth(true));
        is("turn off stealth mode", Stealth(false));
        is("which apps can accept connections", AllowedApps);
        is("block incoming connections for Spotify", BlockIncoming("Spotify".into()));
        is("who is my Mac talking to", Connections);
        is("is anything open to the network", Listening);
        is("show open ports", Listening);
        is("what devices are on my network", LanDevices);
        is("who's on my wifi", LanDevices);
        is("what am I sharing", SharingStatus);
        is("turn off remote login", RemoteLogin(false));
        is("is anything controlling my network settings", Profiles);
        is("show configuration profiles", Profiles);
        is("I'm on airport wifi, make me safe", PublicWifiSafe);
        is("is Private Relay on", PrivateRelay);
    }

    #[test]
    fn sharing_rows() {
        is("connect to my NAS", ConnectShare(None));
        is("connect to smb://192.168.1.20/photos", ConnectShare(Some("smb://192.168.1.20/photos".into())));
        is("open the shared folder on 192.168.1.20/media", ConnectShare(Some("smb://192.168.1.20/media".into())));
        is("what network drives are connected", NetDrives);
        is("disconnect the NAS", DisconnectDrive(None));
        is("unmount network drive Photos", DisconnectDrive(Some("Photos".into())));
        is("find printers and TVs on my network", FindServices);
        is("rename my Mac to Studio", RenameMac(Some("Studio".into())));
        is("rename my Mac", RenameMac(None));
        is("what's my computer name", ComputerName);
        is("connect my NAS every time I log in", ReconnectAtLogin);
        is("share this folder with my other Mac", ShareFolder(Place::Here));
        is("share my ethernet over wifi", InternetSharing);
        is("use my phone's internet", Hotspot);
        is("turn on personal hotspot", Hotspot);
    }

    #[test]
    fn bluetooth_and_devices_rows() {
        is("turn bluetooth off", BluetoothSet(false));
        is("enable bluetooth", BluetoothSet(true));
        is("is bluetooth on", BluetoothStatus);
        is("what's connected by bluetooth", BluetoothDevices);
        is("list paired bluetooth devices", BluetoothDevices);
        is("how much battery do my AirPods have", BluetoothBattery(Some("airpods".into())));
        is("bluetooth mouse battery", BluetoothBattery(Some("mouse".into())));
        is("re-pair my headphones", BluetoothRepair);
        is("my airpods won't connect", BluetoothRepair);
        is("AirDrop this to my iPhone", AirDrop(None));
        is("make me visible on AirDrop", AirDropVisibility);
        is("let someone see my screen", ScreenSharing);
        is("turn on screen sharing", ScreenSharing);
        is("where's my phone", FindMy);
        is("find my iphone", FindMy);
        is("copy from iPhone doesn't paste on Mac", UniversalClipboard);
        is("universal clipboard isn't working", UniversalClipboard);
        is("use my iPad as a second screen", Sidecar);
        is("turn on sidecar", Sidecar);
    }

    #[test]
    fn leaves_p1_and_other_areas_alone() {
        for s in [
            "turn wifi off", "turn on wifi", "Turn on Wi-Fi please", "is wifi on", "is wifi on?", "what is my ip", "what's my ip address",
            "what is my public ip", "what's my public IP address", "increase sound", "mute", "brightness to 50%", "empty trash",
            "open safari", "open downloads", "find pdf files in this folder", "find files named invoice", "find my pdf files",
            "show me files in this folder", "help", "undo", "what did you change", "git status", "push my work",
            "turn on low power mode", "turn on dark mode", "how much battery is left", "is my battery healthy", "eject my usb drive",
            "add a printer", "why is my mac slow", "my mac is full", "open system settings", "take a screenshot", "connect to github",
            "what's in my downloads", "set volume to 30%", "turn on location services", "show my path",
        ] {
            assert_eq!(r(s), None, "{s:?} should not be claimed by network");
        }
    }

    #[test]
    fn full_router_keeps_p1() {
        use crate::actions::Act;
        assert!(matches!(full_route("turn wifi off"), Some(Routed::Act(Act::WifiSet(false)))));
        assert!(matches!(full_route("is wifi on"), Some(Routed::Act(Act::WifiGet))));
        assert!(matches!(full_route("what is my ip"), Some(Routed::Act(Act::IpLocal))));
        assert!(matches!(full_route("what is my public ip"), Some(Routed::Act(Act::IpPublic))));
        assert!(matches!(full_route("reset my wifi"), Some(Routed::Act(Act::Network(WifiRestart)))));
        assert!(matches!(full_route("my internet isn't working"), Some(Routed::Act(Act::Network(Diagnose)))));
        match full_route("how do I flush dns") {
            Some(Routed::Reply(t)) => assert!(t.contains("flush dns")),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn parsers() {
        let ports = parse_ports("Hardware Port: Wi-Fi\nDevice: en0\nEthernet Address: fc:b2:14:b6:65:e0\n\nHardware Port: USB 10/100/1000 LAN\nDevice: en7\nEthernet Address: 00:11:22:33:44:55\n");
        assert_eq!(ports.len(), 2);
        assert_eq!((ports[1].device.as_str(), is_ethernet_port(&ports[1].name)), ("en7", true));
        assert!(!is_ethernet_port("Thunderbolt Bridge"));
        assert_eq!(parse_route("   route to: default\n    gateway: 172.29.96.1\n  interface: en0\n"), (Some("172.29.96.1".into()), Some("en0".into())));
        let order = parse_service_order("An asterisk (*) denotes that a network service is disabled.\n(1) Wi-Fi\n(Hardware Port: Wi-Fi, Device: en0)\n\n(*) Thunderbolt Bridge\n(Hardware Port: Thunderbolt Bridge, Device: bridge0)\n");
        assert_eq!(order, vec![("Wi-Fi".into(), Some("en0".into()), true), ("Thunderbolt Bridge".into(), Some("bridge0".into()), false)]);
        assert_eq!(media_speed("autoselect (1000baseT <full-duplex>)"), Some(1000));
        assert_eq!(media_speed("autoselect (2500Base-T <full-duplex>)"), Some(2500));
        assert_eq!(media_speed("autoselect (10Gbase-T <full-duplex>)"), Some(10000));
        assert_eq!(media_speed("autoselect (100baseTX <full-duplex>)"), Some(100));
        assert_eq!(link_state("\tmedia: autoselect (none)\n\tstatus: inactive\n").0, false);
        let (sent, recv, loss, avg, dev) = parse_ping("4 packets transmitted, 3 packets received, 25.0% packet loss\nround-trip min/avg/max/stddev = 10.1/12.5/15.0/2.1 ms\n");
        assert_eq!((sent, recv, loss, avg, dev), (4, 3, 25.0, Some(12.5), Some(2.1)));
        assert_eq!(parse_ping("1 packets transmitted, 0 packets received, 100.0% packet loss\n").1, 0);
        let info = parse_info("Manual Configuration\nIP address: 192.168.1.50\nSubnet mask: 255.255.255.0\nRouter: 192.168.1.1\nIPv6: Off\n");
        assert!(info.manual && info.v6_off);
        assert_eq!(restore_ip_steps("Wi-Fi", &info)[0][1], "-setmanual");
        let dhcp = parse_info("DHCP Configuration\nIP address: 172.29.101.29\nSubnet mask: 255.255.240.0\nRouter: 172.29.96.1\nIPv6: Automatic\n");
        assert_eq!(restore_ip_steps("Wi-Fi", &dhcp), vec![ns(&["-setdhcp", "Wi-Fi"])]);
    }

    #[test]
    fn wifi_parsers() {
        let w = parse_wlan(r#"{"power":true,"ssid":null,"rssi":-43,"noise":-93,"rate":286,"channel":165,"band":2,"width":1,"security":0,"phy":6,"device":"en0"}"#).unwrap();
        assert_eq!((w.rssi, w.channel, band_name(w.band), width_mhz(w.width)), (-43, 165, "5 GHz", 20));
        assert!(w.ssid.is_none());
        assert_eq!(signal_verdict(-43, -93).0, "good");
        assert_eq!(signal_verdict(-67, -90).0, "fair");
        assert_eq!(signal_verdict(-80, -90).0, "poor");
        assert_eq!(security_name(0).0, "open (no password)");
        assert_eq!(security_name(4).0, "WPA2 Personal");
        assert_eq!(phy_name(6), "Wi-Fi 6 (802.11ax)");
        assert_eq!(match_saved("hilton", &["MTBGuest".into(), "Hilton Honors".into()]), Some("Hilton Honors".into()));
        assert_eq!(match_saved("x", &["a".into()]), None);
        assert_eq!(wifi_qr_payload("My;Net", Some("p:w")), "WIFI:T:WPA;S:My\\;Net;P:p\\:w;;");
        assert_eq!(wifi_qr_payload("Open", None), "WIFI:T:nopass;S:Open;;");
        assert_eq!(split_password("HomeWiFi password Secret 1"), ("HomeWiFi".into(), Some("Secret 1".into())));
        assert_eq!(clean_name("the hotel wifi"), "hotel");
        assert_eq!(clean_name("\"Cafe Guest\""), "Cafe Guest");
    }

    #[test]
    fn proxy_and_dns_parsers() {
        let scutil = "<dictionary> {\n  HTTPEnable : 1\n  HTTPPort : 8080\n  HTTPProxy : proxy.corp.com\n  HTTPSEnable : 0\n  ProxyAutoConfigEnable : 0\n}";
        assert_eq!(proxy_flags(scutil), vec!["web proxy proxy.corp.com:8080".to_string()]);
        assert!(proxy_flags("<dictionary> {\n  ExceptionsList : <array> {\n  }\n  FTPPassive : 1\n}").is_empty());
        let p = parse_proxy("Enabled: Yes\nServer: proxy.corp.com\nPort: 8080\nAuthenticated Proxy Enabled: 0\n");
        assert_eq!(p, ProxyState { enabled: true, server: "proxy.corp.com".into(), port: "8080".into(), auth: false });
        assert_eq!(proxy_restore("web", "Wi-Fi", &p), vec![ns(&["-setwebproxy", "Wi-Fi", "proxy.corp.com", "8080"])]);
        let off = ProxyState { enabled: false, server: String::new(), port: "0".into(), auth: false };
        assert_eq!(proxy_restore("web", "Wi-Fi", &off), vec![ns(&["-setwebproxystate", "Wi-Fi", "off"])]);
        assert!(proxy_profile_lines("http://p:1", "http://p:1").contains("export HTTPS_PROXY='http://p:1'"));
        assert!(plain_host("proxy.corp.example") && plain_host("10.0.0.1") && plain_host("[::1]"));
        assert!(!plain_host("p$(touch x)") && !plain_host("a b") && !plain_host("a\";b") && !plain_host(""));
        let dns = "DNS configuration\n\nresolver #1\n  nameserver[0] : 208.67.222.222\n  nameserver[1] : 208.67.220.220\n\nresolver #2\n  domain   : local\n  nameserver[0] : 9.9.9.9\n";
        assert_eq!(parse_scutil_dns(dns), vec!["208.67.222.222".to_string(), "208.67.220.220".into()]);
        assert_eq!(dns_label("1.1.1.1"), " (Cloudflare)");
        let hosts = "##\n127.0.0.1\tlocalhost\n255.255.255.255\tbroadcasthost\n0.0.0.0 facebook.com www.facebook.com # blocked by OSBox\n";
        assert_eq!(hosts_entries(hosts).len(), 4);
        assert_eq!(site("https://www.Facebook.com/home"), Some("facebook.com".into()));
        assert_eq!(site("amazon"), Some("amazon.com".into()));
        assert_eq!(site("bad name!"), None);
        assert!(valid_site("x.com").is_ok() && valid_site("rm -rf").is_err());
    }

    #[test]
    fn other_parsers() {
        let vpns = parse_vpns("Available network connection services in the current set (*=enabled):\n* (Connected)      1234-ABCD PPP --> L2TP  \"Work VPN\"  [PPP:L2TP]\n* (Disconnected)   5678 VPN (com.wireguard.macos) \"Home\" [VPN:com.wireguard.macos]\n");
        assert_eq!(vpns.len(), 2);
        assert!(vpns[0].connected && vpns[0].name == "Work VPN");
        assert_eq!(pick_vpn(&vpns, Some("home"), true).unwrap().name, "Home");
        assert_eq!(pick_vpn(&vpns, None, false).unwrap().name, "Work VPN");
        let nettop = ",bytes_in,bytes_out,\nsyslogd.401,0,982,\napsd.407,42297,193080,\napsd.408,3,0,\ncom.apple.WebKit.Networking.99,10,20,\n";
        let rows = parse_nettop(nettop, true);
        assert_eq!(rows[0], ("apsd".into(), 42300, 193080));
        assert!(rows.iter().any(|r| r.0 == "com.apple.WebKit.Networking"));
        let apps = parse_listapps("Total number of apps = 2 \n1 : /usr/bin/python3 \n             (Allow incoming connections)\n2 : /Applications/Spotify.app \n             (Block incoming connections)\n");
        assert_eq!(apps, vec![("/usr/bin/python3".into(), true), ("/Applications/Spotify.app".into(), false)]);
        let lsof = "COMMAND PID USER FD TYPE DEVICE SIZE/OFF NODE NAME\nGoogle\\x20Chrome 1 me 1u IPv4 0x1 0t0 TCP 192.168.1.2:50000->142.250.1.1:443 (ESTABLISHED)\n";
        assert_eq!(parse_lsof_connections(lsof), vec![("Google Chrome".into(), "142.250.1.1:443".into())]);
        let netstat = "tcp4 0 0 *.7000 *.* LISTEN\ntcp6 0 0 *.7000 *.* LISTEN\ntcp4 0 0 127.0.0.1.631 *.* LISTEN\ntcp4 0 0 192.168.1.2.50000 1.1.1.1.443 ESTABLISHED\n";
        assert_eq!(parse_listening(netstat), (vec![7000], vec![631]));
        let arp = "? (172.29.96.1) at ac:17:c8:bf:f3:53 on en0 ifscope [ethernet]\n? (172.29.101.29) at 6:2a:77:17:fa:56 on en0 ifscope permanent [ethernet]\n? (172.29.111.255) at ff:ff:ff:ff:ff:ff on en0 ifscope [ethernet]\n? (224.0.0.251) at 1:0:5e:0:0:fb on en0 ifscope permanent [ethernet]\n";
        assert_eq!(parse_arp(arp), vec![("172.29.96.1".into(), "ac:17:c8:bf:f3:53".into(), "en0".into())]);
        let dnssd = "Timestamp     A/R    Flags  if Domain               Service Type         Instance Name\n11:08:15.450  Add        3   1 local.               _airplay._tcp.       Living Room TV\n";
        assert_eq!(parse_dns_sd(dnssd), vec![("_airplay._tcp".into(), "Living Room TV".into())]);
        let mounts = "/dev/disk3s1s1 on / (apfs, sealed, local, read-only, journaled)\n//alice@nas.local/Photos on /Volumes/Photos (smbfs, nodev, nosuid, mounted by alice)\n";
        let m = parse_mounts(mounts);
        assert_eq!(m.len(), 1);
        assert_eq!(share_url(&m[0].0, &m[0].2), "smb://nas.local/Photos");
        assert_eq!(local_host_name("Anna’s MacBook Pro"), "Annas-MacBook-Pro");
        let hops = parse_traceroute("traceroute to apple.com (17.253.144.10), 20 hops max\n 1  192.168.1.1  2.345 ms\n 2  *\n 3  10.0.0.1  80.1 ms\n");
        assert_eq!(hops.len(), 3);
        assert_eq!(hops[1].2, None);
        let steps = shell_line(&[argv(&["/usr/sbin/networksetup", "-setdnsservers", "Wi-Fi", "1.1.1.1"]), argv(&["/bin/echo", "it's"])]);
        assert_eq!(steps, "'/usr/sbin/networksetup' '-setdnsservers' 'Wi-Fi' '1.1.1.1' && '/bin/echo' 'it'\\''s'");
    }

    #[test]
    fn say_it_and_previews() {
        assert_eq!(say_it(&Diagnose).as_deref(), Some("my internet isn't working"));
        assert_eq!(say_it(&BluetoothSet(false)).as_deref(), Some("turn bluetooth off"));
        let ctx = Context { cwd: None };
        assert!(preview(&FlushDns, &ctx).unwrap().contains("password"));
        assert!(preview(&Block("facebook.com".into()), &ctx).unwrap().contains("unblock facebook.com"));
        assert!(preview(&WifiSignal, &ctx).is_none());
        assert!(preview(&ProxyStatus, &ctx).is_none());
    }
}
