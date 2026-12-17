//! Block Launcher: a small launcher for Minecraft: Java Edition.
//! The window (ui/) talks to the commands below.

pub mod auth;
pub mod community;
pub mod download;
pub mod game;
pub mod java;
pub mod report;
pub mod servers;

use auth::Account;
use community::Community;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_deep_link::DeepLinkExt;
use tauri_plugin_opener::OpenerExt;

/* ---------- saved state ---------- */

#[derive(Clone, Default, Serialize, Deserialize)]
struct Settings {
    #[serde(default)]
    community_url: Option<String>,
    #[serde(default)]
    community: Option<Community>,
    #[serde(default)]
    lang: Option<String>,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    dismissed_update: Option<String>,
}

struct Inner {
    data: PathBuf,
    settings: Settings,
    account: Option<Account>,
    game_running: bool,
}

#[derive(Clone)]
struct State(Arc<Mutex<Inner>>);

impl Inner {
    fn settings_file(&self) -> PathBuf { self.data.join("settings.json") }
    fn account_file(&self) -> PathBuf { self.data.join("account.json") }
    fn dirs(&self) -> game::Dirs { game::Dirs { game: self.data.join("game"), runtimes: self.data.join("runtimes") } }

    fn save_settings(&self) {
        let _ = std::fs::create_dir_all(&self.data);
        let _ = std::fs::write(self.settings_file(), serde_json::to_vec_pretty(&self.settings).unwrap_or_default());
    }

    /// The account is kept in the user's own app-data folder, readable only by them.
    fn save_account(&self) {
        let file = self.account_file();
        match &self.account {
            None => { let _ = std::fs::remove_file(file); }
            Some(acc) => {
                let _ = std::fs::create_dir_all(&self.data);
                let _ = download::write_atomic(&file, &serde_json::to_vec(acc).unwrap_or_default());
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600));
                }
            }
        }
    }

    fn secrets(&self) -> Vec<String> {
        self.account.as_ref().map(|a| a.secrets()).unwrap_or_default()
    }

    fn reports_url(&self) -> Option<String> {
        self.settings.community.as_ref().and_then(|c| c.reports.clone())
    }
}

/* ---------- what the window shows ---------- */

#[derive(Clone, Serialize)]
struct UiState {
    version: String,
    lang: Option<String>,
    community: Option<UiCommunity>,
    account: Option<UiAccount>,
    selected_version: Option<String>,
    game_running: bool,
}

#[derive(Clone, Serialize)]
struct UiCommunity { name: String, site: Option<String>, has_login: bool }

#[derive(Clone, Serialize)]
struct UiAccount { name: String, kind: String }

fn ui_state(inner: &Inner) -> UiState {
    UiState {
        version: env!("CARGO_PKG_VERSION").into(),
        lang: inner.settings.lang.clone(),
        community: inner.settings.community.as_ref().map(|c| UiCommunity {
            name: c.name.clone(),
            site: c.site.clone(),
            has_login: c.auth.is_some(),
        }),
        account: inner.account.as_ref().map(|a| UiAccount { name: a.name().into(), kind: a.kind().into() }),
        selected_version: inner.settings.version.clone(),
        game_running: inner.game_running,
    }
}

fn emit_state(app: &AppHandle) {
    let st = app.state::<State>();
    let ui = ui_state(&st.0.lock().unwrap());
    let _ = app.emit("state", ui);
}

type Res<T> = Result<T, String>;
fn err(e: anyhow::Error) -> String {
    let s = format!("{e:#}");
    // Text keys ("err.something") are translated by the window.
    s.split(": ").find(|p| p.starts_with("err.")).map(String::from).unwrap_or(s)
}

fn http() -> reqwest::Client { download::client() }

/* ---------- commands ---------- */

#[tauri::command]
fn get_state(st: tauri::State<State>) -> UiState {
    ui_state(&st.0.lock().unwrap())
}

#[tauri::command]
fn set_lang(st: tauri::State<State>, lang: String) {
    let mut s = st.0.lock().unwrap();
    s.settings.lang = Some(lang);
    s.save_settings();
}

