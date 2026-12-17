//! Accounts: Microsoft (official) and authlib-injector servers (for example Drasl).

use crate::download;
use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Account {
    /// An account on an authlib-injector server. `auth_url` is its API root.
    Injector { name: String, uuid: String, access_token: String, client_token: String, auth_url: String },
    Microsoft {
        name: String,
        uuid: String,
        refresh_token: String,
        #[serde(skip)]
        access_token: Option<String>,
        #[serde(default)]
        xuid: String,
    },
}

impl Account {
    pub fn name(&self) -> &str {
        match self {
            Account::Injector { name, .. } | Account::Microsoft { name, .. } => name,
        }
    }
    pub fn kind(&self) -> &'static str {
        match self {
            Account::Injector { .. } => "injector",
            Account::Microsoft { .. } => "microsoft",
        }
    }
    /// Values that must never appear in error reports.
    pub fn secrets(&self) -> Vec<String> {
        match self {
            Account::Injector { name, uuid, access_token, client_token, .. } => vec![name.clone(), uuid.clone(), access_token.clone(), client_token.clone()],
            Account::Microsoft { name, uuid, refresh_token, access_token, .. } => {
                let mut v = vec![name.clone(), uuid.clone(), refresh_token.clone()];
                v.extend(access_token.clone());
                v
            }
        }
    }
}

async fn post(client: &reqwest::Client, url: &str, body: &Value) -> Result<(u16, Value)> {
    let res = client.post(url).json(body).send().await?;
    let status = res.status().as_u16();
    let text = res.text().await.unwrap_or_default();
    Ok((status, serde_json::from_str(&text).unwrap_or(Value::Null)))
}

/* ---------- authlib-injector servers (Yggdrasil API) ---------- */

pub async fn injector_login(client: &reqwest::Client, auth_url: &str, username: &str, password: &str) -> Result<Account> {
    let client_token = uuid::Uuid::new_v4().simple().to_string();
    let (status, r) = post(client, &format!("{auth_url}/authserver/authenticate"), &json!({
        "agent": { "name": "Minecraft", "version": 1 },
        "username": username, "password": password, "clientToken": client_token, "requestUser": true,
    }))
    .await?;
    if status == 403 || status == 401 {
        bail!("err.wrongLogin");
    }
    if status != 200 || !r["selectedProfile"].is_object() {
        bail!("login failed: HTTP {status} {}", r["errorMessage"].as_str().unwrap_or_default());
    }
    Ok(Account::Injector {
        name: r["selectedProfile"]["name"].as_str().unwrap_or_default().into(),
        uuid: r["selectedProfile"]["id"].as_str().unwrap_or_default().into(),
        access_token: r["accessToken"].as_str().unwrap_or_default().into(),
        client_token: r["clientToken"].as_str().unwrap_or(&client_token).into(),
        auth_url: auth_url.into(),
    })
}

/// Checks the saved session and renews it if needed. Ok(None) = signed out by the server.
pub async fn injector_refresh(client: &reqwest::Client, acc: &Account) -> Result<Option<Account>> {
    let Account::Injector { access_token, client_token, auth_url, .. } = acc else { return Ok(Some(acc.clone())) };
    let tokens = json!({ "accessToken": access_token, "clientToken": client_token });
    let (status, _) = post(client, &format!("{auth_url}/authserver/validate"), &tokens).await?;
    if status == 204 || status == 200 {
        return Ok(Some(acc.clone()));
    }
    let (status, r) = post(client, &format!("{auth_url}/authserver/refresh"), &json!({
        "accessToken": access_token, "clientToken": client_token, "requestUser": true,
    }))
    .await?;
    if status != 200 {
        return Ok(None);
    }
    let mut fresh = acc.clone();
    if let Account::Injector { access_token, name, uuid, .. } = &mut fresh {
        *access_token = r["accessToken"].as_str().unwrap_or_default().into();
        if let Some(n) = r["selectedProfile"]["name"].as_str() {
            *name = n.into();
        }
        if let Some(id) = r["selectedProfile"]["id"].as_str() {
            *uuid = id.into();
        }
    }
    Ok(Some(fresh))
}

pub async fn injector_logout(client: &reqwest::Client, acc: &Account) {
    if let Account::Injector { access_token, client_token, auth_url, .. } = acc {
        let _ = post(client, &format!("{auth_url}/authserver/invalidate"), &json!({ "accessToken": access_token, "clientToken": client_token })).await;
    }
}

/// authlib-injector (https://github.com/yushijinhun/authlib-injector), pinned by SHA-256.
const INJECTOR_VERSION: &str = "1.2.8";
const INJECTOR_URL: &str = "https://authlib-injector.yushi.moe/artifact/56/authlib-injector-1.2.8.jar";
const INJECTOR_SHA256: &str = "9c7f4343e6c82034958ffb48c14a2cb0c85928be7283103ce17da00c6d5a7b10";

