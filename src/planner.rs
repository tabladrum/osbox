//! Offline, bundled generative planner. Every proposed script requires confirmation.
use crate::{native, process};
use serde_json::{json, Value};
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

#[derive(Debug, Clone)]
pub struct Plan {
    pub summary: String,
    pub script: String,
    pub question: String,
}

fn paths() -> Result<(PathBuf, PathBuf), String> {
    let exe = std::env::current_exe().and_then(std::fs::canonicalize).map_err(|e| e.to_string())?;
    let runtime = std::env::var_os("OSBOX_PLANNER_RUNTIME")
        .map(PathBuf::from)
        .unwrap_or_else(|| exe.with_file_name("osbox-infer"));
    let model = std::env::var_os("OSBOX_PLANNER_MODEL")
        .map(PathBuf::from)
        .unwrap_or_else(|| exe.parent().unwrap().join("../Resources/planner.gguf"));
    Ok((runtime, model))
}

pub fn available() -> bool {
    paths().is_ok_and(|(runtime, model)| runtime.is_file() && model.is_file())
}

pub fn plan(request: &str, cwd: &Path, history: &[String]) -> Result<Plan, String> {
    let plan = retry_plan(|feedback| plan_once(request, cwd, history, feedback)).map_err(|error| {
        if error.starts_with("Planner returned invalid AppleScript:") {
            if std::env::var_os("OSBOX_DEBUG_PLANS").is_some() {
                eprintln!("Planner validation failed: {error}");
            }
            "OSBox generated an invalid AppleScript command and stopped the plan. Nothing was executed.".into()
        } else if repairable(&error) {
            if std::env::var_os("OSBOX_DEBUG_PLANS").is_some() {
                eprintln!("Planner validation failed: {error}");
            }
            "OSBox couldn't produce a valid command plan after two attempts. Nothing was executed. Please rephrase the task, or paste a command you have checked.".into()
        } else {
            error
        }
    })?;
    check_request_purpose(request, &plan.script)?;
    Ok(plan)
}

/// AppleScript can drive any app, and without a bundled scripting reference its
/// purpose can't be checked, so generated plans may not use it. The action
/// catalog covers everyday app automation; pasted commands run after review.
fn check_request_purpose(_request: &str, script: &str) -> Result<(), String> {
    // Check the original request, never the model-authored summary or history.
    if !script
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| w == "osascript")
    {
        return Ok(());
    }
    Err("I couldn't verify the purpose of this AppleScript proposal. Nothing was executed. Type “help” to see what OSBox can do directly, or paste a command you have checked.".to_owned())
}

fn repairable(error: &str) -> bool {
    [
        "Planner command is unavailable:",
        "Planner returned invalid shell syntax:",
        "Planner returned invalid JSON:",
        "Planner returned invalid plan:",
    ]
    .iter()
    .any(|prefix| error.starts_with(prefix))
}

fn retry_plan(
    mut generate: impl FnMut(Option<&str>) -> Result<Plan, String>,
) -> Result<Plan, String> {
    let mut feedback = None;
    for attempt in 0..2 {
        match generate(feedback.as_deref()) {
            Err(error) if attempt == 0 && repairable(&error) => feedback = Some(error),
            result => return result,
        }
    }
    unreachable!()
}

