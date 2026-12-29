// Screen capture and macOS permission checks.
use crate::model::Permissions;
use base64::Engine;
use block2::RcBlock;
use core_foundation::base::TCFType;
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::CFDictionary;
use core_foundation::string::CFString;
use core_graphics::display::{
    CGDisplayBounds, CGDisplayPixelsHigh, CGDisplayPixelsWide, CGMainDisplayID,
};
use objc2::msg_send;
use objc2::runtime::{AnyClass, Bool};
use objc2_foundation::NSString;
use std::ffi::c_void;
use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::oneshot;

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> u8;
    fn AXIsProcessTrustedWithOptions(options: *const c_void) -> u8;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGPreflightScreenCaptureAccess() -> u8;
    fn CGRequestScreenCaptureAccess() -> u8;
}

// Makes sure AVFoundation is loaded before we look up AVCaptureDevice.
#[link(name = "AVFoundation", kind = "framework")]
extern "C" {}

pub const BUNDLE_ID: &str = "app.sidekick.desktop";

pub fn accessibility_trusted() -> bool {
    unsafe { AXIsProcessTrusted() != 0 }
}

/// Ask macOS to show the Accessibility prompt. This also adds Sidekick to the
/// Accessibility list in System Settings when it is missing there.
pub fn accessibility_prompt() -> bool {
    let key = CFString::from_static_string("AXTrustedCheckOptionPrompt");
    let value = CFBoolean::true_value();
    let options = CFDictionary::from_CFType_pairs(&[(key, value)]);
    let ptr = options.as_concrete_TypeRef() as *const c_void;
    unsafe { AXIsProcessTrustedWithOptions(ptr) != 0 }
}

pub fn screen_recording_allowed() -> bool {
    unsafe { CGPreflightScreenCaptureAccess() != 0 }
}

pub fn request_screen_recording() -> bool {
    unsafe { CGRequestScreenCaptureAccess() != 0 }
}

fn av_audio_media_type() -> objc2::rc::Retained<NSString> {
    // AVMediaTypeAudio is the four-character code "soun".
    NSString::from_str("soun")
}

/// Microphone authorization status from AVFoundation, asked for this app
/// (not for a helper process).
/// 0 = not asked yet, 1 = restricted, 2 = denied, 3 = allowed.
pub fn mic_status() -> i32 {
    let Some(cls) = AnyClass::get(c"AVCaptureDevice") else {
        return 0;
    };
    let media = av_audio_media_type();
    let status: isize = unsafe { msg_send![cls, authorizationStatusForMediaType: &*media] };
    status as i32
}

/// Ask macOS for microphone access. The first call shows the system prompt and
/// adds Sidekick to System Settings > Privacy & Security > Microphone.
/// Returns true when access is allowed. A denied app returns false at once;
/// the user must turn it on in System Settings.
pub async fn request_microphone() -> bool {
    let status = mic_status();
    if status == 3 {
        return true;
    }
    if status == 1 || status == 2 {
        return false;
    }
    let Some(cls) = AnyClass::get(c"AVCaptureDevice") else {
        return false;
    };
    let (tx, rx) = oneshot::channel::<bool>();
    {
        // Keep the ObjC objects in this block so nothing non-Send lives across the await.
        let media = av_audio_media_type();
        let slot: Mutex<Option<oneshot::Sender<bool>>> = Mutex::new(Some(tx));
        let block = RcBlock::new(move |granted: Bool| {
            if let Ok(mut guard) = slot.lock() {
                if let Some(tx) = guard.take() {
                    let _ = tx.send(granted.as_bool());
                }
            }
        });
        unsafe {
            let _: () = msg_send![cls, requestAccessForMediaType: &*media, completionHandler: &*block];
        }
    }
    tokio::time::timeout(Duration::from_secs(180), rx)
        .await
        .ok()
        .and_then(|r| r.ok())
        .unwrap_or(false)
}

