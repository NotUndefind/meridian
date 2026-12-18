import test from 'node:test';
import assert from 'node:assert/strict';
import { extractSelection, selectionText, COPY_FORMATS } from '../js/selection-copy.js';

const cols = [{ name: 'id' }, { name: 'a' }, { name: 'b' }];
const I = (v) => ({ t: 'Int', v });
const T = (v) => ({ t: 'Text', v });
const data = [[I('1'), T('x'), T('y')], [I('2'), T('z'), T('w')], [I('3'), T('u'), T('v')]];
const rowAt = (i) => data[i];

test('extrait le rectangle des lignes chargées', () => {
  const sel = extractSelection({ top: 1, left: 1, bottom: 2, right: 2 }, cols, rowAt);
  assert.deepEqual(sel, { columns: [cols[1], cols[2]], rows: [[T('z'), T('w')], [T('u'), T('v')]], complete: true });
});

test('ligne non chargée dans le rectangle → incomplete, sans lignes', () => {
  const sparse = (i) => (i === 1 ? undefined : data[i]);
  const sel = extractSelection({ top: 0, left: 0, bottom: 2, right: 0 }, cols, sparse);
  assert.equal(sel.complete, false);
  assert.deepEqual(sel.rows, []);
});

test('rectangle au-delà des colonnes : borné', () => {
  const sel = extractSelection({ top: 0, left: 2, bottom: 0, right: 9 }, cols, rowAt);
  assert.deepEqual(sel.columns, [cols[2]]);
  assert.deepEqual(sel.rows, [[T('y')]]);
});

test('pas de sélection ou pas de colonnes → null', () => {
  assert.equal(extractSelection(null, cols, rowAt), null);
  assert.equal(extractSelection({ top: 0, left: 0, bottom: 0, right: 0 }, [], rowAt), null);
});

test('selectionText : chaque format', () => {
  const sel = extractSelection({ top: 0, left: 0, bottom: 0, right: 1 }, cols, rowAt);
  const ctx = { engine: 'postgres', table: { database: 'd', schema: 'public', name: 't' } };
  assert.equal(selectionText('tsv', sel, ctx), '1\tx');
  assert.equal(selectionText('csv', sel, ctx), 'id,a\r\n1,x');
  assert.equal(selectionText('json', sel, ctx), JSON.stringify([{ id: 1, a: 'x' }], null, 2));
  assert.equal(selectionText('insert', sel, ctx), `INSERT INTO "public"."t" ("id", "a") VALUES (1, 'x');`);
  assert.deepEqual(COPY_FORMATS.map((f) => f.format), ['tsv', 'csv', 'json', 'insert']);
});

test('selectionText : erreur de toInsertSQL propagée', () => {
  const sel = { columns: [cols[0]], rows: [[{ t: 'Bytes', v: { len: 1 } }]], complete: true };
  assert.throws(() => selectionText('insert', sel, { engine: 'sqlite', table: { name: 't' } }), /Binaire/);
});
