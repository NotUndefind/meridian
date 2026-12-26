<p align="center">
  <img src="apps/desktop/src-tauri/icons/128x128@2x.png" width="128" alt="Icône de Meridian">
</p>

<h1 align="center">Meridian</h1>

<p align="center">
  Client de bases de données pour macOS, écrit en Rust.<br>
  <strong>PostgreSQL, MySQL / MariaDB et SQLite</strong>, dans une seule app rapide.
</p>

<p align="center">
  <img src="docs/screenshots/readme/02-donnees-filtres.png" width="820" alt="Table filtrée avec l'inspecteur de ligne">
</p>

## Fonctionnalités

- **Trois moteurs** : PostgreSQL, MySQL / MariaDB et SQLite, chacun avec son driver natif (tous les types sont lus, un type inconnu s'affiche en texte au lieu de faire échouer la requête).
- **Connexions** :
  - fiche par moteur (hôte, port, utilisateur, base) ou fichier pour SQLite ;
  - **SSL** en trois modes (désactivé, requis sans vérification, vérifié) ;
  - **tunnel SSH** par mot de passe ou clé privée (avec passphrase), empreinte de l'hôte vérifiée contre `known_hosts` et confirmée à la première connexion ;
  - **import d'une URL** (`postgres://`, `mysql://`, `sqlite://`) et « copier en URL » ;
  - groupes, couleur par connexion, bouton « Tester » ;
  - mots de passe rangés dans le **Trousseau macOS**, jamais en clair sur le disque.
- **Navigation** : bases, schémas, tables, vues et fonctions dans la barre latérale, avec recherche ; un onglet par table ou par requête ; plusieurs connexions ouvertes en même temps.
- **Données** :
  - grille paginée et virtualisée, tri par colonne fait par le serveur ;
  - **filtres** `colonne · opérateur · valeur` combinés (`=`, `≠`, `<`, `>`, `entre`, `contient`, `commence par`, `est NULL`, `dans (liste)`…) ;
  - **inspecteur** : la ligne sélectionnée en vue clé / valeur ;
  - `NULL` et chaîne vide toujours distingués.
- **Édition** : modifier des cellules, ajouter, dupliquer ou supprimer des lignes. Tout reste en brouillon, surligné, jusqu'à **⌘S** qui applique en une seule transaction ; **⌘Z** jette le brouillon. Une table sans clé primaire reste en lecture seule.
- **Copie** de la sélection en TSV, CSV, JSON ou `INSERT` SQL.
- **Éditeur SQL** (CodeMirror 6, coloration) :

  | Raccourci | Action |
  |---|---|
  | ⌘↵ | Exécuter la requête sous le curseur (ou la sélection) |
  | ⇧⌘↵ | Exécuter tout le script |
  | Arrêter | Annuler la requête en cours |

  Un onglet de résultat par requête qui renvoie des lignes.
- **Structure** (lecture seule) : colonnes (type, null, défaut), index, clés étrangères, contraintes et **DDL** ; DDL des fonctions.
- **Export** d'une table (avec ses filtres et son tri) ou d'un résultat SQL en **CSV** ou **JSON**, écrit en flux : rien n'est chargé en entier en mémoire, et l'export peut être annulé.
- **Réglages** : thème clair, sombre ou système, nombre de lignes par page, police de l'éditeur.

<table>
  <tr>
    <td><img src="docs/screenshots/readme/03-editeur-sql.png" alt="Éditeur SQL et résultat d'une requête"></td>
    <td><img src="docs/screenshots/readme/04-structure.png" alt="Vue Structure : colonnes, index, clés étrangères et DDL"></td>
  </tr>
  <tr>
    <td align="center">Éditeur SQL</td>
    <td align="center">Structure et DDL</td>
  </tr>
</table>

<p align="center">
  <img src="docs/screenshots/readme/01-accueil.png" width="620" alt="Écran d'accueil avec la liste des connexions">
</p>

## Installation

Il n'y a pas encore de version publiée : il faut construire l'app (voir [Compiler](#compiler)).

1. Ouvre le `.dmg` produit et glisse **Meridian** dans Applications.
2. L'app n'est pas signée : la première fois, fais **clic droit → Ouvrir**.

Les connexions et réglages sont rangés dans `~/Library/Application Support/com.julesbourin.meridian/` (`connections.json` sans les mots de passe, `settings.json`, `known_hosts`).

## Compiler

Il faut macOS 11 ou plus, Rust (stable), Node.js et les outils en ligne de commande de Xcode.

```bash
cd apps/desktop
npm install
npx tauri build
# → target/release/bundle/macos/Meridian.app
# → target/release/bundle/dmg/Meridian_<version>_aarch64.dmg
```

En développement :

```bash
cd apps/desktop && npm install && npx tauri dev
```

## Tests

```bash
cargo test --workspace            # core Rust et SQLite
cd apps/desktop && npm test       # modèles de l'interface (node --test)
```

Les tests PostgreSQL, MySQL, MariaDB et du tunnel SSH tournent contre des bases Docker :

```bash
docker compose -f docker-compose.test.yml up -d --wait
cargo test -p meridian-core -- --ignored
docker compose -f docker-compose.test.yml down -v
```

Détails (ports, variables d'environnement) dans [CONTRIBUTING.md](CONTRIBUTING.md).

## Structure

```
crates/core/         Logique métier en Rust : drivers, URL, Trousseau, tunnel SSH, export, réglages
apps/desktop/        App Tauri 2 : commandes Rust (src-tauri/) et interface HTML/CSS/JS sans framework (ui/)
scripts/             Régénération du bundle CodeMirror embarqué
docker-compose.test.yml   Bases de test pour les tests d'intégration
```

## Licence

MIT
