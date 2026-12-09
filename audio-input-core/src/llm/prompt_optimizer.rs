use anyhow::Result;
use serde::Serialize;

use crate::settings::{PromptMode, Settings};
use super::{client, prompt_templates};

#[derive(Debug, Clone, Serialize)]
pub struct OptimizationResult {
    pub raw_transcript: String,
    pub optimized_prompt: String,
    pub mode: String,
    pub provider: Option<String>,
}

/// Optimize a raw transcript into a polished prompt
pub async fn optimize(transcript: &str, settings: &Settings) -> Result<OptimizationResult> {
    let transcript = transcript.trim();

    if transcript.is_empty() {
        return Ok(OptimizationResult {
            raw_transcript: String::new(),
            optimized_prompt: String::new(),
            mode: format!("{:?}", settings.prompt_mode),
            provider: None,
        });
    }

    // LLM disabled in settings: hand back the transcript untouched.
    if !settings.llm_enabled {
        return Ok(OptimizationResult {
            raw_transcript: transcript.to_string(),
            optimized_prompt: transcript.to_string(),
            mode: "raw".to_string(),
            provider: None,
        });
    }

    // Raw mode bypasses LLM entirely
    if settings.prompt_mode == PromptMode::Raw {
        return Ok(OptimizationResult {
            raw_transcript: transcript.to_string(),
            optimized_prompt: transcript.to_string(),
            mode: "raw".to_string(),
            provider: None,
        });
    }

    // Get system prompt (built-in or custom)
    let mut system_prompt = if settings.prompt_mode == PromptMode::Custom {
        settings
            .custom_system_prompt
            .as_deref()
            .unwrap_or("Clean up this voice transcript into a clear prompt. Output only the result.")
            .to_string()
    } else {
        prompt_templates::get_system_prompt(&settings.prompt_mode).to_string()
    };

    // Templates are authored in English, and small models drift to the
    // template's language — pin the output language to the transcript's.
    system_prompt.push_str(
        "\n\nIMPORTANT: The output MUST use the same language as the voice transcript. \
         If the transcript is Chinese, the output must be Chinese. Never translate it.",
    );

    // Minimal plain-text formatting: no markdown, lists, indentation or
    // decorative symbols — just concise words.
    system_prompt.push_str(
        "\n\n格式要求：输出最精炼的纯文本。去除所有多余的字符与符号：禁止使用 Markdown（星号、井号、反引号）、编号或项目符号列表、缩进、表格、代码块；不要添加任何前导语、说明或结语；除句末标点等必要标点外，不使用冗余符号；不要为了结构化而换行，通常输出为一行紧凑的文字。",
    );

    // Vocabulary correction: the transcript often contains homophones of domain
    // terms (e.g. 坊市 misheard as 房市). Instruct the LLM to fix them — this is
    // the only vocabulary hook that works with ASR backends that ignore the
    // Whisper `prompt` bias (their STT model ignores it).
    if !settings.vocabulary.is_empty() {
        system_prompt.push_str("\n\n用户消息就是语音转写的原文，直接输出处理后的文本，不要解释处理流程、也不要要求提供文本。转写中可能出现与术语表同音的错别字（例如把「坊市」写成「房市」）：仅当某个词与术语表条目同音或近音时，替换为术语表中的写法；其余内容保持原样，不要添加术语表中没有的术语。输出语言与原文一致。\n术语表：");
        system_prompt.push_str(&crate::transcription::engine::vocabulary_prompt_full(&settings.vocabulary));
    }

    // Call LLM. The transcript is wrapped in delimiters: short/meta-looking
    // sentences ("现在识别有问题。") otherwise get treated as messages to the
    // model instead of content to clean.
    let user_message = format!("以下是语音转写原文：\n{transcript}\n\n请直接输出处理后的文本。");
    let optimized = match client::chat_completion(&system_prompt, &user_message, settings).await {
        Ok(result) => result.trim().to_string(),
        Err(e) => {
            let provider = client::provider_label(settings);
            log::warn!("LLM optimization failed, using raw transcript: {}", e);
            return Ok(OptimizationResult {
                raw_transcript: transcript.to_string(),
                optimized_prompt: transcript.to_string(),
                mode: format!("{:?}", settings.prompt_mode),
                provider: Some(format!("{} (failed: {})", provider, e)),
            });
        }
    };

    Ok(OptimizationResult {
        raw_transcript: transcript.to_string(),
        optimized_prompt: optimized,
        mode: format!("{:?}", settings.prompt_mode).to_lowercase(),
        provider: Some(client::provider_label(settings).to_string()),
    })
}

#[cfg(test)]
mod llm_disabled_tests {
    use super::*;

    #[test]
    fn llm_disabled_returns_transcript_untouched() {
        let mut s = Settings::default();
        s.llm_enabled = false;
        s.prompt_mode = PromptMode::Technical;
        let rt = tokio::runtime::Runtime::new().unwrap();
        let r = rt.block_on(optimize("你好，世界。", &s)).unwrap();
        assert_eq!(r.optimized_prompt, "你好，世界。");
        assert_eq!(r.raw_transcript, "你好，世界。");
        assert_eq!(r.mode, "raw");
        assert!(r.provider.is_none());
    }
}
