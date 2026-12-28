//! Command line handling and start-up.
#![windows_subsystem = "windows"]
use rtm::config::{self, Page, Paths};
use rtm::integration::{elevated, taskmgr, updates};
use rtm::platform::windows::{process, tray};
use rtm::ui::shell::{self, Options};
use std::process::ExitCode;
use std::time::Instant;

const HELP: &str = "RustTaskManager

  --page <name>        Open a page: processes, performance, app_history, startup, users,
                       details, services or settings
  --restore-taskmgr    Give Ctrl+Shift+Esc back to the Windows Task Manager and exit
  --status             Print whether RustTaskManager replaces Task Manager (exit code 0 = no,
                       1 = yes, 2 = target missing, 3 = another program does)
  --original           Start the Windows Task Manager, even while it is replaced
  --version            Print the version
  --export <file>      Measure for a few seconds and save all values as .json or .csv
  --bench [seconds]    Measure the cost of collecting data and print it
  --bench-frames       Measure the time to draw lists with 100 to 2000 processes
";

fn status() -> ExitCode {
    let s = taskmgr::status(&taskmgr::Location::system());
    println!("{s:?}");
    ExitCode::from(match s {
        taskmgr::Status::Off => 0,
        taskmgr::Status::On { .. } => 1,
        taskmgr::Status::Broken { .. } => 2,
        taskmgr::Status::Other { .. } => 3,
    })
}

fn act(a: &elevated::Action) -> ExitCode {
    let r = if process::self_elevated() { a.run() } else { a.elevate() };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    let started = Instant::now();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |f: &str| args.iter().any(|a| a == f);
    let value = |f: &str| args.iter().position(|a| a == f).and_then(|i| args.get(i + 1));

    if args.first().is_some_and(|a| a == elevated::FLAG) {
        // The parent process reads the Win32 error code from the exit code.
        std::process::exit(elevated::main(&args[1..]) as i32);
    }
    // Everything after our own flag comes from Windows and is not meant for us.
    let redirected = taskmgr::redirected_args(&args).is_some();
    if !redirected {
        if args.iter().any(|a| a.starts_with("--")) {
            process::attach_parent_console();
        }
        if has("--help") {
            print!("{HELP}");
            return ExitCode::SUCCESS;
        }
        if has("--version") {
            println!("{}", updates::VERSION);
            return ExitCode::SUCCESS;
        }
        if has("--status") {
            return status();
        }
        if has("--restore-taskmgr") {
            return act(&elevated::Action::IntegrationOff);
        }
        if has("--original") {
            return act(&elevated::Action::OriginalTaskManager);
        }
        if let Some(file) = value("--export") {
            return match rtm::bench::export(std::path::Path::new(file)) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            };
        }
        if has("--bench-frames") {
            rtm::bench::frames();
            return ExitCode::SUCCESS;
        }
        if has("--bench") {
            rtm::bench::run(value("--bench").and_then(|v| v.parse().ok()).unwrap_or(10));
            return ExitCode::SUCCESS;
        }
    }
    let options = Options {
        page: value("--page").filter(|_| !redirected).and_then(|n| Page::from_name(n)),
        autostart: !redirected && has(rtm::integration::autostart::FLAG),
        measure_startup: !redirected && has("--measure-startup"),
    };
    // One instance is enough; a second start brings the first one to the front.
    let separate = options.measure_startup || (!redirected && has("--replace"));
    if !separate && tray::activate_running_instance() {
        return ExitCode::SUCCESS;
    }
    process::announce_running();
    let paths = Paths::detect();
    let cfg = config::load(&paths.config());
    match shell::run(cfg, paths, options, started) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // Without a window there must still be a way to reach a task manager.
            eprintln!("{e}");
            if redirected {
                let _ = elevated::Action::OriginalTaskManager.run_or_elevate();
            }
            ExitCode::FAILURE
        }
    }
}
