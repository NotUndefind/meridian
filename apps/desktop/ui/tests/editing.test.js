import test from 'node:test';
import assert from 'node:assert/strict';
import {
  changesLabel, statusText, savedText, discardText, displayRow, tableRect, rowsInRect,
  readOnlyReason, draftDisplay, editorText, editorChanged, needsTextarea, sameColumns, shortcut, gridKey, isTextField, saveDraft, guardDraft,
  queryCloseNeedsConfirm, disconnectNeedsConfirm,
} from '../js/editing.js';
import { createDraft } from '../js/draft-model.js';

const columns = [
  { name: 'id', type_name: 'int8', editable: true },
  { name: 'n', type_name: 'text', editable: true },
  { name: 'b', type_name: 'bool', editable: true },
  { name: 'ro', type_name: 'text', editable: false },
];
const I = (v) => ({ t: 'Int', v });
const T = (v) => ({ t: 'Text', v });
const row = (id) => [I(id), T('a'), { t: 'Bool', v: true }, T('x')];
const key = (k, mods = {}) => ({ key: k, metaKey: false, shiftKey: false, altKey: false, ctrlKey: false, ...mods });

test('libellés au singulier et au pluriel', () => {
  assert.equal(changesLabel(1), '1 modification');
  assert.equal(changesLabel(4), '4 modifications');
  assert.equal(statusText(4), '4 modifications · ⌘S valider');
  assert.equal(savedText(1), '1 modification enregistrée');
  assert.equal(savedText(3), '3 modifications enregistrées');
  assert.equal(discardText(1), '1 modification non enregistrée sera perdue.');
  assert.equal(discardText(2), '2 modifications non enregistrées seront perdues.');
});

test('displayRow : nouvelles lignes en tête, puis lignes de la table décalées', () => {
  const news = [{ id: 7, texts: new Map() }, { id: 3, texts: new Map() }];
  assert.deepEqual(displayRow(0, news), { kind: 'new', id: 7, texts: news[0].texts });
  assert.deepEqual(displayRow(1, news), { kind: 'new', id: 3, texts: news[1].texts });
  assert.deepEqual(displayRow(2, news), { kind: 'row', index: 0 });
  assert.deepEqual(displayRow(5, []), { kind: 'row', index: 5 });
});

test('tableRect : ignore les nouvelles lignes et ramène aux indices de la table', () => {
  assert.equal(tableRect(null, 2), null);
  assert.equal(tableRect({ top: 0, bottom: 1, left: 0, right: 1 }, 2), null);
  assert.deepEqual(tableRect({ top: 1, bottom: 4, left: 0, right: 2 }, 2), { top: 0, bottom: 2, left: 0, right: 2 });
  assert.deepEqual(tableRect({ top: 3, bottom: 3, left: 1, right: 1 }, 0), { top: 3, bottom: 3, left: 1, right: 1 });
});

test('rowsInRect : cibles des lignes du rectangle, lignes non chargées sautées', () => {
  const news = [{ id: 1, texts: new Map() }];
  const rows = [row('10'), undefined, row('12')];
  const { targets: got, complete } = rowsInRect({ top: 0, bottom: 3, left: 0, right: 0 }, news, (i) => rows[i]);
  assert.deepEqual(got.map((t) => t.kind), ['new', 'row', 'row']);
  assert.equal(got[0].id, 1);
  assert.equal(got[1].values, rows[0]);
  assert.equal(got[2].values, rows[2]);
  assert.equal(complete, false); // la ligne 1 de la table n'est pas chargée
  assert.deepEqual(rowsInRect(null, news, () => undefined), { targets: [], complete: true });
});

