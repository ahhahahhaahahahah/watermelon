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
watermelon-cli add https://example.com/video --quality 1080p
watermelon-cli probe https://example.com/video
watermelon-cli search "query" --limit 10
watermelon-cli jobs
watermelon-cli tasks --job <job-id>
watermelon-cli library
watermelon-cli tools
watermelon-cli tools-install
watermelon-cli tools-check --set <set-id>
watermelon-cli tools-activate --set <set-id>
watermelon-cli cookies
watermelon-cli cookies-collect --browser chrome
watermelon-cli cookies-import --path cookies.txt
watermelon-cli network-test --proxy http://127.0.0.1:8080
watermelon-cli network-set --proxy socks5h://user:password@127.0.0.1:1080
watermelon-cli logs --lines 200
watermelon-cli shutdown
```

The CLI connects to the same core as the desktop application. Only one core
instance owns a data directory; the application and the CLI share it. Every
operation available in the desktop application is available over the same
typed channel, so the core can run headless.

## Network

Proxy and cookie configuration is global: it belongs to the network, not to a
single download. A job stores only download behavior, so a proxy or cookie jar
changed later applies to the next probe or task without rewriting history.

- Proxy modes are `disabled` and `manual`. Manual mode supports `http`,
  `https`, `socks5` and `socks5h`, optional basic authentication and host
  suffixes that bypass the proxy.
- The proxy password lives in Windows Credential Manager. Settings carry only
  the fact that a password exists; it never appears in a settings snapshot, a
  job record or a log.
- The HTTP client used for toolchain downloads and update checks honors the
  same proxy. A saved change rebuilds it immediately.
- Cookies are collected from a browser profile by yt-dlp's own extractor,
  parsed by the core, encrypted with DPAPI and stored outside the database.
  Only metadata (source, domains, count, expiry) is kept in SQLite.
- A jar is materialized into a temporary file in the data directory for the
  duration of an engine call. The file is removed when the call ends, and
  leftovers from an interrupted process are cleaned at startup.
- A Netscape `cookies.txt` file can be imported. It is the recovery path when a
  browser protects its cookie database with app-bound encryption.
- `impersonate` selects a TLS fingerprint for sites that reject the default
  client.

The core never sends cookie contents over IPC. The desktop application sees
only jar metadata and the fact that a proxy password is stored.

## Search

A source is either a URL or a search query. A search is resolved by the engine
into a manifest of items, and every task then carries the concrete item URL.
The library records the item URL, not the query, so an entry can be reopened
and a playlist entry is addressed through its playlist and index.

## Quality

A probe reports the video heights that actually exist for an item, highest
first. The add page offers only those heights, and for a mixed selection only
the heights every selected item has. `best` and `audio` remain abstract
choices. A flat playlist entry or a search result carries no format metadata,
so those items download the best available quality per item.

## Behavior

- Closing the window keeps the core and active downloads running in the tray.
- Quitting from the tray stops the client; the core keeps working so a download
  is never interrupted by closing a window. Use `watermelon-cli shutdown` or
  the Shutdown action to stop the core.
- Pause keeps partial files so a task can resume; cancel removes staging.
- A task is complete only after its files are moved and recorded in the library.

## Toolchain

Watermelon installs and verifies its own toolchain: a standalone Python
runtime, yt-dlp, yt-dlp-ejs, curl_cffi, mutagen, Deno, aria2c, ffmpeg and
ffprobe. The manifest is signed with Ed25519 and every artifact is verified by
SHA-256 before use.

The toolchain is published in two parts. Every set is uploaded once under an
immutable tag derived from its content addressed id. The stable `toolchain` tag
carries only the signed manifest and acts as a pointer to the newest set. An
application release never moves the toolchain channel, an older set stays
downloadable for rollback, and a published set can never change underneath a
running application.

The application checks the installed yt-dlp version against the range it was
built for. A set below the minimum or above the tested version is rejected
before installation or activation, so the channel cannot silently introduce
behavior the adapter was never validated against. A set without `yt-dlp-ejs` is
rejected as incomplete.

YouTube serves video streams only after its JavaScript challenge is solved.
The solver ships inside the toolchain as `yt-dlp-ejs` and runs on the bundled
Deno; the adapter refuses remote component downloads, so a job never fetches
code at runtime.

The manifest URL is configurable in Settings and defaults to the channel
compiled into the binary.

### Publishing the toolchain

```powershell
./scripts/fetch-toolchain.ps1 -Update
./scripts/publish-toolchain.ps1 -Upload
```

`fetch-toolchain.ps1` downloads the pinned components, resolves the Python
wheels with the real target interpreter and writes `scripts/toolchain-lock.json`
plus the normalized archives. The lock is the source of truth: a normal run
only verifies that the artifacts still match it, and `-Update` is the only way
to move versions. Python packages are pinned to exact versions, including
`pysocks`, which yt-dlp needs for SOCKS proxies.

`publish-toolchain.ps1` turns the lock into a signed manifest, uploads the
artifacts to the immutable set release and updates the `toolchain` pointer with
the manifest and its signature.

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
