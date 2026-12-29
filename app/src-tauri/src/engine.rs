// Engine (Python sidecar) management and HTTP client.
use crate::capture;
use crate::model::{emit_state, Shared, ENGINE_PORT};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use tauri::Manager;

pub fn app_support_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Sidekick")
}

pub fn find_engine_dir(app: &tauri::AppHandle) -> Option<PathBuf> {
    if cfg!(debug_assertions) {
        let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../engine");
        if dev.join("server.py").is_file() {
            return Some(dev.canonicalize().unwrap_or(dev));
        }
    }
    let res = app.path().resource_dir().ok()?;
    for cand in [
        res.join("engine"),
        res.join("_up_").join("engine"),
        res.join("resources").join("engine"),
    ] {
        if cand.join("server.py").is_file() {
            return Some(cand);
        }
    }
    None
}

fn run_bootstrap(engine_dir: &Path, support: &Path) -> Result<PathBuf, String> {
    let base = capture::check_engine_python()
        .ok_or_else(|| "No Python 3.9 or newer found. Install Python 3 or set SIDEKICK_PYTHON.".to_string())?;
    let script = engine_dir.join("bootstrap.py");
    let out = Command::new(&base)
        .arg(&script)
        .arg("--app-dir")
        .arg(engine_dir)
        .env("SIDEKICK_APP_SUPPORT", support)
        .output()
        .map_err(|e| format!("Could not run Python: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let tail: Vec<&str> = stderr.lines().rev().take(3).collect();
        return Err(format!("Engine setup failed: {}", tail.into_iter().rev().collect::<Vec<_>>().join(" | ")));
    }
    let py = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if py.is_empty() {
        return Err("Engine setup did not return a Python path.".into());
    }
    Ok(PathBuf::from(py))
}

fn set_engine_error(app: &tauri::AppHandle, message: String) {
    let shared = app.state::<Shared>();
    {
        let mut e = shared.engine.lock().unwrap();
        e.running = false;
        e.ready = false;
        e.error = Some(message);
    }
    emit_state(app, &shared);
}

fn kill_pid(pid: u32) {
    let _ = Command::new("kill").arg("-9").arg(pid.to_string()).status();
}

fn engine_pid_path(support: &Path) -> PathBuf {
    support.join("logs").join("engine.pid")
}

fn parse_pids(out: &str) -> Vec<u32> {
    out.split_whitespace()
        .filter_map(|s| s.parse::<u32>().ok())
        .collect()
}

/// PIDs of every process listening on the engine port.
fn listener_pids() -> Vec<u32> {
    let args = ["-nP", "-tiTCP:47821", "-sTCP:LISTEN"];
    let out = Command::new("lsof")
        .args(args)
        .output()
        .or_else(|_| Command::new("/usr/sbin/lsof").args(args).output());
    match out {
        Ok(o) => parse_pids(&String::from_utf8_lossy(&o.stdout)),
        Err(_) => Vec::new(),
    }
}

fn pid_command(pid: u32) -> String {
    Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "command="])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

fn is_sidekick_engine_cmd(cmd: &str) -> bool {
    // Only kill Sidekick's own engine, never another app that happens to serve
    // a file called server.py.
    cmd.contains("server.py")
        && (cmd.contains("Sidekick.app/Contents/Resources/engine/server.py")
            || cmd.contains("Sidekick/engine-venv")
            || cmd.contains("/Mac App/engine/server.py"))
}

fn sidekick_engine_pids() -> Vec<u32> {
    let out = Command::new("pgrep").args(["-f", "engine/server.py"]).output();
    match out {
        Ok(o) => parse_pids(&String::from_utf8_lossy(&o.stdout))
            .into_iter()
            .filter(|pid| is_sidekick_engine_cmd(&pid_command(*pid)))
            .collect(),
        Err(_) => Vec::new(),
    }
}

fn port_in_use_error() -> String {
    format!("Port {ENGINE_PORT} is used by another app. Close it and open Sidekick again.")
}

