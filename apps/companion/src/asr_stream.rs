use std::{
    collections::BTreeMap,
    io::{Read, Write},
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use base64::Engine;
use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use futures_util::{SinkExt, StreamExt};
use reqwest::Url;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{
        Message,
        client::IntoClientRequest,
        http::header::{HeaderName, HeaderValue},
    },
};

use crate::asr;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
const FINAL_TIMEOUT: Duration = Duration::from_secs(15);
/// 100 ms of 16 kHz mono 16-bit PCM = 3200 bytes.
const PCM_CHUNK_BYTES: usize = 3200;

/// Validate a WebSocket endpoint URL (`wss://`, or `ws://` on loopback).
pub fn validate_ws_endpoint(raw: &str) -> Result<Url> {
    let raw = raw.trim();
    ensure!(
        !raw.is_empty(),
        "{}",
        crate::i18n::t("asr_stream.err_ws_empty")
    );
    let mut url =
        Url::parse(raw).with_context(|| crate::i18n::t("asr.err_url_format").to_string())?;
    match url.scheme() {
        "https" => {
            let _ = url.set_scheme("wss");
        }
        "http" => {
            let _ = url.set_scheme("ws");
        }
        "wss" | "ws" => {}
        other => bail!(
            "{}",
            crate::i18n::tf("asr_stream.err_ws_scheme", &[("scheme", other)])
        ),
    }
    if url.scheme() == "ws" {
        let host = url.host_str().unwrap_or_default();
        let loopback = matches!(host, "localhost" | "127.0.0.1" | "::1" | "[::1]");
        ensure!(
            loopback,
            "{}",
            crate::i18n::t("asr_stream.err_ws_wss_required")
        );
    }
    Ok(url)
}

/// Extract raw PCM16 payload from a 16 kHz mono WAV file and split it into 100 ms chunks.
pub fn wav_to_pcm_chunks(wav: &[u8]) -> Result<Vec<Vec<u8>>> {
    ensure!(
        wav.len() > 44 && &wav[0..4] == b"RIFF" && &wav[8..12] == b"WAVE",
        "{}",
        crate::i18n::t("asr_stream.err_invalid_wav")
    );
    let mut offset = 12usize;
    let mut pcm: Option<&[u8]> = None;
    while offset + 8 <= wav.len() {
        let id = &wav[offset..offset + 4];
        let size = u32::from_le_bytes([
            wav[offset + 4],
            wav[offset + 5],
            wav[offset + 6],
            wav[offset + 7],
        ]) as usize;
        offset += 8;
        let end = (offset + size).min(wav.len());
        if id == b"data" {
            pcm = Some(&wav[offset..end]);
            break;
        }
        offset = end + (size % 2);
    }
    let pcm = pcm.with_context(|| crate::i18n::t("asr_stream.err_no_data_chunk").to_string())?;
    ensure!(
        !pcm.is_empty(),
        "{}",
        crate::i18n::t("asr_stream.err_empty_audio")
    );
    Ok(pcm.chunks(PCM_CHUNK_BYTES).map(|c| c.to_vec()).collect())
}

/// Verify credentials and handshake for a streaming provider (connect + start + close).
pub async fn check_stream(target: &asr::Target) -> Result<String> {
    let provider = asr::provider_by_id(&target.provider);
    match provider.id {
        "doubao" => doubao_check(provider, target).await,
        "aliyun" => aliyun_check(provider, target).await,
        "gemini" => gemini_check(provider, target).await,
        other => bail!(
            "{}",
            crate::i18n::tf("asr_stream.err_unsupported_protocol", &[("id", other)])
        ),
    }
}

/// Run a real-time streaming ASR session, forwarding 16 kHz mono PCM16 chunks
/// from `pcm_rx` until the sender closes, invoking `on_partial` as interim text
/// arrives, and returning the final recognized transcript.
pub async fn run_stream(
    target: &asr::Target,
    language: &str,
    pcm_rx: mpsc::UnboundedReceiver<Vec<u8>>,
    on_partial: impl FnMut(String) + Send,
) -> Result<String> {
    let provider = asr::provider_by_id(&target.provider);
    match provider.id {
        "doubao" => doubao_stream(provider, target, language, pcm_rx, on_partial).await,
        "aliyun" => aliyun_stream(provider, target, language, pcm_rx, on_partial).await,
        "gemini" => gemini_stream(provider, target, language, pcm_rx, on_partial).await,
        other => bail!(
            "{}",
            crate::i18n::tf("asr_stream.err_unsupported_protocol", &[("id", other)])
        ),
    }
}

// ============================================================================
// 1. Doubao (Volcengine SAUC binary framing WebSocket)
// ============================================================================

const DOUBAO_PROTO_VER: u8 = 0x1;
const DOUBAO_MSG_FULL_CLIENT: u8 = 0x1;
const DOUBAO_MSG_AUDIO_ONLY: u8 = 0x2;
const DOUBAO_MSG_FULL_SERVER: u8 = 0x9;
const DOUBAO_MSG_SERVER_ACK: u8 = 0xB;
const DOUBAO_MSG_SERVER_ERR: u8 = 0xF;

const DOUBAO_FLAG_SEQ: u8 = 0x1;
const DOUBAO_FLAG_LAST: u8 = 0x2;
const DOUBAO_FLAG_EVENT: u8 = 0x4;

const DOUBAO_SER_NONE: u8 = 0x0;
const DOUBAO_SER_JSON: u8 = 0x1;
const DOUBAO_COMP_NONE: u8 = 0x0;
const DOUBAO_COMP_GZIP: u8 = 0x1;

#[derive(Debug, Clone)]
struct DoubaoFrame {
    msg_type: u8,
    flags: u8,
    serialization: u8,
    compression: u8,
    seq: i32,
    code: u32,
    payload: Vec<u8>,
}

