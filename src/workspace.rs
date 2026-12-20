use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NoteDateEntry {
    pub created_at: Option<u64>,
    pub updated_at: Option<u64>,
    pub disk_modified: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub properties_collapsed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub properties_width: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct NotesMetadataFile {
    #[serde(rename = "schemaVersion")]
    schema_version: u32,
    notes: BTreeMap<String, NoteDateEntry>,
}

impl Default for NotesMetadataFile {
    fn default() -> Self {
        Self {
            schema_version: 1,
            notes: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct NoteSummary {
    pub path: String,
    pub title: String,
    pub folder: String,
    pub size_bytes: u64,
    pub created_at: Option<u64>,
    pub updated_at: Option<u64>,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Workspace {
    root: PathBuf,
    read_only: bool,
}

impl Workspace {
    pub fn new(root: PathBuf) -> Self {
        Self { root, read_only: false }
    }

    /// Read-only mode: the write tools are hidden and refused (see `mcp.rs`).
    pub fn with_read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Safely resolves a relative note path inside workspace, preventing path traversal
    /// and rejecting the `.git`, `.awannotes` and `.awantodo` system folders (To-Do lists use the `todo_*` tools).
    pub fn resolve_note_path(&self, raw: &str, ensure_md: bool) -> Result<(String, PathBuf), String> {
        let cleaned = raw.trim().replace('\\', "/");
        let cleaned = cleaned.trim_start_matches('/');
        if cleaned.is_empty() {
            return Err("Note path cannot be empty.".to_string());
        }
        let mut parts: Vec<String> = Vec::new();
        for comp in Path::new(cleaned).components() {
            match comp {
                Component::Normal(os) => {
                    let s = os.to_string_lossy().to_string();
                    if s == ".git" || s == ".awannotes" || s == ".awantodo" {
                        return Err("Access to system folders (.git, .awannotes, .awantodo) is not allowed. Use the todo_* tools for To-Do lists.".to_string());
                    }
                    parts.push(s);
                }
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err("Path traversal outside the workspace is not allowed.".to_string());
                }
            }
        }
        if parts.is_empty() {
            return Err("Invalid note path.".to_string());
        }
        if ensure_md {
            let last = parts.last_mut().expect("non-empty parts");
            if !last.to_lowercase().ends_with(".md") {
                last.push_str(".md");
            }
        }
        let rel = parts.join("/");
        let abs = self.root.join(&rel);
        self.ensure_inside_workspace(&abs)?;
        Ok((rel, abs))
    }

    fn ensure_inside_workspace(&self, abs: &Path) -> Result<(), String> {
        let canonical_root = fs::canonicalize(&self.root)
            .map_err(|e| format!("Failed to resolve workspace root: {e}"))?;
        if let Ok(meta) = fs::symlink_metadata(abs) {
            if meta.file_type().is_symlink() {
                return Err("Symlink notes are not allowed for security reasons.".to_string());
            }
            let canonical_target = fs::canonicalize(abs)
                .map_err(|e| format!("Failed to resolve note path: {e}"))?;
            if !canonical_target.starts_with(&canonical_root) {
                return Err("Resolved path escapes the workspace directory.".to_string());
            }
            return Ok(());
        }
        // For files that do not exist yet, verify every existing ancestor stays inside root and is not a symlink.
        let mut cursor = abs.parent();
        while let Some(dir) = cursor {
            if dir.exists() {
                if fs::symlink_metadata(dir)
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(false)
                {
                    return Err("Symlink directories inside the workspace are not allowed.".to_string());
                }
                let canonical_dir = fs::canonicalize(dir)
                    .map_err(|e| format!("Failed to resolve parent directory: {e}"))?;
                if !canonical_dir.starts_with(&canonical_root) {
                    return Err("Resolved directory escapes the workspace root.".to_string());
                }
                break;
            }
            cursor = dir.parent();
        }
        Ok(())
    }

    fn metadata_path(&self) -> PathBuf {
        self.root.join(".awannotes").join("notes.json")
    }

    fn read_metadata(&self) -> NotesMetadataFile {
        let path = self.metadata_path();
        let Ok(text) = fs::read_to_string(&path) else {
            return NotesMetadataFile::default();
        };
        serde_json::from_str::<NotesMetadataFile>(&text).unwrap_or_default()
    }

    fn write_metadata(&self, data: &NotesMetadataFile) {
        let dir = self.root.join(".awannotes");
        if fs::create_dir_all(&dir).is_err() {
            return;
        }
        if let Ok(mut text) = serde_json::to_string_pretty(data) {
            text.push('\n');
            let _ = fs::write(self.metadata_path(), text);
        }
    }

    fn file_mtime_ms(path: &Path) -> Option<u64> {
        let meta = fs::metadata(path).ok()?;
        let modified = meta.modified().ok()?;
        let dur = modified.duration_since(UNIX_EPOCH).ok()?;
        Some(dur.as_millis() as u64)
    }

    fn now_ms() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }

    pub fn collect_note_paths(&self) -> Result<Vec<String>, String> {
        if !self.root.exists() {
            return Err(format!("Workspace directory does not exist: {}", self.root.display()));
        }
        let mut results = Vec::new();
        self.walk_dir(&self.root, "", &mut results)?;
        results.sort();
        Ok(results)
    }

    fn walk_dir(&self, dir: &Path, prefix: &str, out: &mut Vec<String>) -> Result<(), String> {
        let entries = fs::read_dir(dir).map_err(|e| format!("Failed to read directory {}: {e}", dir.display()))?;
        for entry in entries.flatten() {
            if entry.file_type().map(|t| t.is_symlink()).unwrap_or(false) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            let rel = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            if path.is_dir() {
                self.walk_dir(&path, &rel, out)?;
            } else if name.to_lowercase().ends_with(".md") {
                out.push(rel);
            }
        }
        Ok(())
    }

    pub fn list_notes(&self, folder_filter: Option<&str>, query: Option<&str>, limit: usize) -> Result<Vec<NoteSummary>, String> {
        let paths = self.collect_note_paths()?;
        let meta_file = self.read_metadata();
        let folder_norm = folder_filter.map(|f| f.trim().replace('\\', "/").trim_matches('/').to_lowercase());
        let query_norm = query.map(|q| q.trim().to_lowercase());

        let mut list = Vec::new();
        for rel in paths {
            let (folder, title) = split_folder_title(&rel);
            if let Some(ref ff) = folder_norm {
                if !ff.is_empty() {
                    let fl = folder.to_lowercase();
                    if fl != *ff && !fl.starts_with(&format!("{ff}/")) {
                        continue;
                    }
                }
            }
            if let Some(ref q) = query_norm {
                if !q.is_empty() && !title.to_lowercase().contains(q) && !rel.to_lowercase().contains(q) {
                    continue;
                }
            }
            let abs = self.root.join(&rel);
            let size_bytes = fs::metadata(&abs).map(|m| m.len()).unwrap_or(0);
            let mtime = Self::file_mtime_ms(&abs);
            let entry = meta_file.notes.get(&rel);
            let created_at = entry.and_then(|e| e.created_at);
            let updated_at = entry
                .and_then(|e| {
                    if e.disk_modified == mtime {
                        e.updated_at
                    } else {
                        mtime
                    }
                })
                .or(mtime);
            let body = fs::read_to_string(&abs).unwrap_or_default();
            let tags = extract_tags(&body);
            list.push(NoteSummary {
                path: rel,
                title,
                folder,
                size_bytes,
                created_at,
                updated_at,
                tags,
            });
            if list.len() >= limit {
                break;
            }
        }
        list.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then_with(|| a.path.cmp(&b.path)));
        Ok(list)
    }

    pub fn read_note(&self, raw_path: &str) -> Result<Value, String> {
        let (rel, abs) = self.resolve_note_path(raw_path, true)?;
        let content = fs::read_to_string(&abs).map_err(|e| format!("Could not read note '{rel}': {e}"))?;
        // Encrypted text cannot be used by an agent: show a marker instead of the cipher text.
        let shown = redact_encrypted(&content);
        let meta_file = self.read_metadata();
        let entry = meta_file.notes.get(&rel);
        let mtime = Self::file_mtime_ms(&abs);
        let (folder, title) = split_folder_title(&rel);
        let tags = extract_tags(&content);
        let links = extract_links(&content);
        let backlinks = self.find_backlinks(&rel, &title)?;

        Ok(json!({
            "path": rel,
            "title": title,
            "folder": folder,
            "content": shown,
            "has_encrypted": contains_encrypted(&content),
            "created_at": entry.and_then(|e| e.created_at),
            "updated_at": entry.and_then(|e| e.updated_at).or(mtime),
            "tags": tags,
            "links": links,
            "backlinks": backlinks
        }))
    }

    pub fn create_note(&self, raw_path: &str, content: &str, overwrite: bool) -> Result<Value, String> {
        let (rel, abs) = self.resolve_note_path(raw_path, true)?;
        if abs.exists() && !overwrite {
            return Err(format!("Note already exists: '{rel}'. Use overwrite=true or update_note."));
        }
        if abs.exists() {
            if let Ok(existing) = fs::read_to_string(&abs) {
                if contains_encrypted(&existing) {
                    return Err(encrypted_write_error(&rel));
                }
            }
        }
        if let Some(parent) = abs.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Failed to create folder: {e}"))?;
        }
        fs::write(&abs, content).map_err(|e| format!("Failed to write note '{rel}': {e}"))?;
        let now = Self::file_mtime_ms(&abs).unwrap_or_else(Self::now_ms);
        let mut meta = self.read_metadata();
        let prior = meta.notes.get(&rel).cloned();
        let created_at = if overwrite {
            prior.as_ref().and_then(|p| p.created_at).or(Some(now))
        } else {
            Some(now)
        };
        meta.notes.insert(
            rel.clone(),
            NoteDateEntry {
                created_at,
                updated_at: Some(now),
                disk_modified: Some(now),
                properties_width: prior.as_ref().and_then(|p| p.properties_width),
                properties_collapsed: prior.and_then(|p| p.properties_collapsed).filter(|v| *v),
            },
        );
        self.write_metadata(&meta);
        Ok(json!({
            "path": rel,
            "created_at": created_at,
            "updated_at": now,
            "bytes": content.len()
        }))
    }

    pub fn update_note(&self, raw_path: &str, content: &str, mode: &str) -> Result<Value, String> {
        let (rel, abs) = self.resolve_note_path(raw_path, true)?;
        if !abs.exists() {
            return Err(format!("Note not found: '{rel}'. Use create_note to create it first."));
        }
        let next_content = match mode {
            "replace" => {
                let current = fs::read_to_string(&abs).map_err(|e| format!("Failed to read '{rel}': {e}"))?;
                if contains_encrypted(&current) {
                    return Err(encrypted_write_error(&rel));
                }
                content.to_string()
            }
            "append" => {
                let current = fs::read_to_string(&abs).map_err(|e| format!("Failed to read '{rel}': {e}"))?;
                if current.is_empty() {
                    content.to_string()
                } else if current.ends_with('\n') {
                    format!("{current}{content}")
                } else {
                    format!("{current}\n{content}")
                }
            }
            "prepend" => {
                let current = fs::read_to_string(&abs).map_err(|e| format!("Failed to read '{rel}': {e}"))?;
                if current.is_empty() {
                    content.to_string()
                } else if content.ends_with('\n') {
                    format!("{content}{current}")
                } else {
                    format!("{content}\n{current}")
                }
            }
            other => return Err(format!("Unsupported mode '{other}'. Use 'replace', 'append', or 'prepend'.")),
        };

        fs::write(&abs, &next_content).map_err(|e| format!("Failed to write '{rel}': {e}"))?;
        let now = Self::file_mtime_ms(&abs).unwrap_or_else(Self::now_ms);
        let mut meta = self.read_metadata();
        let prior = meta.notes.get(&rel).cloned();
        meta.notes.insert(
            rel.clone(),
            NoteDateEntry {
                created_at: prior.as_ref().and_then(|p| p.created_at),
                updated_at: Some(now),
                disk_modified: Some(now),
                properties_width: prior.as_ref().and_then(|p| p.properties_width),
                properties_collapsed: prior.and_then(|p| p.properties_collapsed).filter(|v| *v),
            },
        );
        self.write_metadata(&meta);
        Ok(json!({
            "path": rel,
            "mode": mode,
            "updated_at": now,
            "bytes": next_content.len()
        }))
    }

    pub fn patch_note(&self, raw_path: &str, target: &str, replacement: &str, replace_all: bool) -> Result<Value, String> {
        if target.is_empty() {
            return Err("Target text cannot be empty.".to_string());
        }
        let (rel, abs) = self.resolve_note_path(raw_path, true)?;
        let current = fs::read_to_string(&abs).map_err(|e| format!("Failed to read '{rel}': {e}"))?;
        // Occurrences inside encrypted text are never touched: the agent cannot see that text, so a match there would corrupt it.
        let protected = protected_ranges(&current);
        let all_hits: Vec<usize> = current.match_indices(target).map(|(index, _)| index).collect();
        if all_hits.is_empty() {
            return Err(format!("Target text was not found in '{rel}'."));
        }
        let hits: Vec<usize> = all_hits
            .into_iter()
            .filter(|index| !protected.iter().any(|(start, end)| *index < *end && index + target.len() > *start))
            .collect();
        if hits.is_empty() {
            return Err(format!("Target text in '{rel}' only occurs inside encrypted content, which cannot be changed."));
        }
        let chosen: Vec<usize> = if replace_all { hits } else { hits.into_iter().take(1).collect() };
        let matches = chosen.len();
        let mut next = String::with_capacity(current.len());
        let mut last = 0usize;
        for index in &chosen {
            next.push_str(&current[last..*index]);
            next.push_str(replacement);
            last = index + target.len();
        }
        next.push_str(&current[last..]);
        fs::write(&abs, &next).map_err(|e| format!("Failed to write '{rel}': {e}"))?;
        let now = Self::file_mtime_ms(&abs).unwrap_or_else(Self::now_ms);
        let mut meta = self.read_metadata();
        let prior = meta.notes.get(&rel).cloned();
        meta.notes.insert(
            rel.clone(),
            NoteDateEntry {
                created_at: prior.as_ref().and_then(|p| p.created_at),
                updated_at: Some(now),
                disk_modified: Some(now),
                properties_width: prior.as_ref().and_then(|p| p.properties_width),
                properties_collapsed: prior.and_then(|p| p.properties_collapsed).filter(|v| *v),
            },
        );
        self.write_metadata(&meta);
        Ok(json!({
            "path": rel,
            "replacements": matches,
            "updated_at": now
        }))
    }

    pub fn delete_note(&self, raw_path: &str) -> Result<Value, String> {
        let (rel, abs) = self.resolve_note_path(raw_path, true)?;
        if !abs.exists() {
            return Err(format!("Note not found: '{rel}'."));
        }
        fs::remove_file(&abs).map_err(|e| format!("Failed to delete '{rel}': {e}"))?;
        let mut meta = self.read_metadata();
        meta.notes.remove(&rel);
        self.write_metadata(&meta);
        Ok(json!({ "deleted": rel }))
    }

    pub fn move_note(&self, from_raw: &str, to_raw: &str) -> Result<Value, String> {
        let (from_rel, from_abs) = self.resolve_note_path(from_raw, true)?;
        let (to_rel, to_abs) = self.resolve_note_path(to_raw, true)?;
        if !from_abs.exists() {
            return Err(format!("Source note not found: '{from_rel}'."));
        }
        if to_abs.exists() {
            return Err(format!("Destination note already exists: '{to_rel}'."));
        }
        if let Some(parent) = to_abs.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Failed to create destination folder: {e}"))?;
        }
        fs::rename(&from_abs, &to_abs).map_err(|e| format!("Failed to move '{from_rel}' to '{to_rel}': {e}"))?;
        let mtime = Self::file_mtime_ms(&to_abs).unwrap_or_else(Self::now_ms);
        let mut meta = self.read_metadata();
        let prior = meta.notes.remove(&from_rel);
        meta.notes.insert(
            to_rel.clone(),
            NoteDateEntry {
                created_at: prior.as_ref().and_then(|p| p.created_at),
                updated_at: prior.as_ref().and_then(|p| p.updated_at).or(Some(mtime)),
                disk_modified: Some(mtime),
                properties_width: prior.as_ref().and_then(|p| p.properties_width),
                properties_collapsed: prior.and_then(|p| p.properties_collapsed).filter(|v| *v),
            },
        );
        self.write_metadata(&meta);
        Ok(json!({ "from": from_rel, "to": to_rel }))
    }

    pub fn search_notes(&self, query: &str, use_regex: bool, case_sensitive: bool, max_results: usize) -> Result<Value, String> {
        if query.is_empty() {
            return Err("Search query cannot be empty.".to_string());
        }
        let pattern = if use_regex {
            let prefix = if case_sensitive { "" } else { "(?i)" };
            Some(Regex::new(&format!("{prefix}{query}")).map_err(|e| format!("Invalid regex: {e}"))?)
        } else {
            None
        };
        let needle = if case_sensitive { query.to_string() } else { query.to_lowercase() };

        let paths = self.collect_note_paths()?;
        let mut files = Vec::new();
        let mut total_matches = 0usize;

        for rel in paths {
            let abs = self.root.join(&rel);
            let Ok(text) = fs::read_to_string(&abs) else { continue };
            // Same number of lines, but encrypted text is replaced by a marker so it never shows up in results.
            let text = redact_encrypted(&text);
            let mut line_hits = Vec::new();
            for (idx, line) in text.lines().enumerate() {
                let matched = if let Some(ref re) = pattern {
                    re.is_match(line)
                } else if case_sensitive {
                    line.contains(&needle)
                } else {
                    line.to_lowercase().contains(&needle)
                };
                if matched {
                    total_matches += 1;
                    line_hits.push(json!({
                        "line": idx + 1,
                        "text": line.chars().take(200).collect::<String>()
                    }));
                    if line_hits.len() >= 10 {
                        break;
                    }
                }
            }
            if !line_hits.is_empty() {
                files.push(json!({
                    "path": rel,
                    "matches": line_hits
                }));
                if files.len() >= max_results {
                    break;
                }
            }
        }

        Ok(json!({
            "query": query,
            "total_files": files.len(),
            "total_matches": total_matches,
            "results": files
        }))
    }

    pub fn list_tags(&self) -> Result<Value, String> {
        let paths = self.collect_note_paths()?;
        let mut by_tag: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for rel in paths {
            let abs = self.root.join(&rel);
            let Ok(text) = fs::read_to_string(&abs) else { continue };
            for tag in extract_tags(&text) {
                by_tag.entry(tag).or_default().push(rel.clone());
            }
        }
        let items: Vec<Value> = by_tag
            .into_iter()
            .map(|(tag, notes)| json!({ "tag": tag, "count": notes.len(), "notes": notes }))
            .collect();
        Ok(json!({ "total_tags": items.len(), "tags": items }))
    }

    pub fn get_graph(&self, focus_note: Option<&str>) -> Result<Value, String> {
        let paths = self.collect_note_paths()?;
        let mut by_norm_path: HashMap<String, String> = HashMap::new();
        let mut by_name: HashMap<String, Vec<String>> = HashMap::new();

        for rel in &paths {
            let norm = normalize_key(rel);
            by_norm_path.insert(norm, rel.clone());
            let (_, title) = split_folder_title(rel);
            by_name.entry(title.to_lowercase()).or_default().push(rel.clone());
        }

        let mut edges: BTreeSet<(String, String)> = BTreeSet::new();
        let mut missing_targets: BTreeSet<String> = BTreeSet::new();
        let mut degree: HashMap<String, usize> = HashMap::new();

        for rel in &paths {
            let abs = self.root.join(rel);
            let Ok(text) = fs::read_to_string(&abs) else { continue };
            let (folder, _) = split_folder_title(rel);
            for raw_target in extract_links(&text) {
                if let Some(resolved) = resolve_target(&raw_target, &folder, &by_norm_path, &by_name) {
                    if resolved != *rel {
                        let pair = if *rel < resolved {
                            (rel.clone(), resolved.clone())
                        } else {
                            (resolved.clone(), rel.clone())
                        };
                        if edges.insert(pair) {
                            *degree.entry(rel.clone()).or_default() += 1;
                            *degree.entry(resolved).or_default() += 1;
                        }
                    }
                } else {
                    missing_targets.insert(raw_target);
                }
            }
        }

        let focus_data = if let Some(focus) = focus_note {
            let (focus_rel, _) = self.resolve_note_path(focus, true)?;
            let neighbors: Vec<String> = edges
                .iter()
                .filter_map(|(a, b)| {
                    if a == &focus_rel {
                        Some(b.clone())
                    } else if b == &focus_rel {
                        Some(a.clone())
                    } else {
                        None
                    }
                })
                .collect();
            Some(json!({
                "note": focus_rel,
                "degree": neighbors.len(),
                "connected_notes": neighbors
            }))
        } else {
            None
        };

        let orphans: Vec<&String> = paths
            .iter()
            .filter(|p| degree.get(*p).copied().unwrap_or(0) == 0)
            .collect();

        Ok(json!({
            "total_notes": paths.len(),
            "connected_notes": paths.len().saturating_sub(orphans.len()),
            "isolated_notes": orphans.len(),
            "missing_targets_count": missing_targets.len(),
            "total_edges": edges.len(),
            "edges": edges.into_iter().take(500).map(|(a, b)| json!([a, b])).collect::<Vec<_>>(),
            "missing_targets": missing_targets.into_iter().take(100).collect::<Vec<_>>(),
            "focus": focus_data
        }))
    }

    fn find_backlinks(&self, target_rel: &str, target_title: &str) -> Result<Vec<String>, String> {
        let target_norm = normalize_key(target_rel);
        let target_name = target_title.to_lowercase();
        let paths = self.collect_note_paths()?;
        let mut backlinks = Vec::new();
        for rel in paths {
            if rel == target_rel {
                continue;
            }
            let abs = self.root.join(&rel);
            let Ok(text) = fs::read_to_string(&abs) else { continue };
            for link in extract_links(&text) {
                let norm = normalize_key(&link);
                if norm == target_norm || norm == target_name {
                    backlinks.push(rel);
                    break;
                }
            }
        }
        Ok(backlinks)
    }

    pub fn workspace_info(&self) -> Result<Value, String> {
        let paths = self.collect_note_paths()?;
        let mut folders = BTreeSet::new();
        for p in &paths {
            let (folder, _) = split_folder_title(p);
            if !folder.is_empty() {
                folders.insert(folder);
            }
        }
        Ok(json!({
            "root": self.root.display().to_string(),
            "total_notes": paths.len(),
            "folders": folders.into_iter().collect::<Vec<_>>(),
            "read_only": self.read_only,
            "todo_available": self.root.join(".awantodo").is_dir()
        }))
    }
}

