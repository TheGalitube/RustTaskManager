//! Per-process inspection and actions.
//!
//! Every action takes a [`ProcKey`] (PID + creation time) and verifies it on the *same handle*
//! that is then used for the action, so a reused PID can never be hit.
use super::{AlignedBuf, Handle, Result, WinError, check, from_wide, wide};
use windows_sys::Wdk::System::Threading::NtQueryInformationProcess;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::System::SystemInformation::{
    IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_ARM64, IMAGE_FILE_MACHINE_ARMNT, IMAGE_FILE_MACHINE_I386,
};
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, GetShellWindow, GetWindowThreadProcessId,
};

/// Identity of a process: a PID alone may be reused after exit.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, PartialOrd, Ord)]
pub struct ProcKey {
    pub pid: u32,
    pub create_time: i64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, PartialOrd, Ord)]
pub enum Arch {
    #[default]
    Unknown,
    X86,
    X64,
    Arm,
    Arm64,
}

impl Arch {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unknown => "",
            Self::X86 => "x86",
            Self::X64 => "x64",
            Self::Arm => "ARM",
            Self::Arm64 => "ARM64",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Priority {
    Realtime,
    High,
    AboveNormal,
    Normal,
    BelowNormal,
    Idle,
}

impl Priority {
    pub const ALL: [Self; 6] =
        [Self::Realtime, Self::High, Self::AboveNormal, Self::Normal, Self::BelowNormal, Self::Idle];

    fn class(self) -> u32 {
        match self {
            Self::Realtime => REALTIME_PRIORITY_CLASS,
            Self::High => HIGH_PRIORITY_CLASS,
            Self::AboveNormal => ABOVE_NORMAL_PRIORITY_CLASS,
            Self::Normal => NORMAL_PRIORITY_CLASS,
            Self::BelowNormal => BELOW_NORMAL_PRIORITY_CLASS,
            Self::Idle => IDLE_PRIORITY_CLASS,
        }
    }

    pub fn from_base(base: i32) -> Self {
        match base {
            16.. => Self::Realtime,
            11..=15 => Self::High,
            9..=10 => Self::AboveNormal,
            7..=8 => Self::Normal,
            5..=6 => Self::BelowNormal,
            _ => Self::Idle,
        }
    }

    /// Translation key.
    pub fn key(self) -> &'static str {
        match self {
            Self::Realtime => "prio.realtime",
            Self::High => "prio.high",
            Self::AboveNormal => "prio.above",
            Self::Normal => "prio.normal",
            Self::BelowNormal => "prio.below",
            Self::Idle => "prio.idle",
        }
    }
}

/// Opens a process and checks that it is still the one `key` describes.
pub fn open_verified(key: ProcKey, access: u32) -> Result<Handle> {
    let h = Handle::new(unsafe { OpenProcess(access | PROCESS_QUERY_LIMITED_INFORMATION, 0, key.pid) })?;
    if creation_time(&h)? == key.create_time { Ok(h) } else { Err(WinError(ERROR_NOT_FOUND)) }
}

fn creation_time(h: &Handle) -> Result<i64> {
    unsafe {
        let mut t: [FILETIME; 4] = std::mem::zeroed();
        let [c, e, k, u] = &mut t;
        check(GetProcessTimes(h.raw(), c, e, k, u))?;
        Ok((i64::from(c.dwHighDateTime) << 32) | i64::from(c.dwLowDateTime))
    }
}

/// Key of a running process given only its PID (used for freshly started children).
pub fn key_of(pid: u32) -> Result<ProcKey> {
    let h = Handle::new(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })?;
    Ok(ProcKey { pid, create_time: creation_time(&h)? })
}

/// Processes whose termination takes Windows down with them, even if not flagged critical.
const PROTECTED_NAMES: [&str; 12] = [
    "system",
    "registry",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "lsaiso.exe",
    "memory compression",
    "secure system",
    "system idle process",
];

