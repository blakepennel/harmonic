//! A tiny file logger. Plugin and message content must never be logged, only events.

use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

struct FileLogger(Mutex<std::fs::File>);

impl log::Log for FileLogger {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::Level::Info
    }

    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) && r.target().starts_with("harmonic") {
            let line = format!("{} {:5} {}\n", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"), r.level(), r.args());
            let mut f = self.0.lock().unwrap();
            let _ = f.write_all(line.as_bytes());
            if cfg!(debug_assertions) {
                eprint!("{line}");
            }
        }
    }

    fn flush(&self) {}
}

pub fn init(path: &Path) {
    // Start fresh past 1 MB so the log can't grow forever.
    if std::fs::metadata(path).is_ok_and(|m| m.len() > 1 << 20) {
        let _ = std::fs::rename(path, path.with_extension("log.old"));
    }
    if let Ok(f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = log::set_boxed_logger(Box::new(FileLogger(Mutex::new(f))));
        log::set_max_level(log::LevelFilter::Info);
    }
}
