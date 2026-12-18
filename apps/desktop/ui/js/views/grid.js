// Grille virtualisée : hauteur de ligne fixe, seules les lignes visibles (+ marge) sont dans le DOM.
// Les pages sont demandées au modèle au défilement (une fois par frame) ; le tri se fait côté serveur.
// Sélection rectangulaire : clic, ⇧-clic, ⌘A (grille focalisée) ; les cellules sélectionnées ont la classe is-selected.
// Édition : double-clic ou Entrée → champ en place (hors des lignes, qui sont recréées à chaque rendu).
// Indices d'affichage : nouvelles lignes du brouillon en tête, puis les lignes de la table (voir editing.js).

import { h, fill, button, toast } from '../ui.js';
import { errorMessage } from '../api.js';
import { formatCell } from '../format.js';
import { scrollMetrics, rowAtScroll } from '../grid-model.js';
import { normalizeInput } from '../draft-model.js';
import { displayRow, readOnlyReason, draftDisplay, editorText, editorChanged, needsTextarea, gridKey, mouseAction } from '../editing.js';

const ROW_H = 26;      // doit correspondre à --row-h dans app.css
const OVERSCAN = 12;   // lignes rendues au-dessus et au-dessous de la zone visible
const COL_W = 180;
const HEADER_H = 28;  // hauteur de .grid-header (en-tête collant au-dessus des lignes)
const TIP_MS = 2500;

/**
 * Renvoie { el, show(), hide(), destroy(), refresh(), scrollToTop(), focus(), commitEditor() }.
 * - draft() → brouillon courant ou null (lecture seule tant qu'il n'existe pas) ; kind : 'table' | 'view' | 'result' ;
 * - saving() → true pendant un enregistrement (brouillon verrouillé) ; keyFailed() → la clé primaire n'a pas pu être lue ;
 * - onError(err) affiche les erreurs de chargement ;
 * - onContextMenu(e, { row, col }) au clic droit sur une cellule (sélectionnée au préalable) ;
 * - onDelete() sur ⌫ / Suppr (grille focalisée) ; beforeSort() → Promise<boolean> (garde du brouillon).
 */
