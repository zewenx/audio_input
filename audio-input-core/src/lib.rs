pub mod audio;
pub mod clipboard;
pub mod db;
pub mod ffi;
pub mod llm;
pub mod settings;
pub mod transcription;
pub mod utils;

use std::ffi::CString;
use std::os::raw::c_char;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use ffi::{c_str_to_str, str_to_c_char, to_json_c_char};

/// Tokio runtime for async operations
static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();

/// Guard against double-initialization
static INIT: OnceLock<bool> = OnceLock::new();

/// Set by audio_input_cancel_processing; checked between stop_and_process stages.
/// Cannot abort an in-flight whisper pass, only skip the remaining work.
static PROCESSING_CANCEL: AtomicBool = AtomicBool::new(false);

/// Serializes stop_and_process runs. Without this, overlapping runs each load
/// a ~3GB whisper model and the memory spike freezes the whole machine.
static PROCESSING_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn processing_cancelled() -> bool {
    PROCESSING_CANCEL.load(Ordering::SeqCst)
}

/// Stop the audio stream (mic off) immediately, keeping buffered samples for
/// a subsequent audio_input_stop_and_process. Use from UI threads so the mic
/// indicator turns off instantly instead of waiting on the processing lock.
#[no_mangle]
pub extern "C" fn audio_input_pause_recording() {
    audio::capture::pause_stream();
}

/// Request cancellation of an in-flight stop_and_process run.
#[no_mangle]
pub extern "C" fn audio_input_cancel_processing() {
    PROCESSING_CANCEL.store(true, Ordering::SeqCst);
}

/// One shared HTTP client (connection pool + TLS session cache) for all
/// remote calls. A per-call Client::new() churned a fresh pool per request —
/// slower, and the pool debris ratcheted the malloc high-water mark up ~8MB
/// per recording.
static HTTP_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();

fn http_client() -> &'static reqwest::Client {
    HTTP_CLIENT.get_or_init(|| reqwest::Client::new())
}

fn runtime() -> &'static tokio::runtime::Runtime {
    RUNTIME.get_or_init(|| {
        tokio::runtime::Runtime::new().expect("Failed to create tokio runtime")
    })
}

/// Append a diagnostic line to <data_dir>/audio-input-core.log.
/// stderr is lost for a launched .app, so runtime evidence must go to a file.
pub(crate) fn diag_log(msg: &str) {
    use std::io::Write;
    let Some(dir) = settings::get_data_dir() else { return };
    let path = dir.join("audio-input-core.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let _ = writeln!(f, "[{ms}] {msg}");
    }
}

// ============================================================
// Init
// ============================================================

/// Initialize audio-input-core with a data directory path.
/// Must be called before any other function.
/// Returns true on success, true (no-op) on subsequent calls.
#[no_mangle]
pub extern "C" fn audio_input_init(data_dir: *const c_char) -> bool {
    let _ = env_logger::try_init();

    // Prevent double-initialization
    if INIT.get().is_some() {
        log::debug!("audio_input_init called again — already initialized, skipping");
        return true;
    }

    let dir = match unsafe { c_str_to_str(data_dir) } {
        Some(s) => PathBuf::from(s),
        None => {
            dirs::data_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("audio-input")
        }
    };

    settings::set_data_dir(dir.clone());

    let db_path = dir.join("audio-input.db");
    match db::init(&db_path) {
        Ok(_) => {
            sweep_expired_audio();
            let _ = INIT.set(true);
            true
        }
        Err(e) => {
            log::error!("Failed to initialize database: {}", e);
            false
        }
    }
}

// ============================================================
// Settings
// ============================================================

/// Get current settings as JSON string.
/// Caller must free the returned string with audio_input_free_string().
#[no_mangle]
pub extern "C" fn audio_input_get_settings() -> *mut c_char {
    let settings = settings::Settings::load();
    to_json_c_char(&settings)
}

/// Save settings from a JSON string. Returns true on success.
#[no_mangle]
pub extern "C" fn audio_input_save_settings(json: *const c_char) -> bool {
    let json_str = match unsafe { c_str_to_str(json) } {
        Some(s) => s,
        None => return false,
    };

    let settings: settings::Settings = match serde_json::from_str(json_str) {
        Ok(s) => s,
        Err(e) => {
            log::error!("Failed to parse settings JSON: {}", e);
            return false;
        }
    };

    match settings.save() {
        Ok(_) => true,
        Err(e) => {
            log::error!("Failed to save settings: {}", e);
            false
        }
    }
}