#[tauri::command]
fn set_version(st: tauri::State<State>, version: String) {
    let mut s = st.0.lock().unwrap();
    s.settings.version = Some(version);
    s.save_settings();
}

#[derive(Serialize)]
struct Versions { latest: String, list: Vec<String>, preferred: Option<String> }

#[tauri::command]
async fn list_versions(st: tauri::State<'_, State>) -> Res<Versions> {
    let (latest, list) = game::version_list(&http()).await.map_err(err)?;
    let preferred = st.0.lock().unwrap().settings.community.as_ref().and_then(|c| c.version.clone()).filter(|v| list.contains(v));
    Ok(Versions { latest, list, preferred })
}

#[tauri::command]
async fn login_injector(app: AppHandle, st: tauri::State<'_, State>, username: String, password: String) -> Res<()> {
    let auth_url = st.0.lock().unwrap().settings.community.as_ref().and_then(|c| c.auth.as_ref().map(|a| a.url.clone()));
    let Some(auth_url) = auth_url else { return Err("this community has no login".into()) };
    let acc = auth::injector_login(&http(), &auth_url, username.trim(), &password).await.map_err(err)?;
    {
        let mut s = st.0.lock().unwrap();
        s.account = Some(acc);
        s.save_account();
    }
    emit_state(&app);
    Ok(())
}

#[tauri::command]
async fn login_microsoft(app: AppHandle, st: tauri::State<'_, State>) -> Res<()> {
    let code = microsoft_window(&app).await.map_err(err)?;
    let result = auth::ms_login_with_code(&http(), &code).await;
    if let Err(e) = &result {
        let msg = err(anyhow::anyhow!("{e:#}"));
        if !msg.starts_with("err.") {
            let url = st.0.lock().unwrap().reports_url();
            report::send(&http(), url.as_deref(), report::Report { kind: "login-microsoft", message: msg, log: None, crash: None, mc_version: None, account_type: Some("microsoft".into()), exit_code: None }, &[]).await;
        }
    }
    let acc = result.map_err(err)?;
    {
        let mut s = st.0.lock().unwrap();
        s.account = Some(acc);
        s.save_account();
    }
    emit_state(&app);
    Ok(())
}

/// Opens the Microsoft sign-in page in a small window and waits for the code.
async fn microsoft_window(app: &AppHandle) -> anyhow::Result<String> {
    let (tx, rx) = tokio::sync::oneshot::channel::<Option<String>>();
    let tx = Arc::new(Mutex::new(Some(tx)));
    let nav_tx = tx.clone();
    if let Some(old) = app.get_webview_window("microsoft") {
        let _ = old.close();
    }
    let win = tauri::WebviewWindowBuilder::new(app, "microsoft", tauri::WebviewUrl::External(auth::ms_authorize_url().parse()?))
        .title("Microsoft")
        .inner_size(500.0, 650.0)
        .resizable(false)
        .on_navigation(move |url| {
            if url.as_str().starts_with(auth::MS_REDIRECT) {
                let code = url.query_pairs().find(|(k, _)| k == "code").map(|(_, v)| v.into_owned());
                if let Some(tx) = nav_tx.lock().unwrap().take() {
                    let _ = tx.send(code);
                }
                return false;
            }
            true
        })
        .build()?;
    let close_tx = tx.clone();
    win.on_window_event(move |e| {
        if let tauri::WindowEvent::Destroyed = e {
            if let Some(tx) = close_tx.lock().unwrap().take() {
                let _ = tx.send(None);
            }
        }
    });
    let code = rx.await.ok().flatten();
    let _ = win.close();
    code.ok_or_else(|| anyhow::anyhow!("err.cancelled"))
}

#[tauri::command]
async fn logout(app: AppHandle, st: tauri::State<'_, State>) -> Res<()> {
    let acc = st.0.lock().unwrap().account.take();
    if let Some(acc) = acc {
        auth::injector_logout(&http(), &acc).await;
    }
    st.0.lock().unwrap().save_account();
    emit_state(&app);
    Ok(())
}

