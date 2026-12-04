//! Clipboard, screenshots, documents, photos, video, audio and quick tools: ACTIONS.md sections 18, 19, 20 and 27.
//! Interface used by actions/mod.rs: route → start (preview or run) → run.
//!
//! Files are never overwritten: every conversion writes a new file next to the
//! original ("report (PDF).pdf", "photo (rotated).jpg") and journals it, so
//! "undo" moves the new file to the Trash. Cocoa frameworks (PDFKit, Vision,
//! ImageIO, CoreImage, AVFoundation, NaturalLanguage, DictionaryServices) are
//! reached through JavaScript for Automation with file paths passed as
//! arguments, never spliced into script text.
use super::{done, files, journal, mac, router::Req, Act, Context, Outcome};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

// ---------- Typed actions ----------

/// Which file(s) the request means.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum Src {
    /// Names or paths typed in the request.
    Given(Vec<String>),
    /// "this file": the selection in the front Finder window.
    Selected,
}

/// Where text comes from.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum Input {
    Text(String),
    File(Src),
    Clipboard,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum Case {
    Upper,
    Lower,
    Title,
    Sentence,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum Span {
    Days,
    Weeks,
    Months,
    Years,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
pub struct Day {
    pub year: Option<i32>,
    pub month: u32,
    pub day: u32,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum DateQ {
    /// n may be negative ("90 days ago").
    Offset(i64, Span),
    Until(Day, String),
    Since(Day, String),
    Weekday(Day, String),
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum Action {
    // 18. Clipboard and screenshots
    ClipboardShow,
    ClipboardClear,
    Screenshot,
    ScreenshotWindow,
    // 19. Text, documents and conversions
    WordCount(Input),
    PageCount(Src),
    DocToPdf(Src),
    DocToText(Src),
    Define(String),
    ReadAloud(Input),
    MergePdfs(Src),
    PdfText(Src),
    /// Pages from–to (1-based); None splits every page into its own file.
    SplitPdf(Src, Option<(u32, u32)>),
    CompressPdf(Src),
    RotatePdf(Src, i32),
    Ocr(Src),
    Translate(Option<String>, Option<String>),
    SpeechToFile(Input),
    ChangeCase(Case, Option<String>),
    PlainText,
    // 20. Photos, video and audio
    RotateImage(Src, i32),
    ImageInfo(Src),
    CompressVideo(Src),
    ConvertVideo(Src, String),
    MediaLength(Src),
    RecordScreen(u32),
    StripLocation(Src),
    ExtractAudio(Src),
    ConvertAudio(Src, String),
    PlayAudio(Src),
    RecordAudio(u32),
    Thumbnail(Src),
    ImportIphone,
    /// Stops a recording, reading aloud or playback that OSBox started.
    StopMedia,
    // 27. Quick tools
    Calculate(String),
    ConvertUnits(f64, String, String),
    TimeIn(String, String),
    DateMath(DateQ),
    MonthCalendar(Option<u32>, Option<i32>),
    Password(usize, bool),
    QrCode(String),
    Currency(f64, String, String),
}

/// Help topic: (title, words that select it in "help <topic>", examples).
pub const HELP: (&str, &[&str], &str) = (
    "Clipboard, screenshots, documents, photos, video, audio and quick tools",
    &["media", "clipboard", "screenshot", "pdf", "document", "photo", "image", "video", "audio", "convert", "calculator", "tools", "units", "password", "qr"],
    "Clipboard and screenshots
  what's on my clipboard · clear clipboard · take a screenshot · screenshot this window

Documents and text (select the file in Finder, or type its name)
  how many words in report.docx · how many pages in this PDF
  convert this Word file to PDF · convert this doc to plain text
  merge these PDFs · take pages 3-5 out of this PDF · make this PDF smaller · rotate this PDF
  copy the text out of this PDF · get the text from this screenshot
  define serendipity · read this text to me · turn this text into an audio file
  make this uppercase · paste without formatting

Photos, video and audio
  rotate this photo · what size is this photo · strip location from these photos
  make this video smaller · convert MOV to MP4 · how long is this video · thumbnail of this video
  get the audio from this video · convert to M4A · play this audio
  record my screen for 2 minutes · record a voice memo · stop recording · get photos off my iPhone

Quick tools (offline)
  what's 15% of 240 · 5 miles in km · what time is it in Tokyo
  what date is 90 days from now · days until christmas · show this month's calendar
  make me a strong password · make a QR code for https://example.com
  100 dollars in rupees (uses the internet, asks first)

New files are saved next to the original with a new name; originals are never changed.",
);

// ---------- File kinds ----------

const DOC_EXTS: &[&str] = &["txt", "text", "md", "markdown", "rtf", "rtfd", "doc", "docx", "odt", "html", "htm", "webarchive", "wordml"];
const PDF_EXTS: &[&str] = &["pdf"];
const IMAGE_EXTS: &[&str] = &["jpg", "jpeg", "png", "heic", "heif", "tif", "tiff", "gif", "bmp", "webp"];
const VIDEO_EXTS: &[&str] = &["mov", "mp4", "m4v", "3gp"];
const AUDIO_EXTS: &[&str] = &["m4a", "mp3", "wav", "aiff", "aif", "aifc", "aac", "caf", "flac", "m4b", "m4r"];
/// Extensions of files sips can write back in the same format.
const IMAGE_WRITABLE: &[&str] = &["jpg", "jpeg", "png", "heic", "heif", "tif", "tiff", "gif", "bmp"];
/// Video containers that macOS can't open (no codec for them is built in).
const FOREIGN_VIDEO: &[&str] = &["mkv", "avi", "webm", "wmv", "flv"];

fn all_exts() -> impl Iterator<Item = &'static str> {
    DOC_EXTS.iter().chain(PDF_EXTS).chain(IMAGE_EXTS).chain(VIDEO_EXTS).chain(AUDIO_EXTS).chain(FOREIGN_VIDEO).chain(&["pages", "key", "numbers", "xlsx", "pptx", "csv"]).copied()
}

fn ext_of(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

// ---------- Routing ----------

const IMAGE_WORDS: &[&str] = &["photo", "photos", "image", "images", "picture", "pictures", "pic", "pics", "jpg", "jpeg", "png", "heic", "screenshot", "selfie"];
const VIDEO_WORDS: &[&str] = &["video", "videos", "movie", "movies", "clip", "clips", "mov", "mp4", "m4v", "recording", "film"];
const AUDIO_WORDS: &[&str] = &["audio", "sound", "song", "songs", "recording", "track", "voice", "memo", "podcast", "music", "m4a", "mp3", "wav", "aiff", "flac"];
const DOC_WORDS: &[&str] = &["word", "doc", "docx", "document", "documents", "rtf", "txt", "text", "html", "odt", "essay", "letter", "file", "markdown", "md"];

/// Returns an action only for requests this area clearly owns.
pub fn route(r: &Req) -> Option<Action> {
    route_quick(r)
        .or_else(|| route_clipboard(r))
        .or_else(|| route_capture(r))
        .or_else(|| route_documents(r))
        .or_else(|| route_media(r))
}

const CONVERT: &[&str] = &["convert", "turn", "change", "save", "export", "make", "transform", "switch", "get", "create"];

fn route_clipboard(r: &Req) -> Option<Action> {
    let clip = r.any(&["clipboard", "pasteboard"]) || r.any_ph(&["i copied", "i've copied", "i have copied", "what's copied", "whats copied", "what is copied", "copied text", "did i copy", "what i copied", "what have i copied"]);
    // Text transforms work on the clipboard or on text after a colon.
    if (r.any_ph(&["paste without formatting", "remove formatting", "remove the formatting", "strip formatting", "strip the formatting", "clear formatting", "clear the formatting", "without formatting", "unformatted", "make it plain text", "plain text on my clipboard", "plain text clipboard"]) || (clip && r.has("formatting") && r.any(&["remove", "strip", "clear"])))
        && !r.any(&["pdf", "doc", "docx", "word", "document", "rtf"])
    {
        return Some(Action::PlainText);
    }
    if let Some(case) = case_of(r) {
        let text = super::router::after_colon(&r.raw).or_else(|| super::router::quoted(&r.raw));
        return Some(Action::ChangeCase(case, text));
    }
    if !clip {
        return None;
    }
    if r.any(&["read", "speak"]) && r.any(&["aloud", "loud", "me", "out"]) {
        return Some(Action::ReadAloud(Input::Clipboard));
    }
    if r.any_ph(&["how many words", "word count", "count the words", "count words"]) {
        return Some(Action::WordCount(Input::Clipboard));
    }
    if r.any(&["clear", "empty", "wipe", "erase", "delete", "reset", "clean"]) {
        return Some(Action::ClipboardClear);
    }
    if r.any(&["what", "what's", "whats", "show", "see", "view", "check", "display", "is", "on", "in", "contents"]) {
        return Some(Action::ClipboardShow);
    }
    None
}

fn case_of(r: &Req) -> Option<Case> {
    if r.any(&["password", "file", "files", "folder", "rename", "filename", "filenames"]) {
        return None;
    }
    let target = r.any(&["this", "it", "text", "clipboard", "copied", "these", "selection"]) || super::router::after_colon(&r.raw).is_some();
    if !target && !r.starts("uppercase") && !r.starts("lowercase") {
        return None;
    }
    if r.any(&["uppercase", "caps", "capitals", "capital"]) || r.ph("upper case") {
        if r.any_ph(&["capital letter", "capitalize each", "capitalise each", "first letter", "each word"]) {
            return Some(Case::Title);
        }
        return Some(Case::Upper);
    }
    if r.any(&["lowercase"]) || r.ph("lower case") || r.ph("small letters") {
        return Some(Case::Lower);
    }
    if r.ph("title case") || r.any(&["capitalize", "capitalise"]) {
        return Some(Case::Title);
    }
    if r.ph("sentence case") {
        return Some(Case::Sentence);
    }
    None
}

/// Seconds from "for 2 minutes", "for 30 seconds"; default otherwise.
fn duration_secs(r: &Req, default: u32) -> u32 {
    for (i, w) in r.w.iter().enumerate() {
        let n = w.parse::<f64>().ok().or_else(|| match w.as_str() {
            "one" | "a" | "an" => Some(1.0), "two" => Some(2.0), "three" => Some(3.0), "four" => Some(4.0),
            "five" => Some(5.0), "six" => Some(6.0), "seven" => Some(7.0), "eight" => Some(8.0),
            "nine" => Some(9.0), "ten" => Some(10.0), "fifteen" => Some(15.0), "thirty" => Some(30.0),
            _ => None,
        });
        let Some(n) = n else { continue };
        let unit = r.w.get(i + 1).map(String::as_str).unwrap_or("");
        let secs = match unit {
            "s" | "sec" | "secs" | "second" | "seconds" => n,
            "m" | "min" | "mins" | "minute" | "minutes" => n * 60.0,
            "h" | "hr" | "hour" | "hours" => n * 3600.0,
            _ => continue,
        };
        return (secs.round() as u32).clamp(1, 3 * 3600);
    }
    if r.ph("half an hour") {
        return 1800;
    }
    if r.ph("an hour") {
        return 3600;
    }
    if r.ph("a minute") {
        return 60;
    }
    default
}

fn route_capture(r: &Req) -> Option<Action> {
    let screen_rec = r.any_ph(&["record my screen", "record the screen", "record screen", "screen recording", "record a video of my screen", "record a video of the screen", "screen record", "record what's on my screen", "record my desktop", "capture my screen as a video", "video of my screen"]);
    let settingsy = r.any(&["permission", "permissions", "allow", "settings", "privacy", "where", "find", "location", "folder", "saved", "go", "stop"]);
    if r.any_ph(&["stop recording", "stop the recording", "stop screen recording", "stop the screen recording", "stop the voice memo", "stop voice memo", "stop reading", "stop speaking", "stop talking", "stop reading aloud", "stop playing the file", "stop the audio file", "stop the sound file", "stop playing the audio file", "stop playing this file", "finish recording", "end recording", "end the recording"]) {
        return Some(Action::StopMedia);
    }
    if screen_rec && !settingsy {
        return Some(Action::RecordScreen(duration_secs(r, 300)));
    }
    if (r.any_ph(&["voice memo", "voice note", "record audio", "record my voice", "record sound", "record a voice", "audio recording", "record from the microphone", "record from microphone", "record from my mic", "record from the mic", "record me", "record myself talking"]) && !settingsy && r.any(&["record", "make", "start", "take", "new", "create"]))
        && !r.any(&["play", "find", "show", "list"])
    {
        return Some(Action::RecordAudio(duration_secs(r, 300)));
    }
    let shot = r.any(&["screenshot", "screengrab", "screencap"]) || r.any_ph(&["screen shot", "screen capture", "capture my screen", "capture the screen", "capture this window", "capture the window", "picture of my screen", "picture of the screen", "snapshot of my screen", "print screen"]);
    if !shot {
        return None;
    }
    if r.any(&["screenshots", "find", "where", "search", "list", "text", "words", "location", "folder", "saved", "save", "settings", "format", "recent", "latest", "last", "delete", "files", "shortcut", "keyboard", "keys", "how", "read", "ocr", "copy", "rotate", "size", "convert", "write", "ask", "question", "markup"]) || r.any_ph(&["what's in", "whats in", "what is in"]) {
        return None;
    }
    if r.any(&["window", "app"]) {
        return Some(Action::ScreenshotWindow);
    }
    Some(Action::Screenshot)
}

/// File names or paths typed in the request.
pub fn file_refs(raw: &str) -> Vec<String> {
    let mut out = vec![];
    let mut tokens: Vec<String> = vec![];
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (None, '"' | '“') => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
                quote = Some(if c == '"' { '"' } else { '”' });
            }
            (Some(q), c) if c == q => {
                tokens.push(std::mem::take(&mut current));
                quote = None;
            }
            (None, '\\') => {
                if let Some(n) = chars.next() {
                    current.push(n);
                }
            }
            (None, c) if c.is_whitespace() => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            (_, c) => current.push(c),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    // Unquoted names with spaces: "convert My Holiday Video.mov to mp4".
    let is_media_name = |t: &str| {
        Path::new(t).extension().map(|e| e.to_string_lossy().to_lowercase()).is_some_and(|e| all_exts().any(|k| k == e))
            && Path::new(t).file_stem().is_some_and(|s| !s.is_empty() && !s.to_string_lossy().starts_with('.'))
    };
    // An unquoted absolute/home path can itself contain spaces. Join through
    // its filename extension, stopping at another path or a request delimiter.
    // Otherwise `/tmp/Annual Report.docx` becomes two unrelated source files.
    let mut i = 0;
    while i < tokens.len() {
        if (tokens[i].starts_with('/') || tokens[i].starts_with("~/")) && !is_media_name(&tokens[i]) {
            let mut end = None;
            for j in i + 1..tokens.len() {
                let word = tokens[j].trim_end_matches([',', '.', '?', '!', ';']);
                if word.contains('/') || matches!(word.to_lowercase().as_str(), "to" | "into" | "from" | "and" | "with" | "as" | "using") {
                    break;
                }
                if is_media_name(word) {
                    end = Some(j);
                    break;
                }
            }
            if let Some(end) = end {
                let joined = tokens[i..=end].join(" ");
                tokens.splice(i..=end, [joined]);
            }
        }
        i += 1;
    }
    let spaced = if raw.contains('"') || raw.contains('“') { Vec::new() } else { files::spaced_names(raw, &is_media_name) };
    for t in tokens {
        let t = t.trim_matches(|c: char| matches!(c, ',' | '?' | '!' | ';' | ')' | '(' | '\'' | '‘' | '’')).trim_end_matches(['.', ':']).trim();
        if let Some(full) = spaced.iter().find(|s| s.ends_with(t) && s.len() > t.len() && is_media_name(t)) {
            out.push(full.clone());
            continue;
        }
        if t.is_empty() || t.contains("://") || t.starts_with("www.") || t.contains('@') {
            continue;
        }
        let pathy = (t.starts_with('/') && t.len() > 1) || t.starts_with("~/");
        let named = Path::new(t)
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .is_some_and(|e| all_exts().any(|k| k == e))
            && Path::new(t).file_stem().is_some_and(|s| !s.is_empty() && !s.to_string_lossy().starts_with('.'));
        if pathy || named {
            out.push(t.to_string());
        }
    }
    out
}

pub(super) fn src(r: &Req) -> Src {
    let refs = file_refs(&r.raw);
    if refs.is_empty() {
        Src::Selected
    } else {
        Src::Given(refs)
    }
}

fn mentions_ext(r: &Req, exts: &[&str]) -> bool {
    file_refs(&r.raw).iter().any(|f| exts.contains(&ext_of(Path::new(f)).as_str())) || r.any(exts)
}

/// Degrees clockwise from "left", "right", "180", "upside down".
fn degrees(r: &Req) -> i32 {
    if r.any(&["left", "counterclockwise", "anticlockwise", "counter-clockwise", "anti-clockwise", "270"]) {
        270
    } else if r.any(&["180", "upside"]) || r.ph("upside down") {
        180
    } else {
        90
    }
}

/// "pages 3-5", "pages 3 to 5", "page 4".
fn page_range(r: &Req) -> Option<(u32, u32)> {
    let lower = r.raw.to_lowercase().replace(['–', '—'], "-");
    let words: Vec<String> = lower
        .split(|c: char| c.is_whitespace() || c == ',')
        .flat_map(|w| {
            let w = w.trim_matches(|c: char| !c.is_alphanumeric() && c != '-');
            if w.contains('-') && w.split('-').all(|p| p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty()) {
                let parts: Vec<&str> = w.split('-').collect();
                vec![parts[0].to_string(), "to".into(), parts[1].to_string()]
            } else {
                vec![w.to_string()]
            }
        })
        .filter(|w| !w.is_empty())
        .collect();
    let i = words.iter().position(|w| w == "page" || w == "pages")?;
    let first: u32 = words.get(i + 1)?.parse().ok()?;
    let second = match words.get(i + 2).map(String::as_str) {
        Some("to" | "through" | "thru" | "and" | "till" | "until") => words.get(i + 3).and_then(|w| w.parse().ok()).unwrap_or(first),
        _ => first,
    };
    (first >= 1 && second >= first).then_some((first, second))
}

fn route_documents(r: &Req) -> Option<Action> {
    let pdf = r.any(&["pdf", "pdfs"]) || mentions_ext(r, PDF_EXTS);
    let image = r.any(IMAGE_WORDS) || mentions_ext(r, IMAGE_EXTS);
    let doc = r.any(DOC_WORDS) || mentions_ext(r, DOC_EXTS);
    let finding = r.any(&["find", "search", "locate", "where", "list"]);

    // Translation
    // Subtitles and captions in another language, languages for offline use: Apple's guide.
    let translate_guide = r.any(&["subtitles", "captions", "download", "offline", "translator"]) || r.ph("without internet");
    if (r.has("translate") || r.any_ph(&["in spanish", "into spanish"]) && r.any(&["say", "translate"])) && !translate_guide {
        let lang = ["to", "into", "in"].iter().find_map(|k| {
            let w = r.after(k)?;
            language_name(w).map(str::to_string)
        });
        // "translate thank you very much to italian": the words between.
        let between = || {
            let lower = r.raw.to_lowercase();
            let start = lower.find("translate ")? + "translate ".len();
            let lang = lang.as_ref()?.to_lowercase();
            let end = [" to ", " into ", " in "].iter().filter_map(|k| lower.rfind(&format!("{k}{lang}"))).max()?;
            let text = r.raw.get(start..end)?.trim();
            (!text.is_empty() && !matches!(text.to_lowercase().as_str(), "this" | "it" | "that" | "the clipboard" | "my clipboard" | "this text" | "the selected text")).then(|| text.to_string())
        };
        let text = super::router::after_colon(&r.raw).or_else(|| super::router::quoted(&r.raw)).or_else(between);
        return Some(Action::Translate(text, lang));
    }
    // Dictionary
    if let Some(word) = define_word(r) {
        return Some(Action::Define(word));
    }
    if finding {
        return None;
    }
    // Word and page counts
    if r.any_ph(&["how many words", "word count", "count the words", "count words", "number of words", "how many characters", "character count", "count the characters"]) {
        if let Some(text) = super::router::after_colon(&r.raw) {
            if file_refs(&text).is_empty() {
                return Some(Action::WordCount(Input::Text(text)));
            }
        }
        return Some(Action::WordCount(Input::File(src(r))));
    }
    if r.any_ph(&["how many pages", "page count", "number of pages", "count the pages", "how long is this pdf", "how long is this document"]) {
        return Some(Action::PageCount(src(r)));
    }
    // Speech to an audio file (before "read aloud" and audio conversions)
    let audio_out = r.any_ph(&["audio file", "sound file", "audio version", "mp3", "m4a", "audiobook", "spoken audio", "voice recording", "speech file", "an audio"]);
    let texty = r.any(&["text", "speech", "words", "document", "spoken", "article", "essay", "pdf", "docx", "story"]) || mentions_ext(r, DOC_EXTS);
    if audio_out && texty && !r.any(&["video", "movie", "clip", "song", "music", "podcast"]) && r.any(&["turn", "convert", "save", "make", "create", "into", "as", "export", "record"]) {
        return Some(Action::SpeechToFile(text_input(r, false)));
    }
    if r.any(&["read", "speak"]) && r.any(&["aloud", "loud", "me", "out"]) || r.any_ph(&["text to speech", "say this", "say it out loud", "say this out loud", "speak this", "speak it", "read this text", "read it to me", "read this to me", "read this document", "read this pdf"]) {
        // A paper, letter or book page seen by the camera (Magnifier), what you
        // type spoken for you (Live Speech), alerts, the voice itself: Apple's guide.
        let elsewhere = r.any(&["voice", "camera", "paper", "letter", "book", "around", "alerts", "announcements", "type", "call", "phone"]);
        if !elsewhere && !r.any(&["error", "command", "manual", "screen", "email", "emails", "mail", "messages", "notifications", "news"]) {
            return Some(Action::ReadAloud(text_input(r, true)));
        }
    }
    // OCR before PDF text: "text from this screenshot/image".
    let text_from = r.any_ph(&["text from", "text out of", "text in", "text on", "words from", "words in", "words out of", "extract text", "extract the text", "copy text", "copy the text", "read the text", "get text", "get the text", "grab the text", "pull the text", "pull text"]);
    if (text_from && image && !pdf) || r.any(&["ocr"]) || r.any_ph(&["recognize text", "recognise text", "text recognition", "scan the text", "scan text"]) {
        return Some(Action::Ocr(src(r)));
    }
    if text_from && pdf {
        return Some(Action::PdfText(src(r)));
    }
    // PDF tools
    if pdf {
        if r.any(&["merge", "combine", "join", "together", "concatenate", "append"]) || r.any_ph(&["put these together", "into one pdf", "into one file", "into a single pdf", "one pdf"]) {
            return Some(Action::MergePdfs(src(r)));
        }
        if r.any(&["smaller", "compress", "shrink", "reduce", "lighter", "tinier"]) || r.any_ph(&["file size", "too big", "too large", "less space"]) {
            return Some(Action::CompressPdf(src(r)));
        }
        if r.any(&["rotate", "turn", "rotated", "sideways", "upside"]) && !r.any(&["into", "to"]) || r.any_ph(&["rotate this", "turn this pdf"]) {
            return Some(Action::RotatePdf(src(r), degrees(r)));
        }
        if let Some(range) = page_range(r) {
            if r.any(&["take", "extract", "split", "save", "get", "pull", "copy", "separate", "out", "keep", "make", "remove"]) {
                return Some(Action::SplitPdf(src(r), Some(range)));
            }
        }
        if r.any(&["split", "separate", "burst"]) || r.any_ph(&["each page", "every page", "one file per page", "separate pages"]) {
            return Some(Action::SplitPdf(src(r), None));
        }
    }
    // Document conversions
    let converting = r.any(CONVERT);
    let to_pdf = r.any_ph(&["to pdf", "into pdf", "into a pdf", "as pdf", "as a pdf", "to a pdf", "pdf version", "in pdf"]);
    if converting && to_pdf && !image && (doc || !mentions_ext(r, &[VIDEO_EXTS, AUDIO_EXTS].concat())) {
        if !r.any(&["webpage", "website", "page", "email", "screenshot"]) || mentions_ext(r, DOC_EXTS) {
            return Some(Action::DocToPdf(src(r)));
        }
    }
    let to_text = r.any_ph(&["plain text", "to text", "to txt", "into text", "as text", "as plain text", "text file", "txt file", "into txt"]);
    if converting && to_text && (doc || pdf) && !image && !r.any(&["speech", "audio"]) {
        if pdf && !mentions_ext(r, DOC_EXTS) && !r.any(&["word", "doc", "docx", "document", "rtf"]) {
            return Some(Action::PdfText(src(r)));
        }
        return Some(Action::DocToText(src(r)));
    }
    None
}

/// Text after a colon or in quotes; a named file; the clipboard; or the selected file.
fn text_input(r: &Req, file_word: bool) -> Input {
    if let Some(text) = super::router::after_colon(&r.raw) {
        if file_refs(&text).is_empty() {
            return Input::Text(text);
        }
    }
    let refs = file_refs(&r.raw);
    if !refs.is_empty() {
        return Input::File(Src::Given(refs));
    }
    if let Some(q) = super::router::quoted(&r.raw) {
        return Input::Text(q);
    }
    if r.any(&["document", "pdf", "doc", "docx", "essay", "article"]) || (file_word && r.has("file")) {
        return Input::File(Src::Selected);
    }
    Input::Clipboard
}

fn define_word(r: &Req) -> Option<String> {
    let w = &r.w;
    let candidate = if r.starts("define") && w.len() == 2 {
        w.get(1)
    } else if r.starts("define the word") || r.starts("look up the word") {
        w.get(3)
    } else if (r.starts("what does") && w.last().map(String::as_str) == Some("mean") && w.len() == 4) || (r.starts("what's the meaning of") && w.len() == 5) || (r.starts("whats the meaning of") && w.len() == 5) {
        w.get(2).filter(|_| r.starts("what does")).or_else(|| w.last())
    } else if (r.starts("meaning of") || r.starts("definition of")) && w.len() == 3 {
        w.get(2)
    } else if (r.starts("what is the meaning of") || r.starts("what is the definition of") || r.starts("what's the definition of")) && w.len() == 6 - usize::from(r.starts("what's")) {
        w.last()
    } else if r.starts("look up") && r.any(&["dictionary", "definition"]) {
        w.get(2).filter(|x| !matches!(x.as_str(), "the" | "a" | "in"))
    } else {
        None
    }?;
    let word = candidate.trim_matches(|c: char| !c.is_alphabetic() && c != '-' && c != '\'');
    if word.is_empty() || !word.chars().all(|c| c.is_alphabetic() || c == '-' || c == '\'') || matches!(word, "this" | "that" | "it" | "error" | "command") {
        return None;
    }
    // "what does EACCES mean" is an error code, not a word.
    let raw_word = r.raw.split_whitespace().find(|t| t.to_lowercase().trim_matches(|c: char| !c.is_alphanumeric()) == word).unwrap_or("");
    if raw_word.len() > 3 && raw_word.chars().filter(|c| c.is_alphabetic()).all(|c| c.is_uppercase()) {
        return None;
    }
    Some(word.to_string())
}

fn language_name(word: &str) -> Option<&'static str> {
    Some(match word {
        "english" => "English",
        "spanish" => "Spanish",
        "french" => "French",
        "german" => "German",
        "italian" => "Italian",
        "portuguese" => "Portuguese",
        "japanese" => "Japanese",
        "chinese" | "mandarin" => "Chinese",
        "korean" => "Korean",
        "russian" => "Russian",
        "arabic" => "Arabic",
        "hindi" => "Hindi",
        "dutch" => "Dutch",
        "polish" => "Polish",
        "turkish" => "Turkish",
        "ukrainian" => "Ukrainian",
        "vietnamese" => "Vietnamese",
        "thai" => "Thai",
        "indonesian" => "Indonesian",
        _ => return None,
    })
}

fn audio_target(r: &Req) -> Option<String> {
    for (i, w) in r.w.iter().enumerate() {
        if matches!(w.as_str(), "to" | "into" | "as" | "in") {
            if let Some(next) = r.w.get(i + 1) {
                let next = if matches!(next.as_str(), "a" | "an") { r.w.get(i + 2)? } else { next };
                let fmt = next.trim_start_matches('.');
                if matches!(fmt, "m4a" | "aac" | "wav" | "wave" | "aiff" | "aif" | "flac" | "caf" | "alac" | "mp3") {
                    return Some(match fmt {
                        "wave" => "wav".into(),
                        "aif" => "aiff".into(),
                        other => other.to_string(),
                    });
                }
            }
        }
    }
    None
}

fn video_target(r: &Req) -> Option<String> {
    for (i, w) in r.w.iter().enumerate() {
        if matches!(w.as_str(), "to" | "into" | "as") {
            let next = r.w.get(i + 1)?;
            let next = if matches!(next.as_str(), "a" | "an") { r.w.get(i + 2)? } else { next };
            let fmt = next.trim_start_matches('.');
            if matches!(fmt, "mp4" | "mov" | "m4v" | "quicktime") {
                return Some(if fmt == "quicktime" { "mov".into() } else { fmt.into() });
            }
        }
    }
    None
}

fn route_media(r: &Req) -> Option<Action> {
    let image = r.any(IMAGE_WORDS) || mentions_ext(r, IMAGE_EXTS);
    let video = r.any(VIDEO_WORDS) || mentions_ext(r, VIDEO_EXTS);
    let audio = r.any(AUDIO_WORDS) || mentions_ext(r, AUDIO_EXTS);
    if r.any(&["find", "search", "locate", "list", "where"]) && !r.any(&["iphone", "ipad"]) {
        return None;
    }
    // iPhone import
    // Streaming to the Mac, syncing to the iPhone, a photo straight into a document
    // (Continuity Camera): not an import.
    let not_import = r.any(&["stream", "unsync", "sync", "movies", "pages", "insert", "option", "drag", "mirroring"]) || r.any_ph(&["to my iphone", "to iphone", "to my ipad", "into pages"]);
    if r.any(&["iphone", "ipad", "camera", "phone"]) && !not_import && !r.any(&["delete", "remove", "erase", "synced"]) && (image || video || r.any(&["pictures", "pics"])) && r.any(&["get", "import", "copy", "transfer", "download", "move", "off", "from", "onto", "pull", "bring", "sync"]) || r.ph("image capture") {
        return Some(Action::ImportIphone);
    }
    // Location removal
    if r.any(&["location", "gps", "geotag", "geotags", "geolocation", "coordinates", "geodata"]) && r.any(&["remove", "strip", "delete", "erase", "hide", "clean", "without", "scrub", "wipe", "take"]) && (image || r.any(&["these", "this", "them"])) {
        return Some(Action::StripLocation(src(r)));
    }
    // Thumbnails
    if r.any(&["thumbnail", "thumbnails", "thumb"]) || r.ph("poster frame") || r.ph("preview image") {
        return Some(Action::Thumbnail(src(r)));
    }
    // Lengths
    if r.any_ph(&["how long is", "length of", "duration of", "how many minutes is", "how many seconds is", "video length", "song length", "running time", "runtime of"]) && (video || audio) && !r.any(&["pdf", "document"]) {
        return Some(Action::MediaLength(src(r)));
    }
    // Audio out of video
    if (r.any(&["audio", "sound", "soundtrack", "music"]) && r.any_ph(&["from this", "from the", "from my", "out of", "from a", "from"]) && video && r.any(&["get", "extract", "rip", "pull", "save", "take", "keep", "copy", "separate", "only", "just"]))
        || r.any_ph(&["extract audio", "extract the audio", "rip the audio", "rip audio", "audio only", "only the audio", "just the audio", "only the sound", "just the sound"])
    {
        return Some(Action::ExtractAudio(src(r)));
    }
    let converting = r.any(CONVERT);
    // Video conversions and compression
    if let Some(fmt) = video_target(r) {
        if converting || r.ph(&format!("to {fmt}")) || (video && r.ph(&format!("as {fmt}")) && r.any(&["need", "want"])) {
            return Some(Action::ConvertVideo(src(r), fmt));
        }
    }
    if video && r.any(&["smaller", "compress", "shrink", "reduce", "lighter", "tinier"]) || video && r.any_ph(&["file size", "too big", "too large", "less space"]) {
        if !image {
            return Some(Action::CompressVideo(src(r)));
        }
    }
    // Audio conversion
    if let Some(fmt) = audio_target(r) {
        if converting || r.starts("to") {
            if video && !audio {
                return Some(Action::ExtractAudio(src(r)));
            }
            return Some(Action::ConvertAudio(src(r), fmt));
        }
    }
    // Play a sound file
    if r.starts("play") || r.starts("listen to") {
        let named_audio = mentions_ext(r, AUDIO_EXTS);
        if named_audio || r.any_ph(&["this audio", "this sound", "this recording", "this voice memo", "this file", "the file", "this audio file", "this sound file", "this song file", "the audio file", "the sound file", "that file", "the selected file"]) {
            return Some(Action::PlayAudio(src(r)));
        }
        return None;
    }
    // Images
    if image && !video && !r.any(&["pdf"]) {
        if r.any(&["rotate", "rotated", "sideways", "upside"]) || (r.has("turn") && r.any(&["left", "right", "around", "clockwise", "counterclockwise", "anticlockwise"])) {
            return Some(Action::RotateImage(src(r), degrees(r)));
        }
        if r.any_ph(&["what size", "how big", "how large", "dimensions", "resolution", "megapixels", "image size", "photo size", "picture size", "image details", "photo details", "image info", "photo info", "picture details", "image information", "photo information", "how many pixels", "details of this", "info on this", "info about this", "information about this"]) || (r.any(&["dimensions", "resolution", "megapixels", "pixels"]) && r.any(&["this", "the", "my"])) {
            return Some(Action::ImageInfo(src(r)));
        }
    }
    if r.has("rotate") && !video && !r.any(&["screen", "display", "monitor"]) && mentions_ext(r, IMAGE_EXTS) {
        return Some(Action::RotateImage(src(r), degrees(r)));
    }
    None
}

// ---------- Quick tools routing ----------

fn route_quick(r: &Req) -> Option<Action> {
    if let Some(a) = route_password(r).or_else(|| route_qr(r)).or_else(|| route_time(r)) {
        return Some(a);
    }
    if let Some((n, from, to)) = parse_conversion(&r.raw) {
        match (unit(&from), unit(&to)) {
            (Some(a), Some(b)) if a.cat == b.cat => return Some(Action::ConvertUnits(n, a.names[0].into(), b.names[0].into())),
            _ => {}
        }
        if let (Some(a), Some(b)) = (currency(&from), currency(&to)) {
            if a != b {
                return Some(Action::Currency(n, a.into(), b.into()));
            }
        }
    }
    if let Some(q) = parse_date_question(r) {
        return Some(Action::DateMath(q));
    }
    if let Some((m, y)) = route_month(r) {
        return Some(Action::MonthCalendar(m, y));
    }
    if let Some(expr) = math_expression(&r.raw) {
        return Some(Action::Calculate(expr));
    }
    None
}

fn route_password(r: &Req) -> Option<Action> {
    if !r.any(&["password", "passwords", "passcode", "passphrase"]) {
        return None;
    }
    if r.any(&["wifi", "change", "reset", "forgot", "forgotten", "account", "user", "keychain", "saved", "show", "my", "login", "admin", "remove", "delete", "app", "zip", "pdf", "lock", "protect", "find", "where", "passwords"]) {
        return None;
    }
    if !r.any(&["make", "generate", "create", "new", "random", "strong", "give", "suggest", "need", "secure", "good"]) {
        return None;
    }
    let mut length = 20;
    for (i, w) in r.w.iter().enumerate() {
        if let Ok(n) = w.parse::<usize>() {
            if r.w.get(i + 1).is_none_or(|n| matches!(n.as_str(), "characters" | "chars" | "character" | "letters" | "long" | "digit" | "digits" | "char")) {
                length = n;
            }
        }
    }
    let symbols = !(r.any_ph(&["no symbols", "without symbols", "no special", "without special", "letters and numbers only", "only letters and numbers", "no punctuation"]));
    Some(Action::Password(length.clamp(8, 128), symbols))
}

fn route_qr(r: &Req) -> Option<Action> {
    if !(r.has("qr") || r.ph("qr code") || r.any(&["qrcode"])) || r.any(&["wifi", "read", "scan", "scanner", "decode"]) {
        return None;
    }
    if !r.any(&["make", "create", "generate", "for", "code", "give", "turn", "build"]) {
        return None;
    }
    let content = super::router::after_colon(&r.raw)
        .filter(|c| !c.starts_with("//"))
        .or_else(|| super::router::quoted(&r.raw))
        .or_else(|| {
            r.raw
                .split_whitespace()
                .find(|t| t.contains("://") || t.starts_with("www.") || (t.contains('.') && t.contains('/')))
                .map(|t| t.trim_end_matches(['.', ',', '?', '!']).to_string())
        })
        .or_else(|| {
            let lower = r.raw.to_lowercase();
            let i = lower.find(" for ")?;
            let text = r.raw[i + 5..].trim().trim_end_matches(['?', '!']).trim();
            let text = text.strip_prefix("this ").or_else(|| text.strip_prefix("the ")).unwrap_or(text);
            (!text.is_empty() && !matches!(text, "link" | "this link" | "it" | "this" | "url" | "website")).then(|| text.to_string())
        });
    // A full URL beats the "for …" text.
    let content = match (&content, super::router::after_colon(&r.raw)) {
        (_, Some(c)) if c.starts_with("//") => r.raw.split_whitespace().find(|t| t.contains("://")).map(str::to_string),
        _ => content,
    };
    Some(Action::QrCode(content.unwrap_or_default()))
}

fn route_time(r: &Req) -> Option<Action> {
    let lower = r.raw.to_lowercase();
    let lower = lower.trim().trim_end_matches(['?', '.', '!']).to_string();
    let starts = ["what time is it in ", "what's the time in ", "whats the time in ", "what is the time in ", "time in ", "current time in ", "what time is it now in ", "what time is it right now in ", "local time in ", "the time in ", "tell me the time in ", "show the time in ", "show me the time in "];
    let place = starts.iter().find_map(|p| lower.strip_prefix(p)).or_else(|| lower.strip_suffix(" time now").or_else(|| lower.strip_suffix(" local time")).filter(|p| !p.contains(' ') || p.split(' ').count() <= 3))?;
    let place = place.trim().trim_end_matches(" now").trim_end_matches(" right now").trim();
    let zone = time_zone(place)?;
    Some(Action::TimeIn(title_case(place), zone))
}

fn route_month(r: &Req) -> Option<(Option<u32>, Option<i32>)> {
    if !r.any(&["calendar", "cal"]) {
        return None;
    }
    if r.any(&["event", "events", "meeting", "meetings", "appointment", "appointments", "add", "my", "on", "schedule", "invite", "app", "open", "busy", "free", "today", "tomorrow", "week"]) {
        return None;
    }
    let month = r.w.iter().find_map(|w| month_number(w));
    let year = r.w.iter().find_map(|w| w.parse::<i32>().ok().filter(|y| (1900..=2200).contains(y)));
    let ok = r.any_ph(&["this month's calendar", "this months calendar", "calendar for this month", "month calendar", "calendar of this month", "show the calendar", "show a calendar", "show calendar", "calendar for", "next month's calendar", "next months calendar", "calendar of", "print calendar"]) || r.s.trim() == "calendar" || r.s.trim() == "cal";
    if !ok {
        return None;
    }
    if r.any_ph(&["next month's", "next months", "next month"]) {
        let (y, m, _) = today();
        let (y, m) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
        return Some((Some(m), Some(y)));
    }
    Some((month, year.filter(|_| month.is_some()).or(year)))
}

// ---------- Start / run ----------

/// First step: run read-only and reversible actions; return Outcome::Confirm for
/// ⚠️ (deletes/changes data), 🌐 (internet) and 🔐 (admin) actions.
pub fn start(a: Action, ctx: &Context) -> Result<Outcome, String> {
    match &a {
        Action::ClipboardClear => {
            let what = clipboard_summary();
            Ok(Outcome::Confirm {
                text: format!("Clear the clipboard? It now holds {what}. After clearing, Paste does nothing until you copy something new. OSBox doesn't keep a copy, so this can't be undone."),
                act: Act::Media(a),
            })
        }
        Action::Currency(n, from, to) => Ok(Outcome::Confirm {
            text: format!("Converting {} {from} to {to} needs today's exchange rates from the internet. OSBox will ask open.er-api.com for the {from} rates; nothing else is sent.", num(*n)),
            act: Act::Media(a),
        }),
        _ => run(a, ctx),
    }
}

/// Runs the action (after Apply when start asked for confirmation).
pub fn run(a: Action, ctx: &Context) -> Result<Outcome, String> {
    match a {
        Action::ClipboardShow => clipboard_show(),
        Action::ClipboardClear => clipboard_clear(),
        Action::Screenshot => screenshot(false),
        Action::ScreenshotWindow => screenshot(true),
        Action::WordCount(input) => word_count(input, ctx),
        Action::PageCount(s) => page_count(&s, ctx),
        Action::DocToPdf(s) => doc_to_pdf(&s, ctx),
        Action::DocToText(s) => doc_to_text(&s, ctx),
        Action::Define(word) => define(&word),
        Action::ReadAloud(input) => read_aloud(input, ctx),
        Action::MergePdfs(s) => merge_pdfs(&s, ctx),
        Action::PdfText(s) => pdf_text(&s, ctx),
        Action::SplitPdf(s, range) => split_pdf(&s, range, ctx),
        Action::CompressPdf(s) => compress_pdf(&s, ctx),
        Action::RotatePdf(s, deg) => rotate_pdf(&s, deg, ctx),
        Action::Ocr(s) => ocr(&s, ctx),
        Action::Translate(text, lang) => translate(text, lang),
        Action::SpeechToFile(input) => speech_to_file(input, ctx),
        Action::ChangeCase(case, text) => change_case(case, text),
        Action::PlainText => plain_text(),
        Action::RotateImage(s, deg) => rotate_image(&s, deg, ctx),
        Action::ImageInfo(s) => image_info(&s, ctx),
        Action::CompressVideo(s) => compress_video(&s, ctx),
        Action::ConvertVideo(s, fmt) => convert_video(&s, &fmt, ctx),
        Action::MediaLength(s) => media_length(&s, ctx),
        Action::RecordScreen(secs) => record_screen(secs),
        Action::StripLocation(s) => strip_location(&s, ctx),
        Action::ExtractAudio(s) => extract_audio(&s, ctx),
        Action::ConvertAudio(s, fmt) => convert_audio(&s, &fmt, ctx),
        Action::PlayAudio(s) => play_audio(&s, ctx),
        Action::RecordAudio(secs) => record_audio(secs),
        Action::Thumbnail(s) => thumbnail(&s, ctx),
        Action::ImportIphone => import_iphone(),
        Action::StopMedia => stop_media(),
        Action::Calculate(expr) => {
            let value = calc(&expr)?;
            done(format!("{} = {}", expr.trim(), num(value)), format!("Evaluated “{expr}” in OSBox (offline)."))
        }
        Action::ConvertUnits(n, from, to) => {
            let (a, b) = (unit(&from).ok_or("Unknown unit")?, unit(&to).ok_or("Unknown unit")?);
            let value = convert_units(n, a, b).ok_or("Those units measure different things, so they can't be converted.")?;
            // "1 cup", not "1 cups".
            let one = |x: f64, label: &str| if (x - 1.0).abs() < 1e-9 && label.ends_with('s') && !label.ends_with("ss") && label.len() > 2 { label[..label.len() - 1].to_string() } else { label.to_string() };
            done(format!("{} {} = {} {}", num(n), one(n, a.label), num(value), one(value, b.label)), "Converted with OSBox's built-in unit table (offline).")
        }
        Action::TimeIn(place, zone) => time_in(&place, &zone),
        Action::DateMath(q) => {
            let (y, m, d) = today();
            done(date_answer(&q, (y, m, d)), "Calculated from today's date (offline).")
        }
        Action::MonthCalendar(m, y) => month_calendar(m, y),
        Action::Password(len, symbols) => {
            let pw = password(len, symbols)?;
            done(
                format!("Here's a new {len}-character password:\n\n{pw}\n\nIt was made on this Mac from secure random numbers and isn't saved anywhere. Copy it into your password manager (the Passwords app) now."),
                "Generated with the system's secure random source (getrandom).",
            )
        }
        Action::QrCode(text) => qr_code(&text, ctx),
        Action::Currency(n, from, to) => currency_convert(n, &from, &to),
    }
}

/// The phrase to type for this action, used to answer "how do I …".
pub fn say_it(a: &Action) -> Option<String> {
    Some(match a {
        Action::ClipboardShow => "what's on my clipboard".into(),
        Action::ClipboardClear => "clear clipboard".into(),
        Action::Screenshot => "take a screenshot".into(),
        Action::ScreenshotWindow => "screenshot this window".into(),
        Action::WordCount(_) => "how many words in this document".into(),
        Action::PageCount(_) => "how many pages in this PDF".into(),
        Action::DocToPdf(_) => "convert this Word file to PDF".into(),
        Action::DocToText(_) => "convert this doc to plain text".into(),
        Action::Define(w) => format!("define {w}"),
        Action::ReadAloud(_) => "read this text to me".into(),
        Action::MergePdfs(_) => "merge these PDFs".into(),
        Action::PdfText(_) => "copy the text out of this PDF".into(),
        Action::SplitPdf(_, Some((a, b))) => format!("take pages {a}-{b} out of this PDF"),
        Action::SplitPdf(_, None) => "split this PDF into pages".into(),
        Action::CompressPdf(_) => "make this PDF smaller".into(),
        Action::RotatePdf(..) => "rotate this PDF".into(),
        Action::Ocr(_) => "get the text from this screenshot".into(),
        Action::Translate(..) => "translate this to Spanish".into(),
        Action::SpeechToFile(_) => "turn this text into an audio file".into(),
        Action::ChangeCase(Case::Upper, _) => "make this uppercase".into(),
        Action::ChangeCase(Case::Lower, _) => "make this lowercase".into(),
        Action::ChangeCase(Case::Title, _) => "make this title case".into(),
        Action::ChangeCase(Case::Sentence, _) => "make this sentence case".into(),
        Action::PlainText => "paste without formatting".into(),
        Action::RotateImage(..) => "rotate this photo".into(),
        Action::ImageInfo(_) => "what size is this photo".into(),
        Action::CompressVideo(_) => "make this video smaller".into(),
        Action::ConvertVideo(_, f) => format!("convert this video to {}", f.to_uppercase()),
        Action::MediaLength(_) => "how long is this video".into(),
        Action::RecordScreen(_) => "record my screen".into(),
        Action::StripLocation(_) => "strip location from these photos".into(),
        Action::ExtractAudio(_) => "get the audio from this video".into(),
        Action::ConvertAudio(_, f) => format!("convert this audio to {}", f.to_uppercase()),
        Action::PlayAudio(_) => "play this audio".into(),
        Action::RecordAudio(_) => "record a voice memo".into(),
        Action::Thumbnail(_) => "thumbnail of this video".into(),
        Action::ImportIphone => "get photos off my iPhone".into(),
        Action::StopMedia => "stop recording".into(),
        Action::Calculate(e) => format!("what's {e}"),
        Action::ConvertUnits(n, a, b) => format!("{} {a} in {b}", num(*n)),
        Action::TimeIn(p, _) => format!("what time is it in {p}"),
        Action::DateMath(_) => "what date is 90 days from now".into(),
        Action::MonthCalendar(..) => "show this month's calendar".into(),
        Action::Password(..) => "make me a strong password".into(),
        Action::QrCode(_) => "make a QR code for https://example.com".into(),
        Action::Currency(n, a, b) => format!("{} {a} in {b}", num(*n)),
    })
}

// ---------- Process helpers ----------

const PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

/// Runs a program with a longer timeout than mac::cmd (conversions can take minutes).
fn run_long(program: &str, args: &[&str], secs: u64) -> Result<String, String> {
    let out = crate::process::run(
        Command::new(program).args(args).env("PATH", PATH).env("LANG", "en_US.UTF-8"),
        Duration::from_secs(secs),
        4 << 20,
    )?;
    if out.code == Some(0) {
        Ok(out.stdout.trim().to_string())
    } else {
        let msg = if out.stderr.trim().is_empty() { out.stdout.trim() } else { out.stderr.trim() };
        Err(if msg.is_empty() { format!("{program} stopped (it may have timed out).") } else { msg.to_string() })
    }
}

/// Runs a JXA script with arguments. Text arguments are prefixed with "x" by the
/// caller (so a leading "-" is never read as an osascript option) and paths are absolute.
fn jxa(script: &str, args: &[&str], secs: u64) -> Result<String, String> {
    let mut all = vec!["-l", "JavaScript", "-e", script];
    all.extend_from_slice(args);
    run_long("/usr/bin/osascript", &all, secs).map_err(|e| jxa_message(&e))
}

/// "execution error: Error: Error: This PDF is locked. (-2700)" → "This PDF is locked."
pub fn jxa_message(e: &str) -> String {
    let t = e.trim();
    let t = t.rsplit_once("Error: ").map(|(_, m)| m).unwrap_or(t);
    let t = match t.rfind(" (-") {
        Some(i) if t.ends_with(')') => &t[..i],
        _ => t,
    };
    t.trim().to_string()
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Background processes OSBox started (recording, speech, playback): (kind, pid, stop file).
static RUNNING: Mutex<Vec<(&'static str, u32, Option<PathBuf>)>> = Mutex::new(Vec::new());
/// Files the running recordings will save, shown in Finder after "stop recording".
static RECORDING_FILES: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn remember_recording(out: &Path) {
    if let Ok(mut l) = RECORDING_FILES.lock() {
        l.push(out.to_path_buf());
    }
}

fn spawn_bg(kind: &'static str, program: &str, args: &[&str], stop_file: Option<PathBuf>) -> Result<u32, String> {
    use std::os::unix::process::CommandExt;
    let mut child = Command::new(program)
        .args(args)
        .env("PATH", PATH)
        .env("LANG", "en_US.UTF-8")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("Couldn't start {program}: {e}"))?;
    let pid = child.id();
    if let Ok(mut list) = RUNNING.lock() {
        list.push((kind, pid, stop_file));
    }
    std::thread::spawn(move || {
        let _ = child.wait();
        if let Ok(mut list) = RUNNING.lock() {
            list.retain(|(_, p, _)| *p != pid);
        }
    });
    Ok(pid)
}

fn stop_media() -> Result<Outcome, String> {
    let list: Vec<_> = RUNNING.lock().map(|l| l.clone()).unwrap_or_default();
    if list.is_empty() {
        return done("Nothing OSBox started is recording or playing right now.", "No background media process.");
    }
    let mut stopped = vec![];
    for (kind, pid, stop_file) in &list {
        match stop_file {
            // The voice recorder checks for this file and finishes the recording cleanly.
            Some(f) => {
                let _ = fs::write(f, b"stop");
            }
            None => unsafe {
                // SIGINT lets screencapture finish writing the movie file.
                libc::kill(*pid as i32, if *kind == "screen recording" { libc::SIGINT } else { libc::SIGTERM });
            },
        }
        stopped.push(*kind);
    }
    std::thread::sleep(Duration::from_millis(800));
    // Show where the recordings went (they finish writing within a moment).
    let saved: Vec<PathBuf> = RECORDING_FILES.lock().map(|mut l| std::mem::take(&mut *l)).unwrap_or_default();
    let mut shown = false;
    for _ in 0..10 {
        let ready: Vec<PathBuf> = saved.iter().filter(|p| p.exists()).cloned().collect();
        if !ready.is_empty() && ready.len() == saved.len() {
            shown = mac::reveal(&ready);
            break;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    let saved_text = if saved.is_empty() {
        String::new()
    } else {
        format!(" Saved: {}{}", saved.iter().map(|p| files::pretty(p)).collect::<Vec<_>>().join(", "), if shown { " (selected in Finder)." } else { "." })
    };
    done(format!("Stopped: {}.{saved_text}", stopped.join(", ")), format!("Signalled OSBox's own processes {:?}", list.iter().map(|x| x.1).collect::<Vec<_>>()))
}

// ---------- Files: finding the one the user means, naming outputs ----------

fn finder_selection() -> Result<Vec<PathBuf>, String> {
    mac::finder_selection()
}

fn search_bases(ctx: &Context) -> Vec<PathBuf> {
    let home = files::home();
    let mut bases = vec![];
    if let Some(c) = &ctx.cwd {
        bases.push(c.clone());
    }
    if let Some(f) = mac::finder_folder() {
        bases.push(f);
    }
    for d in ["Desktop", "Downloads", "Documents"] {
        bases.push(home.join(d));
    }
    bases.push(home);
    bases
}

fn expand(name: &str) -> PathBuf {
    if let Some(rest) = name.strip_prefix("~/") {
        files::home().join(rest)
    } else {
        PathBuf::from(name)
    }
}

/// Files the request means, checked against the kinds this action accepts.
fn pick(s: &Src, ctx: &Context, exts: &[&str], what: &str) -> Result<Vec<PathBuf>, String> {
    let paths = match s {
        Src::Given(names) => {
            let mut found = vec![];
            for name in names {
                let p = expand(name);
                let hit = if p.is_absolute() {
                    p.exists().then_some(p)
                } else {
                    search_bases(ctx).into_iter().map(|b| b.join(&p)).find(|c| c.exists())
                };
                match hit {
                    Some(h) => found.push(h),
                    None => return Err(format!("I couldn't find “{name}”. Type its full path (drag the file into this window), or select it in Finder and ask again.")),
                }
            }
            found
        }
        Src::Selected => {
            let sel = finder_selection()?;
            if sel.is_empty() {
                return Err(format!("Which {what}? Click it once in Finder to select it, then ask again. Or type its name, for example “… report.pdf”, or drag it into this window."));
            }
            sel
        }
    };
    let (ok, bad): (Vec<_>, Vec<_>) = paths.into_iter().partition(|p| p.is_file() && exts.contains(&ext_of(p).as_str()));
    if ok.is_empty() {
        let names: Vec<String> = bad.iter().map(|p| name_of(p)).collect();
        let first = bad.first().map(|p| ext_of(p)).unwrap_or_default();
        let hint = if first == "pages" {
            " Pages files can only be converted in Pages: open it and choose File › Export To."
        } else if FOREIGN_VIDEO.contains(&first.as_str()) {
            " macOS can't open this video format without extra apps; MOV, MP4 and M4V work."
        } else if bad.iter().any(|p| p.is_dir()) {
            " That's a folder; select the file inside it."
        } else {
            ""
        };
        return Err(format!("{} {} not a {what}.{hint}", names.join(", "), if names.len() == 1 { "is" } else { "are" }));
    }
    Ok(ok)
}

fn pick_one(s: &Src, ctx: &Context, exts: &[&str], what: &str) -> Result<PathBuf, String> {
    Ok(pick(s, ctx, exts, what)?.remove(0))
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string())
}

/// "report.docx" + " (PDF)" + "pdf" → "report (PDF).pdf", then "report (PDF) 2.pdf"… never the original.
pub fn unique_name(dir: &Path, stem: &str, suffix: &str, ext: &str, exists: impl Fn(&Path) -> bool) -> PathBuf {
    let mut n = 1;
    loop {
        let num = if n == 1 { String::new() } else { format!(" {n}") };
        let candidate = dir.join(format!("{stem}{suffix}{num}.{ext}"));
        // A symlink (even one pointing nowhere) also takes the name, so a planted
        // link can't redirect the new file somewhere else.
        if !exists(&candidate) && candidate.symlink_metadata().is_err() {
            return candidate;
        }
        n += 1;
    }
}

/// Creates a new file; fails if anything (including a symlink) is already there.
fn write_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(bytes)
}

fn output_for(src: &Path, suffix: &str, ext: &str) -> PathBuf {
    let dir = src.parent().unwrap_or(Path::new("/"));
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
    unique_name(dir, &stem, suffix, ext, |p| p.exists())
}

/// Folder for new files that have no original (QR codes, recordings): working folder, else Desktop.
fn new_file_dir(ctx: &Context) -> PathBuf {
    if let Some(c) = ctx.cwd.as_ref().filter(|c| c.is_dir()) {
        return c.clone();
    }
    let desktop = files::home().join("Desktop");
    if desktop.is_dir() {
        desktop
    } else {
        files::home()
    }
}

fn stamp() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&(secs as libc::time_t), &mut tm) };
    format!("{}-{:02}-{:02} at {:02}.{:02}.{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec)
}

const TRASH_JS: &str = "function run(a){ObjC.import('Foundation'); var ok=$.NSFileManager.defaultManager.trashItemAtURLResultingItemURLError($.NSURL.fileURLWithPath(a[0]), null, null); if(!ok) throw new Error('Could not move it to the Trash'); return 'ok';}";

/// Journals a new file; "undo" moves it to the Trash.
fn record_new(paths: &[PathBuf], text: &str) {
    let steps: Vec<Vec<String>> = paths
        .iter()
        .map(|p| vec!["/usr/bin/osascript".into(), "-l".into(), "JavaScript".into(), "-e".into(), TRASH_JS.into(), path_str(p)])
        .collect();
    let refs: Vec<Vec<&str>> = steps.iter().map(|s| s.iter().map(String::as_str).collect()).collect();
    let slices: Vec<&[&str]> = refs.iter().map(Vec::as_slice).collect();
    let undo = super::undo_steps(&slices, false, "Moved the new file to the Trash. The original was never changed.");
    let _ = journal::record("media", text, undo);
}

fn made(out: &Path, from: &str, extra: &str, debug: String) -> Result<Outcome, String> {
    record_new(&[out.to_path_buf()], &format!("Made {} from {from}", files::pretty(out)));
    let size = fs::metadata(out).map(|m| files::size(m.len())).unwrap_or_default();
    // A picture opens in Preview (a QR code is scanned from the screen); anything
    // else is shown in Finder, ready to attach or send.
    let shown = if matches!(ext_of(out).as_str(), "png" | "jpg" | "jpeg" | "gif" | "heic") {
        mac::show_file(out).then_some(" It's open in Preview.")
    } else {
        mac::reveal(&[out.to_path_buf()]).then_some(" It's selected in Finder.")
    };
    done(
        format!("Done. New file: {} ({size}).{}{extra}\nThe original is unchanged. Say “undo” to move the new file to the Trash.", files::pretty(out), shown.unwrap_or("")),
        debug,
    )
}

fn short(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let cut: String = text.chars().take(max).collect();
        format!("{cut}…")
    }
}

