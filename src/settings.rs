//! Workspace settings stored in `.awannotes/settings.json` (camelCase keys matching Web `Preferences`).
//! Secret API keys (`.awannotes/local/secrets.json` or legacy `claudeApiKey`/`deepseekApiKey`) are never exposed or modified here.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

const SETTINGS_REL_DIR: &str = ".awannotes";
const SETTINGS_FILE: &str = "settings.json";

fn settings_path(root: &Path) -> PathBuf {
    root.join(SETTINGS_REL_DIR).join(SETTINGS_FILE)
}

fn read_raw_map(root: &Path) -> Result<Map<String, Value>, String> {
    let path = settings_path(root);
    if !path.exists() {
        return Ok(Map::new());
    }
    let raw = fs::read_to_string(&path).map_err(|e| format!("Could not read settings.json: {e}"))?;
    if raw.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str::<Value>(&raw) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => Err("settings.json is not a JSON object.".to_string()),
        Err(e) => Err(format!("Could not parse settings.json: {e}")),
    }
}

fn safe_view(map: &Map<String, Value>) -> Value {
    json!({
        "language": map.get("language").and_then(Value::as_str).unwrap_or("en"),
        "fontSize": map.get("fontSize").and_then(Value::as_u64).unwrap_or(14),
        "lineHeight": map.get("lineHeight").and_then(Value::as_u64).unwrap_or(190),
        "readableWidth": map.get("readableWidth").and_then(Value::as_bool).unwrap_or(true),
        "wrap": map.get("wrap").and_then(Value::as_bool).unwrap_or(true),
        "spellcheck": map.get("spellcheck").and_then(Value::as_bool).unwrap_or(false),
        "showToolbar": map.get("showToolbar").and_then(Value::as_bool).unwrap_or(true),
        "defaultList": map.get("defaultList").and_then(Value::as_bool).unwrap_or(false),
        "showHomePreview": map.get("showHomePreview").and_then(Value::as_bool).unwrap_or(true),
        "aiProvider": map.get("aiProvider").and_then(Value::as_str).unwrap_or("claude"),
        "claudeModel": map.get("claudeModel").and_then(Value::as_str).unwrap_or("claude-3-5-sonnet-latest"),
        "deepseekModel": map.get("deepseekModel").and_then(Value::as_str).unwrap_or("deepseek-chat"),
        "deepseekBaseUrl": map.get("deepseekBaseUrl").and_then(Value::as_str).unwrap_or("https://api.deepseek.com")
    })
}

fn is_safe_ai_base_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("https://") {
        return !rest.is_empty() && !rest.starts_with('/') && !rest.contains(char::is_whitespace);
    }
    if let Some(rest) = lower.strip_prefix("http://") {
        let host = rest.split('/').next().unwrap_or("");
        return host == "localhost"
            || host.starts_with("localhost:")
            || host == "127.0.0.1"
            || host.starts_with("127.0.0.1:")
            || host == "[::1]"
            || host.starts_with("[::1]:");
    }
    false
}

pub fn get_settings(root: &Path) -> Result<Value, String> {
    let map = read_raw_map(root)?;
    Ok(json!({ "settings": safe_view(&map) }))
}

pub fn update_settings(root: &Path, args: &Value) -> Result<Value, String> {
    let mut map = read_raw_map(root)?;
    let mut changed: Vec<&str> = Vec::new();

    if let Some(lang) = args.get("language").and_then(Value::as_str) {
        let norm = match lang.trim().to_ascii_lowercase().as_str() {
            "en" | "english" => "en",
            "id" | "in" | "indonesia" | "indonesian" => "id",
            other => return Err(format!("Unsupported language '{other}'. Use 'en' or 'id'.")),
        };
        map.insert("language".to_string(), json!(norm));
        changed.push("language");
    }
    if let Some(size) = args.get("fontSize").and_then(Value::as_u64) {
        map.insert("fontSize".to_string(), json!(size.clamp(12, 24)));
        changed.push("fontSize");
    }
    if let Some(lh) = args.get("lineHeight").and_then(Value::as_u64) {
        map.insert("lineHeight".to_string(), json!(lh.clamp(60, 240)));
        changed.push("lineHeight");
    }
    for key in [
        "readableWidth",
        "wrap",
        "spellcheck",
        "showToolbar",
        "defaultList",
        "showHomePreview",
    ] {
        if let Some(val) = args.get(key).and_then(Value::as_bool) {
            map.insert(key.to_string(), json!(val));
            changed.push(key);
        }
    }
    if let Some(provider) = args.get("aiProvider").and_then(Value::as_str) {
        let norm = provider.trim().to_ascii_lowercase();
        if norm != "claude" && norm != "deepseek" {
            return Err(format!("Unsupported aiProvider '{provider}'. Use 'claude' or 'deepseek'."));
        }
        map.insert("aiProvider".to_string(), json!(norm));
        changed.push("aiProvider");
    }
    if let Some(model) = args.get("claudeModel").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        map.insert("claudeModel".to_string(), json!(model));
        changed.push("claudeModel");
    }
    if let Some(model) = args.get("deepseekModel").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        map.insert("deepseekModel".to_string(), json!(model));
        changed.push("deepseekModel");
    }
    if let Some(url) = args.get("deepseekBaseUrl").and_then(Value::as_str) {
        let trimmed = url.trim().trim_end_matches('/');
        if !is_safe_ai_base_url(trimmed) {
            return Err("deepseekBaseUrl must be an https:// URL or http://localhost.".to_string());
        }
        map.insert("deepseekBaseUrl".to_string(), json!(trimmed));
        changed.push("deepseekBaseUrl");
    }

    if changed.is_empty() {
        return Err("Provide at least one setting field to update.".to_string());
    }

    let dir = root.join(SETTINGS_REL_DIR);
    fs::create_dir_all(&dir).map_err(|e| format!("Could not create .awannotes: {e}"))?;
    let serialized = serde_json::to_string_pretty(&Value::Object(map.clone()))
        .map_err(|e| format!("Could not serialize settings.json: {e}"))?;
    fs::write(settings_path(root), serialized)
        .map_err(|e| format!("Could not write settings.json: {e}"))?;

    Ok(json!({
        "updated": true,
        "changed": changed,
        "settings": safe_view(&map)
    }))
}
