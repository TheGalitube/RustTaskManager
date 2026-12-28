//! CPU rasterizer for egui's output.
//!
//! Loading a GPU driver costs tens of megabytes and hundreds of milliseconds (see
//! `BENCHMARKS.md`), which a system monitor should not spend. The UI consists almost
//! entirely of flat rectangles and glyph quads; both have fast paths here.
use egui::epaint::{ClippedPrimitive, ImageData, Mesh, Primitive, Vertex, textures::TexturesDelta};
use egui::{Color32, Rect, TextureId};
use std::collections::HashMap;

struct Texture {
    w: usize,
    h: usize,
    px: Vec<Color32>,
}

#[derive(Default)]
pub struct Renderer {
    textures: HashMap<TextureId, Texture>,
    fb: Vec<u32>,
    w: usize,
    h: usize,
}

/// Above this many pixels the frame is split into bands rendered in parallel.
const PARALLEL_PIXELS: usize = 1_200_000;
const BANDS: usize = 4;

impl Renderer {
    /// Uploads and frees textures. `set` must be applied before painting, `free` after.
    pub fn set_textures(&mut self, delta: &TexturesDelta) {
        for (id, images) in &delta.set {
            for d in images {
                let ImageData::Color(img) = &d.image;
                let [w, h] = img.resolution();
                match d.pos {
                    None => {
                        self.textures.insert(*id, Texture { w, h, px: img.pixels().to_vec() });
                    }
                    Some([x, y]) => {
                        let Some(t) = self.textures.get_mut(id) else { continue };
                        for row in 0..h.min(t.h.saturating_sub(y)) {
                            let n = w.min(t.w.saturating_sub(x));
                            let dst = (y + row) * t.w + x;
                            t.px[dst..dst + n].copy_from_slice(&img.pixels()[row * w..row * w + n]);
                        }
                    }
                }
            }
        }
    }

    pub fn free_textures(&mut self, delta: &TexturesDelta) {
        for id in &delta.free {
            self.textures.remove(id);
        }
    }

    /// Renders a frame and returns it as top-down 0x00RRGGBB pixels.
    pub fn paint(&mut self, size: [usize; 2], ppp: f32, clear: Color32, prims: &[ClippedPrimitive]) -> &[u32] {
        [self.w, self.h] = size;
        let n = self.w * self.h;
        if self.fb.len() != n {
            // Do not keep a maximized frame's buffer after the window shrinks.
            self.fb = vec![0; n];
        }
        if n == 0 {
            return &self.fb;
        }
        let (w, textures) = (self.w, &self.textures);
        if n < PARALLEL_PIXELS {
            Band { y0: 0, w, fb: &mut self.fb, textures, ppp }.paint(clear, prims);
        } else {
            let rows = self.h.div_ceil(BANDS);
            std::thread::scope(|s| {
                for (i, fb) in self.fb.chunks_mut(rows * w).enumerate() {
                    s.spawn(move || Band { y0: i * rows, w, fb, textures, ppp }.paint(clear, prims));
                }
            });
        }
        &self.fb
    }

    /// Drops the frame buffer while the window is hidden.
    pub fn release_frame(&mut self) {
        self.fb = Vec::new();
    }
}

/// Integer clip rectangle, exclusive at `x1`/`y1`.
#[derive(Clone, Copy)]
struct Clip {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

struct Band<'a> {
    y0: usize,
    w: usize,
    fb: &'a mut [u32],
    textures: &'a HashMap<TextureId, Texture>,
    ppp: f32,
}

fn pack(c: Color32) -> u32 {
    u32::from(c.r()) << 16 | u32::from(c.g()) << 8 | u32::from(c.b())
}

