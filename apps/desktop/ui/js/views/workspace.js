// Espace de travail d'une session : sidebar, onglets, grille de l'onglet actif, barre d'état.
// Chaque onglet : barre d'outils (+ Ligne, Filtrer, inspecteur), barre de filtres, grille et inspecteur de ligne,
// brouillon d'édition (créé quand la clé primaire et les colonnes sont connues ; lecture seule jusque-là).
// ⌘S envoie le brouillon, ⌘Z (hors champ de saisie) le jette ; tri, filtres, fermeture et déconnexion le protègent.
// Onglets « Requête » (⌘T, « + ») : éditeur SQL et résultats, voir query-tab.js.

import { api, errorMessage } from '../api.js';
import { h, fill, toast, button } from '../ui.js';
import { loadIcons } from '../icons.js';
import { createTabs } from '../tabs-model.js';
import { createGridModel } from '../grid-model.js';
import { getSettings } from './settings-sheet.js';
import { createSidebar } from './sidebar.js';
import { createTabBar } from './tabs.js';
import { createGrid } from './grid.js';
import { createFilterBar } from './filter-bar.js';
import { createInspector } from './inspector.js';
import { openMenu } from './menu.js';
import { createSelection } from '../selection-model.js';
import { extractSelection, selectionText, COPY_FORMATS } from '../selection-copy.js';
import { createDraft, normalizeInput, valueToText } from '../draft-model.js';
import { formatCell } from '../format.js';
import {
  displayRow, tableRect, rowsInRect, sameColumns, readOnlyReason, draftDisplay, editorText, needsTextarea,
  shortcut, isTextField, saveDraft, guardDraft, savedText, queryCloseNeedsConfirm, disconnectNeedsConfirm,
} from '../editing.js';
import { confirmDiscard, confirmCloseQuery, confirmDisconnect } from './confirm-sheet.js';
import { createQueryTab } from './query-tab.js';
import { createDdlTab } from './ddl-tab.js';
import { createStructureView } from './structure-view.js';
import { startExport } from './export-sheet.js';
import { tableExportSource } from '../export-model.js';
import { createStatusbar } from './statusbar.js';
import { pickDatabase, functionKey, functionLabel } from '../sidebar-model.js';
import { createErrorGate } from '../error-gate.js';

