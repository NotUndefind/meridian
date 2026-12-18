import { test } from 'node:test';
import assert from 'node:assert/strict';
import { formatCell, formatCount, rowsStatus, gridStatus, foldText, formatHostPort } from '../js/format.js';

test('formatCell', () => {
  assert.deepEqual(formatCell({ t: 'Null' }), { text: 'NULL', cls: 'null' });
  assert.equal(formatCell({ t: 'Bytes', v: { len: 2, preview_hex: '00ff' } }).text, '‹2 octets›');
  assert.equal(formatCell({ t: 'Text', v: 'x'.repeat(600) }).text.length, 501);
  assert.ok(formatCell({ t: 'Text', v: 'x'.repeat(600) }).text.endsWith('…'));
});

test('formatCell : autres types', () => {
  assert.equal(formatCell({ t: 'Int', v: '9007199254740993' }).text, '9007199254740993');
  assert.equal(formatCell({ t: 'Int', v: '1' }).cls, 'num');
  assert.equal(formatCell({ t: 'Text', v: 'x'.repeat(500) }).text.length, 500);
  assert.equal(formatCell({ t: 'Json', v: { a: [1, 2] } }).text, '{"a":[1,2]}');
  assert.equal(formatCell({ t: 'Bytes', v: { len: 1, preview_hex: '00' } }).text, '‹1 octet›');
  assert.equal(formatCell({ t: 'Bool', v: true }).text, 'true');
  assert.equal(formatCell({ t: 'Float', v: 1.5 }).text, '1.5');
  assert.equal(formatCell({ t: 'Timestamp', v: '2026-12-17 10:00:00' }).text, '2026-12-17 10:00:00');
  assert.equal(formatCell({ t: 'Array', v: [{ t: 'Int', v: '1' }, { t: 'Null' }] }).text, '[1, NULL]');
  assert.equal(formatCell({ t: 'Unknown', v: { type_name: 'geo', text: 'POINT(1 2)' } }).text, 'POINT(1 2)');
  assert.equal(formatCell(undefined).text, '');
});

test('formatCount : séparateur de milliers français', () => {
  assert.match(formatCount(1204), /^1\s204$/u);
  assert.equal(formatCount(300), '300');
});

test('rowsStatus : chargées / total, « … » tant que le total est inconnu', () => {
  assert.match(rowsStatus(300, 1204), /^300 \/ 1\s204 lignes$/u);
  assert.equal(rowsStatus(300, null), '300 / … lignes');
  assert.equal(rowsStatus(1, 1), '1 / 1 ligne');
});

test('foldText : insensible à la casse et aux accents', () => {
  assert.equal(foldText('Élève_Été'), 'eleve_ete');
  assert.ok(foldText('Commandes_Réglées').includes(foldText('reglees')));
});

test('gridStatus : chargement, erreur de première page, puis lignes', () => {
  assert.equal(gridStatus({ columns: [], error: null, reachedCount: 0, total: null }), 'Chargement…');
  assert.equal(gridStatus({ columns: [], error: { message: 'boum' }, reachedCount: 0, total: 5 }), 'Erreur de chargement');
  const cols = [{ name: 'id' }];
  assert.equal(gridStatus({ columns: cols, error: null, reachedCount: 3, total: 3 }), rowsStatus(3, 3));
  assert.equal(gridStatus({ columns: cols, error: { message: 'x' }, reachedCount: 3, total: 3 }), rowsStatus(3, 3));
});

test('gridStatus préfixe un total estimé', () => {
  const text = gridStatus({ columns: [{ name: 'a' }], error: null, reachedCount: 300, total: 1204000, totalEstimated: true });
  assert.match(text, /^300 \/ ~1\s204\s000 lignes$/u);
});

test('connectionLabel : « · SSH » seulement pour une connexion à tunnel', async () => {
  const { connectionLabel } = await import('../js/format.js');
  assert.equal(connectionLabel({ name: 'Prod', ssh: null }), 'Prod');
  assert.equal(connectionLabel({ name: 'Prod' }), 'Prod');
  assert.equal(connectionLabel({ name: 'Prod', ssh: { host: 'b' } }), 'Prod · SSH');
});

test('formatHostPort met les adresses IPv6 entre crochets', () => {
  assert.equal(formatHostPort('bastion.exemple.com', 22), 'bastion.exemple.com:22');
  assert.equal(formatHostPort('10.0.0.1', 2222), '10.0.0.1:2222');
  assert.equal(formatHostPort('::1', 22), '[::1]:22');
  assert.equal(formatHostPort('fe80::1', 2222), '[fe80::1]:2222');
});
