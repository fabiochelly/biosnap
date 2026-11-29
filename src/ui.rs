//! Barre d'outils : icônes SVG (style Lucide) rendues par resvg puis teintées,
//! sur un verre dépoli tiré de l'image affichée dessous.

use crate::draw::{self, PALETTE, TOOLS, Tool, rounded_rect};
use ab_glyph::FontRef;
use tiny_skia::{
    FillRule, Paint, PathBuilder, Pixmap, PixmapMut, Stroke,
    Transform,
};

const ICONS: [(&str, &str); 22] = [
    ("rect", include_str!("../assets/icons/rect.svg")),
    ("ellipse", include_str!("../assets/icons/ellipse.svg")),
    ("arrow", include_str!("../assets/icons/arrow.svg")),
    ("line", include_str!("../assets/icons/line.svg")),
    ("pen", include_str!("../assets/icons/pen.svg")),
    ("highlight", include_str!("../assets/icons/highlight.svg")),
    ("text", include_str!("../assets/icons/text.svg")),
    ("number", include_str!("../assets/icons/number.svg")),
    ("blur", include_str!("../assets/icons/blur.svg")),
    ("pixel", include_str!("../assets/icons/pixel.svg")),
    ("loupe", include_str!("../assets/icons/loupe.svg")),
    ("cut", include_str!("../assets/icons/cut.svg")),
    ("copy", include_str!("../assets/icons/copy.svg")),
    ("save", include_str!("../assets/icons/save.svg")),
    ("ocr", include_str!("../assets/icons/ocr.svg")),
    ("pipette", include_str!("../assets/icons/pipette.svg")),
    ("lens", include_str!("../assets/icons/lens.svg")),
    ("hint-drag", include_str!("../assets/icons/hint-drag.svg")),
    ("hint-window", include_str!("../assets/icons/hint-window.svg")),
    ("hint-screen", include_str!("../assets/icons/hint-screen.svg")),
    ("hint-copy", include_str!("../assets/icons/hint-copy.svg")),
    ("hint-quit", include_str!("../assets/icons/hint-quit.svg")),
];

pub fn icon_name(t: Tool) -> &'static str {
    match t {
        Tool::Rect => "rect",
        Tool::Ellipse => "ellipse",
        Tool::Arrow => "arrow",
        Tool::Line => "line",
        Tool::Pen => "pen",
        Tool::Highlight => "highlight",
        Tool::Text => "text",
        Tool::Number => "number",
        Tool::Blur => "blur",
        Tool::Pixel => "pixel",
        Tool::Loupe => "loupe",
        Tool::Cut => "cut",
        Tool::Pipette => "pipette",
    }
}