fn split_folder_title(rel: &str) -> (String, String) {
    let (folder, file) = match rel.rsplit_once('/') {
        Some((f, n)) => (f.to_string(), n),
        None => (String::new(), rel),
    };
    let title = file
        .strip_suffix(".md")
        .or_else(|| file.strip_suffix(".MD"))
        .unwrap_or(file)
        .to_string();
    (folder, title)
}

fn normalize_key(value: &str) -> String {
    let trimmed = value.trim().replace('\\', "/");
    let trimmed = trimmed.trim_start_matches('/').to_lowercase();
    trimmed.strip_suffix(".md").unwrap_or(&trimmed).to_string()
}

fn extract_tags(text: &str) -> Vec<String> {
    static TAG_RE: OnceLock<Regex> = OnceLock::new();
    let re = TAG_RE.get_or_init(|| {
        Regex::new(r"(?:^|[\s(])#([A-Za-z0-9_\-/]*[A-Za-z_\-][A-Za-z0-9_\-/]*)").expect("valid tag regex")
    });
    let mut set = BTreeSet::new();
    let mut in_fence = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        for cap in re.captures_iter(line) {
            if let Some(m) = cap.get(1) {
                set.insert(format!("#{}", m.as_str()));
            }
        }
    }
    set.into_iter().collect()
}

