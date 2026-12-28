# Virus scanners

Some scanners may remove RustTaskManager although it is harmless. On 28 December 2026 VirusTotal listed
no detection for the 0.1.0-beta.1 program file, so scanners that react judge behaviour or reputation.

## Why it can happen

- **No signature and few users.** Every new version is an unknown file.
- **Replacing Task Manager** uses the Windows setting *Image File Execution Options*. Process Explorer
  uses the same one, and so does malware. It is off by default.
- *Update now* downloads the installer to the temporary folder and starts it. This happens only after your
  click, and only if the checksum is the one GitHub states.
- *Run as another user* (experimental, off by default) needs a service named `RustTaskManagerRunAs-…` for
  system accounts and special logon types. It exists only for the start of the chosen program. Remote
  administration tools work the same way, and so do attackers. The code is part of the program file even
  while the option is off.
- A task manager reads and ends other processes, which scanners watch closely.

RustTaskManager is not packed or obfuscated and does not try to hide from scanners.

## If it was removed

1. If RustTaskManager replaced Task Manager, Ctrl+Shift+Esc now does nothing. Start *Restore Windows Task
   Manager* from the start menu, or follow [RECOVERY.md](RECOVERY.md).
2. Compare the checksum of the download with `SHA256SUMS.txt` of the release. If it differs, delete the file.
3. Note the name of the scanner and of the detection and open an
   [issue](https://github.com/TheGalitube/RustTaskManager/issues).
4. Report the false alarm to the maker of the scanner, for Microsoft Defender at
   <https://www.microsoft.com/wdsi/filesubmission>.

Add an exception only if the checksum matches, and only for this program, not for a whole folder of
downloads. Never turn the scanner off.

## What would solve it

A code signing certificate. It gives every version the same known publisher. See the
[roadmap](../ROADMAP.md).
