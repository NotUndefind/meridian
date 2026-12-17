import { test } from 'node:test';
import assert from 'node:assert/strict';
import { groupConnections } from '../js/connections-model.js';

test('groupe et trie, sans-groupe en dernier', () => {
  const r = groupConnections(
    [{ id: '1', name: 'zeta', group_id: null }, { id: '2', name: 'Alpha', group_id: 'g' }, { id: '3', name: 'beta', group_id: 'g' }],
    [{ id: 'g', name: 'Prod' }, { id: 'h', name: 'Archives' }]);
  assert.deepEqual(r.map((s) => s.group?.name ?? null), ['Archives', 'Prod', null]);
  assert.deepEqual(r[1].connections.map((c) => c.name), ['Alpha', 'beta']);
});

test('connexion dont le groupe a disparu → sans groupe', () => {
  const r = groupConnections(
    [{ id: '1', name: 'orpheline', group_id: 'x' }, { id: '2', name: 'Locale', group_id: null }, { id: '3', name: 'prod-db', group_id: 'g' }],
    [{ id: 'g', name: 'Prod' }]);
  assert.deepEqual(r.map((s) => s.group?.name ?? null), ['Prod', null]);
  assert.deepEqual(r[1].connections.map((c) => c.id), ['2', '1']);
  assert.deepEqual(r[0].connections.map((c) => c.id), ['3']);
});

test('groupe vide inclus, aucune section « Sans groupe » si elle est vide', () => {
  const r = groupConnections([], [{ id: 'g', name: 'Prod' }]);
  assert.deepEqual(r, [{ group: { id: 'g', name: 'Prod' }, connections: [] }]);
});

test('tri selon la locale fr (accents)', () => {
  const r = groupConnections(
    [{ id: '1', name: 'été', group_id: null }, { id: '2', name: 'zoo', group_id: null }, { id: '3', name: 'Eau', group_id: null }],
    [{ id: 'a', name: 'Équipe' }, { id: 'b', name: 'Facturation' }, { id: 'c', name: 'dev' }]);
  assert.deepEqual(r.map((s) => s.group?.name ?? null), ['dev', 'Équipe', 'Facturation', null]);
  assert.deepEqual(r.at(-1).connections.map((c) => c.name), ['Eau', 'été', 'zoo']);
});