/// Icônes blanches, rastérisées une fois à la taille exacte en pixels.
pub struct Icons {
    map: Vec<(&'static str, Pixmap)>,
}

impl Icons {
    /// Icônes de la barre à `px`, celles de la pastille d'aide (« hint-… ») à `hint_px`.
    pub fn new(px: u32, hint_px: u32) -> Self {
        let opt = resvg::usvg::Options::default();
        let map = ICONS
            .iter()
            .filter_map(|(name, src)| {
                let size = if name.starts_with("hint-") { hint_px } else { px };
                let tree = resvg::usvg::Tree::from_str(src, &opt).ok()?;
                let mut pm = Pixmap::new(size, size)?;
                let s = size as f32 / tree.size().width();
                resvg::render(&tree, Transform::from_scale(s, s), &mut pm.as_mut());
                Some((*name, pm))
            })
            .collect();
        Icons { map }
    }
    fn get(&self, name: &str) -> Option<&Pixmap> {
        self.map.iter().find(|(n, _)| *n == name).map(|(_, p)| p)
    }
}

/// Copie une icône blanche en la teignant.
fn blit_tinted(pm: &mut PixmapMut, icon: &Pixmap, x: f32, y: f32, c: [u8; 3], alpha: f32) {
    let (x0, y0) = (x.round() as i32, y.round() as i32);
    let (pw, ph) = (pm.width() as i32, pm.height() as i32);
    let iw = icon.width() as i32;
    let src = icon.data();
    let dst = pm.data_mut();
    for iy in 0..icon.height() as i32 {
        let py = y0 + iy;
        if py < 0 || py >= ph {
            continue;
        }
        for ix in 0..iw {
            let px = x0 + ix;
            if px < 0 || px >= pw {
                continue;
            }
            let a = src[((iy * iw + ix) * 4 + 3) as usize] as f32 / 255.0 * alpha;
            if a <= 0.0 {
                continue;
            }
            let i = ((py * pw + px) * 4) as usize;
            for k in 0..3 {
                dst[i + k] = (c[k] as f32 * a + dst[i + k] as f32 * (1.0 - a)).round() as u8;
            }
            dst[i + 3] = 255;
        }
    }
}

/// Icônes dessinées dans leurs propres couleurs (pas de teinte).
fn colored_icon(name: &str) -> bool {
    matches!(name, "copy" | "save" | "ocr" | "lens")
}

/// Copie une icône en couleurs (pixels prémultipliés) avec une opacité.
fn blit_color(pm: &mut PixmapMut, icon: &Pixmap, x: f32, y: f32, alpha: f32) {
    let (x0, y0) = (x.round() as i32, y.round() as i32);
    let (pw, ph) = (pm.width() as i32, pm.height() as i32);
    let iw = icon.width() as i32;
    let src = icon.data();
    let dst = pm.data_mut();
    for iy in 0..icon.height() as i32 {
        let py = y0 + iy;
        if py < 0 || py >= ph {
            continue;
        }
        for ix in 0..iw {
            let px = x0 + ix;
            if px < 0 || px >= pw {
                continue;
            }
            let si = ((iy * iw + ix) * 4) as usize;
            let a = src[si + 3] as f32 / 255.0 * alpha;
            if a <= 0.0 {
                continue;
            }
            let i = ((py * pw + px) * 4) as usize;
            for k in 0..3 {
                dst[i + k] = (src[si + k] as f32 * alpha + dst[i + k] as f32 * (1.0 - a)).round().min(255.0) as u8;
            }
            dst[i + 3] = 255;
        }
    }
}

fn paint(c: [u8; 3], a: u8) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(c[0], c[1], c[2], a);
    p.anti_alias = true;
    p
}

/// Dernier verre peint : zone, empreinte du fond, pixels résultants.
struct GlassCache {
    rect: [i32; 4],
    sum: u64,
    px: Vec<u8>,
}

fn glass_cache() -> &'static std::sync::Mutex<Vec<GlassCache>> {
    static C: std::sync::OnceLock<std::sync::Mutex<Vec<GlassCache>>> = std::sync::OnceLock::new();
    C.get_or_init(Default::default)
}

/// Empreinte rapide d'une zone (un pixel sur 7 en x, une rangée sur 3).
fn checksum(pm: &mut PixmapMut, r: [i32; 4]) -> u64 {
    let pw = pm.width() as usize;
    let d = pm.data_mut();
    let mut h: u64 = 1469598103934665603;
    for y in (r[1]..r[1] + r[3]).step_by(3) {
        for x in (r[0]..r[0] + r[2]).step_by(7) {
            let i = (y as usize * pw + x as usize) * 4;
            let v = u32::from_le_bytes([d[i], d[i + 1], d[i + 2], 0]) as u64;
            h = (h ^ v).wrapping_mul(1099511628211);
        }
    }
    h
}

