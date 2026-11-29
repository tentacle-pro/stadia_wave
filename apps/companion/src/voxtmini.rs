use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

pub const CTL_PATH: &str = "/Applications/VoxtMini.app/Contents/Resources/ctl/voxtmini-ctl";
pub const REPO_URL: &str = "https://github.com/hehehai/VoxtMini";
pub const DEFAULT_MIC_QUERY: &str = "StadiaWave Mic";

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
            Self::NotInstalled => {
                "未检测到 VoxtMini（请先安装到 /Applications/VoxtMini.app）".into()
            }
            Self::NotRunning => "已安装 VoxtMini，但当前未运行，请先启动 VoxtMini。".into(),
            Self::TriggerDisabled => {
                "VoxtMini 已运行，但尚未开启「设置 → 开发与集成 → 允许外部应用触发」。".into()
            }
            Self::Ready { state, stadia_mic } => {
                let phase = match state.as_str() {
                    "recording" => "（录音中）",
                    "processing" => "（处理中）",
                    _ => "",
                };
                if let Some((uid, name)) = stadia_mic {
                    format!("已就绪{phase} · 已识别到 {name} ({uid})")
                } else {
                    format!("已就绪{phase} · 未检测到 StadiaWave Mic（请确认适配器已插入）")
                }
            }
            Self::Error(err) => format!("检测失败：{err}"),
        }
    }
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
}

#[derive(Deserialize)]
struct AudioDevice {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
}

/// Resolve the exact Core Audio UID of the StadiaWave USB microphone via `voxtmini-ctl devices --json`.
pub fn resolve_stadia_mic() -> Option<(String, String)> {
    let resp = run_ctl(&["devices", "--json"]).ok()?;
    if !resp.ok {
        return None;
    }
    resp.devices
        .into_iter()
        .find(|dev| {
            dev.name.to_ascii_lowercase().contains("stadiawave")
                || dev.id.to_ascii_lowercase().contains("stadiawave")
        })
        .map(|dev| (dev.id, dev.name))
}

fn run_ctl(args: &[&str]) -> Result<ControlResponse> {
    if !Path::new(CTL_PATH).is_file() {
        bail!("not_installed");
    }
    let output = Command::new(CTL_PATH)
        .args(args)
        .output()
        .with_context(|| format!("无法执行 {CTL_PATH}"))?;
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
        format!("voxtmini-ctl 退出码 {}", output.status)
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
            stadia_mic: resolve_stadia_mic(),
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

/// Start a VoxtMini voice session (`transcribe` | `translate` | `rewrite`)
/// targeting the exact StadiaWave Core Audio UID with `--deliver clipboard`
/// so VoxtMini does not auto-paste into the focused app before the user confirms.
pub fn start_session(feature: &str, fallback_query: &str) -> Result<()> {
    let target_device = resolve_stadia_mic()
        .map(|(uid, _)| uid)
        .unwrap_or_else(|| fallback_query.to_owned());
    log::info!("VoxtMini trigger start ({feature}) with device='{target_device}'");
    let resp = run_ctl(&[
        "trigger",
        feature,
        "--action",
        "start",
        "--device",
        &target_device,
        "--wait-device",
        "1000",
        "--deliver",
        "clipboard",
        "--source",
        "stadiawave",
        "--json",
    ])?;
    if !resp.ok {
        let err = resp.error;
        if err.to_ascii_lowercase().contains("disabled") {
            bail!("VoxtMini 未开启外部触发（请在 VoxtMini「设置 → 开发与集成」开启）");
        }
        bail!("VoxtMini 启动录音失败：{err}");
    }
    Ok(())
}

/// Stop the active VoxtMini session, wait for transcription + dictionary +
/// LLM post-processing, and return the resulting text.
pub fn stop_and_wait() -> Result<String> {
    let resp = run_ctl(&["trigger", "stop", "--wait", "--source", "stadiawave", "--json"])?;
    if !resp.ok {
        bail!("VoxtMini 转写失败：{}", resp.error);
    }
    let text = resp.text.trim().to_owned();
    if text.is_empty() {
        bail!("未识别到有效语音内容");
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
