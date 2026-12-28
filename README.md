# RustTaskManager

A task manager for Windows 10 22H2 and Windows 11, written in Rust. It follows the look of the
Windows 11 Task Manager, needs little CPU time and memory, and can take its place on Ctrl+Shift+Esc.

> **Status: 0.1.0-beta.4, a beta.** Developed and tested on one computer with Windows 11.
> [PROGRESS.md](PROGRESS.md) lists what has not been verified yet, Windows 10 among it.

- **Processes, Performance, App history, Startup apps, Users, Details, Services** as in Task Manager,
  with a search that works on every list
- **More detail:** process tree, up to an hour of history, GPU sensors, memory dump, wait chain, export
- **Mini monitor, Gaming Mode and alerts**
- **English and German**, light and dark
- **Nothing in the background:** no service, no driver, no telemetry. Internet access only for updates:
  the check runs when you ask for it or switch it on, the download only after your click
- **Honest values:** what Windows does not tell is shown as "N/A" with the reason, never as zero

What is different from Task Manager: [docs/FEATURE_PARITY.md](docs/FEATURE_PARITY.md).
How fast it is: [BENCHMARKS.md](BENCHMARKS.md).

## Installing

Download the installer or the portable ZIP from
[Releases](https://github.com/TheGalitube/RustTaskManager/releases). `SHA256SUMS.txt` contains the
checksums. There are only beta versions so far. To build it yourself, see [CONTRIBUTING.md](CONTRIBUTING.md).

| | Installer | Portable |
|---|---|---|
| Location | Program Files | any folder |
| Settings | `%LOCALAPPDATA%\RustTaskManager` | `RustTaskManager-Data` next to the program |
| Can replace Task Manager | yes | no |

The files are not signed, so SmartScreen will show a warning. If a virus scanner removes the program,
see [ANTIVIRUS.md](docs/ANTIVIRUS.md).

### Stable or Beta

Settings → Updates → *Release channel*. **Stable** offers releases from the branch `main`, **Beta** also
offers pre-releases from `dev`. *Update now* downloads the
installer from GitHub, compares it with the checksum GitHub states and installs it after the Windows
prompt. Portable copies only open the download page.

## Replacing Task Manager

Settings → Replace Task Manager. This is off by default, asks for confirmation and administrator rights,
and can be undone in the same place. Uninstalling undoes it too. No Windows file is changed.

The first start offers it as well.

- How it behaves and its limits: [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md)
- If something goes wrong: [docs/RECOVERY.md](docs/RECOVERY.md)

## Administrator rights

The program starts without them. Some things need them: disk and network usage per process, details of
other users' processes, Windows' startup impact, and controlling services. Single actions ask when needed;
*Restart as administrator* gives the whole program these rights, and
*Settings → Window and start → Always start as administrator* does so on every start.

## Run as another user (experimental)

Switch it on under *Settings → Experimental*. Passwords are neither stored nor put on a command line. With
the logon types *Batch*, *Network* and *Service*, with administrator rights, or in another session, the
profile of an account that is not logged in is not loaded.

## Command line

Run `RustTaskManager.exe --help`. Useful in scripts: `--status`, `--restore-taskmgr`, `--export file.json`.

## Licence

[GNU General Public License v3](LICENSE)
