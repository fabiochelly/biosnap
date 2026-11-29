//! Frontal Windows : capture DXGI, couche plein écran Win32, presse-papiers
//! natif, OCR WinRT, toast, et un mode résident (`--daemon`) sur Impr. écran.
//!
//! Le dessin (draw.rs) et la barre (ui.rs) sont ceux de Linux, tels quels.

mod capture;
mod clipboard;
mod daemon;
mod ocr;
mod overlay;
mod toast;

use crate::draw::{self, TOOLS};
use crate::ui;
use ab_glyph::FontRef;
use overlay::{App, Finish, Init, Phase, State};
use std::path::PathBuf;
use std::time::Instant;
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Shell::{FOLDERID_Pictures, KF_FLAG_DEFAULT, SHGetKnownFolderPath, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, GetMessageW, MSG, SW_SHOWNORMAL, TranslateMessage};
use windows::core::{HSTRING, PCWSTR, w};

// ---------------------------------------------------------------- polices

/// Inter si elle est installée (variable, Medium), sinon Segoe UI Variable
/// (livrée avec Windows 11, même axe de graisse), sinon Segoe UI.
fn fonts() -> (Option<&'static FontRef<'static>>, Option<&'static FontRef<'static>>) {
    static F: std::sync::OnceLock<Option<FontRef<'static>>> = std::sync::OnceLock::new();
    let f = F.get_or_init(load_font).as_ref();
    (f, f)
}

fn load_font() -> Option<FontRef<'static>> {
    use ab_glyph::VariableFont;
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let candidates = [
        format!(r"{local}\Microsoft\Windows\Fonts\InterVariable.ttf"),
        format!(r"{windir}\Fonts\InterVariable.ttf"),
        format!(r"{windir}\Fonts\SegUIVar.ttf"),
        format!(r"{windir}\Fonts\segoeui.ttf"),
        format!(r"{windir}\Fonts\arial.ttf"),
    ];
    for p in candidates {
        let Ok(d) = std::fs::read(&p) else { continue };
        let d: &'static [u8] = Box::leak(d.into_boxed_slice());
        if let Ok(mut f) = FontRef::try_from_slice(d) {
            // Sans effet sur une police statique.
            f.set_variation(b"wght", 500.0);
            return Some(f);
        }
    }
    None
}

// ---------------------------------------------------------------- chemins

fn local_dir() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
    base.join("biosnap")
}

/// Fichier d'état : %LOCALAPPDATA%\biosnap\state.
fn state_path() -> PathBuf {
    local_dir().join("state")
}

fn parse_rgb(v: &str) -> Option<[u8; 3]> {
    let mut it = v.split(',').map(|x| x.trim().parse::<u8>().ok());
    Some([it.next()??, it.next()??, it.next()??])
}

fn load_state() -> State {
    let mut st = State::default();
    let Ok(txt) = std::fs::read_to_string(state_path()) else { return st };
    for line in txt.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        match k {
            "tool" => st.tool = v.chars().next().and_then(|c| TOOLS.iter().copied().find(|t| t.key() == c)),
            "color" => st.color = parse_rgb(v),
            "rainbow" => st.rainbow = v == "1",
            "hl_color" => st.hl_color = parse_rgb(v),
            "hl_rainbow" => st.hl_rainbow = v == "1",
            _ => {}
        }
    }
    st
}

fn save_state(app: &App) {
    let p = state_path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(p, app.state_text());
}

/// Dossier d'enregistrement : BIOSNAP_DIR, sinon le dossier Images de Windows.
fn pictures_dir() -> PathBuf {
    if let Ok(d) = std::env::var("BIOSNAP_DIR") {
        return PathBuf::from(d);
    }
    unsafe {
        if let Ok(p) = SHGetKnownFolderPath(&FOLDERID_Pictures, KF_FLAG_DEFAULT, None) {
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as *const _));
            if !s.is_empty() {
                return PathBuf::from(s);
            }
        }
    }
    let home = std::env::var("USERPROFILE").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join("Pictures")
}

fn save(png: &[u8]) -> std::io::Result<PathBuf> {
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

/// Même encodage que sous Linux : RGB 8 bits, compression rapide.
fn encode_png(rgba: &[u8], w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len() / 3);
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        enc.set_filter(png::FilterType::Sub);
        enc.set_adaptive_filter(png::AdaptiveFilterType::NonAdaptive);
        let mut wr = enc.write_header().expect("png header");
        let rgb: Vec<u8> = rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        wr.write_image_data(&rgb).expect("png data");
    }
    out
}

/// Chemin affiché dans le toast : le profil utilisateur abrégé en « ~ ».
fn short_path(p: &std::path::Path) -> String {
    let s = p.display().to_string();
    match std::env::var("USERPROFILE") {
        Ok(h) if !h.is_empty() && s.starts_with(&h) => format!("~{}", &s[h.len()..]),
        _ => s,
    }
}

