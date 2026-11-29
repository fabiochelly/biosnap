//! Capture du moniteur sous le pointeur : DXGI Desktop Duplication (copie
//! GPU), GDI en secours. Liste des fenêtres visibles, pour le clic.

use crate::draw::{IR, P};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
    D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device,
    ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_OUTDUPL_FRAME_INFO, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput, IDXGIOutput1,
    IDXGIResource,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GdiFlush, GetDC, GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromPoint, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_EXSTYLE, GetClassNameW, GetCursorPos, GetWindowLongW, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, WS_EX_TRANSPARENT,
};
use windows::core::{BOOL, Interface};

pub struct Monitor {
    pub handle: HMONITOR,
    /// Rectangle du moniteur sur le bureau virtuel, en pixels physiques.
    pub rect: RECT,
    /// Facteur d'échelle (DPI / 96).
    pub sf: f32,
    /// Pointeur, relatif au moniteur.
    pub ptr: P,
}

/// Photo en RGBA opaque, et sa version assombrie (fond de la sélection).
pub struct Shot {
    pub src: Vec<u8>,
    pub dim: Vec<u8>,
    pub w: u32,
    pub h: u32,
}

/// Moniteur sous le pointeur (l'équivalent du moniteur qui a le focus).
pub fn monitor_under_cursor() -> Monitor {
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let handle = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(handle, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let rect = mi.rcMonitor;
        Monitor {
            handle,
            rect,
            sf: dx.max(96) as f32 / 96.0,
            ptr: P { x: (pt.x - rect.left) as f32, y: (pt.y - rect.top) as f32 },
        }
    }
}

/// Convertit des pixels BGRA (ou BGRX) en RGBA opaque, plus la version
/// assombrie, en une passe répartie sur plusieurs cœurs.
fn convert(data: &[u8], w: usize, h: usize, stride: usize) -> Shot {
    let mut src = vec![0u8; w * h * 4];
    let mut dim = vec![0u8; w * h * 4];
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    let rows_per = h.div_ceil(threads).max(1);
    std::thread::scope(|sc| {
        for (k, (sc_chunk, dc_chunk)) in src.chunks_mut(rows_per * w * 4).zip(dim.chunks_mut(rows_per * w * 4)).enumerate() {
            sc.spawn(move || {
                let y0 = k * rows_per;
                for (r, (srow, drow)) in sc_chunk.chunks_exact_mut(w * 4).zip(dc_chunk.chunks_exact_mut(w * 4)).enumerate() {
                    let y = y0 + r;
                    let inp = &data[y * stride..y * stride + w * 4];
                    for ((s, d), i) in srow.chunks_exact_mut(4).zip(drow.chunks_exact_mut(4)).zip(inp.chunks_exact(4)) {
                        let (r8, g8, b8) = (i[2], i[1], i[0]);
                        s[0] = r8;
                        s[1] = g8;
                        s[2] = b8;
                        s[3] = 255;
                        // Même voile que sous Wayland (× 140/256).
                        d[0] = ((r8 as u16 * 140) >> 8) as u8;
                        d[1] = ((g8 as u16 * 140) >> 8) as u8;
                        d[2] = ((b8 as u16 * 140) >> 8) as u8;
                        d[3] = 255;
                    }
                }
            });
        }
    });
    Shot { src, dim, w: w as u32, h: h as u32 }
}

/// Photo du moniteur : DXGI d'abord, GDI si DXGI échoue (session distante,
/// écran tourné, pilote sans duplication…).
pub fn grab(m: &Monitor, log: &dyn Fn(&str)) -> Option<Shot> {
    if let Some(p) = std::env::var_os("BIOSNAP_FAKE_SHOT") {
        return fake(std::path::Path::new(&p));
    }
    match unsafe { dxgi(m, log) } {
        Ok(s) => return Some(s),
        Err(e) => log(&format!("DXGI indisponible ({e}), repli sur GDI")),
    }
    unsafe { gdi(m) }
}

