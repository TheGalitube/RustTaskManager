//! Runs a program as another user (experimental).
//!
//! A normal account goes straight through Windows' own secondary logon. Everything else (the
//! system accounts, other logon types, sessions and desktops) only the system may do. For that a
//! copy with administrator rights sets up a service that performs exactly one start. It is marked
//! for deletion as soon as it runs, so nothing stays behind even if we crash.
//!
//! What will be started is on the command line of the elevated copy and so in the details of the
//! Windows prompt. The password never is: it travels through a pipe only that copy may read.
use crate::platform::windows::logon::{self, Account, DEFAULT_DESKTOP, LogonType, Request};
use crate::platform::windows::pipe::{self, Pipe, Reader};
use crate::platform::windows::registry::{Hive, Key, expand_env};
use crate::platform::windows::secret::{Secret, Wiped};
use crate::platform::windows::{Result, WinError, process, scm, shell, shell::quote, wts};
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_INVALID_PARAMETER};

/// First argument of the elevated copy, followed by the request and the name of a pipe.
pub const HELPER: &str = "--run-as-helper";
/// First argument of the service, followed by the name of a pipe.
pub const SERVICE: &str = "--run-as-service";

/// What the dialog collects.
#[derive(Clone, Debug)]
pub struct Input {
    pub command: String,
    pub account: Account,
    pub kind: LogonType,
    pub admin: bool,
    pub session: u32,
    pub desktop: String,
    pub password: Secret,
}

pub fn run(i: Input) -> Result<()> {
    let r = Request {
        command: resolve(&i.command)?,
        account: i.account,
        kind: i.kind,
        admin: i.admin,
        session: i.session,
        desktop: i.desktop,
    };
    if direct(&r) {
        return logon::start_direct(&r, &i.password).map(drop);
    }
    if process::self_elevated() {
        return through_service(&r, &i.password);
    }
    let pipe = Pipe::create(Reader::Administrators)?;
    let args = to_args(&r).into_iter().chain([pipe.name().to_owned()]).map(|a| quote(&a)).collect::<Vec<_>>();
    let helper = shell::start_self_elevated(&format!("{HELPER} {}", args.join(" ")))?;
    let sent = pipe.send(&helper, i.password.text().as_bytes(), 20_000);
    // If the helper gave up early, its own reason says more than the broken pipe.
    match shell::wait_code(&helper, 60_000)? {
        0 => sent,
        e => Err(WinError(e)),
    }
}

/// Whether Windows can do it without administrator rights.
pub fn direct(r: &Request) -> bool {
    !r.account.built_in()
        && (r.kind == LogonType::NewCredentials
            || r.kind == LogonType::Interactive
                && !r.admin
                && r.session == wts::own_session()
                && r.desktop.eq_ignore_ascii_case(DEFAULT_DESKTOP))
}

fn to_args(r: &Request) -> [String; 6] {
    let account = match &r.account {
        Account::System => "system".to_owned(),
        Account::LocalService => "local-service".to_owned(),
        Account::NetworkService => "network-service".to_owned(),
        Account::User(n) => format!("user:{n}"),
    };
    let admin = if r.admin { "admin" } else { "normal" };
    let kind = r.kind.key().rsplit('.').next().unwrap_or_default();
    [account, kind.into(), admin.into(), r.session.to_string(), r.desktop.clone(), r.command.clone()]
}

fn from_args(a: &[&str]) -> Option<Request> {
    let [account, kind, admin, session, desktop, command] = a else { return None };
    Some(Request {
        account: match *account {
            "system" => Account::System,
            "local-service" => Account::LocalService,
            "network-service" => Account::NetworkService,
            u => Account::User(u.strip_prefix("user:")?.to_owned()),
        },
        kind: LogonType::ALL.into_iter().find(|k| k.key().rsplit('.').next() == Some(kind))?,
        admin: match *admin {
            "admin" => true,
            "normal" => false,
            _ => return None,
        },
        session: session.parse().ok()?,
        desktop: (*desktop).to_owned(),
        command: (*command).to_owned(),
    })
}

