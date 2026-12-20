use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::bridge::UiBridge;
use crate::todo;
use crate::workspace::Workspace;

// Tools that change files. In read-only mode (`--read-only`) they are hidden from the tool list and refused.
const WRITE_TOOLS: [&str; 8] = [
    "create_note",
    "update_note",
    "patch_note",
    "delete_note",
    "move_note",
    "todo_add_task",
    "todo_set_done",
    "todo_create_list",
];

fn is_write_tool(name: &str) -> bool {
    WRITE_TOOLS.contains(&name)
}

#[derive(Debug, Deserialize)]
pub struct JsonRpcRequest {
    #[allow(dead_code)]
    pub jsonrpc: Option<String>,
    pub id: Option<Value>,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Debug, Serialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: &'static str,
    pub id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
}

#[derive(Debug, Serialize)]
pub struct JsonRpcError {
    pub code: i32,
    pub message: String,
}

impl JsonRpcResponse {
    pub fn ok(id: Value, result: Value) -> Self {
        Self {
            jsonrpc: "2.0",
            id,
            result: Some(result),
            error: None,
        }
    }

    pub fn err(id: Value, code: i32, message: impl Into<String>) -> Self {
        Self {
            jsonrpc: "2.0",
            id,
            result: None,
            error: Some(JsonRpcError {
                code,
                message: message.into(),
            }),
        }
    }
}

pub async fn handle_request(
    req: JsonRpcRequest,
    workspace: &Workspace,
    bridge: &UiBridge,
) -> Option<JsonRpcResponse> {
    // Notifications have no `id` and must not receive a response.
    let id = req.id?;

    let response = match req.method.as_str() {
        "initialize" => JsonRpcResponse::ok(
            id,
            json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {
                    "tools": { "listChanged": false },
                    "resources": { "subscribe": false, "listChanged": false }
                },
                "serverInfo": {
                    "name": "awan-notes-mcp",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }),
        ),
        "ping" => JsonRpcResponse::ok(id, json!({})),
        "tools/list" => JsonRpcResponse::ok(id, json!({ "tools": tool_definitions(workspace.is_read_only()) })),
        "tools/call" => {
            let name = req.params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = req.params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            match call_tool(name, &args, workspace, bridge).await {
                Ok(val) => {
                    let text = serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
                    JsonRpcResponse::ok(
                        id,
                        json!({
                            "content": [{ "type": "text", "text": text }],
                            "isError": false
                        }),
                    )
                }
                Err(msg) => JsonRpcResponse::ok(
                    id,
                    json!({
                        "content": [{ "type": "text", "text": msg }],
                        "isError": true
                    }),
                ),
            }
        }
        "resources/list" => match workspace.collect_note_paths() {
            Ok(paths) => {
                let resources: Vec<Value> = paths
                    .into_iter()
                    .take(500)
                    .map(|p| {
                        json!({
                            "uri": format!("awannotes://{p}"),
                            "name": p,
                            "mimeType": "text/markdown"
                        })
                    })
                    .collect();
                JsonRpcResponse::ok(id, json!({ "resources": resources }))
            }
            Err(err) => JsonRpcResponse::err(id, -32603, err),
        },
        "resources/read" => {
            let uri = req.params.get("uri").and_then(Value::as_str).unwrap_or("");
            let Some(rel) = uri.strip_prefix("awannotes://") else {
                return Some(JsonRpcResponse::err(id, -32602, "URI must start with awannotes://"));
            };
            match workspace.read_note(rel) {
                Ok(data) => {
                    let content = data.get("content").and_then(Value::as_str).unwrap_or("");
                    JsonRpcResponse::ok(
                        id,
                        json!({
                            "contents": [{
                                "uri": uri,
                                "mimeType": "text/markdown",
                                "text": content
                            }]
                        }),
                    )
                }
                Err(err) => JsonRpcResponse::err(id, -32602, err),
            }
        }
        other => JsonRpcResponse::err(id, -32601, format!("Method not found: {other}")),
    };

    Some(response)
}

