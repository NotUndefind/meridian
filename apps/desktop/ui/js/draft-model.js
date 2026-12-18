// Brouillon d'édition : cellules modifiées, lignes nouvelles et supprimées. Pur (testé sans DOM).

const NON_EDITABLE = new Set(['Bytes', 'Array', 'Unknown']);
const TRUE_WORDS = new Set(['true', '1', 't', 'oui']);
const FALSE_WORDS = new Set(['false', '0', 'f', 'non']);

/** Valeur du backend → texte éditable (null pour NULL). */
export function valueToText(value) {
  switch (value?.t) {
    case undefined:
    case 'Null': return null;
    case 'Bool': return value.v ? 'true' : 'false';
    case 'Float': return String(value.v);
    case 'Json': return JSON.stringify(value.v);
    default: return String(value.v);
  }
}

/** Texte comparable à ce que normalizeInput produit (booléens en 1/0). */
function comparableText(value) {
  return value?.t === 'Bool' ? (value.v ? '1' : '0') : valueToText(value);
}

/** Valide et normalise la saisie : booléens → '1'/'0', JSON vérifié. */
export function normalizeInput(column, original, text) {
  if (text === null) return { ok: true, text: null };
  const type = String(column?.type_name ?? '').toLowerCase();
  if (original?.t === 'Bool' || type === 'bool' || type === 'boolean') {
    const word = text.trim().toLowerCase();
    if (TRUE_WORDS.has(word)) return { ok: true, text: '1' };
    if (FALSE_WORDS.has(word)) return { ok: true, text: '0' };
    return { ok: false, error: 'Valeur booléenne attendue' };
  }
  if (original?.t === 'Json' || type === 'json' || type === 'jsonb') {
    try { JSON.parse(text); } catch { return { ok: false, error: 'JSON invalide' }; }
  }
  return { ok: true, text };
}

export function createDraft({ columns, primaryKey }) {
  const keyIdx = primaryKey.map((name) => columns.findIndex((c) => c.name === name));
  const readOnly = primaryKey.length === 0;
  const edits = new Map();   // keyOf(row) → { row, cells: Map(colIndex → text|null) }
  const deleted = new Map(); // keyOf(row) → row
  let news = [];             // [{ id, texts }] ordre d'affichage (récent en tête)
  let nextId = 1;
  const listeners = [];
  const emit = () => [...listeners].forEach((cb) => cb());

  const keyOf = (row) => JSON.stringify(keyIdx.map((i) => row[i]?.v));
  const keyParts = (row) => keyIdx.map((i) => ({ column: columns[i].name, value: row[i] }));
  const findNew = (id) => news.find((r) => r.id === id);

  function setCell(row, colIndex, text) {
    const k = keyOf(row);
    let entry = edits.get(k);
    if (text === comparableText(row[colIndex])) {
      if (entry) {
        entry.cells.delete(colIndex);
        if (!entry.cells.size) edits.delete(k);
      }
    } else {
      if (!entry) { entry = { row, cells: new Map() }; edits.set(k, entry); }
      entry.cells.set(colIndex, text);
    }
    emit();
  }

  function addRow(texts = {}) {
    const id = nextId++;
    const entries = texts instanceof Map ? [...texts] : Object.entries(texts).map(([i, t]) => [Number(i), t]);
    news.unshift({ id, texts: new Map(entries) });
    emit();
    return id;
  }

  function duplicate(row) {
    const texts = {};
    columns.forEach((col, i) => {
      const v = row[i];
      if (keyIdx.includes(i) || col.editable === false || NON_EDITABLE.has(v?.t)) return;
      texts[i] = comparableText(v);
    });
    return addRow(texts);
  }

  function setNewCell(id, colIndex, text) {
    findNew(id)?.texts.set(colIndex, text);
    emit();
  }

  function toggleDelete(row) {
    const k = keyOf(row);
    if (!deleted.delete(k)) deleted.set(k, row);
    emit();
  }

  function removeNew(id) {
    news = news.filter((r) => r.id !== id);
    emit();
  }

  const activeEdits = () => [...edits].filter(([k]) => !deleted.has(k)).map(([, e]) => e);

  return {
    readOnly,
    keyOf,
    setCell,
    addRow,
    duplicate,
    setNewCell,
    toggleDelete,
    removeNew,
    canEdit: (i, value) => !readOnly && columns[i]?.editable !== false && !NON_EDITABLE.has(value?.t),
    get newRows() { return [...news]; },
    cell(row, i) {
      const cells = edits.get(keyOf(row))?.cells;
      return cells?.has(i) ? { edited: true, text: cells.get(i) } : { edited: false, text: valueToText(row[i]) };
    },
    isDeleted: (row) => deleted.has(keyOf(row)),
    get count() { return activeEdits().length + news.length + deleted.size; },
    toChanges() {
      const dels = [...deleted.values()].map((row) => ({ kind: 'delete', key: keyParts(row) }));
      const ups = activeEdits().map(({ row, cells }) => ({
        kind: 'update',
        key: keyParts(row),
        set: [...cells].sort((a, b) => a[0] - b[0]).map(([i, value]) => ({ column: columns[i].name, value })),
      }));
      const ins = news.map(({ texts }) => ({
        kind: 'insert',
        values: [...texts].sort((a, b) => a[0] - b[0]).map(([i, value]) => ({ column: columns[i].name, value })),
      }));
      return [...dels, ...ups, ...ins];
    },
    discard() { edits.clear(); deleted.clear(); news = []; emit(); },
    /** → fonction de désabonnement. */
    onChange(cb) {
      listeners.push(cb);
      return () => { const i = listeners.indexOf(cb); if (i >= 0) listeners.splice(i, 1); };
    },
  };
}
