//! Shell integration: UAC launches, Explorer, properties, tray-independent helpers.
use super::{Handle, Result, WinError, check, wide};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, HWND, WAIT_OBJECT_0};
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree};
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
use windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

fn execute(verb: Option<&str>, file: &str, args: &str, dir: Option<&str>, mask: u32) -> Result<Option<Handle>> {
    let (verb, file, args, dir) = (verb.map(wide), wide(file), wide(args), dir.map(wide));
    unsafe {
        CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let mut i: SHELLEXECUTEINFOW = std::mem::zeroed();
        i.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        i.fMask = mask | SEE_MASK_NOCLOSEPROCESS;
        i.lpVerb = verb.as_ref().map_or(std::ptr::null(), |v| v.as_ptr());
        i.lpFile = file.as_ptr();
        i.lpParameters = args.as_ptr();
        i.lpDirectory = dir.as_ref().map_or(std::ptr::null(), |v| v.as_ptr());
        i.nShow = SW_SHOWNORMAL;
        check(ShellExecuteExW(&mut i))?;
        Ok(Handle::new(i.hProcess).ok())
    }
}

/// Runs a program, document or URL the way Win+R would.
pub fn open(file: &str, args: &str) -> Result<()> {
    execute(None, file, args, None, 0).map(drop)
}

/// Like [`open`], but returns the started process, if there is one.
pub fn start(file: &str, args: &str) -> Result<Option<Handle>> {
    execute(None, file, args, None, 0)
}

/// Same through the standard UAC prompt.
pub fn open_as_admin(file: &str, args: &str) -> Result<()> {
    execute(Some("runas"), file, args, None, 0).map(drop)
}

/// Runs this executable elevated, waits, and returns its exit code.
pub fn run_self_elevated(args: &str) -> Result<u32> {
    let exe = std::env::current_exe().map_err(|_| WinError(ERROR_FILE_NOT_FOUND))?;
    let h = execute(Some("runas"), &exe.to_string_lossy(), args, None, 0)?.ok_or_else(WinError::last)?;
    let mut code = 0;
    unsafe {
        if WaitForSingleObject(h.raw(), 60_000) != WAIT_OBJECT_0 {
            return Err(WinError(windows_sys::Win32::Foundation::WAIT_TIMEOUT));
        }
        check(GetExitCodeProcess(h.raw(), &mut code))?;
    }
    Ok(code)
}

/// Opens Explorer with `path` selected.
pub fn reveal(path: &str) -> Result<()> {
    unsafe {
        CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        let mut attr = 0;
        if SHParseDisplayName(wide(path).as_ptr(), std::ptr::null_mut(), &mut pidl, 0, &mut attr) < 0 {
            return Err(WinError(ERROR_FILE_NOT_FOUND));
        }
        let hr = SHOpenFolderAndSelectItems(pidl, 0, std::ptr::null(), 0);
        CoTaskMemFree(pidl.cast());
        if hr < 0 { Err(WinError(hr as u32)) } else { Ok(()) }
    }
}

/// The Explorer "Properties" dialog. It lives on the calling thread's message loop.
pub fn properties(hwnd: isize, path: &str) -> Result<()> {
    check(unsafe { SHObjectProperties(hwnd as HWND, SHOP_FILEPATH as u32, wide(path).as_ptr(), std::ptr::null()) })
}

/// Percent-encodes a query-string component.
pub fn url_encode(s: &str) -> String {
    s.bytes().fold(String::new(), |mut o, b| {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
        o
    })
}

/// Quotes one argument for a Windows command line.
pub fn quote(arg: &str) -> String {
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(slashes * 2 + 1));
                out.push('"');
                slashes = 0;
                continue;
            }
            _ => {
                out.push_str(&"\\".repeat(slashes));
                slashes = 0;
            }
        }
        if c != '\\' {
            out.push(c);
        }
    }
    out.push_str(&"\\".repeat(slashes * 2));
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting() {
        assert_eq!(quote("a b"), "\"a b\"");
        assert_eq!(quote("a\"b"), "\"a\\\"b\"");
        assert_eq!(quote("c:\\x\\"), "\"c:\\x\\\\\"");
        assert_eq!(quote("c:\\x y"), "\"c:\\x y\"");
    }

    #[test]
    fn encoding() {
        assert_eq!(url_encode("a b&ü"), "a%20b%26%C3%BC");
    }
}