/// Fond commun : ombre, verre dépoli, voile sombre, liseré. Le résultat est
/// mis en cache et recollé tant que le fond dessous n'a pas changé.
fn glass(pm: &mut PixmapMut, x: f32, y: f32, w: f32, h: f32, r: f32, sf: f32) {
    let (pw, ph) = (pm.width() as i32, pm.height() as i32);
    let m = 8.0 * sf;
    let x0 = ((x - m).floor() as i32).clamp(0, pw);
    let y0 = ((y - m).floor() as i32).clamp(0, ph);
    let x1 = ((x + w + m).ceil() as i32).clamp(0, pw);
    let y1 = ((y + h + m + 4.0 * sf).ceil() as i32).clamp(0, ph);
    let rect = [x0, y0, x1 - x0, y1 - y0];
    if rect[2] <= 0 || rect[3] <= 0 {
        return;
    }
    let sum = checksum(pm, rect);
    let rw = rect[2] as usize * 4;
    let pwu = pw as usize;
    {
        let cache = glass_cache().lock().unwrap();
        if let Some(c) = cache.iter().find(|c| c.rect == rect && c.sum == sum) {
            let d = pm.data_mut();
            for row in 0..rect[3] as usize {
                let i = ((y0 as usize + row) * pwu + x0 as usize) * 4;
                d[i..i + rw].copy_from_slice(&c.px[row * rw..(row + 1) * rw]);
            }
            return;
        }
    }
    paint_glass(pm, x, y, w, h, r, sf);
    let d = pm.data_mut();
    let mut px = Vec::with_capacity(rw * rect[3] as usize);
    for row in 0..rect[3] as usize {
        let i = ((y0 as usize + row) * pwu + x0 as usize) * 4;
        px.extend_from_slice(&d[i..i + rw]);
    }
    let mut cache = glass_cache().lock().unwrap();
    cache.retain(|c| c.rect != rect);
    cache.push(GlassCache { rect, sum, px });
    if cache.len() > 4 {
        cache.remove(0);
    }
}

/// Panneau opaque et net : fond sombre plein, liseré et reflet en haut, sans ombre.
fn paint_glass(pm: &mut PixmapMut, x: f32, y: f32, w: f32, h: f32, r: f32, sf: f32) {
    let id = Transform::identity();
    let Some(shape) = rounded_rect(x, y, w, h, r) else { return };
    pm.fill_path(&shape, &paint([26, 26, 32], 255), FillRule::Winding, id, None);
    // Bordure fine et uniforme, un peu plus claire que le fond.
    pm.stroke_path(&shape, &paint([255, 255, 255], 62), &Stroke { width: sf, ..Stroke::default() }, id, None);
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Tool(Tool),
    Color(usize),
    Copy,
    Save,
    Ocr,
    Lens,
    /// La roue chromatique de la palette : couleur arc-en-ciel.
    Wheel,
}

pub struct Bar {
    pub tool: Tool,
    pub hl_snap: bool,
    /// Outil dont la palette et le libellé parlent (outil actif ou dernière annotation).
    pub target: (Tool, f32),
    /// Teinte fixe de chaque icône d'outil (repérage), indépendante du trait.
    pub colors: Vec<[u8; 3]>,
    /// Couleur du trait de l'outil visé.
    pub draw_color: [u8; 3],
    pub hover: Option<Hit>,
    pub editing_text: bool,
    /// Le trait de l'outil visé est en arc-en-ciel.
    pub rainbow: bool,
}

// Mesures en pixels logiques.
const H: f32 = 82.0;
/// Outils sur deux rangées.
const TOOL_ROWS: usize = 2;
const PAD: f32 = 9.0;
/// Boutons plus larges que hauts : la touche se loge à droite de l'icône.
const BTN_W: f32 = 40.0;
const BTN: f32 = 32.0;
/// Écarts horizontal et vertical entre boutons.
const GAP: f32 = 6.0;
const VGAP: f32 = 5.0;
/// Zone du réglage de la molette, de largeur fixe.
const LABEL_W: f32 = 66.0;
const SEP: f32 = 30.0;
const DOT: f32 = 21.0;
/// Écart vertical entre les deux rangées de pastilles.
const DOT_ROW: f32 = 25.0;
/// Pastilles de couleur : deux rangées de cinq (9 couleurs + arc-en-ciel).
const DOT_COLS: usize = 5;
const ICON: f32 = 20.0;

pub fn icon_px(sf: f32) -> u32 {
    (ICON * sf).round() as u32
}

pub fn hint_px(sf: f32) -> u32 {
    (17.0 * sf).round() as u32
}

