//! Annotations, effets (flou, pixels, loupe), texte et barre d'aide.

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use tiny_skia::{
    BlendMode, Color, FillRule, LineCap, LineJoin, Mask, Paint, Path, PathBuilder, Pixmap, PixmapMut, Rect, Stroke, StrokeDash,
    Transform,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Rect,
    Ellipse,
    Arrow,
    Line,
    Pen,
    Highlight,
    Text,
    Number,
    Blur,
    Pixel,
    Loupe,
    Cut,
    Pipette,
}

pub const TOOLS: [Tool; 13] = [
    Tool::Rect,
    Tool::Ellipse,
    Tool::Arrow,
    Tool::Line,
    Tool::Pen,
    Tool::Highlight,
    Tool::Text,
    Tool::Number,
    Tool::Blur,
    Tool::Pixel,
    Tool::Loupe,
    Tool::Cut,
    Tool::Pipette,
];

impl Tool {
    pub fn key(self) -> char {
        match self {
            Tool::Rect => 'r',
            Tool::Ellipse => 'e',
            Tool::Arrow => 'a',
            Tool::Line => 'l',
            Tool::Pen => 'f',
            Tool::Highlight => 'h',
            Tool::Text => 't',
            Tool::Number => 'n',
            Tool::Blur => 'b',
            Tool::Pixel => 'p',
            Tool::Loupe => 'z',
            Tool::Cut => 'x',
            Tool::Pipette => 'i',
        }
    }
    /// Teinte de l'icône de chaque outil dans la barre (repérage seulement)
    pub fn default_color(self) -> [u8; 3] {
        match self {
            Tool::Rect => PALETTE[0],
            Tool::Ellipse => PALETTE[1],
            Tool::Arrow => PALETTE[6],
            Tool::Line => PALETTE[4],
            Tool::Pen => PALETTE[3],
            Tool::Highlight => PALETTE[2],
            Tool::Text => PALETTE[7],
            Tool::Number => [255, 102, 196],
            Tool::Blur => [142, 197, 255],
            Tool::Pixel => [167, 139, 250],
            Tool::Loupe => [94, 234, 212],
            Tool::Cut => [255, 107, 107],
            Tool::Pipette => [163, 230, 53],
        }
    }
    /// 1 : modifie les pixels (sous tout le reste), 2 : loupe, 3 : dessin par-dessus.
    pub fn pass(self) -> u8 {
        match self {
            Tool::Blur | Tool::Pixel => 1,
            Tool::Loupe => 2,
            Tool::Cut | Tool::Pipette => 0,
            _ => 3,
        }
    }
    /// (défaut, pas de molette, min, max) en pixels logiques (zoom pour la loupe).
    pub fn size_spec(self) -> (f32, f32, f32, f32) {
        match self {
            Tool::Rect | Tool::Ellipse | Tool::Arrow | Tool::Line | Tool::Pen => {
                (4.0, 1.0, 1.0, 40.0)
            }
            Tool::Highlight => (16.0, 2.0, 4.0, 80.0),
            Tool::Text => (22.0, 2.0, 8.0, 160.0),
            Tool::Number => (26.0, 2.0, 14.0, 90.0),
            Tool::Blur => (8.0, 2.0, 2.0, 60.0),
            Tool::Pixel => (6.0, 1.0, 2.0, 60.0),
            Tool::Loupe => (1.5, 0.25, 1.0, 6.0),
            Tool::Cut => (0.0, 0.0, 0.0, 0.0),
            Tool::Pipette => (10.0, 2.0, 4.0, 24.0),
        }
    }
    /// Réglage de la molette : valeur et légende courtes (largeur fixe dans la barre).
    pub fn wheel_label(self, s: f32) -> (String, &'static str) {
        let n = format!("{s:.0}");
        match self {
            Tool::Text | Tool::Number => (n, "taille"),
            Tool::Highlight => (n, "largeur"),
            Tool::Blur => (n, "force"),
            Tool::Pixel => (n, "blocs"),
            Tool::Loupe if s <= 1.001 => ("×1".into(), "projecteur"),
            Tool::Loupe => (format!("×{s:.2}").replace(".00", "").replace('.', ","), "zoom"),
            Tool::Cut => ("↕ ↔".into(), "glisser"),
            Tool::Pipette => (format!("×{n}"), "loupe"),
            _ => (n, "épaisseur"),
        }
    }
}

pub const PALETTE: [[u8; 3]; 9] = [
    [214, 36, 52],   // rouge
    [255, 140, 66],  // orange
    [255, 210, 63],  // jaune
    [61, 220, 151],  // vert
    [51, 195, 240],  // cyan
    [91, 124, 255],  // bleu
    [178, 107, 255], // violet
    [245, 245, 247], // blanc
    [28, 28, 30],    // noir
];

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct P {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IR {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl IR {
    pub fn union(self, o: IR) -> IR {
        let x0 = self.x.min(o.x);
        let y0 = self.y.min(o.y);
        let x1 = (self.x + self.w).max(o.x + o.w);
        let y1 = (self.y + self.h).max(o.y + o.h);
        IR { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
    }
    pub fn intersect(self, o: IR) -> Option<IR> {
        let x0 = self.x.max(o.x);
        let y0 = self.y.max(o.y);
        let x1 = (self.x + self.w).min(o.x + o.w);
        let y1 = (self.y + self.h).min(o.y + o.h);
        (x1 > x0 && y1 > y0).then_some(IR { x: x0, y: y0, w: x1 - x0, h: y1 - y0 })
    }
    pub fn contains(self, p: P) -> bool {
        p.x >= self.x as f32
            && p.y >= self.y as f32
            && p.x < (self.x + self.w) as f32
            && p.y < (self.y + self.h) as f32
    }
    pub fn rect(self) -> Rect {
        Rect::from_xywh(self.x as f32, self.y as f32, self.w as f32, self.h as f32).unwrap()
    }
}

#[derive(Clone, Debug)]
pub struct Ann {
    pub tool: Tool,
    pub a: P,
    pub b: P,
    pub pts: Vec<P>,
    pub text: String,
    pub color: [u8; 3],
    pub size: f32,
    pub constrain: bool,
    /// Surligneur aimanté : haut et bas de la ligne de texte détectée.
    pub row: Option<(f32, f32)>,
    /// Trait en arc-en-ciel (roue chromatique saturée) au lieu d'une couleur.
    pub rainbow: bool,
}

impl Ann {
    /// Boîte englobante normalisée (carrée si Maj).
    pub fn bbox(&self) -> (f32, f32, f32, f32) {
        let (mut bx, mut by) = (self.b.x, self.b.y);
        if self.constrain {
            let d = (bx - self.a.x).abs().max((by - self.a.y).abs());
            bx = self.a.x + d * (bx - self.a.x).signum();
            by = self.a.y + d * (by - self.a.y).signum();
        }
        (self.a.x.min(bx), self.a.y.min(by), self.a.x.max(bx), self.a.y.max(by))
    }
    pub fn irect(&self) -> IR {
        let (x0, y0, x1, y1) = self.bbox();
        IR {
            x: x0.round() as i32,
            y: y0.round() as i32,
            w: (x1 - x0).round() as i32,
            h: (y1 - y0).round() as i32,
        }
    }
    /// Une annotation trop petite pour être voulue (simple clic).
    pub fn is_degenerate(&self, sf: f32) -> bool {
        match self.tool {
            Tool::Text => self.text.trim().is_empty(),
            Tool::Number => false,
            Tool::Pen => self.pts.len() < 2,
            Tool::Highlight if self.row.is_some() => (self.b.x - self.a.x).abs() < 3.0 * sf,
            Tool::Highlight if !self.constrain => self.pts.len() < 2,
            Tool::Highlight => (self.b.x - self.a.x).abs() < 4.0 * sf,
            Tool::Cut => {
                let (x0, y0, x1, y1) = self.bbox();
                (x1 - x0).max(y1 - y0) < 3.0 * sf
            }
            Tool::Arrow | Tool::Line => {
                let (dx, dy) = (self.b.x - self.a.x, self.b.y - self.a.y);
                (dx * dx + dy * dy).sqrt() < 6.0 * sf
            }
            _ => {
                let (x0, y0, x1, y1) = self.bbox();
                (x1 - x0) < 4.0 * sf || (y1 - y0) < 4.0 * sf
            }
        }
    }
    fn end(&self) -> P {
        if !self.constrain {
            return self.b;
        }
        // Flèche et ligne : angle aimanté tous les 45°.
        let (dx, dy) = (self.b.x - self.a.x, self.b.y - self.a.y);
        let len = (dx * dx + dy * dy).sqrt();
        let step = std::f32::consts::FRAC_PI_4;
        let ang = (dy.atan2(dx) / step).round() * step;
        P { x: self.a.x + len * ang.cos(), y: self.a.y + len * ang.sin() }
    }
}

fn paint(c: [u8; 3], a: u8) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(c[0], c[1], c[2], a);
    p.anti_alias = true;
    p
}

fn stroke(width: f32) -> Stroke {
    Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() }
}

/// Trait net, sans ombre.
fn stroke_shadowed(pm: &mut PixmapMut, path: &Path, c: [u8; 3], w: f32, _sf: f32) {
    pm.stroke_path(path, &paint(c, 255), &stroke(w), Transform::identity(), None);
}

/// Répartition des teintes de l'arc-en-ciel sur une annotation.
#[derive(Clone, Copy)]
pub enum HueMap {
    /// Tour complet d'une forme fermée : centre et demi-axes. L'angle est
    /// normalisé par les demi-axes : sur une ellipse allongée, les teintes se
    /// répartissent le long du tracé et non vues depuis le centre.
    Angle(f32, f32, f32, f32),
    /// Le long d'un axe : origine, direction unitaire, longueur (traits).
    Axis(f32, f32, f32, f32, f32),
}

impl HueMap {
    pub fn axis(a: P, b: P) -> HueMap {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let len = (dx * dx + dy * dy).sqrt().max(1.0);
        HueMap::Axis(a.x, a.y, dx / len, dy / len, len)
    }
    /// Position dans l'arc-en-ciel (0 à 1) d'un pixel.
    fn t(self, x: f32, y: f32) -> f32 {
        match self {
            HueMap::Angle(cx, cy, rx, ry) => {
                let a = ((y - cy) / ry.max(1.0)).atan2((x - cx) / rx.max(1.0)).to_degrees() + 90.0;
                (a / 360.0).rem_euclid(1.0)
            }
            HueMap::Axis(ox, oy, ux, uy, len) => ((x - ox) * ux + (y - oy) * uy).clamp(0.0, len) / len,
        }
    }
    fn closed(self) -> bool {
        matches!(self, HueMap::Angle(..))
    }
}

/// Remplit une forme de teintes saturées selon `m`, sur un masque à sa taille.
pub fn rainbow_fill(pm: &mut PixmapMut, path: &Path, m: HueMap, alpha: f32) {
    let b = path.bounds();
    let (bx, by) = (b.left().floor() as i32 - 1, b.top().floor() as i32 - 1);
    let (bw, bh) = (b.width().ceil() as u32 + 3, b.height().ceil() as u32 + 3);
    let Some(mut mask) = Mask::new(bw, bh) else { return };
    mask.fill_path(path, FillRule::Winding, true, Transform::from_translate(-bx as f32, -by as f32));
    let (pw, ph) = (pm.width() as i32, pm.height() as i32);
    let md = mask.data();
    let d = pm.data_mut();
    for yy in 0..bh as i32 {
        let py = by + yy;
        if py < 0 || py >= ph {
            continue;
        }
        for xx in 0..bw as i32 {
            let cov = md[(yy * bw as i32 + xx) as usize];
            let px = bx + xx;
            if cov == 0 || px < 0 || px >= pw {
                continue;
            }
            let c = crate::ui::rainbow(m.t(px as f32 + 0.5, py as f32 + 0.5), m.closed());
            let a = cov as f32 / 255.0 * alpha;
            let i = ((py * pw + px) * 4) as usize;
            for k in 0..3 {
                d[i + k] = (c[k] as f32 * a + d[i + k] as f32 * (1.0 - a)) as u8;
            }
            d[i + 3] = (255.0 * a + d[i + 3] as f32 * (1.0 - a)) as u8;
        }
    }
}

/// Trait d'une annotation : sa couleur, ou l'arc-en-ciel.
fn stroke_ann(pm: &mut PixmapMut, path: &Path, ann: &Ann, w: f32, m: HueMap, sf: f32) {
    if ann.rainbow {
        if let Some(o) = path.stroke(&stroke(w), 1.0) {
            rainbow_fill(pm, &o, m, 1.0);
        }
    } else {
        stroke_shadowed(pm, path, ann.color, w, sf);
    }
}

fn oval(x0: f32, y0: f32, x1: f32, y1: f32) -> Option<Path> {
    PathBuilder::from_oval(Rect::from_ltrb(x0, y0, x1, y1)?)
}

pub fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w / 2.0).min(h / 2.0);
    let k = 0.4477 * r; // r * (1 - 0.5523)
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - k, y, x + w, y + k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - k, x + w - k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + k, y + h, x, y + h - k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + k, x + k, y, x + r, y);
    pb.close();
    pb.finish()
}

