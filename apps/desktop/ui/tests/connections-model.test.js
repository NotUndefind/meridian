import { test } from 'node:test';
import assert from 'node:assert/strict';
import { groupConnections, createGroupOnce, subtitle } from '../js/connections-model.js';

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

/** saveGroup factice : attribue g1, g2… aux nouveaux groupes et note chaque appel. */
function fakeSaveGroup() {
  const fn = async (g) => { fn.calls.push(g); if (fn.failNext) { fn.failNext = false; throw { message: 'disque plein' }; } return { ...g, id: g.id || `g${fn.calls.length}` }; };
  fn.calls = [];
  return fn;
}

test('createGroupOnce : un nouvel essai réutilise le groupe déjà créé', async () => {
  const save = fakeSaveGroup();
  const groupId = createGroupOnce(save);
  assert.equal(await groupId('Prod'), 'g1');
  assert.equal(await groupId('Prod'), 'g1');
  assert.equal(save.calls.length, 1);
});

test('createGroupOnce : nom changé entre deux essais → renommage, pas de doublon', async () => {
  const save = fakeSaveGroup();
  const groupId = createGroupOnce(save);
  await groupId('Prod');
  assert.equal(await groupId('Production'), 'g1');
  assert.deepEqual(save.calls.at(-1), { id: 'g1', name: 'Production' });
});

test('createGroupOnce : un échec de création est retenté au prochain essai', async () => {
  const save = fakeSaveGroup();
  save.failNext = true;
  const groupId = createGroupOnce(save);
  await assert.rejects(groupId('Prod'), { message: 'disque plein' });
  assert.equal(await groupId('Prod'), 'g2');
  assert.deepEqual(save.calls.map((g) => g.id), ['', '']);
});

test('sous-titre : réseau user@hôte:port/base, SQLite chemin', () => {
  assert.equal(subtitle({ engine: 'postgres', user: 'u', host: 'h', port: 5432, database: 'd' }), 'u@h:5432/d');
  assert.equal(subtitle({ engine: 'mysql', host: 'h', port: null }), 'h');
  assert.equal(subtitle({ engine: 'sqlite', file: '/a.db' }), '/a.db');
});
