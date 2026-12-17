// Modèle de l'écran d'accueil : connexions rangées par groupe (logique pure, testée sous node).

const byName = (a, b) => a.name.localeCompare(b.name, 'fr', { sensitivity: 'base' });

/**
 * → [{ group: {id,name} | null, connections }] : groupes triés par nom (groupes vides inclus),
 * connexions triées par nom, section « Sans groupe » (group: null) en dernier si non vide.
 * Une connexion dont le groupe n'existe plus tombe dans « Sans groupe ».
 */
export function groupConnections(connections, groups) {
  const sections = [...groups].sort(byName).map((group) => ({ group, connections: [] }));
  const byId = new Map(sections.map((s) => [s.group.id, s]));
  const loose = [];
  for (const c of connections) (byId.get(c.group_id)?.connections ?? loose).push(c);
  for (const s of sections) s.connections.sort(byName);
  if (loose.length) sections.push({ group: null, connections: loose.sort(byName) });
  return sections;
}

/**
 * saveGroup(group) → Promise<group>. Renvoie async (name) → id du groupe : le premier appel réussi crée
 * le groupe, les suivants le réutilisent (et le renomment si le nom a changé) au lieu d'en créer un doublon
 * — utile quand l'enregistrement de la connexion échoue après la création du groupe.
 */
export function createGroupOnce(saveGroup) {
  let created = null;
  return async (name) => {
    if (created?.name !== name) created = await saveGroup({ id: created?.id ?? '', name });
    return created.id;
  };
}

/** Sous-titre d'une connexion : `user@hôte:port/base` en réseau, chemin du fichier en SQLite. */
export function subtitle(c) {
  if (c.engine === 'sqlite' || !c.host) return c.file || '';
  return `${c.user ? `${c.user}@` : ''}${c.host}${c.port ? `:${c.port}` : ''}${c.database ? `/${c.database}` : ''}`;
}
