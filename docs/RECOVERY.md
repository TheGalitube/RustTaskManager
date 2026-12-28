# Recovery: getting the Windows Task Manager back

RustTaskManager never changes, renames or deletes `taskmgr.exe`. The replacement is one registry
value. While it exists, Windows starts RustTaskManager wherever it would start Task Manager.

## If RustTaskManager still starts

Settings → Replace Task Manager → **Restore Windows Task Manager**, or in a terminal:

```powershell
& "C:\Program Files\RustTaskManager\RustTaskManager.exe" --restore-taskmgr
```

Without changing anything, the button *Open Windows Task Manager* in the settings (or `--original`)
starts the original once.

## If RustTaskManager is broken, blocked or deleted

Ctrl+Shift+Esc does nothing in that case, because Windows still looks for our file.
Use one of these ways. None of them needs RustTaskManager.

**1. Recovery script.** Right-click `C:\Program Files\RustTaskManager\recovery\Restore-TaskManager.cmd`
and choose *Run as administrator*. The portable ZIP and the repository (`recovery/`) contain it too.
It also puts back a replacement that was active before ours (Process Explorer, for example), and it
leaves the value alone if it belongs to another program.

**2. One command** in a terminal opened as administrator:

```
reg delete "HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe" /v Debugger /f
```

**3. Registry Editor.** Press Win+R, enter `regedit`, open
`HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe`
and delete the value `Debugger`. Leave everything else as it is.

If Explorer is gone as well: press Ctrl+Alt+Del, sign out, or hold Shift while choosing *Restart* to
reach safe mode, then use way 2 or 3.

The change takes effect at once. No restart is needed.

## What exactly is stored

| Location (HKLM) | Value | Meaning |
|---|---|---|
| `…\Image File Execution Options\taskmgr.exe` | `Debugger` | `"C:\Program Files\RustTaskManager\RustTaskManager.exe" --taskmgr` |
| `SOFTWARE\RustTaskManager\Integration` | `PreviousDebugger` | The value that was there before, with its type |
| | `KeyExisted` | Whether the first key existed before |
| | `Active` | The replacement was switched on by us |

Uninstalling restores Task Manager first. If that fails, the uninstaller stops and removes nothing.
