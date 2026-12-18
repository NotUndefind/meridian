// Confirmation de suppression d'une connexion (feuille, jamais de confirm() natif).

import { h, button, openSheet } from '../ui.js';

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