/** Monte l'espace de travail dans `root`. onDisconnect() est appelé après la déconnexion. Renvoie { destroy }. */
export async function mountWorkspace(root, { sessionId, connection, onDisconnect }) {
  await loadIcons();
  // Après la déconnexion, les réponses encore en vol (« Session inconnue : … ») ne sont plus affichées.
  const errors = createErrorGate((err) => toast(errorMessage(err), 'red'));
  const showError = (err) => errors.report(err);
  const tabs = createTabs();
  const grids = new Map(); // key → entrée d'onglet (voir entryFor)
  const objects = new Map(); // key → objet de la sidebar
  let currentDatabase = null; // base dont la sidebar affiche les objets : celle des nouvelles requêtes
  let queryCount = 0;
  let closing = false; // déconnexion en cours : plus aucune entrée n'est créée

  const sidebar = createSidebar({ connection, onOpen: (o) => tabs.open({ key: o.key, title: functionLabel(o), kind: o.kind }), onDisconnect: disconnect, onSelectDatabase: (db) => loadObjects(db) });
  const tabBar = createTabBar({ onActivate: (key) => tabs.activate(key), onClose: (key) => closeTab(key), onNewQuery: () => openQuery() });
  const activeEntry = () => (tabs.active ? grids.get(tabs.active.key) : undefined);
  const statusbar = createStatusbar({
    connection,
    onSave: () => save(activeEntry()),
    onDiscard: () => discard(activeEntry()),
  });
  const stage = h('div', { class: 'ws-stage' });
  const empty = h('div', { class: 'empty ws-empty' },
    h('p', { class: 'empty-title' }, 'Aucune table ouverte'),
    h('p', { class: 'empty-sub' }, 'Choisis une table dans la barre latérale, ou ouvre une requête (⌘T).'));

  fill(root, h('div', { class: 'workspace' },
    sidebar.el,
    h('section', { class: 'ws-main' }, tabBar.el, h('div', { class: 'ws-body' }, empty, stage), statusbar.el)));

  function openQuery() {
    if (closing) return;
    queryCount += 1;
    tabs.open({ key: `query:${queryCount}`, title: `Requête ${queryCount}`, kind: 'query' });
  }

  /** Entrée de l'onglet (créée au premier affichage) : requête ou grille de table / vue. */
  function entryFor(tab) {
    if (grids.has(tab.key)) return grids.get(tab.key);
    if (closing) return null;
    if (tab.kind === 'query') {
      // Base pas encore connue (listDatabases en cours) : celle de la connexion.
      const database = currentDatabase ?? connection.database ?? null;
      const entry = createQueryTab({
        sessionId, engine: connection.engine, channel: { id: tab.key, database }, onError: showError,
      });
      stage.append(entry.el);
      grids.set(tab.key, entry);
      return entry;
    }
    if (tab.kind === 'function') {
      const o = objects.get(tab.key);
      const entry = createDdlTab({
        sessionId, fn: { database: o.database, schema: o.schema, name: o.name }, detail: o.detail ?? null,
      });
      stage.append(entry.el);
      grids.set(tab.key, entry);
      return entry;
    }
    return gridFor(tab);
  }

  function gridFor(tab) {
    const o = objects.get(tab.key);
    const table = { database: o.database, schema: o.schema, name: o.name };
    const model = createGridModel({
      pageSize: getSettings().page_size,
      fetchPage: (offset, limit, sort, filters) => api.getPage(sessionId, { table, sort, filters, offset, limit }),
      fetchCount: (filters) => api.countRows(sessionId, table, filters),
      onError: showError,
    });
    const selection = createSelection();
    const entry = { table, kind: o.kind, model, selection, primaryKey: [], draft: null, saving: false };
    let primaryKeyKnown = o.kind !== 'table'; // vue : jamais éditable, pas d'appel

    const addButton = button('+ Ligne', { size: 'sm', onClick: () => addRow(entry) });
    const filterButton = button('Filtrer', { size: 'sm', attrs: { title: 'Filtrer (⌘F)' } });
    const inspectorButton = button('◫', { size: 'sm', attrs: { title: 'Inspecteur de ligne', 'aria-pressed': 'true' } });
    entry.filterBar = createFilterBar({
      columns: () => model.columns,
      onApply: async (filters) => {
        if (!(await guard(entry))) return;
        filterButton.textContent = filters.length ? `Filtrer (${filters.length})` : 'Filtrer';
        filterButton.classList.toggle('is-active', filters.length > 0);
        selection.clear();
        model.setFilters(filters);
      },
    });
    filterButton.addEventListener('click', () => entry.filterBar.toggle());
    entry.inspector = createInspector();
    entry.inspector.el.hidden = false; // ouvert par défaut
    inspectorButton.addEventListener('click', () => {
      entry.inspector.el.hidden = !entry.inspector.el.hidden;
      inspectorButton.setAttribute('aria-pressed', String(!entry.inspector.el.hidden));
      refreshInspector();
    });
    entry.grid = createGrid({
      model, selection, kind: o.kind, draft: () => entry.draft, saving: () => entry.saving,
      keyFailed: () => entry.keyFailed, onError: showError,
      onContextMenu: (e) => openCellMenu(entry, e),
      onDelete: () => deleteRows(entry),
      beforeSort: () => guard(entry),
    });

    function refreshInspector() {
      if (!entry.inspector.el.hidden) entry.inspector.show(inspectorData(entry));
    }

    function syncToolbar() {
      const readOnly = !entry.draft || entry.draft.readOnly || entry.saving;
      addButton.disabled = readOnly;
      addButton.title = readOnly
        ? readOnlyReason({ kind: entry.kind, draft: entry.draft, col: 0, saving: entry.saving, keyFailed: entry.keyFailed })
        : 'Ajouter une ligne';
    }
    entry.syncToolbar = syncToolbar;
    entry.refreshInspector = refreshInspector;
    syncToolbar();

    // Le brouillon a besoin des colonnes (première page) et de la clé primaire (appel séparé).
    // Il est indexé par colonne : si la structure change (rechargement), il est recréé s'il est vide ;
    // sinon il est gardé mais l'enregistrement est refusé (entry.staleColumns) jusqu'à ce qu'il soit jeté.
    function ensureDraft() {
      if (!primaryKeyKnown || !model.columns.length) return;
      if (entry.draft) {
        if (sameColumns(entry.draftColumns, model.columns)) { entry.staleColumns = false; return; }
        if (entry.draft.count > 0 || entry.saving) { entry.staleColumns = true; return; }
      }
      const draft = createDraft({ columns: model.columns, primaryKey: entry.primaryKey });
      entry.draft = draft;
      entry.draftColumns = model.columns;
      entry.staleColumns = false;
      let newCount = 0;
      draft.onChange(() => {
        if (entry.draft !== draft) return; // remplacé
        if (entry.staleColumns && !draft.count) { selection.clear(); ensureDraft(); return; } // jeté : recréé
        // Les indices d'affichage des lignes de la table bougent : l'ancienne sélection n'a plus de sens.
        const n = draft.newRows.length;
        if (n !== newCount) { newCount = n; selection.clear(); }
        entry.grid.refresh();
        if (!n) selectFirstRow(); // nouvelles lignes jetées : l'inspecteur retrouve la première ligne
        refreshInspector();
      });
      syncToolbar();
      entry.grid.refresh();
      refreshInspector();
      if (activeEntry() === entry) refreshStatus();
    }

    // Sans sélection (ouverture, tri, filtre, rechargement), la première ligne est sélectionnée
    // dès qu'elle est chargée, pour que l'inspecteur ait quelque chose à montrer.
    function selectFirstRow() {
      if (selection.rect || entry.draft?.newRows.length || !model.columns.length || !model.rowAt(0)) return;
      selection.select(0, 0);
    }

    const offModel = model.onChange(() => { ensureDraft(); selectFirstRow(); refreshInspector(); });
    const offSelection = selection.onChange(refreshInspector);

    // Segment « Données | Structure » ; la structure est chargée au premier affichage puis gardée.
    entry.structure = createStructureView({ load: () => api.getStructure(sessionId, table) });
    entry.mode = 'data';
    const modeButtons = [['data', 'Données'], ['structure', 'Structure']].map(([mode, label]) => h('button', {
      type: 'button', class: 'seg-btn', role: 'radio', 'aria-checked': String(mode === 'data'),
      title: `${label} (⌘${mode === 'data' ? 1 : 2})`, onClick: () => setMode(entry, mode),
    }, label));
    const exportButton = button('Exporter…', {
      size: 'sm', attrs: { title: 'Exporter la table avec le tri et les filtres appliqués' },
      onClick: () => startExport({
        sessionId, name: table.name, source: tableExportSource(table, model.sort, model.filters, model.columns),
      }),
    });
    const dataTools = [addButton, filterButton, exportButton]; // masqués en mode Structure
    const dataToolsRight = [inspectorButton];
    const filterWrap = h('div', null, entry.filterBar.el);
    const dataBody = h('div', { class: 'ws-tab-body' }, entry.grid.el, entry.inspector.el);
    entry.structure.el.hidden = true;
    entry.structure.actions.hidden = true;
    entry.setMode = (mode) => {
      entry.mode = mode;
      const data = mode === 'data';
      modeButtons.forEach((b, i) => b.setAttribute('aria-checked', String(i === (data ? 0 : 1))));
      for (const b of [...dataTools, ...dataToolsRight]) b.hidden = !data;
      filterWrap.hidden = !data;
      dataBody.hidden = !data;
      entry.structure.el.hidden = data;
      entry.structure.actions.hidden = data;
      if (data) entry.grid.show(); else entry.structure.ensureLoaded();
    };
    entry.el = h('div', { class: 'ws-tab' },
      h('div', { class: 'ws-toolbar' },
        h('div', { class: 'segmented', role: 'radiogroup', 'aria-label': 'Affichage' }, modeButtons),
        dataTools, entry.structure.actions, h('span', { class: 'ws-toolbar-spacer' }), dataToolsRight),
      filterWrap,
      dataBody,
      entry.structure.el);
    entry.show = () => { entry.el.hidden = false; if (entry.mode === 'data') entry.grid.show(); };
    entry.hide = () => { entry.el.hidden = true; entry.grid.hide(); };
    entry.destroy = () => {
      entry.destroyed = true; offModel(); offSelection(); entry.grid.destroy(); entry.structure.destroy(); entry.el.remove();
    };

    if (o.kind === 'table') {
      api.primaryKey(sessionId, table).then((pk) => {
        entry.primaryKey = pk;
        primaryKeyKnown = true;
        ensureDraft();
      }, (err) => {
        if (entry.destroyed) return;
        entry.keyFailed = true; // sinon « chargement de la clé primaire… » resterait affiché
        syncToolbar();
        entry.grid.refresh();
        refreshInspector();
        showError(err);
      });
    }
    stage.append(entry.el);
    grids.set(tab.key, entry);
    return entry;
  }

  /** Bascule Données / Structure ; la structure se charge au premier affichage. */
  function setMode(entry, mode) {
    if (entry.mode === mode) return;
    if (mode === 'structure') entry.grid.commitEditor(); // saisie en cours : validée (ou refusée) avant de masquer la grille
    entry.setMode(mode);
  }

  /** Sélection de l'onglet → texte au format demandé, ou null (rien à copier, sélection trop grande, erreur). */
  function copyText(entry, format) {
    const { model, selection, table } = entry;
    // Copie = valeurs en base : les nouvelles lignes du brouillon sont ignorées.
    const rect = tableRect(selection.rect, entry.draft?.newRows.length ?? 0);
    const sel = extractSelection(rect, model.columns, (i) => model.rowAt(i));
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

  function openCellMenu(entry, e) {
    const items = COPY_FORMATS.map(({ format, label }) => ({
      label,
      onSelect: () => {
        const text = copyText(entry, format);
        if (text != null) navigator.clipboard.writeText(text).catch((err) => toast(errorMessage(err), 'red'));
      },
    }));
    if (entry.draft && !entry.draft.readOnly) {
      const rows = selectedRows(entry).targets.filter((t) => t.kind === 'row');
      const restore = rows.length > 0 && rows.every((t) => entry.draft.isDeleted(t.values));
      items.push(
        { label: 'Mettre à NULL', onSelect: () => setNull(entry) },
        { label: 'Dupliquer la ligne', onSelect: () => duplicateRows(entry) },
        { label: restore ? 'Restaurer la ligne' : 'Supprimer la ligne', danger: !restore, onSelect: () => deleteRows(entry) });
    }
    openMenu(items, { x: e.clientX, y: e.clientY, label: 'Actions sur la sélection' });
  }

  // ---------- Édition ----------

  /** Cibles de la sélection → { targets, complete } ; bornées aux lignes atteintes (⌘A sur une très grosse table). */
  const selectedRows = (entry) => rowsInRect(
    entry.selection.rect, entry.draft?.newRows ?? [], (i) => entry.model.rowAt(i), entry.model.reachedCount);

  /** Sélection en partie hors des lignes chargées : l'action ne touche que celles-ci, on le dit. */
  function warnSkipped(complete) {
    if (!complete) toast('Sélection trop grande : seules les lignes chargées sont modifiées.', 'orange');
  }

  /** Brouillon modifiable, sinon toast avec la raison et null. */
  function writableDraft(entry) {
    const { draft } = entry;
    if (draft && !draft.readOnly && !entry.saving) return draft;
    toast(readOnlyReason({ kind: entry.kind, draft, col: 0, saving: entry.saving, keyFailed: entry.keyFailed }), 'orange');
    return null;
  }

  /** Jette le brouillon (⌘Z, « Annuler ») ; refusé pendant un enregistrement. */
  function discard(entry) {
    if (!entry?.draft?.count) return;
    if (entry.saving) { toast('Enregistrement…', 'orange'); return; }
    entry.draft.discard();
  }

  /** Garde du tri et des filtres : refusée pendant un enregistrement, sinon confirmation si brouillon non vide. */
  async function guard(entry) {
    if (entry.saving) { toast('Enregistrement…', 'orange'); return false; }
    return guardDraft(entry.draft, confirmDiscard);
  }

  /** Saisie (texte brut ou null) → brouillon, après normalizeInput. → { ok, error }. */
  function commitText(entry, target, col, raw, original) {
    if (entry.saving) { toast('Enregistrement…', 'orange'); return { ok: false, error: 'Enregistrement…' }; }
    const res = normalizeInput(entry.model.columns[col], original, raw);
    if (!res.ok) { toast(res.error, 'red'); return res; }
    if (target.kind === 'new') entry.draft.setNewCell(target.id, col, res.text);
    else entry.draft.setCell(target.values, col, res.text);
    return { ok: true };
  }

  function addRow(entry) {
    const draft = writableDraft(entry);
    if (!draft) return;
    draft.addRow();
    entry.grid.scrollToTop();
    entry.selection.select(0, 0);
    entry.grid.focus();
  }

  function duplicateRows(entry) {
    const draft = writableDraft(entry);
    if (!draft) return;
    const { targets, complete } = selectedRows(entry);
    if (!targets.length) return;
    warnSkipped(complete);
    // addRow() insère en tête : en partant de la fin, les copies gardent l'ordre de la sélection.
    for (const t of [...targets].reverse()) {
      if (t.kind === 'new') draft.addRow(new Map(t.texts));
      else draft.duplicate(t.values);
    }
    entry.grid.scrollToTop();
    entry.selection.select(0, 0);
  }

  /** Marque les lignes sélectionnées pour suppression (ou les restaure si toutes l'étaient) ; retire les nouvelles. */
  function deleteRows(entry) {
    const draft = writableDraft(entry);
    if (!draft) return;
    const { targets, complete } = selectedRows(entry);
    warnSkipped(complete);
    const rows = targets.filter((t) => t.kind === 'row').map((t) => t.values);
    const restore = rows.length > 0 && rows.every((r) => draft.isDeleted(r));
    for (const r of rows) if (restore || !draft.isDeleted(r)) draft.toggleDelete(r);
    for (const t of targets) if (t.kind === 'new') draft.removeNew(t.id);
  }

  function setNull(entry) {
    const draft = writableDraft(entry);
    const rect = entry.selection.rect;
    if (!draft || !rect) return;
    const last = Math.min(rect.right, entry.model.columns.length - 1);
    const { targets, complete } = selectedRows(entry);
    warnSkipped(complete);
    for (const t of targets) {
      if (t.kind === 'row' && draft.isDeleted(t.values)) continue;
      for (let j = rect.left; j <= last; j++) {
        const value = t.kind === 'row' ? t.values[j] : undefined;
        if (readOnlyReason({ kind: entry.kind, draft, col: j, value, saving: entry.saving })) continue;
        commitText(entry, t, j, null, value);
      }
    }
  }

  /** Données de l'inspecteur pour la ligne de l'ancre (brouillon compris), ou null. */
  function inspectorData(entry) {
    const { model, selection, draft, kind } = entry;
    const i = selection.anchorRow;
    if (i == null || !model.columns.length) return null;
    const columns = model.columns;
    const disp = displayRow(i, draft?.newRows ?? []);
    if (disp.kind === 'new') {
      const target = { kind: 'new', id: disp.id };
      return {
        key: `new:${disp.id}`,
        columns,
        fields: columns.map((c, j) => {
          const set = disp.texts.has(j);
          const text = set ? disp.texts.get(j) : null;
          const value = editorText(text, c, undefined);
          return {
            display: set ? draftDisplay(text, c, undefined) : { text: 'DEFAULT', cls: 'default' },
            editable: !readOnlyReason({ kind, draft, col: j, value: undefined, saving: entry.saving }),
            edited: false,
            value,
            placeholder: !set ? 'DEFAULT' : text === null ? 'NULL' : '',
            multi: needsTextarea(c, undefined, value),
          };
        }),
        onEdit: (j, raw) => commitText(entry, target, j, raw, undefined),
      };
    }
    const values = model.rowAt(disp.index);
    if (!values) return null;
    const target = { kind: 'row', values };
    const deleted = draft?.isDeleted(values) ?? false;
    return {
      key: `row:${disp.index}:${draft ? draft.keyOf(values) : ''}`,
      columns,
      fields: columns.map((c, j) => {
        const cell = draft ? draft.cell(values, j) : { edited: false, text: valueToText(values[j]) };
        const value = editorText(cell.text, c, values[j]);
        return {
          display: cell.edited ? draftDisplay(cell.text, c, values[j]) : formatCell(values[j]),
          editable: !deleted && !readOnlyReason({ kind, draft, col: j, value: values[j], saving: entry.saving }),
          edited: cell.edited,
          value,
          placeholder: cell.text === null ? 'NULL' : '',
          multi: needsTextarea(c, values[j], value),
        };
      }),
      onEdit: (j, raw) => commitText(entry, target, j, raw, values[j]),
    };
  }

  /** Verrouille / déverrouille le brouillon de l'onglet (édition refusée pendant l'enregistrement). */
  function setSaving(entry, value) {
    entry.saving = value;
    entry.syncToolbar();
    entry.refreshInspector();
  }

  /**
   * ⌘S / « Valider » : envoie le brouillon de l'onglet ; en cas d'échec, il est conservé.
   * Pendant l'envoi, toute édition est refusée : le discard() du succès ne peut pas jeter une saisie non envoyée.
   * Onglet fermé ou session déconnectée entre-temps : ni rechargement ni toast.
   */
  async function save(entry) {
    if (!entry?.draft || entry.saving) return;
    if (!entry.grid.commitEditor() || !entry.inspector.commit()) return; // saisie en cours refusée
    if (!entry.draft.count) return;
    if (entry.staleColumns) { toast('La structure de la table a changé : jetez les modifications.', 'red'); return; }
    setSaving(entry, true);
    let res;
    try {
      res = await saveDraft(entry.draft, {
        apply: (changes) => api.applyChanges(sessionId, entry.table, changes),
        reload: () => { if (!entry.destroyed) { entry.selection.clear(); entry.model.reload(); } },
      });
    } finally {
      entry.saving = false;
    }
    if (entry.destroyed) return;
    setSaving(entry, false);
    if (res.ok) toast(savedText(res.count), 'green');
    else showError(res.error);
  }

  // L'entrée fermée est détruite par sync() (une requête y est annulée et son canal fermé).
  async function closeTab(key) {
    const entry = grids.get(key);
    if (entry?.saving) { toast('Enregistrement…', 'orange'); return; } // la réponse doit revenir à l'onglet
    if (entry?.kind === 'query') {
      if (queryCloseNeedsConfirm(entry.text()) && !(await confirmCloseQuery())) return;
    } else if (!(await guardDraft(entry?.draft, confirmDiscard))) return;
    tabs.close(key);
  }

  function refreshStatus() {
    const current = activeEntry();
    statusbar.show(current?.model ?? null, current?.draft ?? null);
  }

  // ⌘C quand la grille de l'onglet actif a le focus (hors éditeur de cellule) : TSV.
  function onCopy(e) {
    const entry = tabs.active && grids.get(tabs.active.key);
    if (entry?.kind === 'query') { entry.copy(e); return; }
    if (!entry?.grid || !entry.grid.el.contains(document.activeElement) || isTextField(document.activeElement)) return;
    e.preventDefault(); // même sans texte : la copie native de la grille n'a pas de sens
    const text = copyText(entry, 'tsv');
    if (text != null) e.clipboardData.setData('text/plain', text);
  }
  document.addEventListener('copy', onCopy);

  function sync() {
    if (closing) return; // les entrées sont détruites par disconnect(), sans en recréer
    const active = tabs.active;
    for (const [key, entry] of grids) {
      if (!tabs.list.some((t) => t.key === key)) { entry.destroy(); grids.delete(key); }
    }
    for (const [key, entry] of grids) if (key !== active?.key) entry.hide();
    const current = active && entryFor(active);
    current?.show();
    empty.hidden = Boolean(active);
    statusbar.show(current?.model ?? null, current?.draft ?? null);
    tabBar.render(tabs);
    sidebar.setActive(active?.key ?? null);
  }
  tabs.onChange(sync);
  sync();

  function onKeydown(e) {
    const action = shortcut(e);
    if (!action) return;
    if (e.target?.closest?.('dialog')) return; // feuille ouverte (ex. « Jeter les modifications ? »)
    if (action === 'newQuery') { e.preventDefault(); openQuery(); return; }
    if (!tabs.active) return;
    const entry = grids.get(tabs.active.key);
    if (entry?.kind === 'query') {
      // ⌘Z : CodeMirror gère son propre historique ; ⌘S, ⌘F : sans effet.
      if (action === 'undo') return;
      e.preventDefault();
      if (action === 'close') closeTab(tabs.active.key);
      return;
    }
    if (action === 'showData' || action === 'showStructure') {
      e.preventDefault();
      if (entry?.setMode) setMode(entry, action === 'showData' ? 'data' : 'structure');
      return;
    }
    if (action === 'undo') {
      if (isTextField(e.target)) return; // le champ annule sa propre frappe
      e.preventDefault();
      discard(entry);
      return;
    }
    e.preventDefault();
    if (action === 'close') closeTab(tabs.active.key);
    else if (action === 'find') { if (entry?.mode !== 'structure') entry?.filterBar?.show(); }
    else if (action === 'save') save(entry);
  }
  document.addEventListener('keydown', onKeydown);

  async function disconnect() {
    if (closing) return;
    if ([...grids.values()].some((entry) => entry.saving)) { toast('Enregistrement…', 'orange'); return; }
    const pending = [...grids.values()].reduce((n, entry) => n + (entry.draft?.count ?? 0), 0);
    if (pending && !(await confirmDiscard(pending))) return;
    if (closing) return;
    if (disconnectNeedsConfirm([...grids.values()]) && !(await confirmDisconnect())) return;
    if (closing) return;
    closing = true;
    // Annule les requêtes en cours et attend la fermeture de leurs canaux avant celle de la session.
    await destroyEntries();
    try {
      await api.disconnect(sessionId);
    } catch (err) {
      showError(err); // la session est abandonnée côté interface dans tous les cas
    }
    destroy();
    onDisconnect();
  }

  function destroy() {
    closing = true;
    errors.close();
    document.removeEventListener('keydown', onKeydown);
    document.removeEventListener('copy', onCopy);
    destroyEntries();
    statusbar.destroy();
  }

  /** → promesse résolue quand chaque entrée a fini de se fermer (canaux de requête compris). */
  function destroyEntries() {
    const closed = [...grids.values()].map((entry) => entry.destroy());
    grids.clear();
    return Promise.allSettled(closed);
  }

  // Les onglets ouverts restent : leurs clés contiennent la base, et `objects` conserve leurs entrées.
  let loadSeq = 0;
  async function loadObjects(database) {
    const seq = ++loadSeq;
    try {
      const schemas = await api.listObjects(sessionId, database);
      if (seq !== loadSeq) return; // un choix plus récent a pris le relais
      currentDatabase = database;
      const list = schemas.flatMap(({ schema, objects: objs }) => objs
        .filter((o) => o.kind === 'table' || o.kind === 'view' || o.kind === 'function')
        .map((o) => ({
          ...o, database, schema,
          key: o.kind === 'function' ? functionKey(database, { ...o, schema }) : JSON.stringify([database, schema, o.name]),
        })));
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
