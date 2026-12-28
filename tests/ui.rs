//! Drives the complete interface with live data of the machine the tests run on.
use egui::{Event, Modifiers, PointerButton, pos2};
use rtm::config::{Config, LangChoice, Page, Paths, Theme};
use rtm::ui::headless::Headless;
use std::sync::{RwLock, RwLockReadGuard};
use std::time::Duration;

fn paths(name: &str) -> Paths {
    let dir = std::env::temp_dir().join(format!("rtm-ui-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    Paths { dir, portable: false }
}

fn open(name: &str, cfg: Config, page: Page, size: [usize; 2], scale: f32) -> Headless {
    let mut h = Headless::new(cfg, paths(name), page, size, scale);
    assert!(h.wait_samples(3, Duration::from_secs(20)), "no data");
    h.settle();
    h
}

/// Saves the frame when `RTM_CAPTURE` names a folder.
fn capture(h: &Headless, name: &str) {
    if let Some(d) = std::env::var_os("RTM_CAPTURE") {
        h.save_bmp(&std::path::Path::new(&d).join(format!("{name}.bmp"))).unwrap();
    }
}

/// The language is global, so tests that do not use English must run alone.
static LANGUAGE: RwLock<()> = RwLock::new(());

fn shares_language() -> RwLockReadGuard<'static, ()> {
    LANGUAGE.read().unwrap_or_else(|e| e.into_inner())
}

fn wait_for(h: &mut Headless, ok: impl Fn(&Headless) -> bool) -> bool {
    for _ in 0..400 {
        if ok(h) {
            h.settle();
            return true;
        }
        std::thread::sleep(Duration::from_millis(25));
        h.frame(Vec::new());
    }
    false
}

#[test]
fn every_page_renders_in_both_languages_and_themes() {
    let _alone = LANGUAGE.write().unwrap_or_else(|e| e.into_inner());
    for (lang, theme, scale, size) in [
        (LangChoice::En, Theme::Dark, 1.0, [1120, 760]),
        (LangChoice::De, Theme::Light, 1.5, [1500, 1100]),
        (LangChoice::En, Theme::Light, 1.0, [480, 400]),
    ] {
        let cfg = Config { language: lang, theme, ..Default::default() };
        let mut h = open("pages", cfg, Page::Processes, size, scale);
        for &page in Page::ALL {
            h.app.go(page);
            let loaded = wait_for(&mut h, |h| match h.app.page {
                Page::Services => !h.app.services.is_empty(),
                Page::Users => !h.app.sessions.is_empty(),
                Page::Startup => h.app.startup.is_some(),
                _ => true,
            });
            assert!(loaded, "{page:?} did not load");
            let (px, _) = h.pixels();
            let first = px[0];
            assert!(px.iter().filter(|p| **p != first).count() > 500, "{page:?} is empty");
            capture(&h, &format!("{page:?}-{lang:?}-{}", size[0]));
        }
        let dir = h.app.paths.dir.clone();
        drop(h);
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// A column border stays under the pointer, in both directions, and the table keeps its width.
#[test]
fn column_borders_follow_the_pointer() {
    let _guard = shares_language();
    let cfg = Config { language: LangChoice::En, ..Default::default() };
    let mut h = open("columns", cfg, Page::Details, [1120, 760], 1.0);
    h.app.toggle_pause();
    h.settle();
    let y = 107.0;
    h.click(pos2(250.0, y), PointerButton::Secondary, Modifiers::NONE);
    assert!(h.click_text("Fit all columns to contents"), "no menu entry");
    h.settle();
    let order = ["name", "pid", "status", "user", "cpu", "memory", "arch", "description"];
    // Right end of every column; the table starts next to the sidebar.
    let borders = |h: &Headless| -> Vec<f32> {
        let widths = &h.app.cfg.tables["details"].widths;
        assert_eq!(widths.len(), order.len(), "{widths:?}");
        order
            .iter()
            .scan(216.0, |x, id| {
                *x += widths[*id];
                Some(*x)
            })
            .collect()
    };
    for (column, dx) in [(0, 60.0), (3, 45.0), (3, -20.0), (0, -90.0), (5, 25.0)] {
        let before = borders(&h);
        let x = before[column];
        let button = |pressed, x| Event::PointerButton {
            pos: pos2(x, y),
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        h.frame(vec![Event::PointerMoved(pos2(x, y))]);
        h.frame(vec![button(true, x)]);
        for i in 1..=10 {
            h.frame(vec![Event::PointerMoved(pos2(x + dx * i as f32 / 10.0, y))]);
        }
        h.frame(vec![button(false, x + dx)]);
        h.settle();
        let after = borders(&h);
        assert!((after[column] - x - dx).abs() < 1.5, "column {column} by {dx}: {before:?} -> {after:?}");
        assert!((after[7] - before[7]).abs() < 1.0, "{before:?} -> {after:?}");
    }
}

/// Transitions end by themselves and lead to the same picture as without them.
#[test]
fn animations_finish_and_stop() {
    let _guard = shares_language();
    let cfg = Config { language: LangChoice::En, ..Default::default() };
    let mut h = open("animations", cfg, Page::Settings, [1000, 700], 1.0);
    h.app.toggle_pause();
    h.settle();
    let still = h.pixels().0.to_vec();
    h.app.animate = true;
    h.app.go(Page::Services);
    h.settle();
    h.app.go(Page::Settings);
    h.frame(Vec::new());
    assert!(h.pixels().0 != still, "nothing moves");
    std::thread::sleep(Duration::from_millis(400));
    h.settle();
    std::thread::sleep(Duration::from_millis(400));
    h.settle();
    assert!(!h.ctx.has_requested_repaint(), "keeps drawing");
    let different = h.pixels().0.iter().zip(&still).filter(|(a, b)| a != b).count();
    assert_eq!(different, 0);
}

/// A harmless child process that only this test looks at.
struct Child(std::process::Child);
impl Child {
    fn new() -> Self {
        use std::os::windows::process::CommandExt;
        let mut c = std::process::Command::new("ping");
        c.args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).creation_flags(0x0800_0000);
        Self(c.spawn().unwrap())
    }
}
impl Drop for Child {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn select_inspect_and_end_a_process() {
    let _guard = shares_language();
    let mut child = Child::new();
    let pid = child.0.id();
    let mut h = open("end", Config { language: LangChoice::En, ..Default::default() }, Page::Details, [1200, 700], 1.0);
    h.app.search = pid.to_string();
    let id = pid.to_string();
    assert!(wait_for(&mut h, |h| h.find("PING.EXE").is_some()), "child is not listed");
    let row = h.find_last(&id).unwrap();
    // Context menu, then Escape.
    h.click(row, egui::PointerButton::Secondary, egui::Modifiers::NONE);
    capture(&h, "context-menu");
    for item in ["End process tree", "Set priority", "Set affinity …", "Open file location", "Go to services"] {
        let expected = item != "Go to services";
        assert_eq!(h.contains(item), expected, "{item}");
    }
    capture(&h, "context-menu");
    let key = |key| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame(vec![key(egui::Key::Escape)]);
    h.settle();
    // Details window by double-click.
    h.click(row, egui::PointerButton::Primary, egui::Modifiers::NONE);
    h.click(row, egui::PointerButton::Primary, egui::Modifiers::NONE);
    assert!(wait_for(&mut h, |h| h.contains("Peak working set")), "inspector did not open");
    capture(&h, "inspector");
    assert!(h.click_text("Close"));
    assert!(!h.contains("Peak working set"));
    // End it through the toolbar and check that it really ended.
    assert!(child.0.try_wait().unwrap().is_none());
    assert!(h.click_text("End task"));
    assert!(wait_for(&mut h, |h| h.app.snap.by_pid(pid).is_none()), "child is still running");
    assert!(child.0.try_wait().unwrap().is_some());
}

#[test]
fn critical_processes_cannot_be_ended() {
    let _guard = shares_language();
    let mut h =
        open("critical", Config { language: LangChoice::En, ..Default::default() }, Page::Details, [1200, 700], 1.0);
    let csrss = h.app.snap.procs.iter().find(|p| &*p.name == "csrss.exe").map(|p| p.key).unwrap();
    h.app.acts.push(rtm::app::Act::End(vec![csrss]));
    h.settle();
    assert!(h.contains("Windows cannot run without csrss.exe"));
    assert!(h.app.snap.find(csrss).is_some());
}

#[test]
fn performance_devices_and_compact_view() {
    let _guard = shares_language();
    use rtm::ui::pages::performance::Device;
    let cfg = Config { language: LangChoice::En, theme: Theme::Dark, ..Default::default() };
    let mut h = open("perf", cfg, Page::Performance, [1200, 820], 1.0);
    h.wait_samples(12, Duration::from_secs(25));
    let s = h.app.snap.clone();
    let mut all = vec![Device::Cpu, Device::Memory];
    all.extend(s.disks.iter().map(|d| Device::Disk(d.info.index)));
    all.extend(s.nets.iter().map(|n| Device::Net(n.info.luid)));
    all.extend(s.gpus.iter().map(|g| Device::Gpu(g.info.luid)));
    for (i, d) in all.into_iter().enumerate() {
        h.app.performance.device = d;
        h.app.update_demand();
        let seq = h.app.snap.seq;
        h.wait_samples(seq + 2, Duration::from_secs(5));
        h.settle();
        capture(&h, &format!("perf-{i}"));
    }
    h.app.performance.device = Device::Cpu;
    h.app.cfg.per_core_graphs = true;
    h.settle();
    capture(&h, "perf-cores");
    h.app.performance.compact = true;
    h.settle();
    assert!(!h.contains("Startup apps"), "navigation must be hidden");
    let esc = egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame(vec![esc]);
    h.settle();
    assert!(h.contains("Startup apps"));
}

#[test]
fn search_sort_tree_and_dialogs() {
    let _guard = shares_language();
    let mut h =
        open("search", Config { language: LangChoice::En, ..Default::default() }, Page::Processes, [1200, 800], 1.0);
    capture(&h, "search-start");
    // Sort by memory: the first click sorts descending.
    let header = h.texts.iter().filter(|t| t.0 == "Memory").map(|t| t.1.center()).next().unwrap();
    h.click(header, egui::PointerButton::Primary, egui::Modifiers::NONE);
    assert_eq!(h.app.cfg.tables["processes"].sort, Some(("memory".into(), true)));
    capture(&h, "sorted");
    h.app.processes.tree = true;
    h.app.search = "explorer".into();
    h.settle();
    assert!(h.contains("Windows Explorer") || h.contains("explorer.exe"));
    h.app.search = "zzzz-nothing".into();
    h.settle();
    h.app.search.clear();
    h.settle();
    capture(&h, "tree");
    assert!(h.click_text("Run new task"));
    assert!(h.contains("Run with administrator rights"));
    capture(&h, "run");
    assert!(h.click_text("Cancel"));
    assert!(!h.contains("Run with administrator rights"));
    // The affinity dialog reads the real mask of this process.
    let me = h.app.snap.by_pid(std::process::id()).unwrap().key;
    h.app.acts.push(rtm::app::Act::AskAffinity(me));
    h.settle();
    assert!(h.contains("Processor affinity") && h.contains("CPU 0"));
    capture(&h, "affinity");
    assert!(h.click_text("Cancel"));
}

/// Dragging, scrolling and typing with arbitrary positions must never panic.
#[test]
fn random_input_does_not_panic() {
    let _alone = LANGUAGE.write().unwrap_or_else(|e| e.into_inner());
    let mut h = open(
        "fuzz",
        Config { language: LangChoice::De, confirm: true, ..Default::default() },
        Page::Processes,
        [900, 600],
        1.0,
    );
    let mut seed = 0x2545_F491u32;
    let mut next = |n: u32| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed % n
    };
    for i in 0..600 {
        // Actions are dropped: this test must not touch the machine.
        h.app.acts.clear();
        if i % 75 == 0 {
            h.app.go(Page::ALL[(i / 75) % Page::ALL.len()]);
        }
        let pos = egui::pos2(next(900) as f32, next(600) as f32);
        let e = match next(4) {
            0 => egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: egui::vec2(next(5) as f32 - 2.0, next(21) as f32 - 10.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: egui::Modifiers::NONE,
            },
            1 => egui::Event::Key {
                key: [egui::Key::ArrowDown, egui::Key::PageDown, egui::Key::End, egui::Key::Home, egui::Key::ArrowLeft]
                    [next(5) as usize],
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers { shift: next(2) == 0, ..Default::default() },
            },
            _ => egui::Event::PointerMoved(pos),
        };
        h.frame(vec![e]);
    }
}

/// Prints how the memory develops over many samples; run with `--ignored --nocapture`.
#[test]
#[ignore = "takes more than a minute"]
fn memory_over_many_samples() {
    let _guard = shares_language();
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    let page = if std::env::var_os("RTM_PAGE").is_some() { Page::Processes } else { Page::Performance };
    let cfg = Config { interval_ms: Some(100), record_history: true, ..Default::default() };
    let mut h = open("memory", cfg, page, [1120, 760], 1.0);
    let start = std::time::Instant::now();
    for step in 0..9 {
        while start.elapsed().as_secs() < step * 9 {
            h.frame(Vec::new());
            std::thread::sleep(Duration::from_millis(90));
        }
        let mut m = PROCESS_MEMORY_COUNTERS::default();
        unsafe { K32GetProcessMemoryInfo(-1isize as _, &mut m, size_of::<PROCESS_MEMORY_COUNTERS>() as u32) };
        println!("sample {:4}  commit {:6} KB", h.app.snap.seq, m.PagefileUsage >> 10);
    }
}