fn open_url(url: &str) -> bool {
    unsafe {
        let r = ShellExecuteW(None, w!("open"), &HSTRING::from(url), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
        r.0 as isize > 32
    }
}

/// Un programme `lens-search` dans le PATH (.exe, .cmd, .bat), comme sous Linux.
fn find_lens_search() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        for ext in ["exe", "cmd", "bat"] {
            let p = dir.join(format!("lens-search.{ext}"));
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

// ---------------------------------------------------------------- instance unique

/// Mutex nommé, relâché à la fin du processus même s'il plante.
pub struct Lock(HANDLE);

impl Lock {
    fn take(name: PCWSTR) -> Option<Lock> {
        unsafe {
            let h = CreateMutexW(None, true, name).ok()?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                // Le mutex existe : tenu par une autre instance, ou relâché
                // par un démon qui ne capture pas (on le reprend alors).
                use windows::Win32::System::Threading::WaitForSingleObject;
                let r = WaitForSingleObject(h, 0).0;
                if r != 0 && r != 0x80 {
                    let _ = CloseHandle(h);
                    return None;
                }
            }
            Some(Lock(h))
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

fn capture_lock() -> Option<Lock> {
    Lock::take(w!("Local\\biosnap-capture"))
}

// ---------------------------------------------------------------- session

/// Icônes déjà rendues (démon) : on les garde d'une capture à l'autre.
pub struct Warm {
    icons: Option<(f32, ui::Icons)>,
}

/// Une capture complète : photo, édition, action de fin, toast.
/// `quit_after_toast` : le toast termine la boucle de messages (hors démon).
/// Rend vrai si un toast a été affiché.
fn session(t0: Instant, warm: &mut Warm, quit_after_toast: bool) -> bool {
    let debug = std::env::var_os("BIOSNAP_DEBUG").is_some();
    let log = |what: &str| {
        if debug {
            eprintln!("{:7.1} ms  {what}", t0.elapsed().as_secs_f64() * 1000.0);
        }
    };
    let Some(lock) = capture_lock() else { return false };
    if toast::dismiss() {
        // Le toast précédent ne doit pas figurer sur la photo.
        unsafe {
            let _ = windows::Win32::Graphics::Dwm::DwmFlush();
        }
    }
    let demo = std::env::var_os("BIOSNAP_DEMO").is_some();
    let mon = capture::monitor_under_cursor();
    let sf = mon.sf;
    let r = mon.rect;
    log(&format!("moniteur {}×{} en ({}, {}), échelle {sf}", r.right - r.left, r.bottom - r.top, r.left, r.top));
    // Polices, glyphes et icônes pendant la copie d'écran.
    let cached = warm.icons.take().filter(|(s, _)| *s == sf).map(|(_, i)| i);
    let warm_job = cached.is_none().then(|| {
        std::thread::spawn(move || match fonts().1 {
            Some(f) => ui::warm(f, sf),
            None => ui::Icons::new(ui::icon_px(sf), ui::hint_px(sf)),
        })
    });
    let Some(shot) = capture::grab(&mon, &log) else {
        log("capture impossible");
        return false;
    };
    log("capture prête");
    let wins = capture::windows_on(&mon, shot.w, shot.h);
    log(&format!("{} fenêtres", wins.len()));
    let app = App::new(Init {
        shot,
        wins,
        sf,
        ptr: mon.ptr,
        state: if demo { State::default() } else { load_state() },
        fonts: fonts(),
        warm_job,
        icons: cached,
        t0,
        debug,
        demo,
    });
    let mut app = app;
    if let Some(p) = std::env::var_os("BIOSNAP_DEMO_FRAME") {
        // Diagnostic : l'image de la couche, peinte sans fenêtre, dans un PNG.
        if let Some(rgba) = app.paint_offscreen() {
            let (w, h) = app.size();
            let _ = std::fs::write(p, encode_png(&rgba, w, h));
        }
        return false;
    }
    let mut app = if app.exit { app } else { overlay::run(app, mon.rect) };
    log("couche fermée");
    if let Some(i) = app.take_icons() {
        warm.icons = Some((sf, i));
    }
    if !app.demo && app.phase == Phase::Editing {
        save_state(&app);
    }
    let Some(f) = app.finish else { return false };
    let font = fonts().1;
    let toast_at = |title: &str, body: &str| match font {
        Some(font) => toast::show(font, title, body, sf, mon.rect, quit_after_toast),
        None => false,
    };
    if let Finish::Color(c) = f {
        let hx = draw::hex(c);
        clipboard::set_text(&hx);
        drop(lock);
        return toast_at("Couleur copiée", &format!("{hx} · rgb({}, {}, {})", c[0], c[1], c[2]));
    }
    let Some((rgba, w, h)) = app.export(matches!(f, Finish::Ocr | Finish::Lens)) else { return false };
    let png = if f == Finish::Ocr { Vec::new() } else { encode_png(&rgba, w, h) };
    log("png encodé");
    let (title, body): (String, String) = match f {
        Finish::Copy => {
            if clipboard::set_image(&rgba, w, h, &png) {
                ("Image copiée".into(), String::new())
            } else {
                ("Presse-papiers indisponible".into(), String::new())
            }
        }
        Finish::Save => match save(&png) {
            Ok(path) => {
                clipboard::set_text(&path.display().to_string());
                ("Enregistrée, chemin copié".into(), short_path(&path))
            }
            Err(e) => ("Échec de l'enregistrement".into(), e.to_string()),
        },
        Finish::Lens => lens(&rgba, w, h, &png),
        Finish::Ocr => match ocr::ocr(&rgba, w, h, sf) {
            Some(text) => {
                clipboard::set_text(&text.replace('\n', "\r\n"));
                let preview: String = text.chars().take(90).collect();
                ("Texte copié".into(), preview.replace('\n', " "))
            }
            None => ("Aucun texte reconnu".into(), "module OCR de la langue installé ?".into()),
        },
        Finish::Color(_) => unreachable!(),
    };
    log("terminé");
    drop(lock);
    toast_at(&title, &body)
}

/// Google Lens. Avec un `lens-search` dans le PATH, même appel que sous
/// Linux ; sinon l'image va au presse-papiers et lens.google.com s'ouvre, où
/// Ctrl+V la colle (Lens refuse un envoi qui ne vient pas du navigateur).
fn lens(rgba: &[u8], w: u32, h: u32, png: &[u8]) -> (String, String) {
    if let Some(prog) = find_lens_search() {
        let path = std::env::temp_dir().join(format!("biosnap-lens-{}.png", std::process::id()));
        if std::fs::write(&path, png).is_ok() {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let ok = std::process::Command::new(&prog)
                .arg("--file")
                .arg(&path)
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
                .is_ok();
            if ok {
                return ("Recherche Google Lens".into(), "ouverture dans le navigateur".into());
            }
        }
    }
    clipboard::set_image(rgba, w, h, png);
    if open_url("https://lens.google.com/") {
        ("Google Lens : Ctrl+V dans la page".into(), "image copiée dans le presse-papiers".into())
    } else {
        ("Google Lens indisponible".into(), "image copiée dans le presse-papiers".into())
    }
}

/// Pompe les messages jusqu'à WM_QUIT (la fin du toast, hors démon).
fn pump_until_quit() {
    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// biosnap --debug-detect image.png x y [x y…] : rejoue le surligneur aimanté.
fn debug_detect(args: &[String]) {
    use tiny_skia::{IntSize, Pixmap};
    let Some(file) = args.first().and_then(|p| std::fs::File::open(p).ok()) else {
        eprintln!("biosnap --debug-detect image.png x y");
        return;
    };
    let mut dec = png::Decoder::new(file);
    dec.set_transformations(png::Transformations::EXPAND);
    let Ok(mut rd) = dec.read_info() else { return };
    let mut buf = vec![0; rd.output_buffer_size()];
    let Ok(info) = rd.next_frame(&mut buf) else { return };
    let ch = info.color_type.samples();
    let rgba: Vec<u8> = buf[..info.buffer_size()].chunks_exact(ch).flat_map(|p| [p[0], p[1], p[2], 255]).collect();
    let pm = Pixmap::from_vec(rgba, IntSize::from_wh(info.width, info.height).unwrap()).unwrap();
    for xy in args[1..].chunks(2) {
        let (Some(Ok(x)), Some(Ok(y))) = (xy.first().map(|v| v.parse::<f32>()), xy.get(1).map(|v| v.parse::<f32>())) else {
            continue;
        };
        println!("({x}, {y}) -> {:?}", draw::detect_row(&pm, x, y, 2.0));
        draw::debug_row(&pm, x, y, 2.0);
    }
}

fn attach_console() {
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

pub fn main() {
    let t0 = Instant::now();
    let args: Vec<String> = std::env::args().collect();
    if std::env::var_os("BIOSNAP_DEBUG").is_some() {
        attach_console();
    }
    if args.iter().any(|a| a == "-h" || a == "--help") {
        attach_console();
        println!(
            "biosnap [--daemon] [--after-launcher]\n\nCapture d'écran et annotation sur place.\n  \
             --daemon          reste en arrière-plan (icône de notification) et capture sur Impr. écran\n  \
             --after-launcher  attend la fermeture du menu Démarrer avant la photo\n  \
             BIOSNAP_DEBUG=1   affiche les temps de démarrage"
        );
        return;
    }
    if args.get(1).map(String::as_str) == Some("--debug-detect") {
        attach_console();
        debug_detect(&args[2..]);
        return;
    }
    // Pixels physiques partout : capture, fenêtre et pointeur au même repère.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    if args.iter().any(|a| a == "--daemon") {
        daemon::run();
        return;
    }
    if args.iter().any(|a| a == "--after-launcher") {
        // Pas d'équivalent des couches d'Hyprland : on laisse au menu
        // Démarrer le temps de se refermer.
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    let mut warm = Warm { icons: None };
    if session(t0, &mut warm, true) {
        pump_until_quit();
    }
}
