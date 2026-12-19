//! Microsoft account sign-in (official Microsoft → Xbox Live → XSTS → Minecraft
//! auth flow) for online servers, while keeping the existing **offline profile**.
//!
//! Secrets are stored ONLY in the OS keychain via the `keyring` crate
//! (Windows Credential Manager, macOS Keychain, Secret Service on Linux).
//! Tokens are never written to plaintext config/logs. `Profile` only persists
//! the public username/UUID. If the keychain is unavailable, sign-in fails;
//! we never fall back to a plaintext file.
//!
//! NOTE: a real, Microsoft-approved Azure app registration is required for the
//! official flow. Set `NEBULA_MS_CLIENT_ID` (or build with `MS_CLIENT_ID`);
//! no secret is embedded. See RELEASE_PROGRESS.md. Until a registered client
//! id + owned Minecraft license are available, online sign-in cannot complete;
//! offline + Prism modes are unaffected.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

const KEYCHAIN_SERVICE: &str = "Nebula Launcher";
const KEYCHAIN_ACCOUNT: &str = "microsoft";

const MS_DEVICE_CODE_URL: &str =
    "https://login.microsoftonline.com/consumers/oauth2/v2.0/devicecode";
const MS_TOKEN_URL: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/token";
const MS_SCOPE: &str = "XboxLive.signin offline_access";
const XBL_AUTH_URL: &str = "https://user.auth.xboxlive.com/user/authenticate";
const XSTS_AUTH_URL: &str = "https://xsts.auth.xboxlive.com/xsts/authorize";
const MC_LOGIN_URL: &str = "https://api.minecraftservices.com/authentication/login_with_xbox";
const MC_PROFILE_URL: &str = "https://api.minecraftservices.com/minecraft/profile";
const MC_ENTITLEMENTS_URL: &str = "https://api.minecraftservices.com/entitlements/mcstore";

/// Public Microsoft app (Azure) client id. No secret is embedded.
pub fn client_id() -> Result<String> {
    std::env::var("NEBULA_MS_CLIENT_ID")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| option_env!("MS_CLIENT_ID").map(str::to_owned))
        .filter(|s| !s.trim().is_empty())
        .context(
            "Microsoft sign-in needs a registered Azure app id. \
             Set NEBULA_MS_CLIENT_ID. See WINDOWS.md/README. Offline mode works without it.",
        )
}

/// Public account info persisted (NOT secret).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct MicrosoftAccount {
    pub username: String,
    pub uuid: String,
}

/// Device-code prompt returned to the UI.
#[derive(Clone, Debug)]
pub struct DeviceCode {
    pub user_code: String,
    pub device_code: String,
    pub verification_uri: String,
    pub interval_secs: u64,
    pub expires_in_secs: u64,
    pub message: String,
}

#[derive(Serialize, Deserialize, Default)]
struct StoredTokens {
    refresh_token: Option<String>,
    minecraft_access_token: Option<String>,
    minecraft_expires_at_unix: Option<u64>,
    username: Option<String>,
    uuid: Option<String>,
}

fn keychain() -> Result<keyring::Entry> {
    keyring::Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT).context("OS keychain unavailable.")
}

