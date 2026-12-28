//! Accounts, and programs that run as one of them.
use super::secret::Secret;
use super::{AlignedBuf, Handle, Result, WinError, check, from_pwstr, from_wide, wide, wts};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::NetworkManagement::NetManagement::*;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
use windows_sys::Win32::System::RemoteDesktop::WTSQueryUserToken;
use windows_sys::Win32::System::StationsAndDesktops::{EnumDesktopsW, GetProcessWindowStation};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::*;

pub const DEFAULT_DESKTOP: &str = "WinSta0\\Default";

// Documented, but missing in the import libraries and in windows-sys.
#[link(name = "advapi32", kind = "raw-dylib")]
unsafe extern "system" {
    fn LogonUserExExW(
        user: *const u16,
        domain: *const u16,
        password: *const u16,
        kind: u32,
        provider: u32,
        groups: *const TOKEN_GROUPS,
        token: *mut HANDLE,
        logon_sid: *mut PSID,
        profile: *mut *mut core::ffi::c_void,
        profile_len: *mut u32,
        quotas: *mut core::ffi::c_void,
    ) -> i32;
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Account {
    System,
    LocalService,
    NetworkService,
    /// `name`, `DOMAIN\name` or `name@domain`.
    User(String),
}

impl Account {
    pub const BUILT_IN: [Self; 3] = [Self::System, Self::LocalService, Self::NetworkService];

    fn well_known(&self) -> Option<(WELL_KNOWN_SID_TYPE, &'static str)> {
        match self {
            Self::System => Some((WinLocalSystemSid, "SYSTEM")),
            Self::LocalService => Some((WinLocalServiceSid, "LOCAL SERVICE")),
            Self::NetworkService => Some((WinNetworkServiceSid, "NETWORK SERVICE")),
            Self::User(_) => None,
        }
    }

    pub fn built_in(&self) -> bool {
        self.well_known().is_some()
    }

    /// The name Windows shows, which depends on its language.
    pub fn name(&self) -> String {
        static NAMES: std::sync::OnceLock<[String; 3]> = std::sync::OnceLock::new();
        let names = NAMES.get_or_init(|| {
            Self::BUILT_IN.map(|a| {
                let (sid, english) = a.well_known().expect("built-in");
                well_known_name(sid).unwrap_or_else(|| format!("NT AUTHORITY\\{english}"))
            })
        });
        match self {
            Self::User(n) => n.clone(),
            Self::System => names[0].clone(),
            Self::LocalService => names[1].clone(),
            Self::NetworkService => names[2].clone(),
        }
    }

    /// Understands the localised and the English names of the built-in accounts.
    pub fn parse(text: &str) -> Self {
        let text = text.trim();
        let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
        for a in Self::BUILT_IN {
            let (_, english) = a.well_known().expect("built-in");
            let local = a.name();
            let short = local.rsplit('\\').next().unwrap_or(&local);
            if [&local, short, english, &format!("NT AUTHORITY\\{english}")].iter().any(|n| same(n, text)) {
                return a;
            }
        }
        Self::User(text.to_owned())
    }
}

fn well_known_name(kind: WELL_KNOWN_SID_TYPE) -> Option<String> {
    unsafe {
        let mut sid = AlignedBuf::with_bytes(SECURITY_MAX_SID_SIZE as usize);
        let mut n = SECURITY_MAX_SID_SIZE;
        check(CreateWellKnownSid(kind, std::ptr::null_mut(), sid.as_mut_ptr(), &mut n)).ok()?;
        let (mut name, mut domain) = ([0u16; 256], [0u16; 256]);
        let (mut a, mut b, mut used) = (256, 256, 0);
        check(LookupAccountSidW(
            std::ptr::null(),
            sid.as_mut_ptr(),
            name.as_mut_ptr(),
            &mut a,
            domain.as_mut_ptr(),
            &mut b,
            &mut used,
        ))
        .ok()?;
        Some(format!("{}\\{}", from_wide(&domain), from_wide(&name)))
    }
}

/// Enabled accounts of this computer, logged-in users and the built-in accounts.
pub fn accounts() -> Vec<String> {
    let mut out = Vec::new();
    let computer = std::env::var("COMPUTERNAME").unwrap_or_else(|_| ".".into());
    unsafe {
        let (mut p, mut n, mut total, mut resume) = (std::ptr::null_mut(), 0, 0, 0);
        let r = NetUserEnum(
            std::ptr::null(),
            20,
            FILTER_NORMAL_ACCOUNT,
            &mut p,
            MAX_PREFERRED_LENGTH,
            &mut n,
            &mut total,
            &mut resume,
        );
        if !p.is_null() {
            if r == 0 {
                for u in std::slice::from_raw_parts(p.cast::<USER_INFO_20>(), n as usize) {
                    if u.usri20_flags & UF_ACCOUNTDISABLE == 0 {
                        out.push(format!("{computer}\\{}", from_pwstr(u.usri20_name)));
                    }
                }
            }
            NetApiBufferFree(p.cast());
        }
    }
    for s in wts::sessions().unwrap_or_default() {
        let name = format!("{}\\{}", s.domain, s.user);
        if !out.iter().any(|o| o.eq_ignore_ascii_case(&name)) {
            out.push(name);
        }
    }
    out.sort_by_key(|n| n.to_lowercase());
    out.extend(Account::BUILT_IN.iter().map(Account::name));
    out
}

/// Desktops of the own window station, for example `WinSta0\Default`.
pub fn desktops() -> Vec<String> {
    unsafe extern "system" fn add(name: *const u16, out: LPARAM) -> i32 {
        unsafe { (*(out as *mut Vec<String>)).push(format!("WinSta0\\{}", from_pwstr(name))) };
        1
    }
    let mut out: Vec<String> = Vec::new();
    unsafe { EnumDesktopsW(GetProcessWindowStation(), Some(add), &raw mut out as LPARAM) };
    if !out.iter().any(|d| d == DEFAULT_DESKTOP) {
        out.insert(0, DEFAULT_DESKTOP.into());
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum LogonType {
    #[default]
    Interactive,
    NewCredentials,
    Batch,
    Network,
    Service,
}

impl LogonType {
    pub const ALL: [Self; 5] = [Self::Batch, Self::Interactive, Self::Network, Self::NewCredentials, Self::Service];

    /// Name on the command line and in the locale files (`run_as.type.…`).
    pub fn key(self) -> &'static str {
        match self {
            Self::Interactive => "run_as.type.interactive",
            Self::NewCredentials => "run_as.type.new_credentials",
            Self::Batch => "run_as.type.batch",
            Self::Network => "run_as.type.network",
            Self::Service => "run_as.type.service",
        }
    }

    fn raw(self) -> u32 {
        match self {
            Self::Interactive => LOGON32_LOGON_INTERACTIVE,
            Self::NewCredentials => LOGON32_LOGON_NEW_CREDENTIALS,
            Self::Batch => LOGON32_LOGON_BATCH,
            Self::Network => LOGON32_LOGON_NETWORK,
            Self::Service => LOGON32_LOGON_SERVICE,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Request {
    /// A complete command line with a quoted program.
    pub command: String,
    pub account: Account,
    pub kind: LogonType,
    /// Use the administrator rights of the account, if it has any.
    pub admin: bool,
    pub session: u32,
    pub desktop: String,
}

/// `(user, domain)` the way the logon functions want them; `None` for `user@domain`.
fn split_user(name: &str) -> (&str, Option<&str>) {
    match name.split_once('\\') {
        Some((d, u)) => (u, Some(d)),
        None if name.contains('@') => (name, None),
        None => (name, Some(".")),
    }
}

/// Readable by everyone, unlike most folders of the current user.
fn system_dir() -> Vec<u16> {
    let mut b = vec![0u16; 260];
    let n = unsafe { GetSystemDirectoryW(b.as_mut_ptr(), 260) } as usize;
    b.truncate(n + 1);
    b
}

/// Starts a program through the secondary logon service of Windows. Needs no special rights and
/// loads the profile, but only knows two logon types and the current desktop.
pub fn start_direct(r: &Request, password: &Secret) -> Result<u32> {
    let flags = match r.kind {
        LogonType::Interactive => LOGON_WITH_PROFILE,
        LogonType::NewCredentials => LOGON_NETCREDENTIALS_ONLY,
        _ => return Err(WinError(ERROR_INVALID_PARAMETER)),
    };
    let Account::User(name) = &r.account else { return Err(WinError(ERROR_INVALID_PARAMETER)) };
    let (user, domain) = split_user(name);
    let (user, domain) = (wide(user), domain.map(wide));
    let mut cmd = wide(&r.command);
    if cmd.len() > 1024 {
        return Err(WinError(ERROR_FILENAME_EXCED_RANGE));
    }
    unsafe {
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = size_of::<STARTUPINFOW>() as u32;
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        // Without a desktop in `si`, Windows lets the account use the current one.
        check(CreateProcessWithLogonW(
            user.as_ptr(),
            domain.as_ref().map_or(std::ptr::null(), |d| d.as_ptr()),
            password.wide().0.as_ptr(),
            flags,
            std::ptr::null(),
            cmd.as_mut_ptr(),
            CREATE_UNICODE_ENVIRONMENT | CREATE_NEW_CONSOLE,
            std::ptr::null(),
            system_dir().as_ptr(),
            &si,
            &mut pi,
        ))?;
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        Ok(pi.dwProcessId)
    }
}

fn enable_privileges(names: &[&str]) -> Result<()> {
    unsafe {
        let mut raw = std::ptr::null_mut();
        check(OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut raw))?;
        let token = Handle::new(raw)?;
        for n in names {
            let mut p: TOKEN_PRIVILEGES = std::mem::zeroed();
            p.PrivilegeCount = 1;
            p.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
            check(LookupPrivilegeValueW(std::ptr::null(), wide(n).as_ptr(), &mut p.Privileges[0].Luid))?;
            check(AdjustTokenPrivileges(token.raw(), 0, &p, 0, std::ptr::null_mut(), std::ptr::null_mut()))?;
            // Succeeds even if the privilege is missing; only the error code tells.
            match WinError::last() {
                WinError(0) => {}
                e => return Err(e),
            }
        }
    }
    Ok(())
}

fn token_info(token: &Handle, class: TOKEN_INFORMATION_CLASS) -> Result<AlignedBuf> {
    unsafe {
        let mut n = 0;
        GetTokenInformation(token.raw(), class, std::ptr::null_mut(), 0, &mut n);
        let mut b = AlignedBuf::with_bytes(n as usize);
        check(GetTokenInformation(token.raw(), class, b.as_mut_ptr(), n, &mut n))?;
        Ok(b)
    }
}

fn primary(token: &Handle) -> Result<Handle> {
    let mut raw = std::ptr::null_mut();
    unsafe {
        check(DuplicateTokenEx(
            token.raw(),
            TOKEN_ALL_ACCESS,
            std::ptr::null(),
            SecurityImpersonation,
            TokenPrimary,
            &mut raw,
        ))?;
    }
    Handle::new(raw)
}

/// Logs the account on. The new token joins the logon group of `session`, which is what gives a
/// program access to the desktop there; the desktop's own permissions stay as they are.
fn logon(r: &Request, password: &Secret) -> Result<Handle> {
    // SE_GROUP_LOGON_ID; and SE_GROUP_MANDATORY | ENABLED_BY_DEFAULT | ENABLED.
    const LOGON_GROUP: u32 = 0xC000_0000;
    const ON: u32 = 7;
    #[repr(C)]
    struct Groups {
        count: u32,
        items: [SID_AND_ATTRIBUTES; 2],
    }
    let (user, domain, kind) = match &r.account {
        Account::User(n) => {
            let (u, d) = split_user(n);
            (wide(u), d.map(wide), r.kind)
        }
        a => {
            let (_, name) = a.well_known().expect("built-in");
            (wide(name), Some(wide("NT AUTHORITY")), LogonType::Service)
        }
    };
    unsafe {
        let mut raw = std::ptr::null_mut();
        check(WTSQueryUserToken(r.session, &mut raw))?;
        let theirs = token_info(&Handle::new(raw)?, TokenGroups)?;
        let list = theirs.as_ptr::<TOKEN_GROUPS>();
        let items = std::slice::from_raw_parts(
            (&raw const (*list).Groups).cast::<SID_AND_ATTRIBUTES>(),
            (*list).GroupCount as usize,
        );
        let own = items.iter().find(|g| g.Attributes & LOGON_GROUP == LOGON_GROUP).ok_or(WinError(ERROR_NOT_FOUND))?;
        let mut local = AlignedBuf::with_bytes(SECURITY_MAX_SID_SIZE as usize);
        let mut n = SECURITY_MAX_SID_SIZE;
        check(CreateWellKnownSid(WinLocalSid, std::ptr::null_mut(), local.as_mut_ptr(), &mut n))?;
        let groups = Groups {
            count: 2,
            items: [
                SID_AND_ATTRIBUTES { Sid: own.Sid, Attributes: ON | LOGON_GROUP },
                SID_AND_ATTRIBUTES { Sid: local.as_mut_ptr(), Attributes: ON },
            ],
        };
        let mut raw = std::ptr::null_mut();
        check(LogonUserExExW(
            user.as_ptr(),
            domain.as_ref().map_or(std::ptr::null(), |d| d.as_ptr()),
            password.wide().0.as_ptr(),
            kind.raw(),
            LOGON32_PROVIDER_DEFAULT,
            (&raw const groups).cast(),
            &mut raw,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        ))?;
        Handle::new(raw)
    }
}

/// Swaps a token limited by UAC for the full one of the same account.
fn with_admin(token: Handle) -> Result<Handle> {
    unsafe {
        let kind = *token_info(&token, TokenElevationType)?.as_ptr::<TOKEN_ELEVATION_TYPE>();
        if kind == TokenElevationTypeLimited {
            let l = token_info(&token, TokenLinkedToken)?;
            return Handle::new((*l.as_ptr::<TOKEN_LINKED_TOKEN>()).LinkedToken);
        }
        if (*token_info(&token, TokenElevation)?.as_ptr::<TOKEN_ELEVATION>()).TokenIsElevated != 0 {
            return Ok(token);
        }
    }
    Err(WinError(ERROR_MEMBER_NOT_IN_GROUP))
}

/// Starts a program with any account, session and desktop. Only the system account may do this.
pub fn start_as_system(r: &Request, password: &Secret) -> Result<u32> {
    // Based on the caller, which here is the system itself: never what somebody meant.
    if r.kind == LogonType::NewCredentials && !r.account.built_in() {
        return Err(WinError(ERROR_INVALID_PARAMETER));
    }
    enable_privileges(&["SeTcbPrivilege", "SeAssignPrimaryTokenPrivilege", "SeIncreaseQuotaPrivilege"])?;
    unsafe {
        let token = if r.account == Account::System {
            let mut raw = std::ptr::null_mut();
            check(OpenProcessToken(GetCurrentProcess(), TOKEN_DUPLICATE | TOKEN_QUERY, &mut raw))?;
            Handle::new(raw)?
        } else {
            logon(r, password)?
        };
        let token = if r.admin && !r.account.built_in() { with_admin(token)? } else { token };
        let token = primary(&token)?;
        check(SetTokenInformation(token.raw(), TokenSessionId, (&raw const r.session).cast(), 4))?;
        let mut env = std::ptr::null_mut();
        check(CreateEnvironmentBlock(&mut env, token.raw(), 0))?;
        let mut desktop = wide(&r.desktop);
        let mut cmd = wide(&r.command);
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = size_of::<STARTUPINFOW>() as u32;
        si.lpDesktop = desktop.as_mut_ptr();
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let ok = check(CreateProcessAsUserW(
            token.raw(),
            std::ptr::null(),
            cmd.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            CREATE_UNICODE_ENVIRONMENT | CREATE_NEW_CONSOLE,
            env,
            system_dir().as_ptr(),
            &si,
            &mut pi,
        ));
        DestroyEnvironmentBlock(env);
        ok?;
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        Ok(pi.dwProcessId)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for a in Account::BUILT_IN {
            assert_eq!(Account::parse(&a.name()), a);
            assert_eq!(Account::parse(&a.name().to_uppercase()), a);
        }
        assert_eq!(Account::parse("nt authority\\system"), Account::System);
        assert_eq!(Account::parse(" PC\\Max "), Account::User("PC\\Max".into()));
        assert_eq!(split_user("PC\\Max"), ("Max", Some("PC")));
        assert_eq!(split_user("MicrosoftAccount\\a@b.c"), ("a@b.c", Some("MicrosoftAccount")));
        assert_eq!(split_user("a@b.c"), ("a@b.c", None));
        assert_eq!(split_user("Max"), ("Max", Some(".")));
    }

    #[test]
    fn lists() {
        let a = accounts();
        assert!(a.len() >= 3 && a.ends_with(&Account::BUILT_IN.map(|a| a.name())), "{a:?}");
        assert!(desktops().iter().any(|d| d == DEFAULT_DESKTOP));
    }
}
