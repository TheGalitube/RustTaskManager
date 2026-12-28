# Contributing

## Branches

| Branch | Purpose | Releases |
|---|---|---|
| `main` | Stable versions only | tag `v1.2.3` |
| `dev` | All development | tag `v1.2.3-beta.4`, published as pre-release |

Open pull requests against `dev`. For a stable release, `dev` is merged into `main` and tagged there.
The release workflow refuses a tag that is on the wrong branch or does not match `Cargo.toml`.

## Building

Needs stable Rust (MSVC toolchain, x64) on Windows 10 22H2 or 11, and
[Inno Setup 6](https://jrsoftware.org/isinfo.php) for the installer.

```powershell
cargo build --release
```
```powershell
& "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" /DVersion=0.1.0 installer\RustTaskManager.iss
```

`cargo build --profile quick` gives an optimised program without the slow final linking step.

## Before a pull request

```powershell
cargo fmt --check; cargo clippy --all-targets -- -D warnings; cargo test
```

`tests/ui.rs` drives the real interface without a window. Set `RTM_CAPTURE` to a folder to get an image
of every page. Set `RTM_CONFIG_DIR` to try the program without touching your own settings.

## Rules

- **No invented values.** A value that cannot be read is `None` and shows as "N/A" with the reason.
- **Check the identity.** Every action on a process takes a `ProcKey` (PID and creation time) and
  verifies it on the handle that performs the action.
- **Unsafe code** belongs in `src/platform/windows`, with owned handles. The few exceptions outside (ETW,
  COM set-up of the metadata thread) are isolated in their files. Pages contain none.
- **Nothing slow on the UI thread.** Use the sampler, the metadata resolver or `Jobs`.
- **Texts** go into `locales/en.json` and `locales/de.json`; a test compares the keys.
- **No system change without consent.** Tests write to scratch keys under HKCU, never to HKLM.
