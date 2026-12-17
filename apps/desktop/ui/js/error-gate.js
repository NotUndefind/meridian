// Filtre d'erreurs lié à la vie d'une vue : une fois la vue fermée, les réponses tardives
// (ex. « Session inconnue » après déconnexion) ne sont plus affichées. Pur (testé sans DOM).

/** show(err) affiche une erreur. → { report(err), close(), closed } */
export function createErrorGate(show) {
  let closed = false;
  return {
    report(err) { if (!closed) show(err); },
    close() { closed = true; },
    get closed() { return closed; },
  };
}
