import { test } from 'node:test';
import assert from 'node:assert/strict';
import { statementAt, statementsToRun, runSource, runStatements, messageLine, resultTabs, panelMessages, progressText } from '../js/query-run.js';

const norm = (s) => s.replace(/[\u202f\u00a0]/g, ' ');
const spans = [{ start: 0, end: 8, text: 'SELECT 1' }, { start: 10, end: 18, text: 'SELECT 2' }];

test('statementAt : dans, après (blanc), avant la première', () => {
  assert.equal(statementAt(spans, 3).text, 'SELECT 1');
  assert.equal(statementAt(spans, 9).text, 'SELECT 1'); // blanc après la 1re
  assert.equal(statementAt(spans, 18).text, 'SELECT 2'); // fin de la 2e
  assert.equal(statementAt([{ start: 2, end: 5, text: 'x' }], 0).text, 'x');
  assert.equal(statementAt([], 0), null);
});

test('statementAt avec emoji', () => {
  const s = [{ start: 0, end: 11, text: "SELECT '😀'" }, { start: 13, end: 21, text: 'SELECT 2' }];
  assert.equal(statementAt(s, "SELECT '😀';\nSEL".length).text, 'SELECT 2');
});

test('runSource : une sélection non vide est le seul texte découpé', () => {
  const text = 'DELETE FROM t WHERE id IN (SELECT id FROM u);\nSELECT 2';
  const from = text.indexOf('SELECT id'); const to = text.indexOf(');');
  assert.deepEqual(runSource(text, { from, to }, 'current'), { sql: 'SELECT id FROM u', selected: true });
  assert.deepEqual(runSource(text, { from: 3, to: 3 }, 'current'), { sql: text, selected: false });
  assert.deepEqual(runSource(text, { from, to }, 'all'), { sql: text, selected: false });
  // Positions UTF-16 : l'emoji compte pour deux unités.
  assert.equal(runSource("SELECT '😀'; SELECT 2", { from: 13, to: 21 }, 'current').sql, 'SELECT 2');
});

test('statementsToRun : sélection (spans du texte sélectionné), curseur, tout', () => {
  // Les spans viennent alors du texte sélectionné : tous sont exécutés.
  assert.deepEqual(statementsToRun(spans, { from: 5, to: 12 }, 'current').map((s) => s.text), ['SELECT 1', 'SELECT 2']);
  assert.deepEqual(statementsToRun(spans, { from: 12, to: 12 }, 'current').map((s) => s.text), ['SELECT 2']);
  assert.equal(statementsToRun(spans, { from: 0, to: 0 }, 'all').length, 2);
  assert.deepEqual(statementsToRun([], { from: 0, to: 0 }, 'current'), []);
  assert.deepEqual(statementsToRun([], { from: 8, to: 10 }, 'current'), []); // sélection « ;\n » : rien
});

const ok = { columns: [], rows: [], total_rows: 0, affected: 1, elapsed_ms: 1 };

test('s’arrête à la première erreur', async () => {
  const calls = [];
  const runStatement = async (sql) => { calls.push(sql); if (sql === 'B') throw { code: 'query', message: 'boom' }; return ok; };
  const { promise } = runStatements([{ text: 'A' }, { text: 'B' }, { text: 'C' }], { runStatement, cancelQuery: async () => {} });
  const { entries, cancelled } = await promise;
  assert.deepEqual(calls, ['A', 'B']);
  assert.deepEqual(entries.map((e) => e.index), [1, 2]);
  assert.equal(entries[0].ok, true);
  assert.equal(entries[1].ok, false);
  assert.equal(entries[1].error.message, 'boom');
  assert.equal(cancelled, false);
});

test('onProgress est appelé après chaque instruction', async () => {
  const seen = [];
  const { promise } = runStatements([{ text: 'A' }, { text: 'B' }], {
    runStatement: async () => ok, cancelQuery: async () => {}, onProgress: (entry, total) => seen.push([entry.index, total]),
  });
  await promise;
  assert.deepEqual(seen, [[1, 2], [2, 2]]);
});

