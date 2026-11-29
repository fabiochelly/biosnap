//! Couche plein écran de Windows : une fenêtre popup au-dessus de tout, qui
//! couvre le moniteur photographié. Mêmes phases, mêmes outils, même dessin
//! (draw.rs, ui.rs) que le frontal Wayland ; seule l'entrée et l'affichage
//! (GDI) changent.
//!
//! La logique d'édition reprend celle de `main.rs` presque mot pour mot : le
//! frontal Wayland y est mêlé à l'état, et il ne devait pas bouger.

use super::capture::Shot;
use crate::draw::{self, Ann, IR, P, TOOLS, Tool};
use crate::ui::{self, Hit};
use ab_glyph::FontRef;
use std::time::Instant;
use tiny_skia::{IntSize, Pixmap, PixmapMut};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, EndPaint, GdiFlush, HBITMAP, HDC, HGDIOBJ, InvalidateRect, PAINTSTRUCT, SRCCOPY,
    SelectObject, UpdateWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_ESCAPE,
    VK_CAPITAL, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LWIN, VK_MENU, VK_NUMPAD0, VK_RCONTROL, VK_RMENU, VK_RWIN, VK_NUMPAD9, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA,
    GetMessageW, GetWindowLongPtrW, HTCLIENT, IDC_ARROW, IDC_CROSS, IDC_IBEAM, IDC_SIZENESW, IDC_SIZENWSE,
    LoadCursorW, MSG, PostMessageW, RegisterClassExW, SW_SHOW, SetCursor, SetForegroundWindow, SetWindowLongPtrW, ShowWindow,
    TranslateMessage, WM_CHAR, WM_CLOSE, WM_ERASEBKGND, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN,
    WM_APP, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_RBUTTONDOWN, WM_SETCURSOR, WNDCLASSEXW,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, w};

/// Gris des bandes ajoutées quand le cadre grandit.
const MAT: [u8; 3] = [52, 52, 58];

#[derive(PartialEq, Eq, Clone, Copy)]
pub enum Phase {
    Selecting,
    Editing,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Finish {
    Copy,
    Save,
    Ocr,
    /// Envoi de la zone (sans annotations) à Google Lens.
    Lens,
    /// Pipette : couleur choisie, copiée en hexadécimal.
    Color([u8; 3]),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Btn {
    Left,
    Right,
}

/// Touches dont le sens ne dépend pas de la disposition du clavier.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Key {
    Esc,
    Enter,
    Space,
    Back,
    Delete,
    Up,
    Down,
    Left,
    Right,
    Other,
}

#[derive(Default, Clone, Copy)]
struct Mods {
    shift: bool,
    ctrl: bool,
}

struct Imgs {
    /// Photo de l'écran ; la sélection y est réécrite à chaque coupe.
    source: Pixmap,
    dimmed: Pixmap,
    /// Photo floutée (calculée en arrière-plan) : couronne de la visée.
    blurred: Option<Pixmap>,
    /// Source + flous/pixels validés (recalculé seulement quand ils changent).
    cache: Option<Pixmap>,
    /// Image composée de la sélection.
    work: Option<Pixmap>,
}

/// État avant une coupe, pour l'annuler.
struct Snapshot {
    sel: IR,
    orig: IR,
    crop: Vec<u8>,
    anns: Vec<Ann>,
}

/// Image de la fenêtre : une section DIB, peinte directement par tiny-skia.
struct Dib {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
}

/// État retenu d'une capture à l'autre : outil, couleurs (arc-en-ciel compris).
#[derive(Default)]
pub struct State {
    pub tool: Option<Tool>,
    pub color: Option<[u8; 3]>,
    pub rainbow: bool,
    pub hl_color: Option<[u8; 3]>,
    pub hl_rainbow: bool,
}

/// Message envoyé à la fenêtre quand le fond flou est prêt.
const WM_BLUR_READY: u32 = WM_APP + 1;

pub struct App {
    hwnd: HWND,
    /// Fond flouté calculé en arrière-plan (photo floue, version assombrie).
    bg_blur: Option<std::sync::mpsc::Receiver<(Pixmap, Pixmap)>>,
    dib: Option<Dib>,
    dirty: bool,
    pub exit: bool,

    pub phase: Phase,
    imgs: Imgs,
    w: u32,
    h: u32,
    pub sf: f32,
    wins: Vec<IR>,
    font: Option<&'static FontRef<'static>>,
    font_ui: Option<&'static FontRef<'static>>,
    warm_job: Option<std::thread::JoinHandle<ui::Icons>>,
    icons: Option<ui::Icons>,

    ptr: P,
    pressed: bool,
    press_at: P,
    dragging: bool,
    sel: Option<IR>,
    anns: Vec<Ann>,
    redo: Vec<Ann>,
    snaps: Vec<Snapshot>,
    current: Option<Ann>,
    text: Option<Ann>,
    last_live: bool,
    tool: Tool,
    sizes: [f32; TOOLS.len()],
    color: [u8; 3],
    hl_color: [u8; 3],
    rainbow: bool,
    hl_rainbow: bool,
    bar_hits: Vec<([f32; 4], Hit)>,
    bar_rect: Option<[f32; 4]>,
    hover_hit: Option<Hit>,
    hl_snap: bool,
    hover_row: Option<(f32, f32)>,
    mods: Mods,
    scroll_acc: i32,
    /// Moitié haute d'une paire UTF-16 reçue par WM_CHAR.
    surrogate: Option<u16>,
    cache_dirty: bool,
    pub finish: Option<Finish>,
    t0: Instant,
    debug: bool,
    pub demo: bool,
    first_frame: bool,
    resizing: Option<(usize, P)>,
    hover_corner: Option<usize>,
    tool_before_pipette: Tool,
}

fn ti(t: Tool) -> usize {
    TOOLS.iter().position(|x| *x == t).unwrap()
}

/// Copie un rectangle entre deux images RGBA de même largeur.
fn copy_rect(src: &[u8], dst: &mut [u8], width: u32, r: IR) {
    let w = width as usize;
    let (x, rw) = (r.x as usize, r.w as usize);
    for row in r.y as usize..(r.y + r.h) as usize {
        let i = (row * w + x) * 4;
        dst[i..i + rw * 4].copy_from_slice(&src[i..i + rw * 4]);
    }
}

fn crop(src: &Pixmap, r: IR) -> Vec<u8> {
    let w = src.width() as usize;
    let mut out = Vec::with_capacity((r.w * r.h * 4) as usize);
    for row in r.y as usize..(r.y + r.h) as usize {
        let i = (row * w + r.x as usize) * 4;
        out.extend_from_slice(&src.data()[i..i + r.w as usize * 4]);
    }
    out
}

fn paste(dst: &mut Pixmap, r: IR, data: &[u8]) {
    let w = dst.width() as usize;
    let rw = r.w as usize * 4;
    for (k, row) in (r.y as usize..(r.y + r.h) as usize).enumerate() {
        let i = (row * w + r.x as usize) * 4;
        dst.data_mut()[i..i + rw].copy_from_slice(&data[k * rw..(k + 1) * rw]);
    }
}

/// Tout ce qu'il faut pour peindre une image, extrait de l'état.
struct FrameCtx<'a> {
    phase: Phase,
    hover: Option<IR>,
    dragging: bool,
    sel: Option<IR>,
    cut: Option<&'a Ann>,
    hot_corner: Option<usize>,
    eyedrop: Option<(P, f32)>,
    loupe: Option<&'a Ann>,
    ghost: Option<(P, f32, [u8; 3], String, bool)>,
    font: Option<&'a FontRef<'static>>,
    ibeam: Option<(f32, (f32, f32), [u8; 3])>,
    bar: Option<(ui::Bar, f32, f32)>,
    icons: Option<&'a ui::Icons>,
    font_ui: Option<&'a FontRef<'static>>,
    sf: f32,
}