/// Remove Sidekick's own stale permission entry with tccutil. Used by the
/// "Repair" button when System Settings shows On but the app still sees Off.
pub fn reset_permission(kind: &str) -> bool {
    let service = match kind {
        "accessibility" => "Accessibility",
        "screen" => "ScreenCapture",
        "microphone" => "Microphone",
        _ => return false,
    };
    Command::new("tccutil")
        .args(["reset", service, BUNDLE_ID])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn check_permissions() -> Permissions {
    Permissions {
        accessibility: accessibility_trusted(),
        screen: screen_recording_allowed(),
        microphone: mic_status() == 3,
    }
}

pub fn open_permission_settings(kind: &str) -> Result<(), String> {
    let (new_anchor, old_anchor) = match kind {
        "accessibility" => (
            "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Accessibility",
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
        ),
        "screen" => (
            "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_ScreenCapture",
            "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture",
        ),
        "microphone" => (
            "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Microphone",
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone",
        ),
        _ => return Err(format!("unknown permission kind: {kind}")),
    };
    let status = Command::new("open")
        .arg(new_anchor)
        .status()
        .map_err(|e| e.to_string())?;
    if !status.success() {
        let _ = Command::new("open").arg(old_anchor).status();
    }
    Ok(())
}

/// Display geometry of the main display.
#[derive(Clone, Copy, Debug)]
pub struct ScreenGeom {
    /// Points (what CGEvent coordinates use).
    pub points_w: f64,
    pub points_h: f64,
    /// Physical pixels.
    pub pixels_w: f64,
    pub pixels_h: f64,
    pub scale: f64,
}

pub fn screen_geom() -> ScreenGeom {
    let (points_w, points_h, pixels_w, pixels_h) = unsafe {
        let display = CGMainDisplayID();
        let bounds = CGDisplayBounds(display);
        (
            bounds.size.width.max(1.0),
            bounds.size.height.max(1.0),
            CGDisplayPixelsWide(display) as f64,
            CGDisplayPixelsHigh(display) as f64,
        )
    };
    let scale = if points_w > 0.0 {
        (pixels_w / points_w).max(1.0)
    } else {
        1.0
    };
    ScreenGeom {
        points_w,
        points_h,
        pixels_w,
        pixels_h,
        scale,
    }
}

#[derive(Clone, Debug)]
pub struct Shot {
    pub b64: String,
    pub width: u32,
    pub height: u32,
    pub geom: ScreenGeom,
}

fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    Some((w, h))
}

/// Capture the main display as PNG. Never writes outside the temp folder and
/// deletes the temp file right after reading it.
pub fn capture_screen() -> Result<Shot, String> {
    if !screen_recording_allowed() {
        return Err(
            "Screen Recording permission is not granted. Open Settings > Permissions in Sidekick."
                .into(),
        );
    }
    let path = std::env::temp_dir().join(format!("sidekick-shot-{}.png", uuid::Uuid::new_v4()));
    let output = Command::new("screencapture")
        .arg("-x")
        .arg("-m")
        .arg("-t")
        .arg("png")
        .arg(&path)
        .output()
        .map_err(|e| format!("Could not run screencapture: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "screencapture failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    // Downscale Retina captures before encoding. Coordinates are normalized
    // 0..1000, so a 1280px-wide shot gives the same answers with less data.
    let _ = Command::new("sips")
        .arg("-Z")
        .arg("1280")
        .arg(&path)
        .output();
    let bytes = std::fs::read(&path).map_err(|e| format!("Could not read screenshot: {e}"));
    let _ = std::fs::remove_file(&path);
    let bytes = bytes?;
    let (width, height) =
        png_dimensions(&bytes).ok_or_else(|| "Screenshot was not a PNG image.".to_string())?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(Shot {
        b64,
        width,
        height,
        geom: screen_geom(),
    })
}

pub fn check_engine_python() -> Option<String> {
    // Used by the engine manager: pick the best available Python 3.9+.
    let candidates = [
        std::env::var("SIDEKICK_PYTHON").ok(),
        which("python3.13"),
        which("python3.12"),
        which("python3.11"),
        which("python3.10"),
        which("python3"),
    ];
    for cand in candidates.into_iter().flatten() {
        if std::process::Command::new(&cand)
            .args(["-c", "import sys; raise SystemExit(0 if sys.version_info >= (3, 9) else 1)"])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
        {
            return Some(cand);
        }
    }
    None
}

pub fn which(name: &str) -> Option<String> {
    let home_bin = dirs::home_dir().map(|h| h.join(".local/bin").join(name));
    if let Some(p) = &home_bin {
        if p.is_file() {
            return Some(p.to_string_lossy().to_string());
        }
    }
    let out = Command::new("sh")
        .args(["-c", &format!("command -v {name}")])
        .output()
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mic_status_is_a_known_value() {
        // Native AVFoundation query must not crash or return junk without
        // AVCaptureDevice (0 = not asked, 1 = restricted, 2 = denied, 3 = allowed).
        let status = mic_status();
        assert!((0..=3).contains(&status), "unexpected mic status: {status}");
    }
}