fn load_tokens() -> StoredTokens {
    keychain()
        .and_then(|e| e.get_password().context("no keychain entry"))
        .ok()
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

fn save_tokens(tokens: &StoredTokens) -> Result<()> {
    let json = serde_json::to_string(tokens)?;
    keychain()?
        .set_password(&json)
        .context("Could not save token to OS keychain.")?;
    Ok(())
}

/// Forget keychain tokens (sign out). Public profile fields are cleared by caller.
pub fn logout() -> Result<()> {
    if let Ok(entry) = keychain() {
        let _ = entry.delete_credential();
    }
    Ok(())
}

/// Synchronously read a cached Minecraft access token from the keychain.
/// Never returns plaintext-stored fallback. Err if none/signed out.
pub fn minecraft_token() -> Result<String> {
    let tokens = load_tokens();
    let token = tokens
        .minecraft_access_token
        .context("Not signed in to Microsoft.")?;
    if let Some(exp) = tokens.minecraft_expires_at_unix {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if now + 60 >= exp {
            // caller should refresh; we don't use an expired token
            bail!("Minecraft token expired; refresh required.");
        }
    }
    Ok(token)
}

/// Start official device-code flow.
pub async fn begin_device(client: &reqwest::Client) -> Result<DeviceCode> {
    let cid = client_id()?;
    #[derive(Deserialize)]
    struct DeviceResp {
        user_code: String,
        device_code: String,
        verification_uri: String,
        #[serde(default = "one")]
        interval: u64,
        #[serde(default = "default_expiry")]
        expires_in: u64,
        #[serde(default)]
        message: String,
    }
    fn one() -> u64 {
        1
    }
    fn default_expiry() -> u64 {
        900
    }
    let resp: DeviceResp = client
        .post(MS_DEVICE_CODE_URL)
        .form(&[("client_id", cid.as_str()), ("scope", MS_SCOPE)])
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(DeviceCode {
        user_code: resp.user_code,
        device_code: resp.device_code,
        verification_uri: resp.verification_uri,
        interval_secs: resp.interval.max(1),
        expires_in_secs: resp.expires_in.max(60),
        message: resp.message,
    })
}

/// Poll for token, then run Xbox Live → XSTS → Minecraft. Stores tokens in keychain.
pub async fn complete_device(
    client: &reqwest::Client,
    device: &DeviceCode,
) -> Result<MicrosoftAccount> {
    let cid = client_id()?;
    #[derive(Deserialize)]
    struct TokenResp {
        access_token: Option<String>,
        refresh_token: Option<String>,
        #[serde(default)]
        error: Option<String>,
    }
    let deadline =
        std::time::Instant::now() + std::time::Duration::from_secs(device.expires_in_secs.max(60));
    let access_token;
    let refresh_token;
    loop {
        if std::time::Instant::now() >= deadline {
            bail!("Microsoft sign-in code expired. Try signing in again.");
        }
        let resp: TokenResp = client
            .post(MS_TOKEN_URL)
            .form(&[
                ("client_id", cid.as_str()),
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("device_code", device.device_code.as_str()),
            ])
            .send()
            .await?
            .json()
            .await?;
        if let Some(token) = resp.access_token {
            access_token = token;
            refresh_token = resp.refresh_token;
            break;
        }
        match resp.error.as_deref() {
            Some("authorization_pending") => {
                tokio::time::sleep(std::time::Duration::from_secs(device.interval_secs)).await;
            }
            Some("slow_down") => {
                tokio::time::sleep(std::time::Duration::from_secs(device.interval_secs + 5)).await;
            }
            Some(other) => bail!("Microsoft sign-in failed: {other}"),
            None => bail!("Microsoft sign-in failed."),
        }
    }
    finish_microsoft(client, access_token, refresh_token).await
}

/// Refresh using stored keychain refresh token, then re-auth Minecraft.
pub async fn refresh(client: &reqwest::Client) -> Result<MicrosoftAccount> {
    let cid = client_id()?;
    let tokens = load_tokens();
    let refresh = tokens
        .refresh_token
        .context("No Microsoft refresh token; sign in again.")?;
    #[derive(Deserialize)]
    struct TokenResp {
        access_token: String,
        refresh_token: Option<String>,
    }
    let resp: TokenResp = client
        .post(MS_TOKEN_URL)
        .form(&[
            ("client_id", cid.as_str()),
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh.as_str()),
            ("scope", MS_SCOPE),
        ])
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    finish_microsoft(
        client,
        resp.access_token,
        resp.refresh_token.or(Some(refresh)),
    )
    .await
}