fn paint_frame(pm: &mut PixmapMut, imgs: &Imgs, c: &FrameCtx) -> Vec<([f32; 4], Hit)> {
    let sf = c.sf;
    let width = imgs.source.width();
    pm.data_mut().copy_from_slice(imgs.dimmed.data());
    match c.phase {
        Phase::Selecting => {
            if let Some(r) = c.hover {
                copy_rect(imgs.source.data(), pm.data_mut(), width, r);
                draw::draw_reflex(pm, r, sf, imgs.blurred.as_ref());
                draw::stroke_rect(pm, r, sf, None);
                if c.dragging {
                    if let Some(f) = c.font_ui {
                        let label = format!("{} × {}", r.w, r.h);
                        let (x, y) = ((r.x + r.w) as f32 + 6.0 * sf, (r.y + r.h) as f32 + 6.0 * sf);
                        draw::label_at(pm, f, sf, x, y, &label);
                    }
                }
            }
            if let Some(f) = c.font_ui {
                ui::draw_hint(pm, f, c.icons, sf);
            }
        }
        Phase::Editing => {
            if let (Some(s), Some(work)) = (c.sel, imgs.work.as_ref()) {
                copy_rect(work.data(), pm.data_mut(), width, s);
                draw::stroke_rect(pm, s, sf, c.hot_corner);
                if let Some(cut) = c.cut {
                    draw::draw_cut_preview(pm, cut, s, sf);
                }
                if let Some(l) = c.loupe {
                    draw::draw_loupe_preview(pm, l, sf);
                }
                if let Some((p, d, col, t, rb)) = c.ghost.as_ref() {
                    draw::draw_number_ghost(pm, *p, *d, *col, t, c.font, sf, *rb);
                }
            }
            if let Some((x, row, col)) = c.ibeam {
                draw::draw_ibeam(pm, x, row, col, sf);
            }
            if let Some((p, zoom)) = c.eyedrop {
                draw::draw_eyedropper(pm, &imgs.source, p, zoom, sf, c.font_ui);
            }
            if let (Some((bar, x, y)), Some(f), Some(icons)) = (c.bar.as_ref(), c.font_ui, c.icons) {
                return ui::draw_bar(pm, f, icons, bar, *x, *y, sf);
            }
        }
    }
    Vec::new()
}

/// Ce qu'il faut pour ouvrir la couche.
pub struct Init {
    pub shot: Shot,
    /// Fenêtres visibles, en pixels de la capture, de la plus haute à la plus basse.
    pub wins: Vec<IR>,
    pub sf: f32,
    pub ptr: P,
    pub state: State,
    pub fonts: (Option<&'static FontRef<'static>>, Option<&'static FontRef<'static>>),
    pub warm_job: Option<std::thread::JoinHandle<ui::Icons>>,
    pub icons: Option<ui::Icons>,
    pub t0: Instant,
    pub debug: bool,
    pub demo: bool,
}

impl App {
    pub fn new(i: Init) -> App {
        let size = IntSize::from_wh(i.shot.w, i.shot.h).unwrap();
        let saved = i.state;
        let demo = i.demo;
        let mut app = App {
            hwnd: HWND::default(),
            bg_blur: None,
            dib: None,
            dirty: true,
            exit: false,
            phase: Phase::Selecting,
            imgs: Imgs {
                source: Pixmap::from_vec(i.shot.src, size).unwrap(),
                dimmed: Pixmap::from_vec(i.shot.dim, size).unwrap(),
                blurred: None,
                cache: None,
                work: None,
            },
            w: i.shot.w,
            h: i.shot.h,
            sf: i.sf,
            wins: i.wins,
            font: i.fonts.0,
            font_ui: i.fonts.1,
            warm_job: i.warm_job,
            icons: i.icons,
            ptr: i.ptr,
            pressed: false,
            press_at: P::default(),
            dragging: false,
            sel: None,
            anns: Vec::new(),
            redo: Vec::new(),
            snaps: Vec::new(),
            current: None,
            text: None,
            last_live: false,
            tool: if demo { Tool::Rect } else { saved.tool.unwrap_or(Tool::Rect) },
            sizes: TOOLS.map(|t| t.size_spec().0),
            color: saved.color.unwrap_or(draw::PALETTE[0]),
            hl_color: saved.hl_color.unwrap_or(draw::PALETTE[2]),
            rainbow: saved.rainbow,
            hl_rainbow: saved.hl_rainbow,
            bar_hits: Vec::new(),
            bar_rect: None,
            hover_hit: None,
            hl_snap: true,
            hover_row: None,
            mods: Mods::default(),
            scroll_acc: 0,
            surrogate: None,
            cache_dirty: true,
            finish: None,
            t0: i.t0,
            debug: i.debug,
            demo,
            first_frame: true,
            resizing: None,
            hover_corner: None,
            tool_before_pipette: Tool::Rect,
        };
        if app.demo {
            app.setup_demo();
        }
        app
    }

    pub fn log(&self, what: &str) {
        if self.debug {
            eprintln!("{:7.1} ms  {what}", self.t0.elapsed().as_secs_f64() * 1000.0);
        }
    }

    /// Icônes rendues pour ce facteur d'échelle, gardées par le démon.
    pub fn take_icons(&mut self) -> Option<ui::Icons> {
        self.icons.take()
    }

    fn screen(&self) -> IR {
        IR { x: 0, y: 0, w: self.w as i32, h: self.h as i32 }
    }

    fn request_redraw(&mut self) {
        self.dirty = true;
        if !self.hwnd.is_invalid() {
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
        }
    }

    fn hover_window(&self) -> Option<IR> {
        self.wins.iter().copied().find(|r| r.contains(self.ptr))
    }

    fn drag_rect(&self) -> Option<IR> {
        let (x0, y0) = (self.press_at.x.min(self.ptr.x), self.press_at.y.min(self.ptr.y));
        let (x1, y1) = (self.press_at.x.max(self.ptr.x), self.press_at.y.max(self.ptr.y));
        IR {
            x: x0.round() as i32,
            y: y0.round() as i32,
            w: (x1 - x0).round() as i32,
            h: (y1 - y0).round() as i32,
        }
        .intersect(self.screen())
    }

    fn size_of(&self, t: Tool) -> f32 {
        self.sizes[ti(t)]
    }

    fn color_of(&self, t: Tool) -> [u8; 3] {
        if t == Tool::Highlight { self.hl_color } else { self.color }
    }

    fn new_ann(&self, at: P) -> Ann {
        Ann {
            tool: self.tool,
            a: at,
            b: at,
            pts: vec![at],
            text: String::new(),
            color: self.color_of(self.tool),
            size: self.size_of(self.tool),
            constrain: self.mods.shift,
            row: None,
            rainbow: self.rainbow_of(self.tool),
        }
    }

