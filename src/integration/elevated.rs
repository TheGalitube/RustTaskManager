//! One-shot elevated actions.
//!
//! The program itself runs without administrator rights. When a single action needs them,
//! it starts a copy of itself through UAC that performs exactly that action and exits. The
//! exit code is the Win32 error code, so 0 means success.
use super::{startup, taskmgr};
use crate::platform::windows::process::{self, Priority, ProcKey};
use crate::platform::windows::{Result, WinError, scm, shell, shell::quote, wts};
use windows_sys::Win32::Foundation::ERROR_INVALID_PARAMETER;

pub const FLAG: &str = "--elevated";

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Action {
    Kill(Vec<ProcKey>),
    SetPriority(ProcKey, Priority),
    SetAffinity(ProcKey, usize),
    ServiceStart(String),
    ServiceStop(String),
    ServiceRestart(String),
    Startup { id: String, enable: bool },
    Disconnect(u32),
    Logoff(u32),
    IntegrationOn { replace_other: bool },
    IntegrationOff,
    OriginalTaskManager,
}

fn key_text(k: &ProcKey) -> String {
    format!("{}:{}", k.pid, k.create_time)
}

fn parse_key(s: &str) -> Option<ProcKey> {
    let (p, t) = s.split_once(':')?;
    Some(ProcKey { pid: p.parse().ok()?, create_time: t.parse().ok()? })
}

impl Action {
    fn to_args(&self) -> Vec<String> {
        let v = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        match self {
            Self::Kill(k) => std::iter::once("kill".to_owned()).chain(k.iter().map(key_text)).collect(),
            Self::SetPriority(k, p) => {
                let i = Priority::ALL.iter().position(|x| x == p).unwrap_or(3);
                v(&["priority", &key_text(k), &i.to_string()])
            }
            Self::SetAffinity(k, m) => v(&["affinity", &key_text(k), &m.to_string()]),
            Self::ServiceStart(n) => v(&["service-start", n]),
            Self::ServiceStop(n) => v(&["service-stop", n]),
            Self::ServiceRestart(n) => v(&["service-restart", n]),
            Self::Startup { id, enable } => v(&["startup", id, if *enable { "on" } else { "off" }]),
            Self::Disconnect(i) => v(&["disconnect", &i.to_string()]),
            Self::Logoff(i) => v(&["logoff", &i.to_string()]),
            Self::IntegrationOn { replace_other } => {
                v(&["integration-on", if *replace_other { "replace" } else { "keep" }])
            }
            Self::IntegrationOff => v(&["integration-off"]),
            Self::OriginalTaskManager => v(&["original-taskmgr"]),
        }
    }

    pub fn parse(a: &[String]) -> Option<Self> {
        let s: Vec<&str> = a.iter().map(String::as_str).collect();
        Some(match s.as_slice() {
            ["kill", keys @ ..] if !keys.is_empty() => {
                Self::Kill(keys.iter().map(|k| parse_key(k)).collect::<Option<_>>()?)
            }
            ["priority", k, i] => Self::SetPriority(parse_key(k)?, *Priority::ALL.get(i.parse::<usize>().ok()?)?),
            ["affinity", k, m] => Self::SetAffinity(parse_key(k)?, m.parse().ok()?),
            ["service-start", n] => Self::ServiceStart((*n).into()),
            ["service-stop", n] => Self::ServiceStop((*n).into()),
            ["service-restart", n] => Self::ServiceRestart((*n).into()),
            ["startup", id, e @ ("on" | "off")] => Self::Startup { id: (*id).into(), enable: *e == "on" },
            ["disconnect", i] => Self::Disconnect(i.parse().ok()?),
            ["logoff", i] => Self::Logoff(i.parse().ok()?),
            ["integration-on", r] => Self::IntegrationOn { replace_other: *r == "replace" },
            ["integration-off"] => Self::IntegrationOff,
            ["original-taskmgr"] => Self::OriginalTaskManager,
            _ => return None,
        })
    }

    /// Performs the action with the rights of the current process.
    pub fn run(&self) -> Result<()> {
        match self {
            Self::Kill(keys) => {
                let mut r = Ok(());
                for k in keys {
                    // Later members of a tree may already be gone with their parent.
                    if let Err(e) = process::terminate(*k)
                        && process::open_verified(*k, 0).is_ok()
                    {
                        r = Err(e);
                    }
                }
                r
            }
            Self::SetPriority(k, p) => process::set_priority(*k, *p),
            Self::SetAffinity(k, m) => process::set_affinity(*k, *m),
            Self::ServiceStart(n) => scm::start(n),
            Self::ServiceStop(n) => scm::stop(n).map(drop),
            Self::ServiceRestart(n) => scm::restart(n),
            Self::Startup { id, enable } => startup::set_enabled(id, *enable),
            Self::Disconnect(i) => wts::disconnect(*i),
            Self::Logoff(i) => wts::logoff(*i),
            Self::IntegrationOn { replace_other } => {
                let exe = std::env::current_exe().map_err(|_| WinError::last())?;
                taskmgr::enable(&taskmgr::Location::system(), &exe, *replace_other)
            }
            Self::IntegrationOff => taskmgr::disable(&taskmgr::Location::system()),
            Self::OriginalTaskManager => {
                process::spawn_bypassing_ifeo(&taskmgr::original_path().to_string_lossy()).map(drop)
            }
        }
    }

    /// Runs directly and, if access is denied, once more through UAC.
    pub fn run_or_elevate(&self) -> Result<()> {
        match self.run() {
            // 740: the target program itself demands elevation.
            Err(WinError::ACCESS_DENIED | WinError(740)) if !process::self_elevated() => self.elevate(),
            r => r,
        }
    }

    pub fn elevate(&self) -> Result<()> {
        let args: Vec<String> = self.to_args().iter().map(|a| quote(a)).collect();
        match shell::run_self_elevated(&format!("{FLAG} {}", args.join(" ")))? {
            0 => Ok(()),
            e => Err(WinError(e)),
        }
    }
}

/// Entry point of the elevated copy: `args` follow [`FLAG`]. Returns the exit code.
pub fn main(args: &[String]) -> u32 {
    match Action::parse(args) {
        Some(a) => a.run().map_or_else(|e| e.0.max(1), |()| 0),
        None => ERROR_INVALID_PARAMETER,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_roundtrip() {
        let k = ProcKey { pid: 7, create_time: 99 };
        for a in [
            Action::Kill(vec![k, k]),
            Action::SetPriority(k, Priority::High),
            Action::SetAffinity(k, 0xF0),
            Action::ServiceStart("a b".into()),
            Action::ServiceStop("x".into()),
            Action::ServiceRestart("x".into()),
            Action::Startup { id: "HKLM|Run|Foo Bar".into(), enable: false },
            Action::Disconnect(3),
            Action::Logoff(3),
            Action::IntegrationOn { replace_other: true },
            Action::IntegrationOff,
            Action::OriginalTaskManager,
        ] {
            assert_eq!(Action::parse(&a.to_args()), Some(a));
        }
    }

    #[test]
    fn rejects_malformed_input() {
        let p = |a: &[&str]| Action::parse(&a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>());
        assert_eq!(p(&[]), None);
        assert_eq!(p(&["kill"]), None);
        assert_eq!(p(&["kill", "12"]), None);
        assert_eq!(p(&["priority", "1:1", "99"]), None);
        assert_eq!(p(&["format-disk"]), None);
        assert_eq!(main(&["bogus".into()]), ERROR_INVALID_PARAMETER);
    }
}
