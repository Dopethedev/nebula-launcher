//! Reliability logging (Phase 4).
//!
//! `tracing` to a **rotating file** in `paths::logs_dir()`. A **crash handler**
//! writes a report file on panic. Logs folder opened from Settings; errors show
//! a friendly dialog with Copy details + Open logs. No secrets/tokens logged.

use std::{backtrace::Backtrace, path::PathBuf};

use tracing_appender::non_blocking::WorkerGuard;

/// Keep the `WorkerGuard` alive for the process; dropping flushes.
pub struct LogGuard {
    _file_guard: WorkerGuard,
}

/// Initialize `tracing` to a daily-rotating file `nebula.YYYY-MM-DD.log`, keep 7.
pub fn init_logging() -> LogGuard {
    let logs = crate::paths::logs_dir();
    let _ = std::fs::create_dir_all(&logs);

    let appender = tracing_appender::rolling::RollingFileAppender::builder()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .max_log_files(7)
        .filename_prefix("nebula")
        .filename_suffix("log")
        .build(&logs)
        .unwrap_or_else(|_| {
            // fall back to a daily appender in logs dir
            tracing_appender::rolling::RollingFileAppender::new(
                tracing_appender::rolling::Rotation::DAILY,
                &logs,
                "nebula",
            )
        });

    let (non_blocking, file_guard) = tracing_appender::non_blocking(appender);
    let _ = tracing_subscriber::fmt()
        .with_writer(non_blocking)
        .with_ansi(false)
        .with_target(true)
        .with_max_level(tracing::Level::INFO)
        .try_init();

    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        "Nebula Launcher started"
    );
    LogGuard {
        _file_guard: file_guard,
    }
}

/// Install panic hook: write `crash-<unix>.txt` in logs folder + chain previous.
pub fn install_crash_handler() {
    let logs = crate::paths::logs_dir();
    let _ = std::fs::create_dir_all(&logs);
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let report = crash_report(info);
        let path = crash_report_path(&logs);
        let _ = std::fs::write(&path, &report);
        tracing::error!(report = %report, crash_file = %path.display(), "panic");
        eprintln!(
            "Nebula crashed. Crash report written to {}.",
            path.display()
        );
        previous(info);
    }));
}

fn crash_report_path(logs: &std::path::Path) -> PathBuf {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    logs.join(format!("crash-{ts}.txt"))
}

fn crash_report(info: &std::panic::PanicHookInfo<'_>) -> String {
    let message = if let Some(s) = info.payload().downcast_ref::<&str>() {
        (*s).to_owned()
    } else if let Some(s) = info.payload().downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_owned()
    };
    let location = info
        .location()
        .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
        .unwrap_or_else(|| "unknown location".to_owned());
    let backtrace = Backtrace::force_capture();
    format!(
        "Nebula Launcher crash report\nversion: {}\nos: {}-{}\nmessage: {}\nlocation: {}\n\nbacktrace:\n{}\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        message,
        location,
        backtrace
    )
}

/// Path to the current/last log file (for Open logs). Always the logs folder.
pub fn logs_dir() -> PathBuf {
    crate::paths::logs_dir()
}

/// Friendly error shown in a dialog with Copy details + Open logs.
#[derive(Clone, Debug, Default)]
pub struct FriendlyError {
    pub title: String,
    pub message: String,
    pub details: String,
    pub log_path: PathBuf,
    /// Optional link to a game log file.
    pub game_log: Option<PathBuf>,
}

impl FriendlyError {
    pub fn new(
        title: impl Into<String>,
        message: impl Into<String>,
        details: impl Into<String>,
    ) -> Self {
        let details = details.into();
        Self {
            title: title.into(),
            message: message.into(),
            details,
            log_path: crate::paths::logs_dir(),
            game_log: None,
        }
    }
}
