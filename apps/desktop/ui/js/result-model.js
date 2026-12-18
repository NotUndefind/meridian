// Modèle de grille pour un résultat SQL en mémoire (≤ 1000 lignes) : réutilise createGridModel,
// le tri se fait localement sur result.rows. Pur (testé sans DOM).
import { createGridModel } from './grid-model.js';

const NUMERIC = new Set(['Int', 'Decimal', 'Float']);

/** Comparaison exacte de deux décimaux écrits en chaîne ("-12.50", "7"). */
function compareDecimals(a, b) {
  const parse = (s) => {
    const m = /^([+-]?)(\d*)(?:\.(\d*))?$/.exec(String(s).trim());
    if (!m) return null;
    return { neg: m[1] === '-', int: m[2] || '0', frac: m[3] ?? '' };
  };
  const x = parse(a);
  const y = parse(b);
  if (!x || !y) return Number(a) - Number(b) || 0;
  const width = Math.max(x.frac.length, y.frac.length);
  const scaled = (d) => {
    const n = BigInt(d.int + d.frac.padEnd(width, '0'));
    return d.neg ? -n : n;
  };
  const dx = scaled(x);
  const dy = scaled(y);
  return dx < dy ? -1 : dx > dy ? 1 : 0;
}

function textOf(value) {
  const v = value.v;
  if (v == null) return '';
  if (value.t === 'Bytes') return String(v.preview_hex ?? '');
  return typeof v === 'string' ? v : JSON.stringify(v);
}

/**
 * Comparaison de deux Value pour le tri local : NULL en dernier, Int/Decimal numériques (exacts),
 * Float numérique, le reste par texte (localeCompare 'fr').
 */
export function compareValues(a, b) {
  const aNull = !a || a.t === 'Null';
  const bNull = !b || b.t === 'Null';
  if (aNull || bNull) return aNull === bNull ? 0 : aNull ? 1 : -1;
  if (NUMERIC.has(a.t) && NUMERIC.has(b.t)) {
    if (a.t !== 'Float' && b.t !== 'Float') return compareDecimals(a.v, b.v);
    return Number(a.v) - Number(b.v) || 0;
  }
  return textOf(a).localeCompare(textOf(b), 'fr');
}

/**
 * result : QueryResult → modèle compatible createGrid (même interface que createGridModel).
 * fetchPage est servi depuis result.rows (tri local selon `sort`), fetchCount → { rows, estimated: false }.
 * Le tri porte sur l'indice de colonne (model.sortKey).
 */
export function createResultModel(result) {
  const rows = result.rows;
  async function fetchPage(offset, limit, sort) {
    let ordered = rows;
    const key = sort?.[0];
    if (key) {
      // Par indice (voir sortKey) : deux colonnes peuvent porter le même nom (jointure, `?column?`).
      const index = typeof key.column === 'number' ? key.column : result.columns.findIndex((c) => c.name === key.column);
      if (index >= 0) {
        const sign = key.descending ? -1 : 1;
        ordered = [...rows].sort((r1, r2) => sign * compareValues(r1[index], r2[index]));
      }
    }
    return {
      columns: result.columns,
      rows: ordered.slice(offset, offset + limit),
      offset,
      has_more: offset + limit < rows.length,
    };
  }
  const fetchCount = async () => ({ rows: rows.length, estimated: false });
  const model = createGridModel({ fetchPage, fetchCount, pageSize: 1000 });
  /** Clé de tri d'une colonne pour la grille : son indice. */
  model.sortKey = (_column, index) => index;
  return model;
}
