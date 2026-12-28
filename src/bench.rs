//! `--bench` and `--export`: collecting data without a window.
use crate::collectors::worker::{Demand, Sampler};
use crate::config::{Config, Page, Paths};
use crate::core::{export, group};
use crate::platform::windows::process;
use crate::ui::headless::Headless;
use std::time::{Duration, Instant};

fn line(name: &str, mut v: Vec<f64>) {
    v.sort_by(f64::total_cmp);
    let at = |q: f64| v[((v.len() - 1) as f64 * q) as usize];
    let mean = v.iter().sum::<f64>() / v.len() as f64;
    println!("{name:<28} mean {mean:8.3} ms   median {:8.3} ms   p95 {:8.3} ms   n {}", at(0.5), at(0.95), v.len());
}

pub fn run(seconds: u64) {
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;
    let t = Instant::now();
    let mut s = Sampler::new(|| {});
    println!("{:<28} {:8.3} ms", "set up", ms(t));
    let d = Demand::default();
    let t = Instant::now();
    let first = s.sample(&d);
    println!("{:<28} {:8.3} ms", "first sample", ms(t));
    for (name, t) in s.timings {
        println!("  {name:<26} {:8.3} ms", t.as_secs_f64() * 1000.0);
    }
    println!("{:<28} {:8}", "processes", first.procs.len());
    let cpu0 = process::own_cpu_time();
    let begin = Instant::now();
    let mut parts = vec![Vec::new(); s.timings.len()];
    let (mut full, mut grouping, mut handles) = (Vec::new(), Vec::new(), Vec::new());
    while begin.elapsed() < Duration::from_secs(seconds.max(2)) {
        std::thread::sleep(Duration::from_millis(500));
        let t = Instant::now();
        let snap = s.sample(&d);
        full.push(ms(t));
        parts.iter_mut().zip(&s.timings).for_each(|(p, t)| p.push(t.1.as_secs_f64() * 1000.0));
        let t = Instant::now();
        std::hint::black_box(group::group(&snap.procs));
        grouping.push(ms(t));
        handles.push(process::own_handle_count());
    }
    let cpu = (process::own_cpu_time() - cpu0) as f64 / 1e4;
    let n = full.len() as f64;
    line("full sample", full);
    for (p, t) in parts.into_iter().zip(&s.timings) {
        line(&format!("  {}", t.0), p);
    }
    line("grouping", grouping);
    println!("{:<28} {:8.3} ms", "CPU time per sample", cpu / n);
    println!("{:<28} {:?} -> {:?}", "handles", handles.first(), handles.last());
}

/// Average over five seconds, after the counters and file details have been read.
pub fn export(file: &std::path::Path) -> std::io::Result<()> {
    let mut s = Sampler::new(|| {});
    let d = Demand { sensors: true, gpu_details: true, ..Demand::default() };
    for _ in 0..4 {
        s.sample(&d);
        std::thread::sleep(Duration::from_millis(500));
    }
    s.sample(&d);
    std::thread::sleep(Duration::from_secs(5));
    let snap = s.sample(&d);
    let csv = file.extension().is_some_and(|e| e.eq_ignore_ascii_case("csv"));
    std::fs::write(file, if csv { export::csv(&snap) } else { export::json(&snap) })
}

/// Time to lay out and draw a complete frame with a given number of processes, while scrolling.
/// The rows are copies of the real processes of this computer under new PIDs.
pub fn frames() {
    let dir = std::env::temp_dir().join(format!("rtm-bench-{}", std::process::id()));
    let paths = Paths { dir: dir.clone(), portable: false };
    let cfg = Config { record_history: false, ..Default::default() };
    let mut h = Headless::new(cfg, paths, Page::Processes, [1120, 760], 1.0);
    h.wait_samples(5, Duration::from_secs(20));
    h.settle();
    h.app.toggle_pause();
    std::thread::sleep(Duration::from_millis(300));
    h.settle();
    let real = h.app.snap.clone();
    for (page, name) in [(Page::Processes, "Processes"), (Page::Details, "Details")] {
        h.app.go(page);
        for n in [100, 500, 1000, 2000] {
            let mut procs = Vec::with_capacity(n);
            for i in 0..n {
                let mut p = real.procs[i % real.procs.len()].clone();
                p.key.pid = 4 + i as u32 * 4;
                procs.push(p);
            }
            let procs = std::sync::Arc::new(procs);
            let mut snap = (*real).clone();
            snap.procs = procs.clone();
            h.app.snap = std::sync::Arc::new(snap);
            h.app.procs = procs;
            h.settle();
            let mut parts = vec![Vec::new(); 4];
            for i in 0..150 {
                let delta = egui::vec2(0.0, if i % 60 < 30 { -3.0 } else { 3.0 });
                h.frame(vec![
                    egui::Event::PointerMoved(egui::pos2(600.0, 400.0)),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Line,
                        delta,
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Wheel,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
                let t = h.timing.map(|t| t.as_secs_f64() * 1000.0);
                parts[0].push(t.iter().sum());
                (0..3).for_each(|k| parts[k + 1].push(t[k]));
            }
            let mut fresh = Vec::new();
            for _ in 0..40 {
                h.app.procs = std::sync::Arc::new((*h.app.procs).clone());
                h.frame(Vec::new());
                fresh.push(h.timing.iter().map(|t| t.as_secs_f64() * 1000.0).sum());
            }
            line(&format!("{name} {n} new data"), fresh);
            for (label, v) in ["frame", "  layout", "  tessellate", "  rasterize"].iter().zip(parts) {
                line(&format!("{name} {n} {label}"), v);
            }
        }
    }
    drop(h);
    let _ = std::fs::remove_dir_all(dir);
}