#[tauri::command]
fn open_folder(app: AppHandle, st: tauri::State<State>) {
    let dir = st.0.lock().unwrap().dirs().game;
    let _ = std::fs::create_dir_all(&dir);
    let _ = app.opener().open_path(dir.to_string_lossy(), None::<&str>);
}

#[tauri::command]
fn open_site(app: AppHandle, st: tauri::State<State>) {
    let site = st.0.lock().unwrap().settings.community.as_ref().and_then(|c| c.site.clone());
    if let Some(site) = site {
        let _ = app.opener().open_url(site, None::<&str>);
    }
}

fn status(app: &AppHandle, key: &str, progress: Option<f64>) {
    let _ = app.emit("status", serde_json::json!({ "key": key, "progress": progress }));
}

#[tauri::command]
async fn play(app: AppHandle, st: tauri::State<'_, State>, version: String) -> Res<()> {
    let client = http();
    let (account, dirs, servers, data) = {
        let mut s = st.0.lock().unwrap();
        if s.game_running {
            return Err("err.alreadyRunning".into());
        }
        let Some(acc) = s.account.clone() else { return Err("err.signInFirst".into()) };
        s.settings.version = Some(version.clone());
        s.save_settings();
        let servers = s.settings.community.as_ref().map(|c| c.servers.clone()).unwrap_or_default();
        (acc, s.dirs(), servers, s.data.clone())
    };
    let result = launch(app.clone(), client.clone(), account, dirs, servers, data, version.clone()).await;
    if let Err(e) = &result {
        let msg = err(anyhow::anyhow!("{e:#}"));
        if !msg.starts_with("err.") {
            let (url, secrets, kind) = {
                let s = st.0.lock().unwrap();
                (s.reports_url(), s.secrets(), s.account.as_ref().map(|a| a.kind().to_string()))
            };
            report::send(&client, url.as_deref(), report::Report { kind: "play", message: msg, log: None, crash: None, mc_version: Some(version.clone()), account_type: kind, exit_code: None }, &secrets).await;
        }
    }
    result.map_err(err)
}

