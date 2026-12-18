import { test } from 'node:test';
import assert from 'node:assert/strict';
import { OPERATORS, operatorsFor, inputFor, changeColumn, changeOp, blankRule, toQuery } from '../js/filters-model.js';

const TEXT_OPS = ['eq', 'ne', 'lt', 'le', 'gt', 'ge', 'contains', 'not_contains', 'starts_with', 'ends_with',
  'is_null', 'is_not_null', 'in'];
const col = (name, kind, extra = {}) => ({ name, type_name: kind, editable: true, kind, ...extra });
const ops = (column) => operatorsFor(column).map((o) => o.op);

test('OPERATORS suit la spec', () => {
  assert.deepEqual(OPERATORS.map((o) => o.op), [...TEXT_OPS, 'between']);
  assert.deepEqual(OPERATORS.map((o) => o.label), ['=', '≠', '<', '≤', '>', '≥', 'contient', 'ne contient pas',
    'commence par', 'finit par', 'est NULL', "n'est pas NULL", 'dans (liste)', 'entre']);
  assert.deepEqual(OPERATORS.filter((o) => !o.needsValue).map((o) => o.op), ['is_null', 'is_not_null']);
  assert.deepEqual(OPERATORS.filter((o) => o.needsTo).map((o) => o.op), ['between']);
});

test('operatorsFor : opérateurs ordonnés selon le type de colonne', () => {
  const temporal = ['eq', 'ne', 'lt', 'le', 'gt', 'ge', 'between', 'is_null', 'is_not_null'];
  for (const kind of ['date', 'datetime', 'time']) assert.deepEqual(ops(col('c', kind)), temporal, kind);
  assert.deepEqual(ops(col('n', 'number')), ['eq', 'ne', 'lt', 'le', 'gt', 'ge', 'between', 'in', 'is_null', 'is_not_null']);
  assert.deepEqual(ops(col('b', 'bool')), ['eq', 'is_null', 'is_not_null']);
  assert.deepEqual(ops(col('e', 'enum', { enum_values: ['a'] })), ['eq', 'ne', 'in', 'is_null', 'is_not_null']);
  for (const kind of ['binary', 'array']) assert.deepEqual(ops(col('x', kind)), ['is_null', 'is_not_null'], kind);
  for (const kind of ['text', 'uuid', 'json', 'other']) assert.deepEqual(ops(col('t', kind)), TEXT_OPS, kind);
  // Colonne sans `kind` (ou inconnue) : comportement texte.
  assert.deepEqual(ops({ name: 'x', type_name: 'text' }), TEXT_OPS);
  assert.deepEqual(ops(undefined), TEXT_OPS);
});

test('inputFor : champ de saisie selon type et opérateur', () => {
  assert.equal(inputFor(col('d', 'date'), 'eq'), 'date');
  assert.equal(inputFor(col('d', 'datetime'), 'between'), 'datetime');
  assert.equal(inputFor(col('d', 'time'), 'lt'), 'time');
  assert.equal(inputFor(col('n', 'number'), 'ge'), 'number');
  assert.equal(inputFor(col('n', 'number'), 'in'), 'text');
  assert.equal(inputFor(col('b', 'bool'), 'eq'), 'bool');
  const e = col('e', 'enum', { enum_values: ['ok', 'ko'] });
  assert.equal(inputFor(e, 'eq'), 'enum');
  assert.equal(inputFor(e, 'ne'), 'enum');
  assert.equal(inputFor(e, 'in'), 'text');
  // Enum sans valeurs connues : champ texte.
  assert.equal(inputFor(col('e', 'enum'), 'eq'), 'text');
  assert.equal(inputFor(col('t', 'text'), 'contains'), 'text');
  assert.equal(inputFor(col('u', 'uuid'), 'eq'), 'text');
  for (const op of ['is_null', 'is_not_null']) assert.equal(inputFor(col('d', 'date'), op), null);
});

