//! Friend invite codes. `nebula-friend1:` + base64url(postcard(FriendInvite)).
//! Distinct from world invites (`nebula1:`). No server; the code carries the
//! persistent Iroh `EndpointAddr`.

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use iroh::EndpointAddr;
use serde::{Deserialize, Serialize};

pub const FRIEND_CODE_PREFIX: &str = "nebula-friend1:";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FriendInvite {
    pub host: EndpointAddr,
    pub name: String,
}

impl FriendInvite {
    pub fn encode(&self) -> Result<String> {
        Ok(format!(
            "{FRIEND_CODE_PREFIX}{}",
            URL_SAFE_NO_PAD.encode(postcard::to_allocvec(self)?)
        ))
    }

    pub fn parse(code: &str) -> Result<Self> {
        let code = code.trim();
        // accept a raw EndpointId too (add friend by ID)
        if !code.starts_with(FRIEND_CODE_PREFIX) {
            let id = code
                .parse::<iroh::EndpointId>()
                .context("Paste a Nebula friend ID or friend invite code.")?;
            return Ok(Self {
                host: EndpointAddr::new(id),
                name: "Friend".to_owned(),
            });
        }
        let code = code.strip_prefix(FRIEND_CODE_PREFIX).unwrap_or(code);
        ensure!(code.len() <= 8192, "This invite code is too long.");
        let bytes = URL_SAFE_NO_PAD
            .decode(code)
            .context("This invite code is invalid.")?;
        let (invite, rest): (Self, &[u8]) =
            postcard::take_from_bytes(&bytes).context("This invite code is invalid.")?;
        ensure!(rest.is_empty(), "This invite code is invalid.");
        Ok(invite)
    }

    pub fn id_string(&self) -> String {
        self.host.id.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::SecretKey;

    #[test]
    fn invite_round_trip_and_raw_id() -> Result<()> {
        let id = SecretKey::generate().public();
        let invite = FriendInvite {
            host: EndpointAddr::new(id),
            name: "Alex".to_owned(),
        };
        let code = invite.encode()?;
        assert!(code.starts_with(FRIEND_CODE_PREFIX));
        let parsed = FriendInvite::parse(&code)?;
        assert_eq!(parsed.id_string(), id.to_string());
        assert_eq!(parsed.name, "Alex");

        // raw id form
        let raw = FriendInvite::parse(&id.to_string())?;
        assert_eq!(raw.id_string(), id.to_string());
        Ok(())
    }
}
