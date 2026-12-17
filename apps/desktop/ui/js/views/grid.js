// Grille virtualisée : hauteur de ligne fixe, seules les lignes visibles (+ marge) sont dans le DOM.
// Les pages sont demandées au modèle au défilement (une fois par frame) ; le tri se fait côté serveur.

import { h, fill } from '../ui.js';
import { formatCell } from '../format.js';

const ROW_H = 26;      // doit correspondre à --row-h dans app.css
const OVERSCAN = 12;   // lignes rendues au-dessus et au-dessous de la zone visible
const COL_W = 180;

/** Renvoie { el, show(), hide(), destroy() }. onError(err) affiche les erreurs de chargement. */
export function createGrid({ model, onError }) {
  const header = h('div', { class: 'grid-header', role: 'row' });
  const body = h('div', { class: 'grid-body', role: 'rowgroup' });
  const message = h('p', { class: 'grid-message' }, 'Chargement…');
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
        onClick: () => { scroller.scrollTop = 0; model.toggleSort(c.name); },
      },
      h('span', { class: 'grid-th-name' }, c.name),
      dir && h('span', { class: 'grid-th-sort', 'aria-hidden': 'true' }, dir === 'ascending' ? '▲' : '▼'));
    }));
  }

  function row(i) {
    const values = model.rowAt(i);
    const style = `transform: translateY(${i * ROW_H}px)`;
    if (!values) return h('div', { class: 'grid-row is-loading', role: 'row', style });
    return h('div', { class: 'grid-row', role: 'row', style }, values.map((v) => {
      const { text, cls } = formatCell(v);
      return h('span', { class: cls ? `grid-td grid-td--${cls}` : 'grid-td', role: 'gridcell' }, text);
    }));
  }

  function render() {
    if (el.hidden) return;
    renderHeader();
    const count = model.total ?? model.rowCount;
    body.style.height = `${count * ROW_H}px`;
    message.hidden = !(model.columns.length === 0 || count === 0);
    if (model.columns.length && count === 0) message.textContent = 'Aucune ligne.';

    const top = scroller.scrollTop;
    const height = scroller.clientHeight;
    const first = Math.max(0, Math.floor(top / ROW_H) - OVERSCAN);
    const last = Math.min(count, Math.ceil((top + height) / ROW_H) + OVERSCAN) - 1;
    const rows = [];
    for (let i = first; i <= last; i++) rows.push(row(i));
    fill(body, rows);

    // Avant le premier chargement, count = 0 : on demande quand même la première page.
    model.ensureRange(first, Math.max(last, first + Math.ceil(height / ROW_H))).then(
      () => { errorShown = false; },
      (err) => { if (!errorShown) { errorShown = true; onError(err); } });
  }

  const unsubscribe = model.onChange(schedule);
  scroller.addEventListener('scroll', schedule, { passive: true });
  const resize = new ResizeObserver(schedule);
  resize.observe(scroller);

  return {
    el,
    show() { el.hidden = false; schedule(); },
    hide() { el.hidden = true; },
    destroy() {
      unsubscribe();
      resize.disconnect();
      cancelAnimationFrame(frame);
      el.remove();
    },
  };
}
