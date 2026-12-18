// Copie de la sélection : extraction du rectangle depuis les lignes chargées, puis mise en forme. Pur, sans DOM.
import { toTSV, toCSV, toJSON, toInsertSQL } from './copy-format.js';

/** Entrées du menu contextuel, dans l'ordre. */
export const COPY_FORMATS = [
  { format: 'tsv', label: 'Copier' },
  { format: 'csv', label: 'Copier en CSV' },
  { format: 'json', label: 'Copier en JSON' },
  { format: 'insert', label: 'Copier en INSERT' },
];

/**
 * rect { top, left, bottom, right } (inclus), rowAt(i) → valeurs ou undefined si la ligne n'est pas chargée.
 * → null (rien à copier) | { columns, rows, complete } ; complete = false dès qu'une ligne manque (rows est alors vide).
 */
export function extractSelection(rect, columns, rowAt) {
  if (!rect || !columns.length) return null;
  const right = Math.min(rect.right, columns.length - 1);
  if (rect.left > right) return null;
  const picked = columns.slice(rect.left, right + 1);
  const rows = [];
  for (let i = rect.top; i <= rect.bottom; i++) {
    const values = rowAt(i);
    if (!values) return { columns: picked, rows: [], complete: false };
    rows.push(values.slice(rect.left, right + 1));
  }
  return { columns: picked, rows, complete: true };
}

/** Texte à copier pour `format` ; toInsertSQL peut lever une Error (binaire, tableau). */
export function selectionText(format, { columns, rows }, { engine, table }) {
  switch (format) {
    case 'tsv': return toTSV(columns, rows);
    case 'csv': return toCSV(columns, rows);
    case 'json': return toJSON(columns, rows);
    case 'insert': return toInsertSQL(engine, table, columns, rows);
    default: throw new Error(`Format de copie inconnu : ${format}`);
  }
}
