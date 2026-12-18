// Feuilles de confirmation (jamais de confirm() natif) : suppression d'une connexion, abandon du brouillon.

import { h, button, openSheet } from '../ui.js';
import { discardText } from '../editing.js';

/** → true si l'utilisateur confirme. */
export async function confirmDelete(connection) {
  const ok = await openSheet((close) => h('div', { class: 'sheet-body' },
    h('h2', { class: 'sheet-title' }, 'Supprimer la connexion ?'),
    h('p', { class: 'sheet-text' }, `« ${connection.name} » sera supprimée, ainsi que son mot de passe enregistré. Les données de la base ne sont pas touchées.`),
    h('div', { class: 'sheet-actions' },
      button('Annuler', { onClick: () => close(false), attrs: { autofocus: true } }),
      button('Supprimer', { variant: 'danger', onClick: () => close(true) }))),
  { label: 'Supprimer la connexion' });
  return ok === true;
}

/** → true si l'utilisateur jette les `count` modifications non enregistrées. */
export async function confirmDiscard(count) {
  const ok = await openSheet((close) => h('div', { class: 'sheet-body' },
    h('h2', { class: 'sheet-title' }, 'Jeter les modifications ?'),
    h('p', { class: 'sheet-text' }, discardText(count)),
    h('div', { class: 'sheet-actions' },
      button('Annuler', { onClick: () => close(false), attrs: { autofocus: true } }),
      button('Jeter', { variant: 'danger', onClick: () => close(true) }))),
  { label: 'Jeter les modifications' });
  return ok === true;
}
