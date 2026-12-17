//! Test tool (cargo run --release --example bl-test -- ...): does what PLAY does, without the window, then waits for a line in the game log.
//!   bl-test --data DIR --version 1.21.4 --auth-url URL --user NAME --password PASS
//!           [--server host:port] [--expect "text"] [--timeout 300] [--config URL --code CODE]
//! With --config/--code it signs in like a link from a website would.

use block_launcher_lib::{auth, community, download, game, servers};
use std::path::PathBuf;
use tokio::io::AsyncBufReadExt;

fn arg(name: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let data = PathBuf::from(arg("--data").expect("--data"));
    let version = arg("--version").unwrap_or_else(|| "latest".into());
    let expect = arg("--expect").unwrap_or_else(|| "Setting user:".into());
    let timeout: u64 = arg("--timeout").and_then(|t| t.parse().ok()).unwrap_or(300);
    let client = download::client();

    let version = if version == "latest" { game::version_list(&client).await?.0 } else { version };
    let mut servers_list = Vec::new();

    let acc = if let (Some(cfg), Some(code)) = (arg("--config"), arg("--code")) {
        let c = community::fetch(&client, &cfg).await?;
        println!("[bl-test] community: {} ({} servers)", c.name, c.servers.len());
        servers_list = c.servers.clone();
        community::exchange(&client, &c, &code).await?
    } else {
        let auth_url = arg("--auth-url").expect("--auth-url");
        auth::injector_login(&client, &auth_url, &arg("--user").expect("--user"), &arg("--password").expect("--password")).await?
    };
    println!("[bl-test] signed in as {}", acc.name());
    let acc = auth::injector_refresh(&client, &acc).await?.expect("session still valid");

    let auth::Account::Injector { name, uuid, access_token, auth_url, .. } = &acc else { unreachable!() };
    let jar = auth::ensure_injector(&client, &data.join("libs")).await?;
    let extra = vec![format!("-javaagent:{}={}", jar.display(), auth_url)];
    let player = game::Player { name: name.clone(), uuid: uuid.clone(), access_token: access_token.clone(), xuid: String::new(), user_type: "mojang".into() };
    let dirs = game::Dirs { game: data.join("game"), runtimes: data.join("runtimes") };

    let t0 = std::time::Instant::now();
    let last = std::sync::Mutex::new(String::new());
    let plan = game::prepare(&client, &dirs, &version, &player, &extra, game::memory_mb(), &|s: game::Status| {
        let line = format!("{} {}", s.key, s.progress.map(|p| format!("{:.0}%", p * 100.0)).unwrap_or_default());
        let mut l = last.lock().unwrap();
        if *l != line && (s.progress.is_none() || line.ends_with("0%")) {
            println!("[bl-test] {line}");
            *l = line;
        }
    })
    .await?;
    println!("[bl-test] prepared {version} in {:.0}s, java {}", t0.elapsed().as_secs_f64(), plan.java.display());
    servers::ensure(&dirs.game, &servers_list)?;

    let mut args = plan.args.clone();
    if let Some(server) = arg("--server") {
        args.extend(["--quickPlayMultiplayer".into(), server]);
    }
    let mut child = tokio::process::Command::new(&plan.java)
        .args(&args)
        .current_dir(&plan.cwd)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .kill_on_drop(true)
        .spawn()?;
    let mut lines = tokio::io::BufReader::new(child.stdout.take().unwrap()).lines();
    let found = tokio::time::timeout(std::time::Duration::from_secs(timeout), async {
        while let Ok(Some(line)) = lines.next_line().await {
            println!("[game] {line}");
            if line.contains(&expect) {
                return true;
            }
        }
        false
    })
    .await
    .unwrap_or(false);
    let _ = child.kill().await;
    if found {
        println!("[bl-test] OK: saw \"{expect}\"");
        Ok(())
    } else {
        anyhow::bail!("did not see \"{expect}\" within {timeout}s")
    }
}
