// Update check and in-app update through GitHub Releases.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;
use std::time::Duration;

const REPO: &str = "landonring/sidekick";

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct UpdateInfo {
    pub available: bool,
    pub current: String,
    pub latest: Option<String>,
    pub url: Option<String>,
    pub notes: Option<String>,
    pub error: Option<String>,
    #[serde(skip)]
    pub asset_url: Option<String>,
}

fn repo() -> String {
    std::env::var("SIDEKICK_REPO").unwrap_or_else(|_| REPO.to_string())
}

fn version_tuple(v: &str) -> (u64, u64, u64) {
    let clean = v.trim().trim_start_matches('v');
    let core = clean.split(['-', '+']).next().unwrap_or(clean);
    let mut parts = core.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

fn pick_asset(assets: &[Value]) -> Option<(String, String)> {
    let arch = std::env::consts::ARCH; // "x86_64" | "aarch64"
    let arch_tokens: Vec<&str> = if arch == "aarch64" {
        vec!["aarch64", "arm64"]
    } else {
        vec!["x64", "x86_64", "amd64"]
    };
    let mut zip_match: Option<(String, String)> = None;
    let mut dmg_match: Option<(String, String)> = None;
    let mut any: Option<(String, String)> = None;
    for a in assets {
        let name = a.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let url = a
            .get("browser_download_url")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if name.is_empty() || url.is_empty() {
            continue;
        }
        let lower = name.to_lowercase();
        let arch_ok = arch_tokens.iter().any(|t| lower.contains(t));
        let item = (name.to_string(), url.to_string());
        if lower.ends_with(".app.zip") {
            if arch_ok && zip_match.is_none() {
                zip_match = Some(item);
            } else if any.is_none() {
                any = Some(item);
            }
        } else if lower.ends_with(".dmg") && arch_ok && dmg_match.is_none() {
            dmg_match = Some(item);
        }
    }
    zip_match.or(dmg_match).or(any)
}

pub async fn check(client: &reqwest::Client) -> UpdateInfo {
    let current = env!("CARGO_PKG_VERSION").to_string();
    let base = UpdateInfo {
        available: false,
        current: current.clone(),
        latest: None,
        url: None,
        notes: None,
        error: None,
        asset_url: None,
    };
    let url = format!("https://api.github.com/repos/{}/releases/latest", repo());
    let resp = client
        .get(&url)
        .header("User-Agent", "Sidekick-Updater")
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(10))
        .send()
        .await;
    let resp = match resp {
        Ok(r) => r,
        Err(e) => {
            return UpdateInfo {
                error: Some(format!("Could not reach GitHub: {e}")),
                ..base
            }
        }
    };
    if !resp.status().is_success() {
        let msg = if resp.status().as_u16() == 404 {
            "No public release is published yet. You are running a build from source.".to_string()
        } else {
            format!("GitHub answered {}", resp.status())
        };
        return UpdateInfo {
            error: Some(msg),
            ..base
        };
    }
    let data: Value = match resp.json().await {
        Ok(v) => v,
        Err(e) => {
            return UpdateInfo {
                error: Some(format!("Bad release data: {e}")),
                ..base
            }
        }
    };
    let tag = data
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let latest = tag.trim_start_matches('v').to_string();
    let notes = data
        .get("body")
        .and_then(|v| v.as_str())
        .map(|s| s.chars().take(600).collect::<String>());
    let assets = data
        .get("assets")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let asset = pick_asset(&assets);
    let available = !latest.is_empty() && version_tuple(&latest) > version_tuple(&current);
    UpdateInfo {
        available,
        current,
        latest: if latest.is_empty() { None } else { Some(latest) },
        url: data
            .get("html_url")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        notes,
        error: None,
        asset_url: asset.map(|(_, u)| u),
    }
}

fn updates_dir() -> PathBuf {
    crate::engine::app_support_dir().join("updates")
}

/// Download the release asset and start a detached shell step that replaces
/// the app and relaunches it.
pub async fn install(client: &reqwest::Client, info: &UpdateInfo) -> Result<String, String> {
    let asset_url = info
        .asset_url
        .clone()
        .ok_or_else(|| "This release has no installable download for this Mac.".to_string())?;
    let dir = updates_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let zip = dir.join("update.zip");
    let resp = client
        .get(&asset_url)
        .header("User-Agent", "Sidekick-Updater")
        .timeout(Duration::from_secs(300))
        .send()
        .await
        .map_err(|e| format!("Download failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Download failed: GitHub answered {}", resp.status()));
    }
    let bytes = resp.bytes().await.map_err(|e| format!("Download failed: {e}"))?;
    std::fs::write(&zip, &bytes).map_err(|e| format!("Could not save the update: {e}"))?;

    let is_zip = asset_url.to_lowercase().ends_with(".zip");
    let script = if is_zip {
        r#"
sleep 1
osascript -e 'tell application "Sidekick" to quit' >/dev/null 2>&1 || true
sleep 1
rm -rf "$UPD/unz" && mkdir -p "$UPD/unz"
ditto -x -k "$UPD/update.zip" "$UPD/unz" || exit 1
APP=$(find "$UPD/unz" -maxdepth 3 -name "Sidekick.app" -type d | head -1)
[ -z "$APP" ] && exit 1
DEST="/Applications"
[ -w "$DEST" ] || DEST="$HOME/Applications"
mkdir -p "$DEST"
rm -rf "$DEST/Sidekick.app"
ditto "$APP" "$DEST/Sidekick.app" || exit 1
xattr -dr com.apple.quarantine "$DEST/Sidekick.app" >/dev/null 2>&1 || true
open "$DEST/Sidekick.app"
"#
    } else {
        r#"
sleep 1
osascript -e 'tell application "Sidekick" to quit' >/dev/null 2>&1 || true
sleep 1
rm -rf "$UPD/mnt" && mkdir -p "$UPD/mnt"
hdiutil attach "$UPD/update.dmg" -mountpoint "$UPD/mnt" -nobrowse -quiet || exit 1
APP=$(find "$UPD/mnt" -maxdepth 2 -name "Sidekick.app" -type d | head -1)
[ -z "$APP" ] && { hdiutil detach "$UPD/mnt" -quiet; exit 1; }
DEST="/Applications"
[ -w "$DEST" ] || DEST="$HOME/Applications"
mkdir -p "$DEST"
rm -rf "$DEST/Sidekick.app"
ditto "$APP" "$DEST/Sidekick.app"
hdiutil detach "$UPD/mnt" -quiet >/dev/null 2>&1 || true
xattr -dr com.apple.quarantine "$DEST/Sidekick.app" >/dev/null 2>&1 || true
open "$DEST/Sidekick.app"
"#
    };
    let target = dir.join("update.dmg");
    if !is_zip {
        std::fs::rename(&zip, &target).map_err(|e| format!("Could not prepare the update: {e}"))?;
    }
    std::process::Command::new("sh")
        .arg("-c")
        .arg(script)
        .env("UPD", dir.to_string_lossy().to_string())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not start the installer: {e}"))?;
    Ok("Update downloaded. Sidekick will close, install it, and reopen.".into())
}
