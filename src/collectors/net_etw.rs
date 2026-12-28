//! Per-process network traffic from the kernel's network event provider.
//!
//! Windows only lets administrators start such a trace, so without elevation this returns
//! `None` and the UI shows N/A instead of an estimate.
use crate::platform::windows::{Result, check_code, wide};
use std::collections::HashMap;
use std::sync::Mutex;
use windows_sys::Win32::Foundation::ERROR_ALREADY_EXISTS;
use windows_sys::Win32::System::Diagnostics::Etw::*;
use windows_sys::core::GUID;

const SESSION: &str = "RustTaskManager-Network";
/// Microsoft-Windows-Kernel-Network
const PROVIDER: GUID = GUID::from_u128(0x7DD42A49_5329_4832_8DFD_43D979153A88);

static BYTES: Mutex<Option<HashMap<u32, u64>>> = Mutex::new(None);

pub struct NetTrace {
    session: CONTROLTRACE_HANDLE,
    consumer: PROCESSTRACE_HANDLE,
    thread: Option<std::thread::JoinHandle<()>>,
}

/// `EVENT_TRACE_PROPERTIES` followed by room for the session name.
#[repr(C)]
struct Properties {
    p: EVENT_TRACE_PROPERTIES,
    name: [u16; 64],
}

fn properties() -> Properties {
    let mut x: Properties = unsafe { std::mem::zeroed() };
    x.p.Wnode.BufferSize = size_of::<Properties>() as u32;
    x.p.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
    x.p.Wnode.ClientContext = 1;
    x.p.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
    x.p.LoggerNameOffset = std::mem::offset_of!(Properties, name) as u32;
    x
}

fn stop_session() {
    let mut p = properties();
    unsafe { ControlTraceW(std::mem::zeroed(), wide(SESSION).as_ptr(), (&raw mut p).cast(), EVENT_TRACE_CONTROL_STOP) };
}

impl NetTrace {
    pub fn start() -> Result<Self> {
        unsafe {
            let mut session: CONTROLTRACE_HANDLE = std::mem::zeroed();
            let name = wide(SESSION);
            let mut p = properties();
            let mut code = StartTraceW(&mut session, name.as_ptr(), (&raw mut p).cast());
            if code == ERROR_ALREADY_EXISTS {
                // Left over from a crash; sessions outlive their creator.
                stop_session();
                p = properties();
                code = StartTraceW(&mut session, name.as_ptr(), (&raw mut p).cast());
            }
            check_code(code)?;
            let r = check_code(EnableTraceEx2(
                session,
                &PROVIDER,
                EVENT_CONTROL_CODE_ENABLE_PROVIDER,
                TRACE_LEVEL_INFORMATION as u8,
                0x30, // IPv4 | IPv6 keywords
                0,
                0,
                std::ptr::null(),
            ));
            if let Err(e) = r {
                stop_session();
                return Err(e);
            }
            let mut log: EVENT_TRACE_LOGFILEW = std::mem::zeroed();
            log.LoggerName = name.as_ptr().cast_mut();
            log.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
            log.Anonymous2.EventRecordCallback = Some(on_event);
            *BYTES.lock().unwrap_or_else(|e| e.into_inner()) = Some(HashMap::new());
            let consumer = OpenTraceW(&mut log);
            let thread = std::thread::Builder::new()
                .name("net-etw".into())
                .stack_size(256 * 1024)
                .spawn(move || {
                    ProcessTrace(&consumer, 1, std::ptr::null(), std::ptr::null());
                })
                .ok();
            Ok(Self { session, consumer, thread })
        }
    }

    /// Bytes sent and received per PID since the last call.
    pub fn drain(&self) -> HashMap<u32, u64> {
        BYTES.lock().unwrap_or_else(|e| e.into_inner()).as_mut().map(std::mem::take).unwrap_or_default()
    }
}

impl Drop for NetTrace {
    fn drop(&mut self) {
        let _ = &self.session;
        stop_session();
        unsafe { CloseTrace(self.consumer) };
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        *BYTES.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

unsafe extern "system" fn on_event(r: *mut EVENT_RECORD) {
    let r = unsafe { &*r };
    // Data sent/received for TCP (10/11, IPv6 26/27) and UDP (42/43, IPv6 58/59).
    if !matches!(r.EventHeader.EventDescriptor.Id, 10 | 11 | 26 | 27 | 42 | 43 | 58 | 59) || r.UserDataLength < 8 {
        return;
    }
    // Every one of these events starts with the process id and the byte count.
    let (pid, size) = unsafe { r.UserData.cast::<(u32, u32)>().read_unaligned() };
    if let Ok(mut b) = BYTES.lock()
        && let Some(b) = b.as_mut()
    {
        *b.entry(pid).or_default() += u64::from(size);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn needs_administrator_rights() {
        if !crate::platform::windows::process::self_elevated() {
            assert!(super::NetTrace::start().is_err());
        }
    }
}
