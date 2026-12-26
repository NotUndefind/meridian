# Contribuer à Meridian

## Mise en place

Il faut macOS 11 ou plus, Rust (stable), Node.js et les outils en ligne de commande de Xcode. Docker sert seulement aux tests d'intégration.

```sh
cd apps/desktop && npm install && npx tauri dev
```

## Règles d'architecture

- `crates/core/` (`meridian-core`) contient toute la logique métier et ne dépend pas de Tauri.
- `apps/desktop/src-tauri/` expose des commandes Tauri fines qui délèguent au core.
- `apps/desktop/ui/` est en HTML/CSS/JS sans framework ni bundler. La CSP est stricte : les dépendances front sont embarquées dans `ui/vendor/` (CodeMirror se régénère avec `scripts/vendor-codemirror.sh`), rien ne vient d'un CDN.

## Façon de travailler

1. Crée une branche depuis `main`.
2. Écris le test avant le code pour la logique métier (core Rust et modèles JS de l'interface).
3. Lance tous les tests avant d'ouvrir une pull request (il n'y a pas d'intégration continue).
4. Commits au format conventionnel : `<type>(<scope>): description`.

## Tests

```sh
cargo test --workspace            # core Rust et SQLite
cd apps/desktop && npm test       # modèles de l'interface (node --test)
```

### Tests d'intégration

Les tests PostgreSQL, MySQL, MariaDB et du tunnel SSH tournent contre des bases Docker et sont marqués `#[ignore]` (ignorés par `cargo test`).

```sh
docker compose -f docker-compose.test.yml up -d --wait
cargo test -p meridian-core -- --ignored
docker compose -f docker-compose.test.yml down -v
```

Ports par défaut : PostgreSQL 55432, MySQL 53306, MariaDB 53307 (utilisateur, mot de passe et base `meridian`). Pour viser d'autres serveurs, définis `MERIDIAN_TEST_PG`, `MERIDIAN_TEST_MYSQL` ou `MERIDIAN_TEST_MARIADB` (URL de connexion).
