//! Awan To-Do lists kept as Markdown in `.awantodo` at the workspace root. The format is the one written by the
//! web app (`apps/web/src/js/todo_store.js`):
//!
//! ```text
//! .awantodo/<slug>-<id>.md     a list:  front matter `type: list`, `name`, `color`, `group`, `position`
//! .awantodo/g-<slug>-<id>.md   a group: front matter `type: group`, `name`, `position`, `collapsed`
//!
//! - [ ] Buy milk [priority:: high] [due:: 2026-12-24] [important:: true]
//! - [x] Pay the bill [done:: 2026-12-20 09:15]
//!   Task notes are the lines indented by two spaces under a task.
//! ```
//!
//! Changes are small textual edits (one line inserted or changed), so everything else in a file, including front matter
//! keys and inline fields this server does not know, is kept exactly as it was.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde_json::{json, Value};

const DIR: &str = ".awantodo";
const DEFAULT_COLOR: &str = "#3b93f8";
const MAX_FILE_BYTES: u64 = 2_000_000;
const MAX_TITLE: usize = 400;
const MAX_NAME: usize = 120;
const PRIORITIES: [&str; 4] = ["none", "low", "medium", "high"];
const FILTERS: [&str; 5] = ["all", "open", "done", "today", "important"];

fn regex_in(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("valid regex"))
}
fn task_line_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    regex_in(&RE, r"^- \[([ xX])\] ?(.*)$")
}
fn field_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    regex_in(&RE, r"\[([A-Za-z_]+):: ?([^\]]*)\]")
}
fn done_field_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    regex_in(&RE, r"(?i)[ \t]*\[done:: ?[^\]]*\]")
}
fn stamp_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    regex_in(&RE, r"^\d{4}-\d{2}-\d{2}( \d{2}:\d{2})?$")
}
fn color_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    regex_in(&RE, r"^#[0-9a-fA-F]{6}$")
}
fn front_pair_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    regex_in(&RE, r"^([A-Za-z_][\w-]*):[ \t]*(.*)$")
}

/* ---------- time (no time zone database: UTC plus an optional offset) ---------- */

fn utc_offset_secs() -> i64 {
    std::env::var("AWAN_NOTES_UTC_OFFSET_MINUTES")
        .ok()
        .and_then(|value| value.trim().parse::<i64>().ok())
        .filter(|minutes| minutes.abs() <= 14 * 60)
        .map(|minutes| minutes * 60)
        .unwrap_or(0)
}

// Days since 1970-01-01 to a calendar date (proleptic Gregorian).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }) / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

fn now_parts() -> (i64, u32, u32, u32, u32) {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
        + utc_offset_secs();
    let (year, month, day) = civil_from_days(secs.div_euclid(86_400));
    let rem = secs.rem_euclid(86_400);
    (year, month, day, (rem / 3_600) as u32, ((rem % 3_600) / 60) as u32)
}

fn today_key() -> String {
    let (year, month, day, _, _) = now_parts();
    format!("{year:04}-{month:02}-{day:02}")
}

fn now_stamp() -> String {
    let (year, month, day, hour, minute) = now_parts();
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}")
}

// `YYYY-MM-DD` or `YYYY-MM-DD HH:MM`, with sane ranges.
fn check_stamp(value: &str, what: &str) -> Result<(), String> {
    let bad = || format!("{what} must look like 2026-12-24 or 2026-12-24 18:30, got '{value}'.");
    if !stamp_re().is_match(value) {
        return Err(bad());
    }
    let month: u32 = value[5..7].parse().map_err(|_| bad())?;
    let day: u32 = value[8..10].parse().map_err(|_| bad())?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return Err(bad());
    }
    if value.len() > 10 {
        let hour: u32 = value[11..13].parse().map_err(|_| bad())?;
        let minute: u32 = value[14..16].parse().map_err(|_| bad())?;
        if hour > 23 || minute > 59 {
            return Err(bad());
        }
    }
    Ok(())
}

/* ---------- front matter ---------- */