export function createGrid({
  model, selection, draft = () => null, saving = () => false, keyFailed = () => false, kind = 'table', onError,
  onContextMenu = () => {}, onDelete = () => {}, beforeSort = async () => true,
}) {
  const header = h('div', { class: 'grid-header', role: 'row' });
  const body = h('div', { class: 'grid-body', role: 'rowgroup' });
  const message = h('div', { class: 'grid-message', role: 'status' }, 'Chargement…');
  const tip = h('div', { class: 'grid-tip', role: 'tooltip', hidden: true });
  const scroller = h('div', { class: 'grid-scroll', role: 'grid', tabIndex: 0 }, header, body, message, tip);
  const el = h('div', { class: 'grid' }, scroller);

  let frame = 0;
  let headerKey = '';
  let errorShown = false;
  let tipTimer = 0;
  let lastOffset = 0;
  // { target: { kind: 'new', id } | { kind: 'row', values, index }, col, column, original, initial, input }
  let editing = null;

  const schedule = () => { if (!frame) frame = requestAnimationFrame(() => { frame = 0; render(); }); };
  const newRows = () => draft()?.newRows ?? [];

  // Clé de tri d'une colonne : son nom (tables), ou ce que fournit le modèle (indice pour un résultat SQL).
  const sortKey = (column, index) => (model.sortKey ? model.sortKey(column, index) : column.name);

  async function sortBy(key) {
    if (!(await beforeSort())) return;
    // Les lignes changent de place : l'ancienne sélection n'a plus de sens.
    scroller.scrollTop = 0;
    selection.clear();
    model.toggleSort(key);
  }

  function renderHeader() {
    const sort = model.sort[0];
    const key = JSON.stringify([model.columns, sort]);
    if (key === headerKey) return;
    headerKey = key;
    scroller.style.setProperty('--grid-w', `${model.columns.length * COL_W}px`);
    scroller.style.setProperty('--col-w', `${COL_W}px`);
    fill(header, model.columns.map((c, j) => {
      const key = sortKey(c, j);
      const dir = sort?.column === key ? (sort.descending ? 'descending' : 'ascending') : null;
      return h('button', {
        type: 'button', class: 'grid-th', role: 'columnheader', 'aria-sort': dir || 'none',
        title: c.type_name ? `${c.name} — ${c.type_name}` : c.name,
        onClick: () => sortBy(key),
      },
      h('span', { class: 'grid-th-name' }, c.name),
      dir && h('span', { class: 'grid-th-sort', 'aria-hidden': 'true' }, dir === 'ascending' ? '▲' : '▼'));
    }));
  }

  function td(i, j, { text, cls }, edited) {
    const selected = selection.has(i, j);
    return h('span', {
      class: `grid-td${cls ? ` grid-td--${cls}` : ''}${edited ? ' grid-td--edited' : ''}${selected ? ' is-selected' : ''}`,
      role: 'gridcell', 'aria-selected': selected ? 'true' : null, dataset: { col: j },
    }, text);
  }

  // offset : décalage (px) entre la position réelle d'une ligne et sa position dans l'espace de défilement.
  function row(i, offset, news, d) {
    const style = `transform: translateY(${i * ROW_H - offset}px)`;
    const disp = displayRow(i, news);
    if (disp.kind === 'new') {
      return h('div', { class: 'grid-row grid-row--new', role: 'row', style, dataset: { row: i } },
        model.columns.map((c, j) => td(i, j, disp.texts.has(j)
          ? draftDisplay(disp.texts.get(j), c, undefined)
          : { text: 'DEFAULT', cls: 'default' }, false)));
    }
    const values = model.rowAt(disp.index);
    if (!values) return h('div', { class: 'grid-row is-loading', role: 'row', style });
    const deleted = d?.isDeleted(values);
    return h('div', { class: `grid-row${deleted ? ' grid-row--deleted' : ''}`, role: 'row', style, dataset: { row: i } },
      values.map((v, j) => {
        const c = d?.cell(values, j);
        return c?.edited ? td(i, j, draftDisplay(c.text, model.columns[j], v), true) : td(i, j, formatCell(v), false);
      }));
  }

  // Nombre de lignes de la table défilables. Un total estimé peut être trop bas : les lignes atteintes au-delà restent défilables.
  function rowTotal() {
    if (model.total == null) return model.rowCount;
    return model.totalEstimated ? Math.max(model.total, model.rowCount) : model.total;
  }

  /** Cellule sous l'événement → { row, col } (indices d'affichage) ou null (ligne en chargement, hors cellule). */
  function cellAt(e) {
    const cell = e.target.closest?.('.grid-td');
    const tr = cell?.parentElement;
    if (!cell || !tr?.dataset.row) return null;
    return { row: Number(tr.dataset.row), col: Number(cell.dataset.col) };
  }

  // ---------- Édition en place ----------

  /** Cellule d'affichage (i, j) → { target, column, original, text } | { reason } | null (ligne non chargée). */
  function cellTarget(i, j) {
    const d = draft();
    const disp = displayRow(i, d?.newRows ?? []);
    const column = model.columns[j];
    if (disp.kind === 'new') {
      const reason = readOnlyReason({ kind, draft: d, col: j, value: undefined, saving: saving(), keyFailed: keyFailed() });
      if (reason) return { reason };
      return { target: { kind: 'new', id: disp.id }, column, original: undefined, text: disp.texts.has(j) ? disp.texts.get(j) : null };
    }
    const values = model.rowAt(disp.index);
    if (!values) return null;
    const reason = readOnlyReason({ kind, draft: d, col: j, value: values[j], saving: saving(), keyFailed: keyFailed() });
    if (reason) return { reason };
    if (d.isDeleted(values)) return { reason: 'Ligne marquée pour suppression' };
    return { target: { kind: 'row', values, index: disp.index }, column, original: values[j], text: d.cell(values, j).text };
  }

  function showTip(i, j, text) {
    tip.textContent = text;
    tip.hidden = false;
    tip.style.top = `${HEADER_H + (i + 1) * ROW_H - lastOffset + 2}px`;
    tip.style.left = `${j * COL_W + 6}px`;
    clearTimeout(tipTimer);
    tipTimer = setTimeout(() => { tip.hidden = true; }, TIP_MS);
  }

  function openEditor(i, j) {
    tip.hidden = true;
    const t = cellTarget(i, j);
    if (!t) return;
    if (t.reason) { showTip(i, j, t.reason); return; }
    closeEditor();
    const initial = editorText(t.text, t.column, t.original);
    const multi = needsTextarea(t.column, t.original, initial);
    const input = h(multi ? 'textarea' : 'input', {
      class: `grid-editor${multi ? ' grid-editor--multi' : ''}`, spellcheck: false, 'aria-label': t.column.name,
      placeholder: t.text === null ? (t.target.kind === 'new' ? 'DEFAULT' : 'NULL') : null,
    });
    input.value = initial;
    editing = { ...t, col: j, initial, input, dirty: false, draft: draft() };
    input.addEventListener('input', () => { if (editing?.input === input) editing.dirty = true; });
    input.addEventListener('keydown', onEditorKey);
    input.addEventListener('blur', onEditorBlur);
    scroller.append(input);
    positionEditor(newRows());
    input.focus();
    input.select();
  }

  function closeEditor({ focusGrid = false } = {}) {
    if (!editing) return;
    const { input } = editing;
    editing = null; // avant remove() : un blur éventuel ne doit plus valider
    input.remove();
    if (focusGrid) scroller.focus({ preventScroll: true });
  }

  /** Valide l'éditeur ouvert. → true si rien n'est ouvert ou si la saisie est enregistrée dans le brouillon. */
  function commitEditor({ focusGrid = false, keepOnError = true } = {}) {
    if (!editing) return true;
    if (saving()) { closeEditor({ focusGrid }); return false; } // brouillon verrouillé : saisie abandonnée
    const { input, initial, target, col, column, original, text, dirty } = editing;
    // inchangé : même texte, ou NULL / DEFAULT laissé vide sans frappe (vidé après frappe → '')
    if (!editorChanged(text, initial, input.value, dirty)) { closeEditor({ focusGrid }); return true; }
    const res = normalizeInput(column, original, input.value);
    if (!res.ok) {
      toast(res.error, 'red');
      if (keepOnError) input.focus();
      else closeEditor();
      return false;
    }
    const d = draft();
    closeEditor({ focusGrid });
    if (target.kind === 'new') d.setNewCell(target.id, col, res.text);
    else d.setCell(target.values, col, res.text);
    return true;
  }

  function onEditorKey(e) {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      closeEditor({ focusGrid: true });
    } else if (e.key === 'Enter' && !e.metaKey && !e.altKey && !e.ctrlKey && !(e.shiftKey && editing.input.tagName === 'TEXTAREA')) {
      e.preventDefault();
      commitEditor({ focusGrid: true });
    }
  }

  // Perte du focus : on valide ; une saisie invalide est abandonnée (le toast l'a signalée).
  function onEditorBlur() {
    if (editing) commitEditor({ keepOnError: false });
  }

  /**
   * Éditeur fermé parce que sa ligne a disparu (données rechargées, nouvelle ligne retirée) : la saisie modifiée
   * est écrite dans le brouillon si c'est encore possible, sinon un toast le dit (jamais de perte silencieuse).
   */
  function saveLost({ input, target, col, column, original, draft: d }) {
    const res = normalizeInput(column, original, input.value);
    const gone = target.kind === 'new' && !d.newRows.some((r) => r.id === target.id);
    if (d !== draft() || saving() || gone) { toast('Saisie abandonnée : la ligne a été rechargée ou retirée.', 'orange'); return; }
    if (!res.ok) { toast(`Saisie abandonnée : ${res.error}`, 'red'); return; }
    if (target.kind === 'new') d.setNewCell(target.id, col, res.text);
    else d.setCell(target.values, col, res.text); // le brouillon repère la ligne par sa clé primaire
  }

  /** Recale l'éditeur sur sa cellule ; le ferme si sa ligne a disparu (nouvelle ligne retirée, données rechargées). */
  function positionEditor(news) {
    if (!editing) return;
    const { target, col, input } = editing;
    let index;
    if (target.kind === 'new') {
      index = news.findIndex((r) => r.id === target.id);
    } else {
      const current = model.rowAt(target.index);
      index = current && current !== target.values ? -1 : target.index + news.length;
    }
    if (index < 0) {
      const lost = editing;
      closeEditor();
      // Hors du rendu en cours : écrire dans le brouillon relance un rendu.
      if (editorChanged(lost.text, lost.initial, lost.input.value, lost.dirty)) queueMicrotask(() => saveLost(lost));
      return;
    }
    input.style.top = `${HEADER_H + index * ROW_H - lastOffset}px`;
    input.style.left = `${col * COL_W}px`;
  }

  // ---------- Rendu ----------

  function render() {
    if (el.hidden) return;
    renderHeader();
    const d = draft();
    const news = d?.newRows ?? [];
    const tableCount = rowTotal();
    const count = tableCount + news.length;
    const top = scroller.scrollTop;
    const height = Math.max(0, scroller.clientHeight - HEADER_H);
    const metrics = scrollMetrics(count, ROW_H, height);
    body.style.height = `${metrics.height}px`;
    // Échec de la première page : message d'erreur + « Réessayer » au lieu de « Chargement… ».
    const firstPageFailed = Boolean(model.error) && !model.columns.length;
    message.hidden = !(model.columns.length === 0 || count === 0);
    message.classList.toggle('grid-message--error', firstPageFailed);
    if (firstPageFailed) {
      fill(message, h('p', null, errorMessage(model.error)), button('Réessayer', { onClick: () => model.retry() }));
    } else {
      const text = model.columns.length ? 'Aucune ligne.' : 'Chargement…';
      if (message.textContent !== text) message.textContent = text;
    }

    // Au-delà de MAX_SCROLL_PX, scrollTop est converti proportionnellement en position réelle.
    const realTop = metrics.realTop(top);
    const firstVisible = rowAtScroll(top, metrics);
    const first = Math.max(0, firstVisible - OVERSCAN);
    const last = Math.min(count, Math.ceil((realTop + height) / ROW_H) + OVERSCAN) - 1;
    const offset = realTop - top;
    lastOffset = offset;
    const rows = [];
    for (let i = first; i <= last; i++) rows.push(row(i, offset, news, d));
    fill(body, rows);
    positionEditor(news);

    // Après un échec, on ne redemande rien tout seul (sinon boucle) : « Réessayer » ou un défilement relance.
    if (model.error) return;
    // Indices de la table (les nouvelles lignes sont en tête). Avant le premier chargement, on demande la première page.
    const tFirst = Math.max(0, first - news.length);
    const tLast = Math.max(last - news.length, tFirst + Math.ceil(height / ROW_H));
    model.ensureRange(tFirst, tLast).then(
      () => { errorShown = false; },
      (err) => {
        // Première page : l'erreur est déjà affichée dans la grille.
        if (!errorShown && model.columns.length) { errorShown = true; onError(err); }
      });
  }

  function onScroll() {
    if (model.error && model.columns.length) model.retry(); // prévient les abonnés → schedule()
    else schedule();
  }

  function onMouseDown(e) {
    if (e.button !== 0) return;
    const cell = cellAt(e);
    if (!cell) return;
    e.preventDefault(); // pas de sélection de texte native au ⇧-clic
    tip.hidden = true;
    scroller.focus({ preventScroll: true }); // valide un éditeur ouvert (blur)
    // Le double-clic est détecté ici (e.detail) : le rendu déclenché par la sélection remplace les
    // cellules, donc l'événement dblclick natif n'atteint plus la bonne cible.
    const action = mouseAction(e);
    if (action === 'extend') selection.extend(cell.row, cell.col);
    else {
      selection.select(cell.row, cell.col);
      if (action === 'edit') openEditor(cell.row, cell.col); // après le focus : pas de blur parasite
    }
  }

  function onContext(e) {
    const cell = cellAt(e);
    if (!cell) return;
    e.preventDefault();
    scroller.focus({ preventScroll: true });
    if (!selection.has(cell.row, cell.col)) selection.select(cell.row, cell.col);
    onContextMenu(e, cell);
  }

  function onKeydown(e) {
    if (e.target !== scroller) return; // éditeur ouvert : ses touches lui appartiennent
    const action = gridKey(e);
    if (!action) return;
    e.preventDefault();
    if (action === 'selectAll') selection.selectAll(rowTotal() + newRows().length, model.columns.length);
    else if (action === 'delete') onDelete();
    else if (action === 'edit' && selection.rect) openEditor(selection.rect.top, selection.rect.left);
  }

  const unsubscribe = model.onChange(schedule);
  const unsubscribeSelection = selection.onChange(schedule);
  body.addEventListener('mousedown', onMouseDown);
  body.addEventListener('contextmenu', onContext);
  scroller.addEventListener('keydown', onKeydown);
  scroller.addEventListener('scroll', onScroll, { passive: true });
  const resize = new ResizeObserver(schedule);
  resize.observe(scroller);

  return {
    el,
    show() { el.hidden = false; schedule(); },
    hide() { commitEditor({ keepOnError: false }); tip.hidden = true; el.hidden = true; },
    refresh: schedule,
    scrollToTop() { scroller.scrollTop = 0; },
    focus() { scroller.focus({ preventScroll: true }); },
    commitEditor: () => commitEditor({ focusGrid: true }),
    destroy() {
      closeEditor();
      clearTimeout(tipTimer);
      unsubscribe();
      unsubscribeSelection();
      resize.disconnect();
      cancelAnimationFrame(frame);
      el.remove();
    },
  };
}