pub async fn ensure_injector(client: &reqwest::Client, dir: &Path) -> Result<PathBuf> {
    use sha2::{Digest, Sha256};
    let file = dir.join(format!("authlib-injector-{INJECTOR_VERSION}.jar"));
    if let Ok(data) = std::fs::read(&file) {
        if hex::encode(Sha256::digest(&data)) == INJECTOR_SHA256 {
            return Ok(file);
        }
    }
    let data = client.get(INJECTOR_URL).send().await?.error_for_status()?.bytes().await?;
    if hex::encode(Sha256::digest(&data)) != INJECTOR_SHA256 {
        bail!("authlib-injector: checksum mismatch");
    }
    download::write_atomic(&file, &data)?;
    Ok(file)
}

/* ---------- Microsoft ---------- */
// The public client of the official launcher, so no Azure app registration is needed.

pub const MS_CLIENT_ID: &str = "00000000402b5328";
pub const MS_REDIRECT: &str = "https://login.live.com/oauth20_desktop.srf";
const MS_SCOPE: &str = "service::user.auth.xboxlive.com::MBI_SSL";

pub fn ms_authorize_url() -> String {
    let mut u = url::Url::parse("https://login.live.com/oauth20_authorize.srf").unwrap();
    u.query_pairs_mut()
        .append_pair("client_id", MS_CLIENT_ID)
        .append_pair("response_type", "code")
        .append_pair("scope", MS_SCOPE)
        .append_pair("redirect_uri", MS_REDIRECT)
        .append_pair("prompt", "select_account");
    u.into()
}

async fn ms_token(client: &reqwest::Client, grant: (&str, &str)) -> Result<(String, String)> {
    let grant_type = if grant.0 == "code" { "authorization_code" } else { "refresh_token" };
    let r: Value = client
        .post("https://login.live.com/oauth20_token.srf")
        .form(&[("client_id", MS_CLIENT_ID), ("grant_type", grant_type), grant, ("redirect_uri", MS_REDIRECT), ("scope", MS_SCOPE)])
        .send()
        .await?
        .json()
        .await?;
    match (r["access_token"].as_str(), r["refresh_token"].as_str()) {
        (Some(a), Some(rt)) => Ok((a.into(), rt.into())),
        _ => bail!("err.msExpired"),
    }
}

/// Microsoft token -> Xbox Live -> XSTS -> Minecraft token -> profile.
async fn ms_finish(client: &reqwest::Client, ms_access: &str, refresh_token: String) -> Result<Account> {
    let (status, xbl) = post(client, "https://user.auth.xboxlive.com/user/authenticate", &json!({
        "Properties": { "AuthMethod": "RPS", "SiteName": "user.auth.xboxlive.com", "RpsTicket": ms_access },
        "RelyingParty": "http://auth.xboxlive.com", "TokenType": "JWT",
    }))
    .await?;
    if status != 200 {
        bail!("Xbox Live: HTTP {status}");
    }
    let uhs = xbl["DisplayClaims"]["xui"][0]["uhs"].as_str().unwrap_or_default().to_string();
    let (status, xsts) = post(client, "https://xsts.auth.xboxlive.com/xsts/authorize", &json!({
        "Properties": { "SandboxId": "RETAIL", "UserTokens": [xbl["Token"]] },
        "RelyingParty": "rp://api.minecraftservices.com/", "TokenType": "JWT",
    }))
    .await?;
    if status != 200 {
        match xsts["XErr"].as_u64() {
            Some(2148916233) => bail!("err.noXbox"),
            Some(2148916235) => bail!("err.xboxCountry"),
            Some(2148916236) | Some(2148916237) | Some(2148916238) => bail!("err.xboxChild"),
            _ => bail!("XSTS: HTTP {status}"),
        }
    }
    let xuid = xsts["DisplayClaims"]["xui"][0]["xid"].as_str().unwrap_or_default().to_string();
    let (status, mc) = post(client, "https://api.minecraftservices.com/authentication/login_with_xbox", &json!({
        "identityToken": format!("XBL3.0 x={uhs};{}", xsts["Token"].as_str().unwrap_or_default()),
    }))
    .await?;
    let access = mc["access_token"].as_str().ok_or_else(|| anyhow!("Minecraft login: HTTP {status}"))?.to_string();
    let res = client.get("https://api.minecraftservices.com/minecraft/profile").bearer_auth(&access).send().await?;
    if res.status().as_u16() == 404 {
        bail!("err.noMinecraft");
    }
    let profile: Value = res.error_for_status()?.json().await?;
    Ok(Account::Microsoft {
        name: profile["name"].as_str().unwrap_or_default().into(),
        uuid: profile["id"].as_str().unwrap_or_default().into(),
        refresh_token,
        access_token: Some(access),
        xuid,
    })
}

pub async fn ms_login_with_code(client: &reqwest::Client, code: &str) -> Result<Account> {
    let (access, refresh) = ms_token(client, ("code", code)).await?;
    ms_finish(client, &access, refresh).await
}

pub async fn ms_refresh(client: &reqwest::Client, acc: &Account) -> Result<Account> {
    let Account::Microsoft { refresh_token, .. } = acc else { return Ok(acc.clone()) };
    let (access, refresh) = ms_token(client, ("refresh_token", refresh_token)).await?;
    ms_finish(client, &access, refresh).await
}