    fn set_cursor(&self) {
        let text = self.phase == Phase::Editing && self.tool == Tool::Highlight && self.hl_snap;
        let corner = self.resizing.map(|(k, _)| k).or(self.hover_corner);
        let shape = if let Some(k) = corner {
            if k == 0 || k == 3 { IDC_SIZENWSE } else { IDC_SIZENESW }
        } else if self.over_bar() {
            IDC_ARROW
        } else if text {
            IDC_IBEAM
        } else {
            IDC_CROSS
        };
        unsafe {
            if let Ok(c) = LoadCursorW(None, shape) {
                SetCursor(Some(c));
            }
        }
    }

    // ------------------------------------------------------------ composition

    fn compose(&mut self, with_preview: bool) {
        let Some(sel) = self.sel else { return };
        let canvas = self.canvas(with_preview);
        let sf = self.sf;
        let imgs = &mut self.imgs;
        let width = imgs.source.width();
        if imgs.cache.is_none() {
            imgs.cache = Some(imgs.source.clone());
            imgs.work = Some(imgs.source.clone());
            self.cache_dirty = true;
        }
        let cache = imgs.cache.as_mut().unwrap();
        if self.cache_dirty {
            copy_rect(imgs.source.data(), cache.data_mut(), width, sel);
            let mut cm = cache.as_mut();
            for a in self.anns.iter().filter(|a| a.tool.pass() == 1) {
                draw::apply_pass1(&mut cm, a, sel, sf);
            }
            self.cache_dirty = false;
        }
        let work = imgs.work.as_mut().unwrap();
        if let Some(c) = canvas.filter(|c| *c != sel) {
            draw::fill_ir(&mut work.as_mut(), c, MAT);
        }
        copy_rect(cache.data(), work.data_mut(), width, sel);
        let mut wm = work.as_mut();
        let preview: Vec<&Ann> = if with_preview {
            self.current.iter().chain(self.text.iter()).collect()
        } else {
            Vec::new()
        };
        for p in preview.iter().filter(|a| a.tool.pass() == 1) {
            draw::apply_pass1(&mut wm, p, sel, sf);
        }
        let loupes: Vec<&Ann> = self.anns.iter().filter(|a| a.tool.pass() == 2).collect();
        draw::apply_loupes(&mut wm, sel, &loupes, sf);
        for a in self.anns.iter().filter(|a| a.tool.pass() == 3) {
            draw::draw_ann(&mut wm, a, sf, self.font, false);
        }
        for p in preview.iter().filter(|a| a.tool.pass() == 3) {
            let caret = self.text.as_ref().is_some_and(|t| std::ptr::eq(*p, t));
            draw::draw_ann(&mut wm, p, sf, self.font, caret);
        }
    }

    /// Cadre de l'image finale : la sélection, agrandie pour contenir les
    /// annotations qui débordent, avec 15 px de marge.
    fn canvas(&self, with_preview: bool) -> Option<IR> {
        let sel = self.sel?;
        let mut c = sel;
        let m = 15.0 * self.sf;
        let preview = with_preview.then(|| self.current.iter().chain(self.text.iter())).into_iter().flatten();
        for a in self.anns.iter().chain(preview) {
            let Some((x0, y0, x1, y1)) = draw::ann_extent(a, self.sf, self.font) else { continue };
            let inside = x0 >= sel.x as f32
                && y0 >= sel.y as f32
                && x1 <= (sel.x + sel.w) as f32
                && y1 <= (sel.y + sel.h) as f32;
            if !inside {
                let r = IR {
                    x: (x0 - m).floor() as i32,
                    y: (y0 - m).floor() as i32,
                    w: (x1 - x0 + 2.0 * m).ceil() as i32,
                    h: (y1 - y0 + 2.0 * m).ceil() as i32,
                };
                c = c.union(r);
            }
        }
        c.intersect(self.screen())
    }

    fn next_number(&self) -> usize {
        self.anns
            .iter()
            .chain(self.snaps.iter().flat_map(|s| s.anns.iter()))
            .filter(|x| x.tool == Tool::Number)
            .count()
            + 1
    }

    /// Coin du cadre sous le pointeur (0 haut-gauche, 1 haut-droit,
    /// 2 bas-gauche, 3 bas-droit), à 16 px près.
    fn corner_at(&self, p: P) -> Option<usize> {
        if self.phase != Phase::Editing || self.current.is_some() || self.text.is_some() {
            return None;
        }
        let c = self.canvas(true)?;
        let o = 2.5 * self.sf;
        let (x0, y0) = (c.x as f32 - o, c.y as f32 - o);
        let (x1, y1) = ((c.x + c.w) as f32 + o, (c.y + c.h) as f32 + o);
        let r = 16.0 * self.sf;
        [(x0, y0), (x1, y0), (x0, y1), (x1, y1)]
            .iter()
            .position(|(cx, cy)| (p.x - cx).abs() <= r && (p.y - cy).abs() <= r)
    }

    fn over_bar(&self) -> bool {
        self.phase == Phase::Editing
            && (self.hit_at(self.ptr).is_some()
                || self.bar_rect.is_some_and(|r| {
                    self.ptr.x >= r[0] && self.ptr.y >= r[1] && self.ptr.x < r[0] + r[2] && self.ptr.y < r[1] + r[3]
                }))
    }

    fn hit_at(&self, p: P) -> Option<Hit> {
        self.bar_hits
            .iter()
            .find(|(r, _)| p.x >= r[0] && p.y >= r[1] && p.x < r[0] + r[2] && p.y < r[1] + r[3])
            .map(|(_, h)| *h)
    }

    /// Barre sous la sélection s'il y a la place, sinon au-dessus, sinon en bas
    /// de l'écran (et en haut tant qu'on dessine près d'elle).
    fn bar_pos(&self, w: f32, h: f32) -> (f32, f32) {
        let sf = self.sf;
        let m = 14.0 * sf;
        let (sw, sh) = (self.w as f32, self.h as f32);
        let sel = self.canvas(true).unwrap_or(self.screen());
        let cx = sel.x as f32 + sel.w as f32 / 2.0;
        let x = (cx - w / 2.0).clamp(m, (sw - w - m).max(m));
        let below = (sel.y + sel.h) as f32 + m;
        if below + h <= sh - m {
            return (x, below);
        }
        let above = sel.y as f32 - m - h;
        if above >= m {
            return (x, above);
        }
        let y = sh - h - 2.0 * m;
        if self.current.is_some() && self.ptr.y > y - 30.0 * sf {
            return (x, 2.0 * m);
        }
        (x, y)
    }

    fn on_hit(&mut self, hit: Hit) {
        match hit {
            Hit::Tool(t) => self.select_tool(t),
            Hit::Color(i) => self.set_color(i),
            Hit::Wheel => self.set_rainbow(),
            Hit::Copy => self.finish(Finish::Copy),
            Hit::Save => self.finish(Finish::Save),
            Hit::Ocr => self.finish(Finish::Ocr),
            Hit::Lens => self.finish(Finish::Lens),
        }
    }

