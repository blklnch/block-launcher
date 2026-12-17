//! Installs a vanilla Minecraft version (client, libraries, natives, assets, Java)
//! and builds the command line that starts it. Follows Mojang's version JSON format.

use crate::download::{self, Item};
use crate::java;
use anyhow::{anyhow, Context, Result};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const VERSION_MANIFEST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const RESOURCES: &str = "https://resources.download.minecraft.net";

/// Where things go. `game` is the .minecraft-like folder (saves, options, servers.dat).
#[derive(Clone, Debug)]
pub struct Dirs {
    pub game: PathBuf,
    pub runtimes: PathBuf,
}

/// Who plays.
#[derive(Clone, Debug)]
pub struct Player {
    pub name: String,
    pub uuid: String,
    pub access_token: String,
    pub xuid: String,
    pub user_type: String, // "msa" or "mojang"
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub java: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
}

/// Progress for the window: which step (a text key) and how far.
#[derive(Clone, Serialize)]
pub struct Status {
    pub key: &'static str,
    pub progress: Option<f64>,
}

pub type Progress<'a> = &'a (dyn Fn(Status) + Sync);

fn os_name() -> &'static str {
    if cfg!(windows) { "windows" } else if cfg!(target_os = "macos") { "osx" } else { "linux" }
}

fn os_matches(os: &Value) -> bool {
    if let Some(name) = os["name"].as_str() {
        if name != os_name() {
            return false;
        }
    }
    if let Some(arch) = os["arch"].as_str() {
        // "x86" means a 32-bit system; we only build 64-bit.
        if arch == "x86" {
            return false;
        }
    }
    true
}

/// Mojang rules: the last matching rule wins. Rules about optional features
/// (demo, custom resolution, quick play...) never match: we use none of them.
pub fn allowed(rules: &Value) -> bool {
    let Some(rules) = rules.as_array() else { return true };
    let mut allow = false;
    for r in rules {
        if r.get("features").is_some() {
            continue;
        }
        if let Some(os) = r.get("os") {
            if !os_matches(os) {
                continue;
            }
        }
        allow = r["action"].as_str() == Some("allow");
    }
    allow
}

