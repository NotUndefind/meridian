import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createGridModel } from '../js/grid-model.js';

const COLUMNS = [{ name: 'id', type_name: 'INTEGER' }];

/** Table de n lignes : la ligne i vaut [{t:'Int', v:String(i)}] (ou l'inverse si tri DESC). */
function fakePages(n) {
  return async (offset, limit, sort) => {
    const desc = sort[0]?.descending === true;
    const end = Math.min(n, offset + limit);
    const rows = [];
    for (let i = offset; i < end; i++) rows.push([{ t: 'Int', v: String(desc ? n - 1 - i : i) }]);
    return { columns: COLUMNS, rows, offset, has_more: end < n };
  };
}

/** Comme fakePages, en notant chaque appel dans fp.calls. */
function spyPages(n) {
  const inner = fakePages(n);
  const fp = (offset, limit, sort) => { fp.calls.push({ offset, limit, sort }); return inner(offset, limit, sort); };
  fp.calls = [];
  return fp;
}

const tick = () => new Promise((r) => setTimeout(r, 0));

test('grid_renders_before_count_resolves', async () => {
  let resolveCount;
  const m = createGridModel({ fetchPage: fakePages(1000), fetchCount: () => new Promise((r) => { resolveCount = r; }) });
  await m.ensureRange(0, 50);
  assert.equal(m.rowAt(0)[0].v, '0');
  assert.equal(m.total, null);
  resolveCount({ rows: 1000, estimated: false });
  await tick();
  assert.equal(m.total, 1000);
});

test('pas de requête en double pour une page en vol', async () => {
  const fp = spyPages(1000);
  const m = createGridModel({ fetchPage: fp, fetchCount: async () => ({ rows: 1000, estimated: false }) });
  await Promise.all([m.ensureRange(0, 10), m.ensureRange(5, 20)]);
  assert.equal(fp.calls.length, 1);
});

test('ensureRange au-delà de la première page charge la page 2', async () => {
  const fp = spyPages(1000);
  const m = createGridModel({ fetchPage: fp, fetchCount: async () => ({ rows: 1000, estimated: false }) });
  await m.ensureRange(310, 320);
  assert.deepEqual(fp.calls.map((c) => [c.offset, c.limit]), [[300, 300]]);
  assert.equal(m.rowAt(310)[0].v, '310');
  assert.equal(m.rowAt(0), undefined);
  await m.ensureRange(310, 320);
  assert.equal(fp.calls.length, 1, 'page déjà chargée : pas de nouvelle requête');
});

test('rowCount : lignes connues + 1 tant qu\'il en reste, colonnes exposées', async () => {
  const m = createGridModel({ fetchPage: fakePages(450), fetchCount: async () => ({ rows: 450, estimated: false }) });
  assert.equal(m.rowCount, 0);
  await m.ensureRange(0, 10);
  assert.equal(m.rowCount, 301);
  assert.equal(m.reachedCount, 300);
  assert.deepEqual(m.columns, COLUMNS);
  await m.ensureRange(400, 449);
  assert.equal(m.rowCount, 450);
  assert.equal(m.reachedCount, 450);
});

test('ne demande pas de page au-delà de la fin connue', async () => {
  const fp = spyPages(100);
  const m = createGridModel({ fetchPage: fp, fetchCount: async () => ({ rows: 100, estimated: false }) });
  await m.ensureRange(0, 10);
  await m.ensureRange(90, 700);
  assert.equal(fp.calls.length, 1);
});