/// Éléments de la pastille d'aide : icône, couleur, touche, libellé.
pub const HINT: [(&str, [u8; 3], &str, &str); 5] = [
    ("hint-drag", [91, 156, 255], "", "Glisser : zone"),
    ("hint-window", [61, 220, 151], "", "Clic : fenêtre ou écran"),
    ("hint-screen", [255, 159, 67], "Espace", "écran entier"),
    ("hint-copy", [178, 107, 255], "Entrée", "copier l'écran"),
    ("hint-quit", [255, 99, 99], "Échap", "quitter"),
];

/// Pendant l'attente de la capture : rastérise d'avance les textes de la
/// pastille et de la barre, et rend les icônes.
pub fn warm(font: &FontRef<'static>, sf: f32) -> Icons {
    for (_, _, k, l) in HINT {
        draw::warm_glyphs(font, 11.5 * sf, k);
        draw::warm_glyphs(font, 13.0 * sf, l);
    }
    let az = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyzéèàçÉ0123456789 ,×^:-";
    draw::warm_glyphs(font, 13.0 * sf, az);
    draw::warm_glyphs(font, 11.5 * sf, az);
    draw::warm_glyphs(font, 9.5 * sf, az);
    draw::warm_glyphs(font, 8.5 * sf, "ABCDEFGHIJKLMNOPQRSTUVWXYZ^↵");
    draw::warm_glyphs(font, 12.0 * sf, "0123456789 ×");
    Icons::new(icon_px(sf), hint_px(sf))
}

fn labels(b: &Bar) -> (String, &'static str) {
    let (t, s) = b.target;
    if b.editing_text {
        return ("↵".into(), "valider");
    }
    let (v, c) = t.wheel_label(s);
    if t == Tool::Highlight {
        return (v, if b.hl_snap { "aimanté" } else { "libre" });
    }
    (v, c)
}

pub fn bar_size(sf: f32) -> (f32, f32) {
    let n = TOOLS.len().div_ceil(TOOL_ROWS) as f32;
    let w = 2.0 * PAD * sf
        + n * BTN_W * sf
        + (n - 1.0) * GAP * sf
        + SEP * sf
        + DOT_COLS as f32 * DOT * sf
        + SEP * sf
        + LABEL_W * sf
        + SEP * sf
        + 2.0 * BTN_W * sf
        + GAP * sf;
    (w, H * sf)
}

