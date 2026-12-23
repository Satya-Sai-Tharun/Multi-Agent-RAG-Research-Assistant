//! Downloads a user-supplied URL without letting it reach the private network.

use std::{
    net::{IpAddr, SocketAddr},
    time::Duration,
};

use anyhow::anyhow;
use reqwest::{StatusCode, header, redirect::Policy};
use url::{Host, Url};

use super::{Failure, extract::Kind};
use crate::providers::files::MAX_FILE_SIZE;

const MAX_REDIRECTS: usize = 5;
const TIME_LIMIT: Duration = Duration::from_secs(60);

pub struct Download {
    pub kind: Kind,
    pub bytes: Vec<u8>,
}

pub async fn system_dns(host: String, port: u16) -> std::io::Result<Vec<SocketAddr>> {
    Ok(tokio::net::lookup_host((host, port)).await?.collect())
}

/// `allowed` lists hosts the operator trusts even though their address is private.
pub async fn fetch<R>(
    url: &str,
    allowed: &[String],
    resolve: impl Fn(String, u16) -> R,
) -> Result<Download, Failure>
where
    R: Future<Output = std::io::Result<Vec<SocketAddr>>>,
{
    tokio::time::timeout(TIME_LIMIT, follow(url, allowed, resolve))
        .await
        .unwrap_or_else(|_| Err(unreachable(anyhow!("timed out"))))
}

fn unreachable(error: anyhow::Error) -> Failure {
    Failure::Transient("url_unreachable", error)
}

async fn follow<R>(
    url: &str,
    allowed: &[String],
    resolve: impl Fn(String, u16) -> R,
) -> Result<Download, Failure>
where
    R: Future<Output = std::io::Result<Vec<SocketAddr>>>,
{
    let mut url = Url::parse(url).map_err(|_| Failure::Permanent("url_invalid"))?;
    // Every hop is checked again, because a public site can redirect to a private one.
    for _ in 0..=MAX_REDIRECTS {
        let response = request(&url, allowed, &resolve).await?;
        let status = response.status();
        if status.is_redirection() {
            let next = response
                .headers()
                .get(header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .ok_or(Failure::Permanent("url_not_found"))?;
            url = url
                .join(next)
                .map_err(|_| Failure::Permanent("url_invalid"))?;
            continue;
        }
        if status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
            return Err(unreachable(anyhow!("the site answered {status}")));
        }
        if !status.is_success() {
            return Err(Failure::Permanent("url_not_found"));
        }
        return read(response).await;
    }
    Err(Failure::Permanent("url_too_many_redirects"))
}

async fn request<R>(
    url: &Url,
    allowed: &[String],
    resolve: &impl Fn(String, u16) -> R,
) -> Result<reqwest::Response, Failure>
where
    R: Future<Output = std::io::Result<Vec<SocketAddr>>>,
{
    const BLOCKED: Failure = Failure::Permanent("url_blocked");
    if !matches!(url.scheme(), "http" | "https") {
        return Err(BLOCKED);
    }
    let host = url.host_str().ok_or(BLOCKED)?;
    let port = url.port_or_known_default().ok_or(BLOCKED)?;
    let addresses = match url.host().ok_or(BLOCKED)? {
        Host::Ipv4(ip) => vec![SocketAddr::new(ip.into(), port)],
        Host::Ipv6(ip) => vec![SocketAddr::new(ip.into(), port)],
        Host::Domain(name) => resolve(name.to_owned(), port)
            .await
            .map_err(|error| unreachable(error.into()))?,
    };
    if addresses.is_empty() {
        return Err(unreachable(anyhow!("the name has no address")));
    }
    let trusted = allowed.iter().any(|name| name.eq_ignore_ascii_case(host));
    if !trusted && !addresses.iter().all(|address| is_public(address.ip())) {
        return Err(BLOCKED);
    }
    // The connection uses exactly the addresses checked above. Resolving the name a
    // second time would let its owner answer differently (DNS rebinding).
    let client = reqwest::Client::builder()
        .redirect(Policy::none())
        .no_proxy()
        .resolve_to_addrs(host, &addresses)
        .connect_timeout(Duration::from_secs(10))
        .build()
        .map_err(|error| unreachable(error.into()))?;
    client
        .get(url.clone())
        .send()
        .await
        // The URL is private to the user, so it stays out of the log.
        .map_err(|error| unreachable(error.without_url().into()))
}

async fn read(mut response: reqwest::Response) -> Result<Download, Failure> {
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let mut bytes = Vec::new();
    while let Some(part) = response
        .chunk()
        .await
        .map_err(|error| unreachable(error.without_url().into()))?
    {
        if bytes.len() + part.len() > MAX_FILE_SIZE {
            return Err(Failure::Permanent("too_large"));
        }
        bytes.extend_from_slice(&part);
    }
    let kind = match content_type.as_str() {
        _ if bytes.starts_with(b"%PDF-") => Kind::Pdf,
        "text/html" | "application/xhtml+xml" => Kind::Html,
        "text/plain" | "text/markdown" => Kind::Text,
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => Kind::Docx,
        _ => return Err(Failure::Permanent("unsupported_type")),
    };
    Ok(Download { kind, bytes })
}

