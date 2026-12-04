use std::{fs, path::Path, time::Duration};

use anyhow::{Context, Result, bail, ensure};
use base64::Engine;
use reqwest::{Client, Url, header::CONTENT_TYPE, redirect::Policy};
use serde::Deserialize;
use serde_json::{Value, json};

pub const VOXTMINI_ID: &str = "voxtmini";
pub const CUSTOM_ID: &str = "custom";

#[derive(Deserialize)]
struct Transcript {
    #[serde(default)]
    text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// macOS VoxtMini external-trigger integration (delegated mic + dictionary + LLM correction).
    #[cfg(target_os = "macos")]
    VoxtMini,
    /// Real-time WebSocket streaming ASR (Doubao SAUC / Aliyun DashScope / Google Gemini Live).
    Streaming,
    /// OpenAI-compatible HTTP multipart `/audio/transcriptions` upload service.
    OpenAiUpload,
    /// Xiaomi MiMo chat-completion `input_audio` WAV upload service.
    MiMoUpload,
}

#[allow(dead_code)]
pub struct Provider {
    pub id: &'static str,
    pub kind: Kind,
    pub label: &'static str,
    pub mode_tag: &'static str,
    pub summary: &'static str,
    pub default_endpoint: &'static str,
    pub default_model: &'static str,
    pub suggested_models: &'static [&'static str],
    pub key_url: &'static str,
    pub key_optional: bool,
    pub has_app_id: bool,
    pub is_custom: bool,
}

impl Provider {
    pub fn localized_label(&self, locale: crate::i18n::Locale) -> &'static str {
        match self.id {
            "doubao" => crate::i18n::t_for(locale, "asr.doubao.label"),
            "bailian" => crate::i18n::t_for(locale, "asr.bailian.label"),
            "stepfun" => crate::i18n::t_for(locale, "asr.stepfun.label"),
            "zhipu" => crate::i18n::t_for(locale, "asr.zhipu.label"),
            "mimo" => crate::i18n::t_for(locale, "asr.mimo.label"),
            CUSTOM_ID => crate::i18n::t_for(locale, "asr.custom.label"),
            _ => self.label,
        }
    }

    pub fn localized_mode_tag(&self, locale: crate::i18n::Locale) -> &'static str {
        match self.kind {
            #[cfg(target_os = "macos")]
            Kind::VoxtMini => crate::i18n::t_for(locale, "asr.voxtmini.mode_tag"),
            Kind::Streaming => crate::i18n::t_for(locale, "asr.mode_stream"),
            Kind::OpenAiUpload | Kind::MiMoUpload => crate::i18n::t_for(locale, "asr.mode_upload"),
        }
    }

    pub fn localized_summary(&self, locale: crate::i18n::Locale) -> &'static str {
        let key = match self.id {
            VOXTMINI_ID => "asr.voxtmini.summary",
            "doubao" => "asr.doubao.summary",
            "bailian" => "asr.bailian.summary",
            "gemini" => "asr.gemini.summary",
            "openai" => "asr.openai.summary",
            "stepfun" => "asr.stepfun.summary",
            "zhipu" => "asr.zhipu.summary",
            "mimo" => "asr.mimo.summary",
            CUSTOM_ID => "asr.custom.summary",
            _ => return self.summary,
        };
        crate::i18n::t_for(locale, key)
    }
}