fn unquote(raw: &str) -> String {
    let value = raw.trim();
    if value.starts_with('"') {
        if let Ok(parsed) = serde_json::from_str::<String>(value) {
            return parsed;
        }
    }
    if value.len() > 1 && value.starts_with('\'') && value.ends_with('\'') {
        return value[1..value.len() - 1].replace("''", "'");
    }
    value.to_string()
}

// Same rule as the web app: plain text when it is safe in YAML, otherwise a JSON string.
fn quote(value: &str) -> String {
    let mut chars = value.chars();
    let safe = match chars.next() {
        Some(first) if first.is_alphanumeric() => chars.all(|c| c.is_alphanumeric() || " _.,()/+-".contains(c)),
        _ => false,
    };
    let reserved = matches!(
        value.to_lowercase().as_str(),
        "true" | "false" | "null" | "yes" | "no" | "on" | "off"
    );
    if safe && !value.ends_with(char::is_whitespace) && !reserved {
        value.to_string()
    } else {
        serde_json::to_string(value).unwrap_or_else(|_| format!("\"{value}\""))
    }
}

// Returns the front matter pairs and the index of the first body line.
fn split_front(lines: &[&str]) -> (Vec<(String, String)>, usize) {
    if lines.first().copied() != Some("---") {
        return (Vec::new(), 0);
    }
    let Some(close) = (2..lines.len()).find(|&i| lines[i].trim_end_matches([' ', '\t']) == "---") else {
        return (Vec::new(), 0);
    };
    let mut pairs = Vec::new();
    for line in &lines[1..close] {
        if let Some(cap) = front_pair_re().captures(line) {
            pairs.push((cap[1].to_string(), unquote(&cap[2])));
        }
    }
    (pairs, close + 1)
}

/* ---------- entries (lists and groups) ---------- */

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    List,
    Group,
}

struct Entry {
    id: String,
    path: PathBuf,
    text: String,
    kind: Kind,
    name: String,
    color: String,
    group: String,
    position: f64,
    collapsed: bool,
}

// `Ok(None)` when the folder does not exist yet (nothing is created until the first change).
fn todo_dir(root: &Path) -> Result<Option<PathBuf>, String> {
    let dir = root.join(DIR);
    match fs::symlink_metadata(&dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err("The .awantodo folder is a symlink, which is not allowed.".to_string());
            }
            if !meta.is_dir() {
                return Err(".awantodo exists but is not a folder.".to_string());
            }
            Ok(Some(dir))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("Cannot access .awantodo: {e}")),
    }
}

fn read_entries(root: &Path) -> Result<Vec<Entry>, String> {
    let Some(dir) = todo_dir(root)? else {
        return Ok(Vec::new());
    };
    let reader = fs::read_dir(&dir).map_err(|e| format!("Cannot read .awantodo: {e}"))?;
    let mut entries = Vec::new();
    for item in reader.flatten() {
        let file_name = item.file_name().to_string_lossy().to_string();
        if !file_name.to_lowercase().ends_with(".md") {
            continue;
        }
        let Ok(file_type) = item.file_type() else { continue };
        if !file_type.is_file() {
            continue; // folders and symlinks are ignored
        }
        if item.metadata().map(|m| m.len()).unwrap_or(0) > MAX_FILE_BYTES {
            continue;
        }
        let Ok(text) = fs::read_to_string(item.path()) else { continue };
        let Some(id) = file_name.get(..file_name.len().saturating_sub(3)) else { continue };
        let normalized = text.replace("\r\n", "\n");
        let lines: Vec<&str> = normalized.split('\n').collect();
        let (pairs, _) = split_front(&lines);
        let value = |key: &str| pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
        let kind = if value("type").as_deref() == Some("group") { Kind::Group } else { Kind::List };
        let color = value("color").filter(|c| color_re().is_match(c)).unwrap_or_else(|| DEFAULT_COLOR.to_string());
        entries.push(Entry {
            id: id.to_string(),
            path: item.path(),
            kind,
            name: value("name").filter(|n| !n.is_empty()).unwrap_or_else(|| id.to_string()),
            color,
            group: value("group").unwrap_or_default(),
            position: value("position").and_then(|p| p.trim().parse::<f64>().ok()).filter(|p| p.is_finite()).unwrap_or(0.0),
            collapsed: value("collapsed").map(|c| c.eq_ignore_ascii_case("true")).unwrap_or(false),
            text,
        });
    }
    entries.sort_by(|a, b| {
        a.position
            .partial_cmp(&b.position)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(entries)
}

// A list is found by its id, then by its exact name, then by a name that contains the text (case-insensitive).
fn find_list<'a>(entries: &'a [Entry], key: &str) -> Result<&'a Entry, String> {
    let key = key.trim();
    let lists: Vec<&Entry> = entries.iter().filter(|e| e.kind == Kind::List).collect();
    if let Some(found) = lists.iter().copied().find(|e| e.id == key) {
        return Ok(found);
    }
    let lower = key.to_lowercase();
    let exact: Vec<&Entry> = lists.iter().copied().filter(|e| e.name.to_lowercase() == lower).collect();
    let pool: Vec<&Entry> = if exact.is_empty() {
        lists.iter().copied().filter(|e| e.name.to_lowercase().contains(&lower)).collect()
    } else {
        exact
    };
    match pool.len() {
        1 => Ok(pool[0]),
        0 => Err(format!("No To-Do list matches '{key}'. Use todo_list_lists to see the lists.")),
        _ => Err(format!(
            "'{key}' matches several lists: {}. Use the exact id.",
            pool.iter().map(|e| format!("{} (id {})", e.name, e.id)).collect::<Vec<_>>().join(", ")
        )),
    }
}

