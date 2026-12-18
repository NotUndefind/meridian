# Meridian — Étape 3 : tunnel SSH et SSL sans vérification

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Joindre une base PostgreSQL ou MySQL/MariaDB à travers un tunnel SSH (mot de passe ou clé privée avec phrase secrète), avec vérification de la clé d'hôte, et choisir entre SSL vérifié et SSL sans vérification.

**Architecture:** `ssl: bool` devient `SslMode { Off, Verify, NoVerify }`. Un module `ssh/` ouvre une session `russh`, vérifie la clé d'hôte contre `~/.ssh/known_hosts` puis le `known_hosts` de Meridian, et expose un port local `127.0.0.1:<éphémère>` relayé en `direct-tcpip` vers la base. Les drivers reçoivent une adresse `via` : ils se connectent au port local mais vérifient le certificat TLS contre le vrai nom d'hôte. Un hôte inconnu remonte en erreur structurée `ssh_unknown_host` ; l'interface montre l'empreinte, enregistre la clé si l'utilisateur accepte, puis relance la connexion.

**Tech Stack:** existant + `russh` 0.66 (features par défaut : `aws-lc-rs`, chiffrement de clés, RSA, ECDSA ; clés et `known_hosts` via `russh::keys`), `hmac` 0.12 + `sha1` 0.10 + `base64` 0.22 (hôtes hachés de `known_hosts`). Docker : image `sshd` maison (Alpine) ; PostgreSQL de test passé en SSL (certificat auto-signé).