pub fn is_protected_name(name: &str) -> bool {
    PROTECTED_NAMES.iter().any(|p| name.eq_ignore_ascii_case(p))
}

fn is_critical(h: &Handle) -> bool {
    let mut c = 0;
    unsafe { IsProcessCritical(h.raw(), &mut c) != 0 && c != 0 }
}

/// Ends a process. Critical system processes are refused with `ERROR_ACCESS_DISABLED_BY_POLICY`.
pub fn terminate(key: ProcKey) -> Result<()> {
    if key.pid <= 4 {
        return Err(WinError(ERROR_ACCESS_DISABLED_BY_POLICY));
    }
    let h = open_verified(key, PROCESS_TERMINATE)?;
    if is_critical(&h) || image_path(&h).is_some_and(|p| is_system_critical_path(&p)) {
        return Err(WinError(ERROR_ACCESS_DISABLED_BY_POLICY));
    }
    check(unsafe { TerminateProcess(h.raw(), 1) })
}

fn is_system_critical_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.contains("\\windows\\system32\\") && lower.rsplit('\\').next().is_some_and(is_protected_name)
}

/// Waits for a process to exit, up to `ms`.
pub fn wait_exit(key: ProcKey, ms: u32) -> bool {
    match open_verified(key, PROCESS_SYNCHRONIZE) {
        Ok(h) => unsafe { WaitForSingleObject(h.raw(), ms) == WAIT_OBJECT_0 },
        Err(_) => true,
    }
}

pub fn set_priority(key: ProcKey, p: Priority) -> Result<()> {
    let h = open_verified(key, PROCESS_SET_INFORMATION)?;
    check(unsafe { SetPriorityClass(h.raw(), p.class()) })
}

/// `(process mask, system mask)`
pub fn affinity(key: ProcKey) -> Result<(usize, usize)> {
    let h = open_verified(key, 0)?;
    let (mut p, mut s) = (0, 0);
    check(unsafe { GetProcessAffinityMask(h.raw(), &mut p, &mut s) })?;
    Ok((p, s))
}

pub fn set_affinity(key: ProcKey, mask: usize) -> Result<()> {
    let h = open_verified(key, PROCESS_SET_INFORMATION)?;
    check(unsafe { SetProcessAffinityMask(h.raw(), mask) })
}

/// Efficiency mode as Task Manager defines it: EcoQoS plus idle priority.
pub fn set_efficiency(key: ProcKey, on: bool) -> Result<()> {
    let h = open_verified(key, PROCESS_SET_INFORMATION)?;
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: if on { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
    };
    unsafe {
        check(SetProcessInformation(
            h.raw(),
            ProcessPowerThrottling,
            (&raw const state).cast(),
            size_of_val(&state) as u32,
        ))?;
        check(SetPriorityClass(h.raw(), if on { IDLE_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS }))
    }
}

/// `None` when the process cannot be queried.
pub fn efficiency(pid: u32) -> Option<bool> {
    let h = Handle::new(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) }).ok()?;
    let mut s: PROCESS_POWER_THROTTLING_STATE = unsafe { std::mem::zeroed() };
    s.Version = PROCESS_POWER_THROTTLING_CURRENT_VERSION;
    let ok =
        unsafe { GetProcessInformation(h.raw(), ProcessPowerThrottling, (&raw mut s).cast(), size_of_val(&s) as u32) };
    let bit = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;
    (ok != 0).then_some(s.ControlMask & bit != 0 && s.StateMask & bit != 0)
}

pub fn image_path(h: &Handle) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(h.raw(), 0, buf.as_mut_ptr(), &mut len) };
    (ok != 0).then(|| String::from_utf16_lossy(&buf[..len as usize]))
}

