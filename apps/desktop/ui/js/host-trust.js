// Confiance d'hôte SSH : une clé inconnue demande une confirmation, puis l'opération est rejouée une fois.

export const CANCELLED = 'cancelled';

/**
 * Exécute run(). Sur `ssh_unknown_host`, demande confirm(details) ; si accepté, trust(details)
 * puis un seul nouvel essai (pas de boucle) ; sinon rejette { code: CANCELLED }.
 */
export async function withHostTrust(run, { confirm, trust }) {
  try {
    return await run();
  } catch (err) {
    if (err?.code !== 'ssh_unknown_host') throw err;
    if (!(await confirm(err.details))) {
      throw { code: CANCELLED, message: 'Connexion annulée : hôte SSH non approuvé.' };
    }
    await trust(err.details);
    return run();
  }
}
