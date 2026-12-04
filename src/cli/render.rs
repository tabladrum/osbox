//! Colour and layout for answers in a terminal: headings, labels, aligned lists
//! with bars, sizes, bullets, and the things you can type picked out. With colour
//! off (a pipe, NO_COLOR) the caller prints the engine's text unchanged.
use super::Style;

const BAR: usize = 10;

/// The body of an answer, one string per printed line, indented under the title.
pub(super) fn body(lines: &[&str], style: &Style) -> Vec<String> {
    // Each line with where its continuation starts when it wraps (None: under its text).
    let mut out: Vec<(String, Option<usize>)> = vec![];
    let mut blank = true; // no blank line straight after the title
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim_end();
        if line.is_empty() {
            if !blank {
                out.push((String::new(), None));
            }
            blank = true;
            i += 1;
            continue;
        }
        blank = false;
        let run = lines[i..].iter().take_while(|l| pair(l).is_some()).count();
        if run > 0 {
            out.extend(pairs(&lines[i..i + run], style).into_iter().map(|l| (l, None)));
            i += run;
            continue;
        }
        let run = lines[i..].iter().take_while(|l| sized(l).is_some()).count();
        if run > 0 {
            out.extend(sizes(&lines[i..i + run], style));
            i += run;
            continue;
        }
        let over_list = lines.get(i + 1).is_some_and(|n| n.starts_with(' ') && !n.trim().is_empty());
        out.push((format!("  {}", one(line, over_list, style)), None));
        i += 1;
    }
    while out.last().is_some_and(|(l, _)| l.is_empty()) {
        out.pop();
    }
    match width() {
        Some(w) => out.iter().flat_map(|(l, hang)| wrap(l, w, *hang)).collect(),
        None => out.into_iter().map(|(l, _)| l).collect(),
    }
}

/// The terminal's width in columns, if known.
pub(super) fn width() -> Option<usize> {
    let mut size: libc::winsize = unsafe { std::mem::zeroed() };
    // SAFETY: TIOCGWINSZ writes one winsize into the struct we pass.
    if unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut size) } == 0 && size.ws_col > 0 {
        return Some(size.ws_col as usize);
    }
    std::env::var("COLUMNS").ok()?.parse().ok().filter(|w: &usize| *w > 0)
}

/// A long line broken at spaces to fit `width`. Continuation lines start under
/// the text (after the indent and any bullet), or `hang` columns in, and carry
/// the colour that was active where the line broke.
pub(super) fn wrap(line: &str, width: usize, hang: Option<usize>) -> Vec<String> {
    let mut cells: Vec<(usize, char)> = vec![];
    let mut chars = line.char_indices();
    while let Some((i, c)) = chars.next() {
        if c == '\x1b' {
            for (_, d) in chars.by_ref() {
                if d == 'm' {
                    break;
                }
            }
            continue;
        }
        cells.push((i, c));
    }
    let lead = cells.iter().take_while(|(_, c)| *c == ' ').count();
    let bullet = cells.get(lead).is_some_and(|(_, c)| *c == '•') && cells.get(lead + 1).is_some_and(|(_, c)| *c == ' ');
    let hang = hang.unwrap_or(lead + if bullet { 2 } else { 0 });
    if cells.len() <= width || width < hang + 20 {
        return vec![line.to_string()];
    }
    let mut out = vec![];
    let (mut cell, mut byte) = (0, 0);
    loop {
        let room = if out.is_empty() { width } else { width - hang };
        let prefix = if out.is_empty() { String::new() } else { format!("{}{}", " ".repeat(hang), active(&line[..byte])) };
        if cells.len() - cell <= room {
            out.push(format!("{prefix}{}", &line[byte..]));
            return out;
        }
        let Some(gap) = (cell + 1..=cell + room).rev().find(|k| cells[*k].1 == ' ') else {
            out.push(format!("{prefix}{}", &line[byte..]));
            return out;
        };
        let end = cells[gap].0;
        let reset = if active(&line[..end]).is_empty() { "" } else { "\x1b[0m" };
        out.push(format!("{prefix}{}{reset}", &line[byte..end]));
        cell = gap;
        while cell < cells.len() && cells[cell].1 == ' ' {
            cell += 1;
        }
        if cell == cells.len() {
            return out;
        }
        byte = cells[cell].0;
    }
}

