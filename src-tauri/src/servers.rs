//! Puts the community's servers at the top of the game's Multiplayer list (servers.dat).
//! Servers the player added are kept; ours are renamed if their name changed.

use crate::community::Server;
use anyhow::Result;
use fastnbt::Value;
use std::collections::HashMap;
use std::path::Path;

pub fn ensure(game_dir: &Path, ours: &[Server]) -> Result<()> {
    if ours.is_empty() {
        return Ok(());
    }
    let file = game_dir.join("servers.dat");
    let mut root: HashMap<String, Value> = match std::fs::read(&file) {
        Ok(data) => fastnbt::from_bytes(&data)?,
        Err(_) => HashMap::new(),
    };
    let mut list = match root.remove("servers") {
        Some(Value::List(l)) => l,
        _ => Vec::new(),
    };

    let text = |v: &Value| if let Value::String(s) = v { s.trim().to_lowercase() } else { String::new() };
    let mut changed = false;
    for entry in list.iter_mut() {
        let Value::Compound(map) = entry else { continue };
        let ip = map.get("ip").map(text).unwrap_or_default();
        if let Some(s) = ours.iter().find(|s| s.address.to_lowercase() == ip) {
            if map.get("name") != Some(&Value::String(s.name.clone())) {
                map.insert("name".into(), Value::String(s.name.clone()));
                changed = true;
            }
        }
    }
    let known: Vec<String> = list
        .iter()
        .filter_map(|e| if let Value::Compound(m) = e { m.get("ip").map(text) } else { None })
        .collect();
    let missing: Vec<Value> = ours
        .iter()
        .filter(|s| !known.contains(&s.address.to_lowercase()))
        .map(|s| Value::Compound(HashMap::from([("name".into(), Value::String(s.name.clone())), ("ip".into(), Value::String(s.address.clone()))])))
        .collect();
    if missing.is_empty() && !changed {
        return Ok(());
    }
    list.splice(0..0, missing);
    root.insert("servers".into(), Value::List(list));
    std::fs::create_dir_all(game_dir)?;
    crate::download::write_atomic(&file, &fastnbt::to_bytes(&Value::Compound(root))?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_renames_and_keeps() {
        let dir = std::env::temp_dir().join(format!("bl-servers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let s = |n: &str, a: &str| Server { name: n.into(), address: a.into() };
        ensure(&dir, &[s("One", "one.example"), s("Two", "two.example")]).unwrap();
        // The player adds a server of their own
        let data = std::fs::read(dir.join("servers.dat")).unwrap();
        let mut root: HashMap<String, Value> = fastnbt::from_bytes(&data).unwrap();
        if let Some(Value::List(l)) = root.get_mut("servers") {
            l.push(Value::Compound(HashMap::from([("name".into(), Value::String("Mine".into())), ("ip".into(), Value::String("mine.example".into()))])));
        }
        std::fs::write(dir.join("servers.dat"), fastnbt::to_bytes(&Value::Compound(root)).unwrap()).unwrap();
        // The community renames "One"
        ensure(&dir, &[s("Uno", "one.example"), s("Two", "two.example")]).unwrap();
        let root: HashMap<String, Value> = fastnbt::from_bytes(&std::fs::read(dir.join("servers.dat")).unwrap()).unwrap();
        let Some(Value::List(l)) = root.get("servers") else { panic!() };
        let names: Vec<String> = l.iter().map(|e| if let Value::Compound(m) = e { format!("{:?}", m["name"]) } else { String::new() }).collect();
        assert_eq!(names, vec!["String(\"Uno\")", "String(\"Two\")", "String(\"Mine\")"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