/** Horloge simulée : tick() lance les rappels de setInterval en attente. */
function fakeClock() {
  const timers = new Map(); let next = 1; const delays = [];
  return {
    setInterval: (fn, ms) => { delays.push(ms); timers.set(next, fn); return next++; },
    clearInterval: (id) => { timers.delete(id); },
    tick: () => { for (const fn of [...timers.values()]) fn(); },
    get active() { return timers.size; },
    delays,
  };
}

test('cancel() annule l’instruction en cours et ne lance pas les suivantes', async () => {
  let release; let cancels = 0;
  const calls = [];
  const runStatement = (sql) => { calls.push(sql); return sql === 'A'
    ? new Promise((_, reject) => { release = () => reject({ code: 'cancelled', message: 'Requête annulée.' }); })
    : Promise.resolve(ok); };
  const clock = fakeClock();
  const run = runStatements([{ text: 'A' }, { text: 'B' }], { runStatement, cancelQuery: async () => { cancels++; release(); }, ...clock });
  run.cancel();
  const { entries, cancelled } = await run.promise;
  assert.equal(cancels, 1);
  assert.equal(clock.active, 0, 'renvoi arrêté quand l’instruction se termine');
  assert.equal(cancelled, true);
  assert.equal(entries.length, 1);
  assert.equal(entries[0].ok, false);
  assert.equal(entries[0].error.code, 'cancelled');
  assert.deepEqual(calls, ['A']);
});

test('cancel() perdu : renvoyé toutes les 250 ms tant que l’instruction tourne', async () => {
  let release; let cancels = 0;
  const calls = [];
  const runStatement = (sql) => { calls.push(sql); return sql === 'A' ? new Promise((resolve) => { release = () => resolve(ok); }) : Promise.resolve(ok); };
  const clock = fakeClock();
  // Les premières demandes n'atteignent rien (canal en cours d'ouverture) : seule la 3e interrompt.
  const run = runStatements([{ text: 'A' }, { text: 'B' }], { runStatement, cancelQuery: async () => { cancels++; if (cancels === 3) release(); }, ...clock });
  run.cancel();
  assert.equal(cancels, 1, 'envoyé tout de suite');
  assert.deepEqual(clock.delays, [250]);
  clock.tick();
  assert.equal(cancels, 2);
  clock.tick();
  const { entries, cancelled } = await run.promise;
  assert.equal(cancels, 3);
  assert.equal(clock.active, 0);
  clock.tick();
  assert.equal(cancels, 3, 'plus de renvoi après la fin');
  assert.equal(cancelled, true);
  assert.deepEqual(calls, ['A'], 'les suivantes ne démarrent pas');
  assert.equal(entries.length, 1);
});

test('cancel() répété : chaque clic renvoie, un seul minuteur', async () => {
  let release; let cancels = 0;
  const runStatement = () => new Promise((resolve) => { release = () => resolve(ok); });
  const clock = fakeClock();
  const run = runStatements([{ text: 'A' }], { runStatement, cancelQuery: async () => { cancels++; }, ...clock });
  run.cancel();
  run.cancel();
  assert.equal(cancels, 2);
  assert.equal(clock.delays.length, 1);
  release();
  await run.promise;
  assert.equal(clock.active, 0);
});

test('cancelQuery qui rejette ou lève en synchrone : ignoré', async () => {
  for (const cancelQuery of [() => Promise.reject(new Error('x')), () => { throw new Error('sync'); }]) {
    let release;
    const runStatement = () => new Promise((resolve) => { release = () => resolve(ok); });
    const clock = fakeClock();
    const run = runStatements([{ text: 'A' }], { runStatement, cancelQuery, ...clock });
    assert.doesNotThrow(() => run.cancel());
    assert.doesNotThrow(() => clock.tick());
    release();
    const { cancelled } = await run.promise;
    assert.equal(cancelled, true);
  }
});

test('cancel() après la fin : sans effet', async () => {
  let cancels = 0;
  const run = runStatements([{ text: 'A' }], { runStatement: async () => ok, cancelQuery: async () => { cancels++; } });
  const result = await run.promise;
  run.cancel();
  assert.equal(cancels, 0);
  assert.equal(result.cancelled, false);
});

