// Grille virtualisée : hauteur de ligne fixe, seules les lignes visibles (+ marge) sont dans le DOM.
// Les pages sont demandées au modèle au défilement (une fois par frame) ; le tri se fait côté serveur.
// Sélection rectangulaire : clic, ⇧-clic, ⌘A (grille focalisée) ; les cellules sélectionnées ont la classe is-selected.

import { h, fill, button } from '../ui.js';
import { errorMessage } from '../api.js';
import { formatCell } from '../format.js';
import { scrollMetrics, rowAtScroll } from '../grid-model.js';

const ROW_H = 26;      // doit correspondre à --row-h dans app.css
const OVERSCAN = 12;   // lignes rendues au-dessus et au-dessous de la zone visible
const COL_W = 180;
const HEADER_H = 28;  // hauteur de .grid-header (en-tête collant au-dessus des lignes)

/**
 * Renvoie { el, show(), hide(), destroy() }. onError(err) affiche les erreurs de chargement ;
 * onContextMenu(e, { row, col }) est appelé au clic droit sur une cellule (sélectionnée au préalable).
 */
export function createGrid({ model, selection, onError, onContextMenu = () => {} }) {
  const header = h('div', { class: 'grid-header', role: 'row' });
  const body = h('div', { class: 'grid-body', role: 'rowgroup' });
  const message = h('div', { class: 'grid-message', role: 'status' }, 'Chargement…');
  const scroller = h('div', { class: 'grid-scroll', role: 'grid', tabIndex: 0 }, header, body, message);
  const el = h('div', { class: 'grid' }, scroller);

  let frame = 0;
  let headerKey = '';
  let errorShown = false;

  const schedule = () => { if (!frame) frame = requestAnimationFrame(() => { frame = 0; render(); }); };

  function renderHeader() {
    const sort = model.sort[0];
    const key = JSON.stringify([model.columns, sort]);
    if (key === headerKey) return;
    headerKey = key;
    scroller.style.setProperty('--grid-w', `${model.columns.length * COL_W}px`);
    scroller.style.setProperty('--col-w', `${COL_W}px`);
    fill(header, model.columns.map((c) => {
      const dir = sort?.column === c.name ? (sort.descending ? 'descending' : 'ascending') : null;
      return h('button', {
        type: 'button', class: 'grid-th', role: 'columnheader', 'aria-sort': dir || 'none',
        title: c.type_name ? `${c.name} — ${c.type_name}` : c.name,
        // Les lignes changent de place : l'ancienne sélection n'a plus de sens.
        onClick: () => { scroller.scrollTop = 0; selection.clear(); model.toggleSort(c.name); },
      },
      h('span', { class: 'grid-th-name' }, c.name),
      dir && h('span', { class: 'grid-th-sort', 'aria-hidden': 'true' }, dir === 'ascending' ? '▲' : '▼'));
    }));
  }

  // offset : décalage (px) entre la position réelle d'une ligne et sa position dans l'espace de défilement.
  function row(i, offset) {
    const values = model.rowAt(i);
    const style = `transform: translateY(${i * ROW_H - offset}px)`;
    if (!values) return h('div', { class: 'grid-row is-loading', role: 'row', style });
    return h('div', { class: 'grid-row', role: 'row', style, dataset: { row: i } }, values.map((v, j) => {
      const { text, cls } = formatCell(v);
      const selected = selection.has(i, j);
      return h('span', {
        class: `grid-td${cls ? ` grid-td--${cls}` : ''}${selected ? ' is-selected' : ''}`,
        role: 'gridcell', 'aria-selected': selected ? 'true' : null, dataset: { col: j },
      }, text);
    }));
  }

  // Nombre de lignes défilables. Un total estimé peut être trop bas : les lignes atteintes au-delà restent défilables.
  function rowTotal() {
    if (model.total == null) return model.rowCount;
    return model.totalEstimated ? Math.max(model.total, model.rowCount) : model.total;
  }

  /** Cellule sous l'événement → { row, col } ou null (ligne en chargement, hors cellule). */
  function cellAt(e) {
    const td = e.target.closest?.('.grid-td');
    const tr = td?.parentElement;
    if (!td || !tr?.dataset.row) return null;
    return { row: Number(tr.dataset.row), col: Number(td.dataset.col) };
  }

  function render() {
    if (el.hidden) return;
    renderHeader();
    const count = rowTotal();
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
    const rows = [];
    for (let i = first; i <= last; i++) rows.push(row(i, offset));
    fill(body, rows);

    // Après un échec, on ne redemande rien tout seul (sinon boucle) : « Réessayer » ou un défilement relance.
    if (model.error) return;
    // Avant le premier chargement, count = 0 : on demande quand même la première page.
    model.ensureRange(first, Math.max(last, first + Math.ceil(height / ROW_H))).then(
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
    scroller.focus({ preventScroll: true });
    if (e.shiftKey) selection.extend(cell.row, cell.col);
    else selection.select(cell.row, cell.col);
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
    if (e.metaKey && !e.shiftKey && !e.altKey && e.key.toLowerCase() === 'a') {
      e.preventDefault();
      selection.selectAll(rowTotal(), model.columns.length);
    }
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
    hide() { el.hidden = true; },
    destroy() {
      unsubscribe();
      unsubscribeSelection();
      resize.disconnect();
      cancelAnimationFrame(frame);
      el.remove();
    },
  };
}
