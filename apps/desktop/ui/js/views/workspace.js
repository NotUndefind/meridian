// Espace de travail d'une session : sidebar, onglets, grille de l'onglet actif, barre d'état.

import { api, errorMessage } from '../api.js';
import { h, fill, toast } from '../ui.js';
import { loadIcons } from '../icons.js';
import { createTabs } from '../tabs-model.js';
import { createGridModel } from '../grid-model.js';
import { createSidebar } from './sidebar.js';
import { createTabBar } from './tabs.js';
import { createGrid } from './grid.js';
import { createStatusbar } from './statusbar.js';
import { pickDatabase } from '../sidebar-model.js';
import { createErrorGate } from '../error-gate.js';

/** Monte l'espace de travail dans `root`. onDisconnect() est appelé après la déconnexion. Renvoie { destroy }. */
export async function mountWorkspace(root, { sessionId, connection, onDisconnect }) {
  await loadIcons();
  // Après la déconnexion, les réponses encore en vol (« Session inconnue : … ») ne sont plus affichées.
  const errors = createErrorGate((err) => toast(errorMessage(err), 'red'));
  const showError = (err) => errors.report(err);
  const tabs = createTabs();
  const grids = new Map(); // key → { model, grid }
  const objects = new Map(); // key → objet de la sidebar

  const sidebar = createSidebar({ connection, onOpen: (o) => tabs.open({ key: o.key, title: o.name, kind: o.kind }), onDisconnect: disconnect, onSelectDatabase: (db) => loadObjects(db) });
  const tabBar = createTabBar({ onActivate: (key) => tabs.activate(key), onClose: (key) => tabs.close(key) });
  const statusbar = createStatusbar({ connection });
  const stage = h('div', { class: 'ws-stage' });
  const empty = h('div', { class: 'empty ws-empty' },
    h('p', { class: 'empty-title' }, 'Aucune table ouverte'),
    h('p', { class: 'empty-sub' }, 'Choisis une table dans la barre latérale pour afficher ses lignes.'));

  fill(root, h('div', { class: 'workspace' },
    sidebar.el,
    h('section', { class: 'ws-main' }, tabBar.el, h('div', { class: 'ws-body' }, empty, stage), statusbar.el)));

  function gridFor(tab) {
    if (grids.has(tab.key)) return grids.get(tab.key);
    const o = objects.get(tab.key);
    const table = { database: o.database, schema: o.schema, name: o.name };
    const model = createGridModel({
      fetchPage: (offset, limit, sort) => api.getPage(sessionId, { table, sort, offset, limit }),
      fetchCount: () => api.countRows(sessionId, table),
      onError: showError,
    });
    const entry = { model, grid: createGrid({ model, onError: showError }) };
    stage.append(entry.grid.el);
    grids.set(tab.key, entry);
    return entry;
  }

  function sync() {
    const active = tabs.active;
    for (const [key, entry] of grids) {
      if (!tabs.list.some((t) => t.key === key)) { entry.grid.destroy(); grids.delete(key); }
    }
    for (const [key, entry] of grids) if (key !== active?.key) entry.grid.hide();
    const current = active && gridFor(active);
    current?.grid.show();
    empty.hidden = Boolean(active);
    statusbar.show(current?.model ?? null);
    tabBar.render(tabs);
    sidebar.setActive(active?.key ?? null);
  }
  tabs.onChange(sync);
  sync();

  function onKeydown(e) {
    if (e.metaKey && !e.shiftKey && !e.altKey && e.key.toLowerCase() === 'w' && tabs.active) {
      e.preventDefault();
      tabs.close(tabs.active.key);
    }
  }
  document.addEventListener('keydown', onKeydown);

  let closing = false;
  async function disconnect() {
    if (closing) return;
    closing = true;
    try {
      await api.disconnect(sessionId);
    } catch (err) {
      showError(err); // la session est abandonnée côté interface dans tous les cas
    }
    destroy();
    onDisconnect();
  }

  function destroy() {
    errors.close();
    document.removeEventListener('keydown', onKeydown);
    for (const { grid } of grids.values()) grid.destroy();
    grids.clear();
    statusbar.destroy();
  }

  // Les onglets ouverts restent : leurs clés contiennent la base, et `objects` conserve leurs entrées.
  let loadSeq = 0;
  async function loadObjects(database) {
    const seq = ++loadSeq;
    try {
      const schemas = await api.listObjects(sessionId, database);
      if (seq !== loadSeq) return; // un choix plus récent a pris le relais
      const list = schemas.flatMap(({ schema, objects: objs }) => objs
        .filter((o) => o.kind === 'table' || o.kind === 'view')
        .map((o) => ({ ...o, database, schema, key: JSON.stringify([database, schema, o.name]) })));
      for (const o of list) objects.set(o.key, o);
      sidebar.setObjects(list);
    } catch (err) {
      if (seq !== loadSeq) return;
      sidebar.setObjects([]);
      showError(err);
    }
  }

  try {
    const databases = await api.listDatabases(sessionId);
    const database = pickDatabase(databases, connection.database);
    if (database === null) {
      sidebar.setObjects([]);
    } else {
      sidebar.setDatabases(databases, database);
      await loadObjects(database);
    }
  } catch (err) {
    sidebar.setObjects([]);
    showError(err);
  }

  return { destroy };
}
