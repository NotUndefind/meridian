import { test } from 'node:test';
import assert from 'node:assert/strict';
import { compareValues, createResultModel } from '../js/result-model.js';

const I = (v) => ({ t: 'Int', v }); const N = { t: 'Null' }; const T = (v) => ({ t: 'Text', v });

test('compareValues : entiers au-delà de 2^53, NULL en dernier, texte', () => {
  assert.ok(compareValues(I('9007199254740993'), I('9007199254740992')) > 0);
  assert.ok(compareValues(N, I('1')) > 0);
  assert.ok(compareValues(I('1'), N) < 0);
  assert.equal(compareValues(N, N), 0);
  assert.ok(compareValues(T('b'), T('a')) > 0);
  assert.ok(compareValues({ t: 'Decimal', v: '10.5' }, { t: 'Decimal', v: '9' }) > 0);
  assert.ok(compareValues({ t: 'Decimal', v: '-1.5' }, { t: 'Decimal', v: '-1.25' }) < 0);
  assert.ok(compareValues({ t: 'Float', v: 2.5 }, { t: 'Float', v: 10 }) < 0);
});

test('compareValues : NULL distinct de la chaîne vide', () => {
  assert.ok(compareValues(T(''), N) < 0);
});

test('createResultModel sert les lignes et trie localement', async () => {
  const result = { columns: [{ name: 'n', type_name: 'int', editable: false, kind: 'number' }], rows: [[I('2')], [N], [I('1')]], total_rows: 3, affected: null, elapsed_ms: 0 };
  const m = createResultModel(result);
  await m.ensureRange(0, 2);
  assert.equal(m.rowCount, 3);
  assert.deepEqual([0, 1, 2].map((i) => m.rowAt(i)[0]), [I('2'), N, I('1')]);
  m.toggleSort('n');
  await m.ensureRange(0, 2);
  assert.deepEqual([0, 1, 2].map((i) => m.rowAt(i)[0]), [I('1'), I('2'), N]);
  m.toggleSort('n');
  await m.ensureRange(0, 2);
  assert.deepEqual([0, 1, 2].map((i) => m.rowAt(i)[0]), [N, I('2'), I('1')]);
  assert.deepEqual(result.rows.map((r) => r[0]), [I('2'), N, I('1')], 'les lignes source ne sont pas modifiées');
});

test('createResultModel : comptage exact = result.rows.length (pas total_rows)', async () => {
  const result = { columns: [{ name: 'n' }], rows: [[I('1')], [I('2')]], total_rows: 50, affected: null, elapsed_ms: 0 };
  const m = createResultModel(result);
  await m.ensureRange(0, 1);
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(m.total, 2);
  assert.equal(m.totalEstimated, false);
  assert.equal(m.rowCount, 2);
});

test('createResultModel : tri par indice de colonne (noms en double)', async () => {
  const col = { name: 'id', type_name: 'int', editable: false, kind: 'number' };
  const result = { columns: [col, col], rows: [[I('1'), I('9')], [I('2'), I('5')]], total_rows: 2, affected: null, elapsed_ms: 0 };
  const m = createResultModel(result);
  assert.equal(m.sortKey(col, 1), 1);
  m.toggleSort(m.sortKey(col, 1));
  await m.ensureRange(0, 1);
  assert.deepEqual([0, 1].map((i) => m.rowAt(i)[1]), [I('5'), I('9')]);
  assert.deepEqual(m.sort, [{ column: 1, descending: false }]);
});
