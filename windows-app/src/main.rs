// Audio Input for Windows — egui UI over audio-input-core.
//
// Pipeline identical to the macOS app: global hotkey → record → LiteLLM
// transcription → LLM polish → paste into the focused app.
//
// No console window in release builds (windows_subsystem attribute).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager};
use audio_input_core::settings::{LlmProvider, PromptMode};
use global_hotkey::HotKeyState;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

#[cfg(target_os = "windows")]
mod logging;
#[cfg(target_os = "windows")]
mod overlay;

/// Mic RMS level (0..=1000) written by the core audio thread callback,
/// read by the overlay UI to visualise "speaking".
pub static MIC_LEVEL: AtomicU32 = AtomicU32::new(0);

extern "C" fn mic_level_cb(rms: f32, _peak: f32) {
    MIC_LEVEL.store((rms * 1000.0).clamp(0.0, 1000.0) as u32, Ordering::Relaxed);
}

#[derive(Clone, PartialEq, Debug)]
enum Phase {
    Idle,
    Recording,
    Processing,
    Ready(String),
    Error(String),
}

struct App {
    phase: Arc<Mutex<Phase>>,
    recording: Arc<Mutex<bool>>,
    hotkey_manager: Option<GlobalHotKeyManager>,
    settings_editor: audio_input_core::settings::Settings,
    dirty: bool,
    status: String,
    history: Arc<Mutex<Vec<serde_json::Value>>>,
    history_loaded: bool,
    reprocessing: Arc<Mutex<Option<String>>>,
    fetched_models: Arc<Mutex<Vec<String>>>,
    fetching: Arc<Mutex<bool>>,
}

impl App {
    fn new() -> Self {
        let log_path = logging::init();
        log::info!("Audio Input starting; exe={:?}", std::env::current_exe().unwrap_or_default());
        log::info!("Log file: {}", log_path.display());

        // Core init: data dir under %APPDATA%/audio-input (dirs crate handles Windows).
        let dir = dirs::data_dir()
            .unwrap_or_else(|| std::path::PathBuf::from("."))
            .join("audio-input");
        let cdir = std::ffi::CString::new(dir.to_string_lossy().as_bytes()).unwrap();
        let init_ok = audio_input_core::audio_input_init(cdir.as_ptr());
        log::info!("core init({}) data_dir={}", init_ok, dir.display());

        let settings_editor = load_settings();

        // Global hotkey: Ctrl+Space (same default as macOS).
        let hotkey_manager = match GlobalHotKeyManager::new() {
            Ok(m) => match m.register(HotKey::new(Some(Modifiers::CONTROL), Code::Space)) {
                Ok(_) => {
                    log::info!("hotkey registered: Ctrl+Space");
                    Some(m)
                }
                Err(e) => {
                    log::error!("hotkey register failed: {e}");
                    None
                }
            },
            Err(e) => {
                log::error!("GlobalHotKeyManager::new failed: {e}");
                None
            }
        };

        Self {
            phase: Arc::new(Mutex::new(Phase::Idle)),
            recording: Arc::new(Mutex::new(false)),
            hotkey_manager,
            settings_editor,
            dirty: false,
            status: String::new(),
            history: Arc::new(Mutex::new(Vec::new())),
            history_loaded: false,
            reprocessing: Arc::new(Mutex::new(None)),
            fetched_models: Arc::new(Mutex::new(Vec::new())),
            fetching: Arc::new(Mutex::new(false)),
        }
    }

    fn fetch_models(&mut self) {
        {
            let mut f = self.fetching.lock().unwrap();
            if *f {
                return;
            }
            *f = true;
        }
        self.status = "Fetching models…".into();
        let fetched = self.fetched_models.clone();
        let fetching = self.fetching.clone();
        let base = self.settings_editor.litellm_base_url.clone();
        let key = self.settings_editor.litellm_api_key.clone().unwrap_or_default();
        thread::spawn(move || {
            let cb = std::ffi::CString::new(base).unwrap();
            let ck = std::ffi::CString::new(key).unwrap();
            let ptr = audio_input_core::audio_input_list_litellm_models(cb.as_ptr(), ck.as_ptr());
            let json = unsafe { cstr_to_string(ptr) };
            if let Some(json) = json {
                if let Ok(list) = serde_json::from_str::<Vec<String>>(&json) {
                    *fetched.lock().unwrap() = list;
                }
            }
            *fetching.lock().unwrap() = false;
        });
    }

