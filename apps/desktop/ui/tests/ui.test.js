import { test } from 'node:test';
import assert from 'node:assert/strict';
import { textFieldDefaults } from '../js/ui.js';

const OFF = { autocapitalize: 'off', autocorrect: 'off', spellcheck: 'false' };

test('les champs de texte coupent majuscule auto, correction et orthographe', () => {
  assert.deepEqual(textFieldDefaults('input', {}), OFF);
  for (const type of ['text', 'search', 'url', 'email', 'password', 'number']) {
    assert.deepEqual(textFieldDefaults('input', { type }), OFF, type);
  }
  assert.deepEqual(textFieldDefaults('textarea', {}), OFF);
});

test('les autres éléments ne reçoivent rien', () => {
  for (const type of ['checkbox', 'radio', 'file', 'range', 'color']) {
    assert.deepEqual(textFieldDefaults('input', { type }), {}, type);
  }
  assert.deepEqual(textFieldDefaults('div', {}), {});
  assert.deepEqual(textFieldDefaults('button', {}), {});
});
