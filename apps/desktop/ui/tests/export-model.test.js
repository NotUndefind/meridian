import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  tableExportSource, queryExportSource, defaultFileName, progressText, doneText, newExportId,
} from '../js/export-model.js';

test('defaultFileName nettoie le nom et date en local', () => {
  const d = new Date(2026, 11, 19, 23, 30);
  assert.equal(defaultFileName('users', 'csv', d), 'users-2026-12-19.csv');
  assert.equal(defaultFileName('a/b:c d', 'json', d), 'a-b-c-d-2026-12-19.json');
  assert.equal(defaultFileName('', 'csv', d), 'export-2026-12-19.csv');
  assert.equal(defaultFileName('Résultat 1', 'csv', d), 'Résultat-1-2026-12-19.csv');
});

test('tableExportSource garde tri et filtres actifs, ignore les règles incomplètes', () => {
  const table = { database: 'db', schema: null, name: 'users' };
  const sort = [{ column: 'id', desc: true }];
  const columns = [{ name: 'id', kind: 'number' }, { name: 'name', kind: 'text' }];
  const filters = [{ column: 'id', op: 'gt', value: '5' }, { column: 'id', op: 'eq', value: '' }];
  assert.deepEqual(tableExportSource(table, sort, filters, columns), {
    kind: 'table', table, sort, filters: [{ column: 'id', op: 'gt', value: '5', to: '' }],
  });
  assert.deepEqual(tableExportSource(table, [], []).filters, []);
});

test('queryExportSource rogne le texte', () => {
  assert.deepEqual(queryExportSource('db', '  SELECT 1;\n'), { kind: 'query', database: 'db', sql: 'SELECT 1;' });
});

test('progressText et doneText en français', () => {
  assert.equal(progressText(1), 'Export : 1 ligne…');
  assert.equal(progressText(1234567), `Export : ${new Intl.NumberFormat('fr-FR').format(1234567)} lignes…`);
  assert.equal(doneText(0, 'a.csv'), 'Export terminé : 0 ligne → a.csv');
  assert.equal(doneText(2, 'a.csv'), 'Export terminé : 2 lignes → a.csv');
});

test('newExportId : 32 caractères hexadécimaux, différents à chaque appel', () => {
  const a = newExportId();
  assert.match(a, /^[0-9a-f]{32}$/);
  assert.notEqual(a, newExportId());
});
