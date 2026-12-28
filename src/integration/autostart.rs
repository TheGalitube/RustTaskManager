//! "Launch on Windows startup" through the per-user Run key. No service, no scheduled task.
use crate::platform::windows::registry::{Hive, Key, Value};
use crate::platform::windows::{Result, WinError, shell::quote};

const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const NAME: &str = "RustTaskManager";
/// Tells the program that Windows started it, not the user.
pub const FLAG: &str = "--autostart";

pub fn is_enabled() -> bool {
    Key::open(Hive::CurrentUser, RUN).ok().and_then(|k| k.string(NAME)).is_some()
}

pub fn set(on: bool) -> Result<()> {
    let k = Key::create(Hive::CurrentUser, RUN)?;
    if !on {
        return k.delete(NAME);
    }
    let exe = std::env::current_exe().map_err(|e| WinError(e.raw_os_error().unwrap_or(2) as u32))?;
    k.set(NAME, &Value::sz(&format!("{} {FLAG}", quote(&exe.to_string_lossy()))))
}