fn command_line(h: &Handle) -> Option<String> {
    const PROCESS_COMMAND_LINE_INFORMATION: i32 = 60;
    let mut need = 0u32;
    unsafe {
        NtQueryInformationProcess(h.raw(), PROCESS_COMMAND_LINE_INFORMATION, std::ptr::null_mut(), 0, &mut need);
        if need == 0 || need > 1 << 20 {
            return None;
        }
        let mut buf = AlignedBuf::with_bytes(need as usize);
        let st = NtQueryInformationProcess(
            h.raw(),
            PROCESS_COMMAND_LINE_INFORMATION,
            buf.as_mut_ptr(),
            buf.len() as u32,
            &mut need,
        );
        if st < 0 {
            return None;
        }
        let u = &*buf.as_ptr::<UNICODE_STRING>();
        if u.Buffer.is_null() {
            return Some(String::new());
        }
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(u.Buffer, u.Length as usize / 2)))
    }
}

fn arch(h: &Handle) -> Arch {
    let (mut proc, mut native) = (0, 0);
    if unsafe { IsWow64Process2(h.raw(), &mut proc, &mut native) } == 0 {
        return Arch::Unknown;
    }
    // `proc` is 0 for processes that do not run under WOW64.
    match if proc == 0 { native } else { proc } {
        IMAGE_FILE_MACHINE_I386 => Arch::X86,
        IMAGE_FILE_MACHINE_AMD64 => Arch::X64,
        IMAGE_FILE_MACHINE_ARMNT => Arch::Arm,
        IMAGE_FILE_MACHINE_ARM64 => Arch::Arm64,
        _ => Arch::Unknown,
    }
}

fn token_info(token: &Handle, class: TOKEN_INFORMATION_CLASS) -> Option<AlignedBuf> {
    let mut need = 0;
    unsafe {
        GetTokenInformation(token.raw(), class, std::ptr::null_mut(), 0, &mut need);
        if need == 0 {
            return None;
        }
        let mut buf = AlignedBuf::with_bytes(need as usize);
        // Fixed-size classes insist on the exact length, so do not pass the rounded-up one.
        let len = need;
        (GetTokenInformation(token.raw(), class, buf.as_mut_ptr(), len, &mut need) != 0).then_some(buf)
    }
}

/// Account name for a SID, `DOMAIN\user` reduced to `user`.
fn sid_name(sid: PSID) -> Option<String> {
    let (mut name, mut domain) = ([0u16; 256], [0u16; 256]);
    let (mut nl, mut dl, mut usage) = (256, 256, 0);
    let ok = unsafe {
        LookupAccountSidW(std::ptr::null(), sid, name.as_mut_ptr(), &mut nl, domain.as_mut_ptr(), &mut dl, &mut usage)
    };
    (ok != 0).then(|| from_wide(&name))
}

/// Is the current process running elevated?
pub fn self_elevated() -> bool {
    let mut t = std::ptr::null_mut();
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t) };
    Handle::new(t).ok().and_then(|t| elevation(&t)).unwrap_or(false)
}

fn elevation(token: &Handle) -> Option<bool> {
    let b = token_info(token, TokenElevation)?;
    Some(unsafe { (*b.as_ptr::<TOKEN_ELEVATION>()).TokenIsElevated != 0 })
}

/// Facts about a process that never change while it runs.
#[derive(Clone, Default, Debug)]
pub struct StaticInfo {
    pub path: Option<String>,
    pub command_line: Option<String>,
    pub user: Option<String>,
    pub elevated: Option<bool>,
    pub arch: Arch,
    pub critical: bool,
    /// Package family name for packaged (Store) apps.
    pub package: Option<String>,
}

pub fn static_info(key: ProcKey) -> StaticInfo {
    let mut info = StaticInfo::default();
    if let Ok(h) = open_verified(key, 0) {
        info.path = image_path(&h);
        info.command_line = command_line(&h).filter(|s| !s.is_empty());
        info.arch = arch(&h);
        info.critical = is_critical(&h);
        info.package = package_family(&h);
        let mut t = std::ptr::null_mut();
        if unsafe { OpenProcessToken(h.raw(), TOKEN_QUERY, &mut t) } != 0
            && let Ok(token) = Handle::new(t)
        {
            info.elevated = elevation(&token);
            info.user =
                token_info(&token, TokenUser).and_then(|b| sid_name(unsafe { (*b.as_ptr::<TOKEN_USER>()).User.Sid }));
        }
    }
    if info.path.is_none() {
        info.path = super::nt::image_path_nt(key.pid).and_then(|p| dos_path(&p));
    }
    info
}