/// Surligneur : « produit » sur fond clair (le texte noir reste net), jaune
/// translucide sur fond sombre (où le produit ne teinterait que le texte).
fn highlight_paint(pm: &mut PixmapMut, c: [u8; 3], zone: (f32, f32, f32, f32)) -> Paint<'static> {
    let (w, h) = (pm.width() as i32, pm.height() as i32);
    let (x0, y0) = ((zone.0 as i32).clamp(0, w - 1), (zone.1 as i32).clamp(0, h - 1));
    let (x1, y1) = ((zone.2 as i32).clamp(x0 + 1, w), (zone.3 as i32).clamp(y0 + 1, h));
    let d = pm.data_mut();
    let (mut sum, mut n) = (0u64, 0u64);
    for y in (y0..y1).step_by(2) {
        for x in (x0..x1).step_by(2) {
            let i = (y as usize * w as usize + x as usize) * 4;
            sum += lum(d, i) as u64;
            n += 1;
        }
    }
    let mean = if n > 0 { sum / n } else { 255 };
    if mean >= 110 {
        let mut p = paint(c, 255);
        p.blend_mode = BlendMode::Multiply;
        p
    } else {
        paint(c, 95)
    }
}

// ---------------------------------------------------------------- passe 1

pub fn apply_pass1(pm: &mut PixmapMut, ann: &Ann, sel: IR, sf: f32) {
    let Some(r) = ann.irect().intersect(sel) else { return };
    match ann.tool {
        Tool::Blur => blur(pm, r, (ann.size * sf).round().max(1.0) as usize),
        Tool::Pixel => pixelate(pm, r, (ann.size * sf).round().max(2.0) as usize),
        _ => {}
    }
}

fn box_pass(src: &[u8], dst: &mut [u8], len: usize, stride: usize, count: usize, lstep: usize, rad: usize) {
    // `count` lignes (ou colonnes) de `len` pixels ; `stride` = écart entre lignes,
    // `lstep` = écart entre deux pixels d'une même ligne (en octets).
    let win = (2 * rad + 1) as u32;
    let last = len - 1;
    for line in 0..count {
        let base = line * stride;
        for c in 0..4 {
            let at = |i: usize| src[base + i * lstep + c] as u32;
            let mut acc: u32 = 0;
            for i in 0..=2 * rad {
                acc += at(i.saturating_sub(rad).min(last));
            }
            for x in 0..len {
                dst[base + x * lstep + c] = ((acc + win / 2) / win) as u8;
                acc += at((x + rad + 1).min(last));
                acc -= at(x.saturating_sub(rad));
            }
        }
    }
}

/// Flou gaussien approché par trois flous en boîte, limité à la zone.
pub fn blur(pm: &mut PixmapMut, r: IR, radius: usize) {
    let (w, h) = (r.w as usize, r.h as usize);
    if w < 2 || h < 2 {
        return;
    }
    let pw = pm.width() as usize;
    let mut a = vec![0u8; w * h * 4];
    {
        let data = pm.data_mut();
        for y in 0..h {
            let s = ((r.y as usize + y) * pw + r.x as usize) * 4;
            a[y * w * 4..(y + 1) * w * 4].copy_from_slice(&data[s..s + w * 4]);
        }
    }
    let mut b = vec![0u8; a.len()];
    let rad = radius.max(1);
    let radh = rad.min(w - 1);
    let radv = rad.min(h - 1);
    for _ in 0..3 {
        box_pass(&a, &mut b, w, w * 4, h, 4, radh);
        box_pass(&b, &mut a, h, 4, w, w * 4, radv);
    }
    let data = pm.data_mut();
    for y in 0..h {
        let s = ((r.y as usize + y) * pw + r.x as usize) * 4;
        data[s..s + w * 4].copy_from_slice(&a[y * w * 4..(y + 1) * w * 4]);
    }
}

/// Fond flouté : réduit ×F (moyenne), floute la petite image, puis la
/// ré-agrandit en bilinéaire, réparti sur plusieurs cœurs.
pub fn blurred_background(src: &Pixmap, radius: usize) -> Option<Pixmap> {
    const F: usize = 4;
    let (w, h) = (src.width() as usize, src.height() as usize);
    let (sw, sh) = (w.div_ceil(F), h.div_ceil(F));
    let mut small = Pixmap::new(sw as u32, sh as u32)?;
    {
        let s = src.data();
        let d = small.data_mut();
        for y in 0..sh {
            for x in 0..sw {
                let mut acc = [0u32; 3];
                let mut n = 0u32;
                for yy in y * F..((y + 1) * F).min(h) {
                    for xx in x * F..((x + 1) * F).min(w) {
                        let i = (yy * w + xx) * 4;
                        acc[0] += s[i] as u32;
                        acc[1] += s[i + 1] as u32;
                        acc[2] += s[i + 2] as u32;
                        n += 1;
                    }
                }
                let o = (y * sw + x) * 4;
                d[o] = (acc[0] / n) as u8;
                d[o + 1] = (acc[1] / n) as u8;
                d[o + 2] = (acc[2] / n) as u8;
                d[o + 3] = 255;
            }
        }
    }
    blur(&mut small.as_mut(), IR { x: 0, y: 0, w: sw as i32, h: sh as i32 }, radius);
    let mut out = Pixmap::new(w as u32, h as u32)?;
    let sd = small.data();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    let rows = h.div_ceil(threads);
    std::thread::scope(|sc| {
        for (k, chunk) in out.data_mut().chunks_mut(rows * w * 4).enumerate() {
            sc.spawn(move || {
                for (r, row) in chunk.chunks_exact_mut(w * 4).enumerate() {
                    let y = k * rows + r;
                    let fy = ((y as f32 + 0.5) / F as f32 - 0.5).clamp(0.0, (sh - 1) as f32);
                    let (y0, ty) = (fy as usize, fy.fract());
                    let y1 = (y0 + 1).min(sh - 1);
                    for x in 0..w {
                        let fx = ((x as f32 + 0.5) / F as f32 - 0.5).clamp(0.0, (sw - 1) as f32);
                        let (x0, tx) = (fx as usize, fx.fract());
                        let x1 = (x0 + 1).min(sw - 1);
                        let (a, b) = ((y0 * sw + x0) * 4, (y0 * sw + x1) * 4);
                        let (c, d) = ((y1 * sw + x0) * 4, (y1 * sw + x1) * 4);
                        for ch in 0..3 {
                            let top = sd[a + ch] as f32 * (1.0 - tx) + sd[b + ch] as f32 * tx;
                            let bot = sd[c + ch] as f32 * (1.0 - tx) + sd[d + ch] as f32 * tx;
                            row[x * 4 + ch] = (top * (1.0 - ty) + bot * ty + 0.5) as u8;
                        }
                        row[x * 4 + 3] = 255;
                    }
                }
            });
        }
    });
    Some(out)
}