async fn launch(app: AppHandle, client: reqwest::Client, account: Account, dirs: game::Dirs, servers: Vec<community::Server>, data: PathBuf, version: String) -> anyhow::Result<()> {
    let (app, client, dirs, servers, data, version) = (&app, &client, &dirs, &servers[..], &data, version.as_str());
    let st = app.state::<State>();
    status(app, "st.login", None);

    // Fresh login right before the game starts, so tokens are never stale.
    let account = match &account {
        Account::Injector { .. } => match auth::injector_refresh(client, &account).await? {
            Some(a) => a,
            None => {
                let mut s = st.0.lock().unwrap();
                s.account = None;
                s.save_account();
                drop(s);
                emit_state(app);
                anyhow::bail!("err.sessionExpired");
            }
        },
        Account::Microsoft { .. } => auth::ms_refresh(client, &account).await?,
    };
    {
        let mut s = st.0.lock().unwrap();
        s.account = Some(account.clone());
        s.save_account();
    }

    let mut extra_jvm = Vec::new();
    let player = match &account {
        Account::Injector { name, uuid, access_token, auth_url, .. } => {
            let jar = auth::ensure_injector(client, &data.join("libs")).await?;
            extra_jvm.push(format!("-javaagent:{}={}", jar.to_string_lossy(), auth_url));
            game::Player { name: name.clone(), uuid: uuid.clone(), access_token: access_token.clone(), xuid: String::new(), user_type: "mojang".into() }
        }
        Account::Microsoft { name, uuid, access_token, xuid, .. } => game::Player {
            name: name.clone(), uuid: uuid.clone(), access_token: access_token.clone().unwrap_or_default(), xuid: xuid.clone(), user_type: "msa".into(),
        },
    };

    let progress_app = app.clone();
    let plan = game::prepare(client, dirs, version, &player, &extra_jvm, game::memory_mb(), &move |s: game::Status| {
        status(&progress_app, s.key, s.progress)
    })
    .await?;

    // The community's servers in Multiplayer. A broken servers.dat must never block the game.
    if let Err(e) = servers::ensure(&dirs.game, servers) {
        eprintln!("servers.dat: {e:#}");
    }

    status(app, "st.starting", None);
    let started = std::time::SystemTime::now();
    let mut cmd = tokio::process::Command::new(&plan.java);
    cmd.args(&plan.args).current_dir(&plan.cwd).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // no console window
    let mut child = cmd.spawn()?;

    let log = Arc::new(Mutex::new(VecDeque::<String>::new()));
    for stream in [child.stdout.take().map(|s| Box::new(s) as Box<dyn tokio::io::AsyncRead + Unpin + Send>), child.stderr.take().map(|s| Box::new(s) as Box<_>)].into_iter().flatten() {
        let log = log.clone();
        tokio::spawn(async move {
            use tokio::io::AsyncBufReadExt;
            let mut lines = tokio::io::BufReader::new(stream).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                println!("{line}");
                let mut l = log.lock().unwrap();
                l.push_back(line);
                if l.len() > 150 {
                    l.pop_front();
                }
            }
        });
    }

    st.0.lock().unwrap().game_running = true;
    emit_state(app);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }

    let app2 = app.clone();
    let game_dir = dirs.game.clone();
    let version = version.to_string();
    tokio::spawn(async move {
        let code = child.wait().await.ok().and_then(|s| s.code()).unwrap_or(-1);
        let st = app2.state::<State>();
        let (url, secrets, kind) = {
            let mut s = st.0.lock().unwrap();
            s.game_running = false;
            (s.reports_url(), s.secrets(), s.account.as_ref().map(|a| a.kind().to_string()))
        };
        if let Some(w) = app2.get_webview_window("main") {
            let _ = w.show();
            let _ = w.set_focus();
        }
        let _ = app2.emit("game-closed", code);
        emit_state(&app2);
        if code != 0 {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            let text = log.lock().unwrap().iter().cloned().collect::<Vec<_>>().join("\n");
            let tail: String = text.chars().rev().take(4000).collect::<Vec<_>>().into_iter().rev().collect();
            report::send(&http(), url.as_deref(), report::Report {
                kind: "game-crash", message: format!("game exited with code {code}"), log: Some(tail),
                crash: report::crash_files(&game_dir, started), mc_version: Some(version), account_type: kind, exit_code: Some(code),
            }, &secrets).await;
        }
    });
    status(app, "st.running", Some(1.0));
    Ok(())
}

/* ---------- links from the community website ---------- */