test('toggleSort cycle et vide le cache', async () => {
  const fp = spyPages(1000);
  const m = createGridModel({ fetchPage: fp, fetchCount: async () => ({ rows: 1000, estimated: false }) });
  await m.ensureRange(0, 10);
  assert.deepEqual(m.sort, []);

  m.toggleSort('id');
  assert.deepEqual(m.sort, [{ column: 'id', descending: false }]);
  assert.equal(m.rowAt(0), undefined);
  await m.ensureRange(0, 10);
  assert.deepEqual(fp.calls.at(-1).sort, [{ column: 'id', descending: false }]);

  m.toggleSort('id');
  assert.deepEqual(m.sort, [{ column: 'id', descending: true }]);
  assert.equal(m.rowAt(0), undefined);
  await m.ensureRange(0, 10);
  assert.equal(m.rowAt(0)[0].v, '999');

  m.toggleSort('id');
  assert.deepEqual(m.sort, []);
  assert.equal(m.rowAt(0), undefined);
  assert.equal(fp.calls.length, 3);
});

test('tri à une seule colonne : changer de colonne repart en ASC', () => {
  const m = createGridModel({ fetchPage: fakePages(10), fetchCount: async () => ({ rows: 10, estimated: false }) });
  m.toggleSort('id');
  m.toggleSort('id');
  m.toggleSort('name');
  assert.deepEqual(m.sort, [{ column: 'name', descending: false }]);
});

test('une réponse de page arrivée après un changement de tri est ignorée', async () => {
  const pending = [];
  const fetchPage = (offset, limit, sort) => new Promise((resolve) => pending.push({ sort, resolve }));
  const page = (v) => ({ columns: COLUMNS, rows: [[{ t: 'Int', v }]], offset: 0, has_more: false });
  const m = createGridModel({ fetchPage, fetchCount: async () => ({ rows: 1, estimated: false }) });

  const stale = m.ensureRange(0, 10);
  m.toggleSort('id');
  const fresh = m.ensureRange(0, 10);
  assert.equal(pending.length, 2, 'la page en vol de l\'ancien tri ne bloque pas le nouveau');

  pending[1].resolve(page('trié'));
  await fresh;
  pending[0].resolve(page('ancien'));
  await stale;
  await tick();
  assert.equal(m.rowAt(0)[0].v, 'trié');
  assert.equal(m.rowCount, 1);
});

test('réponse périmée arrivée avant la nouvelle : rien n\'est mis en cache', async () => {
  const pending = [];
  const fetchPage = (offset, limit, sort) => new Promise((resolve) => pending.push({ sort, resolve }));
  const m = createGridModel({ fetchPage, fetchCount: async () => ({ rows: 1, estimated: false }) });
  const stale = m.ensureRange(0, 10);
  m.toggleSort('id');
  pending[0].resolve({ columns: COLUMNS, rows: [[{ t: 'Int', v: 'ancien' }]], offset: 0, has_more: false });
  await stale;
  assert.equal(m.rowAt(0), undefined);
  assert.equal(m.rowCount, 0);
});

test('onChange prévient au chargement d\'une page et à l\'arrivée du total', async () => {
  let resolveCount;
  const m = createGridModel({ fetchPage: fakePages(10), fetchCount: () => new Promise((r) => { resolveCount = r; }) });
  let calls = 0;
  const off = m.onChange(() => calls++);
  await m.ensureRange(0, 5);
  assert.equal(calls, 1);
  resolveCount(10);
  await tick();
  assert.equal(calls, 2);
  off();
  m.toggleSort('id');
  assert.equal(calls, 2);
});

test('une erreur de page rejette ensureRange et permet de réessayer', async () => {
  let fail = true;
  const ok = fakePages(10);
  const fetchPage = (o, l, s) => (fail ? Promise.reject({ code: 'x', message: 'boum' }) : ok(o, l, s));
  const m = createGridModel({ fetchPage, fetchCount: async () => ({ rows: 10, estimated: false }) });
  await assert.rejects(m.ensureRange(0, 5), { message: 'boum' });
  fail = false;
  await m.ensureRange(0, 5);
  assert.equal(m.rowAt(0)[0].v, '0');
});

test('erreur de comptage : total reste null et onError est appelé', async () => {
  const errors = [];
  const m = createGridModel({ fetchPage: fakePages(10), fetchCount: () => Promise.reject({ message: 'non' }), onError: (e) => errors.push(e) });
  await tick();
  assert.equal(m.total, null);
  assert.deepEqual(errors, [{ message: 'non' }]);
});