/// Peint la barre en (x, y) ; renvoie les zones cliquables.
pub fn draw_bar(pm: &mut PixmapMut, font: &FontRef<'static>, icons: &Icons, b: &Bar, x: f32, y: f32, sf: f32) -> Vec<([f32; 4], Hit)> {
    let (w, h) = bar_size(sf);
    glass(pm, x, y, w, h, 17.0 * sf, sf);
    let id = Transform::identity();
    let mut hits = Vec::new();
    let btn = BTN * sf;
    let bw = BTN_W * sf;
    let mut cx = x + PAD * sf;

    // Séparateur : filet vertical qui s'estompe aux deux bouts, avec un
    // petit losange lumineux en son milieu.
    let sep = |pm: &mut PixmapMut, cx: f32| {
        let (t, bt) = (y + 12.0 * sf, y + h - 12.0 * sf);
        let mid = (t + bt) / 2.0;
        let stops = vec![
            tiny_skia::GradientStop::new(0.0, tiny_skia::Color::from_rgba8(255, 255, 255, 0)),
            tiny_skia::GradientStop::new(0.5, tiny_skia::Color::from_rgba8(255, 255, 255, 80)),
            tiny_skia::GradientStop::new(1.0, tiny_skia::Color::from_rgba8(255, 255, 255, 0)),
        ];
        let Some(shader) = tiny_skia::LinearGradient::new(
            tiny_skia::Point::from_xy(cx, t),
            tiny_skia::Point::from_xy(cx, bt),
            stops,
            tiny_skia::SpreadMode::Pad,
            id,
        ) else {
            return;
        };
        let mut gp = Paint::default();
        gp.shader = shader;
        gp.anti_alias = true;
        if let Some(r) = tiny_skia::Rect::from_xywh(cx - 0.5 * sf, t, sf, bt - t) {
            pm.fill_rect(r, &gp, id, None);
        }
        let d = 2.6 * sf;
        let mut pb = PathBuilder::new();
        pb.move_to(cx, mid - d);
        pb.line_to(cx + d, mid);
        pb.line_to(cx, mid + d);
        pb.line_to(cx - d, mid);
        pb.close();
        if let Some(p) = pb.finish() {
            pm.fill_path(&p, &paint([26, 26, 32], 255), FillRule::Winding, id, None);
            pm.fill_path(&p, &paint([255, 255, 255], 120), FillRule::Winding, id, None);
        }
    };
    let button = |pm: &mut PixmapMut, cx: f32, by: f32, name: &str, tint: [u8; 3], active: bool, hover: bool, key: &str| {
        if active {
            if let Some(p) = rounded_rect(cx, by, bw, btn, 9.0 * sf) {
                pm.fill_path(&p, &paint(tint, 52), FillRule::Winding, id, None);
                pm.stroke_path(&p, &paint(tint, 150), &Stroke { width: 1.2 * sf, ..Stroke::default() }, id, None);
            }
        } else if hover {
            if let Some(p) = rounded_rect(cx, by, bw, btn, 9.0 * sf) {
                pm.fill_path(&p, &paint([255, 255, 255], 26), FillRule::Winding, id, None);
            }
        }
        if let Some(ic) = icons.get(name) {
            // Icône légèrement décalée vers le haut à gauche : la touche
            // occupe le coin bas droit du bouton.
            let (dx, dy) = if key.is_empty() { (0.0, 0.0) } else { (3.5 * sf, 2.0 * sf) };
            let ox = cx + (bw - ic.width() as f32) / 2.0 - dx;
            let oy = by + (btn - ic.height() as f32) / 2.0 - dy;
            let a = if active || hover { 1.0 } else { 0.85 };
            if colored_icon(name) {
                blit_color(pm, ic, ox, oy, a);
            } else {
                blit_tinted(pm, ic, ox, oy, tint, a);
            }
        }
        if !key.is_empty() {
            let fs = 8.5 * sf;
            let kw = draw::line_width(font, fs, key);
            draw::draw_line(pm, font, fs, cx + bw - kw - 5.0 * sf, by + btn - fs * 1.55, key, [255, 255, 255], 0.75);
        }
    };

    // Outils, chacun dans sa couleur.
    let cols = TOOLS.len().div_ceil(TOOL_ROWS);
    let ty0 = y + (h - TOOL_ROWS as f32 * btn - (TOOL_ROWS - 1) as f32 * VGAP * sf) / 2.0;
    for (i, t) in TOOLS.into_iter().enumerate() {
        let tint = b.colors[i];
        let hover = b.hover == Some(Hit::Tool(t));
        let key = t.key().to_ascii_uppercase().to_string();
        let tx = cx + (i % cols) as f32 * (bw + GAP * sf);
        let tby = ty0 + (i / cols) as f32 * (btn + VGAP * sf);
        button(pm, tx, tby, icon_name(t), tint, t == b.tool, hover, &key);
        hits.push(([tx, tby, bw, btn], Hit::Tool(t)));
    }
    cx += cols as f32 * (bw + GAP * sf);
    cx += SEP * sf / 2.0 - GAP * sf;
    sep(pm, cx);
    cx += SEP * sf / 2.0;

    // Palette de l'outil visé (estompée pour les outils sans couleur).
    let target = b.target.0;
    let colored = !matches!(target, Tool::Blur | Tool::Pixel | Tool::Loupe | Tool::Cut | Tool::Pipette);
    let cur = b.draw_color;
    // Centre de la pastille i : deux rangées, l'arc-en-ciel en dernier.
    let cell = |i: usize| -> (f32, f32, [f32; 4]) {
        let (col, row) = ((i % DOT_COLS) as f32, (i / DOT_COLS) as f32);
        let x0 = cx + col * DOT * sf;
        let ccy = y + h / 2.0 + (row - 0.5) * DOT_ROW * sf;
        (x0 + DOT * sf / 2.0, ccy, [x0, ccy - DOT_ROW * sf / 2.0, DOT * sf, DOT_ROW * sf])
    };
    let r = 6.5 * sf;
    let ring = |pm: &mut PixmapMut, ccx: f32, ccy: f32, selected: bool| {
        if let Some(p) = PathBuilder::from_circle(ccx, ccy, r + 2.8 * sf) {
            let al = if selected { 235 } else { 110 };
            pm.stroke_path(&p, &paint([255, 255, 255], al), &Stroke { width: 1.6 * sf, ..Stroke::default() }, id, None);
        }
    };
    for (i, c) in PALETTE.iter().enumerate() {
        let (ccx, ccy, rect) = cell(i);
        let a = if colored { 255 } else { 70 };
        if let Some(p) = PathBuilder::from_circle(ccx, ccy, r) {
            pm.fill_path(&p, &paint(*c, a), FillRule::Winding, id, None);
            pm.stroke_path(&p, &paint([255, 255, 255], if colored { 60 } else { 20 }), &Stroke { width: sf, ..Stroke::default() }, id, None);
        }
        let selected = colored && *c == cur && !b.rainbow;
        let hover = colored && b.hover == Some(Hit::Color(i));
        if selected || hover {
            ring(pm, ccx, ccy, selected);
        }
        if colored {
            hits.push((rect, Hit::Color(i)));
        }
    }
    // Dixième pastille : une roue chromatique saturée, la couleur « arc-en-ciel ».
    {
        let (ccx, ccy, rect) = cell(PALETTE.len());
        let wheel = wheel_pixmap((2.0 * r).round() as u32);
        let mut pp = tiny_skia::PixmapPaint::default();
        pp.opacity = if colored { 1.0 } else { 0.3 };
        pm.draw_pixmap((ccx - r).round() as i32, (ccy - r).round() as i32, Pixmap::as_ref(&wheel), &pp, id, None);
        let selected = colored && b.rainbow;
        let hover = colored && b.hover == Some(Hit::Wheel);
        if selected || hover {
            ring(pm, ccx, ccy, selected);
        }
        if colored {
            hits.push((rect, Hit::Wheel));
        }
    }
    cx += DOT_COLS as f32 * DOT * sf;
    cx += SEP * sf / 2.0;
    sep(pm, cx);
    cx += SEP * sf / 2.0;

    // Réglage de la molette, centré dans une zone de largeur fixe.
    let (value, caption) = labels(b);
    let lw = LABEL_W * sf;
    let (vs, cs) = (16.0 * sf, 10.5 * sf);
    let vw = draw::line_width(font, vs, &value);
    draw::draw_line(pm, font, vs, cx + (lw - vw) / 2.0, draw::centered_top(font, vs, y + h * 0.42), &value, [245, 245, 247], 0.95);
    let cw = draw::line_width(font, cs, caption);
    draw::draw_line(pm, font, cs, cx + (lw - cw) / 2.0, draw::centered_top(font, cs, y + h * 0.68), caption, [235, 235, 240], 0.55);
    cx += lw;
    cx += SEP * sf / 2.0;
    sep(pm, cx);
    cx += SEP * sf / 2.0;

    // Actions.
    let white = [245, 245, 247];
    for (i, (name, hit, key, tint)) in [
        ("copy", Hit::Copy, "↵", [91, 124, 255]),
        ("save", Hit::Save, "S", white),
        ("ocr", Hit::Ocr, "O", white),
        ("lens", Hit::Lens, "G", white),
    ]
    .into_iter()
    .enumerate()
    {
        // Grille 2 × 2, alignée sur les rangées d'outils.
        let ax = cx + (i % 2) as f32 * (bw + GAP * sf);
        let ay = ty0 + (i / 2) as f32 * (btn + VGAP * sf);
        let hover = b.hover == Some(hit);
        // Copier est l'action principale : toujours mise en avant.
        button(pm, ax, ay, name, tint, hit == Hit::Copy, hover, key);
        hits.push(([ax, ay, bw, btn], hit));
    }
    hits
}