    fn load_history(&mut self) {
        let ptr = audio_input_core::audio_input_get_history(100, 0);
        let json = unsafe { cstr_to_string(ptr) };
        if let Some(json) = json {
            if let Ok(list) =
                serde_json::from_str::<Vec<serde_json::Value>>(&json)
            {
                *self.history.lock().unwrap() = list;
            }
        }
        self.history_loaded = true;
    }

    fn reprocess(&mut self, id: String) {
        {
            let mut r = self.reprocessing.lock().unwrap();
            if r.is_some() {
                return;
            }
            *r = Some(id.clone());
        }
        self.status = "Reprocessing…".into();

        let reprocessing = self.reprocessing.clone();
        let history = self.history.clone();
        thread::spawn(move || {
            let c = std::ffi::CString::new(id).unwrap();
            let ptr = audio_input_core::audio_input_reprocess_history(c.as_ptr());
            let _json = unsafe { cstr_to_string(ptr) };
            // Reload the list
            let ptr = audio_input_core::audio_input_get_history(100, 0);
            let json = unsafe { cstr_to_string(ptr) };
            if let Some(json) = json {
                if let Ok(list) =
                    serde_json::from_str::<Vec<serde_json::Value>>(&json)
                {
                    *history.lock().unwrap() = list;
                }
            }
            *reprocessing.lock().unwrap() = None;
        });
    }

