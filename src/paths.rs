//! Cross-platform application directories.
//!
//! No hard-coded Linux paths and no reading `$HOME` by hand: every
//! application-owned location is derived from the `dirs` crate, which resolves
//! the correct per-OS standard directory (XDG on Linux, `%APPDATA%`/`%LOCALAPPDATA%`
//! on Windows, `~/Library` on macOS). Downloads are staged inside the target
//! directory or a cache folder we own; nothing assumes `/tmp` or `C:\`.

use std::path::PathBuf;

/// Window title (eframe `app_name`).
pub const APP_NAME: &str = "Nebula Launcher";

/// On-disk directory name appended under each OS standard folder.
pub const APP_DIR: &str = "nebulalauncher";

/// Application data directory (profile, `app.ron`, `minecraft`, `friends`, ...).
pub fn data_dir() -> PathBuf {
    base(dirs::data_dir()).join(APP_DIR)
}

/// Configuration directory (preferences, language, ...).
pub fn config_dir() -> PathBuf {
    base(dirs::config_dir()).join(APP_DIR)
}

/// Cache directory (download staging, temporary extraction, ...).
pub fn cache_dir() -> PathBuf {
    base(dirs::cache_dir()).join(APP_DIR)
}

/// Logs directory (rotating `tracing` files + crash reports; Phase 4).
pub fn logs_dir() -> PathBuf {
    data_dir().join("logs")
}

/// Download/extraction scratch directory owned by us (not a hard-coded `/tmp`).
pub fn temp_dir() -> PathBuf {
    cache_dir().join("tmp")
}

/// Managed Minecraft installation root.
pub fn minecraft_dir() -> PathBuf {
    data_dir().join("minecraft")
}

/// Friends (Iroh identity + chat) root.
pub fn friends_dir() -> PathBuf {
    data_dir().join("friends")
}

/// eframe persistence file (config, not user data).
pub fn app_state_file() -> PathBuf {
    config_dir().join("app.ron")
}

/// Single-instance lock file.
pub fn instance_lock_file() -> PathBuf {
    data_dir().join("nebula-launcher.lock")
}

fn base(dir: Option<PathBuf>) -> PathBuf {
    dir.filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| {
            // `dirs` could not resolve a home/config location. Stay inside a
            // process-local directory rather than inventing a home path.
            std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
        })
}

/// Classpath list separator: `;` on Windows, `:` elsewhere.
pub fn classpath_separator() -> char {
    if cfg!(target_os = "windows") {
        ';'
    } else {
        ':'
    }
}

/// Executable file name for a tool on this OS (`java` -> `java.exe` on Windows).
pub fn exe_name(name: &str) -> String {
    if cfg!(target_os = "windows") {
        if name.to_ascii_lowercase().ends_with(".exe") {
            name.to_owned()
        } else {
            format!("{name}.exe")
        }
    } else {
        name.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directories_are_absolute_or_local_and_named() {
        for dir in [
            data_dir(),
            config_dir(),
            cache_dir(),
            logs_dir(),
            temp_dir(),
            minecraft_dir(),
            friends_dir(),
        ] {
            assert!(!dir.as_os_str().is_empty(), "{}", dir.display());
        }
    }

    #[test]
    fn classpath_separator_matches_os() {
        if cfg!(target_os = "windows") {
            assert_eq!(classpath_separator(), ';');
        } else {
            assert_eq!(classpath_separator(), ':');
        }
    }

    #[test]
    fn exe_name_adds_windows_extension() {
        if cfg!(target_os = "windows") {
            assert_eq!(exe_name("java"), "java.exe");
            assert_eq!(exe_name("java.exe"), "java.exe");
        } else {
            assert_eq!(exe_name("java"), "java");
        }
    }
}