// ---------- Mémoire bornée et requêtes regroupées ----------

test('défiler 50 pages : le cache ne dépasse jamais maxPages, la fin connue survit à l\'éviction', async () => {
  const fp = spyPages(50 * 300);
  const m = createGridModel({ fetchPage: fp, fetchCount: async () => ({ rows: 50 * 300, estimated: false }) });
  for (let p = 0; p < 50; p++) {
    await m.ensureRange(p * 300, p * 300 + 50);
    assert.ok(m.cachedPages <= 10, `page ${p} : ${m.cachedPages} pages en cache`);
    assert.equal(m.rowAt(p * 300)[0].v, String(p * 300));
  }
  assert.equal(fp.calls.length, 50);
  assert.equal(m.rowAt(0), undefined, 'la page la plus éloignée a été libérée');
  assert.equal(m.rowCount, 15000);
  assert.equal(m.reachedCount, 15000);
});

test('maxPages est réglable', async () => {
  const m = createGridModel({ fetchPage: fakePages(3000), fetchCount: async () => ({ rows: 3000, estimated: false }), maxPages: 2 });
  for (let p = 0; p < 5; p++) await m.ensureRange(p * 300, p * 300 + 1);
  assert.equal(m.cachedPages, 2);
  assert.ok(m.rowAt(4 * 300) && m.rowAt(3 * 300));
});

test('page libérée → redemandée quand elle redevient visible', async () => {
  const fp = spyPages(50 * 300);
  const m = createGridModel({ fetchPage: fp, fetchCount: async () => ({ rows: 50 * 300, estimated: false }) });
  for (let p = 0; p < 20; p++) await m.ensureRange(p * 300, p * 300 + 50);
  assert.equal(m.rowAt(0), undefined);
  const before = fp.calls.length;
  await m.ensureRange(0, 50);
  assert.equal(fp.calls.length, before + 1);
  assert.equal(fp.calls.at(-1).offset, 0);
  assert.equal(m.rowAt(0)[0].v, '0');
});

test('glissement rapide : seules la page en vol et la dernière demandée sont chargées', async () => {
  const inner = fakePages(50 * 300);
  const calls = [];
  let release;
  const gate = new Promise((r) => { release = r; });
  const fetchPage = (offset, limit, sort) => {
    calls.push(offset);
    return offset === 0 ? gate.then(() => inner(offset, limit, sort)) : inner(offset, limit, sort);
  };
  const m = createGridModel({ fetchPage, fetchCount: async () => ({ rows: 50 * 300, estimated: false }) });
  const waits = [m.ensureRange(0, 50)];
  for (let p = 1; p <= 20; p++) waits.push(m.ensureRange(p * 300, p * 300 + 50));
  assert.deepEqual(calls, [0], 'une seule requête en vol');
  release();
  await Promise.all(waits); // les appels dépassés se résolvent aussi
  assert.deepEqual(calls, [0, 6000]);
  assert.equal(m.rowAt(6000)[0].v, '6000');
});

test('revenir sur une zone déjà chargée annule la cible en attente', async () => {
  const inner = fakePages(50 * 300);
  const calls = [];
  let release;
  const gate = new Promise((r) => { release = r; });
  const fetchPage = (offset, limit, sort) => {
    calls.push(offset);
    return offset === 300 ? gate.then(() => inner(offset, limit, sort)) : inner(offset, limit, sort);
  };
  const m = createGridModel({ fetchPage, fetchCount: async () => ({ rows: 50 * 300, estimated: false }) });
  await m.ensureRange(0, 10);
  const a = m.ensureRange(300, 310);
  const b = m.ensureRange(9000, 9010);
  const c = m.ensureRange(0, 10);
  release();
  await Promise.all([a, b, c]);
  assert.deepEqual(calls, [0, 300], 'la page 30 n\'est jamais demandée');
});