    fn toggle_recording(&mut self) {
        let mut rec = self.recording.lock().unwrap();
        if !*rec {
            MIC_LEVEL.store(0, Ordering::Relaxed);
            let device = self.settings_editor.input_device.clone();
            let ok = match device.as_deref() {
                Some(d) => {
                    let cd = std::ffi::CString::new(d).unwrap();
                    audio_input_core::audio_input_start_recording(cd.as_ptr(), Some(mic_level_cb))
                }
                None => {
                    audio_input_core::audio_input_start_recording(std::ptr::null(), Some(mic_level_cb))
                }
            };
            *self.phase.lock().unwrap() = if ok {
                log::info!("recording started");
                Phase::Recording
            } else {
                log::error!("recording FAILED to start (device/permission)");
                Phase::Error("Failed to start recording. Check microphone permission.".into())
            };
            *rec = ok;
        } else {
            *rec = false;
            MIC_LEVEL.store(0, Ordering::Relaxed);
            log::info!("stopping: pausing audio stream synchronously");
            // Kill the audio stream synchronously: stop_and_process blocks on
            // the processing lock, and without this the mic kept recording
            // while that lock was held.
            audio_input_core::audio_input_pause_recording();
            *self.phase.lock().unwrap() = Phase::Processing;
            let phase = self.phase.clone();
            let auto_paste = self.settings_editor.auto_paste;
            thread::spawn(move || {
                log::info!("stop_and_process started (background thread)");
                let result = audio_input_core::audio_input_stop_and_process();
                let json = unsafe { cstr_to_string(result) };
                if let Some(json) = json {
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&json) {
                        if let Some(text) = v.get("optimized_prompt").and_then(|t| t.as_str()) {
                            log::info!("processing OK: {} chars", text.len());
                            *phase.lock().unwrap() = Phase::Ready(text.to_string());
                            if auto_paste {
                                let ctext = std::ffi::CString::new(text).unwrap();
                                audio_input_core::audio_input_paste_text(ctext.as_ptr());
                            }
                            return;
                        }
                        if let Some(err) = v.get("error").and_then(|t| t.as_str()) {
                            log::error!("processing error: {err}");
                            *phase.lock().unwrap() = Phase::Error(err.to_string());
                            return;
                        }
                    }
                }
                log::error!("processing returned no parseable response");
                *phase.lock().unwrap() = Phase::Error("No response from processing engine".into());
            });
        }
    }

    fn save_settings(&mut self) {
        let json = match serde_json::to_string(&to_core_settings(&self.settings_editor)) {
            Ok(j) => j,
            Err(_) => return,
        };
        let c = std::ffi::CString::new(json).unwrap();
        let ok = audio_input_core::audio_input_save_settings(c.as_ptr());
        log::info!("settings saved: {}", ok);
        self.dirty = false;
        self.status = "Saved".into();
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Poll global hotkey events. Filter to Pressed: Windows delivers both
        // Pressed and Released — without the filter every hotkey press toggled
        // twice (start then instantly stop).
        while let Ok(ev) = GlobalHotKeyEvent::receiver().try_recv() {
            if ev.state == HotKeyState::Pressed {
                self.toggle_recording();
            }
        }

        // Drive the native overlay state (log transitions only).
        let phase = self.phase.lock().unwrap().clone();
        static LAST_PHASE_LOGGED: AtomicU32 = AtomicU32::new(u32::MAX);
        let phase_code = match phase {
            Phase::Idle => 0,
            Phase::Recording => 1,
            Phase::Processing => 2,
            Phase::Ready(_) => 3,
            Phase::Error(_) => 4,
        };
        if LAST_PHASE_LOGGED.swap(phase_code, Ordering::Relaxed) != phase_code {
            log::info!("phase -> {} ({:?})", phase_code, phase);
        }
        #[cfg(target_os = "windows")]
        overlay::OVERLAY_STATE.store(
            match phase {
                Phase::Recording => overlay::STATE_RECORDING,
                Phase::Processing => overlay::STATE_PROCESSING,
                _ => overlay::STATE_HIDDEN,
            },
            Ordering::Relaxed,
        );

        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Audio Input");
                ui.separator();
                ui.label(match &*self.phase.lock().unwrap() {
                    Phase::Idle => "Idle — Ctrl+Space to record",
                    Phase::Recording => "● Recording… (Ctrl+Space to stop)",
                    Phase::Processing => "Processing…",
                    Phase::Ready(_) => "Done — text pasted",
                    Phase::Error(_) => "Error",
                });
            });
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            let phase = self.phase.lock().unwrap().clone();
            match phase {
                Phase::Ready(text) => {
                    ui.group(|ui| {
                        ui.label(&text);
                    });
                    if ui.button("Copy again").clicked() {
                        if let Ok(mut cb) = arboard::Clipboard::new() {
                            let _ = cb.set_text(&text);
                        }
                    }
                }
                Phase::Error(err) => {
                    ui.colored_label(egui::Color32::RED, &err);
                }
                _ => {}
            }

            ui.separator();
            ui.label(egui::RichText::new("Settings").heading());
            egui::Grid::new("settings")
                .spacing([12.0_f32, 6.0])
                .show(ui, |ui| {
                    ui.label("Server URL");
                    if ui
                        .text_edit_singleline(&mut self.settings_editor.litellm_base_url)
                        .changed()
                    {
                        self.dirty = true;
                    }
                    ui.end_row();

                    ui.label("API Key");
                    let mut key =
                        self.settings_editor.litellm_api_key.clone().unwrap_or_default();
                    if ui
                        .add(egui::TextEdit::singleline(&mut key).password(true))
                        .changed()
                    {
                        self.settings_editor.litellm_api_key =
                            if key.is_empty() { None } else { Some(key) };
                        self.dirty = true;
                    }
                    ui.end_row();

                    ui.label("STT model");
                    let models = self.fetched_models.lock().unwrap().clone();
                    let mut stt = self.settings_editor.litellm_transcription_model.clone();
                    let changed = if models.is_empty() {
                        ui.text_edit_singleline(&mut stt).changed()
                    } else {
                        egui::ComboBox::from_id_salt("stt_model")
                            .selected_text(&stt)
                            .show_ui(ui, |ui| {
                                for m in &models {
                                    ui.selectable_value(&mut stt, m.clone(), m);
                                }
                            })
                            .response
                            .changed()
                    };
                    if changed {
                        self.settings_editor.litellm_transcription_model = stt;
                        self.dirty = true;
                    }
                    ui.end_row();

                    ui.label("LLM model");
                    let models = self.fetched_models.lock().unwrap().clone();
                    let mut model = self.settings_editor.litellm_model.clone();
                    let changed = if models.is_empty() {
                        ui.text_edit_singleline(&mut model).changed()
                    } else {
                        egui::ComboBox::from_id_salt("llm_model")
                            .selected_text(&model)
                            .show_ui(ui, |ui| {
                                for m in &models {
                                    ui.selectable_value(&mut model, m.clone(), m);
                                }
                            })
                            .response
                            .changed()
                    };
                    if changed {
                        self.settings_editor.litellm_model = model;
                        self.dirty = true;
                    }
                    ui.end_row();

                    ui.label("Enable LLM");
                    if ui.checkbox(&mut self.settings_editor.llm_enabled, "").changed() {
                        self.dirty = true;
                    }
                    ui.end_row();

                    ui.label("LLM provider");
                    let mut is_litellm = self.settings_editor.llm_provider == LlmProvider::LiteLlm;
                    if ui.checkbox(&mut is_litellm, "LiteLLM (off = on-device)").changed() {
                        self.settings_editor.llm_provider = if is_litellm {
                            LlmProvider::LiteLlm
                        } else {
                            LlmProvider::Local
                        };
                        self.dirty = true;
                    }
                    ui.end_row();

                    // Prompt mode — Custom bypasses the built-in prompt entirely.
                    ui.label("Prompt mode");
                    let modes = [
                        (PromptMode::Clean, "Clean — 清理口头语、修语法"),
                        (PromptMode::Technical, "Technical — 精确技术表述"),
                        (PromptMode::Formal, "Formal — 正式书面"),
                        (PromptMode::Casual, "Casual — 轻松口语"),
                        (PromptMode::Code, "Code — 编码任务"),
                        (PromptMode::Verbatim, "Verbatim — 最小清理"),
                        (PromptMode::Raw, "Raw — 不经 LLM，直接输出转写"),
                        (PromptMode::Custom, "Custom — 自定义指令"),
                    ];
                    let current = modes
                        .iter()
                        .find(|(m, _)| *m == self.settings_editor.prompt_mode)
                        .map(|(_, label)| *label)
                        .unwrap_or("Clean");
                    egui::ComboBox::from_id_salt("prompt_mode")
                        .selected_text(current)
                        .show_ui(ui, |ui| {
                            for (mode, label) in modes {
                                ui.selectable_value(
                                    &mut self.settings_editor.prompt_mode,
                                    mode,
                                    label,
                                );
                            }
                        });
                    ui.end_row();

                    ui.label("Language");
                    if ui.text_edit_singleline(&mut self.settings_editor.language).changed() {
                        self.dirty = true;
                    }
                    ui.end_row();

                    ui.label("Auto-paste");
                    if ui.checkbox(&mut self.settings_editor.auto_paste, "").changed() {
                        self.dirty = true;
                    }
                    ui.end_row();
                });

            // Custom prompt editor — replaces the built-in system prompt entirely.
            if self.settings_editor.prompt_mode == PromptMode::Custom {
                ui.add_space(4.0);
                ui.label("Custom system prompt（完全替换内置 Prompt）：");
                let mut cp = self
                    .settings_editor
                    .custom_system_prompt
                    .clone()
                    .unwrap_or_default();
                if ui
                    .add(
                        egui::TextEdit::multiline(&mut cp)
                            .desired_rows(5)
                            .desired_width(f32::INFINITY),
                    )
                    .changed()
                {
                    self.settings_editor.custom_system_prompt =
                        if cp.trim().is_empty() { None } else { Some(cp) };
                    self.dirty = true;
                }
            }

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add_enabled(self.dirty, egui::Button::new("Save settings")).clicked() {
                    self.save_settings();
                }
                if ui.button("Fetch models").clicked() {
                    self.fetch_models();
                }
                if ui.button("Record now").clicked() {
                    self.toggle_recording();
                }
                ui.label(&self.status);
            });

            ui.separator();
            ui.collapsing(
                format!("Vocabulary ({} terms)", self.settings_editor.vocabulary.len()),
                |ui| {
                    ui.label(
                        egui::RichText::new(self.settings_editor.vocabulary.join("、")).small(),
                    );
                },
            );

            let history = egui::CollapsingHeader::new("📋 History")
                .default_open(false)
                .show(ui, |ui| {
                    if !self.history_loaded {
                        self.load_history();
                    }
                    let list = self.history.lock().unwrap().clone();
                    if list.is_empty() {
                        ui.label("No history yet.");
                    }
                    let reprocessing = self.reprocessing.lock().unwrap().clone();
                    egui::ScrollArea::vertical()
                        .max_height(240.0)
                        .show(ui, |ui| {
                            for entry in &list {
                                let id = entry
                                    .get("id")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string();
                                let created = entry
                                    .get("created_at")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .get(0..16)
                                    .unwrap_or("")
                                    .to_string();
                                let raw = entry
                                    .get("raw_transcript")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("");
                                let opt = entry
                                    .get("optimized_prompt")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("");
                                let provider = entry
                                    .get("llm_provider")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("");
                                let has_audio =
                                    entry.get("audio_path").and_then(|v| v.as_str()).is_some();

                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(&created)
                                            .small()
                                            .color(egui::Color32::GRAY),
                                    );
                                    if has_audio {
                                        ui.label(egui::RichText::new("🎤").small());
                                    }
                                    if let Some(p) = reprocessing.as_ref() {
                                        if *p == id {
                                            ui.spinner();
                                        }
                                    }
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui.small_button("📋").clicked() {
                                                let text = if opt.is_empty() { raw } else { opt };
                                                if let Ok(mut cb) = arboard::Clipboard::new() {
                                                    let _ = cb.set_text(text.to_string());
                                                }
                                            }
                                            if ui.small_button("🗑").clicked() {
                                                let c = std::ffi::CString::new(id.clone())
                                                    .unwrap();
                                                audio_input_core::audio_input_delete_history_entry(
                                                    c.as_ptr(),
                                                );
                                                self.load_history();
                                            }
                                            if has_audio {
                                                let busy = reprocessing.is_some();
                                                if ui
                                                    .add_enabled(
                                                        !busy,
                                                        egui::Button::new("↻ Reprocess"),
                                                    )
                                                    .clicked()
                                                {
                                                    self.reprocess(id.clone());
                                                }
                                            }
                                        },
                                    );
                                });
                                let shown = if opt.is_empty() { raw } else { opt };
                                ui.label(
                                    egui::RichText::new(format!("{provider} | {shown}"))
                                        .small(),
                                );
                                ui.separator();
                            }
                        });
                });
            let _ = history;
        });

        ctx.request_repaint_after(std::time::Duration::from_millis(33));
    }
}