async fn handle_link(app: AppHandle, link: String) {
    let result: anyhow::Result<()> = async {
        let link = community::parse_link(&link)?;
        let client = http();
        let c = community::fetch(&client, &link.config).await?;
        let account = match &link.code {
            Some(code) => Some(community::exchange(&client, &c, code).await),
            None => None,
        };
        let st = app.state::<State>();
        let mut s = st.0.lock().unwrap();
        let same = s.settings.community_url.as_deref() == Some(link.config.as_str());
        // A new community: an account of another login server no longer fits.
        if !same {
            if let Some(Account::Injector { auth_url, .. }) = &s.account {
                if c.auth.as_ref().map(|a| &a.url) != Some(auth_url) {
                    s.account = None;
                    s.save_account();
                }
            }
        }
        s.settings.community_url = Some(link.config.clone());
        s.settings.community = Some(c);
        s.save_settings();
        match account {
            Some(Ok(acc)) => {
                s.account = Some(acc);
                s.save_account();
            }
            Some(Err(e)) => {
                drop(s);
                emit_state(&app);
                return Err(e);
            }
            None => {}
        }
        Ok(())
    }
    .await;
    emit_state(&app);
    if let Err(e) = result {
        let _ = app.emit("link-error", err(e));
    }
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// At start: refresh the community file (servers may have changed). Offline = keep the saved one.
async fn refresh_community(app: AppHandle) {
    let url = app.state::<State>().0.lock().unwrap().settings.community_url.clone();
    let Some(url) = url else { return };
    if let Ok(c) = community::fetch(&http(), &url).await {
        let st = app.state::<State>();
        let mut s = st.0.lock().unwrap();
        s.settings.community = Some(c);
        s.save_settings();
        drop(s);
        emit_state(&app);
    }
}

/* ---------- launcher updates (GitHub releases, signed) ---------- */
// The address and key are set when the release is built (BL_UPDATE_URL, BL_UPDATE_PUBKEY).

fn updater(app: &AppHandle) -> Option<tauri_plugin_updater::Updater> {
    use tauri_plugin_updater::UpdaterExt;
    let url = option_env!("BL_UPDATE_URL")?.parse().ok()?;
    let key = option_env!("BL_UPDATE_PUBKEY")?;
    app.updater_builder().endpoints(vec![url]).ok()?.pubkey(key).build().ok()
}

#[derive(Serialize)]
struct UpdateInfo { status: &'static str, version: Option<String>, message: Option<String> }

#[tauri::command]
async fn check_update(app: AppHandle, st: tauri::State<'_, State>, manual: bool) -> Res<UpdateInfo> {
    let Some(u) = updater(&app) else { return Ok(UpdateInfo { status: "disabled", version: None, message: None }) };
    match u.check().await {
        Ok(Some(update)) => {
            let dismissed = st.0.lock().unwrap().settings.dismissed_update.clone();
            if !manual && dismissed.as_deref() == Some(update.version.as_str()) {
                return Ok(UpdateInfo { status: "none", version: None, message: None });
            }
            Ok(UpdateInfo { status: "available", version: Some(update.version), message: None })
        }
        Ok(None) => Ok(UpdateInfo { status: "none", version: None, message: None }),
        Err(e) => Ok(UpdateInfo { status: "error", version: None, message: Some(e.to_string()) }),
    }
}

#[tauri::command]
fn dismiss_update(st: tauri::State<State>, version: String) {
    let mut s = st.0.lock().unwrap();
    s.settings.dismissed_update = Some(version);
    s.save_settings();
}

#[tauri::command]
async fn install_update(app: AppHandle, st: tauri::State<'_, State>) -> Res<()> {
    if st.0.lock().unwrap().game_running {
        return Err("err.closeGameFirst".into());
    }
    let u = updater(&app).ok_or("updates are not available")?;
    let update = u.check().await.map_err(|e| e.to_string())?.ok_or("err.noUpdate")?;
    let progress_app = app.clone();
    let mut got = 0usize;
    update
        .download_and_install(
            move |chunk, total| {
                got += chunk;
                status(&progress_app, "st.updateDownload", total.map(|t| got as f64 / t as f64));
            },
            || {},
        )
        .await
        .map_err(|e| e.to_string())?;
    app.restart();
}

/* ---------- start ---------- */

pub fn run() {
    tauri::Builder::default()
        // Must be first: a second start (e.g. a link click) is handed to the running launcher.
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let data = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data)?;
            let settings: Settings = std::fs::read(data.join("settings.json")).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
            let account: Option<Account> = std::fs::read(data.join("account.json")).ok().and_then(|d| serde_json::from_slice(&d).ok());
            app.manage(State(Arc::new(Mutex::new(Inner { data, settings, account, game_running: false }))));

            #[cfg(any(windows, target_os = "linux"))]
            {
                // Installed builds register the link type already; this also covers AppImage and dev runs.
                if let Err(e) = app.deep_link().register_all() {
                    eprintln!("deep link registration: {e}");
                }
            }
            let handle = app.handle().clone();
            app.deep_link().on_open_url(move |event| {
                for url in event.urls() {
                    tauri::async_runtime::spawn(handle_link(handle.clone(), url.to_string()));
                }
            });
            let started_with_link = app.deep_link().get_current().ok().flatten().unwrap_or_default();
            for url in &started_with_link {
                tauri::async_runtime::spawn(handle_link(app.handle().clone(), url.to_string()));
            }
            if started_with_link.is_empty() {
                tauri::async_runtime::spawn(refresh_community(app.handle().clone()));
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // While the game runs the launcher stays in the background, to report a crash.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" && window.state::<State>().0.lock().unwrap().game_running {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_state, set_lang, set_version, list_versions, login_injector, login_microsoft, logout,
            open_folder, open_site, play, check_update, dismiss_update, install_update
        ])
        .run(tauri::generate_context!())
        .expect("error while running Block Launcher");
}