test('messageLine et resultTabs', () => {
  const rows = { index: 1, text: 'SELECT *\nFROM t', ok: true, result: { columns: [{ name: 'a' }], rows: new Array(1000), total_rows: 2345678, affected: null, elapsed_ms: 12 } };
  const upd = { index: 2, text: 'UPDATE t SET a = 1', ok: true, result: { columns: [], rows: [], total_rows: 0, affected: 3, elapsed_ms: 4 } };
  const err = { index: 3, text: 'SELEC', ok: false, error: { message: 'syntax error' } };
  assert.equal(norm(messageLine(rows)), 'SELECT * FROM t — 1 000 lignes sur 2 345 678 · 12 ms');
  assert.equal(norm(messageLine(upd)), 'UPDATE t SET a = 1 — 3 lignes modifiées · 4 ms');
  assert.equal(messageLine(err), 'SELEC — erreur : syntax error');
  assert.deepEqual(resultTabs([rows, upd, err]).map((t) => t.label), ['Résultat 1']);
});

test('messageLine : singulier, total égal, troncature', () => {
  const mk = (n, total, affected = null) => ({ index: 1, text: 'Q', ok: true, result: { columns: affected == null ? [{ name: 'a' }] : [], rows: new Array(n), total_rows: total, affected, elapsed_ms: 1 } });
  assert.equal(norm(messageLine(mk(1, 1))), 'Q — 1 ligne · 1 ms');
  assert.equal(norm(messageLine(mk(0, 0))), 'Q — 0 ligne · 1 ms');
  assert.equal(norm(messageLine(mk(12, 12))), 'Q — 12 lignes · 1 ms');
  assert.equal(norm(messageLine(mk(0, 0, 1))), 'Q — 1 ligne modifiée · 1 ms');
  assert.equal(norm(messageLine(mk(0, 0, 0))), 'Q — 0 ligne modifiée · 1 ms');
  const long = { index: 1, text: 'x'.repeat(100), ok: false, error: { message: 'e' } };
  assert.equal(messageLine(long), `${'x'.repeat(80)}… — erreur : e`);
});

test('resultTabs numérote les résultats avec colonnes', () => {
  const sel = (n) => ({ index: n, text: 'S', ok: true, result: { columns: [{ name: 'a' }], rows: [], total_rows: 0, affected: null, elapsed_ms: 1 } });
  const tabs = resultTabs([sel(1), { index: 2, text: 'U', ok: true, result: ok }, sel(3)]);
  assert.deepEqual(tabs.map((t) => t.label), ['Résultat 1', 'Résultat 2']);
  assert.equal(tabs[1].entry.index, 3);
});

test('panelMessages : une ligne par instruction, erreurs marquées, « Requête annulée. » si annulé', () => {
  const ok = { index: 1, text: 'UPDATE t SET a = 1', ok: true, result: { columns: [], rows: [], total_rows: 0, affected: 2, elapsed_ms: 3 } };
  const bad = { index: 2, text: 'SELECT x', ok: false, error: { code: 'query', message: 'boum' } };
  assert.deepEqual(panelMessages([ok, bad], false).map((m) => m.error), [false, true]);
  assert.equal(panelMessages([ok, bad], false).length, 2);
  const stopped = { index: 2, text: 'SELECT pg_sleep(30)', ok: false, error: { code: 'cancelled', message: 'Requête annulée.' } };
  const lines = panelMessages([ok, stopped], true);
  // L'instruction annulée n'apparaît qu'une fois, sans être marquée en erreur.
  assert.equal(lines.length, 2);
  assert.deepEqual(lines[1], { text: 'SELECT pg_sleep(30) — Requête annulée.', error: false });
  // Annulation arrivée après la fin de l'instruction en cours : la ligne est quand même ajoutée.
  assert.equal(panelMessages([ok], true).at(-1).text, 'Requête annulée.');
  // Erreur « cancelled » sans drapeau (annulée par le serveur) : même ligne unique.
  assert.deepEqual(panelMessages([stopped], false), [{ text: 'SELECT pg_sleep(30) — Requête annulée.', error: false }]);
  assert.deepEqual(panelMessages([], false), []);
});

test('progressText : instruction en cours sur le total', () => {
  assert.equal(progressText(0, 3), 'Exécution… 1 / 3');
  assert.equal(progressText(2, 3), 'Exécution… 3 / 3');
  assert.equal(progressText(3, 3), 'Exécution… 3 / 3');
});
