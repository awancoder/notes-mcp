//! Awan Links saved as Markdown files in `.awanlinks/` at the workspace root.
//! Compatible with both `apps/web/src/js/links_view.js` and Android `LinksStore.kt`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

const DIR: &str = ".awanlinks";
const MAX_FILE_BYTES: u64 = 1_000_000;
const KNOWN_META_KEYS: [&str; 7] = [
    "id",
    "status",
    "source",
    "url",
    "created",
    "updated",
    "linked_note",
];

static COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Clone)]
struct LinkItem {
    id: String,
    file_name: String,
    title: String,
    description: String,
    url: String,
    source: String,
    status: String, // "open" | "closed"
    created: u64,
    updated: u64,
    linked_note: Option<String>,
    note: String,
    extra_meta: Vec<(String, String)>,
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn detect_source(url: &str) -> String {
    let lower = url.to_ascii_lowercase();
    if lower.is_empty() {
        return "Note".to_string();
    }
    if lower.contains("threads.net") || lower.contains("threads.com") {
        "Threads".to_string()
    } else if lower.contains("instagram.com") || lower.contains("instagr.am") {
        "Instagram".to_string()
    } else if lower.contains("linkedin.com") {
        "LinkedIn".to_string()
    } else if lower.contains("facebook.com") || lower.contains("fb.watch") || lower.contains("fb.com") {
        "Facebook".to_string()
    } else if lower.contains("x.com") || lower.contains("twitter.com") {
        "X".to_string()
    } else if lower.contains("youtube.com") || lower.contains("youtu.be") {
        "YouTube".to_string()
    } else if lower.contains("tiktok.com") {
        "TikTok".to_string()
    } else if lower.contains("github.com") {
        "GitHub".to_string()
    } else if lower.contains("reddit.com") {
        "Reddit".to_string()
    } else if lower.contains("medium.com") {
        "Medium".to_string()
    } else {
        "Web".to_string()
    }
}

fn links_dir(root: &Path) -> PathBuf {
    root.join(DIR)
}

fn parse_item(file_name: &str, raw: &str) -> LinkItem {
    let norm = raw.replace("\r\n", "\n");
    let lines: Vec<&str> = norm.split('\n').collect();
    let mut meta: Vec<(String, String)> = Vec::new();
    let mut extras: Vec<(String, String)> = Vec::new();
    let mut body_start = 0usize;

    if lines.first().map(|l| l.trim()) == Some("---") {
        let mut idx = 1usize;
        while idx < lines.len() && lines[idx].trim() != "---" {
            if let Some((raw_key, raw_val)) = lines[idx].split_once(':') {
                let rk = raw_key.trim();
                let key = rk.to_ascii_lowercase();
                let val = raw_val.trim().to_string();
                meta.push((key.clone(), val.clone()));
                if !KNOWN_META_KEYS.contains(&key.as_str()) && !rk.is_empty() {
                    extras.push((rk.to_string(), val));
                }
            }
            idx += 1;
        }
        if idx < lines.len() {
            body_start = idx + 1;
        }
    }

    let get_meta = |k: &str| -> Option<String> {
        meta.iter()
            .rev()
            .find(|(mk, _)| mk == k)
            .map(|(_, v)| v.clone())
    };

    let mut body_lines: Vec<&str> = lines[body_start..].to_vec();
    while body_lines.first().map_or(false, |l| l.trim().is_empty()) {
        body_lines.remove(0);
    }

    let fallback_title = file_name.strip_suffix(".md").unwrap_or(file_name).to_string();
    let title = if let Some(first) = body_lines.first().and_then(|l| l.strip_prefix("# ")) {
        let t = first.trim();
        let chosen = if t.is_empty() { fallback_title.clone() } else { t.to_string() };
        body_lines.remove(0);
        while body_lines.first().map_or(false, |l| l.trim().is_empty()) {
            body_lines.remove(0);
        }
        chosen
    } else {
        fallback_title.clone()
    };

    let mut desc_lines: Vec<&str> = Vec::new();
    let mut note_lines: Vec<&str> = Vec::new();
    let mut in_note = false;
    for line in body_lines {
        if !in_note && line.trim().eq_ignore_ascii_case("## note") {
            in_note = true;
            continue;
        }
        if in_note {
            note_lines.push(line);
        } else {
            desc_lines.push(line);
        }
    }

    let id = get_meta("id")
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_title);
    let status = match get_meta("status").as_deref().map(str::to_ascii_lowercase).as_deref() {
        Some("closed") => "closed".to_string(),
        _ => "open".to_string(),
    };
    let url = get_meta("url").unwrap_or_default();
    let source = get_meta("source")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| detect_source(&url));
    let created = get_meta("created")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let updated = get_meta("updated")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(created);
    let linked_note = get_meta("linked_note").filter(|s| !s.is_empty());

    LinkItem {
        id,
        file_name: file_name.to_string(),
        title,
        description: desc_lines.join("\n").trim().to_string(),
        url,
        source,
        status,
        created,
        updated,
        linked_note,
        note: note_lines.join("\n").trim().to_string(),
        extra_meta: extras,
    }
}