fn plan_once(
    request: &str,
    cwd: &Path,
    history: &[String],
    feedback: Option<&str>,
) -> Result<Plan, String> {
    let (runtime, model) = paths()?;
    if !available() {
        return Err("This runtime does not include the optional offline script planner. Use the built-in actions or paste a command to review.".into());
    }
    // Candidate evaluation is opt-in until both semantic and action regressions pass.
    let general_protocol = std::env::var("OSBOX_PLANNER_PROTOCOL").as_deref() == Ok("2");
    let instructions = if general_protocol {
        include_str!("../training/planner-system-v2.txt")
    } else {
        include_str!("../training/planner-system.txt")
    };
    let schema = if general_protocol {
        include_str!("../training/planner-schema-v2.json")
    } else {
        "{\"type\":\"object\"}"
    };
    let system = format!(
        "{}\nCurrent directory: {}. PATH: {}.\nPrior interaction (context only):\n{}",
        instructions,
        cwd.display(),
        native::SYSTEM_PATH,
        history.join("\n")
    );
    let request = match feedback {
        Some(error) => format!("Validation feedback about an earlier invalid proposal: {error}\nUse a command available in macOS. Return one complete JSON object with valid action fields and correctly escaped strings. If you cannot provide a valid command, use action=clarify with an empty script and explain the limitation. Return a corrected plan for this original request:\n{request}"),
        None => request.to_owned(),
    };
    let prompt = format!("<|im_start|>system\n{system}<|im_end|>\n<|im_start|>user\n{request}<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n");
    let mut file = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
    file.write_all(prompt.as_bytes())
        .map_err(|e| e.to_string())?;
    let output = process::run(
        Command::new(runtime)
            .arg("-m")
            .arg(model)
            .arg("-f")
            .arg(file.path())
            .args([
                "-n",
                "2048",
                "-c",
                "4096",
                "--temp",
                "0",
                "--seed",
                "42",
                "--no-conversation",
                "--no-display-prompt",
                "--simple-io",
                "--no-perf",
                "--verbosity",
                "0",
                "--log-colors",
                "off",
                "--offline",
                "--no-warmup",
                "--json-schema",
                schema,
            ]),
        Duration::from_secs(120),
        65536,
    )?;
    if output.code != Some(0) {
        return Err(format!("Offline planner failed: {}", output.stderr));
    }
    if std::env::var_os("OSBOX_DEBUG_PLANS").is_some() {
        eprintln!("Planner output: {}", output.stdout);
    }
    decode_response(&output.stdout, cwd)
}

fn decode_response(stdout: &str, cwd: &Path) -> Result<Plan, String> {
    // Only strip a leading thinking block. A literal </think> inside JSON is data.
    let response = stdout.trim_start();
    let response = if response.starts_with("<think>") {
        response
            .split_once("</think>")
            .ok_or("Planner returned invalid JSON: unfinished thinking block")?
            .1
    } else {
        response
    };
    let start = response
        .find('{')
        .ok_or("Planner returned invalid JSON: no object")?;
    // llama-completion appends its end-of-generation marker after the object.
    let mut stream = serde_json::Deserializer::from_str(&response[start..]).into_iter::<Value>();
    let value = stream
        .next()
        .ok_or("Planner returned invalid JSON: empty response")?
        .map_err(|e| format!("Planner returned invalid JSON: {e}"))?;
    let invalid = |error: String| {
        if error.starts_with("Planner returned invalid shell syntax:") {
            error
        } else {
            format!("Planner returned invalid plan: {error}")
        }
    };
    let plan = match value["action"].as_str() {
        Some("exec") => {
            let script = render_argv(&value["argv"]).map_err(invalid)?;
            decode(&json!({"summary":value["summary"],"script":script,"question":""}))
        }
        Some("run") => {
            decode(&json!({"summary":value["summary"],"script":value["script"],"question":""}))
        }
        Some("clarify") if value["script"].as_str() == Some("") => {
            decode(&json!({"summary":"Clarification","script":"","question":value["summary"]}))
        }
        Some("answer") if value["script"].as_str() == Some("") => {
            decode(&json!({"summary":"Explanation","script":"","question":value["summary"]}))
        }
        _ => Err("Planner returned an inconsistent action. Please clarify your request.".into()),
    }
    .map_err(invalid)?;
    let command = if value["action"].as_str() == Some("exec") {
        value["argv"].get(0).and_then(Value::as_str)
    } else if !plan.script.is_empty()
        && plan
            .script
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_./-".contains(&b))
    {
        Some(plan.script.as_str())
    } else {
        None
    };
    if let Some(command) = command {
        check_command(command, cwd)?;
    }
    if let Some(argv) = literal_argv(&plan.script) {
        if let Some(command) = argv.first() {
            if value["action"].as_str() != Some("exec") {
                check_command(command, cwd)?;
            }
            check_applescript(&argv)?;
        }
    }
    Ok(plan)
}