/// Reset settings to defaults and return new settings as JSON.
/// Caller must free the returned string with audio_input_free_string().
#[no_mangle]
pub extern "C" fn audio_input_reset_settings() -> *mut c_char {
    let settings = settings::Settings::default();
    let _ = settings.save();
    to_json_c_char(&settings)
}

// ============================================================
// Audio
// ============================================================

/// List audio input devices as JSON array.
/// Caller must free the returned string with audio_input_free_string().
#[no_mangle]
pub extern "C" fn audio_input_list_audio_devices() -> *mut c_char {
    match audio::device::list_input_devices() {
        Ok(devices) => to_json_c_char(&devices),
        Err(e) => {
            log::error!("Failed to list audio devices: {}", e);
            str_to_c_char("[]")
        }
    }
}

/// Start recording. `device` may be null for default device.
/// `mic_cb` is a C function pointer called on the audio thread with (rms, peak), or null.
#[no_mangle]
pub extern "C" fn audio_input_start_recording(
    device: *const c_char,
    mic_cb: Option<extern "C" fn(f32, f32)>,
) -> bool {
    let device_name = unsafe { c_str_to_str(device) };
    match audio::capture::start_recording(device_name, mic_cb) {
        Ok(_) => true,
        Err(e) => {
            log::error!("Failed to start recording: {}", e);
            false
        }
    }
}

/// Stop recording and return JSON with samples info.
/// Caller must free the returned string with audio_input_free_string().
#[no_mangle]
pub extern "C" fn audio_input_stop_recording() -> *mut c_char {
    match audio::capture::stop_recording() {
        Ok((samples, rate)) => {
            #[derive(serde::Serialize)]
            struct StopResult {
                sample_count: usize,
                sample_rate: u32,
                duration_secs: f64,
            }
            let result = StopResult {
                sample_count: samples.len(),
                sample_rate: rate,
                duration_secs: samples.len() as f64 / rate as f64,
            };
            to_json_c_char(&result)
        }
        Err(e) => {
            log::error!("Failed to stop recording: {}", e);
            std::ptr::null_mut()
        }
    }
}

/// Stop recording, transcribe, optimize, save to history, and return JSON result.
/// Always returns JSON (never null). On success: { "raw_transcript": "...", "optimized_prompt": "...", "mode": "...", "duration_secs": ... }
/// On error: { "error": "description of what went wrong" }
/// Caller must free the returned string with audio_input_free_string().
#[no_mangle]
pub extern "C" fn audio_input_stop_and_process() -> *mut c_char {
    // Serialize runs: a cancelled run's in-flight whisper pass keeps its model
    // loaded until it finishes; a new run must wait instead of loading a
    // second (third, …) 3GB copy — that stacking froze the machine.
    let _guard = PROCESSING_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    match stop_and_process_inner() {
        Ok(json) => json,
        Err(e) => {
            log::error!("stop_and_process failed: {}", e);
            #[derive(serde::Serialize)]
            struct ErrorResult { error: String }
            to_json_c_char(&ErrorResult { error: format!("{}", e) })
        }
    }
}

fn stop_and_process_inner() -> anyhow::Result<*mut c_char> {
    PROCESSING_CANCEL.store(false, Ordering::SeqCst);

    // 1. Stop recording → get samples
    let (samples, sample_rate) = audio::capture::stop_recording()?;

    diag_log(&format!(
        "stop: samples={} sr={sample_rate} peak={:.4}",
        samples.len(),
        samples.iter().fold(0.0f32, |m, s| m.max(s.abs()))
    ));

    if samples.is_empty() {
        anyhow::bail!("No audio samples captured");
    }

    if processing_cancelled() {
        anyhow::bail!("cancelled");
    }

    // 2. Archive the recording and downsample once, then release the
    // original (possibly large) capture buffer before any network work.
    let settings = settings::Settings::load();
    let entry_id = uuid::Uuid::new_v4().to_string();
    let audio_path = store_audio(&entry_id, &samples, sample_rate);
    sweep_expired_audio();
    // Capture already delivers 16k when the device supports it; only fall
    // back to the software resampler for exotic rates.
    let raw_len = samples.len();
    let resampled = if sample_rate == 16_000 {
        samples
    } else {
        crate::audio::resampler::resample_to_16khz(&samples, sample_rate)?
    };
    let duration_secs = resampled.len() as f64 / 16_000.0;
    diag_log(&format!(
        "resampled: in={raw_len} out={} dur={duration_secs:.2}s",
        resampled.len()
    ));

    // 3+4. Transcribe + optimize (engine sees 16 kHz already)
    let (transcript, opt_result, _) =
        transcribe_and_optimize(&resampled, 16_000, &settings)?;
    diag_log(&format!(
        "pipeline ok: transcript_len={} mode={:?} provider={:?}",
        transcript.chars().count(),
        opt_result.mode,
        opt_result.provider
    ));

    if processing_cancelled() {
        anyhow::bail!("cancelled");
    }
    let entry = db::new_history_entry(
        entry_id,
        opt_result.raw_transcript.clone(),
        Some(opt_result.optimized_prompt.clone()),
        opt_result.mode.clone(),
        opt_result.provider.clone(),
        duration_secs,
        audio_path,
    );
    if let Err(e) = db::insert_history(&entry) {
        log::error!("Failed to save history: {}", e);
    }

    // 5. Return JSON result
    Ok(process_result_json(&opt_result, duration_secs))
}

