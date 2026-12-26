import test from 'node:test';
import assert from 'node:assert/strict';
import { pickDatabase, groupObjects, functionKey, functionLabel } from '../js/sidebar-model.js';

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

test('groupObjects : section Fonctions après Tables et Vues', () => {
  const r = groupObjects([
    { schema: 'main', name: 'f', kind: 'function' }, { schema: 'main', name: 'v', kind: 'view' },
    { schema: 'main', name: 't', kind: 'table' }], '');
  assert.deepEqual(r.map((s) => s.heading), ['Tables', 'Vues', 'Fonctions']);
});

test('groupObjects : plusieurs schémas, fonctions triées après les vues', () => {
  const r = groupObjects([
    { schema: 'public', name: 'a_fn', kind: 'function' }, { schema: 'public', name: 'v', kind: 'view' },
    { schema: 'public', name: 'z', kind: 'table' }, { schema: 'billing', name: 'i', kind: 'table' }], '');
  assert.deepEqual(r[1].items.map((o) => o.name), ['z', 'v', 'a_fn']);
});

test('groupObjects : surcharges gardées et recherche sur le nom', () => {
  const objs = [
    { schema: 'public', name: 'add_one', kind: 'function', detail: 'i integer' },
    { schema: 'public', name: 'add_one', kind: 'function', detail: 't text' },
    { schema: 'public', name: 'other', kind: 'function', detail: '' }];
  assert.equal(groupObjects(objs, 'add_one')[0].items.length, 2);
  assert.equal(groupObjects(objs, '')[0].items.length, 3);
});

test('functionKey distingue les surcharges', () => {
  assert.notEqual(functionKey('db', { schema: 'public', name: 'f', detail: 'i integer' }),
    functionKey('db', { schema: 'public', name: 'f', detail: 't text' }));
  assert.equal(functionKey('db', { schema: null, name: 'p' }), 'fn:db::p()');
  assert.equal(functionKey('db', { schema: 'public', name: 'f', detail: 'i integer' }), 'fn:db:public:f(i integer)');
});

test('functionLabel : PG avec arguments, PG sans argument, MySQL FUNCTION / PROCEDURE, table', () => {
  assert.equal(functionLabel({ kind: 'function', schema: 'public', name: 'f', detail: 'i integer' }), 'f(i integer)');
  assert.equal(functionLabel({ kind: 'function', schema: 'public', name: 'f', detail: '' }), 'f()');
  assert.equal(functionLabel({ kind: 'function', schema: null, name: 'my_fn', detail: 'FUNCTION' }), 'my_fn');
  assert.equal(functionLabel({ kind: 'function', schema: null, name: 'p', detail: 'PROCEDURE' }), 'p');
  assert.equal(functionLabel({ kind: 'table', schema: 'public', name: 't' }), 't');
});
