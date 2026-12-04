use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use nsh_core::storage::Storage;
use reqwest::{Client, Url, redirect::Policy};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const CUSTOM_ID: &str = "custom";
const LLM_KEYRING_SERVICE: &str = "dev.stadiawave.companion.llm";

pub struct LlmProvider {
    pub id: &'static str,
    pub label: &'static str,
    pub summary: &'static str,
    pub default_endpoint: &'static str,
    pub default_model: &'static str,
    pub suggested_models: &'static [&'static str],
    pub key_url: &'static str,
    pub key_optional: bool,
}

impl LlmProvider {
    pub fn localized_label(&self, locale: crate::i18n::Locale) -> &'static str {
        match self.id {
            "zhipu" => crate::i18n::t_for(locale, "llm.zhipu.label"),
            CUSTOM_ID => crate::i18n::t_for(locale, "llm.custom.label"),
            _ => self.label,
        }
    }

    pub fn localized_summary(&self, locale: crate::i18n::Locale) -> &'static str {
        let key = match self.id {
            "deepseek" => "llm.deepseek.summary",
            "openai" => "llm.openai.summary",
            "zhipu" => "llm.zhipu.summary",
            CUSTOM_ID => "llm.custom.summary",
            _ => return self.summary,
        };
        crate::i18n::t_for(locale, key)
    }
}

pub const PROVIDERS: &[LlmProvider] = &[
    LlmProvider {
        id: "deepseek",
        label: "DeepSeek",
        summary: "性价比极高的代码与工具调用模型，适合快速编排手柄插件。",
        default_endpoint: "https://api.deepseek.com/v1/chat/completions",
        default_model: "deepseek-chat",
        suggested_models: &["deepseek-chat", "deepseek-reasoner"],
        key_url: "https://platform.deepseek.com/api_keys",
        key_optional: false,
    },
    LlmProvider {
        id: "openai",
        label: "OpenAI",
        summary: "OpenAI GPT 系列文本模型（支持标准 Function Calling）。",
        default_endpoint: "https://api.openai.com/v1/chat/completions",
        default_model: "gpt-4.1-mini",
        suggested_models: &["gpt-4.1-mini", "gpt-4.1", "gpt-4o-mini"],
        key_url: "https://platform.openai.com/api-keys",
        key_optional: false,
    },
    LlmProvider {
        id: "glm",
        label: "智谱 GLM",
        summary: "智谱开放平台 GLM 系列大模型（中文理解与脚本生成表现优秀）。",
        default_endpoint: "https://open.bigmodel.cn/api/paas/v4/chat/completions",
        default_model: "glm-4-plus",
        suggested_models: &["glm-4-plus", "glm-4-air", "glm-4.5"],
        key_url: "https://bigmodel.cn/usercenter/proj-mgmt/apikeys",
        key_optional: false,
    },
    LlmProvider {
        id: CUSTOM_ID,
        label: "自定义 OpenAI 兼容",
        summary: "兼容 OpenAI Chat Completions 接口的中转站、Ollama 或本地推理服务。",
        default_endpoint: "",
        default_model: "",
        suggested_models: &[],
        key_url: "",
        key_optional: true,
    },
];

pub fn default_provider() -> &'static LlmProvider {
    &PROVIDERS[0]
}

pub fn provider_by_id(id: &str) -> &'static LlmProvider {
    PROVIDERS
        .iter()
        .find(|p| p.id == id)
        .unwrap_or_else(default_provider)
}

pub fn endpoint_storage_key(id: &str) -> String {
    format!("llm.{id}.endpoint")
}

pub fn model_storage_key(id: &str) -> String {
    format!("llm.{id}.model")
}

pub fn stored_api_key(provider_id: &str) -> Option<String> {
    keyring::Entry::new(LLM_KEYRING_SERVICE, provider_id)
        .ok()?
        .get_password()
        .ok()
        .filter(|key| !key.trim().is_empty())
}

pub fn store_api_key(provider_id: &str, value: &str) -> Result<()> {
    let entry = keyring::Entry::new(LLM_KEYRING_SERVICE, provider_id)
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

pub fn saved_endpoint_for(p: &LlmProvider) -> String {
    Storage::get_item(&endpoint_storage_key(p.id))
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| p.default_endpoint.into())
}

pub fn saved_model_for(p: &LlmProvider) -> String {
    Storage::get_item(&model_storage_key(p.id))
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| p.default_model.into())
}