async fn call_tool(
    name: &str,
    args: &Value,
    workspace: &Workspace,
    bridge: &UiBridge,
) -> Result<Value, String> {
    if workspace.is_read_only() && is_write_tool(name) {
        return Err(format!(
            "This server runs in read-only mode (--read-only), so '{name}' is disabled. Ask the user to restart it without --read-only if changes are wanted."
        ));
    }
    match name {
        "get_workspace_info" => {
            let mut info = workspace.workspace_info()?;
            if let Some(obj) = info.as_object_mut() {
                obj.insert("ui_bridge_connected".to_string(), json!(bridge.is_connected().await));
                obj.insert("ui_bridge_port".to_string(), json!(bridge.port()));
            }
            Ok(info)
        }
        "list_notes" => {
            let folder = args.get("folder").and_then(Value::as_str);
            let query = args.get("query").and_then(Value::as_str);
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(100).min(1000) as usize;
            let notes = workspace.list_notes(folder, query, limit)?;
            Ok(json!({ "count": notes.len(), "notes": notes }))
        }
        "read_note" => {
            let path = require_str(args, "path")?;
            workspace.read_note(path)
        }
        "create_note" => {
            let path = require_str(args, "path")?;
            let content = args.get("content").and_then(Value::as_str).unwrap_or("");
            let overwrite = args.get("overwrite").and_then(Value::as_bool).unwrap_or(false);
            let res = workspace.create_note(path, content, overwrite)?;
            if let Some(p) = res.get("path").and_then(Value::as_str) {
                bridge.notify_disk_change("created", p).await;
            }
            Ok(res)
        }
        "update_note" => {
            let path = require_str(args, "path")?;
            let content = require_str(args, "content")?;
            let mode = args.get("mode").and_then(Value::as_str).unwrap_or("replace");
            let res = workspace.update_note(path, content, mode)?;
            if let Some(p) = res.get("path").and_then(Value::as_str) {
                bridge.notify_disk_change("updated", p).await;
            }
            Ok(res)
        }
        "patch_note" => {
            let path = require_str(args, "path")?;
            let target = require_str(args, "target")?;
            let replacement = require_str(args, "replacement")?;
            let replace_all = args.get("replace_all").and_then(Value::as_bool).unwrap_or(false);
            let res = workspace.patch_note(path, target, replacement, replace_all)?;
            if let Some(p) = res.get("path").and_then(Value::as_str) {
                bridge.notify_disk_change("updated", p).await;
            }
            Ok(res)
        }
        "delete_note" => {
            let path = require_str(args, "path")?;
            let res = workspace.delete_note(path)?;
            if let Some(p) = res.get("deleted").and_then(Value::as_str) {
                bridge.notify_disk_change("deleted", p).await;
            }
            Ok(res)
        }
        "move_note" => {
            let from = require_str(args, "from")?;
            let to = require_str(args, "to")?;
            let res = workspace.move_note(from, to)?;
            if let Some(p) = res.get("to").and_then(Value::as_str) {
                bridge.notify_disk_change("moved", p).await;
            }
            Ok(res)
        }
        "search_notes" => {
            let query = require_str(args, "query")?;
            let use_regex = args.get("regex").and_then(Value::as_bool).unwrap_or(false);
            let case_sensitive = args.get("case_sensitive").and_then(Value::as_bool).unwrap_or(false);
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(40).min(200) as usize;
            workspace.search_notes(query, use_regex, case_sensitive, limit)
        }
        "list_tags" => workspace.list_tags(),
        "get_graph" => {
            let focus = args.get("focus_note").and_then(Value::as_str);
            workspace.get_graph(focus)
        }
        // To-Do lists (.awantodo)
        "todo_list_lists" => todo::list_lists(workspace.root()),
        "todo_get_tasks" => {
            let list = require_str(args, "list")?;
            let filter = args.get("filter").and_then(Value::as_str).unwrap_or("all");
            let today = args.get("today").and_then(Value::as_str);
            todo::get_tasks(workspace.root(), list, filter, today)
        }
        "todo_add_task" => {
            let list = require_str(args, "list")?;
            let title = require_str(args, "title")?;
            let priority = args.get("priority").and_then(Value::as_str);
            let due = args.get("due").and_then(Value::as_str);
            let important = args.get("important").and_then(Value::as_bool).unwrap_or(false);
            let notes = args.get("notes").and_then(Value::as_str);
            todo::add_task(workspace.root(), list, title, priority, due, important, notes)
        }
        "todo_set_done" => {
            let list = require_str(args, "list")?;
            let index = args.get("index").and_then(Value::as_u64).map(|n| n as usize);
            let title = args.get("title").and_then(Value::as_str);
            let done = args.get("done").and_then(Value::as_bool).unwrap_or(true);
            let done_at = args.get("done_at").and_then(Value::as_str);
            todo::set_done(workspace.root(), list, index, title, done, done_at)
        }
        "todo_create_list" => {
            let name = require_str(args, "name")?;
            let color = args.get("color").and_then(Value::as_str);
            let group = args.get("group").and_then(Value::as_str);
            todo::create_list(workspace.root(), name, color, group)
        }
        // Live UI control tools via WebSocket bridge
        "ui_get_state" => bridge.call_ui("get_state", json!({})).await,
        "ui_open_note" => {
            let path = require_str(args, "path")?;
            let mode = args.get("mode").and_then(Value::as_str).unwrap_or("visual");
            bridge.call_ui("open_note", json!({ "path": path, "mode": mode })).await
        }
        "ui_go_home" => bridge.call_ui("go_home", json!({})).await,
        "ui_control_graph" => bridge.call_ui("control_graph", args.clone()).await,
        "ui_refresh_workspace" => bridge.call_ui("refresh_workspace", json!({})).await,
        other => Err(format!("Unknown tool: {other}")),
    }
}