/// Make sure the engine port is free before spawning our engine. An engine left
/// behind by an earlier launch (for example after a force quit) has a different
/// token: it answers /health, but every other call returns 401. Kill that stale
/// engine and wait for the port, so the new engine binds and uses our token.
fn free_engine_port(support: &Path) -> Result<(), String> {
    let pid_file = engine_pid_path(support);
    let mut to_kill: Vec<u32> = Vec::new();
    if let Ok(text) = std::fs::read_to_string(&pid_file) {
        if let Ok(pid) = text.trim().parse::<u32>() {
            if is_sidekick_engine_cmd(&pid_command(pid)) {
                to_kill.push(pid);
            }
        }
    }
    for pid in listener_pids() {
        if to_kill.contains(&pid) {
            continue;
        }
        if is_sidekick_engine_cmd(&pid_command(pid)) {
            to_kill.push(pid);
        } else {
            return Err(port_in_use_error());
        }
    }
    // Also catch a Sidekick engine that is still starting and not listening yet
    // (and cover a missing lsof).
    for pid in sidekick_engine_pids() {
        if !to_kill.contains(&pid) {
            to_kill.push(pid);
        }
    }
    for pid in &to_kill {
        kill_pid(*pid);
    }
    let _ = std::fs::remove_file(&pid_file);
    if !to_kill.is_empty() {
        for _ in 0..30 {
            if listener_pids().is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    if let Some(pid) = listener_pids().into_iter().next() {
        if !is_sidekick_engine_cmd(&pid_command(pid)) {
            return Err(port_in_use_error());
        }
        return Err("The old Sidekick engine did not stop. Quit Sidekick and open it again.".into());
    }
    Ok(())
}

fn stop_engine_proc(app: &tauri::AppHandle) {
    let shared = app.state::<Shared>();
    let pid = {
        let mut e = shared.engine.lock().unwrap();
        let pid = e.pid.take();
        e.running = false;
        e.ready = false;
        pid
    };
    if let Some(pid) = pid {
        kill_pid(pid);
    }
    let _ = std::fs::remove_file(engine_pid_path(&shared.app_support));
}

/// Kill the engine process at app exit so no orphan keeps port 47821 with an old token.
pub fn shutdown_engine(app: &tauri::AppHandle) {
    stop_engine_proc(app);
}

/// Remove an engine left by an earlier launch before any window asks the
/// engine for data, so the first requests already use the new token.
pub fn cleanup_stale_engine(support: &Path) {
    let _ = free_engine_port(support);
}

pub fn health_url() -> String {
    format!("http://127.0.0.1:{ENGINE_PORT}/health")
}

pub async fn fetch_health(shared: &Shared) -> Result<Value, String> {
    let resp = shared
        .client
        .get(health_url())
        .timeout(Duration::from_secs(4))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("health status {}", resp.status()));
    }
    resp.json::<Value>().await.map_err(|e| e.to_string())
}

