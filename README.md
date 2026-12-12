# Watermelon

Watermelon is a Windows download manager for yt-dlp with a native Avalonia
interface and a headless Rust core. The core owns every download, the UI only
renders state and sends commands over a typed IPC channel.

## Requirements

- Windows 11 22H2 (build 22621) or newer, x64
- Rust stable (MSVC toolchain)
- .NET SDK 10
- Visual Studio Build Tools with the C++ workload (Rust linker)

## Build

```powershell
cargo build --release
dotnet build desktop/Watermelon.sln -c Release
```

The daemon binary is `target/release/watermelon-daemon.exe`, the command line
client is `target/release/watermelon-cli.exe`. The desktop application starts
the daemon as a sidecar and connects over the named pipe.

For a complete distribution and installer:

```powershell
./scripts/build.ps1
```

The script resolves the release repository, bakes it into the binary, verifies
the release configuration and produces `dist/Watermelon-<version>-Setup.exe`.
The installer is per-user, requires no administrator rights and keeps user data
on uninstall.

## Command line

```powershell
watermelon-cli info
watermelon-cli add https://example.com/video
watermelon-cli jobs
watermelon-cli tasks --job <job-id>
watermelon-cli library
watermelon-cli tools
watermelon-cli tools-install
watermelon-cli tools-check --set <set-id>
watermelon-cli tools-activate --set <set-id>
watermelon-cli logs --lines 200
watermelon-cli shutdown
```

The CLI connects to the same core as the desktop application. Only one core
instance owns a data directory; the application and the CLI share it.

## Behavior

- Closing the window keeps the core and active downloads running in the tray.
- Quitting from the tray stops the client; the core keeps working so a download
  is never interrupted by closing a window. Use `watermelon-cli shutdown` or
  the Shutdown action to stop the core.
- Pause keeps partial files so a task can resume; cancel removes staging.
- A task is complete only after its files are moved and recorded in the library.

## Toolchain

Watermelon installs and verifies its own toolchain: a standalone Python
runtime, yt-dlp, curl_cffi, mutagen, Deno, aria2c, ffmpeg and ffprobe. The
manifest is signed with Ed25519 and every artifact is verified by SHA-256
before use.

The toolchain is published on its own prerelease under the `toolchain` tag, so
an application release never moves the toolchain channel. The manifest URL is
configurable in Settings and defaults to the channel compiled into the binary.

### Publishing the toolchain

```powershell
./scripts/fetch-toolchain.ps1
./scripts/publish-toolchain.ps1 -Upload
```

`fetch-toolchain.ps1` downloads the pinned components, resolves the Python
wheels with the real target interpreter and writes `scripts/toolchain-lock.json`
plus the normalized archives. `publish-toolchain.ps1` turns that lock into a
signed manifest and uploads everything.

The signing key is never committed. It lives in `secrets/`, which is excluded
from version control; keep a copy outside the machine, because losing it means
published manifests no longer verify in shipped binaries.

### Publishing the application

```powershell
./scripts/publish-release.ps1
```

The script builds the installer, hashes it, writes and signs
`update-manifest.json`, and publishes the release with the `latest` marker that
the application polls for updates.

## Layout

- `protocol/` - Protobuf contract shared by Rust and C#
- `core/crates/watermelon-domain` - entities, state machines, naming rules
- `core/crates/watermelon-ports` - ports implemented by infrastructure
- `core/crates/watermelon-engine-api` - engine contract
- `core/crates/watermelon-engine-ytdlp` - yt-dlp adapter
- `core/crates/watermelon-application` - job factory and finalizer
- `core/crates/watermelon-infrastructure` - SQLite, files, HTTP, secrets, logs
- `core/crates/watermelon-platform` - Windows process and path integration
- `core/crates/watermelon-toolchain` - signed toolchain installation
- `core/crates/watermelon-ipc` - framing, server, client
- `core/crates/watermelon-core` - scheduler, services, API
- `desktop/` - Avalonia application and CoreClient
- `installer/` - Inno Setup script
- `scripts/` - release build, toolchain publishing, notices

## License

MIT. Third-party components keep their own licenses and are distributed as
separate processes and packages with notices and source links.
