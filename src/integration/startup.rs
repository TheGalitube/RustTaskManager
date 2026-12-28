//! Startup apps: Run keys, startup folders and packaged apps.
//!
//! Enabling and disabling uses the `StartupApproved` data that Windows' own Task Manager
//! writes. The entries themselves are never deleted, so every change is reversible.
use crate::platform::windows::registry::{Hive, Key, Value, expand_env};
use crate::platform::windows::{Result, WinError, icons, icons::IconPixels, process::split_command, version_info};
use std::sync::Arc;
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_INVALID_PARAMETER};

const EXPLORER: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer";
const PACKAGES: &str =
    "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppModel\\SystemAppData";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, PartialOrd, Ord)]
pub enum Impact {
    #[default]
    NotMeasured,
    Low,
    Medium,
    High,
}

impl Impact {
    pub fn key(self) -> &'static str {
        match self {
            Self::NotMeasured => "startup.not_measured",
            Self::Low => "startup.low",
            Self::Medium => "startup.medium",
            Self::High => "startup.high",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Entry {
    /// Stable identifier understood by [`set_enabled`].
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub command: String,
    pub path: Option<String>,
    pub enabled: bool,
    /// Where the entry is registered, e.g. `HKCU\…\Run`.
    pub source: String,
    pub impact: Impact,
    pub icon: Option<Arc<IconPixels>>,
    /// The program behind the entry no longer exists.
    pub missing: bool,
}

struct Source {
    tag: &'static str,
    hive: Hive,
    run: &'static str,
    approved: &'static str,
}

const RUN_KEYS: [Source; 3] = [
    Source {
        tag: "HKCU-Run",
        hive: Hive::CurrentUser,
        run: "Software\\Microsoft\\Windows\\CurrentVersion\\Run",
        approved: "Run",
    },
    Source {
        tag: "HKLM-Run",
        hive: Hive::LocalMachine,
        run: "Software\\Microsoft\\Windows\\CurrentVersion\\Run",
        approved: "Run",
    },
    Source {
        tag: "HKLM-Run32",
        hive: Hive::LocalMachine,
        run: "Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Run",
        approved: "Run32",
    },
];

const FOLDERS: [(&str, Hive, &str); 2] = [
    ("User-Folder", Hive::CurrentUser, "%APPDATA%\\Microsoft\\Windows\\Start Menu\\Programs\\Startup"),
    ("Common-Folder", Hive::LocalMachine, "%ProgramData%\\Microsoft\\Windows\\Start Menu\\Programs\\StartUp"),
];

/// The first byte is even for enabled entries (2, 6) and odd for disabled ones (3, 7).
fn approved(hive: Hive, sub: &str, name: &str) -> bool {
    Key::open(hive, &format!("{EXPLORER}\\StartupApproved\\{sub}"))
        .ok()
        .and_then(|k| k.get(name).ok().flatten())
        .is_none_or(|v| v.data.first().is_none_or(|b| b & 1 == 0))
}

/// State and, when disabling, the FILETIME of the change: the format Windows expects.
fn approval_value(enable: bool, now: i64) -> Value {
    let mut data = vec![if enable { 2 } else { 3 }, 0, 0, 0];
    data.extend_from_slice(&(if enable { 0 } else { now }).to_le_bytes());
    Value { kind: 3, data }
}

pub fn list() -> Vec<Entry> {
    let mut out = Vec::new();
    let impacts = measured_impacts();
    for s in &RUN_KEYS {
        let Ok(k) = Key::open(s.hive, s.run) else { continue };
        for name in k.value_names() {
            let Some(command) = k.string(&name).filter(|c| !c.trim().is_empty()) else { continue };
            let mut e = describe(&name, &command);
            e.id = format!("{}|{name}", s.tag);
            e.enabled = approved(s.hive, s.approved, &name);
            e.source = format!("{}\\{}", s.hive.name(), s.run);
            out.push(e);
        }
    }
    for (tag, hive, dir) in FOLDERS {
        let dir = expand_env(dir);
        for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let file = f.file_name().to_string_lossy().into_owned();
            if file.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let full = f.path().to_string_lossy().into_owned();
            let stem = f.path().file_stem().map_or_else(|| file.clone(), |s| s.to_string_lossy().into_owned());
            out.push(Entry {
                id: format!("{tag}|{file}"),
                name: stem,
                icon: icons::extract(&full, 0, 32).map(Arc::new),
                command: full.clone(),
                path: Some(full),
                enabled: approved(hive, "StartupFolder", &file),
                source: dir.clone(),
                ..Default::default()
            });
        }
    }
    packaged(&mut out);
    for e in &mut out {
        if let Some(p) = &e.path {
            let p = p.to_ascii_lowercase();
            e.impact = impacts.iter().find(|(q, _)| *q == p).map_or(Impact::NotMeasured, |(_, i)| *i);
        }
    }
    out.sort_by_key(|e| e.name.to_lowercase());
    out
}

fn describe(name: &str, command: &str) -> Entry {
    let command = expand_env(command);
    let exe = split_command(&command).0;
    let v = version_info::read(&exe).unwrap_or_default();
    Entry {
        name: if v.description.is_empty() { name.to_owned() } else { v.description },
        publisher: v.company,
        icon: icons::extract(&exe, 0, 32).map(Arc::new),
        // Only absolute paths can be checked; bare names are resolved by the shell.
        missing: exe.contains(":\\") && !std::path::Path::new(&exe).exists(),
        path: exe.contains(":\\").then_some(exe),
        command,
        ..Default::default()
    }
}

/// Store apps declare startup tasks; their state is kept per package.
fn packaged(out: &mut Vec<Entry>) {
    let Ok(root) = Key::open(Hive::CurrentUser, PACKAGES) else { return };
    for pkg in root.subkeys() {
        let Ok(k) = Key::open(Hive::CurrentUser, &format!("{PACKAGES}\\{pkg}")) else { continue };
        for task in k.subkeys() {
            let Ok(t) = Key::open(Hive::CurrentUser, &format!("{PACKAGES}\\{pkg}\\{task}")) else { continue };
            // Only startup tasks have both values.
            let (Some(state), Some(_)) = (t.dword("State"), t.dword("UserEnabledStartupOnce")) else { continue };
            // "SpotifyAB.SpotifyMusic_zpdnekdrzrea0" → "SpotifyMusic"
            let name = pkg.split('_').next().unwrap_or(&pkg);
            out.push(Entry {
                id: format!("Package|{pkg}|{task}"),
                name: name.rsplit('.').next().unwrap_or(name).to_owned(),
                publisher: name.split('.').next().unwrap_or_default().to_owned(),
                command: format!("{pkg}!{task}"),
                enabled: matches!(state, 2 | 4),
                source: "AppX".into(),
                ..Default::default()
            });
        }
    }
}

/// Enables or disables one entry. Machine-wide entries need administrator rights.
pub fn set_enabled(id: &str, enable: bool) -> Result<()> {
    let (tag, name) = id.split_once('|').ok_or(WinError(ERROR_INVALID_PARAMETER))?;
    if tag == "Package" {
        let (pkg, task) = name.split_once('|').ok_or(WinError(ERROR_INVALID_PARAMETER))?;
        if pkg.contains('\\') || task.contains('\\') {
            return Err(WinError(ERROR_INVALID_PARAMETER));
        }
        let k = Key::open_write(Hive::CurrentUser, &format!("{PACKAGES}\\{pkg}\\{task}"))?;
        // 2 = enabled, 1 = disabled by the user.
        return k.set("State", &Value::dword(if enable { 2 } else { 1 }));
    }
    let run = RUN_KEYS.iter().find(|s| s.tag == tag);
    let folder = FOLDERS.iter().find(|f| f.0 == tag);
    let (hive, sub) = match (run, folder) {
        (Some(s), _) => {
            // Never create approval data for something that does not exist.
            Key::open(s.hive, s.run)?.get(name)?.ok_or(WinError(ERROR_FILE_NOT_FOUND))?;
            (s.hive, s.approved)
        }
        (None, Some(f)) => (f.1, "StartupFolder"),
        _ => return Err(WinError(ERROR_INVALID_PARAMETER)),
    };
    Key::create(hive, &format!("{EXPLORER}\\StartupApproved\\{sub}"))?
        .set(name, &approval_value(enable, crate::platform::windows::now_filetime()))
}

/// Impact from the traces Windows records at logon. They are only readable by
/// administrators; without access every entry stays "not measured".
fn measured_impacts() -> Vec<(String, Impact)> {
    let dir = expand_env("%SystemRoot%\\System32\\wdi\\LogFiles\\StartupInfo");
    let newest = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path())))
        .max();
    let Some(bytes) = newest.and_then(|(_, p)| std::fs::read(p).ok()) else { return Vec::new() };
    let text = if bytes.starts_with(&[0xFF, 0xFE]) {
        let u: Vec<u16> = bytes[2..].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&u)
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    };
    parse_impacts(&text)
}

