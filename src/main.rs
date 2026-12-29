// The tool list is one large json! literal (30 tools), which needs more than the default macro recursion depth.
#![recursion_limit = "512"]

mod bridge;
mod links;
mod mcp;
mod settings;
mod todo;
mod workspace;

use std::env;
use std::path::PathBuf;

use tokio::io::{self, AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::bridge::UiBridge;
use crate::mcp::{handle_request, JsonRpcRequest, JsonRpcResponse};
use crate::workspace::Workspace;

// Returns the workspace folder, the live-UI bridge port and whether the server is read-only
// (`--read-only`, or AWAN_NOTES_READ_ONLY set to 1/true/yes).
fn parse_args() -> (PathBuf, u16, bool) {
    let mut workspace = env::var("AWAN_NOTES_WORKSPACE").ok().map(PathBuf::from);
    let mut ws_port: u16 = env::var("AWAN_NOTES_MCP_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(9123);
    let mut read_only = env::var("AWAN_NOTES_READ_ONLY")
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false);

    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--read-only" => read_only = true,
            "--workspace" | "-w" => {
                if let Some(val) = args.next() {
                    workspace = Some(PathBuf::from(val));
                }
            }
            "--ws-port" | "-p" => {
                if let Some(val) = args.next() {
                    if let Ok(port) = val.parse::<u16>() {
                        ws_port = port;
                    }
                }
            }
            _ => {}
        }
    }

    let root = workspace.unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    (root, ws_port, read_only)
}

#[tokio::main]
async fn main() {
    let (root, ws_port, read_only) = parse_args();
    eprintln!(
        "[awan-notes-mcp] Starting MCP server (stdio) for workspace: {}{}",
        root.display(),
        if read_only { " (read-only)" } else { "" }
    );

    let workspace = Workspace::new(root).with_read_only(read_only);
    let bridge = UiBridge::new(ws_port);
    bridge.spawn_server();

    let stdin = BufReader::new(io::stdin());
    let mut lines = stdin.lines();
    let mut stdout = io::stdout();

    while let Ok(Some(line)) = lines.next_line().await {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<JsonRpcRequest>(trimmed) {
            Ok(req) => handle_request(req, &workspace, &bridge).await,
            Err(err) => Some(JsonRpcResponse::err(
                serde_json::Value::Null,
                -32700,
                format!("Parse error: {err}"),
            )),
        };

        if let Some(resp) = response {
            if let Ok(mut serialized) = serde_json::to_string(&resp) {
                serialized.push('\n');
                if stdout.write_all(serialized.as_bytes()).await.is_err() {
                    break;
                }
                let _ = stdout.flush().await;
            }
        }
    }
}
