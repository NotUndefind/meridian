// Modèle de la vue Structure : lignes d'affichage tirées du JSON de TableStructure (sans DOM).

const CONSTRAINT_KIND = { primary_key: 'clé primaire', unique: 'unique', check: 'check', exclusion: 'exclusion' };

export function columnRows(structure) {
  return structure.columns.map((c) => ({
    name: c.name,
    type: c.type_name,
    nullable: c.nullable ? 'oui' : 'non',
    default: c.default ?? '',
    flags: [c.primary_key && 'PK', c.generated != null && 'généré'].filter(Boolean).join(' · '),
  }));
}

export function indexRows(structure) {
  return structure.indexes.map((i) => ({
    name: i.name,
    columns: i.columns.join(', '),
    kind: i.primary ? 'clé primaire' : i.unique ? 'unique' : 'index',
    predicate: i.predicate ?? '',
  }));
}

export function foreignKeyRows(structure) {
  return structure.foreign_keys.map((f) => {
    const ref = f.ref_table;
    const actions = [
      f.on_update && f.on_update !== 'NO ACTION' && `ON UPDATE ${f.on_update}`,
      f.on_delete && f.on_delete !== 'NO ACTION' && `ON DELETE ${f.on_delete}`,
    ].filter(Boolean).join(' · ');
    return {
      name: f.name,
      columns: f.columns.join(', '),
      target: `${ref.schema ? `${ref.schema}.` : ''}${ref.name} (${f.ref_columns.join(', ')})`,
      actions,
    };
  });
}

export function constraintRows(structure) {
  return structure.constraints.map((c) => ({
    name: c.name, kind: CONSTRAINT_KIND[c.kind] ?? c.kind, definition: c.definition,
  }));
}