**Spec:** `docs/superpowers/specs/2026-12-17-meridian-design.md` (§2 Connexions, §5.3 SSH, §8 « SSH, clé d'hôte », « Plusieurs bases », « Fichiers »).

## État de départ (fin de l'étape 2)

- `ConnectionConfig.ssl: bool` ; `true` = TLS obligatoire et vérifié (`crates/core/src/store.rs`, `driver/postgres.rs:121-145`, `driver/mysql.rs:84-99`).
- `driver::connect(cfg, password) -> Result<Arc<dyn Driver>>`, délai global 10 s (`driver/connect.rs`).
- `SessionManager` garde des `Arc<dyn Driver>` (`session.rs`).
- Secrets : `db_password_key(id) = "<id>/db"` (`secrets.rs`).
- `connections.json` : `version: 1`, jamais vérifiée au chargement (point reporté en revue d'étape 1).
- UI : case « SSL » ; aucun champ SSH (`ui/js/connection-form.js`, `ui/js/views/connection-sheet.js`).

## Décisions validées pour cette étape

- Import d'URL **comme libpq** : `sslmode=require` / `ssl-mode=REQUIRED` → SSL sans vérification ; `verify-ca`, `verify-full`, `VERIFY_CA`, `VERIFY_IDENTITY` → SSL vérifié.
- Authentification SSH : mot de passe ou fichier de clé privée. **Pas d'agent SSH** (reporté).
- Tests d'intégration : nouveau service `sshd` dans `docker-compose.test.yml` et SSL activé sur le PostgreSQL de test.

## Global Constraints

- Libellés de l'interface en français.
- Aucun secret sur disque : Trousseau, service `com.julesbourin.meridian`, comptes `"<id>/db"` (mot de passe de la base) et `"<id>/ssh"` (mot de passe SSH **ou** phrase secrète de la clé, selon la méthode).
- Le chemin de la clé privée est enregistré dans `connections.json`, jamais son contenu.
- Le tunnel n'écoute que sur `127.0.0.1` (port `0` → éphémère), jamais sur `0.0.0.0`.
- Clé d'hôte : jamais d'acceptation silencieuse. Inconnue → confirmation avec empreinte `SHA256:…`. Changée ou marquée `@revoked` → connexion refusée, et une clé révoquée ne peut pas être approuvée. La confirmation montre toujours `hôte:port` avec l'empreinte, et la clé est enregistrée pour cet `hôte:port` exactement. Clé acceptée écrite dans `<data_dir>/known_hosts` ; `~/.ssh/known_hosts` est lu, **jamais modifié**.
- Délai de connexion : **10 s** pour l'ensemble (SSH + authentification + base).
- Port SSH par défaut : `22`. Ports base inchangés (`5432`, `3306`).
- Le tunnel vit autant que la session : toutes les bases PostgreSQL d'une session passent par le même tunnel.
- `connections.json` passe en `version: 2` ; un fichier de version supérieure n'est jamais écrasé.
- Tests Docker : `#[ignore = "docker"]` ; adresse SSH lue dans `MERIDIAN_TEST_SSH` (défaut `127.0.0.1:52222`, user/mot de passe `meridian`) ; vues depuis `sshd`, les bases s'appellent `postgres:5432`, `mysql:3306`, `mariadb:3306`.
- Commits sans ligne `Co-Authored-By` ni mention d'IA.

## Review Focus

1. **`known_hosts` connaît l'hôte avec un autre algorithme** (ligne RSA, le serveur présente ed25519) → traité comme *inconnu* (confirmation), pas comme *changé*. Test : Task 3 `other_algorithm_is_unknown_not_changed`.
2. **Clé marquée `@revoked` dans `~/.ssh/known_hosts`** → connexion refusée, jamais proposée à la confirmation, même si la clé est aussi « connue » ailleurs. Tests : Task 3 `revoked_key_is_refused`, `trust_refuses_revoked_key` ; Task 4 `revoked_host_key_is_refused`.
3. **Vrai `~/.ssh/known_hosts` varié** (hôtes hachés `|1|…`, jokers `*`/`?`, négations `!`, `@cert-authority`, tabulations, ligne illisible, type de clé inconnu) → jamais d'échec de lecture ; hachés et jokers reconnus, négation respectée. Tests : Task 3 `messy_file_is_tolerated`, `wildcard_and_negated_patterns`.
4. **SSL vérifié à travers le tunnel** → certificat vérifié contre le vrai hôte de la base, pas `127.0.0.1`. Tests : Task 2 `pg_config_via_keeps_real_host`, `ssl_opts_verify_via_overrides_hostname`.
5. **Changement de méthode SSH (mot de passe → clé)** → l'ancien mot de passe n'est jamais envoyé comme phrase secrète, et une sauvegarde échouée ne laisse pas un secret qui ne correspond plus à la configuration enregistrée. Tests : Task 7 `changer de méthode SSH oublie le secret`, Task 6 `changing_ssh_method_without_secret_deletes_it`, `failed_save_of_existing_connection_restores_secrets`.

Couverts par ailleurs, hors liste : base injoignable depuis le bastion (Task 4 `unreachable_remote_fails_at_open`).

---

## Ordre et parallélisation

```
T1 ──┬─ T2 ─────────────┐
     ├─ T3 ── T4 ───────┴─ T5 ── T6 ──┐
     └─ T7 ───────────────────────────┴─ T8
```

T2, T3 et T7 peuvent partir en parallèle après T1.

---

### Task 1 : Modèle — `SslMode`, `SshConfig`, version du fichier, URL

**Files:**
- Modify: `crates/core/src/store.rs`
- Modify: `crates/core/src/url.rs`
- Modify: tous les littéraux `ConnectionConfig { … }` (tests core, `driver/mysql.rs` tests, `apps/desktop/src-tauri/src/state.rs` tests) : `ssl: false` → `ssl: SslMode::Off, ssh: None`
- Modify: `driver/postgres.rs`, `driver/mysql.rs` : seulement `cfg.ssl` → `cfg.ssl != SslMode::Off` pour que tout compile (le vrai comportement arrive en T2)

**Interfaces:**
- Produces (`store.rs`) :
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
  #[serde(rename_all = "snake_case")]
  pub enum SslMode { #[default] Off, Verify, NoVerify }
  // Deserialize manuel : "off" | "verify" | "no_verify", et les booléens hérités true → Verify, false → Off.

  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  pub struct SshConfig { pub host: String, #[serde(default)] pub port: Option<u16>, pub user: String, pub auth: SshAuth }

  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  #[serde(tag = "method", rename_all = "snake_case")]
  pub enum SshAuth { Password, Key { path: PathBuf } }

  pub const DEFAULT_SSH_PORT: u16 = 22;
  // ConnectionConfig : `#[serde(default)] pub ssl: SslMode`, `#[serde(default)] pub ssh: Option<SshConfig>`
  ```
- Produces (`url.rs`) : signatures inchangées, nouvelle table de correspondance SSL.

- [ ] **Step 1 : tests du store** (dans `store.rs`)

```rust
#[test] fn legacy_ssl_bool_is_read() {
    // {"version":1,"connections":[{…,"ssl":true}, {…,"ssl":false}]} → Verify, Off ; ssh == None
}
#[test] fn ssl_mode_and_ssh_roundtrip() {
    // ssl: NoVerify, ssh: Some(SshConfig{ host:"bastion", port:None, user:"me", auth: SshAuth::Key{ path:"/k".into() } })
    // save puis load → égal ; le JSON contient "ssl":"no_verify" et "auth":{"method":"key","path":"/k"}
}
#[test] fn saves_version_2() { /* le fichier écrit contient "version":2 */ }
#[test] fn newer_version_is_never_overwritten() {
    // fichier {"version":3,…} → load lit les connexions qu'il comprend ; save() → Err(CoreError::Io(_)) dont le message contient
    // "version plus récente" ; le fichier sur disque est identique octet pour octet.
}
```

- [ ] **Step 2 : tests d'URL** (dans `url.rs` ; mettre à jour `parses_postgres_url` et `url_without_password_and_ssl_param`)

```rust
#[test] fn ssl_params_follow_libpq() {
    let m = |u: &str| parse_connection_url(u).unwrap().connection.ssl;
    assert_eq!(m("postgres://h/d?sslmode=require"), SslMode::NoVerify);
    assert_eq!(m("postgres://h/d?sslmode=verify-ca"), SslMode::Verify);
    assert_eq!(m("postgres://h/d?sslmode=verify-full"), SslMode::Verify);
    assert_eq!(m("postgres://h/d?sslmode=prefer"), SslMode::Off);
    assert_eq!(m("mysql://h/d?ssl-mode=required"), SslMode::NoVerify);
    assert_eq!(m("mysql://h/d?ssl-mode=VERIFY_IDENTITY"), SslMode::Verify);
    assert_eq!(m("mysql://h/d?ssl=true"), SslMode::Verify);
}
#[test] fn ssl_modes_are_written() {
    // Verify   → PG "?sslmode=verify-full" ; MySQL "?ssl-mode=VERIFY_IDENTITY"
    // NoVerify → PG "?sslmode=require"     ; MySQL "?ssl-mode=REQUIRED"
}
#[test] fn ssh_is_not_in_url() { /* cfg avec ssh: Some(..) → l'URL ne contient ni "ssh" ni l'hôte du bastion */ }
```

- [ ] **Step 3 : lancer** `cargo test -p meridian-core --lib` → FAIL (types absents ; Cargo n'accepte qu'un filtre, on lance donc tous les tests unitaires du core).
- [ ] **Step 4 : implémenter** les types ci-dessus, `FILE_VERSION = 2`, un champ `newer_format: bool` dans `Store` (positionné quand `version > FILE_VERSION`) qui fait refuser `save` avec `CoreError::Io("connections.json vient d'une version plus récente de Meridian : il n'est pas modifié")`. Dans `url.rs`, `ssl_requested` devient `ssl_mode(&Url) -> SslMode` (casse ignorée). `connection_url` écrit selon `cfg.ssl` : `Off` → aucun paramètre ; `Verify` → `sslmode=verify-full` (PG) / `ssl-mode=VERIFY_IDENTITY` (MySQL) ; `NoVerify` → `sslmode=require` / `ssl-mode=REQUIRED`. `cfg.ssh` est ignoré.
- [ ] **Step 5 : lancer** `cargo test --workspace` → PASS (y compris les tests existants mis à jour).
- [ ] **Step 6 : commit**

```bash
git add crates/core apps/desktop/src-tauri/src/state.rs
git commit -m "feat(core): model SSL modes and SSH tunnel settings, version connections.json"
```

---

### Task 2 : Drivers — SSL sans vérification et connexion « via » un port local

**Files:**
- Modify: `crates/core/src/driver/postgres.rs`, `crates/core/src/driver/mysql.rs`, `crates/core/src/driver/connect.rs` (passer `None` pour `via` en attendant T5)
- Modify: `docker-compose.test.yml` (SSL sur `postgres`)
- Test: `crates/core/tests/postgres_driver.rs`, `crates/core/tests/mysql_driver.rs`

**Interfaces:**
- Consumes : `SslMode` (T1).
- Produces :
  ```rust
  // postgres.rs
  pub async fn PostgresDriver::connect(cfg: &ConnectionConfig, password: Option<String>, via: Option<SocketAddr>) -> Result<PostgresDriver>;
  fn pg_config(cfg: &ConnectionConfig, password: Option<String>, via: Option<SocketAddr>) -> tokio_postgres::Config;
  fn tls_connector(mode: SslMode) -> Result<native_tls::TlsConnector>;
  // mysql.rs
  pub async fn MySqlDriver::connect(cfg: &ConnectionConfig, password: Option<String>, via: Option<SocketAddr>) -> Result<MySqlDriver>;
  fn ssl_opts(mode: SslMode, tls_host: &str, via: bool) -> Option<SslOpts>;
  pub const SELF_SIGNED_HINT: &str; // dans driver/mod.rs
  ```
  `SELF_SIGNED_HINT` = « Si le serveur utilise un certificat auto-signé, choisis « SSL sans vérification ». »

- [ ] **Step 1 : tests unitaires** (modules `tests` des deux drivers)

```rust
#[test] fn pg_config_via_keeps_real_host() {
    // cfg.host = "db.example.com", port 5432 ; via = 127.0.0.1:40000
    let c = pg_config(&cfg, None, Some("127.0.0.1:40000".parse().unwrap()));
    assert_eq!(c.get_hosts(), &[Host::Tcp("db.example.com".into())]);
    assert_eq!(c.get_hostaddrs(), &["127.0.0.1".parse::<IpAddr>().unwrap()]);
    assert_eq!(c.get_ports(), &[40000]);
}
#[test] fn ssl_opts_by_mode() {
    assert!(ssl_opts(SslMode::Off, "h", false).is_none());
    let v = ssl_opts(SslMode::Verify, "h", false).unwrap();
    assert!(!v.accept_invalid_certs() && !v.skip_domain_validation() && v.tls_hostname_override().is_none());
    let n = ssl_opts(SslMode::NoVerify, "h", false).unwrap();
    assert!(n.accept_invalid_certs() && n.skip_domain_validation());
}
#[test] fn ssl_opts_verify_via_overrides_hostname() {
    assert_eq!(ssl_opts(SslMode::Verify, "db.example.com", true).unwrap().tls_hostname_override(), Some("db.example.com"));
}
```

- [ ] **Step 2 : passer le PostgreSQL de test en SSL** dans `docker-compose.test.yml`, service `postgres` :

```yaml
    command: ["postgres", "-c", "ssl=on",
              "-c", "ssl_cert_file=/etc/ssl/certs/ssl-cert-snakeoil.pem",
              "-c", "ssl_key_file=/etc/ssl/private/ssl-cert-snakeoil.key"]