pub const PROVIDERS: &[Provider] = &[
    #[cfg(target_os = "macos")]
    Provider {
        id: VOXTMINI_ID,
        kind: Kind::VoxtMini,
        label: "VoxtMini",
        mode_tag: "托管采麦",
        summary: "macOS 开源语音输入，内置本地/云端模型管理、热词词典与大模型文本纠错。",
        default_endpoint: "",
        default_model: "",
        suggested_models: &[],
        key_url: "https://github.com/hehehai/VoxtMini",
        key_optional: true,
        has_app_id: false,
        is_custom: false,
    },
    Provider {
        id: "doubao",
        kind: Kind::Streaming,
        label: "豆包（火山引擎）",
        mode_tag: "流式",
        summary: "火山引擎豆包大模型流式语音识别（SAUC），边说边出字，中文识别速度快。",
        default_endpoint: "wss://openspeech.bytedance.com/api/v3/sauc/bigmodel_async",
        default_model: "volc.seedasr.sauc.duration",
        suggested_models: &["volc.seedasr.sauc.duration", "volc.bigasr.sauc.duration"],
        key_url: "https://console.volcengine.com/speech/app",
        key_optional: false,
        has_app_id: true,
        is_custom: false,
    },
    Provider {
        id: "aliyun",
        kind: Kind::Streaming,
        label: "阿里云百炼",
        mode_tag: "流式",
        summary: "阿里云百炼 DashScope 实时语音识别（支持 Fun-ASR / Qwen3-ASR / Paraformer）。",
        default_endpoint: "wss://dashscope.aliyuncs.com/api-ws/v1/inference",
        default_model: "fun-asr-realtime",
        suggested_models: &[
            "fun-asr-realtime",
            "qwen3-asr-flash-realtime",
            "paraformer-realtime-v2",
        ],
        key_url: "https://bailian.console.aliyun.com/?tab=model#/api-key",
        key_optional: false,
        has_app_id: false,
        is_custom: false,
    },
    Provider {
        id: "gemini",
        kind: Kind::Streaming,
        label: "Google Gemini",
        mode_tag: "流式",
        summary: "Google Gemini Live 实时流式语音转写，支持多语种混说与智能标点。",
        default_endpoint: "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent",
        default_model: "gemini-3.5-transcribe-live",
        suggested_models: &[
            "gemini-3.5-transcribe-live",
            "gemini-4-hydrogen",
            "gemini-4-neon",
        ],
        key_url: "https://aistudio.google.com/apikey",
        key_optional: false,
        has_app_id: false,
        is_custom: false,
    },
    Provider {
        id: "openai",
        kind: Kind::OpenAiUpload,
        label: "OpenAI Transcribe",
        mode_tag: "上传",
        summary: "OpenAI 官方语音转写 API（gpt-4o-mini-transcribe / whisper-1）。",
        default_endpoint: "https://api.openai.com/v1/audio/transcriptions",
        default_model: "gpt-4o-mini-transcribe",
        suggested_models: &["gpt-4o-mini-transcribe", "gpt-4o-transcribe", "whisper-1"],
        key_url: "https://platform.openai.com/api-keys",
        key_optional: false,
        has_app_id: false,
        is_custom: false,
    },
    Provider {
        id: "stepfun",
        kind: Kind::OpenAiUpload,
        label: "阶跃星辰",
        mode_tag: "上传",
        summary: "阶跃星辰语音转写服务（OpenAI 兼容接口，中文识别表现优秀）。",
        default_endpoint: "https://api.stepfun.com/v1/audio/transcriptions",
        default_model: "step-asr",
        suggested_models: &["step-asr", "step-asr-1.1"],
        key_url: "https://platform.stepfun.com/interface-key",
        key_optional: false,
        has_app_id: false,
        is_custom: false,
    },
    Provider {
        id: "glm",
        kind: Kind::OpenAiUpload,
        label: "智谱 GLM-ASR",
        mode_tag: "上传",
        summary: "智谱开放平台 GLM-ASR 语音转写服务。",
        default_endpoint: "https://open.bigmodel.cn/api/paas/v4/audio/transcriptions",
        default_model: "glm-asr-2512",
        suggested_models: &["glm-asr-2512", "glm-asr-1"],
        key_url: "https://bigmodel.cn/usercenter/proj-mgmt/apikeys",
        key_optional: false,
        has_app_id: false,
        is_custom: false,
    },
    Provider {
        id: "mimo",
        kind: Kind::MiMoUpload,
        label: "小米 MiMo",
        mode_tag: "上传",
        summary: "小米 MiMo 语音转写服务（mimo-v2.5-asr）。",
        default_endpoint: "https://api.xiaomimimo.com/v1/chat/completions",
        default_model: "mimo-v2.5-asr",
        suggested_models: &["mimo-v2.5-asr"],
        key_url: "https://platform.xiaomimimo.com/",
        key_optional: false,
        has_app_id: false,
        is_custom: false,
    },
    Provider {
        id: CUSTOM_ID,
        kind: Kind::OpenAiUpload,
        label: "自定义 OpenAI 兼容服务",
        mode_tag: "上传",
        summary: "自建网关或其他兼容 /audio/transcriptions 的远程 ASR 服务。",
        default_endpoint: "",
        default_model: "",
        suggested_models: &[],
        key_url: "",
        key_optional: true,
        has_app_id: false,
        is_custom: true,
    },
];

pub fn default_provider() -> &'static Provider {
    &PROVIDERS[0]
}