/// Diagnostic (BIOSNAP_FAKE_SHOT=image.png) : une image PNG tient lieu de
/// photo, pour essayer l'édition sans écran réel (Wine sans affichage…).
fn fake(path: &std::path::Path) -> Option<Shot> {
    let mut dec = png::Decoder::new(std::fs::File::open(path).ok()?);
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut rd = dec.read_info().ok()?;
    let mut buf = vec![0; rd.output_buffer_size()];
    let info = rd.next_frame(&mut buf).ok()?;
    let ch = info.color_type.samples();
    let bgra: Vec<u8> = buf[..info.buffer_size()]
        .chunks_exact(ch)
        .flat_map(|p| if ch >= 3 { [p[2], p[1], p[0], 255] } else { [p[0], p[0], p[0], 255] })
        .collect();
    let (w, h) = (info.width as usize, info.height as usize);
    Some(convert(&bgra, w, h, w * 4))
}

unsafe fn dxgi(m: &Monitor, log: &dyn Fn(&str)) -> windows::core::Result<Shot> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        let mut i = 0;
        loop {
            // Fin de liste : DXGI_ERROR_NOT_FOUND, propagé (repli sur GDI).
            let adapter = factory.EnumAdapters1(i)?;
            i += 1;
            let mut j = 0;
            while let Ok(output) = adapter.EnumOutputs(j) {
                j += 1;
                let desc = output.GetDesc()?;
                if desc.Monitor != m.handle {
                    continue;
                }
                if desc.Rotation != DXGI_MODE_ROTATION_IDENTITY && desc.Rotation != DXGI_MODE_ROTATION_UNSPECIFIED {
                    // L'image dupliquée n'est pas tournée : GDI le fait pour nous.
                    return Err(windows::Win32::Foundation::E_NOTIMPL.into());
                }
                let (device, ctx) = device_for(&adapter, log)?;
                return duplicate(&device, &ctx, &output, log);
            }
        }
    }
}

type Device = (ID3D11Device, ID3D11DeviceContext);

thread_local! {
    /// Périphérique D3D11 gardé d'une capture à l'autre (démon), par carte
    /// graphique : sa création coûte plusieurs dizaines de millisecondes.
    static DEVICE: std::cell::RefCell<Option<(i64, Device)>> = const { std::cell::RefCell::new(None) };
}

unsafe fn device_for(adapter: &IDXGIAdapter1, log: &dyn Fn(&str)) -> windows::core::Result<Device> {
    use windows::Win32::Foundation::E_FAIL;
    unsafe {
        let luid = adapter.GetDesc1()?.AdapterLuid;
        let key = ((luid.HighPart as i64) << 32) | luid.LowPart as i64;
        let cached = DEVICE.with(|d| d.borrow().as_ref().filter(|(k, _)| *k == key).map(|(_, dev)| dev.clone()));
        if let Some(dev) = cached {
            // Pilote mis à jour, carte réinitialisée… : on en refait un.
            if dev.0.GetDeviceRemovedReason().is_ok() {
                log("capture : périphérique D3D11 réutilisé");
                return Ok(dev);
            }
        }
        let mut device: Option<ID3D11Device> = None;
        let mut ctx: Option<ID3D11DeviceContext> = None;
        D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            Default::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut ctx),
        )?;
        let (Some(device), Some(ctx)) = (device, ctx) else { return Err(E_FAIL.into()) };
        log("capture : périphérique D3D11 prêt");
        DEVICE.with(|d| *d.borrow_mut() = Some((key, (device.clone(), ctx.clone()))));
        Ok((device, ctx))
    }
}