/// Shared pipeline: transcribe samples, then LLM-optimize (with raw fallback).
fn transcribe_and_optimize(
    samples: &[f32],
    sample_rate: u32,
    settings: &settings::Settings,
) -> anyhow::Result<(String, llm::prompt_optimizer::OptimizationResult, f64)> {
    let duration_secs = samples.len() as f64 / sample_rate as f64;

    let transcript = match runtime().block_on(transcription::engine::transcribe(samples, sample_rate, settings)) {
        Ok(result) => result.text,
        Err(e) => {
            crate::diag_log(&format!("engine error: {e:#}"));
            return Err(e);
        }
    };

    diag_log(&format!("transcript_len={}", transcript.chars().count()));

    if transcript.trim().is_empty() {
        anyhow::bail!("No speech detected in recording");
    }

    let opt_result = match runtime().block_on(llm::prompt_optimizer::optimize(&transcript, settings)) {
        Ok(result) => result,
        Err(e) => {
            log::warn!("Optimization failed, using raw transcript: {}", e);
            llm::prompt_optimizer::OptimizationResult {
                raw_transcript: transcript.clone(),
                optimized_prompt: transcript.clone(),
                mode: format!("{:?}", settings.prompt_mode).to_lowercase(),
                provider: None,
            }
        }
    };

    Ok((transcript, opt_result, duration_secs))
}

#[derive(serde::Serialize)]
struct ProcessResult {
    raw_transcript: String,
    optimized_prompt: String,
    mode: String,
    duration_secs: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    llm_error: Option<String>,
}

fn process_result_json(opt: &llm::prompt_optimizer::OptimizationResult, duration_secs: f64) -> *mut c_char {
    // Detect if optimization was skipped (raw == optimized and mode isn't "raw")
    let llm_error = if opt.raw_transcript == opt.optimized_prompt
        && opt.mode.to_lowercase() != "raw"
    {
        opt.provider.as_ref().and_then(|p| {
            if p.contains("failed") {
                Some(p.clone())
            } else {
                None
            }
        })
    } else {
        None
    };

    to_json_c_char(&ProcessResult {
        raw_transcript: opt.raw_transcript.clone(),
        optimized_prompt: opt.optimized_prompt.clone(),
        mode: opt.mode.clone(),
        duration_secs,
        llm_error,
    })
}

/// Delete recordings older than 48h and detach them from their history rows.
/// History text is kept forever; expired audio is simply gone (not
/// regenerable) and reprocess reports it as expired.
fn sweep_expired_audio() {
    const RETENTION_SECS: u64 = 48 * 3600;
    let Some(dir) = settings::get_data_dir() else { return };
    let audio_dir = dir.join("audio");
    let Ok(entries) = std::fs::read_dir(&audio_dir) else { return };
    let cutoff = std::time::SystemTime::now() - std::time::Duration::from_secs(RETENTION_SECS);
    let mut swept = 0u32;
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        if meta.modified().map(|m| m < cutoff).unwrap_or(false) {
            let path = entry.path();
            if std::fs::remove_file(&path).is_ok() {
                swept += 1;
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    let _ = db::null_audio_path(stem);
                }
            }
        }
    }
    if swept > 0 {
        log::info!("Audio retention: removed {} expired file(s)", swept);
    }
}

/// Persist the raw recording as WAV under <data_dir>/audio/<id>.wav.
/// Failure is logged but non-fatal — history just has no audio.
fn store_audio(id: &str, samples: &[f32], sample_rate: u32) -> Option<String> {
    let dir = settings::get_data_dir()?.join("audio");
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("{id}.wav"));
    match transcription::remote::wav_bytes(samples, sample_rate) {
        Ok(bytes) => match std::fs::write(&path, bytes) {
            Ok(_) => Some(path.to_string_lossy().into_owned()),
            Err(e) => {
                log::warn!("Failed to write audio file: {}", e);
                None
            }
        },
        Err(e) => {
            log::warn!("Failed to encode audio: {}", e);
            None
        }
    }
}