/* ---------- tasks ---------- */

struct Task {
    line: usize,
    done: bool,
    title: String,
    done_at: String,
    important: bool,
    priority: String,
    due: String,
    notes: String,
}

fn task_from_line(line: usize, done: bool, rest: &str) -> Task {
    let mut task = Task {
        line,
        done,
        title: String::new(),
        done_at: String::new(),
        important: false,
        priority: "none".to_string(),
        due: String::new(),
        notes: String::new(),
    };
    for cap in field_re().captures_iter(rest) {
        let key = cap[1].to_lowercase();
        let value = cap[2].trim();
        match key.as_str() {
            "priority" if PRIORITIES.contains(&value.to_lowercase().as_str()) => task.priority = value.to_lowercase(),
            "important" if value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("false") => {
                task.important = value.eq_ignore_ascii_case("true")
            }
            "due" if stamp_re().is_match(value) => task.due = value.to_string(),
            "done" if stamp_re().is_match(value) => task.done_at = value.to_string(),
            _ => {}
        }
    }
    let without_fields = field_re().replace_all(rest, "");
    let title = without_fields.split_whitespace().collect::<Vec<_>>().join(" ");
    task.title = if title.is_empty() { "-".to_string() } else { title };
    task
}

// `norm` is the file text with LF line endings.
fn parse_tasks(norm: &str) -> Vec<Task> {
    let lines: Vec<&str> = norm.split('\n').collect();
    let (_, body_start) = split_front(&lines);
    let mut tasks: Vec<Task> = Vec::new();
    let mut note_lines: Vec<Vec<&str>> = Vec::new();
    for (index, line) in lines.iter().enumerate().skip(body_start) {
        if let Some(cap) = task_line_re().captures(line) {
            tasks.push(task_from_line(index, &cap[1] != " ", &cap[2]));
            note_lines.push(Vec::new());
        } else if let Some(current) = note_lines.last_mut() {
            current.push(*line);
        }
    }
    for (task, raw) in tasks.iter_mut().zip(note_lines.iter_mut()) {
        while raw.last().map_or(false, |l| l.trim().is_empty()) {
            raw.pop();
        }
        task.notes = raw
            .iter()
            .map(|l| {
                let line: &str = l;
                line.strip_prefix("  ")
                    .or_else(|| line.strip_prefix('\t'))
                    .unwrap_or(line)
                    .to_string()
            })
            .collect::<Vec<_>>()
            .join("\n");
    }
    tasks
}

fn opt(value: &str) -> Value {
    if value.is_empty() {
        Value::Null
    } else {
        json!(value)
    }
}

