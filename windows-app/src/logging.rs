//! File logger: appends to <exe-dir>/audio-input.log (falls back to
//! %APPDATA%/audio-input/audio-input.log when the startup directory is read-only,
//! e.g. inside Program Files). Flushes every line for real-time diagnosis.

use log::{LevelFilter, Log, Metadata, Record};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

struct FileLogger {
    file: Mutex<File>,
}

impl Log for FileLogger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= log::Level::Info
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let now = chrono::Local::now();
        let line = format!(
            "[{}] [{:5}] [{}] {}\n",
            now.format("%Y-%m-%d %H:%M:%S%.3f"),
            record.level().to_string(),
            record.target(),
            record.args()
        );
        if let Ok(mut f) = self.file.lock() {
            let _ = f.write_all(line.as_bytes());
            let _ = f.flush(); // real-time: every line hits the disk
        }
    }

    fn flush(&self) {}
}

/// Install the file logger; returns the active log file path
/// (or "stderr" when no writable location was found).
pub fn init() -> PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(d) = &exe_dir {
        candidates.push(d.join("audio-input.log"));
    }
    if let Some(d) = dirs::data_dir() {
        candidates.push(d.join("audio-input").join("audio-input.log"));
    }

    for path in candidates {
        // Rotate before opening if the log grew beyond 5 MB.
        if let Ok(meta) = std::fs::metadata(&path) {
            if meta.len() > 5_000_000 {
                let old = path.with_extension("log.old");
                let _ = std::fs::remove_file(&old);
                let _ = std::fs::rename(&path, old);
            }
        }
        if let Ok(file) = OpenOptions::new().create(true).append(true).open(&path) {
            log::set_boxed_logger(Box::new(FileLogger {
                file: Mutex::new(file),
            }))
            .ok();
            log::set_max_level(LevelFilter::Info);
            return path;
        }
    }

    // Nothing writable — keep stderr-only logging (debug console).
    log::set_max_level(LevelFilter::Info);
    PathBuf::from("stderr")
}