// ---------- 18. Clipboard and screenshots ----------

fn pbpaste() -> Result<String, String> {
    let out = crate::process::run(Command::new("/usr/bin/pbpaste").env("LANG", "en_US.UTF-8").env("PATH", PATH), Duration::from_secs(10), 8 << 20)?;
    Ok(out.stdout)
}

fn pbcopy(text: &str) -> Result<(), String> {
    use std::io::Write;
    let mut child = Command::new("/usr/bin/pbcopy")
        .env("LANG", "en_US.UTF-8")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    child.stdin.take().ok_or("no stdin")?.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    let status = child.wait().map_err(|e| e.to_string())?;
    status.success().then_some(()).ok_or_else(|| "Couldn't change the clipboard.".to_string())
}

/// What kinds of data are on the clipboard ("text", "an image", …).
fn clipboard_types() -> Vec<String> {
    jxa("function run(){ObjC.import('AppKit'); var t=$.NSPasteboard.generalPasteboard.types; var o=[]; if(!t.isNil()) for(var i=0;i<t.count;i++) o.push(t.objectAtIndex(i).js); return o.join('\\n');}", &[], 10)
        .map(|s| s.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

fn describe_types(types: &[String]) -> String {
    let has = |k: &str| types.iter().any(|t| t.contains(k));
    if types.is_empty() {
        "nothing".into()
    } else if has("file-url") {
        "a copied file or folder".into()
    } else if has("png") || has("tiff") || has("jpeg") {
        "an image".into()
    } else if has("pdf") {
        "PDF content".into()
    } else if has("rtf") || has("html") {
        "formatted text".into()
    } else if has("text") || has("string") {
        "text".into()
    } else {
        "something only its app can read".into()
    }
}

fn clipboard_summary() -> String {
    let text = pbpaste().unwrap_or_default();
    if !text.trim().is_empty() {
        format!("text ({} characters)", text.chars().count())
    } else {
        describe_types(&clipboard_types())
    }
}

fn clipboard_show() -> Result<Outcome, String> {
    let text = pbpaste()?;
    let types = clipboard_types();
    if text.trim().is_empty() {
        let kind = describe_types(&types);
        return done(
            if kind == "nothing" { "The clipboard is empty.".to_string() } else { format!("The clipboard holds {kind}, not text, so I can't show it here. Paste it into an app to see it.") },
            format!("pbpaste: empty; types {types:?}"),
        );
    }
    let words = text.split_whitespace().count();
    let formatted = if types.iter().any(|t| t.contains("rtf") || t.contains("html")) { " It also carries formatting (fonts, colours); say “paste without formatting” to drop it." } else { "" };
    done(
        format!("Your clipboard holds {} characters ({} words):\n\n{}{}", text.chars().count(), words, short(&text, 2000), if formatted.is_empty() { String::new() } else { format!("\n\n{formatted}") }),
        "pbpaste",
    )
}

fn backup_dir() -> Result<PathBuf, String> {
    let dir = dirs::data_dir().ok_or("No Application Support folder")?.join("osbox").join("clipboard");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// Saves the clipboard text so "undo" can restore it. Returns the undo record.
fn clipboard_undo(old: &str) -> serde_json::Value {
    if old.is_empty() {
        return serde_json::Value::Null;
    }
    let Ok(dir) = backup_dir() else { return serde_json::Value::Null };
    // Old copies are deleted after a day; each copy is readable only by this user.
    if let Ok(entries) = fs::read_dir(&dir) {
        for e in entries.flatten() {
            let old_enough = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age.as_secs() > 86_400);
            if old_enough && e.file_name().to_string_lossy().starts_with("before-") {
                let _ = fs::remove_file(e.path());
            }
        }
    }
    let file = dir.join(format!("before-{}.txt", SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)));
    let written = {
        use std::{io::Write, os::unix::fs::OpenOptionsExt};
        fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&file).and_then(|mut f| f.write_all(old.as_bytes()))
    };
    if written.is_err() {
        return serde_json::Value::Null;
    }
    let line = format!("LANG=en_US.UTF-8 /usr/bin/pbcopy < {}", crate::native::quote(&path_str(&file)));
    super::undo_steps(&[&["/bin/sh", "-c", line.as_str()]], false, "The clipboard has its previous text again.")
}