    fn select_tool(&mut self, t: Tool) {
        self.commit_text();
        if t == Tool::Pipette && self.tool != Tool::Pipette {
            self.tool_before_pipette = self.tool;
        }
        if t == Tool::Highlight && self.tool == Tool::Highlight {
            self.hl_snap = !self.hl_snap;
        }
        self.tool = t;
        self.last_live = false;
        self.hover_row = None;
        self.set_cursor();
    }

    /// Outil et taille que la molette modifie en ce moment.
    fn size_target(&self) -> (Tool, f32) {
        if let Some(c) = self.current.as_ref().or(self.text.as_ref()) {
            return (c.tool, c.size);
        }
        if self.last_live {
            if let Some(a) = self.anns.last() {
                return (a.tool, a.size);
            }
        }
        (self.tool, self.size_of(self.tool))
    }

    /// Peint l'image dans la section DIB (tiny-skia y écrit en RGBA, puis
    /// rouge et bleu sont échangés pour GDI, qui attend du BGRA).
    fn render(&mut self) {
        let Some(bits) = self.dib.as_ref().map(|d| d.bits) else { return };
        if self.phase == Phase::Editing {
            self.compose(true);
        }
        let ibeam = match (self.phase, self.tool, &self.current, self.hover_row) {
            (Phase::Editing, Tool::Highlight, None, Some(row)) if self.hl_snap && self.text.is_none() => {
                Some((self.ptr.x, row, self.color_of(Tool::Highlight)))
            }
            _ => None,
        };
        if self.icons.is_none() {
            self.icons = self.warm_job.take().and_then(|j| j.join().ok());
            if self.icons.is_none() {
                self.icons = Some(ui::Icons::new(ui::icon_px(self.sf), ui::hint_px(self.sf)));
            }
            self.log("icônes prêtes");
        }
        let bar = match (self.phase, self.font_ui) {
            (Phase::Editing, Some(_)) => {
                let b = ui::Bar {
                    tool: self.tool,
                    hl_snap: self.hl_snap,
                    target: self.size_target(),
                    colors: TOOLS.iter().map(|t| t.default_color()).collect(),
                    draw_color: self.color_of(self.size_target().0),
                    hover: self.hover_hit,
                    editing_text: self.text.is_some(),
                    rainbow: self.rainbow_of(self.size_target().0),
                };
                let (bw, bh) = ui::bar_size(self.sf);
                let (x, y) = self.bar_pos(bw, bh);
                Some((b, x, y, bw, bh))
            }
            _ => None,
        };
        let bar_rect = bar.as_ref().map(|(_, x, y, w, h)| [*x, *y, *w, *h]);
        let ctx = FrameCtx {
            phase: self.phase,
            hover: if self.dragging { self.drag_rect() } else { self.hover_window() },
            dragging: self.dragging,
            sel: self.canvas(true),
            cut: self.current.as_ref().filter(|c| c.tool == Tool::Cut),
            hot_corner: self.resizing.map(|(k, _)| k).or(self.hover_corner),
            eyedrop: (self.phase == Phase::Editing && self.tool == Tool::Pipette && !self.over_bar())
                .then(|| (self.ptr, self.size_of(Tool::Pipette))),
            loupe: self.current.as_ref().filter(|c| c.tool == Tool::Loupe),
            ghost: (self.phase == Phase::Editing
                && self.tool == Tool::Number
                && (self.current.is_none() || self.demo)
                && self.text.is_none()
                && !self.over_bar()
                && self.sel.is_some())
            .then(|| {
                (self.ptr, self.size_of(Tool::Number) * self.sf, self.color, self.next_number().to_string(), self.rainbow)
            }),
            font: self.font,
            ibeam,
            bar: bar.map(|(b, x, y, _, _)| (b, x, y)),
            icons: self.icons.as_ref(),
            font_ui: self.font_ui,
            sf: self.sf,
        };
        let n = self.w as usize * self.h as usize * 4;
        // SAFETY : la section DIB fait exactement w × h × 4 octets (32 bits,
        // lignes sans bourrage) et vit aussi longtemps que la fenêtre.
        let data = unsafe { std::slice::from_raw_parts_mut(bits, n) };
        unsafe {
            let _ = GdiFlush();
        }
        let t = Instant::now();
        let hits = {
            let mut pm = PixmapMut::from_bytes(data, self.w, self.h).unwrap();
            paint_frame(&mut pm, &self.imgs, &ctx)
        };
        drop(ctx);
        swap_rb(data, self.w as usize);
        if self.debug && self.first_frame {
            eprintln!("          peinture : {:.1} ms", t.elapsed().as_secs_f64() * 1000.0);
        }
        self.bar_hits = hits;
        self.bar_rect = bar_rect;
        self.dirty = false;
        if self.first_frame {
            self.first_frame = false;
            self.log("première image peinte");
        }
    }

    // ------------------------------------------------------------ actions

    fn enter_editing(&mut self, sel: IR) {
        self.sel = Some(sel);
        self.phase = Phase::Editing;
        self.cache_dirty = true;
        self.pressed = false;
        self.dragging = false;
        self.set_cursor();
        self.request_redraw();
    }

    fn commit_text(&mut self) {
        if let Some(t) = self.text.take() {
            if !t.is_degenerate(self.sf) {
                self.anns.push(t);
                self.redo.clear();
                self.last_live = true;
            }
        }
    }

    fn finish(&mut self, f: Finish) {
        self.commit_text();
        self.current = None;
        if self.sel.is_none() {
            self.sel = Some(self.screen());
        }
        self.finish = Some(f);
        self.exit = true;
    }

    fn undo(&mut self) {
        self.last_live = false;
        if let Some(a) = self.anns.pop() {
            if a.tool.pass() == 1 {
                self.cache_dirty = true;
            }
            self.redo.push(a);
        } else if let Some(s) = self.snaps.pop() {
            paste(&mut self.imgs.source, s.sel, &s.crop);
            self.sel = Some(s.orig);
            self.anns = s.anns;
            self.redo.clear();
            self.cache_dirty = true;
        }
    }

    fn redo_one(&mut self) {
        if let Some(a) = self.redo.pop() {
            if a.tool.pass() == 1 {
                self.cache_dirty = true;
            }
            self.anns.push(a);
        }
        self.last_live = false;
    }

    /// Retire une bande et referme l'image. Les annotations sont fusionnées
    /// dans l'image ; Ctrl+Z rétablit l'état d'avant.
    fn apply_cut(&mut self, cut: &Ann) {
        let Some(sel) = self.canvas(false) else { return };
        let Some((rows, lo, hi)) = draw::cut_band(cut, sel) else { return };
        self.compose(false);
        let imgs = &mut self.imgs;
        let before = crop(&imgs.source, sel);
        let flat = crop(imgs.work.as_ref().unwrap(), sel);
        let (sw, sh) = (sel.w as usize, sel.h as usize);
        let band = (hi - lo) as usize;
        let mut out = Vec::with_capacity(flat.len());
        let new_sel = if rows {
            let (a, b) = ((lo - sel.y) as usize, (hi - sel.y) as usize);
            for y in (0..a).chain(b..sh) {
                out.extend_from_slice(&flat[y * sw * 4..(y + 1) * sw * 4]);
            }
            IR { h: sel.h - band as i32, ..sel }
        } else {
            let (a, b) = ((lo - sel.x) as usize, (hi - sel.x) as usize);
            for y in 0..sh {
                let row = &flat[y * sw * 4..(y + 1) * sw * 4];
                out.extend_from_slice(&row[..a * 4]);
                out.extend_from_slice(&row[b * 4..]);
            }
            IR { w: sel.w - band as i32, ..sel }
        };
        paste(&mut imgs.source, new_sel, &out);
        let orig = self.sel.unwrap_or(sel);
        self.snaps.push(Snapshot { sel, orig, crop: before, anns: std::mem::take(&mut self.anns) });
        self.sel = Some(new_sel);
        self.redo.clear();
        self.last_live = false;
        self.cache_dirty = true;
    }