test('blankRule : contient pour le texte, sinon le premier opérateur, valeur par défaut des listes', () => {
  assert.deepEqual(blankRule(col('t', 'text')), { column: 't', op: 'contains', value: '', to: '' });
  assert.deepEqual(blankRule(col('d', 'date')), { column: 'd', op: 'eq', value: '', to: '' });
  assert.deepEqual(blankRule(col('b', 'bool')), { column: 'b', op: 'eq', value: '1', to: '' });
  assert.deepEqual(blankRule(col('e', 'enum', { enum_values: ['ok', 'ko'] })), { column: 'e', op: 'eq', value: 'ok', to: '' });
  assert.deepEqual(blankRule(col('x', 'binary')), { column: 'x', op: 'is_null', value: '', to: '' });
  assert.deepEqual(blankRule(undefined), { column: '', op: 'contains', value: '', to: '' });
});

test('changeColumn : garde l’opérateur et la valeur s’ils restent valides', () => {
  const rule = { column: 'a', op: 'gt', value: '5', to: '' };
  assert.deepEqual(changeColumn(rule, col('a', 'number'), col('b', 'number')), { column: 'b', op: 'gt', value: '5', to: '' });
});

test('changeColumn : opérateur absent du nouveau type → premier opérateur, valeur vidée', () => {
  const rule = { column: 't', op: 'contains', value: 'abc', to: '' };
  assert.deepEqual(changeColumn(rule, col('t', 'text'), col('d', 'date')), { column: 'd', op: 'eq', value: '', to: '' });
  assert.deepEqual(changeColumn(rule, col('t', 'text'), col('b', 'bool')), { column: 'b', op: 'eq', value: '1', to: '' });
  assert.deepEqual(changeColumn(rule, col('t', 'text'), col('x', 'binary')), { column: 'x', op: 'is_null', value: '', to: '' });
});

test('changeColumn : même opérateur mais autre champ de saisie → valeur vidée', () => {
  const rule = { column: 't', op: 'eq', value: 'abc', to: '' };
  assert.deepEqual(changeColumn(rule, col('t', 'text'), col('n', 'number')), { column: 'n', op: 'eq', value: '', to: '' });
  const range = { column: 'd', op: 'between', value: '2026-01-01', to: '2026-02-01' };
  assert.deepEqual(changeColumn(range, col('d', 'date'), col('at', 'datetime')), { column: 'at', op: 'between', value: '', to: '' });
  assert.deepEqual(changeColumn({ column: 'e', op: 'eq', value: 'ok', to: '' }, col('e', 'enum', { enum_values: ['ok'] }),
    col('f', 'enum', { enum_values: ['x', 'y'] })), { column: 'f', op: 'eq', value: 'x', to: '' });
});

test('changeOp : garde la valeur si le champ ne change pas, sinon valeur par défaut', () => {
  const n = col('n', 'number');
  assert.deepEqual(changeOp({ column: 'n', op: 'eq', value: '3', to: '' }, n, 'between'), { column: 'n', op: 'between', value: '3', to: '' });
  assert.deepEqual(changeOp({ column: 'n', op: 'between', value: '3', to: '9' }, n, 'gt'), { column: 'n', op: 'gt', value: '3', to: '' });
  assert.deepEqual(changeOp({ column: 'n', op: 'eq', value: '3', to: '' }, n, 'in'), { column: 'n', op: 'in', value: '', to: '' });
  const e = col('e', 'enum', { enum_values: ['ok', 'ko'] });
  assert.deepEqual(changeOp({ column: 'e', op: 'in', value: 'ok, ko', to: '' }, e, 'ne'), { column: 'e', op: 'ne', value: 'ok', to: '' });
  assert.deepEqual(changeOp({ column: 't', op: 'eq', value: 'x', to: '' }, col('t', 'text'), 'contains'), { column: 't', op: 'contains', value: 'x', to: '' });
});

