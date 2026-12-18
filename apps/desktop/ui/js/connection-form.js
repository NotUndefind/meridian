// Modèle du formulaire de connexion (logique pure, testée sous node).
// Les champs texte restent des chaînes ; connectionFromForm() produit la ConnectionConfig envoyée à Rust.

export const DEFAULT_PORTS = { postgres: 5432, mysql: 3306 };
export const DEFAULT_SSH_PORT = 22;

const SSL_MODES = ['off', 'verify', 'no_verify'];
/** Ancien format booléen (true → 'verify', false → 'off') et nouveaux modes. */
const sslMode = (v) => (SSL_MODES.includes(v) ? v : v === true ? 'verify' : 'off');

const baseName = (path) => path.split(/[\\/]/).pop().replace(/\.(db3?|sqlite3?)$/i, '');
const orNull = (s) => { const t = String(s ?? '').trim(); return t || null; };

export function emptyForm(engine = 'postgres') {
  return {
    id: '', name: '', engine, host: '', port: '', user: '', database: '', file: '',
    group_id: null, color: null, ssl: 'off', password: '', passwordTouched: false,
    ssh: false, sshHost: '', sshPort: '', sshUser: '', sshAuth: 'password', sshKeyPath: '',
    sshSecret: '', sshSecretTouched: false, sshAuthOriginal: null,
  };
}

export function formFromConnection(cfg) {
  const ssh = cfg.ssh ?? null;
  return {
    id: cfg.id ?? '', name: cfg.name ?? '', engine: cfg.engine ?? 'postgres',
    host: cfg.host ?? '', port: cfg.port == null ? '' : String(cfg.port),
    user: cfg.user ?? '', database: cfg.database ?? '', file: cfg.file ?? '',
    group_id: cfg.group_id ?? null, color: cfg.color ?? null, ssl: sslMode(cfg.ssl),
    password: '', passwordTouched: false,
    ssh: Boolean(ssh), sshHost: ssh?.host ?? '', sshPort: ssh?.port == null ? '' : String(ssh.port),
    sshUser: ssh?.user ?? '', sshAuth: ssh?.auth?.method === 'key' ? 'key' : 'password',
    sshKeyPath: ssh?.auth?.method === 'key' ? (ssh.auth.path ?? '') : '',
    sshSecret: '', sshSecretTouched: false,
    // Méthode SSH de la connexion chargée (null si elle n'avait pas de tunnel).
    sshAuthOriginal: ssh ? (ssh.auth?.method === 'key' ? 'key' : 'password') : null,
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
    if (form.ssh) {
      if (!String(form.sshHost ?? '').trim()) errors.sshHost = "Indique l'hôte SSH.";
      if (!validPort(form.sshPort)) errors.sshPort = 'Port invalide';
      if (!String(form.sshUser ?? '').trim()) errors.sshUser = "Indique l'utilisateur SSH.";
      if (form.sshAuth === 'key' && !String(form.sshKeyPath ?? '').trim()) errors.sshKeyPath = 'Choisis une clé privée.';
    }
  }
  return errors;
}

function derivedName(form) {
  const name = String(form.name ?? '').trim();
  if (name) return name;
  if (form.engine === 'sqlite') return baseName(String(form.file ?? '').trim());
  return orNull(form.database) ?? String(form.host ?? '').trim();
}

/**
 * Changer de méthode SSH oublie le secret stocké : un mot de passe ne doit jamais servir de
 * phrase secrète. Même méthode → formulaire inchangé. Revenir à la méthode d'origine de la
 * connexion rend le secret enregistré (« inchangé ») et abandonne ce qui a été tapé entre-temps.
 */
export function setSshAuth(form, method) {
  if (form.sshAuth === method) return form;
  if (form.sshAuthOriginal === method) {
    return { ...form, sshAuth: method, sshSecret: '', sshSecretTouched: false };
  }
  return { ...form, sshAuth: method, sshSecret: '', sshSecretTouched: true };
}

function sshFromForm(form) {
  const port = String(form.sshPort ?? '').trim();
  const auth = form.sshAuth === 'key'
    ? { method: 'key', path: String(form.sshKeyPath ?? '').trim() }
    : { method: 'password' };
  return {
    host: String(form.sshHost ?? '').trim(),
    port: port ? Number(port) : null,
    user: String(form.sshUser ?? '').trim(),
    auth,
  };
}

/**
 * → { connection, password, sshSecret } ; password / sshSecret : null = laisser la valeur stockée,
 * '' = la supprimer.
 */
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
    ssl: sqlite ? 'off' : sslMode(form.ssl),
    ssh: !sqlite && form.ssh ? sshFromForm(form) : null,
  };
  return {
    connection,
    password: form.passwordTouched ? String(form.password ?? '') : null,
    sshSecret: connection.ssh && form.sshSecretTouched ? String(form.sshSecret ?? '') : null,
  };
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
    ssh: form.ssh, sshHost: form.sshHost, sshPort: form.sshPort, sshUser: form.sshUser,
    sshAuth: form.sshAuth, sshKeyPath: form.sshKeyPath,
    sshSecret: form.sshSecret, sshSecretTouched: form.sshSecretTouched,
    sshAuthOriginal: form.sshAuthOriginal,
    password: hasPassword ? parsed.password : '',
    passwordTouched: hasPassword || otherServer,
  };
}
