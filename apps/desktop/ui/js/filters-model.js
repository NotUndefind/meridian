// Modèle des filtres de la grille. Pur (testé sans DOM).
// Les codes `op` sont ceux de FilterOp côté Rust (serde snake_case).

export const OPERATORS = [
  { op: 'eq', label: '=', needsValue: true },
  { op: 'ne', label: '≠', needsValue: true },
  { op: 'lt', label: '<', needsValue: true },
  { op: 'le', label: '≤', needsValue: true },
  { op: 'gt', label: '>', needsValue: true },
  { op: 'ge', label: '≥', needsValue: true },
  { op: 'contains', label: 'contient', needsValue: true },
  { op: 'not_contains', label: 'ne contient pas', needsValue: true },
  { op: 'starts_with', label: 'commence par', needsValue: true },
  { op: 'ends_with', label: 'finit par', needsValue: true },
  { op: 'is_null', label: 'est NULL', needsValue: false },
  { op: 'is_not_null', label: "n'est pas NULL", needsValue: false },
  { op: 'in', label: 'dans (liste)', needsValue: true },
];

/** Règles de l'éditeur → filtres envoyés au backend : sans colonne vide, valeur '' pour les ops sans valeur. */
export function toQuery(rules) {
  const needsValue = new Map(OPERATORS.map((o) => [o.op, o.needsValue]));
  return rules
    .filter((r) => r.column)
    .map((r) => ({ column: r.column, op: r.op, value: needsValue.get(r.op) === false ? '' : (r.value ?? '') }));
}