fn task_json(number: usize, task: &Task) -> Value {
    json!({
        "index": number,
        "title": task.title,
        "done": task.done,
        "done_at": opt(&task.done_at),
        "important": task.important,
        "priority": task.priority,
        "due": opt(&task.due),
        "notes": opt(&task.notes)
    })
}

fn matches_filter(task: &Task, filter: &str, today: &str) -> bool {
    match filter {
        "open" => !task.done,
        "done" => task.done,
        "important" => task.important && !task.done,
        "today" => !task.done && task.due.get(..10).map_or(false, |due| due <= today),
        _ => true,
    }
}

// Finds one task by its number (1-based, as todo_get_tasks shows it) or by its title.
fn pick_task(tasks: &[Task], index: Option<usize>, title: Option<&str>) -> Result<usize, String> {
    if let Some(number) = index {
        return if number >= 1 && number <= tasks.len() {
            Ok(number - 1)
        } else {
            Err(format!("There is no task number {number}; the list has {} tasks.", tasks.len()))
        };
    }
    let Some(wanted) = title.map(str::trim).filter(|t| !t.is_empty()) else {
        return Err("Give 'index' (1-based, from todo_get_tasks) or 'title' to choose the task.".to_string());
    };
    let lower = wanted.to_lowercase();
    let exact: Vec<usize> = (0..tasks.len()).filter(|&i| tasks[i].title.to_lowercase() == lower).collect();
    let pool: Vec<usize> = if exact.is_empty() {
        (0..tasks.len()).filter(|&i| tasks[i].title.to_lowercase().contains(&lower)).collect()
    } else {
        exact
    };
    match pool.len() {
        1 => Ok(pool[0]),
        0 => Err(format!("No task matches '{wanted}'. Use todo_get_tasks to see the tasks.")),
        _ => Err(format!(
            "'{wanted}' matches several tasks: {}. Use 'index' to choose one.",
            pool.iter().map(|&i| format!("{}. {}", i + 1, tasks[i].title)).collect::<Vec<_>>().join("; ")
        )),
    }
}

fn clean_title(raw: &str) -> Result<String, String> {
    // A title never carries inline fields: they would be read back as task details.
    let without_fields = field_re().replace_all(raw, "");
    let title = without_fields.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() {
        return Err("The task title cannot be empty.".to_string());
    }
    Ok(title.chars().take(MAX_TITLE).collect())
}

fn build_task_lines(title: &str, priority: &str, due: &str, important: bool, notes: Option<&str>) -> Vec<String> {
    let mut fields: Vec<String> = Vec::new();
    if priority != "none" {
        fields.push(format!("[priority:: {priority}]"));
    }
    if !due.is_empty() {
        fields.push(format!("[due:: {due}]"));
    }
    if important {
        fields.push("[important:: true]".to_string());
    }
    let mut first = format!("- [ ] {title}");
    if !fields.is_empty() {
        first.push(' ');
        first.push_str(&fields.join(" "));
    }
    let mut lines = vec![first];
    if let Some(text) = notes {
        let text = text.replace("\r\n", "\n");
        let text = text.trim_end().trim_start_matches('\n');
        if !text.is_empty() {
            for part in text.split('\n') {
                let part = part.trim_end();
                lines.push(if part.is_empty() { String::new() } else { format!("  {part}") });
            }
        }
    }
    lines
}

/* ---------- writing files ---------- */

fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    let temp = path.with_extension("md.tmp");
    fs::write(&temp, text).map_err(|e| format!("Failed to write '{}': {e}", path.display()))?;
    fs::rename(&temp, path).map_err(|e| {
        let _ = fs::remove_file(&temp);
        format!("Failed to replace '{}': {e}", path.display())
    })
}

// Reads the file fresh, lets `change` produce the new text (LF endings; `None` means no change), keeps CRLF files as CRLF.
fn edit_file<F>(path: &Path, change: F) -> Result<bool, String>
where
    F: FnOnce(&str) -> Result<Option<String>, String>,
{
    let original = fs::read_to_string(path).map_err(|e| format!("Failed to read '{}': {e}", path.display()))?;
    let crlf = original.contains("\r\n");
    let normalized = original.replace("\r\n", "\n");
    let Some(mut next) = change(&normalized)? else {
        return Ok(false);
    };
    if crlf {
        next = next.replace('\n', "\r\n");
    }
    write_atomic(path, &next)?;
    Ok(true)
}