pub fn is_provider_configured(p: &LlmProvider) -> bool {
    let ep = saved_endpoint_for(p);
    let key = stored_api_key(p.id).unwrap_or_default();
    if ep.trim().is_empty() || validate_endpoint(&ep).is_err() {
        return false;
    }
    p.key_optional || !key.trim().is_empty()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LlmTarget {
    pub provider: String,
    pub endpoint: String,
    pub model: String,
    pub api_key: String,
}

/// Load the currently active LLM target from Storage + Keychain (or env overrides).
pub fn active_target() -> LlmTarget {
    let raw_id = std::env::var("WAVE_LLM_PROVIDER")
        .ok()
        .or_else(|| Storage::get_item("llm.provider"))
        .unwrap_or_else(|| default_provider().id.into());
    let p = provider_by_id(&raw_id);
    let endpoint = std::env::var("WAVE_LLM_URL")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| saved_endpoint_for(p));
    let model = std::env::var("WAVE_LLM_MODEL")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| saved_model_for(p));
    let api_key = std::env::var("WAVE_LLM_API_KEY")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| stored_api_key(p.id))
        .unwrap_or_default();
    LlmTarget {
        provider: p.id.into(),
        endpoint,
        model,
        api_key,
    }
}

pub fn validate_endpoint(value: &str) -> Result<Url> {
    let url = Url::parse(value.trim())
        .with_context(|| crate::i18n::t("llm.err_url_format").to_string())?;
    ensure!(
        matches!(url.scheme(), "http" | "https"),
        "{}",
        crate::i18n::t("llm.err_url_scheme")
    );
    ensure!(
        url.host_str().is_some(),
        "{}",
        crate::i18n::t("llm.err_url_host")
    );
    Ok(url)
}

pub fn chat_completions_url(endpoint: &Url) -> Result<Url> {
    let base = endpoint.as_str().trim_end_matches('/');
    let full = if base.ends_with("/chat/completions") {
        base.to_owned()
    } else if base.ends_with("/v1") || base.ends_with("/v4") {
        format!("{base}/chat/completions")
    } else {
        format!("{base}/v1/chat/completions")
    };
    Url::parse(&full).with_context(|| crate::i18n::t("llm.err_join_url").to_string())
}

fn client(timeout: Duration) -> Result<Client> {
    Ok(Client::builder()
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .timeout(timeout)
        .build()?)
}