fn clipboard_clear() -> Result<Outcome, String> {
    let old = pbpaste().unwrap_or_default();
    mac::cmd("/usr/bin/pbcopy", &[])?;
    let after = pbpaste().unwrap_or_default();
    if !after.is_empty() {
        return Err("macOS didn't clear the clipboard. Try copying a single space instead.".into());
    }
    // No copy is kept: people clear the clipboard to get rid of a password.
    let _ = old;
    journal::record("clipboard", "Cleared the clipboard", serde_json::Value::Null)?;
    done(
        "The clipboard is empty now. OSBox didn't keep a copy of what was on it.".to_string(),
        "pbcopy < /dev/null; pbpaste read back empty",
    )
}

fn set_clipboard_text(new: &str, label: &str) -> Result<Outcome, String> {
    let old = pbpaste()?;
    pbcopy(new)?;
    let back = pbpaste()?;
    if back != new {
        return Err("macOS didn't keep the new clipboard text.".into());
    }
    let undo = clipboard_undo(&old);
    journal::record("clipboard", label, undo)?;
    done(
        format!("{label}. Paste it where you need it (⌘V):\n\n{}\n\nSay “undo” to put the old clipboard text back.", short(new, 1500)),
        "pbpaste → transform → pbcopy; read back matches",
    )
}

fn change_case(case: Case, text: Option<String>) -> Result<Outcome, String> {
    if let Some(t) = text {
        return done(apply_case(&t, case), "Changed the letter case of the typed text (clipboard untouched).");
    }
    let old = pbpaste()?;
    if old.trim().is_empty() {
        return Err("There's no text on the clipboard. Copy the text first (⌘C), or type it after a colon, for example “make this uppercase: hello there”.".into());
    }
    let new = apply_case(&old, case);
    let name = match case {
        Case::Upper => "UPPERCASE",
        Case::Lower => "lowercase",
        Case::Title => "Title Case",
        Case::Sentence => "Sentence case",
    };
    set_clipboard_text(&new, &format!("Changed the copied text to {name}"))
}

pub fn apply_case(text: &str, case: Case) -> String {
    match case {
        Case::Upper => text.to_uppercase(),
        Case::Lower => text.to_lowercase(),
        Case::Title => {
            let mut out = String::new();
            let mut start = true;
            for c in text.chars() {
                if start && c.is_alphabetic() {
                    out.extend(c.to_uppercase());
                    start = false;
                } else {
                    out.extend(c.to_lowercase());
                    if c.is_whitespace() || c == '-' || c == '"' || c == '(' {
                        start = true;
                    } else if c.is_alphanumeric() {
                        start = false;
                    }
                }
            }
            out
        }
        Case::Sentence => {
            let mut out = String::new();
            let mut start = true;
            for c in text.chars() {
                if start && c.is_alphabetic() {
                    out.extend(c.to_uppercase());
                    start = false;
                } else {
                    out.extend(c.to_lowercase());
                    if matches!(c, '.' | '!' | '?' | '\n') {
                        start = true;
                    }
                }
            }
            out
        }
    }
}

fn plain_text() -> Result<Outcome, String> {
    let text = pbpaste()?;
    if text.trim().is_empty() {
        return Err("There's no text on the clipboard. Copy the text first (⌘C), then ask again.".into());
    }
    set_clipboard_text(&text, "Removed the formatting from the copied text (it's plain text now)")
}

/// Where macOS saves screenshots: the user's choice in the Screenshot app, else Desktop.
fn screenshot_dir() -> PathBuf {
    mac::read_default("com.apple.screencapture", "location", false)
        .map(|l| expand(l.trim()))
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| files::home().join("Desktop"))
}

const SCREEN_PERMISSION: &str = "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_ScreenCapture";

