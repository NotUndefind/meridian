import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createTabs } from '../js/tabs-model.js';

const abc = () => {
  const t = createTabs();
  for (const key of ['a', 'b', 'c']) t.open({ key, title: key.toUpperCase(), kind: 'table' });
  return t;
};

test('ouvrir active l\'onglet ; même key → onglet réutilisé', () => {
  const t = abc();
  assert.equal(t.active.key, 'c');
  t.open({ key: 'a', title: 'A', kind: 'table' });
  assert.deepEqual(t.list.map((x) => x.key), ['a', 'b', 'c']);
  assert.equal(t.active.key, 'a');
});

test('fermer un onglet active le voisin de droite', () => {
  const t = abc();
  t.activate('b');
  t.close('b');
  assert.deepEqual(t.list.map((x) => x.key), ['a', 'c']);
  assert.equal(t.active.key, 'c');
});

test('fermer le dernier onglet actif active le voisin de gauche, puis plus rien', () => {
  const t = abc();
  t.close('c');
  assert.equal(t.active.key, 'b');
  t.close('b');
  t.close('a');
  assert.equal(t.active, null);
  assert.deepEqual(t.list, []);
});

test('fermer un onglet inactif garde l\'onglet actif', () => {
  const t = abc();
  t.activate('a');
  t.close('b');
  assert.equal(t.active.key, 'a');
});

test('onChange est appelé à chaque modification', () => {
  const t = createTabs();
  let n = 0;
  t.onChange(() => n++);
  t.open({ key: 'a', title: 'A', kind: 'table' });
  t.activate('a');
  t.close('a');
  t.close('inconnu');
  assert.equal(n, 3);
});