/// std's `is_global` is unstable. When in doubt this says no.
fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_documentation()
                || a == 0
                || (a == 100 && (64..128).contains(&b)) // carrier-grade NAT
                || (a == 192 && b == 0 && c == 0)
                || (a == 192 && b == 88 && c == 99) // 6to4 relay
                || (a == 198 && (b == 18 || b == 19)) // benchmarking
                || a >= 224) // multicast, reserved, broadcast
        }
        IpAddr::V6(ip) => {
            let [a, b, ..] = ip.segments();
            // Only 2000::/3 is public. This also refuses loopback, local, mapped and NAT64
            // addresses. Teredo and 6to4 are excluded because they embed an IPv4 address.
            (0x2000..0x4000).contains(&a)
                && !(a == 0x2001 && (b < 0x0200 || b == 0x0db8))
                && a != 0x2002
                && a != 0x3fff
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use axum::{Router, response::Redirect, routing::get};

    use super::*;

    /// A local site. Returns its port and how often /secret was requested.
    async fn site() -> (u16, Arc<AtomicUsize>) {
        let hits = Arc::new(AtomicUsize::new(0));
        let counter = hits.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let secret = move || async move {
            counter.fetch_add(1, Ordering::SeqCst);
            "secret"
        };
        let app = Router::new()
            .route("/page", get(|| async { "public text" }))
            .route("/secret", get(secret))
            .route("/to-ip", get(move || async move { Redirect::to(&format!("http://127.0.0.1:{port}/secret")) }))
            .route("/to-name", get(move || async move { Redirect::to(&format!("http://internal.test:{port}/secret")) }))
            .route("/to-file", get(|| async { Redirect::to("file:///etc/passwd") }))
            .route("/to-page", get(|| async { Redirect::to("/page") }))
            .route("/loop", get(|| async { Redirect::to("/loop") }))
            .route("/big", get(|| async { vec![b'a'; MAX_FILE_SIZE + 1] }))
            .route("/image", get(|| async { ([("content-type", "image/png")], "png") }));
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (port, hits)
    }

    async fn local(_: String, port: u16) -> std::io::Result<Vec<SocketAddr>> {
        Ok(vec![SocketAddr::from(([127, 0, 0, 1], port))])
    }

    async fn code(url: &str, allowed: &[&str]) -> &'static str {
        let allowed: Vec<String> = allowed.iter().map(|s| (*s).to_owned()).collect();
        match fetch(url, &allowed, local).await {
            Ok(_) => "ok",
            Err(Failure::Permanent(code) | Failure::Transient(code, _)) => code,
        }
    }

    #[test]
    fn only_public_addresses_pass() {
        for ip in ["93.184.216.34", "1.1.1.1", "100.128.0.1", "2606:4700::1111"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "127.0.0.1",
            "10.0.0.1",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "0.0.0.0",
            "100.64.0.1",
            "198.18.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "fe80::1",
            "fd00::1",
            "::ffff:127.0.0.1",
            "64:ff9b::7f00:1",
            "2002:7f00:1::",
            "2001:db8::1",
            "ff02::1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[tokio::test]
    async fn private_targets_are_blocked_however_they_are_written() {
        let (port, hits) = site().await;
        for url in [
            format!("http://127.0.0.1:{port}/secret"),
            format!("http://2130706433:{port}/secret"),
            format!("http://0x7f.1:{port}/secret"),
            format!("http://[::ffff:127.0.0.1]:{port}/secret"),
            format!("http://rebind.test:{port}/secret"),
            "file:///etc/passwd".to_owned(),
        ] {
            assert_eq!(code(&url, &[]).await, "url_blocked", "{url}");
        }
        assert_eq!(hits.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn every_redirect_is_checked() {
        let (port, hits) = site().await;
        let at = |path: &str| format!("http://site.test:{port}{path}");
        assert_eq!(code(&at("/to-page"), &["site.test"]).await, "ok");
        for path in ["/to-ip", "/to-name", "/to-file"] {
            assert_eq!(
                code(&at(path), &["site.test"]).await,
                "url_blocked",
                "{path}"
            );
        }
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        assert_eq!(
            code(&at("/loop"), &["site.test"]).await,
            "url_too_many_redirects"
        );
        assert_eq!(code(&at("/big"), &["site.test"]).await, "too_large");
        assert_eq!(
            code(&at("/image"), &["site.test"]).await,
            "unsupported_type"
        );
        assert_eq!(code(&at("/nothing"), &["site.test"]).await, "url_not_found");
    }

    /// `.test` names exist in no real DNS, so success proves that the connection used
    /// the checked address. One lookup per hop leaves no second answer to swap in.
    #[tokio::test]
    async fn dns_rebinding_gets_no_second_lookup() {
        let (port, _) = site().await;
        let lookups = AtomicUsize::new(0);
        let resolve = |host, port| {
            lookups.fetch_add(1, Ordering::SeqCst);
            local(host, port)
        };
        let page = fetch(
            &format!("http://rebind.test:{port}/page"),
            &["rebind.test".into()],
            resolve,
        )
        .await
        .unwrap();
        assert_eq!(
            (page.kind, page.bytes.as_slice()),
            (Kind::Text, &b"public text"[..])
        );
        assert_eq!(lookups.load(Ordering::SeqCst), 1);

        // One private address among public ones is enough to refuse.
        let mixed = |_, port| async move {
            Ok(vec![
                SocketAddr::from(([1, 1, 1, 1], port)),
                SocketAddr::from(([10, 0, 0, 1], port)),
            ])
        };
        let result = fetch("http://mixed.test/", &[], mixed).await;
        assert!(matches!(result, Err(Failure::Permanent("url_blocked"))));
    }
}
