use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot, Mutex};

#[derive(Debug, Serialize)]
struct OutgoingCommand {
    id: u64,
    action: String,
    params: Value,
}

#[derive(Debug, Deserialize)]
struct IncomingResponse {
    id: Option<u64>,
    ok: Option<bool>,
    result: Option<Value>,
    error: Option<String>,
}

struct BridgeInner {
    next_id: AtomicU64,
    client_tx: Mutex<Option<mpsc::UnboundedSender<String>>>,
    pending: Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>,
    port: u16,
}

#[derive(Clone)]
pub struct UiBridge {
    inner: Arc<BridgeInner>,
}

impl UiBridge {
    pub fn new(port: u16) -> Self {
        Self {
            inner: Arc::new(BridgeInner {
                next_id: AtomicU64::new(1),
                client_tx: Mutex::new(None),
                pending: Mutex::new(HashMap::new()),
                port,
            }),
        }
    }

    pub fn port(&self) -> u16 {
        self.inner.port
    }

    pub async fn is_connected(&self) -> bool {
        self.inner.client_tx.lock().await.is_some()
    }

    pub fn spawn_server(&self) {
        if self.inner.port == 0 {
            return;
        }
        let bridge = self.clone();
        let addr = SocketAddr::from(([127, 0, 0, 1], self.inner.port));
        tokio::spawn(async move {
            let app = Router::new()
                .route("/ws", get(ws_handler))
                .route("/health", get(|| async { "ok" }))
                .with_state(bridge);
            match tokio::net::TcpListener::bind(addr).await {
                Ok(listener) => {
                    eprintln!("[awan-notes-mcp] WebSocket UI bridge listening on ws://{addr}/ws");
                    if let Err(err) = axum::serve(listener, app).await {
                        eprintln!("[awan-notes-mcp] WebSocket UI bridge error: {err}");
                    }
                }
                Err(err) => {
                    eprintln!(
                        "[awan-notes-mcp] Could not bind UI bridge on ws://{addr}/ws ({err}); disk tools remain active."
                    );
                }
            }
        });
    }

    pub async fn call_ui(&self, action: &str, params: Value) -> Result<Value, String> {
        let tx = {
            let guard = self.inner.client_tx.lock().await;
            guard.clone()
        };
        let Some(tx) = tx else {
            return Err(format!(
                "Awan Notes Web is not connected to ws://127.0.0.1:{}/ws. Open Awan Notes Web in your browser to enable live UI control.",
                self.inner.port
            ));
        };

        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let (resp_tx, resp_rx) = oneshot::channel();
        self.inner.pending.lock().await.insert(id, resp_tx);

        let payload = serde_json::to_string(&OutgoingCommand {
            id,
            action: action.to_string(),
            params,
        })
        .map_err(|e| format!("Failed to serialize UI command: {e}"))?;

        if tx.send(payload).is_err() {
            self.inner.pending.lock().await.remove(&id);
            return Err("Lost WebSocket connection to Awan Notes Web.".to_string());
        }

        match tokio::time::timeout(Duration::from_secs(5), resp_rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err("UI bridge channel closed before response.".to_string()),
            Err(_) => {
                self.inner.pending.lock().await.remove(&id);
                Err("Timed out waiting for Awan Notes Web UI response.".to_string())
            }
        }
    }

    /// Fire-and-forget notification so Awan Notes Web refreshes disk state after AI edits.
    pub async fn notify_disk_change(&self, event: &str, path: &str) {
        let tx = self.inner.client_tx.lock().await.clone();
        if let Some(tx) = tx {
            let msg = json!({
                "notify": "disk_changed",
                "event": event,
                "path": path
            });
            if let Ok(serialized) = serde_json::to_string(&msg) {
                let _ = tx.send(serialized);
            }
        }
    }
}

fn is_allowed_origin(origin: &str, extra_allowed: &str) -> bool {
    let trimmed = origin.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("http://")
        .or_else(|| lower.strip_prefix("https://"));
    if let Some(host_port) = rest {
        if !host_port.contains('/') {
            let is_local = host_port == "localhost"
                || host_port.starts_with("localhost:")
                || host_port == "127.0.0.1"
                || host_port.starts_with("127.0.0.1:")
                || host_port == "[::1]"
                || host_port.starts_with("[::1]:");
            if is_local {
                return true;
            }
        }
    }
    extra_allowed
        .split(',')
        .map(|item| item.trim().trim_end_matches('/'))
        .filter(|item| !item.is_empty())
        .any(|allowed| allowed.eq_ignore_ascii_case(trimmed))
}