// A deliberately limited literal-word reader, never a shell evaluator. Leave
// expansions, pipelines, assignments and compound commands to zsh validation.
fn literal_argv(script: &str) -> Option<Vec<String>> {
    let mut chars = script.chars().peekable();
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    let mut started = false;
    while let Some(ch) = chars.next() {
        match quote {
            Some('\'') => {
                if ch == '\'' {
                    quote = None;
                } else {
                    word.push(ch);
                }
            }
            Some('"') => match ch {
                '"' => quote = None,
                '$' | '`' => return None,
                '\\' => {
                    let next = chars.next()?;
                    if !matches!(next, '$' | '`' | '"' | '\\' | '\n') {
                        word.push('\\');
                    }
                    if next != '\n' {
                        word.push(next);
                    }
                }
                _ => word.push(ch),
            },
            None => match ch {
                '\'' | '"' => {
                    quote = Some(ch);
                    started = true;
                }
                '\\' => {
                    let next = chars.next()?;
                    if next != '\n' {
                        word.push(next);
                        started = true;
                    }
                }
                '$' | '`' | ';' | '|' | '&' | '<' | '>' | '(' | ')' | '{' | '}' | '*' | '?'
                | '[' | ']' | '~' | '=' | '#' | '\n' => return None,
                c if c.is_whitespace() => {
                    if started {
                        words.push(std::mem::take(&mut word));
                        started = false;
                    }
                }
                _ => {
                    word.push(ch);
                    started = true;
                }
            },
            _ => unreachable!(),
        }
    }
    if quote.is_some() {
        return None;
    }
    if started {
        words.push(word);
    }
    Some(words)
}

fn check_applescript(argv: &[String]) -> Result<(), String> {
    if !matches!(
        argv.first().map(String::as_str),
        Some("osascript" | "/usr/bin/osascript")
    ) {
        return Ok(());
    }
    let mut source = Vec::new();
    let mut args = argv[1..].iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-e" => match args.next() {
                Some(code) => source.push(code.as_str()),
                None => return Ok(()),
            },
            "-l" => {
                if !args
                    .next()
                    .is_some_and(|language| language.eq_ignore_ascii_case("AppleScript"))
                {
                    return Ok(());
                }
            }
            "-s" => {
                if args.next().is_none() {
                    return Ok(());
                }
            }
            _ => return Ok(()),
        }
    }
    if source.is_empty() {
        return Ok(());
    }
    let source = source.join("\n");
    // Compilation is not universally passive: property initializers are evaluated
    // at compile time, and app terms can load an app dictionary. Conservatively
    // skip definitions, initializers, script loading and app terms, even inside
    // strings/comments. This is not a validator for arbitrary AppleScript.
    if source.contains(':')
        || source.split(|ch: char| !ch.is_alphanumeric()).any(|word| {
            [
                "application",
                "tell",
                "using",
                "use",
                "library",
                "property",
                "prop",
                "on",
                "to",
                "script",
            ]
            .iter()
            .any(|item| word.eq_ignore_ascii_case(item))
        })
    {
        return Ok(());
    }
    let directory = tempfile::tempdir().map_err(|e| e.to_string())?;
    let output = process::run(
        Command::new("/usr/bin/osacompile")
            .arg("-o")
            .arg(directory.path().join("check.scpt"))
            .arg("-e")
            .arg(source),
        Duration::from_secs(5),
        4096,
    )?;
    if output.code == Some(0) {
        Ok(())
    } else {
        Err(format!(
            "Planner returned invalid AppleScript: {}",
            output.stderr.trim()
        ))
    }
}