async fn finish_microsoft(
    client: &reqwest::Client,
    ms_access_token: String,
    refresh_token: Option<String>,
) -> Result<MicrosoftAccount> {
    let xbl_token = xbox_live(client, &ms_access_token).await?;
    let (xsts_token, userhash) = xsts(client, &xbl_token).await?;
    let mc = minecraft_login(client, &userhash, &xsts_token).await?;
    let profile = minecraft_profile(client, &mc.access_token).await?;
    check_ownership(client, &mc.access_token).await?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    save_tokens(&StoredTokens {
        refresh_token,
        minecraft_access_token: Some(mc.access_token),
        minecraft_expires_at_unix: Some(now + mc.expires_in_secs),
        username: Some(profile.username.clone()),
        uuid: Some(profile.uuid.clone()),
    })?;
    Ok(profile)
}

struct MinecraftLogin {
    access_token: String,
    expires_in_secs: u64,
}

async fn xbox_live(client: &reqwest::Client, ms_access_token: &str) -> Result<String> {
    #[derive(Deserialize)]
    struct XblResp {
        #[serde(rename = "Token")]
        token: String,
    }
    let body = serde_json::json!({
        "Properties": { "AuthMethod": "RPS", "SiteName": "user.auth.xboxlive.com", "RpsTicket": format!("d={ms_access_token}") },
        "RelyingParty": "http://auth.xboxlive.com",
        "TokenType": "JWT"
    });
    let resp: XblResp = client
        .post(XBL_AUTH_URL)
        .json(&body)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(resp.token)
}

async fn xsts(client: &reqwest::Client, xbl_token: &str) -> Result<(String, String)> {
    #[derive(Deserialize)]
    struct XstsResp {
        #[serde(rename = "Token")]
        token: String,
        #[serde(rename = "DisplayClaims")]
        display_claims: DisplayClaims,
    }
    #[derive(Deserialize)]
    struct DisplayClaims {
        xui: Vec<Xui>,
    }
    #[derive(Deserialize)]
    struct Xui {
        uhs: String,
    }
    let body = serde_json::json!({
        "Properties": { "SandboxId": "RETAIL", "UserTokens": [xbl_token] },
        "RelyingParty": "rp://api.minecraftservices.com/",
        "TokenType": "JWT"
    });
    let resp: XstsResp = client
        .post(XSTS_AUTH_URL)
        .json(&body)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let uhs = resp
        .display_claims
        .xui
        .first()
        .context("Xbox returned no user hash.")?
        .uhs
        .clone();
    Ok((resp.token, uhs))
}

async fn minecraft_login(
    client: &reqwest::Client,
    userhash: &str,
    xsts_token: &str,
) -> Result<MinecraftLogin> {
    #[derive(Deserialize)]
    struct McResp {
        access_token: String,
        #[serde(default = "default_exp")]
        expires_in: u64,
    }
    fn default_exp() -> u64 {
        86_400
    }
    let body = serde_json::json!({ "identityToken": format!("XBL3.0 x={userhash};{xsts_token}") });
    let resp: McResp = client
        .post(MC_LOGIN_URL)
        .json(&body)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(MinecraftLogin {
        access_token: resp.access_token,
        expires_in_secs: resp.expires_in,
    })
}

async fn minecraft_profile(client: &reqwest::Client, mc_token: &str) -> Result<MicrosoftAccount> {
    #[derive(Deserialize)]
    struct Profile {
        name: String,
        id: String,
    }
    let resp: Profile = client
        .get(MC_PROFILE_URL)
        .bearer_auth(mc_token)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(MicrosoftAccount {
        username: resp.name,
        uuid: resp.id,
    })
}

async fn check_ownership(client: &reqwest::Client, mc_token: &str) -> Result<()> {
    #[derive(Deserialize)]
    struct Entitlements {
        items: Vec<serde_json::Value>,
    }
    let resp: Entitlements = client
        .get(MC_ENTITLEMENTS_URL)
        .bearer_auth(mc_token)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    if resp.items.is_empty() {
        bail!("This Microsoft account does not own Minecraft: Java Edition.");
    }
    Ok(())
}
