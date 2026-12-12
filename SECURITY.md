# Security policy

## Supported versions

Only the latest release of Watermelon is supported. The project is in closed
development and does not maintain parallel release lines.

## Reporting a vulnerability

Report vulnerabilities privately through the repository security advisory form.
Do not open a public issue for a vulnerability that could put users at risk.

Include the version, the operating system build, the steps to reproduce and,
when available, the relevant log lines from `%LOCALAPPDATA%\Watermelon\logs`.
Logs redact credentials before writing, but review the excerpt before sending.

## Scope

In scope:

- the core daemon and its IPC channel;
- toolchain download, signature verification and extraction;
- path handling and the library;
- the desktop application.

Out of scope:

- vulnerabilities in yt-dlp, ffmpeg, Deno, aria2 or Python that are fixed by
  updating the component through the normal toolchain flow;
- sites that block downloads or change their markup;
- issues that require an already compromised administrator account.

## Design commitments

- The update and toolchain manifests are signed with Ed25519; a downloaded
  artifact is never used before its SHA-256 matches the signed manifest.
- Processes run without a shell, with an isolated environment and inside a job
  object that terminates the whole tree.
- Secrets live in the Windows credential store, never in the database.
- No telemetry is collected.

## Repository hygiene

The repository is public. The signing key, tokens, cookies and local data are
never committed:

- `secrets/` is ignored and CI fails if it appears in the working tree or in
  `git ls-files`;
- secret scanning push protection is enabled on the repository;
- the only key material in the tree is the Ed25519 public key, which is safe to
  publish and is required to verify manifests.

If the private signing key is ever exposed, treat every published manifest as
untrusted, rotate the key, rebuild the application with the new public key and
republish the toolchain and application releases.