fn serialize_item(item: &LinkItem) -> String {
    let mut out = String::new();
    out.push_str("---\n");
    out.push_str(&format!("id: {}\n", item.id));
    out.push_str(&format!("status: {}\n", item.status));
    out.push_str(&format!("source: {}\n", item.source.replace('\n', " ")));
    if !item.url.is_empty() {
        out.push_str(&format!("url: {}\n", item.url.replace('\n', "")));
    }
    out.push_str(&format!("created: {}\n", item.created));
    out.push_str(&format!("updated: {}\n", item.updated));
    if let Some(ref linked) = item.linked_note {
        if !linked.is_empty() {
            out.push_str(&format!("linked_note: {linked}\n"));
        }
    }
    for (k, v) in &item.extra_meta {
        out.push_str(&format!("{k}: {}\n", v.replace('\n', " ")));
    }
    out.push_str("---\n\n");
    out.push_str(&format!("# {}\n\n", item.title.replace('\n', " ")));

    let mut parts: Vec<String> = Vec::new();
    if !item.description.trim().is_empty() {
        parts.push(item.description.trim().to_string());
    }
    if !item.note.trim().is_empty() {
        parts.push(format!("## Note\n\n{}", item.note.trim()));
    }
    if !parts.is_empty() {
        out.push_str(&parts.join("\n\n"));
        out.push('\n');
    }
    out
}

fn load_all(root: &Path) -> Result<Vec<LinkItem>, String> {
    let dir = links_dir(root);
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut items = Vec::new();
    let entries = fs::read_dir(&dir).map_err(|e| format!("Could not read .awanlinks: {e}"))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.ends_with(".md") {
            continue;
        }
        if let Ok(meta) = fs::metadata(&path) {
            if meta.len() > MAX_FILE_BYTES {
                continue;
            }
        }
        if let Ok(raw) = fs::read_to_string(&path) {
            items.push(parse_item(name, &raw));
        }
    }
    items.sort_by(|a, b| b.updated.cmp(&a.updated).then_with(|| a.id.cmp(&b.id)));
    Ok(items)
}

fn to_json(item: &LinkItem) -> Value {
    json!({
        "id": item.id,
        "title": item.title,
        "url": item.url,
        "source": item.source,
        "status": item.status,
        "description": item.description,
        "note": item.note,
        "created": item.created,
        "updated": item.updated,
        "linked_note": item.linked_note
    })
}

pub fn list_links(
    root: &Path,
    query: Option<&str>,
    status: Option<&str>,
    limit: usize,
) -> Result<Value, String> {
    let all = load_all(root)?;
    let status_filter = status
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_else(|| "all".to_string());
    let q = query.map(|s| s.trim().to_ascii_lowercase()).unwrap_or_default();

    let filtered: Vec<Value> = all
        .into_iter()
        .filter(|item| {
            let status_ok = match status_filter.as_str() {
                "open" => item.status == "open",
                "closed" => item.status == "closed",
                _ => true,
            };
            let query_ok = q.is_empty()
                || item.title.to_ascii_lowercase().contains(&q)
                || item.url.to_ascii_lowercase().contains(&q)
                || item.source.to_ascii_lowercase().contains(&q)
                || item.description.to_ascii_lowercase().contains(&q)
                || item.note.to_ascii_lowercase().contains(&q);
            status_ok && query_ok
        })
        .take(limit.clamp(1, 200))
        .map(|item| to_json(&item))
        .collect();

    Ok(json!({
        "count": filtered.len(),
        "links": filtered
    }))
}

