// Barre d'état : nom de la connexion à gauche, lignes atteintes / total de l'onglet actif à droite.

import { h } from '../ui.js';
import { gridStatus, connectionLabel } from '../format.js';

/** Renvoie { el, show(model | null) } ; se met à jour à chaque changement du modèle affiché. */
export function createStatusbar({ connection }) {
  const right = h('span', { class: 'statusbar-rows' });
  const el = h('footer', { class: 'statusbar' }, h('span', { class: 'statusbar-conn' }, connectionLabel(connection)), right);
  let unsubscribe = () => {};

  return {
    el,
    show(model) {
      unsubscribe();
      unsubscribe = () => {};
      if (!model) { right.textContent = ''; return; }
      const update = () => {
        right.textContent = gridStatus(model);
        right.classList.toggle('statusbar-rows--error', Boolean(model.error) && !model.columns.length);
      };
      unsubscribe = model.onChange(update);
      update();
    },
    destroy() { unsubscribe(); },
  };
}
