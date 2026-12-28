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

/// Presses at `from`, moves in small steps and releases.
fn drag(h: &mut Headless, from: egui::Pos2, dx: f32) {
    let button = |pressed, pos| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.frame(vec![Event::PointerMoved(from)]);
    h.frame(vec![button(true, from)]);
    for i in 1..=10 {
        h.frame(vec![Event::PointerMoved(from + egui::vec2(dx * i as f32 / 10.0, 0.0))]);
    }
    capture(h, "dragging");
    h.frame(vec![button(false, from + egui::vec2(dx, 0.0))]);
    h.settle();
}

/// Only the dragged column changes, whether the table fits into the window or not.
#[test]
fn column_borders_follow_the_pointer() {
    let _guard = shares_language();
    // The second size is too narrow for all columns.
    for size in [[1120, 760], [849, 730], [600, 500]] {
        let cfg = Config { language: LangChoice::En, ..Default::default() };
        let mut h = open("columns", cfg, Page::Details, size, 1.0);
        h.app.toggle_pause();
        h.settle();
        let name = h.texts.iter().find(|t| t.0 == "Name").unwrap().1;
        let (left, y) = (name.min.x - 8.0, name.center().y);
        h.click(pos2(left + 40.0, y), PointerButton::Secondary, Modifiers::NONE);
        assert!(h.click_text("Fit all columns to contents"), "no menu entry");
        h.settle();
        let order = ["name", "pid", "status", "user", "cpu", "memory", "arch", "description"];
        let widths = |h: &Headless| order.map(|id| h.app.cfg.tables["details"].widths[id]);
        for (column, dx) in [(0, 60.0), (1, 45.0), (1, -20.0), (0, -70.0), (2, 25.0), (0, 30.0)] {
            let before = widths(&h);
            let x = left + before[..=column].iter().sum::<f32>();
            drag(&mut h, pos2(x, y), dx);
            let mut want = before;
            want[column] = (want[column] + dx).max(40.0);
            let after = widths(&h);
            assert!(
                after.iter().zip(want).all(|(a, w)| (a - w).abs() < 1.0),
                "{size:?} {column} {dx}: {before:?} -> {after:?}"
            );
            // What is drawn matches what is remembered.
            let pid = h.texts.iter().find(|t| t.0 == "PID").unwrap().1;
            assert!((pid.max.x + 8.0 - left - after[0] - after[1]).abs() < 2.0, "{size:?} {pid:?} {after:?}");
        }
    }
}

