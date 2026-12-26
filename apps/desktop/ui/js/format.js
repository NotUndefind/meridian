// Mise en forme des valeurs de cellule et des compteurs. Pur (testé sans DOM).

const MAX_TEXT = 500;
const numberFormat = new Intl.NumberFormat('fr-FR');

const truncate = (s) => (s.length > MAX_TEXT ? s.slice(0, MAX_TEXT) + '…' : s);
export const plural = (n, word) => `${word}${n > 1 ? 's' : ''}`;

export function plainText(value) {
  switch (value?.t) {
    case undefined: return '';
    case 'Null': return 'NULL';
    case 'Bool': return String(value.v);
    case 'Float': return String(value.v);
    case 'Json': return JSON.stringify(value.v);
    case 'Bytes': return `‹${value.v.len} ${plural(value.v.len, 'octet')}›`;
    case 'Array': return `[${value.v.map(plainText).join(', ')}]`;
    case 'Unknown': return value.v.text;
    default: return String(value.v); // Int (chaîne), Decimal, Text, Date, Time, Timestamp, Uuid
  }
}

const CLASSES = { Null: 'null', Int: 'num', Float: 'num', Decimal: 'num', Bool: 'bool', Bytes: 'bytes', Json: 'json' };

/** Valeur → { text, cls } ; cls sert au style (NULL en gris italique, nombres alignés à droite…). */
export function formatCell(value) {
  return { text: truncate(plainText(value)), cls: CLASSES[value?.t] ?? '' };
}

export const formatCount = (n) => numberFormat.format(n);

/** « 300 / 1 204 lignes » (lignes atteintes / total) ; « … » tant que le total n'est pas connu. */
export function rowsStatus(loaded, total, estimated = false) {
  const word = plural(total ?? loaded, 'ligne');
  const shown = total == null ? '…' : `${estimated ? '~' : ''}${formatCount(total)}`;
  return `${formatCount(loaded)} / ${shown} ${word}`;
}

/** Barre d'état d'une grille : chargement, échec de la première page, ou lignes atteintes / total. */
export function gridStatus({ columns, error, reachedCount, total, totalEstimated }) {
  if (columns.length) return rowsStatus(reachedCount, total, totalEstimated);
  return error ? 'Erreur de chargement' : 'Chargement…';
}

/** Texte comparable : minuscules, sans accents (« Élève » → « eleve »). */
export const foldText = (s) => s.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase();

/** Texte de la barre d'état : nom de la connexion, suivi de « · SSH » si elle passe par un tunnel. */
export function connectionLabel(connection) {
  return connection.ssh ? `${connection.name} · SSH` : connection.name;
}

/** `hôte:port`, avec les adresses IPv6 entre crochets (`[::1]:22`). */
export const formatHostPort = (host, port) => (String(host).includes(':') ? `[${host}]:${port}` : `${host}:${port}`);
