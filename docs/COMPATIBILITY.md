# Task Manager replacement: how it behaves

The replacement uses *Image File Execution Options*, the mechanism Process Explorer uses. It applies
to every start of `taskmgr.exe` by its name, no matter who starts it. It is off by default and is
switched on only in the settings, after a confirmation and a UAC prompt.

## Ways to open Task Manager

"Expected" follows from how the mechanism works. "Tested" means somebody tried it on a real system.
**No row has been tested yet**, because switching the replacement on changes the whole system and
needs administrator rights. The handover itself (a start with the arguments Windows passes, while the
program is already running) was tested on Windows 11 build 26200.

| Way | Windows 10 22H2 | Windows 11 | Expected |
|---|---|---|---|
| Ctrl+Shift+Esc | not tested | not tested | RustTaskManager |
| Taskbar context menu | not tested | not tested | RustTaskManager |
| Win+X | not tested | not tested | RustTaskManager |
| Win+R, `taskmgr` | not tested | not tested | RustTaskManager |
| Ctrl+Alt+Del | not tested | not tested | RustTaskManager, after returning to the desktop |
| Start menu search | not tested | not tested | RustTaskManager |

## Known limits

- **Rights.** Task Manager gets administrator rights without a prompt on default UAC settings, because
  Windows trusts its signature. A replacement does not. Windows may therefore show a UAC prompt, or
  start RustTaskManager with the rights of the caller. Protected details then stay "N/A".
- **All users.** The value applies to the whole computer. That is why only a file below Program Files
  is accepted: ordinary users cannot swap it. The portable version cannot be used as a replacement.
- **Other replacements.** If Process Explorer or another tool is registered, the settings show it and
  ask before taking over. Switching off brings the old value back.
- **Security software** may report or block changes to this registry key. Do not switch it off; leave
  the replacement disabled instead.
- **Updates.** Installing a new version keeps the path, so the replacement stays active. Windows feature
  updates can remove the value; the settings then show that it is off.
- **Secure desktop.** The entry on the Ctrl+Alt+Del screen depends on the policy *Remove Task Manager*.
  RustTaskManager does not change or bypass this policy.

## Original Task Manager while replaced

The Windows Task Manager seems to start itself a second time to gain its rights, and that second start
would be redirected too. `--original` therefore removes the registry value for a few seconds, waits for the window
and writes the value back. This needs administrator rights. If the computer fails in between, the Windows
Task Manager simply stays in charge.
