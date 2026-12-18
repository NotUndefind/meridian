//! Lecture et construction d'URL de connexion (`postgres://`, `mysql://`, `sqlite://`).
use std::path::PathBuf;

use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde::Serialize;

use crate::error::{CoreError, Result};
use crate::store::{ConnectionConfig, Engine, SslMode};

/// Tout est encodé sauf `A-Za-z0-9-._~`.
const ENCODE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ParsedUrl {
    pub connection: ConnectionConfig,
    pub password: Option<String>,
}

fn decode(s: &str) -> Result<String> {
    percent_decode_str(s)
        .decode_utf8()
        .map(|c| c.into_owned())
        .map_err(|_| CoreError::Invalid("URL de connexion illisible (encodage invalide)".into()))
}

fn non_empty(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}

/// Table de correspondance libpq / MySQL (casse ignorée) ; sans paramètre → `Off`.
fn ssl_mode(url: &url::Url) -> SslMode {
    let mut mode = SslMode::Off;
    for (k, v) in url.query_pairs() {
        let v = v.to_ascii_lowercase();
        let found = match k.as_ref() {
            "sslmode" | "ssl-mode" => match v.as_str() {
                "verify-ca" | "verify-full" | "verify_ca" | "verify_identity" => SslMode::Verify,
                "require" | "required" => SslMode::NoVerify,
                _ => SslMode::Off,
            },
            "ssl" if matches!(v.as_str(), "true" | "1") => SslMode::Verify,
            _ => SslMode::Off,
        };
        if found != SslMode::Off {
            mode = found;
        }
    }
    mode
}

pub fn parse_connection_url(s: &str) -> Result<ParsedUrl> {
    let url = url::Url::parse(s.trim())
        .map_err(|_| CoreError::Invalid("URL de connexion illisible".into()))?;
    let engine = match url.scheme() {
        "postgres" | "postgresql" => Engine::Postgres,
        "mysql" | "mariadb" => Engine::MySql,
        "sqlite" => Engine::Sqlite,
        other => {
            return Err(CoreError::Unsupported(format!(
                "Type d'URL non pris en charge : {other}"
            )))
        }
    };

    let mut connection = ConnectionConfig {
        id: String::new(),
        name: String::new(),
        engine,
        host: None,
        port: None,
        user: None,
        database: None,
        file: None,
        group_id: None,
        color: None,
        ssl: SslMode::Off,
        ssh: None,
    };

    if engine == Engine::Sqlite {
        let path = decode(url.path())?;
        if url.cannot_be_a_base() || !path.starts_with('/') {
            return Err(CoreError::Invalid(
                "Le chemin SQLite doit être absolu".into(),
            ));
        }
        let file = PathBuf::from(path);
        connection.name = file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        connection.file = Some(file);
        return Ok(ParsedUrl {
            connection,
            password: None,
        });
    }

    let host = url
        .host_str()
        .map(|h| h.trim_start_matches('[').trim_end_matches(']').to_string())
        .and_then(non_empty);
    connection.host = host;
    connection.port = url.port();
    connection.user = non_empty(decode(url.username())?);
    connection.database = non_empty(decode(url.path().trim_start_matches('/'))?);
    connection.ssl = ssl_mode(&url);
    connection.name = connection
        .database
        .clone()
        .or_else(|| connection.host.clone())
        .unwrap_or_default();
    let password = url.password().map(decode).transpose()?.and_then(non_empty);
    Ok(ParsedUrl {
        connection,
        password,
    })
}

fn enc(s: &str) -> String {
    utf8_percent_encode(s, ENCODE).to_string()
}

