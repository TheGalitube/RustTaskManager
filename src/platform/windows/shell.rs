//! Shell integration: UAC launches, Explorer, properties, tray-independent helpers.
use super::{Handle, Result, WinError, check, from_wide, process, wide};
use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_INVALID_PARAMETER, HWND, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree};
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
use windows_sys::Win32::UI::Controls::Dialogs::*;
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

/// First argument of the copy that [`open_as_user`] starts.
pub const OPEN_FLAG: &str = "--open";

/// Like [`open`], but never passes our administrator rights on.
///
/// An elevated copy lets a second one do it that runs with the rights of the desktop.
pub fn open_as_user(file: &str, args: &str) -> Result<()> {
    if !process::self_elevated() {
        return open(file, args);
    }
    let exe = std::env::current_exe().map_err(|_| WinError(ERROR_FILE_NOT_FOUND))?;
    let cmd = format!("{} {OPEN_FLAG} {} {}", quote(&exe.to_string_lossy()), quote(file), quote(args));
    // No desktop, for example because Explorer crashed: starting it again must still work.
    let Ok(h) = process::spawn_like_desktop(&cmd) else { return open(file, args) };
    match wait_code(&h, 60_000)? {
        0 => Ok(()),
        e => Err(WinError(e)),
    }
}

/// Entry point of that copy: `args` follow [`OPEN_FLAG`]. Returns the exit code.
pub fn open_main(args: &[String]) -> u32 {
    let [file, args] = args else { return ERROR_INVALID_PARAMETER };
    // Without NOASYNC the launch could still be under way when this process ends.
    execute(None, file, args, None, SEE_MASK_NOASYNC).map_or_else(|e| e.0.max(1), |_| 0)
}

/// Waits for a process and returns its exit code.
pub fn wait_code(h: &Handle, ms: u32) -> Result<u32> {
    let mut code = 0;
    unsafe {
        if WaitForSingleObject(h.raw(), ms) != WAIT_OBJECT_0 {
            return Err(WinError(WAIT_TIMEOUT));
        }
        check(GetExitCodeProcess(h.raw(), &mut code))?;
    }
    Ok(code)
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
    wait_code(&start_self_elevated(args)?, 60_000)
}

/// Like [`run_self_elevated`], without waiting.
pub fn start_self_elevated(args: &str) -> Result<Handle> {
    let exe = std::env::current_exe().map_err(|_| WinError(ERROR_FILE_NOT_FOUND))?;
    execute(Some("runas"), &exe.to_string_lossy(), args, None, 0)?.ok_or_else(WinError::last)
}

/// The "Open" dialog of Windows; blocks until it is closed. `filter` names the kind of file.
pub fn pick_file(owner: isize, filter: &str) -> Option<String> {
    let filter: Vec<u16> = format!("{filter}\0*.exe;*.com;*.bat;*.cmd\0*.*\0*.*\0\0").encode_utf16().collect();
    let mut file = vec![0u16; 32_768];
    unsafe {
        CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let mut o: OPENFILENAMEW = std::mem::zeroed();
        o.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        o.hwndOwner = owner as HWND;
        o.lpstrFilter = filter.as_ptr();
        o.lpstrFile = file.as_mut_ptr();
        o.nMaxFile = file.len() as u32;
        o.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR | OFN_DONTADDTORECENT;
        (GetOpenFileNameW(&mut o) != 0).then(|| from_wide(&file))
    }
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
