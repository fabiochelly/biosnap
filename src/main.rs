//! biosnap : capture d'écran instantanée et annotation sur place, pour Hyprland.
//!
//! La photo est prise avant même que la couche ne s'affiche, puis l'édition se
//! fait dans cette même couche plein écran : aucune fenêtre à ouvrir.
//!
//! Windows a son propre frontal (`win/`) ; tout le reste de ce fichier est le
//! frontal Wayland, compilé hors Windows seulement.
#![cfg_attr(windows, windows_subsystem = "windows")]

/// Réserve les éléments qui suivent au frontal Wayland (hors Windows).
macro_rules! wayland_only {
    ($($i:item)*) => { $(#[cfg(not(windows))] $i)* };
}

mod draw;
mod ui;
#[cfg(windows)]
mod win;

#[cfg(windows)]
fn main() {
    win::main();
}

wayland_only! {

mod capture;
mod hypr;
mod output;

use ab_glyph::FontRef;
use draw::{Ann, IR, P, TOOLS, Tool};
use ui::Hit;
use smithay_client_toolkit::reexports::protocols::wp::{
    single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1,
    cursor_shape::v1::client::wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    subcompositor::SubcompositorState,
    delegate_subcompositor,
    delegate_compositor, delegate_keyboard, delegate_layer, delegate_output, delegate_pointer,
    delegate_registry, delegate_seat, delegate_shm,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
        pointer::{
            PointerEvent, PointerEventKind, PointerHandler, cursor_shape::CursorShapeManager,
        },
    },
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
    },
    shm::{
        Shm, ShmHandler,
        slot::{Buffer, SlotPool},
    },
};
use std::time::Instant;
use tiny_skia::{IntSize, Pixmap, PixmapMut};
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::registry_queue_init,
    protocol::{wl_buffer, wl_callback, wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_subsurface, wl_surface},
};
use wayland_protocols_wlr::screencopy::v1::client::zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1;

const BTN_LEFT: u32 = 0x110;
/// Gris des bandes ajoutées quand le cadre grandit.
const MAT: [u8; 3] = [52, 52, 58];
const BTN_RIGHT: u32 = 0x111;

#[derive(PartialEq, Eq, Clone, Copy)]
enum Phase {
    Capturing,
    Selecting,
    Editing,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Finish {
    Copy,
    Save,
    Ocr,
    /// Envoi de la zone (sans annotations) à Google Lens.
    Lens,
    /// Pipette : couleur choisie, copiée en hexadécimal.
    Color([u8; 3]),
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
    /// Image intermédiaire, seulement si le compositeur refuse le format RGBA.
    frame: Option<Pixmap>,
}

/// Voile d'assombrissement fait par le GPU : un pixel noir translucide étiré
/// sur tout l'écran, dans une sous-surface. Sert à la toute première image.
struct Dim {
    _sub: wl_subsurface::WlSubsurface,
    surface: wl_surface::WlSurface,
    vp: WpViewport,
    buffer: wl_buffer::WlBuffer,
}

/// État avant une coupe, pour l'annuler.
struct Snapshot {
    /// Zone réécrite par la coupe (le cadre, bandes grises comprises).
    sel: IR,
    /// Sélection d'origine, rétablie à l'annulation.
    orig: IR,
    crop: Vec<u8>,
    anns: Vec<Ann>,
}

pub struct App {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    compositor: CompositorState,
    shm: Shm,
    layer_shell: LayerShell,
    pub pool: SlotPool,
    pub capture: capture::Capture,
    pub exit: bool,

    layer: Option<LayerSurface>,
    viewport: Option<WpViewport>,
    cursor_mgr: Option<CursorShapeManager>,
    cursor_dev: Option<WpCursorShapeDeviceV1>,
    ptr_serial: u32,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    configured: Option<(u32, u32)>,
    buffers: Vec<Buffer>,
    rgba_shm: bool,
    dirty: bool,
    frame_pending: bool,

    phase: Phase,
    imgs: Option<Imgs>,
    w: u32,
    h: u32,
    sf: f32,
    wins_logical: Vec<hypr::Win>,
    wins: Vec<IR>,
    font: Option<&'static FontRef<'static>>,
    font_ui: Option<&'static FontRef<'static>>,
    /// Icônes et glyphes préparés pendant l'attente de la capture.
    warm_job: Option<std::thread::JoinHandle<ui::Icons>>,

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
    /// La dernière annotation suit encore la molette et les couleurs.
    last_live: bool,
    tool: Tool,
    sizes: [f32; TOOLS.len()],
    /// Couleur du trait, commune aux outils ; le surligneur a la sienne.
    color: [u8; 3],
    hl_color: [u8; 3],
    /// Couleur arc-en-ciel (roue de la palette) pour le trait et le surligneur.
    rainbow: bool,
    hl_rainbow: bool,
    icons: Option<ui::Icons>,
    /// Zones cliquables de la barre, et la barre entière.
    bar_hits: Vec<([f32; 4], Hit)>,
    bar_rect: Option<[f32; 4]>,
    hover_hit: Option<Hit>,
    /// Surligneur aimanté sur les lignes de texte (sinon trait libre).
    hl_snap: bool,
    hover_row: Option<(f32, f32)>,
    mods: Modifiers,
    scroll_acc: f64,
    cache_dirty: bool,
    finish: Option<Finish>,
    t0: Instant,
    debug: bool,
    demo: bool,
    first_frame: bool,
    conn: Connection,
    /// Fond flouté calculé en arrière-plan, reçu à la fin du calcul.
    bg_blur: Option<std::sync::mpsc::Receiver<(Pixmap, Pixmap)>>,
    dim: Option<Dim>,
    dim_shown: bool,
    /// Second nom (XRGB, opaque) du tampon capturé, attaché tel quel à l'écran.
    alias: Option<Buffer>,
    toast_layer: bool,
    /// Redimensionnement par un coin : coin tiré et coin opposé, fixe.
    resizing: Option<(usize, P)>,
    hover_corner: Option<usize>,
    /// Outil retenu si l'on quitte en pipette (jamais la pipette elle-même).
    tool_before_pipette: Tool,
    /// Images source/assombrie réservées pendant l'attente de la capture.
    pub prealloc: Option<std::thread::JoinHandle<(Vec<u8>, Vec<u8>)>>,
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

/// Inter variable (un seul fichier de 880 Ko, installé avec le système) :
/// Bold et Medium par l'axe de graisse, sur les mêmes octets. Noto en secours.
fn fonts() -> (Option<&'static FontRef<'static>>, Option<&'static FontRef<'static>>) {
    static F: std::sync::OnceLock<(Option<FontRef<'static>>, Option<FontRef<'static>>)> = std::sync::OnceLock::new();
    let f = F.get_or_init(load_fonts);
    (f.0.as_ref(), f.1.as_ref())
}

fn load_fonts() -> (Option<FontRef<'static>>, Option<FontRef<'static>>) {
    use ab_glyph::VariableFont;
    let leak = |p: &str| -> Option<&'static [u8]> {
        std::fs::read(p).ok().map(|d| &*Box::leak(d.into_boxed_slice()))
    };
    let weight = |d: &'static [u8], w: f32| {
        let mut f = FontRef::try_from_slice(d).ok()?;
        f.set_variation(b"wght", w);
        Some(f)
    };
    if let Some(d) = leak("/usr/share/fonts/inter/InterVariable.ttf") {
        // Medium partout : annotations, numéros et barre.
        if let (Some(b), Some(m)) = (weight(d, 500.0), weight(d, 500.0)) {
            return (Some(b), Some(m));
        }
    }
    let load = |p: &str| leak(p).and_then(|d| FontRef::try_from_slice(d).ok());
    (
        load("/usr/share/fonts/noto/NotoSans-Bold.ttf"),
        load("/usr/share/fonts/noto/NotoSans-Medium.ttf"),
    )
}

