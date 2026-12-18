// Barre de filtres d'un onglet : une ligne par règle (colonne · opérateur · valeur · + / −), « Appliquer » ou Entrée.
// Opérateurs et champs de saisie dépendent du type de la colonne (filters-model.js).

import { h, fill, button } from '../ui.js';
import { operatorsFor, inputFor, blankRule, changeColumn, changeOp, toQuery } from '../filters-model.js';

const INPUT_TYPES = {
  text: { type: 'text' },
  number: { type: 'number', step: 'any' },
  date: { type: 'date' },
  datetime: { type: 'datetime-local', step: '1' },
  time: { type: 'time', step: '1' },
};
const BOOL_OPTIONS = [['1', 'vrai'], ['0', 'faux']];

/** columns() → colonnes courantes de la grille ; onApply(filters) reçoit toQuery(règles). Renvoie { el, show(), hide(), toggle() }. */
export function createFilterBar({ columns, onApply }) {
  let rules = [];
  const list = h('div', { class: 'filter-rules' });
  const el = h('div', { class: 'filter-bar', hidden: true, role: 'search', 'aria-label': 'Filtres' },
    list,
    h('div', { class: 'filter-actions' }, button('Appliquer', { variant: 'primary', size: 'sm', onClick: apply })));

  const columnNamed = (name) => columns().find((c) => c.name === name);
  const blank = () => blankRule(columns()[0]);

  function apply() { onApply(toQuery(rules, columns())); }

  function select(options, value, onChange, label, extraClass = '') {
    return h('span', { class: `select-wrap select-wrap--sm${extraClass}` },
      h('select', { class: 'select', 'aria-label': label, onChange: (e) => onChange(e.target.value) },
        options.map(([v, text]) => h('option', { value: v, selected: v === value }, text))));
  }

  /** Champ de saisie de `rule[key]` ('value' ou 'to') selon `input` (voir inputFor). */
  function valueField(rule, column, input, key, label) {
    const set = (v) => { rule[key] = v; };
    if (input === 'bool') return select(BOOL_OPTIONS, rule[key], set, label, ' filter-value-select');
    if (input === 'enum') return select(column.enum_values.map((v) => [v, v]), rule[key], set, label, ' filter-value-select');
    return h('input', {
      class: 'field-input filter-value', ...INPUT_TYPES[input], value: rule[key],
      placeholder: input === 'text' ? (rule.op === 'in' ? 'a, b, c' : 'Valeur') : null,
      'aria-label': label, onInput: (e) => set(e.target.value),
    });
  }

  function ruleRow(rule, i) {
    const names = columns().map((c) => c.name);
    // Colonne inconnue (règle créée avant le chargement des colonnes) : première colonne.
    if (!names.includes(rule.column)) rules[i] = rule = blank();
    const column = columnNamed(rule.column);
    // Opérateur inconnu pour ce type (colonnes rechargées) : premier opérateur du type.
    if (!operatorsFor(column).some((o) => o.op === rule.op)) rules[i] = rule = changeColumn(rule, column, column);
    const input = inputFor(column, rule.op);
    const between = operatorsFor(column).find((o) => o.op === rule.op)?.needsTo;
    return h('div', { class: 'filter-rule' },
      select(names.map((n) => [n, n]), rule.column, (v) => {
        rules[i] = changeColumn(rule, column, columnNamed(v));
        render(i, 0);
      }, 'Colonne'),
      select(operatorsFor(column).map((o) => [o.op, o.label]), rule.op, (v) => {
        rules[i] = changeOp(rule, column, v);
        render(i, 1);
      }, 'Opérateur'),
      input && valueField(rule, column, input, 'value', between ? 'Borne basse' : 'Valeur'),
      between && h('span', { class: 'filter-and' }, 'et'),
      between && valueField(rule, column, input, 'to', 'Borne haute'),
      h('button', { type: 'button', class: 'filter-btn', 'aria-label': 'Ajouter une règle', onClick: () => { rules.splice(i + 1, 0, blank()); render(i + 1); } }, '+'),
      h('button', { type: 'button', class: 'filter-btn', 'aria-label': 'Retirer la règle', onClick: () => { remove(i); } }, '−'));
  }

  function remove(i) {
    rules.splice(i, 1);
    if (!rules.length) rules.push(blank());
    render(Math.min(i, rules.length - 1));
  }

  /** Redessine les règles ; focusIndex : règle qui prend le focus, sur son `focusSelect`-ième menu (0 = colonne). */
  function render(focusIndex = null, focusSelect = 0) {
    if (!rules.length) rules.push(blank());
    fill(list, rules.map(ruleRow));
    if (focusIndex != null) list.children[focusIndex]?.querySelectorAll('select')[focusSelect]?.focus();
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
