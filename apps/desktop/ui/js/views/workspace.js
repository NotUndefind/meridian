// Espace de travail d'une session : sidebar, onglets, grille de l'onglet actif, barre d'état.
// Chaque onglet : barre d'outils (Filtrer, inspecteur), barre de filtres, grille et inspecteur de ligne.

import { api, errorMessage } from '../api.js';
import { h, fill, toast, button } from '../ui.js';
import { loadIcons } from '../icons.js';
import { createTabs } from '../tabs-model.js';
import { createGridModel } from '../grid-model.js';
import { createSidebar } from './sidebar.js';
import { createTabBar } from './tabs.js';
import { createGrid } from './grid.js';
import { createFilterBar } from './filter-bar.js';
import { createInspector } from './inspector.js';
import { openMenu } from './menu.js';
import { createSelection } from '../selection-model.js';
import { extractSelection, selectionText, COPY_FORMATS } from '../selection-copy.js';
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
  const grids = new Map(); // key → entrée d'onglet (voir gridFor)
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
      fetchPage: (offset, limit, sort, filters) => api.getPage(sessionId, { table, sort, filters, offset, limit }),
      fetchCount: (filters) => api.countRows(sessionId, table, filters),
      onError: showError,
    });
    const selection = createSelection();
    const entry = { table, model, selection, primaryKey: [] };

    const filterButton = button('Filtrer', { size: 'sm', attrs: { title: 'Filtrer (⌘F)' } });
    const inspectorButton = button('◫', { size: 'sm', attrs: { title: 'Inspecteur de ligne', 'aria-pressed': 'false' } });
    entry.filterBar = createFilterBar({
      columns: () => model.columns,
      onApply: (filters) => {
        filterButton.textContent = filters.length ? `Filtrer (${filters.length})` : 'Filtrer';
        filterButton.classList.toggle('is-active', filters.length > 0);
        selection.clear();
        model.setFilters(filters);
      },
    });
    filterButton.addEventListener('click', () => entry.filterBar.toggle());
    entry.inspector = createInspector();
    inspectorButton.addEventListener('click', () => {
      entry.inspector.el.hidden = !entry.inspector.el.hidden;
      inspectorButton.setAttribute('aria-pressed', String(!entry.inspector.el.hidden));
      refreshInspector();
    });
    entry.grid = createGrid({ model, selection, onError: showError, onContextMenu: (e) => openCopyMenu(entry, e) });

    function refreshInspector() {
      if (entry.inspector.el.hidden) return;
      const row = selection.anchorRow;
      const values = row == null ? undefined : model.rowAt(row);
      entry.inspector.show(values ? { columns: model.columns, values, canEdit: () => false } : null);
    }
    const offModel = model.onChange(refreshInspector);
    const offSelection = selection.onChange(refreshInspector);

    entry.el = h('div', { class: 'ws-tab' },
      h('div', { class: 'ws-toolbar' }, filterButton, h('span', { class: 'ws-toolbar-spacer' }), inspectorButton),
      entry.filterBar.el,
      h('div', { class: 'ws-tab-body' }, entry.grid.el, entry.inspector.el));
    entry.show = () => { entry.el.hidden = false; entry.grid.show(); };
    entry.hide = () => { entry.el.hidden = true; entry.grid.hide(); };
    entry.destroy = () => { offModel(); offSelection(); entry.grid.destroy(); entry.el.remove(); };

    if (o.kind === 'table') {
      api.primaryKey(sessionId, table).then((pk) => { entry.primaryKey = pk; }, showError);
    }
    stage.append(entry.el);
    grids.set(tab.key, entry);
    return entry;
  }

  /** Sélection de l'onglet → texte au format demandé, ou null (rien à copier, sélection trop grande, erreur). */
  function copyText(entry, format) {
    const { model, selection, table } = entry;
    const sel = extractSelection(selection.rect, model.columns, (i) => model.rowAt(i));
    if (!sel) return null;
    if (!sel.complete) {
      toast('Sélection trop grande : seules les lignes chargées peuvent être copiées.', 'orange');
      return null;
    }
    try {
      return selectionText(format, sel, { engine: connection.engine, table });
    } catch (err) {
      toast(errorMessage(err), 'red');
      return null;
    }
  }

  function openCopyMenu(entry, e) {
    openMenu(COPY_FORMATS.map(({ format, label }) => ({
      label,
      onSelect: () => {
        const text = copyText(entry, format);
        if (text != null) navigator.clipboard.writeText(text).catch((err) => toast(errorMessage(err), 'red'));
      },
    })), { x: e.clientX, y: e.clientY, label: 'Copier la sélection' });
  }

  // ⌘C quand la grille de l'onglet actif a le focus : TSV.
  function onCopy(e) {
    const entry = tabs.active && grids.get(tabs.active.key);
    if (!entry || !entry.grid.el.contains(document.activeElement)) return;
    e.preventDefault(); // même sans texte : la copie native de la grille n'a pas de sens
    const text = copyText(entry, 'tsv');
    if (text != null) e.clipboardData.setData('text/plain', text);
  }
  document.addEventListener('copy', onCopy);

  function sync() {
    const active = tabs.active;
    for (const [key, entry] of grids) {
      if (!tabs.list.some((t) => t.key === key)) { entry.destroy(); grids.delete(key); }
    }
    for (const [key, entry] of grids) if (key !== active?.key) entry.hide();
    const current = active && gridFor(active);
    current?.show();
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
    if (e.metaKey && !e.shiftKey && !e.altKey && e.key.toLowerCase() === 'f' && tabs.active) {
      e.preventDefault();
      grids.get(tabs.active.key)?.filterBar.show();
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
    document.removeEventListener('copy', onCopy);
    for (const entry of grids.values()) entry.destroy();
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