pub fn create_link(
    root: &Path,
    title: Option<&str>,
    url: Option<&str>,
    description: Option<&str>,
    note: Option<&str>,
    status: Option<&str>,
) -> Result<Value, String> {
    let clean_url = url.map(str::trim).unwrap_or("").to_string();
    let raw_title = title.map(str::trim).unwrap_or("");
    if raw_title.is_empty() && clean_url.is_empty() {
        return Err("Provide at least a 'title' or 'url'.".to_string());
    }
    let source = detect_source(&clean_url);
    let clean_title = if raw_title.is_empty() {
        format!("Link from {source}")
    } else {
        raw_title.to_string()
    };
    let clean_status = match status.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("closed") => "closed".to_string(),
        _ => "open".to_string(),
    };

    let now = now_millis();
    let seq = 100 + (COUNTER.fetch_add(1, Ordering::Relaxed) + (now % 900)) % 900;
    let id = format!("link-{now}-{seq}");
    let file_name = format!("{id}.md");

    let item = LinkItem {
        id: id.clone(),
        file_name: file_name.clone(),
        title: clean_title,
        description: description.map(str::trim).unwrap_or("").to_string(),
        url: clean_url,
        source,
        status: clean_status,
        created: now,
        updated: now,
        linked_note: None,
        note: note.map(str::trim).unwrap_or("").to_string(),
        extra_meta: Vec::new(),
    };

    let dir = links_dir(root);
    fs::create_dir_all(&dir).map_err(|e| format!("Could not create .awanlinks: {e}"))?;
    fs::write(dir.join(&file_name), serialize_item(&item))
        .map_err(|e| format!("Could not save link: {e}"))?;

    Ok(json!({
        "created": true,
        "link": to_json(&item)
    }))
}

pub fn update_link(
    root: &Path,
    id: &str,
    title: Option<&str>,
    description: Option<&str>,
    status: Option<&str>,
    note: Option<&str>,
) -> Result<Value, String> {
    let key = id.trim();
    if key.is_empty() {
        return Err("Link 'id' cannot be empty.".to_string());
    }
    let all = load_all(root)?;
    let mut item = all
        .into_iter()
        .find(|l| l.id == key || l.file_name.strip_suffix(".md") == Some(key))
        .ok_or_else(|| format!("No link found with id '{key}'."))?;

    if let Some(t) = title.map(str::trim).filter(|s| !s.is_empty()) {
        item.title = t.to_string();
    }
    if let Some(d) = description {
        item.description = d.trim().to_string();
    }
    if let Some(s) = status.map(|v| v.trim().to_ascii_lowercase()).filter(|v| !v.is_empty()) {
        match s.as_str() {
            "open" | "closed" => item.status = s,
            other => return Err(format!("Unknown status '{other}'. Use 'open' or 'closed'.")),
        }
    }
    if let Some(n) = note {
        item.note = n.trim().to_string();
    }
    item.updated = now_millis();

    let path = links_dir(root).join(&item.file_name);
    fs::write(&path, serialize_item(&item)).map_err(|e| format!("Could not update link: {e}"))?;

    Ok(json!({
        "updated": true,
        "link": to_json(&item)
    }))
}

pub fn delete_link(root: &Path, id: &str) -> Result<Value, String> {
    let key = id.trim();
    if key.is_empty() {
        return Err("Link 'id' cannot be empty.".to_string());
    }
    let all = load_all(root)?;
    let item = all
        .into_iter()
        .find(|l| l.id == key || l.file_name.strip_suffix(".md") == Some(key))
        .ok_or_else(|| format!("No link found with id '{key}'."))?;

    let path = links_dir(root).join(&item.file_name);
    fs::remove_file(&path).map_err(|e| format!("Could not delete link '{}': {e}", item.id))?;

    Ok(json!({
        "deleted": true,
        "id": item.id,
        "title": item.title
    }))
}
