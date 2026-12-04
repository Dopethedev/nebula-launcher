//! Startup smoke test (cross-platform integration test).
//!
//! Launches the real release/debug binary as a child process, waits 5 seconds,
//! and verifies the process did NOT emit "panicked" in stderr/stdout or in any
//! log file it wrote. It is NOT skipped with `--skip`.
//!
//! CI considerations:
//!  - No display required. If egui/eframe cannot open a window, the app exits
//!    normally (`main() -> eframe::Result` returns `Err`) or runs; either way,
//!    the test still distinguishes a **panic** from a normal "no display" exit.
//!  - The test does NOT require a GPU.
//!  - Uses an isolated temporary data directory (XDG + Windows env vars).
//!  - Uses `env!("CARGO_BIN_EXE_nebula-launcher")`; Cargo builds the binary
//!    automatically before running integration tests.
//!  - Passes if no `"panicked"` appears in captured stderr/stdout or in any
//!    `logs/` file under the temp data dir (including `crash-*.txt`).
//!  - On both Linux and Windows.

use std::{
    fs,
    io::Read,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const BIN: &str = env!("CARGO_BIN_EXE_nebula-launcher");
const WAIT: Duration = Duration::from_secs(5);

#[test]
fn release_binary_smoke_no_panic_headless() {
    // Isolated temp data directory; cleaned up on drop.
    let tmp = tempfile::tempdir().expect("create temp data dir");
    let root = tmp.path();

    let data_home = root.join("xdg-data");
    let config_home = root.join("xdg-config");
    let cache_home = root.join("xdg-cache");
    let appdata = root.join("appdata");
    let localappdata = root.join("localappdata");
    let home = root.join("home");
    for dir in [
        &data_home,
        &config_home,
        &cache_home,
        &appdata,
        &localappdata,
        &home,
    ] {
        fs::create_dir_all(dir).expect("create temp subdir");
    }

    let stdout_path = root.join("smoke-stdout.log");
    let stderr_path = root.join("smoke-stderr.log");
    let stdout_file = fs::File::create(&stdout_path).expect("create stdout log");
    let stderr_file = fs::File::create(&stderr_path).expect("create stderr log");

    let mut cmd = Command::new(BIN);
    cmd.stdout(Stdio::from(stdout_file))
        .stderr(Stdio::from(stderr_file))
        // Headless-friendly; no display required.
        .env("XDG_DATA_HOME", &data_home)
        .env("XDG_CONFIG_HOME", &config_home)
        .env("XDG_CACHE_HOME", &cache_home)
        .env("APPDATA", &appdata)
        .env("LOCALAPPDATA", &localappdata)
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        // Do not attempt to open a real browser/display; keep it quiet.
        .env("CI", "1")
        .env("NO_BROWSER", "1");

    let mut child = cmd.spawn().unwrap_or_else(|e| {
        panic!("failed to spawn `{BIN}` as a child process: {e}");
    });

    // Wait up to 5 seconds for the process to exit or be alive.
    let deadline = Instant::now() + WAIT;
    let mut exited = false;
    while Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(_)) => {
                exited = true;
                break;
            }
            Ok(None) => {
                // Still running; that's a good sign (no panic/crash during bootstrap).
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => {
                // Error checking process; continue polling.
            }
        }
    }

    // Kill the process if it is still running after the 5-second window.
    let still_running = !exited;
    if still_running {
        let _ = child.kill();
    }
    let _ = child.wait();

    // Give logs a moment to flush.
    std::thread::sleep(Duration::from_millis(200));

    // 1) Scan captured stderr / stdout for "panicked".
    let mut captured = String::new();
    if let Ok(s) = fs::read_to_string(&stdout_path) {
        captured.push_str(&s);
    }
    if let Ok(s) = fs::read_to_string(&stderr_path) {
        captured.push_str(&s);
    }

    // 2) Scan any log files the app wrote under the temp data dir for "panicked".
    let mut log_text = String::new();
    collect_logs(root, &mut log_text);
    // The app uses `dirs`; with our env vars it will put logs under one of these.
    for base in [&data_home, &appdata, &home] {
        collect_logs(base, &mut log_text);
    }

    let combined = format!("{captured}\n{log_text}");

    assert!(
        !contains_panic(&combined),
        "startup smoke test detected a panic!\n\
         `panicked` found in stderr/stdout or a log file.\n\
         --- captured output ---\n{captured}\n--- logs ---\n{log_text}"
    );

    // Explicitly do NOT require the process to still be alive. If it exited
    // because there's no display, that's a normal exit, not a panic. If it
    // stayed alive, that's also fine. The key assertion is: no panic.
    // (We only assert no `panicked`.)
    let _ = still_running;
}

/// Returns true if `haystack` contains a Rust panic marker.
fn contains_panic(haystack: &str) -> bool {
    // Real Rust panic output uses "panicked" (e.g. `thread 'main' panicked at ...`).
    // Also catch the crash handler's output; but require the word `panicked`.
    haystack.to_lowercase().contains("panicked")
}

/// Recursively collect text from `*.log`, `*.txt`, `latest.log`, `app.log`, etc.
fn collect_logs(dir: &Path, out: &mut String) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_logs(&path, out);
        } else if is_log_file(&path)
            && let Ok(text) = read_string_lossy(&path)
        {
            out.push_str("\n=== ");
            out.push_str(&path.display().to_string());
            out.push_str(" ===\n");
            out.push_str(&text);
        }
    }
}

fn is_log_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_lowercase();
    name.ends_with(".log")
        || name.ends_with(".txt")
        || name == "latest.log"
        || name.contains("crash")
}

fn read_string_lossy(path: &Path) -> std::io::Result<String> {
    let mut buf = Vec::new();
    fs::File::open(path)?.read_to_end(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}
