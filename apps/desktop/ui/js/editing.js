// Logique d'édition de la grille, sans DOM (testée) : indices d'affichage, raccourcis, libellés,
// sauvegarde et garde du brouillon. Les vues (grid, workspace, inspector) restent minces.
//
// Indices d'affichage : 0 … newRows.length - 1 = nouvelles lignes du brouillon, puis les lignes de la table
// décalées d'autant. La sélection travaille en indices d'affichage.

import { formatCell } from './format.js';

const modifications = (n) => (n > 1 ? 'modifications' : 'modification');

export const changesLabel = (n) => `${n} ${modifications(n)}`;
export const statusText = (n) => `${changesLabel(n)} · ⌘S valider`;
export const savedText = (n) => (n > 1 ? `${n} modifications enregistrées` : `${n} modification enregistrée`);
export const discardText = (n) => (n > 1
  ? `${n} modifications non enregistrées seront perdues.`
  : `${n} modification non enregistrée sera perdue.`);

/** Ligne d'affichage i → { kind: 'new', id, texts } | { kind: 'row', index } (index dans la table). */
export function displayRow(i, newRows) {
  if (i < newRows.length) return { kind: 'new', id: newRows[i].id, texts: newRows[i].texts };
  return { kind: 'row', index: i - newRows.length };
}

/** Rectangle d'affichage → rectangle en indices de la table, nouvelles lignes exclues (null s'il n'en reste rien). */
export function tableRect(rect, newCount) {
  if (!rect) return null;
  const top = Math.max(0, rect.top - newCount);
  const bottom = rect.bottom - newCount;
  return bottom < top ? null : { ...rect, top, bottom };
}

/** Mêmes colonnes (noms, dans l'ordre) : sinon le brouillon, indexé par colonne, ne correspond plus à la table. */
export function sameColumns(a, b) {
  return a.length === b.length && a.every((c, i) => c.name === b[i].name);
}

/**
 * Lignes couvertes par le rectangle → { targets: [{ kind: 'new', id, texts } | { kind: 'row', values }], complete }.
 * Les lignes de la table non chargées (rowAt → undefined) sont sautées et complete passe à false.
 * loadedEnd (lignes de la table atteintes) borne la boucle : ⌘A sur des millions de lignes ne les parcourt pas.
 */
export function rowsInRect(rect, newRows, rowAt, loadedEnd = Infinity) {
  if (!rect) return { targets: [], complete: true };
  const targets = [];
  const last = Math.min(rect.bottom, newRows.length + loadedEnd - 1);
  let complete = last >= rect.bottom;
  for (let i = rect.top; i <= last; i++) {
    const d = displayRow(i, newRows);
    if (d.kind === 'new') { targets.push(d); continue; }
    const values = rowAt(d.index);
    if (values) targets.push({ kind: 'row', values });
    else complete = false;
  }
  return { targets, complete };
}

/**
 * Pourquoi la cellule n'est pas éditable (null si elle l'est). value undefined = cellule d'une nouvelle ligne.
 * saving : un enregistrement est en cours, le brouillon est verrouillé jusqu'à la réponse.
 * keyFailed : la lecture de la clé primaire a échoué (le brouillon ne sera jamais créé).
 */
export function readOnlyReason({ kind, draft, col, value, saving = false, keyFailed = false }) {
  if (kind === 'view') return 'Lecture seule : vue';
  if (kind === 'result') return 'Lecture seule : résultat de requête';
  if (saving) return 'Enregistrement…';
  if (!draft) return keyFailed ? 'Lecture seule : clé primaire indisponible' : 'Lecture seule : chargement de la clé primaire…';
  if (draft.readOnly) return 'Lecture seule : table sans clé primaire';
  if (!draft.canEdit(col, value)) return 'Type non éditable';
  return null;
}

const typeOf = (column) => String(column?.type_name ?? '').toLowerCase();
const isBool = (column, original) => original?.t === 'Bool' || ['bool', 'boolean'].includes(typeOf(column));
const isJson = (column, original) => original?.t === 'Json' || ['json', 'jsonb'].includes(typeOf(column));
const KEEP_TYPE = new Set(['Int', 'Float', 'Decimal', 'Date', 'Time', 'Timestamp', 'Uuid']);