/// The colour codes still in effect at the end of `text`.
fn active(text: &str) -> String {
    let since = text.rfind("\x1b[0m").map(|i| i + 4).unwrap_or(0);
    let mut codes = String::new();
    let mut rest = &text[since..];
    while let Some(i) = rest.find("\x1b[") {
        let Some(j) = rest[i..].find('m') else { break };
        codes.push_str(&rest[i..i + j + 1]);
        rest = &rest[i + j + 1..];
    }
    codes
}

/// The headline: bold, with the same highlights as the body.
pub(super) fn title(text: &str, style: &Style) -> String {
    style.paint("1", &inline(text, style, "1"))
}

fn one(line: &str, over_list: bool, style: &Style) -> String {
    let t = line.trim_start();
    let indent = &line[..line.len() - t.len()];
    if t.starts_with('⚠') {
        return format!("{indent}{}", style.paint("1;33", t));
    }
    if t.starts_with('🛑') {
        return format!("{indent}{}", style.paint("1;31", t));
    }
    if let Some(rest) = t.strip_prefix("• ") {
        return format!("{indent}{} {}", style.cyan("•"), inline(rest, style, ""));
    }
    if indent.is_empty() {
        let short = t.chars().count();
        let heading = (t.ends_with(':') && short <= 70) || (over_list && short <= 50 && !t.ends_with(['.', '!', '?', ')']));
        if heading {
            return style.paint("1;36", t);
        }
        if let Some((key, value)) = t.split_once(": ") {
            if key.split_whitespace().count() <= 3 && key.chars().count() <= 24 && !key.contains(['“', '`', '(', '"']) {
                return format!("{} {}", style.cyan(&format!("{key}:")), inline(value, style, ""));
            }
        }
    }
    format!("{indent}{}", inline(t, style, ""))
}

/// "  name — value": an indented line naming something and its value.
fn pair(line: &str) -> Option<(usize, &str, &str)> {
    let t = line.trim_start();
    if !line.starts_with(' ') || t.starts_with('•') {
        return None;
    }
    let (name, value) = t.split_once(" — ")?;
    (!name.trim().is_empty() && name.chars().count() <= 48).then(|| (line.len() - t.len(), name.trim(), value.trim()))
}

/// Names lined up; percentages and sizes get bars (sizes relative to the largest).
fn pairs(lines: &[&str], style: &Style) -> Vec<String> {
    let rows: Vec<(usize, &str, &str)> = lines.iter().filter_map(|l| pair(l)).collect();
    let width = rows.iter().map(|r| r.1.chars().count()).max().unwrap_or(0);
    let shares: Option<Vec<f64>> = match rows.iter().map(|r| percent(measure(r.2))).collect::<Option<Vec<f64>>>() {
        Some(p) => Some(p.iter().map(|v| v / 100.0).collect()),
        None => rows.iter().map(|r| bytes(measure(r.2))).collect::<Option<Vec<f64>>>().map(relative),
    };
    let measure_width = rows.iter().map(|r| measure(r.2).chars().count()).max().unwrap_or(0);
    rows.iter()
        .enumerate()
        .map(|(n, row)| {
            let (indent, name, value) = *row;
            let lead = " ".repeat(indent + 2);
            let pad = " ".repeat(width - name.chars().count());
            match &shares {
                Some(s) => {
                    let m = measure(value);
                    let note = &value[m.len()..];
                    let mpad = " ".repeat(measure_width - m.chars().count());
                    format!("{lead}{}{pad}  {}  {mpad}{}{}", soften(name, style), bar(s[n], style), style.paint("1;33", m), style.dim(note))
                }
                None => format!("{lead}{}{pad} {} {}", soften(name, style), style.dim("—"), inline(value, style, "")),
            }
        })
        .collect()
}