fn parse_impacts(xml: &str) -> Vec<(String, Impact)> {
    let number = |block: &str, tag: &str| {
        let v = block.split(&format!("<{tag}")).nth(1)?.split_once('>')?.1;
        v.split('<').next()?.trim().parse::<u64>().ok()
    };
    xml.split("<Process ")
        .skip(1)
        .filter_map(|b| {
            let name = b.split("Name=\"").nth(1)?.split('"').next()?;
            let disk = number(b, "DiskUsage")?;
            let cpu_us = number(b, "CpuUsage")?;
            // Thresholds documented by Microsoft for Task Manager's startup page.
            let impact = if cpu_us > 1_000_000 || disk > 3 << 20 {
                Impact::High
            } else if cpu_us > 300_000 || disk > 300 << 10 {
                Impact::Medium
            } else {
                Impact::Low
            };
            Some((name.to_ascii_lowercase(), impact))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_format() {
        assert_eq!(approval_value(true, 5).data, [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let d = approval_value(false, 0x0102);
        assert_eq!((d.data[0], d.data[4], d.data[5], d.data.len(), d.kind), (3, 2, 1, 12, 3));
    }

    /// Uses an entry of our own and removes it again.
    #[test]
    fn toggling_is_reversible() {
        let name = format!("RustTaskManager-test-{}", std::process::id());
        let id = format!("HKCU-Run|{name}");
        assert!(set_enabled(&id, false).is_err(), "unknown entries are rejected");
        let run = Key::create(Hive::CurrentUser, RUN_KEYS[0].run).unwrap();
        run.set(&name, &Value::sz("C:\\does-not-exist\\x.exe")).unwrap();
        let find = || list().into_iter().find(|e| e.id == id).unwrap();
        let before = find();
        assert!(before.enabled && before.missing);
        set_enabled(&id, false).unwrap();
        assert!(!find().enabled);
        set_enabled(&id, true).unwrap();
        assert!(find().enabled);
        run.delete(&name).unwrap();
        let path = format!("{EXPLORER}\\StartupApproved\\Run");
        Key::open_write(Hive::CurrentUser, &path).unwrap().delete(&name).unwrap();
    }

    #[test]
    fn impact_thresholds() {
        let x = r#"<StartupData><Process Name="C:\A.exe" PID="1"><DiskUsage Units="bytes">10</DiskUsage>
            <CpuUsage Units="us">2000000</CpuUsage></Process><Process Name="C:\b.exe"><DiskUsage Units="bytes">400000</DiskUsage>
            <CpuUsage Units="us">5</CpuUsage></Process></StartupData>"#;
        assert_eq!(parse_impacts(x), [("c:\\a.exe".into(), Impact::High), ("c:\\b.exe".into(), Impact::Medium)]);
    }

    #[test]
    fn bad_ids_are_rejected() {
        assert!(set_enabled("nonsense", true).is_err());
        assert!(set_enabled("Package|a\\b|c", true).is_err());
        assert!(set_enabled("Other|x", true).is_err());
    }
}