/* ---------- ids ---------- */

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn random_suffix() -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(1);
    let mut x = nanos
        ^ (u64::from(std::process::id()) << 32)
        ^ COUNTER.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    if x == 0 {
        x = 0x2545_F491_4F6C_DD1D;
    }
    let mut out = String::new();
    for _ in 0..4 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        out.push(DIGITS[(x % 36) as usize] as char);
    }
    out
}

fn slug(text: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in text.chars().flat_map(char::to_lowercase) {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    let cut: String = out.trim_matches('-').chars().take(28).collect();
    let cut = cut.trim_matches('-').to_string();
    if cut.is_empty() {
        "item".to_string()
    } else {
        cut
    }
}

/* ---------- tools ---------- */

pub fn list_lists(root: &Path) -> Result<Value, String> {
    let entries = read_entries(root)?;
    let mut groups: Vec<Value> = Vec::new();
    let mut lists: Vec<Value> = Vec::new();
    for entry in &entries {
        match entry.kind {
            Kind::Group => groups.push(json!({
                "id": entry.id,
                "name": entry.name,
                "position": entry.position,
                "collapsed": entry.collapsed
            })),
            Kind::List => {
                let tasks = parse_tasks(&entry.text.replace("\r\n", "\n"));
                let done = tasks.iter().filter(|t| t.done).count();
                lists.push(json!({
                    "id": entry.id,
                    "name": entry.name,
                    "color": entry.color,
                    "group": opt(&entry.group),
                    "position": entry.position,
                    "open_tasks": tasks.len() - done,
                    "done_tasks": done
                }));
            }
        }
    }
    Ok(json!({ "lists": lists, "groups": groups }))
}

pub fn get_tasks(root: &Path, list_key: &str, filter: &str, today: Option<&str>) -> Result<Value, String> {
    if !FILTERS.contains(&filter) {
        return Err(format!("Unknown filter '{filter}'. Use one of: {}.", FILTERS.join(", ")));
    }
    let today = match today.map(str::trim).filter(|t| !t.is_empty()) {
        Some(value) => {
            if value.len() != 10 {
                return Err(format!("'today' must look like 2026-12-24, got '{value}'."));
            }
            check_stamp(value, "'today'")?;
            value.to_string()
        }
        None => today_key(),
    };
    let entries = read_entries(root)?;
    let list = find_list(&entries, list_key)?;
    let tasks = parse_tasks(&list.text.replace("\r\n", "\n"));
    let shown: Vec<Value> = tasks
        .iter()
        .enumerate()
        .filter(|(_, task)| matches_filter(task, filter, &today))
        .map(|(index, task)| task_json(index + 1, task))
        .collect();
    Ok(json!({
        "list": { "id": list.id, "name": list.name },
        "filter": filter,
        "today": today,
        "total_tasks": tasks.len(),
        "count": shown.len(),
        "tasks": shown
    }))
}

pub fn add_task(
    root: &Path,
    list_key: &str,
    title: &str,
    priority: Option<&str>,
    due: Option<&str>,
    important: bool,
    notes: Option<&str>,
) -> Result<Value, String> {
    let title = clean_title(title)?;
    let priority = match priority.map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty()) {
        None => "none".to_string(),
        Some(p) if PRIORITIES.contains(&p.as_str()) => p,
        Some(p) => return Err(format!("Unknown priority '{p}'. Use none, low, medium or high.")),
    };
    let due = match due.map(str::trim).filter(|d| !d.is_empty()) {
        None => String::new(),
        Some(d) => {
            check_stamp(d, "'due'")?;
            d.to_string()
        }
    };
    let entries = read_entries(root)?;
    let list = find_list(&entries, list_key)?;
    let task_lines = build_task_lines(&title, &priority, &due, important, notes);

    edit_file(&list.path, |norm| {
        let lines: Vec<&str> = norm.split('\n').collect();
        let (_, body_start) = split_front(&lines);
        let first_task = lines
            .iter()
            .enumerate()
            .skip(body_start)
            .find(|(_, line)| task_line_re().is_match(line))
            .map(|(index, _)| index);
        let mut out: Vec<String> = lines.iter().map(|line| line.to_string()).collect();
        match first_task {
            // A new task goes first, like the app does by default; every other line stays as it is.
            Some(at) => {
                for (offset, line) in task_lines.iter().enumerate() {
                    out.insert(at + offset, line.clone());
                }
            }
            None => {
                while out.last().map_or(false, |line| line.is_empty()) {
                    out.pop();
                }
                if !out.is_empty() {
                    out.push(String::new());
                }
                out.extend(task_lines.iter().cloned());
                out.push(String::new());
            }
        }
        Ok(Some(out.join("\n")))
    })?;

    Ok(json!({
        "list": { "id": list.id, "name": list.name },
        "added": title,
        "priority": priority,
        "due": opt(&due),
        "important": important,
        "placed": "first"
    }))
}

