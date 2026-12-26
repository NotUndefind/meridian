// Feuille « Exporter » (CSV / JSON) et suivi de l'export par un toast persistant.
// Plusieurs exports peuvent tourner en même temps : un toast et un écouteur de progression chacun.

import { h, button, openSheet, toast, persistentToast } from '../ui.js';
import { api, errorMessage } from '../api.js';
import { defaultFileName, progressText, doneText, newExportId } from '../export-model.js';

const FORMATS = [['csv', 'CSV'], ['json', 'JSON']];

/** Feuille de choix → { format, bom } ou null. */
function askOptions({ rerun }) {
  return openSheet((close) => {
    let format = 'csv';
    const bomBox = h('input', { type: 'checkbox', id: 'export-bom' });
    const bomRow = h('label', { class: 'field-check', for: 'export-bom' }, bomBox, 'Ajouter un BOM (Excel)');
    const buttons = FORMATS.map(([value, label]) => {
      const b = h('button', { type: 'button', class: 'seg-btn', role: 'radio', 'aria-checked': String(value === format) }, label);
      b.dataset.value = value;
      b.addEventListener('click', () => {
        format = value;
        buttons.forEach((x) => x.setAttribute('aria-checked', String(x.dataset.value === format)));
        bomRow.hidden = format !== 'csv';
      });
      return b;
    });
    return h('div', { class: 'sheet-body' },
      h('h2', { class: 'sheet-title' }, 'Exporter'),
      h('div', { class: 'field' },
        h('span', { class: 'field-label', id: 'export-format-label' }, 'Format'),
        h('div', { class: 'segmented', role: 'radiogroup', 'aria-labelledby': 'export-format-label' }, buttons)),
      bomRow,
      rerun && h('p', { class: 'field-hint' }, 'L\'instruction est relancée sur une nouvelle connexion, en lecture seule.'),
      h('div', { class: 'sheet-actions' },
        button('Annuler', { onClick: () => close(null) }),
        button('Exporter…', {
          variant: 'primary', attrs: { autofocus: true },
          onClick: () => close({ format, bom: format === 'csv' && bomBox.checked }),
        })));
  }, { label: 'Exporter' });
}

const baseName = (path) => String(path).split(/[\\/]/).pop();

/** Lance l'export : options, chemin, puis suivi. source vient de tableExportSource / queryExportSource. */
export async function startExport({ sessionId, source, name }) {
  const options = await askOptions({ rerun: source.kind === 'query' });
  if (!options) return;
  let path;
  try {
    path = await api.pickExportPath(defaultFileName(name, options.format), options.format);
  } catch (err) {
    toast(errorMessage(err), 'red');
    return;
  }
  if (!path) return;

  const exportId = newExportId();
  const bar = persistentToast(progressText(0), {
    actionLabel: 'Arrêter',
    onAction: () => api.cancelExport(sessionId, exportId).catch((err) => toast(errorMessage(err), 'red')),
  });
  let unlisten = null;
  try {
    unlisten = await api.onExportProgress((p) => { if (p?.exportId === exportId) bar.update(progressText(p.rows)); });
    const rows = await api.exportData(sessionId, exportId, source, options, path);
    bar.finish(doneText(rows, baseName(path)), 'green');
  } catch (err) {
    if (err?.code === 'cancelled') bar.finish('Export annulé.');
    else bar.finish(`Export impossible : ${errorMessage(err)}`, 'red');
  } finally {
    unlisten?.();
  }
}