// ---------- Géométrie du défilement (hauteur plafonnée) ----------
import { MAX_SCROLL_PX, scrollMetrics, rowAtScroll, scrollForRow } from '../js/grid-model.js';

test('petite table : correspondance identité', () => {
  const m = scrollMetrics(1000, 26, 500);
  assert.equal(m.height, 26000);
  assert.equal(m.ratio, 1);
  assert.equal(rowAtScroll(2600, m), 100);
  assert.equal(scrollForRow(100, m), 2600);
  assert.equal(m.realTop(2600), 2600);
});

test('5 000 000 lignes : hauteur plafonnée, scrollTop maximal → dernière page', () => {
  const rows = 5_000_000, rowH = 26, viewport = 520;
  const m = scrollMetrics(rows, rowH, viewport);
  assert.equal(m.height, MAX_SCROLL_PX);
  assert.ok(MAX_SCROLL_PX <= 10_000_000);
  const maxTop = m.height - viewport;
  const first = rowAtScroll(maxTop, m);
  assert.equal(first, rows - viewport / rowH);
  assert.equal(Math.ceil((m.realTop(maxTop) + viewport) / rowH) - 1, rows - 1, 'la dernière ligne est visible');
  assert.equal(rowAtScroll(0, m), 0);
});

test('ligne → scrollTop → ligne : aller-retour à une ligne près', () => {
  const m = scrollMetrics(5_000_000, 26, 520);
  for (const r of [0, 1, 299, 12_345, 2_500_000, 4_999_980]) {
    const back = rowAtScroll(scrollForRow(r, m), m);
    assert.ok(Math.abs(back - r) <= 1, `${r} → ${back}`);
  }
});

test('scrollTop qui dépasse le maximum (arrondis) reste borné à la dernière page', () => {
  const rows = 5_000_000, rowH = 26, viewport = 909;
  const m = scrollMetrics(rows, rowH, viewport);
  const maxTop = m.height - viewport;
  assert.equal(m.realTop(maxTop + 1), rows * rowH - viewport);
  assert.equal(m.realTop(-5), 0);
});

test('échec de la première page : error exposé et signalé, retry() l\'efface et relance', async () => {
  let fail = true;
  const ok = fakePages(10);
  const fetchPage = (o, l, s) => (fail ? Promise.reject({ code: 'x', message: 'boum' }) : ok(o, l, s));
  const m = createGridModel({ fetchPage, fetchCount: async () => ({ rows: 10, estimated: false }) });
  await tick();
  let calls = 0;
  m.onChange(() => calls++);
  assert.equal(m.error, null);
  await assert.rejects(m.ensureRange(0, 5));
  assert.deepEqual(m.error, { code: 'x', message: 'boum' });
  assert.equal(calls, 1, 'l\'échec prévient les abonnés');
  fail = false;
  m.retry();
  assert.equal(m.error, null);
  assert.equal(calls, 2, 'retry() prévient les abonnés');
  await m.ensureRange(0, 5);
  assert.equal(m.error, null);
  assert.equal(m.rowAt(0)[0].v, '0');
});

test('une page chargée avec succès ou un changement de tri efface l\'erreur', async () => {
  let fail = true;
  const ok = fakePages(10);
  const fetchPage = (o, l, s) => (fail ? Promise.reject({ message: 'boum' }) : ok(o, l, s));
  const m = createGridModel({ fetchPage, fetchCount: async () => ({ rows: 10, estimated: false }) });
  await assert.rejects(m.ensureRange(0, 5));
  m.toggleSort('id');
  assert.equal(m.error, null);
  await assert.rejects(m.ensureRange(0, 5));
  fail = false;
  await m.ensureRange(0, 5);
  assert.equal(m.error, null);
});

test('un total estimé est signalé', async () => {
  const m = createGridModel({ fetchPage: fakePages(10), fetchCount: async () => ({ rows: 2_000_000, estimated: true }) });
  await m.ensureRange(0, 5);
  await tick();
  assert.equal(m.total, 2_000_000);
  assert.equal(m.totalEstimated, true);
});

