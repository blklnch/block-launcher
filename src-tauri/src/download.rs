//! Parallel downloads with checksum checks and retries.

use anyhow::{anyhow, bail, Context, Result};
use futures::{stream, StreamExt};
use sha1::{Digest, Sha1};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

pub const PARALLEL: usize = 16;

pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(concat!("BlockLauncher/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(std::time::Duration::from_secs(15))
        .timeout(std::time::Duration::from_secs(300))
        .build()
        .expect("http client")
}

#[derive(Clone, Debug)]
pub struct Item {
    pub url: String,
    pub path: PathBuf,
    pub sha1: Option<String>,
    pub size: Option<u64>,
}

pub fn sha1_hex(data: &[u8]) -> String {
    hex::encode(Sha1::digest(data))
}

/// A file is taken as already downloaded when its size matches (or, without a known
/// size, when its SHA-1 matches). Hashing every asset at each start would be slow.
fn present(item: &Item) -> bool {
    let Ok(meta) = std::fs::metadata(&item.path) else { return false };
    match (item.size, &item.sha1) {
        (Some(size), _) => meta.len() == size,
        (None, Some(sha)) => std::fs::read(&item.path).map(|d| &sha1_hex(&d) == sha).unwrap_or(false),
        (None, None) => true,
    }
}

async fn fetch_one(client: &reqwest::Client, item: &Item) -> Result<()> {
    let mut last = None;
    for attempt in 0..3 {
        if attempt > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(800 * attempt)).await;
        }
        match try_fetch(client, item).await {
            Ok(()) => return Ok(()),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap())
}

async fn try_fetch(client: &reqwest::Client, item: &Item) -> Result<()> {
    let res = client.get(&item.url).send().await?;
    if !res.status().is_success() {
        bail!("HTTP {} for {}", res.status(), item.url);
    }
    let data = res.bytes().await?;
    if let Some(sha) = &item.sha1 {
        if &sha1_hex(&data) != sha {
            bail!("checksum mismatch for {}", item.url);
        }
    }
    write_atomic(&item.path, &data)
}

pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    }
    let tmp = path.with_extension(format!("part{}", std::process::id()));
    std::fs::write(&tmp, data).with_context(|| format!("write {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("rename {}", path.display()))?;
    Ok(())
}

/// Downloads every missing item. `progress(done, total)` is called as files finish.
pub async fn fetch_all(client: &reqwest::Client, items: Vec<Item>, progress: &(dyn Fn(usize, usize) + Sync)) -> Result<()> {
    let missing: Vec<Item> = items.into_iter().filter(|i| !present(i)).collect();
    let total = missing.len();
    if total == 0 {
        return Ok(());
    }
    let done = AtomicUsize::new(0);
    progress(0, total);
    let done = &done;
    let futures: Vec<_> = missing
        .into_iter()
        .map(|item| {
            let client = client.clone();
            async move {
                let r = fetch_one(&client, &item).await;
                progress(done.fetch_add(1, Ordering::Relaxed) + 1, total);
                r
            }
        })
        .collect();
    let results: Vec<Result<()>> = stream::iter(futures).buffer_unordered(PARALLEL).collect().await;
    let errors: Vec<_> = results.into_iter().filter_map(|r| r.err()).collect();
    if let Some(e) = errors.into_iter().next() {
        return Err(anyhow!("download failed: {e:#}"));
    }
    Ok(())
}

pub async fn get_json(client: &reqwest::Client, url: &str) -> Result<serde_json::Value> {
    let res = client.get(url).send().await.with_context(|| format!("GET {url}"))?;
    if !res.status().is_success() {
        bail!("HTTP {} for {url}", res.status());
    }
    Ok(res.json().await?)
}