/// Quick connectivity & credential check (`max_tokens: 1`).
pub async fn check(target: &LlmTarget) -> Result<String> {
    let p = provider_by_id(&target.provider);
    let ep_raw = if target.endpoint.trim().is_empty() {
        p.default_endpoint
    } else {
        target.endpoint.trim()
    };
    let endpoint = validate_endpoint(ep_raw)?;
    if !p.key_optional && target.api_key.trim().is_empty() {
        bail!("{}", crate::i18n::t("asr.err_enter_api_key"));
    }
    let model = if target.model.trim().is_empty() {
        p.default_model
    } else {
        target.model.trim()
    };
    ensure!(
        !model.is_empty(),
        "{}",
        crate::i18n::t("asr.err_enter_model")
    );

    let url = chat_completions_url(&endpoint)?;
    let mut req = client(Duration::from_secs(15))?.post(url).json(&json!({
        "model": model,
        "messages": [{"role": "user", "content": "ping"}],
        "max_tokens": 1
    }));
    if !target.api_key.trim().is_empty() {
        req = req.header("Authorization", format!("Bearer {}", target.api_key.trim()));
    }
    let resp = req
        .send()
        .await
        .with_context(|| crate::i18n::t("llm.err_connect").to_string())?;
    let status = resp.status();
    if status.is_success() {
        return Ok(crate::i18n::tf("asr.check_ok", &[("model", model)]));
    }
    let body = resp.text().await.unwrap_or_default();
    match status.as_u16() {
        401 | 403 => bail!(
            "{}",
            crate::i18n::tf("llm.err_auth", &[("status", &status.to_string())])
        ),
        404 => bail!("{}", crate::i18n::t("llm.err_not_found")),
        _ => {
            let detail: String = body.trim().chars().take(200).collect();
            bail!(
                "{}",
                crate::i18n::tf(
                    "asr.err_http_status_detail",
                    &[("status", &status.to_string()), ("detail", &detail)]
                )
            );
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

#[derive(Clone, Debug)]
pub struct ChatResponse {
    pub content: String,
    pub tool_calls: Vec<ToolCall>,
    pub raw_assistant_message: Value,
}

/// Execute an OpenAI-compatible Chat Completions request with optional tool definitions.
pub async fn chat_with_tools(
    target: &LlmTarget,
    messages: &[Value],
    tools: &[Value],
) -> Result<ChatResponse> {
    let p = provider_by_id(&target.provider);
    let ep_raw = if target.endpoint.trim().is_empty() {
        p.default_endpoint
    } else {
        target.endpoint.trim()
    };
    let endpoint = validate_endpoint(ep_raw)?;
    if !p.key_optional && target.api_key.trim().is_empty() {
        bail!("{}", crate::i18n::t("llm.err_configure_first"));
    }
    let model = if target.model.trim().is_empty() {
        p.default_model
    } else {
        target.model.trim()
    };
    ensure!(
        !model.is_empty(),
        "{}",
        crate::i18n::t("llm.err_configure_model_first")
    );

    let mut body = json!({
        "model": model,
        "messages": messages,
        "temperature": 0.2
    });
    if !tools.is_empty() {
        body["tools"] = Value::Array(tools.to_vec());
        body["tool_choice"] = json!("auto");
    }

    let url = chat_completions_url(&endpoint)?;
    let started = std::time::Instant::now();
    crate::diag_log::push(
        "LLM",
        format!(
            "POST {} | model={} | messages={} | tools={}",
            url,
            model,
            messages.len(),
            tools.len()
        ),
    );
    let mut req = client(Duration::from_secs(35))?.post(url).json(&body);
    if !target.api_key.trim().is_empty() {
        req = req.header("Authorization", format!("Bearer {}", target.api_key.trim()));
    }
    let resp = match req.send().await {
        Ok(r) => r,
        Err(err) => {
            let msg = crate::i18n::tf(
                "llm.err_request_failed",
                &[
                    ("sec", &format!("{:.1}", started.elapsed().as_secs_f32())),
                    ("err", &err.to_string()),
                ],
            );
            crate::diag_log::push("ERROR", &msg);
            bail!("{msg}");
        }
    };
    let status = resp.status();
    let raw_text = resp.text().await.unwrap_or_default();
    crate::diag_log::push(
        "LLM",
        format!(
            "HTTP {} ({:.1}s) | body={}",
            status,
            started.elapsed().as_secs_f32(),
            raw_text.trim().chars().take(400).collect::<String>()
        ),
    );
    if !status.is_success() {
        let detail: String = raw_text.trim().chars().take(240).collect();
        let err_msg = crate::i18n::tf(
            "llm.err_http",
            &[("status", &status.to_string()), ("detail", &detail)],
        );
        crate::diag_log::push("ERROR", &err_msg);
        bail!("{err_msg}");
    }
    let v: Value = serde_json::from_str(&raw_text)
        .with_context(|| crate::i18n::t("llm.err_invalid_json").to_string())?;
    let msg = v
        .pointer("/choices/0/message")
        .cloned()
        .with_context(|| crate::i18n::t("llm.err_missing_choices").to_string())?;
    let content = msg
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned();
    let mut tool_calls = Vec::new();
    if let Some(arr) = msg.get("tool_calls").and_then(Value::as_array) {
        for tc in arr {
            let id = tc
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("call_0")
                .to_owned();
            let name = tc
                .pointer("/function/name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let arguments = match tc.pointer("/function/arguments") {
                Some(Value::String(s)) => s.clone(),
                Some(other) => other.to_string(),
                None => "{}".to_owned(),
            };
            if !name.is_empty() {
                tool_calls.push(ToolCall {
                    id,
                    name,
                    arguments,
                });
            }
        }
    }
    Ok(ChatResponse {
        content,
        tool_calls,
        raw_assistant_message: msg,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn llm_presets_and_chat_urls_are_valid() {
        for p in PROVIDERS {
            if !p.default_endpoint.is_empty() {
                let u = validate_endpoint(p.default_endpoint).unwrap();
                assert!(
                    chat_completions_url(&u)
                        .unwrap()
                        .as_str()
                        .ends_with("/chat/completions")
                );
                assert!(!p.default_model.is_empty());
            }
        }
        let root = Url::parse("https://api.example.com").unwrap();
        assert_eq!(
            chat_completions_url(&root).unwrap().as_str(),
            "https://api.example.com/v1/chat/completions"
        );
        let v4 = Url::parse("https://open.bigmodel.cn/api/paas/v4").unwrap();
        assert_eq!(
            chat_completions_url(&v4).unwrap().as_str(),
            "https://open.bigmodel.cn/api/paas/v4/chat/completions"
        );
    }
}
