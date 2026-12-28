//! Service Control Manager.
use super::{AlignedBuf, Handle, Result, WinError, check, from_pwstr, wide};
use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_MORE_DATA, WAIT_TIMEOUT};
use windows_sys::Win32::Storage::FileSystem::DELETE;
use windows_sys::Win32::System::Services::*;
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE};

struct Sc(SC_HANDLE);
impl Drop for Sc {
    fn drop(&mut self) {
        unsafe { CloseServiceHandle(self.0) };
    }
}
impl Sc {
    fn new(h: SC_HANDLE) -> Result<Self> {
        if h.is_null() { Err(WinError::last()) } else { Ok(Self(h)) }
    }
    fn manager(access: u32) -> Result<Self> {
        Self::new(unsafe { OpenSCManagerW(std::ptr::null(), std::ptr::null(), access) })
    }
    fn open(name: &str, access: u32) -> Result<Self> {
        let m = Self::manager(SC_MANAGER_CONNECT)?;
        Self::new(unsafe { OpenServiceW(m.0, wide(name).as_ptr(), access) })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, PartialOrd, Ord)]
pub enum State {
    #[default]
    Stopped,
    StartPending,
    StopPending,
    Running,
    ContinuePending,
    PausePending,
    Paused,
}

impl State {
    fn from_raw(s: u32) -> Self {
        match s {
            SERVICE_START_PENDING => Self::StartPending,
            SERVICE_STOP_PENDING => Self::StopPending,
            SERVICE_RUNNING => Self::Running,
            SERVICE_CONTINUE_PENDING => Self::ContinuePending,
            SERVICE_PAUSE_PENDING => Self::PausePending,
            SERVICE_PAUSED => Self::Paused,
            _ => Self::Stopped,
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Self::Stopped => "svc.stopped",
            Self::StartPending => "svc.starting",
            Self::StopPending => "svc.stopping",
            Self::Running => "svc.running",
            Self::ContinuePending => "svc.resuming",
            Self::PausePending => "svc.pausing",
            Self::Paused => "svc.paused",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, PartialOrd, Ord)]
pub enum StartType {
    #[default]
    Unknown,
    Automatic,
    AutomaticDelayed,
    Manual,
    Disabled,
}

impl StartType {
    pub fn key(self) -> &'static str {
        match self {
            Self::Unknown => "common.na",
            Self::Automatic => "svc.auto",
            Self::AutomaticDelayed => "svc.auto_delayed",
            Self::Manual => "svc.manual",
            Self::Disabled => "svc.disabled",
        }
    }
}

#[derive(Clone, Default, Debug)]
pub struct Service {
    pub name: String,
    pub display_name: String,
    pub pid: u32,
    pub state: State,
    pub can_stop: bool,
    /// Filled by [`config`], which is slower and cached by the caller.
    pub config: Option<std::sync::Arc<Config>>,
}

#[derive(Clone, Default, Debug)]
pub struct Config {
    pub start_type: StartType,
    pub account: String,
    pub description: String,
    pub group: String,
    pub binary: String,
}

pub fn list() -> Result<Vec<Service>> {
    let m = Sc::manager(SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE)?;
    let mut buf = AlignedBuf::with_bytes(256 * 1024);
    let mut out = Vec::with_capacity(400);
    let mut resume = 0;
    loop {
        let (mut need, mut count) = (0, 0);
        let ok = unsafe {
            EnumServicesStatusExW(
                m.0,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_STATE_ALL,
                buf.as_mut_ptr(),
                buf.len() as u32,
                &mut need,
                &mut count,
                &mut resume,
                std::ptr::null(),
            )
        };
        let err = WinError::last();
        if ok == 0 && err.0 != ERROR_MORE_DATA {
            return Err(err);
        }
        let items = unsafe { std::slice::from_raw_parts(buf.as_ptr::<ENUM_SERVICE_STATUS_PROCESSW>(), count as usize) };
        for s in items {
            let st = &s.ServiceStatusProcess;
            out.push(Service {
                name: unsafe { from_pwstr(s.lpServiceName) },
                display_name: unsafe { from_pwstr(s.lpDisplayName) },
                pid: st.dwProcessId,
                state: State::from_raw(st.dwCurrentState),
                can_stop: st.dwControlsAccepted & SERVICE_ACCEPT_STOP != 0,
                config: None,
            });
        }
        if ok != 0 {
            return Ok(out);
        }
        if count == 0 {
            buf.ensure(need as usize + 4096);
        }
    }
}