fn screen_permission_ok() -> bool {
    jxa("ObjC.import('CoreGraphics'); ObjC.bindFunction('CGPreflightScreenCaptureAccess', ['bool', []]); String($.CGPreflightScreenCaptureAccess())", &[], 10)
        .map(|s| s.trim() != "false")
        .unwrap_or(true)
}

fn screen_permission_error() -> String {
    let _ = mac::cmd("/usr/bin/open", &[SCREEN_PERMISSION]);
    "macOS hasn't allowed OSBox to see the screen yet. I opened System Settings › Privacy & Security › Screen & System Audio Recording: turn on OSBox there, then ask again.".into()
}

fn screenshot(window: bool) -> Result<Outcome, String> {
    if !screen_permission_ok() {
        return Err(screen_permission_error());
    }
    let dir = screenshot_dir();
    let out = unique_name(&dir, &format!("Screenshot {}", stamp()), "", "png", |p| p.exists());
    let out_s = path_str(&out);
    let args: Vec<&str> = if window { vec!["-i", "-w", out_s.as_str()] } else { vec![out_s.as_str()] };
    run_long("/usr/sbin/screencapture", &args, 120)?;
    if !out.exists() {
        return done("No screenshot taken (it was cancelled).", format!("screencapture {}", args.join(" ")));
    }
    record_new(&[out.clone()], &format!("Took a screenshot: {}", files::pretty(&out)));
    let shown = mac::reveal(std::slice::from_ref(&out));
    done(
        format!("Screenshot saved: {}{}{}", files::pretty(&out), if window { "" } else { " (main display)." }, if shown { " It's selected in Finder: press Space to look at it." } else { "" }),
        format!("screencapture {}", args.join(" ")),
    )
}

// ---------- 19. Documents ----------

/// Text of a document: textutil for Word/RTF/HTML, PDFKit for PDFs.
fn document_text(path: &Path) -> Result<String, String> {
    let ext = ext_of(path);
    let p = path_str(path);
    if ext == "pdf" {
        return jxa(PDF_JS, &["text", &p], 120);
    }
    if matches!(ext.as_str(), "txt" | "text" | "md" | "markdown") {
        return fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(|e| e.to_string());
    }
    // -noload: never fetch images or styles from the internet for an HTML file.
    run_long("/usr/bin/textutil", &["-noload", "-convert", "txt", "-stdout", &p], 120).map_err(|e| format!("macOS couldn't read {}: {e}", name_of(path)))
}

fn input_text(input: Input, ctx: &Context, exts: &[&str]) -> Result<(String, String), String> {
    match input {
        Input::Text(t) => Ok((t, "the text you typed".into())),
        Input::Clipboard => {
            let t = pbpaste()?;
            if t.trim().is_empty() {
                return Err("There's no text on the clipboard. Copy the text first (⌘C), select a document in Finder, or type the text after a colon.".into());
            }
            Ok((t, "the text on your clipboard".into()))
        }
        Input::File(s) => {
            let p = pick_one(&s, ctx, exts, "document")?;
            Ok((document_text(&p)?, name_of(&p)))
        }
    }
}

pub fn count_text(text: &str) -> (usize, usize, usize) {
    let words = text.split_whitespace().filter(|w| w.chars().any(char::is_alphanumeric)).count();
    let chars = text.chars().filter(|c| *c != '\n' && *c != '\r').count();
    let paragraphs = text.split("\n").filter(|l| !l.trim().is_empty()).count();
    (words, chars, paragraphs)
}

fn word_count(input: Input, ctx: &Context) -> Result<Outcome, String> {
    let exts: Vec<&str> = DOC_EXTS.iter().chain(PDF_EXTS).copied().collect();
    let (text, from) = input_text(input, ctx, &exts)?;
    let (words, chars, paras) = count_text(&text);
    let minutes = (words as f64 / 230.0).ceil().max(1.0) as usize;
    done(
        format!("{from}: {words} words, {chars} characters, {paras} paragraphs. About {minutes} minute{} to read.", if minutes == 1 { "" } else { "s" }),
        "textutil -convert txt / PDFKit text; counted in OSBox",
    )
}

fn page_count(s: &Src, ctx: &Context) -> Result<Outcome, String> {
    let exts: Vec<&str> = DOC_EXTS.iter().chain(PDF_EXTS).copied().collect();
    let mut lines = vec![];
    for p in pick(s, ctx, &exts, "PDF or document")? {
        let ps = path_str(&p);
        if ext_of(&p) == "pdf" {
            let from_spotlight = mac::cmd("/usr/bin/mdls", &["-raw", "-name", "kMDItemNumberOfPages", &ps]).ok().and_then(|v| v.trim().parse::<u32>().ok());
            let n = match from_spotlight {
                Some(n) => n,
                None => jxa(PDF_JS, &["pages", &ps], 60)?.trim().parse().map_err(|_| "Couldn't count the pages.")?,
            };
            lines.push(format!("{}: {n} page{}", name_of(&p), if n == 1 { "" } else { "s" }));
        } else {
            // Lay the document out on paper in a temporary PDF and count.
            let tmp = tempfile::Builder::new().prefix("osbox").suffix(".pdf").tempfile().map_err(|e| e.to_string())?;
            let t = path_str(tmp.path());
            jxa(DOC_PDF_JS, &[&ps, &t, plain_flag(&p)], 180)?;
            let n: u32 = jxa(PDF_JS, &["pages", &t], 60)?.trim().parse().unwrap_or(0);
            lines.push(format!("{}: about {n} page{} when printed", name_of(&p), if n == 1 { "" } else { "s" }));
        }
    }
    done(lines.join("\n"), "mdls kMDItemNumberOfPages / PDFKit pageCount")
}

fn plain_flag(p: &Path) -> &'static str {
    if matches!(ext_of(p).as_str(), "txt" | "text" | "md" | "markdown") {
        "plain"
    } else {
        "rich"
    }
}

/// Lays out a document (Word, RTF, HTML, text) on pages and saves it as a PDF.
const DOC_PDF_JS: &str = r#"function run(a) {
  ObjC.import('AppKit');
  var opts = $.NSMutableDictionary.dictionary;
  if (a[2] === 'plain') opts.setObjectForKey('NSPlainText', 'DocumentType');
  var text = $.NSAttributedString.alloc.initWithURLOptionsDocumentAttributesError($.NSURL.fileURLWithPath(a[0]), opts, null, null);
  if (text.isNil()) throw new Error('macOS could not open this document.');
  var info = $.NSPrintInfo.sharedPrintInfo.copy;
  info.jobDisposition = $.NSPrintSaveJob;
  info.dictionary.setObjectForKey($.NSURL.fileURLWithPath(a[1]), $.NSPrintJobSavingURL);
  info.horizontalPagination = $.NSPrintingPaginationModeFit;
  info.verticallyCentered = false;
  var w = info.paperSize.width - info.leftMargin - info.rightMargin;
  var view = $.NSTextView.alloc.initWithFrame($.NSMakeRect(0, 0, w, 100));
  view.textStorage.setAttributedString(text);
  view.sizeToFit;
  var op = $.NSPrintOperation.printOperationWithViewPrintInfo(view, info);
  op.showsPrintPanel = false; op.showsProgressPanel = false;
  if (!op.runOperation) throw new Error('Saving the PDF failed.');
  return 'ok';
}"#;

/// PDFKit operations: pages, text, merge, extract, rotate, compress, ocr.
const PDF_JS: &str = r#"function run(a) {
  ObjC.import('PDFKit'); ObjC.import('Quartz'); ObjC.import('Vision'); ObjC.import('AppKit');
  var op = a[0];
  function open(p) { var d = $.PDFDocument.alloc.initWithURL($.NSURL.fileURLWithPath(p)); if (d.isNil()) throw new Error('This is not a readable PDF: ' + p.split('/').pop()); if (d.isLocked) throw new Error(p.split('/').pop() + ' is locked with a password. Open it in Preview, unlock it and save a copy first.'); return d; }
  function save(d, out, opts) { var ok = opts ? d.writeToFileWithOptions(out, opts) : d.writeToFile(out); if (!ok) throw new Error('Could not save the new PDF.'); return String(d.pageCount); }
  if (op === 'pages') return String(open(a[1]).pageCount);
  if (op === 'text') { var s = open(a[1]).string; return s.isNil() ? '' : s.js; }
  if (op === 'merge') { var out = a[1], first = open(a[2]);
    for (var i = 3; i < a.length; i++) { var d = open(a[i]); for (var p = 0; p < d.pageCount; p++) first.insertPageAtIndex(d.pageAtIndex(p).copy, first.pageCount); }
    return save(first, out); }
  if (op === 'extract') { var d = open(a[1]), out = a[2], from = parseInt(a[3]), to = parseInt(a[4]);
    if (from < 1 || to > d.pageCount || from > to) throw new Error('This PDF has only ' + d.pageCount + ' pages.');
    var n = $.PDFDocument.alloc.init; for (var p = from - 1; p < to; p++) n.insertPageAtIndex(d.pageAtIndex(p).copy, n.pageCount);
    return save(n, out); }
  if (op === 'rotate') { var d = open(a[1]), out = a[2], deg = parseInt(a[3]);
    for (var p = 0; p < d.pageCount; p++) { var pg = d.pageAtIndex(p); pg.rotation = ((pg.rotation + deg) % 360 + 360) % 360; }
    return save(d, out); }
  if (op === 'compress') { var d = open(a[1]), out = a[2];
    var f = $.QuartzFilter.quartzFilterWithURL($.NSURL.fileURLWithPath('/System/Library/Filters/Reduce File Size.qfilter'));
    var o = $.NSMutableDictionary.dictionary;
    if (!f.isNil()) o.setObjectForKey(f, 'QuartzFilter');
    else { o.setObjectForKey($.NSNumber.numberWithBool(true), 'OptimizeImagesForScreen'); o.setObjectForKey($.NSNumber.numberWithBool(true), 'SaveImagesAsJPEG'); }
    return save(d, out, o); }
  if (op === 'ocr') { var d = open(a[1]), lines = [];
    for (var p = 0; p < d.pageCount && p < 200; p++) {
      var pg = d.pageAtIndex(p), box = pg.boundsForBox(0), scale = 2;
      var img = pg.thumbnailOfSizeForBox($.NSMakeSize(box.size.width * scale, box.size.height * scale), 0);
      var tiff = img.TIFFRepresentation, rep = $.NSBitmapImageRep.imageRepWithData(tiff);
      var req = $.VNRecognizeTextRequest.alloc.init; req.usesLanguageCorrection = true; req.automaticallyDetectsLanguage = true;
      var h = $.VNImageRequestHandler.alloc.initWithDataOptions(rep.representationUsingTypeProperties($.NSBitmapImageFileTypePNG, $({})), $({}));
      if (h.performRequestsError($([req]), null)) { var r = req.results; for (var i = 0; i < r.count; i++) { var c = r.objectAtIndex(i).topCandidates(1); if (c.count) lines.push(c.objectAtIndex(0).string.js); } }
      lines.push('');
    }
    return lines.join('\n'); }
  throw new Error('Unknown PDF operation');
}"#;

/// Vision text recognition on an image file (offline).
const OCR_JS: &str = r#"function run(a) {
  ObjC.import('Vision'); ObjC.import('AppKit');
  var url = $.NSURL.fileURLWithPath(a[0]);
  function read(handler) {
    var req = $.VNRecognizeTextRequest.alloc.init; req.usesLanguageCorrection = true; req.automaticallyDetectsLanguage = true;
    if (!handler.performRequestsError($([req]), null)) throw new Error('macOS could not read this image.');
    var out = [], r = req.results; for (var i = 0; i < r.count; i++) { var c = r.objectAtIndex(i).topCandidates(1); if (c.count) out.push(c.objectAtIndex(0).string.js); }
    return out;
  }
  var lines = read($.VNImageRequestHandler.alloc.initWithURLOptions(url, $({})));
  if (lines.length === 0) {
    // Transparent images: draw on white first.
    var img = $.NSImage.alloc.initWithContentsOfURL(url);
    if (!img.isNil()) {
      var rep = $.NSBitmapImageRep.imageRepWithData(img.TIFFRepresentation);
      var w = rep.pixelsWide, h = rep.pixelsHigh;
      var flat = $.NSImage.alloc.initWithSize($.NSMakeSize(w, h));
      flat.lockFocus; $.NSColor.whiteColor.setFill; $.NSRectFill($.NSMakeRect(0, 0, w, h));
      img.drawInRect($.NSMakeRect(0, 0, w, h)); flat.unlockFocus;
      var png = $.NSBitmapImageRep.imageRepWithData(flat.TIFFRepresentation).representationUsingTypeProperties($.NSBitmapImageFileTypePNG, $({}));
      lines = read($.VNImageRequestHandler.alloc.initWithDataOptions(png, $({})));
    }
  }
  return lines.join('\n');
}"#;

fn doc_to_pdf(s: &Src, ctx: &Context) -> Result<Outcome, String> {
    let src = pick_one(s, ctx, DOC_EXTS, "Word, RTF, HTML or text document")?;
    let out = output_for(&src, "", "pdf");
    let (a, b) = (path_str(&src), path_str(&out));
    jxa(DOC_PDF_JS, &[&a, &b, plain_flag(&src)], 300)?;
    if !out.exists() {
        return Err("macOS didn't create the PDF.".into());
    }
    let pages = jxa(PDF_JS, &["pages", &b], 60).unwrap_or_default();
    made(&out, &name_of(&src), &format!(" {}.", plural(&pages, "page")), format!("NSAttributedString + NSPrintOperation (save job) → {b}"))
}

fn doc_to_text(s: &Src, ctx: &Context) -> Result<Outcome, String> {
    let src = pick_one(s, ctx, DOC_EXTS, "Word, RTF or HTML document")?;
    let out = output_for(&src, "", "txt");
    let (a, b) = (path_str(&src), path_str(&out));
    if ext_of(&src) == "txt" {
        return Err(format!("{} is already plain text.", name_of(&src)));
    }
    run_long("/usr/bin/textutil", &["-noload", "-convert", "txt", "-output", &b, &a], 120)?;
    if !out.exists() {
        return Err("macOS didn't create the text file.".into());
    }
    made(&out, &name_of(&src), "", format!("textutil -convert txt -output {b} {a}"))
}

fn define(word: &str) -> Result<Outcome, String> {
    let script = "function run(a){ObjC.import('CoreServices'); var w=$(a[0].slice(1)); var r=$.DCSCopyTextDefinition(null, w, $.CFRangeMake(0, w.length)); return r ? ObjC.castRefToObject(r).js : '';}";
    let arg = format!("x{word}");
    let text = jxa(script, &[&arg], 15).unwrap_or_default();
    if text.trim().is_empty() {
        let url = format!("dict://{}", word.replace(' ', "%20"));
        let _ = mac::cmd("/usr/bin/open", &[&url]);
        return done(format!("The built-in dictionary has no entry for “{word}”. I opened the Dictionary app so you can check the spelling or other dictionaries."), format!("DCSCopyTextDefinition: none; open {url}"));
    }
    let tidy = text.replace(" | ", "\n").replace(" ▶", "\n▶");
    done(format!("{}\n\n(From the built-in Dictionary, offline.)", short(&tidy, 1500)), "DictionaryServices DCSCopyTextDefinition")
}

fn read_aloud(input: Input, ctx: &Context) -> Result<Outcome, String> {
    let exts: Vec<&str> = DOC_EXTS.iter().chain(PDF_EXTS).copied().collect();
    let (text, from) = input_text(input, ctx, &exts)?;
    let text = short(text.trim(), 100_000);
    if text.trim().is_empty() {
        return Err(format!("There's no text to read in {from}."));
    }
    let arg = if text.starts_with('-') { format!(" {text}") } else { text.clone() };
    spawn_bg("reading aloud", "/usr/bin/say", &[&arg], None)?;
    let words = text.split_whitespace().count();
    done(
        format!("Reading {from} aloud ({words} words). Say “stop reading” to stop."),
        "say <text> (in the background)",
    )
}

fn speech_to_file(input: Input, ctx: &Context) -> Result<Outcome, String> {
    let exts: Vec<&str> = DOC_EXTS.iter().chain(PDF_EXTS).copied().collect();
    let source_file = match &input {
        Input::File(s) => Some(pick_one(s, ctx, &exts, "document")?),
        _ => None,
    };
    let (text, from) = match &source_file {
        Some(p) => (document_text(p)?, name_of(p)),
        None => input_text(input, ctx, &exts)?,
    };
    if text.trim().is_empty() {
        return Err(format!("There's no text to speak in {from}."));
    }
    let out = match &source_file {
        Some(p) => output_for(p, " (spoken)", "m4a"),
        None => unique_name(&new_file_dir(ctx), &format!("Spoken text {}", stamp()), "", "m4a", |p| p.exists()),
    };
    // Text goes through a temporary file, so length and leading dashes don't matter.
    let mut tmp = tempfile::Builder::new().prefix("osbox").suffix(".txt").tempfile().map_err(|e| e.to_string())?;
    use std::io::Write;
    tmp.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    let (o, t) = (path_str(&out), path_str(tmp.path()));
    run_long("/usr/bin/say", &["-o", &o, "--file-format=m4af", "--data-format=aac", "-f", &t], 900)?;
    if !out.exists() {
        return Err("macOS didn't create the audio file.".into());
    }
    made(&out, &from, " It's an M4A audio file that plays on any Mac or iPhone (Music or QuickTime Player).", format!("say -o {o} --file-format=m4af --data-format=aac -f <text>"))
}

fn merge_pdfs(s: &Src, ctx: &Context) -> Result<Outcome, String> {
    let mut list = pick(s, ctx, PDF_EXTS, "PDF")?;
    if list.len() < 2 {
        return Err("Select two or more PDFs in Finder (hold ⌘ and click each one), then ask again. They're joined in the order of their names.".into());
    }
    if matches!(s, Src::Selected) {
        list.sort_by_key(|p| name_of(p).to_lowercase());
    }
    let out = output_for(&list[0], " (combined)", "pdf");
    let o = path_str(&out);
    let mut args = vec!["merge".to_string(), o.clone()];
    args.extend(list.iter().map(|p| path_str(p)));
    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    let pages = jxa(PDF_JS, &argv, 300)?;
    let order: Vec<String> = list.iter().map(|p| name_of(p)).collect();
    made(&out, &format!("{} PDFs", list.len()), &format!(" {pages} pages, in this order: {}.", order.join(", ")), format!("PDFKit insertPage… → {o}"))
}

fn pdf_text(s: &Src, ctx: &Context) -> Result<Outcome, String> {
    let src = pick_one(s, ctx, PDF_EXTS, "PDF")?;
    let a = path_str(&src);
    let mut text = jxa(PDF_JS, &["text", &a], 120)?;
    let mut note = "";
    if text.trim().is_empty() {
        // A scanned PDF has pictures of text only: recognise it.
        text = jxa(PDF_JS, &["ocr", &a], 600)?;
        note = " The PDF is a scan, so the text was recognised from the page images; check names and numbers.";
    }
    if text.trim().is_empty() {
        return Err("This PDF has no text I can read (no text layer, and text recognition found nothing).".into());
    }
    let out = output_for(&src, " (text)", "txt");
    write_new(&out, text.as_bytes()).map_err(|e| format!("Couldn't save the text next to the PDF: {e}"))?;
    record_new(&[out.clone()], &format!("Saved the text of {} as {}", name_of(&src), files::pretty(&out)));
    done(
        format!("Saved the text ({} words) as {}.{note}\n\n{}\n\nSay “undo” to move the text file to the Trash.", count_text(&text).0, files::pretty(&out), short(text.trim(), 1500)),
        "PDFKit PDFDocument.string (Vision OCR fallback)",
    )
}

fn split_pdf(s: &Src, range: Option<(u32, u32)>, ctx: &Context) -> Result<Outcome, String> {
    let src = pick_one(s, ctx, PDF_EXTS, "PDF")?;
    let a = path_str(&src);
    let total: u32 = jxa(PDF_JS, &["pages", &a], 60)?.trim().parse().unwrap_or(0);
    match range {
        Some((from, to)) => {
            if to > total {
                return Err(format!("{} has only {total} pages.", name_of(&src)));
            }
            let label = if from == to { format!(" (page {from})") } else { format!(" (pages {from}-{to})") };
            let out = output_for(&src, &label, "pdf");
            let o = path_str(&out);
            jxa(PDF_JS, &["extract", &a, &o, &from.to_string(), &to.to_string()], 300)?;
            made(&out, &name_of(&src), "", format!("PDFKit extract pages {from}-{to} → {o}"))
        }
        None => {
            if total < 2 {
                return Err(format!("{} has only one page.", name_of(&src)));
            }
            if total > 300 {
                return Err(format!("{} has {total} pages; say which ones, for example “take pages 1-10 out of this PDF”.", name_of(&src)));
            }
            let mut outs = vec![];
            for p in 1..=total {
                let out = output_for(&src, &format!(" (page {p})"), "pdf");
                let o = path_str(&out);
                jxa(PDF_JS, &["extract", &a, &o, &p.to_string(), &p.to_string()], 120)?;
                outs.push(out);
            }
            record_new(&outs, &format!("Split {} into {} single-page PDFs", name_of(&src), outs.len()));
            done(
                format!("Done. Made {} single-page PDFs next to {}, named “… (page 1).pdf” and so on. The original is unchanged. Say “undo” to move them to the Trash.", outs.len(), name_of(&src)),
                "PDFKit extract each page",
            )
        }
    }
}

fn compress_pdf(s: &Src, ctx: &Context) -> Result<Outcome, String> {
    let src = pick_one(s, ctx, PDF_EXTS, "PDF")?;
    let out = output_for(&src, " (smaller)", "pdf");
    let (a, o) = (path_str(&src), path_str(&out));
    jxa(PDF_JS, &["compress", &a, &o], 600)?;
    let before = fs::metadata(&src).map(|m| m.len()).unwrap_or(0);
    let after = fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
    if after == 0 || after >= before {
        let _ = fs::remove_file(&out);
        return done(format!("{} is already as small as macOS can make it ({}). It's probably mostly text, which is already compact. Nothing was saved.", name_of(&src), files::size(before)), "Quartz filter “Reduce File Size”: no gain");
    }
    let saved = 100 - after * 100 / before.max(1);
    made(&out, &name_of(&src), &format!(" {} → {} ({saved}% smaller). Pictures are lower quality; text stays sharp.", files::size(before), files::size(after)), format!("PDFKit write with Quartz filter Reduce File Size → {o}"))
}