fn extract_links(text: &str) -> Vec<String> {
    static LINK_RE: OnceLock<Regex> = OnceLock::new();
    let re = LINK_RE.get_or_init(|| {
        Regex::new(r"\[\[([^\]\n]+)\]\]|\[[^\]\n]*\]\(([^)\s]+)\)").expect("valid link regex")
    });
    let mut set = BTreeSet::new();
    let mut in_fence = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        for cap in re.captures_iter(line) {
            let whole = cap.get(0).map(|m| m.as_str()).unwrap_or("");
            if whole.starts_with("![") {
                continue;
            }
            let raw = cap
                .get(1)
                .or_else(|| cap.get(2))
                .map(|m| m.as_str())
                .unwrap_or("");
            let target = raw
                .split('|')
                .next()
                .unwrap_or("")
                .split(['#', '^', '?'])
                .next()
                .unwrap_or("")
                .trim();
            if target.is_empty() || target.contains(':') || target.starts_with("//") {
                continue;
            }
            set.insert(target.to_string());
        }
    }
    set.into_iter().collect()
}

fn resolve_target(
    target: &str,
    source_folder: &str,
    by_norm_path: &HashMap<String, String>,
    by_name: &HashMap<String, Vec<String>>,
) -> Option<String> {
    let relative = if source_folder.is_empty() || target.starts_with('/') {
        normalize_key(target)
    } else {
        normalize_key(&format!("{source_folder}/{target}"))
    };
    if let Some(found) = by_norm_path.get(&relative) {
        return Some(found.clone());
    }
    let direct = normalize_key(target);
    if let Some(found) = by_norm_path.get(&direct) {
        return Some(found.clone());
    }
    if !target.contains('/') {
        if let Some(matches) = by_name.get(&direct) {
            if matches.len() == 1 {
                return Some(matches[0].clone());
            }
        }
    }
    None
}

