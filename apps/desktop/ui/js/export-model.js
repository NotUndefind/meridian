// Export CSV / JSON : sources, nom de fichier par défaut, textes de progression. Pur (testé sans DOM).

import { toQuery } from './filters-model.js';
import { formatCount, plural } from './format.js';

/** Source « table » : tri et filtres appliqués à la grille (règles incomplètes écartées comme pour get_page). */
export function tableExportSource(table, sort, filters, columns = []) {
  return { kind: 'table', table, sort: sort ?? [], filters: toQuery(filters ?? [], columns) };
}

/** Source « requête » : l'instruction d'un résultat, relancée par le backend. */
export function queryExportSource(database, sql) {
  return { kind: 'query', database, sql: sql.trim() };
}

const pad = (n) => String(n).padStart(2, '0');

/** `nom-AAAA-MM-JJ.format`, date locale ; caractères interdits dans un nom de fichier et espaces → « - ». */
export function defaultFileName(base, format, date = new Date()) {
  const slug = String(base ?? '').replace(/[\/\\:*?"<>|\s]/g, '-') || 'export';
  return `${slug}-${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}.${format}`;
}

export const progressText = (rows) => `Export : ${formatCount(rows)} ${plural(rows, 'ligne')}…`;

export const doneText = (rows, fileName) => `Export terminé : ${formatCount(rows)} ${plural(rows, 'ligne')} → ${fileName}`;

/** 32 caractères hexadécimaux (randomUUID absent du WebKit de macOS 11). */
export function newExportId() {
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  return Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('');
}