pub fn provider_by_id(id: &str) -> &'static Provider {
    // Map legacy IDs gracefully
    let normalized = match id {
        "openai-compatible" | "local-openai" => CUSTOM_ID,
        other => other,
    };
    PROVIDERS
        .iter()
        .find(|provider| provider.id == normalized)
        .unwrap_or_else(default_provider)
}

pub fn remote_presets() -> impl Iterator<Item = &'static Provider> {
    PROVIDERS.iter().filter(|p| {
        matches!(
            p.kind,
            Kind::Streaming | Kind::OpenAiUpload | Kind::MiMoUpload
        ) && !p.is_custom
    })
}

impl Provider {
    pub fn is_streaming(&self) -> bool {
        self.kind == Kind::Streaming
    }

    pub fn validate(&self, value: &str) -> Result<Url> {
        match self.kind {
            #[cfg(target_os = "macos")]
            Kind::VoxtMini => Ok(Url::parse("http://127.0.0.1")?),
            Kind::Streaming => crate::asr_stream::validate_ws_endpoint(value),
            Kind::OpenAiUpload | Kind::MiMoUpload => remote_endpoint(value),
        }
    }

    pub fn is_configured(&self, endpoint: &str, api_key: &str) -> bool {
        match self.kind {
            #[cfg(target_os = "macos")]
            Kind::VoxtMini => true,
            Kind::Streaming | Kind::OpenAiUpload | Kind::MiMoUpload => {
                let ep = if endpoint.trim().is_empty() {
                    self.default_endpoint
                } else {
                    endpoint.trim()
                };
                if ep.is_empty() || self.validate(ep).is_err() {
                    return false;
                }
                self.key_optional || !api_key.trim().is_empty()
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Target {
    pub provider: String,
    pub endpoint: String,
    pub model: String,
    pub api_key: String,
    pub app_id: String,
}

const ASR_KEYRING_SERVICE: &str = "dev.stadiawave.companion.asr";

pub fn stored_api_key(provider_id: &str) -> Option<String> {
    keyring::Entry::new(ASR_KEYRING_SERVICE, provider_id)
        .ok()?
        .get_password()
        .ok()
        .filter(|key| !key.trim().is_empty())
}

pub fn store_api_key(provider_id: &str, value: &str) -> Result<()> {
    let entry = keyring::Entry::new(ASR_KEYRING_SERVICE, provider_id)
        .with_context(|| crate::i18n::t("asr.err_keyring_access").to_string())?;
    let value = value.trim();
    if value.is_empty() {
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(anyhow::Error::msg(crate::i18n::tf(
                "asr.err_keyring_delete",
                &[("err", &error.to_string())],
            ))),
        }
    } else {
        entry
            .set_password(value)
            .with_context(|| crate::i18n::t("asr.err_keyring_save").to_string())
    }
}

pub fn endpoint_storage_key(provider_id: &str) -> String {
    format!("asr.{provider_id}.endpoint")
}

pub fn model_storage_key(provider_id: &str) -> String {
    format!("asr.{provider_id}.model")
}

pub fn app_id_storage_key(provider_id: &str) -> String {
    format!("asr.{provider_id}.app_id")
}

pub async fn check(target: &Target) -> Result<String> {
    let provider = provider_by_id(&target.provider);
    match provider.kind {
        #[cfg(target_os = "macos")]
        Kind::VoxtMini => {
            let status = crate::voxtmini::check_status();
            if status.is_ready() {
                Ok(status.summary())
            } else {
                bail!("{}", status.summary())
            }
        }
        Kind::Streaming => crate::asr_stream::check_stream(target).await,
        Kind::OpenAiUpload => openai_check(provider, target).await,
        Kind::MiMoUpload => mimo_check(provider, target).await,
    }
}

pub async fn transcribe(
    target: &Target,
    model_override: Option<&str>,
    language: &str,
    recording: &Path,
) -> Result<String> {
    let provider = provider_by_id(&target.provider);
    match provider.kind {
        #[cfg(target_os = "macos")]
        Kind::VoxtMini => {
            bail!("{}", crate::i18n::t("asr.err_voxtmini_test_hint"))
        }
        Kind::Streaming => {
            // Replay a saved 16kHz WAV file through the streaming WebSocket client (for retry / test).
            let wav = fs::read(recording)
                .with_context(|| crate::i18n::t("asr.err_read_wav").to_string())?;
            let chunks = crate::asr_stream::wav_to_pcm_chunks(&wav)?;
            let mut effective = target.clone();
            if let Some(m) = model_override.map(str::trim).filter(|m| !m.is_empty()) {
                effective.model = m.to_owned();
            }
            let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
            for chunk in chunks {
                let _ = tx.send(chunk);
            }
            drop(tx);
            let text = crate::asr_stream::run_stream(&effective, language, rx, |_| {}).await?;
            ensure!(
                !text.trim().is_empty(),
                "{}",
                crate::i18n::t("asr.err_no_speech")
            );
            Ok(text)
        }
        Kind::OpenAiUpload => {
            openai_transcribe(provider, target, model_override, language, recording).await
        }
        Kind::MiMoUpload => {
            mimo_transcribe(provider, target, model_override, language, recording).await
        }
    }
}

fn client(timeout: Duration) -> Result<Client> {
    Ok(Client::builder()
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(timeout)
        .build()?)
}

fn transcription_url(endpoint: &Url) -> Result<Url> {
    let base = endpoint.as_str().trim_end_matches('/');
    let full = if base.ends_with("/audio/transcriptions") {
        base.to_owned()
    } else if base.ends_with("/v1") || base.ends_with("/v4") {
        format!("{base}/audio/transcriptions")
    } else {
        format!("{base}/v1/audio/transcriptions")
    };
    Url::parse(&full).with_context(|| crate::i18n::t("asr.err_join_url").to_string())
}

fn effective_endpoint<'a>(provider: &'a Provider, target: &'a Target) -> &'a str {
    let trimmed = target.endpoint.trim();
    if trimmed.is_empty() {
        provider.default_endpoint
    } else {
        trimmed
    }
}

fn effective_model<'a>(
    provider: &'a Provider,
    target: &'a Target,
    override_model: Option<&'a str>,
) -> &'a str {
    if let Some(m) = override_model.map(str::trim).filter(|m| !m.is_empty()) {
        return m;
    }
    let trimmed = target.model.trim();
    if trimmed.is_empty() {
        provider.default_model
    } else {
        trimmed
    }
}

fn authorization(target: &Target) -> Option<String> {
    let key = target.api_key.trim();
    (!key.is_empty()).then(|| format!("Bearer {key}"))
}

fn failure(status: reqwest::StatusCode, body: &str) -> String {
    match status.as_u16() {
        401 | 403 => crate::i18n::t("asr.err_auth_rejected").to_string(),
        404 => crate::i18n::t("asr.err_not_found").to_string(),
        _ => {
            let body = body.trim();
            if body.is_empty() {
                crate::i18n::tf("asr.err_http_status", &[("status", &status.to_string())])
            } else {
                let detail: String = body.chars().take(200).collect();
                crate::i18n::tf(
                    "asr.err_http_status_detail",
                    &[("status", &status.to_string()), ("detail", &detail)],
                )
            }
        }
    }
}

/// Build a tiny 0.25s silent 16kHz mono 16-bit WAV to test auth + endpoint reachability.
fn silent_probe_wav() -> Vec<u8> {
    let samples = 4_000usize; // 0.25s @ 16kHz
    let data_bytes = (samples * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16_u32.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&16_000_u32.to_le_bytes());
    wav.extend_from_slice(&32_000_u32.to_le_bytes());
    wav.extend_from_slice(&2_u16.to_le_bytes());
    wav.extend_from_slice(&16_u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    wav.resize(44 + data_bytes as usize, 0);
    wav
}

fn build_multipart_body(boundary: &str, model: &str, language: &str, wav: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(wav.len() + 512);
    for (name, value) in [("model", model), ("language", language.trim())] {
        if !value.is_empty() {
            body.extend_from_slice(
                format!(
                    "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
                )
                .as_bytes(),
            );
        }
    }
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"dictation.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(wav);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

async fn openai_check(provider: &Provider, target: &Target) -> Result<String> {
    let ep_raw = effective_endpoint(provider, target);
    let endpoint = provider.validate(ep_raw)?;
    if !provider.key_optional && target.api_key.trim().is_empty() {
        bail!("{}", crate::i18n::t("asr.err_enter_api_key"));
    }
    let model = effective_model(provider, target, None);
    ensure!(
        !model.is_empty(),
        "{}",
        crate::i18n::t("asr.err_enter_model")
    );

    let url = transcription_url(&endpoint)?;
    let boundary = uuid::Uuid::new_v4().simple().to_string();
    let wav = silent_probe_wav();
    let body = build_multipart_body(&boundary, model, "", &wav);
    let mut request = client(Duration::from_secs(12))?
        .post(url)
        .header(
            CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(body);
    if let Some(value) = authorization(target) {
        request = request.header("Authorization", value);
    }
    let response = request
        .send()
        .await
        .with_context(|| crate::i18n::t("asr.err_connect").to_string())?;
    let status = response.status();
    if status.is_success() {
        return Ok(crate::i18n::tf("asr.check_ok", &[("model", model)]));
    }
    let text = response.text().await.unwrap_or_default();
    bail!("{}", failure(status, &text))
}

async fn openai_transcribe(
    provider: &Provider,
    target: &Target,
    model_override: Option<&str>,
    language: &str,
    recording: &Path,
) -> Result<String> {
    let ep_raw = effective_endpoint(provider, target);
    let endpoint = provider.validate(ep_raw)?;
    let model = effective_model(provider, target, model_override);
    ensure!(!model.is_empty(), "{}", crate::i18n::t("asr.err_no_model"));

    let wav =
        fs::read(recording).with_context(|| crate::i18n::t("asr.err_read_wav").to_string())?;
    ensure!(wav.len() > 44, "{}", crate::i18n::t("asr.err_empty_audio"));

    let boundary = uuid::Uuid::new_v4().simple().to_string();
    let body = build_multipart_body(&boundary, model, language, &wav);
    let mut request = client(Duration::from_secs(90))?
        .post(transcription_url(&endpoint)?)
        .header(
            CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(body);
    if let Some(value) = authorization(target) {
        request = request.header("Authorization", value);
    }
    let response = request
        .send()
        .await
        .with_context(|| crate::i18n::t("asr.err_connect").to_string())?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        bail!("{}", failure(status, &body));
    }
    let transcript = response
        .json::<Transcript>()
        .await
        .with_context(|| crate::i18n::t("asr.err_invalid_response").to_string())?;
    let text = transcript.text.trim().to_owned();
    ensure!(!text.is_empty(), "{}", crate::i18n::t("asr.err_no_speech"));
    Ok(text)
}

fn mimo_url(endpoint: &Url) -> Result<Url> {
    let base = endpoint.as_str().trim_end_matches('/');
    let full = if base.ends_with("/chat/completions") {
        base.to_owned()
    } else {
        format!("{base}/chat/completions")
    };
    Url::parse(&full).with_context(|| crate::i18n::t("asr.err_mimo_url").to_string())
}

fn mimo_language(lang: &str) -> &'static str {
    let base = lang
        .trim()
        .to_ascii_lowercase()
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_owned();
    match base.as_str() {
        "zh" => "zh",
        "en" => "en",
        _ => "auto",
    }
}

fn mimo_body(model: &str, wav: &[u8], language: &str) -> Value {
    let data_uri = format!(
        "data:audio/wav;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(wav)
    );
    json!({
        "model": model,
        "messages": [{
            "role": "user",
            "content": [{
                "type": "input_audio",
                "input_audio": { "data": data_uri }
            }]
        }],
        "asr_options": { "language": mimo_language(language) }
    })
}

fn mimo_parse_text(raw: &str) -> Result<String> {
    let v: Value = serde_json::from_str(raw)
        .with_context(|| crate::i18n::t("asr.err_mimo_invalid").to_string())?;
    let content = v
        .pointer("/choices/0/message/content")
        .with_context(|| crate::i18n::t("asr.err_mimo_missing_content").to_string())?;
    if let Some(s) = content.as_str() {
        return Ok(s.trim().to_owned());
    }
    if let Some(parts) = content.as_array() {
        let mut out = String::new();
        for p in parts {
            if let Some(t) = p.get("text").and_then(Value::as_str) {
                out.push_str(t);
            }
        }
        return Ok(out.trim().to_owned());
    }
    bail!("{}", crate::i18n::t("asr.err_mimo_unsupported"))
}

async fn mimo_check(provider: &Provider, target: &Target) -> Result<String> {
    let ep_raw = effective_endpoint(provider, target);
    let endpoint = provider.validate(ep_raw)?;
    if target.api_key.trim().is_empty() {
        bail!("{}", crate::i18n::t("asr.err_mimo_key"));
    }
    let model = effective_model(provider, target, None);
    let url = mimo_url(&endpoint)?;
    let wav = silent_probe_wav();
    let mut request = client(Duration::from_secs(12))?
        .post(url)
        .json(&mimo_body(model, &wav, ""));
    if let Some(value) = authorization(target) {
        request = request.header("Authorization", value);
    }
    let response = request
        .send()
        .await
        .with_context(|| crate::i18n::t("asr.err_mimo_connect").to_string())?;
    let status = response.status();
    if status.is_success() {
        return Ok(crate::i18n::tf("asr.check_ok", &[("model", model)]));
    }
    let text = response.text().await.unwrap_or_default();
    bail!("{}", failure(status, &text))
}

async fn mimo_transcribe(
    provider: &Provider,
    target: &Target,
    model_override: Option<&str>,
    language: &str,
    recording: &Path,
) -> Result<String> {
    let ep_raw = effective_endpoint(provider, target);
    let endpoint = provider.validate(ep_raw)?;
    let model = effective_model(provider, target, model_override);
    let wav =
        fs::read(recording).with_context(|| crate::i18n::t("asr.err_read_wav").to_string())?;
    ensure!(wav.len() > 44, "{}", crate::i18n::t("asr.err_empty_audio"));
    let mut request = client(Duration::from_secs(90))?
        .post(mimo_url(&endpoint)?)
        .json(&mimo_body(model, &wav, language));
    if let Some(value) = authorization(target) {
        request = request.header("Authorization", value);
    }
    let response = request
        .send()
        .await
        .with_context(|| crate::i18n::t("asr.err_mimo_connect").to_string())?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        bail!("{}", failure(status, &body));
    }
    let raw = response.text().await.unwrap_or_default();
    let text = mimo_parse_text(&raw)?;
    ensure!(!text.is_empty(), "{}", crate::i18n::t("asr.err_no_speech"));
    Ok(text)
}

fn remote_endpoint(value: &str) -> Result<Url> {
    let url = Url::parse(value.trim())
        .with_context(|| crate::i18n::t("asr.err_url_format").to_string())?;
    ensure!(
        matches!(url.scheme(), "http" | "https"),
        "{}",
        crate::i18n::t("asr.err_url_scheme")
    );
    ensure!(
        url.host_str().is_some(),
        "{}",
        crate::i18n::t("asr.err_url_host")
    );
    ensure!(
        url.username().is_empty() && url.password().is_none(),
        "{}",
        crate::i18n::t("asr.err_url_userinfo")
    );
    ensure!(
        url.query().is_none() && url.fragment().is_none(),
        "{}",
        crate::i18n::t("asr.err_url_query")
    );
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::{CUSTOM_ID, Kind, provider_by_id, remote_endpoint, transcription_url};
    use reqwest::Url;

    #[test]
    fn default_provider_matches_platform() {
        let provider = super::default_provider();
        #[cfg(target_os = "macos")]
        assert_eq!(provider.kind, Kind::VoxtMini);
        #[cfg(not(target_os = "macos"))]
        assert_eq!(provider.id, "doubao");
    }

    #[test]
    fn remote_presets_have_valid_defaults() {
        let presets: Vec<_> = super::remote_presets().collect();
        assert_eq!(presets.len(), 7);
        for p in presets {
            assert!(p.validate(p.default_endpoint).is_ok(), "{}", p.id);
            assert!(!p.default_model.is_empty(), "{}", p.id);
        }
    }

    #[test]
    fn legacy_and_unknown_providers_resolve_cleanly() {
        assert_eq!(provider_by_id("openai-compatible").id, CUSTOM_ID);
        assert_eq!(provider_by_id("local-openai").id, CUSTOM_ID);
        assert_eq!(provider_by_id("missing").id, super::default_provider().id);
    }

    #[test]
    fn transcription_urls_handle_v1_v4_and_full_paths() {
        let root = Url::parse("https://api.example.com").unwrap();
        assert_eq!(
            transcription_url(&root).unwrap().as_str(),
            "https://api.example.com/v1/audio/transcriptions"
        );
        let with_v1 = Url::parse("https://api.openai.com/v1/").unwrap();
        assert_eq!(
            transcription_url(&with_v1).unwrap().as_str(),
            "https://api.openai.com/v1/audio/transcriptions"
        );
        let glm = Url::parse("https://open.bigmodel.cn/api/paas/v4/audio/transcriptions").unwrap();
        assert_eq!(
            transcription_url(&glm).unwrap().as_str(),
            "https://open.bigmodel.cn/api/paas/v4/audio/transcriptions"
        );
        assert!(remote_endpoint("https://api.example.com").is_ok());
        assert!(remote_endpoint("ftp://api.example.com").is_err());
        assert!(remote_endpoint("https://user:pw@api.example.com").is_err());
    }
}
