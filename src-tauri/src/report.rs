//! Error reports, sent only to the address the community config gives (none = nothing is sent).
//! Names, IDs and tokens of the player are replaced by "***" first.

use serde_json::{json, Map, Value};
use std::path::Path;

pub struct Report {
    pub kind: &'static str,
    pub message: String,
    pub log: Option<String>,
    pub crash: Option<String>,
    pub mc_version: Option<String>,
    pub account_type: Option<String>,
    pub exit_code: Option<i32>,
}

fn scrub(text: &str, secrets: &[String], home: &str) -> String {
    let mut out = text.to_string();
    for s in secrets.iter().filter(|s| s.len() >= 3) {
        out = out.replace(s.as_str(), "***");
    }
    if home.len() > 3 {
        out = out.replace(home, "~");
    }
    out
}

pub async fn send(client: &reqwest::Client, url: Option<&str>, r: Report, secrets: &[String]) {
    let Some(url) = url else { return };
    let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_default();
    let clean = |s: &str| scrub(s, secrets, &home);
    let mut body = Map::new();
    body.insert("kind".into(), json!(r.kind));
    body.insert("message".into(), json!(clean(&r.message)));
    body.insert("launcherVersion".into(), json!(env!("CARGO_PKG_VERSION")));
    body.insert("os".into(), json!(std::env::consts::OS));
    body.insert("arch".into(), json!(std::env::consts::ARCH));
    if let Some(v) = r.log { body.insert("log".into(), json!(clean(&v))); }
    if let Some(v) = r.crash { body.insert("crash".into(), json!(clean(&v))); }
    if let Some(v) = r.mc_version { body.insert("mcVersion".into(), json!(v)); }
    if let Some(v) = r.account_type { body.insert("accountType".into(), json!(v)); }
    if let Some(v) = r.exit_code { body.insert("exitCode".into(), json!(v.to_string())); }
    let _ = client.post(url).json(&Value::Object(body)).timeout(std::time::Duration::from_secs(10)).send().await;
}

/// The newest crash report or JVM error file written after `since`.
pub fn crash_files(game_dir: &Path, since: std::time::SystemTime) -> Option<String> {
    let mut found: Vec<(std::time::SystemTime, std::path::PathBuf)> = Vec::new();
    for dir in [game_dir.join("crash-reports"), game_dir.to_path_buf()] {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let interesting = name.starts_with("crash-") || (name.starts_with("hs_err_pid") && name.ends_with(".log"));
            let modified = e.metadata().and_then(|m| m.modified()).ok();
            if let (true, Some(m)) = (interesting, modified) {
                if m >= since {
                    found.push((m, e.path()));
                }
            }
        }
    }
    found.sort();
    let (_, path) = found.pop()?;
    let text = std::fs::read_to_string(&path).ok()?;
    Some(text.chars().take(8000).collect())
}
