#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#[cfg(target_os = "macos")]
mod actions;
mod cli;
mod engine;
#[cfg(target_os = "linux")]
mod legacy;
mod model;
#[cfg(target_os = "macos")]
mod native;
mod intent;
mod os;
#[cfg(target_os = "macos")]
mod planner;
#[cfg(unix)]
mod process;
mod recipes;
use engine::{nonce, Session};
use std::{
    io::{BufRead, Read, Write},
    time::{Duration, Instant},
};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};
fn header<'a>(req: &'a Request, name: &str) -> Option<&'a str> {
    req.headers()
        .iter()
        .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str())
}
fn send(req: Request, code: u16, mime: &str, body: &str) {
    let mut res = Response::from_string(body).with_status_code(StatusCode(code));
    for (key,value) in [("Content-Type",mime),("Cache-Control","no-store"),("X-Content-Type-Options","nosniff"),("Referrer-Policy","no-referrer"),("Content-Security-Policy","default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'")]{
        res.add_header(Header::from_bytes(key,value).unwrap());
    }
    let _ = req.respond(res);
}
fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    #[cfg(unix)]
    process::install_shutdown_handler();
    #[cfg(target_os = "macos")]
    if std::env::args().any(|a| a == "--native-inventory") {
        println!("{}", serde_json::to_string_pretty(&native::inventory())?);
        return Ok(());
    }
    // Routing check for tests and training data: one request per stdin line,
    // one JSON result per line. Nothing is executed.
    #[cfg(target_os = "macos")]
    if std::env::args().any(|a| a == "--route-lines") {
        for line in std::io::stdin().lock().lines() {
            let line = line?;
            let routed = actions::route_fixing(&line);
            let confirm = actions::take_confirm();
            let routed = routed.map(|(r, note)| match r {
                actions::Routed::Act(a) => serde_json::json!({"act": format!("{a:?}"), "read_only": actions::read_only(&a), "confirm": confirm, "note": note}),
                actions::Routed::Reply(t) => serde_json::json!({"reply": format!("{note}{t}")}),
            });
            println!("{}", serde_json::json!({"input": line, "routed": routed}));
        }
        return Ok(());
    }
    // Developer check: the intent model's reading of each request (runs nothing).
    if std::env::args().any(|a| a == "--intent-lines") {
        for line in std::io::stdin().lock().lines() {
            let line = line?;
            let p = intent::predict(&line);
            println!("{}", serde_json::json!({"input": line, "explain_probability": intent::explanation_probability(&line), "family": p.as_ref().map(|p| p.family.clone()), "prob": p.as_ref().map(|p| p.prob), "slots": p.as_ref().map(|p| p.slots.clone()), "others": p.as_ref().map(|p| p.others.clone())}));
        }
        return Ok(());
    }
    // Developer check: the new interpreter's outcome for each request (runs nothing).
    if std::env::args().any(|a| a == "--interpret-lines") {
        for line in std::io::stdin().lock().lines() {
            let line = line?;
            let o = actions::interpret::interpret(&line);
            let confirm = o.needs_confirmation(&line);
            let routed = o.routed.map(|r| match r {
                actions::Routed::Act(a) => serde_json::json!({"act": format!("{a:?}"), "read_only": actions::read_only(&a), "confirm": confirm, "note": o.note}),
                actions::Routed::Reply(t) => serde_json::json!({"reply": format!("{}{t}", o.note)}),
            });
            let reading = o.reading.map(|(b, p)| serde_json::json!({"behavior": format!("{b:?}"), "behavior_p": p.behavior, "op": p.family, "prob": p.prob, "slots": p.slots}));
            // Choices offered back to the person, as the actions they would ask for.
            let offers: Vec<String> = actions::take_items().iter().filter_map(|i| i["open"].as_str()?.strip_prefix("ask:").map(str::to_string)).filter_map(|ask| match actions::route(&ask) {
                Some(actions::Routed::Act(a)) => Some(format!("{a:?}")),
                _ => None,
            }).collect();
            println!("{}", serde_json::json!({"input": line, "routed": routed, "source": format!("{:?}", o.source), "reading": reading, "offers": offers}));
        }
        return Ok(());
    }
    // Developer tool: derive and verify typed templates (runs nothing).
    if std::env::args().any(|a| a == "--derive-typed") {
        for line in std::io::stdin().lock().lines() {
            let line = line?;
            if let Ok(row) = serde_json::from_str::<serde_json::Value>(&line) {
                println!("{}", actions::typed::derive(&row));
            }
        }
        return Ok(());
    }
    if std::env::args().any(|a| a == "--stdio") {
        return serve_stdio();
    }
    // `o …` is the independently installed CLI, using the same engine as the app.
    if let Some(code) = cli::run() {
        std::process::exit(code);
    }
    // The old browser page only starts when asked for by name: OSBox is the Mac app
    // and the `o` command. Anything else (like --help) shows how to use it.
    if !std::env::args().any(|a| a == "--web") {
        println!("OSBox: independently installed Mac app and `o` CLI, with a common runtime.\n\n  o <request>        do one thing, e.g.  o turn on dark mode\n  o                  a conversation in the terminal\n  o 3                open result 3 of the last list\n\nInstall the CLI from OSBox-cli.zip (sh install.sh) or the osbox-cli Homebrew formula.\nThe app does not install or remove the CLI.\n\nDeveloper modes: --stdio (the app's engine), --route-lines (show what requests route to; runs nothing).");
        let unknown = std::env::args().skip(1).any(|a| a != "--help" && a != "-h");
        std::process::exit(if unknown { 2 } else { 0 });
    }
    let server = Server::http("127.0.0.1:0")?;
    let host = server.server_addr().to_string();
    let origin = format!("http://{host}");
    let token = nonce();
    let url = format!("{origin}/#{token}");
    if std::env::args().any(|a| a == "--no-browser") {
        println!("{url}");
    } else {
        os::launch(&url)?;
    }
    let mut session = Session::default();
    let mut last = Instant::now();
    while last.elapsed() < Duration::from_secs(1800) {
        let Some(mut req) = server.recv_timeout(Duration::from_secs(1))? else {
            continue;
        };
        if header(&req, "Host") != Some(&host) {
            send(req, 403, "text/plain", "Unknown host");
            continue;
        }
        if req.method() == &Method::Get {
            let (mime, data) = match req.url() {
                "/" => ("text/html; charset=utf-8", include_str!("../ui/index.html")),
                "/app.js" => ("text/javascript", include_str!("../ui/app.js")),
                "/style.css" => ("text/css", include_str!("../ui/style.css")),
                _ => {
                    send(req, 404, "text/plain", "Missing resource");
                    continue;
                }
            };
            send(req, 200, mime, data);
            continue;
        }
        if req.method() != &Method::Post
            || req.url() != "/ask"
            || header(&req, "Origin") != Some(&origin)
            || header(&req, "X-OSBox-Key") != Some(&token)
        {
            send(req, 403, "text/plain", "Request denied");
            continue;
        }
        let ticket = header(&req, "X-OSBox-Preview").unwrap_or("").to_string();
        let mut body = String::new();
        if req.body_length().is_none_or(|s| s > 4096)
            || req
                .as_reader()
                .take(4097)
                .read_to_string(&mut body)
                .is_err()
            || body.len() > 4096
        {
            send(req, 400, "text/plain", "Invalid request");
            continue;
        }
        last = Instant::now();
        let data = session.ask(&body, &ticket);
        let quit = data["quit"] == true;
        send(req, 200, "application/json", &data.to_string());
        if quit {
            break;
        }
    }
    Ok(())
}