/// "  145.76 GB  ~/Projects": an indented line that starts with a size.
fn sized(line: &str) -> Option<(usize, &str, f64, &str)> {
    let t = line.trim_start();
    if !line.starts_with(' ') {
        return None;
    }
    let mut words = t.splitn(3, ' ');
    let (number, unit) = (words.next()?, words.next()?);
    let size = bytes(&format!("{number} {unit}"))?;
    let rest = words.next()?;
    rest.starts_with(' ').then(|| (line.len() - t.len(), &t[..number.len() + 1 + unit.len()], size, rest.trim()))
}

/// Size rows; a wrapped row continues under its name, past the bar.
fn sizes(lines: &[&str], style: &Style) -> Vec<(String, Option<usize>)> {
    let rows: Vec<(usize, &str, f64, &str)> = lines.iter().filter_map(|l| sized(l)).collect();
    let width = rows.iter().map(|r| r.1.chars().count()).max().unwrap_or(0);
    let shares = relative(rows.iter().map(|r| r.2).collect());
    let indent = rows.iter().map(|r| r.0).min().unwrap_or(0);
    rows.iter()
        .enumerate()
        .map(|(n, (_, size, _, rest))| {
            let pad = " ".repeat(width - size.chars().count());
            let (what, hint) = match rest.split_once(" → ") {
                Some((w, h)) => (w.trim_end(), format!("  {} {}", style.dim("→"), inline(h, style, ""))),
                None => (*rest, String::new()),
            };
            let line = format!("{}{pad}{}  {}  {}{hint}", " ".repeat(indent + 2), style.paint("1;33", size), bar(shares[n], style), soften(what, style));
            (line, Some(indent + 2 + width + 2 + BAR + 2))
        })
        .collect()
}

/// "138% (very busy)": the measure before a closing note.
fn measure(value: &str) -> &str {
    &value[..value.find(" (").unwrap_or(value.len())]
}

fn percent(value: &str) -> Option<f64> {
    value.strip_suffix('%')?.trim().parse::<f64>().ok().filter(|v| *v >= 0.0)
}

/// "1.9 GB" in bytes; None for anything else.
fn bytes(value: &str) -> Option<f64> {
    let (number, unit) = value.trim().split_once(' ')?;
    let scale = match unit {
        "bytes" | "B" => 1.0,
        "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        _ => return None,
    };
    number.replace(',', "").parse::<f64>().ok().filter(|v| *v >= 0.0).map(|v| v * scale)
}

fn relative(values: Vec<f64>) -> Vec<f64> {
    let top = values.iter().cloned().fold(0.0, f64::max);
    values.iter().map(|v| if top > 0.0 { v / top } else { 0.0 }).collect()
}

/// A bar of BAR cells for a share between 0 and 1, in eighths of a cell.
fn bar(share: f64, style: &Style) -> String {
    let eighths = (share.clamp(0.0, 1.0) * (BAR * 8) as f64).round() as usize;
    let mut filled = "█".repeat(eighths / 8);
    if eighths % 8 > 0 {
        filled.push(['▏', '▎', '▍', '▌', '▋', '▊', '▉'][eighths % 8 - 1]);
    }
    let used = filled.chars().count();
    format!("{}{}", style.cyan(&filled), style.dim(&"·".repeat(BAR - used)))
}

/// A closing "(…)" is a side note: dimmed.
fn soften(text: &str, style: &Style) -> String {
    match text.rfind(" (").filter(|_| text.ends_with(')')) {
        Some(i) => format!("{} {}", inline(&text[..i], style, ""), style.dim(&text[i + 1..])),
        None => inline(text, style, ""),
    }
}

