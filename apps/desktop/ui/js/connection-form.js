// Modèle du formulaire de connexion (logique pure, testée sous node).
// Les champs texte restent des chaînes ; connectionFromForm() produit la ConnectionConfig envoyée à Rust.

export const DEFAULT_PORTS = { postgres: 5432, mysql: 3306 };

const baseName = (path) => path.split(/[\\/]/).pop().replace(/\.(db3?|sqlite3?)$/i, '');
const orNull = (s) => { const t = String(s ?? '').trim(); return t || null; };

export function emptyForm(engine = 'postgres') {
  return {
    id: '', name: '', engine, host: '', port: '', user: '', database: '', file: '',
    group_id: null, color: null, ssl: false, password: '', passwordTouched: false,
  };
}

export function formFromConnection(cfg) {
  return {
    id: cfg.id ?? '', name: cfg.name ?? '', engine: cfg.engine ?? 'postgres',
    host: cfg.host ?? '', port: cfg.port == null ? '' : String(cfg.port),
    user: cfg.user ?? '', database: cfg.database ?? '', file: cfg.file ?? '',
    group_id: cfg.group_id ?? null, color: cfg.color ?? null, ssl: Boolean(cfg.ssl),
    password: '', passwordTouched: false,
  };
}

const validPort = (port) => {
  const s = String(port ?? '').trim();
  if (!s) return true;
  if (!/^\d+$/.test(s)) return false;
  const n = Number(s);
  return n >= 1 && n <= 65535;
};

/** → { champ: message } ; objet vide = formulaire valide. */
export function validateForm(form) {
  const errors = {};
  if (form.engine === 'sqlite') {
    if (!String(form.file ?? '').trim()) errors.file = 'Choisis un fichier SQLite.';
  } else {
    if (!String(form.host ?? '').trim()) errors.host = "Indique l'hôte.";
    if (!validPort(form.port)) errors.port = 'Port invalide';
  }
  return errors;
}

function derivedName(form) {
  const name = String(form.name ?? '').trim();
  if (name) return name;
  if (form.engine === 'sqlite') return baseName(String(form.file ?? '').trim());
  return orNull(form.database) ?? String(form.host ?? '').trim();
}

/** → { connection, password } ; password null = laisser le mot de passe stocké, '' = le supprimer. */
export function connectionFromForm(form) {
  const sqlite = form.engine === 'sqlite';
  const port = String(form.port ?? '').trim();
  const connection = {
    id: form.id ?? '',
    name: derivedName(form),
    engine: form.engine,
    host: sqlite ? null : orNull(form.host),
    port: sqlite || !port ? null : Number(port),
    user: sqlite ? null : orNull(form.user),
    database: sqlite ? null : orNull(form.database),
    file: sqlite ? String(form.file ?? '').trim() : null,
    group_id: form.group_id ?? null,
    color: form.color ?? null,
    ssl: sqlite ? false : Boolean(form.ssl),
  };
  return { connection, password: form.passwordTouched ? String(form.password ?? '') : null };
}

/** Applique le résultat de parse_connection_url en gardant id, groupe, couleur (et nom saisi) du formulaire. */
export function formFromParsedUrl(form, parsed) {
  const next = formFromConnection(parsed.connection);
  const hasPassword = parsed.password != null;
  // En édition, une URL sans mot de passe qui vise un autre serveur ne doit pas réutiliser
  // le mot de passe stocké : on le supprime.
  const otherServer = Boolean(form.id)
    && ['engine', 'host', 'port', 'user'].some((k) => String(form[k] ?? '').trim() !== String(next[k] ?? '').trim());
  return {
    ...next,
    id: form.id, group_id: form.group_id, color: form.color,
    name: String(form.name ?? '').trim() ? form.name : next.name,
    password: hasPassword ? parsed.password : '',
    passwordTouched: hasPassword || otherServer,
  };
}