/// Tout ce qu'il faut pour peindre une image, extrait de l'état.
struct FrameCtx<'a> {
    phase: Phase,
    hover: Option<IR>,
    dragging: bool,
    sel: Option<IR>,
    cut: Option<&'a Ann>,
    /// Coin du cadre survolé ou tiré (poignée de redimensionnement).
    hot_corner: Option<usize>,
    /// Pipette : position du pointeur et grossissement.
    eyedrop: Option<(P, f32)>,
    loupe: Option<&'a Ann>,
    ghost: Option<(P, f32, [u8; 3], String, bool)>,
    font: Option<&'a FontRef<'static>>,
    /// La pastille d'aide ; absente de la toute première image pour l'afficher plus tôt.
    hint: bool,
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
                let tr = Instant::now();
                draw::draw_reflex(pm, r, sf, imgs.blurred.as_ref());
                if std::env::var_os("BIOSNAP_DEBUG").is_some() {
                    eprintln!("          dont visée : {:.1} ms", tr.elapsed().as_secs_f64() * 1000.0);
                }
                draw::stroke_rect(pm, r, sf, None);
                if c.dragging {
                    if let Some(f) = c.font_ui {
                        let label = format!("{} × {}", r.w, r.h);
                        let (x, y) = ((r.x + r.w) as f32 + 6.0 * sf, (r.y + r.h) as f32 + 6.0 * sf);
                        draw::label_at(pm, f, sf, x, y, &label);
                    }
                }
            }
            let th = Instant::now();
            if let (true, Some(f)) = (c.hint, c.font_ui) {
                ui::draw_hint(pm, f, c.icons, sf);
            }
            if std::env::var_os("BIOSNAP_DEBUG").is_some() {
                eprintln!("          dont pastille : {:.1} ms", th.elapsed().as_secs_f64() * 1000.0);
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
        Phase::Capturing => {}
    }
    Vec::new()
}

impl App {
    pub fn log(&self, what: &str) {
        if self.debug {
            eprintln!("{:7.1} ms  {what}", self.t0.elapsed().as_secs_f64() * 1000.0);
        }
    }

    /// Affiche la capture telle quelle (aucune copie, aucune conversion) sous
    /// le voile GPU. La version peinte par le CPU la remplace juste après.
    fn show_zero_copy(&mut self) {
        if std::env::var_os("BIOSNAP_NO_ZEROCOPY").is_some() {
            return;
        }
        let (Some((lw, lh)), Some(layer), Some(vp), Some(dim), Some(cap), Some((_, w, h, stride))) = (
            self.configured,
            self.layer.as_ref(),
            self.viewport.as_ref(),
            self.dim.as_ref(),
            self.capture.buffer.as_ref(),
            self.capture.info,
        ) else {
            return;
        };
        let slot = cap.slot();
        let surf = layer.wl_surface().clone();
        // Second nom du tampon capturé, en XRGB (opaque), attaché tel quel.
        let Ok(alias) =
            self.pool.create_buffer_in(&slot, w as i32, h as i32, stride as i32, wl_shm::Format::Xrgb8888)
        else {
            return;
        };
        dim.surface.attach(Some(&dim.buffer), 0, 0);
        dim.vp.set_destination(lw as i32, lh as i32);
        dim.surface.commit();
        let _ = alias.attach_to(&surf);
        vp.set_destination(lw as i32, lh as i32);
        surf.damage_buffer(0, 0, w as i32, h as i32);
        surf.commit();
        let _ = self.conn.flush();
        self.alias = Some(alias);
        self.dim_shown = true;
        self.log("image zéro copie affichée");
    }

    pub fn on_captured(&mut self, qh: &QueueHandle<Self>) {
        self.log("capture prête");
        self.show_zero_copy();
        if let Some(ms) = std::env::var("BIOSNAP_ZC_HOLD").ok().and_then(|v| v.parse().ok()) {
            // Diagnostic : garde l'image zéro copie seule à l'écran.
            std::thread::sleep(std::time::Duration::from_millis(ms));
        }
        let Some((src, dim, w, h)) = self.take_capture() else {
            eprintln!("biosnap : format de capture non géré");
            self.exit = true;
            return;
        };
        let size = IntSize::from_wh(w, h).unwrap();
        self.imgs = Some(Imgs {
            source: Pixmap::from_vec(src, size).unwrap(),
            dimmed: Pixmap::from_vec(dim, size).unwrap(),
            blurred: None,
            cache: None,
            work: None,
            frame: None,
        });
        self.w = w;
        self.h = h;
        self.phase = Phase::Selecting;
        self.log("images prêtes");
        self.prepare_geometry();
        self.request_redraw(qh);
    }

    /// Lancé après la première image : le flou ne dispute pas les cœurs au
    /// premier affichage.
    fn start_bg_blur(&mut self, qh: &QueueHandle<Self>) {
        // Le flou (~20 ms) se calcule à côté : l'image assombrie nette
        // s'affiche d'abord, puis sa version floue la remplace. La photo
        // floue sert aussi à la visée, qui n'a alors plus rien à flouter.
        let Some(imgs) = self.imgs.as_ref() else { return };
        let t = Instant::now();
        let (w, h) = (imgs.source.width() as usize, imgs.source.height() as usize);
        let Some(small) = draw::downscale(&imgs.source) else { return };
        self.log(&format!("fond flou : réduction {:.1} ms", t.elapsed().as_secs_f64() * 1000.0));
        let (tx, rx) = std::sync::mpsc::channel();
        self.bg_blur = Some(rx);
        let (conn, qh) = (self.conn.clone(), qh.clone());
        std::thread::spawn(move || {
            if let Some(bd) = draw::blur_upscale(small, w, h, 2) {
                let _ = tx.send(bd);
                // Réveille la boucle principale.
                conn.display().sync(&qh, ());
                let _ = conn.flush();
            }
        });
    }

