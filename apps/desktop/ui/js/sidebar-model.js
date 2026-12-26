// Modèle de la sidebar : choix de la base et regroupement des objets (sans DOM).

import { foldText } from './format.js';

/** La base préférée si elle existe, sinon la première, sinon null. */
export function pickDatabase(databases, preferred) {
  if (preferred && databases.includes(preferred)) return preferred;
  return databases[0] ?? null;
}

const byName = (a, b) => a.name.localeCompare(b.name, 'fr') || String(a.detail ?? '').localeCompare(String(b.detail ?? ''), 'fr');
const KINDS = [{ kind: 'table', label: 'Tables' }, { kind: 'view', label: 'Vues' }, { kind: 'function', label: 'Fonctions' }];

/** Libellé d'un objet : PG `nom(arguments)` (`nom()` sans argument), MySQL et autres `nom` (detail = FUNCTION | PROCEDURE). */
export function functionLabel(o) {
  if (o.kind !== 'function' || o.detail === 'FUNCTION' || o.detail === 'PROCEDURE' || o.schema == null) return o.name;
  return `${o.name}(${o.detail ?? ''})`;
}

/** Clé d'onglet d'une fonction ; `detail` (arguments PG, FUNCTION / PROCEDURE MySQL) distingue les surcharges. */
export function functionKey(database, o) {
  return `fn:${database}:${o.schema ?? ''}:${o.name}(${o.detail ?? ''})`;
}

/**
 * objects : [{ schema, name, kind, key }] ; query déjà repliée (foldText).
 * Un seul schéma distinct → sections « Tables » / « Vues » / « Fonctions » ; sinon une section par schéma.
 * Renvoie [{ heading, items }], sections vides omises.
 */
export function groupObjects(objects, query) {
  const visible = query ? objects.filter((o) => foldText(o.name).includes(query)) : objects;
  const sorted = (list) => KINDS.flatMap(({ kind }) => list.filter((o) => o.kind === kind).sort(byName));
  const schemas = new Set(objects.map((o) => o.schema));
  const sections = schemas.size <= 1
    ? KINDS.map(({ kind, label }) => ({ heading: label, items: visible.filter((o) => o.kind === kind).sort(byName) }))
    : [...schemas].sort((a, b) => String(a).localeCompare(String(b), 'fr'))
      .map((s) => ({ heading: String(s), items: sorted(visible.filter((o) => o.schema === s)) }));
  return sections.filter((s) => s.items.length);
}
