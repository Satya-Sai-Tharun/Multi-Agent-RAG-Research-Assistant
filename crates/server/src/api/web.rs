//! Serves the web app that `trunk build` made.

use std::path::Path;

use anyhow::{Context, Result};
use axum::{
    Router,
    http::{HeaderValue, header},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use tower_http::{
    compression::CompressionLayer, services::ServeDir, set_header::SetResponseHeaderLayer,
};

/// Without the app only the API is served, which is enough for `rag eval`.
pub fn router(dir: &Path) -> Result<Option<Router>> {
    let index = match std::fs::read_to_string(dir.join("index.html")) {
        Ok(index) => index,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            tracing::warn!(dir = %dir.display(), "no web app found, serving only the API");
            return Ok(None);
        }
        Err(error) => return Err(error).context("cannot read the web app"),
    };
    let policy = HeaderValue::from_str(&policy(&index)).context("cannot build the policy")?;
    let set = SetResponseHeaderLayer::overriding;
    Ok(Some(
        Router::new()
            .fallback_service(ServeDir::new(dir))
            .layer(CompressionLayer::new())
            .layer(set(header::CONTENT_SECURITY_POLICY, policy))
            .layer(set(
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ))
            .layer(set(
                header::REFERRER_POLICY,
                HeaderValue::from_static("no-referrer"),
            ))
            // The browser asks each time whether its copy is current.
            .layer(set(
                header::CACHE_CONTROL,
                HeaderValue::from_static("no-cache"),
            )),
    ))
}

/// A second line of defence if model output ever gets past the Markdown filter: no script
/// but our own runs, and nothing can be sent to or loaded from another server.
fn policy(index: &str) -> String {
    // Trunk starts the app with an inline script, which is allowed by its hash.
    let hashes: String = index
        .split("<script")
        .skip(1)
        .filter_map(|part| part.split_once('>')?.1.split_once("</script>"))
        .filter(|(script, _)| !script.is_empty())
        .map(|(script, _)| format!(" 'sha256-{}'", STANDARD.encode(Sha256::digest(script))))
        .collect();
    format!(
        "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'{hashes}; style-src 'self'; \
         connect-src 'self'; img-src 'self'; base-uri 'none'; form-action 'self'; \
         frame-ancestors 'none'"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_policy_allows_exactly_the_scripts_in_the_page() {
        let policy =
            policy("<script type=\"module\">alert(1)</script><script src=\"/a.js\"></script>");
        // printf 'alert(1)' | openssl dgst -sha256 -binary | base64
        let hash = "'sha256-bhHHL3z2vDgxUt0W3dWQOrprscmda2Y5pLsLg4GF+pI='";
        assert!(
            policy.contains(&format!("'wasm-unsafe-eval' {hash};")),
            "{policy}"
        );
        assert!(!policy.contains("unsafe-inline"));
    }
}