test('rowsInRect : boucle bornée aux lignes atteintes (⌘A sur une très grosse table)', () => {
  const rows = [row('10'), row('11')];
  let calls = 0;
  const rowAt = (i) => { calls++; return rows[i]; };
  const { targets, complete } = rowsInRect({ top: 0, bottom: 4_999_999, left: 0, right: 0 }, [], rowAt, 2);
  assert.equal(targets.length, 2);
  assert.equal(complete, false);
  assert.ok(calls <= 2, `rowAt appelé ${calls} fois`);
  assert.equal(rowsInRect({ top: 0, bottom: 1, left: 0, right: 0 }, [], rowAt, 2).complete, true);
});

test('sameColumns : compare les noms des colonnes', () => {
  const a = [{ name: 'id' }, { name: 'n' }];
  assert.equal(sameColumns(a, [{ name: 'id', type_name: 'int' }, { name: 'n' }]), true);
  assert.equal(sameColumns(a, [{ name: 'id' }]), false);
  assert.equal(sameColumns(a, [{ name: 'id' }, { name: 'm' }]), false);
  assert.equal(sameColumns(a, [{ name: 'n' }, { name: 'id' }]), false);
});

test('readOnlyReason', () => {
  const d = createDraft({ columns, primaryKey: ['id'] });
  const ro = createDraft({ columns, primaryKey: [] });
  assert.equal(readOnlyReason({ kind: 'view', draft: ro, col: 1, value: T('a') }), 'Lecture seule : vue');
  assert.equal(readOnlyReason({ kind: 'result', draft: null, col: 1, value: T('a') }), 'Lecture seule : résultat de requête');
  assert.equal(readOnlyReason({ kind: 'table', draft: ro, col: 1, value: T('a') }), 'Lecture seule : table sans clé primaire');
  assert.equal(readOnlyReason({ kind: 'table', draft: d, col: 3, value: T('x') }), 'Type non éditable');
  assert.equal(readOnlyReason({ kind: 'table', draft: d, col: 1, value: { t: 'Bytes', v: { len: 1 } } }), 'Type non éditable');
  assert.equal(readOnlyReason({ kind: 'table', draft: d, col: 1, value: T('a') }), null);
  assert.equal(readOnlyReason({ kind: 'table', draft: d, col: 1, value: undefined }), null); // nouvelle ligne
  assert.match(readOnlyReason({ kind: 'table', draft: null, col: 1 }), /chargement/i);
  assert.equal(readOnlyReason({ kind: 'table', draft: null, col: 1, keyFailed: true }), 'Lecture seule : clé primaire indisponible');
});

test('draftDisplay : NULL, booléens lisibles, nombres alignés', () => {
  assert.deepEqual(draftDisplay(null, columns[1], T('a')), { text: 'NULL', cls: 'null' });
  assert.deepEqual(draftDisplay('1', columns[2], { t: 'Bool', v: false }), { text: 'true', cls: 'bool' });
  assert.deepEqual(draftDisplay('0', columns[2], undefined), { text: 'false', cls: 'bool' });
  assert.deepEqual(draftDisplay('42', columns[0], I('1')), { text: '42', cls: 'num' });
  assert.deepEqual(draftDisplay('{"a":1}', { name: 'j', type_name: 'jsonb' }, { t: 'Json', v: {} }), { text: '{"a":1}', cls: '' });
  assert.deepEqual(draftDisplay('', columns[1], T('a')), { text: '', cls: '' });
});

test('needsTextarea : JSON ou texte long / multiligne', () => {
  assert.equal(needsTextarea(columns[1], { t: 'Json', v: {} }, '{}'), true);
  assert.equal(needsTextarea({ name: 'j', type_name: 'json' }, undefined, ''), true);
  assert.equal(needsTextarea(columns[1], T('a'), 'a\nb'), true);
  assert.equal(needsTextarea(columns[1], T('a'), 'x'.repeat(61)), true);
  assert.equal(needsTextarea(columns[1], T('a'), 'court'), false);
  assert.equal(needsTextarea(columns[1], T('a'), null), false);
});