/// Premultiplied "over" on two channels at a time.
#[inline(always)]
fn blend(dst: u32, src: u32, alpha: u32) -> u32 {
    let ia = 255 - alpha;
    let rb = (dst & 0x00FF_00FF) * ia + 0x0080_0080;
    let g = (dst & 0x0000_FF00) * ia + 0x0000_8000;
    let rb = ((rb + ((rb >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF;
    let g = ((g + ((g >> 8) & 0x0000_FF00)) >> 8) & 0x0000_FF00;
    // Additive colours (alpha 0) could overflow, so saturate per channel.
    let sum_rb = rb + (src & 0x00FF_00FF);
    let sum_g = g + (src & 0x0000_FF00);
    if (sum_rb & 0xFF00_FF00) | (sum_g & 0x00FF_0000) == 0 {
        sum_rb | sum_g
    } else {
        let r = (sum_rb >> 16).min(255);
        let b = (sum_rb & 0xFFFF).min(255);
        let g = (sum_g >> 8).min(255);
        r << 16 | g << 8 | b
    }
}

#[inline(always)]
fn mul(a: Color32, b: Color32) -> Color32 {
    if a == Color32::WHITE {
        return b;
    }
    let m = |x: u8, y: u8| ((u32::from(x) * u32::from(y) + 127) / 255) as u8;
    Color32::from_rgba_premultiplied(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()), m(a.a(), b.a()))
}

impl Texture {
    fn at(&self, x: i32, y: i32) -> Color32 {
        let x = x.clamp(0, self.w as i32 - 1) as usize;
        let y = y.clamp(0, self.h as i32 - 1) as usize;
        self.px[y * self.w + x]
    }

    /// Bilinear sample at texel coordinates.
    fn sample(&self, u: f32, v: f32) -> Color32 {
        let (u, v) = (u - 0.5, v - 0.5);
        let (x, y) = (u.floor(), v.floor());
        let (fx, fy) = (((u - x) * 256.0) as u32, ((v - y) * 256.0) as u32);
        let (x, y) = (x as i32, y as i32);
        if fx == 0 && fy == 0 {
            return self.at(x, y);
        }
        let c = [self.at(x, y), self.at(x + 1, y), self.at(x, y + 1), self.at(x + 1, y + 1)].map(|c| c.to_array());
        let w = [(256 - fx) * (256 - fy), fx * (256 - fy), (256 - fx) * fy, fx * fy];
        let ch = |i: usize| (((0..4).map(|k| u32::from(c[k][i]) * w[k]).sum::<u32>() + 32768) >> 16) as u8;
        Color32::from_rgba_premultiplied(ch(0), ch(1), ch(2), ch(3))
    }
}

impl Band<'_> {
    fn paint(mut self, clear: Color32, prims: &[ClippedPrimitive]) {
        self.fb.fill(pack(clear));
        let (by0, by1) = (self.y0 as i32, (self.y0 + self.fb.len() / self.w) as i32);
        for p in prims {
            let c = self.pixel_rect(p.clip_rect);
            let clip = Clip { x0: c.x0.max(0), y0: c.y0.max(by0), x1: c.x1.min(self.w as i32), y1: c.y1.min(by1) };
            if clip.x0 >= clip.x1 || clip.y0 >= clip.y1 {
                continue;
            }
            match &p.primitive {
                Primitive::Mesh(m) => self.mesh(m, clip),
                Primitive::Clear(r) => {
                    let r = self.pixel_rect(*r);
                    let r = Clip {
                        x0: r.x0.max(clip.x0),
                        y0: r.y0.max(clip.y0),
                        x1: r.x1.min(clip.x1),
                        y1: r.y1.min(clip.y1),
                    };
                    self.fill(r, Color32::BLACK);
                }
                Primitive::Callback(_) => {}
            }
        }
    }

    fn pixel_rect(&self, r: Rect) -> Clip {
        let p = |v: f32| (v * self.ppp).round().clamp(-1e6, 1e6) as i32;
        Clip { x0: p(r.min.x), y0: p(r.min.y), x1: p(r.max.x), y1: p(r.max.y) }
    }

    fn row(&mut self, y: i32, x0: i32, x1: i32) -> &mut [u32] {
        let o = (y as usize - self.y0) * self.w;
        &mut self.fb[o + x0 as usize..o + x1 as usize]
    }

    fn fill(&mut self, r: Clip, c: Color32) {
        if r.x0 >= r.x1 {
            return;
        }
        let (src, a) = (pack(c), u32::from(c.a()));
        for y in r.y0..r.y1 {
            let row = self.row(y, r.x0, r.x1);
            if a == 255 {
                row.fill(src);
            } else {
                row.iter_mut().for_each(|d| *d = blend(*d, src, a));
            }
        }
    }

    fn mesh(&mut self, m: &Mesh, clip: Clip) {
        let Some(tex) = self.textures.get(&m.texture_id) else { return };
        let ppp = self.ppp;
        let v = |i: u32| {
            let mut v = m.vertices[i as usize];
            v.pos = (v.pos.to_vec2() * ppp).to_pos2();
            v
        };
        let mut i = 0;
        while i + 3 <= m.indices.len() {
            // Glyphs, images and square-cornered rectangles arrive as two triangles.
            if let Some(q) = m.indices.get(i..i + 6)
                && let Some((min, max)) = as_quad(v(q[0]), v(q[1]), v(q[2]), v(q[3]), v(q[4]), v(q[5]))
            {
                self.quad(tex, &min, &max, clip);
                i += 6;
                continue;
            }
            let t = &m.indices[i..i + 3];
            self.triangle(tex, v(t[0]), v(t[1]), v(t[2]), clip);
            i += 3;
        }
    }

    /// Axis-aligned, single-colour quad.
    fn quad(&mut self, tex: &Texture, a: &Vertex, b: &Vertex, clip: Clip) {
        let r = Clip {
            x0: ((a.pos.x - 0.5).ceil() as i32).max(clip.x0),
            y0: ((a.pos.y - 0.5).ceil() as i32).max(clip.y0),
            x1: ((b.pos.x - 0.5).ceil() as i32).min(clip.x1),
            y1: ((b.pos.y - 0.5).ceil() as i32).min(clip.y1),
        };
        if r.x0 >= r.x1 || r.y0 >= r.y1 {
            return;
        }
        let (tw, th) = (tex.w as f32, tex.h as f32);
        if a.uv == b.uv {
            self.fill(r, mul(a.color, tex.sample(a.uv.x * tw, a.uv.y * th)));
            return;
        }
        let du = (b.uv.x - a.uv.x) * tw / (b.pos.x - a.pos.x);
        let dv = (b.uv.y - a.uv.y) * th / (b.pos.y - a.pos.y);
        let u0 = a.uv.x * tw + (r.x0 as f32 + 0.5 - a.pos.x) * du;
        let v0 = a.uv.y * th + (r.y0 as f32 + 0.5 - a.pos.y) * dv;
        // Text is laid out on the pixel grid: one texel per pixel, sampled at texel centres.
        let frac = |f: f32| ((f - 0.5) - (f - 0.5).round()).abs();
        let one_to_one = (du - 1.0).abs() < 1e-3 && (dv - 1.0).abs() < 1e-3 && frac(u0) < 0.02 && frac(v0) < 0.02;
        for y in r.y0..r.y1 {
            let v = v0 + (y - r.y0) as f32 * dv;
            let color = a.color;
            let row = self.row(y, r.x0, r.x1);
            if one_to_one {
                let (tx, ty) = (u0 as usize, v as usize);
                if ty >= tex.h || tx >= tex.w {
                    continue;
                }
                let end = (tx + row.len()).min(tex.w);
                for (d, t) in row.iter_mut().zip(&tex.px[ty * tex.w + tx..ty * tex.w + end]) {
                    if *t != Color32::TRANSPARENT {
                        let c = mul(color, *t);
                        *d = blend(*d, pack(c), u32::from(c.a()));
                    }
                }
            } else {
                for (i, d) in row.iter_mut().enumerate() {
                    let c = mul(color, tex.sample(u0 + i as f32 * du, v));
                    *d = blend(*d, pack(c), u32::from(c.a()));
                }
            }
        }
    }

    fn triangle(&mut self, tex: &Texture, a: Vertex, b: Vertex, c: Vertex, clip: Clip) {
        let min_y = a.pos.y.min(b.pos.y).min(c.pos.y);
        let max_y = a.pos.y.max(b.pos.y).max(c.pos.y);
        let y0 = ((min_y - 0.5).ceil() as i32).max(clip.y0);
        let y1 = ((max_y - 0.5).ceil() as i32).min(clip.y1);
        let area = (b.pos - a.pos).x * (c.pos - a.pos).y - (b.pos - a.pos).y * (c.pos - a.pos).x;
        if y0 >= y1 || area.abs() < 1e-6 {
            return;
        }
        // Attribute planes: colour channels and texture coordinates.
        let (tw, th) = (tex.w as f32, tex.h as f32);
        let attr = |v: &Vertex| {
            let k = v.color.to_array().map(f32::from);
            [k[0], k[1], k[2], k[3], v.uv.x * tw, v.uv.y * th]
        };
        let (va, vb, vc) = (attr(&a), attr(&b), attr(&c));
        let (ab, ac) = (b.pos - a.pos, c.pos - a.pos);
        let dx: [f32; 6] = std::array::from_fn(|i| ((vb[i] - va[i]) * ac.y - (vc[i] - va[i]) * ab.y) / area);
        let dy: [f32; 6] = std::array::from_fn(|i| ((vc[i] - va[i]) * ab.x - (vb[i] - va[i]) * ac.x) / area);
        let textured = a.uv != b.uv || a.uv != c.uv;
        let flat = !textured && a.color == b.color && a.color == c.color;
        let base = if textured { Color32::WHITE } else { tex.sample(va[4], va[5]) };
        let flat_color = mul(a.color, base);
        let edges = [edge(a, b), edge(b, c), edge(c, a)];

        for y in y0..y1 {
            let py = y as f32 + 0.5;
            let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
            for e in &edges {
                if py >= e.y0 && py < e.y1 {
                    let x = e.x0 + (py - e.y0) * e.slope;
                    lo = lo.min(x);
                    hi = hi.max(x);
                }
            }
            if lo > hi {
                continue;
            }
            let x0 = ((lo - 0.5).ceil() as i32).max(clip.x0);
            let x1 = ((hi - 0.5).ceil() as i32).min(clip.x1);
            if x0 >= x1 {
                continue;
            }
            if flat {
                self.fill(Clip { x0, x1, y0: y, y1: y + 1 }, flat_color);
                continue;
            }
            let (ox, oy) = (x0 as f32 + 0.5 - a.pos.x, py - a.pos.y);
            let mut s: [f32; 6] = std::array::from_fn(|i| va[i] + dx[i] * ox + dy[i] * oy);
            for d in self.row(y, x0, x1) {
                let k = |i: usize| (s[i] + 0.5).clamp(0.0, 255.0) as u8;
                let t = if textured { tex.sample(s[4], s[5]) } else { base };
                let c = mul(t, Color32::from_rgba_premultiplied(k(0), k(1), k(2), k(3)));
                *d = blend(*d, pack(c), u32::from(c.a()));
                for (s, dx) in s.iter_mut().zip(&dx) {
                    *s += dx;
                }
            }
        }
    }
}

struct Edge {
    x0: f32,
    y0: f32,
    y1: f32,
    slope: f32,
}

/// Endpoints are ordered so that neighbouring triangles compute identical intersections.
fn edge(a: Vertex, b: Vertex) -> Edge {
    let (t, u) = if (a.pos.y, a.pos.x) <= (b.pos.y, b.pos.x) { (a.pos, b.pos) } else { (b.pos, a.pos) };
    Edge { x0: t.x, y0: t.y, y1: u.y, slope: if u.y > t.y { (u.x - t.x) / (u.y - t.y) } else { 0.0 } }
}

/// Recognizes two triangles that form an axis-aligned rectangle of one colour and returns
/// its top-left and bottom-right corners.
fn as_quad(a: Vertex, b: Vertex, c: Vertex, d: Vertex, e: Vertex, f: Vertex) -> Option<(Vertex, Vertex)> {
    let v = [a, b, c, d, e, f];
    if v.iter().any(|x| x.color != a.color) {
        return None;
    }
    let key = |v: &Vertex| (v.pos.x + v.pos.y, v.pos.x);
    let min = *v.iter().min_by(|x, y| key(x).partial_cmp(&key(y)).unwrap_or(std::cmp::Ordering::Equal))?;
    let max = *v.iter().max_by(|x, y| key(x).partial_cmp(&key(y)).unwrap_or(std::cmp::Ordering::Equal))?;
    let mut corners = [[0u8; 4]; 2];
    for (i, p) in v.iter().enumerate() {
        let (l, r) = (p.pos.x == min.pos.x, p.pos.x == max.pos.x);
        let (t, b) = (p.pos.y == min.pos.y, p.pos.y == max.pos.y);
        if !(l || r) || !(t || b) {
            return None;
        }
        // The texture must be mapped without rotation.
        if p.uv.x != (if l { min.uv.x } else { max.uv.x }) || p.uv.y != (if t { min.uv.y } else { max.uv.y }) {
            return None;
        }
        corners[i / 3][usize::from(r) + 2 * usize::from(b)] += 1;
    }
    // Each triangle covers three distinct corners and together they cover all four.
    let ok = min.pos.x < max.pos.x
        && min.pos.y < max.pos.y
        && corners.iter().all(|c| c.iter().filter(|&&n| n == 1).count() == 3)
        && {
            let missing = |c: &[u8; 4]| c.iter().position(|&n| n == 0).unwrap_or(0);
            missing(&corners[0]) + missing(&corners[1]) == 3
        };
    ok.then_some((min, max))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::epaint::{ColorImage, ImageDelta};
    use egui::{TextureOptions, pos2};

    fn renderer() -> Renderer {
        let mut d = TexturesDelta::default();
        let img = ColorImage::filled([4, 4], Color32::WHITE);
        d.set.entry(TextureId::default()).or_default().push(ImageDelta::full(img, TextureOptions::LINEAR));
        let mut r = Renderer::default();
        r.set_textures(&d);
        d.clear();
        r
    }

    fn vert(x: f32, y: f32, color: Color32) -> Vertex {
        Vertex { pos: pos2(x, y), uv: pos2(0.5, 0.5), color }
    }

    fn mesh(vertices: Vec<Vertex>, indices: Vec<u32>) -> ClippedPrimitive {
        ClippedPrimitive {
            clip_rect: Rect::EVERYTHING,
            primitive: Primitive::Mesh(Mesh { indices, vertices, texture_id: TextureId::default() }),
        }
    }

    #[test]
    fn quad_covers_exact_pixels() {
        let c = Color32::from_rgb(10, 20, 30);
        let v = vec![vert(2.0, 1.0, c), vert(5.0, 1.0, c), vert(2.0, 3.0, c), vert(5.0, 3.0, c)];
        let mut r = renderer();
        let fb = r.paint([8, 4], 1.0, Color32::BLACK, &[mesh(v, vec![0, 1, 2, 2, 1, 3])]);
        assert_eq!(fb.iter().filter(|&&p| p == 0x0A141E).count(), 6);
        assert_eq!(fb[8 + 2], 0x0A141E);
        assert_eq!(fb[8 + 5], 0);
    }

    #[test]
    fn neighbouring_triangles_neither_overlap_nor_gap() {
        // Half-transparent: a double hit or a gap changes the pixel value.
        let c = Color32::from_rgba_premultiplied(100, 0, 0, 128);
        let v = vec![vert(1.3, 0.7, c), vert(38.2, 3.1, c), vert(3.9, 30.4, c), vert(35.5, 36.8, c)];
        let mut r = renderer();
        let whole = r.paint([40, 40], 1.0, Color32::BLACK, &[mesh(v, vec![0, 1, 2, 2, 1, 3])]).to_vec();
        assert!(whole.iter().all(|&p| p == 0 || p == 0x64_0000), "seam or overlap");
        for y in 8..28 {
            let row = &whole[y * 40 + 8..y * 40 + 34];
            assert!(row.iter().all(|&p| p != 0), "gap in row {y}");
        }
    }

    #[test]
    fn blending() {
        assert_eq!(blend(0xFFFFFF, 0, 0), 0xFFFFFF);
        assert_eq!(blend(0xFFFFFF, 0x112233, 255), 0x112233);
        assert_eq!(blend(0x000000, 0x400000, 128), 0x400000);
        assert_eq!(blend(0xFFFFFF, 0xFFFFFF, 0), 0xFFFFFF, "additive must saturate");
        let half = blend(0xFFFFFF, 0, 128);
        assert!((half & 0xFF).abs_diff(127) <= 1);
    }

    #[test]
    fn parallel_and_serial_agree() {
        let c = Color32::from_rgba_premultiplied(40, 90, 10, 200);
        let v = vec![vert(10.0, 10.0, c), vert(1900.0, 300.0, Color32::RED), vert(400.0, 1000.0, c)];
        let p = [mesh(v, vec![0, 1, 2])];
        let mut r = renderer();
        let par = r.paint([1920, 1080], 1.0, Color32::BLACK, &p).to_vec();
        let mut fb = vec![0; 1920 * 1080];
        Band { y0: 0, w: 1920, fb: &mut fb, textures: &r.textures, ppp: 1.0 }.paint(Color32::BLACK, &p);
        assert!(par == fb);
    }

    #[test]
    fn clip_and_offscreen_are_safe() {
        let c = Color32::RED;
        let v = vec![vert(-50.0, -50.0, c), vert(500.0, -20.0, c), vert(20.0, 700.0, c)];
        let mut p = mesh(v, vec![0, 1, 2]);
        p.clip_rect = Rect::from_min_max(pos2(3.0, 3.0), pos2(5.0, 5.0));
        let mut r = renderer();
        let fb = r.paint([16, 16], 1.0, Color32::BLACK, &[p]);
        assert_eq!(fb.iter().filter(|&&p| p != 0).count(), 4);
        assert!(r.paint([0, 0], 1.0, Color32::BLACK, &[]).is_empty());
    }
}
