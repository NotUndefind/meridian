// Inspecteur de ligne : panneau à droite, un champ par colonne (nom, type en gris, valeur).
// Les champs éditables modifient le brouillon : Entrée ou perte du focus valide, Échap rétablit, « NULL » met à NULL.

import { h, fill, button } from '../ui.js';
import { editorChanged } from '../editing.js';

/**
 * Renvoie { el, show(data | null), commit() }.
 * data = { key, columns, fields, onEdit } :
 *  - key : identité de la ligne affichée ;
 *  - fields[i] = { display: { text, cls }, editable, value (texte du champ), placeholder, multi } ;
 *  - onEdit(i, text | null) → { ok, error } (validation et toast côté appelant).
 * Un show() aux données identiques ne refait pas le rendu (un champ en cours de saisie reste intact).
 */
export function createInspector() {
  const body = h('div', { class: 'inspector-body' });
  const el = h('aside', { class: 'inspector', hidden: true, 'aria-label': 'Inspecteur de ligne' },
    h('div', { class: 'inspector-title' }, 'Ligne'), body);
  let signature = null;
  let current = null;   // data affichée
  let rendering = false; // fill() en cours : les blur des champs retirés sont ignorés
  const inputs = [];     // index de colonne → champ (ou undefined)

  /** Valide le champ i s'il a changé. → true si rien à faire ou si le brouillon l'a accepté. */
  function commitField(i, { revertOnError }) {
    const input = inputs[i];
    if (!input || !current) return true;
    // placeholder présent = NULL / DEFAULT : vidé après une frappe, le champ donne ''
    const source = input.placeholder ? null : input.dataset.initial;
    if (!editorChanged(source, input.dataset.initial, input.value, input.dataset.dirty === '1')) return true;
    const res = current.onEdit(i, input.value);
    if (!res.ok && revertOnError) { input.value = input.dataset.initial; input.dataset.dirty = ''; }
    return res.ok;
  }

  function field(c, f, i) {
    const label = h('div', { class: 'inspector-label' },
      h('span', { class: 'inspector-name' }, c.name),
      c.type_name && h('span', { class: 'inspector-type' }, c.type_name));
    if (!f.editable) {
      return h('div', { class: 'inspector-field' }, label,
        h('div', { class: f.display.cls ? `inspector-value inspector-value--${f.display.cls}` : 'inspector-value' }, f.display.text));
    }
    const input = h(f.multi ? 'textarea' : 'input', {
      class: `inspector-input${f.edited ? ' is-edited' : ''}`, spellcheck: false, 'aria-label': c.name,
      placeholder: f.placeholder || null, rows: f.multi ? 4 : null,
      dataset: { initial: f.value },
      onKeydown: (e) => {
        if (e.key === 'Escape') { e.preventDefault(); input.value = input.dataset.initial; input.dataset.dirty = ''; input.blur(); }
        if (e.key === 'Enter' && !e.metaKey && !e.altKey && !e.ctrlKey && !(e.shiftKey && f.multi)) {
          e.preventDefault();
          commitField(i, { revertOnError: false });
        }
      },
      onInput: () => { input.dataset.dirty = '1'; },
      onBlur: () => { if (!rendering) commitField(i, { revertOnError: true }); },
    });
    input.value = f.value;
    inputs[i] = input;
    return h('div', { class: 'inspector-field' }, label,
      h('div', { class: 'inspector-edit' }, input,
        button('NULL', { size: 'xs', onClick: () => current?.onEdit(i, null), attrs: { title: 'Mettre à NULL' } })));
  }

  return {
    el,
    show(data) {
      const next = data ? JSON.stringify([data.key, data.columns.map((c) => c.name), data.fields]) : null;
      if (next !== null && next === signature) { current = data; return; }
      signature = next;
      current = data;
      const focused = inputs.indexOf(document.activeElement);
      inputs.length = 0;
      rendering = true;
      try {
        if (!data) {
          fill(body, h('p', { class: 'inspector-empty' }, 'Sélectionne une cellule pour afficher sa ligne.'));
        } else {
          fill(body, data.columns.map((c, i) => field(c, data.fields[i], i)));
        }
      } finally {
        rendering = false;
      }
      if (focused >= 0) inputs[focused]?.focus({ preventScroll: true });
    },
    /** Valide le champ focalisé (avant ⌘S). → false si la saisie est refusée. */
    commit() {
      const i = inputs.indexOf(document.activeElement);
      return i < 0 || commitField(i, { revertOnError: false });
    },
  };
}