/// Pastille d'aide de la phase de sélection : icône colorée, touche, libellé.
pub fn draw_hint(pm: &mut PixmapMut, font: &FontRef<'static>, icons: Option<&Icons>, sf: f32) {
    let fs = 13.0 * sf;
    let ks = 11.5 * sf;
    let h = 46.0 * sf;
    let gap = 18.0 * sf;
    let chip_pad = 6.0 * sf;
    let ic = hint_px(sf) as f32;
    let ic_gap = 7.0 * sf;
    let mut w = 2.0 * 15.0 * sf;
    for (_, _, k, l) in HINT {
        w += ic + ic_gap;
        if !k.is_empty() {
            w += draw::line_width(font, ks, k) + 2.0 * chip_pad + 6.0 * sf;
        }
        w += draw::line_width(font, fs, l) + gap;
    }
    w -= gap;
    let x = (pm.width() as f32 - w) / 2.0;
    let y = pm.height() as f32 - h - 18.0 * sf;
    glass(pm, x, y, w, h, 14.0 * sf, sf);
    let mut cx = x + 15.0 * sf;
    // Axe commun aux icônes, aux touches et aux libellés.
    let cy = y + h / 2.0;
    let id = Transform::identity();
    for (name, color, k, l) in HINT {
        if let Some(icon) = icons.and_then(|i| i.get(name)) {
            blit_tinted(pm, icon, cx, cy - ic / 2.0, color, 1.0);
        }
        cx += ic + ic_gap;
        if !k.is_empty() {
            let kw = draw::line_width(font, ks, k) + 2.0 * chip_pad;
            if let Some(p) = rounded_rect(cx, cy - 11.0 * sf, kw, 22.0 * sf, 6.0 * sf) {
                pm.fill_path(&p, &paint([255, 255, 255], 34), FillRule::Winding, id, None);
            }
            draw::draw_line(pm, font, ks, cx + chip_pad, draw::centered_top(font, ks, cy), k, [255, 255, 255], 0.9);
            cx += kw + 6.0 * sf;
        }
        draw::draw_line(pm, font, fs, cx, draw::centered_top(font, fs, cy), l, [240, 240, 245], 0.85);
        cx += draw::line_width(font, fs, l) + gap;
    }
}