test('shortcut : ⌘S, ⌘Z, ⌘W, ⌘F seulement sans autre modificateur', () => {
  assert.equal(shortcut(key('s', { metaKey: true })), 'save');
  assert.equal(shortcut(key('S', { metaKey: true })), 'save');
  assert.equal(shortcut(key('z', { metaKey: true })), 'undo');
  assert.equal(shortcut(key('z', { metaKey: true, shiftKey: true })), null);
  assert.equal(shortcut(key('w', { metaKey: true })), 'close');
  assert.equal(shortcut(key('f', { metaKey: true })), 'find');
  assert.equal(shortcut(key('t', { metaKey: true })), 'newQuery');
  assert.equal(shortcut(key('t', { metaKey: true, shiftKey: true })), null);
  assert.equal(shortcut(key('s')), null);
  assert.equal(shortcut(key('s', { metaKey: true, altKey: true })), null);
});

test('gridKey : Entrée, ⌫/Suppr, ⌘A', () => {
  assert.equal(gridKey(key('Enter')), 'edit');
  assert.equal(gridKey(key('Backspace')), 'delete');
  assert.equal(gridKey(key('Delete')), 'delete');
  assert.equal(gridKey(key('a', { metaKey: true })), 'selectAll');
  assert.equal(gridKey(key('Enter', { shiftKey: true })), null);
  assert.equal(gridKey(key('Backspace', { metaKey: true })), null);
  assert.equal(gridKey(key('x')), null);
});

test('isTextField', () => {
  assert.equal(isTextField(null), false);
  assert.equal(isTextField({ tagName: 'INPUT', type: 'text' }), true);
  assert.equal(isTextField({ tagName: 'INPUT', type: 'checkbox' }), false);
  assert.equal(isTextField({ tagName: 'TEXTAREA' }), true);
  assert.equal(isTextField({ tagName: 'SELECT' }), true);
  assert.equal(isTextField({ tagName: 'DIV', isContentEditable: true }), true);
  assert.equal(isTextField({ tagName: 'DIV' }), false);
});

test('saveDraft : succès → brouillon vidé et rechargement', async () => {
  const d = createDraft({ columns, primaryKey: ['id'] });
  d.setCell(row('1'), 1, 'b');
  d.addRow();
  let sent = null; let reloaded = 0;
  const res = await saveDraft(d, { apply: async (changes) => { sent = changes; }, reload: () => { reloaded++; } });
  assert.deepEqual(res, { ok: true, count: 2 });
  assert.equal(sent.length, 2);
  assert.equal(d.count, 0);
  assert.equal(reloaded, 1);
});

test('saveDraft : échec → brouillon conservé, pas de rechargement', async () => {
  const d = createDraft({ columns, primaryKey: ['id'] });
  d.setCell(row('1'), 0, 'abc');
  let reloaded = 0;
  const err = { code: 'db', message: 'invalid input syntax' };
  const res = await saveDraft(d, { apply: async () => { throw err; }, reload: () => { reloaded++; } });
  assert.deepEqual(res, { ok: false, error: err });
  assert.equal(d.count, 1);
  assert.equal(reloaded, 0);
});

test('saveDraft : brouillon vide → rien n\'est envoyé', async () => {
  const d = createDraft({ columns, primaryKey: ['id'] });
  let called = false;
  const res = await saveDraft(d, { apply: async () => { called = true; }, reload: () => {} });
  assert.deepEqual(res, { ok: true, count: 0 });
  assert.equal(called, false);
  assert.deepEqual(await saveDraft(null, { apply: async () => {}, reload: () => {} }), { ok: true, count: 0 });
});

test('guardDraft : demande seulement si des modifications existent', async () => {
  const d = createDraft({ columns, primaryKey: ['id'] });
  let asked = 0;
  assert.equal(await guardDraft(d, async () => { asked++; return false; }), true);
  assert.equal(await guardDraft(null, async () => { asked++; return false; }), true);
  assert.equal(asked, 0);
  d.addRow();
  assert.equal(await guardDraft(d, async (n) => { assert.equal(n, 1); return false; }), false);
  assert.equal(d.count, 1);
  assert.equal(await guardDraft(d, async () => true), true);
  assert.equal(d.count, 0);
});

