// Confirmation de l'empreinte d'un hôte SSH inconnu (feuille, jamais de confirm() natif).

import { api } from '../api.js';
import { h, button, openSheet } from '../ui.js';
import { formatHostPort } from '../format.js';

/** info : { host, port, algorithm, fingerprint } → true si l'utilisateur fait confiance. */
export async function confirmHostKey(info) {
  const address = formatHostPort(info.host, info.port);
  const ok = await openSheet((close) => h('div', { class: 'sheet-body' },
    h('h2', { class: 'sheet-title' }, 'Hôte SSH inconnu'),
    h('p', { class: 'sheet-text sheet-text--tight' }, h('strong', null, address)),
    h('p', { class: 'sheet-text' }, `Première connexion à ${address}. Vérifie que cette empreinte est bien celle du serveur avant de continuer.`),
    h('p', { class: 'fingerprint' }, `${info.algorithm} ${info.fingerprint}`),
    h('div', { class: 'sheet-actions' },
      button('Annuler', { onClick: () => close(false), attrs: { autofocus: true } }),
      button('Faire confiance et continuer', { variant: 'primary', onClick: () => close(true) }))),
  { label: 'Hôte SSH inconnu' });
  return ok === true;
}

/** Options de withHostTrust : confirmation par la feuille, puis enregistrement de la clé. */
export const hostTrust = {
  confirm: confirmHostKey,
  trust: (d) => api.trustSshHost(d.host, d.port, d.public_key),
};
