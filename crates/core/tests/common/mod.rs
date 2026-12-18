//! Configuration des bases Docker de test (voir `docker-compose.test.yml`).
#![allow(dead_code)]

use meridian_core::store::ConnectionConfig;
use meridian_core::url::parse_connection_url;

fn config_from_env(var: &str, default: &str) -> (ConnectionConfig, Option<String>) {
    let url = std::env::var(var).unwrap_or_else(|_| default.to_string());
    let parsed = parse_connection_url(&url)
        .unwrap_or_else(|e| panic!("{var} n'est pas une URL de connexion valide : {e}"));
    (parsed.connection, parsed.password)
}

pub fn pg_config() -> (ConnectionConfig, Option<String>) {
    config_from_env(
        "MERIDIAN_TEST_PG",
        "postgres://meridian:meridian@127.0.0.1:55432/meridian",
    )
}

pub fn mysql_config() -> (ConnectionConfig, Option<String>) {
    config_from_env(
        "MERIDIAN_TEST_MYSQL",
        "mysql://meridian:meridian@127.0.0.1:53306/meridian",
    )
}

pub fn mariadb_config() -> (ConnectionConfig, Option<String>) {
    config_from_env(
        "MERIDIAN_TEST_MARIADB",
        "mysql://meridian:meridian@127.0.0.1:53307/meridian",
    )
}
