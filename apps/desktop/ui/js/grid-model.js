// Modèle de la grille : cache de pages borné, tri côté serveur, comptage asynchrone. Pur (testé sans DOM).
//
// Invariants :
//  - au plus une requête de page en vol (pour un même tri) ; pendant qu'elle tourne, chaque ensureRange
//    remplace la cible en attente : les positions intermédiaires d'un glissement ne sont jamais demandées ;
//  - au plus maxPages pages en mémoire : on libère les plus éloignées de la dernière plage demandée ;
//    la fin connue de la table (rowCount) survit à l'éviction ;
//  - changer le tri ou les filtres vide le cache et invalide la requête en vol : sa réponse est ignorée ;
//  - `error` garde l'échec de la dernière page demandée jusqu'à une page réussie, retry() ou un tri.

/**
 * fetchPage(offset, limit, sort, filters) → Promise<{ columns, rows, offset, has_more }>
 * fetchCount(filters) → Promise<{ rows, estimated }> ; onError(err) est appelé si le comptage échoue.
 */
export function createGridModel({ fetchPage, fetchCount, pageSize = 300, maxPages = 10, onError = () => {} }) {
  const listeners = new Set();
  let pages = new Map();     // index de page → lignes
  let generation = 0;        // incrémenté à chaque changement de tri
  let busy = false;          // une requête est en vol pour la génération courante
  let target = null;         // { wanted: index de pages, waiters: [{ resolve, reject }] } — dernière demande
  let focus = [0, 0];        // dernière plage demandée (sert à choisir les pages à libérer)
  let columns = [];
  let sort = [];
  let filters = [];
  let countGen = 0;          // incrémenté à chaque comptage lancé : seule la dernière réponse compte
  let total = null;
  let totalEstimated = false; // le total vient des statistiques du moteur
  let knownEnd = 0;          // fin de la plus haute page chargée (lignes atteintes)
  let endOffset = null;      // fin réelle de la table, connue quand une page répond has_more = false
  let error = null;          // échec de la dernière page demandée (null si aucun)

  const emit = () => { for (const cb of listeners) cb(); };

  function recount() {
    const mine = ++countGen;
    total = null;
    totalEstimated = false;
    Promise.resolve()
      .then(() => fetchCount(filters))
      .then((c) => {
        if (mine !== countGen) return;
        total = c.rows; totalEstimated = c.estimated; emit();
      }, (err) => { if (mine === countGen) onError(err); });
  }

  /** Repart de zéro : invalide la requête en vol, vide le cache, relance le comptage si `recount`. */
  function reset({ recount: again }) {
    generation++;
    busy = false;
    const abandoned = target;
    target = null;
    settle(abandoned);
    pages = new Map();
    knownEnd = 0;
    endOffset = null;
    error = null;
    if (again) recount();
    emit();
  }

  recount();

  // Un total estimé (statistiques du moteur) peut être trop bas : il ne borne pas les demandes.
  function lastRow() {
    if (endOffset != null) return endOffset;
    if (totalEstimated) return Infinity;
    return total ?? Infinity;
  }

  function settle(t, err) {
    for (const w of t?.waiters ?? []) (err ? w.reject(err) : w.resolve());
  }

  function evict() {
    const firstPage = Math.floor(focus[0] / pageSize);
    const lastPage = Math.floor(focus[1] / pageSize);
    while (pages.size > maxPages) {
      let worst = null;
      let worstDistance = 0;
      for (const i of pages.keys()) {
        const d = i < firstPage ? firstPage - i : i > lastPage ? i - lastPage : 0;
        if (d > worstDistance) { worstDistance = d; worst = i; }
      }
      if (worst === null) break; // tout ce qui reste est visible
      pages.delete(worst);
    }
  }

  function store(index, page) {
    pages.set(index, page.rows);
    error = null;
    if (page.columns?.length) columns = page.columns;
    const end = index * pageSize + page.rows.length;
    knownEnd = Math.max(knownEnd, end);
    if (!page.has_more) endOffset = end;
    evict();
    emit();
  }

  /** Charge, une page à la fois, les pages manquantes de la cible courante (qui peut changer entre deux). */
  async function pump() {
    const gen = generation;
    busy = true;
    try {
      while (gen === generation && target) {
        const index = target.wanted.find((i) => !pages.has(i));
        if (index === undefined) {
          const done = target;
          target = null;
          settle(done);
          break;
        }
        let page;
        try {
          page = await fetchPage(index * pageSize, pageSize, sort, filters);
        } catch (err) {
          if (gen !== generation) return;
          if (target?.wanted.includes(index)) {
            const failed = target;
            target = null;
            error = err;
            settle(failed, err);
            emit();
          }
          continue; // page plus visible : l'erreur est sans objet
        }
        if (gen !== generation) return;
        store(index, page);
      }
    } finally {
      if (gen === generation) busy = false;
    }
  }

  return {
    /**
     * Demande les lignes first..last (incluses). Remplace toute demande précédente encore en attente ;
     * la promesse se résout quand la dernière demande est servie (ou abandonnée par un changement de tri).
     */
    ensureRange(first, last) {
      focus = [first, last];
      const end = Math.min(last, lastRow() - 1);
      const wanted = [];
      for (let p = Math.floor(Math.max(0, first) / pageSize); p * pageSize <= end; p++) {
        if (!pages.has(p)) wanted.push(p);
      }
      const previous = target;
      return new Promise((resolve, reject) => {
        const waiters = [...(previous?.waiters ?? []), { resolve, reject }];
        if (!wanted.length) {
          target = null;
          settle({ waiters });
          return;
        }
        target = { wanted, waiters };
        if (!busy) pump();
      });
    },
    rowAt(i) {
      return pages.get(Math.floor(i / pageSize))?.[i % pageSize];
    },
    get rowCount() {
      if (endOffset != null) return endOffset;
      return knownEnd ? knownEnd + 1 : 0;
    },
    /** Lignes atteintes : fin de la plus haute page chargée (indépendant de l'éviction). */
    get reachedCount() { return knownEnd; },
    get cachedPages() { return pages.size; },
    get total() { return total; },
    get totalEstimated() { return totalEstimated; },
    get columns() { return columns; },
    get sort() { return sort; },
    get filters() { return filters; },
    get error() { return error; },
    /** Oublie l'échec précédent : les abonnés redemandent alors leurs lignes. */
    retry() {
      error = null;
      emit();
    },
    /** Cycle aucun → ASC → DESC → aucun, sur une seule colonne. */
    toggleSort(column) {
      const current = sort[0]?.column === column ? sort[0] : null;
      if (!current) sort = [{ column, descending: false }];
      else if (!current.descending) sort = [{ column, descending: true }];
      else sort = [];
      reset({ recount: false });
    },
    /** Nouveaux filtres : vide le cache, invalide la requête en vol et relance le comptage. */
    setFilters(next) {
      filters = next;
      reset({ recount: true });
    },
    /** Mêmes tri et filtres, données rechargées (après une sauvegarde). */
    reload() {
      reset({ recount: true });
    },
    onChange(cb) {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
  };
}

// ---------- Géométrie du défilement ----------
// WebKit plafonne la hauteur d'un élément (~33,5 M px) : au-delà de MAX_SCROLL_PX, l'espace de défilement
// est compressé et scrollTop est converti proportionnellement en position réelle, pour que la fin reste atteignable.

export const MAX_SCROLL_PX = 10_000_000;

/**
 * count lignes de rowHeight px, zone visible de viewport px.
 * → { height (hauteur de défilement), ratio (réel / virtuel), rowHeight, realTop(scrollTop) (position réelle en px) }
 */
export function scrollMetrics(count, rowHeight, viewport, max = MAX_SCROLL_PX) {
  const real = count * rowHeight;
  const height = Math.min(real, max);
  const range = Math.max(0, height - viewport);
  const ratio = range > 0 && real > max ? Math.max(0, real - viewport) / range : 1;
  const maxReal = Math.max(0, real - viewport);
  // Borné : scrollTop peut dépasser le maximum théorique d'une fraction de pixel, amplifiée par ratio.
  const realTop = (scrollTop) => Math.min(maxReal, Math.max(0, scrollTop * ratio));
  return { height, ratio, rowHeight, realTop };
}

/** Première ligne visible pour un scrollTop donné. */
export const rowAtScroll = (scrollTop, m) => Math.floor(m.realTop(scrollTop) / m.rowHeight);

/** scrollTop qui amène la ligne `row` en haut de la zone visible. */
export const scrollForRow = (row, m) => (row * m.rowHeight) / m.ratio;
