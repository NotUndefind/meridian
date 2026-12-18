import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  DEFAULT_PORTS, DEFAULT_SSH_PORT, setSshAuth, emptyForm, formFromConnection, validateForm, connectionFromForm, formFromParsedUrl,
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
  const f = { ...emptyForm('sqlite'), file: '/x.db', host: 'h', port: '1', user: 'u', database: 'd', ssl: 'verify', ssh: true, sshHost: 'b', sshUser: 'u' };
  const { connection, sshSecret } = connectionFromForm(f);
  assert.equal(connection.ssh, null);
  assert.equal(sshSecret, null);
  assert.equal(connection.engine, 'sqlite');
  assert.equal(connection.file, '/x.db');
  for (const k of ['host', 'port', 'user', 'database']) assert.equal(connection[k], null);
  assert.equal(connection.ssl, 'off');
});

test('passer en réseau vide le fichier', () => {
  const { connection } = connectionFromForm({ ...emptyForm('postgres'), host: 'h', file: '/x.db', user: '', ssl: 'verify' });
  assert.equal(connection.file, null);
  assert.equal(connection.user, null);
  assert.equal(connection.ssl, 'verify');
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

const ssh = (over) => ({ ...emptyForm('postgres'), host: 'db', ...over });

test('ancien ssl booléen relu', () => {
  const base = { id: '1', name: 'a', engine: 'postgres', host: 'h' };
  assert.equal(formFromConnection({ ...base, ssl: true }).ssl, 'verify');
  assert.equal(formFromConnection({ ...base, ssl: false }).ssl, 'off');
  assert.equal(formFromConnection({ ...base, ssl: 'no_verify' }).ssl, 'no_verify');
  assert.equal(formFromConnection(base).ssl, 'off');
  assert.equal(emptyForm().ssl, 'off');
});

test('ssh désactivé → connection.ssh null et sshSecret null', () => {
  const r = connectionFromForm(ssh({ sshHost: 'x', sshSecret: 'pw', sshSecretTouched: true }));
  assert.equal(r.connection.ssh, null);
  assert.equal(r.sshSecret, null);
  assert.equal(DEFAULT_SSH_PORT, 22);
});

test('ssh par mot de passe', () => {
  const r = connectionFromForm(ssh({
    ssh: true, sshHost: ' bastion ', sshPort: '', sshUser: 'me', sshAuth: 'password', sshSecret: 'pw', sshSecretTouched: true,
  }));
  assert.deepEqual(r.connection.ssh, { host: 'bastion', port: null, user: 'me', auth: { method: 'password' } });
  assert.equal(r.sshSecret, 'pw');
  assert.equal(connectionFromForm(ssh({ ssh: true, sshHost: 'b', sshUser: 'me', sshPort: '2222' })).connection.ssh.port, 2222);
  assert.equal(connectionFromForm(ssh({ ssh: true, sshHost: 'b', sshUser: 'me' })).sshSecret, null);
});

test('ssh par clé', () => {
  const r = connectionFromForm(ssh({
    ssh: true, sshHost: 'b', sshUser: 'me', sshAuth: 'key', sshKeyPath: ' /Users/me/.ssh/id_ed25519 ',
    sshSecret: 'phrase', sshSecretTouched: true,
  }));
  assert.deepEqual(r.connection.ssh.auth, { method: 'key', path: '/Users/me/.ssh/id_ed25519' });
  assert.equal(r.sshSecret, 'phrase');
});

test('validation ssh', () => {
  assert.deepEqual(validateForm(ssh({ ssh: true })), {
    sshHost: "Indique l'hôte SSH.", sshUser: "Indique l'utilisateur SSH.",
  });
  assert.equal(validateForm(ssh({ ssh: true, sshHost: 'b', sshUser: 'u', sshPort: 'abc' })).sshPort, 'Port invalide');
  assert.equal(validateForm(ssh({ ssh: true, sshHost: 'b', sshUser: 'u', sshAuth: 'key' })).sshKeyPath, 'Choisis une clé privée.');
  assert.deepEqual(validateForm(ssh({ ssh: false, sshPort: 'abc' })), {});
  assert.deepEqual(validateForm({ ...emptyForm('sqlite'), file: '/x.db', ssh: true }), {});
});

test('changer de méthode SSH oublie le secret', () => {
  const form = formFromConnection({
    id: '1', name: 'a', engine: 'postgres', host: 'h',
    ssh: { host: 'b', port: 22, user: 'u', auth: { method: 'password' } },
  });
  assert.equal(form.sshAuth, 'password');
  assert.equal(form.sshSecretTouched, false);
  assert.equal(connectionFromForm(form).sshSecret, null);
  const key = setSshAuth(form, 'key');
  assert.equal(key.sshAuth, 'key');
  assert.equal(key.sshSecret, '');
  assert.equal(key.sshSecretTouched, true);
  assert.equal(connectionFromForm({ ...key, sshKeyPath: '/k' }).sshSecret, '');
  assert.deepEqual(setSshAuth(form, 'password'), form);
});

test('revenir à la méthode SSH d\'origine garde le secret enregistré', () => {
  const form = formFromConnection({
    id: '1', name: 'a', engine: 'postgres', host: 'h',
    ssh: { host: 'b', port: 22, user: 'u', auth: { method: 'password' } },
  });
  const back = setSshAuth(setSshAuth(form, 'key'), 'password');
  assert.equal(back.sshAuth, 'password');
  assert.equal(back.sshSecret, '');
  assert.equal(back.sshSecretTouched, false);
  assert.equal(connectionFromForm(back).sshSecret, null);
  // Ce qui a été tapé avant d'aller-retour est abandonné : le secret enregistré reste.
  const typed = { ...form, sshSecret: 'nouveau', sshSecretTouched: true };
  const round = setSshAuth(setSshAuth(typed, 'key'), 'password');
  assert.equal(connectionFromForm(round).sshSecret, null);
  // Ce qui est tapé après le retour est bien envoyé.
  assert.equal(connectionFromForm({ ...back, sshSecret: 'x', sshSecretTouched: true }).sshSecret, 'x');
  // Rester sur une autre méthode que l'originale efface toujours le secret.
  assert.equal(connectionFromForm({ ...setSshAuth(form, 'key'), sshKeyPath: '/k' }).sshSecret, '');
});

test('sans SSH d\'origine, changer de méthode n\'est jamais « inchangé »', () => {
  const form = formFromConnection({ id: '1', name: 'a', engine: 'postgres', host: 'h' });
  const f = setSshAuth(setSshAuth({ ...form, ssh: true, sshHost: 'b', sshUser: 'u' }, 'key'), 'password');
  assert.equal(f.sshSecretTouched, true);
  assert.equal(emptyForm().sshAuthOriginal, null);
});

test('formFromParsedUrl garde la méthode SSH d\'origine', () => {
  const form = formFromConnection({
    id: '1', name: 'a', engine: 'postgres', host: 'h',
    ssh: { host: 'b', port: 22, user: 'u', auth: { method: 'key', path: '/k' } },
  });
  const next = formFromParsedUrl(form, { connection: { engine: 'postgres', host: 'x' }, password: null });
  assert.equal(next.sshAuthOriginal, 'key');
});

test('formFromConnection relit le tunnel SSH', () => {
  const f = formFromConnection({
    id: '1', name: 'a', engine: 'postgres', host: 'h',
    ssh: { host: 'b', port: null, user: 'u', auth: { method: 'key', path: '/k' } },
  });
  assert.equal(f.ssh, true);
  assert.equal(f.sshHost, 'b');
  assert.equal(f.sshPort, '');
  assert.equal(f.sshUser, 'u');
  assert.equal(f.sshAuth, 'key');
  assert.equal(f.sshKeyPath, '/k');
  assert.equal(formFromConnection({ id: '1', engine: 'postgres', ssh: null }).ssh, false);
});

test('SQLite force ssl off et ssh null', () => {
  const r = connectionFromForm({ ...emptyForm('sqlite'), file: '/x.db', ssl: 'no_verify', ssh: true, sshHost: 'b', sshUser: 'u' });
  assert.equal(r.connection.ssl, 'off');
  assert.equal(r.connection.ssh, null);
  assert.equal(r.sshSecret, null);
});

test("importer une URL garde le tunnel SSH", () => {
  const form = ssh({
    id: '9', ssh: true, sshHost: 'b', sshPort: '2200', sshUser: 'me', sshAuth: 'key', sshKeyPath: '/k',
    sshSecret: 'p', sshSecretTouched: true,
  });
  const parsed = { connection: { engine: 'postgres', host: 'other', port: 5432, user: 'u', ssl: 'verify' }, password: null };
  const next = formFromParsedUrl(form, parsed);
  for (const k of ['ssh', 'sshHost', 'sshPort', 'sshUser', 'sshAuth', 'sshKeyPath', 'sshSecret', 'sshSecretTouched']) {
    assert.equal(next[k], form[k], k);
  }
  assert.equal(next.ssl, 'verify');
});
