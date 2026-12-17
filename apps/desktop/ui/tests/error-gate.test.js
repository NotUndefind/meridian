import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createErrorGate } from '../js/error-gate.js';

test('les erreurs sont affichées tant que la vue est ouverte, ignorées ensuite', () => {
  const shown = [];
  const gate = createErrorGate((e) => shown.push(e.message));
  gate.report({ message: 'avant' });
  gate.close();
  gate.report({ message: 'Session inconnue : 1234' });
  assert.deepEqual(shown, ['avant']);
  assert.equal(gate.closed, true);
});
