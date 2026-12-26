import test from 'node:test';
import assert from 'node:assert/strict';
import { columnRows, indexRows, foreignKeyRows, constraintRows } from '../js/structure-model.js';

const base = { columns: [], indexes: [], foreign_keys: [], constraints: [], ddl: '' };

test('columnRows : drapeaux, NULL et défaut', () => {
  const s = { ...base, columns: [
    { name: 'id', type_name: 'integer', nullable: false, default: "nextval('s')", primary_key: true, generated: null },
    { name: 'total', type_name: 'int', nullable: true, default: null, primary_key: false, generated: 'a + b' },
    { name: 'both', type_name: 'int', nullable: false, default: null, primary_key: true, generated: 'x' },
    { name: 'plain', type_name: 'text', nullable: true, default: '', primary_key: false, generated: null }] };
  assert.deepEqual(columnRows(s), [
    { name: 'id', type: 'integer', nullable: 'non', default: "nextval('s')", flags: 'PK' },
    { name: 'total', type: 'int', nullable: 'oui', default: '', flags: 'généré' },
    { name: 'both', type: 'int', nullable: 'non', default: '', flags: 'PK · généré' },
    { name: 'plain', type: 'text', nullable: 'oui', default: '', flags: '' }]);
});

const fk = (over) => ({ name: 'fk', columns: ['pid'], ref_table: { database: null, schema: 'public', name: 's6_parent' },
  ref_columns: ['id'], on_update: 'NO ACTION', on_delete: 'CASCADE', ...over });

test('foreignKeyRows : cible qualifiée, actions par défaut omises', () => {
  const rows = foreignKeyRows({ ...base, foreign_keys: [
    fk({}),
    fk({ name: 'mysql', ref_table: { database: 'shop', schema: null, name: 's6_parent' }, on_delete: 'NO ACTION' }),
    fk({ name: 'both', on_update: 'CASCADE', on_delete: 'SET NULL' }),
    fk({ name: 'upd', on_update: 'RESTRICT', on_delete: 'NO ACTION', columns: ['a', 'b'], ref_columns: ['x', 'y'] })] });
  assert.deepEqual(rows.map((r) => [r.target, r.actions]), [
    ['public.s6_parent (id)', 'ON DELETE CASCADE'],
    ['s6_parent (id)', ''],
    ['public.s6_parent (id)', 'ON UPDATE CASCADE · ON DELETE SET NULL'],
    ['public.s6_parent (x, y)', 'ON UPDATE RESTRICT']]);
  assert.equal(rows[3].columns, 'a, b');
});

test('indexRows : primaire, unique, partiel', () => {
  const rows = indexRows({ ...base, indexes: [
    { name: 'pk', columns: ['id'], unique: true, primary: true, predicate: null },
    { name: 'u', columns: ['a', 'b'], unique: true, primary: false, predicate: null },
    { name: 'i', columns: ['c'], unique: false, primary: false, predicate: '(c > 0)' }] });
  assert.deepEqual(rows, [
    { name: 'pk', columns: 'id', kind: 'clé primaire', predicate: '' },
    { name: 'u', columns: 'a, b', kind: 'unique', predicate: '' },
    { name: 'i', columns: 'c', kind: 'index', predicate: '(c > 0)' }]);
});

test('constraintRows : libellés français', () => {
  const rows = constraintRows({ ...base, constraints: [
    { name: 'a', kind: 'primary_key', definition: 'PRIMARY KEY (id)' },
    { name: 'b', kind: 'unique', definition: 'UNIQUE (x)' },
    { name: 'c', kind: 'check', definition: 'CHECK (x > 0)' },
    { name: 'd', kind: 'exclusion', definition: 'EXCLUDE ...' }] });
  assert.deepEqual(rows.map((r) => r.kind), ['clé primaire', 'unique', 'check', 'exclusion']);
  assert.equal(rows[2].definition, 'CHECK (x > 0)');
});