test('total estimé : ne plafonne pas le défilement si la table est plus grande', async () => {
  const m = createGridModel({ fetchPage: fakePages(1200), fetchCount: async () => ({ rows: 1000, estimated: true }), pageSize: 100 });
  await tick();
  assert.equal(m.total, 1000);
  assert.equal(m.totalEstimated, true);
  await m.ensureRange(1150, 1199);
  assert.equal(m.rowAt(1199)[0].v, '1199');
  assert.equal(m.rowCount, 1200);
});

test('total exact : totalEstimated reste faux', async () => {
  const m = createGridModel({ fetchPage: fakePages(100), fetchCount: async () => ({ rows: 100, estimated: false }) });
  await tick();
  assert.equal(m.total, 100);
  assert.equal(m.totalEstimated, false);
});

// ---------- Filtres et rechargement ----------

test('setFilters vide le cache et passe les filtres à fetchPage et fetchCount', async () => {
  const pageCalls = [];
  const countCalls = [];
  const inner = fakePages(1000);
  const fetchPage = (o, l, s, f) => { pageCalls.push(f); return inner(o, l, s); };
  const fetchCount = async (f) => { countCalls.push(f); return { rows: f?.length ? 5 : 1000, estimated: false }; };
  const m = createGridModel({ fetchPage, fetchCount });
  await m.ensureRange(0, 10);
  await tick();
  assert.deepEqual(m.filters, []);
  const filters = [{ column: 'id', op: 'eq', value: '3' }];
  m.setFilters(filters);
  assert.deepEqual(m.filters, filters);
  assert.equal(m.rowAt(0), undefined);
  assert.equal(m.rowCount, 0);
  await m.ensureRange(0, 10);
  await tick();
  assert.deepEqual(pageCalls.at(-1), filters);
  assert.deepEqual(countCalls.at(-1), filters);
  assert.equal(countCalls.length, 2);
  assert.equal(m.total, 5);
});

test('le comptage d’une génération périmée est ignoré', async () => {
  const pending = [];
  const fetchCount = () => new Promise((resolve) => pending.push(resolve));
  const m = createGridModel({ fetchPage: fakePages(10), fetchCount });
  await tick();
  m.setFilters([{ column: 'id', op: 'eq', value: '1' }]);
  await tick();
  assert.equal(pending.length, 2);
  pending[1]({ rows: 1, estimated: false });
  await tick();
  pending[0]({ rows: 999, estimated: true });
  await tick();
  assert.equal(m.total, 1);
  assert.equal(m.totalEstimated, false);
});

test('reload garde tri et filtres et redemande les pages', async () => {
  const fp = spyPages(1000);
  let counts = 0;
  const m = createGridModel({ fetchPage: fp, fetchCount: async () => { counts++; return { rows: 1000, estimated: false }; } });
  m.toggleSort('id');
  m.setFilters([{ column: 'id', op: 'ge', value: '2' }]);
  await m.ensureRange(0, 10);
  await tick();
  const before = counts;
  m.reload();
  assert.deepEqual(m.sort, [{ column: 'id', descending: false }]);
  assert.deepEqual(m.filters, [{ column: 'id', op: 'ge', value: '2' }]);
  assert.equal(m.rowAt(0), undefined);
  await m.ensureRange(0, 10);
  await tick();
  assert.equal(fp.calls.length, 2);
  assert.deepEqual(fp.calls.at(-1).sort, [{ column: 'id', descending: false }]);
  assert.equal(counts, before + 1);
});

test('toggleSort ne relance pas le comptage', async () => {
  let counts = 0;
  const m = createGridModel({ fetchPage: fakePages(10), fetchCount: async () => { counts++; return { rows: 10, estimated: false }; } });
  await tick();
  m.toggleSort('id');
  await tick();
  assert.equal(counts, 1);
});