/// Repères de l'arc-en-ciel, en degrés de teinte : rouge, orange, jaune,
/// vert, cyan, bleu, violet, magenta, puis retour au rouge. Chaque intervalle
/// reçoit la même part : à angles égaux (roue TSV brute), le vert et le
/// violet paraissent bien plus étendus que le rouge, l'orange et le jaune.
const RAINBOW: [f32; 9] = [0.0, 28.0, 54.0, 120.0, 182.0, 222.0, 268.0, 312.0, 360.0];

/// Couleur saturée à la position `t` (0 à 1) de l'arc-en-ciel. `closed` :
/// tour complet (formes fermées) ; sinon du rouge au violet, sans revenir
/// au rouge (traits ouverts).
pub fn rainbow(t: f32, closed: bool) -> [u8; 3] {
    let stops: &[f32] = if closed { &RAINBOW } else { &RAINBOW[..7] };
    let n = (stops.len() - 1) as f32;
    let x = t.clamp(0.0, 0.99999) * n;
    let i = x as usize;
    let h = stops[i] + (stops[i + 1] - stops[i]) * (x - i as f32);
    hsv(h, 1.0, 1.0)
}

/// Teinte (0-360), saturation et valeur (0-1) vers RVB.
pub fn hsv(h: f32, s: f32, v: f32) -> [u8; 3] {
    let c = v * s;
    let hp = (h.rem_euclid(360.0)) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    [((r + m) * 255.0).round() as u8, ((g + m) * 255.0).round() as u8, ((b + m) * 255.0).round() as u8]
}

