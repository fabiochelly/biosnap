//! Sortie : PNG, fichier, presse-papiers (processus fils), toast.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

pub fn encode_png(rgba: &[u8], w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len() / 3);
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        enc.set_filter(png::FilterType::Sub);
        enc.set_adaptive_filter(png::AdaptiveFilterType::NonAdaptive);
        let mut wr = enc.write_header().expect("png header");
        // L'image est opaque : on retire l'alpha, un quart de données en moins.
        let rgb: Vec<u8> = rgba
            .chunks_exact(4)
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect();
        wr.write_image_data(&rgb).expect("png data");
    }
    out
}

fn pictures_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    if let Ok(d) = std::env::var("BIOSNAP_DIR") {
        return PathBuf::from(d);
    }
    if let Ok(txt) = std::fs::read_to_string(format!("{home}/.config/user-dirs.dirs")) {
        for line in txt.lines() {
            if let Some(v) = line.strip_prefix("XDG_PICTURES_DIR=") {
                let v = v.trim().trim_matches('"').replace("$HOME", &home);
                return PathBuf::from(v);
            }
        }
    }
    PathBuf::from(format!("{home}/Pictures"))
}

pub fn save(png: &[u8]) -> std::io::Result<PathBuf> {
    let dir = pictures_dir();
    std::fs::create_dir_all(&dir)?;
    let stamp = chrono::Local::now().format("screenshot-%Y-%m-%d_%H-%M-%S");
    let mut path = dir.join(format!("{stamp}.png"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{stamp}-{n}.png"));
        n += 1;
    }
    std::fs::write(&path, png)?;
    Ok(path)
}

/// Le presse-papiers Wayland n'existe que tant qu'un client sert les données :
/// on relance notre propre binaire en arrière-plan pour le faire.
pub fn to_clipboard(data: &[u8], mime: &str) {
    let Ok(exe) = std::env::current_exe() else { return };
    use std::os::unix::process::CommandExt;
    let child = Command::new(exe)
        .arg("--serve-clipboard")
        .arg(mime)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn();
    if let Ok(mut c) = child {
        if let Some(mut stdin) = c.stdin.take() {
            let _ = stdin.write_all(data);
        }
    }
}

/// Côté fils : sert les données jusqu'à ce qu'une autre copie les remplace.
pub fn serve_clipboard(mime: &str) {
    use wl_clipboard_rs::copy::{MimeType, Options, Source};
    let mut data = Vec::new();
    if std::io::stdin().read_to_end(&mut data).is_err() || data.is_empty() {
        return;
    }
    let mime = if mime == "text" {
        MimeType::Text
    } else {
        MimeType::Specific(mime.to_string())
    };
    let mut opts = Options::new();
    opts.foreground(true);
    let _ = opts.copy(Source::Bytes(data.into_boxed_slice()), mime);
}

/// Toast bref. Le centre de notifications d'Omarchy impose 5 s minimum et
/// ignore la durée demandée : on garde la poignée pour le fermer nous-mêmes.
pub fn toast(summary: &str, body: &str) -> Option<notify_rust::NotificationHandle> {
    use notify_rust::{Hint, Notification, Timeout, Urgency};
    Notification::new()
        .appname("biosnap")
        // Le centre de notifications d'Omarchy prend l'icône du .desktop
        // « biosnap » (chemin absolu) ; image-path en renfort.
        .icon("biosnap")
        .hint(Hint::ImagePath(format!(
            "{}/.local/share/icons/hicolor/256x256/apps/biosnap.png",
            std::env::var("HOME").unwrap_or_default()
        )))
        .summary(summary)
        .body(body)
        .urgency(Urgency::Low)
        .timeout(Timeout::Milliseconds(1200))
        .hint(Hint::Transient(true))
        .show()
        .ok()
}