pub fn config(name: &str) -> Result<Config> {
    let s = Sc::open(name, SERVICE_QUERY_CONFIG)?;
    let mut c = Config::default();
    let mut buf = AlignedBuf::with_bytes(8192);
    let mut need = 0;
    unsafe {
        check(QueryServiceConfigW(s.0, buf.as_mut_ptr(), buf.len() as u32, &mut need))?;
        let q = &*buf.as_ptr::<QUERY_SERVICE_CONFIGW>();
        c.start_type = match q.dwStartType {
            SERVICE_AUTO_START => StartType::Automatic,
            SERVICE_DEMAND_START => StartType::Manual,
            SERVICE_DISABLED => StartType::Disabled,
            _ => StartType::Unknown,
        };
        c.account = from_pwstr(q.lpServiceStartName);
        c.binary = from_pwstr(q.lpBinaryPathName);
        c.group = svchost_group(&c.binary);
        let mut second = |level: u32| {
            let r = QueryServiceConfig2W(s.0, level, buf.as_mut_ptr(), buf.len() as u32, &mut need);
            if r == 0 && WinError::last().0 == ERROR_INSUFFICIENT_BUFFER {
                buf.ensure(need as usize);
                return QueryServiceConfig2W(s.0, level, buf.as_mut_ptr(), buf.len() as u32, &mut need) != 0;
            }
            r != 0
        };
        let delayed = second(SERVICE_CONFIG_DELAYED_AUTO_START_INFO);
        if delayed
            && c.start_type == StartType::Automatic
            && (*buf.as_ptr::<SERVICE_DELAYED_AUTO_START_INFO>()).fDelayedAutostart != 0
        {
            c.start_type = StartType::AutomaticDelayed;
        }
    }
    unsafe {
        let mut b = AlignedBuf::with_bytes(8192);
        if QueryServiceConfig2W(s.0, SERVICE_CONFIG_DESCRIPTION, b.as_mut_ptr(), b.len() as u32, &mut need) != 0 {
            c.description = from_pwstr((*b.as_ptr::<SERVICE_DESCRIPTIONW>()).lpDescription);
        }
    }
    Ok(c)
}

/// `svchost.exe -k netsvcs -p` → `netsvcs`
fn svchost_group(binary: &str) -> String {
    let mut it = binary.split_whitespace();
    it.by_ref().find(|w| w.eq_ignore_ascii_case("-k"));
    it.next().unwrap_or_default().to_owned()
}

fn status(s: &Sc) -> Result<SERVICE_STATUS_PROCESS> {
    unsafe {
        let mut st: SERVICE_STATUS_PROCESS = std::mem::zeroed();
        let mut need = 0;
        check(QueryServiceStatusEx(
            s.0,
            SC_STATUS_PROCESS_INFO,
            (&raw mut st).cast(),
            size_of_val(&st) as u32,
            &mut need,
        ))?;
        Ok(st)
    }
}

