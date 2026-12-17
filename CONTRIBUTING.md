# Contributing to meridian

## Setup

See `INSTALL.md`.

## Workflow

1. Branch off the default branch.
2. Implement against the wired route stubs - keep architecture boundaries (see `INSTALL.md`).
3. Add or extend tests alongside the code (see `INSTALL.md` for how to run them).
4. Run the suite before opening a request.

## Conventions

- Commits: conventional commits (`<type>(<scope>): description`).
- The CI pipeline runs the test suite on every push; keep it green.
- Do not put business logic in route stubs until you replace them with real handlers.

## Tests d'intégration

Les tests PostgreSQL/MySQL/MariaDB tournent contre des bases Docker et sont marqués `#[ignore = "docker"]` (ignorés par `cargo test`).

```sh
docker compose -f docker-compose.test.yml up -d --wait && cargo test -p meridian-core --test postgres_driver --test mysql_driver -- --ignored
docker compose -f docker-compose.test.yml down -v
```

Ports par défaut : PostgreSQL 55432, MySQL 53306, MariaDB 53307 (utilisateur, mot de passe et base `meridian`). Pour viser d'autres serveurs, définir `MERIDIAN_TEST_PG`, `MERIDIAN_TEST_MYSQL` ou `MERIDIAN_TEST_MARIADB` (URL de connexion).
