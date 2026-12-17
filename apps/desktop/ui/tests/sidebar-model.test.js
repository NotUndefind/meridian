import test from 'node:test';
import assert from 'node:assert/strict';
import { pickDatabase, groupObjects } from '../js/sidebar-model.js';

test('pickDatabase', () => {
  assert.equal(pickDatabase(['a', 'shop'], 'shop'), 'shop');
  assert.equal(pickDatabase(['a', 'b'], 'absent'), 'a');
  assert.equal(pickDatabase(['a', 'b'], null), 'a');
  assert.equal(pickDatabase([], null), null);
});

test('un seul schéma → sections par type', () => {
  const r = groupObjects([{ schema: 'main', name: 'v', kind: 'view' }, { schema: 'main', name: 't', kind: 'table' }], '');
  assert.deepEqual(r.map((s) => s.heading), ['Tables', 'Vues']);
});

test('schéma null (MySQL) → sections par type', () => {
  const r = groupObjects([{ schema: null, name: 't', kind: 'table' }], '');
  assert.deepEqual(r.map((s) => s.heading), ['Tables']);
});

test('plusieurs schémas → sections par schéma, tables avant vues', () => {
  const r = groupObjects([{ schema: 'public', name: 'v', kind: 'view' }, { schema: 'public', name: 'b', kind: 'table' },
    { schema: 'billing', name: 'i', kind: 'table' }], '');
  assert.deepEqual(r.map((s) => s.heading), ['billing', 'public']);
  assert.deepEqual(r[1].items.map((o) => o.name), ['b', 'v']);
});

test('la recherche filtre et omet les sections vides', () => {
  const r = groupObjects([{ schema: 'public', name: 'users', kind: 'table' },
    { schema: 'billing', name: 'Invoices', kind: 'table' }], 'inv');
  assert.deepEqual(r.map((s) => s.heading), ['billing']);
  assert.deepEqual(groupObjects([{ schema: 'main', name: 't', kind: 'table' }], 'zzz'), []);
});