fn decode_wav_file(path: &str) -> anyhow::Result<(Vec<f32>, u32)> {
    let mut reader = hound::WavReader::open(path)?;
    let sample_rate = reader.spec().sample_rate;
    let samples = reader
        .samples::<i16>()
        .map(|s| Ok(s? as f32 / 32767.0))
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok((samples, sample_rate))
}

/// Re-run transcription + LLM processing on a stored history recording and
/// update the entry in place. Returns the same JSON as stop_and_process.
fn reprocess_inner(id: &str) -> anyhow::Result<*mut c_char> {
    let audio_path = db::get_audio_path(id)?
        .filter(|p| std::path::Path::new(p).exists())
        .ok_or_else(|| anyhow::anyhow!("Audio expired (kept 2 days) — text result is preserved"))?;
    let (samples, sample_rate) = decode_wav_file(&audio_path)?;
    if samples.is_empty() {
        anyhow::bail!("Stored audio is empty");
    }

    let settings = settings::Settings::load();
    let (transcript, opt_result, duration_secs) =
        transcribe_and_optimize(&samples, sample_rate, &settings)?;

    db::update_history_result(
        id,
        &transcript,
        &opt_result.optimized_prompt,
        opt_result.provider.as_deref(),
    )?;

    Ok(process_result_json(&opt_result, duration_secs))
}

/// Check if currently recording.
#[no_mangle]
pub extern "C" fn audio_input_get_recording_state() -> bool {
    audio::capture::is_recording()
}

// ============================================================
// Transcription
// ============================================================

/// Transcribe audio samples. Returns JSON result.
/// Caller must free the returned string with audio_input_free_string().
#[no_mangle]
pub extern "C" fn audio_input_transcribe(
    samples: *const f32,
    len: usize,
    rate: u32,
) -> *mut c_char {
    if samples.is_null() || len == 0 {
        return std::ptr::null_mut();
    }

    let samples = unsafe { std::slice::from_raw_parts(samples, len) };
    let settings = settings::Settings::load();

    match runtime().block_on(transcription::engine::transcribe(samples, rate, &settings)) {
        Ok(result) => to_json_c_char(&result),
        Err(e) => {
            log::error!("Transcription failed: {}", e);
            std::ptr::null_mut()
        }
    }
}

// ============================================================
// LLM
// ============================================================

/// Optimize a transcript into a polished prompt. Returns JSON.
/// Caller must free the returned string with audio_input_free_string().
#[no_mangle]
pub extern "C" fn audio_input_optimize_prompt(transcript: *const c_char) -> *mut c_char {
    let transcript = match unsafe { c_str_to_str(transcript) } {
        Some(s) => s,
        None => return std::ptr::null_mut(),
    };

    let settings = settings::Settings::load();
    match runtime().block_on(llm::prompt_optimizer::optimize(transcript, &settings)) {
        Ok(result) => to_json_c_char(&result),
        Err(e) => {
            log::error!("Optimization failed: {}", e);
            std::ptr::null_mut()
        }
    }
}

/// List available local LLM models as JSON array.
/// Caller must free the returned string with audio_input_free_string().
#[no_mangle]
pub extern "C" fn audio_input_list_llm_models() -> *mut c_char {    match llm::llm_model_manager::list_models() {
        Ok(models) => to_json_c_char(&models),
        Err(e) => {
            log::error!("Failed to list LLM models: {}", e);
            str_to_c_char("[]")
        }
    }
}

/// Download a local LLM model by name. Blocking.
#[no_mangle]
pub extern "C" fn audio_input_download_llm_model(name: *const c_char) -> bool {
    let name = match unsafe { c_str_to_str(name) } {
        Some(s) => s,
        None => return false,
    };

    match runtime().block_on(llm::llm_model_manager::download_model(name)) {
        Ok(_) => true,
        Err(e) => {
            log::error!("Failed to download LLM model: {}", e);
            false
        }
    }
}

/// Get LLM model download progress as JSON, or null if not downloading.
/// Caller must free the returned string with audio_input_free_string().
#[no_mangle]
pub extern "C" fn audio_input_get_llm_download_progress() -> *mut c_char {
    match llm::llm_model_manager::get_download_progress() {
        Some(progress) => to_json_c_char(&progress),
        None => std::ptr::null_mut(),
    }
}

