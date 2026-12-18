// Modèle des filtres de la grille. Pur (testé sans DOM).
// Les codes `op` sont ceux de FilterOp côté Rust (serde snake_case) ; `column.kind`
// (ColumnKind côté Rust) décide des opérateurs et du champ de saisie proposés.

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
  { op: 'between', label: 'entre', needsValue: true, needsTo: true },
];

const BY_OP = new Map(OPERATORS.map((o) => [o.op, o]));
const NULLS = ['is_null', 'is_not_null'];
const COMPARE = ['eq', 'ne', 'lt', 'le', 'gt', 'ge', 'between'];
const TEXT_OPS = OPERATORS.filter((o) => !o.needsTo).map((o) => o.op);
const OPS_BY_KIND = {
  date: [...COMPARE, ...NULLS],
  datetime: [...COMPARE, ...NULLS],
  time: [...COMPARE, ...NULLS],
  number: [...COMPARE, 'in', ...NULLS],
  bool: ['eq', ...NULLS],
  enum: ['eq', 'ne', 'in', ...NULLS],
  binary: NULLS,
  array: NULLS,
};
const DEFAULT_OP = 'contains';

/** Opérateurs proposés pour la colonne, dans l'ordre d'affichage (texte par défaut). */
export function operatorsFor(column) {
  return (OPS_BY_KIND[column?.kind] ?? TEXT_OPS).map((op) => BY_OP.get(op));
}

const needsValue = (op) => BY_OP.get(op)?.needsValue !== false;
const hasOp = (column, op) => operatorsFor(column).some((o) => o.op === op);

/** Champ de saisie : 'date' | 'datetime' | 'time' | 'number' | 'bool' | 'enum' | 'text', ou null sans valeur. */
export function inputFor(column, op) {
  if (!needsValue(op)) return null;
  if (op === 'in') return 'text';
  const kind = column?.kind;
  if (['date', 'datetime', 'time', 'number', 'bool'].includes(kind)) return kind;
  if (kind === 'enum' && column.enum_values?.length) return 'enum';
  return 'text';
}

/** Valeur initiale d'un champ : première option des listes, sinon vide. */
function initialValue(column, op) {
  const input = inputFor(column, op);
  if (input === 'bool') return '1';
  if (input === 'enum') return column.enum_values[0];
  return '';
}

/** Nouvelle règle sur `column` : « contient » s'il existe, sinon le premier opérateur du type. */
export function blankRule(column) {
  const op = hasOp(column, DEFAULT_OP) ? DEFAULT_OP : operatorsFor(column)[0].op;
  return { column: column?.name ?? '', op, value: initialValue(column, op), to: '' };
}

/** Règle passée sur `to`/`op` : valeurs gardées si le champ de saisie reste le même. */
function withOp(rule, from, to, op) {
  const input = inputFor(to, op);
  const sameEnum = String(from?.enum_values ?? []) === String(to?.enum_values ?? []);
  const keep = inputFor(from, rule.op) === input && (input !== 'enum' || sameEnum);
  const value = keep ? (rule.value ?? '') : initialValue(to, op);
  const upper = keep && BY_OP.get(op)?.needsTo ? (rule.to ?? '') : '';
  return { column: to?.name ?? '', op, value: needsValue(op) ? value : '', to: upper };
}

/** Changement de colonne : opérateur gardé s'il existe pour le nouveau type, sinon le premier. */
export function changeColumn(rule, from, to) {
  return withOp(rule, from, to, hasOp(to, rule.op) ? rule.op : operatorsFor(to)[0].op);
}

/** Changement d'opérateur sur la même colonne. */
export function changeOp(rule, column, op) {
  return withOp(rule, column, column, op);
}

/** `datetime-local` donne `YYYY-MM-DDTHH:MM[:SS[.fff]]`, `time` `HH:MM[:SS]` : forme SQL avec secondes. */
function normalize(kind, value) {
  if (kind === 'datetime') {
    const m = /^(\d{4}-\d{2}-\d{2})T(\d{2}:\d{2})(:\d{2}(?:\.\d+)?)?$/.exec(value);
    if (m) return `${m[1]} ${m[2]}${m[3] ?? ':00'}`;
  }
  if (kind === 'time' && /^\d{2}:\d{2}$/.test(value)) return `${value}:00`;
  return value;
}

/** Types dont une valeur vide n'a pas de sens (erreur PG, aucune ligne ailleurs) : règle écartée. */
const TYPED = new Set(['number', 'date', 'datetime', 'time', 'bool', 'enum']);

/**
 * Règles de l'éditeur → filtres envoyés au backend ({ column, op, value, to }), valeurs normalisées.
 * Règles écartées : sans colonne, ou à valeur vide sur une colonne typée. `between` à une seule
 * borne devient `ge` / `le`, sans borne il est écarté.
 */
export function toQuery(rules, columns = []) {
  const kinds = new Map(columns.map((c) => [c.name, c.kind]));
  return rules.flatMap((r) => {
    if (!r.column) return [];
    const kind = kinds.get(r.column);
    const norm = (v) => normalize(r.op === 'in' ? undefined : kind, v ?? '');
    if (BY_OP.get(r.op)?.needsTo) {
      const [from, to] = [norm(r.value), norm(r.to)];
      const hasFrom = from.trim() !== '';
      const hasTo = to.trim() !== '';
      if (hasFrom && hasTo) return [{ column: r.column, op: r.op, value: from, to }];
      if (hasFrom) return [{ column: r.column, op: 'ge', value: from, to: '' }];
      if (hasTo) return [{ column: r.column, op: 'le', value: to, to: '' }];
      return [];
    }
    if (!needsValue(r.op)) return [{ column: r.column, op: r.op, value: '', to: '' }];
    const value = norm(r.value);
    if (TYPED.has(kind) && value.trim() === '') return [];
    return [{ column: r.column, op: r.op, value, to: '' }];
  });
}