/// Start the Python engine if it is not running yet. Blocks (async) until the
/// engine answers /health or fails.
pub async fn start_engine(app: tauri::AppHandle) {
    {
        let shared = app.state::<Shared>();
        let mut e = shared.engine.lock().unwrap();
        if e.running && e.ready {
            return;
        }
        if e.running {
            // Already starting in another task.
            return;
        }
        // Hold the starting flag so a second call cannot spawn a second engine.
        e.running = true;
        e.ready = false;
        e.backend = "starting".into();
        e.error = Some("Starting the engine...".into());
    }
    {
        let shared = app.state::<Shared>();
        emit_state(&app, &shared);
    }

    let app_dir = app.clone();
    let prepared: Result<(PathBuf, PathBuf, PathBuf), String> =
        tauri::async_runtime::spawn_blocking(move || {
            let engine_dir = find_engine_dir(&app_dir)
                .ok_or_else(|| "Engine files were not found in the app bundle.".to_string())?;
            let support = app_support_dir();
            let _ = std::fs::create_dir_all(support.join("logs"));
            let venv_py = run_bootstrap(&engine_dir, &support)?;
            free_engine_port(&support)?;
            Ok((engine_dir, support, venv_py))
        })
        .await
        .unwrap_or_else(|e| Err(format!("Engine setup task failed: {e}")));

    let (engine_dir, support, venv_py) = match prepared {
        Ok(v) => v,
        Err(err) => {
            set_engine_error(&app, err);
            return;
        }
    };

    let token = { app.state::<Shared>().token.clone() };
    let log_path = support.join("logs").join("engine.log");
    let mut cmd = Command::new(&venv_py);
    cmd.arg(engine_dir.join("server.py"))
        .env("SIDEKICK_PORT", ENGINE_PORT.to_string())
        .env("SIDEKICK_TOKEN", &token)
        .env("SIDEKICK_APP_SUPPORT", &support)
        // Never write __pycache__ into the app bundle: it would break the code
        // signature (sealed resources) the first time the engine starts.
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .stdin(Stdio::null());
    if let Ok(f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
    {
        if let Ok(f2) = f.try_clone() {
            cmd.stdout(Stdio::from(f)).stderr(Stdio::from(f2));
        }
    }
    if let Ok(v) = std::env::var("SIDEKICK_ALLOW_MOCK") {
        cmd.env("SIDEKICK_ALLOW_MOCK", v);
    }
    let child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            set_engine_error(&app, format!("Could not start the engine: {e}"));
            return;
        }
    };
    let pid = child.id();
    let _ = std::fs::write(engine_pid_path(&support), pid.to_string());
    {
        let shared = app.state::<Shared>();
        let mut e = shared.engine.lock().unwrap();
        e.running = true;
        e.ready = false;
        e.pid = Some(pid);
        e.error = None;
    }

    // Wait for /health.
    let mut ready = false;
    for _ in 0..60 {
        {
            let shared = app.state::<Shared>();
            if let Ok(h) = fetch_health(shared.inner()).await {
                let backend = h
                    .pointer("/backend/name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("none")
                    .to_string();
                let backend_ready = h
                    .pointer("/backend/ready")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let backend_err = h
                    .pointer("/backend/error")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                // Confirm the engine on the port is the one we started (same token).
                // An orphan engine from an old launch answers /health but returns 401.
                if let Err(err) = engine_request(shared.inner(), reqwest::Method::GET, "/cloud/providers", None).await {
                    drop(shared);
                    stop_engine_proc(&app);
                    set_engine_error(
                        &app,
                        format!("The engine did not accept the app's access token. Quit Sidekick and open it again. ({err})"),
                    );
                    return;
                }
                let mut e = shared.engine.lock().unwrap();
                e.running = true;
                e.ready = backend_ready;
                e.backend = backend;
                e.error = if backend_ready {
                    None
                } else {
                    backend_err.or_else(|| Some("No model backend is ready.".into()))
                };
                drop(e);
                emit_state(&app, &shared);
                ready = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    if !ready {
        stop_engine_proc(&app);
        set_engine_error(
            &app,
            "The engine did not answer in time. See logs/engine.log in the Sidekick data folder."
                .into(),
        );
    } else {
        // Apply the saved model choice and (if cloud mode is on) push the
        // enabled keys of the active provider to the engine.
        crate::cloud::push_cloud_config(&app).await;
    }
}

pub async fn ensure_started(app: &tauri::AppHandle) {
    let (running, backend) = {
        let shared = app.state::<Shared>();
        let e = shared.engine.lock().unwrap();
        (e.running, e.backend.clone())
    };
    if running {
        // A start is already in progress; do not spawn a second engine.
        if backend == "starting" {
            return;
        }
        let shared = app.state::<Shared>();
        if fetch_health(shared.inner()).await.is_ok() {
            return;
        }
        // The engine did not answer: mark it down, then start a fresh one.
        {
            let mut e = shared.engine.lock().unwrap();
            e.running = false;
            e.ready = false;
            e.pid = None;
        }
    }
    start_engine(app.clone()).await;
}

pub async fn stop_engine(app: &tauri::AppHandle) {
    stop_engine_proc(app);
}

pub async fn restart_engine(app: tauri::AppHandle) {
    stop_engine(&app).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    start_engine(app).await;
}

/// Call the engine API with the shared token.
pub async fn engine_request(
    shared: &Shared,
    method: reqwest::Method,
    path: &str,
    body: Option<Value>,
) -> Result<Value, String> {
    let url = format!("http://127.0.0.1:{ENGINE_PORT}{path}");
    let mut req = shared
        .client
        .request(method, &url)
        .header("X-Sidekick-Token", &shared.token);
    if let Some(b) = body {
        req = req.json(&b);
    }
    let resp = req.send().await.map_err(|e| {
        format!("The local engine is not reachable. Open Settings > Models to check it. ({e})")
    })?;
    let status = resp.status();
    let text = resp.text().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        let short: String = text.chars().take(300).collect();
        return Err(format!("Engine error {status}: {short}"));
    }
    serde_json::from_str::<Value>(&text).map_err(|e| format!("Bad engine response: {e}"))
}

/// Fetch a spoken reply from the engine as WAV bytes (POST /tts).
pub async fn engine_tts_fetch(
    shared: &Shared,
    text: &str,
    voice: &str,
    speed: Option<f64>,
) -> Result<Vec<u8>, String> {
    let url = format!("http://127.0.0.1:{ENGINE_PORT}/tts");
    let mut body = serde_json::json!({"text": text, "voice": voice});
    if let Some(s) = speed {
        body["speed"] = serde_json::json!(s);
    }
    let resp = shared
        .client
        .post(&url)
        .header("X-Sidekick-Token", &shared.token)
        .json(&body)
        .timeout(Duration::from_secs(120))
        .send()
        .await
        .map_err(|e| format!("Could not reach the text-to-speech engine: {e}"))?;
    let status = resp.status();
    let content_type = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    if !status.is_success() {
        let raw = resp.text().await.unwrap_or_default();
        let detail = serde_json::from_str::<Value>(&raw)
            .ok()
            .and_then(|v| v.get("detail").and_then(|d| d.as_str()).map(|s| s.to_string()))
            .unwrap_or_else(|| raw.chars().take(300).collect());
        return Err(format!("Voice error: {detail}"));
    }
    if !content_type.starts_with("audio/wav") {
        return Err("The text-to-speech engine returned unexpected data.".into());
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("Could not read the spoken reply: {e}"))?;
    if bytes.is_empty() {
        return Err("The text-to-speech engine returned empty audio.".into());
    }
    Ok(bytes.to_vec())
}

pub async fn engine_stt(
    shared: &Shared,
    audio: Vec<u8>,
    mime: &str,
    is_final: bool,
) -> Result<Value, String> {
    let url = format!("http://127.0.0.1:{ENGINE_PORT}/stt");
    let part = reqwest::multipart::Part::bytes(audio)
        .file_name("audio.webm")
        .mime_str(if mime.is_empty() { "audio/webm" } else { mime })
        .map_err(|e| e.to_string())?;
    let form = reqwest::multipart::Form::new()
        .part("audio", part)
        .text("final", if is_final { "1" } else { "0" });
    let resp = shared
        .client
        .post(&url)
        .header("X-Sidekick-Token", &shared.token)
        .multipart(form)
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .map_err(|e| format!("Could not reach the speech engine: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(format!("Speech engine error {status}: {text}"));
    }
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_pids_reads_lsof_output() {
        assert_eq!(parse_pids("8575\n9196\n"), vec![8575, 9196]);
        assert_eq!(parse_pids(""), Vec::<u32>::new());
        assert_eq!(parse_pids("oops 12"), vec![12]);
    }

    #[test]
    fn identifies_sidekick_engine_commands() {
        assert!(is_sidekick_engine_cmd(
            "/Users/x/Library/Application Support/Sidekick/engine-venv/bin/python /Applications/Sidekick.app/Contents/Resources/engine/server.py"
        ));
        assert!(is_sidekick_engine_cmd(
            "/Users/x/Library/Application Support/Sidekick/engine-venv/bin/python /Users/x/Desktop/Projects/Mac App/engine/server.py"
        ));
        assert!(!is_sidekick_engine_cmd(
            "/usr/bin/python3 -m http.server 47821"
        ));
        assert!(!is_sidekick_engine_cmd(
            "/usr/bin/python3 /Users/me/engine/server.py"
        ));
        assert!(!is_sidekick_engine_cmd(""));
    }
}

