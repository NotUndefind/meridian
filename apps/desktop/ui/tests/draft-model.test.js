import test from 'node:test';
import assert from 'node:assert/strict';
import { createDraft, normalizeInput, valueToText } from '../js/draft-model.js';

const columns = [
  { name: 'id', type_name: 'int8', editable: true },
  { name: 'n', type_name: 'text', editable: true },
  { name: 'b', type_name: 'bool', editable: true },
  { name: 'blob', type_name: 'bytea', editable: true },
  { name: 'ro', type_name: 'text', editable: false },
];
const I = (v) => ({ t: 'Int', v });
const T = (v) => ({ t: 'Text', v });
const mkRow = (id, n = 'a', b = true) => [I(id), T(n), { t: 'Bool', v: b }, { t: 'Bytes', len: 2, preview_hex: '00' }, T('x')];
const mk = () => createDraft({ columns, primaryKey: ['id'] });

test('valueToText', () => {
  assert.equal(valueToText({ t: 'Null' }), null);
  assert.equal(valueToText(I('5')), '5');
  assert.equal(valueToText({ t: 'Bool', v: false }), 'false');
  assert.equal(valueToText({ t: 'Float', v: 1.5 }), '1.5');
  assert.equal(valueToText({ t: 'Json', v: { a: 1 } }), '{"a":1}');
});

test('vider une cellule texte donne \'\'', () => {
  const d = mk(); const row = mkRow('1');
  d.setCell(row, 1, '');
  assert.deepEqual(d.toChanges()[0].set, [{ column: 'n', value: '' }]);
});

test('Mettre à NULL envoie null', () => {
  const d = mk(); const row = mkRow('1');
  d.setCell(row, 1, null);
  assert.deepEqual(d.toChanges()[0].set, [{ column: 'n', value: null }]);
});

test('revenir à la valeur d\'origine retire l\'édition', () => {
  const d = mk(); const row = mkRow('1');
  d.setCell(row, 1, 'z');
  assert.equal(d.count, 1);
  d.setCell(row, 1, 'a');
  assert.equal(d.count, 0);
  assert.deepEqual(d.toChanges(), []);
});

test('revenir à l\'origine booléenne (1 pour true) retire l\'édition', () => {
  const d = mk(); const row = mkRow('1', 'a', true);
  d.setCell(row, 2, '0');
  assert.equal(d.count, 1);
  d.setCell(row, 2, '1');
  assert.equal(d.count, 0);
});

test('origine NULL : null retire l\'édition', () => {
  const d = mk(); const row = mkRow('1'); row[1] = { t: 'Null' };
  d.setCell(row, 1, '');
  assert.equal(d.count, 1);
  d.setCell(row, 1, null);
  assert.equal(d.count, 0);
});

test('clé Int envoyée telle quelle (chaîne)', () => {
  const d = mk(); const row = mkRow('9007199254740993');
  d.setCell(row, 1, 'q');
  assert.deepEqual(d.toChanges()[0].key, [{ column: 'id', value: { t: 'Int', v: '9007199254740993' } }]);
  assert.equal(d.keyOf(row), '["9007199254740993"]');
});

test('ordre : suppressions, modifications, insertions', () => {
  const d = mk();
  const r1 = mkRow('1'); const r2 = mkRow('2'); const r3 = mkRow('3');
  d.setCell(r1, 1, 'u');
  d.toggleDelete(r2);
  const id = d.addRow({ 1: 'new' });
  d.setCell(r3, 1, 'v');
  assert.equal(id, d.newRows[0].id);
  assert.deepEqual(d.toChanges().map((c) => c.kind), ['delete', 'update', 'update', 'insert']);
  assert.equal(d.count, 4);
});

test('supprimer une ligne modifiée ne garde que le Delete', () => {
  const d = mk(); const row = mkRow('1');
  d.setCell(row, 1, 'u');
  d.toggleDelete(row);
  assert.equal(d.isDeleted(row), true);
  assert.deepEqual(d.toChanges().map((c) => c.kind), ['delete']);
  assert.equal(d.count, 1);
  d.toggleDelete(row);
  assert.deepEqual(d.toChanges().map((c) => c.kind), ['update']);
});