/// List models available on a remote OpenAI-compatible server (LiteLLM etc.).
/// `api_key` may be null. Returns JSON array of model-id strings, or "[]" on error.
/// Caller must free the returned string with audio_input_free_string().
#[no_mangle]
pub extern "C" fn audio_input_list_litellm_models(
    base_url: *const c_char,
    api_key: *const c_char,
) -> *mut c_char {
    let base_url = match unsafe { c_str_to_str(base_url) } {
        Some(s) => s,
        None => return str_to_c_char("[]"),
    };
    let api_key = unsafe { c_str_to_str(api_key) }.filter(|s| !s.is_empty());

    match runtime().block_on(llm::client::list_remote_models(base_url, api_key)) {
        Ok(models) => to_json_c_char(&models),
        Err(e) => {
            log::error!("Failed to list remote models: {}", e);
            str_to_c_char("[]")
        }
    }
}

/// Delete a downloaded LLM model by name. Returns true on success.
#[no_mangle]
pub extern "C" fn audio_input_delete_llm_model(name: *const c_char) -> bool {
    let name = match unsafe { c_str_to_str(name) } {
        Some(s) => s,
        None => return false,
    };

    match llm::llm_model_manager::delete_model(name) {
        Ok(_) => true,
        Err(e) => {
            log::error!("Failed to delete LLM model: {}", e);
            false
        }
    }
}

// ============================================================
// History
// ============================================================

/// Get history entries as JSON array.
/// Caller must free the returned string with audio_input_free_string().
#[no_mangle]
pub extern "C" fn audio_input_get_history(limit: i32, offset: i32) -> *mut c_char {
    match db::get_history(limit as usize, offset as usize) {
        Ok(entries) => to_json_c_char(&entries),
        Err(e) => {
            log::error!("Failed to get history: {}", e);
            str_to_c_char("[]")
        }
    }
}

/// Delete a history entry by ID. Returns true on success.
#[no_mangle]
pub extern "C" fn audio_input_delete_history_entry(id: *const c_char) -> bool {
    let id = match unsafe { c_str_to_str(id) } {
        Some(s) => s,
        None => return false,
    };

    // Best-effort removal of the stored recording
    if let Ok(Some(path)) = db::get_audio_path(id) {
        let _ = std::fs::remove_file(&path);
    }

    match db::delete_history_entry(id) {
        Ok(_) => true,
        Err(e) => {
            log::error!("Failed to delete history entry: {}", e);
            false
        }
    }
}

/// Clear all history. Returns true on success.
#[no_mangle]
pub extern "C" fn audio_input_clear_history() -> bool {
    // Best-effort removal of all stored recordings
    if let Some(dir) = settings::get_data_dir().map(|d| d.join("audio")) {
        let _ = std::fs::remove_dir_all(&dir);
    }

    match db::clear_history() {
        Ok(_) => true,
        Err(e) => {
            log::error!("Failed to clear history: {}", e);
            false
        }
    }
}

/// Re-run recognition + LLM processing on a stored history recording.
/// Returns the same JSON as audio_input_stop_and_process.
/// Caller must free the returned string with audio_input_free_string().
#[no_mangle]
pub extern "C" fn audio_input_reprocess_history(id: *const c_char) -> *mut c_char {
    let id = match unsafe { c_str_to_str(id) } {
        Some(s) => s,
        None => return std::ptr::null_mut(),
    };

    let _guard = PROCESSING_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    match reprocess_inner(id) {
        Ok(json) => json,
        Err(e) => {
            log::error!("reprocess failed: {}", e);
            #[derive(serde::Serialize)]
            struct ErrorResult { error: String }
            to_json_c_char(&ErrorResult { error: format!("{}", e) })
        }
    }
}

// ============================================================
// Clipboard
// ============================================================

/// Paste text into the focused application.
#[no_mangle]
pub extern "C" fn audio_input_paste_text(text: *const c_char) -> bool {
    let text = match unsafe { c_str_to_str(text) } {
        Some(s) => s,
        None => return false,
    };

    let settings = settings::Settings::load();
    match clipboard::paste::paste_via_clipboard(
        text,
        &settings.paste_method,
        settings.paste_delay_ms,
        settings.auto_submit,
    ) {
        Ok(_) => true,
        Err(e) => {
            log::error!("Failed to paste text: {}", e);
            false
        }
    }
}

// ============================================================
// Memory management
// ============================================================

/// Free a string returned by any audio_input_* function.
#[no_mangle]
pub extern "C" fn audio_input_free_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        unsafe {
            let _ = CString::from_raw(ptr);
        }
    }
}

