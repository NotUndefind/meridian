// Formats de copie d'une sélection (TSV, CSV, JSON, INSERT). Pur, sans DOM.
import { plainText } from './format.js';

/** Texte brut d'une valeur non nulle. */
function text(value) {
  switch (value.t) {
    case 'Json': return JSON.stringify(value.v);
    case 'Bytes':
    case 'Array':
    case 'Unknown': return plainText(value);
    default: return String(value.v); // Int, Decimal, Text, Date, Time, Timestamp, Uuid, Bool, Float
  }
}

const quote = (s) => `"${s.replaceAll('"', '""')}"`;

export function toTSV(_columns, rows) {
  const field = (v) => {
    if (v.t === 'Null') return 'NULL';
    const s = text(v);
    return /[\t\n\r"]/.test(s) ? quote(s) : s;
  };
  return rows.map((row) => row.map(field).join('\t')).join('\n');
}

export function toCSV(columns, rows) {
  const esc = (s) => (s === '' || /[,"\r\n]/.test(s) ? quote(s) : s);
  const field = (v) => (v.t === 'Null' ? '' : esc(text(v)));
  const lines = [columns.map((c) => esc(c.name)).join(','), ...rows.map((row) => row.map(field).join(','))];
  return lines.join('\r\n');
}

function jsonValue(v) {
  switch (v.t) {
    case 'Null':
    case 'Bytes': return null;
    case 'Bool': return v.v;
    case 'Int': {
      const n = Number(v.v);
      return Number.isSafeInteger(n) ? n : v.v;
    }
    case 'Decimal': {
      const n = Number(v.v);
      const digits = v.v.replace(/\D/g, '').replace(/^0+/, '').length;
      return Number.isFinite(n) && digits <= 15 ? n : v.v;
    }
    case 'Float': return Number.isFinite(v.v) ? v.v : null;
    case 'Json': return v.v;
    case 'Array': return v.v.map(jsonValue);
    case 'Unknown': return v.v.text;
    default: return v.v;
  }
}

/** Clés JSON uniques : un nom déjà pris reçoit un suffixe (`id`, `id_2`, …) au lieu d'écraser la colonne précédente. */
function uniqueKeys(columns) {
  const taken = new Set();
  return columns.map(({ name }) => {
    let key = name;
    for (let n = 2; taken.has(key); n++) key = `${name}_${n}`;
    taken.add(key);
    return key;
  });
}

export function toJSON(columns, rows) {
  const keys = uniqueKeys(columns);
  const objects = rows.map((row) => Object.fromEntries(keys.map((key, i) => [key, jsonValue(row[i])])));
  return JSON.stringify(objects, null, 2);
}

function sqlLiteral(engine, v) {
  const str = (s) => `'${(engine === 'mysql' ? s.replaceAll('\\', '\\\\') : s).replaceAll("'", "''")}'`;
  switch (v.t) {
    case 'Null': return 'NULL';
    case 'Bytes':
    case 'Array': throw new Error('Binaire ou tableau : copie en SQL impossible');
    case 'Bool': return v.v ? 'TRUE' : 'FALSE';
    case 'Int':
    case 'Decimal': return /^-?\d+(\.\d+)?$/.test(v.v) ? v.v : str(v.v);
    case 'Float': return Number.isFinite(v.v) ? String(v.v) : str(String(v.v));
    case 'Json': return str(JSON.stringify(v.v));
    case 'Unknown': return str(v.v.text);
    default: return str(String(v.v));
  }
}

export function toInsertSQL(engine, table, columns, rows) {
  const q = engine === 'mysql'
    ? (s) => `\`${s.replaceAll('`', '``')}\``
    : (s) => `"${s.replaceAll('"', '""')}"`;
  const scope = table.schema ?? (engine === 'mysql' ? table.database : null);
  const target = scope ? `${q(scope)}.${q(table.name)}` : q(table.name);
  const names = columns.map((c) => q(c.name)).join(', ');
  return rows
    .map((row) => `INSERT INTO ${target} (${names}) VALUES (${row.map((v) => sqlLiteral(engine, v)).join(', ')});`)
    .join('\n');
}
