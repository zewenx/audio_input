use cpal::traits::{DeviceTrait, StreamTrait};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

use super::device;

static RECORDING: AtomicBool = AtomicBool::new(false);

// cpal::Stream contains a raw pointer that isn't Send, so we wrap it
struct StreamHolder(Option<cpal::Stream>);
unsafe impl Send for StreamHolder {}
unsafe impl Sync for StreamHolder {}

static ACTIVE_STREAM: std::sync::LazyLock<Mutex<StreamHolder>> =
    std::sync::LazyLock::new(|| Mutex::new(StreamHolder(None)));

static SAMPLES_BUF: std::sync::LazyLock<Mutex<Option<Arc<Mutex<Vec<f32>>>>>> =
    std::sync::LazyLock::new(|| Mutex::new(None));
static SAMPLE_RATE: std::sync::LazyLock<Mutex<Option<u32>>> =
    std::sync::LazyLock::new(|| Mutex::new(None));

/// C-compatible callback type for mic level updates.
/// Called from the audio thread with (rms, peak) values.
pub type MicLevelCallback = extern "C" fn(rms: f32, peak: f32);

/// Start recording from the given device name (or default if null).
/// The `mic_cb` function pointer is called on the audio thread with RMS and peak values.
pub fn start_recording(
    device_name: Option<&str>,
    mic_cb: Option<MicLevelCallback>,
) -> anyhow::Result<()> {
    if RECORDING.load(Ordering::Relaxed) {
        return Ok(());
    }

    let device = device::get_input_device(device_name)?;

    // Prefer a 16 kHz mono stream: the whole pipeline consumes 16k mono, so
    // asking the OS to deliver it directly shrinks every buffer ~12x vs the
    // typical 48 kHz device default (transient peaks of the copy chain were
    // ratcheting the malloc high-water mark by hundreds of MB per session).
    let mut config = device.default_input_config()?;
    if let Ok(ranges) = device.supported_input_configs() {
        for r in ranges {
            if r.channels() == 1
                && r.min_sample_rate().0 <= 16_000
                && r.max_sample_rate().0 >= 16_000
            {
                config = r.with_sample_rate(cpal::SampleRate(16_000));
                break;
            }
        }
    }

    let sample_rate = config.sample_rate().0;
    let channels = config.channels() as usize;

    let samples: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(Vec::new()));
    let samples_clone = samples.clone();

    let stream = device.build_input_stream(
        &config.into(),
        move |data: &[f32], _: &cpal::InputCallbackInfo| {
            // Downmix to mono if multichannel
            let mono: Vec<f32> = if channels > 1 {
                data.chunks(channels)
                    .map(|frame| frame.iter().sum::<f32>() / channels as f32)
                    .collect()
            } else {
                data.to_vec()
            };

            // Calculate RMS and peak for visualization, invoke callback
            if !mono.is_empty() {
                if let Some(cb) = mic_cb {
                    let rms =
                        (mono.iter().map(|s| s * s).sum::<f32>() / mono.len() as f32).sqrt();
                    let peak = mono.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
                    cb(rms, peak);
                }
            }

            // Store samples with a hard cap: dictation never needs more than
            // 10 minutes. An unattended runaway stream (phantom hotkey start,
            // missed stop) otherwise doubles its buffer to multi-GB and the
            // machine freezes — observed as one live 8GB allocation after a
            // stream ran ~7h unwatched.
            if let Ok(mut buf) = samples_clone.lock() {
                const MAX_SAMPLES: usize = 44_100 * 60 * 10; // 10 min @ 44.1kHz
                let remaining = MAX_SAMPLES.saturating_sub(buf.len());
                if remaining > 0 {
                    let take = remaining.min(mono.len());
                    buf.extend_from_slice(&mono[..take]);
                } else {
                    log::warn!("Recording buffer cap reached (10 min) — dropping further audio");
                }
            }
        },
        |err| {
            log::error!("Audio stream error: {}", err);
        },
        None,
    )?;

    stream.play()?;

    // Store the stream so it stays alive
    {
        let mut holder = ACTIVE_STREAM.lock().map_err(|e| anyhow::anyhow!("{}", e))?;
        holder.0 = Some(stream);
    }

    // Store the samples buffer reference for retrieval
    *SAMPLES_BUF.lock().map_err(|e| anyhow::anyhow!("{}", e))? = Some(samples);
    *SAMPLE_RATE.lock().map_err(|e| anyhow::anyhow!("{}", e))? = Some(sample_rate);

    RECORDING.store(true, Ordering::Relaxed);
    log::info!("Recording started ({}Hz, {}ch)", sample_rate, channels);
    Ok(())
}

/// Stop the audio stream (mic off) but keep the buffered samples so a
/// subsequent stop_recording can still return them. Explicitly pauses the
/// cpal stream first — on WASAPI, drop alone proved unreliable, leaving the
/// mic indicator live after "stop".
pub fn pause_stream() {
    RECORDING.store(false, Ordering::Relaxed);
    let mut holder = match ACTIVE_STREAM.lock() {
        Ok(h) => h,
        Err(e) => e.into_inner(),
    };
    if let Some(stream) = holder.0.take() {
        let _ = stream.pause();
        drop(stream);
    }
}

/// Stop recording and return (samples, sample_rate)
pub fn stop_recording() -> anyhow::Result<(Vec<f32>, u32)> {
    pause_stream();

    // Retrieve samples
    let samples = SAMPLES_BUF
        .lock()
        .map_err(|e| anyhow::anyhow!("{}", e))?
        .take()
        .and_then(|arc| arc.lock().ok().map(|s| s.clone()))
        .unwrap_or_default();

    let sample_rate = SAMPLE_RATE
        .lock()
        .map_err(|e| anyhow::anyhow!("{}", e))?
        .take()
        .unwrap_or(44100);

    log::info!(
        "Recording stopped: {} samples at {}Hz ({:.1}s)",
        samples.len(),
        sample_rate,
        samples.len() as f64 / sample_rate as f64
    );

    Ok((samples, sample_rate))
}

/// Stop recording without returning samples
pub fn stop_recording_sync() {
    if RECORDING.load(Ordering::Relaxed) {
        let _ = stop_recording();
    }
}

pub fn is_recording() -> bool {
    RECORDING.load(Ordering::Relaxed)
}
