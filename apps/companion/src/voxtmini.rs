use std::path::Path;
use std::process::Command;
use std::sync::{OnceLock, RwLock};

use anyhow::{Context, Result, bail};
use nsh_core::storage::Storage;
use serde::Deserialize;

pub const CTL_PATH: &str = "/Applications/VoxtMini.app/Contents/Resources/ctl/voxtmini-ctl";
pub const REPO_URL: &str = "https://github.com/hehehai/VoxtMini";
pub const DEFAULT_MIC_QUERY: &str = "StadiaWave Mic";
pub const STORAGE_SELECTED_MIC: &str = "audio.input_device";

fn selected_mic_store() -> &'static RwLock<String> {
    static CELL: OnceLock<RwLock<String>> = OnceLock::new();
    CELL.get_or_init(|| RwLock::new(DEFAULT_MIC_QUERY.to_owned()))
}

/// Initialize the in-memory selected microphone from persisted `Storage`.
pub fn init_selected_mic(stored: Option<String>) {
    let value = stored
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_MIC_QUERY);
    if let Ok(mut guard) = selected_mic_store().write() {
        *guard = value.to_owned();
    }
}

/// Return the currently selected microphone name (defaults to `"StadiaWave Mic"`).
pub fn selected_mic() -> String {
    selected_mic_store()
        .read()
        .ok()
        .map(|g| g.clone())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_MIC_QUERY.to_owned())
}

/// Update and persist the selected microphone name used for VoxtMini and local ASR.
pub fn set_selected_mic(name: &str) {
    let normalized = {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            DEFAULT_MIC_QUERY
        } else {
            trimmed
        }
    };
    if let Ok(mut guard) = selected_mic_store().write() {
        *guard = normalized.to_owned();
    }
    let _ = Storage::set_item(STORAGE_SELECTED_MIC, normalized);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VoxtMiniStatus {
    NotInstalled,
    NotRunning,
    TriggerDisabled,
    Ready {
        state: String,
        stadia_mic: Option<(String, String)>, // (uid, name)
    },
    Error(String),
}

