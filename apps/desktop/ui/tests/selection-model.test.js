import test from 'node:test';
import assert from 'node:assert/strict';
import { createSelection } from '../js/selection-model.js';

test('rectangle quel que soit le sens', () => {
  const sel = createSelection();
  sel.select(5, 3);
  sel.extend(2, 1);
  assert.deepEqual(sel.rect, { top: 2, left: 1, bottom: 5, right: 3 });
  assert.equal(sel.anchorRow, 5);
});

test('vide au départ, has() suit le rectangle', () => {
  const sel = createSelection();
  assert.equal(sel.rect, null);
  assert.equal(sel.has(0, 0), false);
  sel.select(1, 1);
  sel.extend(2, 2);
  assert.equal(sel.has(2, 1), true);
  assert.equal(sel.has(3, 1), false);
});

test('extend sans sélection sélectionne la cellule', () => {
  const sel = createSelection();
  sel.extend(2, 3);
  assert.deepEqual(sel.rect, { top: 2, left: 3, bottom: 2, right: 3 });
});

test('selectAll et clear', () => {
  const sel = createSelection();
  sel.selectAll(4, 3);
  assert.deepEqual(sel.rect, { top: 0, left: 0, bottom: 3, right: 2 });
  sel.clear();
  assert.equal(sel.rect, null);
  assert.equal(sel.anchorRow, null);
  sel.selectAll(0, 3);
  assert.equal(sel.rect, null);
});

test('onChange notifie et se désabonne', () => {
  const sel = createSelection();
  let n = 0;
  const off = sel.onChange(() => n++);
  sel.select(0, 0);
  sel.extend(1, 1);
  sel.clear();
  assert.equal(n, 3);
  off();
  sel.select(0, 0);
  assert.equal(n, 3);
});