test('toQuery ignore les règles sans colonne et vide la valeur des ops sans valeur', () => {
  assert.deepEqual(
    toQuery([{ column: '', op: 'eq', value: 'x' }, { column: 'a', op: 'is_null', value: 'zz' }, { column: 'b', op: 'eq', value: '' }]),
    [{ column: 'a', op: 'is_null', value: '', to: '' }, { column: 'b', op: 'eq', value: '', to: '' }]);
});

test('toQuery : borne haute seulement pour between', () => {
  const columns = [col('n', 'number')];
  assert.deepEqual(toQuery([{ column: 'n', op: 'between', value: '1', to: '9' }, { column: 'n', op: 'gt', value: '2', to: '7' }], columns),
    [{ column: 'n', op: 'between', value: '1', to: '9' }, { column: 'n', op: 'gt', value: '2', to: '' }]);
});

test('toQuery normalise les dates-heures et heures en YYYY-MM-DD HH:MM:SS / HH:MM:SS', () => {
  const columns = [col('at', 'datetime'), col('t', 'time'), col('s', 'text')];
  assert.deepEqual(toQuery([
    { column: 'at', op: 'between', value: '2026-01-02T03:04', to: '2026-01-02T23:59:58' },
    { column: 'at', op: 'eq', value: '2026-01-02T03:04:05.250', to: '' },
    { column: 't', op: 'lt', value: '10:30', to: '' },
    { column: 't', op: 'gt', value: '10:30:15', to: '' },
    { column: 's', op: 'eq', value: '2026-01-02T03:04', to: '' },
  ], columns), [
    { column: 'at', op: 'between', value: '2026-01-02 03:04:00', to: '2026-01-02 23:59:58' },
    { column: 'at', op: 'eq', value: '2026-01-02 03:04:05.250', to: '' },
    { column: 't', op: 'lt', value: '10:30:00', to: '' },
    { column: 't', op: 'gt', value: '10:30:15', to: '' },
    // Colonne texte : valeur envoyée telle quelle.
    { column: 's', op: 'eq', value: '2026-01-02T03:04', to: '' },
  ]);
});

test('toQuery écarte les règles vides des colonnes typées, garde = vide pour le texte', () => {
  const columns = [col('n', 'number'), col('d', 'date'), col('at', 'datetime'), col('t', 'time'), col('b', 'bool'),
    col('e', 'enum', { enum_values: ['ok'] }), col('s', 'text'), col('u', 'uuid')];
  assert.deepEqual(toQuery([
    { column: 'n', op: 'eq', value: '  ', to: '' },
    { column: 'n', op: 'in', value: '', to: '' },
    { column: 'd', op: 'lt', value: '', to: '' },
    { column: 'at', op: 'ge', value: '', to: '' },
    { column: 't', op: 'eq', value: '', to: '' },
    { column: 'b', op: 'eq', value: '', to: '' },
    { column: 'e', op: 'ne', value: '', to: '' },
    { column: 's', op: 'eq', value: '', to: '' },
    { column: 'u', op: 'eq', value: '', to: '' },
    { column: 'n', op: 'is_null', value: '', to: '' },
  ], columns), [
    { column: 's', op: 'eq', value: '', to: '' },
    { column: 'u', op: 'eq', value: '', to: '' },
    { column: 'n', op: 'is_null', value: '', to: '' },
  ]);
});

test('toQuery : between à une seule borne devient ≥ ou ≤, sans borne il est écarté', () => {
  const columns = [col('n', 'number'), col('at', 'datetime')];
  assert.deepEqual(toQuery([
    { column: 'n', op: 'between', value: '', to: ' ' },
    { column: 'n', op: 'between', value: '3', to: '' },
    { column: 'at', op: 'between', value: '', to: '2026-01-02T03:04' },
  ], columns), [
    { column: 'n', op: 'ge', value: '3', to: '' },
    { column: 'at', op: 'le', value: '2026-01-02 03:04:00', to: '' },
  ]);
});

test('toQuery : la règle par défaut sur une colonne nombre (id = vide) n’est pas envoyée', () => {
  const columns = [col('id', 'number')];
  assert.deepEqual(toQuery([blankRule(columns[0])], columns), []);
});
