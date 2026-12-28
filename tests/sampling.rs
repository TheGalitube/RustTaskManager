//! Compares collected values with independent sources and stresses the collectors.
use rtm::collectors::worker::{Demand, Sampler};
use rtm::core::model::Snapshot;
use rtm::platform::windows::process;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const NO_WINDOW: u32 = 0x0800_0000;

fn child(seconds: u32) -> Child {
    let mut c = Command::new("ping");
    c.args(["-n", &(seconds + 1).to_string(), "127.0.0.1"]).stdout(Stdio::null()).creation_flags(NO_WINDOW);
    c.spawn().unwrap()
}

fn sleep(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

/// The CPU share of this process must match what the kernel charged it for the same period.
#[test]
fn process_cpu_matches_kernel_accounting() {
    let mut s = Sampler::new(|| {});
    let d = Demand::default();
    s.sample(&d);
    let end = Instant::now() + Duration::from_millis(2500);
    let burn: Vec<_> = (0..2)
        .map(|_| {
            std::thread::spawn(move || {
                let mut x = 1u64;
                while Instant::now() < end {
                    x = std::hint::black_box(x.wrapping_mul(31));
                }
            })
        })
        .collect();
    sleep(300);
    let (t0, c0) = (Instant::now(), process::own_cpu_time());
    s.sample(&d);
    sleep(1500);
    let snap = s.sample(&d);
    let (wall, cpu) = (t0.elapsed().as_secs_f64(), (process::own_cpu_time() - c0) as f64 / 1e7);
    let cores = std::thread::available_parallelism().unwrap().get() as f64;
    let expected = cpu / wall / cores * 100.0;
    let got = f64::from(snap.by_pid(std::process::id()).unwrap().cpu);
    assert!((got - expected).abs() < expected * 0.15 + 0.3, "got {got} expected {expected}");
    burn.into_iter().for_each(|t| t.join().unwrap());
}

#[test]
fn memory_matches_windows() {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let block = vec![7u8; 80 << 20];
    std::hint::black_box(&block);
    let mut s = Sampler::new(|| {});
    let snap = s.sample(&Demand::default());
    let me = snap.by_pid(std::process::id()).unwrap();
    assert!(me.ws >= 80 << 20 && me.ws_private >= 80 << 20 && me.ws_private <= me.ws);
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe { GlobalMemoryStatusEx(&mut m) };
    let st = &snap.memory.status;
    assert_eq!(st.total, m.ullTotalPhys);
    assert!(st.available.abs_diff(m.ullAvailPhys) < 512 << 20);
}

fn cpu_is_sane(s: &Snapshot) {
    assert!((0.0..=100.0).contains(&s.cpu.total));
    for p in s.procs.iter() {
        assert!((0.0..=100.0).contains(&p.cpu), "{} {}", p.name, p.cpu);
    }
}

/// Processes that start and end between and during samples.
#[test]
fn rapid_process_churn() {
    let mut s = Sampler::new(|| {});
    let d = Demand::default();
    s.sample(&d);
    let mut alive: Vec<Child> = Vec::new();
    for round in 0..12 {
        alive.extend((0..5).map(|_| child(30)));
        let snap = s.sample(&d);
        cpu_is_sane(&snap);
        for c in &alive {
            assert!(snap.by_pid(c.id()).is_some(), "round {round}: new process is missing");
        }
        let gone: Vec<Child> = alive.drain(..alive.len() / 2).collect();
        let keys: Vec<_> = gone.iter().map(|c| snap.by_pid(c.id()).unwrap().key).collect();
        for mut c in gone {
            c.kill().unwrap();
            c.wait().unwrap();
        }
        // Windows reports a process as ended slightly before its last thread is gone, so it may
        // still be listed for a moment. Compared by identity, as a PID may be reused at once.
        let ended = Instant::now();
        loop {
            let snap = s.sample(&d);
            cpu_is_sane(&snap);
            let left = keys.iter().filter(|k| snap.by_pid(k.pid).is_some_and(|p| p.key == **k)).count();
            if left == 0 {
                break;
            }
            println!("round {round}: {left} still listed after {:?}", ended.elapsed());
            assert!(ended.elapsed() < Duration::from_secs(1), "round {round}: ended processes stay listed");
            sleep(10);
        }
    }
    for mut c in alive {
        let _ = c.kill();
        let _ = c.wait();
    }
}

/// Actions on a stale key must fail instead of hitting whoever has the PID now.
#[test]
fn stale_identity_is_rejected() {
    let mut c = child(30);
    let mut s = Sampler::new(|| {});
    let snap = s.sample(&Demand::default());
    let key = snap.by_pid(c.id()).unwrap().key;
    let mut stale = key;
    stale.create_time -= 1;
    assert!(process::terminate(stale).is_err());
    assert!(c.try_wait().unwrap().is_none(), "a stale key ended the process");
    process::terminate(key).unwrap();
    c.wait().unwrap();
    assert!(process::terminate(key).is_err());
}

/// Hundreds of samples must not leak handles or grow the memory.
#[test]
fn sampling_does_not_leak() {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    let commit = || unsafe {
        let mut m = PROCESS_MEMORY_COUNTERS::default();
        K32GetProcessMemoryInfo(-1isize as _, &mut m, size_of::<PROCESS_MEMORY_COUNTERS>() as u32);
        m.PagefileUsage
    };
    let mut s = Sampler::new(|| {});
    let d = Demand { sensors: true, gpu_details: true, ..Demand::default() };
    let warm = Instant::now();
    while warm.elapsed() < Duration::from_secs(4) {
        s.sample(&d);
        sleep(50);
    }
    let (h0, m0) = (process::own_handle_count(), commit());
    for _ in 0..150 {
        s.sample(&d);
    }
    let (h1, m1) = (process::own_handle_count(), commit());
    println!("handles {h0} -> {h1}, commit {} -> {} KB", m0 >> 10, m1 >> 10);
    // Other tests run in the same process, hence the tolerance.
    assert!(h1 < h0 + 60, "handles {h0} -> {h1}");
    assert!(m1 < m0 + (24 << 20), "commit {m0} -> {m1}");
}

/// Total CPU against `GetSystemTimes` over the same interval, and against the sum of processes.
#[test]
fn total_cpu_matches_system_times() {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::GetSystemTimes;
    let times = || unsafe {
        let mut t = [FILETIME::default(); 3];
        let [i, k, u] = &mut t;
        assert_ne!(GetSystemTimes(i, k, u), 0);
        t.map(|f| (u64::from(f.dwHighDateTime) << 32 | u64::from(f.dwLowDateTime)) as f64)
    };
    let mut s = Sampler::new(|| {});
    let d = Demand::default();
    s.sample(&d);
    for _ in 0..3 {
        s.sample(&d);
        let a = times();
        sleep(2000);
        let b = times();
        let snap = s.sample(&d);
        let (idle, all) = (b[0] - a[0], b[1] - a[1] + b[2] - a[2]);
        let expected = (1.0 - idle / all) * 100.0;
        let sum: f32 = snap.procs.iter().filter(|p| p.key.pid != 0).map(|p| p.cpu).sum();
        println!("total {:.2} expected {expected:.2} sum of processes {sum:.2}", snap.cpu.total);
        assert!((f64::from(snap.cpu.total) - expected).abs() < 4.0);
    }
}

/// Each setting is read back from Windows after it was changed on a child process.
#[test]
fn process_controls_take_effect() {
    use process::Priority;
    let mut c = child(30);
    let mut s = Sampler::new(|| {});
    let key = s.sample(&Demand::default()).by_pid(c.id()).unwrap().key;
    let class = |s: &mut Sampler| s.sample(&Demand::default()).by_pid(key.pid).unwrap().base_priority;
    process::set_priority(key, Priority::BelowNormal).unwrap();
    assert_eq!(class(&mut s), 6);
    process::set_priority(key, Priority::High).unwrap();
    assert_eq!(class(&mut s), 13);
    process::set_priority(key, Priority::Normal).unwrap();
    assert_eq!(class(&mut s), 8);
    let (before, system) = process::affinity(key).unwrap();
    assert_eq!(before, system);
    process::set_affinity(key, 1).unwrap();
    assert_eq!(process::affinity(key).unwrap(), (1, system));
    assert_eq!(process::efficiency(key.pid), Some(false));
    process::set_efficiency(key, true).unwrap();
    assert_eq!(process::efficiency(key.pid), Some(true));
    process::set_efficiency(key, false).unwrap();
    assert_eq!(process::efficiency(key.pid), Some(false));
    c.kill().unwrap();
    c.wait().unwrap();
}

/// With administrator rights Windows reports physical disk traffic per process.
#[test]
fn disk_traffic_per_process() {
    use std::io::Write;
    let mut s = Sampler::new(|| {});
    let d = Demand::default();
    if !s.sample(&d).has_disk {
        println!("skipped: Windows does not report it here (no administrator rights, or Windows Server)");
        return;
    }
    let path = std::env::temp_dir().join(format!("rtm-disk-{}", std::process::id()));
    let mut f = std::fs::File::create(&path).unwrap();
    s.sample(&d);
    sleep(300);
    f.write_all(&vec![0xA5u8; 32 << 20]).unwrap();
    f.sync_all().unwrap();
    let snap = s.sample(&d);
    drop(f);
    let _ = std::fs::remove_file(path);
    let written = snap.by_pid(std::process::id()).unwrap().disk_rate.unwrap() * snap.interval;
    println!("reported {:.1} MB of 32 MB", written / f64::from(1 << 20));
    assert!(written > f64::from(24 << 20) && written < f64::from(200 << 20));
}
