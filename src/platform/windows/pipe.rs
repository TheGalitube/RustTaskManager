//! One message through a named pipe that only one known process may read.
use super::secret::Wiped;
use super::{Handle, Result, WinError, check, wide};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::IO::{CancelIo, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::*;
use windows_sys::Win32::System::Threading::{CreateEventW, GetProcessId, WaitForMultipleObjects};

const PREFIX: &str = r"\\.\pipe\RustTaskManager-";
const MAX: usize = 64 * 1024;

/// Who may open the pipe for reading.
#[derive(Clone, Copy)]
pub enum Reader {
    Administrators,
    System,
}

pub struct Pipe {
    handle: Handle,
    name: String,
}

/// Unpredictable text for names.
pub fn random_name() -> Result<String> {
    let mut b = [0u8; 16];
    let r = unsafe {
        BCryptGenRandom(std::ptr::null_mut(), b.as_mut_ptr(), b.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG)
    };
    if r != 0 {
        return Err(WinError(ERROR_GEN_FAILURE));
    }
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

impl Pipe {
    pub fn create(reader: Reader) -> Result<Self> {
        let name = format!("{PREFIX}{}", random_name()?);
        let sddl = wide(match reader {
            Reader::Administrators => "D:P(A;;GR;;;BA)(A;;GR;;;SY)",
            Reader::System => "D:P(A;;GR;;;SY)",
        });
        unsafe {
            let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
            check(ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                std::ptr::null_mut(),
            ))?;
            let sa = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd,
                bInheritHandle: 0,
            };
            let handle = Handle::new(CreateNamedPipeW(
                wide(&name).as_ptr(),
                PIPE_ACCESS_OUTBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                MAX as u32,
                0,
                0,
                &sa,
            ));
            LocalFree(sd);
            Ok(Self { handle: handle?, name })
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Waits until `reader` has connected and hands it the message. Any other process that opens
    /// the pipe gets nothing and ends the attempt.
    pub fn send(self, reader: &Handle, message: &[u8], ms: u32) -> Result<()> {
        unsafe {
            let event = Handle::new(CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()))?;
            let mut o: OVERLAPPED = std::mem::zeroed();
            o.hEvent = event.raw();
            if ConnectNamedPipe(self.handle.raw(), &mut o) == 0 {
                match WinError::last() {
                    WinError(ERROR_PIPE_CONNECTED) => {}
                    WinError(ERROR_IO_PENDING) => self.finish(&o, reader, ms).map(drop)?,
                    e => return Err(e),
                }
            }
            let mut pid = 0;
            check(GetNamedPipeClientProcessId(self.handle.raw(), &mut pid))?;
            if pid == 0 || pid != GetProcessId(reader.raw()) {
                return Err(WinError::ACCESS_DENIED);
            }
            if WriteFile(self.handle.raw(), message.as_ptr(), message.len() as u32, std::ptr::null_mut(), &mut o) == 0
                && WinError::last().0 != ERROR_IO_PENDING
            {
                return Err(WinError::last());
            }
            if self.finish(&o, reader, ms)? as usize != message.len() {
                return Err(WinError(ERROR_WRITE_FAULT));
            }
            // Closing the pipe would discard what has not been read yet.
            check(FlushFileBuffers(self.handle.raw()))
        }
    }

    /// Waits for `o`, but not longer than `ms` or than `reader` lives.
    unsafe fn finish(&self, o: &OVERLAPPED, reader: &Handle, ms: u32) -> Result<u32> {
        unsafe {
            let wait = [o.hEvent, reader.raw()];
            let r = WaitForMultipleObjects(2, wait.as_ptr(), 0, ms);
            if r != WAIT_OBJECT_0 {
                CancelIo(self.handle.raw());
            }
            let mut n = 0;
            // Also after cancelling: Windows uses the structure until then.
            let done = check(GetOverlappedResult(self.handle.raw(), o, &mut n, 1));
            match r {
                WAIT_OBJECT_0 => done.map(|()| n),
                WAIT_TIMEOUT => Err(WinError(WAIT_TIMEOUT)),
                _ => Err(WinError(ERROR_BROKEN_PIPE)),
            }
        }
    }
}

/// Reads the message of a pipe made by [`Pipe::create`].
pub fn receive(name: &str) -> Result<Wiped<u8>> {
    if !name.starts_with(PREFIX) || name[PREFIX.len()..].contains(['\\', '/']) {
        return Err(WinError(ERROR_INVALID_PARAMETER));
    }
    unsafe {
        // Whoever owns the pipe must not be able to act with our rights.
        let h = Handle::new(CreateFileW(
            wide(name).as_ptr(),
            GENERIC_READ,
            0,
            std::ptr::null(),
            OPEN_EXISTING,
            SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
            std::ptr::null_mut(),
        ))?;
        let mut buf = Wiped(vec![0u8; MAX]);
        let mut len = 0;
        while len < MAX {
            let mut n = 0;
            let ok = ReadFile(h.raw(), buf.0[len..].as_mut_ptr(), (MAX - len) as u32, &mut n, std::ptr::null_mut());
            if ok == 0 {
                match WinError::last() {
                    WinError(ERROR_BROKEN_PIPE) => break,
                    e => return Err(e),
                }
            }
            len += n as usize;
        }
        buf.0.truncate(len);
        Ok(buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    #[test]
    fn readers_need_the_right_name_and_rights() {
        assert_eq!(receive(r"C:\Windows\win.ini").err(), Some(WinError(ERROR_INVALID_PARAMETER)));
        let p = Pipe::create(Reader::System).unwrap();
        // Not even the user who made it may read it.
        assert_eq!(receive(p.name()).err(), Some(WinError::ACCESS_DENIED));
        let me = Handle::new(unsafe { GetCurrentProcess() });
        // The pseudo handle equals INVALID_HANDLE_VALUE, so open a real one.
        assert!(me.is_err());
        let key = crate::platform::windows::process::key_of(std::process::id()).unwrap();
        let me = crate::platform::windows::process::open_verified(key, 0x0010_0000).unwrap();
        assert_eq!(p.send(&me, b"x", 50), Err(WinError(WAIT_TIMEOUT)));
    }
}
