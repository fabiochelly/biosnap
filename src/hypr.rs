//! Requêtes directes au socket de Hyprland (pas de `hyprctl` : ~1 ms au lieu de 10).

use serde_json::Value;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;

fn query(cmd: &str) -> Option<Value> {
    let rt = std::env::var("XDG_RUNTIME_DIR").ok()?;
    let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    let mut s = UnixStream::connect(format!("{rt}/hypr/{sig}/.socket.sock")).ok()?;
    s.write_all(format!("j/{cmd}").as_bytes()).ok()?;
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).ok()?;
    serde_json::from_slice(&buf).ok()
}

pub struct Monitor {
    pub name: String,
    pub scale: f64,
}

/// Fenêtre visible, en pixels logiques relatifs au moniteur.
#[derive(Clone, Copy, Debug)]
pub struct Win {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Moniteur qui a le focus, et ses fenêtres visibles, de la plus haute à la plus basse.
pub fn focused() -> Option<(Monitor, Vec<Win>)> {
    let mons = query("monitors")?;
    let mons = mons.as_array()?;
    let m = mons
        .iter()
        .find(|m| m["focused"].as_bool() == Some(true))
        .or_else(|| mons.first())?;
    let name = m["name"].as_str()?.to_string();
    let (mx, my) = (m["x"].as_f64()?, m["y"].as_f64()?);
    let mid = m["id"].as_i64()?;
    let ws = m["activeWorkspace"]["id"].as_i64().unwrap_or(i64::MIN);
    let special = m["specialWorkspace"]["id"].as_i64().unwrap_or(0);

    let mut wins: Vec<((u8, u8, u8, i64), Win)> = Vec::new();
    if let Some(clients) = query("clients") {
        for c in clients.as_array().into_iter().flatten() {
            if c["mapped"].as_bool() == Some(false) || c["hidden"].as_bool() == Some(true) {
                continue;
            }
            let cws = c["workspace"]["id"].as_i64().unwrap_or(i64::MAX);
            let on_special = special != 0 && cws == special;
            let pinned = c["pinned"].as_bool() == Some(true);
            if !(cws == ws || on_special || (pinned && c["monitor"].as_i64() == Some(mid))) {
                continue;
            }
            let at = &c["at"];
            let size = &c["size"];
            let (Some(x), Some(y), Some(w), Some(h)) =
                (at[0].as_f64(), at[1].as_f64(), size[0].as_f64(), size[1].as_f64())
            else {
                continue;
            };
            if w < 2.0 || h < 2.0 {
                continue;
            }
            let fullscreen = c["fullscreen"].as_i64().unwrap_or(0) != 0
                || c["fullscreen"].as_bool() == Some(true);
            let floating = c["floating"].as_bool() == Some(true);
            let key = (
                !on_special as u8,
                !fullscreen as u8,
                !(floating || pinned) as u8,
                c["focusHistoryID"].as_i64().unwrap_or(999),
            );
            wins.push((key, Win { x: x - mx, y: y - my, w, h }));
        }
    }
    wins.sort_by_key(|(k, _)| *k);
    Some((Monitor { name, scale: m["scale"].as_f64().unwrap_or(1.0) }, wins.into_iter().map(|(_, w)| w).collect()))
}

fn has_namespace(v: &Value, ns: &str) -> bool {
    match v {
        Value::Object(o) => {
            o.get("namespace").and_then(Value::as_str) == Some(ns)
                || o.values().any(|x| has_namespace(x, ns))
        }
        Value::Array(a) => a.iter().any(|x| has_namespace(x, ns)),
        _ => false,
    }
}

/// Attend que des couches (lanceur, menu) aient disparu, pour ne pas les photographier.
pub fn wait_layers_gone(names: &[&str], max_ms: u64) {
    let start = std::time::Instant::now();
    while start.elapsed().as_millis() < max_ms as u128 {
        match query("layers") {
            Some(v) if names.iter().any(|ns| has_namespace(&v, ns)) => {
                std::thread::sleep(std::time::Duration::from_millis(15))
            }
            _ => break,
        }
    }
    // Laisse Hyprland repeindre une image sans la couche.
    std::thread::sleep(std::time::Duration::from_millis(30));
}