fn rotate_pdf(s: &Src, deg: i32, ctx: &Context) -> Result<Outcome, String> {
    let src = pick_one(s, ctx, PDF_EXTS, "PDF")?;
    let out = output_for(&src, " (rotated)", "pdf");
    let (a, o) = (path_str(&src), path_str(&out));
    let pages = jxa(PDF_JS, &["rotate", &a, &o, &deg.to_string()], 300)?;
    made(&out, &name_of(&src), &format!(" {} turned {}.", plural(&pages, "page"), turn_words(deg)), format!("PDFKit page.rotation += {deg} → {o}"))
}

fn plural(n: &str, word: &str) -> String {
    format!("{n} {word}{}", if n.trim() == "1" { "" } else { "s" })
}

fn turn_words(deg: i32) -> &'static str {
    match deg {
        180 => "upside down",
        270 => "a quarter turn left",
        _ => "a quarter turn right",
    }
}

fn ocr(s: &Src, ctx: &Context) -> Result<Outcome, String> {
    let exts: Vec<&str> = IMAGE_EXTS.iter().chain(PDF_EXTS).copied().collect();
    let src = pick_one(s, ctx, &exts, "picture, screenshot or scanned PDF")?;
    let a = path_str(&src);
    let text = if ext_of(&src) == "pdf" { jxa(PDF_JS, &["ocr", &a], 600)? } else { jxa(OCR_JS, &[&a], 180)? };
    if text.trim().is_empty() {
        return done(format!("I couldn't find any text in {}.", name_of(&src)), "Vision VNRecognizeTextRequest: no text");
    }
    done(
        format!("Text found in {} (recognised on this Mac, offline):\n\n{}\n\nSelect it here and copy it, or say “copy the text out of this PDF” for PDFs.", name_of(&src), short(text.trim(), 4000)),
        "Vision VNRecognizeTextRequest (accurate, language correction)",
    )
}

fn detect_language(text: &str) -> Option<String> {
    let script = "function run(a){ObjC.import('NaturalLanguage'); var r=$.NLLanguageRecognizer.alloc.init; r.processString(a[0].slice(1)); var l=r.dominantLanguage; if(l.isNil()) return ''; var n=$.NSLocale.localeWithLocaleIdentifier('en').localizedStringForLanguageCode(l); return n.isNil()? l.js : n.js;}";
    let arg = format!("x{}", short(text, 2000));
    jxa(script, &[&arg], 15).ok().filter(|s| !s.is_empty() && s != "und")
}

fn translate(text: Option<String>, lang: Option<String>) -> Result<Outcome, String> {
    // Apple's Translation framework has only a Swift interface, which scripts can't reach;
    // macOS's own Translate panel does the work offline once languages are downloaded.
    let detected = text.as_deref().and_then(detect_language);
    let mut msg = String::new();
    if let Some(l) = detected {
        msg.push_str(&format!("That text is in {l}. "));
    }
    msg.push_str(&format!(
        "To translate{}: select the text in any app, Control-click it and choose Translate. It works offline once the languages are downloaded: I opened System Settings › General › Language & Region; click Translation Languages and download {}.",
        lang.as_ref().map(|l| format!(" into {l}")).unwrap_or_default(),
        lang.as_deref().unwrap_or("the languages you need")
    ));
    let _ = mac::open_settings("com.apple.Localization-Settings.extension", "General › Language & Region");
    done(msg, "NaturalLanguage NLLanguageRecognizer; open x-apple.systempreferences:com.apple.Localization-Settings.extension")
}

// ---------- 20. Photos, video and audio ----------

fn rotate_image(s: &Src, deg: i32, ctx: &Context) -> Result<Outcome, String> {
    let exts: Vec<&str> = IMAGE_EXTS.iter().chain(PDF_EXTS).copied().collect();
    let list = pick(s, ctx, &exts, "photo")?;
    if list.iter().all(|p| ext_of(p) == "pdf") {
        return rotate_pdf(&Src::Given(list.iter().map(|p| path_str(p)).collect()), deg, ctx);
    }
    let mut outs = vec![];
    for src in list.iter().filter(|p| ext_of(p) != "pdf") {
        let ext = ext_of(src);
        let (out_ext, convert) = if IMAGE_WRITABLE.contains(&ext.as_str()) { (ext.clone(), false) } else { ("png".to_string(), true) };
        let out = output_for(src, " (rotated)", &out_ext);
        let (a, o, d) = (path_str(src), path_str(&out), deg.to_string());
        let mut args = vec!["-r", d.as_str()];
        if convert {
            args.extend(["-s", "format", "png"]);
        }
        args.extend([a.as_str(), "--out", o.as_str()]);
        run_long("/usr/bin/sips", &args, 120)?;
        outs.push(out);
    }
    if outs.len() == 1 {
        return made(&outs[0], &name_of(&list[0]), &format!(" Turned {}.", turn_words(deg)), format!("sips -r {deg} … --out {}", path_str(&outs[0])));
    }
    record_new(&outs, &format!("Rotated {} photos (new copies)", outs.len()));
    done(format!("Done. Made {} rotated copies next to the originals (named “… (rotated)”). The originals are unchanged. Say “undo” to move the copies to the Trash.", outs.len()), format!("sips -r {deg} for each photo"))
}

pub fn sips_fields(text: &str) -> Vec<(String, String)> {
    text.lines()
        .skip(1)
        .filter_map(|l| l.trim().split_once(": "))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect()
}

fn image_info(s: &Src, ctx: &Context) -> Result<Outcome, String> {
    let mut parts = vec![];
    for src in pick(s, ctx, IMAGE_EXTS, "photo")?.iter().take(10) {
        let a = path_str(src);
        let raw = run_long("/usr/bin/sips", &["-g", "pixelWidth", "-g", "pixelHeight", "-g", "format", "-g", "dpiWidth", "-g", "make", "-g", "model", "-g", "creation", &a], 30)?;
        let f = sips_fields(&raw);
        let get = |k: &str| f.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone()).filter(|v| v != "<nil>");
        let w: u64 = get("pixelWidth").and_then(|v| v.parse().ok()).unwrap_or(0);
        let h: u64 = get("pixelHeight").and_then(|v| v.parse().ok()).unwrap_or(0);
        let bytes = fs::metadata(src).map(|m| m.len()).unwrap_or(0);
        let mut lines = vec![format!("{}: {w} × {h} pixels ({:.1} megapixels), {}, {}", name_of(src), (w * h) as f64 / 1e6, get("format").unwrap_or_default().to_uppercase(), files::size(bytes))];
        if let Some(dpi) = get("dpiWidth") {
            let dpi: f64 = dpi.parse().unwrap_or(72.0);
            if dpi > 0.0 {
                lines.push(format!("  Prints sharply up to about {:.0} × {:.0} cm ({:.1} × {:.1} in) at 300 dpi.", w as f64 / 300.0 * 2.54, h as f64 / 300.0 * 2.54, w as f64 / 300.0, h as f64 / 300.0));
            }
        }
        if let Some(camera) = [get("make"), get("model")].into_iter().flatten().reduce(|a, b| format!("{a} {b}")) {
            lines.push(format!("  Camera: {camera}"));
        }
        if let Some(c) = get("creation") {
            lines.push(format!("  Taken: {}", c.replacen(':', "-", 2)));
        }
        if has_location(src) {
            lines.push("  Contains the location where it was taken. Say “strip location from this photo” before sharing it.".into());
        }
        parts.push(lines.join("\n"));
    }
    done(parts.join("\n\n"), "sips -g pixelWidth -g pixelHeight -g format -g dpiWidth -g make -g model -g creation; ImageIO GPS check")
}

const GPS_JS: &str = r#"function run(a) {
  ObjC.import('ImageIO'); ObjC.import('Foundation');
  function url(p) { return $.NSURL.fileURLWithPath(p); }
  function gps(p) { var s = $.CGImageSourceCreateWithURL(url(p), null); if (!s) return false; var props = ObjC.castRefToObject($.CGImageSourceCopyPropertiesAtIndex(s, 0, null)); return !props.isNil() && !props.objectForKey('{GPS}').isNil(); }
  if (a[0] === 'check') return gps(a[1]) ? 'yes' : 'no';
  var src = $.CGImageSourceCreateWithURL(url(a[1]), null);
  if (!src || $.CGImageSourceGetCount(src) < 1) throw new Error('This file is not a readable image.');
  if (!gps(a[1])) return 'none';
  var type = $.CGImageSourceGetType(src);
  var dst = $.CGImageDestinationCreateWithURL(url(a[2]), type, 1, null);
  if (!dst) throw new Error('macOS cannot save this kind of image.');
  var opts = $.NSMutableDictionary.dictionary; opts.setObjectForKey($.NSNumber.numberWithBool(true), 'kCGImageMetadataShouldExcludeGPS');
  if ($.CGImageDestinationCopyImageSource(dst, src, opts, null) && !gps(a[2])) return 'lossless';
  dst = $.CGImageDestinationCreateWithURL(url(a[2]), type, 1, null);
  var props = $.NSMutableDictionary.dictionary; props.setObjectForKey($.NSNull.null, '{GPS}');
  $.CGImageDestinationAddImageFromSource(dst, src, 0, props);
  if (!$.CGImageDestinationFinalize(dst)) throw new Error('Could not save the cleaned copy.');
  if (gps(a[2])) throw new Error('macOS kept the location in the copy.');
  return 'reencoded';
}"#;

fn has_location(p: &Path) -> bool {
    jxa(GPS_JS, &["check", &path_str(p)], 20).map(|s| s == "yes").unwrap_or(false)
}

fn strip_location(s: &Src, ctx: &Context) -> Result<Outcome, String> {
    let list = pick(s, ctx, IMAGE_EXTS, "photo")?;
    let (mut outs, mut clean, mut failed) = (vec![], vec![], vec![]);
    for src in &list {
        let out = output_for(src, " (no location)", &ext_of(src));
        let (a, o) = (path_str(src), path_str(&out));
        match jxa(GPS_JS, &["strip", &a, &o], 120) {
            Ok(r) if r == "none" => clean.push(name_of(src)),
            Ok(_) => outs.push(out),
            Err(e) => failed.push(format!("{}: {e}", name_of(src))),
        }
    }
    let mut msg = vec![];
    if !outs.is_empty() {
        record_new(&outs, &format!("Made {} photo copies without location", outs.len()));
        msg.push(format!("Made {} cop{} without the location, next to the originals (named “… (no location)”). Share those. The originals are unchanged; say “undo” to move the copies to the Trash.", outs.len(), if outs.len() == 1 { "y" } else { "ies" }));
    }
    if !clean.is_empty() {
        msg.push(format!("No location stored in: {}. Nothing to remove.", clean.join(", ")));
    }
    if !failed.is_empty() {
        msg.push(format!("Couldn't clean: {}", failed.join("; ")));
    }
    done(msg.join("\n"), "ImageIO CGImageDestinationCopyImageSource with kCGImageMetadataShouldExcludeGPS (re-encode fallback), checked afterwards")
}

fn avconvert(src: &Path, out: &Path, preset: &str) -> Result<String, String> {
    let (a, o) = (path_str(src), path_str(out));
    run_long("/usr/bin/avconvert", &["--source", &a, "--preset", preset, "--output", &o], 3600).map_err(|e| {
        let _ = fs::remove_file(out);
        if e.contains("invalid configuration") {
            if preset == "PresetAppleM4A" {
                "This video has no sound to extract.".to_string()
            } else {
                "macOS can't convert this video that way (its format isn't supported for this conversion).".to_string()
            }
        } else {
            format!("The conversion failed: {}", short(&e, 300))
        }
    })?;
    if !out.exists() {
        return Err("macOS didn't create the new file.".into());
    }
    Ok(format!("avconvert --source {a} --preset {preset} --output {o}"))
}

fn compress_video(s: &Src, ctx: &Context) -> Result<Outcome, String> {
    let src = pick_one(s, ctx, VIDEO_EXTS, "video (MOV, MP4 or M4V)")?;
    let out = output_for(&src, " (smaller)", "mp4");
    let debug = avconvert(&src, &out, "PresetHEVC1920x1080")?;
    let before = fs::metadata(&src).map(|m| m.len()).unwrap_or(0);
    let after = fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
    if after >= before {
        let _ = fs::remove_file(&out);
        return done(format!("{} is already compact ({}); a smaller copy wasn't possible without losing quality. Nothing was saved.", name_of(&src), files::size(before)), debug);
    }
    let saved = 100 - after * 100 / before.max(1);
    made(&out, &name_of(&src), &format!(" {} → {} ({saved}% smaller, HEVC, at most 1080p). It plays on Macs, iPhones and modern browsers.", files::size(before), files::size(after)), debug)
}

fn convert_video(s: &Src, fmt: &str, ctx: &Context) -> Result<Outcome, String> {
    let src = pick_one(s, ctx, VIDEO_EXTS, "video (MOV, MP4 or M4V)")?;
    if ext_of(&src) == fmt {
        return Err(format!("{} is already a {} file.", name_of(&src), fmt.to_uppercase()));
    }
    let out = output_for(&src, "", fmt);
    let debug = avconvert(&src, &out, "PresetHighestQuality")?;
    made(&out, &name_of(&src), " Same picture quality.", debug)
}

/// Duration in seconds from Spotlight, or from the Spotlight importer for unindexed folders.
fn duration_of(p: &Path) -> Option<f64> {
    let ps = path_str(p);
    if let Some(v) = mac::cmd("/usr/bin/mdls", &["-raw", "-name", "kMDItemDurationSeconds", &ps]).ok().and_then(|v| v.trim().parse::<f64>().ok()) {
        return Some(v);
    }
    let dump = run_long("/usr/bin/mdimport", &["-t", "-d2", &ps], 30).unwrap_or_else(|e| e);
    parse_mdimport_duration(&dump)
}

pub fn parse_mdimport_duration(dump: &str) -> Option<f64> {
    dump.lines()
        .find(|l| l.contains("kMDItemDurationSeconds"))
        .and_then(|l| l.split('=').nth(1))
        .map(|v| v.trim().trim_end_matches(';').trim_matches('"').trim().to_string())
        .and_then(|v| v.parse().ok())
}

pub fn clock(secs: f64) -> String {
    let t = secs.round() as u64;
    let (h, m, s) = (t / 3600, t / 60 % 60, t % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02} ({h} h {m} min)")
    } else if m > 0 {
        format!("{m}:{s:02} ({m} min {s} s)")
    } else {
        format!("{secs:.1} seconds")
    }
}

fn media_length(s: &Src, ctx: &Context) -> Result<Outcome, String> {
    let exts: Vec<&str> = VIDEO_EXTS.iter().chain(AUDIO_EXTS).copied().collect();
    let mut lines = vec![];
    for p in pick(s, ctx, &exts, "video or audio file")?.iter().take(20) {
        match duration_of(p) {
            Some(d) => lines.push(format!("{}: {}", name_of(p), clock(d))),
            None => lines.push(format!("{}: macOS couldn't read its length.", name_of(p))),
        }
    }
    done(lines.join("\n"), "mdls kMDItemDurationSeconds (mdimport -t fallback)")
}

fn record_screen(secs: u32) -> Result<Outcome, String> {
    if !screen_permission_ok() {
        return Err(screen_permission_error());
    }
    let out = unique_name(&screenshot_dir(), &format!("Screen Recording {}", stamp()), "", "mov", |p| p.exists());
    let (o, limit) = (path_str(&out), format!("-V{secs}"));
    spawn_bg("screen recording", "/usr/sbin/screencapture", &["-v", &limit, &o], None)?;
    remember_recording(&out);
    let _ = journal::record("media", &format!("Started a screen recording: {}", files::pretty(&out)), serde_json::Value::Null);
    done(
        format!("Recording your main screen now (for up to {}). Say “stop recording” to finish early. It will be saved as {}.", clock(secs as f64), files::pretty(&out)),
        format!("screencapture -v {limit} {o} (in the background)"),
    )
}

const MIC_PERMISSION: &str = "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Microphone";

const RECORD_JS: &str = r#"function run(a) {
  ObjC.import('AVFoundation'); ObjC.import('Foundation');
  var out = a[0], max = parseFloat(a[1]), stop = a[2];
  var s = $.NSMutableDictionary.dictionary;
  s.setObjectForKey($.NSNumber.numberWithInt(1633772320), 'AVFormatIDKey');
  s.setObjectForKey($.NSNumber.numberWithDouble(44100), 'AVSampleRateKey');
  s.setObjectForKey($.NSNumber.numberWithInt(1), 'AVNumberOfChannelsKey');
  var r = $.NSClassFromString('AVAudioRecorder').alloc.initWithURLSettingsError($.NSURL.fileURLWithPath(out), s, null);
  if (r.isNil() || !r.record) throw new Error('The microphone could not start recording.');
  var fm = $.NSFileManager.defaultManager, t = 0;
  while (t < max && !fm.fileExistsAtPath(stop)) { delay(0.25); t += 0.25; }
  r.stop; fm.removeItemAtPathError(stop, null);
  return out;
}"#;

fn record_audio(secs: u32) -> Result<Outcome, String> {
    let status = jxa("ObjC.import('AVFoundation'); String($.NSClassFromString('AVCaptureDevice').authorizationStatusForMediaType('soun'))", &[], 10).unwrap_or_default();
    if status.trim() == "1" || status.trim() == "2" {
        let _ = mac::cmd("/usr/bin/open", &[MIC_PERMISSION]);
        return Err("macOS hasn't allowed OSBox to use the microphone. I opened System Settings › Privacy & Security › Microphone: turn on OSBox, then ask again.".into());
    }
    let out = unique_name(&files::home().join("Desktop"), &format!("Voice Memo {}", stamp()), "", "m4a", |p| p.exists());
    let stop = std::env::temp_dir().join(format!("osbox-stop-recording-{}", std::process::id()));
    let _ = fs::remove_file(&stop);
    let (o, m, st) = (path_str(&out), secs.to_string(), path_str(&stop));
    spawn_bg("voice memo", "/usr/bin/osascript", &["-l", "JavaScript", "-e", RECORD_JS, &o, &m, &st], Some(stop))?;
    remember_recording(&out);
    let _ = journal::record("media", &format!("Started a voice recording: {}", files::pretty(&out)), serde_json::Value::Null);
    done(
        format!("Recording from the microphone now (for up to {}). Say “stop recording” when you're done. It will be saved as {}.{}", clock(secs as f64), files::pretty(&out), if status.trim() == "0" { "\nIf macOS asks whether OSBox may use the microphone, click Allow." } else { "" }),
        "AVAudioRecorder (AAC, 44.1 kHz mono) via JXA in the background",
    )
}

fn extract_audio(s: &Src, ctx: &Context) -> Result<Outcome, String> {
    let src = pick_one(s, ctx, VIDEO_EXTS, "video (MOV, MP4 or M4V)")?;
    let out = output_for(&src, " (audio)", "m4a");
    let debug = avconvert(&src, &out, "PresetAppleM4A")?;
    made(&out, &name_of(&src), " It's an M4A (AAC) audio file.", debug)
}

/// afconvert file type and data format for a target extension.
pub fn audio_format(fmt: &str) -> Option<(&'static str, &'static str, &'static str)> {
    Some(match fmt {
        "m4a" | "aac" => ("m4af", "aac", "m4a"),
        "alac" => ("m4af", "alac", "m4a"),
        "wav" => ("WAVE", "LEI16", "wav"),
        "aiff" => ("AIFF", "BEI16", "aiff"),
        "flac" => ("flac", "flac", "flac"),
        "caf" => ("caff", "aac", "caf"),
        _ => return None,
    })
}

fn convert_audio(s: &Src, fmt: &str, ctx: &Context) -> Result<Outcome, String> {
    if fmt == "mp3" {
        return Err("macOS can play MP3 files but has no built-in MP3 encoder, so it can't make them. M4A (AAC) sounds the same, is smaller, and plays everywhere MP3 does: say “convert this to M4A”.".into());
    }
    let (file_type, data, ext) = audio_format(fmt).ok_or("I can convert audio to M4A, WAV, AIFF, FLAC, ALAC or CAF.")?;
    let exts: Vec<&str> = AUDIO_EXTS.iter().chain(VIDEO_EXTS).copied().collect();
    let src = pick_one(s, ctx, &exts, "audio file")?;
    if VIDEO_EXTS.contains(&ext_of(&src).as_str()) {
        return extract_audio(&Src::Given(vec![path_str(&src)]), ctx);
    }
    if ext_of(&src) == ext && fmt != "alac" {
        return Err(format!("{} is already a {} file.", name_of(&src), ext.to_uppercase()));
    }
    let out = output_for(&src, "", ext);
    let (a, o) = (path_str(&src), path_str(&out));
    run_long("/usr/bin/afconvert", &["-f", file_type, "-d", data, &a, &o], 1800).map_err(|e| {
        let _ = fs::remove_file(&out);
        format!("The conversion failed: {}", short(&e, 300))
    })?;
    made(&out, &name_of(&src), "", format!("afconvert -f {file_type} -d {data} {a} {o}"))
}

fn play_audio(s: &Src, ctx: &Context) -> Result<Outcome, String> {
    let src = pick_one(s, ctx, AUDIO_EXTS, "audio file")?;
    let a = path_str(&src);
    spawn_bg("playback", "/usr/bin/afplay", &[&a], None)?;
    let len = duration_of(&src).map(|d| format!(" ({})", clock(d))).unwrap_or_default();
    done(format!("Playing {}{len}. Say “stop playing the file” to stop.", name_of(&src)), format!("afplay {a} (in the background)"))
}

