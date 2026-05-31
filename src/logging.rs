use std::io::{self, Write};

use log::{Level, LevelFilter, Log, Metadata, Record, SetLoggerError};

static LOGGER: TerminalLogger = TerminalLogger;

pub fn init_terminal_logger() -> Result<(), SetLoggerError> {
    log::set_logger(&LOGGER)?;
    log::set_max_level(LevelFilter::Info);
    Ok(())
}

struct TerminalLogger;

impl Log for TerminalLogger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= Level::Info
    }

    fn log(&self, record: &Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }

        match record.level() {
            Level::Error | Level::Warn => {
                let mut stderr = io::stderr().lock();
                let _ = writeln!(stderr, "{}", record.args());
            }
            Level::Info | Level::Debug | Level::Trace => {
                let mut stdout = io::stdout().lock();
                let _ = writeln!(stdout, "{}", record.args());
            }
        }
    }

    fn flush(&self) {}
}
