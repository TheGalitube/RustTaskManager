//! `--bench`: cost of collecting and preparing data, without a window.
use crate::collectors::worker::{Demand, Sampler};
use crate::core::group;
use crate::platform::windows::process;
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
