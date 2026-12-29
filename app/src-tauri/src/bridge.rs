// Local HTTP bridge for the Chrome extension (port 47820).
// The extension long-polls for commands; Rust sends browser commands and waits
// for the result.
use crate::model::BRIDGE_PORT;
use axum::{
    extract::{Query, State},
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{oneshot, Notify};

pub struct Bridge {
    pub conn_id: Mutex<Option<String>>,
    pub last_seen: Mutex<Option<Instant>>,
    pub queue: Mutex<VecDeque<Value>>,
    pub pending: Mutex<HashMap<String, oneshot::Sender<Result<Value, String>>>>,
    pub notify: Notify,
}

impl Bridge {
    pub fn new() -> Self {
        Self {
            conn_id: Mutex::new(None),
            last_seen: Mutex::new(None),
            queue: Mutex::new(VecDeque::new()),
            pending: Mutex::new(HashMap::new()),
            notify: Notify::new(),
        }
    }

    pub fn is_connected(&self) -> bool {
        let has_conn = self.conn_id.lock().unwrap().is_some();
        let fresh = self
            .last_seen
            .lock()
            .unwrap()
            .map(|t| t.elapsed() < Duration::from_secs(40))
            .unwrap_or(false);
        has_conn && fresh
    }
}

pub async fn serve(bridge: Arc<Bridge>) {
    let router = Router::new()
        .route("/extension/register", post(register))
        .route("/extension/poll", get(poll))
        .route("/extension/result", post(result))
        .route("/extension/status", get(status))
        .with_state(bridge);
    let addr = format!("127.0.0.1:{BRIDGE_PORT}");
    match tokio::net::TcpListener::bind(&addr).await {
        Ok(listener) => {
            if let Err(e) = axum::serve(listener, router).await {
                eprintln!("[bridge] server stopped: {e}");
            }
        }
        Err(e) => eprintln!("[bridge] could not bind {addr}: {e}"),
    }
}

async fn register(State(bridge): State<Arc<Bridge>>, Json(body): Json<Value>) -> Json<Value> {
    let id = uuid::Uuid::new_v4().to_string();
    *bridge.conn_id.lock().unwrap() = Some(id.clone());
    *bridge.last_seen.lock().unwrap() = Some(Instant::now());
    bridge.queue.lock().unwrap().clear();
    eprintln!(
        "[bridge] extension registered: {} {}",
        body.get("client").and_then(|v| v.as_str()).unwrap_or("?"),
        body.get("version").and_then(|v| v.as_str()).unwrap_or("?")
    );
    Json(json!({"ok": true, "connection_id": id}))
}

async fn poll(
    State(bridge): State<Arc<Bridge>>,
    Query(params): Query<HashMap<String, String>>,
) -> Json<Value> {
    let id = params.get("connection_id").cloned().unwrap_or_default();
    let valid = bridge
        .conn_id
        .lock()
        .unwrap()
        .as_deref()
        .map(|c| c == id)
        .unwrap_or(false);
    if !valid {
        return Json(json!({"command": null, "error": "unknown connection_id"}));
    }
    *bridge.last_seen.lock().unwrap() = Some(Instant::now());
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(cmd) = bridge.queue.lock().unwrap().pop_front() {
            return Json(json!({"command": cmd}));
        }
        let now = Instant::now();
        if now >= deadline {
            return Json(json!({"command": null}));
        }
        let wait = (deadline - now).min(Duration::from_millis(500));
        let _ = tokio::time::timeout(wait, bridge.notify.notified()).await;
        *bridge.last_seen.lock().unwrap() = Some(Instant::now());
    }
}

async fn result(State(bridge): State<Arc<Bridge>>, Json(body): Json<Value>) -> Json<Value> {
    *bridge.last_seen.lock().unwrap() = Some(Instant::now());
    let id = body.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let sender = bridge.pending.lock().unwrap().remove(&id);
    if let Some(tx) = sender {
        let ok = body.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
        if ok {
            let data = body.get("data").cloned().unwrap_or_else(|| json!({}));
            let _ = tx.send(Ok(data));
        } else {
            let err = body
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("browser command failed")
                .to_string();
            let _ = tx.send(Err(err));
        }
        Json(json!({"ok": true}))
    } else {
        Json(json!({"ok": false, "error": "unknown command id"}))
    }
}

async fn status(State(bridge): State<Arc<Bridge>>) -> Json<Value> {
    Json(json!({"connected": bridge.is_connected()}))
}

/// Queue a browser command for the extension and wait for its result.
pub async fn send_command(
    bridge: &Bridge,
    command: &str,
    args: &Value,
) -> Result<Value, String> {
    if !bridge.is_connected() {
        return Err("The browser extension is not connected.".into());
    }
    let id = uuid::Uuid::new_v4().to_string();
    let (tx, rx) = oneshot::channel();
    bridge.pending.lock().unwrap().insert(id.clone(), tx);
    bridge.queue.lock().unwrap().push_back(json!({
        "id": id,
        "command": command,
        "args": if args.is_object() { args.clone() } else { json!({}) },
    }));
    bridge.notify.notify_waiters();
    match tokio::time::timeout(Duration::from_secs(12), rx).await {
        Ok(Ok(res)) => res,
        Ok(Err(_)) => Err("The browser command was cancelled.".into()),
        Err(_) => {
            bridge.pending.lock().unwrap().remove(&id);
            Err("The browser extension did not answer in time.".into())
        }
    }
}

pub fn status_now(bridge: &Bridge) -> Value {
    json!({
        "connected": bridge.is_connected(),
        "last_seen": bridge.last_seen.lock().unwrap().map(|t| t.elapsed().as_secs()),
    })
}
