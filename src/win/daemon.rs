//! Mode résident : `biosnap --daemon` garde le processus chargé (polices,
//! icônes), prend la touche Impr. écran par RegisterHotKey et ouvre la
//! capture dans le processus, sans lancement de programme. Une icône dans la
//! zone de notification permet de capturer ou de quitter.

use super::{Lock, Warm, fonts, session};
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::time::Instant;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey, VK_SNAPSHOT};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
    DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, HICON, ICONINFO, MB_ICONWARNING, MB_OK, MF_SEPARATOR,
    MF_STRING, MSG, MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW,
    SetForegroundWindow, TPM_BOTTOMALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage,
    WINDOW_EX_STYLE, WM_APP, WM_CONTEXTMENU, WM_HOTKEY, WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSEXW, WS_POPUP,
};
use windows::core::{PCWSTR, w};

const HOTKEY_ID: i32 = 1;
/// Message de l'icône de notification.
const WM_TRAY: u32 = WM_APP + 1;
/// Demande de capture (clic sur l'icône ou menu).
const WM_SNAP: u32 = WM_APP + 2;
const CMD_SNAP: usize = 1;
const CMD_QUIT: usize = 2;

static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_TRAY {
            match (lp.0 & 0xFFFF) as u32 {
                WM_LBUTTONUP => {
                    let _ = PostMessageW(Some(hwnd), WM_SNAP, WPARAM(0), LPARAM(0));
                }
                WM_RBUTTONUP | WM_CONTEXTMENU => menu(hwnd),
                _ => {}
            }
            return LRESULT(0);
        }
        if msg != 0 && msg == TASKBAR_CREATED.load(Ordering::Relaxed) {
            // L'explorateur a redémarré : l'icône est à remettre.
            add_icon(hwnd);
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

unsafe fn menu(hwnd: HWND) {
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(m, MF_STRING, CMD_SNAP, w!("Capturer\tImpr. écran"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(m, MF_STRING, CMD_QUIT, w!("Quitter biosnap"));
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // Sans cela, le menu ne se ferme pas quand on clique ailleurs.
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, None, hwnd, None);
        let _ = DestroyMenu(m);
        match cmd.0 as usize {
            CMD_SNAP => {
                let _ = PostMessageW(Some(hwnd), WM_SNAP, WPARAM(0), LPARAM(0));
            }
            CMD_QUIT => PostQuitMessage(0),
            _ => {}
        }
    }
}

/// Icône de l'application (assets/biosnap.svg) en HICON 32 bits.
fn app_hicon(px: u32) -> Option<HICON> {
    let pm = crate::ui::app_icon(px)?;
    // BGRA prémultiplié → BGRA droit, comme l'attend une icône 32 bits.
    let mut bgra = Vec::with_capacity(pm.data().len());
    for p in pm.data().chunks_exact(4) {
        let a = p[3] as u32;
        let un = |c: u8| if a == 0 { 0 } else { ((c as u32 * 255 + a / 2) / a).min(255) as u8 };
        bgra.extend_from_slice(&[un(p[2]), un(p[1]), un(p[0]), p[3]]);
    }
    unsafe {
        let color = CreateBitmap(px as i32, px as i32, 1, 32, Some(bgra.as_ptr() as *const _));
        let mask_bits = vec![0u8; (px.div_ceil(16) * 2 * px) as usize];
        let mask = CreateBitmap(px as i32, px as i32, 1, 1, Some(mask_bits.as_ptr() as *const _));
        let info = ICONINFO { fIcon: true.into(), xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&info).ok();
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        icon
    }
}

/// HICON de la zone de notification (0 : aucun).
static ICON: AtomicIsize = AtomicIsize::new(0);

fn icon() -> Option<HICON> {
    let h = ICON.load(Ordering::Relaxed);
    (h != 0).then(|| HICON(h as *mut _))
}

fn tray_data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        ..Default::default()
    };
    if let Some(i) = icon() {
        nid.hIcon = i;
    }
    let tip: Vec<u16> = "biosnap — Impr. écran pour capturer".encode_utf16().collect();
    let n = tip.len().min(nid.szTip.len() - 1);
    nid.szTip[..n].copy_from_slice(&tip[..n]);
    nid
}

unsafe fn add_icon(hwnd: HWND) {
    unsafe {
        let nid = tray_data(hwnd);
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
    }
}

fn warn(text: &str) {
    unsafe {
        let _ = MessageBoxW(
            None,
            &windows::core::HSTRING::from(text),
            w!("biosnap"),
            MB_OK | MB_ICONWARNING,
        );
    }
}

pub fn run() {
    // Un seul démon par session.
    let Some(_daemon) = Lock::take(w!("Local\\biosnap-daemon")) else { return };
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc_),
            hInstance: hinst.into(),
            lpszClassName: w!("biosnap-daemon"),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        // Fenêtre cachée (pas « message-only » : elle doit recevoir TaskbarCreated).
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("biosnap-daemon"),
            w!("biosnap"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinst.into()),
            None,
        ) else {
            return;
        };
        TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);
        if RegisterHotKey(Some(hwnd), HOTKEY_ID, MOD_NOREPEAT, VK_SNAPSHOT.0 as u32).is_err() {
            warn(
                "La touche Impr. écran est déjà prise.\n\n\
                 Désactivez « Utiliser la touche Impr. écran pour ouvrir la capture d'écran » \
                 (Paramètres > Accessibilité > Clavier), puis relancez biosnap --daemon.",
            );
            let _ = DestroyWindow(hwnd);
            return;
        }
        let dpi_sf = super::capture::monitor_under_cursor().sf;
        if let Some(i) = app_hicon((16.0 * dpi_sf).round().max(16.0) as u32) {
            ICON.store(i.0 as isize, Ordering::Relaxed);
        }
        add_icon(hwnd);
        // Polices chargées d'avance : la première capture n'attend pas le disque.
        let _ = fonts();

        let mut warm = Warm { icons: None };
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let snap = (msg.message == WM_HOTKEY && msg.wParam.0 as i32 == HOTKEY_ID)
                || (msg.message == WM_SNAP && msg.hwnd == hwnd);
            if snap {
                // L'horloge part de l'appui, pas du lancement du démon.
                session(Instant::now(), &mut warm, false);
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = UnregisterHotKey(Some(hwnd), HOTKEY_ID);
        let nid = tray_data(hwnd);
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        if let Some(i) = icon() {
            let _ = DestroyIcon(i);
        }
        let _ = DestroyWindow(hwnd);
    }
}