impl DoubaoFrame {
    fn is_last(&self) -> bool {
        (self.flags & DOUBAO_FLAG_LAST) != 0
            || ((self.flags & DOUBAO_FLAG_SEQ) != 0 && self.seq < 0)
    }

    fn encode(&self) -> Result<Vec<u8>> {
        let payload = match self.compression {
            DOUBAO_COMP_NONE => self.payload.clone(),
            DOUBAO_COMP_GZIP => {
                let mut enc = GzEncoder::new(Vec::new(), Compression::default());
                enc.write_all(&self.payload)?;
                enc.finish()?
            }
            c => bail!(
                "{}",
                crate::i18n::tf("asr_stream.err_unknown_comp", &[("code", &c.to_string())])
            ),
        };
        let mut out = Vec::with_capacity(16 + payload.len());
        out.push((DOUBAO_PROTO_VER << 4) | 1);
        out.push((self.msg_type << 4) | (self.flags & 0x0F));
        out.push((self.serialization << 4) | (self.compression & 0x0F));
        out.push(0);
        if (self.flags & DOUBAO_FLAG_SEQ) != 0 {
            out.extend_from_slice(&self.seq.to_be_bytes());
        }
        if self.msg_type == DOUBAO_MSG_SERVER_ERR {
            out.extend_from_slice(&self.code.to_be_bytes());
        }
        if self.msg_type != DOUBAO_MSG_SERVER_ACK {
            out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        }
        out.extend_from_slice(&payload);
        Ok(out)
    }

    fn decode(raw: &[u8]) -> Result<Self> {
        ensure!(
            raw.len() >= 4,
            "{}",
            crate::i18n::t("asr_stream.err_doubao_short_frame")
        );
        ensure!(
            (raw[0] >> 4) == DOUBAO_PROTO_VER,
            "{}",
            crate::i18n::t("asr_stream.err_doubao_proto")
        );
        let hsize = ((raw[0] & 0x0F) as usize) * 4;
        ensure!(
            hsize >= 4 && hsize <= raw.len(),
            "{}",
            crate::i18n::t("asr_stream.err_doubao_header")
        );
        let msg_type = raw[1] >> 4;
        let flags = raw[1] & 0x0F;
        let serialization = raw[2] >> 4;
        let compression = raw[2] & 0x0F;
        let mut p = &raw[hsize..];
        let mut read_u32 = || -> Result<u32> {
            ensure!(
                p.len() >= 4,
                "{}",
                crate::i18n::t("asr_stream.err_doubao_truncated_frame")
            );
            let v = u32::from_be_bytes([p[0], p[1], p[2], p[3]]);
            p = &p[4..];
            Ok(v)
        };
        let seq = if (flags & DOUBAO_FLAG_SEQ) != 0 {
            read_u32()? as i32
        } else {
            0
        };
        if (flags & DOUBAO_FLAG_EVENT) != 0 {
            let _ = read_u32()?;
        }
        let code = if msg_type == DOUBAO_MSG_SERVER_ERR {
            read_u32()?
        } else {
            0
        };
        let body = if msg_type != DOUBAO_MSG_SERVER_ACK {
            let len = read_u32()? as usize;
            ensure!(
                len <= p.len(),
                "{}",
                crate::i18n::t("asr_stream.err_doubao_truncated_payload")
            );
            &p[..len]
        } else {
            p
        };
        let payload = match compression {
            DOUBAO_COMP_NONE => body.to_vec(),
            DOUBAO_COMP_GZIP => {
                if body.is_empty() {
                    Vec::new()
                } else {
                    let mut dec = GzDecoder::new(body);
                    let mut buf = Vec::new();
                    dec.read_to_end(&mut buf).with_context(|| {
                        crate::i18n::t("asr_stream.err_doubao_gzip").to_string()
                    })?;
                    buf
                }
            }
            c => bail!(
                "{}",
                crate::i18n::tf("asr_stream.err_doubao_comp", &[("code", &c.to_string())])
            ),
        };
        Ok(Self {
            msg_type,
            flags,
            serialization,
            compression,
            seq,
            code,
            payload,
        })
    }
}

fn doubao_ws_request(
    provider: &asr::Provider,
    target: &asr::Target,
) -> Result<(
    tokio_tungstenite::tungstenite::http::Request<()>,
    String,
    Url,
)> {
    let key = target.api_key.trim();
    ensure!(
        !key.is_empty(),
        "{}",
        crate::i18n::t("asr_stream.err_doubao_key")
    );
    let model = if target.model.trim().is_empty() {
        provider.default_model
    } else {
        target.model.trim()
    };
    let ep_raw = if target.endpoint.trim().is_empty() {
        provider.default_endpoint
    } else {
        target.endpoint.trim()
    };
    let url = validate_ws_endpoint(ep_raw)?;
    let mut req = url
        .as_str()
        .into_client_request()
        .with_context(|| crate::i18n::t("asr_stream.err_doubao_req").to_string())?;
    let id = uuid::Uuid::new_v4().to_string();
    let headers = req.headers_mut();
    let app_id = target.app_id.trim();
    if app_id.is_empty() {
        headers.insert(
            HeaderName::from_static("x-api-key"),
            HeaderValue::from_str(key)?,
        );
    } else {
        headers.insert(
            HeaderName::from_static("x-api-app-key"),
            HeaderValue::from_str(app_id)?,
        );
        headers.insert(
            HeaderName::from_static("x-api-access-key"),
            HeaderValue::from_str(key)?,
        );
    }
    headers.insert(
        HeaderName::from_static("x-api-resource-id"),
        HeaderValue::from_str(model)?,
    );
    headers.insert(
        HeaderName::from_static("x-api-request-id"),
        HeaderValue::from_str(&id)?,
    );
    headers.insert(
        HeaderName::from_static("x-api-connect-id"),
        HeaderValue::from_str(&id)?,
    );
    Ok((req, model.to_owned(), url))
}

