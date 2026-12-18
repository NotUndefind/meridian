// Barre de filtres d'un onglet : une ligne par règle (colonne · opérateur · valeur · + / −), « Appliquer » ou Entrée.

import { h, fill, button } from '../ui.js';
import { OPERATORS, toQuery } from '../filters-model.js';

const DEFAULT_OP = 'contains';
const needsValue = (op) => OPERATORS.find((o) => o.op === op)?.needsValue !== false;

/** columns() → colonnes courantes de la grille ; onApply(filters) reçoit toQuery(règles). Renvoie { el, show(), hide(), toggle() }. */
export function createFilterBar({ columns, onApply }) {
  let rules = [];
  const list = h('div', { class: 'filter-rules' });
  const el = h('div', { class: 'filter-bar', hidden: true, role: 'search', 'aria-label': 'Filtres' },
    list,
    h('div', { class: 'filter-actions' }, button('Appliquer', { variant: 'primary', size: 'sm', onClick: apply })));

  const blank = () => ({ column: columns()[0]?.name ?? '', op: DEFAULT_OP, value: '' });

  function apply() { onApply(toQuery(rules)); }

  function select(options, value, onChange, label) {
    return h('span', { class: 'select-wrap select-wrap--sm' },
      h('select', { class: 'select', 'aria-label': label, onChange: (e) => onChange(e.target.value) },
        options.map(([v, text]) => h('option', { value: v, selected: v === value }, text))));
  }

  function ruleRow(rule, i) {
    const names = columns().map((c) => c.name);
    // Colonne inconnue (règle créée avant le chargement des colonnes) : première colonne.
    if (!names.includes(rule.column)) rule.column = names[0] ?? '';
    const value = h('input', {
      class: 'field-input filter-value', type: 'text', value: rule.value, placeholder: rule.op === 'in' ? 'a, b, c' : 'Valeur',
      'aria-label': 'Valeur', hidden: !needsValue(rule.op),
      onInput: (e) => { rule.value = e.target.value; },
    });
    return h('div', { class: 'filter-rule' },
      select(names.map((n) => [n, n]), rule.column, (v) => { rule.column = v; }, 'Colonne'),
      select(OPERATORS.map((o) => [o.op, o.label]), rule.op, (v) => { rule.op = v; value.hidden = !needsValue(v); }, 'Opérateur'),
      value,
      h('button', { type: 'button', class: 'filter-btn', 'aria-label': 'Ajouter une règle', onClick: () => { rules.splice(i + 1, 0, blank()); render(i + 1); } }, '+'),
      h('button', { type: 'button', class: 'filter-btn', 'aria-label': 'Retirer la règle', onClick: () => { remove(i); } }, '−'));
  }

  function remove(i) {
    rules.splice(i, 1);
    if (!rules.length) rules.push(blank());
    render(Math.min(i, rules.length - 1));
  }

  /** Redessine les règles ; focusIndex : règle dont la colonne prend le focus. */
  function render(focusIndex = null) {
    if (!rules.length) rules.push(blank());
    fill(list, rules.map(ruleRow));
    if (focusIndex != null) list.children[focusIndex]?.querySelector('select')?.focus();
  }

  el.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && e.target.tagName !== 'BUTTON') { e.preventDefault(); apply(); }
    if (e.key === 'Escape') { e.preventDefault(); hide(); }
  });

  function show() {
    const wasHidden = el.hidden;
    el.hidden = false;
    render(); // les colonnes ont pu arriver depuis le dernier affichage
    if (wasHidden || !el.contains(document.activeElement)) list.querySelector('select')?.focus();
  }
  function hide() { el.hidden = true; }

  return { el, show, hide, toggle() { if (el.hidden) show(); else hide(); } };
}
