use anyhow::Result;
use std::io::Cursor;

use crate::settings::Settings;

use super::engine::TranscriptionResult;

/// Encode mono samples as an in-memory 16-bit PCM WAV.
pub fn wav_bytes(samples: &[f32], sample_rate: u32) -> Result<Vec<u8>> {
    let mut cursor = Cursor::new(Vec::new());
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::new(&mut cursor, spec)?;
    for &s in samples {
        let clamped = s.clamp(-1.0, 1.0);
        writer.write_sample((clamped * 32767.0) as i16)?;
    }
    writer.finalize()?;
    Ok(cursor.into_inner())
}

/// Transcribe via an OpenAI-compatible /v1/audio/transcriptions endpoint
/// (LiteLLM proxy, faster-whisper-server, ...). Reuses the LiteLLM server URL
/// and API key from the LLM settings.
pub async fn transcribe(samples: &[f32], settings: &Settings) -> Result<TranscriptionResult> {
    let wav = wav_bytes(samples, 16_000)?;
    let duration_secs = samples.len() as f64 / 16_000.0;

    if settings.litellm_transcription_model.trim().is_empty() {
        anyhow::bail!("LiteLLM transcription model is empty. Set it in Settings > Transcription.");
    }

    let trimmed = settings.litellm_base_url.trim_end_matches('/');
    let base = if trimmed.ends_with("/v1") {
        trimmed.trim_end_matches("/v1").to_string()
    } else {
        trimmed.to_string()
    };

    let build_form = |wav_bytes: Vec<u8>| -> Result<reqwest::multipart::Form> {
        let part = reqwest::multipart::Part::bytes(wav_bytes)
            .file_name("audio.wav")
            .mime_str("audio/wav")?;
        let mut form = reqwest::multipart::Form::new()
            .text("model", settings.litellm_transcription_model.clone())
            .part("file", part);
        if !settings.language.trim().is_empty() {
            form = form.text("language", settings.language.trim().to_string());
        }
        // Whisper backends accept an optional biasing prompt (OpenAI-compatible).
        let prompt = super::engine::vocabulary_prompt(&settings.vocabulary);
        if !prompt.is_empty() {
            form = form.text("prompt", prompt);
        }
        Ok(form)
    };

    // Some proxies mount the route under /v1, some without the prefix.
    //
    // The ASR backend occasionally answers HTTP 200 with an empty `text` for
    // long recordings while the identical payload succeeds on retry (observed
    // 2026-10-21: omlx logged "111 chars output" yet the app received a ~446
    // byte 200-OK JSON whose extracted text was empty). Retry a few times and
    // keep the raw body in the diag log to catch the lossy hop.
    let mut resp = None;
    let mut last_body = serde_json::Value::Null;
    let mut all_empty = false;
    for attempt in 1..=3 {
        let mut got_empty = false;
        for path in ["/v1/audio/transcriptions", "/audio/transcriptions"] {
            let mut req = crate::http_client()
                .post(format!("{base}{path}"))
                .multipart(build_form(wav.clone())?);
            if let Some(key) = settings.litellm_api_key.as_deref().filter(|k| !k.is_empty()) {
                req = req.bearer_auth(key);
            }
            let t0 = std::time::Instant::now();
            let r = req.send().await?;
            let status = r.status();
            // Read raw text first: a proxy/gateway may answer non-JSON (e.g. HTML 502),
            // and .json() would surface as opaque "error decoding response body".
            let text = r.text().await?;
            crate::diag_log(&format!(
                "http {path}: status={status} bytes={} ms={} attempt={attempt}",
                text.len(),
                t0.elapsed().as_millis()
            ));
            let body: serde_json::Value =
                serde_json::from_str(&text).unwrap_or_else(|_| serde_json::Value::String(text.clone()));
            if status.as_u16() == 404 {
                last_body = body;
                continue; // try the other mount point
            }
            if !status.is_success() {
                let msg = body
                    .pointer("/error/message")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
                    .unwrap_or_else(|| text.chars().take(200).collect());
                anyhow::bail!("LiteLLM transcription error {}: {}", status, msg);
            }
            let extracted = body
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .trim()
                .is_empty();
            if extracted {
                got_empty = true;
                crate::diag_log(&format!(
                    "transcribe attempt {attempt} empty text, raw body: {}",
                    text.chars().take(2000).collect::<String>()
                ));
                break;
            }
            resp = Some(body);
            break;
        }
        if resp.is_some() {
            break; // got a real transcription
        }
        if !got_empty {
            break; // every mount answered 404 -> route not found below
        }
        all_empty = true;
        if attempt < 3 {
            tokio::time::sleep(std::time::Duration::from_millis(800)).await;
        }
    }

    if resp.is_none() && all_empty {
        // Surface as empty so the caller's existing "No speech" path handles it;
        // the raw bodies of all attempts are already in the diag log.
        crate::diag_log("transcribe: all 3 attempts returned empty text");
        return Ok(TranscriptionResult {
            text: String::new(),
            language: Some(settings.language.clone()),
            duration_secs,
        });
    }

    let body = resp.ok_or_else(|| {
        let msg = last_body
            .pointer("/error/message")
            .and_then(|v| v.as_str())
            .unwrap_or("route not found");
        anyhow::anyhow!("LiteLLM transcription route not found: {}", msg)
    })?;

    let text = body
        .get("text")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();

    Ok(TranscriptionResult {
        text,
        language: Some(settings.language.clone()),
        duration_secs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_round_trip() {
        let samples = vec![0.0f32, 0.5, -0.5, 1.0];
        let bytes = wav_bytes(&samples, 16_000).unwrap();
        let mut reader = hound::WavReader::new(Cursor::new(bytes)).unwrap();
        assert_eq!(reader.spec().sample_rate, 16_000);
        assert_eq!(reader.spec().channels, 1);
        let decoded: Vec<f32> = reader
            .samples::<i16>()
            .map(|s| s.unwrap() as f32 / 32767.0)
            .collect();
        assert_eq!(decoded.len(), 4);
        assert!((decoded[1] - 0.5).abs() < 0.001);
        assert!((decoded[2] + 0.5).abs() < 0.001);
    }
}
