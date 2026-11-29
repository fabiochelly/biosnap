//! OCR par Windows.Media.Ocr (WinRT), intégré au système : pas de Tesseract.
//! Les langues reconnues sont celles dont le module OCR est installé
//! (Paramètres > Heure et langue > Langue, « Reconnaissance optique »).

use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::core::HSTRING;

/// Codes Tesseract (fra, eng…) admis dans BIOSNAP_OCR_LANGS, ramenés en BCP-47.
fn bcp47(code: &str) -> &str {
    match code {
        "fra" => "fr",
        "eng" => "en",
        "deu" => "de",
        "spa" => "es",
        "ita" => "it",
        "por" => "pt",
        "nld" => "nl",
        other => other,
    }
}

/// Moteur : la première langue demandée qui est installée (BIOSNAP_OCR_LANGS,
/// « fr-FR+en-US » ou « fra+eng »), sinon les langues du profil, sinon
/// français puis anglais.
fn engine() -> Option<OcrEngine> {
    let wanted = std::env::var("BIOSNAP_OCR_LANGS").unwrap_or_default();
    for code in wanted.split(['+', ',', ';', ' ']).filter(|c| !c.is_empty()) {
        if let Some(e) = from_tag(bcp47(code)) {
            return Some(e);
        }
    }
    if let Ok(e) = OcrEngine::TryCreateFromUserProfileLanguages() {
        return Some(e);
    }
    ["fr-FR", "fr", "en-US", "en"].iter().find_map(|t| from_tag(t))
}

fn from_tag(tag: &str) -> Option<OcrEngine> {
    let lang = Language::CreateLanguage(&HSTRING::from(tag)).ok()?;
    if !OcrEngine::IsLanguageSupported(&lang).unwrap_or(false) {
        return None;
    }
    OcrEngine::TryCreateFromLanguage(&lang).ok()
}

/// Une image (RGBA) → lignes de texte reconnues.
fn recognize(engine: &OcrEngine, rgba: &[u8], w: u32, h: u32) -> Option<String> {
    let bgra: Vec<u8> = rgba.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], 255]).collect();
    let writer = DataWriter::new().ok()?;
    writer.WriteBytes(&bgra).ok()?;
    let buf = writer.DetachBuffer().ok()?;
    let bmp = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
        &buf,
        BitmapPixelFormat::Bgra8,
        w as i32,
        h as i32,
        BitmapAlphaMode::Premultiplied,
    )
    .ok()?;
    let res = engine.RecognizeAsync(&bmp).ok()?.join().ok()?;
    let lines = res.Lines().ok()?;
    let n = lines.Size().ok()?;
    let mut out = Vec::with_capacity(n as usize);
    for i in 0..n {
        if let Ok(t) = lines.GetAt(i).and_then(|l| l.Text()) {
            out.push(t.to_string_lossy());
        }
    }
    Some(out.join("\n"))
}

/// Agrandit ×2 (plus proche voisin) : le moteur lit mal le petit texte à 96 ppp.
fn upscale2(rgba: &[u8], w: u32, h: u32) -> Vec<u8> {
    let (wu, hu) = (w as usize, h as usize);
    let mut out = Vec::with_capacity(rgba.len() * 4);
    for y in 0..hu {
        let row = &rgba[y * wu * 4..(y + 1) * wu * 4];
        let start = out.len();
        for p in row.chunks_exact(4) {
            out.extend_from_slice(p);
            out.extend_from_slice(p);
        }
        out.extend_from_within(start..);
    }
    out
}

/// OCR de la zone. Une image plus haute que la limite du moteur est
/// découpée en bandes entre deux lignes de texte.
pub fn ocr(rgba: &[u8], w: u32, h: u32, sf: f32) -> Option<String> {
    // Les appels WinRT bloquants (join) se font sur un fil à part (MTA).
    let rgba = rgba.to_vec();
    std::thread::spawn(move || {
        let engine = engine()?;
        let max = OcrEngine::MaxImageDimension().unwrap_or(4096).max(64);
        if w > max {
            return None;
        }
        let scale = sf < 1.5 && w * 2 <= max && (w as u64 * h as u64) <= 4_000_000;
        let band_h = if scale { max / 2 } else { max } as usize;
        let (wu, hu) = (w as usize, h as usize);
        let mut cuts = vec![0usize];
        if hu > band_h {
            let ink = crate::draw::row_ink(&rgba, wu, hu);
            while hu - cuts.last().unwrap() > band_h {
                let last = *cuts.last().unwrap();
                // La rangée la plus vide dans le dernier quart de la bande.
                let lo = last + band_h * 3 / 4;
                let hi = last + band_h;
                let best = (lo..hi).min_by_key(|y| ink[*y]).unwrap_or(hi);
                cuts.push(best);
            }
        }
        cuts.push(hu);
        let mut parts = Vec::new();
        for c in cuts.windows(2) {
            let (y0, y1) = (c[0], c[1]);
            let strip = &rgba[y0 * wu * 4..y1 * wu * 4];
            let bh = (y1 - y0) as u32;
            let t = if scale {
                recognize(&engine, &upscale2(strip, w, bh), w * 2, bh * 2)
            } else {
                recognize(&engine, strip, w, bh)
            };
            if let Some(t) = t.filter(|t| !t.trim().is_empty()) {
                parts.push(t);
            }
        }
        let text = parts.join("\n").trim().to_string();
        (!text.is_empty()).then_some(text)
    })
    .join()
    .ok()
    .flatten()
}
