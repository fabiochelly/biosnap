//! Toast maison de 1,2 s en haut à droite du moniteur : fenêtre « layered »
//! sans clavier ni souris, même carte que sous Wayland (ui::draw_toast).

use ab_glyph::FontRef;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use tiny_skia::Pixmap;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC,
    CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, KillTimer, PostQuitMessage, RegisterClassExW, SW_SHOWNOACTIVATE,
    SetTimer, ShowWindow, ULW_ALPHA, UpdateLayeredWindow, WM_DESTROY, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::w;

/// Toast affiché en ce moment (0 : aucun).
static CURRENT: AtomicIsize = AtomicIsize::new(0);
/// Hors démon : la fin du toast termine la boucle de messages.
static QUIT_AFTER: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_TIMER => {
                let _ = KillTimer(Some(hwnd), 1);
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                let _ = CURRENT.compare_exchange(hwnd.0 as isize, 0, Ordering::SeqCst, Ordering::SeqCst);
                if QUIT_AFTER.load(Ordering::SeqCst) {
                    PostQuitMessage(0);
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/// Retire le toast en cours, s'il y en a un (avant une nouvelle capture).
pub fn dismiss() -> bool {
    let h = CURRENT.swap(0, Ordering::SeqCst);
    if h != 0 {
        unsafe {
            let _ = DestroyWindow(HWND(h as *mut _));
        }
    }
    h != 0
}

/// Affiche la carte sur le moniteur `mon` et rend la main tout de suite ; la
/// fenêtre se détruit seule après 1,2 s. `quit_after` : poster WM_QUIT à la
/// fin (lancement unique, la boucle de messages s'arrête alors).
pub fn show(font: &FontRef<'static>, title: &str, body: &str, sf: f32, mon: RECT, quit_after: bool) -> bool {
    dismiss();
    let (pw, ph) = crate::ui::toast_size(font, title, body, sf);
    let Some(mut pm) = Pixmap::new(pw, ph) else { return false };
    crate::ui::draw_toast(&mut pm.as_mut(), font, title, body, sf);
    unsafe {
        static ONCE: std::sync::Once = std::sync::Once::new();
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        ONCE.call_once(|| {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(proc_),
                hInstance: hinst.into(),
                lpszClassName: w!("biosnap-toast"),
                ..Default::default()
            };
            RegisterClassExW(&wc);
        });
        let m = (14.0 * sf).round() as i32;
        let (x, y) = (mon.right - pw as i32 - m, mon.top + m);
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
            w!("biosnap-toast"),
            w!("biosnap"),
            WS_POPUP,
            x,
            y,
            pw as i32,
            ph as i32,
            None,
            None,
            Some(hinst.into()),
            None,
        ) else {
            return false;
        };
        // Section DIB 32 bits en BGRA prémultiplié, comme l'attend UpdateLayeredWindow.
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: pw as i32,
                biHeight: -(ph as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = CreateCompatibleDC(None);
        let mut bits = std::ptr::null_mut();
        let Ok(bmp) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(dc);
            let _ = DestroyWindow(hwnd);
            return false;
        };
        let dst = std::slice::from_raw_parts_mut(bits as *mut u8, (pw * ph * 4) as usize);
        for (d, s) in dst.chunks_exact_mut(4).zip(pm.data().chunks_exact(4)) {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
            d[3] = s[3];
        }
        let old = SelectObject(dc, bmp.into());
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let size = SIZE { cx: pw as i32, cy: ph as i32 };
        let src = POINT { x: 0, y: 0 };
        let pos = POINT { x, y };
        let _ = UpdateLayeredWindow(
            hwnd,
            None,
            Some(&pos),
            Some(&size),
            Some(dc),
            Some(&src),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
        SelectObject(dc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        QUIT_AFTER.store(quit_after, Ordering::SeqCst);
        CURRENT.store(hwnd.0 as isize, Ordering::SeqCst);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetTimer(Some(hwnd), 1, 1200, None);
        true
    }
}
