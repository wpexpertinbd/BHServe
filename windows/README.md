# BHServe for Windows

Windows shares its source with macOS and Linux: the app in [`../app`](../app), the engine (`bhserve.exe`) in
[`../crates/bhserve-core`](../crates/bhserve-core), where the Windows files are called `win_*.rs`, and `bhserve-admin.exe`,
the only part that runs as administrator, in [`../crates/bhserve-admin`](../crates/bhserve-admin). This folder has the tests
that need Windows, and [what to do about an antivirus warning](ANTIVIRUS.md).

## How it works here

- Everything is in `%LOCALAPPDATA%\BHServe`; the servers are portable downloads in its folder `bin`.
- PHP runs as `php-cgi.exe` on a port of its own, `9100 + 10 × major + minor` (8.4 → 9184), and nginx or Apache asks it there.
- `*.test` names are in Windows' hosts file. That, trusting the local certificates and Microsoft's C++ runtime need the
  administrator: Windows asks once for each of these tasks. `BHSERVE_SKIP_HOSTS=1` leaves the hosts file alone (for tests).
- Servers listen on `127.0.0.1` only.

## Build and test

On Windows with Rust, Node 22 and [Inno Setup 6](https://jrsoftware.org/isdl.php):

```powershell
app\scripts\build-windows.ps1                # -> app\dist-windows\BHServe-Setup-<version>.exe
cargo test
cargo build -p bhserve-core -p bhserve-admin --examples
windows\tests\careful.ps1 -Engine target.noindex\debug\bhserve-engine.exe      # a folder of its own, no servers
```

`windows\tests\commands.ps1` starts real servers, `same-work.ps1` and `compare.ps1` compare with an older version. Their
first lines say how to use them; GitHub runs them all (`.github/workflows/tauri.yml`).

The installer and the programs are not signed yet, so SmartScreen says "Windows protected your PC": **More info → Run
anyway**. Each release has a `.sig` file, BHServe's own signature, which the app checks before it installs an update.
