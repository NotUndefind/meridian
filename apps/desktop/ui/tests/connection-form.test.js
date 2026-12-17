import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  DEFAULT_PORTS, emptyForm, formFromConnection, validateForm, connectionFromForm, formFromParsedUrl,
} from '../js/connection-form.js';

test('ports par défaut', () => {
  assert.deepEqual(DEFAULT_PORTS, { postgres: 5432, mysql: 3306 });
});

test('validation par moteur', () => {
  assert.deepEqual(Object.keys(validateForm({ ...emptyForm('postgres') })), ['host']);
  assert.equal(validateForm({ ...emptyForm('mysql'), host: 'h', port: '70000' }).port, 'Port invalide');
  assert.deepEqual(Object.keys(validateForm({ ...emptyForm('sqlite') })), ['file']);
});

test('port : vide ou entier 1–65535', () => {
  const ok = (port) => validateForm({ ...emptyForm('postgres'), host: 'h', port }).port;
  assert.equal(ok(''), undefined);
  assert.equal(ok('5432'), undefined);
  assert.equal(ok('0'), 'Port invalide');
  assert.equal(ok('12a'), 'Port invalide');
  assert.equal(ok('1.5'), 'Port invalide');
  assert.equal(ok('65536'), 'Port invalide');
});

test('mot de passe non touché → null, effacé → chaîne vide', () => {
  const f = formFromConnection({ id: '1', name: 'a', engine: 'postgres', host: 'h', port: 5432 });
  assert.equal(connectionFromForm(f).password, null);
  assert.equal(connectionFromForm({ ...f, password: '', passwordTouched: true }).password, '');
  assert.equal(connectionFromForm({ ...f, password: 'x', passwordTouched: true }).password, 'x');
});

test('formFromConnection : port en chaîne', () => {
  assert.equal(formFromConnection({ id: '1', name: 'a', engine: 'postgres', host: 'h', port: 5432 }).port, '5432');
  assert.equal(formFromConnection({ id: '1', name: 'a', engine: 'postgres', host: 'h', port: null }).port, '');
});

test('port et nom dérivés', () => {
  const { connection } = connectionFromForm({ ...emptyForm('postgres'), host: 'db', database: 'shop', port: '' });
  assert.equal(connection.port, null);
  assert.equal(connection.name, 'shop');
  assert.equal(connectionFromForm({ ...emptyForm('mysql'), host: 'db' }).connection.name, 'db');
  assert.equal(connectionFromForm({ ...emptyForm('sqlite'), file: '/a/b/ma.sqlite3' }).connection.name, 'ma');
  assert.equal(connectionFromForm({ ...emptyForm('mysql'), host: 'db', name: ' Prod ' }).connection.name, 'Prod');
  assert.equal(connectionFromForm({ ...emptyForm('mysql'), host: 'db', port: '3307' }).connection.port, 3307);
});

test('passer en SQLite vide les champs réseau', () => {
  const f = { ...emptyForm('sqlite'), file: '/x.db', host: 'h', port: '1', user: 'u', database: 'd', ssl: true };
  const { connection } = connectionFromForm(f);
  assert.equal(connection.engine, 'sqlite');
  assert.equal(connection.file, '/x.db');
  for (const k of ['host', 'port', 'user', 'database']) assert.equal(connection[k], null);
  assert.equal(connection.ssl, false);
});

test('passer en réseau vide le fichier', () => {
  const { connection } = connectionFromForm({ ...emptyForm('postgres'), host: 'h', file: '/x.db', user: '', ssl: true });
  assert.equal(connection.file, null);
  assert.equal(connection.user, null);
  assert.equal(connection.ssl, true);
});

test("l'URL importée garde groupe et couleur", () => {
  const form = { ...emptyForm('sqlite'), id: '9', group_id: 'g1', color: 'red' };
  const parsed = {
    connection: { id: '', name: '', engine: 'postgres', host: 'h', port: 5433, user: 'u', database: 'd', file: null, group_id: null, color: null, ssl: true },
    password: 'pw',
  };
  const next = formFromParsedUrl(form, parsed);
  assert.equal(next.id, '9');
  assert.equal(next.group_id, 'g1');
  assert.equal(next.color, 'red');
  assert.equal(next.engine, 'postgres');
  assert.equal(next.port, '5433');
  assert.equal(next.password, 'pw');
  assert.equal(next.passwordTouched, true);
  // Autre moteur et autre hôte sans mot de passe : le mot de passe stocké est supprimé.
  const noPw = formFromParsedUrl(form, { ...parsed, password: null });
  assert.equal(noPw.passwordTouched, true);
  assert.equal(noPw.password, '');
  // Nouvelle connexion (sans id) : rien à supprimer.
  assert.equal(formFromParsedUrl({ ...form, id: '' }, { ...parsed, password: null }).passwordTouched, false);
});

test('import d\'URL en édition, autre hôte sans mot de passe : le mot de passe stocké est supprimé', () => {
  const form = formFromConnection({ id: '9', name: 'prod', engine: 'postgres', host: 'old.example', port: 5432, user: 'u' });
  const parsed = { connection: { engine: 'postgres', host: 'new.example', port: 5432, user: 'u', database: 'db' }, password: null };
  const next = formFromParsedUrl(form, parsed);
  assert.equal(connectionFromForm(next).password, '');
});

test('import d\'URL en édition, même serveur sans mot de passe : le mot de passe stocké est gardé', () => {
  const form = formFromConnection({ id: '9', name: 'prod', engine: 'postgres', host: 'h', port: 5432, user: 'u' });
  const parsed = { connection: { engine: 'postgres', host: 'h', port: 5432, user: 'u', database: 'autre' }, password: null };
  const next = formFromParsedUrl(form, parsed);
  assert.equal(connectionFromForm(next).password, null);
});