    fn adjust_size(&mut self, steps: f32) {
        let (tool, cur) = self.size_target();
        let (_, step, min, max) = tool.size_spec();
        let new = (cur + steps * step).clamp(min, max);
        if (new - cur).abs() < f32::EPSILON {
            return;
        }
        self.sizes[ti(tool)] = new;
        if let Some(c) = self.current.as_mut().or(self.text.as_mut()) {
            c.size = new;
        } else if self.last_live {
            if let Some(a) = self.anns.last_mut() {
                a.size = new;
                if a.tool.pass() == 1 {
                    self.cache_dirty = true;
                }
            }
        }
    }

    fn set_color(&mut self, i: usize) {
        self.set_rgb(draw::PALETTE[i]);
    }

    fn rainbow_of(&self, t: Tool) -> bool {
        if t == Tool::Highlight { self.hl_rainbow } else { self.rainbow }
    }

    fn set_rainbow(&mut self) {
        let tool = self.size_target().0;
        if matches!(tool, Tool::Blur | Tool::Pixel | Tool::Loupe | Tool::Cut | Tool::Pipette) {
            return;
        }
        if tool == Tool::Highlight {
            self.hl_rainbow = true;
        } else {
            self.rainbow = true;
        }
        if let Some(a) = self.current.as_mut().or(self.text.as_mut()) {
            a.rainbow = true;
        } else if self.last_live {
            if let Some(a) = self.anns.last_mut() {
                a.rainbow = true;
            }
        }
    }

    fn set_rgb(&mut self, c: [u8; 3]) {
        let tool = self.size_target().0;
        if matches!(tool, Tool::Blur | Tool::Pixel | Tool::Loupe | Tool::Cut | Tool::Pipette) {
            return;
        }
        if tool == Tool::Highlight {
            self.hl_color = c;
            self.hl_rainbow = false;
        } else {
            self.color = c;
            self.rainbow = false;
        }
        if let Some(a) = self.current.as_mut().or(self.text.as_mut()) {
            a.color = c;
            a.rainbow = false;
        } else if self.last_live {
            if let Some(a) = self.anns.last_mut() {
                a.color = c;
                a.rainbow = false;
            }
        }
    }

    /// Image finale de la sélection, en RGBA (sans aperçu ni curseur de texte).
    /// `raw` : la photo sans annotations (pour l'OCR et Lens).
    pub fn export(&mut self, raw: bool) -> Option<(Vec<u8>, u32, u32)> {
        let sel = if raw { self.sel? } else { self.canvas(false)? };
        if !raw {
            self.compose(false);
        }
        let imgs = &self.imgs;
        let src = if raw { &imgs.source } else { imgs.work.as_ref()? };
        Some((crop(src, sel), sel.w as u32, sel.h as u32))
    }

    /// Texte du fichier d'état (même format que sous Linux).
    pub fn state_text(&self) -> String {
        let rgb = |c: [u8; 3]| format!("{},{},{}", c[0], c[1], c[2]);
        format!(
            "tool={}\ncolor={}\nrainbow={}\nhl_color={}\nhl_rainbow={}\n",
            if self.tool == Tool::Pipette { self.tool_before_pipette.key() } else { self.tool.key() },
            rgb(self.color),
            self.rainbow as u8,
            rgb(self.hl_color),
            self.hl_rainbow as u8
        )
    }

