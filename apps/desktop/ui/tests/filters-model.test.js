import { test } from 'node:test';
import assert from 'node:assert/strict';
import { OPERATORS, toQuery } from '../js/filters-model.js';

test('OPERATORS suit la spec', () => {
  assert.deepEqual(OPERATORS.map((o) => o.op), ['eq', 'ne', 'lt', 'le', 'gt', 'ge', 'contains', 'not_contains',
    'starts_with', 'ends_with', 'is_null', 'is_not_null', 'in']);
  assert.deepEqual(OPERATORS.map((o) => o.label), ['=', '≠', '<', '≤', '>', '≥', 'contient', 'ne contient pas',
    'commence par', 'finit par', 'est NULL', "n'est pas NULL", 'dans (liste)']);
  assert.deepEqual(OPERATORS.filter((o) => !o.needsValue).map((o) => o.op), ['is_null', 'is_not_null']);
});

test('toQuery ignore les règles sans colonne et vide la valeur des ops sans valeur', () => {
  assert.deepEqual(
    toQuery([{ column: '', op: 'eq', value: 'x' }, { column: 'a', op: 'is_null', value: 'zz' }, { column: 'b', op: 'eq', value: '' }]),
    [{ column: 'a', op: 'is_null', value: '' }, { column: 'b', op: 'eq', value: '' }]);
});