fn thumbnail(s: &Src, ctx: &Context) -> Result<Outcome, String> {
    let exts: Vec<&str> = VIDEO_EXTS.iter().chain(IMAGE_EXTS).chain(PDF_EXTS).chain(DOC_EXTS).copied().collect();
    let src = pick_one(s, ctx, &exts, "video, photo or document")?;
    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let (a, t) = (path_str(&src), path_str(tmp.path()));
    run_long("/usr/bin/qlmanage", &["-t", "-s", "1024", "-o", &t, &a], 60)?;
    let made_file = fs::read_dir(tmp.path()).map_err(|e| e.to_string())?.filter_map(Result::ok).map(|e| e.path()).find(|p| ext_of(p) == "png").ok_or("macOS couldn't make a preview picture of this file.")?;
    let out = output_for(&src, " thumbnail", "png");
    let bytes = fs::read(&made_file).map_err(|e| format!("Couldn't read the thumbnail: {e}"))?;
    write_new(&out, &bytes).map_err(|e| format!("Couldn't save the thumbnail next to the file: {e}"))?;
    made(&out, &name_of(&src), " A 1024-pixel preview picture.", format!("qlmanage -t -s 1024 -o <temp> {a}"))
}

fn import_iphone() -> Result<Outcome, String> {
    mac::cmd("/usr/bin/open", &["-a", "Image Capture"])?;
    done(
        "I opened Image Capture. Connect your iPhone with a cable and unlock it (tap Trust if asked), click it in the sidebar, choose where to save at the bottom, then click Download All.",
        "open -a \"Image Capture\"",
    )
}

// ---------- 27. Quick tools ----------

fn qr_code(text: &str, ctx: &Context) -> Result<Outcome, String> {
    if text.trim().is_empty() {
        return Err("What should the QR code contain? Put it after a colon, for example: make a QR code: https://example.com".into());
    }
    if text.len() > 2000 {
        return Err("That's too much text for a QR code that phones can scan; keep it under 2,000 characters.".into());
    }
    let script = r#"function run(a) {
  ObjC.import('CoreImage'); ObjC.import('AppKit');
  var f = $.CIFilter.filterWithName('CIQRCodeGenerator');
  f.setValueForKey($(a[0].slice(1)).dataUsingEncoding($.NSUTF8StringEncoding), 'inputMessage');
  f.setValueForKey($('M'), 'inputCorrectionLevel');
  var img = f.outputImage.imageByApplyingTransform($.CGAffineTransformMakeScale(12, 12));
  var rep = $.NSBitmapImageRep.alloc.initWithCIImage(img);
  var png = rep.representationUsingTypeProperties($.NSBitmapImageFileTypePNG, $({}));
  if (!png.writeToFileAtomically(a[1], true)) throw new Error('Could not save the QR code.');
  var check = $.CIDetector.detectorOfTypeContextOptions($.CIDetectorTypeQRCode, $(), $({})).featuresInImage($.CIImage.imageWithContentsOfURL($.NSURL.fileURLWithPath(a[1])));
  return check.count ? check.objectAtIndex(0).messageString.js : '';
}"#;
    let bare = text.split("://").last().unwrap_or(text).trim_start_matches("www.");
    let name: String = bare.chars().map(|c| if c == '/' { ' ' } else { c }).filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '.' | '-')).take(30).collect();
    let name = name.trim().to_string();
    let out = unique_name(&new_file_dir(ctx), &format!("QR code {}", if name.is_empty() { stamp() } else { name }), "", "png", |p| p.exists());
    let (arg, o) = (format!("x{text}"), path_str(&out));
    let read_back = jxa(script, &[&arg, &o], 30)?;
    if read_back != text {
        let _ = fs::remove_file(&out);
        return Err("The QR code didn't scan back correctly, so I didn't keep it.".into());
    }
    made(&out, "your text", &format!(" Scanning it opens: {}", short(text, 200)), format!("CoreImage CIQRCodeGenerator → {o}; read back with CIDetector"))
}

fn time_in(place: &str, zone: &str) -> Result<Outcome, String> {
    let out = crate::process::run(
        Command::new("/bin/date").arg("+%A %-d %B, %H:%M (%I:%M %p) %Z, UTC%z").env("TZ", zone).env("PATH", PATH),
        Duration::from_secs(5),
        4096,
    )?;
    let here = mac::cmd("/bin/date", &["+%H:%M %Z"]).unwrap_or_default();
    done(format!("In {place} it's {}.\nHere it's {here}.", out.stdout.trim()), format!("TZ={zone} date"))
}

fn month_calendar(m: Option<u32>, y: Option<i32>) -> Result<Outcome, String> {
    let (ms, ys) = (m.map(|m| m.to_string()), y.map(|y| y.to_string()));
    let args: Vec<&str> = match (&ms, &ys) {
        (Some(m), Some(y)) => vec!["-h", m.as_str(), y.as_str()],
        (Some(m), None) => vec!["-h", "-m", m.as_str()],
        (None, Some(y)) => vec!["-h", y.as_str()],
        (None, None) => vec!["-h"],
    };
    let out = crate::process::run(Command::new("/usr/bin/cal").args(&args).env("PATH", PATH), Duration::from_secs(5), 8192)?;
    if out.code != Some(0) {
        return Err(format!("Couldn't show that calendar: {}", out.stderr.trim()));
    }
    // Keep the leading spaces that centre the month name.
    let text: Vec<&str> = out.stdout.lines().map(str::trim_end).filter(|l| !l.is_empty()).collect();
    done(text.join("\n"), format!("cal {}", args.join(" ")))
}

fn currency_convert(n: f64, from: &str, to: &str) -> Result<Outcome, String> {
    let url = format!("https://open.er-api.com/v6/latest/{from}");
    let body = mac::cmd("/usr/bin/curl", &["-s", "--max-time", "10", &url]).map_err(|_| "Couldn't reach the internet to get exchange rates. Check that Wi-Fi is on and try again.".to_string())?;
    let json: serde_json::Value = serde_json::from_str(&body).map_err(|_| "The exchange-rate service gave an unexpected answer.".to_string())?;
    let rate = json["rates"][to].as_f64().ok_or_else(|| format!("The exchange-rate service has no rate for {to}."))?;
    let when = json["time_last_update_utc"].as_str().unwrap_or("recently");
    done(
        format!("{} {from} = {} {to}\n(1 {from} = {} {to}; rates updated {when}. Banks and card companies add their own fees.)", num(n), money(n * rate), num(rate), ),
        format!("curl {url}"),
    )
}

fn money(x: f64) -> String {
    let s = format!("{:.2}", x);
    let (int, frac) = s.split_once('.').unwrap_or((&s, "00"));
    let neg = int.starts_with('-');
    let digits: Vec<char> = int.trim_start_matches('-').chars().collect();
    let mut out = String::new();
    for (i, c) in digits.iter().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(*c);
    }
    format!("{}{out}.{frac}", if neg { "-" } else { "" })
}

/// Number for people: up to 6 decimals, trailing zeros dropped.
pub fn num(x: f64) -> String {
    if x.is_nan() || x.is_infinite() {
        return "undefined".into();
    }
    if x != 0.0 && x.abs() < 1e-6 || x.abs() >= 1e15 {
        return format!("{x:e}");
    }
    let s = format!("{:.6}", x);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".into()
    } else {
        s.to_string()
    }
}

/// Strong random password with letters, digits and (optionally) symbols; at least one of each.
pub fn password(len: usize, symbols: bool) -> Result<String, String> {
    const LOWER: &str = "abcdefghijkmnopqrstuvwxyz";
    const UPPER: &str = "ABCDEFGHJKLMNPQRSTUVWXYZ";
    const DIGITS: &str = "23456789";
    const SYMBOLS: &str = "!@#$%^&*-_=+?";
    let mut sets = vec![LOWER, UPPER, DIGITS];
    if symbols {
        sets.push(SYMBOLS);
    }
    let all: Vec<char> = sets.concat().chars().collect();
    let random = |n: usize| -> Result<usize, String> {
        // Rejection sampling avoids bias.
        let limit = u32::MAX - u32::MAX % n as u32;
        loop {
            let mut b = [0u8; 4];
            getrandom::getrandom(&mut b).map_err(|e| e.to_string())?;
            let v = u32::from_le_bytes(b);
            if v < limit {
                return Ok((v % n as u32) as usize);
            }
        }
    };
    for _ in 0..100 {
        let mut pw = String::new();
        for _ in 0..len {
            pw.push(all[random(all.len())?]);
        }
        if sets.iter().all(|s| pw.chars().any(|c| s.contains(c))) {
            return Ok(pw);
        }
    }
    Err("Couldn't make a password.".into())
}

// ----- Calculator -----

/// The arithmetic in a request ("what's 15% of 240" → "15% of 240"), if it is one.
pub fn math_expression(raw: &str) -> Option<String> {
    let lower = raw.trim().to_lowercase();
    let mut s = lower.trim_end_matches(['?', '!', '=']).trim().to_string();
    let prefixes = ["what's", "whats", "what is", "calculate", "compute", "how much is", "solve", "work out", "evaluate", "calc", "what does", "tell me"];
    for p in prefixes {
        if let Some(rest) = s.strip_prefix(p) {
            if rest.starts_with(' ') || rest.is_empty() {
                s = rest.trim().to_string();
                break;
            }
        }
    }
    if s.ends_with(" equal") || s.ends_with(" equals") {
        s = s.rsplit_once(' ').map(|(a, _)| a.to_string()).unwrap_or(s);
    }
    // A tip asks for a percentage of an amount, not a modulo operation.
    if let Some((percent, amount)) = s.split_once("% tip on ").or_else(|| s.split_once("% tip for ")) {
        // "an 18% tip on 64 bucks", "a 20% tip for $45"
        let percent = percent.trim_start_matches("an ").trim_start_matches("a ").trim();
        let amount = amount.trim().trim_start_matches("a ").trim_end_matches(" dollars").trim_end_matches(" bucks").trim_end_matches(" usd").trim_end_matches(" bill").trim_start_matches('$').trim();
        if percent.parse::<f64>().is_ok() && amount.parse::<f64>().is_ok() {
            s = format!("{percent}% of {amount}");
        }
    }
    let expr = s.trim().to_string();
    if expr.is_empty() || !expr.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    let canon = canonical(&expr)?;
    // Needs an operator, so plain numbers ("2024") aren't claimed.
    if !canon.chars().any(|c| "+-*/^%".contains(c)) && !canon.contains("sqrt") {
        return None;
    }
    calc(&expr).ok().map(|_| expr)
}

/// Words to symbols; None if anything non-mathematical is left.
fn canonical(expr: &str) -> Option<String> {
    let mut s = format!(" {} ", expr.to_lowercase().replace(['×', '·'], "*").replace('÷', "/").replace(',', ""));
    for (a, b) in [
        (" multiplied by ", " * "),
        (" times ", " * "),
        (" divided by ", " / "),
        (" over ", " / "),
        (" plus ", " + "),
        (" minus ", " - "),
        (" to the power of ", " ^ "),
        (" squared ", " ^ 2 "),
        (" cubed ", " ^ 3 "),
        (" the square root of ", " sqrt "),
        (" square root of ", " sqrt "),
        (" percent of ", " % of "),
        (" percent ", " % "),
        (" x ", " * "),
    ] {
        while s.contains(a) {
            s = s.replace(a, b);
        }
    }
    let s = s.trim().to_string();
    let rest = s.replace("sqrt", "").replace("of", "");
    rest.chars().all(|c| c.is_ascii_digit() || " .+-*/^%()".contains(c)).then_some(s)
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Op(char),
    Of,
    Sqrt,
}

fn tokenize(s: &str) -> Option<Vec<Tok>> {
    let chars: Vec<char> = s.chars().collect();
    let mut out = vec![];
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() || c == '.' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            out.push(Tok::Num(chars[start..i].iter().collect::<String>().parse().ok()?));
        } else if "+-*/^%()".contains(c) {
            out.push(Tok::Op(c));
            i += 1;
        } else if chars[i..].starts_with(&['o', 'f']) {
            out.push(Tok::Of);
            i += 2;
        } else if chars[i..].starts_with(&['s', 'q', 'r', 't']) {
            out.push(Tok::Sqrt);
            i += 4;
        } else {
            return None;
        }
    }
    Some(out)
}

struct Parser {
    t: Vec<Tok>,
    i: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }
    fn expr(&mut self) -> Result<f64, String> {
        let mut v = self.term()?;
        while let Some(Tok::Op(c @ ('+' | '-'))) = self.peek().cloned() {
            self.i += 1;
            // "200 + 10%" means 200 plus 10% of 200.
            let pct = matches!(self.t.get(self.i + 1), Some(Tok::Op('%'))) && matches!(self.t.get(self.i + 2), None | Some(Tok::Op('+' | '-' | ')')));
            let r = self.term()?;
            let r = if pct { v * r } else { r };
            v = if c == '+' { v + r } else { v - r };
        }
        Ok(v)
    }
    fn term(&mut self) -> Result<f64, String> {
        let mut v = self.power()?;
        loop {
            match self.peek().cloned() {
                Some(Tok::Op(c @ ('*' | '/'))) => {
                    self.i += 1;
                    let r = self.power()?;
                    if c == '/' && r == 0.0 {
                        return Err("You can't divide by zero.".into());
                    }
                    v = if c == '*' { v * r } else { v / r };
                }
                Some(Tok::Of) => {
                    self.i += 1;
                    v *= self.power()?;
                }
                Some(Tok::Num(_) | Tok::Sqrt) | Some(Tok::Op('(')) => {
                    // Implicit multiplication: "2(3+4)".
                    v *= self.power()?;
                }
                _ => return Ok(v),
            }
        }
    }
    fn power(&mut self) -> Result<f64, String> {
        let base = self.unary()?;
        if let Some(Tok::Op('^')) = self.peek() {
            self.i += 1;
            let exp = self.power()?;
            return Ok(base.powf(exp));
        }
        Ok(base)
    }
    fn unary(&mut self) -> Result<f64, String> {
        match self.peek().cloned() {
            Some(Tok::Op('-')) => {
                self.i += 1;
                Ok(-self.unary()?)
            }
            Some(Tok::Op('+')) => {
                self.i += 1;
                self.unary()
            }
            Some(Tok::Sqrt) => {
                self.i += 1;
                let v = self.unary()?;
                if v < 0.0 {
                    return Err("Negative numbers have no real square root.".into());
                }
                Ok(v.sqrt())
            }
            _ => self.postfix(),
        }
    }
    fn postfix(&mut self) -> Result<f64, String> {
        let mut v = self.atom()?;
        while let Some(Tok::Op('%')) = self.peek() {
            self.i += 1;
            v /= 100.0;
        }
        Ok(v)
    }
    fn atom(&mut self) -> Result<f64, String> {
        match self.peek().cloned() {
            Some(Tok::Num(n)) => {
                self.i += 1;
                Ok(n)
            }
            Some(Tok::Op('(')) => {
                self.i += 1;
                let v = self.expr()?;
                if self.peek() != Some(&Tok::Op(')')) {
                    return Err("A bracket isn't closed.".into());
                }
                self.i += 1;
                Ok(v)
            }
            _ => Err("I couldn't read that calculation.".into()),
        }
    }
}

/// Evaluates "15% of 240", "(2+3)*4", "2^10", "square root of 81", "200 + 10%".
pub fn calc(expr: &str) -> Result<f64, String> {
    let canon = canonical(expr).ok_or("I couldn't read that calculation.")?;
    let tokens = tokenize(&canon).ok_or("I couldn't read that calculation.")?;
    if tokens.is_empty() {
        return Err("I couldn't read that calculation.".into());
    }
    let mut p = Parser { t: tokens, i: 0 };
    let v = p.expr()?;
    if p.i != p.t.len() {
        return Err("I couldn't read that calculation.".into());
    }
    if v.is_nan() || v.is_infinite() {
        return Err("The answer is too large to show.".into());
    }
    Ok(v)
}

// ----- Units -----

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum Cat {
    Length,
    Mass,
    Volume,
    Temp,
    Speed,
    Area,
    Data,
    Time,
}

pub struct Unit {
    pub names: &'static [&'static str],
    pub label: &'static str,
    pub cat: Cat,
    /// Size in the category's base unit (m, kg, l, °C, m/s, m², byte, s).
    pub factor: f64,
}

macro_rules! u {
    ($label:expr, $cat:ident, $f:expr, [$($n:expr),*]) => {
        Unit { names: &[$($n),*], label: $label, cat: Cat::$cat, factor: $f }
    };
}

pub static UNITS: &[Unit] = &[
    u!("mm", Length, 0.001, ["mm", "millimeter", "millimeters", "millimetre", "millimetres"]),
    u!("cm", Length, 0.01, ["cm", "centimeter", "centimeters", "centimetre", "centimetres"]),
    u!("m", Length, 1.0, ["m", "meter", "meters", "metre", "metres"]),
    u!("km", Length, 1000.0, ["km", "kilometer", "kilometers", "kilometre", "kilometres", "kms", "k"]),
    u!("in", Length, 0.0254, ["in", "inch", "inches", "\""]),
    u!("ft", Length, 0.3048, ["ft", "foot", "feet", "'"]),
    u!("yd", Length, 0.9144, ["yd", "yard", "yards", "yds"]),
    u!("miles", Length, 1609.344, ["mi", "mile", "miles"]),
    u!("nautical miles", Length, 1852.0, ["nmi", "nautical mile", "nautical miles"]),
    u!("mg", Mass, 1e-6, ["mg", "milligram", "milligrams"]),
    u!("g", Mass, 0.001, ["g", "gram", "grams", "gr", "grammes"]),
    u!("kg", Mass, 1.0, ["kg", "kilogram", "kilograms", "kilo", "kilos", "kgs"]),
    u!("tonnes", Mass, 1000.0, ["t", "tonne", "tonnes", "metric ton", "metric tons"]),
    u!("oz", Mass, 0.028349523125, ["oz", "ounce", "ounces"]),
    u!("lb", Mass, 0.45359237, ["lb", "lbs", "pound", "pounds"]),
    u!("stone", Mass, 6.35029318, ["st", "stone", "stones"]),
    u!("ml", Volume, 0.001, ["ml", "milliliter", "milliliters", "millilitre", "millilitres"]),
    u!("l", Volume, 1.0, ["l", "liter", "liters", "litre", "litres"]),
    u!("tsp", Volume, 0.00492892159, ["tsp", "teaspoon", "teaspoons"]),
    u!("tbsp", Volume, 0.0147867648, ["tbsp", "tablespoon", "tablespoons"]),
    u!("fl oz", Volume, 0.0295735296, ["fl oz", "floz", "fluid ounce", "fluid ounces"]),
    u!("cups", Volume, 0.2365882365, ["cup", "cups"]),
    u!("pints", Volume, 0.473176473, ["pt", "pint", "pints"]),
    u!("quarts", Volume, 0.946352946, ["qt", "quart", "quarts"]),
    u!("gallons", Volume, 3.785411784, ["gal", "gallon", "gallons"]),
    u!("°C", Temp, 1.0, ["c", "celsius", "centigrade", "°c", "degrees celsius", "degrees c"]),
    u!("°F", Temp, 1.0, ["f", "fahrenheit", "°f", "degrees fahrenheit", "degrees f"]),
    u!("K", Temp, 1.0, ["kelvin", "kelvins"]),
    u!("km/h", Speed, 1.0 / 3.6, ["km/h", "kph", "kmh", "kilometers per hour", "kilometres per hour", "km per hour"]),
    u!("mph", Speed, 0.44704, ["mph", "miles per hour", "mile per hour"]),
    u!("m/s", Speed, 1.0, ["m/s", "meters per second", "metres per second"]),
    u!("knots", Speed, 0.514444, ["knot", "knots", "kn"]),
    u!("m²", Area, 1.0, ["m2", "m²", "sq m", "square meter", "square meters", "square metre", "square metres", "sqm"]),
    u!("ft²", Area, 0.09290304, ["ft2", "ft²", "sq ft", "square foot", "square feet", "sqft"]),
    u!("km²", Area, 1e6, ["km2", "km²", "sq km", "square kilometer", "square kilometers", "square kilometre", "square kilometres"]),
    u!("mi²", Area, 2589988.110336, ["mi2", "sq mi", "square mile", "square miles"]),
    u!("acres", Area, 4046.8564224, ["acre", "acres"]),
    u!("hectares", Area, 10000.0, ["ha", "hectare", "hectares"]),
    u!("bytes", Data, 1.0, ["b", "byte", "bytes"]),
    u!("KB", Data, 1e3, ["kb", "kilobyte", "kilobytes"]),
    u!("MB", Data, 1e6, ["mb", "megabyte", "megabytes", "meg", "megs"]),
    u!("GB", Data, 1e9, ["gb", "gigabyte", "gigabytes", "gig", "gigs"]),
    u!("TB", Data, 1e12, ["tb", "terabyte", "terabytes"]),
    u!("KiB", Data, 1024.0, ["kib", "kibibyte", "kibibytes"]),
    u!("MiB", Data, 1048576.0, ["mib", "mebibyte", "mebibytes"]),
    u!("GiB", Data, 1073741824.0, ["gib", "gibibyte", "gibibytes"]),
    u!("seconds", Time, 1.0, ["s", "sec", "secs", "second", "seconds"]),
    u!("minutes", Time, 60.0, ["min", "mins", "minute", "minutes"]),
    u!("hours", Time, 3600.0, ["h", "hr", "hrs", "hour", "hours"]),
    u!("days", Time, 86400.0, ["day", "days"]),
    u!("weeks", Time, 604800.0, ["week", "weeks", "wk", "wks"]),
    u!("years", Time, 31557600.0, ["year", "years", "yr", "yrs"]),
];

pub fn unit(name: &str) -> Option<&'static Unit> {
    let n = name.trim().to_lowercase();
    let n = n.strip_prefix("degrees ").filter(|r| matches!(*r, "c" | "f" | "celsius" | "fahrenheit")).map(|r| r.to_string()).unwrap_or(n);
    UNITS.iter().find(|u| u.names.contains(&n.as_str()))
}

pub fn convert_units(n: f64, a: &Unit, b: &Unit) -> Option<f64> {
    if a.cat != b.cat {
        return None;
    }
    if a.cat == Cat::Temp {
        let c = match a.label {
            "°F" => (n - 32.0) * 5.0 / 9.0,
            "K" => n - 273.15,
            _ => n,
        };
        return Some(match b.label {
            "°F" => c * 9.0 / 5.0 + 32.0,
            "K" => c + 273.15,
            _ => c,
        });
    }
    Some(n * a.factor / b.factor)
}