    /// BIOSNAP_DEMO : une annotation de chaque sorte, sans clavier ni souris.
    fn setup_demo(&mut self) {
        let (w, h, sf) = (self.w as f32, self.h as f32, self.sf);
        let sel = IR {
            x: (w * 0.12) as i32,
            y: (h * 0.10) as i32,
            w: (w * 0.76) as i32,
            h: (h * 0.80) as i32,
        };
        self.sel = Some(sel);
        self.phase = Phase::Editing;
        let (x0, y0) = (sel.x as f32, sel.y as f32);
        let (sw, sh) = (sel.w as f32, sel.h as f32);
        let mut mk = |tool: Tool, a: (f32, f32), b: (f32, f32)| {
            self.tool = tool;
            let mut ann = self.new_ann(P { x: x0 + a.0 * sw, y: y0 + a.1 * sh });
            ann.b = P { x: x0 + b.0 * sw, y: y0 + b.1 * sh };
            ann
        };
        let mut v: Vec<Ann> = vec![
            mk(Tool::Rect, (0.04, 0.05), (0.30, 0.22)),
            mk(Tool::Ellipse, (0.36, 0.05), (0.62, 0.22)),
            mk(Tool::Arrow, (0.70, 0.30), (0.92, 0.08)),
            mk(Tool::Blur, (0.04, 0.30), (0.30, 0.48)),
            mk(Tool::Pixel, (0.36, 0.30), (0.62, 0.48)),
            mk(Tool::Loupe, (0.66, 0.55), (0.94, 0.85)),
        ];
        for (k, (fx, fy)) in [(0.33, 0.12), (0.64, 0.12), (0.92, 0.30)].iter().enumerate() {
            let mut n = mk(Tool::Number, (*fx, *fy), (*fx, *fy));
            n.text = (k + 1).to_string();
            v.push(n);
        }
        let mut t = mk(Tool::Text, (0.05, 0.58), (0.05, 0.58));
        t.text = "Texte annoté — été".into();
        v.push(t);
        self.anns = v;
        let mut found = None;
        'scan: for fy in [0.70, 0.75, 0.80, 0.66, 0.90, 0.62] {
            for fx in [0.15, 0.25, 0.35, 0.45] {
                let p = P { x: x0 + fx * sw, y: y0 + fy * sh };
                if let Some(row) = draw::detect_row(&self.imgs.source, p.x, p.y, sf) {
                    found = Some((p, row));
                    break 'scan;
                }
            }
        }
        if let Some((p, row)) = found {
            self.tool = Tool::Highlight;
            let mut a = self.new_ann(p);
            a.row = Some(row);
            let (ex0, ex1) = draw::ink_extent(&self.imgs.source, row, p.x - 40.0 * sf, p.x + 220.0 * sf, sf)
                .unwrap_or((p.x, p.x + 200.0 * sf));
            a.a.x = ex0;
            a.b.x = ex1;
            self.log(&format!("demo : ligne détectée {row:?}"));
            self.anns.push(a);
        } else {
            self.log("demo : aucune ligne de texte détectée");
        }
        self.tool = Tool::Rect;
        self.cache_dirty = true;
        match std::env::var("BIOSNAP_DEMO_FINISH").as_deref() {
            Ok("copy") => self.finish(Finish::Copy),
            Ok("save") => self.finish(Finish::Save),
            Ok("ocr") => self.finish(Finish::Ocr),
            Ok("lens") => self.finish(Finish::Lens),
            Ok("color") => {
                let c = draw::pixel_at(&self.imgs.source, P { x: x0 + 10.0, y: y0 + 10.0 });
                self.finish(Finish::Color(c));
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------ clavier

    fn read_mods(&mut self) {
        unsafe {
            let down = |vk: VIRTUAL_KEY| GetKeyState(vk.0 as i32) < 0;
            // AltGr arrive comme Ctrl+Alt : ce n'est pas un raccourci Ctrl.
            self.mods = Mods { shift: down(VK_SHIFT), ctrl: down(VK_CONTROL) && !down(VK_MENU) };
        }
    }

    fn on_shift(&mut self) {
        self.read_mods();
        let shift = self.mods.shift;
        if let Some(c) = self.current.as_mut() {
            c.constrain = shift;
            self.request_redraw();
        }
    }

    /// Touche enfoncée. Le texte saisi arrive à part, par WM_CHAR (`on_char`).
    fn on_key(&mut self, key: Key, ch: Option<char>, scan: u32) {
        let (ctrl, shift) = (self.mods.ctrl, self.mods.shift);
        let enter = key == Key::Enter;

        // Saisie de texte : le clavier va au texte.
        if self.text.is_some() && !ctrl {
            let t = self.text.as_mut().unwrap();
            if key == Key::Esc || (enter && !shift) {
                self.commit_text();
            } else if enter {
                t.text.push('\n');
            } else if key == Key::Back {
                t.text.pop();
            } else {
                return; // le caractère suit par WM_CHAR
            }
            self.request_redraw();
            return;
        }
        if self.text.is_some() {
            self.commit_text();
        }

        if self.phase == Phase::Selecting {
            let full = self.screen();
            if key == Key::Esc {
                self.exit = true;
            } else if key == Key::Space {
                self.enter_editing(full);
            } else if enter || (ctrl && ch == Some('c')) {
                self.finish(Finish::Copy);
            } else if ch == Some('s') {
                self.finish(Finish::Save);
            } else if ch == Some('o') {
                self.finish(Finish::Ocr);
            } else if ch == Some('g') {
                self.finish(Finish::Lens);
            } else if ch == Some('i') {
                self.enter_editing(full);
                self.select_tool(Tool::Pipette);
            }
            return;
        }

        // Rangée des chiffres par code physique : en AZERTY, « 1 » donne « & ».
        // Les codes de balayage PC (2 à 11) sont ceux d'evdev.
        let digit = match scan {
            2..=10 => Some((scan - 2) as usize),
            _ => ch.and_then(|c| c.to_digit(10)).filter(|d| (1..=9).contains(d)).map(|d| d as usize - 1),
        };
        if key == Key::Esc {
            if self.current.take().is_none() {
                self.exit = true;
            }
        } else if enter || (ctrl && ch == Some('c')) {
            self.finish(Finish::Copy);
        } else if ch == Some('s') {
            self.finish(Finish::Save);
        } else if ctrl && (ch == Some('y') || (ch == Some('z') && shift)) {
            self.redo_one();
        } else if ctrl && ch == Some('z') {
            self.undo();
        } else if ctrl {
            return;
        } else if key == Key::Back || key == Key::Delete {
            self.undo();
        } else if ch == Some('o') {
            self.finish(Finish::Ocr);
        } else if ch == Some('g') {
            self.finish(Finish::Lens);
        } else if key == Key::Up || key == Key::Right {
            self.adjust_size(1.0);
        } else if key == Key::Down || key == Key::Left {
            self.adjust_size(-1.0);
        } else if scan == 11 || ch == Some('0') {
            self.set_rainbow();
        } else if let Some(d) = digit.filter(|d| *d < draw::PALETTE.len()) {
            self.set_color(d);
        } else if let Some(t) = TOOLS.iter().find(|t| Some(t.key()) == ch) {
            self.select_tool(*t);
        } else {
            return;
        }
        self.request_redraw();
    }

    /// Caractère traduit par Windows (disposition, touches mortes, AltGr).
    fn on_char(&mut self, unit: u16) {
        let c = if (0xD800..0xDC00).contains(&unit) {
            self.surrogate = Some(unit);
            return;
        } else if (0xDC00..0xE000).contains(&unit) {
            let Some(hi) = self.surrogate.take() else { return };
            char::decode_utf16([hi, unit]).next().and_then(|r| r.ok())
        } else {
            self.surrogate = None;
            char::from_u32(unit as u32)
        };
        let Some(c) = c else { return };
        if c.is_control() || self.mods.ctrl {
            return;
        }
        if let Some(t) = self.text.as_mut() {
            t.text.push(c);
            self.request_redraw();
        }
    }

    // ------------------------------------------------------------ souris

    fn on_wheel(&mut self, delta: i32) {
        // Molettes haute résolution : on cumule jusqu'au cran (120).
        self.scroll_acc += delta;
        let steps = self.scroll_acc / 120;
        self.scroll_acc -= steps * 120;
        if steps != 0 && self.phase == Phase::Editing {
            // Molette vers le haut : plus grand (comme sous Linux).
            self.adjust_size(steps as f32);
            self.request_redraw();
        }
    }

    fn on_motion(&mut self) {
        if let Some((_, anchor)) = self.resizing {
            let p = self.ptr;
            let r = IR {
                x: anchor.x.min(p.x).round() as i32,
                y: anchor.y.min(p.y).round() as i32,
                w: (anchor.x - p.x).abs().round().max(8.0) as i32,
                h: (anchor.y - p.y).abs().round().max(8.0) as i32,
            };
            if let Some(r) = r.intersect(self.screen()) {
                self.sel = Some(r);
                self.cache_dirty = true;
                self.request_redraw();
            }
            return;
        }
        let corner = if self.over_bar() { None } else { self.corner_at(self.ptr) };
        if corner != self.hover_corner {
            self.hover_corner = corner;
            self.set_cursor();
            self.request_redraw();
        }
        if corner.is_some() {
            return;
        }
        let hover = if self.current.is_none() { self.hit_at(self.ptr) } else { None };
        let over = self.over_bar();
        let bar_moved = hover != self.hover_hit || (over && self.hover_row.is_some());
        if hover != self.hover_hit {
            self.hover_hit = hover;
            self.set_cursor();
        }
        if over && self.current.is_none() {
            self.hover_row = None;
            if bar_moved {
                self.request_redraw();
            }
            return;
        }
        match self.phase {
            Phase::Selecting => {
                if self.pressed {
                    let (dx, dy) = (self.ptr.x - self.press_at.x, self.ptr.y - self.press_at.y);
                    if (dx * dx + dy * dy).sqrt() > 4.0 * self.sf {
                        self.dragging = true;
                    }
                }
                self.request_redraw();
            }
            Phase::Editing => {
                let p = self.ptr;
                let shift = self.mods.shift;
                if let Some(c) = self.current.as_mut() {
                    c.b = p;
                    c.constrain = shift;
                    if matches!(c.tool, Tool::Pen | Tool::Highlight) && c.row.is_none() {
                        let l = *c.pts.last().unwrap();
                        if (l.x - p.x).abs() + (l.y - p.y).abs() > 1.5 {
                            c.pts.push(p);
                        }
                    }
                    self.request_redraw();
                } else if self.tool == Tool::Highlight && self.hl_snap && self.text.is_none() {
                    let row = self
                        .sel
                        .filter(|s| s.contains(p))
                        .and_then(|_| draw::detect_row(&self.imgs.source, p.x, p.y, self.sf));
                    if row.is_some() || self.hover_row.is_some() || bar_moved {
                        self.hover_row = row;
                        self.request_redraw();
                    }
                } else if bar_moved || (matches!(self.tool, Tool::Number | Tool::Pipette) && self.text.is_none()) {
                    self.request_redraw();
                }
            }
        }
    }

    fn on_press(&mut self, button: Btn) {
        match (self.phase, button) {
            (Phase::Selecting, Btn::Left) => {
                self.pressed = true;
                self.press_at = self.ptr;
            }
            (Phase::Selecting, Btn::Right) => self.exit = true,
            (Phase::Editing, Btn::Left) if !self.over_bar() && self.corner_at(self.ptr).is_some() => {
                if let (Some(k), Some(s)) = (self.corner_at(self.ptr), self.sel) {
                    let (x0, y0, x1, y1) = (s.x as f32, s.y as f32, (s.x + s.w) as f32, (s.y + s.h) as f32);
                    let anchor = match k {
                        0 => P { x: x1, y: y1 },
                        1 => P { x: x0, y: y1 },
                        2 => P { x: x1, y: y0 },
                        _ => P { x: x0, y: y0 },
                    };
                    self.commit_text();
                    self.resizing = Some((k, anchor));
                    self.last_live = false;
                }
            }
            (Phase::Editing, Btn::Left) if self.over_bar() => {
                if let Some(h) = self.hit_at(self.ptr) {
                    self.on_hit(h);
                }
                self.request_redraw();
            }
            (Phase::Editing, Btn::Left) if self.tool == Tool::Pipette => {
                let c = draw::pixel_at(&self.imgs.source, self.ptr);
                self.finish(Finish::Color(c));
            }
            (Phase::Editing, Btn::Left) => {
                self.commit_text();
                self.last_live = false;
                if self.tool == Tool::Text {
                    let size = self.size_of(Tool::Text) * self.sf;
                    let mut t = self.new_ann(P { x: self.ptr.x, y: self.ptr.y - size * 0.6 });
                    t.constrain = false;
                    self.text = Some(t);
                } else {
                    let mut a = self.new_ann(self.ptr);
                    if a.tool == Tool::Number {
                        a.text = self.next_number().to_string();
                    }
                    if a.tool == Tool::Highlight && self.hl_snap {
                        a.row = self
                            .hover_row
                            .or_else(|| draw::detect_row(&self.imgs.source, self.ptr.x, self.ptr.y, self.sf));
                    }
                    self.current = Some(a);
                }
                self.request_redraw();
            }
            (Phase::Editing, Btn::Right) => {
                if self.current.take().is_none() {
                    self.text = None;
                }
                self.request_redraw();
            }
        }
    }

    fn on_release(&mut self) {
        if self.resizing.take().is_some() {
            self.hover_corner = self.corner_at(self.ptr);
            self.set_cursor();
            self.request_redraw();
            return;
        }
        match self.phase {
            Phase::Selecting if self.pressed => {
                let sel = if self.dragging { self.drag_rect().filter(|r| r.w > 4 && r.h > 4) } else { None }
                    .or_else(|| (!self.dragging).then(|| self.hover_window()).flatten())
                    .unwrap_or_else(|| self.screen());
                self.enter_editing(sel);
            }
            Phase::Editing => {
                if let Some(mut c) = self.current.take() {
                    if c.tool == Tool::Cut {
                        self.apply_cut(&c);
                    } else if !c.is_degenerate(self.sf) {
                        if let Some(row) = c.row {
                            let (x0, x1) = (c.a.x.min(c.b.x), c.a.x.max(c.b.x));
                            let slack = 6.0 * self.sf;
                            if let Some((e0, e1)) =
                                draw::ink_extent(&self.imgs.source, row, x0 - slack, x1 + slack, self.sf)
                            {
                                c.a.x = e0.max(x0 - slack);
                                c.b.x = e1.min(x1 + slack);
                            }
                        }
                        if c.tool.pass() == 1 {
                            self.cache_dirty = true;
                        }
                        self.anns.push(c);
                        self.redo.clear();
                        self.last_live = true;
                    }
                }
                self.request_redraw();
            }
            _ => {}
        }
    }
}

/// RGBA → BGRA sur place, en parallèle au-delà de quelques mégapixels.
fn swap_rb(data: &mut [u8], width: usize) {
    let swap = |chunk: &mut [u8]| {
        for p in chunk.chunks_exact_mut(4) {
            p.swap(0, 2);
        }
    };
    let rows = data.len() / (width * 4).max(1);
    if rows * width < 2_000_000 {
        swap(data);
        return;
    }
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(4);
    let per = rows.div_ceil(threads) * width * 4;
    std::thread::scope(|sc| {
        for chunk in data.chunks_mut(per) {
            sc.spawn(move || swap(chunk));
        }
    });
}

// ---------------------------------------------------------------- fenêtre

const CLASS: PCWSTR = w!("biosnap-overlay");

fn register_class() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: CLASS,
            // Pas de pinceau de fond : rien n'est effacé avant la peinture.
            ..Default::default()
        };
        RegisterClassExW(&wc);
    });
}

