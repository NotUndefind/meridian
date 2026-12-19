// Onglet « Requête » : barre d'outils (Exécuter, Tout exécuter, Arrêter, base), éditeur SQL au-dessus,
// panneau de résultats au-dessous. Chaque onglet a son propre canal (connexion dédiée côté Rust).

import { api } from '../api.js';
import { h, toast, button } from '../ui.js';
import { createSqlEditor } from '../sql-editor.js';
import { runSource, statementsToRun, runStatements, progressText } from '../query-run.js';
import { startExport } from './export-sheet.js';
import { queryExportSource } from '../export-model.js';
import { createResultPanel } from './result-panel.js';

/** Renvoie l'entrée d'onglet { kind: 'query', draft: null, saving: false, el, running, text(),
 *  show(), hide(), destroy(), run(mode), cancel(), copy(e) }. destroy() annule une exécution en cours et ferme le canal ;
 *  sa promesse se résout quand la fermeture du canal a répondu. */
export function createQueryTab({ sessionId, engine, channel, onError }) {
  let handle = null; // exécution en cours : { promise, cancel }
  let destroyed = false;

  const editor = createSqlEditor({ engine, onRun: () => run('current'), onRunAll: () => run('all') });
  const panel = createResultPanel({
    onError,
    onExport: (sql, label) => startExport({
      sessionId, name: label, source: queryExportSource(channel.database ?? null, sql),
    }),
  });
  const runButton = button('Exécuter ⌘↵', { size: 'sm', variant: 'primary', onClick: () => run('current'), attrs: { title: 'Exécuter l\'instruction courante ou la sélection (⌘↵)' } });
  const runAllButton = button('Tout exécuter ⇧⌘↵', { size: 'sm', onClick: () => run('all'), attrs: { title: 'Exécuter toutes les instructions (⇧⌘↵)' } });
  const stopButton = button('Arrêter', { size: 'sm', variant: 'danger', onClick: () => cancel(), attrs: { hidden: true } });
  const progress = h('span', { class: 'query-progress', role: 'status' });
  const database = h('span', { class: 'query-database', title: 'Base de la requête' }, channel.database ?? '');

  const el = h('div', { class: 'ws-tab query-tab' },
    h('div', { class: 'ws-toolbar' }, runButton, runAllButton, stopButton, progress, h('span', { class: 'ws-toolbar-spacer' }), database),
    h('div', { class: 'query-split' },
      h('div', { class: 'query-editor' }, editor.el),
      panel.el));

  function setRunning(value) {
    stopButton.hidden = !value;
    runButton.disabled = value;
    runAllButton.disabled = value;
    if (!value) progress.textContent = '';
  }

  async function run(mode) {
    if (handle) { toast('Requête en cours…', 'orange'); return; }
    const selection = editor.selection(); // avant l'attente : le curseur peut bouger pendant le découpage
    const { sql } = runSource(editor.text(), selection, mode);
    let spans;
    try {
      spans = await api.splitSql(engine, sql);
    } catch (err) {
      if (!destroyed) onError(err);
      return;
    }
    if (destroyed) return;
    if (handle) { toast('Requête en cours…', 'orange'); return; } // une autre exécution a démarré entre-temps
    const statements = statementsToRun(spans, selection, mode);
    if (!statements.length) { toast('Rien à exécuter', 'orange'); return; }

    progress.textContent = progressText(0, statements.length);
    setRunning(true);
    panel.clear(); // l'ancien résultat ne doit pas passer pour celui de cette exécution
    const current = runStatements(statements, {
      runStatement: (sql) => api.runStatement(sessionId, channel, sql),
      cancelQuery: () => api.cancelQuery(sessionId, channel.id),
      onProgress: (entry, total) => { if (!destroyed) progress.textContent = progressText(entry.index, total); },
    });
    handle = current;
    const { entries, cancelled } = await current.promise;
    handle = null;
    if (destroyed) return;
    setRunning(false);
    panel.show(entries, { cancelled });
  }

  function cancel() {
    handle?.cancel();
  }

  const entry = {
    kind: 'query',
    draft: null,
    saving: false,
    el,
    get running() { return handle !== null; },
    text: () => editor.text(),
    show() { el.hidden = false; editor.focus(); },
    hide() { el.hidden = true; },
    run,
    cancel,
    copy: (e) => panel.copy(e),
    destroy() {
      if (destroyed) return Promise.resolve();
      destroyed = true;
      cancel();
      // Canal jamais ouvert ou session fermée : rien à faire.
      const closed = api.closeQueryChannel(sessionId, channel.id).catch(() => {});
      editor.destroy();
      panel.destroy();
      el.remove();
      return closed;
    },
  };
  return entry;
}
