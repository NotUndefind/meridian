// Feuilles de confirmation (jamais de confirm() natif) : suppression d'une connexion, abandon du brouillon,
// fermeture d'une requête non vide, déconnexion avec des requêtes non vides.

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

/** → true si l'utilisateur ferme l'onglet de requête (son texte est perdu). */
export async function confirmCloseQuery() {
  const ok = await openSheet((close) => h('div', { class: 'sheet-body' },
    h('h2', { class: 'sheet-title' }, 'Fermer la requête ?'),
    h('p', { class: 'sheet-text' }, 'Le texte sera perdu.'),
    h('div', { class: 'sheet-actions' },
      button('Annuler', { onClick: () => close(false), attrs: { autofocus: true } }),
      button('Fermer', { variant: 'danger', onClick: () => close(true) }))),
  { label: 'Fermer la requête' });
  return ok === true;
}

/** → true si l'utilisateur se déconnecte malgré des onglets de requête non vides (leur texte est perdu). */
export async function confirmDisconnect() {
  const ok = await openSheet((close) => h('div', { class: 'sheet-body' },
    h('h2', { class: 'sheet-title' }, 'Se déconnecter ?'),
    h('p', { class: 'sheet-text' }, 'Le texte des requêtes ouvertes sera perdu.'),
    h('div', { class: 'sheet-actions' },
      button('Annuler', { onClick: () => close(false), attrs: { autofocus: true } }),
      button('Se déconnecter', { variant: 'danger', onClick: () => close(true) }))),
  { label: 'Se déconnecter' });
  return ok === true;
}