pub fn set_done(
    root: &Path,
    list_key: &str,
    index: Option<usize>,
    title: Option<&str>,
    done: bool,
    done_at: Option<&str>,
) -> Result<Value, String> {
    let stamp = match done_at.map(str::trim).filter(|s| !s.is_empty()) {
        Some(value) => {
            check_stamp(value, "'done_at'")?;
            value.to_string()
        }
        None => now_stamp(),
    };
    let entries = read_entries(root)?;
    let list = find_list(&entries, list_key)?;
    let mut summary = Value::Null;

    edit_file(&list.path, |norm| {
        let tasks = parse_tasks(norm);
        let position = pick_task(&tasks, index, title)?;
        let task = &tasks[position];
        if task.done == done {
            summary = json!({
                "list": { "id": list.id, "name": list.name },
                "index": position + 1,
                "title": task.title,
                "done": done,
                "changed": false
            });
            return Ok(None);
        }
        let mut lines: Vec<String> = norm.split('\n').map(str::to_string).collect();
        let rest = {
            let cap = task_line_re()
                .captures(&lines[task.line])
                .ok_or_else(|| "The task line changed while editing; try again.".to_string())?;
            let cleaned = done_field_re().replace_all(&cap[2], "").trim_end().to_string();
            cleaned
        };
        lines[task.line] = if done {
            format!("- [x] {rest} [done:: {stamp}]")
        } else {
            format!("- [ ] {rest}")
        };
        summary = json!({
            "list": { "id": list.id, "name": list.name },
            "index": position + 1,
            "title": task.title,
            "done": done,
            "done_at": if done { json!(stamp) } else { Value::Null },
            "changed": true
        });
        Ok(Some(lines.join("\n")))
    })?;

    Ok(summary)
}

