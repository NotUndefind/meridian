import { test } from 'node:test';
import assert from 'node:assert/strict';
import { CANCELLED, withHostTrust } from '../js/host-trust.js';

const details = { host: 'bastion', port: 22, algorithm: 'ssh-ed25519', fingerprint: 'SHA256:abc', public_key: 'AAAA' };
const unknown = () => ({ code: 'ssh_unknown_host', message: 'inconnu', details });

function spies({ accept = true } = {}) {
  const calls = { confirm: [], trust: [] };
  return {
    calls,
    confirm: async (d) => { calls.confirm.push(d); return accept; },
    trust: async (d) => { calls.trust.push(d); },
  };
}

test('sans erreur : résultat direct, confirm jamais appelé', async () => {
  const s = spies();
  assert.equal(await withHostTrust(async () => 42, s), 42);
  assert.equal(s.calls.confirm.length, 0);
});

test('hôte inconnu accepté : trust(details) puis 2e essai', async () => {
  const s = spies();
  let n = 0;
  const run = async () => { n += 1; if (n === 1) throw unknown(); return 'ok'; };
  assert.equal(await withHostTrust(run, s), 'ok');
  assert.equal(n, 2);
  assert.equal(s.calls.confirm[0], details);
  assert.equal(s.calls.trust[0], details);
});

test('hôte inconnu refusé : rejette { code: CANCELLED }, trust jamais appelé', async () => {
  const s = spies({ accept: false });
  await assert.rejects(withHostTrust(async () => { throw unknown(); }, s), (e) => {
    assert.equal(e.code, CANCELLED);
    assert.equal(e.message, 'Connexion annulée : hôte SSH non approuvé.');
    return true;
  });
  assert.equal(s.calls.trust.length, 0);
});

test('2e hôte inconnu après confiance : erreur propagée, pas de boucle', async () => {
  const s = spies();
  let n = 0;
  const err = unknown();
  await assert.rejects(withHostTrust(async () => { n += 1; throw err; }, s), (e) => e === err);
  assert.equal(n, 2);
  assert.equal(s.calls.trust.length, 1);
});

test('autre erreur : propagée telle quelle', async () => {
  const s = spies();
  const err = { code: 'ssh_host_key_changed', message: 'changée' };
  await assert.rejects(withHostTrust(async () => { throw err; }, s), (e) => e === err);
  assert.equal(s.calls.confirm.length, 0);
});
