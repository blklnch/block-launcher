//! Downloads the Java runtime that Mojang publishes for each Minecraft version,
//! so players never install Java themselves.

use crate::download::{self, Item};
use anyhow::{anyhow, Result};
use std::path::{Path, PathBuf};

const RUNTIME_INDEX: &str =
    "https://launchermeta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json";

fn platform_keys() -> Vec<&'static str> {
    if cfg!(windows) {
        if cfg!(target_arch = "aarch64") { vec!["windows-arm64", "windows-x64"] } else { vec!["windows-x64"] }
    } else if cfg!(target_os = "macos") {
        // Old Java versions exist only for Intel Macs; Apple Silicon runs them through Rosetta.
        if cfg!(target_arch = "aarch64") { vec!["mac-os-arm64", "mac-os"] } else { vec!["mac-os"] }
    } else {
        vec!["linux"]
    }
}

pub fn java_executable(dir: &Path) -> PathBuf {
    if cfg!(windows) {
        dir.join("bin").join("javaw.exe")
    } else if cfg!(target_os = "macos") {
        dir.join("jre.bundle/Contents/Home/bin/java")
    } else {
        dir.join("bin/java")
    }
}

/// Makes sure the Java `component` (e.g. "java-runtime-delta") is installed under
/// `runtimes`, and returns the path of the java executable.
pub async fn ensure(client: &reqwest::Client, component: &str, runtimes: &Path, progress: &(dyn Fn(usize, usize) + Sync)) -> Result<PathBuf> {
    let dir = runtimes.join(component);
    let exe = java_executable(&dir);
    let marker = dir.join(".complete");
    if marker.exists() && exe.exists() {
        return Ok(exe);
    }

    let index = download::get_json(client, RUNTIME_INDEX).await?;
    let entry = platform_keys()
        .into_iter()
        .find_map(|k| index[k][component].get(0).cloned())
        .ok_or_else(|| anyhow!("Java {component} is not available for this system"))?;
    let manifest = download::get_json(client, entry["manifest"]["url"].as_str().unwrap_or_default()).await?;
    let files = manifest["files"].as_object().ok_or_else(|| anyhow!("bad Java manifest"))?;

    let mut items = Vec::new();
    let mut executables = Vec::new();
    for (rel, f) in files {
        let target = dir.join(rel);
        match f["type"].as_str() {
            Some("directory") => std::fs::create_dir_all(&target)?,
            Some("file") => {
                let raw = &f["downloads"]["raw"];
                items.push(Item {
                    url: raw["url"].as_str().unwrap_or_default().to_string(),
                    path: target.clone(),
                    sha1: raw["sha1"].as_str().map(String::from),
                    size: raw["size"].as_u64(),
                });
                if f["executable"].as_bool() == Some(true) {
                    executables.push(target);
                }
            }
            _ => {}
        }
    }
    download::fetch_all(client, items, progress).await?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for f in &executables {
            std::fs::set_permissions(f, std::fs::Permissions::from_mode(0o755))?;
        }
        for (rel, f) in files {
            if f["type"].as_str() == Some("link") {
                let link = dir.join(rel);
                let _ = std::fs::remove_file(&link);
                if let Some(parent) = link.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::os::unix::fs::symlink(f["target"].as_str().unwrap_or_default(), &link)?;
            }
        }
    }
    #[cfg(not(unix))]
    let _ = executables;

    std::fs::write(&marker, entry["version"]["name"].as_str().unwrap_or("?"))?;
    Ok(exe)
}