// The native window owns this process. EOF closes the session without opening
// a listening socket; preview tickets retain the same one-use semantics.
fn serve_stdio() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    let mut session = Session::default();
    loop {
        let mut line = Vec::new();
        if input.by_ref().take(32769).read_until(b'\n', &mut line)? == 0 {
            break;
        }
        if line.len() > 32768 {
            return Err("Native request exceeds 32 KiB".into());
        }
        let request = serde_json::from_slice::<serde_json::Value>(&line);
        let _ = actions::take_items();
        let mut result = match request {
            Ok(ref value) if value["text"].as_str().is_some_and(|s| s.len() <= 4096) => session
                .ask(
                    value["text"].as_str().unwrap(),
                    value["preview"].as_str().unwrap_or(""),
                ),
            _ => {
                serde_json::json!({"text":"Invalid request", "debug":"Expected a text request of at most 4096 bytes.", "elapsed_ms":0})
            }
        };
        // Clickable rows the answer produced (events, emails, files, contacts).
        let items = actions::take_items();
        if !items.is_empty() && result.is_object() {
            result["items"] = serde_json::Value::Array(items);
        }
        serde_json::to_writer(&mut output, &result)?;
        output.write_all(b"\n")?;
        output.flush()?;
        if result["quit"] == true {
            break;
        }
    }
    Ok(())
}