pub fn pixelate(pm: &mut PixmapMut, r: IR, block: usize) {
    let pw = pm.width() as usize;
    let data = pm.data_mut();
    let (x0, y0) = (r.x as usize, r.y as usize);
    let (x1, y1) = (x0 + r.w as usize, y0 + r.h as usize);
    let mut by = y0;
    while by < y1 {
        let ey = (by + block).min(y1);
        let mut bx = x0;
        while bx < x1 {
            let ex = (bx + block).min(x1);
            let mut sum = [0u32; 4];
            for y in by..ey {
                for x in bx..ex {
                    let i = (y * pw + x) * 4;
                    for c in 0..4 {
                        sum[c] += data[i + c] as u32;
                    }
                }
            }
            let n = ((ey - by) * (ex - bx)) as u32;
            let avg = sum.map(|s| ((s + n / 2) / n) as u8);
            for y in by..ey {
                for x in bx..ex {
                    let i = (y * pw + x) * 4;
                    data[i..i + 4].copy_from_slice(&avg);
                }
            }
            bx = ex;
        }
        by = ey;
    }
}

// ---------------------------------------------------------------- passe 2

/// Projecteur + loupe : assombrit hors des ellipses, agrandit leur contenu.
/// Bulle d'une loupe : la zone entourée (source) agrandie de k autour de son centre.
pub fn loupe_bubble(l: &Ann) -> (f32, f32, f32, f32) {
    let (x0, y0, x1, y1) = l.bbox();
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let k = l.size.max(1.0);
    let (rx, ry) = ((x1 - x0) / 2.0 * k, (y1 - y0) / 2.0 * k);
    (cx - rx, cy - ry, cx + rx, cy + ry)
}

/// Projecteur + loupe : ce qui a été entouré remplit la bulle agrandie,
/// le reste de la sélection est assombri.
pub fn apply_loupes(pm: &mut PixmapMut, sel: IR, loupes: &[&Ann], sf: f32) {
    if loupes.is_empty() {
        return;
    }
    let pw = pm.width() as usize;
    // Instantané de la sélection avant assombrissement, source du zoom.
    let (sw, sh) = (sel.w as usize, sel.h as usize);
    let mut snap = vec![0u8; sw * sh * 4];
    {
        let d = pm.data_mut();
        for y in 0..sh {
            let s = ((sel.y as usize + y) * pw + sel.x as usize) * 4;
            snap[y * sw * 4..(y + 1) * sw * 4].copy_from_slice(&d[s..s + sw * 4]);
        }
    }
    if let Some(mut mask) = Mask::new(pm.width(), pm.height()) {
        for l in loupes {
            let (x0, y0, x1, y1) = loupe_bubble(l);
            if let Some(path) = oval(x0, y0, x1, y1) {
                mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
            }
        }
        mask.invert();
        pm.fill_rect(sel.rect(), &paint([0, 0, 0], 125), Transform::identity(), Some(&mask));
    }
    for l in loupes {
        let (x0, y0, x1, y1) = loupe_bubble(l);
        let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let (rx, ry) = (((x1 - x0) / 2.0).max(1.0), ((y1 - y0) / 2.0).max(1.0));
        let k = l.size.max(1.0);
        if k > 1.001 {
            let ir = IR {
                x: x0.floor() as i32,
                y: y0.floor() as i32,
                w: (x1 - x0).ceil() as i32 + 1,
                h: (y1 - y0).ceil() as i32 + 1,
            };
            if let Some(ir) = ir.intersect(sel) {
                let data = pm.data_mut();
                for py in ir.y..ir.y + ir.h {
                    let fy = py as f32 + 0.5;
                    let dy = (fy - cy) / ry;
                    for px in ir.x..ir.x + ir.w {
                        let fx = px as f32 + 0.5;
                        let dx = (fx - cx) / rx;
                        if dx * dx + dy * dy > 1.0 {
                            continue;
                        }
                        let sx = cx + (fx - cx) / k - 0.5 - sel.x as f32;
                        let sy = cy + (fy - cy) / k - 0.5 - sel.y as f32;
                        let px4 = bilinear(&snap, sw, sh, sx, sy);
                        let i = (py as usize * pw + px as usize) * 4;
                        data[i..i + 4].copy_from_slice(&px4);
                    }
                }
            }
        }
        if let Some(path) = oval(x0, y0, x1, y1) {
            pm.stroke_path(&path, &paint([255, 255, 255], 235), &stroke(1.0 * sf), Transform::identity(), None);
        }
    }
}

/// Pendant le tracé d'une loupe : la zone source en pointillés (ce qui sera
/// lisible dans la bulle) et le contour de la future bulle.
pub fn draw_loupe_preview(pm: &mut PixmapMut, l: &Ann, sf: f32) {
    let id = Transform::identity();
    let (x0, y0, x1, y1) = l.bbox();
    let (bx0, by0, bx1, by1) = loupe_bubble(l);
    // Future bulle : pointillés. Zone entourée (ce qui sera lisible) : trait fin.
    if let Some(p) = oval(bx0, by0, bx1, by1) {
        let mut st = stroke(1.4 * sf);
        st.dash = StrokeDash::new(vec![5.0 * sf, 4.0 * sf], 0.0);
        pm.stroke_path(&p, &paint([255, 255, 255], 230), &st, id, None);
    }
    if let Some(p) = oval(x0, y0, x1, y1) {
        pm.stroke_path(&p, &paint([255, 255, 255], 240), &stroke(0.8 * sf), id, None);
    }
}

/// Fine ombre sous le chiffre d'une pastille arc-en-ciel : sans elle, le
/// blanc se perd sur le jaune et le cyan.
fn number_shadow(pm: &mut PixmapMut, font: &FontRef<'static>, fs: f32, x: f32, y: f32, text: &str, sf: f32) {
    for (dx, dy, a) in [(0.0, 1.0, 0.55), (0.6, 0.7, 0.35), (-0.6, 0.7, 0.35)] {
        draw_line(pm, font, fs, x + dx * sf, y + dy * sf, text, [0, 0, 0], a);
    }
}

/// Pastille fantôme sous le pointeur : la place qu'occupera le prochain numéro.
#[allow(clippy::too_many_arguments)]
pub fn draw_number_ghost(pm: &mut PixmapMut, c: P, diam: f32, color: [u8; 3], text: &str, font: Option<&FontRef<'static>>, sf: f32, rainbow: bool) {
    let id = Transform::identity();
    let r = diam / 2.0;
    if let Some(p) = PathBuilder::from_circle(c.x, c.y, r) {
        if rainbow {
            rainbow_fill(pm, &p, HueMap::Angle(c.x, c.y, r, r), 0.65);
        } else {
            pm.fill_path(&p, &paint(color, 165), FillRule::Winding, id, None);
        }
        let mut st = stroke((1.0 * sf).max(diam * 0.035));
        st.dash = StrokeDash::new(vec![3.0 * sf, 2.5 * sf], 0.0);
        pm.stroke_path(&p, &paint([255, 255, 255], 240), &st, id, None);
    }
    if let Some(font) = font {
        let fs = diam * if text.chars().count() > 1 { 0.5 } else { 0.58 };
        if let Some((x0, y0, x1, y1)) = ink_bounds(font, fs, text) {
            let (x, y) = (c.x - (x0 + x1) / 2.0, c.y - (y0 + y1) / 2.0);
            if rainbow {
                number_shadow(pm, font, fs, x, y, text, sf);
            }
            draw_line(pm, font, fs, x, y, text, [255, 255, 255], 0.95);
        }
    }
}

