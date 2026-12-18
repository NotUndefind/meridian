// Inspecteur de ligne : panneau à droite, un champ par colonne (nom, type en gris, valeur).
// Lecture seule pour l'instant : onEdit sera branché avec le brouillon d'édition.

import { h, fill } from '../ui.js';
import { formatCell } from '../format.js';

/**
 * Renvoie { el, show(data | null) } ; data = { columns, values, canEdit(i), cell(i) }.
 * cell(i) → valeur affichée de la colonne i (par défaut values[i]) ; canEdit et onEdit ne servent pas encore.
 */
export function createInspector(_options = {}) {
  const body = h('div', { class: 'inspector-body' });
  const el = h('aside', { class: 'inspector', hidden: true, 'aria-label': 'Inspecteur de ligne' },
    h('div', { class: 'inspector-title' }, 'Ligne'), body);

  return {
    el,
    show(data) {
      if (!data) {
        fill(body, h('p', { class: 'inspector-empty' }, 'Sélectionne une cellule pour afficher sa ligne.'));
        return;
      }
      const { columns, values, cell = (i) => values[i] } = data;
      fill(body, columns.map((c, i) => {
        const { text, cls } = formatCell(cell(i));
        return h('div', { class: 'inspector-field' },
          h('div', { class: 'inspector-label' },
            h('span', { class: 'inspector-name' }, c.name),
            c.type_name && h('span', { class: 'inspector-type' }, c.type_name)),
          h('div', { class: cls ? `inspector-value inspector-value--${cls}` : 'inspector-value' }, text));
      }));
    },
  };
}
