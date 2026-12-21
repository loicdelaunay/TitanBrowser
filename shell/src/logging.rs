//! Journal du shell : sortie d'erreur et fichier `logs/shell.log` du profil.

use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

use log::{Level, LevelFilter, Log, Metadata, Record};

struct Logger {
    file: Mutex<Option<File>>,
}

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        // Tout ce qui vient de TitanFox ; seulement les anomalies des
        // bibliothèques.
        let limit = if metadata.target().starts_with("titanfox") { Level::Info } else { Level::Warn };
        metadata.level() <= limit
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = format!("[{}] {}: {}\n", record.level(), record.target(), record.args());
        eprint!("{line}");
        if let Ok(mut file) = self.file.lock()
            && let Some(file) = file.as_mut()
        {
            let _ = file.write_all(line.as_bytes());
        }
    }

    fn flush(&self) {}
}

/// Étape du démarrage, notée si `TITANFOX_CHRONO` existe.
pub fn chrono(step: &str) {
    if let Some(line) = titanfox_ipc::chrono_line(step) {
        log::info!("{line}");
    }
}

pub fn init(logs_dir: &Path) {
    let file = fs::create_dir_all(logs_dir).and_then(|()| File::create(logs_dir.join("shell.log"))).ok();
    let logger = Logger { file: Mutex::new(file) };
    if log::set_boxed_logger(Box::new(logger)).is_ok() {
        log::set_max_level(LevelFilter::Info);
    }
    // Sans console, un plantage ne laisserait aucune trace : il est écrit
    // dans le journal, avec la pile d'appels.
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let backtrace = std::backtrace::Backtrace::force_capture();
        log::error!("plantage : {info}\n{backtrace}");
        previous(info);
    }));
}
