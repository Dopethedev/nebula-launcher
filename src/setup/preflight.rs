//! Preflight checks before big downloads: internet reachability + disk space,
//! with clear, retryable error messages. Cross-platform.

use std::path::Path;

use anyhow::{Result, bail};

/// Free space we require before a Minecraft/Fabric/Java download (~1 GiB headroom).
pub const MIN_FREE_BYTES: u64 = 1_073_741_824;

/// Mojang official host used for a lightweight reachability probe.
pub const MOJANG_PROBE: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";

/// Free space in bytes on the volume containing `dir`.
pub fn available_space(dir: &Path) -> Result<u64> {
    std::fs::create_dir_all(dir)?;
    let path = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    Ok(fs4::available_space(&path)?)
}

/// Clear error if not enough free disk space. `needed` in bytes.
pub fn check_disk_space(dir: &Path, needed: u64) -> Result<()> {
    let available = available_space(dir)?;
    if available < needed {
        bail!(
            "Not enough disk space.\nNeed ~{} free in {}, have {}.\nFree up space, then Retry.",
            human(needed),
            dir.display(),
            human(available)
        );
    }
    Ok(())
}

/// Clear error if Mojang can't be reached. `timeout` seconds.
pub async fn check_internet(client: &reqwest::Client, url: &str, timeout_secs: u64) -> Result<()> {
    let resp = tokio::time::timeout(
        std::time::Duration::from_secs(timeout_secs),
        client.get(url).send(),
    )
    .await;
    match resp {
        Ok(Ok(r)) if r.status().is_success() || r.status().is_redirection() => Ok(()),
        Ok(Ok(r)) => bail!(
            "No internet access (server returned {}).\nCheck your connection, then Retry.",
            r.status()
        ),
        Ok(Err(e)) => bail!("No internet access.\n{e}\nCheck your connection, then Retry."),
        Err(_) => bail!(
            "No internet access (timed out after {timeout_secs}s).\nCheck your connection, then Retry."
        ),
    }
}

pub fn human(bytes: u64) -> String {
    const GB: u64 = 1_073_741_824;
    const MB: u64 = 1_048_576;
    if bytes >= GB {
        format!("{:.1} GB", bytes as f64 / GB as f64)
    } else if bytes >= MB {
        format!("{:.0} MB", bytes as f64 / MB as f64)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_space_check_reports_clearly() {
        let dir = tempfile::tempdir().unwrap();
        // tiny requirement always satisfiable on a real tempdir
        check_disk_space(dir.path(), 1).unwrap();
        // absurd requirement fails with clear message
        let err = check_disk_space(dir.path(), u64::MAX).unwrap_err();
        let msg = format!("{err:#}");
        assert!(msg.contains("Not enough disk space"), "{msg}");
        assert!(msg.contains("Retry"), "{msg}");
    }

    #[test]
    fn human_readable_sizes() {
        assert!(human(1_073_741_824).contains("GB"));
        assert!(human(1_048_576).contains("MB"));
        assert!(human(5).contains('B'));
    }
}
