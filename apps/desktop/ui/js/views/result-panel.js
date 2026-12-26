// Panneau de résultats d'un onglet de requête : sous-onglets « Résultat n » (grille en lecture seule) et « Messages ».
// Une seule grille vit à la fois : elle est détruite au changement de sous-onglet ou de résultats.

import { h, fill, toast, button } from '../ui.js';
import { errorMessage } from '../api.js';
import { createResultModel } from '../result-model.js';
import { resultTabs, panelMessages } from '../query-run.js';
import { createSelection } from '../selection-model.js';
import { extractSelection, selectionText, COPY_FORMATS } from '../selection-copy.js';
import { isTextField } from '../editing.js';
import { createGrid } from './grid.js';
import { openMenu } from './menu.js';

// Pas d'INSERT : un résultat n'a pas de table cible.
const RESULT_COPY_FORMATS = COPY_FORMATS.filter(({ format }) => format !== 'insert');
const MESSAGES = 'messages';

/** Renvoie { el, show(entries, { cancelled }), clear(), copy(e) } ; copy(e) gère ⌘C quand la grille active a le focus (TSV). */
export function createResultPanel({ onError, onExport }) {
  const bar = h('div', { class: 'result-tabs', role: 'tablist' });
  const body = h('div', { class: 'result-body' });
  const el = h('div', { class: 'result-panel' }, bar, body);

  let tabs = []; // [{ label, entry }]
  let messages = []; // [{ text, error }]
  let active = null; // index dans tabs, ou MESSAGES
  let grid = null; // { grid, model, selection } du sous-onglet affiché

  function dropGrid() {
    grid?.grid.destroy();
    grid = null;
  }

  function copyText(format) {
    if (!grid) return null;
    const { model, selection } = grid;
    const sel = extractSelection(selection.rect, model.columns, (i) => model.rowAt(i));
    if (!sel) return null;
    if (!sel.complete) {
      toast('Sélection trop grande : seules les lignes chargées peuvent être copiées.', 'orange');
      return null;
    }
    try {
      return selectionText(format, sel, {});
    } catch (err) {
      toast(errorMessage(err), 'red');
      return null;
    }
  }

  function openCellMenu(e) {
    openMenu(RESULT_COPY_FORMATS.map(({ format, label }) => ({
      label,
      onSelect: () => {
        const text = copyText(format);
        if (text != null) navigator.clipboard.writeText(text).catch((err) => toast(errorMessage(err), 'red'));
      },
    })), { x: e.clientX, y: e.clientY, label: 'Actions sur la sélection' });
  }

  function renderBar() {
    const tab = (label, key) => h('button', {
      type: 'button', class: `result-tab${active === key ? ' is-active' : ''}`, role: 'tab',
      'aria-selected': active === key ? 'true' : 'false',
      onClick: () => select(key),
    }, label);
    const exportable = typeof active === 'number' && onExport;
    fill(bar, tabs.map((t, i) => tab(t.label, i)), tab('Messages', MESSAGES),
      exportable && h('span', { class: 'ws-toolbar-spacer' }),
      exportable && button('Exporter…', {
        size: 'sm', attrs: { title: 'Exporter ce résultat (l\'instruction est relancée)' },
        onClick: () => onExport(tabs[active].entry.text, tabs[active].label),
      }));
  }

  function select(key) {
    if (key === active && (key === MESSAGES || grid)) return;
    active = key;
    dropGrid();
    renderBar();
    if (key === MESSAGES) {
      fill(body, h('ol', { class: 'result-messages' },
        messages.map((m) => h('li', { class: `result-message${m.error ? ' result-message--error' : ''}` }, m.text))));
      return;
    }
    const model = createResultModel(tabs[key].entry.result);
    const selection = createSelection();
    grid = {
      model, selection,
      grid: createGrid({ model, selection, kind: 'result', onError, onContextMenu: openCellMenu }),
    };
    fill(body, grid.grid.el);
    grid.grid.show();
  }

  return {
    el,
    /** Affiche le résultat d'une exécution : premier « Résultat » s'il y en a, sinon « Messages ». */
    show(entries, { cancelled = false } = {}) {
      tabs = resultTabs(entries);
      messages = panelMessages(entries, cancelled);
      active = null;
      dropGrid();
      select(tabs.length ? 0 : MESSAGES);
    },
    clear() {
      tabs = [];
      messages = [];
      active = null;
      dropGrid();
      fill(bar);
      fill(body);
    },
    copy(e) {
      if (!grid || !grid.grid.el.contains(document.activeElement) || isTextField(document.activeElement)) return;
      e.preventDefault(); // même sans texte : la copie native de la grille n'a pas de sens
      const text = copyText('tsv');
      if (text != null) e.clipboardData.setData('text/plain', text);
    },
    destroy() {
      dropGrid();
      el.remove();
    },
  };
}