/// Things to type (`code`, “say this”) in green, a "← note" in green, "→" dimmed.
/// `base` is the style to restore after each highlight (bold in a title).
fn inline(text: &str, style: &Style, base: &str) -> String {
    if !style.on {
        return text.to_string();
    }
    let restore = if base.is_empty() { String::new() } else { format!("\x1b[{base}m") };
    let mut out = String::new();
    let mut rest = text;
    loop {
        let next = ['`', '“', '←', '→'].iter().filter_map(|c| rest.find(*c).map(|i| (i, *c))).min_by_key(|(i, _)| *i);
        let Some((i, mark)) = next else {
            out.push_str(rest);
            return out;
        };
        out.push_str(&rest[..i]);
        let after = &rest[i + mark.len_utf8()..];
        let close = match mark {
            '`' => Some('`'),
            '“' => Some('”'),
            _ => None,
        };
        match (mark, close.and_then(|c| after.find(c).map(|j| (j, c)))) {
            ('`', Some((j, c))) => {
                out.push_str(&style.green(&after[..j]));
                rest = &after[j + c.len_utf8()..];
            }
            ('“', Some((j, c))) => {
                out.push_str(&style.green(&format!("“{}”", &after[..j])));
                rest = &after[j + c.len_utf8()..];
            }
            ('←', _) => {
                out.push_str(&style.green(&format!("←{after}")));
                rest = "";
            }
            ('→', _) => {
                out.push_str(&style.dim("→"));
                rest = after;
            }
            _ => {
                out.push(mark);
                rest = after;
                continue;
            }
        }
        out.push_str(&restore);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(s: &str) -> String {
        let mut out = String::new();
        let mut chars = s.chars();
        while let Some(c) = chars.next() {
            if c == '\x1b' {
                for d in chars.by_ref() {
                    if d == 'm' {
                        break;
                    }
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    #[test]
    fn lists_line_up_with_bars_and_keep_their_words() {
        let on = Style { on: true };
        let lines = ["Busiest (processor):", "  Visual Studio Code — 39%", "  o — 7%", "", "Memory: fine (24 GB installed).", "  busy — 138% (very busy)"];
        let out: Vec<String> = body(&lines, &on).iter().map(|l| plain(l)).collect();
        assert_eq!(out[0], "  Busiest (processor):");
        assert_eq!(out[1], "    Visual Studio Code  ███▉······  39%");
        assert_eq!(out[2], format!("    o{}▊·········   7%", " ".repeat(19)));
        assert_eq!(out[3], "");
        assert_eq!(out[4], "  Memory: fine (24 GB installed).");
        assert_eq!(out[5], "    busy  ██████████  138% (very busy)");
    }

    #[test]
    fn sizes_and_hints_keep_their_text() {
        let on = Style { on: true };
        let lines = ["  145.76 GB  ~/Projects", "   73.70 GB  App caches (Library/Caches)   → say “how big are my caches”"];
        let out: Vec<String> = sizes(&lines, &on).iter().map(|(l, _)| plain(l)).collect();
        assert_eq!(out[0], "    145.76 GB  ██████████  ~/Projects");
        assert_eq!(sizes(&lines, &on)[0].1, Some(27));
        assert!(out[1].starts_with("     73.70 GB  █████"), "{}", out[1]);
        assert!(out[1].ends_with("App caches (Library/Caches)  → say “how big are my caches”"), "{}", out[1]);
    }

    #[test]
    fn long_lines_wrap_under_their_bullet_and_keep_colour() {
        let line = format!("    • Restart soon. It clears out memory (say {}).", "\x1b[32m“restart my mac”\x1b[0m");
        let out = wrap(&line, 40, None);
        assert_eq!(out.iter().map(|l| plain(l)).collect::<Vec<_>>(), ["    • Restart soon. It clears out memory", "      (say “restart my mac”)."]);
        let green = wrap(&format!("  aaaa bbbb cccc dddd eeee ffff {}", "\x1b[32mgggg hhhh iiii\x1b[0m"), 40, None);
        assert!(green[0].ends_with("\x1b[0m") && green[1].starts_with("  \x1b[32m"), "{green:?}");
        assert_eq!(wrap("short", 40, None), ["short"]);
    }

    #[test]
    fn highlights_drop_only_backticks() {
        let on = Style { on: true };
        assert_eq!(plain(&inline("check with `command -v claude`. Say “undo”", &on, "")), "check with command -v claude. Say “undo”");
        assert_eq!(plain(&inline("an unmatched ` and “ stay", &on, "")), "an unmatched ` and “ stay");
        assert_eq!(inline("`x`", &Style { on: false }, ""), "`x`");
    }
}
