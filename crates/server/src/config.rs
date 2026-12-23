//! The only place environment variables are read.

use std::{env, net::SocketAddr};

use anyhow::{Context, Result, ensure};
use sqlx::postgres::PgConnectOptions;
use url::Url;

fn required(name: &str) -> Result<String> {
    env::var(name).with_context(|| format!("{name} is not set"))
}

fn database_url(name: &str) -> Result<PgConnectOptions> {
    // The error is dropped on purpose: it could repeat the password.
    required(name)?
        .parse()
        .ok()
        .with_context(|| format!("{name} is not a valid Postgres URL"))
}

pub struct ServeConfig {
    pub listen: SocketAddr,
    pub origin: String,
    pub app_db: PgConnectOptions,
    pub system_db: PgConnectOptions,
}

impl ServeConfig {
    pub fn from_env() -> Result<Self> {
        let listen = env::var("RAG_LISTEN").unwrap_or_else(|_| "127.0.0.1:8080".into());
        let public_url =
            env::var("RAG_PUBLIC_URL").unwrap_or_else(|_| "http://localhost:8080".into());
        Ok(Self {
            listen: listen
                .parse()
                .context("RAG_LISTEN must look like 127.0.0.1:8080")?,
            origin: parse_origin(&public_url)?,
            app_db: database_url("RAG_APP_DATABASE_URL")?,
            system_db: database_url("RAG_SYSTEM_DATABASE_URL")?,
        })
    }
}

/// Browsers do not send `Secure` cookies over plain HTTP except to localhost, so
/// any other HTTP address would accept a login and then forget it.
fn parse_origin(public_url: &str) -> Result<String> {
    let url = Url::parse(public_url).context("RAG_PUBLIC_URL is not a valid URL")?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    ensure!(
        url.scheme() == "https" || (url.scheme() == "http" && local),
        "RAG_PUBLIC_URL must use https unless the host is localhost"
    );
    ensure!(
        url.path() == "/" && url.query().is_none() && url.fragment().is_none(),
        "RAG_PUBLIC_URL must be only a scheme, host and port"
    );
    Ok(url.origin().ascii_serialization())
}

/// Used only by `rag migrate`. `serve` never sees the owner role.
pub struct MigrateConfig {
    pub owner_db: PgConnectOptions,
    pub app_password: String,
    pub system_password: String,
}

impl MigrateConfig {
    pub fn from_env() -> Result<Self> {
        Ok(Self {
            owner_db: database_url("RAG_OWNER_DATABASE_URL")?,
            app_password: role_password("RAG_APP_DATABASE_URL", "rag_app")?,
            system_password: role_password("RAG_SYSTEM_DATABASE_URL", "rag_system")?,
        })
    }
}

fn role_password(name: &str, role: &str) -> Result<String> {
    role_password_from(&required(name)?, role).with_context(|| format!("{name} is not usable"))
}

fn role_password_from(value: &str, role: &str) -> Result<String> {
    let url = Url::parse(value).context("not a valid URL")?;
    ensure!(url.username() == role, "the user must be {role}");
    let password = url.password().context("a password is required")?;
    // Percent-encoding would need decoding here and would be easy to get wrong.
    ensure!(
        !password.is_empty()
            && password
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.~".contains(c)),
        "the password may contain only letters, digits and - _ . ~"
    );
    Ok(password.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_url_must_be_able_to_carry_a_secure_cookie() {
        for (url, origin) in [
            ("https://rag.example", "https://rag.example"),
            ("https://rag.example:8443/", "https://rag.example:8443"),
            ("http://localhost:8080", "http://localhost:8080"),
        ] {
            assert_eq!(parse_origin(url).unwrap(), origin);
        }
        for url in [
            "http://rag.example",
            "http://localhost.evil.example",
            "https://rag.example/app",
            "ftp://localhost",
            "rag.example",
        ] {
            assert!(parse_origin(url).is_err(), "{url}");
        }
    }

    #[test]
    fn role_urls_must_name_the_expected_role() {
        assert_eq!(
            role_password_from("postgres://rag_app:s3-cret@db/rag", "rag_app").unwrap(),
            "s3-cret"
        );
        for url in [
            "postgres://postgres:x@db/rag",
            "postgres://rag_app@db/rag",
            "postgres://rag_app:a%20b@db/rag",
        ] {
            let error = format!("{:#}", role_password_from(url, "rag_app").unwrap_err());
            assert!(!error.contains("a%20b"), "{error}");
        }
    }
}
