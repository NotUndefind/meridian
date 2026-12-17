// Modèle de la grille : cache de pages, tri côté serveur, comptage asynchrone. Pur (testé sans DOM).
//
// Invariants :
//  - une seule requête en vol par page (pour un même tri) ;
//  - changer le tri vide le cache et invalide les requêtes en vol : leurs réponses sont ignorées.

/**
 * fetchPage(offset, limit, sort) → Promise<{ columns, rows, offset, has_more }>
 * fetchCount() → Promise<number> ; onError(err) est appelé si le comptage échoue.
 */
export function createGridModel({ fetchPage, fetchCount, pageSize = 300, onError = () => {} }) {
  const listeners = new Set();
  let pages = new Map();     // index de page → lignes
  let inflight = new Map();  // index de page → Promise
  let generation = 0;        // incrémenté à chaque changement de tri
  let columns = [];
  let sort = [];
  let total = null;
  let knownEnd = 0;          // fin de la plus haute page chargée
  let endOffset = null;      // fin réelle de la table, connue quand une page répond has_more = false

  const emit = () => { for (const cb of listeners) cb(); };

  Promise.resolve()
    .then(fetchCount)
    .then((n) => { total = n; emit(); }, onError);

  function lastRow() {
    if (endOffset != null) return endOffset;
    return total ?? Infinity;
  }

  function load(index) {
    const gen = generation;
    const promise = fetchPage(index * pageSize, pageSize, sort).then((page) => {
      if (gen !== generation) return;
      pages.set(index, page.rows);
      if (page.columns?.length) columns = page.columns;
      const end = index * pageSize + page.rows.length;
      knownEnd = Math.max(knownEnd, end);
      if (!page.has_more) endOffset = end;
      emit();
    }, (err) => {
      if (gen !== generation) return;
      throw err;
    }).finally(() => {
      if (inflight.get(index) === promise) inflight.delete(index);
    });
    inflight.set(index, promise);
    return promise;
  }

  return {
    /** Charge les pages manquantes couvrant les lignes first..last (incluses). */
    ensureRange(first, last) {
      const end = Math.min(last, lastRow() - 1);
      const waits = [];
      for (let p = Math.floor(Math.max(0, first) / pageSize); p * pageSize <= end; p++) {
        if (pages.has(p)) continue;
        waits.push(inflight.get(p) ?? load(p));
      }
      return Promise.all(waits).then(() => {});
    },
    rowAt(i) {
      return pages.get(Math.floor(i / pageSize))?.[i % pageSize];
    },
    get rowCount() {
      if (endOffset != null) return endOffset;
      return pages.size ? knownEnd + 1 : 0;
    },
    get loadedCount() {
      let n = 0;
      for (const rows of pages.values()) n += rows.length;
      return n;
    },
    get total() { return total; },
    get columns() { return columns; },
    get sort() { return sort; },
    /** Cycle aucun → ASC → DESC → aucun, sur une seule colonne. */
    toggleSort(column) {
      const current = sort[0]?.column === column ? sort[0] : null;
      if (!current) sort = [{ column, descending: false }];
      else if (!current.descending) sort = [{ column, descending: true }];
      else sort = [];
      generation++;
      pages = new Map();
      inflight = new Map();
      knownEnd = 0;
      endOffset = null;
      emit();
    },
    onChange(cb) {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
  };
}