fn check_command(command: &str, cwd: &Path) -> Result<(), String> {
    // Resolve the literal name through zsh's native command/builtin lookup.
    // Passing it as $1 prevents executing any text from the model here.
    let output = process::run(
        Command::new("/bin/zsh")
            .args([
                "-f",
                "-c",
                "whence -w -- \"$1\"",
                "osbox-command-check",
                command,
            ])
            .env("PATH", native::SYSTEM_PATH)
            .current_dir(cwd),
        Duration::from_secs(2),
        4096,
    )?;
    if output.code == Some(0) {
        Ok(())
    } else {
        Err(format!("Planner command is unavailable: {command}"))
    }
}

// Render literal arguments, never shell fragments. Home-relative paths have an
// explicit representation so a literal "$HOME" remains literal data.
fn render_argv(value: &Value) -> Result<String, String> {
    let arguments = value.as_array().ok_or("Planner argv must be an array")?;
    if arguments.is_empty() || arguments.len() > 256 {
        return Err("Planner argv must contain 1 to 256 arguments".into());
    }
    let quote = |word: &str| {
        let reserved = [
            "if",
            "then",
            "else",
            "elif",
            "fi",
            "for",
            "while",
            "until",
            "do",
            "done",
            "case",
            "esac",
            "in",
            "function",
            "select",
            "repeat",
            "time",
            "coproc",
            "nocorrect",
            "noglob",
        ];
        if !word.is_empty()
            && !reserved.contains(&word)
            && word
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_./-".contains(&b))
        {
            word.to_owned()
        } else {
            format!("'{}'", word.replace('\'', "'\\''"))
        }
    };
    let mut words = Vec::new();
    for (index, argument) in arguments.iter().enumerate() {
        if let Some(word) = argument.as_str() {
            if word.contains('\0') || (index == 0 && word.is_empty()) {
                return Err("Invalid literal command argument".into());
            }
            words.push(quote(word));
        } else if index != 0 {
            let object = argument
                .as_object()
                .ok_or("Invalid command argument object")?;
            let suffix = object
                .get("home")
                .and_then(Value::as_str)
                .ok_or("Expected a home-relative path")?;
            if object.len() != 1
                || suffix.contains('\0')
                || (!suffix.is_empty() && !suffix.starts_with('/'))
            {
                return Err("Invalid home-relative path".into());
            }
            let escaped = suffix
                .replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace('$', "\\$")
                .replace('`', "\\`");
            words.push(format!("\"$HOME{escaped}\""));
        } else {
            return Err("Command name must be a literal string".into());
        }
    }
    let script = words.join(" ");
    if script.len() > 8192 {
        return Err("Planner script exceeds limits".into());
    }
    Ok(script)
}

