# Changelog

Versions follow [Semantic Versioning](https://semver.org). Beta versions look like `0.2.0-beta.1`.

## 0.1.0-beta.2 – 28 December 2026

- Columns adapt to the window. Drag a border and it follows the pointer; double-click it to fit the
  contents. The menu of the column titles can fit all columns.
- Short transitions for pages, sidebar, switches, menus and buttons. They follow the Windows setting,
  can be turned off and rest in Gaming Mode.
- *Open Windows Task Manager* now works while it is replaced: the replacement pauses until its window
  is there. Before, it could end up in RustTaskManager again, most likely because Windows Task Manager
  starts itself a second time.
- Fewer reasons for virus scanners to be suspicious: no debugger interface any more, complete version
  information. The start menu has an entry that restores the Windows Task Manager even if a scanner
  has removed RustTaskManager. See `docs/ANTIVIRUS.md`.
- No more warning about the system when ending an ordinary console program
- Column menu: missing text added, no longer cut off on tall windows
- Beta versions look for updates in the Beta channel

Not tested yet on a real system: opening the Windows Task Manager while it is replaced, and the
start menu entry with its question for administrator rights.

## 0.1.0-beta.1 – 28 December 2026

First public beta, for Windows. Not tested yet: installing and uninstalling, replacing Task Manager
live, features that need administrator rights, and Windows 10.

- Pages: Processes, Performance, App history, Startup apps, Users, Details, Services, Settings
- Process management: end task and tree, priority, affinity, efficiency mode, wait chain, memory dump,
  run new task, restart Explorer
- Graphs for CPU, memory, disks, network adapters and GPUs, from one minute to one hour
- Mini monitor, Gaming Mode, alerts, tray icon, favourites, CSV and JSON export
- Optional replacement of the Windows Task Manager with backup, conflict check and recovery script
- English and German, light and dark, following Windows by default
- Stable and Beta update channel; the check runs only on request or if switched on
