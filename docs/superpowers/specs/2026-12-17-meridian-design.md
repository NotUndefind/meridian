# Meridian — document de conception

Date : 2026-12-17 · Statut : à valider (relu)

## 1. Intention

Meridian est un client de bases de données pour macOS. Il doit **remplacer TablePlus au quotidien** pour son auteur : ouvrir une connexion, parcourir les tables, lire et corriger des données, lancer du SQL, exporter un résultat. Il reprend le style visuel de [constellation](https://github.com/NotUndefind/constellation) (même famille d'apps, même logo réinterprété).

Conséquence directe de « usage quotidien » : la **robustesse et la vitesse sur de vraies bases** passent avant les fonctionnalités annexes. Une app qui fige sur une grosse table ou qui affiche mal un `jsonb` a échoué, même si elle coche toutes les cases.

## 2. Objectifs, non-objectifs, anti-objectifs

### Objectifs (MVP)

Moteurs : **PostgreSQL, MySQL/MariaDB, SQLite**.

| Domaine | Fonctionnalité |
|---|---|
| Connexions | Fiche par moteur (hôte, port, user, mot de passe, base, SSL) ; fichier pour SQLite |
| | Tunnel SSH (mot de passe ou clé privée, avec passphrase) |
| | Import depuis une URL (`postgres://`, `mysql://`, `sqlite://`) et « copier en URL » |
| | Groupes et couleur par connexion ; tester la connexion |
| | Mots de passe dans le Trousseau macOS |
| Navigation | Sidebar : bases → schémas → tables / vues / fonctions, avec recherche |
| | Onglets (une table ou une requête par onglet), plusieurs connexions ouvertes |
| | Inspecteur à droite : la ligne sélectionnée en vue clé/valeur |
| Données | Grille paginée et virtualisée, tri par colonne (côté serveur) |
| | Filtres : liste de règles `colonne · opérateur · valeur`, combinées en ET |
| | Édition de cellules en brouillon, ajout / duplication / suppression de lignes ; ⌘S valide (transaction), ⌘Z / « Annuler » jette le brouillon |
| | Copier la sélection en TSV (défaut), CSV, JSON, ou `INSERT` SQL |
| SQL | Éditeur avec coloration (CodeMirror 6) |
| | Exécuter la requête sous le curseur (⌘↵) ou tout le script (⇧⌘↵) ; un onglet de résultat par requête qui renvoie des lignes |
| | Annuler une requête en cours |
| Structure | Lecture seule : colonnes (type, null, défaut), index, clés étrangères, contraintes, DDL |
| Export | Résultat ou table entière en CSV / JSON, écrit en flux (pas tout en mémoire) |
| Apparence | Clair / sombre / système, tokens de constellation |

### Non-objectifs (plus tard)

Autres moteurs, modification de structure, schéma visuel, import CSV/SQL, historique et favoris de requêtes, auto-complétion, suivi des clés étrangères au clic, éditeur JSON, workspaces, recherche globale ⌘P, mode « production » avec confirmation.

### Anti-objectifs

- Charger une table entière en mémoire.
- Bloquer l'interface pendant une requête.
- Stocker un mot de passe en clair sur disque.
- Modifier des données sans que l'utilisateur voie et valide le changement.
- Modifier une table sans clé primaire en devinant la ligne (édition refusée, lecture seule, message clair).

## 3. Contraintes

- macOS 11+ uniquement (comme constellation).
- Rust pour toute la logique ; Tauri 2 ; interface HTML/CSS/JS sans framework ni bundler.
- TDD : la logique métier (core Rust, modèle JS) est testée avant d'être écrite.
- CSP stricte comme constellation : dépendances front embarquées dans `ui/vendor/`, rien depuis un CDN.

## 4. Approches envisagées

| Approche | Pour | Contre | Décision |
|---|---|---|---|
| A. `sqlx` pour les 3 moteurs | Un seul crate | Décodage dynamique faible (types inconnus en erreur), pas d'annulation propre, multi-requêtes limité | Écartée |
| **B. Un driver natif par moteur derrière un `trait Driver`** | Tous les types, annulation, multi-requêtes ; chaque driver testable seul | ~3× plus de code de connexion | **Retenue par l'utilisateur** |
| C. Piloter `psql` / `mysql` en CLI | Rapide à brancher | Dépend de la machine, parsing fragile, lent | Écartée |

Crates : `tokio-postgres` (+ `postgres-native-tls` ou `tokio-postgres-rustls` pour SSL), `mysql_async`, `rusqlite` (feature `bundled`, exécuté dans `spawn_blocking`). SSH : `russh` + `russh-keys`. Trousseau : `keyring`.

## 5. Architecture

Reprend l'arborescence de constellation :

```
meridian/
├── Cargo.toml                 # workspace : crates/core, apps/desktop/src-tauri
├── crates/core/               # meridian-core : aucune dépendance à Tauri
│   └── src/
│       ├── model.rs           # Connexion, Value, Column, Page, Filter, Change…
│       ├── url.rs             # parse / génère les URL de connexion
│       ├── store.rs           # connections.json (sans secrets) + groupes
│       ├── secrets.rs         # trait SecretStore ; impl Trousseau + impl mémoire (tests)
│       ├── ssh.rs             # tunnel russh → port local
│       ├── driver/mod.rs      # trait Driver + Dialect (quoting, pagination)
│       ├── driver/{postgres,mysql,sqlite}.rs
│       ├── sql/split.rs       # découpe un script en requêtes (chaînes, commentaires, $$)
│       ├── sql/build.rs       # SELECT paginé/trié/filtré, UPDATE/INSERT/DELETE paramétrés
│       ├── export.rs          # CSV / JSON en flux
│       └── session.rs         # sessions ouvertes, requêtes en cours, annulation
├── apps/desktop/
│   ├── src-tauri/             # commandes Tauri fines qui délèguent au core
│   └── ui/                    # index.html, styles/ (tokens.css de constellation), js/, vendor/codemirror
└── docs/
```

### 5.1 Interface `Driver` (forme visée, à affiner par le builder)

```rust
#[async_trait]
trait Driver: Send + Sync {
    fn dialect(&self) -> &dyn Dialect;
    async fn databases(&self) -> Result<Vec<String>>;
    async fn objects(&self, db: &str) -> Result<Vec<SchemaObjects>>; // schémas → tables/vues/fonctions
    async fn structure(&self, table: &TableRef) -> Result<TableStructure>;
    async fn page(&self, q: &PageQuery) -> Result<Page>;              // tri, filtres, offset, limit
    async fn count(&self, q: &PageQuery) -> Result<Option<u64>>;      // peut être estimé/omis
    async fn execute(&self, sql: &str, cancel: CancelToken) -> Result<Vec<StatementResult>>;
    async fn apply(&self, table: &TableRef, changes: &[Change]) -> Result<()>; // une transaction
}
```

### 5.2 Valeurs

Toute cellule devient un `Value` sérialisable : `Null`, `Bool`, `Int(i64)`, `Float(f64)`, `Decimal(String)`, `Text(String)`, `Json(serde_json::Value)`, `Bytes { len, preview_hex }`, `Date/Time/Timestamp(String ISO)`, `Uuid(String)`, `Array(Vec<Value>)`, `Unknown { type_name, text }`.
Règle : un type non reconnu ne fait **jamais** échouer la requête ; il est rendu en texte via `Unknown`. Les grands entiers et décimaux restent en chaîne pour ne pas perdre de précision côté JS.

### 5.3 Flux principaux

- **Ouvrir une table** : `page(offset=0, limit=300)` → la grille affiche ; défilement → pages suivantes ; tri/filtre → la requête est refaite côté serveur. Le nombre total de lignes est demandé à part et peut arriver après (pour PG, estimation `pg_class.reltuples` si la table est grosse).
- **Éditer** : les changements vivent dans un brouillon côté UI (cellules surlignées). ⌘S envoie la liste de `Change` → `apply` en une transaction, requêtes paramétrées, lignes identifiées par la clé primaire. Échec = rollback, brouillon conservé, erreur affichée.
- **SQL** : `sql/split.rs` découpe le script ; chaque requête est exécutée dans l'ordre ; arrêt à la première erreur. Les résultats sont limités à 1000 lignes affichées par défaut avec mention « tronqué ».
- **Annuler** : chaque exécution reçoit un `CancelToken` ; PG via `cancel_token()`, MySQL via `KILL QUERY` sur une 2ᵉ connexion, SQLite via `interrupt()`.
- **SSH** : à la connexion, `ssh.rs` ouvre un tunnel vers `hôte:port` distant et renvoie un port local ; le driver se connecte à `127.0.0.1:port_local`. Le tunnel vit autant que la session.

### 5.4 Pont Tauri

Commandes `async` fines (`connect`, `disconnect`, `list_objects`, `get_structure`, `get_page`, `run_sql`, `cancel`, `apply_changes`, `export`, CRUD connexions/groupes, réglages). Les sessions sont identifiées par un `session_id` ; les requêtes en cours par un `query_id`. Les erreurs remontent en `{ code, message }` lisible.

## 6. Interface

Mise en page de constellation : barre de titre « overlay » avec logo + nom, sidebar à gauche (vibrancy), contenu au centre, inspecteur repliable à droite, barre d'état en bas.

```
┌──────────────────────────────────────────────────────────────────────┐
│ ✦ Meridian   [● prod-api ▾]  [Données|Structure]  ⌕ Filtrer   ◫  ⚙   │
├──────────────┬───────────────────────────────────────┬───────────────┤
│ ⌕ Rechercher │ users ×  │ requête 1 ×  │ +          │ id 42         │
│ ▾ public     │ ☰ email   contient  @gmail     + −    │ email  …      │
│   ▦ users    │ ID▲  EMAIL          CRÉÉ LE          │ created_at …  │
│   ▦ orders   │ 41   a@b.fr         2026-01-02       │               │
│   ◫ v_stats  │ 42   c@d.fr  ✎      2026-01-03       │               │
│ ▸ billing    │ …                                    │               │
├──────────────┴───────────────────────────────────────┴───────────────┤
│ 1 modification · ⌘S valider     300 / ~1,2 M lignes     PG 16 · ssh │
└──────────────────────────────────────────────────────────────────────┘
```

- Écran d'accueil (aucune connexion ouverte) : liste des connexions par groupe, pastille de couleur, bouton « Nouvelle connexion », import d'URL.
- Reprise directe de `tokens.css` et des composants de constellation (boutons, segments, sheets, toasts, inspecteur).
- Logo : l'étoile filante de constellation posée sur un arc de méridien ; même trait, même noir.
- Libellés en français.

## 7. Tests et vérification

- **Core Rust** (TDD) : `url`, `sql/split`, `sql/build` (quoting et paramètres par dialecte), `export`, `store`, conversion des types → `Value`. Tests unitaires purs.
- **Drivers** : tests d'intégration contre de vraies bases via `docker compose` (PG 16, MySQL 8, MariaDB 11) et un fichier SQLite temporaire ; une table de fixtures couvrant les types délicats (jsonb, uuid, arrays, numeric, timestamptz, bytea, enum). Ignorés si Docker absent (`#[ignore]` + commande dédiée).
- **UI JS** : `node --test` sur le modèle de grille, le brouillon d'édition, les filtres, la copie (comme constellation).
- Vérification : `cargo test --workspace`, `npm test` (dans `apps/desktop`), `cargo tauri dev` pour l'essai manuel.

## 8. Précisions (issues de la relecture)

Marquées *(choix Claude)* quand elles n'ont pas été validées explicitement par l'utilisateur.

- **SSH, clé d'hôte** *(choix Claude)* : vérifiée contre `~/.ssh/known_hosts`. Hôte inconnu → feuille de confirmation avec l'empreinte, puis ajout dans un `known_hosts` propre à Meridian. Clé changée → connexion refusée avec message explicite. Jamais d'acceptation silencieuse.
- **Pagination** *(choix Claude)* : `LIMIT/OFFSET` pour le MVP. Le keyset est reporté ; `PageQuery` garde la porte ouverte (champ `after` optionnel non utilisé).
- **Résultats SQL** *(choix Claude)* : lecture seule, 1000 lignes affichées. « Exporter » relance la requête complète en flux vers le fichier, sans limite.
- **Opérateurs de filtre** *(choix Claude)* : `=`, `≠`, `<`, `≤`, `>`, `≥`, `contient`, `ne contient pas`, `commence par`, `finit par`, `est NULL`, `n'est pas NULL`, `dans (liste)`. La valeur saisie est envoyée en texte et castée côté serveur vers le type de la colonne (`$1::type` en PG, `CAST` en MySQL, affinité en SQLite). `contient` sur un type non textuel caste la colonne en texte.
- **Plusieurs bases** *(choix Claude)* : PG ouvre une connexion par base à la demande, toutes passant par le même tunnel SSH (le tunnel vit avec la session, pas avec la base). MySQL : base = schéma, une seule connexion. SQLite : un fichier = une base.
- **Fonctions dans la sidebar** *(choix Claude)* : clic → onglet affichant leur DDL en lecture seule.
- **Fichiers** *(choix Claude)* : `~/Library/Application Support/com.julesbourin.meridian/` contient `connections.json` (sans secrets), `settings.json` (thème, taille de page, police de l'éditeur), `known_hosts`.
- **Distribution** *(choix Claude)* : build local non signé (`cargo tauri build`, `.app` + `.dmg`) ; pas de notarisation ni de mise à jour automatique dans le MVP. Cible macOS 11 conservée (alignée sur constellation, ne coûte rien).
- **Types éditables** (décidé par l'utilisateur) : texte, nombres (entiers, flottants, décimaux), booléens, dates/heures, uuid, enum, et JSON édité en texte (validé avant envoi). Tableaux, binaire (`bytea`/`BLOB`), types `Unknown` : lecture seule, avec une infobulle « type non éditable ». La valeur saisie est envoyée en texte et castée côté serveur, comme pour les filtres.
- **NULL vs vide** *(choix Claude)* : distingués partout. La grille affiche `NULL` en gris italique ; l'inspecteur et le menu contextuel offrent « Mettre à NULL ».

## 9. Décisions laissées au builder

- Détail des signatures du `trait Driver` et découpage en phases du plan.
- Choix TLS (`native-tls` vs `rustls`).
- Implémentation de la grille virtualisée (taille de page, hauteur de ligne).
- Format exact de `connections.json` et de la clé Trousseau (service `com.julesbourin.meridian`).
- Raccourcis clavier secondaires.