fn exit_code(r: Result<()>) -> u32 {
    r.map_or_else(|e| e.0.max(1), |()| 0)
}

fn secret(b: &Wiped<u8>) -> Result<Secret> {
    std::str::from_utf8(&b.0).map(|s| s.to_owned().into()).map_err(|_| WinError(ERROR_INVALID_PARAMETER))
}

/// Entry point of the elevated copy: `args` follow [`HELPER`].
pub fn helper_main(args: &[String]) -> u32 {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let Some((name, request)) = args.split_last() else { return ERROR_INVALID_PARAMETER };
    let Some(r) = from_args(request) else { return ERROR_INVALID_PARAMETER };
    exit_code(pipe::receive(name).and_then(|b| secret(&b)).and_then(|p| through_service(&r, &p)))
}

fn through_service(r: &Request, password: &Secret) -> Result<()> {
    let fields = to_args(r);
    if fields.iter().any(|f| f.contains('\0')) || password.text().contains('\0') {
        return Err(WinError(ERROR_INVALID_PARAMETER));
    }
    let pipe = Pipe::create(Reader::System)?;
    let head = fields.join("\0");
    // Sized in advance: growing would leave a copy of the password behind.
    let mut message = Wiped(Vec::with_capacity(head.len() + 1 + password.text().len()));
    message.0.extend_from_slice(head.as_bytes());
    message.0.push(0);
    message.0.extend_from_slice(password.text().as_bytes());

    let exe = std::env::current_exe().map_err(|_| WinError(ERROR_FILE_NOT_FOUND))?;
    let command = format!("{} {SERVICE} {}", quote(&exe.to_string_lossy()), quote(pipe.name()));
    let name = format!("RustTaskManagerRunAs-{}", &pipe::random_name()?[..8]);
    match scm::run_once(&name, "RustTaskManager: Run as another user (temporary)", &command, |service| {
        pipe.send(service, &message.0, 20_000)
    })? {
        0 => Ok(()),
        e => Err(WinError(e)),
    }
}

/// Entry point of the service: `args` follow [`SERVICE`].
pub fn service_main(args: &[String]) -> u32 {
    let [name] = args else { return ERROR_INVALID_PARAMETER };
    let name = name.clone();
    exit_code(scm::serve_once(move || {
        exit_code(pipe::receive(&name).and_then(|b| {
            let text = secret(&b)?;
            let fields: Vec<&str> = text.text().split('\0').collect();
            let (password, request) = fields.split_last().ok_or(WinError(ERROR_INVALID_PARAMETER))?;
            let r = from_args(request).ok_or(WinError(ERROR_INVALID_PARAMETER))?;
            logon::start_as_system(&r, &Secret::from((*password).to_owned())).map(drop)
        }))
    }))
}

/// Turns what was typed into a full command line with a quoted program.
///
/// Names without a folder are looked up here and not by Windows, which would also look into our
/// own folder and the current one.
fn resolve(command: &str) -> Result<String> {
    let (exe, args) = process::split_command(&expand_env(command.trim()));
    if exe.is_empty() || exe.contains('"') {
        return Err(WinError(ERROR_INVALID_PARAMETER));
    }
    let exe = if exe.contains(['\\', '/', ':']) { PathBuf::from(exe) } else { find(&exe)? };
    let exe = quote(&exe.to_string_lossy());
    Ok(if args.is_empty() { exe } else { format!("{exe} {args}") })
}