fn doubao_init_payload(url: &Url, language: &str) -> Vec<u8> {
    let path = url.path().trim_end_matches('/').to_ascii_lowercase();
    let is_nostream = path.ends_with("/bigmodel_nostream");
    let is_async = !is_nostream && !path.ends_with("/bigmodel");

    let mut audio = json!({
        "format": "pcm",
        "codec": "raw",
        "rate": 16000,
        "bits": 16,
        "channel": 1
    });
    let mut request = json!({
        "model_name": "bigmodel",
        "enable_itn": true,
        "enable_punc": true,
        "enable_ddc": true,
        "show_utterances": true
    });
    if is_async {
        request["enable_nonstream"] = json!(true);
    }
    let lang = language.trim().to_ascii_lowercase();
    if is_nostream && !lang.is_empty() && !lang.starts_with("zh") {
        audio["language"] = json!(match lang.as_str() {
            "en" => "en-US",
            "ja" => "ja-JP",
            "ko" => "ko-KR",
            other => other,
        });
    }
    serde_json::to_vec(&json!({
        "user": { "uid": "stadiawave" },
        "audio": audio,
        "request": request
    }))
    .unwrap_or_default()
}

fn doubao_parse_text(payload: &[u8]) -> Option<String> {
    let v: Value = serde_json::from_slice(payload).ok()?;
    let res = v.get("result")?;
    let extract = |obj: &Value| -> String {
        if let Some(t) = obj.get("text").and_then(Value::as_str)
            && !t.trim().is_empty()
        {
            return t.trim().to_owned();
        }
        if let Some(arr) = obj.get("utterances").and_then(Value::as_array) {
            let mut out = String::new();
            for u in arr {
                if let Some(t) = u.get("text").and_then(Value::as_str) {
                    out.push_str(t);
                }
            }
            return out.trim().to_owned();
        }
        String::new()
    };
    if let Some(arr) = res.as_array() {
        let joined: String = arr.iter().map(extract).collect();
        Some(joined)
    } else if res.is_object() {
        Some(extract(res))
    } else {
        None
    }
}

async fn doubao_check(provider: &asr::Provider, target: &asr::Target) -> Result<String> {
    let (req, model, url) = doubao_ws_request(provider, target)?;
    let (mut ws, _) = tokio::time::timeout(CONNECT_TIMEOUT, connect_async(req))
        .await
        .with_context(|| crate::i18n::t("asr_stream.err_doubao_timeout").to_string())?
        .with_context(|| crate::i18n::t("asr_stream.err_doubao_connect").to_string())?;
    let init = DoubaoFrame {
        msg_type: DOUBAO_MSG_FULL_CLIENT,
        flags: 0,
        serialization: DOUBAO_SER_JSON,
        compression: DOUBAO_COMP_GZIP,
        seq: 0,
        code: 0,
        payload: doubao_init_payload(&url, ""),
    }
    .encode()?;
    ws.send(Message::Binary(init.into())).await?;
    let msg = tokio::time::timeout(CONNECT_TIMEOUT, ws.next())
        .await
        .with_context(|| crate::i18n::t("asr_stream.err_doubao_handshake_timeout").to_string())?
        .with_context(|| crate::i18n::t("asr_stream.err_doubao_closed").to_string())??;
    if let Message::Binary(data) = msg {
        let frame = DoubaoFrame::decode(&data)?;
        if frame.msg_type == DOUBAO_MSG_SERVER_ERR {
            let detail = String::from_utf8_lossy(&frame.payload);
            bail!(
                "{}",
                crate::i18n::tf(
                    "asr_stream.err_doubao_rejected",
                    &[("code", &frame.code.to_string()), ("detail", detail.trim())]
                )
            );
        }
    }
    let _ = ws.close(None).await;
    Ok(crate::i18n::tf(
        "asr_stream.connected_ready",
        &[
            (
                "label",
                provider.localized_label(crate::i18n::current_locale()),
            ),
            ("model", &model),
        ],
    ))
}

