// Barre d'état : nom de la connexion à gauche, suivi du compteur de modifications (Valider · Annuler) ;
// lignes atteintes / total de l'onglet actif à droite.

import { h, button } from '../ui.js';
import { gridStatus, connectionLabel } from '../format.js';
import { statusText } from '../editing.js';

/**
 * Renvoie { el, show(model | null, draft | null), destroy() } ; se met à jour à chaque changement du modèle
 * et du brouillon affichés. onSave() / onDiscard() : boutons « Valider » et « Annuler ».
 */
export function createStatusbar({ connection, onSave = () => {}, onDiscard = () => {} }) {
  const right = h('span', { class: 'statusbar-rows' });
  const changes = h('span', { class: 'statusbar-changes-count' });
  const draftBox = h('span', { class: 'statusbar-changes', hidden: true },
    changes,
    button('Valider', { variant: 'primary', size: 'xs', onClick: () => onSave() }),
    button('Annuler', { size: 'xs', onClick: () => onDiscard() }));
  const el = h('footer', { class: 'statusbar' },
    h('span', { class: 'statusbar-left' }, h('span', { class: 'statusbar-conn' }, connectionLabel(connection)), draftBox),
    right);
  let unsubscribe = () => {};

  return {
    el,
    show(model, draft = null) {
      unsubscribe();
      unsubscribe = () => {};
      draftBox.hidden = true;
      if (!model) { right.textContent = ''; return; }
      const update = () => {
        right.textContent = gridStatus(model);
        right.classList.toggle('statusbar-rows--error', Boolean(model.error) && !model.columns.length);
      };
      const updateDraft = () => {
        const n = draft?.count ?? 0;
        draftBox.hidden = n === 0;
        changes.textContent = n ? statusText(n) : '';
      };
      const offModel = model.onChange(update);
      const offDraft = draft ? draft.onChange(updateDraft) : () => {};
      unsubscribe = () => { offModel(); offDraft(); };
      update();
      updateDraft();
    },
    destroy() { unsubscribe(); },
  };
}
