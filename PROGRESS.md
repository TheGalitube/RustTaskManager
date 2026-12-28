# Progress

State on 28 December 2026: version 0.1.0 is complete in code. All tests pass on the development
computer (Windows 11 Pro build 26200, English, Ryzen 7 5800X, RTX 5070). The current beta is 0.1.0-beta.3.

| Phase | State |
|---|---|
| 1 Foundation | done |
| 2 Processes | done |
| 3 Performance | done |
| 4 Details, services, startup, users, history | done |
| 5 Settings, languages, integration, recovery | done, the live replacement is not tried |
| 6 Gaming Mode, mini monitor, alerts, extras | done |
| 7 Measuring, installer, documents, release | first beta; the points below are open |

## Verified

- Unit tests, `tests/ui.rs` (every page in both languages and themes, context menu, ending a real
  process, dialogs, random input) and `tests/sampling.rs` (accuracy, 60 starting and ending processes,
  stale process IDs, leaks)
- The real window: start, minimise and restore, second start, handover from a Task Manager start, mini
  monitor, closing
- Closing and minimising to the notification area and coming back through a second start
- Priority, affinity and efficiency mode on a child process, read back from Windows
- The recovery script, on a copy that uses scratch keys: nothing set, foreign value, our value, our value
  with an earlier one, value of type `REG_EXPAND_SZ`
- The installer compiles for stable and beta version numbers

## Not verified

These need another computer, administrator rights or a decision by the owner:

- [ ] The six ways to open Task Manager while it is replaced ([table](docs/COMPATIBILITY.md)). Turning the
      replacement on and off with 0.1.0-beta.1 wrote and removed the registry value as intended.
- [ ] Updating and uninstalling. Installing 0.1.0-beta.1 worked on Windows 11.
- [ ] Everything that needs administrator rights: disk and network per process, services, sessions of
      other users, startup impact, `--original`
- [ ] Windows 10 22H2, and Windows in German
- [ ] AMD and Intel GPUs, several GPUs, computers without a GPU
- [ ] Sleep and hibernation, plugging in devices, several monitors with different scaling
- [ ] Alerts as real notifications, tray menu clicks, start with Windows
- [ ] The title row with several monitors of different scaling, and the snap layouts with a real mouse
- [ ] A complete update from within the installed program. Check, download, checksum and the waiting of
  the installer (with a harmless copy, without administrator rights) are tested individually
- [ ] The start menu entry that restores the Windows Task Manager, with the question for administrator rights