/// "5 miles in km", "convert 100 usd to eur", "how many cups in 2 liters", "$20 in euros".
pub fn parse_conversion(raw: &str) -> Option<(f64, String, String)> {
    let mut s = raw.trim().to_lowercase().replace('°', " °").replace(['?', '!'], "");
    for (sym, code) in [("$", " usd "), ("€", " eur "), ("£", " gbp "), ("₹", " inr "), ("¥", " jpy ")] {
        if let Some(i) = s.find(sym) {
            // "$20" → "20 usd"
            let after = &s[i + sym.len()..];
            let end = after.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ',')).unwrap_or(after.len());
            if end > 0 {
                s = format!("{}{}{code}{}", &s[..i], &after[..end], &after[end..]);
            }
        }
    }
    let s = s.replace(" ° ", " °").replace(" °c", " c").replace(" °f", " f");
    let mut words: Vec<String> = vec![];
    for w in s.split_whitespace() {
        let w = w.trim_end_matches(['.', ',']).replace(',', "");
        // "5km" → "5", "km"
        let digits = w.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-')).unwrap_or(w.len());
        if digits > 0 && digits < w.len() && w[..digits].parse::<f64>().is_ok() {
            words.push(w[..digits].to_string());
            words.push(w[digits..].to_string());
        } else if !w.is_empty() {
            words.push(w);
        }
    }
    let skip = |w: &[String]| -> usize {
        let joined = w.join(" ");
        for p in ["convert", "what's", "whats", "what is", "what are", "how much is", "how much are", "change", "how many", "how much"] {
            if joined.starts_with(&format!("{p} ")) {
                return p.split(' ').count();
            }
        }
        0
    };
    let start = skip(&words);
    let rest = &words[start..];
    let is_how_many = words.first().is_some_and(|w| w == "how") && words.get(1).is_some_and(|w| w == "many" || w == "much");
    // Longest unit phrase starting at i: (phrase, words used).
    let phrase_at = |i: usize, ws: &[String]| -> Option<(String, usize)> {
        for len in (1..=3).rev() {
            if i + len > ws.len() {
                continue;
            }
            let p = ws[i..i + len].join(" ");
            if unit(&p).is_some() || currency(&p).is_some() {
                return Some((p, len));
            }
        }
        None
    };
    if is_how_many {
        // how many <B> (are) in <n> <A>
        let (b, used) = phrase_at(0, rest)?;
        let mut i = used;
        while rest.get(i).is_some_and(|w| matches!(w.as_str(), "are" | "is" | "in" | "there" | "to" | "make" | "a")) {
            i += 1;
        }
        let n: f64 = rest.get(i)?.parse().ok()?;
        let (a, used_a) = phrase_at(i + 1, rest)?;
        return (i + 1 + used_a == rest.len()).then_some((n, a, b));
    }
    let n: f64 = rest.first()?.parse().ok()?;
    let (a, used) = phrase_at(1, rest)?;
    let mut i = 1 + used;
    if !rest.get(i).is_some_and(|w| matches!(w.as_str(), "in" | "to" | "into" | "as" | "=" | "is")) {
        return None;
    }
    i += 1;
    while rest.get(i).is_some_and(|w| matches!(w.as_str(), "how" | "many" | "much")) {
        i += 1;
    }
    let (b, used_b) = phrase_at(i, rest)?;
    (i + used_b == rest.len()).then_some((n, a, b))
}

/// ISO code for a currency word.
pub fn currency(word: &str) -> Option<&'static str> {
    let w = word.trim().to_lowercase();
    Some(match w.as_str() {
        "usd" | "dollar" | "dollars" | "us dollars" | "us dollar" | "bucks" | "american dollars" => "USD",
        "eur" | "euro" | "euros" => "EUR",
        "gbp" | "pound" | "pounds" | "quid" | "sterling" | "british pounds" | "pounds sterling" => "GBP",
        "inr" | "rupee" | "rupees" | "rs" | "indian rupees" => "INR",
        "jpy" | "yen" | "japanese yen" => "JPY",
        "cny" | "yuan" | "rmb" | "renminbi" | "chinese yuan" => "CNY",
        "cad" | "canadian dollar" | "canadian dollars" => "CAD",
        "aud" | "australian dollar" | "australian dollars" => "AUD",
        "nzd" | "new zealand dollars" => "NZD",
        "chf" | "franc" | "francs" | "swiss francs" | "swiss franc" => "CHF",
        "mxn" | "peso" | "pesos" | "mexican pesos" => "MXN",
        "brl" | "real" | "reais" | "brazilian reais" => "BRL",
        "krw" | "won" | "korean won" => "KRW",
        "sgd" | "singapore dollars" | "singapore dollar" => "SGD",
        "hkd" | "hong kong dollars" => "HKD",
        "sek" | "swedish krona" | "swedish kronor" => "SEK",
        "nok" | "norwegian krone" | "norwegian kroner" => "NOK",
        "dkk" | "danish krone" | "danish kroner" => "DKK",
        "pln" | "zloty" | "zlotys" => "PLN",
        "try" | "lira" | "turkish lira" => "TRY",
        "zar" | "rand" | "rands" => "ZAR",
        "aed" | "dirham" | "dirhams" => "AED",
        "sar" | "riyal" | "riyals" => "SAR",
        "thb" | "baht" => "THB",
        "idr" | "rupiah" => "IDR",
        "php" | "philippine pesos" => "PHP",
        "rub" | "ruble" | "rubles" | "rouble" | "roubles" => "RUB",
        "pkr" | "pakistani rupees" => "PKR",
        "bdt" | "taka" => "BDT",
        "ngn" | "naira" => "NGN",
        "egp" | "egyptian pounds" => "EGP",
        "ils" | "shekel" | "shekels" => "ILS",
        "vnd" | "dong" => "VND",
        "myr" | "ringgit" => "MYR",
        "czk" | "koruna" | "czech koruna" => "CZK",
        "huf" | "forint" => "HUF",
        _ => return None,
    })
}

// ----- Time zones -----

const ZONE_ALIASES: &[(&str, &str)] = &[
    ("san francisco", "America/Los_Angeles"), ("sf", "America/Los_Angeles"), ("la", "America/Los_Angeles"), ("seattle", "America/Los_Angeles"),
    ("san diego", "America/Los_Angeles"), ("las vegas", "America/Los_Angeles"), ("portland", "America/Los_Angeles"), ("california", "America/Los_Angeles"),
    ("silicon valley", "America/Los_Angeles"), ("pacific", "America/Los_Angeles"), ("pacific time", "America/Los_Angeles"), ("pst", "America/Los_Angeles"), ("pdt", "America/Los_Angeles"),
    ("nyc", "America/New_York"), ("boston", "America/New_York"), ("washington", "America/New_York"), ("washington dc", "America/New_York"), ("dc", "America/New_York"),
    ("miami", "America/New_York"), ("atlanta", "America/New_York"), ("philadelphia", "America/New_York"), ("eastern", "America/New_York"), ("eastern time", "America/New_York"),
    ("est", "America/New_York"), ("edt", "America/New_York"), ("florida", "America/New_York"), ("montreal", "America/Toronto"), ("ottawa", "America/Toronto"),
    ("dallas", "America/Chicago"), ("houston", "America/Chicago"), ("austin", "America/Chicago"), ("texas", "America/Chicago"), ("central", "America/Chicago"),
    ("central time", "America/Chicago"), ("cst", "America/Chicago"), ("cdt", "America/Chicago"), ("mountain", "America/Denver"), ("mountain time", "America/Denver"),
    ("mst", "America/Denver"), ("utah", "America/Denver"), ("salt lake city", "America/Denver"), ("arizona", "America/Phoenix"), ("hawaii", "Pacific/Honolulu"), ("alaska", "America/Anchorage"),
    ("rio", "America/Sao_Paulo"), ("rio de janeiro", "America/Sao_Paulo"), ("brazil", "America/Sao_Paulo"), ("mexico", "America/Mexico_City"), ("argentina", "America/Argentina/Buenos_Aires"),
    ("buenos aires", "America/Argentina/Buenos_Aires"), ("canada", "America/Toronto"),
    ("uk", "Europe/London"), ("england", "Europe/London"), ("britain", "Europe/London"), ("scotland", "Europe/London"), ("edinburgh", "Europe/London"), ("manchester", "Europe/London"),
    ("bst", "Europe/London"), ("gmt", "Etc/GMT"), ("utc", "Etc/UTC"), ("ireland", "Europe/Dublin"),
    ("france", "Europe/Paris"), ("germany", "Europe/Berlin"), ("munich", "Europe/Berlin"), ("frankfurt", "Europe/Berlin"), ("hamburg", "Europe/Berlin"), ("spain", "Europe/Madrid"),
    ("barcelona", "Europe/Madrid"), ("italy", "Europe/Rome"), ("milan", "Europe/Rome"), ("netherlands", "Europe/Amsterdam"), ("switzerland", "Europe/Zurich"), ("geneva", "Europe/Zurich"),
    ("cet", "Europe/Paris"), ("portugal", "Europe/Lisbon"), ("greece", "Europe/Athens"), ("poland", "Europe/Warsaw"), ("sweden", "Europe/Stockholm"), ("norway", "Europe/Oslo"),
    ("denmark", "Europe/Copenhagen"), ("finland", "Europe/Helsinki"), ("russia", "Europe/Moscow"), ("turkey", "Europe/Istanbul"), ("ukraine", "Europe/Kyiv"), ("kiev", "Europe/Kyiv"),
    ("india", "Asia/Kolkata"), ("delhi", "Asia/Kolkata"), ("new delhi", "Asia/Kolkata"), ("mumbai", "Asia/Kolkata"), ("bombay", "Asia/Kolkata"), ("bangalore", "Asia/Kolkata"),
    ("bengaluru", "Asia/Kolkata"), ("chennai", "Asia/Kolkata"), ("hyderabad", "Asia/Kolkata"), ("pune", "Asia/Kolkata"), ("ist", "Asia/Kolkata"),
    ("china", "Asia/Shanghai"), ("beijing", "Asia/Shanghai"), ("shenzhen", "Asia/Shanghai"), ("guangzhou", "Asia/Shanghai"), ("japan", "Asia/Tokyo"), ("osaka", "Asia/Tokyo"),
    ("kyoto", "Asia/Tokyo"), ("jst", "Asia/Tokyo"), ("korea", "Asia/Seoul"), ("south korea", "Asia/Seoul"), ("vietnam", "Asia/Ho_Chi_Minh"), ("hanoi", "Asia/Bangkok"),
    ("saigon", "Asia/Ho_Chi_Minh"), ("ho chi minh city", "Asia/Ho_Chi_Minh"), ("thailand", "Asia/Bangkok"), ("indonesia", "Asia/Jakarta"), ("bali", "Asia/Makassar"),
    ("philippines", "Asia/Manila"), ("malaysia", "Asia/Kuala_Lumpur"), ("pakistan", "Asia/Karachi"), ("lahore", "Asia/Karachi"), ("islamabad", "Asia/Karachi"),
    ("bangladesh", "Asia/Dhaka"), ("nepal", "Asia/Kathmandu"), ("sri lanka", "Asia/Colombo"), ("uae", "Asia/Dubai"), ("abu dhabi", "Asia/Dubai"), ("saudi arabia", "Asia/Riyadh"),
    ("israel", "Asia/Jerusalem"), ("tel aviv", "Asia/Jerusalem"), ("iran", "Asia/Tehran"), ("egypt", "Africa/Cairo"), ("nigeria", "Africa/Lagos"), ("kenya", "Africa/Nairobi"),
    ("south africa", "Africa/Johannesburg"), ("cape town", "Africa/Johannesburg"), ("australia", "Australia/Sydney"), ("canberra", "Australia/Sydney"), ("aest", "Australia/Sydney"),
    ("new zealand", "Pacific/Auckland"), ("wellington", "Pacific/Auckland"), ("singapore", "Asia/Singapore"), ("hong kong", "Asia/Hong_Kong"), ("taiwan", "Asia/Taipei"),
];

fn zone_names() -> &'static Vec<(String, String)> {
    static ZONES: std::sync::OnceLock<Vec<(String, String)>> = std::sync::OnceLock::new();
    ZONES.get_or_init(|| {
        let mut out = vec![];
        let root = Path::new("/usr/share/zoneinfo");
        for region in ["Africa", "America", "Antarctica", "Asia", "Atlantic", "Australia", "Europe", "Indian", "Pacific", "America/Argentina", "America/Indiana", "America/Kentucky"] {
            if let Ok(entries) = fs::read_dir(root.join(region)) {
                for e in entries.flatten() {
                    if e.path().is_file() {
                        let name = e.file_name().to_string_lossy().to_string();
                        out.push((name.to_lowercase().replace('_', " "), format!("{region}/{name}")));
                    }
                }
            }
        }
        out
    })
}

/// Time zone for a city, country or zone abbreviation.
pub fn time_zone(place: &str) -> Option<String> {
    let p = place.trim().trim_start_matches("the ").to_lowercase();
    if let Some((_, z)) = ZONE_ALIASES.iter().find(|(n, _)| *n == p) {
        return Some(z.to_string());
    }
    zone_names().iter().find(|(n, _)| *n == p).map(|(_, z)| z.clone())
}

fn title_case(s: &str) -> String {
    let t = apply_case(s.trim(), Case::Title);
    if t.len() <= 3 {
        t.to_uppercase()
    } else {
        t
    }
}

// ----- Dates -----

/// Today's local date (year, month, day).
fn today() -> (i32, u32, u32) {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&(secs as libc::time_t), &mut tm) };
    (tm.tm_year + 1900, tm.tm_mon as u32 + 1, tm.tm_mday as u32)
}

/// Days since 1970-01-01 (Howard Hinnant's algorithm).
pub fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y } as i64;
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = m as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

pub fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    ((if m <= 2 { y + 1 } else { y }) as i32, m, d)
}

fn days_in_month(y: i32, m: u32) -> u32 {
    let next = if m == 12 { days_from_civil(y + 1, 1, 1) } else { days_from_civil(y, m + 1, 1) };
    (next - days_from_civil(y, m, 1)) as u32
}

