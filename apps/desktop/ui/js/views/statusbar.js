// Barre d'état : nom de la connexion à gauche, lignes atteintes / total de l'onglet actif à droite.

import { h } from '../ui.js';
import { rowsStatus } from '../format.js';

/** Renvoie { el, show(model | null) } ; se met à jour à chaque changement du modèle affiché. */
export function createStatusbar({ connection }) {
  const right = h('span', { class: 'statusbar-rows' });
  const el = h('footer', { class: 'statusbar' }, h('span', { class: 'statusbar-conn' }, connection.name), right);
  let unsubscribe = () => {};

  return {
    el,
    show(model) {
      unsubscribe();
      unsubscribe = () => {};
      if (!model) { right.textContent = ''; return; }
      const update = () => { right.textContent = model.columns.length ? rowsStatus(model.reachedCount, model.total) : 'Chargement…'; };
      unsubscribe = model.onChange(update);
      update();
    },
    destroy() { unsubscribe(); },
  };
}