fn bilinear(img: &[u8], w: usize, h: usize, x: f32, y: f32) -> [u8; 4] {
    let x = x.clamp(0.0, (w - 1) as f32);
    let y = y.clamp(0.0, (h - 1) as f32);
    let (x0, y0) = (x.floor() as usize, y.floor() as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let px = |xx: usize, yy: usize, c: usize| img[(yy * w + xx) * 4 + c] as f32;
    let mut out = [0u8; 4];
    for c in 0..4 {
        let top = px(x0, y0, c) * (1.0 - fx) + px(x1, y0, c) * fx;
        let bot = px(x0, y1, c) * (1.0 - fx) + px(x1, y1, c) * fx;
        out[c] = (top * (1.0 - fy) + bot * fy).round() as u8;
    }
    out
}

// ---------------------------------------------------------------- passe 3

pub fn draw_ann(pm: &mut PixmapMut, ann: &Ann, sf: f32, font: Option<&FontRef<'static>>, caret: bool) {
    let t = ann.size * sf;
    match ann.tool {
        Tool::Rect => {
            let (x0, y0, x1, y1) = ann.bbox();
            if let Some(r) = Rect::from_ltrb(x0, y0, x1, y1) {
                let path = PathBuilder::from_rect(r);
                stroke_ann(pm, &path, ann, t, HueMap::Angle((x0 + x1) / 2.0, (y0 + y1) / 2.0, (x1 - x0) / 2.0, (y1 - y0) / 2.0), sf);
            }
        }
        Tool::Ellipse => {
            let (x0, y0, x1, y1) = ann.bbox();
            if let Some(path) = oval(x0, y0, x1, y1) {
                stroke_ann(pm, &path, ann, t, HueMap::Angle((x0 + x1) / 2.0, (y0 + y1) / 2.0, (x1 - x0) / 2.0, (y1 - y0) / 2.0), sf);
            }
        }
        Tool::Line => {
            let e = ann.end();
            let mut pb = PathBuilder::new();
            pb.move_to(ann.a.x, ann.a.y);
            pb.line_to(e.x, e.y);
            if let Some(path) = pb.finish() {
                stroke_ann(pm, &path, ann, t, HueMap::axis(ann.a, e), sf);
            }
        }
        Tool::Arrow => draw_arrow(pm, ann, ann.a, ann.end(), t, sf),
        Tool::Pen => {
            if ann.pts.len() < 2 {
                return;
            }
            let p = &ann.pts;
            let mut pb = PathBuilder::new();
            pb.move_to(p[0].x, p[0].y);
            for i in 1..p.len() - 1 {
                let m = P { x: (p[i].x + p[i + 1].x) / 2.0, y: (p[i].y + p[i + 1].y) / 2.0 };
                pb.quad_to(p[i].x, p[i].y, m.x, m.y);
            }
            let l = p[p.len() - 1];
            pb.line_to(l.x, l.y);
            if let Some(path) = pb.finish() {
                // Tracé refermé sur lui-même : tour de roue ; sinon d'un bout à l'autre.
                let bb = path.bounds();
                let diag = (bb.width().powi(2) + bb.height().powi(2)).sqrt();
                let gap = ((l.x - p[0].x).powi(2) + (l.y - p[0].y).powi(2)).sqrt();
                let m = if gap < diag * 0.3 {
                    HueMap::Angle(bb.left() + bb.width() / 2.0, bb.top() + bb.height() / 2.0, bb.width() / 2.0, bb.height() / 2.0)
                } else {
                    HueMap::axis(p[0], l)
                };
                stroke_ann(pm, &path, ann, t, m, sf);
            }
        }
        Tool::Highlight => {
            // Mode « produit » : le texte dessous reste lisible, le fond prend la couleur.
            if let Some((top, bot)) = ann.row {
                let (x0, x1) = (ann.a.x.min(ann.b.x), ann.a.x.max(ann.b.x));
                if let Some(r) = rounded_rect(x0, top, (x1 - x0).max(1.0), bot - top, 2.0 * sf) {
                    if ann.rainbow {
                        let m = HueMap::axis(P { x: x0, y: top }, P { x: x1, y: top });
                        rainbow_fill(pm, &r, m, 0.45);
                    } else {
                        let pt = highlight_paint(pm, ann.color, (x0, top, x1, bot));
                        pm.fill_path(&r, &pt, FillRule::Winding, Transform::identity(), None);
                    }
                }
                return;
            }
            let mut pb = PathBuilder::new();
            if ann.constrain {
                pb.move_to(ann.a.x, ann.a.y);
                pb.line_to(ann.b.x, ann.a.y);
            } else if ann.pts.len() >= 2 {
                let p = &ann.pts;
                pb.move_to(p[0].x, p[0].y);
                for i in 1..p.len() - 1 {
                    let m = P { x: (p[i].x + p[i + 1].x) / 2.0, y: (p[i].y + p[i + 1].y) / 2.0 };
                    pb.quad_to(p[i].x, p[i].y, m.x, m.y);
                }
                let l = p[p.len() - 1];
                pb.line_to(l.x, l.y);
            }
            if let Some(path) = pb.finish() {
                let b = path.bounds();
                let st = Stroke { width: t, line_cap: LineCap::Square, line_join: LineJoin::Round, ..Stroke::default() };
                if ann.rainbow {
                    let m = HueMap::axis(P { x: b.left(), y: b.top() }, P { x: b.right(), y: b.top() });
                    if let Some(o) = path.stroke(&st, 1.0) {
                        rainbow_fill(pm, &o, m, 0.45);
                    }
                } else {
                    let pt = highlight_paint(pm, ann.color, (b.left(), b.top(), b.right(), b.bottom()));
                    pm.stroke_path(&path, &pt, &st, Transform::identity(), None);
                }
            }
        }
        Tool::Number => {
            // Pastille pleine, liseré blanc, numéro centré.
            let r = t / 2.0;
            let (cx, cy) = (ann.b.x, ann.b.y);
            let id = Transform::identity();
            if let Some(c) = PathBuilder::from_circle(cx, cy, r) {
                if ann.rainbow {
                    rainbow_fill(pm, &c, HueMap::Angle(cx, cy, r, r), 1.0);
                } else {
                    pm.fill_path(&c, &paint(ann.color, 255), FillRule::Winding, id, None);
                }
                pm.stroke_path(&c, &paint([255, 255, 255], 230), &stroke((0.8 * sf).max(t * 0.03)), id, None);
            }
            if let Some(font) = font {
                let c = ann.color;
                let lum = 0.2126 * c[0] as f32 + 0.7152 * c[1] as f32 + 0.0722 * c[2] as f32;
                let ink = if lum > 170.0 && !ann.rainbow { [28, 28, 30] } else { [255, 255, 255] };
                let fs = t * if ann.text.chars().count() > 1 { 0.5 } else { 0.58 };
                // Centrage sur le contour réel des chiffres, pas sur la police.
                if let Some((x0, y0, x1, y1)) = ink_bounds(font, fs, &ann.text) {
                    let x = cx - (x0 + x1) / 2.0;
                    let y = cy - (y0 + y1) / 2.0;
                    if ann.rainbow {
                        number_shadow(pm, font, fs, x, y, &ann.text, sf);
                    }
                    draw_line(pm, font, fs, x, y, &ann.text, ink, 1.0);
                }
            }
        }
        Tool::Text => {
            if let Some(font) = font {
                draw_text_ann(pm, font, ann, t, caret, sf);
            }
        }
        _ => {}
    }
}

/// Flèche à pointe ouverte : deux traits de la même épaisseur que le corps.
fn draw_arrow(pm: &mut PixmapMut, ann: &Ann, a: P, b: P, t: f32, sf: f32) {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1.0 {
        return;
    }
    let (ux, uy) = (dx / len, dy / len);
    let (nx, ny) = (-uy, ux);
    let head = (t * 2.6 + 9.0 * sf).min(len * 0.6);
    let spread = head * 0.62;
    let base = P { x: b.x - ux * head, y: b.y - uy * head };
    let mut pb = PathBuilder::new();
    pb.move_to(a.x, a.y);
    pb.line_to(b.x, b.y);
    pb.move_to(base.x + nx * spread, base.y + ny * spread);
    pb.line_to(b.x, b.y);
    pb.line_to(base.x - nx * spread, base.y - ny * spread);
    if let Some(path) = pb.finish() {
        stroke_ann(pm, &path, ann, t, HueMap::axis(a, b), sf);
    }
}

// ---------------------------------------------------------------- texte


/// Dessine une ligne de texte (haut à `y`) ; renvoie sa largeur.
/// Glyphe rastérisé une fois : position de la boîte et couverture.
pub struct GlyphBmp {
    x: i32,
    y: i32,
    w: usize,
    cov: Vec<u8>,
}

type GlyphKey = (usize, u16, u32);
type GlyphMap = std::collections::HashMap<GlyphKey, Option<std::sync::Arc<GlyphBmp>>>;

/// Cache de glyphes partagé entre fils : un fil le remplit pendant l'attente
/// de la capture, la première image n'a plus qu'à recopier.
fn glyph_cache() -> &'static std::sync::Mutex<GlyphMap> {
    static C: std::sync::OnceLock<std::sync::Mutex<GlyphMap>> = std::sync::OnceLock::new();
    C.get_or_init(Default::default)
}

fn glyph_bmp(font: &FontRef<'static>, id: ab_glyph::GlyphId, size: f32) -> Option<std::sync::Arc<GlyphBmp>> {
    let key = (font as *const _ as usize, id.0, (size * 8.0).round() as u32);
    if let Some(g) = glyph_cache().lock().unwrap().get(&key) {
        return g.clone();
    }
    let sc = font.as_scaled(PxScale::from(size));
    let g = id.with_scale_and_position(size, point(0.0, sc.ascent()));
    let bmp = font.outline_glyph(g).map(|og| {
        let bb = og.px_bounds();
        let (w, h) = (bb.width() as usize, bb.height() as usize);
        let mut cov = vec![0u8; w * h];
        og.draw(|gx, gy, v| {
            let i = gy as usize * w + gx as usize;
            if i < cov.len() {
                cov[i] = (v.min(1.0) * 255.0) as u8;
            }
        });
        std::sync::Arc::new(GlyphBmp { x: bb.min.x as i32, y: bb.min.y as i32, w, cov })
    });
    glyph_cache().lock().unwrap().insert(key, bmp.clone());
    bmp
}

/// Rastérise d'avance les glyphes d'un texte.
pub fn warm_glyphs(font: &FontRef<'static>, size: f32, s: &str) {
    let sc = font.as_scaled(PxScale::from(size));
    for ch in s.chars() {
        let _ = glyph_bmp(font, sc.glyph_id(ch), size);
    }
}