    fn prepare_geometry(&mut self) {
        let Some((lw, _)) = self.configured else { return };
        if self.w == 0 {
            return;
        }
        self.sf = self.w as f32 / lw as f32;
        let screen = self.screen();
        let sf = self.sf as f64;
        self.wins = self
            .wins_logical
            .iter()
            .filter_map(|w| {
                IR {
                    x: (w.x * sf).round() as i32,
                    y: (w.y * sf).round() as i32,
                    w: (w.w * sf).round() as i32,
                    h: (w.h * sf).round() as i32,
                }
                .intersect(screen)
            })
            .collect();
        if self.demo && self.phase == Phase::Selecting {
            if std::env::var_os("BIOSNAP_DEMO_SELECT").is_some() {
                // Démo de la visée : un glissé figé en cours.
                let (w, h) = (self.w as f32, self.h as f32);
                self.press_at = P { x: w * 0.2, y: h * 0.15 };
                self.ptr = P { x: w * 0.62, y: h * 0.7 };
                self.dragging = true;
            } else {
                self.setup_demo();
            }
        }
    }

    fn screen(&self) -> IR {
        IR { x: 0, y: 0, w: self.w as i32, h: self.h as i32 }
    }

    fn request_redraw(&mut self, qh: &QueueHandle<Self>) {
        self.dirty = true;
        if !self.frame_pending {
            self.draw(qh);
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
        if let Some(d) = self.cursor_dev.as_ref() {
            let text = self.phase == Phase::Editing && self.tool == Tool::Highlight && self.hl_snap;
            let corner = self.resizing.map(|(k, _)| k).or(self.hover_corner);
            let shape = if let Some(k) = corner {
                if k == 0 || k == 3 { Shape::NwseResize } else { Shape::NeswResize }
            } else if self.over_bar() {
                Shape::Default
            } else if text {
                Shape::Text
            } else {
                Shape::Crosshair
            };
            d.set_shape(self.ptr_serial, shape);
        }
    }

    // ------------------------------------------------------------ composition

    fn compose(&mut self, with_preview: bool) {
        let Some(sel) = self.sel else { return };
        let canvas = self.canvas(with_preview);
        let sf = self.sf;
        let imgs = self.imgs.as_mut().unwrap();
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
        // La loupe en cours de tracé reste un contour (aperçu) jusqu'au lâcher.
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

    /// Cadre de l'image finale : la sélection, agrandie (comme Omasnap,
    /// mode « Framed ») pour contenir les annotations qui débordent, avec
    /// 15 px de marge. Les bandes ajoutées sont grises.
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

    /// Numéro de la prochaine pastille, coupes comprises.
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
            && (self.hit_at(self.ptr).is_some() || self.bar_rect.is_some_and(|r| {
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

    fn draw(&mut self, qh: &QueueHandle<Self>) {
        let Some((lw, lh)) = self.configured else { return };
        if self.imgs.is_none() || self.layer.is_none() || self.sf == 0.0 {
            return;
        }
        if self.phase == Phase::Editing {
            self.compose(true);
        }
        let ibeam = match (self.phase, self.tool, &self.current, self.hover_row) {
            (Phase::Editing, Tool::Highlight, None, Some(row))
                if self.hl_snap && self.text.is_none() =>
            {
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
            hint: !self.first_frame,
            ibeam,
            bar: bar.map(|(b, x, y, _, _)| (b, x, y)),
            icons: self.icons.as_ref(),
            font_ui: self.font_ui,
            sf: self.sf,
        };

        // Tampon partagé libre (ou nouveau).
        let (w, h) = (self.w as i32, self.h as i32);
        let fmt = if self.rgba_shm { wl_shm::Format::Xbgr8888 } else { wl_shm::Format::Xrgb8888 };
        let idx =
            (0..self.buffers.len()).find(|&i| self.buffers[i].canvas(&mut self.pool).is_some());
        let idx = match idx {
            Some(i) => i,
            None if self.buffers.len() < 3 => match self.pool.create_buffer(w, h, w * 4, fmt) {
                Ok((b, _)) => {
                    self.buffers.push(b);
                    self.buffers.len() - 1
                }
                Err(_) => return,
            },
            None => {
                self.dirty = true;
                return;
            }
        };
        if self.first_frame {
            self.log("tampon prêt");
        }
        let imgs = self.imgs.as_mut().unwrap();
        let canvas = self.buffers[idx].canvas(&mut self.pool).unwrap();
        let hits;
        if self.rgba_shm {
            // Format RGBA accepté : on peint directement dans le tampon partagé.
            let mut pm = PixmapMut::from_bytes(canvas, self.w, self.h).unwrap();
            let t = Instant::now();
            hits = paint_frame(&mut pm, imgs, &ctx);
            if self.debug && self.first_frame {
                eprintln!("          peinture : {:.1} ms", t.elapsed().as_secs_f64() * 1000.0);
            }
        } else {
            let mut frame = imgs.frame.take().unwrap_or_else(|| imgs.source.clone());
            hits = paint_frame(&mut frame.as_mut(), imgs, &ctx);
            for (d, s) in canvas.chunks_exact_mut(4).zip(frame.data().chunks_exact(4)) {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
                d[3] = 255;
            }
            imgs.frame = Some(frame);
        }
        drop(ctx);
        self.bar_hits = hits;
        self.bar_rect = bar_rect;
        let layer = self.layer.as_ref().unwrap();
        let surf = layer.wl_surface();
        if let Some(vp) = self.viewport.as_ref() {
            vp.set_destination(lw as i32, lh as i32);
        } else {
            surf.set_buffer_scale((self.w / lw.max(1)).max(1) as i32);
        }
        if self.dim_shown {
            if let Some(d) = self.dim.as_ref() {
                d.surface.attach(None, 0, 0);
                d.surface.commit();
            }
            self.dim_shown = false;
        }
        self.buffers[idx].attach_to(surf).ok();
        surf.damage_buffer(0, 0, w, h);
        surf.frame(qh, surf.clone());
        layer.commit();
        self.frame_pending = true;
        self.dirty = false;
        if self.first_frame {
            self.first_frame = false;
            self.log("première image affichée");
            self.start_bg_blur(qh);
            // L'image suivante ajoute la pastille d'aide.
            self.dirty = true;
        }
    }

    // ------------------------------------------------------------ actions

    fn enter_editing(&mut self, qh: &QueueHandle<Self>, sel: IR) {
        self.sel = Some(sel);
        self.phase = Phase::Editing;
        self.cache_dirty = true;
        self.pressed = false;
        self.dragging = false;
        self.set_cursor();
        self.request_redraw(qh);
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
            // Annule une coupe : la sélection d'avant revient telle quelle.
            let imgs = self.imgs.as_mut().unwrap();
            paste(&mut imgs.source, s.sel, &s.crop);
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
        // Le cadre agrandi (bandes grises comprises) devient l'image coupée.
        let Some(sel) = self.canvas(false) else { return };
        let Some((rows, lo, hi)) = draw::cut_band(cut, sel) else { return };
        self.compose(false);
        let imgs = self.imgs.as_mut().unwrap();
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

    /// Choisit l'arc-en-ciel pour l'outil visé (et la dernière annotation).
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
    /// `raw` : la photo sans annotations (pour l'OCR).
    fn export(&mut self, raw: bool) -> Option<(Vec<u8>, u32, u32)> {
        // L'OCR lit la capture seule ; l'image finale, le cadre agrandi.
        let sel = if raw { self.sel? } else { self.canvas(false)? };
        if !raw {
            self.compose(false);
        }
        let imgs = self.imgs.as_ref()?;
        let src = if raw { &imgs.source } else { imgs.work.as_ref()? };
        Some((crop(src, sel), sel.w as u32, sel.h as u32))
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
        // Surligneur aimanté : on cherche une ligne de texte dans la sélection.
        let imgs = self.imgs.as_ref().unwrap();
        let mut found = None;
        'scan: for fy in [0.70, 0.75, 0.80, 0.66, 0.90, 0.62] {
            for fx in [0.15, 0.25, 0.35, 0.45] {
                let p = P { x: x0 + fx * sw, y: y0 + fy * sh };
                if let Some(row) = draw::detect_row(&imgs.source, p.x, p.y, sf) {
                    found = Some((p, row));
                    break 'scan;
                }
            }
        }
        if let Some((p, row)) = found {
            self.tool = Tool::Highlight;
            let mut a = self.new_ann(p);
            a.row = Some(row);
            let (ex0, ex1) =
                draw::ink_extent(&imgs.source, row, p.x - 40.0 * sf, p.x + 220.0 * sf, sf)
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
        // BIOSNAP_DEMO_RAINBOW : toutes les annotations en arc-en-ciel.
        if std::env::var_os("BIOSNAP_DEMO_RAINBOW").is_some() {
            for a in self.anns.iter_mut() {
                a.rainbow = true;
            }
            self.rainbow = true;
        }
        // BIOSNAP_DEMO_GROW : une ellipse qui déborde, le cadre doit grandir.
        if std::env::var_os("BIOSNAP_DEMO_GROW").is_some() {
            self.tool = Tool::Ellipse;
            let mut e = self.new_ann(P { x: x0 + sw * 0.80, y: y0 + sh * 0.02 });
            e.b = P { x: x0 + sw * 1.08, y: y0 + sh * 0.22 };
            self.anns.push(e);
            self.tool = Tool::Rect;
        }
        // BIOSNAP_DEMO_PREVIEW : fantôme du numéro sous un pointeur fictif, et
        // une loupe en cours de tracé.
        if std::env::var_os("BIOSNAP_DEMO_PREVIEW").is_some() {
            self.anns.retain(|a| a.tool != Tool::Loupe);
            self.tool = Tool::Loupe;
            let mut l = self.new_ann(P { x: x0 + sw * 0.62, y: y0 + sh * 0.60 });
            l.b = P { x: x0 + sw * 0.82, y: y0 + sh * 0.70 };
            self.current = Some(l);
            self.tool = Tool::Number;
            self.ptr = P { x: x0 + sw * 0.25, y: y0 + sh * 0.85 };
            self.hover_corner = Some(3);
        }
        if std::env::var_os("BIOSNAP_DEMO_PIPETTE").is_some() {
            self.select_tool(Tool::Pipette);
            self.ptr = P { x: x0 + sw * 0.30, y: y0 + sh * 0.40 };
        }
        match std::env::var("BIOSNAP_DEMO_FINISH").as_deref() {
            Ok("copy") => self.finish(Finish::Copy),
            Ok("save") => self.finish(Finish::Save),
            Ok("ocr") => self.finish(Finish::Ocr),
            Ok("lens") => self.finish(Finish::Lens),
            Ok("color") => {
                let c = draw::pixel_at(&self.imgs.as_ref().unwrap().source, P { x: x0 + 10.0, y: y0 + 10.0 });
                self.finish(Finish::Color(c));
            }
            _ => {}
        }
        if std::env::var_os("BIOSNAP_DEMO_CUT").is_some() {
            // Une coupe horizontale de 30 px au milieu de la sélection.
            let mut c = self.new_ann(P { x: x0 + sw * 0.5, y: y0 + sh * 0.50 });
            c.tool = Tool::Cut;
            c.b = P { x: x0 + sw * 0.5, y: y0 + sh * 0.50 + 30.0 * sf };
            self.apply_cut(&c);
        }
    }
}

// ---------------------------------------------------------------- main

/// Fichier d'état : le dernier outil utilisé, d'un lancement à l'autre.
fn state_path() -> std::path::PathBuf {
    let base = std::env::var("XDG_STATE_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/state"));
    base.join("biosnap/state")
}

/// État retenu d'une capture à l'autre : outil, couleurs (arc-en-ciel compris).
#[derive(Default)]
struct State {
    tool: Option<Tool>,
    color: Option<[u8; 3]>,
    rainbow: bool,
    hl_color: Option<[u8; 3]>,
    hl_rainbow: bool,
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
    let rgb = |c: [u8; 3]| format!("{},{},{}", c[0], c[1], c[2]);
    let _ = std::fs::write(
        p,
        format!(
            "tool={}\ncolor={}\nrainbow={}\nhl_color={}\nhl_rainbow={}\n",
            if app.tool == Tool::Pipette { app.tool_before_pipette.key() } else { app.tool.key() },
            rgb(app.color),
            app.rainbow as u8,
            rgb(app.hl_color),
            app.hl_rainbow as u8
        ),
    );
}

fn ocr_langs() -> String {
    if let Ok(l) =
        std::env::var("BIOSNAP_OCR_LANGS").or_else(|_| std::env::var("OMARCHY_OCR_LANGS"))
    {
        if !l.is_empty() {
            return l;
        }
    }
    if std::path::Path::new("/usr/share/tessdata/fra.traineddata").exists() {
        "fra+eng".into()
    } else {
        "eng".into()
    }
}

/// Un passage de Tesseract, mêmes réglages que `omarchy-capture-text`.
/// OMP_THREAD_LIMIT=1 : plus rapide que son multithread (6,4 s contre 9,3).
fn tesseract(png: &[u8], langs: &str) -> Option<String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new("tesseract")
        .args(["stdin", "stdout", "--oem", "1", "--psm", "6", "-l", langs, "--dpi", "300"])
        .args(["-c", "preserve_interword_spaces=1"])
        .env("OMP_THREAD_LIMIT", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    child.stdin.take()?.write_all(png).ok()?;
    let out = child.wait_with_output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}

/// OCR d'une grande zone : découpée en bandes entre deux lignes de texte,
/// une instance de Tesseract par bande, en parallèle.
fn ocr(rgba: &[u8], w: u32, h: u32) -> Option<String> {
    let langs = ocr_langs();
    let (wu, hu) = (w as usize, h as usize);
    let n = (hu / 300).clamp(1, 8);
    let mut cuts = vec![0usize];
    if n > 1 {
        let ink = draw::row_ink(rgba, wu, hu);
        for k in 1..n {
            let target = k * hu / n;
            let lo = target.saturating_sub(120).max(cuts.last().unwrap() + 40);
            let hi = (target + 120).min(hu - 40);
            if lo >= hi {
                continue;
            }
            // La rangée la plus vide, au plus près de la cible.
            let best = (lo..hi)
                .min_by_key(|y| (ink[*y], (*y as i64 - target as i64).unsigned_abs()))
                .unwrap();
            cuts.push(best);
        }
    }
    cuts.push(hu);
    let parts: Vec<Option<String>> = std::thread::scope(|sc| {
        let handles: Vec<_> = cuts
            .windows(2)
            .map(|c| {
                let (y0, y1) = (c[0], c[1]);
                let langs = &langs;
                sc.spawn(move || {
                    let strip = &rgba[y0 * wu * 4..y1 * wu * 4];
                    let png = output::encode_png(strip, w, (y1 - y0) as u32);
                    tesseract(&png, langs)
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().ok().flatten()).collect()
    });
    let text = parts
        .into_iter()
        .flatten()
        .filter(|t| !t.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let text = text.trim().to_string();
    (!text.is_empty()).then_some(text)
}

fn tilde(p: &std::path::Path) -> String {
    let s = p.display().to_string();
    match std::env::var("HOME") {
        Ok(h) if s.starts_with(&h) => format!("~{}", &s[h.len()..]),
        _ => s,
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--serve-clipboard") {
        output::serve_clipboard(args.get(2).map(String::as_str).unwrap_or("image/png"));
        return;
    }
    if args.get(1).map(String::as_str) == Some("--debug-detect") {
        // biosnap --debug-detect image.png x y [x y…] : rejoue le surligneur aimanté.
        let file = std::fs::File::open(&args[2]).expect("image");
        let mut dec = png::Decoder::new(file);
        dec.set_transformations(png::Transformations::EXPAND);
        let mut rd = dec.read_info().unwrap();
        let mut buf = vec![0; rd.output_buffer_size()];
        let info = rd.next_frame(&mut buf).unwrap();
        let ch = info.color_type.samples();
        let rgba: Vec<u8> = buf[..info.buffer_size()]
            .chunks_exact(ch)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect();
        let pm = Pixmap::from_vec(rgba, IntSize::from_wh(info.width, info.height).unwrap()).unwrap();
        for xy in args[3..].chunks(2) {
            let (x, y): (f32, f32) = (xy[0].parse().unwrap(), xy[1].parse().unwrap());
            println!("({x}, {y}) -> {:?}", draw::detect_row(&pm, x, y, 2.0));
            draw::debug_row(&pm, x, y, 2.0);
        }
        return;
    }
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!(
            "biosnap [--after-launcher]\n\nCapture d'écran et annotation sur place.\n  \
             --after-launcher  attend la fermeture du lanceur ou du menu Omarchy\n  \
             BIOSNAP_DEBUG=1   affiche les temps de démarrage"
        );
        return;
    }
    let t0 = Instant::now();
    // Une seule capture à la fois : un second appel (PRINT deux fois) s'arrête.
    // Le verrou tombe tout seul avec le processus, même s'il plante.
    let lock_dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into());
    let lock = match std::fs::File::create(format!("{lock_dir}/biosnap.lock")) {
        Ok(f) if f.try_lock().is_ok() => Some(f),
        Ok(_) => return,
        Err(_) => None,
    };
    if args.iter().any(|a| a == "--after-launcher") {
        hypr::wait_layers_gone(&["fabio-launcher", "omarchy-menu"], 600);
    }
    let info = std::thread::spawn(hypr::focused);
    let demo = std::env::var_os("BIOSNAP_DEMO").is_some();
    let nokb = demo || std::env::var_os("BIOSNAP_NOKB").is_some();

    let conn = Connection::connect_to_env().expect("pas de session Wayland");
    let (globals, mut eq) = registry_queue_init::<App>(&conn).expect("registre Wayland");
    let qh = eq.handle();

    let compositor = CompositorState::bind(&globals, &qh).expect("wl_compositor");
    let layer_shell = LayerShell::bind(&globals, &qh).expect("wlr-layer-shell");
    let shm = Shm::bind(&globals, &qh).expect("wl_shm");
    let screencopy: ZwlrScreencopyManagerV1 =
        globals.bind(&qh, 1..=3, ()).expect("wlr-screencopy indisponible");
    let viewporter: Option<WpViewporter> = globals.bind(&qh, 1..=1, ()).ok();
    let cursor_mgr = CursorShapeManager::bind(&globals, &qh).ok();
    let pool = SlotPool::new(4096, &shm).expect("pool shm");

    let saved = if demo { State::default() } else { load_state() };
    let mut app = App {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        compositor,
        shm,
        layer_shell,
        pool,
        capture: Default::default(),
        exit: false,
        layer: None,
        viewport: None,
        cursor_mgr,
        cursor_dev: None,
        ptr_serial: 0,
        keyboard: None,
        pointer: None,
        configured: None,
        buffers: Vec::new(),
        rgba_shm: false,
        dirty: false,
        frame_pending: false,
        phase: Phase::Capturing,
        imgs: None,
        w: 0,
        h: 0,
        sf: 0.0,
        wins_logical: Vec::new(),
        wins: Vec::new(),
        font: None,
        font_ui: None,
        ptr: P::default(),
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
        icons: None,
        bar_hits: Vec::new(),
        bar_rect: None,
        hover_hit: None,
        hl_snap: true,
        hover_row: None,
        mods: Modifiers::default(),
        scroll_acc: 0.0,
        cache_dirty: true,
        finish: None,
        t0,
        debug: std::env::var_os("BIOSNAP_DEBUG").is_some(),
        demo,
        first_frame: true,
        prealloc: None,
        conn: conn.clone(),
        bg_blur: None,
        dim: None,
        dim_shown: false,
        alias: None,
        toast_layer: false,
        resizing: None,
        hover_corner: None,
        tool_before_pipette: Tool::Rect,
        warm_job: None,
    };
    // Noms des sorties et formats shm.
    eq.roundtrip(&mut app).expect("roundtrip");
    app.rgba_shm = app.shm.formats().contains(&wl_shm::Format::Xbgr8888);
    app.log(&format!("wayland prêt (shm rgba : {})", app.rgba_shm));

    let (mon, scale, wins) = match info.join().ok().flatten() {
        Some((m, w)) => (Some(m.name), m.scale as f32, w),
        None => (None, 1.0, Vec::new()),
    };
    app.wins_logical = wins;
    let outputs: Vec<wl_output::WlOutput> = app.output_state.outputs().collect();
    let output = outputs
        .iter()
        .find(|o| mon.is_some() && app.output_state.info(o).and_then(|i| i.name) == mon)
        .or(outputs.first())
        .cloned()
        .expect("aucun écran");

    // La photo d'abord : la couche n'est visible qu'après son premier tampon.
    screencopy.capture_output(0, &output, &qh, ());
    // Reçoit les offres de tampon et demande la copie tout de suite : rien ne
    // doit retarder ce moment, c'est lui qui lance le travail du compositeur.
    let _ = eq.roundtrip(&mut app);
    app.log("copie demandée");
    // Fil de préchauffage : polices, glyphes et icônes, pendant que le
    // compositeur prépare la copie.
    app.warm_job = Some(std::thread::spawn(move || match fonts().1 {
        Some(f) => ui::warm(f, scale),
        None => ui::Icons::new(ui::icon_px(scale), ui::hint_px(scale)),
    }));

    // L'attente de la copie d'écran (~35 ms) sert à réserver la mémoire :
    // images source/assombrie sur deux cœurs, et le tampon d'affichage.
    let mode = app
        .output_state
        .info(&output)
        .and_then(|i| i.modes.iter().find(|m| m.current).map(|m| m.dimensions));
    if let Some((mw, mh)) = mode {
        let n = (mw * mh * 4) as usize;
        app.prealloc = Some(std::thread::spawn(move || {
            let touch = move || {
                let mut v = vec![0u8; n];
                for i in (0..n).step_by(4096) {
                    unsafe { std::ptr::write_volatile(v.as_mut_ptr().add(i), 0) };
                }
                v
            };
            let other = std::thread::spawn(touch);
            let a = touch();
            (a, other.join().unwrap_or_default())
        }));
        app.log("mémoire en préparation (fil séparé)");
    }

    let surface = app.compositor.create_surface(&qh);
    let layer = app.layer_shell.create_layer_surface(
        &qh,
        surface,
        Layer::Overlay,
        Some("biosnap"),
        Some(&output),
    );
    layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
    layer.set_exclusive_zone(-1);
    layer.set_keyboard_interactivity(if nokb {
        KeyboardInteractivity::None
    } else {
        KeyboardInteractivity::Exclusive
    });
    layer.set_size(0, 0);
    layer.commit();
    app.viewport = viewporter.as_ref().map(|vp| vp.get_viewport(layer.wl_surface(), &qh, ()));
    // Voile GPU pour l'affichage zéro copie (sous-surface d'un pixel noir).
    let subcomp = SubcompositorState::bind(app.compositor.wl_compositor().clone(), &globals, &qh).ok();
    let spb: Option<WpSinglePixelBufferManagerV1> = globals.bind(&qh, 1..=1, ()).ok();
    if let (Some(sc), Some(spb), Some(vpr)) = (subcomp.as_ref(), spb.as_ref(), viewporter.as_ref()) {
        let (sub, surface) = sc.create_subsurface(layer.wl_surface().clone(), &qh);
        // Même voile que l'image assombrie du CPU (× 140/256) : alpha 0,453.
        let buffer = spb.create_u32_rgba_buffer(0, 0, 0, (u32::MAX as f64 * 0.453) as u32, &qh, ());
        let vp = vpr.get_viewport(&surface, &qh, ());
        if let Ok(r) = Region::new(&app.compositor) {
            surface.set_input_region(Some(r.wl_region()));
        }
        app.dim = Some(Dim { _sub: sub, surface, vp, buffer });
    }
    app.layer = Some(layer);

    let (_, ui) = fonts();
    let bold = ui; // Medium partout : une seule instance, un seul cache de glyphes.
    app.font = bold;
    app.font_ui = ui;

    while !app.exit {
        if eq.blocking_dispatch(&mut app).is_err() {
            break;
        }
    }

    if !app.demo && app.phase == Phase::Editing {
        save_state(&app);
    }
    let Some(f) = app.finish else { return };
    let export = match f {
        Finish::Color(_) => None,
        _ => app.export(matches!(f, Finish::Ocr | Finish::Lens)),
    };
    // Masque la couche tout de suite : l'encodage se fait ensuite.
    if let Some(vp) = app.viewport.take() {
        vp.destroy();
    }
    app.layer = None;
    let _ = eq.roundtrip(&mut app);
    app.log("couche masquée");
    if let Finish::Color(c) = f {
        let hx = draw::hex(c);
        output::to_clipboard(hx.as_bytes(), "text");
        drop(lock);
        let body = format!("{hx} · rgb({}, {}, {})", c[0], c[1], c[2]);
        show_toast(&mut app, &mut eq, &qh, &output, viewporter.as_ref(), "Couleur copiée", &body);
        return;
    }
    let Some((rgba, w, h)) = export else { return };
    let png = if f == Finish::Ocr { Vec::new() } else { output::encode_png(&rgba, w, h) };
    app.log("png encodé");
    let toast: (String, String);
    let mut lens_file = None;
    match f {
        Finish::Copy => {
            output::to_clipboard(&png, "image/png");
            toast = ("Image copiée".into(), String::new());
        }
        Finish::Save => match output::save(&png) {
            Ok(path) => {
                output::to_clipboard(path.display().to_string().as_bytes(), "text");
                toast = ("Enregistrée, chemin copié".into(), tilde(&path));
            }
            Err(e) => toast = ("Échec de l'enregistrement".into(), e.to_string()),
        },
        Finish::Lens => {
            // Le script lens-search fait l'envoi depuis le navigateur (cookies
            // de session) ; il recopie l'image dès son lancement.
            let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into());
            let path = format!("{dir}/biosnap-lens-{}.png", std::process::id());
            let ok = std::fs::write(&path, &png).is_ok()
                && std::process::Command::new("lens-search")
                    .arg("--file")
                    .arg(&path)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                    .is_ok();
            lens_file = Some(path);
            toast = if ok {
                ("Recherche Google Lens".into(), "ouverture dans le navigateur".into())
            } else {
                ("Google Lens indisponible".into(), "lens-search introuvable".into())
            };
        }
        Finish::Color(_) => unreachable!(),
        Finish::Ocr => match ocr(&rgba, w, h) {
            Some(text) => {
                output::to_clipboard(text.as_bytes(), "text");
                let preview: String = text.chars().take(90).collect();
                toast = ("Texte copié".into(), preview.replace('\n', " "));
            }
            None => toast = ("Aucun texte reconnu".into(), String::new()),
        },
    }
    app.log("terminé");
    // Toast maison, 1,2 s. Le verrou est rendu avant : PRINT peut déjà
    // relancer une capture pendant qu'il s'affiche.
    drop(lock);
    show_toast(&mut app, &mut eq, &qh, &output, viewporter.as_ref(), &toast.0, &toast.1);
    // lens-search a recopié l'image depuis longtemps (1,2 s de toast).
    if let Some(p) = lens_file {
        let _ = std::fs::remove_file(p);
    }
}

/// Petite carte en haut à droite, pendant 1,2 s : sans clavier ni souris,
/// et sans passer par le centre de notifications (qui impose 5 s minimum).
fn show_toast(
    app: &mut App,
    eq: &mut wayland_client::EventQueue<App>,
    qh: &QueueHandle<App>,
    output: &wl_output::WlOutput,
    viewporter: Option<&WpViewporter>,
    title: &str,
    body: &str,
) {
    let (Some(font), Some(vpr)) = (app.font_ui, viewporter) else { return };
    let sf = if app.sf > 0.0 { app.sf } else { 1.0 };
    let (pw, ph) = ui::toast_size(font, title, body, sf);
    let (lw, lh) = ((pw as f32 / sf).ceil() as u32, (ph as f32 / sf).ceil() as u32);
    let surface = app.compositor.create_surface(qh);
    let layer = app.layer_shell.create_layer_surface(qh, surface, Layer::Overlay, Some("biosnap-toast"), Some(output));
    layer.set_anchor(Anchor::TOP | Anchor::RIGHT);
    layer.set_margin(14, 14, 0, 0);
    layer.set_size(lw, lh);
    layer.set_keyboard_interactivity(KeyboardInteractivity::None);
    if let Ok(r) = Region::new(&app.compositor) {
        layer.wl_surface().set_input_region(Some(r.wl_region()));
    }
    layer.commit();
    app.toast_layer = true;
    let _ = eq.roundtrip(app);
    let Ok((buf, canvas)) = app.pool.create_buffer(pw as i32, ph as i32, pw as i32 * 4, wl_shm::Format::Argb8888) else { return };
    let Some(mut pm) = Pixmap::new(pw, ph) else { return };
    ui::draw_toast(&mut pm.as_mut(), font, title, body, sf);
    // RGBA prémultiplié → BGRA prémultiplié (Argb8888).
    for (d, s) in canvas.chunks_exact_mut(4).zip(pm.data().chunks_exact(4)) {
        d[0] = s[2];
        d[1] = s[1];
        d[2] = s[0];
        d[3] = s[3];
    }
    let vp = vpr.get_viewport(layer.wl_surface(), qh, ());
    vp.set_destination(lw as i32, lh as i32);
    let _ = buf.attach_to(layer.wl_surface());
    layer.wl_surface().damage_buffer(0, 0, pw as i32, ph as i32);
    layer.commit();
    let _ = app.conn.flush();
    std::thread::sleep(std::time::Duration::from_millis(1200));
    vp.destroy();
    drop(layer);
    let _ = app.conn.flush();
}

// ---------------------------------------------------------------- Wayland

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: i32) {}
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {
        self.frame_pending = false;
        // Temps mort pendant que l'on choisit la zone : on prépare l'édition.
        if self.phase == Phase::Selecting {
            if let Some(imgs) = self.imgs.as_mut() {
                if imgs.cache.is_none() {
                    imgs.cache = Some(imgs.source.clone());
                    imgs.work = Some(imgs.source.clone());
                    self.cache_dirty = true;
                }
            }
            self.log("édition préparée");
        }
        if self.dirty {
            self.draw(qh);
        }
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        self.exit = true;
    }
    fn configure(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &LayerSurface, cfg: LayerSurfaceConfigure, _: u32) {
        if self.toast_layer {
            return; // le toast a sa taille fixe
        }
        self.configured = Some((cfg.new_size.0.max(1), cfg.new_size.1.max(1)));
        self.log("couche configurée");
        self.prepare_geometry();
        self.request_redraw(qh);
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seat_state.get_keyboard(qh, &seat, None).ok();
        }
        if cap == Capability::Pointer && self.pointer.is_none() {
            if let Ok(p) = self.seat_state.get_pointer(qh, &seat) {
                self.cursor_dev = self.cursor_mgr.as_ref().map(|m| m.get_shape_device(&p, qh));
                self.pointer = Some(p);
            }
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, _: Capability) {}
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl KeyboardHandler for App {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32, _: &[u32], _: &[Keysym]) {}
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32) {}
    fn press_key(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, ev: KeyEvent) {
        self.on_key(qh, ev);
    }
    fn repeat_key(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, ev: KeyEvent) {
        if ev.keysym == Keysym::BackSpace {
            self.on_key(qh, ev);
        }
    }
    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {}
    fn update_modifiers(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, m: Modifiers, _: RawModifiers, _: u32) {
        self.mods = m;
        if let Some(c) = self.current.as_mut() {
            c.constrain = m.shift;
            self.request_redraw(qh);
        }
    }
}

impl App {
    fn on_key(&mut self, qh: &QueueHandle<Self>, ev: KeyEvent) {
        let ks = ev.keysym;
        let ch = ks.key_char().map(|c| c.to_ascii_lowercase());
        let (ctrl, shift) = (self.mods.ctrl, self.mods.shift);
        let enter = ks == Keysym::Return || ks == Keysym::KP_Enter;

        if self.phase == Phase::Capturing {
            if ks == Keysym::Escape {
                self.exit = true;
            }
            return;
        }

        // Saisie de texte : le clavier va au texte.
        if self.text.is_some() && !ctrl {
            let t = self.text.as_mut().unwrap();
            if ks == Keysym::Escape || (enter && !shift) {
                self.commit_text();
            } else if enter {
                t.text.push('\n');
            } else if ks == Keysym::BackSpace {
                t.text.pop();
            } else if let Some(u) = ev.utf8.as_ref() {
                let clean: String = u.chars().filter(|c| !c.is_control()).collect();
                t.text.push_str(&clean);
            }
            self.request_redraw(qh);
            return;
        }
        if self.text.is_some() {
            self.commit_text();
        }

        if self.phase == Phase::Selecting {
            let full = self.screen();
            if ks == Keysym::Escape {
                self.exit = true;
            } else if ks == Keysym::space {
                self.enter_editing(qh, full);
            } else if enter || (ctrl && ch == Some('c')) {
                self.finish(Finish::Copy);
            } else if ch == Some('s') {
                self.finish(Finish::Save);
            } else if ch == Some('o') {
                self.finish(Finish::Ocr);
            } else if ch == Some('g') {
                self.finish(Finish::Lens);
            } else if ch == Some('i') {
                // Pipette directe sur tout l'écran.
                self.enter_editing(qh, full);
                self.select_tool(Tool::Pipette);
            }
            return;
        }

        // Rangée des chiffres par code physique : en AZERTY, « 1 » donne « & ».
        let digit = match ev.raw_code {
            2..=10 => Some((ev.raw_code - 2) as usize),
            _ => ch
                .and_then(|c| c.to_digit(10))
                .filter(|d| (1..=9).contains(d))
                .map(|d| d as usize - 1),
        };
        if ks == Keysym::Escape {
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
        } else if ks == Keysym::BackSpace || ks == Keysym::Delete {
            self.undo();
        } else if ch == Some('o') {
            self.finish(Finish::Ocr);
        } else if ch == Some('g') {
            self.finish(Finish::Lens);
        } else if ks == Keysym::Up || ks == Keysym::Right {
            self.adjust_size(1.0);
        } else if ks == Keysym::Down || ks == Keysym::Left {
            self.adjust_size(-1.0);
        } else if ev.raw_code == 11 || ch == Some('0') {
            self.set_rainbow();
        } else if let Some(d) = digit.filter(|d| *d < draw::PALETTE.len()) {
            self.set_color(d);
        } else if let Some(t) = TOOLS.iter().find(|t| Some(t.key()) == ch) {
            self.select_tool(*t);
        } else {
            return;
        }
        self.request_redraw(qh);
    }
}

impl PointerHandler for App {
    fn pointer_frame(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        for ev in events {
            let sf = if self.sf > 0.0 { self.sf } else { 1.0 };
            self.ptr = P { x: ev.position.0 as f32 * sf, y: ev.position.1 as f32 * sf };
            match ev.kind {
                PointerEventKind::Enter { serial } => {
                    self.ptr_serial = serial;
                    self.set_cursor();
                }
                PointerEventKind::Motion { .. } => self.on_motion(qh),
                PointerEventKind::Press { button, .. } => self.on_press(qh, button),
                PointerEventKind::Release { button, .. } => self.on_release(qh, button),
                PointerEventKind::Axis { vertical, .. } => {
                    let steps = if vertical.value120 != 0 {
                        vertical.value120 as f64 / 120.0
                    } else if vertical.discrete != 0 {
                        vertical.discrete as f64
                    } else if vertical.absolute != 0.0 {
                        // Pavé tactile : un cran tous les 15 px.
                        self.scroll_acc += vertical.absolute / 15.0;
                        let whole = self.scroll_acc.trunc();
                        self.scroll_acc -= whole;
                        whole
                    } else {
                        0.0 // Hyprland envoie des axes à delta nul
                    };
                    if steps != 0.0 && self.phase == Phase::Editing {
                        self.adjust_size(-steps as f32);
                        self.request_redraw(qh);
                    }
                }
                _ => {}
            }
        }
    }
}

impl App {
    fn on_motion(&mut self, qh: &QueueHandle<Self>) {
        // Coin tiré : la sélection suit le pointeur, le coin opposé reste fixe.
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
                self.request_redraw(qh);
            }
            return;
        }
        let corner = if self.over_bar() { None } else { self.corner_at(self.ptr) };
        if corner != self.hover_corner {
            self.hover_corner = corner;
            self.set_cursor();
            self.request_redraw(qh);
        }
        if corner.is_some() {
            return;
        }
        // Survol de la barre : surbrillance du bouton et curseur flèche.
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
                self.request_redraw(qh);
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
                self.request_redraw(qh);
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
                    self.request_redraw(qh);
                } else if self.tool == Tool::Highlight && self.hl_snap && self.text.is_none() {
                    // Curseur en I à la hauteur de la ligne survolée.
                    let row = self
                        .imgs
                        .as_ref()
                        .zip(self.sel)
                        .filter(|(_, s)| s.contains(p))
                        .and_then(|(i, _)| draw::detect_row(&i.source, p.x, p.y, self.sf));
                    if row.is_some() || self.hover_row.is_some() || bar_moved {
                        self.hover_row = row;
                        self.request_redraw(qh);
                    }
                } else if bar_moved || (matches!(self.tool, Tool::Number | Tool::Pipette) && self.text.is_none()) {
                    // Le fantôme du numéro suit le pointeur.
                    self.request_redraw(qh);
                }
            }
            Phase::Capturing => {}
        }
    }

    fn on_press(&mut self, qh: &QueueHandle<Self>, button: u32) {
        match (self.phase, button) {
            (Phase::Selecting, BTN_LEFT) => {
                self.pressed = true;
                self.press_at = self.ptr;
            }
            (Phase::Selecting, BTN_RIGHT) => self.exit = true,
            (Phase::Editing, BTN_LEFT) if !self.over_bar() && self.corner_at(self.ptr).is_some() => {
                // Le coin opposé de la sélection reste fixe.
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
            (Phase::Editing, BTN_LEFT) if self.over_bar() => {
                if let Some(h) = self.hit_at(self.ptr) {
                    self.on_hit(h);
                }
                self.request_redraw(qh);
            }
            (Phase::Editing, BTN_LEFT) if self.tool == Tool::Pipette => {
                if let Some(imgs) = self.imgs.as_ref() {
                    let c = draw::pixel_at(&imgs.source, self.ptr);
                    self.finish(Finish::Color(c));
                }
            }
            (Phase::Editing, BTN_LEFT) => {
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
                        // Aimanté sur la ligne sous le pointeur ; trait libre sinon.
                        a.row = self.hover_row.or_else(|| {
                            let src = &self.imgs.as_ref()?.source;
                            draw::detect_row(src, self.ptr.x, self.ptr.y, self.sf)
                        });
                    }
                    self.current = Some(a);
                }
                self.request_redraw(qh);
            }
            (Phase::Editing, BTN_RIGHT) => {
                if self.current.take().is_none() {
                    self.text = None;
                }
                self.request_redraw(qh);
            }
            _ => {}
        }
    }

    fn on_release(&mut self, qh: &QueueHandle<Self>, button: u32) {
        if button != BTN_LEFT {
            return;
        }
        if self.resizing.take().is_some() {
            self.hover_corner = self.corner_at(self.ptr);
            self.set_cursor();
            self.request_redraw(qh);
            return;
        }
        match self.phase {
            Phase::Selecting if self.pressed => {
                let sel = if self.dragging {
                    self.drag_rect().filter(|r| r.w > 4 && r.h > 4)
                } else {
                    None
                }
                .or_else(|| (!self.dragging).then(|| self.hover_window()).flatten())
                .unwrap_or_else(|| self.screen());
                self.enter_editing(qh, sel);
            }
            Phase::Editing => {
                if let Some(mut c) = self.current.take() {
                    if c.tool == Tool::Cut {
                        self.apply_cut(&c);
                    } else if !c.is_degenerate(self.sf) {
                        if let (Some(row), Some(imgs)) = (c.row, self.imgs.as_ref()) {
                            // Le surlignage commence et finit sur les lettres.
                            let (x0, x1) = (c.a.x.min(c.b.x), c.a.x.max(c.b.x));
                            let slack = 6.0 * self.sf;
                            if let Some((e0, e1)) =
                                draw::ink_extent(&imgs.source, row, x0 - slack, x1 + slack, self.sf)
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
                self.request_redraw(qh);
            }
            _ => {}
        }
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

impl Dispatch<WpViewporter, ()> for App {
    fn event(_: &mut Self, _: &WpViewporter, _: <WpViewporter as wayland_client::Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<WpViewport, ()> for App {
    fn event(_: &mut Self, _: &WpViewport, _: <WpViewport as wayland_client::Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

delegate_compositor!(App);
delegate_output!(App);
delegate_shm!(App);
delegate_seat!(App);
delegate_keyboard!(App);
delegate_pointer!(App);
delegate_layer!(App);
delegate_registry!(App);
delegate_subcompositor!(App);

impl Dispatch<WpSinglePixelBufferManagerV1, ()> for App {
    fn event(_: &mut Self, _: &WpSinglePixelBufferManagerV1, _: <WpSinglePixelBufferManagerV1 as wayland_client::Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<wl_callback::WlCallback, ()> for App {
    fn event(app: &mut Self, _: &wl_callback::WlCallback, _: wl_callback::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        let Some((b, d)) = app.bg_blur.as_ref().and_then(|rx| rx.try_recv().ok()) else { return };
        app.bg_blur = None;
        if let Some(imgs) = app.imgs.as_mut() {
            imgs.dimmed = d;
            imgs.blurred = Some(b);
        }
        app.log("fond flou prêt");
        app.request_redraw(qh);
    }
}

impl Dispatch<wl_buffer::WlBuffer, ()> for App {
    fn event(_: &mut Self, _: &wl_buffer::WlBuffer, _: wl_buffer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

} // wayland_only!
