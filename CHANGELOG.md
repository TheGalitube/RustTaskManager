# Changelog

Versions follow [Semantic Versioning](https://semver.org). Beta versions look like `0.2.0-beta.1`.

## 0.1.0-beta.4 – 28 December 2026

- *Settings → Window and start → Always start as administrator*. Windows asks on every start; whoever
  declines gets the program without these rights.
- While the program runs as administrator, *Run new task* without its checkbox and opened links start
  with normal rights. Before, they inherited those of the administrator.
- New section *Experimental*: run programs as another user, with a choice of program, account (also SYSTEM,
  LOCAL SERVICE and NETWORK SERVICE), logon type, session and desktop. Off by default.

## 0.1.0-beta.3 – 28 December 2026

- Columns can be moved: drag a title to another place. The first column stays in front.
- Dragging a border changes only that column, like everywhere in Windows; the columns behind it move
  along. In small windows a wider column jumped back at once.
- Chosen widths and the order are kept. *Reset columns* in the menu of the titles restores the defaults.
- Title, search and window buttons share one row, like in Windows Task Manager. Snapping, the snap layouts
  of the maximise button and the system menu stay those of Windows.
- Fixed: closed while maximised, the program forgot its normal window size.
- Updates from within the app: *Settings → Updates → Update now* downloads the installer from GitHub,
  compares it with the checksum GitHub states, installs it after the Windows prompt and starts the new
  version. If a check finds a new version, a hint appears above *Settings*. Portable copies still open
  the download page.
- Performance page: in small windows the values are in even columns, and the facts below them use two
  columns if there is room.

## 0.1.0-beta.2 – 28 December 2026

- Columns adapt to the window. Drag a border and it follows the pointer; double-click it to fit the
  contents. The menu of the column titles can fit all columns.
- Short transitions for pages, sidebar, switches, menus and buttons. They follow the Windows setting,
  can be turned off and rest in Gaming Mode.
- *Open Windows Task Manager* now works while it is replaced: the replacement pauses until its window
  is there. Before, it could end up in RustTaskManager again, most likely because Windows Task Manager
  starts itself a second time.
- Settings are divided into sections, and the search field finds single settings. *Replace Task Manager*
  comes second.
- The first start asks three questions: replace Task Manager, start with Windows, show the mini monitor.
  Nothing is preselected, and it can be skipped.
- Sorted by CPU, memory or another load, processes form one list; sorted by name, the sections return.
- Performance: the GPU follows memory, and quiet virtual adapters are collected under *More adapters*.
  Graphs say since when they record.
- An empty search result says so and offers to clear the search. App history no longer claims to be empty.
- The mini monitor button has a name and an entry in the menu *View*.
- *Startup impact* is hidden as long as nothing could be measured.
- Unknown command line options are reported with exit code 2 instead of being ignored.
- Fewer reasons for virus scanners to be suspicious: no debugger interface any more, complete version
  information. The start menu has an entry that restores the Windows Task Manager even if a scanner
  has removed RustTaskManager. See `docs/ANTIVIRUS.md`.
- No more warning about the system when ending an ordinary console program
- Column menu: missing text added, no longer cut off on tall windows
- Beta versions look for updates in the Beta channel; existing settings keep their channel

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