pub fn connection_url(cfg: &ConnectionConfig, password: Option<&str>) -> Result<String> {
    if cfg.engine == Engine::Sqlite {
        let file = cfg
            .file
            .as_ref()
            .ok_or_else(|| CoreError::Invalid("Fichier SQLite manquant".into()))?;
        let path = file.to_string_lossy();
        let encoded = path.split('/').map(enc).collect::<Vec<_>>().join("/");
        return Ok(format!("sqlite://{encoded}"));
    }

    let host = cfg
        .host
        .as_deref()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| CoreError::Invalid("Hôte manquant".into()))?;
    let postgres = cfg.engine == Engine::Postgres;
    let scheme = if postgres { "postgres" } else { "mysql" };
    let ssl_param = match (cfg.ssl, postgres) {
        (SslMode::Off, _) => None,
        (SslMode::Verify, true) => Some("sslmode=verify-full"),
        (SslMode::Verify, false) => Some("ssl-mode=VERIFY_IDENTITY"),
        (SslMode::NoVerify, true) => Some("sslmode=require"),
        (SslMode::NoVerify, false) => Some("ssl-mode=REQUIRED"),
    };

    let mut out = format!("{scheme}://");
    if let Some(user) = cfg.user.as_deref().filter(|u| !u.is_empty()) {
        out.push_str(&enc(user));
        if let Some(pw) = password.filter(|p| !p.is_empty()) {
            out.push(':');
            out.push_str(&enc(pw));
        }
        out.push('@');
    }
    if host.contains(':') {
        out.push_str(&format!("[{host}]"));
    } else {
        out.push_str(host);
    }
    if let Some(port) = cfg.port {
        out.push_str(&format!(":{port}"));
    }
    if let Some(db) = cfg.database.as_deref().filter(|d| !d.is_empty()) {
        out.push('/');
        out.push_str(&enc(db));
    }
    if let Some(ssl_param) = ssl_param {
        out.push('?');
        out.push_str(ssl_param);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{SshAuth, SshConfig};

    #[test]
    fn parses_postgres_url() {
        let p = parse_connection_url(
            "postgresql://bob:s3cret@db.example.com:6543/shop?sslmode=require",
        )
        .unwrap();
        assert_eq!(p.connection.engine, Engine::Postgres);
        assert_eq!(p.connection.host.as_deref(), Some("db.example.com"));
        assert_eq!(p.connection.port, Some(6543));
        assert_eq!(p.connection.user.as_deref(), Some("bob"));
        assert_eq!(p.connection.database.as_deref(), Some("shop"));
        assert_eq!(p.connection.ssl, SslMode::NoVerify);
        assert_eq!(p.password.as_deref(), Some("s3cret"));
        assert_eq!(p.connection.name, "shop");
    }

    #[test]
    fn parses_mysql_without_port_or_db() {
        let p = parse_connection_url("mariadb://root@127.0.0.1").unwrap();
        assert_eq!(p.connection.engine, Engine::MySql);
        assert_eq!(
            (
                p.connection.port,
                p.connection.database.clone(),
                p.password.clone()
            ),
            (None, None, None)
        );
        assert_eq!(p.connection.name, "127.0.0.1");
    }

    #[test]
    fn parses_ipv6_host() {
        assert_eq!(
            parse_connection_url("postgres://u@[::1]:5432/d")
                .unwrap()
                .connection
                .host
                .as_deref(),
            Some("::1")
        );
    }

    #[test]
    fn parses_sqlite_absolute_path_with_spaces() {
        let p = parse_connection_url("sqlite:///Users/me/Mes%20bases/app.db").unwrap();
        assert_eq!(
            p.connection.file,
            Some(PathBuf::from("/Users/me/Mes bases/app.db"))
        );
        assert_eq!(p.connection.name, "app.db");
    }

    #[test]
    fn rejects_unknown_scheme_and_relative_sqlite() {
        assert!(matches!(
            parse_connection_url("http://x"),
            Err(CoreError::Unsupported(_))
        ));
        assert!(matches!(
            parse_connection_url("sqlite:app.db"),
            Err(CoreError::Invalid(_))
        ));
        assert!(matches!(
            parse_connection_url("pas une url"),
            Err(CoreError::Invalid(_))
        ));
    }

    #[test]
    fn roundtrip_special_characters() {
        let mut c = parse_connection_url("postgres://h").unwrap().connection;
        c.user = Some("jé@n:x".into());
        c.database = Some("ma base/1".into());
        c.port = Some(5433);
        let url = connection_url(&c, Some("p@ss:w/rd%#🚀")).unwrap();
        let back = parse_connection_url(&url).unwrap();
        assert_eq!(back.connection.user, c.user);
        assert_eq!(back.connection.database, c.database);
        assert_eq!(back.password.as_deref(), Some("p@ss:w/rd%#🚀"));
    }

    #[test]
    fn url_without_password_and_ssl_param() {
        let mut c = parse_connection_url("mysql://u@h:3307/d")
            .unwrap()
            .connection;
        c.ssl = SslMode::NoVerify;
        assert_eq!(
            connection_url(&c, None).unwrap(),
            "mysql://u@h:3307/d?ssl-mode=REQUIRED"
        );
    }

    #[test]
    fn ipv6_build() {
        let c = parse_connection_url("postgres://u@[::1]:5432/d")
            .unwrap()
            .connection;
        assert_eq!(
            connection_url(&c, None).unwrap(),
            "postgres://u@[::1]:5432/d"
        );
    }

    #[test]
    fn sqlite_build_and_missing_parts() {
        let c = parse_connection_url("sqlite:///a%20b/app.db")
            .unwrap()
            .connection;
        assert_eq!(connection_url(&c, None).unwrap(), "sqlite:///a%20b/app.db");
        let mut n = c.clone();
        n.file = None;
        assert!(matches!(
            connection_url(&n, None),
            Err(CoreError::Invalid(_))
        ));
        let mut h = parse_connection_url("postgres://h").unwrap().connection;
        h.host = None;
        assert!(matches!(
            connection_url(&h, None),
            Err(CoreError::Invalid(_))
        ));
    }

    #[test]
    fn ssl_params_follow_libpq() {
        let m = |u: &str| parse_connection_url(u).unwrap().connection.ssl;
        assert_eq!(m("postgres://h/d?sslmode=require"), SslMode::NoVerify);
        assert_eq!(m("postgres://h/d?sslmode=verify-ca"), SslMode::Verify);
        assert_eq!(m("postgres://h/d?sslmode=verify-full"), SslMode::Verify);
        assert_eq!(m("postgres://h/d?sslmode=prefer"), SslMode::Off);
        assert_eq!(m("postgres://h/d?sslmode=disable"), SslMode::Off);
        assert_eq!(m("mysql://h/d?ssl-mode=required"), SslMode::NoVerify);
        assert_eq!(m("mysql://h/d?ssl-mode=VERIFY_IDENTITY"), SslMode::Verify);
        assert_eq!(m("mysql://h/d?ssl=true"), SslMode::Verify);
        assert_eq!(m("postgres://h/d?ssl=1"), SslMode::Verify);
    }

    #[test]
    fn ssl_modes_are_written() {
        let url = |u: &str, ssl| {
            let mut c = parse_connection_url(u).unwrap().connection;
            c.ssl = ssl;
            connection_url(&c, None).unwrap()
        };
        assert_eq!(
            url("postgres://h/d", SslMode::Verify),
            "postgres://h/d?sslmode=verify-full"
        );
        assert_eq!(
            url("mysql://h/d", SslMode::Verify),
            "mysql://h/d?ssl-mode=VERIFY_IDENTITY"
        );
        assert_eq!(
            url("postgres://h/d", SslMode::NoVerify),
            "postgres://h/d?sslmode=require"
        );
        assert_eq!(
            url("mysql://h/d", SslMode::NoVerify),
            "mysql://h/d?ssl-mode=REQUIRED"
        );
        assert_eq!(url("mysql://h/d", SslMode::Off), "mysql://h/d");
    }

    #[test]
    fn ssh_is_not_in_url() {
        let mut c = parse_connection_url("postgres://h/d").unwrap().connection;
        c.ssh = Some(SshConfig {
            host: "bastion.example".into(),
            port: Some(2222),
            user: "me".into(),
            auth: SshAuth::Password,
        });
        let url = connection_url(&c, None).unwrap();
        assert!(!url.contains("ssh") && !url.contains("bastion"), "{url}");
    }
}