fn package_family(h: &Handle) -> Option<String> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetPackageFamilyName(process: HANDLE, len: *mut u32, name: *mut u16) -> u32;
    }
    let mut buf = [0u16; 256];
    let mut len = buf.len() as u32;
    (unsafe { GetPackageFamilyName(h.raw(), &mut len, buf.as_mut_ptr()) } == 0).then(|| from_wide(&buf))
}

/// `\Device\HarddiskVolume3\x` → `C:\x`
pub fn dos_path(nt: &str) -> Option<String> {
    use windows_sys::Win32::Storage::FileSystem::{GetLogicalDrives, QueryDosDeviceW};
    if !nt.starts_with("\\Device\\") {
        return Some(nt.replacen("\\SystemRoot", &super::registry::expand_env("%SystemRoot%"), 1));
    }
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8).filter(|i| mask & (1 << i) != 0).find_map(|i| {
        let drive = format!("{}:", (b'A' + i) as char);
        let mut buf = [0u16; 512];
        let n = unsafe { QueryDosDeviceW(wide(&drive).as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
        let dev = from_wide(&buf);
        let rest = (n > 0).then(|| nt.strip_prefix(dev.as_str())).flatten()?;
        rest.starts_with('\\').then(|| format!("{drive}{rest}"))
    })
}

/// Starts a program without a shell. `cmdline` is passed through unchanged.
pub fn spawn(cmdline: &str, dir: Option<&str>) -> Result<u32> {
    let mut cmd = wide(cmdline);
    let dir = dir.map(wide);
    unsafe {
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = size_of::<STARTUPINFOW>() as u32;
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        check(CreateProcessW(
            std::ptr::null(),
            cmd.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            CREATE_UNICODE_ENVIRONMENT,
            std::ptr::null(),
            dir.as_ref().map_or(std::ptr::null(), |d| d.as_ptr()),
            &si,
            &mut pi,
        ))?;
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        Ok(pi.dwProcessId)
    }
}

/// Writes a full memory dump, like Task Manager's "Create memory dump file".
pub fn create_dump(key: ProcKey, file: &std::path::Path) -> Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::Diagnostics::Debug::{
        MiniDumpWithFullMemory, MiniDumpWithHandleData, MiniDumpWithThreadInfo, MiniDumpWriteDump,
    };
    let h = open_verified(key, PROCESS_QUERY_INFORMATION | PROCESS_VM_READ | PROCESS_DUP_HANDLE)?;
    let f = std::fs::File::create(file).map_err(|e| WinError(e.raw_os_error().unwrap_or(1) as u32))?;
    let r = check(unsafe {
        MiniDumpWriteDump(
            h.raw(),
            key.pid,
            f.as_raw_handle(),
            MiniDumpWithFullMemory | MiniDumpWithHandleData | MiniDumpWithThreadInfo,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
        )
    });
    if r.is_err() {
        drop(f);
        let _ = std::fs::remove_file(file);
    }
    r
}

/// Name of the signed-in user running this process.
pub fn current_user() -> String {
    let mut t = std::ptr::null_mut();
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t) };
    Handle::new(t)
        .ok()
        .and_then(|t| token_info(&t, TokenUser))
        .and_then(|b| sid_name(unsafe { (*b.as_ptr::<TOKEN_USER>()).User.Sid }))
        .unwrap_or_default()
}

