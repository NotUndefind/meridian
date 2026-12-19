// Pont vers Rust : une fonction par commande Tauri (arguments en camelCase côté JS).
// Les erreurs arrivent sous la forme { code, message }.

const tauri = window.__TAURI__;
export const isTauri = Boolean(tauri?.core?.invoke);

function invoke(cmd, args = {}) {
  if (!isTauri) return Promise.reject({ code: 'no_tauri', message: 'Meridian doit être lancé dans son application.' });
  return tauri.core.invoke(cmd, args);
}

/** Message lisible d'une erreur de commande (ou de toute autre exception). */
export const errorMessage = (err) => err?.message ?? String(err);

const SQLITE_EXTENSIONS = ['db', 'sqlite', 'sqlite3', 'db3'];

/** Sélecteur de fichier natif → chemin, ou null si annulé. */
async function pickSqliteFile() {
  if (!isTauri) return null;
  const path = await tauri.dialog.open({
    multiple: false,
    directory: false,
    filters: [{ name: 'Base SQLite', extensions: SQLITE_EXTENSIONS }, { name: 'Tous', extensions: ['*'] }],
  });
  return typeof path === 'string' ? path : null;
}

/** Sélecteur de clé privée (dossier ~/.ssh par défaut) → chemin, ou null si annulé. */
async function pickSshKey() {
  if (!isTauri) return null;
  let defaultPath;
  try { defaultPath = `${await tauri.path.homeDir()}/.ssh`; } catch { defaultPath = undefined; }
  const path = await tauri.dialog.open({ multiple: false, directory: false, defaultPath });
  return typeof path === 'string' ? path : null;
}

/** Sélecteur d'enregistrement d'export → chemin, ou null si annulé. */
async function pickExportPath(defaultName, format) {
  if (!isTauri) return null;
  const path = await tauri.dialog.save({
    defaultPath: defaultName,
    filters: [format === 'json' ? { name: 'JSON', extensions: ['json'] } : { name: 'CSV', extensions: ['csv'] }],
  });
  return typeof path === 'string' ? path : null;
}

export const api = {
  listConnections: () => invoke('list_connections'),
  // password / sshSecret : null = inchangé, '' = supprimer, sinon nouvelle valeur.
  saveConnection: (connection, password = null, sshSecret = null) => invoke('save_connection', { connection, password, sshSecret }),
  testConnection: (connection, password = null, sshSecret = null) => invoke('test_connection', { connection, password, sshSecret }),
  trustSshHost: (host, port, publicKey) => invoke('trust_ssh_host', { host, port, publicKey }),
  parseConnectionUrl: (url) => invoke('parse_connection_url', { url }),
  connectionUrl: (id, withPassword = false) => invoke('connection_url', { id, withPassword }),
  deleteConnection: (id) => invoke('delete_connection', { id }),
  getSettings: () => invoke('get_settings'),
  saveSettings: (settings) => invoke('save_settings', { settings }),
  listGroups: () => invoke('list_groups'),
  saveGroup: (group) => invoke('save_group', { group }),
  deleteGroup: (id) => invoke('delete_group', { id }),
  connect: (connectionId) => invoke('connect', { connectionId }),
  disconnect: (sessionId) => invoke('disconnect', { sessionId }),
  listDatabases: (sessionId) => invoke('list_databases', { sessionId }),
  listObjects: (sessionId, database) => invoke('list_objects', { sessionId, database }),
  getPage: (sessionId, query) => invoke('get_page', { sessionId, query }),
  countRows: (sessionId, table, filters = []) => invoke('count_rows', { sessionId, table, filters }),
  primaryKey: (sessionId, table) => invoke('primary_key', { sessionId, table }),
  applyChanges: (sessionId, table, changes) => invoke('apply_changes', { sessionId, table, changes }),
  splitSql: (engine, sql) => invoke('split_sql', { engine, sql }),
  runStatement: (sessionId, channel, sql) => invoke('run_statement', { sessionId, channel, sql }),
  cancelQuery: (sessionId, channelId) => invoke('cancel_query', { sessionId, channelId }),
  closeQueryChannel: (sessionId, channelId) => invoke('close_query_channel', { sessionId, channelId }),
  getStructure: (sessionId, table) => invoke('get_structure', { sessionId, table }),
  functionDdl: (sessionId, fn, detail) => invoke('function_ddl', { sessionId, function: fn, detail }),
  exportData: (sessionId, exportId, source, options, path) => invoke('export_data', { sessionId, exportId, source, options, path }),
  cancelExport: (sessionId, exportId) => invoke('cancel_export', { sessionId, exportId }),
  onExportProgress: (cb) => tauri.event.listen('export-progress', (e) => cb(e.payload)),
  pickExportPath,
  pickSqliteFile,
  pickSshKey,
};