fn validate_origin_header(headers: &HeaderMap, extra_allowed: &str) -> Result<(), &'static str> {
    if let Some(raw_origin) = headers.get("origin") {
        let Ok(origin) = raw_origin.to_str() else {
            return Err("Invalid Origin header");
        };
        if !is_allowed_origin(origin, extra_allowed) {
            return Err("Origin not allowed");
        }
    }
    Ok(())
}

async fn ws_handler(
    headers: HeaderMap,
    ws: WebSocketUpgrade,
    State(bridge): State<UiBridge>,
) -> Response {
    let extra = std::env::var("AWAN_MCP_ALLOWED_ORIGINS").unwrap_or_default();
    if let Err(reason) = validate_origin_header(&headers, &extra) {
        eprintln!("[awan-notes-mcp] Rejected WebSocket connection: {reason}");
        return (StatusCode::FORBIDDEN, reason).into_response();
    }
    ws.on_upgrade(move |socket| handle_socket(socket, bridge))
        .into_response()
}

async fn handle_socket(mut socket: WebSocket, bridge: UiBridge) {
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    {
        let mut guard = bridge.inner.client_tx.lock().await;
        *guard = Some(tx);
    }
    eprintln!("[awan-notes-mcp] Awan Notes Web connected to UI bridge");

    loop {
        tokio::select! {
            Some(outbound) = rx.recv() => {
                if socket.send(Message::Text(outbound.into())).await.is_err() {
                    break;
                }
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        if let Ok(resp) = serde_json::from_str::<IncomingResponse>(&text) {
                            if let Some(id) = resp.id {
                                if let Some(waiter) = bridge.inner.pending.lock().await.remove(&id) {
                                    let outcome = if resp.ok.unwrap_or(false) {
                                        Ok(resp.result.unwrap_or(Value::Null))
                                    } else {
                                        Err(resp.error.unwrap_or_else(|| "UI action failed".to_string()))
                                    };
                                    let _ = waiter.send(outcome);
                                }
                            }
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        let _ = socket.send(Message::Pong(payload)).await;
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(_)) => break,
                    _ => {}
                }
            }
        }
    }

    {
        let mut guard = bridge.inner.client_tx.lock().await;
        *guard = None;
    }
    let mut pending = bridge.inner.pending.lock().await;
    for (_, waiter) in pending.drain() {
        let _ = waiter.send(Err("Awan Notes Web disconnected.".to_string()));
    }
    eprintln!("[awan-notes-mcp] Awan Notes Web disconnected from UI bridge");
}

#[cfg(test)]
mod tests {
    use super::{is_allowed_origin, validate_origin_header};
    use axum::http::{HeaderMap, HeaderValue};

    #[test]
    fn allows_localhost_and_configured_origins_only() {
        assert!(is_allowed_origin("http://127.0.0.1:8080", ""));
        assert!(is_allowed_origin("http://localhost:8080", ""));
        assert!(is_allowed_origin("https://localhost", ""));
        assert!(!is_allowed_origin("https://evil.example.com", ""));
        assert!(!is_allowed_origin("http://localhost.evil.com", ""));
        assert!(is_allowed_origin(
            "https://notes.example.com",
            "https://notes.example.com, https://staging.example.com"
        ));
    }

    #[test]
    fn rejects_non_utf8_and_disallowed_origin_headers() {
        let empty = HeaderMap::new();
        assert!(validate_origin_header(&empty, "").is_ok());

        let mut bad_utf8 = HeaderMap::new();
        bad_utf8.insert("origin", HeaderValue::from_bytes(&[0xFF, 0xFE]).expect("header bytes"));
        assert!(validate_origin_header(&bad_utf8, "").is_err());

        let mut evil = HeaderMap::new();
        evil.insert("origin", HeaderValue::from_static("https://evil.example.com"));
        assert!(validate_origin_header(&evil, "").is_err());
    }
}