// Encrypted text is stored as a fenced block "```awan-encrypted" holding `v1.<salt>.<iv>.<data>`, or inline as
// `awan-encrypted:v1....` (Properties values and table cells). An agent can never read it, so it is hidden and protected.
const ENCRYPTED_FENCE: &str = "```awan-encrypted";
const ENCRYPTED_MARKER: &str = "[encrypted]";

fn inline_encrypted_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"awan-encrypted:v1\.[A-Za-z0-9+/=_.\-]+").expect("valid encrypted regex"))
}

fn contains_encrypted(text: &str) -> bool {
    text.lines().any(|line| line.starts_with(ENCRYPTED_FENCE)) || inline_encrypted_re().is_match(text)
}

fn encrypted_write_error(rel: &str) -> String {
    format!(
        "'{rel}' contains encrypted content that this server cannot read or rewrite. Do not replace the whole note: use mode 'append' or 'prepend', or patch_note on a plain-text part, so the encrypted text is not lost."
    )
}

/// Replaces encrypted text by a marker and keeps the number of lines unchanged.
fn redact_encrypted(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut in_block = false;
    for line in text.split('\n') {
        let trimmed = line.trim_end_matches('\r');
        if in_block {
            if trimmed.trim_end() == "```" {
                in_block = false;
                out.push(line.to_string());
            } else {
                out.push(ENCRYPTED_MARKER.to_string());
            }
        } else if trimmed.starts_with(ENCRYPTED_FENCE) {
            in_block = true;
            out.push(line.to_string());
        } else {
            out.push(inline_encrypted_re().replace_all(line, ENCRYPTED_MARKER).into_owned());
        }
    }
    out.join("\n")
}