fn load_settings() -> audio_input_core::settings::Settings {
    audio_input_core::settings::Settings::load()
}

fn to_core_settings(s: &audio_input_core::settings::Settings) -> audio_input_core::settings::Settings {
    s.clone()
}

unsafe fn cstr_to_string(ptr: *mut std::os::raw::c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    let s = std::ffi::CStr::from_ptr(ptr).to_string_lossy().into_owned();
    audio_input_core::audio_input_free_string(ptr);
    Some(s)
}

fn main() -> eframe::Result<()> {
    env_logger::init();

    // Tokio runtime for core's async internals (reqwest etc.).
    tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();

    #[cfg(target_os = "windows")]
    overlay::spawn();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([520.0, 520.0])
            .with_icon(load_icon()),
        ..Default::default()
    };

    eframe::run_native(
        "Audio Input",
        options,
        Box::new(|_cc| Ok(Box::new(App::new()) as Box<dyn eframe::App>)),
    )
}

fn load_icon() -> egui::IconData {
    // Raw RGBA pixels rasterised from assets/icon.svg by scripts/build-icons.py.
    const RGBA: &[u8] = include_bytes!("../resources/icon-64.rgba");
    egui::IconData {
        width: 64,
        height: 64,
        rgba: RGBA.to_vec(),
    }
}