impl VoxtMiniStatus {
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready { .. })
    }

    pub fn summary(&self) -> String {
        match self {
            Self::NotInstalled => crate::i18n::t("voxtmini.not_installed").into(),
            Self::NotRunning => crate::i18n::t("voxtmini.not_running").into(),
            Self::TriggerDisabled => crate::i18n::t("voxtmini.external_disabled").into(),
            Self::Ready { state, stadia_mic } => {
                let phase = match state.as_str() {
                    "recording" => crate::i18n::t("voxtmini.phase_recording"),
                    "processing" => crate::i18n::t("voxtmini.phase_processing"),
                    _ => "",
                };
                if let Some((uid, name)) = stadia_mic {
                    crate::i18n::tf(
                        "voxtmini.ready_with_mic",
                        &[("phase", phase), ("name", name), ("uid", uid)],
                    )
                } else {
                    crate::i18n::tf("voxtmini.ready_no_mic", &[("phase", phase)])
                }
            }
            Self::Error(err) => crate::i18n::tf("voxtmini.check_failed", &[("err", err)]),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct FocusInfo {
    #[serde(default)]
    pub pid: i32,
    #[serde(default)]
    pub app: String,
    #[serde(default)]
    pub bundle_id: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub subrole: String,
    #[serde(default)]
    pub editable: bool,
}

#[derive(Deserialize)]
struct ControlResponse {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    state: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    error: String,
    #[serde(default)]
    devices: Vec<AudioDevice>,
    #[serde(default)]
    focus: Option<FocusInfo>,
}

#[derive(Deserialize)]
struct AudioDevice {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    default: bool,
}

/// Resolve the exact Core Audio `(uid, name, is_default)` of the requested
/// microphone via `voxtmini-ctl devices --json`.
pub fn resolve_mic(query: &str) -> Option<(String, String, bool)> {
    let resp = run_ctl(&["devices", "--json"]).ok()?;
    if !resp.ok {
        return None;
    }
    let q = query.trim();
    let q_lower = q.to_ascii_lowercase();
    let is_default_stadia = q.is_empty() || q.eq_ignore_ascii_case(DEFAULT_MIC_QUERY);

    resp.devices
        .iter()
        .find(|dev| dev.name.eq_ignore_ascii_case(q) || dev.id.eq_ignore_ascii_case(q))
        .or_else(|| {
            resp.devices.iter().find(|dev| {
                let name_l = dev.name.to_ascii_lowercase();
                let id_l = dev.id.to_ascii_lowercase();
                if is_default_stadia {
                    name_l.contains("stadiawave") || id_l.contains("stadiawave")
                } else {
                    name_l.contains(&q_lower) || id_l.contains(&q_lower)
                }
            })
        })
        .map(|dev| (dev.id.clone(), dev.name.clone(), dev.default))
}

fn run_ctl(args: &[&str]) -> Result<ControlResponse> {
    if !Path::new(CTL_PATH).is_file() {
        bail!("not_installed");
    }
    let output = Command::new(CTL_PATH)
        .args(args)
        .output()
        .with_context(|| crate::i18n::tf("voxtmini.err_exec_ctl", &[("path", CTL_PATH)]))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if let Ok(resp) = serde_json::from_str::<ControlResponse>(stdout.trim()) {
        return Ok(resp);
    }
    let msg = if !stderr.trim().is_empty() {
        stderr.trim().to_owned()
    } else if !stdout.trim().is_empty() {
        stdout.trim().to_owned()
    } else {
        crate::i18n::tf(
            "voxtmini.err_ctl_exit",
            &[("status", &output.status.to_string())],
        )
    };
    bail!("{msg}")
}

/// Probe VoxtMini installation, running state, external-trigger toggle, and
/// whether `StadiaWave Mic` is visible in Core Audio.
pub fn check_status() -> VoxtMiniStatus {
    if !Path::new(CTL_PATH).is_file() {
        return VoxtMiniStatus::NotInstalled;
    }
    match run_ctl(&["status", "--json"]) {
        Ok(resp) if resp.ok => VoxtMiniStatus::Ready {
            state: if resp.state.is_empty() {
                "idle".into()
            } else {
                resp.state
            },
            stadia_mic: resolve_mic(&selected_mic()).map(|(uid, name, _)| (uid, name)),
        },
        Ok(resp) => classify_error(&resp.error),
        Err(err) => classify_error(&err.to_string()),
    }
}

fn classify_error(raw: &str) -> VoxtMiniStatus {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("not_installed") {
        VoxtMiniStatus::NotInstalled
    } else if lower.contains("external trigger is disabled") || lower.contains("disabled") {
        VoxtMiniStatus::TriggerDisabled
    } else if lower.contains("no such file")
        || lower.contains("connection refused")
        || lower.contains("not running")
        || lower.contains("dial unix")
    {
        VoxtMiniStatus::NotRunning
    } else {
        VoxtMiniStatus::Error(raw.to_owned())
    }
}

/// Start a VoxtMini voice session (`transcribe` | `translate` | `rewrite`).
/// If the target microphone is already the macOS default input, omit `--device` so
/// VoxtMini uses the default input directly without triggering Core Audio's
/// `CurrentDevice` reconfiguration loop.
/// Returns the trigger-time frontmost focus snapshot when available.
pub fn start_session(feature: &str, mic_query: &str) -> Result<Option<FocusInfo>> {
    let effective_query = {
        let trimmed = mic_query.trim();
        if trimmed.is_empty() {
            DEFAULT_MIC_QUERY
        } else {
            trimmed
        }
    };
    let resolved = resolve_mic(effective_query);
    let mut args = vec![
        "trigger",
        feature,
        "--action",
        "start",
        "--deliver",
        "clipboard",
        "--source",
        "stadiawave",
        "--json",
    ];
    let target_uid: String;
    match resolved {
        Some((uid, name, true)) => {
            log::info!("VoxtMini trigger start ({feature}) using system default '{name}' ({uid})");
        }
        Some((uid, name, false)) => {
            log::info!("VoxtMini trigger start ({feature}) with explicit device '{name}' ({uid})");
            target_uid = uid;
            args.extend(["--device", &target_uid, "--wait-device", "1000"]);
        }
        None => {
            log::info!(
                "VoxtMini trigger start ({feature}) with fallback query '{effective_query}'"
            );
            args.extend(["--device", effective_query, "--wait-device", "1000"]);
        }
    }
    let resp = run_ctl(&args)?;
    if !resp.ok {
        let err = resp.error;
        if err.to_ascii_lowercase().contains("disabled") {
            bail!("{}", crate::i18n::t("voxtmini.err_trigger_disabled"));
        }
        bail!(
            "{}",
            crate::i18n::tf("voxtmini.err_start_rec", &[("err", &err)])
        );
    }
    Ok(resp.focus)
}

/// Query the current frontmost input focus state via `voxtmini-ctl focus --json`.
pub fn check_focus() -> Option<FocusInfo> {
    let resp = run_ctl(&["focus", "--json"]).ok()?;
    if resp.ok { resp.focus } else { None }
}

/// Stop the active VoxtMini session, wait for transcription + dictionary +
/// LLM post-processing, and return the resulting text.
pub fn stop_and_wait() -> Result<String> {
    let resp = run_ctl(&[
        "trigger",
        "stop",
        "--wait",
        "--source",
        "stadiawave",
        "--json",
    ])?;
    if !resp.ok {
        bail!(
            "{}",
            crate::i18n::tf("voxtmini.err_transcribe", &[("err", &resp.error)])
        );
    }
    let text = resp.text.trim().to_owned();
    if text.is_empty() {
        bail!("{}", crate::i18n::t("asr.err_no_speech"));
    }
    Ok(text)
}

/// Cancel an in-progress VoxtMini recording session without producing text.
pub fn cancel_session() -> Result<()> {
    let resp = run_ctl(&["trigger", "cancel", "--source", "stadiawave", "--json"])?;
    if !resp.ok && !resp.error.is_empty() {
        log::debug!("VoxtMini cancel returned: {}", resp.error);
    }
    Ok(())
}