```

Vérifier : `docker compose -f docker-compose.test.yml up -d --wait && docker compose -f docker-compose.test.yml exec postgres psql -U meridian -tAc 'show ssl'` → `on`. Les fichiers snakeoil existent dans `postgres:16` et sont lisibles par l'utilisateur `postgres` (groupe `ssl-cert`) : vérifié le 2026-12-18. Si une future image les perd, le conteneur ne démarre pas et cette commande échoue : basculer alors sur un certificat de test dédié dans `crates/core/tests/fixtures/`. MySQL 8.4 et MariaDB 11 servent déjà un certificat auto-signé par défaut.

- [ ] **Step 3 : tests Docker** (`#[ignore = "docker"]`, un trio par moteur : PG, MySQL, MariaDB)

```rust
#[tokio::test] #[ignore = "docker"]
async fn verify_rejects_self_signed_with_hint() {
    // cfg.ssl = Verify → Err(CoreError::Connection(m)) avec m.contains("auto-signé")
}
#[tokio::test] #[ignore = "docker"]
async fn no_verify_accepts_self_signed() {
    // cfg.ssl = NoVerify → connect OK puis page(tricky, limit 1) renvoie 1 ligne
}
#[tokio::test] #[ignore = "docker"]
async fn via_connects_to_local_address() {
    // cfg.host = "db.invalid" (non résolvable), via = Some(127.0.0.1:<port du compose>) → connect OK
}
```