pub fn draw_line(pm: &mut PixmapMut, font: &FontRef<'static>, size: f32, x: f32, y: f32, s: &str, c: [u8; 3], alpha: f32) -> f32 {
    let sc = font.as_scaled(PxScale::from(size));
    let mut caret = x;
    let mut prev = None;
    let (pw, ph) = (pm.width() as i32, pm.height() as i32);
    let y0 = y.round() as i32;
    for ch in s.chars() {
        let id = sc.glyph_id(ch);
        if let Some(p) = prev {
            caret += sc.kern(p, id);
        }
        let base = caret.round();
        caret += sc.h_advance(id);
        prev = Some(id);
        let Some(g) = glyph_bmp(font, id, size) else { continue };
        let (gx0, gy0) = (base as i32 + g.x, y0 + g.y);
        let data = pm.data_mut();
        for (row, line) in g.cov.chunks_exact(g.w.max(1)).enumerate() {
            let py = gy0 + row as i32;
            if py < 0 || py >= ph {
                continue;
            }
            for (col, v) in line.iter().enumerate() {
                if *v == 0 {
                    continue;
                }
                let px = gx0 + col as i32;
                if px < 0 || px >= pw {
                    continue;
                }
                let a = *v as f32 / 255.0 * alpha;
                let i = ((py * pw + px) * 4) as usize;
                for k in 0..3 {
                    data[i + k] = (c[k] as f32 * a + data[i + k] as f32 * (1.0 - a)) as u8;
                }
                data[i + 3] = (255.0 * a + data[i + 3] as f32 * (1.0 - a)) as u8;
            }
        }
    }
    caret - x
}

/// Boîte des pixels dessinés par `draw_line` posé en (0, 0).
pub fn ink_bounds(font: &FontRef<'static>, size: f32, s: &str) -> Option<(f32, f32, f32, f32)> {
    let sc = font.as_scaled(PxScale::from(size));
    let mut caret = 0.0;
    let mut prev = None;
    let mut b: Option<(f32, f32, f32, f32)> = None;
    for ch in s.chars() {
        let id = sc.glyph_id(ch);
        if let Some(p) = prev {
            caret += sc.kern(p, id);
        }
        let g = id.with_scale_and_position(size, point(caret, sc.ascent()));
        caret += sc.h_advance(id);
        prev = Some(id);
        if let Some(og) = font.outline_glyph(g) {
            let r = og.px_bounds();
            b = Some(match b {
                None => (r.min.x, r.min.y, r.max.x, r.max.y),
                Some((a, c, d, e)) => (a.min(r.min.x), c.min(r.min.y), d.max(r.max.x), e.max(r.max.y)),
            });
        }
    }
    b
}

/// Haut de ligne (pour `draw_line`) qui centre les capitales sur `cy` :
/// les accents et jambages débordent, le corps reste sur l'axe.
pub fn centered_top(font: &FontRef<'static>, size: f32, cy: f32) -> f32 {
    match ink_bounds(font, size, "H") {
        Some((_, y0, _, y1)) => cy - (y0 + y1) / 2.0,
        None => cy - size * 0.6,
    }
}

pub fn line_width(font: &FontRef<'static>, size: f32, s: &str) -> f32 {
    let sc = font.as_scaled(PxScale::from(size));
    let mut w = 0.0;
    let mut prev = None;
    for ch in s.chars() {
        let id = sc.glyph_id(ch);
        if let Some(p) = prev {
            w += sc.kern(p, id);
        }
        w += sc.h_advance(id);
        prev = Some(id);
    }
    w
}

fn draw_text_ann(pm: &mut PixmapMut, font: &FontRef<'static>, ann: &Ann, size: f32, caret: bool, sf: f32) {
    let c = ann.color;
    let lum = 0.2126 * c[0] as f32 + 0.7152 * c[1] as f32 + 0.0722 * c[2] as f32;
    let halo = if lum < 70.0 && !ann.rainbow { [255, 255, 255] } else { [0, 0, 0] };
    let o = (size * 0.06).max(sf);
    let lh = size * 1.22;
    let lines: Vec<&str> = ann.text.split('\n').collect();
    for (i, line) in lines.iter().enumerate() {
        let y = ann.a.y + i as f32 * lh;
        for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0), (-0.7, -0.7), (0.7, -0.7), (-0.7, 0.7), (0.7, 0.7)] {
            draw_line(pm, font, size, ann.a.x + dx * o, y + dy * o, line, halo, 0.55);
        }
        if ann.rainbow {
            let total = line_width(font, size, line).max(1.0);
            let mut x = ann.a.x;
            for ch in line.chars() {
                let s = ch.to_string();
                let t = (x - ann.a.x) / total;
                x += draw_line(pm, font, size, x, y, &s, crate::ui::rainbow(t, false), 1.0);
            }
        } else {
            draw_line(pm, font, size, ann.a.x, y, line, c, 1.0);
        }
    }
    if caret {
        let last = lines.last().copied().unwrap_or("");
        let x = ann.a.x + line_width(font, size, last) + sf;
        let y = ann.a.y + (lines.len() - 1) as f32 * lh;
        if let Some(r) = Rect::from_xywh(x, y + size * 0.08, (1.5 * sf).max(size * 0.07), size * 1.05) {
            pm.fill_rect(r, &paint(halo, 140), Transform::identity(), None);
            if let Some(r2) = Rect::from_xywh(r.x() + sf * 0.5, r.y() + sf * 0.5, (r.width() - sf).max(sf), r.height() - sf) {
                pm.fill_rect(r2, &paint(c, 255), Transform::identity(), None);
            }
        }
    }
}

// ---------------------------------------------------------------- cadres

/// Cadre de capture : trait fin et équerres d'angle façon viseur.
pub fn stroke_rect(pm: &mut PixmapMut, r: IR, sf: f32, hot: Option<usize>) {
    let id = Transform::identity();
    let (x0, y0) = (r.x as f32, r.y as f32);
    let (x1, y1) = ((r.x + r.w) as f32, (r.y + r.h) as f32);
    let fine = (0.5 * sf).max(1.0);
    frame_lines(pm, x0, y0, x1, y1, fine, sf);
    // Équerres posées juste à l'extérieur : elles ne mordent pas sur l'image.
    let o = 2.5 * sf;
    let th = 2.2 * sf;
    let l = (22.0 * sf).min((x1 - x0) / 3.0 + o).min((y1 - y0) / 3.0 + o).max(6.0 * sf);
    let (ax0, ay0, ax1, ay1) = (x0 - o, y0 - o, x1 + o, y1 + o);
    // Ordre des coins : haut-gauche, haut-droit, bas-gauche, bas-droit.
    for (k, (cx, cy, sx, sy)) in
        [(ax0, ay0, 1.0, 1.0), (ax1, ay0, -1.0, 1.0), (ax0, ay1, 1.0, -1.0), (ax1, ay1, -1.0, -1.0)].into_iter().enumerate()
    {
        // Coin survolé : poignée plus longue et plus épaisse.
        let (len, w) = if hot == Some(k) { (l * 1.35, th * 1.6) } else { (l, th) };
        let mut pb = PathBuilder::new();
        pb.move_to(cx, cy + sy * len);
        pb.line_to(cx, cy);
        pb.line_to(cx + sx * len, cy);
        if let Some(path) = pb.finish() {
            let al = 250;
            pm.stroke_path(&path, &paint([255, 255, 255], al), &stroke(w), id, None);
        }
    }
}

/// Style des côtés du cadre (essais : BIOSNAP_FRAME=0..5).
pub fn frame_style() -> u8 {
    static S: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *S.get_or_init(|| std::env::var("BIOSNAP_FRAME").ok().and_then(|v| v.parse().ok()).unwrap_or(6))
}

/// Remplit un côté (rectangle fin) d'un dégradé le long de (a → b).
fn grad_edge(pm: &mut PixmapMut, r: Rect, a: (f32, f32), b: (f32, f32), stops: &[(f32, [u8; 3], u8)]) {
    let st = stops
        .iter()
        .map(|(t, c, al)| tiny_skia::GradientStop::new(*t, Color::from_rgba8(c[0], c[1], c[2], *al)))
        .collect();
    let Some(sh) = tiny_skia::LinearGradient::new(
        tiny_skia::Point::from_xy(a.0, a.1),
        tiny_skia::Point::from_xy(b.0, b.1),
        st,
        tiny_skia::SpreadMode::Pad,
        Transform::identity(),
    ) else {
        return;
    };
    let mut p = Paint::default();
    p.shader = sh;
    p.anti_alias = true;
    pm.fill_rect(r, &p, Transform::identity(), None);
}

