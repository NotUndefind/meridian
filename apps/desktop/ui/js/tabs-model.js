// Onglets de l'espace de travail : liste ordonnée + onglet actif. Pur (testé sans DOM).

export function createTabs() {
  const listeners = new Set();
  let list = [];
  let activeKey = null;
  const emit = () => { for (const cb of listeners) cb(); };

  return {
    get list() { return list; },
    get active() { return list.find((t) => t.key === activeKey) ?? null; },
    /** Ouvre { key, title, kind } ; réutilise l'onglet existant de même key. */
    open(tab) {
      if (!list.some((t) => t.key === tab.key)) list = [...list, { ...tab }];
      activeKey = tab.key;
      emit();
    },
    activate(key) {
      if (!list.some((t) => t.key === key)) return;
      activeKey = key;
      emit();
    },
    /** Ferme ; si c'était l'onglet actif, active le voisin de droite, sinon celui de gauche. */
    close(key) {
      const i = list.findIndex((t) => t.key === key);
      if (i < 0) return;
      list = list.filter((t) => t.key !== key);
      if (activeKey === key) activeKey = (list[i] ?? list[i - 1])?.key ?? null;
      emit();
    },
    onChange(cb) {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
  };
}
