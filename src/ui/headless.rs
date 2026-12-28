//! Runs the real interface without a window, for tests and for measuring frame times.
use crate::app::App;
use crate::config::{Config, Page, Paths};
use crate::ui::{render::Renderer, theme};
use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, vec2};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct Headless {
    pub app: App,
    pub ctx: egui::Context,
    renderer: Renderer,
    size: [usize; 2],
    scale: f32,
    start: Instant,
    pub texts: Vec<(String, Rect)>,
    frame: Vec<u32>,
    /// Time of the last frame spent in layout, tessellation and rasterization.
    pub timing: [Duration; 3],
}

impl Headless {
    pub fn new(cfg: Config, paths: Paths, page: Page, size: [usize; 2], scale: f32) -> Self {
        let mut app = App::new(cfg, paths, Some(page), Arc::new(|| {}));
        app.animate = false;
        let ctx = egui::Context::default();
        ctx.set_fonts(theme::fonts());
        theme::apply(&ctx, &app.pal);
        Self {
            app,
            ctx,
            renderer: Renderer::default(),
            size,
            scale,
            start: Instant::now(),
            texts: Vec::new(),
            frame: Vec::new(),
            timing: Default::default(),
        }
    }

    /// Waits until `n` samples have arrived.
    pub fn wait_samples(&mut self, n: u64, timeout: Duration) -> bool {
        let end = Instant::now() + timeout;
        while Instant::now() < end {
            self.app.poll();
            if self.app.snap.seq >= n {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    pub fn frame(&mut self, events: Vec<Event>) {
        self.app.poll();
        let [w, h] = self.size;
        let mut raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(w as f32, h as f32) / self.scale)),
            time: Some(self.start.elapsed().as_secs_f64()),
            focused: true,
            events,
            ..Default::default()
        };
        if let Some(v) = raw.viewports.get_mut(&egui::ViewportId::ROOT) {
            v.native_pixels_per_point = Some(self.scale);
        }
        let app = &mut self.app;
        let t = Instant::now();
        let mut out = self.ctx.run_ui(raw, |ui| app.ui(ui));
        self.timing[0] = t.elapsed();
        self.texts.clear();
        for s in &out.shapes {
            collect(&s.shape, s.clip_rect, &mut self.texts);
        }
        self.renderer.set_textures(&out.textures_delta);
        let t = Instant::now();
        let prims = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        self.timing[1] = t.elapsed();
        let t = Instant::now();
        let px = self.renderer.paint(self.size, out.pixels_per_point, self.app.pal.window, &prims);
        self.timing[2] = t.elapsed();
        self.frame.clear();
        self.frame.extend_from_slice(px);
        self.renderer.free_textures(&out.textures_delta);
        out.textures_delta.clear();
    }

    /// Several frames, so that layout and hover states settle.
    pub fn settle(&mut self) {
        for _ in 0..3 {
            self.frame(Vec::new());
        }
    }

    pub fn click(&mut self, pos: Pos2, button: PointerButton, modifiers: Modifiers) {
        self.frame(vec![Event::PointerMoved(pos)]);
        let b = |pressed| Event::PointerButton { pos, button, pressed, modifiers };
        self.frame(vec![b(true)]);
        self.frame(vec![b(false)]);
        self.settle();
    }

    /// Centre of the first text that equals `s`.
    pub fn find(&self, s: &str) -> Option<Pos2> {
        self.texts.iter().find(|(t, _)| t == s).map(|(_, r)| r.center())
    }

    /// The search field may show the same text, so lists are better searched from the end.
    pub fn find_last(&self, s: &str) -> Option<Pos2> {
        self.texts.iter().rev().find(|(t, _)| t == s).map(|(_, r)| r.center())
    }

    pub fn contains(&self, s: &str) -> bool {
        self.texts.iter().any(|(t, _)| t.contains(s))
    }

    pub fn click_text(&mut self, s: &str) -> bool {
        let Some(p) = self.find(s) else { return false };
        self.click(p, PointerButton::Primary, Modifiers::NONE);
        true
    }

    /// 0x00RRGGBB pixels of the last frame.
    pub fn pixels(&self) -> (&[u32], [usize; 2]) {
        (&self.frame, self.size)
    }

    pub fn save_bmp(&self, path: &std::path::Path) -> std::io::Result<()> {
        let [w, h] = self.size;
        let mut b = Vec::with_capacity(54 + w * h * 4);
        b.extend(b"BM");
        for v in [54 + (w * h * 4) as u32, 0, 54, 40, w as u32, (-(h as i32)) as u32, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
            b.extend(v.to_le_bytes());
        }
        self.frame.iter().for_each(|p| b.extend(p.to_le_bytes()));
        std::fs::write(path, b)
    }
}

fn collect(s: &egui::Shape, clip: Rect, out: &mut Vec<(String, Rect)>) {
    match s {
        egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, clip, out)),
        egui::Shape::Text(t) => {
            let r = t.visual_bounding_rect().intersect(clip);
            if r.is_positive() {
                out.push((t.galley.text().to_owned(), r));
            }
        }
        _ => {}
    }
}
