//! Logon sessions (Remote Desktop Services API).
use super::{Result, check, from_pwstr, wide};
use windows_sys::Win32::System::RemoteDesktop::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SessionState {
    Active,
    Connected,
    #[default]
    Disconnected,
    Idle,
    Other,
}

impl SessionState {
    pub fn key(self) -> &'static str {
        match self {
            Self::Active => "users.active",
            Self::Connected => "users.connected",
            Self::Disconnected => "users.disconnected",
            Self::Idle => "users.idle",
            Self::Other => "users.other",
        }
    }
}

#[derive(Clone, Default, Debug)]
pub struct Session {
    pub id: u32,
    pub user: String,
    pub domain: String,
    pub station: String,
    pub client: String,
    pub state: SessionState,
}

struct Mem(*mut core::ffi::c_void);
impl Drop for Mem {
    fn drop(&mut self) {
        unsafe { WTSFreeMemory(self.0) };
    }
}

const LOCAL: windows_sys::Win32::Foundation::HANDLE = std::ptr::null_mut();

fn text(id: u32, class: WTS_INFO_CLASS) -> String {
    let (mut p, mut n) = (std::ptr::null_mut(), 0);
    unsafe {
        if WTSQuerySessionInformationW(LOCAL, id, class, &mut p, &mut n) == 0 {
            return String::new();
        }
        let _free = Mem(p.cast());
        from_pwstr(p)
    }
}

/// Sessions with a logged-in user.
pub fn sessions() -> Result<Vec<Session>> {
    let (mut p, mut n) = (std::ptr::null_mut(), 0);
    check(unsafe { WTSEnumerateSessionsW(LOCAL, 0, 1, &mut p, &mut n) })?;
    let _free = Mem(p.cast());
    let raw = unsafe { std::slice::from_raw_parts(p, n as usize) };
    Ok(raw
        .iter()
        .filter_map(|s| {
            let user = text(s.SessionId, WTSUserName);
            (!user.is_empty()).then(|| Session {
                id: s.SessionId,
                user,
                domain: text(s.SessionId, WTSDomainName),
                station: unsafe { from_pwstr(s.pWinStationName) },
                client: text(s.SessionId, WTSClientName),
                state: match s.State {
                    WTSActive => SessionState::Active,
                    WTSConnected => SessionState::Connected,
                    WTSDisconnected => SessionState::Disconnected,
                    WTSIdle => SessionState::Idle,
                    _ => SessionState::Other,
                },
            })
        })
        .collect())
}

pub fn disconnect(id: u32) -> Result<()> {
    check(unsafe { WTSDisconnectSession(LOCAL, id, 0) })
}

pub fn logoff(id: u32) -> Result<()> {
    check(unsafe { WTSLogoffSession(LOCAL, id, 0) })
}

pub fn send_message(id: u32, title: &str, message: &str) -> Result<()> {
    let (t, m) = (wide(title), wide(message));
    let mut resp = 0;
    check(unsafe {
        WTSSendMessageW(
            LOCAL,
            id,
            t.as_ptr(),
            (t.len() as u32 - 1) * 2,
            m.as_ptr(),
            (m.len() as u32 - 1) * 2,
            0,
            0,
            &mut resp,
            0,
        )
    })
}

pub fn own_session() -> u32 {
    let mut id = 0;
    unsafe {
        windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId(std::process::id(), &mut id);
    }
    id
}

#[cfg(test)]
mod tests {
    #[test]
    fn current_session_is_listed() {
        let me = super::own_session();
        // CI services run in session 0 without a logged-in user.
        if me != 0 {
            assert!(super::sessions().unwrap().iter().any(|s| s.id == me));
        }
    }
}
