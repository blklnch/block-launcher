//! A "community" is a group of servers described by a small JSON file on its website:
//! its login server, its Minecraft servers, and where to send error reports.
//! The launcher gets it from a link: blocklauncher://open?config=<https url>[&code=<one-time code>]

use crate::auth::Account;
use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Server {
    pub name: String,
    pub address: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Auth {
    #[serde(rename = "type", default)]
    pub kind: String,
    pub url: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Community {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub auth: Option<Auth>,
    /// The community's website (accounts are made there).
    #[serde(default)]
    pub site: Option<String>,
    /// POST {code} -> login, for links that carry a one-time code.
    #[serde(default)]
    pub exchange: Option<String>,
    /// POST error reports here. No address = no reports.
    #[serde(default)]
    pub reports: Option<String>,
    #[serde(default)]
    pub servers: Vec<Server>,
    /// Minecraft version the servers run, preselected in the list.
    #[serde(default)]
    pub version: Option<String>,
}

/// Only https, so logins never travel in clear text. Plain http is accepted for
/// localhost when BLOCKLAUNCHER_DEV=1 (tests).
pub fn check_url(u: &str) -> Result<url::Url> {
    let url = url::Url::parse(u).map_err(|_| anyhow!("bad address: {u}"))?;
    let dev = std::env::var("BLOCKLAUNCHER_DEV").as_deref() == Ok("1");
    let local = matches!(url.host_str(), Some("localhost") | Some("127.0.0.1"));
    if url.scheme() != "https" && !(dev && local && url.scheme() == "http") {
        bail!("only https addresses are accepted: {u}");
    }
    Ok(url)
}

pub async fn fetch(client: &reqwest::Client, config_url: &str) -> Result<Community> {
    check_url(config_url)?;
    let res = client.get(config_url).send().await?.error_for_status()?;
    let c: Community = res.json().await?;
    if let Some(a) = &c.auth {
        check_url(&a.url)?;
    }
    for u in [&c.exchange, &c.reports, &c.site].into_iter().flatten() {
        check_url(u)?;
    }
    Ok(c)
}

pub struct Link {
    pub config: String,
    pub code: Option<String>,
}

pub fn parse_link(link: &str) -> Result<Link> {
    let url = url::Url::parse(link)?;
    if url.scheme() != "blocklauncher" {
        bail!("not a launcher link");
    }
    let get = |k: &str| url.query_pairs().find(|(key, _)| key == k).map(|(_, v)| v.into_owned());
    Ok(Link { config: get("config").ok_or_else(|| anyhow!("the link has no config"))?, code: get("code") })
}

/// Swaps the one-time code from the website for a login.
pub async fn exchange(client: &reqwest::Client, c: &Community, code: &str) -> Result<Account> {
    let (Some(url), Some(auth)) = (&c.exchange, &c.auth) else { bail!("this community has no login") };
    let res = client.post(url).json(&serde_json::json!({ "code": code })).send().await?;
    if !res.status().is_success() {
        bail!("err.codeExpired");
    }
    let r: serde_json::Value = res.json().await?;
    let s = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_string();
    let acc = Account::Injector {
        name: s(&r["profile"]["name"]),
        uuid: s(&r["profile"]["id"]),
        access_token: s(&r["accessToken"]),
        client_token: s(&r["clientToken"]),
        auth_url: auth.url.clone(),
    };
    if acc.name().is_empty() {
        bail!("err.codeExpired");
    }
    Ok(acc)
}