test('editorText : NULL vide, booléens en true/false', () => {
  assert.equal(editorText(null, columns[1], T('a')), '');
  assert.equal(editorText('1', columns[2], { t: 'Bool', v: false }), 'true');
  assert.equal(editorText('false', columns[2], { t: 'Bool', v: false }), 'false');
  assert.equal(editorText('0', columns[0], I('1')), '0');
  assert.equal(editorText('abc', columns[1], T('a')), 'abc');
});

test('readOnlyReason : brouillon verrouillé pendant l\'enregistrement', () => {
  const d = createDraft({ columns, primaryKey: ['id'] });
  assert.equal(readOnlyReason({ kind: 'table', draft: d, col: 1, value: T('a'), saving: true }), 'Enregistrement…');
  assert.equal(readOnlyReason({ kind: 'table', draft: d, col: 1, value: undefined, saving: true }), 'Enregistrement…');
  assert.equal(readOnlyReason({ kind: 'table', draft: d, col: 1, value: T('a'), saving: false }), null);
  // Une vue reste une vue.
  assert.equal(readOnlyReason({ kind: 'view', draft: d, col: 1, saving: true }), 'Lecture seule : vue');
});

test('editorChanged : une chaîne vide saisie dans une cellule NULL / DEFAULT est un changement', () => {
  // cellule NULL / DEFAULT (source null) : vide sans frappe = inchangé, vide après frappe = ''
  assert.equal(editorChanged(null, '', '', false), false);
  assert.equal(editorChanged(null, '', '', true), true);
  assert.equal(editorChanged(null, '', 'a', true), true);
  // cellule avec valeur : seule la valeur compte
  assert.equal(editorChanged('a', 'a', 'a', true), false);
  assert.equal(editorChanged('a', 'a', '', true), true);
  assert.equal(editorChanged('', '', '', true), false);
  assert.equal(editorChanged('1', 'true', 'true', false), false);
});

test('mouseAction : clic simple, ⇧-clic, double-clic', async () => {
  const { mouseAction } = await import('../js/editing.js');
  assert.equal(mouseAction({ detail: 1, shiftKey: false }), 'select');
  assert.equal(mouseAction({ detail: 1, shiftKey: true }), 'extend');
  assert.equal(mouseAction({ detail: 2, shiftKey: false }), 'edit');
  assert.equal(mouseAction({ detail: 3, shiftKey: false }), 'edit');
  assert.equal(mouseAction({ detail: 2, shiftKey: true }), 'extend');
  assert.equal(mouseAction({ shiftKey: false }), 'select');
});

test('queryCloseNeedsConfirm : texte non vide seulement', () => {
  assert.equal(queryCloseNeedsConfirm(''), false);
  assert.equal(queryCloseNeedsConfirm('  \n\t '), false);
  assert.equal(queryCloseNeedsConfirm(' SELECT 1 '), true);
});

test('disconnectNeedsConfirm : au moins un onglet de requête non vide', () => {
  const q = (text) => ({ kind: 'query', text: () => text });
  const grid = { kind: 'table', draft: null };
  assert.equal(disconnectNeedsConfirm([]), false);
  assert.equal(disconnectNeedsConfirm([grid, q(''), q('  \n')]), false);
  assert.equal(disconnectNeedsConfirm([grid, q(''), q(' SELECT 1 ')]), true);
});

test('shortcut : ⌘1 Données, ⌘2 Structure', () => {
  assert.equal(shortcut(key('1', { metaKey: true })), 'showData');
  assert.equal(shortcut(key('2', { metaKey: true })), 'showStructure');
  assert.equal(shortcut(key('2', { metaKey: true, shiftKey: true })), null);
});