/// Les quatre côtés du cadre de sélection.
fn frame_lines(pm: &mut PixmapMut, x0: f32, y0: f32, x1: f32, y1: f32, fine: f32, sf: f32) {
    let id = Transform::identity();
    let outline = |pm: &mut PixmapMut, off: f32, w: f32, c: [u8; 3], a: u8, dash: Option<(f32, f32)>| {
        if let Some(rect) = Rect::from_ltrb(x0 - off, y0 - off, x1 + off, y1 + off) {
            let path = PathBuilder::from_rect(rect);
            let mut st = Stroke { width: w, ..Stroke::default() };
            if let Some((on, offd)) = dash {
                st.dash = tiny_skia::StrokeDash::new(vec![on, offd], 0.0);
            }
            pm.stroke_path(&path, &paint(c, a), &st, id, None);
        }
    };
    let h = fine / 2.0;
    // Côtés en rectangles fins : haut, bas, gauche, droite.
    let edges = [
        (Rect::from_ltrb(x0 - fine, y0 - fine, x1 + fine, y0), (x0, y0), (x1, y0)),
        (Rect::from_ltrb(x0 - fine, y1, x1 + fine, y1 + fine), (x0, y1), (x1, y1)),
        (Rect::from_ltrb(x0 - fine, y0, x0, y1), (x0, y0), (x0, y1)),
        (Rect::from_ltrb(x1, y0, x1 + fine, y1), (x1, y0), (x1, y1)),
    ];
    match frame_style() {
        // Dégradé : vif près des équerres, discret au milieu des côtés.
        1 => {
            for (r, a, b) in edges {
                if let Some(r) = r {
                    let w = [255, 255, 255];
                    grad_edge(pm, r, a, b, &[(0.0, w, 235), (0.5, w, 70), (1.0, w, 235)]);
                }
            }
        }
        // Double filet : sombre dehors, blanc dedans, lisible sur tout fond.
        2 => {
            outline(pm, fine + h, fine, [0, 0, 0], 150, None);
            outline(pm, h, fine, [255, 255, 255], 220, None);
        }
        // Pointillés fins, sur un filet sombre.
        3 => {
            outline(pm, h, fine, [0, 0, 0], 120, None);
            outline(pm, h, fine, [255, 255, 255], 230, Some((6.0 * sf, 4.0 * sf)));
        }
        // Filet simple + poignées au milieu de chaque côté.
        4 => {
            outline(pm, h, fine, [255, 255, 255], 175, None);
            let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
            let (l, t) = (16.0 * sf, 4.0 * sf);
            for (cx, cy, horiz) in [(mx, y0, true), (mx, y1, true), (x0, my, false), (x1, my, false)] {
                let (w, hh) = if horiz { (l, t) } else { (t, l) };
                if let Some(p) = rounded_rect(cx - w / 2.0, cy - hh / 2.0, w, hh, t / 2.0) {
                    pm.fill_path(&p, &paint([255, 255, 255], 245), FillRule::Winding, id, None);
                    pm.stroke_path(&p, &paint([0, 0, 0], 90), &Stroke { width: sf * 0.6, ..Stroke::default() }, id, None);
                }
            }
        }
        // Dégradé aux couleurs de l'icône : violet → rose.
        5 => {
            // Haut-gauche violet, bas-droit rose, mauve aux deux autres coins.
            let (v, m, r) = ([124, 92, 255], [190, 84, 205], [255, 77, 141]);
            for (k, (rc, a, b)) in edges.into_iter().enumerate() {
                if let Some(rc) = rc {
                    let (c0, c1) = if k == 0 || k == 2 { (v, m) } else { (m, r) };
                    grad_edge(pm, rc, a, b, &[(0.0, c0, 240), (1.0, c1, 240)]);
                }
            }
        }
        // Fond flou : le passage du net au flou dessine seul le bord.
        6 => outline(pm, h, fine, [255, 255, 255], 51, None),
        _ => outline(pm, h, fine, [255, 255, 255], 175, None),
    }
}

/// Variante de texture de la couronne (essais : BIOSNAP_REFLEX=0..4, ou
/// touches 0 à 5 pendant la visée).
static REFLEX: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(u8::MAX);

pub fn reflex_style() -> u8 {
    use std::sync::atomic::Ordering;
    let v = REFLEX.load(Ordering::Relaxed);
    if v != u8::MAX {
        return v;
    }
    let v = std::env::var("BIOSNAP_REFLEX").ok().and_then(|v| v.parse().ok()).unwrap_or(5).min(5);
    REFLEX.store(v, Ordering::Relaxed);
    v
}

pub fn set_reflex_style(v: u8) {
    REFLEX.store(v.min(5), std::sync::atomic::Ordering::Relaxed);
}

pub const REFLEX_NAMES: [&str; 6] = [
    "flou seul",
    "microprismes (flou)",
    "dépoli fin",
    "anneaux de Fresnel",
    "microprismes (net)",
    "microprismes + demi-disque flou",
];

fn hash2(x: i32, y: i32) -> u32 {
    let mut v = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
    v ^= v >> 15;
    v = v.wrapping_mul(0x2C1B_3C6D);
    v ^ (v >> 12)
}

/// Pixel de la couronne selon la variante : `b` flou, `sh` net, carrés de côté `n`.
fn ring_texture(b: &[u8], sh: &[u8], n: i32, x: i32, y: i32, d: f32, sf: f32) -> [f32; 3] {
    let at = |img: &[u8], x: i32, y: i32| -> [f32; 3] {
        let (x, y) = (x.clamp(0, n - 1), y.clamp(0, n - 1));
        let i = ((y * n + x) * 4) as usize;
        [img[i] as f32, img[i + 1] as f32, img[i + 2] as f32]
    };
    let add = |p: [f32; 3], g: f32| [(p[0] + g).clamp(0.0, 255.0), (p[1] + g).clamp(0.0, 255.0), (p[2] + g).clamp(0.0, 255.0)];
    // Microprismes : petites pyramides ; chaque facette dévie l'image et
    // prend une lumière différente.
    let prisms = |img: &[u8], cell: f32, dev: f32, light: f32| {
        let cs = cell.max(3.0);
        let (u, v) = ((x as f32 % cs) / cs - 0.5, (y as f32 % cs) / cs - 0.5);
        let (ox, oy, l) = if u.abs() > v.abs() {
            if u < 0.0 { (-dev, 0.0, light * 0.5) } else { (dev, 0.0, -light * 0.5) }
        } else if v < 0.0 {
            (0.0, -dev, light)
        } else {
            (0.0, dev, -light)
        };
        add(at(img, x + ox as i32, y + oy as i32), l)
    };
    match reflex_style() {
        // Microprismes sur l'image floue.
        1 | 5 => prisms(b, 3.0 * sf, 3.0 * sf, 10.0),
        // Dépoli : grain fin monochrome, discret.
        2 => {
            let g = (hash2(x, y) & 0xFF) as f32 / 255.0 - 0.5;
            add(at(b, x, y), g * 16.0 + 4.0)
        }
        // Anneaux de Fresnel concentriques.
        3 => add(at(b, x, y), (d / (1.4 * sf) * std::f32::consts::PI).sin() * 8.0),
        // Microprismes sur l'image nette : elle se fragmente et scintille.
        4 => prisms(sh, 3.0 * sf, 4.0 * sf, 8.0),
        _ => at(b, x, y),
    }
}

/// Visée reflex au centre de la sélection : couronne floue (microprismes)
/// autour d'un stigmomètre net coupé en deux demi-disques décalés.
pub fn draw_reflex(pm: &mut PixmapMut, r: IR, sf: f32) {
    let rr = (52.0 * sf).min(r.w.min(r.h) as f32 / 4.0);
    if rr < 18.0 * sf {
        return;
    }
    let ri = rr * 0.6;
    let (cx, cy) = (r.x as f32 + r.w as f32 / 2.0, r.y as f32 + r.h as f32 / 2.0);
    let n = (2.0 * rr).ceil() as i32 + 2;
    let (x0, y0) = ((cx - rr).floor() as i32 - 1, (cy - rr).floor() as i32 - 1);
    let (pw, ph) = (pm.width() as i32, pm.height() as i32);
    if x0 < 0 || y0 < 0 || x0 + n > pw || y0 + n > ph {
        return;
    }
    let Some(mut tmp) = Pixmap::new(n as u32, n as u32) else { return };
    {
        let src = pm.data_mut();
        let d = tmp.data_mut();
        for y in 0..n {
            let s0 = (((y0 + y) * pw + x0) * 4) as usize;
            d[(y * n * 4) as usize..((y + 1) * n * 4) as usize].copy_from_slice(&src[s0..s0 + (n * 4) as usize]);
        }
    }
    let sharp = tmp.clone();
    blur(&mut tmp.as_mut(), IR { x: 0, y: 0, w: n, h: n }, (5.0 * sf) as usize);
    // Décalage horizontal des deux demi-disques (image « non mise au point »).
    let shift = (3.0 * sf).round() as i32;
    let (b, sh) = (tmp.data(), sharp.data());
    let dst = pm.data_mut();
    let (lcx, lcy) = (cx - x0 as f32, cy - y0 as f32);
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (x as f32 + 0.5 - lcx, y as f32 + 0.5 - lcy);
            let d = (dx * dx + dy * dy).sqrt();
            let o = (((y0 + y) * pw + x0 + x) * 4) as usize;
            if d <= rr + 0.5 && d >= ri - 0.5 {
                // Couronne (microprismes), bords adoucis.
                let a = ((rr + 0.5 - d).min(d - ri + 0.5)).clamp(0.0, 1.0);
                let px = ring_texture(b, sh, n, x, y, d, sf);
                for k in 0..3 {
                    dst[o + k] = (px[k] * a + dst[o + k] as f32 * (1.0 - a)) as u8;
                }
            } else if d < ri - 0.5 {
                // Stigmomètre : deux demi-disques nets, décalés en sens contraires.
                // Variante 5 : moitié basse floue, comme avant la mise au point.
                if dy >= 0.0 && reflex_style() == 5 {
                    let i = ((y * n + x) * 4) as usize;
                    dst[o..o + 3].copy_from_slice(&b[i..i + 3]);
                    continue;
                }
                let sx = if dy < 0.0 { x - shift } else { x + shift };
                if sx >= 0 && sx < n {
                    let i = ((y * n + sx) * 4) as usize;
                    dst[o..o + 3].copy_from_slice(&sh[i..i + 3]);
                }
            }
        }
    }
    let id = Transform::identity();
    let thin = Stroke { width: (0.6 * sf).max(1.0), ..Stroke::default() };
    for (rad, al) in [(rr, 110u8), (ri, 150)] {
        if let Some(p) = PathBuilder::from_circle(cx, cy, rad) {
            pm.stroke_path(&p, &paint([255, 255, 255], al), &thin, id, None);
        }
    }
    let mut pb = PathBuilder::new();
    pb.move_to(cx - ri, cy);
    pb.line_to(cx + ri, cy);
    if let Some(p) = pb.finish() {
        pm.stroke_path(&p, &paint([255, 255, 255], 120), &thin, id, None);
    }
}