/** Texte du brouillon (null = NULL) → { text, cls } comme formatCell ; booléens '1'/'0' affichés true/false. */
export function draftDisplay(text, column, original) {
  if (text === null) return formatCell({ t: 'Null' });
  if (isBool(column, original) && (text === '1' || text === '0')) return formatCell({ t: 'Bool', v: text === '1' });
  return formatCell({ t: KEEP_TYPE.has(original?.t) ? original.t : 'Text', v: text });
}

/** Texte du brouillon → contenu initial d'un champ d'édition ('' pour NULL / DEFAULT, booléens en true/false). */
export function editorText(text, column, original) {
  if (text === null) return '';
  if (isBool(column, original) && (text === '1' || text === '0')) return text === '1' ? 'true' : 'false';
  return text;
}

/**
 * Le champ d'édition a-t-il changé ? source = texte de départ (null = NULL / DEFAULT), initial = editorText(source),
 * dirty = l'utilisateur a tapé dans le champ. Sur NULL / DEFAULT, un champ vide n'est un changement (→ '') qu'après une frappe.
 */
export function editorChanged(source, initial, value, dirty) {
  if (value !== initial) return true;
  return source === null && dirty;
}

/** Éditeur multiligne pour le JSON et le texte long ou multiligne. */
export function needsTextarea(column, original, text) {
  if (isJson(column, original)) return true;
  return typeof text === 'string' && (text.includes('\n') || text.length > 60);
}

const onlyMeta = (e) => e.metaKey && !e.shiftKey && !e.altKey && !e.ctrlKey;
const noMods = (e) => !e.metaKey && !e.shiftKey && !e.altKey && !e.ctrlKey;
const SHORTCUTS = { s: 'save', z: 'undo', w: 'close', f: 'find', t: 'newQuery', 1: 'showData', 2: 'showStructure' };

/** Raccourci global de l'espace de travail : 'save' | 'undo' | 'close' | 'find' | 'newQuery' | 'showData' | 'showStructure' | null. */
export function shortcut(e) {
  return onlyMeta(e) ? SHORTCUTS[e.key.toLowerCase()] ?? null : null;
}

/** Touche dans la grille focalisée : 'edit' (Entrée) | 'delete' (⌫, Suppr) | 'selectAll' (⌘A) | null. */
export function gridKey(e) {
  if (onlyMeta(e) && e.key.toLowerCase() === 'a') return 'selectAll';
  if (!noMods(e)) return null;
  if (e.key === 'Enter') return 'edit';
  if (e.key === 'Backspace' || e.key === 'Delete') return 'delete';
  return null;
}

/** Action d'un mousedown sur une cellule : 'select' | 'extend' (⇧) | 'edit' (double-clic, e.detail >= 2). */
export function mouseAction(e) {
  if (e.shiftKey) return 'extend';
  return (e.detail ?? 1) >= 2 ? 'edit' : 'select';
}

const NON_TEXT_INPUTS = new Set(['button', 'checkbox', 'radio', 'submit', 'reset', 'range', 'color', 'file']);

/** Champ de saisie (⌘Z y annule la frappe au lieu de jeter le brouillon). */
export function isTextField(el) {
  if (!el) return false;
  if (el.isContentEditable) return true;
  if (el.tagName === 'TEXTAREA' || el.tagName === 'SELECT') return true;
  return el.tagName === 'INPUT' && !NON_TEXT_INPUTS.has(String(el.type).toLowerCase());
}

/**
 * Envoie le brouillon : apply(changes) → Promise ; succès → discard() puis reload().
 * → { ok: true, count } | { ok: false, error } (brouillon conservé).
 */
export async function saveDraft(draft, { apply, reload }) {
  const count = draft?.count ?? 0;
  if (!count) return { ok: true, count: 0 };
  try {
    await apply(draft.toChanges());
  } catch (error) {
    return { ok: false, error };
  }
  draft.discard();
  reload();
  return { ok: true, count };
}

/** Fermer un onglet de requête perd son texte : confirmation seulement s'il n'est pas vide. */
export const queryCloseNeedsConfirm = (text) => text.trim() !== '';

/** Entrées d'onglets → true si une requête ouverte a du texte (il serait perdu à la déconnexion). */
export const disconnectNeedsConfirm = (entries) =>
  entries.some((entry) => entry.kind === 'query' && queryCloseNeedsConfirm(entry.text()));

/** Avant une action qui perdrait le brouillon : confirm(count) → true pour jeter. → true si l'action peut continuer. */
export async function guardDraft(draft, confirm) {
  if (!draft?.count) return true;
  if (!(await confirm(draft.count))) return false;
  draft.discard();
  return true;
}