fn find(name: &str) -> Result<PathBuf> {
    let file = if Path::new(name).extension().is_some() { name.to_owned() } else { format!("{name}.exe") };
    let windows = PathBuf::from(expand_env("%SystemRoot%"));
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs = [windows.join("System32"), windows].into_iter().chain(std::env::split_paths(&path));
    if let Some(p) = dirs.filter(|d| d.is_absolute()).map(|d| d.join(&file)).find(|p| p.is_file()) {
        return Ok(p);
    }
    // Programs such as browsers register themselves here instead.
    Key::open(Hive::LocalMachine, &format!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\{file}"))
        .ok()
        .and_then(|k| k.string(""))
        .map(|s| PathBuf::from(expand_env(s.trim_matches('"'))))
        .ok_or(WinError(ERROR_FILE_NOT_FOUND))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn request() -> Request {
        Request {
            command: "\"C:\\a b\\x.exe\" /c \"y z\"".into(),
            account: Account::User("PC\\Max".into()),
            kind: LogonType::Interactive,
            admin: false,
            session: wts::own_session(),
            desktop: DEFAULT_DESKTOP.into(),
        }
    }

    #[test]
    fn arguments_roundtrip() {
        for account in Account::BUILT_IN.into_iter().chain([request().account]) {
            for kind in LogonType::ALL {
                let r = Request { account: account.clone(), kind, admin: kind == LogonType::Batch, ..request() };
                let a = to_args(&r);
                assert_eq!(from_args(&a.each_ref().map(String::as_str)), Some(r));
            }
        }
        assert_eq!(from_args(&["root", "interactive", "normal", "1", "d", "c"]), None);
        assert_eq!(from_args(&["system"]), None);
        assert_eq!(helper_main(&[]), ERROR_INVALID_PARAMETER);
    }

    #[test]
    fn only_simple_requests_go_without_administrator() {
        let r = request();
        assert!(direct(&r));
        assert!(!direct(&Request { account: Account::System, ..r.clone() }));
        assert!(!direct(&Request { admin: true, ..r.clone() }));
        assert!(!direct(&Request { session: r.session + 1, ..r.clone() }));
        assert!(!direct(&Request { desktop: "WinSta0\\Winlogon".into(), ..r.clone() }));
        assert!(!direct(&Request { kind: LogonType::Batch, ..r }));
    }

    #[test]
    fn programs_are_found() {
        let r = resolve("cmd /c exit").unwrap().to_lowercase();
        assert!(r.starts_with('"') && r.ends_with("\\system32\\cmd.exe\" /c exit"), "{r}");
        assert_eq!(resolve("\"C:\\a b\\c.exe\" x").unwrap(), "\"C:\\a b\\c.exe\" x");
        assert_eq!(resolve("does-not-exist-rtm"), Err(WinError(ERROR_FILE_NOT_FOUND)));
        assert_eq!(resolve("  "), Err(WinError(ERROR_INVALID_PARAMETER)));
    }

    /// The account does not exist, so no real one can be locked out.
    #[test]
    fn wrong_credentials_are_refused() {
        let i = Input {
            command: "cmd.exe /c exit".into(),
            account: Account::User(".\\rtm-no-such-user".into()),
            kind: LogonType::Interactive,
            admin: false,
            session: wts::own_session(),
            desktop: DEFAULT_DESKTOP.into(),
            password: Secret::from("x".to_owned()),
        };
        assert_eq!(run(i), Err(WinError(1326)));
    }

    /// New credentials only count for the network, so Windows accepts any here: a real start.
    #[test]
    #[ignore = "opens a console window for a moment"]
    fn new_credentials_start_a_program() {
        let file = std::env::temp_dir().join(format!("rtm-run-as-{}.txt", std::process::id()));
        let i = Input {
            command: format!("cmd.exe /c echo ok> \"{}\"", file.display()),
            account: Account::User("NOWHERE\\nobody".into()),
            kind: LogonType::NewCredentials,
            admin: false,
            session: wts::own_session(),
            desktop: DEFAULT_DESKTOP.into(),
            password: Secret::from("x".to_owned()),
        };
        run(i).unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        while !file.exists() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(file.exists());
        std::thread::sleep(Duration::from_millis(200));
        let _ = std::fs::remove_file(file);
    }
}
