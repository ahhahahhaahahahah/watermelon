//! Workspace maintenance tasks.
//!
//! `check-architecture` guards the dependency rules, `sign-manifest` signs a
//! release manifest with the key stored outside the repository, `hash` prints a
//! digest for a release artifact, `verify-manifest` checks a detached signature,
//! `verify-config` prints the compiled release channel and `verify-archive`
//! extracts a published artifact with the same code the installer uses.

use std::path::{Path, PathBuf};

use base64::Engine;
use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let result = match arguments.first().map(String::as_str) {
        Some("check-architecture") => check_architecture(),
        Some("sign-manifest") => sign_manifest(&arguments[1..]),
        Some("hash") => hash(&arguments[1..]),
        Some("verify-manifest") => verify_manifest(&arguments[1..]),
        Some("verify-config") => verify_config(&arguments[1..]),
        Some("verify-archive") => verify_archive(&arguments[1..]),
        _ => {
            eprintln!(
                "usage: xtask <check-architecture|sign-manifest <file> <key>|hash <file>|verify-manifest <file> <sig>|verify-config [--require-repository]|verify-archive <zip|tar.gz> <archive> <destination> [root]>"
            );
            std::process::exit(2);
        }
    };
    if let Err(error) = result {
        eprintln!("xtask: {error}");
        std::process::exit(1);
    }
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn check_architecture() -> Result<(), String> {
    let root = workspace_root();
    let rules: Vec<(&str, Vec<&str>)> = vec![
        (
            "core/crates/watermelon-domain/Cargo.toml",
            vec![
                "rusqlite",
                "reqwest",
                "tokio",
                "windows",
                "watermelon-ports",
            ],
        ),
        (
            "core/crates/watermelon-ports/Cargo.toml",
            vec!["rusqlite", "reqwest", "windows"],
        ),
        (
            "core/crates/watermelon-engine-api/Cargo.toml",
            vec!["rusqlite", "reqwest", "windows"],
        ),
        (
            "core/crates/watermelon-application/Cargo.toml",
            vec![
                "rusqlite",
                "reqwest",
                "windows",
                "watermelon-infrastructure",
            ],
        ),
        (
            "core/crates/watermelon-ipc/Cargo.toml",
            vec![
                "watermelon-ports",
                "watermelon-domain",
                "rusqlite",
                "windows",
            ],
        ),
        (
            "core/crates/watermelon-core/Cargo.toml",
            vec!["watermelon-platform", "windows"],
        ),
    ];

    let mut violations = Vec::new();
    for (file, forbidden) in &rules {
        let path = root.join(file);
        let content = std::fs::read_to_string(&path)
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        for dependency in forbidden {
            if content.contains(&format!("{dependency} "))
                || content.contains(&format!("{dependency}="))
            {
                violations.push(format!("{} must not depend on {dependency}", file));
            }
        }
    }

    let desktop = root.join("desktop/src/Watermelon.Desktop/Watermelon.Desktop.csproj");
    if desktop.exists() {
        let content = std::fs::read_to_string(&desktop).map_err(|error| error.to_string())?;
        if content.contains("Watermelon.Ipc") || content.contains("Grpc.Tools") {
            violations.push(
                "Watermelon.Desktop must not reference the IPC package directly; use Watermelon.CoreClient"
                    .to_string(),
            );
        }
    }

    if violations.is_empty() {
        println!("architecture check passed");
        Ok(())
    } else {
        for violation in &violations {
            eprintln!("{violation}");
        }
        Err(format!("{} architecture violations", violations.len()))
    }
}

fn sign_manifest(arguments: &[String]) -> Result<(), String> {
    let file = arguments
        .first()
        .ok_or_else(|| "manifest path is required".to_string())?;
    let key_path = arguments
        .get(1)
        .ok_or_else(|| "signing key path is required".to_string())?;

    let raw = std::fs::read(file).map_err(|error| error.to_string())?;
    let key_b64 = std::fs::read_to_string(key_path).map_err(|error| error.to_string())?;
    let key_bytes = base64::engine::general_purpose::STANDARD
        .decode(key_b64.trim())
        .map_err(|error| error.to_string())?;
    let key_array: [u8; 32] = key_bytes
        .try_into()
        .map_err(|_| "signing key must be 32 bytes".to_string())?;
    let key = SigningKey::from_bytes(&key_array);

    let signature = key.sign(&raw);
    let encoded = base64::engine::general_purpose::STANDARD.encode(signature.to_bytes());
    let signature_path = format!("{file}.sig");
    std::fs::write(&signature_path, encoded).map_err(|error| error.to_string())?;
    println!("signature written to {signature_path}");
    Ok(())
}

