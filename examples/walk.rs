//! Drives the real interface from a script and saves screenshots, for reviews of the interface.
//! Usage: walk <folder> <script>. Settings live in the folder, never in the user profile.
//!
//! Lines: `open en|de light|dark <page> <w> <h>`, `click <text>`, `click! <text>` (last match),
//! `right <text>`, `at <x> <y>`, `type <text>`, `key <name>`, `ctrl <name>`, `hover <text>`,
//! `wait <ms>`, `shot <name>`, `texts`, `child` (starts a harmless ping), `echo <text>`.
use egui::{Event, Key, Modifiers, PointerButton as B, pos2};
use rtm::config::{Config, LangChoice, Page, Paths, Theme};
use rtm::ui::headless::Headless;
use std::time::{Duration, Instant};

fn key(h: &mut Headless, name: &str, modifiers: Modifiers) {
    let key = Key::from_name(name).unwrap_or_else(|| panic!("unknown key {name}"));
    for pressed in [true, false] {
        h.frame(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]);
    }
    h.settle();
}

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = std::path::PathBuf::from(args.next().expect("folder"));
    let script = std::fs::read_to_string(args.next().expect("script")).unwrap();
    let mut head: Option<Headless> = None;
    let mut child: Option<std::process::Child> = None;
    let mut run = 0;
    for line in script.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let (cmd, arg) = line.split_once(' ').unwrap_or((line, ""));
        // `$PID` stands for the process started with `child`.
        let arg = arg.replace("$PID", &child.as_ref().map_or(String::new(), |c| c.id().to_string()));
        if cmd == "echo" {
            println!("{arg}");
            continue;
        }
        if cmd == "open" {
            let a: Vec<&str> = arg.split(' ').collect();
            run += 1;
            let config = dir.join(format!("config-{}-{run}", std::process::id()));
            std::fs::create_dir_all(&config).unwrap();
            let cfg = Config {
                language: if a[0] == "de" { LangChoice::De } else { LangChoice::En },
                theme: if a[1] == "dark" { Theme::Dark } else { Theme::Light },
                ..Default::default()
            };
            let page = *Page::ALL.iter().find(|p| format!("{p:?}").eq_ignore_ascii_case(a[2])).expect("page");
            let size = [a[3].parse().unwrap(), a[4].parse().unwrap()];
            drop(head.take());
            let mut h = Headless::new(cfg, Paths { dir: config, portable: false }, page, size, 1.0);
            assert!(h.wait_samples(3, Duration::from_secs(20)));
            h.settle();
            head = Some(h);
            continue;
        }
        if cmd == "child" {
            use std::os::windows::process::CommandExt;
            let mut c = std::process::Command::new("ping");
            c.args(["-n", "90", "127.0.0.1"]).stdout(std::process::Stdio::null()).creation_flags(0x0800_0000);
            child = Some(c.spawn().unwrap());
            continue;
        }
        let h = head.as_mut().expect("open first");
        let missing = |what: &str| println!("  NOT FOUND: {what}");
        match cmd {
            "click" | "click!" | "right" | "hover" | "double" => {
                match if cmd == "click!" { h.find_last(&arg) } else { h.find(&arg) } {
                    None => missing(&arg),
                    Some(p) if cmd == "hover" => {
                        h.frame(vec![Event::PointerMoved(p)]);
                        h.settle();
                    }
                    Some(p) => {
                        h.click(p, if cmd == "right" { B::Secondary } else { B::Primary }, Modifiers::NONE);
                        if cmd == "double" {
                            h.click(p, B::Primary, Modifiers::NONE);
                        }
                    }
                }
            }
            "at" => {
                let (x, y) = arg.split_once(' ').unwrap();
                h.click(pos2(x.parse().unwrap(), y.parse().unwrap()), B::Primary, Modifiers::NONE);
            }
            // `drag <x> <y> <dx>`
            "drag" => {
                let v: Vec<f32> = arg.split(' ').map(|v| v.parse().unwrap()).collect();
                let b = |pressed, x| Event::PointerButton {
                    pos: pos2(x, v[1]),
                    button: B::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                };
                h.frame(vec![Event::PointerMoved(pos2(v[0], v[1]))]);
                h.frame(vec![b(true, v[0])]);
                for i in 1..=20 {
                    h.frame(vec![Event::PointerMoved(pos2(v[0] + v[2] * i as f32 / 20.0, v[1]))]);
                }
                h.frame(vec![b(false, v[0] + v[2])]);
                h.settle();
            }
            "dat" => {
                let (x, y) = arg.split_once(' ').unwrap();
                for _ in 0..2 {
                    h.click(pos2(x.parse().unwrap(), y.parse().unwrap()), B::Primary, Modifiers::NONE);
                }
            }
            "animate" => h.app.animate = arg == "on",
            // One frame without waiting for the layout to settle.
            "now" => {
                h.frame(Vec::new());
                h.save_bmp(&dir.join(format!("{arg}.bmp"))).unwrap();
            }
            // `scroll <x> <y> <points down>`
            "scroll" => {
                let v: Vec<f32> = arg.split(' ').map(|v| v.parse().unwrap()).collect();
                h.frame(vec![Event::PointerMoved(pos2(v[0], v[1]))]);
                h.frame(vec![Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -v[2]),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                    modifiers: Modifiers::NONE,
                }]);
                for _ in 0..30 {
                    h.settle();
                }
            }
            "type" => {
                h.frame(vec![Event::Text(arg)]);
                h.settle();
            }
            "key" => key(h, &arg, Modifiers::NONE),
            "ctrl" => key(h, &arg, Modifiers::CTRL | Modifiers::COMMAND),
            "wait" => {
                let end = Instant::now() + Duration::from_millis(arg.parse().unwrap());
                while Instant::now() < end {
                    h.frame(Vec::new());
                    std::thread::sleep(Duration::from_millis(16));
                }
            }
            "shot" => {
                h.settle();
                h.save_bmp(&dir.join(format!("{arg}.bmp"))).unwrap();
            }
            "texts" => {
                // The side bar is the same everywhere.
                let texts: Vec<&str> = h.texts.iter().filter(|t| t.1.left() > 190.0).map(|t| t.0.as_str()).collect();
                println!("{}", texts.into_iter().filter(|t| !t.trim().is_empty()).collect::<Vec<_>>().join(" | "));
            }
            "alive" => println!("  child alive: {}", child.as_mut().is_some_and(|c| c.try_wait().unwrap().is_none())),
            _ => panic!("unknown command {cmd}"),
        }
    }
    if let Some(mut c) = child {
        let _ = c.kill();
    }
}