fn wait_for(s: &Sc, wanted: u32) -> Result<()> {
    for _ in 0..150 {
        if status(s)?.dwCurrentState == wanted {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    Err(WinError(WAIT_TIMEOUT))
}

pub fn start(name: &str) -> Result<()> {
    let s = Sc::open(name, SERVICE_START | SERVICE_QUERY_STATUS)?;
    check(unsafe { StartServiceW(s.0, 0, std::ptr::null()) })?;
    wait_for(&s, SERVICE_RUNNING)
}

/// Names of running services that depend on `name`.
pub fn dependents(name: &str) -> Result<Vec<String>> {
    let s = Sc::open(name, SERVICE_ENUMERATE_DEPENDENTS)?;
    let (mut need, mut n) = (0, 0);
    unsafe {
        if EnumDependentServicesW(s.0, SERVICE_ACTIVE, std::ptr::null_mut(), 0, &mut need, &mut n) != 0 {
            return Ok(Vec::new());
        }
        let e = WinError::last();
        if e.0 != ERROR_MORE_DATA {
            return Err(e);
        }
        let mut buf = AlignedBuf::with_bytes(need as usize);
        check(EnumDependentServicesW(s.0, SERVICE_ACTIVE, buf.as_mut_ptr(), buf.len() as u32, &mut need, &mut n))?;
        let v = std::slice::from_raw_parts(buf.as_ptr::<ENUM_SERVICE_STATUSW>(), n as usize);
        Ok(v.iter().map(|d| from_pwstr(d.lpServiceName)).collect())
    }
}

/// Stops running dependents first, then the service. Returns the dependents that were stopped.
pub fn stop(name: &str) -> Result<Vec<String>> {
    let deps = dependents(name)?;
    for d in &deps {
        stop_one(d)?;
    }
    stop_one(name)?;
    Ok(deps)
}

fn stop_one(name: &str) -> Result<()> {
    let s = Sc::open(name, SERVICE_STOP | SERVICE_QUERY_STATUS)?;
    if status(&s)?.dwCurrentState == SERVICE_STOPPED {
        return Ok(());
    }
    let mut st = unsafe { std::mem::zeroed() };
    check(unsafe { ControlService(s.0, SERVICE_CONTROL_STOP, &mut st) })?;
    wait_for(&s, SERVICE_STOPPED)
}

/// Stops and starts the service together with the dependents that were running.
pub fn restart(name: &str) -> Result<()> {
    let deps = stop(name)?;
    start(name)?;
    // `EnumDependentServices` returns them in stop order, so start them in reverse.
    deps.iter().rev().try_for_each(|d| start(d))
}

/// Sets up a service that runs `command` once as the system, and returns its exit code.
///
/// `with` gets the process of the service as soon as it runs. The service is marked for deletion
/// right after its start; Windows removes it when it stops.
pub fn run_once(name: &str, display: &str, command: &str, with: impl FnOnce(&Handle) -> Result<()>) -> Result<u32> {
    let m = Sc::manager(SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE)?;
    unsafe {
        let s = Sc::new(CreateServiceW(
            m.0,
            wide(name).as_ptr(),
            wide(display).as_ptr(),
            SERVICE_START | SERVICE_QUERY_STATUS | DELETE,
            SERVICE_WIN32_OWN_PROCESS,
            SERVICE_DEMAND_START,
            SERVICE_ERROR_IGNORE,
            wide(command).as_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
        ))?;
        let started = check(StartServiceW(s.0, 0, std::ptr::null()));
        check(DeleteService(s.0))?;
        started?;
        let status = || -> Result<SERVICE_STATUS_PROCESS> {
            let mut st: SERVICE_STATUS_PROCESS = std::mem::zeroed();
            let mut n = 0;
            let size = size_of::<SERVICE_STATUS_PROCESS>() as u32;
            check(QueryServiceStatusEx(s.0, SC_STATUS_PROCESS_INFO, (&raw mut st).cast(), size, &mut n))?;
            Ok(st)
        };
        let pid = status()?.dwProcessId;
        let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
        let sent = Handle::new(OpenProcess(access, 0, pid)).and_then(|p| with(&p));
        for _ in 0..600 {
            let st = status()?;
            if st.dwCurrentState == SERVICE_STOPPED {
                // Its own reason says more than a broken connection.
                return if st.dwWin32ExitCode == 0 { sent.map(|()| 0) } else { Ok(st.dwWin32ExitCode) };
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        Err(WinError(WAIT_TIMEOUT))
    }
}

type Job = Box<dyn FnOnce() -> u32 + Send>;
static JOB: std::sync::Mutex<Option<Job>> = std::sync::Mutex::new(None);

/// The other side of [`run_once`]: does `job` as a service and reports its result as exit code.
pub fn serve_once(job: impl FnOnce() -> u32 + Send + 'static) -> Result<()> {
    unsafe extern "system" fn control(_: u32) {}
    unsafe extern "system" fn main(_: u32, _: *mut windows_sys::core::PWSTR) {
        unsafe {
            let h = RegisterServiceCtrlHandlerW(wide("").as_ptr(), Some(control));
            let report = |state, code| {
                let mut st: SERVICE_STATUS = std::mem::zeroed();
                st.dwServiceType = SERVICE_WIN32_OWN_PROCESS;
                st.dwCurrentState = state;
                st.dwWin32ExitCode = code;
                SetServiceStatus(h, &st);
            };
            report(SERVICE_RUNNING, 0);
            let job = JOB.lock().unwrap_or_else(|e| e.into_inner()).take();
            report(SERVICE_STOPPED, job.map_or(1, |j| j()));
        }
    }
    *JOB.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(job));
    let mut name = wide("");
    let table = [
        SERVICE_TABLE_ENTRYW { lpServiceName: name.as_mut_ptr(), lpServiceProc: Some(main) },
        SERVICE_TABLE_ENTRYW { lpServiceName: std::ptr::null_mut(), lpServiceProc: None },
    ];
    check(unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_services() {
        let l = list().unwrap();
        let rpc = l.iter().find(|s| s.name.eq_ignore_ascii_case("RpcSs")).unwrap();
        assert_eq!(rpc.state, State::Running);
        assert!(rpc.pid > 0);
        let c = config("RpcSs").unwrap();
        assert_eq!(c.start_type, StartType::Automatic);
        assert!(!c.account.is_empty() && !c.description.is_empty());
        assert!(!dependents("Winmgmt").unwrap().is_empty());
    }

    #[test]
    fn group_parsing() {
        assert_eq!(svchost_group("C:\\Windows\\system32\\svchost.exe -k netsvcs -p"), "netsvcs");
        assert_eq!(svchost_group("C:\\x\\foo.exe"), "");
    }

    #[test]
    fn unknown_service_is_an_error() {
        assert!(start("no-such-service-rtm").is_err());
    }
}
