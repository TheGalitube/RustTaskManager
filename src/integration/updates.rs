//! Looks for a newer release on GitHub. Runs only when the user asks for it or opted in;
//! it sends nothing but the request itself. A new version is only downloaded and installed
//! after a click, and only if it has exactly the checksum GitHub states for it.
use crate::config::Channel;
use crate::platform::windows::{WinError, process, shell, winhttp};
use serde::Deserialize;
use std::os::windows::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// `owner/name`, taken from `repository` in Cargo.toml.
pub fn repository() -> &'static str {
    env!("CARGO_PKG_REPOSITORY").trim_start_matches("https://github.com/")
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Outcome {
    UpToDate,
    Available {
        version: String,
        url: String,
        setup: Option<Setup>,
    },
    /// The repository has no release for this channel yet.
    NoReleases,
    Failed(String),
}

/// The installer of a release.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Setup {
    pub name: String,
    /// Below `https://github.com`.
    pub path: String,
    pub size: usize,
    pub sha256: String,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: usize,
    /// `sha256:…`, calculated by GitHub.
    #[serde(default)]
    digest: Option<String>,
    browser_download_url: String,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

const MAX_SETUP: usize = 100 << 20;

/// Our installer among the files of a release, if everything about it is as expected.
fn setup_of(r: &Release) -> Option<Setup> {
    let name = format!("RustTaskManager-{}-setup-x64.exe", r.tag_name.trim_start_matches('v'));
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-');
    let a = r.assets.iter().find(|a| a.name == name && name.chars().all(plain))?;
    let sha256 = a.digest.as_ref()?.strip_prefix("sha256:")?.to_ascii_lowercase();
    let path = a.browser_download_url.strip_prefix("https://github.com")?.to_owned();
    let ours = path == format!("/{}/releases/download/{}/{name}", repository(), r.tag_name);
    let valid = sha256.len() == 64 && sha256.chars().all(|c| c.is_ascii_hexdigit()) && a.size <= MAX_SETUP;
    (ours && valid).then_some(Setup { name, path, size: a.size, sha256 })
}

/// `v1.2.3-beta.4` → `(1, 2, 3, 4)`; a final version sorts after all its pre-releases.
fn parse_version(s: &str) -> Option<(u32, u32, u32, u32)> {
    let s = s.trim_start_matches(['v', 'V']);
    let s = s.split('+').next()?;
    let (core, pre) = s.split_once('-').map_or((s, None), |(c, p)| (c, Some(p)));
    let mut n = core.split('.').map(|p| p.parse::<u32>().ok());
    let v = (n.next()??, n.next()??, n.next()??);
    if n.next().is_some() {
        return None;
    }
    let pre = pre.map_or(u32::MAX, |p| p.rsplit('.').next().and_then(|d| d.parse().ok()).unwrap_or(0));
    Some((v.0, v.1, v.2, pre))
}

fn pick(body: &[u8], channel: Channel, current: &str) -> Outcome {
    let Ok(list) = serde_json::from_slice::<Vec<Release>>(body) else {
        return Outcome::Failed("unexpected response".into());
    };
    let best = list
        .into_iter()
        // Beta users also get stable releases, so they are never left behind.
        .filter(|r| !r.draft && (channel == Channel::Beta || !r.prerelease))
        .filter_map(|r| Some((parse_version(&r.tag_name)?, r)))
        .max_by_key(|(v, _)| *v);
    match best {
        None => Outcome::NoReleases,
        Some((v, r)) if Some(v) > parse_version(current) && r.html_url.starts_with("https://github.com/") => {
            let setup = setup_of(&r);
            Outcome::Available { version: r.tag_name, url: r.html_url, setup }
        }
        Some(_) => Outcome::UpToDate,
    }
}

pub fn check(channel: Channel) -> Outcome {
    check_as(channel, VERSION)
}

fn check_as(channel: Channel, current: &str) -> Outcome {
    match winhttp::get("api.github.com", &format!("/repos/{}/releases?per_page=30", repository())) {
        Ok((200, body)) => pick(&body, channel, current),
        Ok((404, _)) => Outcome::NoReleases,
        Ok((code, _)) => Outcome::Failed(format!("HTTP {code}")),
        Err(e) => Outcome::Failed(e.to_string()),
    }
}