fn verify_manifest(arguments: &[String]) -> Result<(), String> {
    let file = arguments
        .first()
        .ok_or_else(|| "manifest path is required".to_string())?;
    let signature_path = arguments
        .get(1)
        .ok_or_else(|| "signature path is required".to_string())?;
    let raw = std::fs::read(file).map_err(|error| error.to_string())?;
    let signature = std::fs::read_to_string(signature_path).map_err(|error| error.to_string())?;
    watermelon_toolchain::ToolchainSignature::verify(&raw, &signature)
        .map_err(|error| error.to_string())?;
    println!("signature verified");
    Ok(())
}

fn hash(arguments: &[String]) -> Result<(), String> {
    let file = arguments
        .first()
        .ok_or_else(|| "file path is required".to_string())?;
    let bytes = std::fs::read(file).map_err(|error| error.to_string())?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    println!("{}", hex::encode(hasher.finalize()));
    Ok(())
}

/// Prints the release channel compiled into the binary and rejects a release
/// build that was produced without one.
fn verify_config(arguments: &[String]) -> Result<(), String> {
    let require_repository = arguments
        .iter()
        .any(|value| value == "--require-repository");
    let repository = watermelon_domain::REPOSITORY_SLUG;
    let toolchain = watermelon_domain::default_toolchain_manifest_url();
    let update = watermelon_domain::default_update_manifest_url();

    println!("repository        {repository}");
    println!(
        "toolchain tag     {}",
        watermelon_domain::TOOLCHAIN_RELEASE_TAG
    );
    println!("toolchain manifest {toolchain}");
    println!("update manifest    {update}");
    println!(
        "signing key        {}",
        watermelon_toolchain::MANIFEST_PUBLIC_KEY_B64
    );

    if require_repository && !watermelon_domain::REPOSITORY_FROM_ENV {
        return Err(
            "WATERMELON_REPOSITORY is not set; a release build must inject the repository slug"
                .to_string(),
        );
    }
    if !repository.contains('/') {
        return Err(format!("`{repository}` is not an owner/name slug"));
    }
    Ok(())
}

/// Extracts an archive with the installer code path and prints the result.
///
/// It exists so a published artifact can be validated on the machine that
/// builds the release, using the exact extraction rules the application applies
/// at install time. An unsafe entry must fail, not be skipped silently.
fn verify_archive(arguments: &[String]) -> Result<(), String> {
    let kind = arguments
        .first()
        .ok_or_else(|| "archive kind is required: zip or tar.gz".to_string())?;
    let archive = arguments
        .get(1)
        .ok_or_else(|| "archive path is required".to_string())?;
    let destination = arguments
        .get(2)
        .ok_or_else(|| "destination is required".to_string())?;
    let root = arguments.get(3).map(String::as_str);

    let destination = PathBuf::from(destination);
    if destination.exists() {
        std::fs::remove_dir_all(&destination).map_err(|error| error.to_string())?;
    }
    std::fs::create_dir_all(&destination).map_err(|error| error.to_string())?;

    let archive = PathBuf::from(archive);
    match kind.as_str() {
        "zip" => watermelon_toolchain::extract_zip(&archive, &destination, root),
        "tar.gz" => watermelon_toolchain::extract_tar_gz(&archive, &destination, root),
        other => return Err(format!("unsupported archive kind `{other}`")),
    }
    .map_err(|error| error.to_string())?;

    let mut files = 0usize;
    let mut bytes: u64 = 0;
    let mut stack = vec![destination.clone()];
    while let Some(directory) = stack.pop() {
        for entry in std::fs::read_dir(&directory).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            let metadata = entry.metadata().map_err(|error| error.to_string())?;
            if metadata.is_dir() {
                stack.push(entry.path());
            } else {
                files += 1;
                bytes += metadata.len();
            }
        }
    }
    println!(
        "extracted {files} files, {bytes} bytes into {}",
        destination.display()
    );
    Ok(())
}