unsafe fn duplicate(device: &ID3D11Device, ctx: &ID3D11DeviceContext, output: &IDXGIOutput, log: &dyn Fn(&str)) -> windows::core::Result<Shot> {
    use windows::Win32::Foundation::E_FAIL;
    unsafe {
        let out1: IDXGIOutput1 = output.cast()?;
        let dup = out1.DuplicateOutput(device)?;
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut res: Option<IDXGIResource> = None;
        // La première image arrive d'ordinaire tout de suite ; une image sans
        // horodatage n'a que le pointeur, on en attend une vraie.
        let mut got = false;
        for timeout in [500, 100] {
            dup.AcquireNextFrame(timeout, &mut info, &mut res)?;
            if info.LastPresentTime != 0 {
                got = true;
                break;
            }
            res = None;
            let _ = dup.ReleaseFrame();
        }
        if !got {
            return Err(E_FAIL.into());
        }
        let tex: ID3D11Texture2D = res.take().ok_or(windows::core::Error::from(E_FAIL))?.cast()?;
        let mut d = D3D11_TEXTURE2D_DESC::default();
        tex.GetDesc(&mut d);
        if d.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
            let _ = dup.ReleaseFrame();
            return Err(E_FAIL.into());
        }
        let sd = D3D11_TEXTURE2D_DESC {
            Width: d.Width,
            Height: d.Height,
            MipLevels: 1,
            ArraySize: 1,
            Format: d.Format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut staging: Option<ID3D11Texture2D> = None;
        let made = device.CreateTexture2D(&sd, None, Some(&mut staging));
        let Some(staging) = staging.filter(|_| made.is_ok()) else {
            let _ = dup.ReleaseFrame();
            return Err(E_FAIL.into());
        };
        ctx.CopyResource(&staging, &tex);
        let _ = dup.ReleaseFrame();
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
        let (w, h, stride) = (d.Width as usize, d.Height as usize, map.RowPitch as usize);
        let data = std::slice::from_raw_parts(map.pData as *const u8, stride * h);
        log("capture : image copiée du GPU");
        let shot = convert(data, w, h, stride);
        ctx.Unmap(&staging, 0);
        Ok(shot)
    }
}

unsafe fn gdi(m: &Monitor) -> Option<Shot> {
    unsafe {
        let r = m.rect;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w <= 0 || h <= 0 {
            return None;
        }
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let shot = match CreateDIBSection(Some(screen), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(bmp) if !bits.is_null() => {
                let old = SelectObject(mem, bmp.into());
                let ok = BitBlt(mem, 0, 0, w, h, Some(screen), r.left, r.top, SRCCOPY).is_ok();
                let _ = GdiFlush();
                let shot = ok.then(|| {
                    let data = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize);
                    convert(data, w as usize, h as usize, w as usize * 4)
                });
                SelectObject(mem, old);
                let _ = DeleteObject(bmp.into());
                shot
            }
            _ => None,
        };
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        shot
    }
}

unsafe extern "system" fn collect(h: HWND, l: LPARAM) -> BOOL {
    unsafe {
        (*(l.0 as *mut Vec<HWND>)).push(h);
    }
    true.into()
}

/// Fenêtres visibles sur le moniteur, de la plus haute à la plus basse (ordre
/// Z d'EnumWindows), en pixels relatifs au moniteur. Bornes DWM : sans les
/// bordures invisibles de redimensionnement.
pub fn windows_on(m: &Monitor, w: u32, h: u32) -> Vec<IR> {
    let mut all: Vec<HWND> = Vec::new();
    let me = std::process::id();
    let screen = IR { x: 0, y: 0, w: w as i32, h: h as i32 };
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut all as *mut _ as isize));
        all.into_iter()
            .filter_map(|hw| {
                if !IsWindowVisible(hw).as_bool() || IsIconic(hw).as_bool() {
                    return None;
                }
                let mut pid = 0u32;
                GetWindowThreadProcessId(hw, Some(&mut pid));
                if pid == me {
                    return None;
                }
                // Fenêtres masquées par DWM (bureaux virtuels, applis suspendues).
                let mut cloaked = 0u32;
                let _ = DwmGetWindowAttribute(hw, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
                if cloaked != 0 {
                    return None;
                }
                // Calques transparents aux clics (surimpressions de jeux, etc.).
                if GetWindowLongW(hw, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT.0 != 0 {
                    return None;
                }
                let mut class = [0u16; 64];
                let n = GetClassNameW(hw, &mut class).max(0) as usize;
                let class = String::from_utf16_lossy(&class[..n]);
                if class == "Progman" || class == "WorkerW" {
                    return None; // le bureau lui-même
                }
                let mut r = RECT::default();
                if DwmGetWindowAttribute(hw, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32)
                    .is_err()
                {
                    GetWindowRect(hw, &mut r).ok()?;
                }
                IR { x: r.left - m.rect.left, y: r.top - m.rect.top, w: r.right - r.left, h: r.bottom - r.top }
                    .intersect(screen)
                    .filter(|r| r.w >= 2 && r.h >= 2)
            })
            .collect()
    }
}
