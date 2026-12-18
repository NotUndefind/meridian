// Modèle de la sidebar : choix de la base et regroupement des objets (sans DOM).

import { foldText } from './format.js';

/** La base préférée si elle existe, sinon la première, sinon null. */
export function pickDatabase(databases, preferred) {
  if (preferred && databases.includes(preferred)) return preferred;
  return databases[0] ?? null;
}

const byName = (a, b) => a.name.localeCompare(b.name, 'fr');
const KINDS = [{ kind: 'table', label: 'Tables' }, { kind: 'view', label: 'Vues' }];

/**
 * objects : [{ schema, name, kind, key }] ; query déjà repliée (foldText).
 * Un seul schéma distinct → sections « Tables » / « Vues » ; sinon une section par schéma.
 * Renvoie [{ heading, items }], sections vides omises.
 */
export function groupObjects(objects, query) {
  const visible = query ? objects.filter((o) => foldText(o.name).includes(query)) : objects;
  const sorted = (list) => [
    ...list.filter((o) => o.kind === 'table').sort(byName),
    ...list.filter((o) => o.kind === 'view').sort(byName),
  ];
  const schemas = new Set(objects.map((o) => o.schema));
  const sections = schemas.size <= 1
    ? KINDS.map(({ kind, label }) => ({ heading: label, items: visible.filter((o) => o.kind === kind).sort(byName) }))
    : [...schemas].sort((a, b) => String(a).localeCompare(String(b), 'fr'))
      .map((s) => ({ heading: String(s), items: sorted(visible.filter((o) => o.schema === s)) }));
  return sections.filter((s) => s.items.length);
}