- [ ] **Step 4 : lancer** `cargo test -p meridian-core driver` et `cargo test -p meridian-core --test postgres_driver --test mysql_driver -- --ignored` → FAIL.
- [ ] **Step 5 : implémenter.**
  - PG : `pg_config` construit la config actuelle ; avec `via`, `host(vrai hôte)` + `hostaddr(via.ip())` + `port(via.port())` (tokio-postgres se connecte à `hostaddr` et vérifie TLS contre `host`). `tls_connector(NoVerify)` = `danger_accept_invalid_certs(true)` + `danger_accept_invalid_hostnames(true)`. `SslMode::Require` côté tokio-postgres pour `Verify` et `NoVerify`.
  - MySQL : avec `via`, `ip_or_hostname(via.ip())` / `tcp_port(via.port())` ; `ssl_opts(Verify, host, true)` ajoute `with_danger_tls_hostname_override(Some(host))`.
  - Les messages d'erreur citent toujours le vrai `hôte:port` ; avec `via`, ils ajoutent « (via SSH) ». Les erreurs de la base (authentification, base absente, TLS) restent traduites par le driver, jamais par le tunnel.
  - En mode `Verify`, une erreur TLS (PG : source de l'erreur qui se convertit en `native_tls::Error` ; MySQL : `Error::Io(IoError::Tls(_))`) reçoit `SELF_SIGNED_HINT` en suffixe.
- [ ] **Step 6 : lancer** les deux commandes du Step 4 → PASS ; `cargo test --workspace` → PASS.
- [ ] **Step 7 : commit**

```bash
git add crates/core docker-compose.test.yml
git commit -m "feat(core): add SSL without verification and connect through a local address"
```

---

### Task 3 : `known_hosts` — vérifier et enregistrer une clé d'hôte

**Files:**
- Modify: `Cargo.toml` (workspace : `russh = "0.66"`, `hmac = "0.12"`, `sha1 = "0.10"`, `base64 = "0.22"`), `crates/core/Cargo.toml`, `crates/core/src/lib.rs` (`pub mod ssh;`)
- Create: `crates/core/src/ssh/mod.rs`, `crates/core/src/ssh/known_hosts.rs`

**Interfaces:**
- Produces (`ssh/known_hosts.rs`, réexporté par `ssh/mod.rs`) :
  ```rust
  pub use russh::keys::PublicKey;
  pub struct HostKeyFiles { pub user: Option<PathBuf>, pub app: PathBuf }
  impl HostKeyFiles { pub fn system(app_dir: &Path) -> Self } // user = ~/.ssh/known_hosts, app = app_dir/known_hosts

  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  pub struct HostKeyInfo { pub host: String, pub port: u16, pub algorithm: String, pub fingerprint: String, pub public_key: String }

  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum HostKeyStatus { Known, Unknown, Changed { file: PathBuf, line: usize }, Revoked { file: PathBuf, line: usize } }

  struct KnownEntry { line: usize, revoked: bool, key: PublicKey }
  pub fn host_key_info(host: &str, port: u16, key: &PublicKey) -> HostKeyInfo; // fingerprint "SHA256:…", public_key = key.to_openssh()
  fn host_pattern_matches(patterns: &str, target: &str) -> bool; // liste séparée par ",", jokers "*" "?", négation "!", hachés "|1|"
  fn matching_keys(content: &str, host: &str, port: u16) -> Vec<KnownEntry>;
  pub fn check_host_key(files: &HostKeyFiles, host: &str, port: u16, key: &PublicKey) -> Result<HostKeyStatus>;
  pub fn trust_host_key(files: &HostKeyFiles, host: &str, port: u16, public_key: &str) -> Result<()>;
  ```

- [ ] **Step 1 : tests** (module `tests` ; clés publiques en constantes `const ED_A`, `ED_B` (ed25519) et `RSA_A` (RSA 2048), produites une fois par `ssh-keygen -t … -N '' -f /tmp/k && cat /tmp/k.pub` et collées dans le test ; fichiers dans un `tempfile::TempDir`)

```rust
#[test] fn unknown_when_files_absent() { /* user None, app inexistant → Unknown */ }
#[test] fn known_in_user_file_port_22_and_bracketed_port() {
    // "host ssh-ed25519 AAAA…" → Known pour ("host", 22) ; "[host]:2222 …" → Known pour ("host", 2222), Unknown pour ("host", 22)
}
#[test] fn hashed_host_is_matched() {
    // ligne "|1|<sel b64>|<HMAC-SHA1(sel, "[host]:2222") b64> ssh-ed25519 …" → Known
}
#[test] fn same_algorithm_different_key_is_changed() {
    // app contient une autre clé ed25519 pour l'hôte → Changed { file: app, line: 2 } (ligne 1 = commentaire)
}
#[test] fn other_algorithm_is_unknown_not_changed() { /* le fichier n'a qu'une clé RSA, le serveur présente ed25519 → Unknown */ }
#[test] fn changed_wins_over_known_elsewhere() { /* user : clé changée, app : clé acceptée → Changed (refus) */ }
#[test] fn messy_file_is_tolerated() {
    // lignes : "@cert-authority * ssh-ed25519 …", "host\tssh-ed25519\t<b64>",
    // "host ssh-ed25519 pas-du-base64", "host sk-ssh-ed25519@openssh.com AAAA…", ligne vide → la ligne tabulée valide donne Known, aucune erreur
}
#[test] fn revoked_key_is_refused() {
    // user : "@revoked host ssh-ed25519 <ED_A>" et app : "host ssh-ed25519 <ED_A>" → Revoked { file: user, line: 1 } (même si connue ailleurs)
    // "@revoked * ssh-ed25519 <ED_A>" → Revoked aussi pour n'importe quel hôte ; "@revoked host ssh-ed25519 <ED_B>" n'affecte pas ED_A
}
#[test] fn wildcard_and_negated_patterns() {
    let m = host_pattern_matches;
    assert!(m("*.example.com", "db.example.com"));
    assert!(m("db?.example.com", "db1.example.com"));
    assert!(m("[db.example.com]:*", "[db.example.com]:2222"));
    assert!(!m("*.example.com,!db.example.com", "db.example.com")); // la négation l'emporte
    assert!(!m("!db.example.com", "other.example.com"));             // une négation seule ne valide rien
    assert!(!m("*.example.com", "[db.example.com]:2222"));           // le port fait partie de la cible
}
#[test] fn trust_appends_to_app_file_only() {
    // trust_host_key(…, "host", 2222, &key.to_openssh()) crée app (et son dossier) ; ensuite check → Known ; le fichier user est inchangé
}
#[test] fn trust_refuses_revoked_key() { /* clé révoquée dans user → Err(CoreError::Invalid(m)), m contient "révoquée" ; app inchangé */ }
#[test] fn trust_rejects_garbage_key() { /* public_key "n'importe quoi" → Err(CoreError::Invalid(_)) */ }
#[test] fn info_has_sha256_fingerprint() { /* fingerprint.starts_with("SHA256:"), algorithm == "ssh-ed25519" */ }
```

- [ ] **Step 2 : lancer** `cargo test -p meridian-core ssh::known_hosts` → FAIL.
- [ ] **Step 3 : implémenter.**
  - `matching_keys` : découpe chaque ligne avec `split_whitespace` ; ignore lignes vides et `#…` ; marqueur `@revoked` → entrée `revoked: true` ; marqueur `@cert-authority` (ou tout autre `@…`) → ligne ignorée. Cible = `host` si port 22, sinon `[host]:port` (règle OpenSSH, appliquée aussi aux jokers). Clé illisible ou de type inconnu → ligne ignorée. Numéros de ligne comptés à partir de 1, commentaires compris.
  - `host_pattern_matches` : chaque motif séparé par `,` ; `|1|sel|hmac` → HMAC-SHA1 (base64 standard) ; `!motif` qui correspond → **faux** pour toute la ligne ; sinon vrai si au moins un motif positif correspond ; `*` = n'importe quelle suite, `?` = un caractère, casse ignorée.
  - `check_host_key` : lit `user` puis `app` (fichier absent = vide, autre erreur de lecture = `CoreError::Io`). Ordre de décision : clé présentée égale à une entrée `revoked` → `Revoked` ; sinon une clé non révoquée de **même algorithme** et différente → `Changed` (première rencontrée) ; sinon une clé égale → `Known` ; sinon `Unknown`.
  - `trust_host_key` : `PublicKey::from_openssh` (échec → `Invalid("Clé d'hôte SSH illisible")`) ; clé révoquée pour cet hôte → `Invalid("Cette clé d'hôte SSH est révoquée : elle ne peut pas être approuvée.")` ; sinon `russh::keys::known_hosts::learn_known_hosts_path(host, port, &key, &files.app)` (écrit `host` ou `[host]:port`, exactement l'hôte et le port vérifiés).
  - Limite assumée : les certificats d'hôte (`@cert-authority`) ne sont pas pris en charge ; un hôte qui n'est connu que par une autorité de certification passe par la confirmation d'empreinte.
- [ ] **Step 4 : lancer** → PASS.
- [ ] **Step 5 : commit**

```bash
git add Cargo.toml Cargo.lock crates/core
git commit -m "feat(core): check and record SSH host keys"
```

---

### Task 4 : Tunnel SSH

**Files:**
- Create: `crates/core/src/ssh/tunnel.rs`
- Modify: `crates/core/src/error.rs` (variantes SSH, `details`)
- Create: `crates/core/tests/fixtures/sshd/Dockerfile`, `authorized_keys`, `id_ed25519`(+`.pub`), `id_ed25519_protected`(+`.pub`)
- Modify: `docker-compose.test.yml`, `crates/core/tests/common/mod.rs`
- Test: `crates/core/tests/ssh_tunnel.rs`

**Interfaces:**
- Consumes : `SshConfig`, `SshAuth`, `DEFAULT_SSH_PORT` (T1) ; `HostKeyFiles`, `check_host_key`, `host_key_info`, `HostKeyInfo` (T3).
- Produces :
  ```rust
  pub struct Tunnel { /* handle russh, tâche d'écoute */ }
  impl Tunnel { pub fn local_addr(&self) -> SocketAddr }
  impl Drop for Tunnel { /* abort de la tâche d'écoute + déconnexion SSH au mieux */ }
  pub async fn open_tunnel(ssh: &SshConfig, secret: Option<&str>, remote_host: &str, remote_port: u16, files: &HostKeyFiles) -> Result<Tunnel>;
  // error.rs : nouvelles variantes
  CoreError::SshUnknownHost(HostKeyInfo)   // code "ssh_unknown_host", Display "Hôte SSH inconnu : {host}:{port} ({fingerprint})"
  CoreError::SshHostKeyChanged(String)     // code "ssh_host_key_changed"
  CoreError::SshHostKeyRevoked(String)     // code "ssh_host_key_revoked"
  impl CoreError { pub fn details(&self) -> Option<serde_json::Value> } // Some(HostKeyInfo) pour SshUnknownHost, None sinon
  ```

- [ ] **Step 1 : fixtures.** Générer les clés de test (réservées aux tests, sans valeur) :

```bash
cd crates/core/tests/fixtures/sshd
ssh-keygen -t ed25519 -N '' -C meridian-test -f id_ed25519
ssh-keygen -t ed25519 -N meridian -C meridian-test-protected -f id_ed25519_protected
cat id_ed25519.pub id_ed25519_protected.pub > authorized_keys
```

`Dockerfile` :

```dockerfile
FROM alpine:3.20
RUN apk add --no-cache openssh && ssh-keygen -A \
 && adduser -D -s /bin/sh meridian && echo 'meridian:meridian' | chpasswd \
 && printf 'PasswordAuthentication yes\nAllowTcpForwarding yes\nPermitRootLogin no\n' >> /etc/ssh/sshd_config
COPY --chown=meridian:meridian --chmod=600 authorized_keys /home/meridian/.ssh/authorized_keys
RUN chmod 700 /home/meridian/.ssh && chown meridian:meridian /home/meridian/.ssh
EXPOSE 22
CMD ["/usr/sbin/sshd", "-D", "-e"]
```

Service compose `sshd` : `build: ./crates/core/tests/fixtures/sshd`, `ports: ["52222:22"]`, `depends_on: [postgres, mysql, mariadb]`. Dans `common/mod.rs` : `ssh_config(auth: SshAuth) -> SshConfig` (lit `MERIDIAN_TEST_SSH`, user `meridian`), `fixture(name) -> PathBuf`, `empty_host_keys(dir) -> HostKeyFiles` (user `None`), `trusted_host_keys(dir) -> HostKeyFiles` (ouvre une fois, attrape `SshUnknownHost`, appelle `trust_host_key`).

- [ ] **Step 2 : tests Docker** (`ssh_tunnel.rs`, tous `#[ignore = "docker"]`)

```rust
async fn unknown_host_reports_fingerprint()     // empty_host_keys → Err(SshUnknownHost(i)) ; i.port == 52222 ; i.fingerprint commence par "SHA256:"
async fn changed_host_key_is_refused()          // app contient une autre clé ed25519 pour [127.0.0.1]:52222 → Err(SshHostKeyChanged(m)), m contient "a changé"
async fn revoked_host_key_is_refused()          // clé du serveur (lue via SshUnknownHost) écrite en "@revoked [127.0.0.1]:52222 …" dans user → Err(SshHostKeyRevoked(m)), m contient "révoquée"
async fn password_tunnel_reaches_postgres()     // SshAuth::Password, secret "meridian", remote postgres:5432 → TcpStream::connect(local_addr) OK et PostgresDriver::connect(cfg, pw, Some(local_addr)) OK
async fn key_tunnel_reaches_mysql()             // SshAuth::Key{id_ed25519}, secret None, remote mysql:3306 → MySqlDriver::connect(.., Some(local_addr)) OK
async fn protected_key_needs_passphrase()       // id_ed25519_protected : None → Err(Connection(m)) avec "phrase secrète" ; "meridian" → OK
async fn wrong_password_is_refused()            // secret "nope" → Err(Connection(m)) avec "Authentification SSH refusée"
async fn missing_key_file_is_reported()         // path inexistant → Err(Connection(m)) avec "Clé SSH introuvable"
async fn unreachable_remote_fails_at_open()     // remote "nowhere.invalid":5432 → Err(Connection(m)) avec "n'a pas pu joindre nowhere.invalid:5432"
async fn drop_closes_local_port()               // drop(tunnel) puis petite attente → TcpStream::connect(ancienne adresse) échoue
```

- [ ] **Step 3 : lancer** `docker compose -f docker-compose.test.yml up -d --build --wait && cargo test -p meridian-core --test ssh_tunnel -- --ignored` → FAIL.
- [ ] **Step 4 : implémenter `open_tunnel`.**
  - `russh::client::Config { keepalive_interval: Some(30 s), inactivity_timeout: None, ..Default::default() }`.
  - Handler : `check_server_key` appelle `check_host_key` ; il range le statut et l'`HostKeyInfo` dans un `Arc<Mutex<Option<…>>>` partagé et ne renvoie `Ok(true)` que pour `Known`. Si `connect` échoue après un refus de clé, l'erreur devient `SshUnknownHost(info)` , `SshHostKeyChanged("La clé de l'hôte SSH {h}:{p} a changé (ligne {n} de {fichier}). Connexion refusée : vérifie auprès de l'administrateur du serveur, puis retire l'ancienne ligne de ce fichier.")` ou `SshHostKeyRevoked("La clé de l'hôte SSH {h}:{p} est révoquée (ligne {n} de {fichier}). Connexion refusée.")`.
  - Auth `Password` → `authenticate_password`. Auth `Key` → chemin `~/…` développé avec `dirs::home_dir()` ; fichier absent → `Connection("Clé SSH introuvable : {chemin}")` ; `russh::keys::load_secret_key(path, secret)` : `Error::KeyIsEncrypted` → `Connection("La clé SSH {chemin} est protégée : renseigne sa phrase secrète.")`, autre erreur avec phrase fournie → `Connection("Phrase secrète incorrecte ou clé SSH illisible : {e}")` ; puis `authenticate_publickey(user, PrivateKeyWithHashAlg::new(Arc::new(key), handle.best_supported_rsa_hash().await?.flatten()))`. Résultat non réussi → `Connection("Authentification SSH refusée pour {user}@{host}:{port}")`.
  - Sonde : ouvrir un canal `channel_open_direct_tcpip(remote_host, remote_port, "127.0.0.1", 0)` puis le fermer ; échec → `Connection("Le serveur SSH {h}:{p} n'a pas pu joindre {remote_host}:{remote_port} : {e}")`. La sonde ne garantit **que** ceci : le serveur SSH a pu ouvrir une connexion TCP vers la base à cet instant. Elle ne teste ni le protocole, ni l'authentification, ni le TLS de la base : ces erreurs viennent ensuite du driver (Task 2) avec son propre message. Partage des rôles : erreur avant `open_tunnel` réussi = message SSH ; erreur après = message du driver.
  - `TcpListener::bind("127.0.0.1:0")` ; tâche d'écoute : pour chaque client accepté, nouveau canal `direct-tcpip` puis `tokio::io::copy_bidirectional(&mut socket, &mut channel.into_stream())` dans sa propre tâche ; un échec de canal ferme seulement ce client.
- [ ] **Step 5 : lancer** la commande du Step 3 → PASS ; `cargo test -p meridian-core error` → PASS (codes des nouvelles variantes).
- [ ] **Step 6 : commit**

```bash
git add crates/core docker-compose.test.yml
git commit -m "feat(core): open SSH tunnels with password or private key"
```

---

### Task 5 : Connexion de bout en bout et sessions

**Files:**
- Modify: `crates/core/src/driver/connect.rs`, `crates/core/src/driver/mod.rs`, `crates/core/src/session.rs`
- Test: `crates/core/tests/session.rs`, `crates/core/tests/ssh_tunnel.rs`

**Interfaces:**
- Consumes : `open_tunnel`, `Tunnel`, `HostKeyFiles` (T3-T4) ; `connect(.., via)` des drivers (T2).
- Produces :
  ```rust
  #[derive(Debug, Clone, Default)]
  pub struct Credentials { pub db_password: Option<String>, pub ssh_secret: Option<String> }
  pub struct Connected { pub driver: Arc<dyn Driver>, pub tunnel: Option<Tunnel> }
  pub async fn connect(cfg: &ConnectionConfig, creds: Credentials, host_keys: &HostKeyFiles) -> Result<Connected>;
  pub async fn connect_with_timeout(cfg: &ConnectionConfig, creds: Credentials, host_keys: &HostKeyFiles, timeout: Duration) -> Result<Connected>;
  // session.rs
  pub async fn SessionManager::open(&self, cfg: &ConnectionConfig, creds: Credentials, host_keys: &HostKeyFiles) -> Result<String>;
  // driver() et close() inchangés ; close lâche aussi le tunnel.
  ```

- [ ] **Step 1 : tests**

```rust
// tests/session.rs (sans Docker) : adapter les appels existants à Credentials::default() et HostKeyFiles { user: None, app: tmp }.
#[tokio::test] async fn sqlite_ignores_ssh_settings() { /* cfg SQLite avec ssh: Some(..) → open OK, aucun tunnel */ }
#[tokio::test] async fn silent_ssh_server_times_out() {
    // TcpListener muet comme serveur SSH, timeout 200 ms → Err(Connection(m)) avec "Délai de connexion dépassé" et "via SSH 127.0.0.1:<port>"
}
// tests/ssh_tunnel.rs (Docker)
async fn postgres_session_through_ssh_serves_two_databases() {
    // cfg PG host "postgres", port 5432, ssh password ; open puis objects("meridian") et objects("meridian_other") OK (même tunnel)
}
async fn mysql_session_through_ssh_with_key() { /* page(tricky) OK */ }
async fn closing_session_closes_tunnel() { /* Connected.tunnel.local_addr() noté ; close(id) → connexion TCP à cette adresse refusée */ }
```

- [ ] **Step 2 : lancer** `cargo test -p meridian-core --test session` et `cargo test -p meridian-core --test ssh_tunnel -- --ignored` → FAIL.
- [ ] **Step 3 : implémenter.** SQLite : inchangé, `tunnel: None`. Réseau : si `cfg.ssh` est présent, `open_tunnel(ssh, creds.ssh_secret, host, port, host_keys)` puis driver avec `via = Some(tunnel.local_addr())` ; le tout dans le même `tokio::time::timeout`. Message de délai avec SSH : `"Délai de connexion dépassé ({s} s) vers {host}:{port} via SSH {ssh_host}:{ssh_port}"`. `SessionManager` stocke `Connected` à la place de `Arc<dyn Driver>`.
- [ ] **Step 4 : lancer** les commandes du Step 2 → PASS ; `cargo test --workspace` → PASS.
- [ ] **Step 5 : commit**

```bash
git add crates/core
git commit -m "feat(core): connect through an SSH tunnel that lives with the session"
```

---

### Task 6 : Pont Tauri — secret SSH, confiance d'hôte, erreurs détaillées

**Files:**
- Modify: `crates/core/src/secrets.rs`, `apps/desktop/src-tauri/src/state.rs`, `apps/desktop/src-tauri/src/commands.rs`, `apps/desktop/src-tauri/src/lib.rs`

**Interfaces:**
- Consumes : `Credentials`, `SessionManager::open` (T5) ; `HostKeyFiles`, `trust_host_key` (T3) ; `CoreError::details` (T4).
- Produces :
  ```rust
  pub fn ssh_secret_key(connection_id: &str) -> String; // "<id>/ssh"
  pub struct CommandError { pub code: String, pub message: String, #[serde(skip_serializing_if = "Option::is_none")] pub details: Option<serde_json::Value> }
  pub fn AppState::new(dir: PathBuf, secrets: Arc<dyn SecretStore>, host_keys: HostKeyFiles) -> Self;
  pub fn AppState::load(dir: PathBuf) -> Self; // HostKeyFiles::system(&dir)
  pub fn save_connection(&self, c: ConnectionConfig, password: Option<String>, ssh_secret: Option<String>) -> Result<ConnectionConfig, CommandError>;
  pub async fn test_connection(&self, c: ConnectionConfig, password: Option<String>, ssh_secret: Option<String>) -> Result<(), CommandError>;
  pub fn trust_ssh_host(&self, host: &str, port: u16, public_key: &str) -> Result<(), CommandError>;
  // commandes Tauri : save_connection(connection, password, ssh_secret), test_connection(connection, password, ssh_secret), trust_ssh_host(host, port, public_key)
  ```
  Côté JS les arguments arrivent en camelCase : `sshSecret`, `publicKey`.

- [ ] **Step 1 : tests** (module `tests` de `state.rs` ; `mem_state` passe `HostKeyFiles { user: None, app: dir/known_hosts }`)

```rust
#[test] fn saves_ssh_secret_under_its_own_key()          // ssh: Some(Password), ssh_secret Some("pw") → secrets.get("<id>/ssh") == Some("pw"), "<id>/db" inchangé
#[test] fn none_keeps_and_empty_deletes_ssh_secret()      // None → inchangé ; Some("") → supprimé
#[test] fn removing_ssh_deletes_its_secret()              // re-save avec ssh: None → "<id>/ssh" supprimé
#[test] fn changing_ssh_method_without_secret_deletes_it() // Password → Key{..} avec ssh_secret None → "<id>/ssh" supprimé
#[test] fn sqlite_deletes_both_secrets()
#[test] fn delete_connection_deletes_ssh_secret()
#[test] fn failed_save_of_new_connection_removes_written_secrets() // dossier en lecture seule → Err ; ni "<id>/db" ni "<id>/ssh"
#[test] fn failed_save_of_existing_connection_restores_secrets()    // connexion Password avec "<id>/ssh" = "pw" ; re-save en Key + phrase "kp" avec dossier en lecture seule → Err ; "<id>/ssh" vaut encore "pw" et la config relue est toujours Password
#[test] fn unknown_host_error_carries_details()           // CommandError::from(CoreError::SshUnknownHost(info)) → code "ssh_unknown_host", details == Some(json de info)
#[test] fn trust_ssh_host_writes_app_known_hosts()        // fichier dir/known_hosts contient "[bastion]:2222 ssh-ed25519 "
#[test] fn trust_ssh_host_rejects_garbage()               // code "invalid"
```

- [ ] **Step 2 : lancer** `cargo test -p meridian` → FAIL.
- [ ] **Step 3 : implémenter.** Règle du secret SSH dans `save_connection` : SQLite, `ssh == None`, ou méthode différente de celle enregistrée avec `ssh_secret == None` → suppression de `"<id>/ssh"` ; sinon même tri-état que le mot de passe. Avant de toucher au Trousseau, lire les valeurs actuelles de `"<id>/db"` et `"<id>/ssh"` ; si l'écriture du store échoue, les remettre telles quelles (connexion existante) ou les supprimer (nouvelle connexion), au mieux. `test_connection` : connexion connue et `ssh_secret == None` → secret enregistré. `connect` : `Credentials { db_password, ssh_secret }` lus dans le Trousseau. Enregistrer `commands::trust_ssh_host` dans `lib.rs`.
- [ ] **Step 4 : lancer** `cargo test --workspace` → PASS.
- [ ] **Step 5 : commit**

```bash
git add crates/core/src/secrets.rs apps/desktop/src-tauri
git commit -m "feat(desktop): store SSH secrets, trust SSH hosts, return error details"
```

---

### Task 7 : Modèle UI — formulaire SSL/SSH et confiance d'hôte

**Files:**
- Modify: `apps/desktop/ui/js/connection-form.js`, `apps/desktop/ui/js/api.js`
- Create: `apps/desktop/ui/js/host-trust.js`
- Test: `apps/desktop/ui/tests/connection-form.test.js`, `apps/desktop/ui/tests/host-trust.test.js`

**Interfaces:**
- Consumes : format JSON de T1 (`ssl: 'off'|'verify'|'no_verify'`, `ssh: { host, port, user, auth: { method: 'password' } | { method: 'key', path } } | null`) ; erreur `{ code: 'ssh_unknown_host', message, details: { host, port, algorithm, fingerprint, public_key } }` (T6).
- Produces :
  ```js
  export const DEFAULT_SSH_PORT = 22;
  // champs ajoutés au formulaire : ssl ('off' par défaut), ssh (bool), sshHost, sshPort, sshUser,
  // sshAuth ('password' | 'key'), sshKeyPath, sshSecret, sshSecretTouched
  export function setSshAuth(form, method) // → nouveau form ; méthode différente : sshSecret '' et sshSecretTouched true
  export function connectionFromForm(form) // → { connection, password, sshSecret }  (sshSecret null = inchangé)
  // host-trust.js
  export const CANCELLED = 'cancelled';
  export async function withHostTrust(run, { confirm, trust }) // → résultat de run()
  // api.js
  saveConnection(connection, password = null, sshSecret = null); testConnection(connection, password = null, sshSecret = null);
  trustSshHost(host, port, publicKey); pickSshKey() // dialogue natif, defaultPath = `${homeDir}/.ssh`, → chemin ou null
  ```

- [ ] **Step 1 : tests** (`node --test`)

```js
test('ancien ssl booléen relu', () => { /* formFromConnection({…, ssl: true}).ssl === 'verify' ; false → 'off' */ });
test('ssh désactivé → connection.ssh null et sshSecret null', () => {});
test('ssh par mot de passe', () => {
  // ssh true, sshHost ' bastion ', sshPort '', sshUser 'me', sshAuth 'password', sshSecret 'pw', touched
  // → connection.ssh deepEqual { host: 'bastion', port: null, user: 'me', auth: { method: 'password' } }, sshSecret 'pw'
});
test('ssh par clé', () => { /* auth deepEqual { method: 'key', path: '/Users/me/.ssh/id_ed25519' } */ });
test('validation ssh', () => {
  // ssh true et champs vides → { sshHost: "Indique l'hôte SSH.", sshUser: "Indique l'utilisateur SSH." } ;
  // sshPort 'abc' → sshPort 'Port invalide' ; sshAuth 'key' sans chemin → sshKeyPath 'Choisis une clé privée.'
});
test('changer de méthode SSH oublie le secret', () => {
  // form d'une connexion Password, sshSecretTouched false → setSshAuth(form, 'key') : sshSecret '', sshSecretTouched true
  // setSshAuth(form, 'password') (même méthode) → form inchangé
});
test('SQLite force ssl off et ssh null', () => {});
test("importer une URL garde le tunnel SSH", () => { /* formFromParsedUrl conserve ssh, sshHost, sshUser, sshAuth, sshKeyPath */ });
// host-trust.test.js
test('sans erreur : résultat direct, confirm jamais appelé', async () => {});
test('hôte inconnu accepté : trust(details) puis 2e essai', async () => { /* run appelé 2 fois ; confirm et trust reçoivent l'objet details tel quel (host, port, public_key inchangés) */ });
test('hôte inconnu refusé : rejette { code: CANCELLED }, trust jamais appelé', async () => {});
test('2e hôte inconnu après confiance : erreur propagée, pas de boucle', async () => {});
test('autre erreur : propagée telle quelle', async () => {});
```

- [ ] **Step 2 : lancer** `cd apps/desktop && npm test` → FAIL.
- [ ] **Step 3 : implémenter.** `withHostTrust` relance au plus une fois ; refus → `{ code: CANCELLED, message: 'Connexion annulée : hôte SSH non approuvé.' }`. `connectionFromForm` : port SSH vide → `null` ; espaces retirés ; en SQLite `ssl: 'off'`, `ssh: null`.
- [ ] **Step 4 : lancer** `npm test` → PASS.
- [ ] **Step 5 : commit**

```bash
git add apps/desktop/ui
git commit -m "feat(ui): model SSL modes, SSH tunnel fields and host trust"
```

---

### Task 8 : Vues — fiche de connexion, empreinte, barre d'état

**Files:**
- Modify: `apps/desktop/ui/js/views/connection-sheet.js`, `apps/desktop/ui/js/main.js`, `apps/desktop/ui/js/views/statusbar.js`, styles si besoin (`apps/desktop/ui/styles/`)
- Create: `apps/desktop/ui/js/views/host-key-sheet.js`

**Interfaces:**
- Consumes : tout T7.
- Produces : `export async function confirmHostKey(info) // → true si l'utilisateur fait confiance`

- [ ] **Step 1 : fiche de connexion.**
  - La case « SSL » devient une liste `#c-ssl` : « Désactivé » / « Requis, certificat vérifié » / « Requis, sans vérification ». En mode sans vérification, texte d'aide : « Le trafic est chiffré, mais l'identité du serveur n'est pas vérifiée. »
  - Bloc réseau : case « Tunnel SSH » (`#c-ssh`) qui affiche : Hôte SSH (`#c-sshHost`), Port (`#c-sshPort`, placeholder `22`), Utilisateur SSH (`#c-sshUser`), segment « Mot de passe | Clé privée » (via `setSshAuth`), puis soit « Mot de passe SSH », soit « Clé privée » (champ texte `#c-sshKeyPath` + « Choisir… » → `api.pickSshKey`) et « Phrase secrète ». Placeholder des champs secrets en modification : « Inchangé ».
  - `testIt` passe par `withHostTrust(() => api.testConnection(...), { confirm: confirmHostKey, trust: (d) => api.trustSshHost(d.host, d.port, d.public_key) })`.
- [ ] **Step 2 : feuille d'empreinte** (`host-key-sheet.js`, sur le modèle de `confirm-sheet.js`) : titre « Hôte SSH inconnu » ; première ligne en gras `{host}:{port}` (toujours affichée, jamais remplacée par le nom de la connexion) ; texte « Première connexion à {host}:{port}. Vérifie que cette empreinte est bien celle du serveur avant de continuer. » ; empreinte `{algorithm} {fingerprint}` en police à chasse fixe, sélectionnable ; boutons « Annuler » (focus par défaut) et « Faire confiance et continuer ».
- [ ] **Step 3 : ouverture.** `openConnection` (`main.js`) enveloppe `api.connect` dans `withHostTrust`. Code `cancelled` → toast orange avec le message ; autre erreur → toast rouge actuel. Barre d'état : `connection.ssh` → « {nom} · SSH ».
- [ ] **Step 4 : vérifier.** `cargo test --workspace` et `npm test` → PASS. Puis à la main (`docker compose -f docker-compose.test.yml up -d --build --wait`, `cargo tauri dev`) :
  1. Connexion PG via SSH `127.0.0.1:52222`, mot de passe `meridian`, base `postgres:5432` → feuille d'empreinte ; « Annuler » → toast orange, rien n'est écrit ; recommencer, accepter → la base s'ouvre, barre d'état « · SSH ». `~/Library/Application Support/com.julesbourin.meridian/known_hosts` contient `[127.0.0.1]:52222`.
  2. Reconnexion → pas de feuille.
  3. Même chose avec la clé `crates/core/tests/fixtures/sshd/id_ed25519_protected` et la phrase `meridian` vers `mysql:3306`.
  4. Remplacer la ligne de `known_hosts` par une autre clé ed25519 → refus « a changé ».
  5. PG direct (`127.0.0.1:55432`) en « Requis, certificat vérifié » → message avec le conseil auto-signé ; « Requis, sans vérification » → s'ouvre.
  6. Modifier la connexion, passer de « Mot de passe » à « Clé privée » sans phrase → la connexion ne renvoie pas l'ancien mot de passe (erreur « clé protégée » si la clé l'est).
- [ ] **Step 5 : commit**

```bash
git add apps/desktop/ui
git commit -m "feat(ui): configure SSL and SSH tunnels, confirm unknown SSH host keys"
```

---

## Hors périmètre (reporté)

Agent SSH (`SSH_AUTH_SOCK`), saut par plusieurs bastions (`ProxyJump`), lecture de `~/.ssh/config`, certificat client SSL / autorité de certification personnalisée, reconnexion automatique d'un tunnel coupé (la session renvoie une erreur ; on se reconnecte à la main).