fn decode(value: &Value) -> Result<Plan, String> {
    let field = |key: &str| {
        value[key]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("Missing planner field: {key}"))
    };
    let result = Plan {
        summary: field("summary")?,
        script: field("script")?,
        question: field("question")?,
    };
    if result.script.len() > 8192 || result.script.contains('\0') {
        return Err("Planner script exceeds limits".into());
    }
    if result.script.trim().is_empty() && result.question.trim().is_empty() {
        return Err("Planner did not produce an action or a clarification".into());
    }
    if !result.script.trim().is_empty() && !result.question.trim().is_empty() {
        return Err("Planner proposed an action while still asking for essential details. Please clarify the request.".into());
    }
    if !result.script.trim().is_empty() {
        let output = process::run(
            Command::new("/bin/zsh").args(["-f", "-n", "-c", &result.script]),
            Duration::from_secs(2),
            4096,
        )?;
        if output.code != Some(0) {
            return Err(format!(
                "Planner returned invalid shell syntax: {}",
                output.stderr
            ));
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explanations_cannot_create_executable_plans() {
        let directory = tempfile::tempdir().unwrap();
        let plan = decode_response(
            r#"{"action":"answer","script":"","summary":"Use the documented control in Settings."}"#,
            directory.path(),
        ).unwrap();
        assert!(plan.script.is_empty());
        assert_eq!(plan.question, "Use the documented control in Settings.");
        assert!(decode_response(
            r#"{"action":"answer","script":"touch should-not-exist","summary":"Explanation"}"#,
            directory.path(),
        )
        .is_err());
        assert!(!directory.path().join("should-not-exist").exists());
    }
    #[test]
    fn malformed_json_and_plan_fields_receive_one_retry() {
        let directory = tempfile::tempdir().unwrap();
        for broken in [
            r#"{"action":"run","script":"printf "hello"","summary":"Print"}"#,
            r#"{"action":"exec","argv":["printf","hello"]"#,
            r#"{"action":"exec","argv":[],"summary":"Bad arguments"}"#,
            r#"{"action":"run","script":"printf hello"}"#,
            "No plan",
        ] {
            let mut calls = 0;
            let result = retry_plan(|feedback| {
                calls += 1;
                if calls == 1 {
                    assert!(feedback.is_none());
                    decode_response(broken, directory.path())
                } else {
                    assert!(repairable(feedback.unwrap()));
                    decode_response(
                        r#"{"action":"exec","argv":["printf","hello"],"summary":"Print hello"}"#,
                        directory.path(),
                    )
                }
            })
            .unwrap();
            assert_eq!(calls, 2);
            assert_eq!(result.script, "printf hello");
            let mut attempts = 0;
            assert!(retry_plan(|_| {
                attempts += 1;
                decode_response(broken, directory.path())
            })
            .is_err());
            assert_eq!(attempts, 2);
        }
    }
    #[test]
    fn json_strings_keep_quotes_unicode_and_thinking_tags() {
        let directory = tempfile::tempdir().unwrap();
        let literal = "a \"quoted\" path \\ café </think>\nnext line";
        let value = json!({"action":"exec","argv":["printf","%s",literal],"summary":"Print text"});
        for response in [
            value.to_string() + " [end of text]",
            format!("<think>done</think>\n{value}"),
        ] {
            let plan = decode_response(&response, directory.path()).unwrap();
            assert_eq!(
                literal_argv(&plan.script),
                Some(vec!["printf".into(), "%s".into(), literal.into()])
            );
        }
    }
    #[test]
    fn literal_reader_never_expands_shell_code() {
        assert_eq!(
            literal_argv(r#"printf '%s' 'O'\''Connor' "a\q" ''"#),
            Some(vec![
                "printf".into(),
                "%s".into(),
                "O'Connor".into(),
                "a\\q".into(),
                "".into()
            ])
        );
        for script in [
            "echo $HOME",
            "echo $(touch marker)",
            "echo `touch marker`",
            "echo hi | cat",
            "echo x > file",
            "A=x echo hi",
            "echo *.txt",
            "echo x\necho y",
        ] {
            assert_eq!(literal_argv(script), None, "{script}");
        }
    }
    #[test]
    fn applescript_is_compiled_without_running_actions() {
        let directory = tempfile::tempdir().unwrap();
        let marker = directory.path().join("must-not-exist");
        let code = format!("do shell script \"touch '{}'\"", marker.display());
        check_applescript(&["osascript".into(), "-e".into(), code]).unwrap();
        assert!(!marker.exists(), "Compilation executed the action");
        for prefix in ["property x :", "prop x :", "on handler(x :"] {
            let source = format!(
                "{prefix} (do shell script \"touch '{}'\")",
                marker.display()
            );
            check_applescript(&["osascript".into(), "-e".into(), source]).unwrap();
            assert!(!marker.exists(), "Preflight executed an initializer");
        }
        check_applescript(&["osascript".into(), "-e".into(), "return 1 + 2".into()]).unwrap();
        check_applescript(&[
            "osascript".into(),
            "-e".into(),
            "set volume output volume 30".into(),
        ])
        .unwrap();
        assert!(check_applescript(&[
            "osascript".into(),
            "-e".into(),
            "set volume output brightness 0".into()
        ])
        .unwrap_err()
        .starts_with("Planner returned invalid AppleScript:"));
        assert!(check_applescript(&["osascript".into(), "-e".into(), "return (".into()]).is_err());
        // App terminology is deliberately not loaded during preview.
        check_applescript(&[
            "osascript".into(),
            "-e".into(),
            "tell application \"OSBox nonexistent app\" to activate".into(),
        ])
        .unwrap();
    }
    #[test]
    fn command_lookup_does_not_execute_model_text() {
        let directory = tempfile::tempdir().unwrap();
        assert!(check_command("dirname", directory.path()).is_ok());
        assert!(check_command("printf", directory.path()).is_ok());
        assert!(check_command("parent_dir", directory.path()).is_err());
        assert!(check_command("$(touch must-not-exist)", directory.path()).is_err());
        assert!(!directory.path().join("must-not-exist").exists());
    }
    #[test]
    fn invalid_command_gets_one_correction_attempt() {
        let mut calls = 0;
        let error = "Planner command is unavailable: parent_dir";
        let result = retry_plan(|feedback| {
            calls += 1;
            if calls == 1 {
                assert!(feedback.is_none());
            } else {
                assert_eq!(feedback, Some(error));
            }
            Err(error.to_owned())
        });
        assert_eq!(calls, 2);
        assert!(result.is_err());
        let mut calls = 0;
        assert!(retry_plan(|_| {
            calls += 1;
            Err("Offline planner failed".into())
        })
        .is_err());
        assert_eq!(calls, 1);
    }
    #[test]
    fn literal_arguments_survive_shell_metacharacters() {
        let value = "O'Connor $HOME $(printf injected) `printf nope`\n[?]*; x=y";
        let script = render_argv(&json!(["printf", "%s", value])).unwrap();
        let output = process::run(
            Command::new("/bin/zsh").args(["-f", "-c", &script]),
            Duration::from_secs(2),
            4096,
        )
        .unwrap();
        assert_eq!(output.code, Some(0));
        assert_eq!(output.stdout, value);
    }
    #[test]
    fn home_reference_expands_only_the_home_prefix() {
        let suffix = "/a'b $HOME $(printf nope) `printf nope`";
        let script = render_argv(&json!(["printf", "%s", {"home": suffix}])).unwrap();
        let output = process::run(
            Command::new("/bin/zsh").args(["-f", "-c", &script]),
            Duration::from_secs(2),
            4096,
        )
        .unwrap();
        assert_eq!(output.code, Some(0));
        assert_eq!(
            output.stdout,
            format!("{}{suffix}", std::env::var("HOME").unwrap())
        );
    }
    #[test]
    fn malformed_arguments_are_rejected() {
        for value in [
            json!([]),
            json!([""]),
            json!([{"home":"/bin/echo"}]),
            json!(["echo", {"home":"relative"}]),
            json!(["echo", {"home":"", "extra":1}]),
            json!(["echo", null]),
            json!(["echo", "a\u{0}b"]),
        ] {
            assert!(render_argv(&value).is_err(), "{value}");
        }
    }
    #[test]
    fn refuses_incomplete_ambiguous_and_invalid_plans() {
        assert!(decode(&json!({"summary":"x","script":"echo 'broken","question":""})).is_err());
        assert!(
            decode(&json!({"summary":"x","script":"touch x","question":"Which file?"})).is_err()
        );
        assert!(decode(&json!({"summary":"x","script":"","question":""})).is_err());
        assert!(decode(&json!({"summary":"x","script":"","question":"Which file?"})).is_ok());
        assert!(
            decode(&json!({"summary":"x","script":"printf '%s' 'a b' | wc -c","question":""}))
                .is_ok()
        );
    }
}
