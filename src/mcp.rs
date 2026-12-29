use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::bridge::UiBridge;
use crate::links;
use crate::settings;
use crate::todo;
use crate::workspace::Workspace;

/// What an agent must know to write notes that Awan Notes renders correctly. Sent once in the `initialize` reply (`instructions`);
/// keep it in step with the awan-notes skill (apps/web/assets/skills/awan-notes/SKILL.md) and the Chat AI prompt.
const FORMAT_GUIDE: &str = r###"Awan Notes notes are GitHub Flavored Markdown with a few app-specific blocks. Follow these formats exactly; unknown lines make a card show as plain code.

Text: **bold**, *italic*, ~~strike~~, <u>underline</u> (no Markdown for it), `inline code`, fenced code with a language, > quote, --- rule, lists with "- " and "1. ", tasks "- [ ]" and "- [x]", hard line break = two trailing spaces. Tags are #name inside text. Dates are ISO (2026-12-21). Do not add a "# Title" heading: the file name is the title.
Tables: GFM pipe tables; line break inside a cell is <br>, literal pipe is \|. HTML <table> with colspan/rowspan only when cells are merged.
Links: notes use [Label](relative/path.md) (%20 for spaces); other files [name.pdf](./name.pdf); never write new [[wikilinks]]. Images ![alt|300|center](path) (width px and left/center/right optional; default is half width). YouTube: ![Title](https://www.youtube.com/watch?v=ID).
Properties: simple YAML front matter between --- lines at the very top (key: value, lists [a, b], true/false, YYYY-MM-DD); never change existing front matter unasked.

Cards (each in its own fence with blank lines around; never two in one fence; never imitate a card with headings or lists):
```awan-recipe
@title: Bakso Sapi
@servings: 6
@prep: 20
@cook: 30
@level: easy
ingredients:
- 500 gr | daging sapi giling
## Kuah
- 1 liter | air
steps:
1. Campur dan uleni adonan.
2. Bulatkan dan rebus sampai mengapung.
tips:
- Pakai air es agar kenyal.
```
awan-recipe: header keys each at most once: @title, @servings (1-99), @prep and @cook (whole minutes, no unit), @level (easy|medium|hard), optional @width. Sections ingredients:, steps:, tips: (each once). Ingredient "- amount | name" or "- name", "## Group" starts a group, no "|" inside amount or name. A recipe request ALWAYS uses awan-recipe, never awan-card.
awan-card: optional "@title: ..." then free "Name: value" lines (text, list [a, b], number, true/false, ISO date). Not for recipes.
awan-bio: one "key: value" per line; keys only full_name, nickname (list), relationship (list), birth_place, birth_date, phone (list), email (list), address, occupation, website, facebook, instagram, x, tiktok, youtube, dribbble (social accounts: handle or URL), notes. Personal data: create only when asked.
awan-map: one JSON object {"locations":[{"name":"Monas","latitude":-6.1754,"longitude":106.8272,"visited":false,"notes":""}]}; only "locations" (and optional "width" 20-100) at top level; each place only name, latitude, longitude (numbers), google_maps_url (text or null), marker_color (#rrggbb), visited, notes.
awan-canvas: one valid JSON object {"v":1,"height":380,"items":[{"id":"a1","x":20,"y":24,"w":340,"content":"**Idea**\n\n- one"}]}; v is 1, height 220-2400, w 160-2400, unique ids, content is Markdown as a JSON string.
Diagram (flowchart): a fence whose language is mermaid, standard Mermaid text that GitHub and Obsidian draw too. Flowchart: first line "flowchart TD" (or LR, RL, BT; "graph" also works), then nodes and links, for example A[Start] --> B{Choice}, B -->|Yes| C[Do it], B -->|No| D((End)). Shapes: A[box] A(rounded) A([stadium]) A[[subroutine]] A[(database)] A((circle)) A{decision} A{{hexagon}}; text with symbols goes in quotes A["like this"], line break <br/>. Links: --> --- -.-> ==> with a label |text| or -- text -->; chains A --> B --> C; subgraph id [Title] ... end; classDef/style with fill, stroke, color. A line that cannot be read makes the diagram show as code. Other kinds go in the same ```mermaid fence, the first line names the kind, and only these forms are drawn:
- stateDiagram-v2: [*] --> Idle, Idle --> Active : label, state "Long name" as id, state X <<choice>>, state X { ... }.
- sequenceDiagram: participant A as Alice, A->>B: text (also -->>, ->, -->, -x, -)), A->>+B: text and B-->>-A: text, Note over A,B: text, blocks loop X / alt X + else Y / opt / par + and / break / critical + option closed by end, autonumber.
- classDiagram: class Name { +String field  +method() void }, <<interface>> inside, relations A <|-- B, A *-- B, A o-- B, A --> B, A -- B, A ..> B, A <|.. B (spaces around the arrow, optional "1" counts and : label).
- erDiagram: A ||--o{ B : label (ends ||, |o or o|, }| or |{, }o or o{; -- solid, .. dashed), entity blocks A { string name PK }.
- requirementDiagram: requirement name { id: 1 text: t risk: high verifymethod: test } (also functionalRequirement, interfaceRequirement, performanceRequirement, physicalRequirement, designConstraint), element name { type: x }, a - satisfies -> b (contains, copies, derives, satisfies, verifies, refines, traces).
- C4Context, C4Container, C4Component: Person(id, "Label", "Descr"), System, System_Ext, SystemDb, Container(id, "Label", "Tech", "Descr"), Component, System_Boundary(id, "Label") { ... }, Rel(a, b, "label", "tech"), title X.
- block-beta: columns 3, a["Label"] b:2 space, block:id:2 ... end, a --> b.
- architecture-beta: group id(cloud)[Label], service id(database)[Label] in group (icons cloud, database, disk, internet, server), links a:R -- L:b (sides T B L R, < and > for arrows).
- gantt: dateFormat YYYY-MM-DD, title X, section X, tasks Name :done, id, 2026-01-05, 5d or Name :after id, 3d (tags done, active, crit, milestone; durations in d or w).
- timeline: title X, section X, 2024 : event : event.
- journey: title X, section X, Task: 5: Actor, Actor (score 1 to 5).
- kanban: columns id[Title] with cards indented under them id[Text] @{ assigned: 'x', ticket: 'y', priority: 'High' }.
- mindmap: indentation tree with one root such as root((text)); shapes id[text] id(text) id((text)) id))text(( id)text( id{{text}}; icons ::icon(name) allowed, no classes.
- pie: pie showData, title X, "Label" : 40.
- quadrantChart: title, x-axis Low --> High, y-axis Low --> High, quadrant-1 to quadrant-4 text, Point: [0.3, 0.6].
- xychart-beta (or xychart-beta horizontal): title "X", x-axis "Title" [a, b, c], y-axis "Title" 0 --> 100, bar [1, 2, 3], line [1, 2, 3].
- radar-beta: title, axis a["A"], b["B"], c["C"], curve x["Name"]{1, 2, 3}, max 100, min 0, ticks 5, graticule circle or polygon, showLegend true or false.
- treemap-beta: quoted names with indentation, leaves "Leaf": 12.
- sankey-beta: lines source,target,value (a "%% source,target,value" comment first).
- packet-beta: title X, 0-15: "Field", 16: "Flag".
- gitGraph: commit, commit id: "x" tag: "v1" type: HIGHLIGHT, branch name, checkout name, merge name, cherry-pick id: "x".
- Extra syntax that is read: gantt after a b (several ids), packet +16: "Field" (relative bits), architecture junction id, class note for Class "text", state note right of X : text, mindmap ::icon(name), quadrant Point:::cls: [x, y] radius: 9 and classDef cls color: #ff3300, treemap "Name":::cls and classDef cls fill:#f96,stroke:#333;, block shapes id(("x")) id[("x")] id<["x"]>(down) and style id fill:#969, flowchart Id@{ shape: cyl, label: "Text" }.
- usecase-beta: actor A("Name"), Case("Text"), systemBoundary "Name" ... end, A --> Case, A -- "label" --> B.
- venn-beta: title "X", set A["Label"]:10, union A,B["Label"], text id["Text"] under a set or union, style A fill:skyblue.
- ishikawa-beta: first line is the problem, then indented categories and causes.
- cynefin-beta: title X, complex / complicated / clear / chaotic / confusion followed by quoted items, complex --> complicated : "label".
- treeview-beta: indented names (a trailing / marks a folder).
- json, yaml, eventmodeling, wardley-beta, railroad-beta (also railroad-ebnf-beta, railroad-abnf-beta, railroad-peg-beta): only drawn and edited as code; write the official Mermaid syntax.
For any kind a title goes in front matter and the visual editor keeps its own data in the single "%% awan-layout" line. A line "%% awan-layout {...}" at the end stores positions dragged in the app: leave it exactly as it is when editing a diagram, and never write one yourself. A diagram title goes in Mermaid front matter inside the fence (three dashes, "title: Name", three dashes, then the flowchart line); the app shows it as the diagram name ("Flowchart" when there is none). Other front matter keys or other comments make the app edit that diagram as code only.
awan-todo: "list: <list id>" (+ optional "done: hide") shows a live To-Do list; the id is the list file name in .awantodo without .md. Tasks are not stored in the note; use the todo_* tools for them.
awan-encrypted and "awan-encrypted:" values are encrypted text: never read, guess, copy, rewrite or create them."###;

// Tools that change files. In read-only mode (`--read-only`) they are hidden from the tool list and refused.
const WRITE_TOOLS: [&str; 15] = [
    "create_note",
    "update_note",
    "patch_note",
    "delete_note",
    "move_note",
    "todo_add_task",
    "todo_set_done",
    "todo_update_task",
    "todo_delete_task",
    "todo_create_list",
    "todo_delete_list",
    "links_create",
    "links_update",
    "links_delete",
    "settings_update",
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
                "instructions": FORMAT_GUIDE,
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
        "todo_update_task" => {
            let list = require_str(args, "list")?;
            let index = args.get("index").and_then(Value::as_u64).map(|n| n as usize);
            let title = args.get("title").and_then(Value::as_str);
            let new_title = args.get("new_title").and_then(Value::as_str);
            let priority = args.get("priority").and_then(Value::as_str);
            let due = args.get("due").and_then(Value::as_str);
            let important = args.get("important").and_then(Value::as_bool);
            let notes = args.get("notes").and_then(Value::as_str);
            todo::update_task(
                workspace.root(),
                list,
                index,
                title,
                new_title,
                priority,
                due,
                important,
                notes,
            )
        }
        "todo_delete_task" => {
            let list = require_str(args, "list")?;
            let index = args.get("index").and_then(Value::as_u64).map(|n| n as usize);
            let title = args.get("title").and_then(Value::as_str);
            todo::delete_task(workspace.root(), list, index, title)
        }
        "todo_delete_list" => {
            let list = require_str(args, "list")?;
            todo::delete_list(workspace.root(), list)
        }
        // Links (.awanlinks)
        "links_list" => {
            let query = args.get("query").and_then(Value::as_str);
            let status = args.get("status").and_then(Value::as_str);
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(50).min(200) as usize;
            links::list_links(workspace.root(), query, status, limit)
        }
        "links_create" => {
            let title = args.get("title").and_then(Value::as_str);
            let url = args.get("url").and_then(Value::as_str);
            let description = args.get("description").and_then(Value::as_str);
            let note = args.get("note").and_then(Value::as_str);
            let status = args.get("status").and_then(Value::as_str);
            links::create_link(workspace.root(), title, url, description, note, status)
        }
        "links_update" => {
            let id = require_str(args, "id")?;
            let title = args.get("title").and_then(Value::as_str);
            let description = args.get("description").and_then(Value::as_str);
            let status = args.get("status").and_then(Value::as_str);
            let note = args.get("note").and_then(Value::as_str);
            links::update_link(workspace.root(), id, title, description, status, note)
        }
        "links_delete" => {
            let id = require_str(args, "id")?;
            links::delete_link(workspace.root(), id)
        }
        // Workspace settings (.awannotes/settings.json)
        "settings_get" => settings::get_settings(workspace.root()),
        "settings_update" => settings::update_settings(workspace.root(), args),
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
            "description": "Create a new Markdown note on disk and update .awannotes/notes.json metadata. Awan Notes renders fenced blocks as cards (awan-recipe, awan-card, awan-bio, awan-map, awan-canvas) and ```mermaid flowcharts as diagrams; copy their formats exactly from the server instructions and never invent keys, because an unknown line turns the whole card into plain code.",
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
            "description": "Replace, append to, or prepend to an existing Markdown note on disk. Awan Notes renders fenced blocks as cards: for a recipe use ```awan-recipe with header lines @title, @servings (1-99), @prep and @cook (whole minutes), @level (easy|medium|hard), then sections 'ingredients:' ('- amount | name', '## Group' for groups), 'steps:' ('1. text') and 'tips:' ('- text'); never invent other keys (unknown lines make the block show as plain code). Other blocks: awan-card (@title then 'Name: value' lines), awan-bio, awan-map (JSON). Full formats are in the awan-notes skill.",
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
        },
        {
            "name": "todo_update_task",
            "description": "Update an existing task's title, priority, due date, importance, or notes inside a To-Do list.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "list": { "type": "string", "description": "List id or name." },
                    "index": { "type": "integer", "description": "1-based task index from todo_get_tasks." },
                    "title": { "type": "string", "description": "Current task title to match when index is not provided." },
                    "new_title": { "type": "string", "description": "Optional replacement title." },
                    "priority": { "type": "string", "enum": ["none", "low", "medium", "high"], "description": "Optional new priority." },
                    "due": { "type": "string", "description": "Optional due date (YYYY-MM-DD or YYYY-MM-DD HH:MM), or empty string to clear." },
                    "important": { "type": "boolean", "description": "Optional importance flag." },
                    "notes": { "type": "string", "description": "Optional task notes (empty string clears notes)." }
                },
                "required": ["list"]
            }
        },
        {
            "name": "todo_delete_task",
            "description": "Permanently delete a task from a To-Do list. Confirm with the user before deleting.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "list": { "type": "string", "description": "List id or name." },
                    "index": { "type": "integer", "description": "1-based task index from todo_get_tasks." },
                    "title": { "type": "string", "description": "Task title to match when index is not provided." }
                },
                "required": ["list"]
            }
        },
        {
            "name": "todo_delete_list",
            "description": "Permanently delete a To-Do list file and all tasks inside it. Confirm with the user before deleting.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "list": { "type": "string", "description": "List id or name to delete." }
                },
                "required": ["list"]
            }
        },
        {
            "name": "links_list",
            "description": "List or search saved links in .awanlinks/.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Optional keyword filter across title, url, source, description, and note." },
                    "status": { "type": "string", "enum": ["all", "open", "closed"], "description": "Filter by link status (default: all)." },
                    "limit": { "type": "integer", "description": "Maximum number of links to return (default: 50, max: 200)." }
                }
            }
        },
        {
            "name": "links_create",
            "description": "Create a new saved link in .awanlinks/.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "Title of the saved link." },
                    "url": { "type": "string", "description": "Optional URL of the link." },
                    "description": { "type": "string", "description": "Optional short description." },
                    "note": { "type": "string", "description": "Optional personal note stored under ## Note." },
                    "status": { "type": "string", "enum": ["open", "closed"], "description": "Initial status (default: open)." }
                }
            }
        },
        {
            "name": "links_update",
            "description": "Update an existing saved link (title, description, status, or note) in .awanlinks/.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "Link id from links_list." },
                    "title": { "type": "string", "description": "Optional new title." },
                    "description": { "type": "string", "description": "Optional new description." },
                    "status": { "type": "string", "enum": ["open", "closed"], "description": "Optional new status." },
                    "note": { "type": "string", "description": "Optional new personal note." }
                },
                "required": ["id"]
            }
        },
        {
            "name": "links_delete",
            "description": "Permanently delete a saved link from .awanlinks/. Confirm with the user before deleting.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "Link id from links_list." }
                },
                "required": ["id"]
            }
        },
        {
            "name": "settings_get",
            "description": "Read workspace settings from .awannotes/settings.json (API keys and secrets are never exposed).",
            "inputSchema": {
                "type": "object",
                "properties": {}
            }
        },
        {
            "name": "settings_update",
            "description": "Update workspace settings in .awannotes/settings.json (API keys and secrets cannot be modified here).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "language": { "type": "string", "enum": ["en", "id"], "description": "UI language." },
                    "fontSize": { "type": "integer", "description": "Editor font size in px (12 to 24)." },
                    "lineHeight": { "type": "integer", "description": "Editor line height percentage (60 to 240)." },
                    "readableWidth": { "type": "boolean", "description": "Limit editor line width for readability." },
                    "wrap": { "type": "boolean", "description": "Wrap long lines in editor." },
                    "spellcheck": { "type": "boolean", "description": "Enable browser spellcheck in editor." },
                    "showToolbar": { "type": "boolean", "description": "Show editor formatting toolbar." },
                    "defaultList": { "type": "boolean", "description": "Use list view by default on Home." },
                    "showHomePreview": { "type": "boolean", "description": "Show note preview excerpts on Home." },
                    "aiProvider": { "type": "string", "enum": ["claude", "deepseek"], "description": "Active AI chat provider." },
                    "claudeModel": { "type": "string", "description": "Claude model identifier." },
                    "deepseekModel": { "type": "string", "description": "DeepSeek model identifier." },
                    "deepseekBaseUrl": { "type": "string", "description": "DeepSeek API base URL (https:// or http://localhost)." }
                }
            }
        }
    ])
}
