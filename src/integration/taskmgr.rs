//! "Use RustTaskManager as the default Task Manager".
//!
//! Uses the documented *Image File Execution Options* `Debugger` value for `taskmgr.exe`,
//! the same mechanism as Sysinternals Process Explorer. No system file is touched. Windows
//! then starts `<our exe> --taskmgr "C:\Windows\System32\taskmgr.exe" …` instead.
//!
//! A previous `Debugger` value (another replacement) is saved and restored bit for bit, and
//! the value is only ever removed while it still points to us.
use crate::platform::windows::registry::{Hive, Key, Value, delete_key};
use crate::platform::windows::{Result, WinError, process::split_command, registry::expand_env, shell, window};
use shell::quote;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{ERROR_ACCESS_DISABLED_BY_POLICY, ERROR_ALREADY_EXISTS, ERROR_INVALID_NAME};

pub const FLAG: &str = "--taskmgr";
const VALUE: &str = "Debugger";
/// Our notes about what was there before.
const BACKUP: &str = "PreviousDebugger";
const HAD_KEY: &str = "KeyExisted";
const ACTIVE: &str = "Active";

/// Registry locations; tests substitute a scratch area under HKCU.
#[derive(Clone)]
pub struct Location {
    hive: Hive,
    ifeo: String,
    state: String,
}