async fn doubao_stream(
    provider: &asr::Provider,
    target: &asr::Target,
    language: &str,
    mut pcm_rx: mpsc::UnboundedReceiver<Vec<u8>>,
    mut on_partial: impl FnMut(String) + Send,
) -> Result<String> {
    let (req, _model, url) = doubao_ws_request(provider, target)?;
    let (ws, _) = tokio::time::timeout(CONNECT_TIMEOUT, connect_async(req))
        .await
        .with_context(|| crate::i18n::t("asr_stream.err_doubao_timeout").to_string())?
        .with_context(|| crate::i18n::t("asr_stream.err_doubao_connect_short").to_string())?;
    let (mut sink, mut stream) = ws.split();

    let init = DoubaoFrame {
        msg_type: DOUBAO_MSG_FULL_CLIENT,
        flags: 0,
        serialization: DOUBAO_SER_JSON,
        compression: DOUBAO_COMP_GZIP,
        seq: 0,
        code: 0,
        payload: doubao_init_payload(&url, language),
    }
    .encode()?;
    sink.send(Message::Binary(init.into())).await?;

    // Wait for initial ACK/response
    if let Some(first) = tokio::time::timeout(CONNECT_TIMEOUT, stream.next())
        .await
        .with_context(|| crate::i18n::t("asr_stream.err_doubao_ack_timeout").to_string())?
    {
        if let Message::Binary(data) = first? {
            let frame = DoubaoFrame::decode(&data)?;
            if frame.msg_type == DOUBAO_MSG_SERVER_ERR {
                let detail = String::from_utf8_lossy(&frame.payload);
                bail!(
                    "{}",
                    crate::i18n::tf(
                        "asr_stream.err_doubao_service",
                        &[("code", &frame.code.to_string()), ("detail", detail.trim())]
                    )
                );
            }
        }
    }

    // Spawn sender: batch into ~200 ms (6400 B) packets, send FlagLast on EOF
    let send_task = tokio::spawn(async move {
        let mut buf = Vec::with_capacity(6400 * 2);
        while let Some(chunk) = pcm_rx.recv().await {
            buf.extend_from_slice(&chunk);
            while buf.len() >= 6400 {
                let pkt: Vec<u8> = buf.drain(..6400).collect();
                let wire = DoubaoFrame {
                    msg_type: DOUBAO_MSG_AUDIO_ONLY,
                    flags: 0,
                    serialization: DOUBAO_SER_NONE,
                    compression: DOUBAO_COMP_GZIP,
                    seq: 0,
                    code: 0,
                    payload: pkt,
                }
                .encode()?;
                sink.send(Message::Binary(wire.into())).await?;
            }
        }
        let last = DoubaoFrame {
            msg_type: DOUBAO_MSG_AUDIO_ONLY,
            flags: DOUBAO_FLAG_LAST,
            serialization: DOUBAO_SER_NONE,
            compression: DOUBAO_COMP_GZIP,
            seq: 0,
            code: 0,
            payload: buf,
        }
        .encode()?;
        sink.send(Message::Binary(last.into())).await?;
        Ok::<(), anyhow::Error>(())
    });

    let mut latest = String::new();
    let recv_res: Result<()> = async {
        while let Some(msg) = tokio::time::timeout(FINAL_TIMEOUT, stream.next())
            .await
            .with_context(|| crate::i18n::t("asr_stream.err_doubao_final_timeout").to_string())?
        {
            let msg = msg?;
            match msg {
                Message::Binary(data) => {
                    let frame = DoubaoFrame::decode(&data)?;
                    match frame.msg_type {
                        DOUBAO_MSG_SERVER_ERR => {
                            if frame.code == 45000002 {
                                // Empty audio
                                break;
                            }
                            let detail = String::from_utf8_lossy(&frame.payload);
                            bail!(
                                "{}",
                                crate::i18n::tf(
                                    "asr_stream.err_doubao_service",
                                    &[("code", &frame.code.to_string()), ("detail", detail.trim())]
                                )
                            );
                        }
                        DOUBAO_MSG_FULL_SERVER => {
                            if let Some(t) = doubao_parse_text(&frame.payload)
                                && !t.is_empty()
                            {
                                latest = t.clone();
                                on_partial(t);
                            }
                            if frame.is_last() {
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
        Ok(())
    }
    .await;

    let _ = send_task.await;
    recv_res?;
    Ok(latest.trim().to_owned())
}

// ============================================================================
// 2. Alibaba Cloud Model Studio (DashScope Inference + Realtime WebSocket)
// ============================================================================

const ALIYUN_INFERENCE_PATH: &str = "/api-ws/v1/inference";
const ALIYUN_REALTIME_PATH: &str = "/api-ws/v1/realtime";

fn aliyun_is_realtime(model: &str) -> bool {
    model
        .trim()
        .to_ascii_lowercase()
        .starts_with("qwen3-asr-flash-realtime")
}

pub fn aliyun_endpoint(raw: &str, model: &str) -> Result<Url> {
    let realtime = aliyun_is_realtime(model);
    let raw = raw.trim();
    let base = if raw.is_empty() {
        if realtime {
            format!("wss://dashscope.aliyuncs.com{ALIYUN_REALTIME_PATH}")
        } else {
            format!("wss://dashscope.aliyuncs.com{ALIYUN_INFERENCE_PATH}")
        }
    } else {
        raw.to_owned()
    };
    let mut url = validate_ws_endpoint(&base)?;
    let want = if realtime {
        ALIYUN_REALTIME_PATH
    } else {
        ALIYUN_INFERENCE_PATH
    };
    let low = url.path().trim_end_matches('/').to_ascii_lowercase();
    if low.ends_with(ALIYUN_INFERENCE_PATH) {
        let trimmed = url.path().trim_end_matches('/');
        let prefix = &trimmed[..trimmed.len() - ALIYUN_INFERENCE_PATH.len()];
        url.set_path(&format!("{prefix}{want}"));
    } else if low.ends_with(ALIYUN_REALTIME_PATH) {
        let trimmed = url.path().trim_end_matches('/');
        let prefix = &trimmed[..trimmed.len() - ALIYUN_REALTIME_PATH.len()];
        url.set_path(&format!("{prefix}{want}"));
    } else if low.is_empty()
        || low.starts_with("/compatible-mode/")
        || low.starts_with("/api/v1/")
        || low == "/api-ws/v1"
    {
        url.set_path(want);
    }
    if realtime {
        let has_model = url.query_pairs().any(|(k, _)| k == "model");
        if !has_model {
            url.query_pairs_mut().append_pair("model", model.trim());
        }
    } else {
        let pairs: Vec<(String, String)> = url
            .query_pairs()
            .filter(|(k, _)| k != "model")
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        if pairs.is_empty() {
            url.set_query(None);
        } else {
            url.query_pairs_mut().clear().extend_pairs(pairs);
        }
    }
    Ok(url)
}

fn aliyun_ws_request(
    provider: &asr::Provider,
    target: &asr::Target,
) -> Result<(
    tokio_tungstenite::tungstenite::http::Request<()>,
    String,
    bool,
)> {
    let key = target.api_key.trim();
    ensure!(
        !key.is_empty(),
        "{}",
        crate::i18n::t("asr_stream.err_bailian_key")
    );
    let model = if target.model.trim().is_empty() {
        provider.default_model
    } else {
        target.model.trim()
    };
    let realtime = aliyun_is_realtime(model);
    let url = aliyun_endpoint(&target.endpoint, model)?;
    let mut req = url
        .as_str()
        .into_client_request()
        .with_context(|| crate::i18n::t("asr_stream.err_bailian_req").to_string())?;
    let headers = req.headers_mut();
    headers.insert(
        HeaderName::from_static("authorization"),
        HeaderValue::from_str(&format!("Bearer {key}"))?,
    );
    if realtime {
        headers.insert(
            HeaderName::from_static("openai-beta"),
            HeaderValue::from_static("realtime=v1"),
        );
    }
    Ok((req, model.to_owned(), realtime))
}

fn aliyun_start_msg(model: &str, realtime: bool, task_id: &str, language: &str) -> String {
    let lang = language
        .trim()
        .to_ascii_lowercase()
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_owned();
    if realtime {
        let mut session = json!({
            "modalities": ["text"],
            "input_audio_format": "pcm",
            "sample_rate": 16000,
            "turn_detection": {
                "type": "server_vad",
                "threshold": 0.35,
                "silence_duration_ms": 800
            }
        });
        if !lang.is_empty() {
            session["input_audio_transcription"] = json!({ "language": lang });
        }
        json!({
            "event_id": format!("event_{}", uuid::Uuid::new_v4().simple()),
            "type": "session.update",
            "session": session
        })
        .to_string()
    } else {
        let mut params = json!({
            "format": "pcm",
            "sample_rate": 16000
        });
        if !lang.is_empty() {
            params["language_hints"] = json!([lang]);
        }
        json!({
            "header": {
                "action": "run-task",
                "task_id": task_id,
                "streaming": "duplex"
            },
            "payload": {
                "task_group": "audio",
                "task": "asr",
                "function": "recognition",
                "model": model,
                "parameters": params,
                "input": {}
            }
        })
        .to_string()
    }
}

async fn aliyun_check(provider: &asr::Provider, target: &asr::Target) -> Result<String> {
    let (req, model, realtime) = aliyun_ws_request(provider, target)?;
    let (mut ws, _) = tokio::time::timeout(CONNECT_TIMEOUT, connect_async(req))
        .await
        .with_context(|| crate::i18n::t("asr_stream.err_bailian_timeout").to_string())?
        .with_context(|| crate::i18n::t("asr_stream.err_bailian_connect").to_string())?;
    let task_id = uuid::Uuid::new_v4().simple().to_string();
    ws.send(Message::Text(
        aliyun_start_msg(&model, realtime, &task_id, "").into(),
    ))
    .await?;

    let deadline = tokio::time::Instant::now() + CONNECT_TIMEOUT;
    loop {
        let remain = deadline.saturating_duration_since(tokio::time::Instant::now());
        ensure!(
            !remain.is_zero(),
            "{}",
            crate::i18n::t("asr_stream.err_bailian_ack_timeout")
        );
        let Some(msg) = tokio::time::timeout(remain, ws.next()).await.ok().flatten() else {
            bail!("{}", crate::i18n::t("asr_stream.err_bailian_closed"));
        };
        if let Message::Text(txt) = msg? {
            let v: Value = serde_json::from_str(&txt).unwrap_or(Value::Null);
            if realtime {
                let ty = v.get("type").and_then(Value::as_str).unwrap_or("");
                if ty == "session.updated" {
                    break;
                }
                if ty == "error" {
                    let msg = v
                        .pointer("/error/message")
                        .and_then(Value::as_str)
                        .unwrap_or(&txt);
                    bail!(
                        "{}",
                        crate::i18n::tf("asr_stream.err_bailian_rejected", &[("msg", msg)])
                    );
                }
            } else {
                let ev = v
                    .pointer("/header/event")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if ev == "task-started" {
                    break;
                }
                if ev == "task-failed" || ev == "error" {
                    let msg = v
                        .pointer("/header/error_message")
                        .and_then(Value::as_str)
                        .unwrap_or(&txt);
                    bail!(
                        "{}",
                        crate::i18n::tf("asr_stream.err_bailian_rejected", &[("msg", msg)])
                    );
                }
            }
        }
    }
    let _ = ws.close(None).await;
    Ok(crate::i18n::tf(
        "asr_stream.connected_ready",
        &[
            (
                "label",
                provider.localized_label(crate::i18n::current_locale()),
            ),
            ("model", &model),
        ],
    ))
}

async fn aliyun_stream(
    provider: &asr::Provider,
    target: &asr::Target,
    language: &str,
    mut pcm_rx: mpsc::UnboundedReceiver<Vec<u8>>,
    mut on_partial: impl FnMut(String) + Send,
) -> Result<String> {
    let (req, model, realtime) = aliyun_ws_request(provider, target)?;
    let (ws, _) = tokio::time::timeout(CONNECT_TIMEOUT, connect_async(req))
        .await
        .with_context(|| crate::i18n::t("asr_stream.err_bailian_timeout").to_string())?
        .with_context(|| crate::i18n::t("asr_stream.err_bailian_connect_short").to_string())?;
    let (mut sink, mut stream) = ws.split();

    let task_id = uuid::Uuid::new_v4().simple().to_string();
    sink.send(Message::Text(
        aliyun_start_msg(&model, realtime, &task_id, language).into(),
    ))
    .await?;

    // Wait for task-started / session.updated
    let deadline = tokio::time::Instant::now() + CONNECT_TIMEOUT;
    loop {
        let remain = deadline.saturating_duration_since(tokio::time::Instant::now());
        ensure!(
            !remain.is_zero(),
            "{}",
            crate::i18n::t("asr_stream.err_bailian_session_timeout")
        );
        let Some(msg) = tokio::time::timeout(remain, stream.next())
            .await
            .ok()
            .flatten()
        else {
            bail!("{}", crate::i18n::t("asr_stream.err_bailian_closed"));
        };
        if let Message::Text(txt) = msg? {
            let v: Value = serde_json::from_str(&txt).unwrap_or(Value::Null);
            if realtime {
                let ty = v.get("type").and_then(Value::as_str).unwrap_or("");
                if ty == "session.updated" {
                    break;
                }
                if ty == "error" {
                    let msg = v
                        .pointer("/error/message")
                        .and_then(Value::as_str)
                        .unwrap_or(&txt);
                    bail!(
                        "{}",
                        crate::i18n::tf("asr_stream.err_bailian_error", &[("msg", msg)])
                    );
                }
            } else {
                let ev = v
                    .pointer("/header/event")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if ev == "task-started" {
                    break;
                }
                if ev == "task-failed" || ev == "error" {
                    let msg = v
                        .pointer("/header/error_message")
                        .and_then(Value::as_str)
                        .unwrap_or(&txt);
                    bail!(
                        "{}",
                        crate::i18n::tf("asr_stream.err_bailian_error", &[("msg", msg)])
                    );
                }
            }
        }
    }

    let task_id_send = task_id.clone();
    let send_task = tokio::spawn(async move {
        while let Some(chunk) = pcm_rx.recv().await {
            if realtime {
                let msg = json!({
                    "event_id": format!("event_{}", uuid::Uuid::new_v4().simple()),
                    "type": "input_audio_buffer.append",
                    "audio": base64::engine::general_purpose::STANDARD.encode(&chunk)
                })
                .to_string();
                sink.send(Message::Text(msg.into())).await?;
            } else {
                sink.send(Message::Binary(chunk.into())).await?;
            }
        }
        let finish = if realtime {
            json!({
                "event_id": format!("event_{}", uuid::Uuid::new_v4().simple()),
                "type": "session.finish"
            })
            .to_string()
        } else {
            json!({
                "header": {
                    "action": "finish-task",
                    "task_id": task_id_send,
                    "streaming": "duplex"
                },
                "payload": { "input": {} }
            })
            .to_string()
        };
        sink.send(Message::Text(finish.into())).await?;
        Ok::<(), anyhow::Error>(())
    });

    let mut sentences: BTreeMap<String, String> = BTreeMap::new();
    let mut seq_fallback: usize = 0;
    let recv_res: Result<()> = async {
        while let Some(msg) = tokio::time::timeout(FINAL_TIMEOUT, stream.next())
            .await
            .with_context(|| crate::i18n::t("asr_stream.err_bailian_final_timeout").to_string())?
        {
            match msg? {
                Message::Text(txt) => {
                    let v: Value = serde_json::from_str(&txt).unwrap_or(Value::Null);
                    if realtime {
                        let ty = v.get("type").and_then(Value::as_str).unwrap_or("");
                        match ty {
                            "conversation.item.input_audio_transcription.text" => {
                                let id = v
                                    .get("item_id")
                                    .and_then(Value::as_str)
                                    .unwrap_or("0")
                                    .to_owned();
                                let t = v.get("text").and_then(Value::as_str).unwrap_or("");
                                let stash = v.get("stash").and_then(Value::as_str).unwrap_or("");
                                sentences.insert(id, format!("{t}{stash}"));
                                let combined: String = sentences.values().cloned().collect();
                                on_partial(combined);
                            }
                            "conversation.item.input_audio_transcription.completed" => {
                                let id = v
                                    .get("item_id")
                                    .and_then(Value::as_str)
                                    .unwrap_or("0")
                                    .to_owned();
                                let t = v.get("transcript").and_then(Value::as_str).unwrap_or("");
                                sentences.insert(id, t.to_owned());
                                let combined: String = sentences.values().cloned().collect();
                                on_partial(combined);
                            }
                            "session.finished" => break,
                            "error" | "conversation.item.input_audio_transcription.failed" => {
                                let msg = v
                                    .pointer("/error/message")
                                    .and_then(Value::as_str)
                                    .unwrap_or(&txt);
                                if !sentences.is_empty()
                                    && msg.to_ascii_lowercase().contains("task failed")
                                {
                                    break;
                                }
                                bail!(
                                    "{}",
                                    crate::i18n::tf(
                                        "asr_stream.err_bailian_error",
                                        &[("msg", msg)]
                                    )
                                );
                            }
                            _ => {}
                        }
                    } else {
                        let ev = v
                            .pointer("/header/event")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        match ev {
                            "result-generated" => {
                                if let Some(s) = v.pointer("/payload/output/sentence") {
                                    if s.get("heartbeat").and_then(Value::as_bool).unwrap_or(false)
                                    {
                                        continue;
                                    }
                                    let id = s
                                        .get("sentence_id")
                                        .and_then(|n| {
                                            n.as_i64()
                                                .map(|i| format!("{i:08}"))
                                                .or_else(|| n.as_str().map(str::to_owned))
                                        })
                                        .unwrap_or_else(|| {
                                            seq_fallback += 1;
                                            format!("{seq_fallback:08}")
                                        });
                                    let t = s.get("text").and_then(Value::as_str).unwrap_or("");
                                    sentences.insert(id, t.to_owned());
                                    let combined: String = sentences.values().cloned().collect();
                                    on_partial(combined);
                                }
                            }
                            "task-finished" => break,
                            "task-failed" | "error" => {
                                let msg = v
                                    .pointer("/header/error_message")
                                    .and_then(Value::as_str)
                                    .unwrap_or(&txt);
                                bail!(
                                    "{}",
                                    crate::i18n::tf(
                                        "asr_stream.err_bailian_error",
                                        &[("msg", msg)]
                                    )
                                );
                            }
                            _ => {}
                        }
                    }
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
        Ok(())
    }
    .await;

    let _ = send_task.await;
    recv_res?;
    let combined: String = sentences.values().cloned().collect();
    Ok(combined.trim().to_owned())
}

// ============================================================================
// 3. Google Gemini Live API WebSocket
// ============================================================================

const GEMINI_DEFAULT_PATH: &str =
    "/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";

fn gemini_connect_url(provider: &asr::Provider, target: &asr::Target) -> Result<(Url, String)> {
    let key = target.api_key.trim();
    ensure!(
        !key.is_empty(),
        "{}",
        crate::i18n::t("asr_stream.err_gemini_key")
    );
    let model = if target.model.trim().is_empty() {
        provider.default_model
    } else {
        target.model.trim()
    };
    let ep_raw = if target.endpoint.trim().is_empty() {
        provider.default_endpoint
    } else {
        target.endpoint.trim()
    };
    let mut url = validate_ws_endpoint(ep_raw)?;
    if url.path().is_empty() || url.path() == "/" {
        url.set_path(GEMINI_DEFAULT_PATH);
    }
    let pairs: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(k, _)| k != "key")
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    url.query_pairs_mut()
        .clear()
        .extend_pairs(pairs)
        .append_pair("key", key);
    Ok((url, model.to_owned()))
}

fn gemini_setup_msg(model: &str, language: &str) -> String {
    let model_ref = if model.starts_with("models/") {
        model.to_owned()
    } else {
        format!("models/{model}")
    };
    let mut langs = Vec::new();
    let l = language
        .trim()
        .to_ascii_lowercase()
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_owned();
    if !l.is_empty() {
        langs.push(l);
    }
    json!({
        "setup": {
            "model": model_ref,
            "generationConfig": {
                "responseModalities": ["TEXT"]
            },
            "inputAudioTranscription": {
                "languageCodes": langs,
                "mode": "SMART"
            }
        }
    })
    .to_string()
}

fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x3000..=0x303F
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0xFF00..=0xFFEF
            | 0x3040..=0x30FF
            | 0xAC00..=0xD7AF
    )
}

pub fn join_cjk_segments(segments: &[String]) -> String {
    let mut out = String::new();
    let mut last_char: Option<char> = None;
    for seg in segments {
        let s = seg.trim();
        if s.is_empty() {
            continue;
        }
        let first = s.chars().next().unwrap();
        if let Some(prev) = last_char
            && !is_cjk(prev)
            && !is_cjk(first)
        {
            out.push(' ');
        }
        out.push_str(s);
        last_char = s.chars().last();
    }
    out
}

fn gemini_extract_error(v: &Value) -> Option<String> {
    let err = v.get("error")?;
    if err.is_null() {
        return None;
    }
    if let Some(s) = err.as_str() {
        return Some(s.to_owned());
    }
    let msg = err
        .get("message")
        .and_then(Value::as_str)
        .or_else(|| err.get("status").and_then(Value::as_str))
        .unwrap_or_else(|| crate::i18n::t("asr_stream.err_gemini_default"));
    Some(msg.to_owned())
}

async fn gemini_check(provider: &asr::Provider, target: &asr::Target) -> Result<String> {
    let (url, model) = gemini_connect_url(provider, target)?;
    let (mut ws, _) = tokio::time::timeout(CONNECT_TIMEOUT, connect_async(url.as_str()))
        .await
        .with_context(|| crate::i18n::t("asr_stream.err_gemini_timeout").to_string())?
        .with_context(|| crate::i18n::t("asr_stream.err_gemini_connect").to_string())?;
    ws.send(Message::Text(gemini_setup_msg(&model, "").into()))
        .await?;
    let deadline = tokio::time::Instant::now() + CONNECT_TIMEOUT;
    loop {
        let remain = deadline.saturating_duration_since(tokio::time::Instant::now());
        ensure!(
            !remain.is_zero(),
            "{}",
            crate::i18n::t("asr_stream.err_gemini_setup_timeout")
        );
        let Some(msg) = tokio::time::timeout(remain, ws.next()).await.ok().flatten() else {
            bail!("{}", crate::i18n::t("asr_stream.err_gemini_closed"));
        };
        let bytes = match msg? {
            Message::Text(t) => t.as_bytes().to_vec(),
            Message::Binary(b) => b.to_vec(),
            Message::Close(f) => {
                let reason = f.map(|c| c.reason.to_string()).unwrap_or_default();
                bail!(
                    "{}",
                    crate::i18n::tf(
                        "asr_stream.err_gemini_closed_reason",
                        &[("reason", &reason)]
                    )
                );
            }
            _ => continue,
        };
        let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        if let Some(err) = gemini_extract_error(&v) {
            bail!(
                "{}",
                crate::i18n::tf("asr_stream.err_gemini_rejected", &[("err", &err)])
            );
        }
        if v.get("setupComplete").is_some() || v.get("setup_complete").is_some() {
            break;
        }
    }
    let _ = ws.close(None).await;
    Ok(crate::i18n::tf(
        "asr_stream.connected_ready",
        &[
            (
                "label",
                provider.localized_label(crate::i18n::current_locale()),
            ),
            ("model", &model),
        ],
    ))
}

async fn gemini_stream(
    provider: &asr::Provider,
    target: &asr::Target,
    language: &str,
    mut pcm_rx: mpsc::UnboundedReceiver<Vec<u8>>,
    mut on_partial: impl FnMut(String) + Send,
) -> Result<String> {
    let (url, model) = gemini_connect_url(provider, target)?;
    let (ws, _) = tokio::time::timeout(CONNECT_TIMEOUT, connect_async(url.as_str()))
        .await
        .with_context(|| crate::i18n::t("asr_stream.err_gemini_timeout").to_string())?
        .with_context(|| crate::i18n::t("asr_stream.err_gemini_connect_short").to_string())?;
    let (mut sink, mut stream) = ws.split();

    sink.send(Message::Text(gemini_setup_msg(&model, language).into()))
        .await?;

    let deadline = tokio::time::Instant::now() + CONNECT_TIMEOUT;
    loop {
        let remain = deadline.saturating_duration_since(tokio::time::Instant::now());
        ensure!(
            !remain.is_zero(),
            "{}",
            crate::i18n::t("asr_stream.err_gemini_setup_timeout")
        );
        let Some(msg) = tokio::time::timeout(remain, stream.next())
            .await
            .ok()
            .flatten()
        else {
            bail!("{}", crate::i18n::t("asr_stream.err_gemini_closed"));
        };
        let bytes = match msg? {
            Message::Text(t) => t.as_bytes().to_vec(),
            Message::Binary(b) => b.to_vec(),
            Message::Close(f) => {
                let reason = f.map(|c| c.reason.to_string()).unwrap_or_default();
                bail!(
                    "{}",
                    crate::i18n::tf(
                        "asr_stream.err_gemini_closed_reason",
                        &[("reason", &reason)]
                    )
                );
            }
            _ => continue,
        };
        let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        if let Some(err) = gemini_extract_error(&v) {
            bail!(
                "{}",
                crate::i18n::tf("asr_stream.err_gemini_error", &[("err", &err)])
            );
        }
        if v.get("setupComplete").is_some() || v.get("setup_complete").is_some() {
            break;
        }
    }

    let (done_tx, mut done_rx) = tokio::sync::oneshot::channel::<()>();
    let send_task = tokio::spawn(async move {
        while let Some(chunk) = pcm_rx.recv().await {
            let msg = json!({
                "realtimeInput": {
                    "audio": {
                        "data": base64::engine::general_purpose::STANDARD.encode(&chunk),
                        "mimeType": "audio/pcm;rate=16000"
                    }
                }
            })
            .to_string();
            sink.send(Message::Text(msg.into())).await?;
        }
        let end = json!({
            "realtimeInput": {
                "audioStreamEnd": true
            }
        })
        .to_string();
        sink.send(Message::Text(end.into())).await?;
        let _ = done_tx.send(());
        Ok::<(), anyhow::Error>(())
    });

    let mut settled: Vec<String> = Vec::new();
    let mut interim = String::new();
    let mut finishing = false;

    let recv_res: Result<()> = async {
        loop {
            if !finishing && done_rx.try_recv().is_ok() {
                finishing = true;
            }
            let wait = if finishing {
                Duration::from_secs(6)
            } else {
                FINAL_TIMEOUT
            };
            let next = tokio::time::timeout(wait, stream.next()).await;
            let Some(msg) = (match next {
                Ok(m) => m,
                Err(_) if finishing => break,
                Err(_) => {
                    return Err(anyhow!(
                        "{}",
                        crate::i18n::t("asr_stream.err_gemini_result_timeout")
                    ));
                }
            }) else {
                break;
            };
            let bytes = match msg? {
                Message::Text(t) => t.as_bytes().to_vec(),
                Message::Binary(b) => b.to_vec(),
                Message::Close(_) => break,
                _ => continue,
            };
            let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            if let Some(err) = gemini_extract_error(&v) {
                bail!(
                    "{}",
                    crate::i18n::tf("asr_stream.err_gemini_error", &[("err", &err)])
                );
            }
            if v.get("goAway").is_some() || v.get("go_away").is_some() {
                break;
            }
            if let Some(sc) = v.get("serverContent").or_else(|| v.get("server_content")) {
                if let Some(t) = sc
                    .get("interimInputTranscription")
                    .or_else(|| sc.get("interim_input_transcription"))
                    .and_then(|o| o.get("text"))
                    .and_then(Value::as_str)
                {
                    interim = t.trim().to_owned();
                    let mut preview = settled.clone();
                    if !interim.is_empty() {
                        preview.push(interim.clone());
                    }
                    on_partial(join_cjk_segments(&preview));
                }
                if let Some(t) = sc
                    .get("inputTranscription")
                    .or_else(|| sc.get("input_transcription"))
                    .and_then(|o| o.get("text"))
                    .and_then(Value::as_str)
                    && !t.trim().is_empty()
                {
                    settled.push(t.trim().to_owned());
                    interim.clear();
                    on_partial(join_cjk_segments(&settled));
                }
                let turn_complete = sc
                    .get("turnComplete")
                    .or_else(|| sc.get("turn_complete"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if turn_complete && finishing {
                    break;
                }
            }
        }
        Ok(())
    }
    .await;

    let _ = send_task.await;
    recv_res?;
    if !interim.is_empty() {
        settled.push(interim);
    }
    Ok(join_cjk_segments(&settled))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doubao_frame_gzip_roundtrip() {
        let frame = DoubaoFrame {
            msg_type: DOUBAO_MSG_FULL_SERVER,
            flags: DOUBAO_FLAG_LAST,
            serialization: DOUBAO_SER_JSON,
            compression: DOUBAO_COMP_GZIP,
            seq: 0,
            code: 0,
            payload: r#"{"result":{"text":"你好 Stadia Wave"}}"#.as_bytes().to_vec(),
        };
        let encoded = frame.encode().unwrap();
        let decoded = DoubaoFrame::decode(&encoded).unwrap();
        assert_eq!(decoded.msg_type, DOUBAO_MSG_FULL_SERVER);
        assert!(decoded.is_last());
        assert_eq!(
            doubao_parse_text(&decoded.payload).as_deref(),
            Some("你好 Stadia Wave")
        );
    }

    #[test]
    fn aliyun_endpoint_switches_between_inference_and_realtime() {
        let inf = aliyun_endpoint(
            "wss://dashscope.aliyuncs.com/api-ws/v1/realtime?model=old",
            "fun-asr-realtime",
        )
        .unwrap();
        assert_eq!(
            inf.as_str(),
            "wss://dashscope.aliyuncs.com/api-ws/v1/inference"
        );

        let rt = aliyun_endpoint(
            "wss://dashscope.aliyuncs.com/api-ws/v1/inference",
            "qwen3-asr-flash-realtime",
        )
        .unwrap();
        assert_eq!(
            rt.as_str(),
            "wss://dashscope.aliyuncs.com/api-ws/v1/realtime?model=qwen3-asr-flash-realtime"
        );
    }

    #[test]
    fn gemini_cjk_segment_join_avoids_extra_cjk_spaces() {
        let segs = vec!["你好".into(), "世界".into(), "hello".into(), "world".into()];
        assert_eq!(join_cjk_segments(&segs), "你好世界hello world");
    }
}