/// Shared with the interface while an update runs: percent, then [`CONFIRM`].
#[derive(Default)]
pub struct Progress(AtomicU32);

pub const CONFIRM: u32 = 101;

impl Progress {
    /// `None` once the download is complete and the installer waits for administrator rights.
    pub fn percent(&self) -> Option<u32> {
        Some(self.0.load(Relaxed)).filter(|p| *p < CONFIRM)
    }

    pub fn set(&self, v: u32, notify: &dyn Fn()) {
        if self.0.swap(v, Relaxed) != v {
            notify();
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum InstallError {
    Http(u32),
    /// Size or checksum differ from what GitHub states.
    Damaged,
    Windows(WinError),
    /// The user did not grant administrator rights or closed the installer.
    Cancelled,
}

impl From<WinError> for InstallError {
    fn from(e: WinError) -> Self {
        if e == WinError::CANCELLED { Self::Cancelled } else { Self::Windows(e) }
    }
}

impl From<std::io::Error> for InstallError {
    fn from(e: std::io::Error) -> Self {
        Self::Windows(WinError(e.raw_os_error().unwrap_or(0) as u32))
    }
}

fn sha256(data: &[u8]) -> String {
    let mut out = [0u8; 32];
    let len = u32::try_from(data.len()).unwrap_or(0);
    let status =
        unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, std::ptr::null(), 0, data.as_ptr(), len, out.as_mut_ptr(), 32) };
    // An empty text never equals a checksum.
    if status != 0 { String::new() } else { out.iter().map(|b| format!("{b:02x}")).collect() }
}

fn matches(setup: &Setup, data: &[u8]) -> bool {
    data.len() == setup.size && sha256(data) == setup.sha256
}

/// Downloads the installer and returns it opened, so that nobody can exchange the checked file.
fn download(setup: &Setup, progress: &dyn Fn(u32)) -> Result<(PathBuf, std::fs::File), InstallError> {
    let percent = |n: usize| progress((n * 100 / setup.size.max(1)).min(100) as u32);
    let (code, body) = winhttp::get_with("github.com", &setup.path, setup.size, percent)?;
    if code != 200 {
        return Err(InstallError::Http(code));
    }
    if !matches(setup, &body) {
        return Err(InstallError::Damaged);
    }
    let dir = std::env::temp_dir().join("RustTaskManager-update");
    std::fs::create_dir_all(&dir)?;
    // The installer of the previous update; it was still running when we exited.
    for old in std::fs::read_dir(&dir)?.flatten() {
        let name = old.file_name().to_string_lossy().into_owned();
        if name.starts_with("RustTaskManager-") && name.ends_with("-setup-x64.exe") {
            let _ = std::fs::remove_file(old.path());
        }
    }
    let path = dir.join(&setup.name);
    std::fs::write(&path, &body)?;
    // From here on others may read, but not change, rename or delete it. What counts is what is
    // in the file now, so it is checked again.
    let mut file = std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(&path)?;
    let mut again = Vec::with_capacity(body.len());
    std::io::Read::read_to_end(&mut file, &mut again)?;
    if !matches(setup, &again) {
        return Err(InstallError::Damaged);
    }
    Ok((path, file))
}

/// Downloads and starts the installer. `Ok` means that it has its rights and now waits for this
/// program to exit; it starts the new version afterwards.
pub fn install(setup: &Setup, progress: &Progress, notify: &dyn Fn()) -> Result<(), InstallError> {
    let (path, file) = download(setup, &|p| progress.set(p, notify))?;
    progress.set(CONFIRM, notify);
    let r = run_setup(&path);
    drop(file);
    if r.is_err() {
        let _ = std::fs::remove_file(&path);
    }
    r
}

/// The installer asks for administrator rights itself. Started elevated by us, it could not
/// start the new version with the normal rights of the user.
fn run_setup(path: &std::path::Path) -> Result<(), InstallError> {
    let p = shell::start(&path.to_string_lossy(), "/SILENT /NORESTART /UPDATE=1")?.ok_or(InstallError::Cancelled)?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(180) {
        if process::named_mutex_exists("RustTaskManager.Updating") {
            return Ok(());
        }
        if process::has_exited(&p) {
            return Err(InstallError::Cancelled);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(InstallError::Cancelled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_order() {
        let v = |s| parse_version(s).unwrap();
        assert!(v("v1.0.0") > v("1.0.0-beta.9"));
        assert!(v("1.0.0-beta.10") > v("1.0.0-beta.9"));
        assert!(v("1.10.0") > v("1.9.9"));
        assert!(parse_version("nightly").is_none() && parse_version("1.2").is_none());
    }

    #[test]
    fn channel_filter() {
        let j = br#"[
            {"tag_name":"v0.3.0-beta.1","html_url":"https://github.com/a/b/1","prerelease":true},
            {"tag_name":"v0.2.0","html_url":"https://github.com/a/b/2"},
            {"tag_name":"v9.0.0","html_url":"https://github.com/a/b/3","draft":true}]"#;
        let is = |c, cur| match pick(j, c, cur) {
            Outcome::Available { version, .. } => version,
            o => format!("{o:?}"),
        };
        assert_eq!(is(Channel::Stable, "0.1.0"), "v0.2.0");
        assert_eq!(is(Channel::Beta, "0.1.0"), "v0.3.0-beta.1");
        assert_eq!(is(Channel::Stable, "0.2.0"), "UpToDate");
        assert_eq!(pick(b"[]", Channel::Beta, "0.1.0"), Outcome::NoReleases);
        assert!(matches!(pick(b"{", Channel::Beta, "0.1.0"), Outcome::Failed(_)));
    }

    #[test]
    fn only_our_installer_with_a_checksum_is_accepted() {
        let repo = repository();
        let sum = "0123456789abcdef".repeat(4);
        let find = |name: &str, digest: &str, url: &str| {
            let j = format!(
                r#"[{{"tag_name":"v9.0.0","html_url":"https://github.com/x","assets":[{{"name":"{name}","size":5,
                "digest":"{digest}","browser_download_url":"{url}"}}]}}]"#
            );
            match pick(j.as_bytes(), Channel::Stable, "0.1.0") {
                Outcome::Available { setup, .. } => setup,
                o => panic!("{o:?}"),
            }
        };
        let name = "RustTaskManager-9.0.0-setup-x64.exe";
        let url = format!("https://github.com/{repo}/releases/download/v9.0.0/{name}");
        let digest = format!("sha256:{sum}");
        let s = find(name, &digest, &url).unwrap();
        assert_eq!((s.size, &*s.sha256), (5, &*sum));
        assert_eq!(find("other.exe", &digest, &url), None);
        assert_eq!(find(name, "sha256:123", &url), None);
        assert_eq!(find(name, "", &url), None);
        assert_eq!(find(name, &digest, &url.replace("https", "http")), None);
        assert_eq!(find(name, &digest, &url.replace("github.com", "github.com.evil.example")), None);
        assert_eq!(find(name, &digest, &url.replace(repo, "someone/else")), None);
    }

    #[test]
    fn damaged_downloads_are_noticed() {
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let s = Setup { name: "x".into(), path: "/".into(), size: 3, sha256: sha256(b"abc") };
        assert!(matches(&s, b"abc") && !matches(&s, b"abd") && !matches(&s, b"abcd"));
    }

    #[test]
    #[ignore = "needs the internet; run with --ignored"]
    fn real_installer_downloads_and_stays_locked() {
        let o = check_as(Channel::Beta, "0.0.1");
        let Outcome::Available { setup: Some(s), .. } = o else { panic!("{o:?}") };
        let last = AtomicU32::new(0);
        let (path, file) = download(&s, &|p| last.store(p, Relaxed)).unwrap();
        assert_eq!(last.load(Relaxed), 100);
        assert!(std::fs::write(&path, b"x").is_err() && std::fs::remove_file(&path).is_err());
        drop(file);
        std::fs::remove_file(path).unwrap();
        let wrong = Setup { sha256: "0".repeat(64), ..s };
        assert_eq!(download(&wrong, &|_| ()).map(drop), Err(InstallError::Damaged));
    }

    #[test]
    #[ignore = "needs the internet; run with --ignored"]
    fn real_repository_answers() {
        for c in [Channel::Stable, Channel::Beta] {
            let r = check(c);
            println!("{c:?}: {r:?}");
            assert!(!matches!(r, Outcome::Failed(_)));
        }
    }
}