/// Starts a program with the rights of the desktop (Explorer) instead of our own, higher ones.
pub fn spawn_like_desktop(cmdline: &str) -> Result<Handle> {
    let mut cmd = wide(cmdline);
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(GetShellWindow(), &mut pid);
        let shell = Handle::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid))?;
        let mut raw = std::ptr::null_mut();
        check(OpenProcessToken(shell.raw(), TOKEN_DUPLICATE, &mut raw))?;
        let own = Handle::new(raw)?;
        let access =
            TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY | TOKEN_DUPLICATE | TOKEN_ADJUST_DEFAULT | TOKEN_ADJUST_SESSIONID;
        let mut raw = std::ptr::null_mut();
        check(DuplicateTokenEx(own.raw(), access, std::ptr::null(), SecurityImpersonation, TokenPrimary, &mut raw))?;
        let token = Handle::new(raw)?;
        // The program it opens may come to the front, as if we had started it ourselves.
        AllowSetForegroundWindow(ASFW_ANY);
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = size_of::<STARTUPINFOW>() as u32;
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        check(CreateProcessWithTokenW(
            token.raw(),
            0,
            std::ptr::null(),
            cmd.as_mut_ptr(),
            0,
            std::ptr::null(),
            std::ptr::null(),
            &si,
            &mut pi,
        ))?;
        CloseHandle(pi.hThread);
        Handle::new(pi.hProcess)
    }
}

/// Splits a command line into the executable and its arguments, honouring quotes.
pub fn split_command(cmd: &str) -> (String, String) {
    let cmd = cmd.trim();
    if let Some(rest) = cmd.strip_prefix('"') {
        let (exe, args) = rest.split_once('"').unwrap_or((rest, ""));
        return (exe.to_owned(), args.trim().to_owned());
    }
    // Unquoted paths may contain spaces: extend up to a known executable extension.
    let lower = cmd.to_ascii_lowercase();
    for ext in [".exe", ".com", ".bat", ".cmd", ".scr", ".msc", ".lnk"] {
        if let Some(i) = lower.find(ext) {
            let end = i + ext.len();
            if lower[end..].is_empty() || lower[end..].starts_with(' ') {
                return (cmd[..end].to_owned(), cmd[end..].trim().to_owned());
            }
        }
    }
    let (exe, args) = cmd.split_once(' ').unwrap_or((cmd, ""));
    (exe.to_owned(), args.trim().to_owned())
}

/// Name of the mutex that tells the installer the program is running (`AppMutex`).
const RUNNING_MUTEX: &str = "RustTaskManager.Running";

/// The mutex exists until the process ends.
pub fn announce_running() {
    unsafe { CreateMutexW(std::ptr::null(), 0, wide(RUNNING_MUTEX).as_ptr()) };
}

/// Also true if the object belongs to an elevated program and may not be opened.
pub fn named_mutex_exists(name: &str) -> bool {
    match Handle::new(unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, wide(name).as_ptr()) }) {
        Ok(_) => true,
        Err(e) => e == WinError::ACCESS_DENIED,
    }
}

pub fn has_exited(h: &Handle) -> bool {
    unsafe { WaitForSingleObject(h.raw(), 0) == WAIT_OBJECT_0 }
}

/// Of the whole computer. The standard library would only count those this process may use.
pub fn logical_processors() -> u32 {
    unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) }.max(1)
}