pub fn create_list(root: &Path, name: &str, color: Option<&str>, group: Option<&str>) -> Result<Value, String> {
    let name: String = name.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_NAME).collect();
    if name.is_empty() {
        return Err("The list name cannot be empty.".to_string());
    }
    let color = match color.map(str::trim).filter(|c| !c.is_empty()) {
        None => DEFAULT_COLOR.to_string(),
        Some(c) if color_re().is_match(c) => c.to_lowercase(),
        Some(c) => return Err(format!("The color must look like #3b93f8, got '{c}'.")),
    };
    let entries = read_entries(root)?;
    if let Some(existing) = entries
        .iter()
        .find(|e| e.kind == Kind::List && e.name.to_lowercase() == name.to_lowercase())
    {
        return Err(format!(
            "A list named '{}' already exists (id {}). Use it, or choose another name.",
            existing.name, existing.id
        ));
    }
    let group_id = match group.map(str::trim).filter(|g| !g.is_empty()) {
        None => String::new(),
        Some(key) => {
            let lower = key.to_lowercase();
            entries
                .iter()
                .find(|e| e.kind == Kind::Group && (e.id == key || e.name.to_lowercase() == lower))
                .map(|e| e.id.clone())
                .ok_or_else(|| format!("No group matches '{key}'. Groups are not created by this server."))?
        }
    };
    let position = entries
        .iter()
        .filter(|e| e.kind == Kind::List && e.group == group_id)
        .fold(0.0_f64, |max, e| max.max(e.position))
        + 1.0;

    let id = loop {
        let candidate = format!("{}-{}", slug(&name), random_suffix());
        if !entries.iter().any(|e| e.id == candidate) {
            break candidate;
        }
    };

    let mut text = String::from("---\ntype: list\n");
    text.push_str(&format!("name: {}\n", quote(&name)));
    text.push_str(&format!("color: {}\n", quote(&color)));
    if !group_id.is_empty() {
        text.push_str(&format!("group: {}\n", quote(&group_id)));
    }
    text.push_str(&format!("position: {position}\n---\n\n"));

    let dir = root.join(DIR);
    if todo_dir(root)?.is_none() {
        fs::create_dir_all(&dir).map_err(|e| format!("Failed to create .awantodo: {e}"))?;
    }
    let path = dir.join(format!("{id}.md"));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| format!("Failed to create the list file: {e}"))?;
    file.write_all(text.as_bytes())
        .map_err(|e| format!("Failed to write the list file: {e}"))?;

    Ok(json!({
        "id": id,
        "name": name,
        "color": color,
        "group": opt(&group_id),
        "position": position
    }))
}

// Finds the exclusive end line of a task block (task line plus any indented note lines under it).
fn task_block_end(lines: &[String], tasks: &[Task], position: usize) -> usize {
    let start = tasks[position].line;
    let limit = if position + 1 < tasks.len() {
        tasks[position + 1].line
    } else {
        lines.len()
    };
    let mut end = limit;
    while end > start + 1 && lines[end - 1].trim().is_empty() {
        end -= 1;
    }
    end
}

pub fn update_task(
    root: &Path,
    list_key: &str,
    index: Option<usize>,
    title_match: Option<&str>,
    new_title: Option<&str>,
    priority: Option<&str>,
    due: Option<&str>,
    important: Option<bool>,
    notes: Option<&str>,
) -> Result<Value, String> {
    let parsed_title = match new_title.map(str::trim).filter(|s| !s.is_empty()) {
        Some(t) => Some(clean_title(t)?),
        None => None,
    };
    let parsed_priority = match priority.map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty()) {
        None => None,
        Some(p) if PRIORITIES.contains(&p.as_str()) => Some(p),
        Some(p) => return Err(format!("Unknown priority '{p}'. Use none, low, medium or high.")),
    };
    let parsed_due = match due {
        None => None,
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                Some(String::new())
            } else {
                check_stamp(trimmed, "'due'")?;
                Some(trimmed.to_string())
            }
        }
    };

    let entries = read_entries(root)?;
    let list = find_list(&entries, list_key)?;
    let mut summary = Value::Null;

    edit_file(&list.path, |norm| {
        let tasks = parse_tasks(norm);
        let position = pick_task(&tasks, index, title_match)?;
        let task = &tasks[position];
        let mut lines: Vec<String> = norm.split('\n').map(str::to_string).collect();
        let end = task_block_end(&lines, &tasks, position);

        let next_title = parsed_title.clone().unwrap_or_else(|| task.title.clone());
        let next_priority = parsed_priority.clone().unwrap_or_else(|| task.priority.clone());
        let next_due = parsed_due.clone().unwrap_or_else(|| task.due.clone());
        let next_important = important.unwrap_or(task.important);
        let next_notes_owned = match notes {
            Some(n) => n.to_string(),
            None => task.notes.clone(),
        };
        let next_notes_opt = if next_notes_owned.trim().is_empty() {
            None
        } else {
            Some(next_notes_owned.as_str())
        };

        let mut replacement = build_task_lines(
            &next_title,
            &next_priority,
            &next_due,
            next_important,
            next_notes_opt,
        );
        if task.done {
            if let Some(first) = replacement.first_mut() {
                let body = first.strip_prefix("- [ ] ").unwrap_or(first.as_str());
                *first = if task.done_at.is_empty() {
                    format!("- [x] {body}")
                } else {
                    format!("- [x] {body} [done:: {}]", task.done_at)
                };
            }
        }

        lines.splice(task.line..end, replacement);
        summary = json!({
            "list": { "id": list.id, "name": list.name },
            "index": position + 1,
            "title": next_title,
            "priority": next_priority,
            "due": opt(&next_due),
            "important": next_important,
            "done": task.done,
            "updated": true
        });
        Ok(Some(lines.join("\n")))
    })?;

    Ok(summary)
}