const MONTHS: &[&str] = &["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
const WEEKDAYS: &[&str] = &["Thursday", "Friday", "Saturday", "Sunday", "Monday", "Tuesday", "Wednesday"];

fn month_number(w: &str) -> Option<u32> {
    let w = w.trim_end_matches(['.', ',']);
    MONTHS.iter().position(|m| *m == w || (w.len() == 3 && m.starts_with(w)) || (w == "sept" && *m == "september")).map(|i| i as u32 + 1)
}

pub fn pretty_date(y: i32, m: u32, d: u32) -> String {
    let wd = WEEKDAYS[days_from_civil(y, m, d).rem_euclid(7) as usize];
    let month = apply_case(MONTHS[m as usize - 1], Case::Title);
    format!("{wd}, {d} {month} {y}")
}

fn add_months(y: i32, m: u32, d: u32, n: i64) -> (i32, u32, u32) {
    let total = y as i64 * 12 + (m as i64 - 1) + n;
    let (ny, nm) = (total.div_euclid(12) as i32, total.rem_euclid(12) as u32 + 1);
    (ny, nm, d.min(days_in_month(ny, nm)))
}

/// Resolves a day without a year to its next (or, for "since", previous) occurrence.
fn resolve_day(day: &Day, today: (i32, u32, u32), future: bool) -> (i32, u32, u32) {
    if let Some(y) = day.year {
        return (y, day.month, day.day);
    }
    let t = days_from_civil(today.0, today.1, today.2);
    let this = days_from_civil(today.0, day.month, day.day);
    if future && this < t {
        (today.0 + 1, day.month, day.day)
    } else if !future && this > t {
        (today.0 - 1, day.month, day.day)
    } else {
        (today.0, day.month, day.day)
    }
}

pub fn date_answer(q: &DateQ, today: (i32, u32, u32)) -> String {
    let t = days_from_civil(today.0, today.1, today.2);
    match q {
        DateQ::Offset(n, span) => {
            let (y, m, d) = match span {
                Span::Days => civil_from_days(t + n),
                Span::Weeks => civil_from_days(t + n * 7),
                Span::Months => add_months(today.0, today.1, today.2, *n),
                Span::Years => add_months(today.0, today.1, today.2, n * 12),
            };
            let unit = match span {
                Span::Days => "day",
                Span::Weeks => "week",
                Span::Months => "month",
                Span::Years => "year",
            };
            let k = n.abs();
            format!("{k} {unit}{} {} today is {}.", if k == 1 { "" } else { "s" }, if *n < 0 { "before" } else { "from" }, pretty_date(y, m, d))
        }
        DateQ::Until(day, label) => {
            let (y, m, d) = resolve_day(day, today, true);
            let diff = days_from_civil(y, m, d) - t;
            match diff {
                0 => format!("{label} is today!"),
                1 => format!("{label} is tomorrow ({}).", pretty_date(y, m, d)),
                n if n > 0 => format!("{n} days until {label} ({}), about {} weeks.", pretty_date(y, m, d), n / 7),
                n => format!("{label} was {} days ago ({}).", -n, pretty_date(y, m, d)),
            }
        }
        DateQ::Since(day, label) => {
            let (y, m, d) = resolve_day(day, today, false);
            let diff = t - days_from_civil(y, m, d);
            if diff >= 0 {
                format!("{diff} days since {label} ({}).", pretty_date(y, m, d))
            } else {
                format!("{label} is {} days from now ({}).", -diff, pretty_date(y, m, d))
            }
        }
        DateQ::Weekday(day, label) => {
            let (y, m, d) = resolve_day(day, today, true);
            format!("{label} is a {}.", pretty_date(y, m, d).replacen(", ", " (", 1) + ")")
        }
    }
}

/// "christmas", "march 3", "3 march 2027", "2027-03-01", "new year".
fn parse_day(words: &[String]) -> Option<(Day, String)> {
    let joined = words.join(" ");
    let joined = joined.trim_start_matches("the ").trim();
    let holiday = |m, d, name: &str| Some((Day { year: None, month: m, day: d }, name.to_string()));
    match joined {
        "christmas" | "xmas" | "christmas day" => return holiday(12, 25, "Christmas"),
        "christmas eve" => return holiday(12, 24, "Christmas Eve"),
        "new year" | "new years" | "new year's" | "new year's day" | "new years day" => return holiday(1, 1, "New Year's Day"),
        "new year's eve" | "new years eve" => return holiday(12, 31, "New Year's Eve"),
        "halloween" => return holiday(10, 31, "Halloween"),
        "valentine's day" | "valentines day" | "valentine's" | "valentines" => return holiday(2, 14, "Valentine's Day"),
        _ => {}
    }
    // ISO date
    if words.len() == 1 {
        let parts: Vec<&str> = words[0].split(['-', '/']).collect();
        if parts.len() == 3 && parts[0].len() == 4 {
            let (y, m, d) = (parts[0].parse().ok()?, parts[1].parse().ok()?, parts[2].parse().ok()?);
            if (1..=12).contains(&m) && d >= 1 && d <= days_in_month(y, m) {
                return Some((Day { year: Some(y), month: m, day: d }, pretty_date(y, m, d)));
            }
        }
        return None;
    }
    let clean: Vec<String> = words
        .iter()
        .map(|w| {
            let w = w.trim_end_matches(',');
            if w.starts_with(|c: char| c.is_ascii_digit()) {
                w.trim_end_matches(|c: char| c.is_ascii_alphabetic()).to_string()
            } else {
                w.to_string()
            }
        })
        .filter(|w| w != "of" && w != "the")
        .collect();
    let (mut month, mut day, mut year) = (None, None, None);
    for w in &clean {
        if let Some(m) = month_number(w) {
            month = Some(m);
        } else if let Ok(n) = w.parse::<i32>() {
            if n > 31 {
                year = Some(n);
            } else {
                day = Some(n as u32);
            }
        } else {
            return None;
        }
    }
    let (m, d) = (month?, day?);
    let check_year = year.unwrap_or(2024);
    if d == 0 || d > days_in_month(check_year, m) {
        return None;
    }
    let label = match year {
        Some(y) => format!("{d} {} {y}", apply_case(MONTHS[m as usize - 1], Case::Title)),
        None => format!("{d} {}", apply_case(MONTHS[m as usize - 1], Case::Title)),
    };
    Some((Day { year, month: m, day: d }, label))
}

fn word_number(w: &str) -> Option<i64> {
    if let Ok(n) = w.parse() {
        return Some(n);
    }
    Some(match w {
        "a" | "an" | "one" => 1,
        "two" => 2,
        "three" => 3,
        "four" => 4,
        "five" => 5,
        "six" => 6,
        "seven" => 7,
        "eight" => 8,
        "nine" => 9,
        "ten" => 10,
        "twelve" => 12,
        "fifteen" => 15,
        "twenty" => 20,
        "thirty" => 30,
        "hundred" => 100,
        _ => return None,
    })
}

fn span_of(w: &str) -> Option<Span> {
    Some(match w {
        "day" | "days" => Span::Days,
        "week" | "weeks" => Span::Weeks,
        "month" | "months" => Span::Months,
        "year" | "years" => Span::Years,
        _ => return None,
    })
}

pub fn parse_date_question(r: &Req) -> Option<DateQ> {
    let w = &r.w;
    let datey = r.any(&["date", "day", "days", "weeks", "months", "years", "until", "till", "since", "ago"]);
    if !datey || r.any(&["file", "files", "photos", "modified", "battery", "backup", "update", "calendar", "remind", "reminder", "event", "find", "show"]) {
        return None;
    }
    // "how many days until/since X"
    for key in ["until", "till", "til", "before", "since"] {
        if let Some(i) = w.iter().position(|x| x == key) {
            if !(r.any_ph(&["how many days", "how long", "days until", "days till", "days since", "days left", "how many weeks"])) {
                continue;
            }
            let rest: Vec<String> = w[i + 1..].iter().filter(|x| !matches!(x.as_str(), "is" | "it" | "it's")).cloned().collect();
            let (day, label) = parse_day(&rest)?;
            return Some(if key == "since" { DateQ::Since(day, label) } else { DateQ::Until(day, label) });
        }
    }
    // "what day (of the week) is X" / "what day was X"
    if r.starts("what day") || r.starts("which day") {
        let i = w.iter().position(|x| x == "is" || x == "was" || x == "will" || x == "falls")?;
        let mut rest: Vec<String> = w[i + 1..].to_vec();
        rest.retain(|x| !matches!(x.as_str(), "be" | "on" | "fall" | "this" | "year" | "in"));
        let (day, label) = parse_day(&rest)?;
        return Some(DateQ::Weekday(day, label));
    }
    // "N days from now", "in 3 weeks", "100 days ago"
    let asks_date = r.any(&["date"]) || r.any_ph(&["what day", "which day"]) || r.w.len() <= 5;
    if asks_date && (r.any(&["now", "today", "ago", "later", "from"]) || r.ph("date in")) {
        for (i, x) in w.iter().enumerate() {
            if let Some(span) = span_of(x) {
                let n = i.checked_sub(1).and_then(|j| word_number(&w[j]))?;
                let back = r.any(&["ago", "before", "earlier", "back"]);
                let forward = r.any_ph(&["from now", "from today", "later", "in"]) || r.any(&["from", "after", "ahead"]);
                if !back && !forward {
                    return None;
                }
                return Some(DateQ::Offset(if back { -n } else { n }, span));
            }
        }
    }
    None
}

// ---------- Tests ----------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::router::normalize;

    fn rt(s: &str) -> Option<Action> {
        route(&normalize(s))
    }

    fn given(name: &str) -> Src {
        Src::Given(vec![name.into()])
    }

    #[test]
    fn clipboard_and_screenshots() {
        assert_eq!(rt("what's on my clipboard"), Some(Action::ClipboardShow));
        assert_eq!(rt("show me what I copied"), Some(Action::ClipboardShow));
        assert_eq!(rt("clear clipboard"), Some(Action::ClipboardClear));
        assert_eq!(rt("empty the clipboard please"), Some(Action::ClipboardClear));
        assert_eq!(rt("take a screenshot"), Some(Action::Screenshot));
        assert_eq!(rt("capture my screen"), Some(Action::Screenshot));
        assert_eq!(rt("screenshot this window"), Some(Action::ScreenshotWindow));
        assert_eq!(rt("take a screen shot of a window"), Some(Action::ScreenshotWindow));
        assert_eq!(rt("record my screen"), Some(Action::RecordScreen(300)));
        assert_eq!(rt("record the screen for 2 minutes"), Some(Action::RecordScreen(120)));
        assert_eq!(rt("start a screen recording for 30 seconds"), Some(Action::RecordScreen(30)));
        assert_eq!(rt("stop recording"), Some(Action::StopMedia));
        assert_eq!(rt("stop reading"), Some(Action::StopMedia));
    }

    #[test]
    fn documents() {
        assert_eq!(rt("how many words in this document"), Some(Action::WordCount(Input::File(Src::Selected))));
        assert_eq!(rt("word count of essay.docx"), Some(Action::WordCount(Input::File(given("essay.docx")))));
        assert_eq!(rt("count words: the quick brown fox"), Some(Action::WordCount(Input::Text("the quick brown fox".into()))));
        assert_eq!(rt("how many pages in this PDF"), Some(Action::PageCount(Src::Selected)));
        assert_eq!(rt("page count of ~/Desktop/book.pdf"), Some(Action::PageCount(given("~/Desktop/book.pdf"))));
        assert_eq!(rt("convert this Word file to PDF"), Some(Action::DocToPdf(Src::Selected)));
        assert_eq!(rt("turn report.docx into a pdf"), Some(Action::DocToPdf(given("report.docx"))));
        assert_eq!(rt("convert this doc to plain text"), Some(Action::DocToText(Src::Selected)));
        assert_eq!(rt("save notes.rtf as plain text"), Some(Action::DocToText(given("notes.rtf"))));
        assert_eq!(rt("define serendipity"), Some(Action::Define("serendipity".into())));
        assert_eq!(rt("what does ubiquitous mean"), Some(Action::Define("ubiquitous".into())));
        assert_eq!(rt("meaning of ephemeral"), Some(Action::Define("ephemeral".into())));
        assert_eq!(rt("read this text to me"), Some(Action::ReadAloud(Input::Clipboard)));
        assert_eq!(rt("read aloud: hello there"), Some(Action::ReadAloud(Input::Text("hello there".into()))));
        assert_eq!(rt("read this pdf out loud"), Some(Action::ReadAloud(Input::File(Src::Selected))));
        assert_eq!(rt("merge these PDFs"), Some(Action::MergePdfs(Src::Selected)));
        assert_eq!(rt("combine a.pdf and b.pdf"), Some(Action::MergePdfs(Src::Given(vec!["a.pdf".into(), "b.pdf".into()]))));
        assert_eq!(rt("copy the text out of this PDF"), Some(Action::PdfText(Src::Selected)));
        assert_eq!(rt("extract text from contract.pdf"), Some(Action::PdfText(given("contract.pdf"))));
        assert_eq!(rt("take pages 3–5 out of this PDF"), Some(Action::SplitPdf(Src::Selected, Some((3, 5)))));
        assert_eq!(rt("extract pages 2 to 4 from book.pdf"), Some(Action::SplitPdf(given("book.pdf"), Some((2, 4)))));
        assert_eq!(rt("save page 7 of this pdf"), Some(Action::SplitPdf(Src::Selected, Some((7, 7)))));
        assert_eq!(rt("split this pdf into pages"), Some(Action::SplitPdf(Src::Selected, None)));
        assert_eq!(rt("make this PDF smaller"), Some(Action::CompressPdf(Src::Selected)));
        assert_eq!(rt("compress scan.pdf"), Some(Action::CompressPdf(given("scan.pdf"))));
        assert_eq!(rt("rotate this PDF"), Some(Action::RotatePdf(Src::Selected, 90)));
        assert_eq!(rt("rotate the pdf left"), Some(Action::RotatePdf(Src::Selected, 270)));
        assert_eq!(rt("get the text from this screenshot"), Some(Action::Ocr(Src::Selected)));
        assert_eq!(rt("copy text from image.png"), Some(Action::Ocr(given("image.png"))));
        assert_eq!(rt("ocr this scan"), Some(Action::Ocr(Src::Selected)));
        assert_eq!(rt("translate this to Spanish"), Some(Action::Translate(None, Some("Spanish".into()))));
        assert_eq!(rt("translate into french: good morning"), Some(Action::Translate(Some("good morning".into()), Some("French".into()))));
        assert_eq!(rt("turn this text into an audio file"), Some(Action::SpeechToFile(Input::Clipboard)));
        assert_eq!(rt("save this document as an audio file"), Some(Action::SpeechToFile(Input::File(Src::Selected))));
        assert_eq!(rt("make this uppercase"), Some(Action::ChangeCase(Case::Upper, None)));
        assert_eq!(rt("make this lowercase: HELLO"), Some(Action::ChangeCase(Case::Lower, Some("HELLO".into()))));
        assert_eq!(rt("change the copied text to title case"), Some(Action::ChangeCase(Case::Title, None)));
        assert_eq!(rt("paste without formatting"), Some(Action::PlainText));
        assert_eq!(rt("remove formatting from my clipboard"), Some(Action::PlainText));
    }

    #[test]
    fn photos_video_audio() {
        assert_eq!(rt("rotate this photo"), Some(Action::RotateImage(Src::Selected, 90)));
        assert_eq!(rt("rotate IMG_1234.HEIC left"), Some(Action::RotateImage(given("IMG_1234.HEIC"), 270)));
        assert_eq!(rt("turn this picture upside down"), Some(Action::RotateImage(Src::Selected, 180)));
        assert_eq!(rt("what size is this photo"), Some(Action::ImageInfo(Src::Selected)));
        assert_eq!(rt("image details for photo.jpg"), Some(Action::ImageInfo(given("photo.jpg"))));
        assert_eq!(rt("make this video smaller"), Some(Action::CompressVideo(Src::Selected)));
        assert_eq!(rt("compress holiday.mov"), Some(Action::CompressVideo(given("holiday.mov"))));
        assert_eq!(rt("convert MOV to MP4"), Some(Action::ConvertVideo(Src::Selected, "mp4".into())));
        assert_eq!(rt("convert clip.mov to mp4"), Some(Action::ConvertVideo(given("clip.mov"), "mp4".into())));
        assert_eq!(rt("how long is this video"), Some(Action::MediaLength(Src::Selected)));
        assert_eq!(rt("how long is song.m4a"), Some(Action::MediaLength(given("song.m4a"))));
        assert_eq!(rt("strip location from these photos"), Some(Action::StripLocation(Src::Selected)));
        assert_eq!(rt("remove the gps from beach.jpg"), Some(Action::StripLocation(given("beach.jpg"))));
        assert_eq!(rt("get the audio from this video"), Some(Action::ExtractAudio(Src::Selected)));
        assert_eq!(rt("extract audio from talk.mp4"), Some(Action::ExtractAudio(given("talk.mp4"))));
        assert_eq!(rt("convert to M4A"), Some(Action::ConvertAudio(Src::Selected, "m4a".into())));
        assert_eq!(rt("convert recording.wav to flac"), Some(Action::ConvertAudio(given("recording.wav"), "flac".into())));
        assert_eq!(rt("convert this song to mp3"), Some(Action::ConvertAudio(Src::Selected, "mp3".into())));
        assert_eq!(rt("play this audio"), Some(Action::PlayAudio(Src::Selected)));
        assert_eq!(rt("play memo.m4a"), Some(Action::PlayAudio(given("memo.m4a"))));
        assert_eq!(rt("record a voice memo"), Some(Action::RecordAudio(300)));
        assert_eq!(rt("record audio for 1 minute"), Some(Action::RecordAudio(60)));
        assert_eq!(rt("thumbnail of this video"), Some(Action::Thumbnail(Src::Selected)));
        assert_eq!(rt("make a thumbnail of trip.mp4"), Some(Action::Thumbnail(given("trip.mp4"))));
        assert_eq!(rt("get photos off my iPhone"), Some(Action::ImportIphone));
        assert_eq!(rt("import pictures from my phone"), Some(Action::ImportIphone));
    }

    #[test]
    fn quick_tools_routing() {
        assert_eq!(rt("what's 15% of 240"), Some(Action::Calculate("15% of 240".into())));
        assert_eq!(rt("calculate (2+3)*4"), Some(Action::Calculate("(2+3)*4".into())));
        assert_eq!(rt("12 times 7"), Some(Action::Calculate("12 times 7".into())));
        assert_eq!(rt("5 miles in km"), Some(Action::ConvertUnits(5.0, "mi".into(), "km".into())));
        assert_eq!(rt("convert 70 F to celsius"), Some(Action::ConvertUnits(70.0, "f".into(), "c".into())));
        assert_eq!(rt("how many cups in 2 liters"), Some(Action::ConvertUnits(2.0, "l".into(), "cup".into())));
        assert_eq!(rt("what time is it in Tokyo"), Some(Action::TimeIn("Tokyo".into(), "Asia/Tokyo".into())));
        assert_eq!(rt("time in san francisco"), Some(Action::TimeIn("San Francisco".into(), "America/Los_Angeles".into())));
        assert_eq!(rt("what date is 90 days from now"), Some(Action::DateMath(DateQ::Offset(90, Span::Days))));
        assert_eq!(rt("what was the date 2 weeks ago"), Some(Action::DateMath(DateQ::Offset(-2, Span::Weeks))));
        assert!(matches!(rt("how many days until christmas"), Some(Action::DateMath(DateQ::Until(Day { month: 12, day: 25, .. }, _)))));
        assert!(matches!(rt("what day of the week is 2027-03-01"), Some(Action::DateMath(DateQ::Weekday(..)))));
        assert_eq!(rt("show this month's calendar"), Some(Action::MonthCalendar(None, None)));
        assert_eq!(rt("show the calendar for march 2027"), Some(Action::MonthCalendar(Some(3), Some(2027))));
        assert_eq!(rt("make me a strong password"), Some(Action::Password(20, true)));
        assert_eq!(rt("generate a 32 character password without symbols"), Some(Action::Password(32, false)));
        assert_eq!(rt("make a QR code for https://example.com/a"), Some(Action::QrCode("https://example.com/a".into())));
        assert_eq!(rt("create a qr code: hello world"), Some(Action::QrCode("hello world".into())));
        assert_eq!(rt("100 dollars in rupees"), Some(Action::Currency(100.0, "USD".into(), "INR".into())));
        assert_eq!(rt("convert €50 to dollars"), Some(Action::Currency(50.0, "EUR".into(), "USD".into())));
        assert_eq!(rt("5 pounds in kg"), Some(Action::ConvertUnits(5.0, "lb".into(), "kg".into())));
    }

    #[test]
    fn leaves_other_requests_alone() {
        for s in [
            "increase sound", "volume to 30%", "mute", "brightness to 50%", "turn wifi off", "is wifi on",
            "turn on low power mode", "find pdf files in this folder", "find the 5 largest videos in downloads",
            "find photos from this week on my desktop", "find screenshots", "show me files in this folder",
            "open downloads", "what is my ip", "what's my public ip", "empty trash", "open safari", "open preview",
            "help", "undo", "what did you change", "git status", "what does this command do: rm -rf build",
            "what does this error mean: EACCES", "turn on dark mode", "why is my mac slow", "forget this wifi network",
            "show my wifi password", "play music", "pause the music", "what's on my calendar today", "add an event tomorrow",
            "change my password", "where do screenshots go", "change the screenshot location", "allow screen recording for zoom",
            "set volume 50", "what is 2024", "what time is it", "share wifi with a qr code", "show hidden files",
            "convert", "how much storage do I have", "what's using my microphone",
        ] {
            assert_eq!(rt(s), None, "{s:?} should not be claimed by media");
        }
    }

    #[test]
    fn through_the_main_router() {
        use crate::actions::{router, Routed};
        let act = |s: &str| match router::route(s) {
            Some(Routed::Act(a)) => a,
            other => panic!("{s:?} routed to {other:?}"),
        };
        assert_eq!(act("take a screenshot"), Act::Media(Action::Screenshot));
        assert_eq!(act("get the text from this screenshot"), Act::Media(Action::Ocr(Src::Selected)));
        assert_eq!(act("what's 15% of 240"), Act::Media(Action::Calculate("15% of 240".into())));
        assert_eq!(act("get the audio from this video"), Act::Media(Action::ExtractAudio(Src::Selected)));
        assert!(matches!(act("find pdf files in this folder"), Act::FindFiles(_)));
        // Storage's screenshot finder knows the custom screenshot folder.
        assert!(matches!(act("find screenshots"), Act::Storage(_)));
        assert!(matches!(act("mute sound"), Act::Mute(true)));
        assert!(matches!(act("what does this error mean: EACCES"), Act::Shell(_)));
        match router::route("how do I take a screenshot") {
            Some(Routed::Reply(text)) => assert!(text.contains("take a screenshot")),
            other => panic!("{other:?}"),
        }
        assert!(matches!(router::route("don't clear my clipboard"), Some(Routed::Reply(_))));
    }

    #[test]
    fn calculator() {
        assert_eq!(calc("15% of 240").unwrap(), 36.0);
        assert_eq!(calc("(2+3)*4").unwrap(), 20.0);
        assert_eq!(calc("2^10").unwrap(), 1024.0);
        assert_eq!(calc("12 times 7").unwrap(), 84.0);
        assert_eq!(calc("square root of 81").unwrap(), 9.0);
        assert_eq!(calc("200 + 10%").unwrap(), 220.0);
        assert_eq!(calc("1,000 / 8").unwrap(), 125.0);
        assert_eq!(calc("-3 + 5").unwrap(), 2.0);
        assert_eq!(calc("10 divided by 4").unwrap(), 2.5);
        assert!(calc("5 / 0").is_err());
        assert!(calc("hello + 2").is_err());
        assert_eq!(math_expression("what is 2024"), None);
        assert_eq!(math_expression("volume to 30%"), None);
        assert_eq!(num(2.5), "2.5");
        assert_eq!(num(1.0 / 3.0), "0.333333");
        assert_eq!(money(1234567.891), "1,234,567.89");
    }

    #[test]
    fn units() {
        let c = |n, a: &str, b: &str| convert_units(n, unit(a).unwrap(), unit(b).unwrap()).unwrap();
        assert!((c(5.0, "miles", "km") - 8.04672).abs() < 1e-9);
        assert!((c(100.0, "c", "f") - 212.0).abs() < 1e-9);
        assert!((c(32.0, "fahrenheit", "celsius")).abs() < 1e-9);
        assert!((c(0.0, "c", "kelvin") - 273.15).abs() < 1e-9);
        assert!((c(1.0, "gb", "mb") - 1000.0).abs() < 1e-9);
        assert!((c(1.0, "acre", "sq ft") - 43560.0).abs() < 1e-6);
        assert!(convert_units(1.0, unit("kg").unwrap(), unit("km").unwrap()).is_none());
        assert_eq!(parse_conversion("5km to miles"), Some((5.0, "km".into(), "miles".into())));
        assert_eq!(parse_conversion("what is 30°C in fahrenheit"), Some((30.0, "c".into(), "fahrenheit".into())));
        assert_eq!(parse_conversion("$20 in euros"), Some((20.0, "usd".into(), "euros".into())));
        assert_eq!(parse_conversion("10 square feet in square meters"), Some((10.0, "square feet".into(), "square meters".into())));
        assert_eq!(parse_conversion("turn wifi off"), None);
    }

    #[test]
    fn time_zones() {
        assert_eq!(time_zone("tokyo").as_deref(), Some("Asia/Tokyo"));
        assert_eq!(time_zone("London").as_deref(), Some("Europe/London"));
        assert_eq!(time_zone("bangalore").as_deref(), Some("Asia/Kolkata"));
        assert_eq!(time_zone("new york").as_deref(), Some("America/New_York"));
        assert_eq!(time_zone("narnia"), None);
    }

    #[test]
    fn dates() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(days_from_civil(2024, 2, 29)), (2024, 2, 29));
        assert_eq!(pretty_date(2026, 11, 30), "Monday, 30 November 2026");
        let today = (2026, 11, 30);
        assert_eq!(date_answer(&DateQ::Offset(90, Span::Days), today), "90 days from today is Sunday, 28 February 2027.");
        assert_eq!(date_answer(&DateQ::Offset(-1, Span::Weeks), today), "1 week before today is Monday, 23 November 2026.");
        assert!(date_answer(&DateQ::Offset(3, Span::Months), (2026, 11, 30)).contains("28 February 2027"));
        assert!(date_answer(&DateQ::Until(Day { year: None, month: 12, day: 25 }, "Christmas".into()), today).starts_with("25 days until Christmas"));
        assert!(date_answer(&DateQ::Until(Day { year: None, month: 1, day: 1 }, "New Year's Day".into()), today).contains("2027"));
        assert!(date_answer(&DateQ::Since(Day { year: Some(2026), month: 1, day: 1 }, "1 January 2026".into()), today).starts_with("333 days since"));
        assert_eq!(date_answer(&DateQ::Weekday(Day { year: Some(2027), month: 3, day: 1 }, "1 March 2027".into()), today), "1 March 2027 is a Monday (1 March 2027).");
    }

    #[test]
    fn passwords() {
        for (len, sym) in [(8, true), (20, true), (64, false)] {
            let p = password(len, sym).unwrap();
            assert_eq!(p.chars().count(), len);
            assert!(p.chars().any(|c| c.is_ascii_digit()) && p.chars().any(|c| c.is_ascii_uppercase()) && p.chars().any(|c| c.is_ascii_lowercase()));
            assert_eq!(p.chars().any(|c| !c.is_ascii_alphanumeric()), sym);
        }
        assert_ne!(password(20, true).unwrap(), password(20, true).unwrap());
    }

    #[test]
    fn helpers() {
        assert_eq!(file_refs("convert \"My Report.docx\" to pdf"), vec!["My Report.docx"]);
        assert_eq!(file_refs("rotate /Users/a/My\\ Photo.jpg left"), vec!["/Users/a/My Photo.jpg"]);
        assert_eq!(file_refs("convert ~/Documents/Annual Report.docx to pdf"), vec!["~/Documents/Annual Report.docx"]);
        assert_eq!(file_refs("rotate /tmp/Quarterly Review.pdf 180 degrees"), vec!["/tmp/Quarterly Review.pdf"]);
        assert_eq!(file_refs("merge /tmp/a.pdf and /tmp/Final Report.pdf"), vec!["/tmp/a.pdf", "/tmp/Final Report.pdf"]);
        assert_eq!(file_refs("convert /tmp/report to pdf"), vec!["/tmp/report"]);
        assert_eq!(file_refs("merge /tmp/report and notes.pdf"), vec!["/tmp/report", "notes.pdf"]);
        assert_eq!(file_refs("merge a.pdf, b.pdf."), vec!["a.pdf", "b.pdf"]);
        assert!(file_refs("make a qr code for https://example.com/x.html").is_empty());
        assert!(file_refs("what's 2.5 times 3").is_empty());
        let taken = [PathBuf::from("/x/report (PDF).pdf"), PathBuf::from("/x/report (PDF) 2.pdf")];
        assert_eq!(unique_name(Path::new("/x"), "report", " (PDF)", "pdf", |p| taken.contains(&p.to_path_buf())), PathBuf::from("/x/report (PDF) 3.pdf"));
        assert_eq!(unique_name(Path::new("/x"), "a", "", "txt", |_| false), PathBuf::from("/x/a.txt"));
        assert_eq!(jxa_message("execution error: Error: Error: This PDF has only 4 pages. (-2700)"), "This PDF has only 4 pages.");
        assert_eq!(apply_case("hello wORLD-wide", Case::Title), "Hello World-Wide");
        assert_eq!(apply_case("HELLO. how ARE you?", Case::Sentence), "Hello. How are you?");
        assert_eq!(count_text("Hello world.\n\nSecond para - here"), (5, 30, 2));
        assert_eq!(parse_mdimport_duration("    kMDItemDurationSeconds = \"5.005\";"), Some(5.005));
        assert_eq!(clock(125.0), "2:05 (2 min 5 s)");
        assert_eq!(sips_fields("/x/a.jpg\n  pixelWidth: 10\n  format: jpeg"), vec![("pixelWidth".into(), "10".into()), ("format".into(), "jpeg".into())]);
        assert_eq!(audio_format("wav"), Some(("WAVE", "LEI16", "wav")));
        assert_eq!(audio_format("mp3"), None);
        assert!(say_it(&Action::ClipboardClear).is_some());
    }
}

