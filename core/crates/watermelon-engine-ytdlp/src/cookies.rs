//! Browser cookie extraction.
//!
//! yt-dlp already contains a browser cookie reader, including the handling of
//! Chromium app-bound encryption. The adapter invokes it through the managed
//! Python environment and returns a Netscape file; the core parses and stores
//! the result itself. Keeping one implementation of the browser formats avoids
//! a second copy that drifts from upstream.

use std::time::Duration;

use watermelon_domain::{CookieBrowser, EngineErrorKind};
use watermelon_engine_api::{EngineContext, EngineError};
use watermelon_ports::ProcessSpec;

const MAX_COOKIE_BYTES: u64 = 32 * 1024 * 1024;
const EXTRACTION_TIMEOUT: Duration = Duration::from_secs(180);

/// Runs inside the managed Python environment.
///
/// `extract_cookies_from_browser` opens the browser profile database and
/// decrypts values with the same code path yt-dlp uses for its own
/// `--cookies-from-browser` option.
const SCRIPT: &str = r#"
import sys

from yt_dlp.cookies import extract_cookies_from_browser

browser = sys.argv[1]
profile = sys.argv[2] or None
target = sys.argv[3]
jar = extract_cookies_from_browser(browser, profile)
jar.save(target, ignore_discard=True, ignore_expires=True)
"#;

/// Extracts cookies from a browser profile and returns the Netscape document.
pub async fn extract(
    context: &EngineContext,
    browser: CookieBrowser,
    profile: Option<&str>,
) -> Result<String, EngineError> {
    let directory = context.data_dir.join("network").join("tmp");
    std::fs::create_dir_all(&directory)
        .map_err(|error| EngineError::new(EngineErrorKind::Cookies, error.to_string()))?;
    let target = directory.join(format!("cookies-{}.txt", unique_suffix()));

    let spec = ProcessSpec::new(context.paths.venv_python.clone(), context.data_dir.clone())
        .args([
            "-c",
            SCRIPT,
            browser.as_str(),
            profile.unwrap_or(""),
            &target.to_string_lossy(),
        ])
        .env("PYTHONNOUSERSITE", "1")
        .env("PYTHONUTF8", "1");

    let result = tokio::time::timeout(
        EXTRACTION_TIMEOUT,
        context.process.run_capture(spec, context.cancel.clone()),
    )
    .await;

    let output = match result {
        Ok(Ok(output)) if output.canceled => {
            let _ = std::fs::remove_file(&target);
            return Err(EngineError::canceled());
        }
        Ok(Ok(output)) => output,
        Ok(Err(error)) => {
            let _ = std::fs::remove_file(&target);
            return Err(EngineError::new(
                EngineErrorKind::Cookies,
                error.to_string(),
            ));
        }
        Err(_) => {
            let _ = std::fs::remove_file(&target);
            return Err(EngineError::new(
                EngineErrorKind::Cookies,
                "cookie extraction timed out",
            ));
        }
    };

    if output.exit_code != Some(0) {
        let _ = std::fs::remove_file(&target);
        return Err(crate::error_map::classify(&output.stderr, output.exit_code));
    }

    let size = match std::fs::metadata(&target) {
        Ok(metadata) => metadata.len(),
        Err(error) => {
            return Err(EngineError::new(
                EngineErrorKind::Cookies,
                error.to_string(),
            ));
        }
    };
    if size > MAX_COOKIE_BYTES {
        let _ = std::fs::remove_file(&target);
        return Err(EngineError::new(
            EngineErrorKind::Cookies,
            "cookie file is too large",
        ));
    }
    let bytes = match std::fs::read(&target) {
        Ok(bytes) => bytes,
        Err(error) => {
            let _ = std::fs::remove_file(&target);
            return Err(EngineError::new(
                EngineErrorKind::Cookies,
                error.to_string(),
            ));
        }
    };
    let _ = std::fs::remove_file(&target);
    String::from_utf8(bytes)
        .map_err(|error| EngineError::new(EngineErrorKind::Cookies, error.to_string()))
}

fn unique_suffix() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let counter = NEXT.fetch_add(1, Ordering::SeqCst);
    format!("{}-{nanos:x}-{counter}", std::process::id())
}