fn require_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("Missing required string argument: '{key}'"))
}

fn tool_definitions(read_only: bool) -> Value {
    let all = all_tool_definitions();
    if !read_only {
        return all;
    }
    let kept: Vec<Value> = all
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|tool| !tool.get("name").and_then(Value::as_str).map_or(false, is_write_tool))
        .collect();
    Value::Array(kept)
}

fn all_tool_definitions() -> Value {
    json!([
        {
            "name": "get_workspace_info",
            "description": "Get Awan Notes workspace root path, total notes, folders, and whether Awan Notes Web live UI bridge is connected.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "list_notes",
            "description": "List Markdown notes in the workspace with dates and tags, optionally filtered by folder or title query.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "folder": { "type": "string", "description": "Optional relative folder path filter." },
                    "query": { "type": "string", "description": "Optional substring filter on note title or path." },
                    "limit": { "type": "integer", "description": "Maximum number of notes to return (default 100, max 1000)." }
                }
            }
        },
        {
            "name": "read_note",
            "description": "Read a note's Markdown content along with its dates, tags, outgoing links, and backlinks.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Relative path of the note (e.g. 'Projects/Plan.md' or 'Plan')." }
                },
                "required": ["path"]
            }
        },
        {
            "name": "create_note",
            "description": "Create a new Markdown note on disk and update .awannotes/notes.json metadata.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Relative path for the new note." },
                    "content": { "type": "string", "description": "Initial Markdown content." },
                    "overwrite": { "type": "boolean", "description": "Set true to overwrite if the file already exists (default false)." }
                },
                "required": ["path"]
            }
        },
        {
            "name": "update_note",
            "description": "Replace, append to, or prepend to an existing Markdown note on disk.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Relative path of the note." },
                    "content": { "type": "string", "description": "Markdown text to write." },
                    "mode": { "type": "string", "enum": ["replace", "append", "prepend"], "description": "Write mode (default 'replace')." }
                },
                "required": ["path", "content"]
            }
        },
        {
            "name": "patch_note",
            "description": "Find and replace specific text inside an existing Markdown note without rewriting the whole file.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Relative path of the note." },
                    "target": { "type": "string", "description": "Exact text to find." },
                    "replacement": { "type": "string", "description": "Replacement text." },
                    "replace_all": { "type": "boolean", "description": "Replace all occurrences instead of only the first (default false)." }
                },
                "required": ["path", "target", "replacement"]
            }
        },
        {
            "name": "delete_note",
            "description": "Delete a Markdown note from disk and remove its entry from .awannotes/notes.json.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Relative path of the note to delete." }
                },
                "required": ["path"]
            }
        },
        {
            "name": "move_note",
            "description": "Move or rename a Markdown note while preserving its created_at date and UI metadata.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "from": { "type": "string", "description": "Current relative path." },
                    "to": { "type": "string", "description": "New relative path." }
                },
                "required": ["from", "to"]
            }
        },
        {
            "name": "search_notes",
            "description": "Search text or regex across all Markdown notes in the workspace.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Search text or regular expression." },
                    "regex": { "type": "boolean", "description": "Treat query as regex (default false)." },
                    "case_sensitive": { "type": "boolean", "description": "Case-sensitive match (default false)." },
                    "limit": { "type": "integer", "description": "Max matching files to return (default 40)." }
                },
                "required": ["query"]
            }
        },
        {
            "name": "list_tags",
            "description": "List all #tags used across workspace notes and which notes contain each tag.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "get_graph",
            "description": "Inspect the note connection graph (edges, isolated notes, missing wikilink targets, or neighbors of a specific note).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "focus_note": { "type": "string", "description": "Optional note path to inspect its direct connections." }
                }
            }
        },
        {
            "name": "ui_get_state",
            "description": "Get live UI state from the open Awan Notes Web browser tab (active note, editor mode, graph open status, workspace name).",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "ui_open_note",
            "description": "Open a specific note live in the Awan Notes Web editor.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Note relative path or title to open." },
                    "mode": { "type": "string", "enum": ["visual", "markdown", "preview"], "description": "Editor mode (default 'visual')." }
                },
                "required": ["path"]
            }
        },
        {
            "name": "ui_go_home",
            "description": "Switch Awan Notes Web live UI back to the Home (Beranda) view.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "ui_control_graph",
            "description": "Control the live 3D Neural Graph View in Awan Notes Web: open/close graph, focus a node, filter category, or adjust animation settings.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "open": { "type": "boolean", "description": "Open (true) or close (false) Graph View." },
                    "focus_note": { "type": "string", "description": "Optional note path or title to fly the 3D camera to." },
                    "category": { "type": "string", "enum": ["all", "connected", "isolated", "missing"], "description": "Highlight category filter." },
                    "auto_orbit": { "type": "boolean", "description": "Enable or disable auto-orbit rotation." },
                    "pulses_enabled": { "type": "boolean", "description": "Enable or disable neural pulse animation." },
                    "show_labels": { "type": "boolean", "description": "Show or hide node labels." },
                    "anim_speed": { "type": "number", "description": "Animation speed multiplier between 0.2 and 10.0." },
                    "fit": { "type": "boolean", "description": "Reset camera zoom to fit the whole graph." }
                }
            }
        },
        {
            "name": "ui_refresh_workspace",
            "description": "Trigger Awan Notes Web to reload notes from the local disk folder so external edits appear immediately.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "todo_list_lists",
            "description": "List the Awan To-Do lists and groups (id, name, color, group, number of open and done tasks). Use the list id or name in the other todo_* tools.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "todo_get_tasks",
            "description": "Read the tasks of one To-Do list with their number (index), title, done state, priority, due date, importance and notes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "list": { "type": "string", "description": "List id or name (from todo_list_lists)." },
                    "filter": { "type": "string", "enum": ["all", "open", "done", "today", "important"], "description": "'today' means open tasks due today or earlier. Default 'all'." },
                    "today": { "type": "string", "description": "Today's date as YYYY-MM-DD for the 'today' filter. Defaults to the server date (UTC unless AWAN_NOTES_UTC_OFFSET_MINUTES is set), so pass the user's local date when it matters." }
                },
                "required": ["list"]
            }
        },
        {
            "name": "todo_add_task",
            "description": "Add a task to a To-Do list in the Awan Notes format. It is placed first in the list. Convert words like 'tomorrow' to a real date before calling.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "list": { "type": "string", "description": "List id or name (from todo_list_lists)." },
                    "title": { "type": "string", "description": "Task title on a single line. Links to notes are written [Label](../Folder/Note.md)." },
                    "priority": { "type": "string", "enum": ["none", "low", "medium", "high"], "description": "Only set it when the user gave a priority." },
                    "due": { "type": "string", "description": "Due date YYYY-MM-DD (optionally 'YYYY-MM-DD HH:MM'). Only set it when the user gave a date." },
                    "important": { "type": "boolean", "description": "Mark as important (starred). Default false." },
                    "notes": { "type": "string", "description": "Optional task notes in Markdown, may span several lines." }
                },
                "required": ["list", "title"]
            }
        },
        {
            "name": "todo_set_done",
            "description": "Mark a task as done (or reopen it with done=false). Choose the task by index (from todo_get_tasks) or by title. Tasks are never deleted by this server.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "list": { "type": "string", "description": "List id or name (from todo_list_lists)." },
                    "index": { "type": "integer", "description": "Task number, starting at 1, as shown by the latest todo_get_tasks." },
                    "title": { "type": "string", "description": "Task title (exact, or a part of it that matches only one task). Used when 'index' is not given." },
                    "done": { "type": "boolean", "description": "true to complete (default), false to reopen." },
                    "done_at": { "type": "string", "description": "Completion time 'YYYY-MM-DD HH:MM'. Defaults to the server time (UTC unless AWAN_NOTES_UTC_OFFSET_MINUTES is set), so pass the user's local time when it matters." }
                },
                "required": ["list"]
            }
        },
        {
            "name": "todo_create_list",
            "description": "Create a new, empty To-Do list with a valid id, position and color. Refuses a name that already exists. Groups are not created by this server.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "List name." },
                    "color": { "type": "string", "description": "Hex color like #3b93f8 (the Awan blue, default)." },
                    "group": { "type": "string", "description": "Optional existing group id or name." }
                },
                "required": ["name"]
            }
        }
    ])
}
