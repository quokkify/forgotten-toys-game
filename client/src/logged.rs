//! What goes to the log, for the tests of this crate.

use std::sync::{Mutex, Once};

use log::{LevelFilter, Log, Metadata, Record};

/// Of all tests that run at the same time.
static LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Logger;

impl Log for Logger {
    fn enabled(&self, _: &Metadata) -> bool {
        true
    }

    fn log(&self, record: &Record) {
        LINES.lock().unwrap().push(record.args().to_string());
    }

    fn flush(&self) {}
}

/// Nothing that was logged before the first call is heard.
pub fn listen() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        log::set_logger(&Logger).unwrap();
        log::set_max_level(LevelFilter::Warn);
    });
}

pub fn lines_with(part: &str) -> Vec<String> {
    let mut lines = LINES.lock().unwrap().clone();
    lines.retain(|line| line.contains(part));
    lines
}