#[test]
fn columns_can_be_moved() {
    let _guard = shares_language();
    let cfg = Config { language: LangChoice::En, ..Default::default() };
    let mut h = open("reorder", cfg, Page::Processes, [1100, 730], 1.0);
    h.app.toggle_pause();
    h.settle();
    let at = |h: &Headless, s: &str| h.texts.iter().find(|t| t.0 == s).unwrap_or_else(|| panic!("no {s}")).1.center();
    let sort = h.app.cfg.tables.get("processes").and_then(|t| t.sort.clone());
    // Memory in front of CPU.
    let (cpu, memory) = (at(&h, "CPU"), at(&h, "Memory"));
    drag(&mut h, memory, cpu.x - memory.x - 40.0);
    assert!(at(&h, "Memory").x < at(&h, "CPU").x);
    // To the very end, and nothing gets in front of the name.
    let status = at(&h, "Status");
    drag(&mut h, status, 1000.0);
    assert!(at(&h, "Status").x > at(&h, "GPU engine").x);
    let cpu = at(&h, "CPU");
    drag(&mut h, cpu, -1000.0);
    assert!(at(&h, "Name").x < at(&h, "CPU").x && at(&h, "CPU").x < at(&h, "Memory").x);
    // Moving is not sorting, and the first column cannot be moved.
    let name = at(&h, "Name");
    drag(&mut h, name, 400.0);
    assert!(at(&h, "Name").x < at(&h, "CPU").x);
    assert_eq!(h.app.cfg.tables["processes"].sort, sort);
    capture(&h, "reordered");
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

/// Sorting by load gives one list, sorting by name brings the sections back.
#[test]
fn sorting_by_load_dissolves_the_sections() {
    let _guard = shares_language();
    let cfg = Config { language: LangChoice::En, ..Default::default() };
    let mut h = open("flat", cfg, Page::Processes, [1200, 800], 1.0);
    let sections = |h: &Headless| h.texts.iter().filter(|t| t.0.starts_with("Apps (")).count();
    let click = |h: &mut Headless, title: &str| {
        let at = h.texts.iter().find(|t| t.0 == title).map(|t| t.1.center()).unwrap();
        h.click(at, PointerButton::Primary, Modifiers::NONE);
        h.settle();
    };
    assert_eq!(sections(&h), 1);
    click(&mut h, "CPU");
    assert_eq!(sections(&h), 0);
    capture(&h, "flat");
    click(&mut h, "Name");
    assert_eq!(sections(&h), 1);
}

#[test]
fn empty_search_explains_itself_on_every_list() {
    let _guard = shares_language();
    let cfg = Config { language: LangChoice::En, ..Default::default() };
    let mut h = open("no-results", cfg, Page::Processes, [1100, 700], 1.0);
    for page in [Page::Processes, Page::AppHistory, Page::Startup, Page::Users, Page::Details, Page::Services] {
        h.app.go(page);
        let loaded = wait_for(&mut h, |h| match h.app.page {
            Page::Services => !h.app.services.is_empty(),
            Page::Startup => h.app.startup.is_some(),
            _ => true,
        });
        assert!(loaded, "{page:?} did not load");
        h.app.search = "zzzz-nothing".into();
        h.settle();
        assert!(h.contains("No results for “zzzz-nothing”"), "{page:?}");
        capture(&h, &format!("empty-{page:?}"));
        assert!(h.click_text("Clear search"), "{page:?}");
        assert_eq!(h.app.search, "", "{page:?}");
    }
}

#[test]
fn settings_have_sections_and_a_search() {
    let _guard = shares_language();
    let cfg = Config { language: LangChoice::En, ..Default::default() };
    let mut h = open("settings", cfg, Page::Settings, [1120, 760], 1.0);
    assert!(h.contains("Theme") && !h.contains("Show the mini monitor"));
    use rtm::ui::pages::settings::Section;
    for s in Section::ALL {
        h.app.settings_section = s;
        h.settle();
        capture(&h, &format!("settings-{s:?}"));
    }
    h.app.search = "notification area".into();
    h.settle();
    capture(&h, "settings-search");
    assert!(h.contains("Minimize to the notification area"));
    assert!(!h.contains("Theme"));
    h.app.search = "zzzz-nothing".into();
    h.settle();
    assert!(h.click_text("Clear search"));
    h.settle();
    assert!(!h.contains("Clear search"));
}

/// The questions of the first start change nothing unless they are answered.
#[test]
fn first_start_asks_once() {
    let _guard = shares_language();
    use rtm::ui::dialogs::Dialog;
    let cfg = Config { language: LangChoice::En, first_start: true, ..Default::default() };
    let mut h = open("welcome", cfg, Page::Processes, [1000, 700], 1.0);
    let ask = |h: &mut Headless| {
        let autostart = h.app.autostart;
        h.app.dialogs.push(Dialog::Welcome { replace: false, autostart, mini: false });
        h.settle();
        assert!(h.contains("Welcome to RustTaskManager"));
    };
    ask(&mut h);
    capture(&h, "welcome");
    assert!(h.click_text("Skip"));
    h.settle();
    assert!(h.app.dialogs.is_empty() && !h.app.cfg.first_start && !h.app.cfg.mini.open);
    ask(&mut h);
    assert!(h.click_text("Show the mini monitor"));
    assert!(h.click_text("Done"));
    h.settle();
    assert!(h.app.dialogs.is_empty() && h.app.cfg.mini.open);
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

/// The sizes at which values used to be left alone in a row.
#[test]
fn performance_values_in_small_windows() {
    let _guard = shares_language();
    use rtm::ui::pages::performance::Device;
    let cfg = Config { language: LangChoice::En, theme: Theme::Dark, ..Default::default() };
    for size in [[1040, 730], [980, 730], [955, 730], [849, 730], [700, 640]] {
        let mut h = open("perf-small", cfg.clone(), Page::Performance, size, 1.0);
        let s = h.app.snap.clone();
        let mut all = vec![Device::Cpu, Device::Memory];
        all.extend(s.disks.iter().take(1).map(|d| Device::Disk(d.info.index)));
        all.extend(s.nets.iter().take(1).map(|n| Device::Net(n.info.luid)));
        all.extend(s.gpus.iter().take(1).map(|g| Device::Gpu(g.info.luid)));
        for (i, d) in all.into_iter().enumerate() {
            h.app.performance.device = d;
            h.settle();
            capture(&h, &format!("small-{}-{i}", size[0]));
            if d == Device::Cpu {
                assert!(h.contains("Utilization") && h.contains("Temperature"));
            }
        }
    }
}

/// Name, search, commands and window buttons share the first row and never overlap.
#[test]
fn title_row_has_room_for_everything() {
    let _guard = shares_language();
    use rtm::platform::windows::frame::Button;
    for (i, (size, scale, theme)) in [
        ([1120, 760], 1.0, Theme::Light),
        ([955, 730], 1.0, Theme::Dark),
        ([480, 440], 1.0, Theme::Dark),
        ([1200, 900], 1.5, Theme::Dark),
    ]
    .into_iter()
    .enumerate()
    {
        let cfg = Config { language: LangChoice::En, theme, gaming: i == 2, ..Default::default() };
        let mut h = open(&format!("title-{i}"), cfg, Page::Processes, size, scale);
        h.app.title.active = true;
        h.app.title.hovered = Some((if i == 1 { Button::Close } else { Button::Maximize }, false));
        h.settle();
        capture(&h, &format!("title-{i}"));
        let l = h.app.title.hits(scale);
        assert_eq!(l.height, (48.0 * scale) as i32);
        assert_eq!(l.buttons[2][2], size[0] as i32, "close button is not in the corner");
        let mut areas = l.controls.clone();
        areas.extend(l.buttons);
        areas.sort();
        assert!(areas[0][0] >= 0 && areas.windows(2).all(|a| a[0][2] <= a[1][0]), "{areas:?}");
    }
    // The compact graph keeps a row to move and close the window.
    let cfg = Config { language: LangChoice::En, ..Default::default() };
    let mut h = open("title-compact", cfg, Page::Performance, [500, 440], 1.0);
    h.app.performance.compact = true;
    h.settle();
    capture(&h, "title-compact");
    let l = h.app.title.hits(1.0);
    assert!(l.height == 32 && l.controls.is_empty() && l.buttons[2][2] == 500);
}

#[test]
fn updates_are_offered_and_show_their_progress() {
    let _guard = shares_language();
    use rtm::integration::updates::{CONFIRM, Outcome, Progress, Setup};
    let cfg = Config { language: LangChoice::En, theme: Theme::Dark, ..Default::default() };
    let mut h = open("update", cfg, Page::Processes, [849, 730], 1.0);
    assert!(!h.contains("Update available"));
    // The address does not exist: nothing may be downloaded here.
    let setup = Setup { name: "x.exe".into(), path: "/none".into(), size: 1, sha256: String::new() };
    let url = "https://github.com/".into();
    h.app.update = Some(Outcome::Available { version: "v9.0.0".into(), url, setup: Some(setup) });
    h.app.installed = false;
    h.settle();
    capture(&h, "update-hint");
    assert!(h.click_text("Update available"));
    h.settle();
    assert!(h.contains("This copy was not installed") && !h.contains("Update now"));
    h.app.installed = true;
    h.settle();
    capture(&h, "update-ready");
    assert!(h.contains("Update now"));
    let p = std::sync::Arc::new(Progress::default());
    p.set(42, &|| ());
    h.app.updating = Some(p.clone());
    h.settle();
    capture(&h, "update-loading");
    assert!(h.contains("42 %"));
    p.set(CONFIRM, &|| ());
    h.settle();
    assert!(h.contains("Please confirm the Windows prompt."));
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

/// The dialog is hidden until it is switched on, and offers what the chosen account can do.
#[test]
fn run_as_another_user() {
    use rtm::platform::windows::logon::LogonType;
    use rtm::ui::dialogs::Dialog;
    use rtm::ui::pages::settings::Section;
    let _alone = LANGUAGE.write().unwrap_or_else(|e| e.into_inner());
    for (lang, other, title, name) in [
        (LangChoice::En, "Run as another user…", "Run as another user", "en"),
        (LangChoice::De, "Als anderer Benutzer ausführen…", "Als anderer Benutzer ausführen", "de"),
    ] {
        let cfg = Config { language: lang, ..Default::default() };
        let mut h = open(&format!("run-as-{name}"), cfg, Page::Settings, [1000, 700], 1.0);
        h.app.settings_section = Section::Experimental;
        h.app.acts.push(rtm::app::Act::RunDialog);
        h.settle();
        assert!(!h.contains(other));
        h.app.dialogs.clear();
        h.app.cfg.run_as = true;
        h.settle();
        capture(&h, &format!("run-as-setting-{name}"));
        h.app.acts.push(rtm::app::Act::RunDialog);
        h.settle();
        assert!(h.click_text(other));
        h.settle();
        assert_eq!(h.app.dialogs.len(), 1);
        assert!(h.contains(title) && h.contains("WinSta0\\Default"));
        capture(&h, &format!("run-as-empty-{name}"));
        for (user, kind) in [("SYSTEM", LogonType::Interactive), ("PC\\Max", LogonType::NewCredentials)] {
            let Some(Dialog::RunAs(f)) = h.app.dialogs.last_mut() else { panic!("dialog is gone") };
            f.command = "cmd.exe".into();
            f.user = user.into();
            f.kind = kind;
            f.password.edit().push_str("geheim");
            h.settle();
            assert!(!h.contains("geheim"));
            capture(&h, &format!("run-as-{}-{name}", if user == "SYSTEM" { "system" } else { "network" }));
        }
    }
    // Everything stays reachable in a small window.
    let cfg = Config { language: LangChoice::De, run_as: true, ..Default::default() };
    let mut h = open("run-as-small", cfg, Page::Processes, [480, 360], 1.0);
    h.app.acts.push(rtm::app::Act::RunAsDialog("notepad.exe".into()));
    h.settle();
    capture(&h, "run-as-small");
    assert!(h.click_text("Abbrechen"));
    h.settle();
    assert!(h.app.dialogs.is_empty());
}
