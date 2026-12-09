use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::settings::{LlmProvider, Settings};
use super::{local, llm_model_manager};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

/// Send a chat completion request through the configured provider.
pub async fn chat_completion(
    system_prompt: &str,
    user_message: &str,
    settings: &Settings,
) -> Result<String> {
    match settings.llm_provider {
        LlmProvider::LiteLlm => openai_compatible_completion(system_prompt, user_message, settings).await,
        LlmProvider::Local => local_completion(system_prompt, user_message, settings),
    }
}

/// Human-readable provider label for history entries.
pub fn provider_label(settings: &Settings) -> &'static str {
    match settings.llm_provider {
        LlmProvider::LiteLlm => "litellm",
        LlmProvider::Local => "local",
    }
}

fn local_completion(
    system_prompt: &str,
    user_message: &str,
    settings: &Settings,
) -> Result<String> {
    // Load model on first call if not already loaded
    if !local::is_loaded() {
        let model_name = settings
            .local_llm_model
            .as_deref()
            .unwrap_or("qwen3-4b-instruct-q4km");
        let model_path = llm_model_manager::get_model_path(model_name)?;
        if !model_path.exists() {
            anyhow::bail!(
                "Local LLM model '{}' not downloaded. Download it from Settings > LLM.",
                model_name
            );
        }
        local::load_model(&model_path)?;
    }

    local::optimize(user_message, system_prompt)
}

/// Accepts base URLs with or without a /v1 suffix.
fn chat_endpoint(base_url: &str) -> String {
    let trimmed = base_url.trim_end_matches('/');
    if trimmed.ends_with("/v1") {
        format!("{trimmed}/chat/completions")
    } else {
        format!("{trimmed}/v1/chat/completions")
    }
}

/// OpenAI-compatible chat completion (LiteLLM proxy, llama.cpp server, ollama, ...).
async fn openai_compatible_completion(
    system_prompt: &str,
    user_message: &str,
    settings: &Settings,
) -> Result<String> {
    if settings.litellm_model.trim().is_empty() {
        anyhow::bail!("LiteLLM model name is empty. Set it in Settings > LLM.");
    }

    let mut req = crate::http_client()
        .post(chat_endpoint(&settings.litellm_base_url))
        .json(&serde_json::json!({
            "model": settings.litellm_model,
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": user_message },
            ],
        }));

    if let Some(key) = settings.litellm_api_key.as_deref().filter(|k| !k.is_empty()) {
        req = req.bearer_auth(key);
    }

    let resp = req.send().await?;
    let status = resp.status();
    // Read raw text first: a proxy/gateway may answer non-JSON (e.g. HTML 502),
    // and .json() would surface as opaque "error decoding response body".
    let text = resp.text().await?;
    let body: serde_json::Value =
        serde_json::from_str(&text).unwrap_or_else(|_| serde_json::Value::String(text.clone()));

    if !status.is_success() {
        let msg = body
            .pointer("/error/message")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| text.chars().take(200).collect());
        anyhow::bail!("LiteLLM error {}: {}", status, msg);
    }

    body.pointer("/choices/0/message/content")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| anyhow::anyhow!("Unexpected LiteLLM response shape"))
}

/// GET /v1/models on an OpenAI-compatible server.
pub async fn list_remote_models(base_url: &str, api_key: Option<&str>) -> Result<Vec<String>> {
    let trimmed = base_url.trim_end_matches('/');
    let url = if trimmed.ends_with("/v1") {
        format!("{trimmed}/models")
    } else {
        format!("{trimmed}/v1/models")
    };

    let mut req = crate::http_client().get(url);
    if let Some(key) = api_key.filter(|k| !k.is_empty()) {
        req = req.bearer_auth(key);
    }

    let resp = req.send().await?;
    let status = resp.status();
    // Same non-JSON safety as openai_compatible_completion: raw-text fallback
    // instead of an opaque "error decoding response body".
    let text = resp.text().await?;
    let body: serde_json::Value =
        serde_json::from_str(&text).unwrap_or_else(|_| serde_json::Value::String(text.clone()));

    if !status.is_success() {
        let msg = body
            .pointer("/error/message")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| text.chars().take(200).collect());
        anyhow::bail!("LiteLLM error {}: {}", status, msg);
    }

    Ok(body
        .pointer("/data")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m.get("id").and_then(|id| id.as_str()))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_normalization() {
        assert_eq!(
            chat_endpoint("http://localhost:4000"),
            "http://localhost:4000/v1/chat/completions"
        );
        assert_eq!(
            chat_endpoint("http://localhost:4000/"),
            "http://localhost:4000/v1/chat/completions"
        );
        assert_eq!(
            chat_endpoint("http://localhost:4000/v1"),
            "http://localhost:4000/v1/chat/completions"
        );
    }
}