fn str_of(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

pub async fn version_list(client: &reqwest::Client) -> Result<(String, Vec<String>)> {
    let m = download::get_json(client, VERSION_MANIFEST).await?;
    let latest = str_of(&m["latest"]["release"]);
    let list = m["versions"]
        .as_array()
        .map(|a| a.iter().filter(|v| v["type"] == "release").map(|v| str_of(&v["id"])).collect())
        .unwrap_or_default();
    Ok((latest, list))
}

async fn version_json(client: &reqwest::Client, dirs: &Dirs, id: &str) -> Result<Value> {
    let path = dirs.game.join("versions").join(id).join(format!("{id}.json"));
    match download::get_json(client, VERSION_MANIFEST).await {
        Ok(m) => {
            let entry = m["versions"]
                .as_array()
                .and_then(|a| a.iter().find(|v| v["id"] == id))
                .ok_or_else(|| anyhow!("err.unknownVersion"))?;
            let item = Item { url: str_of(&entry["url"]), path: path.clone(), sha1: entry["sha1"].as_str().map(String::from), size: None };
            download::fetch_all(client, vec![item], &|_, _| {}).await?;
        }
        // Offline: a version played before still starts.
        Err(e) if path.exists() => eprintln!("version manifest: {e:#}"),
        Err(e) => return Err(e),
    }
    Ok(serde_json::from_slice(&std::fs::read(&path)?)?)
}

/// Downloads everything the version needs and returns how to start it.
pub async fn prepare(client: &reqwest::Client, dirs: &Dirs, id: &str, player: &Player, extra_jvm: &[String], memory_mb: u64, progress: Progress<'_>) -> Result<Plan> {
    progress(Status { key: "st.version", progress: None });
    let v = version_json(client, dirs, id).await?;
    let game = &dirs.game;
    let libraries = game.join("libraries");
    let natives = game.join("versions").join(id).join("natives");
    let mut items = Vec::new();

    // Client jar
    let client_jar = game.join("versions").join(id).join(format!("{id}.jar"));
    let cd = &v["downloads"]["client"];
    items.push(Item { url: str_of(&cd["url"]), path: client_jar.clone(), sha1: cd["sha1"].as_str().map(String::from), size: cd["size"].as_u64() });

    // Libraries: jars on the classpath, plus old-style native jars to unpack.
    let mut classpath = Vec::new();
    let mut native_jars = Vec::new();
    for lib in v["libraries"].as_array().into_iter().flatten() {
        if !allowed(&lib["rules"]) {
            continue;
        }
        let art = &lib["downloads"]["artifact"];
        if art.is_object() {
            let path = libraries.join(str_of(&art["path"]));
            items.push(Item { url: str_of(&art["url"]), path: path.clone(), sha1: art["sha1"].as_str().map(String::from), size: art["size"].as_u64() });
            if !classpath.contains(&path) {
                classpath.push(path);
            }
        }
        if let Some(key) = lib["natives"][os_name()].as_str() {
            let key = key.replace("${arch}", "64");
            let nat = &lib["downloads"]["classifiers"][&key];
            if nat.is_object() {
                let path = libraries.join(str_of(&nat["path"]));
                items.push(Item { url: str_of(&nat["url"]), path: path.clone(), sha1: nat["sha1"].as_str().map(String::from), size: nat["size"].as_u64() });
                let exclude: Vec<String> = lib["extract"]["exclude"].as_array().into_iter().flatten().map(str_of).collect();
                native_jars.push((path, exclude));
            }
        }
    }
    classpath.push(client_jar);

    // Log configuration
    let mut log_arg = None;
    let lc = &v["logging"]["client"];
    if lc.is_object() {
        let file = &lc["file"];
        let path = game.join("assets/log_configs").join(str_of(&file["id"]));
        items.push(Item { url: str_of(&file["url"]), path: path.clone(), sha1: file["sha1"].as_str().map(String::from), size: file["size"].as_u64() });
        log_arg = Some(str_of(&lc["argument"]).replace("${path}", &path.to_string_lossy()));
    }

    // Asset index
    let ai = &v["assetIndex"];
    let index_id = str_of(&ai["id"]);
    let index_path = game.join("assets/indexes").join(format!("{index_id}.json"));
    download::fetch_all(client, vec![Item { url: str_of(&ai["url"]), path: index_path.clone(), sha1: ai["sha1"].as_str().map(String::from), size: None }], &|_, _| {}).await?;
    let index: Value = serde_json::from_slice(&std::fs::read(&index_path)?)?;
    let mut asset_files = Vec::new();
    for (name, obj) in index["objects"].as_object().into_iter().flatten() {
        let hash = str_of(&obj["hash"]);
        let path = game.join("assets/objects").join(&hash[..2]).join(&hash);
        items.push(Item { url: format!("{RESOURCES}/{}/{hash}", &hash[..2]), path: path.clone(), sha1: Some(hash), size: obj["size"].as_u64() });
        asset_files.push((name.clone(), path));
    }

    progress(Status { key: "st.download", progress: Some(0.0) });
    download::fetch_all(client, items, &|done, total| progress(Status { key: "st.download", progress: Some(done as f64 / total.max(1) as f64) })).await?;

    // Very old versions read assets from a plain folder tree.
    let mut game_assets = game.join("assets");
    let virtual_dir = if index["map_to_resources"].as_bool() == Some(true) {
        Some(game.join("resources"))
    } else if index["virtual"].as_bool() == Some(true) {
        Some(game.join("assets/virtual").join(&index_id))
    } else {
        None
    };
    if let Some(dir) = virtual_dir {
        for (name, src) in &asset_files {
            let dst = dir.join(name);
            if !dst.exists() {
                std::fs::create_dir_all(dst.parent().unwrap())?;
                std::fs::copy(src, &dst)?;
            }
        }
        game_assets = dir;
    }

    unpack_natives(&native_jars, &natives)?;

    // Java
    progress(Status { key: "st.java", progress: None });
    let component = v["javaVersion"]["component"].as_str().unwrap_or("jre-legacy");
    let java = java::ensure(client, component, &dirs.runtimes, &|done, total| {
        progress(Status { key: "st.javaDownload", progress: Some(done as f64 / total.max(1) as f64) })
    })
    .await?;

    // Arguments
    let sep = if cfg!(windows) { ";" } else { ":" };
    let cp = classpath.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>().join(sep);
    let vars: HashMap<&str, String> = HashMap::from([
        ("auth_player_name", player.name.clone()),
        ("version_name", id.to_string()),
        ("game_directory", game.to_string_lossy().into_owned()),
        ("assets_root", game.join("assets").to_string_lossy().into_owned()),
        ("game_assets", game_assets.to_string_lossy().into_owned()),
        ("assets_index_name", index_id.clone()),
        ("auth_uuid", player.uuid.clone()),
        ("auth_access_token", player.access_token.clone()),
        ("auth_session", format!("token:{}:{}", player.access_token, player.uuid)),
        ("clientid", String::new()),
        ("auth_xuid", player.xuid.clone()),
        ("user_type", player.user_type.clone()),
        ("user_properties", "{}".into()),
        ("version_type", str_of(&v["type"])),
        ("natives_directory", natives.to_string_lossy().into_owned()),
        ("launcher_name", "BlockLauncher".into()),
        ("launcher_version", env!("CARGO_PKG_VERSION").into()),
        ("classpath", cp),
        ("classpath_separator", sep.into()),
        ("library_directory", libraries.to_string_lossy().into_owned()),
    ]);

    let mut jvm: Vec<String> = Vec::new();
    jvm.push(format!("-Xmx{memory_mb}M"));
    jvm.push("-Xms512M".into());
    jvm.extend(extra_jvm.iter().cloned());
    if let Some(a) = log_arg {
        jvm.push(a);
    }
    let game_args: Vec<String>;
    if v["arguments"].is_object() {
        jvm.extend(collect_args(&v["arguments"]["jvm"]));
        game_args = collect_args(&v["arguments"]["game"]);
    } else {
        // Versions before 1.13
        if cfg!(windows) {
            jvm.push("-XX:HeapDumpPath=MojangTricksIntelDriversForPerformance_javaw.exe_minecraft.exe.heapdump".into());
        }
        if cfg!(target_os = "macos") {
            jvm.push("-XstartOnFirstThread".into());
        }
        jvm.extend(["-Djava.library.path=${natives_directory}".to_string(), "-cp".into(), "${classpath}".into()]);
        game_args = str_of(&v["minecraftArguments"]).split_whitespace().map(String::from).collect();
    }

    let mut args: Vec<String> = jvm.into_iter().map(|a| substitute(&a, &vars)).collect();
    args.push(str_of(&v["mainClass"]));
    args.extend(game_args.into_iter().map(|a| substitute(&a, &vars)));
    Ok(Plan { java, args, cwd: game.clone() })
}

fn collect_args(list: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for a in list.as_array().into_iter().flatten() {
        if let Some(s) = a.as_str() {
            out.push(s.to_string());
        } else if allowed(&a["rules"]) {
            match &a["value"] {
                Value::String(s) => out.push(s.clone()),
                Value::Array(list) => out.extend(list.iter().map(str_of)),
                _ => {}
            }
        }
    }
    out
}

fn substitute(arg: &str, vars: &HashMap<&str, String>) -> String {
    let mut out = String::with_capacity(arg.len());
    let mut rest = arg;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match after.find('}') {
            Some(end) => {
                let key = &after[..end];
                match vars.get(key) {
                    Some(val) => out.push_str(val),
                    None => out.push_str(&rest[start..start + 3 + end]),
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

fn unpack_natives(jars: &[(PathBuf, Vec<String>)], dir: &Path) -> Result<()> {
    if jars.is_empty() {
        return Ok(());
    }
    std::fs::create_dir_all(dir)?;
    for (jar, exclude) in jars {
        let mut zip = zip::ZipArchive::new(std::fs::File::open(jar)?).with_context(|| format!("open {}", jar.display()))?;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i)?;
            let Some(name) = entry.enclosed_name() else { continue };
            let name_str = name.to_string_lossy().replace('\\', "/");
            if entry.is_dir() || exclude.iter().any(|e| name_str.starts_with(e.as_str())) {
                continue;
            }
            let target = dir.join(&name);
            if target.exists() {
                continue;
            }
            std::fs::create_dir_all(target.parent().unwrap())?;
            let mut out = std::fs::File::create(&target)?;
            std::io::copy(&mut entry, &mut out)?;
        }
    }
    Ok(())
}

/// Memory for the game: half of the computer's RAM, between 2 and 4 GB.
pub fn memory_mb() -> u64 {
    let total = total_ram_mb().unwrap_or(8192);
    (total / 2).clamp(2048, 4096)
}

#[cfg(target_os = "linux")]
fn total_ram_mb() -> Option<u64> {
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kb: u64 = info.lines().find(|l| l.starts_with("MemTotal:"))?.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb / 1024)
}

#[cfg(target_os = "macos")]
fn total_ram_mb() -> Option<u64> {
    let out = std::process::Command::new("sysctl").args(["-n", "hw.memsize"]).output().ok()?;
    let bytes: u64 = String::from_utf8_lossy(&out.stdout).trim().parse().ok()?;
    Some(bytes / 1024 / 1024)
}

#[cfg(windows)]
fn total_ram_mb() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut st: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    st.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut st) } == 0 {
        return None;
    }
    Some(st.ullTotalPhys / 1024 / 1024)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn substitutes_known_and_keeps_unknown() {
        let vars = HashMap::from([("a", "1".to_string())]);
        assert_eq!(substitute("x=${a},y=${b}", &vars), "x=1,y=${b}");
        assert_eq!(substitute("${a}${a}", &vars), "11");
    }

    #[test]
    fn rules() {
        assert!(allowed(&Value::Null));
        let only_other_os = serde_json::json!([{ "action": "allow", "os": { "name": "plan9" } }]);
        assert!(!allowed(&only_other_os));
        let all_but_other = serde_json::json!([{ "action": "allow" }, { "action": "disallow", "os": { "name": "plan9" } }]);
        assert!(allowed(&all_but_other));
        let feature = serde_json::json!([{ "action": "allow", "features": { "is_demo_user": true } }]);
        assert!(!allowed(&feature));
    }
}