fn lparam_xy(l: LPARAM) -> (i32, i32) {
    ((l.0 & 0xFFFF) as u16 as i16 as i32, ((l.0 >> 16) & 0xFFFF) as u16 as i16 as i32)
}

unsafe fn app_of(hwnd: HWND) -> *mut App {
    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let ptr = app_of(hwnd);
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        // Chaque bras ne prend la référence que le temps de son travail :
        // ReleaseCapture ou DestroyWindow rappellent cette fonction.
        match msg {
            WM_ERASEBKGND => LRESULT(1),
            WM_BLUR_READY => {
                let app = &mut *ptr;
                if let Some((b, d)) = app.bg_blur.take().and_then(|rx| rx.try_recv().ok()) {
                    app.imgs.dimmed = d;
                    app.imgs.blurred = Some(b);
                    app.log("fond flou prêt");
                    app.request_redraw();
                }
                LRESULT(0)
            }
            WM_PAINT => {
                let app = &mut *ptr;
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                if app.dirty {
                    app.render();
                }
                if let Some(d) = app.dib.as_ref() {
                    let _ = BitBlt(hdc, 0, 0, app.w as i32, app.h as i32, Some(d.dc), 0, 0, SRCCOPY);
                }
                let _ = EndPaint(hwnd, &ps);
                // Après la première image : fond flou en arrière-plan (comme
                // sous Linux), la fenêtre est prévenue par un message.
                if app.bg_blur.is_none() && app.imgs.blurred.is_none() {
                    let (w, h) = (app.imgs.source.width() as usize, app.imgs.source.height() as usize);
                    if let Some(small) = draw::downscale(&app.imgs.source) {
                        let (tx, rx) = std::sync::mpsc::channel();
                        app.bg_blur = Some(rx);
                        let target = hwnd.0 as isize;
                        std::thread::spawn(move || {
                            if let Some(bd) = draw::blur_upscale(small, w, h, 2) {
                                let _ = tx.send(bd);
                                let _ = PostMessageW(Some(HWND(target as _)), WM_BLUR_READY, WPARAM(0), LPARAM(0));
                            }
                        });
                    }
                }
                // Temps mort pendant que l'on choisit la zone : on prépare l'édition.
                if app.phase == Phase::Selecting && app.imgs.cache.is_none() {
                    app.imgs.cache = Some(app.imgs.source.clone());
                    app.imgs.work = Some(app.imgs.source.clone());
                    app.cache_dirty = true;
                    app.log("édition préparée");
                }
                LRESULT(0)
            }
            WM_SETCURSOR if (lp.0 & 0xFFFF) as u32 == HTCLIENT => {
                (*ptr).set_cursor();
                LRESULT(1)
            }
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN => {
                let app = &mut *ptr;
                let (x, y) = lparam_xy(lp);
                app.ptr = P { x: x as f32, y: y as f32 };
                app.read_mods();
                match msg {
                    WM_MOUSEMOVE => app.on_motion(),
                    WM_LBUTTONDOWN => {
                        SetCapture(hwnd);
                        app.on_press(Btn::Left);
                    }
                    WM_LBUTTONUP => {
                        app.on_release();
                        let _ = ReleaseCapture();
                    }
                    _ => app.on_press(Btn::Right),
                }
                LRESULT(0)
            }
            WM_MOUSEWHEEL => {
                let delta = ((wp.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
                (*ptr).on_wheel(delta);
                LRESULT(0)
            }
            WM_KEYDOWN => {
                let app = &mut *ptr;
                let vk = VIRTUAL_KEY(wp.0 as u16);
                let scan = ((lp.0 >> 16) & 0xFF) as u32;
                let repeat = (lp.0 >> 30) & 1 == 1;
                app.read_mods();
                if vk == VK_SHIFT {
                    app.on_shift();
                    return LRESULT(0);
                }
                // Les modificateurs seuls ne font rien : AltGr envoie un Ctrl
                // fictif qui, sinon, validerait le texte en cours de saisie.
                if [VK_CONTROL, VK_LCONTROL, VK_RCONTROL, VK_MENU, VK_LMENU, VK_RMENU, VK_LWIN, VK_RWIN, VK_CAPITAL]
                    .contains(&vk)
                {
                    return LRESULT(0);
                }
                let key = match vk {
                    VK_ESCAPE => Key::Esc,
                    VK_RETURN => Key::Enter,
                    VK_SPACE => Key::Space,
                    VK_BACK => Key::Back,
                    VK_DELETE => Key::Delete,
                    VK_UP => Key::Up,
                    VK_DOWN => Key::Down,
                    VK_LEFT => Key::Left,
                    VK_RIGHT => Key::Right,
                    _ => Key::Other,
                };
                // Seul Retour arrière se répète (comme sous Wayland).
                if repeat && key != Key::Back {
                    return LRESULT(0);
                }
                // Lettres : la touche virtuelle suit la disposition (AZERTY compris).
                let ch = match vk.0 {
                    0x41..=0x5A => Some((vk.0 as u8 + 32) as char),
                    0x30..=0x39 => Some(vk.0 as u8 as char),
                    v if (VK_NUMPAD0.0..=VK_NUMPAD9.0).contains(&v) => Some((b'0' + (v - VK_NUMPAD0.0) as u8) as char),
                    _ => None,
                };
                // Pavé numérique : ses codes de balayage ne sont pas ceux de la rangée.
                let scan = if (VK_NUMPAD0.0..=VK_NUMPAD9.0).contains(&vk.0) { 0 } else { scan };
                app.on_key(key, ch, scan);
                LRESULT(0)
            }
            WM_KEYUP => {
                if VIRTUAL_KEY(wp.0 as u16) == VK_SHIFT {
                    (*ptr).on_shift();
                } else {
                    (*ptr).read_mods();
                }
                LRESULT(0)
            }
            WM_CHAR => {
                if (lp.0 >> 30) & 1 == 0 {
                    (*ptr).on_char(wp.0 as u16);
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                (*ptr).exit = true;
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

impl Dib {
    unsafe fn new(w: u32, h: u32) -> Option<Dib> {
        unsafe {
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32), // lignes de haut en bas, comme tiny-skia
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let dc = CreateCompatibleDC(None);
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            if bits.is_null() {
                let _ = DeleteObject(bmp.into());
                let _ = DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bmp.into());
            Some(Dib { dc, bmp, old, bits: bits as *mut u8 })
        }
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

impl App {
    /// Diagnostic (BIOSNAP_DEMO_FRAME) : peint une image de la couche dans
    /// une section DIB, sans fenêtre, et rend ses pixels en RGBA.
    pub fn paint_offscreen(&mut self) -> Option<Vec<u8>> {
        self.dib = unsafe { Dib::new(self.w, self.h) };
        let bits = self.dib.as_ref()?.bits;
        self.render();
        let n = self.w as usize * self.h as usize * 4;
        let data = unsafe { std::slice::from_raw_parts(bits, n) };
        let rgba = data.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], 255]).collect();
        self.dib = None;
        Some(rgba)
    }

    pub fn size(&self) -> (u32, u32) {
        (self.w, self.h)
    }
}

/// Ouvre la couche sur `mon` (pixels physiques), la fait vivre jusqu'à la
/// fin de l'édition, puis la détruit. Rend l'état pour les actions de fin.
pub fn run(app: App, mon: RECT) -> App {
    register_class();
    let (w, h) = (app.w, app.h);
    let ptr = Box::into_raw(Box::new(app));
    unsafe {
        let made = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            CLASS,
            w!("biosnap"),
            WS_POPUP,
            mon.left,
            mon.top,
            w as i32,
            h as i32,
            None,
            None,
            GetModuleHandleW(None).ok().map(|m| m.into()),
            None,
        );
        let hwnd = match made {
            Ok(h) => h,
            Err(e) => {
                let mut app = *Box::from_raw(ptr);
                app.log(&format!("fenêtre impossible : {e}"));
                app.exit = true;
                return app;
            }
        };
        {
            let app = &mut *ptr;
            app.hwnd = hwnd;
            app.dib = Dib::new(w, h);
            // Pas d'animation d'ouverture : l'image figée doit être là d'un coup.
            let on: windows::core::BOOL = true.into();
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_TRANSITIONS_FORCEDISABLED,
                &on as *const _ as *const _,
                std::mem::size_of::<windows::core::BOOL>() as u32,
            );
            // Première image peinte avant d'afficher la fenêtre : aucun flash.
            app.render();
            app.log("fenêtre créée");
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = UpdateWindow(hwnd);
        // Croix tout de suite, sans attendre un mouvement de la souris.
        (*ptr).set_cursor();
        (*ptr).log("première image affichée");

        let mut msg = MSG::default();
        while !(*ptr).exit {
            if !GetMessageW(&mut msg, None, 0, 0).as_bool() {
                // WM_QUIT : on le rend à la boucle extérieure (démon).
                windows::Win32::UI::WindowsAndMessaging::PostQuitMessage(msg.wParam.0 as i32);
                (*ptr).exit = true;
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        let _ = DestroyWindow(hwnd);
        let mut app = *Box::from_raw(ptr);
        app.dib = None;
        app.hwnd = HWND::default();
        app
    }
}
