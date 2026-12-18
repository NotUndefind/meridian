import test from 'node:test';
import assert from 'node:assert/strict';
import { toTSV, toCSV, toJSON, toInsertSQL } from '../js/copy-format.js';

const cols = [{ name: 'id' }, { name: 'n' }];
const T = (v) => ({ t: 'Text', v });
const I = (v) => ({ t: 'Int', v });
const NULL = { t: 'Null' };

test('TSV : NULL, tabulation et guillemets', () => {
  assert.equal(
    toTSV(cols, [[NULL, T('a\tb')], [I('1'), T('say "hi"')]]),
    'NULL\t"a\tb"\n1\t"say ""hi"""',
  );
});

test('TSV : booléens, flottants, binaire', () => {
  assert.equal(
    toTSV(cols, [[{ t: 'Bool', v: true }, { t: 'Float', v: 1.5 }], [{ t: 'Bytes', v: { len: 2 } }, { t: 'Json', v: { a: 1 } }]]),
    'true\t1.5\n‹2 octets›\t"{""a"":1}"',
  );
});

test('CSV : en-tête, NULL vide, chaîne vide citée', () => {
  assert.equal(toCSV(cols, [[I('1'), NULL], [I('2'), T('')]]), 'id,n\r\n1,\r\n2,""');
});

test('CSV : virgule, guillemets et saut de ligne cités', () => {
  assert.equal(toCSV([{ name: 'a,b' }], [[T('x"y')], [T('l1\nl2')]]), '"a,b"\r\n"x""y"\r\n"l1\nl2"');
});

test('JSON : grands entiers en chaîne', () => {
  const out = JSON.parse(toJSON(cols, [[I('9007199254740993'), I('42')]]));
  assert.deepEqual(out, [{ id: '9007199254740993', n: 42 }]);
});

test('JSON : null, bool, décimal, json, binaire', () => {
  const c = [{ name: 'a' }, { name: 'b' }, { name: 'c' }, { name: 'd' }, { name: 'e' }];
  const out = JSON.parse(toJSON(c, [[NULL, { t: 'Bool', v: false }, { t: 'Decimal', v: '1.50' }, { t: 'Json', v: { k: [1] } }, { t: 'Bytes', v: { len: 1 } }]]));
  assert.deepEqual(out, [{ a: null, b: false, c: 1.5, d: { k: [1] }, e: null }]);
});

test('INSERT mysql échappe antislash et apostrophe', () => {
  assert.equal(
    toInsertSQL('mysql', { database: 'shop', schema: null, name: 't' }, cols, [[I('1'), T("l'a\\b")]]),
    "INSERT INTO `shop`.`t` (`id`, `n`) VALUES (1, 'l''a\\\\b');",
  );
});

test('INSERT postgres : schéma, NULL, booléen, json, une instruction par ligne', () => {
  const c = [{ name: 'id' }, { name: 'ok' }, { name: 'j' }];
  assert.equal(
    toInsertSQL('postgres', { database: 'db', schema: 'public', name: 'we"ird' }, c, [
      [I('1'), { t: 'Bool', v: true }, { t: 'Json', v: { a: "x'y" } }],
      [NULL, { t: 'Bool', v: false }, NULL],
    ]),
    'INSERT INTO "public"."we""ird" ("id", "ok", "j") VALUES (1, TRUE, \'{"a":"x\'\'y"}\');\n' +
      'INSERT INTO "public"."we""ird" ("id", "ok", "j") VALUES (NULL, FALSE, NULL);',
  );
});

test('INSERT sqlite : table nue, antislash non doublé', () => {
  assert.equal(
    toInsertSQL('sqlite', { database: null, schema: null, name: 't' }, [{ name: 'n' }], [[T('a\\b')]]),
    'INSERT INTO "t" ("n") VALUES (\'a\\b\');',
  );
});

test('INSERT refuse le binaire et les tableaux', () => {
  assert.throws(() => toInsertSQL('sqlite', { name: 't' }, cols, [[I('1'), { t: 'Bytes', v: { len: 1 } }]]), /Binaire ou tableau/);
  assert.throws(() => toInsertSQL('postgres', { name: 't' }, cols, [[I('1'), { t: 'Array', v: [] }]]), /Binaire ou tableau/);
});

test('TSV : Unknown et tableaux longs copiés sans troncature', () => {
  const long = 'x'.repeat(600);
  assert.equal(toTSV([{ name: 'a' }], [[{ t: 'Unknown', v: { text: long } }]]), long);
  assert.equal(toTSV([{ name: 'a' }], [[{ t: 'Array', v: [T(long)] }]]), `[${long}]`);
});

test('INSERT mysql double les backticks des identifiants', () => {
  assert.equal(
    toInsertSQL('mysql', { database: null, schema: null, name: 'a`b' }, [{ name: 'c`d' }], [[I('1')]]),
    'INSERT INTO `a``b` (`c``d`) VALUES (1);',
  );
});

test('JSON : Decimal à plus de 15 chiffres reste une chaîne', () => {
  const out = JSON.parse(toJSON([{ name: 'd' }], [[{ t: 'Decimal', v: '1234567890.123456789' }]]));
  assert.deepEqual(out, [{ d: '1234567890.123456789' }]);
});

test('JSON : noms de colonnes en double suffixés (id, id_2)', () => {
  const c = [{ name: 'id' }, { name: 'id' }, { name: 'id_2' }, { name: 'id' }];
  const out = JSON.parse(toJSON(c, [[I('1'), I('2'), I('3'), I('4')]]));
  assert.deepEqual(out, [{ id: 1, id_2: 2, id_2_2: 3, id_3: 4 }]);
});
