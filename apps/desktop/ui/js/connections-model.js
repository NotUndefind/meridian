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