/// Byte ranges of encrypted text (fence bodies and inline values) that a patch must never change.
fn protected_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut offset = 0usize;
    let mut in_block = false;
    let mut block_start = 0usize;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if in_block {
            if trimmed.trim_end() == "```" {
                ranges.push((block_start, offset));
                in_block = false;
            }
        } else if trimmed.starts_with(ENCRYPTED_FENCE) {
            in_block = true;
            block_start = offset + line.len();
        }
        offset += line.len();
    }
    if in_block {
        ranges.push((block_start, text.len()));
    }
    for found in inline_encrypted_re().find_iter(text) {
        ranges.push((found.start(), found.end()));
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::{contains_encrypted, protected_ranges, redact_encrypted, Workspace};
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn encrypted_text_is_hidden_and_protected() {
        let text = "Intro\n```awan-encrypted\nv1.aaa.bbb.ccc\n```\nCell: awan-encrypted:v1.x.y.z end\n";
        assert!(contains_encrypted(text));
        let shown = redact_encrypted(text);
        assert!(!shown.contains("v1.aaa"));
        assert!(!shown.contains("v1.x.y.z"));
        assert_eq!(shown.lines().count(), text.lines().count());
        let ranges = protected_ranges(text);
        assert_eq!(ranges.len(), 2);
        let (start, end) = ranges[0];
        assert_eq!(&text[start..end], "v1.aaa.bbb.ccc\n");
        assert!(!contains_encrypted("Plain note with ```rust code```"));
    }

    fn make_temp_dir(label: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("awan_mcp_test_{label}_{nanos}"));
        fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    #[test]
    fn resolve_note_path_blocks_traversal_and_system_dirs() {
        let root = make_temp_dir("paths");
        let ws = Workspace::new(root.clone());
        assert!(ws.resolve_note_path("notes/hello", true).is_ok());
        assert!(ws.resolve_note_path("../outside.md", true).is_err());
        assert!(ws.resolve_note_path(".git/config", false).is_err());
        assert!(ws.resolve_note_path(".awannotes/settings.json", false).is_err());
        assert!(ws.resolve_note_path(".awantodo/list.md", false).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn resolve_note_path_blocks_symlinks_outside_workspace() {
        use std::os::unix::fs::symlink;
        let root = make_temp_dir("symlink_ws");
        let outside = make_temp_dir("symlink_out");
        let secret = outside.join("secret.md");
        fs::write(&secret, "secret").expect("write secret");
        let link = root.join("escape.md");
        symlink(&secret, &link).expect("create symlink");
        let ws = Workspace::new(root.clone());
        assert!(ws.resolve_note_path("escape.md", true).is_err());
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }
}
