// Onglet « fonction » : DDL en lecture seule (<pre> sélectionnable) et bouton « Copier le DDL ».
// ddlBlock() est partagé avec la vue Structure.

import { api, errorMessage } from '../api.js';
import { h, toast, button } from '../ui.js';
import { functionLabel } from '../sidebar-model.js';

/** Copie `text` dans le presse-papiers, avec un toast. */
export function copyDdl(text) {
  navigator.clipboard.writeText(text).then(
    () => toast('DDL copié.', 'green'),
    (err) => toast(errorMessage(err), 'red'));
}

/** Bloc <pre> monospace en lecture seule. */
export const ddlBlock = (text) => h('pre', { class: 'ddl-block', tabindex: '0' }, text);

/**
 * Entrée d'onglet { kind: 'function', model: null, draft: null, saving: false, el, show(), hide(), destroy() }.
 * fn : TableRef { database, schema, name } ; detail : arguments (PG) ou FUNCTION / PROCEDURE (MySQL).
 */
export function createDdlTab({ sessionId, fn, detail }) {
  let destroyed = false;
  let ddl = null;
  const copyButton = button('Copier le DDL', { size: 'sm', onClick: () => copyDdl(ddl), attrs: { disabled: true } });
  const body = h('div', { class: 'ddl-body' }, h('p', { class: 'nav-hint' }, 'Chargement…'));
  const el = h('div', { class: 'ws-tab ddl-tab' },
    h('div', { class: 'ws-toolbar' }, h('span', { class: 'ws-toolbar-title' }, functionLabel({ kind: 'function', ...fn, detail })),
      h('span', { class: 'ws-toolbar-spacer' }), copyButton),
    body);

  api.functionDdl(sessionId, fn, detail ?? null).then((text) => {
    if (destroyed) return;
    ddl = text;
    copyButton.disabled = false;
    body.replaceChildren(ddlBlock(text));
  }, (err) => {
    if (destroyed) return;
    body.replaceChildren(h('p', { class: 'ddl-error', role: 'alert' }, errorMessage(err)));
  });

  return {
    kind: 'function', model: null, draft: null, saving: false, el,
    show() { el.hidden = false; },
    hide() { el.hidden = true; },
    destroy() { destroyed = true; el.remove(); },
  };
}
