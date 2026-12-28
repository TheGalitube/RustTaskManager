//! Command line handling and start-up.
#![windows_subsystem = "windows"]
use rtm::config::{self, Page, Paths};
use rtm::integration::{elevated, run_as, taskmgr, updates};
use rtm::platform::windows::{process, shell as launch, tray};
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

/// Internal: administrator rights were already asked for, so do not ask again.
const NO_ELEVATE: &str = "--no-elevate";

/// Finds the first argument that means nothing to us.
fn unknown(args: &[String]) -> Option<&str> {
    const PLAIN: [&str; 9] = [
        "--restore-taskmgr",
        "--status",
        "--original",
        "--version",
        "--help",
        "--bench-frames",
        "--measure-startup",
        "--replace",
        NO_ELEVATE,
    ];
    let mut i = 0;
    while let Some(a) = args.get(i) {
        let next = args.get(i + 1);
        i += match a.as_str() {
            "--page" if next.is_some_and(|n| Page::from_name(n).is_some()) => 2,
            "--page" => return Some(next.unwrap_or(a)),
            "--export" if next.is_some() => 2,
            "--bench" if next.is_some_and(|n| n.parse::<u64>().is_ok()) => 2,
            "--bench" => 1,
            x if PLAIN.contains(&x) || x == rtm::integration::autostart::FLAG => 1,
            _ => return Some(a),
        };
    }
    None
}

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

/// Starts this program again with administrator rights and the same arguments.
fn start_as_admin(args: &[String]) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let args = std::iter::once(NO_ELEVATE).chain(args.iter().map(String::as_str)).map(launch::quote);
    launch::open_as_admin(&exe.to_string_lossy(), &args.collect::<Vec<_>>().join(" ")).is_ok()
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
    if args.first().is_some_and(|a| a == launch::OPEN_FLAG) {
        std::process::exit(launch::open_main(&args[1..]) as i32);
    }
    match args.first().map(String::as_str) {
        Some(run_as::HELPER) => std::process::exit(run_as::helper_main(&args[1..]) as i32),
        Some(run_as::SERVICE) => std::process::exit(run_as::service_main(&args[1..]) as i32),
        _ => {}
    }
    // Everything after our own flag comes from Windows and is not meant for us.
    let redirected = taskmgr::redirected_args(&args).is_some();
    if !redirected {
        if !args.is_empty() {
            process::attach_parent_console();
        }
        if let Some(a) = unknown(&args) {
            eprintln!("Unknown option or value: {a}\nRustTaskManager --help lists all options.");
            return ExitCode::from(2);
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
        welcome: args.is_empty(),
    };
    // One instance is enough; a second start brings the first one to the front.
    let separate = options.measure_startup || (!redirected && has("--replace"));
    if !separate && tray::activate_running_instance() {
        return ExitCode::SUCCESS;
    }
    let paths = Paths::detect();
    let cfg = config::load(&paths.config());
    // Whoever declines still gets a task manager, only without the extra rights.
    if cfg.always_admin && !separate && !has(NO_ELEVATE) && !process::self_elevated() && start_as_admin(&args) {
        return ExitCode::SUCCESS;
    }
    process::announce_running();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_options_are_found() {
        let check = |s: &str| {
            let args: Vec<String> = s.split_whitespace().map(str::to_owned).collect();
            unknown(&args).map(str::to_owned)
        };
        for ok in [
            "",
            "--page details",
            "--bench",
            "--bench 5",
            "--export a.csv",
            "--replace --measure-startup",
            "--no-elevate --autostart",
        ] {
            assert_eq!(check(ok), None, "{ok}");
        }
        assert_eq!(check(rtm::integration::autostart::FLAG), None);
        assert_eq!(check("--stauts").as_deref(), Some("--stauts"));
        assert_eq!(check("--page nowhere").as_deref(), Some("nowhere"));
        assert_eq!(check("--page").as_deref(), Some("--page"));
        assert_eq!(check("--export").as_deref(), Some("--export"));
        assert_eq!(check("--status details").as_deref(), Some("details"));
    }
}