/// Lets command line output appear in the terminal that started this windowed program.
/// Redirected output is left as it is.
pub fn attach_parent_console() {
    use windows_sys::Win32::System::Console::*;
    unsafe {
        if GetStdHandle(STD_OUTPUT_HANDLE).is_null() {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

/// Kernel plus user time of this process in 100 ns units.
pub fn own_cpu_time() -> i64 {
    let mut t = [windows_sys::Win32::Foundation::FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
    let [a, b, k, u] = &mut t;
    unsafe { GetProcessTimes(GetCurrentProcess(), a, b, k, u) };
    let v =
        |f: &windows_sys::Win32::Foundation::FILETIME| i64::from(f.dwHighDateTime) << 32 | i64::from(f.dwLowDateTime);
    v(&t[2]) + v(&t[3])
}

pub fn own_handle_count() -> u32 {
    let mut n = 0;
    unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut n) };
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A harmless child process owned by the test.
    struct Child(ProcKey);
    impl Child {
        fn new() -> Self {
            let sys = super::super::registry::expand_env("%SystemRoot%\\System32\\ping.exe");
            let pid = spawn(&format!("\"{sys}\" -n 60 127.0.0.1"), None).unwrap();
            Self(key_of(pid).unwrap())
        }
    }
    impl Drop for Child {
        fn drop(&mut self) {
            let _ = terminate(self.0);
        }
    }

    #[test]
    fn terminate_own_child() {
        let c = Child::new();
        terminate(c.0).unwrap();
        assert!(wait_exit(c.0, 3000));
    }

    #[test]
    fn wrong_creation_time_is_rejected() {
        let c = Child::new();
        let forged = ProcKey { create_time: c.0.create_time + 1, ..c.0 };
        assert_eq!(terminate(forged), Err(WinError(ERROR_NOT_FOUND)));
        assert_eq!(set_priority(forged, Priority::Idle), Err(WinError(ERROR_NOT_FOUND)));
        assert!(open_verified(c.0, 0).is_ok(), "child must have survived");
    }

    #[test]
    fn priority_affinity_efficiency() {
        let c = Child::new();
        set_priority(c.0, Priority::BelowNormal).unwrap();
        let h = open_verified(c.0, 0).unwrap();
        assert_eq!(unsafe { GetPriorityClass(h.raw()) }, BELOW_NORMAL_PRIORITY_CLASS);
        let (_, system) = affinity(c.0).unwrap();
        set_affinity(c.0, 1).unwrap();
        assert_eq!(affinity(c.0).unwrap(), (1, system));
        set_efficiency(c.0, true).unwrap();
        assert_eq!(efficiency(c.0.pid), Some(true));
        set_efficiency(c.0, false).unwrap();
        assert_eq!(efficiency(c.0.pid), Some(false));
    }

    #[test]
    fn system_processes_are_refused() {
        assert_eq!(terminate(ProcKey { pid: 4, create_time: 0 }), Err(WinError(ERROR_ACCESS_DISABLED_BY_POLICY)));
        assert!(is_protected_name("CSRSS.exe"));
        assert!(!is_protected_name("notepad.exe"));
        assert!(is_system_critical_path("C:\\Windows\\System32\\lsass.exe"));
        assert!(!is_system_critical_path("C:\\Users\\x\\lsass.exe"));
    }

    #[test]
    fn static_info_of_child() {
        let c = Child::new();
        let i = static_info(c.0);
        assert!(i.path.unwrap().to_ascii_lowercase().ends_with("ping.exe"));
        assert!(i.command_line.unwrap().contains("-n 60"));
        assert_eq!(i.user.unwrap(), current_user());
        assert_eq!(i.elevated, Some(self_elevated()));
        assert_ne!(i.arch, Arch::Unknown);
        assert!(!i.critical);
    }

    #[test]
    fn splits_commands() {
        let s = |c| split_command(c);
        assert_eq!(s("\"C:\\a b\\x.exe\" /q"), ("C:\\a b\\x.exe".into(), "/q".into()));
        assert_eq!(s("C:\\Program Files\\x.exe -m 1"), ("C:\\Program Files\\x.exe".into(), "-m 1".into()));
        assert_eq!(s("calc"), ("calc".into(), String::new()));
        assert_eq!(s("cmd /c dir"), ("cmd".into(), "/c dir".into()));
    }

    /// Only means something from an elevated prompt, where the child must have fewer rights.
    #[test]
    #[ignore = "needs administrator rights"]
    fn desktop_rights_are_lower() {
        assert!(self_elevated());
        let h = spawn_like_desktop("cmd.exe /c ping -n 3 127.0.0.1 >nul").unwrap();
        let mut raw = std::ptr::null_mut();
        check(unsafe { OpenProcessToken(h.raw(), TOKEN_QUERY, &mut raw) }).unwrap();
        assert_eq!(elevation(&Handle::new(raw).unwrap()), Some(false));
    }
}
