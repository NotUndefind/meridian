//! Lecture et construction d'URL de connexion (`postgres://`, `mysql://`, `sqlite://`).
use std::path::PathBuf;

use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde::Serialize;

use crate::error::{CoreError, Result};
use crate::store::{ConnectionConfig, Engine};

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

fn ssl_requested(url: &url::Url) -> bool {
    url.query_pairs().any(|(k, v)| {
        let v = v.to_ascii_lowercase();
        match k.as_ref() {
            "sslmode" | "ssl-mode" => matches!(
                v.as_str(),
                "require"
                    | "verify-ca"
                    | "verify-full"
                    | "required"
                    | "verify_ca"
                    | "verify_identity"
            ),
            "ssl" => matches!(v.as_str(), "true" | "1"),
            _ => false,
        }
    })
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
        ssl: false,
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
    connection.ssl = ssl_requested(&url);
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
    let (scheme, ssl_param) = match cfg.engine {
        Engine::Postgres => ("postgres", "sslmode=require"),
        _ => ("mysql", "ssl-mode=REQUIRED"),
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
    if cfg.ssl {
        out.push('?');
        out.push_str(ssl_param);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(p.connection.ssl);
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
        c.ssl = true;
        assert_eq!(
            connection_url(&c, None).unwrap(),
            "mysql://u@h:3307/d?ssl-mode=REQUIRED"
        );
    }

    #[test]
    fn ssl_variants_and_ipv6_build() {
        assert!(
            parse_connection_url("mysql://u@h/d?ssl-mode=verify_identity")
                .unwrap()
                .connection
                .ssl
        );
        assert!(
            parse_connection_url("postgres://u@h/d?ssl=1")
                .unwrap()
                .connection
                .ssl
        );
        assert!(
            !parse_connection_url("postgres://u@h/d?sslmode=disable")
                .unwrap()
                .connection
                .ssl
        );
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
}