impl Location {
    pub fn system() -> Self {
        Self {
            hive: Hive::LocalMachine,
            ifeo: "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Image File Execution Options\\taskmgr.exe".into(),
            state: "SOFTWARE\\RustTaskManager\\Integration".into(),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Status {
    /// Windows Task Manager is in charge.
    Off,
    /// We are, and the target exists.
    On { exe: String },
    /// The value points to a RustTaskManager that no longer exists.
    Broken { exe: String },
    /// Another program replaced Task Manager.
    Other { command: String },
}

fn is_ours(command: &str) -> bool {
    let (exe, args) = split_command(command);
    args.split_whitespace().any(|a| a == FLAG)
        && exe.rsplit('\\').next().is_some_and(|n| n.eq_ignore_ascii_case("RustTaskManager.exe"))
}

pub fn status(l: &Location) -> Status {
    let Some(cmd) = Key::open(l.hive, &l.ifeo).ok().and_then(|k| k.string(VALUE)).filter(|c| !c.trim().is_empty())
    else {
        return Status::Off;
    };
    if !is_ours(&cmd) {
        return Status::Other { command: cmd };
    }
    let exe = split_command(&cmd).0;
    if Path::new(&exe).is_file() { Status::On { exe } } else { Status::Broken { exe } }
}

/// Every user's Ctrl+Shift+Esc would start this file, so ordinary users must not be able to
/// replace it. Only locations below Program Files are accepted.
pub fn is_protected_location(exe: &Path) -> bool {
    let s = exe.to_string_lossy().to_ascii_lowercase();
    !s.contains("..")
        && ["%ProgramFiles%", "%ProgramW6432%"].iter().any(|v| {
            let root = expand_env(v).to_ascii_lowercase();
            root.len() > 3 && !root.contains('%') && s.starts_with(&format!("{root}\\"))
        })
}

/// Turns the replacement on. Needs administrator rights for the system location.
///
/// A foreign replacement is only taken over when `replace_other` is set.
pub fn enable(l: &Location, exe: &Path, replace_other: bool) -> Result<()> {
    if !exe.is_file() || !exe.file_name().is_some_and(|n| n.eq_ignore_ascii_case("RustTaskManager.exe")) {
        return Err(WinError(ERROR_INVALID_NAME));
    }
    if l.hive == Hive::LocalMachine && !is_protected_location(exe) {
        return Err(WinError(ERROR_ACCESS_DISABLED_BY_POLICY));
    }
    let current = status(l);
    if matches!(current, Status::Other { .. }) && !replace_other {
        return Err(WinError(ERROR_ALREADY_EXISTS));
    }
    let state = Key::create(l.hive, &l.state)?;
    // Re-enabling (or updating to a new path) must not overwrite the original backup.
    if !matches!(current, Status::On { .. } | Status::Broken { .. }) {
        let existing = Key::open(l.hive, &l.ifeo).ok();
        state.set(HAD_KEY, &Value::dword(u32::from(existing.is_some())))?;
        match existing.and_then(|k| k.get(VALUE).ok().flatten()) {
            Some(v) => {
                // Keep the value type (REG_SZ or REG_EXPAND_SZ) together with the data.
                state.set(BACKUP, &v)?;
            }
            None => state.delete(BACKUP)?,
        }
    }
    let command = format!("{} {FLAG}", quote(&exe.to_string_lossy()));
    // The notes are complete before the switch is thrown, so a crash in between is harmless.
    state.set(ACTIVE, &Value::dword(1))?;
    Key::create(l.hive, &l.ifeo)?.set(VALUE, &Value::sz(&command))
}

/// Restores whatever was configured before. Leaves foreign configuration alone.
pub fn disable(l: &Location) -> Result<()> {
    let state = Key::open_write(l.hive, &l.state).ok();
    if matches!(status(l), Status::On { .. } | Status::Broken { .. }) {
        let ifeo = Key::open_write(l.hive, &l.ifeo)?;
        match state.as_ref().and_then(|s| s.get(BACKUP).ok().flatten()) {
            Some(v) => ifeo.set(VALUE, &v)?,
            None => ifeo.delete(VALUE)?,
        }
        let created_by_us = state.as_ref().and_then(|s| s.dword(HAD_KEY)) == Some(0);
        let empty = ifeo.value_names().is_empty() && ifeo.subkeys().is_empty();
        drop(ifeo);
        if created_by_us && empty {
            delete_key(l.hive, &l.ifeo)?;
        }
    }
    if let Some(s) = state {
        for v in [BACKUP, HAD_KEY, ACTIVE] {
            s.delete(v)?;
        }
        drop(s);
        // Fails harmlessly if something else is stored there.
        let _ = delete_key(l.hive, &l.state);
    }
    Ok(())
}

/// What Windows passed us when it redirected `taskmgr.exe`: everything after our own flag.
pub fn redirected_args(args: &[String]) -> Option<&[String]> {
    let i = args.iter().position(|a| a == FLAG)?;
    Some(&args[i + 1..])
}

/// Runs `f` while `taskmgr.exe` is not redirected, then turns the replacement on again.
///
/// If anything stops us in between, Windows keeps its own Task Manager, which is the safe side.
fn without_redirect<R>(l: &Location, f: impl FnOnce() -> R) -> Result<R> {
    let saved = match status(l) {
        Status::On { .. } | Status::Broken { .. } => {
            let k = Key::open_write(l.hive, &l.ifeo)?;
            let v = k.get(VALUE)?;
            k.delete(VALUE)?;
            v
        }
        _ => None,
    };
    let r = f();
    if let Some(v) = saved {
        let k = Key::create(l.hive, &l.ifeo)?;
        // Somebody else may have changed it meanwhile; that wins.
        if k.get(VALUE)?.is_none() {
            k.set(VALUE, &v)?;
        }
    }
    Ok(r)
}

/// Opens the Windows Task Manager, even while it is replaced.
///
/// It starts itself a second time to gain its rights. That second start must not be redirected
/// either, so the redirection pauses until its window is there.
pub fn start_original(l: &Location) -> Result<()> {
    let path = original_path().to_string_lossy().into_owned();
    if !matches!(status(l), Status::On { .. } | Status::Broken { .. }) {
        return shell::open(&path, "");
    }
    without_redirect(l, || {
        shell::open(&path, "")?;
        let start = Instant::now();
        // A running one is only brought to the front, so its window alone proves nothing.
        while start.elapsed() < Duration::from_millis(1500)
            || (!window::exists("TaskManagerWindow") && start.elapsed() < Duration::from_secs(6))
        {
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    })?
}

pub fn original_path() -> PathBuf {
    expand_env("%SystemRoot%\\System32\\Taskmgr.exe").into()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(Location, PathBuf, String);

    impl Scratch {
        fn new(name: &str) -> Self {
            let root = format!("Software\\RustTaskManager-ifeo-{name}-{}", std::process::id());
            let dir = std::env::temp_dir().join(format!("rtm-ifeo-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let exe = dir.join("RustTaskManager.exe");
            std::fs::write(&exe, b"x").unwrap();
            let l = Location {
                hive: Hive::CurrentUser,
                ifeo: format!("{root}\\taskmgr.exe"),
                state: format!("{root}\\State"),
            };
            Self(l, exe, root)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            for k in [&self.0.ifeo, &self.0.state, &self.2] {
                let _ = delete_key(Hive::CurrentUser, k);
            }
            let _ = std::fs::remove_dir_all(self.1.parent().unwrap());
        }
    }

    #[test]
    fn original_opens_without_redirect_and_replacement_returns() {
        let s = Scratch::new("pause");
        enable(&s.0, &s.1, false).unwrap();
        let on = status(&s.0);
        assert_eq!(without_redirect(&s.0, || status(&s.0)), Ok(Status::Off));
        assert_eq!(status(&s.0), on);
        // Turned off or taken over meanwhile: stays that way.
        without_redirect(&s.0, || Key::create(s.0.hive, &s.0.ifeo).unwrap().set(VALUE, &Value::sz("other.exe")))
            .unwrap()
            .unwrap();
        assert_eq!(status(&s.0), Status::Other { command: "other.exe".into() });
    }

    #[test]
    fn enable_and_disable_leave_no_trace() {
        let s = Scratch::new("clean");
        assert_eq!(status(&s.0), Status::Off);
        enable(&s.0, &s.1, false).unwrap();
        assert_eq!(status(&s.0), Status::On { exe: s.1.to_string_lossy().into() });
        disable(&s.0).unwrap();
        assert_eq!(status(&s.0), Status::Off);
        assert!(Key::open(Hive::CurrentUser, &s.0.ifeo).is_err(), "key created by us must be gone");
        assert!(Key::open(Hive::CurrentUser, &s.0.state).is_err());
    }

    #[test]
    fn existing_empty_key_survives() {
        let s = Scratch::new("empty");
        drop(Key::create(Hive::CurrentUser, &s.0.ifeo).unwrap());
        enable(&s.0, &s.1, false).unwrap();
        disable(&s.0).unwrap();
        assert!(Key::open(Hive::CurrentUser, &s.0.ifeo).is_ok());
    }

    #[test]
    fn foreign_replacement_is_detected_and_restored_exactly() {
        let s = Scratch::new("foreign");
        let mut theirs = Value::sz("\"C:\\Tools\\PROCEXP64.EXE\"");
        theirs.kind = 2; // REG_EXPAND_SZ
        let k = Key::create(Hive::CurrentUser, &s.0.ifeo).unwrap();
        k.set(VALUE, &theirs).unwrap();
        k.set("UseLargePages", &Value::dword(1)).unwrap();
        assert!(matches!(status(&s.0), Status::Other { .. }));
        assert_eq!(enable(&s.0, &s.1, false), Err(WinError(ERROR_ALREADY_EXISTS)));
        enable(&s.0, &s.1, true).unwrap();
        // An application update enables again and must keep the first backup.
        enable(&s.0, &s.1, true).unwrap();
        disable(&s.0).unwrap();
        assert_eq!(k.get(VALUE).unwrap(), Some(theirs));
        assert_eq!(k.dword("UseLargePages"), Some(1));
    }

    #[test]
    fn disable_does_not_touch_a_later_foreign_value() {
        let s = Scratch::new("later");
        enable(&s.0, &s.1, false).unwrap();
        let k = Key::open_write(Hive::CurrentUser, &s.0.ifeo).unwrap();
        k.set(VALUE, &Value::sz("other.exe")).unwrap();
        disable(&s.0).unwrap();
        assert_eq!(k.string(VALUE).as_deref(), Some("other.exe"));
    }

    #[test]
    fn deleted_executable_is_reported_and_repairable() {
        let s = Scratch::new("broken");
        enable(&s.0, &s.1, false).unwrap();
        std::fs::remove_file(&s.1).unwrap();
        assert!(matches!(status(&s.0), Status::Broken { .. }));
        disable(&s.0).unwrap();
        assert_eq!(status(&s.0), Status::Off);
    }

    #[test]
    fn unprotected_locations_are_refused_for_the_system() {
        // `enable` rejects the path before it touches the registry.
        let s = Scratch::new("unprotected");
        assert_eq!(enable(&Location::system(), &s.1, false), Err(WinError(ERROR_ACCESS_DISABLED_BY_POLICY)));
        let pf = expand_env("%ProgramFiles%");
        assert!(is_protected_location(Path::new(&format!("{pf}\\RustTaskManager\\RustTaskManager.exe"))));
        assert!(!is_protected_location(Path::new(&format!("{pf}\\..\\Users\\x\\RustTaskManager.exe"))));
        assert!(!is_protected_location(Path::new("C:\\Program Files Fake\\RustTaskManager.exe")));
    }

    #[test]
    fn recognizes_redirects() {
        let a = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let args = a(&["--taskmgr", "C:\\Windows\\System32\\taskmgr.exe", "/4"]);
        assert_eq!(redirected_args(&args).unwrap().len(), 2);
        assert!(redirected_args(&a(&["--page", "x"])).is_none());
        assert!(is_ours("\"C:\\Program Files\\RustTaskManager\\RustTaskManager.exe\" --taskmgr"));
        assert!(!is_ours("\"C:\\x\\procexp64.exe\""));
    }
}
