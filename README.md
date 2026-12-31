# Watermelon

Watermelon is a Windows download manager for yt-dlp with a native Avalonia
interface and a headless Rust core. The core owns every download, the UI only
renders state and sends commands over a typed IPC channel.

## Requirements

- Windows 10 1809 (build 17763) or newer, x64
- Rust stable (MSVC toolchain)
- .NET SDK 10
- Visual Studio Build Tools with the C++ workload (Rust linker)

.NET 10 supports Windows 10 1809 on the Long-Term Servicing and Enterprise
editions; the installer refuses older builds.

## Build

```powershell
cargo build --release
dotnet build desktop/Watermelon.sln -c Release
```

Tests use the real store, filesystem and IPC framing:

```powershell
cargo test --workspace
dotnet test desktop/Watermelon.sln -c Release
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
on uninstall. A silent update stops the desktop and the core before it replaces
the files.

## Command line

```powershell
watermelon-cli info
watermelon-cli add https://example.com/video --quality 1080p --no-ads
watermelon-cli add https://example.com/video --quality audio --audio-format flac
watermelon-cli download https://example.com/video
watermelon-cli output
watermelon-cli output-set --path C:\Downloads\Watermelon
watermelon-cli probe https://example.com/video
watermelon-cli search "query" --limit 10
watermelon-cli catalog
watermelon-cli jobs
watermelon-cli tasks --job <job-id>
watermelon-cli task-pause --task <task-id>
watermelon-cli task-resume --task <task-id>
watermelon-cli task-remove --task <task-id>
watermelon-cli remove --job <job-id>
watermelon-cli settings
watermelon-cli settings-set --theme dark --language russian
watermelon-cli settings-set --quick-cap true --quick-height 1080 --quick-no-ads true
watermelon-cli settings-set --quick-audio true --quick-audio-format flac
watermelon-cli update-check
watermelon-cli update
watermelon-cli diagnostics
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
watermelon-cli network-set --disable
watermelon-cli network-set --clear-password
watermelon-cli logs --lines 200
watermelon-cli shutdown
```

`catalog` prints the choices a new job accepts, so a headless client never
carries its own copy of the supported audio formats or video heights.

The CLI connects to the same core as the desktop application. Only one core
instance owns a data directory; the application and the CLI share it. Every
operation available in the desktop application is available over the same
typed channel, so the core can run headless.

`update-check` prints the current update status without touching the network.
`update` starts the same check-and-install pass the desktop button uses.

## Desktop

The add page has one composer. The brand sits above the input instead of a page
heading, and the window has no header band: a floating gear in the top left
corner of the add page opens settings, and it disappears inside them because
that page carries its own back arrow. The brand mark is the watermelon emoji and
turns around its own center while a download is transferring.

Pasting a link and pressing **Download** sends one request: the core admits the
job to the queue immediately, then probes the URL, installs the resolved
manifest into the same job, creates its tasks and starts the preview attempts
itself. The link field is cleared on admission because the queue row already
carries the source. **Parameters** opens the download defaults without a link:
the quality ceiling, the audio mode and format, sponsor removal and the output
folder. Every choice is stored as soon as it changes, so the download button
carries no options of its own. The folder is one button that opens the system
picker, with the current path underneath.

Downloads are rendered inside the add page, below the composer, under a single
heading with a collapse control so a long history never pushes the composer out
of view. There is no separate queue tab and no row selection: **one card is one
item**, so a playlist shows every entry and each card owns its pause, resume,
folder and remove actions. An admitted job appears immediately as a pending row;
as soon as its tasks are materialized they become cards and the pending row
disappears. A card is visible before its preview attempt finishes and shows a
placeholder until the image is decoded; a source without a usable thumbnail
keeps the placeholder instead of hiding the card.

Clicking the preview or the title opens the finished file. The folder button next
to the remove action reveals it in Explorer. Dragging the preview or the title
hands the finished file to Explorer or another application. Open, reveal and drag
are available only when the item is fully downloaded and recorded in the library.
A file that was moved or deleted after the download is reported as missing: the
card never opens an unrelated folder in its place.

The composer stays centered while the page is empty and glides back to the middle
when the last card or download disappears. Enter in the link field starts the
download.

The back mouse button closes settings and does nothing anywhere else.

While an application update is installed, the window is covered by an
**Updating Watermelon** card with a progress bar. A toolchain update never
covers the page; it drives one monotonic progress bar in the settings block,
using the same scale the installer shows while downloading tools. The core folds
every component download and post-processing phase into that single bar, so a
new component never restarts the progress. After the installer replaces the
files, the new build keeps the same card until its snapshot, settings, cookies
and downloads are back from the database, so the user never sees a half-restored
page. A failed restore reports the reason instead of leaving the window covered.

Closing the window hides it to the tray. Minimizing keeps the window on the
taskbar. The window is never destroyed, so opening it from the tray always
restores the same live window. A second launch never creates a second window or
tray icon: it signals the running instance and that window comes to the front.
Quitting from the tray stops the core as well, after pausing the active jobs, so
no process keeps the database and the pipe busy with no window to serve. A core
that loses its client without a shutdown request stops itself once nothing is
connected and no job is running.

## Settings

Settings apply immediately. Every control sends a patch with only the fields
the user changed, so two clients cannot overwrite each other's unrelated
values. Theme, language, proxy and cookies are separate blocks: changing the
theme never rewrites the cookie selection.

- **Proxy** and **Cookies** are switches. While a switch is off, only its header
  and the switch are visible. Turning it off keeps the endpoint, the bypass
  list, the stored password and the selected cookie jar, so turning it on again
  restores the previous configuration.
- **Other** holds **Start with Windows**, the log folder and the release channel
  as two buttons. The update block shows the installed version and only reports
  a toolchain that is missing, outdated or broken. **Check for updates** checks
  the application release channel and the toolchain channels in one pass; a
  found update is installed immediately.

Download defaults live in the parameters card on the add page, not in settings:
the quality ceiling, the audio mode and format, sponsor removal and the output
folder.
The folder is a single choice made with the system picker. Every new job writes
there, directly in the folder: the file name is the title and the source
identifier, without a folder per channel or artist. Earlier folders stay
recorded so artifacts of previous downloads remain addressable.

## Network

Proxy and cookie configuration is global: it belongs to the network, not to a
single download.

- A manual proxy supports `http`, `https`, `socks5` and `socks5h`, optional basic
  authentication and host suffixes that bypass the proxy.
- The proxy password lives in Windows Credential Manager. Settings carry only
  the fact that a password exists; it never appears in a settings snapshot, a
  job record or a log. The password field has an explicit save action and a
  separate action deletes the stored password.
- The HTTP client used for toolchain downloads and update checks honors the
  same proxy. A saved change rebuilds it immediately.
- The switch expresses intent, not a guarantee. A proxy that is off, or on with
  an empty address, downloads directly. A configured proxy that does not answer
  fails the download with an explanation instead of silently going around it,
  because a direct request would expose the real address.
- Cookies are a switch over a selected jar. A jar is collected from a browser
  profile by yt-dlp's own extractor, parsed by the core, encrypted with DPAPI and
  stored outside the database. Only metadata (source, domains, count, expiry) is
  kept in SQLite.
- One browser profile has one jar: collecting it again updates that jar in place
  instead of adding a second row with the same source. At start the core also
  removes rows whose encrypted contents are gone and folds duplicate browser
  jars, so the list is a choice between sources, not between copies of one
  source. A row without contents is reported as unusable and cannot be selected.
- A jar is materialized into a temporary file in the data directory for the
  duration of an engine call. The file is removed when the call ends, and
  leftovers from an interrupted process are cleaned at startup.
- When a site rejects the stored session, the core re-reads the same browser
  profile, updates the same jar and repeats the probe or the transfer once with
  a fresh cookie file. A second rejection is a real authentication failure and
  reaches the user. An imported jar has no source to re-read, so it is never
  refreshed automatically.
- A Netscape `cookies.txt` file can be imported. It is the recovery path when a
  browser protects its cookie database with app-bound encryption.
- Removing the selected jar selects the newest remaining usable one. Removing
  the last jar keeps the switch on and downloads run without cookies; the list
  says that no jar is selected. A selected jar that vanished is replaced by the
  newest usable jar on the next start, and a start also repairs a stored height
  outside the accepted range, so the page never shows a setting the core cannot
  apply.
- `impersonate` selects a TLS fingerprint for sites that reject the default
  client.

The core never sends cookie contents over IPC. The desktop application sees
only jar metadata and the fact that a proxy password is stored.

## Sources

The desktop add page accepts a URL. A search remains a first class core source:
the CLI and any headless client can resolve a query into a manifest, and every
task then carries the concrete item URL. The library records the item URL, not
the query, so an entry can be reopened and a playlist entry is addressed through
its playlist and index.

## Quality

The parameters card stores the defaults every download uses. **Maximum** takes
the best available stream; a concrete height caps it and falls back to the best
stream the item offers when nothing lower exists; **Audio only** extracts the
track in the chosen container. **No ads** removes paid promotion segments with
SponsorBlock. The height and format lists come from the core, so a new format or
a second engine needs no client change. The parameters card is the only place
these choices live: the download button sends one request and the core applies
the stored set.

## Behavior

- Closing the window keeps the core and active downloads running in the tray.
- Quitting from the tray pauses the active jobs, stops the core and closes the
  application, so nothing is left running in the background. `watermelon-cli
  shutdown` stops the core on its own.
- Pause keeps partial files so a task can resume; cancel removes staging. A
  pause requested while the engine is postprocessing is deferred until that pass
  ends, because a half-written intermediate file cannot be probed.
- A card is one task. Pausing, resuming or removing a card affects only that
  item: the rest of the playlist keeps working. Removing an active card cancels
  its runner, discards its staging and its preview, and drops any record the
  runner produced while the cancellation was in flight. Removing a finished card
  deletes only the card: the file and its library record stay.
- The job follows its tasks: it is paused while an item is paused, interrupted
  while an item is interrupted, and settles into a result only when no item is
  left to run. Removing the last card removes the job.
- A failed item reports the reason it failed, so a missing tool, a full disk or a
  rejected cookie jar is visible instead of a generic failure.
- A task is complete only after its files are moved and recorded in the library.
- The scheduler runs a bounded number of transfers at once, so a large playlist
  waits in the queue instead of launching a process per item.
- The library is a core record used for duplicate detection and is available
  through `watermelon-cli library`; the desktop application does not render it.

## Toolchain

Watermelon resolves and installs the newest release of every download tool:
Python from `astral-sh/python-build-standalone`, FFmpeg from
`GyanD/codexffmpeg`, Deno from `denoland/deno`, aria2 from `aria2/aria2` and
the Python packages (yt-dlp, yt-dlp-ejs, curl_cffi, mutagen and their
dependencies) from PyPI. Versions are never pinned by the application, so the
toolchain moves independently of application releases.

The installer downloads the tools and installs them before the application is
started. Reinstalling or upgrading skips the download when a ready toolchain is
already present. The core checks the application channel and the toolchain
channels at startup and once per hour while it runs: an application update is
installed silently, and a newer toolchain is installed and activated without
asking the user. A job keeps the toolchain set it was created with, so an update
never changes the tools an existing download runs on.

The settings button runs the same pass on demand. The installer progress page
and the settings page both render the unified progress event emitted by the
daemon; the installer parses the completed and total fields of
`WM_TOOLCHAIN|stage|component|completed|total`. When an application update is
found, the installer is downloaded and verified, the core writes a restart
marker, stops and lets the daemon entry point start the installer after every
file handle is released. The installer runs silently, stops the desktop and the
core, and holds `update-install.lock` in the application directory for the whole
replacement: a core started from those binaries sees the lock and leaves before
it opens the database or the pipe, so it never keeps a file busy. The lock is
released before the new build starts. The new build sees the marker, covers the
window with the update card until its snapshot, settings, cookies and downloads
are loaded, and then removes the marker. When only the toolchain is outdated, it
is installed and activated in place without restarting the application.

Every artifact digest is recorded in the manifest and verified again before it
is unpacked. Python archives and Deno builds are additionally checked against
the checksum file their release publishes. Python wheels are resolved by `pip`
with the real target interpreter and installed offline from the downloaded
files.

The application checks the installed yt-dlp version against the range it was
built for. A set below the minimum is rejected; a newer version is accepted
with a warning, because blocking it would deny upstream fixes. A health check
runs the exact options the adapter passes, so an upstream option change fails
at install time instead of during a download.

The signing key is never committed. It lives in `secrets/`, which is excluded
from version control; keep a copy outside the machine, because losing it means
published update manifests no longer verify in shipped binaries.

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
- `core/crates/watermelon-toolchain` - live toolchain resolution and installation
- `core/crates/watermelon-ipc` - framing, server, client
- `core/crates/watermelon-core` - scheduler, services, API, update coordination
- `desktop/` - Avalonia application and CoreClient
- `installer/` - Inno Setup script
- `scripts/` - release build and notices

## License

MIT. Third-party components keep their own licenses and are distributed as
separate processes and packages with notices and source links.
