//! Presse-papiers natif : sous Windows, les données confiées au système
//! survivent au processus, aucun processus fils n'est nécessaire.

use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::Foundation::GlobalFree;
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::{CF_DIB, CF_UNICODETEXT};
use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE};
use windows::core::w;

/// Ouvre le presse-papiers (un autre programme peut le tenir un instant) et
/// remplace son contenu par `items` (format, octets).
fn set(items: &[(u32, Vec<u8>)]) -> bool {
    unsafe {
        // Une fenêtre propriétaire est nécessaire : sans elle, EmptyClipboard
        // laisse un propriétaire nul et SetClipboardData échoue.
        let Ok(owner) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!("biosnap-clipboard"),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        ) else {
            return false;
        };
        let mut open = false;
        for _ in 0..20 {
            if OpenClipboard(Some(owner)).is_ok() {
                open = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let mut ok = open;
        if open {
            let _ = EmptyClipboard();
            for (fmt, data) in items {
                ok &= put(*fmt, data);
            }
            let _ = CloseClipboard();
        }
        destroy(owner);
        ok
    }
}

unsafe fn destroy(h: HWND) {
    unsafe {
        let _ = DestroyWindow(h);
    }
}

unsafe fn put(fmt: u32, data: &[u8]) -> bool {
    unsafe {
        let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, data.len().max(1)) else { return false };
        let p = GlobalLock(mem) as *mut u8;
        if p.is_null() {
            let _ = GlobalFree(Some(mem));
            return false;
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
        let _ = GlobalUnlock(mem);
        // En cas de succès, la mémoire appartient désormais au système.
        if SetClipboardData(fmt, Some(HANDLE(mem.0))).is_ok() {
            true
        } else {
            let _ = GlobalFree(Some(mem));
            false
        }
    }
}

/// Texte (CF_UNICODETEXT, UTF-16 terminé par un zéro).
pub fn set_text(s: &str) -> bool {
    let mut bytes: Vec<u8> = Vec::with_capacity(s.len() * 2 + 2);
    for u in s.encode_utf16().chain(std::iter::once(0)) {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    set(&[(CF_UNICODETEXT.0 as u32, bytes)])
}

/// Image : « PNG » (sans perte, lu par les navigateurs, Office, GIMP…) et
/// CF_DIB 24 bits pour tous les autres ; Windows en déduit CF_BITMAP.
pub fn set_image(rgba: &[u8], w: u32, h: u32, png: &[u8]) -> bool {
    let png_fmt = unsafe { RegisterClipboardFormatW(w!("PNG")) };
    let mut items = vec![(CF_DIB.0 as u32, dib24(rgba, w, h))];
    if png_fmt != 0 && !png.is_empty() {
        items.push((png_fmt, png.to_vec()));
    }
    set(&items)
}

/// BITMAPINFOHEADER + lignes BGR de bas en haut, alignées sur 4 octets.
fn dib24(rgba: &[u8], w: u32, h: u32) -> Vec<u8> {
    let (wu, hu) = (w as usize, h as usize);
    let stride = (wu * 3).div_ceil(4) * 4;
    let mut out = Vec::with_capacity(40 + stride * hu);
    let header: [u32; 10] = [40, w, h, 1 | (24 << 16), 0, (stride * hu) as u32, 2835, 2835, 0, 0];
    for v in header {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for y in (0..hu).rev() {
        let row = &rgba[y * wu * 4..(y + 1) * wu * 4];
        let start = out.len();
        for p in row.chunks_exact(4) {
            out.extend_from_slice(&[p[2], p[1], p[0]]);
        }
        out.resize(start + stride, 0);
    }
    out
}