test('dupliquer omet la clé primaire', () => {
  const d = mk();
  d.duplicate(mkRow('1', 'abc'));
  const ins = d.toChanges()[0];
  assert.equal(ins.kind, 'insert');
  assert.ok(!ins.values.some((v) => v.column === 'id'));
  assert.deepEqual(ins.values.find((v) => v.column === 'n'), { column: 'n', value: 'abc' });
});

test('dupliquer omet colonnes non éditables et binaires, booléens en 1/0, NULL en null', () => {
  const d = mk();
  const row = mkRow('1', 'abc', true); row[1] = { t: 'Null' };
  d.duplicate(row);
  const cols = d.toChanges()[0].values;
  assert.deepEqual(cols, [{ column: 'n', value: null }, { column: 'b', value: '1' }]);
  const d2 = mk(); d2.duplicate(mkRow('1', 'a', false));
  assert.equal(d2.toChanges()[0].values.find((v) => v.column === 'b').value, '0');
});

test('nouvelle ligne sans saisie → Insert sans colonne', () => {
  const d = mk(); d.addRow();
  assert.deepEqual(d.toChanges(), [{ kind: 'insert', values: [] }]);
});

test('setNewCell, removeNew, newRows en tête', () => {
  const d = mk();
  const a = d.addRow(); const b = d.addRow();
  assert.deepEqual(d.newRows.map((r) => r.id), [b, a]);
  d.setNewCell(a, 1, null);
  // Ordre d'affichage : b (récent) puis a ; les inserts suivent cet ordre.
  const inserts = d.toChanges().filter((c) => c.kind === 'insert');
  assert.deepEqual(inserts.map((c) => c.values), [[], [{ column: 'n', value: null }]]);
  assert.equal(d.newRows[1].texts.get(1), null);
  d.removeNew(b);
  assert.equal(d.count, 1);
});

test('lecture seule sans clé primaire, binaire non éditable', () => {
  const ro = createDraft({ columns, primaryKey: [] });
  assert.equal(ro.readOnly, true);
  assert.equal(ro.canEdit(1, T('a')), false);
  const d = mk();
  assert.equal(d.readOnly, false);
  assert.equal(d.canEdit(1, T('a')), true);
  assert.equal(d.canEdit(3, { t: 'Bytes', len: 1, preview_hex: '00' }), false);
  assert.equal(d.canEdit(4, T('x')), false);
});

test('cell, discard, onChange', () => {
  const d = mk(); const row = mkRow('1');
  let calls = 0; d.onChange(() => calls++);
  assert.deepEqual(d.cell(row, 1), { edited: false, text: 'a' });
  d.setCell(row, 1, 'z');
  assert.deepEqual(d.cell(row, 1), { edited: true, text: 'z' });
  d.discard();
  assert.equal(d.count, 0);
  assert.ok(calls >= 2);
});

test('normalizeInput booléen et JSON', () => {
  const boolCol = { name: 'b', type_name: 'bool' };
  const jsonCol = { name: 'j', type_name: 'jsonb' };
  assert.deepEqual(normalizeInput(boolCol, { t: 'Bool', v: true }, 'Non'), { ok: true, text: '0' });
  assert.deepEqual(normalizeInput(boolCol, { t: 'Bool', v: true }, 'T'), { ok: true, text: '1' });
  assert.deepEqual(normalizeInput(boolCol, { t: 'Bool', v: true }, 'peut-être'), { ok: false, error: 'Valeur booléenne attendue' });
  assert.equal(normalizeInput(jsonCol, { t: 'Json', v: {} }, '{a').ok, false);
  assert.equal(normalizeInput(jsonCol, { t: 'Json', v: {} }, '{a').error, 'JSON invalide');
  assert.equal(normalizeInput(jsonCol, { t: 'Json', v: {} }, '{"a":1}').ok, true);
  assert.deepEqual(normalizeInput(boolCol, { t: 'Bool', v: true }, null), { ok: true, text: null });
});

test('onChange renvoie une fonction de désabonnement', () => {
  const d = mk();
  let calls = 0;
  const off = d.onChange(() => { calls++; });
  d.addRow();
  off();
  d.addRow();
  assert.equal(calls, 1);
});
