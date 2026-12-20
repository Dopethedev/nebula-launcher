//! Persistent Iroh identity. No server, no accounts: a launcher's friend
//! identity is a stable `iroh::SecretKey` stored locally; the public
//! `EndpointId` is what friends add.

use std::fs;

use anyhow::{Context, Result};
use base64::{Engine, engine::general_purpose::STANDARD};
#[cfg(test)]
use iroh::EndpointId;
use iroh::SecretKey;

pub struct Identity {
    secret_key: SecretKey,
}

impl Identity {
    /// Load `<dir>/identity.key`, or generate + persist one.
    pub fn load_or_create(directory: &std::path::Path) -> Result<Self> {
        let path = directory.join("identity.key");
        if let Some(secret_key) = read_key(&path) {
            return Ok(Self { secret_key });
        }
        let secret_key = SecretKey::generate();
        fs::create_dir_all(directory)
            .with_context(|| format!("Could not create {}.", directory.display()))?;
        let encoded = STANDARD.encode(secret_key.to_bytes());
        // Atomic write via NamedTempFile (created mode 0600 on Unix, safe against races/symlinks).
        let mut temporary = tempfile::NamedTempFile::new_in(directory)
            .context("Could not save Nebula identity.")?;
        std::io::Write::write_all(&mut temporary, encoded.as_bytes())
            .context("Could not save Nebula identity.")?;
        std::io::Write::flush(&mut temporary).context("Could not save Nebula identity.")?;
        restrict_key_permissions(temporary.path());
        // Windows `rename` cannot replace an existing file; remove stale/invalid key first.
        #[cfg(windows)]
        {
            let _ = fs::remove_file(&path);
        }
        temporary
            .persist(&path)
            .context("Could not save Nebula identity.")?;
        restrict_key_permissions(&path);
        Ok(Self { secret_key })
    }

    /// Clone of the secret key for building a persistent Iroh `Endpoint`.
    pub fn secret_key(&self) -> SecretKey {
        self.secret_key.clone()
    }

    /// Public identity shown to friends.
    #[cfg(test)]
    pub fn id(&self) -> EndpointId {
        self.secret_key.public()
    }

    /// String form of the public id (for adding a friend).
    #[cfg(test)]
    pub fn id_string(&self) -> String {
        self.id().to_string()
    }
}

/// Keep the identity key readable only by the current user.
///
/// Unix: chmod `0600`. Windows has no Unix mode bits; NTFS ACLs already scope
/// the file to its owner, so we simply clear the read-only attribute (the
/// Windows equivalent of making it writable-by-owner-only fallback). Behind
/// `#[cfg]`, no-op nowhere.
fn restrict_key_permissions(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    #[cfg(windows)]
    #[allow(clippy::permissions_set_readonly_false)]
    {
        // `set_readonly(false)` is the Windows way to clear the read-only
        // attribute; NTFS ACLs already scope the key file to its owner, and
        // this block is only compiled on Windows. Clippy's lint targets Unix
        // world-writable modes, which cannot occur here.
        if let Ok(metadata) = fs::metadata(path) {
            let mut permissions = metadata.permissions();
            permissions.set_readonly(false);
            let _ = fs::set_permissions(path, permissions);
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
    }
}

fn read_key(path: &std::path::Path) -> Option<SecretKey> {
    let encoded = fs::read_to_string(path).ok()?;
    let bytes = STANDARD.decode(encoded.trim()).ok()?;
    let array: [u8; 32] = bytes.try_into().ok()?;
    Some(SecretKey::from_bytes(&array))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_is_persistent_and_public_id_is_stable() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let first = Identity::load_or_create(directory.path())?;
        let id = first.id();
        let second = Identity::load_or_create(directory.path())?;
        assert_eq!(id, second.id());
        assert!(!first.id_string().is_empty());
        Ok(())
    }
}
