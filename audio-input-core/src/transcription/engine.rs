use anyhow::Result;
use serde::Serialize;

use crate::settings::Settings;

#[derive(Debug, Clone, Serialize)]
pub struct TranscriptionResult {
    pub text: String,
    pub language: Option<String>,
    pub duration_secs: f64,
}

/// Transcribe audio via the LiteLLM server.
pub async fn transcribe(
    samples: &[f32],
    sample_rate: u32,
    settings: &Settings,
) -> Result<TranscriptionResult> {
    // Resample to 16kHz if needed (input from stop_and_process is already 16k —
    // resample_to_16khz's early-return would still clone the whole buffer).
    let resampled = if sample_rate == 16_000 {
        None
    } else {
        Some(crate::audio::resampler::resample_to_16khz(samples, sample_rate)?)
    };
    let resampled: &[f32] = resampled.as_deref().unwrap_or(samples);

    // Trim silence
    let trimmed = crate::audio::vad::trim_silence(&resampled);
    let speech_frames = trimmed.chunks(crate::audio::vad::FRAME_SIZE).filter(|f| {
        (f.iter().map(|s| s * s).sum::<f32>() / f.len().max(1) as f32).sqrt()
            > crate::audio::vad::ENERGY_THRESHOLD
    }).count();

    if !crate::audio::vad::has_speech(trimmed) {
        crate::diag_log(&format!(
            "vad reject: in={} trimmed={} speech_frames={speech_frames}",
            resampled.len(),
            trimmed.len()
        ));
        return Ok(TranscriptionResult {
            text: String::new(),
            language: Some(settings.language.clone()),
            duration_secs: trimmed.len() as f64 / 16000.0,
        });
    }
    crate::diag_log(&format!(
        "vad pass: in={} trimmed={} speech_frames={speech_frames}",
        resampled.len(),
        trimmed.len()
    ));

    match super::remote::transcribe(trimmed, settings).await {
        Ok(r) => {
            crate::diag_log(&format!("remote ok: text_len={}", r.text.chars().count()));
            Ok(r)
        }
        Err(e) => {
            crate::diag_log(&format!("remote error: {e:#}"));
            Err(e)
        }
    }
}

/// Prompt bias for the Whisper decoders (local initial_prompt + remote `prompt`).
///
/// Whisper's prompt shares the model's text context (~224 tokens for base,
/// 448 for large-v3), so this keeps a conservative budget — the full list is
/// injected at the LLM stage instead.
pub(crate) fn vocabulary_prompt(vocabulary: &[String]) -> String {
    build_vocabulary_prompt(vocabulary, 900)
}

/// Full vocabulary for the LLM correction prompt — no meaningful length
/// pressure there, so only a sanity cap applies.
pub(crate) fn vocabulary_prompt_full(vocabulary: &[String]) -> String {
    build_vocabulary_prompt(vocabulary, 16_000)
}

fn build_vocabulary_prompt(vocabulary: &[String], max_bytes: usize) -> String {
    let mut prompt = vocabulary.join("、");
    // Truncate on a char boundary (Chinese chars are 3 bytes;
    // String::truncate panics if the index splits a char).
    if prompt.len() > max_bytes {
        let mut end = max_bytes;
        while !prompt.is_char_boundary(end) {
            end -= 1;
        }
        prompt.truncate(end);
    }
    prompt
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vocab_prompt_joins_and_caps() {
        assert_eq!(vocabulary_prompt(&[]), "");
        let vocab = vec!["灵石".to_string(), "仙玉".to_string()];
        assert_eq!(vocabulary_prompt(&vocab), "灵石、仙玉");
        // whisper budget
        let many: Vec<String> = (0..300).map(|i| format!("术语{i}")).collect();
        let prompt = vocabulary_prompt(&many);
        assert!(prompt.len() <= 900);
        // full budget keeps everything realistic-sized
        let full = vocabulary_prompt_full(&many);
        assert!(full.len() > prompt.len());
        // 3-byte-only terms make the byte cap land mid-char — must not panic
        // (regression: String::truncate(400) aborted here).
        let cjk: Vec<String> = std::iter::repeat("修仙".to_string()).take(300).collect();
        assert!(vocabulary_prompt(&cjk).len() <= 900);
        assert!(vocabulary_prompt_full(&cjk).len() <= 16_000);
    }
}