pub fn label_at(pm: &mut PixmapMut, font: &FontRef<'static>, sf: f32, x: f32, y: f32, s: &str) {
    let fs = 12.0 * sf;
    let w = line_width(font, fs, s) + 12.0 * sf;
    let h = 20.0 * sf;
    let x = x.min(pm.width() as f32 - w - 4.0 * sf).max(4.0 * sf);
    let y = y.min(pm.height() as f32 - h - 4.0 * sf).max(4.0 * sf);
    if let Some(bg) = rounded_rect(x, y, w, h, 5.0 * sf) {
        pm.fill_path(&bg, &paint([18, 18, 22], 220), FillRule::Winding, Transform::identity(), None);
    }
    draw_line(pm, font, fs, x + 6.0 * sf, y + (h - fs * 1.2) / 2.0, s, [240, 240, 245], 0.95);
}

#[allow(dead_code)]
pub fn color(c: [u8; 3]) -> Color {
    Color::from_rgba8(c[0], c[1], c[2], 255)
}

// ---------------------------------------------------------------- couper

/// Bande retirée par l'outil Couper : glissé vertical = rangées, horizontal = colonnes.
/// Renvoie (rangées ?, début, fin) en pixels, bornés à la sélection.
pub fn cut_band(ann: &Ann, sel: IR) -> Option<(bool, i32, i32)> {
    let rows = (ann.b.y - ann.a.y).abs() >= (ann.b.x - ann.a.x).abs();
    let (lo, hi, s0, s1) = if rows {
        (ann.a.y.min(ann.b.y), ann.a.y.max(ann.b.y), sel.y, sel.y + sel.h)
    } else {
        (ann.a.x.min(ann.b.x), ann.a.x.max(ann.b.x), sel.x, sel.x + sel.w)
    };
    let (lo, hi) = ((lo.round() as i32).clamp(s0, s1), (hi.round() as i32).clamp(s0, s1));
    // On garde toujours au moins quelques pixels.
    (hi - lo >= 2 && (s1 - s0) - (hi - lo) >= 8).then_some((rows, lo, hi))
}

pub fn draw_cut_preview(pm: &mut PixmapMut, ann: &Ann, sel: IR, sf: f32) {
    let Some((rows, lo, hi)) = cut_band(ann, sel) else { return };
    let r = if rows {
        Rect::from_xywh(sel.x as f32, lo as f32, sel.w as f32, (hi - lo) as f32)
    } else {
        Rect::from_xywh(lo as f32, sel.y as f32, (hi - lo) as f32, sel.h as f32)
    };
    let Some(r) = r else { return };
    pm.fill_rect(r, &paint([255, 55, 95], 70), Transform::identity(), None);
    // Hachures.
    let mut pb = PathBuilder::new();
    let step = 14.0 * sf;
    let (x0, y0, x1, y1) = (r.left(), r.top(), r.right(), r.bottom());
    let mut t = -(y1 - y0);
    while t < x1 - x0 {
        pb.move_to(x0 + t, y1);
        pb.line_to(x0 + t + (y1 - y0), y0);
        t += step;
    }
    if let Some(h) = pb.finish() {
        let mask = {
            let mut m = Mask::new(pm.width(), pm.height());
            if let Some(m) = m.as_mut() {
                m.fill_path(&PathBuilder::from_rect(r), FillRule::Winding, false, Transform::identity());
            }
            m
        };
        pm.stroke_path(&h, &paint([255, 55, 95], 120), &stroke(1.5 * sf), Transform::identity(), mask.as_ref());
    }
    let mut edge = stroke(1.5 * sf);
    edge.dash = StrokeDash::new(vec![6.0 * sf, 4.0 * sf], 0.0);
    let mut pb = PathBuilder::new();
    if rows {
        pb.move_to(x0, y0);
        pb.line_to(x1, y0);
        pb.move_to(x0, y1);
        pb.line_to(x1, y1);
    } else {
        pb.move_to(x0, y0);
        pb.line_to(x0, y1);
        pb.move_to(x1, y0);
        pb.line_to(x1, y1);
    }
    if let Some(e) = pb.finish() {
        pm.stroke_path(&e, &paint([255, 55, 95], 255), &edge, Transform::identity(), None);
    }
}

// ---------------------------------------------------------------- détection de texte

fn lum(d: &[u8], i: usize) -> i32 {
    (d[i] as i32 * 54 + d[i + 1] as i32 * 183 + d[i + 2] as i32 * 19) >> 8
}

/// Luminance dominante d'une zone : le fond.
fn background(img: &Pixmap, x0: i32, y0: i32, x1: i32, y1: i32) -> i32 {
    let w = img.width() as usize;
    let d = img.data();
    let mut hist = [0u32; 64];
    let stepx = ((x1 - x0) / 120).max(1) as usize;
    for y in (y0..y1).step_by(2) {
        for x in (x0..x1).step_by(stepx) {
            hist[(lum(d, (y as usize * w + x as usize) * 4) >> 2) as usize] += 1;
        }
    }
    let (bin, _) = hist.iter().enumerate().max_by_key(|(_, c)| **c).unwrap();
    (bin as i32) * 4 + 2
}

const INK: i32 = 56;

/// Ligne de texte sous (x, y) : (haut, bas) avec une petite marge, ou rien.
pub fn detect_row(img: &Pixmap, x: f32, y: f32, sf: f32) -> Option<(f32, f32)> {
    let (iw, ih) = (img.width() as i32, img.height() as i32);
    let (px, py) = (x as i32, y as i32);
    let hw = (150.0 * sf) as i32;
    let hh = (45.0 * sf) as i32;
    let (x0, x1) = ((px - hw).max(0), (px + hw).min(iw));
    let (y0, y1) = ((py - hh).max(0), (py + hh).min(ih));
    if x1 - x0 < 8 || y1 - y0 < 8 || py < y0 || py >= y1 {
        return None;
    }
    let bg = background(img, x0, y0, x1, y1);
    let w = img.width() as usize;
    let d = img.data();
    // Encre par rangée. Le seuil est relatif à la ligne la plus dense près du
    // pointeur : un fond texturé (dégradé, étoiles vus à travers un terminal
    // translucide) laisse 4 à 25 pixels entre les lignes, le texte 90 à 200.
    let counts: Vec<u32> = (y0..y1)
        .map(|yy| {
            (x0..x1)
                .filter(|xx| (lum(d, (yy as usize * w + *xx as usize) * 4) - bg).abs() > INK)
                .count() as u32
        })
        .collect();
    let near = (12.0 * sf) as i32;
    let peak = ((py - near).max(y0)..(py + near).min(y1))
        .map(|yy| counts[(yy - y0) as usize])
        .max()
        .unwrap_or(0);
    if peak < 6 {
        return None;
    }
    // Cœur de la ligne : corps des lettres et capitales.
    let thr = ((peak as f32 * 0.30) as u32).max(3);
    let rows: Vec<bool> = counts.iter().map(|c| *c >= thr).collect();
    let at = |yy: i32| -> bool { yy >= y0 && yy < y1 && rows[(yy - y0) as usize] };
    let reach = (5.0 * sf) as i32;
    let start = (0..=reach).flat_map(|k| [py + k, py - k]).find(|yy| at(*yy))?;
    let gap = (1.5 * sf).ceil() as i32;
    let (mut top, mut bot) = (start, start);
    'up: loop {
        for k in 1..=gap + 1 {
            if at(top - k) {
                top -= k;
                continue 'up;
            }
        }
        break;
    }
    'down: loop {
        for k in 1..=gap + 1 {
            if at(bot + k) {
                bot += k;
                continue 'down;
            }
        }
        break;
    }
    // Le cœur trouvé (corps des lettres), on rattrape jambages et accents,
    // plus clairsemés : seuil bas, sur au plus la moitié de la hauteur du cœur
    // pour ne jamais rejoindre la ligne voisine.
    let core = bot - top + 1;
    let low = ((peak as f32 * 0.03) as u32).max(3);
    let cap = ((core as f32 * 0.45) as i32).max((3.0 * sf) as i32);
    let cnt = |yy: i32| -> u32 { if yy >= y0 && yy < y1 { counts[(yy - y0) as usize] } else { 0 } };
    let (t0, b0) = (top, bot);
    for k in 1..=cap {
        if cnt(t0 - k) >= low || cnt(t0 - k - 1) >= low {
            if cnt(t0 - k) >= low {
                top = t0 - k;
            }
        } else {
            break;
        }
    }
    for k in 1..=cap {
        if cnt(b0 + k) >= low || cnt(b0 + k + 1) >= low {
            if cnt(b0 + k) >= low {
                bot = b0 + k;
            }
        } else {
            break;
        }
    }
    let h = (bot - top + 1) as f32;
    // Hors des hauteurs plausibles d'une ligne de texte : pas d'aimant.
    if h < 5.0 * sf || h > 70.0 * sf || top <= y0 || bot >= y1 - 1 {
        return None;
    }
    let pad = (h * 0.08).max(1.5 * sf);
    Some((top as f32 - pad, bot as f32 + 1.0 + pad))
}

/// Premier et dernier pixel d'encre d'une ligne entre x0 et x1.
pub fn ink_extent(img: &Pixmap, row: (f32, f32), x0: f32, x1: f32, sf: f32) -> Option<(f32, f32)> {
    let (iw, ih) = (img.width() as i32, img.height() as i32);
    let (ya, yb) = ((row.0 as i32).max(0), (row.1 as i32).min(ih));
    let (xa, xb) = ((x0 as i32).max(0), (x1 as i32).min(iw));
    if xb - xa < 2 || yb - ya < 2 {
        return None;
    }
    let bg = background(img, xa, ya, xb, yb);
    let w = img.width() as usize;
    let d = img.data();
    // Au moins 2 pixels : une étoile isolée du fond d'écran ne compte pas.
    let col_ink = |xx: i32| {
        (ya..yb).filter(|yy| (lum(d, (*yy as usize * w + xx as usize) * 4) - bg).abs() > INK).count() >= 2
    };
    let first = (xa..xb).find(|x| col_ink(*x))?;
    let last = (xa..xb).rev().find(|x| col_ink(*x))?;
    let pad = 2.5 * sf;
    Some((first as f32 - pad, last as f32 + 1.0 + pad))
}