/// Roue chromatique pleinement saturée de diamètre `d` (teinte par l'angle,
/// bord anticrénelé), calculée une fois par taille.
fn wheel_pixmap(d: u32) -> std::sync::Arc<Pixmap> {
    static C: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<u32, std::sync::Arc<Pixmap>>>> =
        std::sync::OnceLock::new();
    let cache = C.get_or_init(Default::default);
    if let Some(p) = cache.lock().unwrap().get(&d) {
        return p.clone();
    }
    let mut pm = Pixmap::new(d.max(1), d.max(1)).unwrap();
    let r = d as f32 / 2.0;
    {
        let data = pm.data_mut();
        for y in 0..d {
            for x in 0..d {
                let (dx, dy) = (x as f32 + 0.5 - r, y as f32 + 0.5 - r);
                let dist = (dx * dx + dy * dy).sqrt();
                let cov = (r - dist + 0.5).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }
                let c = rainbow(((dy.atan2(dx).to_degrees() + 90.0) / 360.0).rem_euclid(1.0), true);
                let i = ((y * d + x) * 4) as usize;
                // Prémultiplié.
                data[i] = (c[0] as f32 * cov) as u8;
                data[i + 1] = (c[1] as f32 * cov) as u8;
                data[i + 2] = (c[2] as f32 * cov) as u8;
                data[i + 3] = (255.0 * cov) as u8;
            }
        }
    }
    let p = std::sync::Arc::new(pm);
    cache.lock().unwrap().insert(d, p.clone());
    p
}

/// Icône de l'application (assets/biosnap.svg), en couleurs, à `px`.
pub fn app_icon(px: u32) -> Option<Pixmap> {
    let tree = resvg::usvg::Tree::from_str(include_str!("../assets/biosnap.svg"), &resvg::usvg::Options::default()).ok()?;
    let mut pm = Pixmap::new(px, px)?;
    let s = px as f32 / tree.size().width();
    resvg::render(&tree, Transform::from_scale(s, s), &mut pm.as_mut());
    Some(pm)
}

/// Taille (en pixels physiques) de la carte du toast.
pub fn toast_size(font: &FontRef<'static>, title: &str, body: &str, sf: f32) -> (u32, u32) {
    let tw = draw::line_width(font, 13.5 * sf, title);
    let bw = if body.is_empty() { 0.0 } else { draw::line_width(font, 11.5 * sf, body) };
    let w = (14.0 + 32.0 + 12.0 + 18.0) * sf + tw.max(bw);
    let h = if body.is_empty() { 56.0 } else { 62.0 } * sf;
    (w.min(520.0 * sf).ceil() as u32, h.ceil() as u32)
}

/// Carte du toast : panneau net, icône de l'appli, titre et détail.
pub fn draw_toast(pm: &mut PixmapMut, font: &FontRef<'static>, title: &str, body: &str, sf: f32) {
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    paint_glass(pm, 0.5 * sf, 0.5 * sf, w - sf, h - sf, 14.0 * sf, sf);
    let ic = (32.0 * sf).round() as u32;
    if let Some(icon) = app_icon(ic) {
        pm.draw_pixmap(
            (14.0 * sf) as i32,
            ((h - ic as f32) / 2.0) as i32,
            icon.as_ref(),
            &tiny_skia::PixmapPaint::default(),
            Transform::identity(),
            None,
        );
    }
    let x = (14.0 + 32.0 + 12.0) * sf;
    if body.is_empty() {
        draw::draw_line(pm, font, 13.5 * sf, x, draw::centered_top(font, 13.5 * sf, h / 2.0), title, [245, 245, 247], 1.0);
    } else {
        draw::draw_line(pm, font, 13.5 * sf, x, draw::centered_top(font, 13.5 * sf, h * 0.36), title, [245, 245, 247], 1.0);
        draw::draw_line(pm, font, 11.5 * sf, x, draw::centered_top(font, 11.5 * sf, h * 0.68), body, [235, 235, 240], 0.65);
    }
}
