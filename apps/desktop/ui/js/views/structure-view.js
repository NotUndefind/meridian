// Vue Structure d'un onglet table / vue : colonnes, index, clés étrangères, contraintes, DDL.
// Chargée au premier affichage (ensureLoaded) puis gardée ; refresh() la recharge.

import { errorMessage } from '../api.js';
import { h, button } from '../ui.js';
import { columnRows, indexRows, foreignKeyRows, constraintRows } from '../structure-model.js';
import { ddlBlock, copyDdl } from './ddl-tab.js';

const section = (title, columns, rows) => rows.length ? h('section', { class: 'struct-section' },
  h('h3', { class: 'struct-title' }, title),
  h('table', { class: 'struct-table' },
    h('thead', null, h('tr', null, columns.map(([, label]) => h('th', null, label)))),
    h('tbody', null, rows.map((r) => h('tr', null, columns.map(([key]) => h('td', { title: r[key] }, r[key])))))))
  : null;

/**
 * load() → Promise<TableStructure>. Renvoie { el, actions, ensureLoaded(), refresh(), destroy() } ;
 * `actions` (« Actualiser », « Copier le DDL ») est à placer dans la barre d'outils.
 */
export function createStructureView({ load }) {
  let state = 'idle'; // idle | loading | ready | error
  let structure = null;
  let destroyed = false;
  let seq = 0;

  const refreshButton = button('Actualiser', { size: 'sm', onClick: () => refresh() });
  const copyButton = button('Copier le DDL', { size: 'sm', onClick: () => copyDdl(structure.ddl), attrs: { disabled: true } });
  const actions = h('span', { class: 'struct-actions' }, refreshButton, copyButton);
  const el = h('div', { class: 'struct-view' });

  function render(error) {
    refreshButton.disabled = state === 'loading';
    copyButton.disabled = state !== 'ready' || !structure?.ddl;
    if (state === 'loading' && !structure) { el.replaceChildren(h('p', { class: 'nav-hint' }, 'Chargement…')); return; }
    if (state === 'error') { el.replaceChildren(h('p', { class: 'ddl-error', role: 'alert' }, error)); return; }
    if (!structure) return;
    el.replaceChildren(
      section('Colonnes', [['name', 'Nom'], ['type', 'Type'], ['nullable', 'NULL'], ['default', 'Défaut'], ['flags', '']], columnRows(structure)),
      section('Index', [['name', 'Nom'], ['columns', 'Colonnes'], ['kind', 'Type'], ['predicate', 'Condition']], indexRows(structure)),
      section('Clés étrangères', [['name', 'Nom'], ['columns', 'Colonnes'], ['target', 'Cible'], ['actions', 'Actions']], foreignKeyRows(structure)),
      section('Contraintes', [['name', 'Nom'], ['kind', 'Type'], ['definition', 'Définition']], constraintRows(structure)),
      structure.ddl ? h('section', { class: 'struct-section' }, h('h3', { class: 'struct-title' }, 'DDL'), ddlBlock(structure.ddl)) : null);
  }

  async function refresh() {
    if (destroyed) return;
    const mine = ++seq;
    state = 'loading';
    render();
    try {
      const res = await load();
      if (destroyed || mine !== seq) return;
      structure = res;
      state = 'ready';
      render();
    } catch (err) {
      if (destroyed || mine !== seq) return;
      state = 'error';
      render(errorMessage(err));
    }
  }

  render();
  return {
    el, actions, refresh,
    ensureLoaded() { if (state === 'idle') refresh(); },
    destroy() { destroyed = true; el.remove(); },
  };
}