pub fn delete_task(
    root: &Path,
    list_key: &str,
    index: Option<usize>,
    title_match: Option<&str>,
) -> Result<Value, String> {
    let entries = read_entries(root)?;
    let list = find_list(&entries, list_key)?;
    let mut summary = Value::Null;

    edit_file(&list.path, |norm| {
        let tasks = parse_tasks(norm);
        let position = pick_task(&tasks, index, title_match)?;
        let task = &tasks[position];
        let mut lines: Vec<String> = norm.split('\n').map(str::to_string).collect();
        let end = task_block_end(&lines, &tasks, position);
        lines.drain(task.line..end);
        summary = json!({
            "list": { "id": list.id, "name": list.name },
            "index": position + 1,
            "deleted_title": task.title,
            "deleted": true
        });
        Ok(Some(lines.join("\n")))
    })?;

    Ok(summary)
}

pub fn delete_list(root: &Path, list_key: &str) -> Result<Value, String> {
    let entries = read_entries(root)?;
    let list = find_list(&entries, list_key)?;
    fs::remove_file(&list.path).map_err(|e| format!("Could not delete list '{}': {e}", list.name))?;
    Ok(json!({
        "deleted": true,
        "id": list.id,
        "name": list.name
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(label: &str) -> PathBuf {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("awan_mcp_todo_{label}_{nanos}"));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn civil_dates_are_correct() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_454), (2026, 1, 1));
        assert_eq!(civil_from_days(20_808), (2026, 12, 21));
    }

    #[test]
    fn list_and_task_flow_keeps_the_app_format() {
        let root = temp_root("flow");
        let created = create_list(&root, "Belanja", None, None).expect("create list");
        let id = created["id"].as_str().expect("id").to_string();
        assert!(id.starts_with("belanja-"));

        add_task(&root, &id, "Beli susu", Some("high"), Some("2026-12-24"), true, Some("Rendah lemak")).expect("add");
        add_task(&root, &id, "Beli telur", None, None, false, None).expect("add");
        let path = root.join(DIR).join(format!("{id}.md"));
        let text = fs::read_to_string(&path).expect("read list");
        assert_eq!(
            text,
            "---\ntype: list\nname: Belanja\ncolor: \"#3b93f8\"\nposition: 1\n---\n\n\
             - [ ] Beli telur\n\
             - [ ] Beli susu [priority:: high] [due:: 2026-12-24] [important:: true]\n  Rendah lemak\n"
        );

        let changed = set_done(&root, &id, None, Some("beli susu"), true, Some("2026-12-21 10:00")).expect("done");
        assert_eq!(changed["changed"], json!(true));
        let text = fs::read_to_string(&path).expect("read list");
        assert!(text.contains("- [x] Beli susu [priority:: high] [due:: 2026-12-24] [important:: true] [done:: 2026-12-21 10:00]\n  Rendah lemak"));

        let open = get_tasks(&root, "belanja", "open", Some("2026-12-24")).expect("tasks");
        assert_eq!(open["count"], json!(1));
        let again = set_done(&root, &id, Some(2), None, false, None).expect("reopen");
        assert_eq!(again["changed"], json!(true));
        let text = fs::read_to_string(&path).expect("read list");
        assert!(!text.contains("[done::"));
        assert!(text.contains("- [ ] Beli susu [priority:: high] [due:: 2026-12-24] [important:: true]"));

        let lists = list_lists(&root).expect("lists");
        assert_eq!(lists["lists"][0]["open_tasks"], json!(2));
        let _ = fs::remove_dir_all(&root);
    }
}