/// Curseur en I à la hauteur de la ligne détectée.
pub fn draw_ibeam(pm: &mut PixmapMut, x: f32, row: (f32, f32), c: [u8; 3], sf: f32) {
    let mut pb = PathBuilder::new();
    let s = 3.0 * sf;
    pb.move_to(x, row.0);
    pb.line_to(x, row.1);
    pb.move_to(x - s, row.0);
    pb.line_to(x + s, row.0);
    pb.move_to(x - s, row.1);
    pb.line_to(x + s, row.1);
    if let Some(p) = pb.finish() {
        pm.stroke_path(&p, &paint([0, 0, 0], 120), &stroke(3.0 * sf), Transform::identity(), None);
        pm.stroke_path(&p, &paint(c, 255), &stroke(1.5 * sf), Transform::identity(), None);
    }
}

/// Pour chaque rangée, nombre de pixels d'« encre » (écart au fond dominant).
pub fn row_ink(rgba: &[u8], w: usize, h: usize) -> Vec<u32> {
    let mut hist = [0u32; 64];
    for i in (0..w * h).step_by(7) {
        hist[(lum(rgba, i * 4) >> 2) as usize] += 1;
    }
    let bg = hist.iter().enumerate().max_by_key(|(_, c)| **c).map_or(0, |(b, _)| b as i32 * 4 + 2);
    (0..h)
        .map(|y| (0..w).filter(|x| (lum(rgba, (y * w + x) * 4) - bg).abs() > INK).count() as u32)
        .collect()
}

/// Diagnostic : fond estimé et encre par rangée autour d'un point.
pub fn debug_row(img: &Pixmap, x: f32, y: f32, sf: f32) {
    let (iw, ih) = (img.width() as i32, img.height() as i32);
    let (px, py) = (x as i32, y as i32);
    let hw = (150.0 * sf) as i32;
    let hh = (45.0 * sf) as i32;
    let (x0, x1) = ((px - hw).max(0), (px + hw).min(iw));
    let (y0, y1) = ((py - hh).max(0), (py + hh).min(ih));
    let bg = background(img, x0, y0, x1, y1);
    let w = img.width() as usize;
    let d = img.data();
    let mut lums: Vec<i32> = (x0..x1).map(|xx| lum(d, (py as usize * w + xx as usize) * 4)).collect();
    lums.sort();
    println!("  fond={bg}  lum ligne pointeur : min={} med={} max={}", lums[0], lums[lums.len() / 2], lums[lums.len() - 1]);
    let mut line = String::new();
    for yy in (y0..y1).step_by(2) {
        let n = (x0..x1).filter(|xx| (lum(d, (yy as usize * w + *xx as usize) * 4) - bg).abs() > INK).count();
        line.push_str(&format!("{}{} ", if yy == py || yy + 1 == py { ">" } else { "" }, n));
    }
    println!("  encre/rangée (pas 2) : {line}");
}

/// Emprise dessinée d'une annotation (trait compris), pour faire grandir le
/// cadre quand elle déborde de l'image. Rien pour les outils qui agissent sur
/// l'image elle-même (flou, pixels, loupe, coupe).
pub fn ann_extent(a: &Ann, sf: f32, font: Option<&FontRef<'static>>) -> Option<(f32, f32, f32, f32)> {
    let t = a.size * sf;
    let grow = |(x0, y0, x1, y1): (f32, f32, f32, f32), m: f32| (x0 - m, y0 - m, x1 + m, y1 + m);
    let pts = |p: &[P]| {
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for q in p {
            x0 = x0.min(q.x);
            y0 = y0.min(q.y);
            x1 = x1.max(q.x);
            y1 = y1.max(q.y);
        }
        (x0, y0, x1, y1)
    };
    match a.tool {
        Tool::Rect | Tool::Ellipse => Some(grow(a.bbox(), t / 2.0)),
        Tool::Line => Some(grow(pts(&[a.a, a.end()]), t / 2.0)),
        Tool::Arrow => {
            let head = t * 2.6 + 9.0 * sf;
            Some(grow(pts(&[a.a, a.end()]), (head * 0.62).max(t / 2.0) + t / 2.0))
        }
        Tool::Pen => Some(grow(pts(&a.pts), t / 2.0)),
        Tool::Highlight => match a.row {
            Some((top, bot)) => Some((a.a.x.min(a.b.x), top, a.a.x.max(a.b.x), bot)),
            None if a.constrain => Some(grow(pts(&[a.a, P { x: a.b.x, y: a.a.y }]), t / 2.0)),
            None => Some(grow(pts(&a.pts), t / 2.0)),
        },
        Tool::Number => Some(grow((a.b.x, a.b.y, a.b.x, a.b.y), t / 2.0 + sf)),
        Tool::Text => {
            let font = font?;
            let lh = t * 1.22;
            let lines: Vec<&str> = a.text.split('\n').collect();
            let w = lines.iter().map(|l| line_width(font, t, l)).fold(0.0, f32::max);
            Some(grow((a.a.x, a.a.y, a.a.x + w, a.a.y + lines.len() as f32 * lh), t * 0.1 + 2.0 * sf))
        }
        _ => None,
    }
}

/// Remplit un rectangle d'une couleur unie (bandes ajoutées au cadre).
pub fn fill_ir(pm: &mut PixmapMut, r: IR, c: [u8; 3]) {
    let pw = pm.width() as usize;
    let px = [c[0], c[1], c[2], 255];
    let d = pm.data_mut();
    for row in r.y as usize..(r.y + r.h) as usize {
        let i = (row * pw + r.x as usize) * 4;
        for p in d[i..i + r.w as usize * 4].chunks_exact_mut(4) {
            p.copy_from_slice(&px);
        }
    }
}

/// Couleur d'un pixel de la capture.
pub fn pixel_at(img: &Pixmap, p: P) -> [u8; 3] {
    let x = (p.x.floor() as i32).clamp(0, img.width() as i32 - 1) as usize;
    let y = (p.y.floor() as i32).clamp(0, img.height() as i32 - 1) as usize;
    let i = (y * img.width() as usize + x) * 4;
    let d = img.data();
    [d[i], d[i + 1], d[i + 2]]
}

pub fn hex(c: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

/// Pipette : grille de pixels agrandis autour du pointeur, pixel visé
/// encadré, et la couleur en hexadécimal dessous.
pub fn draw_eyedropper(pm: &mut PixmapMut, img: &Pixmap, p: P, zoom: f32, sf: f32, font: Option<&FontRef<'static>>) {
    const N: i32 = 11;
    let id = Transform::identity();
    let cell = (zoom * sf).round().max(2.0);
    let size = cell * N as f32;
    let lab_h = 24.0 * sf;
    let gap = 22.0 * sf;
    let (pw, ph) = (pm.width() as f32, pm.height() as f32);
    let mut x = p.x + gap;
    let mut y = p.y + gap;
    if x + size > pw - 4.0 * sf {
        x = p.x - gap - size;
    }
    if y + size + lab_h + 6.0 * sf > ph - 4.0 * sf {
        y = p.y - gap - size - lab_h - 6.0 * sf;
    }
    let (cx, cy) = (p.x.floor() as i32, p.y.floor() as i32);
    for j in 0..N {
        for i in 0..N {
            let c = pixel_at(img, P { x: (cx + i - N / 2) as f32, y: (cy + j - N / 2) as f32 });
            if let Some(r) = Rect::from_xywh(x + i as f32 * cell, y + j as f32 * cell, cell, cell) {
                pm.fill_rect(r, &paint(c, 255), id, None);
            }
        }
    }
    // Pixel visé : liseré noir et blanc, visible sur toute couleur.
    let k = (N / 2) as f32 * cell;
    if let Some(r) = Rect::from_xywh(x + k, y + k, cell, cell) {
        let path = PathBuilder::from_rect(r);
        pm.stroke_path(&path, &paint([0, 0, 0], 220), &stroke(2.4 * sf), id, None);
        pm.stroke_path(&path, &paint([255, 255, 255], 255), &stroke(1.0 * sf), id, None);
    }
    if let Some(r) = Rect::from_xywh(x, y, size, size) {
        let path = PathBuilder::from_rect(r);
        pm.stroke_path(&path, &paint([255, 255, 255], 230), &stroke(1.5 * sf), id, None);
    }
    let c = pixel_at(img, p);
    let text = hex(c);
    let ly = y + size + 6.0 * sf;
    if let Some(bg) = rounded_rect(x, ly, size, lab_h, 7.0 * sf) {
        pm.fill_path(&bg, &paint([26, 26, 32], 255), FillRule::Winding, id, None);
        pm.stroke_path(&bg, &paint([255, 255, 255], 30), &stroke(sf), id, None);
    }
    if let Some(sw) = PathBuilder::from_circle(x + 13.0 * sf, ly + lab_h / 2.0, 6.0 * sf) {
        pm.fill_path(&sw, &paint(c, 255), FillRule::Winding, id, None);
        pm.stroke_path(&sw, &paint([255, 255, 255], 200), &stroke(sf), id, None);
    }
    if let Some(font) = font {
        let fs = 12.5 * sf;
        draw_line(pm, font, fs, x + 25.0 * sf, centered_top(font, fs, ly + lab_h / 2.0), &text, [245, 245, 247], 0.95);
    }
}
