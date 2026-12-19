// Sidebar : connexion courante, recherche, tables et vues de la base.

import { h, fill } from '../ui.js';
import { icon } from '../icons.js';
import { foldText } from '../format.js';
import { groupObjects } from '../sidebar-model.js';
import { settingsButton } from './settings-sheet.js';

const KIND_ICON = { table: 'table', view: 'eye', function: 'square-function' };

/**
 * objects : [{ schema, name, kind, key }]. Callbacks : onOpen(object), onDisconnect(), onSelectDatabase(name).
 * Renvoie { el, setDatabases(list, selected), setObjects(objects), setActive(key | null) }.
 */
export function createSidebar({ connection, onOpen, onDisconnect, onSelectDatabase }) {
  let objects = [];
  let activeKey = null;
  let query = '';

  const input = h('input', {
    type: 'search', class: 'search-input', placeholder: 'Rechercher', 'aria-label': 'Rechercher une table',
    spellcheck: 'false', autocomplete: 'off',
    onInput: (e) => { query = foldText(e.target.value.trim()); render(); },
  });
  const dbSelect = h('select', {
    class: 'db-select', 'aria-label': 'Base',
    onChange: (e) => onSelectDatabase?.(e.target.value),
  });
  const dbPicker = h('label', { class: 'db-picker', hidden: true }, h('span', { class: 'db-picker-label' }, 'Base'), dbSelect);
  const nav = h('nav', { class: 'nav', 'aria-label': 'Objets de la base' }, h('p', { class: 'nav-hint' }, 'Chargement…'));

  const el = h('aside', { class: 'sidebar' },
    h('div', { class: 'titlebar titlebar--sidebar', 'data-tauri-drag-region': true },
      h('span', { class: 'topbar-spacer', 'data-tauri-drag-region': true }), settingsButton()),
    h('div', { class: 'ws-conn' },
      h('span', { class: 'nav-icon' }, icon('database')),
      h('span', { class: 'ws-conn-name', title: connection.file || connection.name }, connection.name),
      h('button', { type: 'button', class: 'icon-btn', title: 'Se déconnecter', 'aria-label': 'Se déconnecter', onClick: onDisconnect },
        icon('log-out', 15))),
    dbPicker,
    h('label', { class: 'search' }, h('span', { class: 'search-icon' }, icon('search', 14)), input),
    nav);

  // PG : `nom(arguments)` distingue les surcharges ; MySQL : detail = FUNCTION | PROCEDURE (étiquette à part).
  const objectLabel = (o) => o.kind === 'function' && o.detail && o.detail !== 'FUNCTION' && o.detail !== 'PROCEDURE'
    ? `${o.name}(${o.detail})` : o.kind === 'function' && !o.detail && o.schema ? `${o.name}()` : o.name;

  const item = (o) => h('a', {
    href: '#', class: `nav-item${o.key === activeKey ? ' is-active' : ''}`, title: objectLabel(o),
    'aria-current': o.key === activeKey ? 'page' : null,
    onClick: (e) => { e.preventDefault(); onOpen(o); },
  }, h('span', { class: 'nav-icon' }, icon(KIND_ICON[o.kind] || 'table', 15)), h('span', { class: 'nav-label' }, objectLabel(o)),
  o.kind === 'function' && o.detail === 'PROCEDURE' ? h('span', { class: 'nav-tag' }, 'procédure') : null);

  function render() {
    const sections = groupObjects(objects, query)
      .map(({ heading, items }) => [h('h2', { class: 'nav-heading' }, heading), items.map(item)]);
    if (sections.length) fill(nav, sections);
    else fill(nav, h('p', { class: 'nav-hint' }, query ? 'Aucun résultat.' : 'Aucune table.'));
  }

  return {
    el,
    setDatabases(list, selected) {
      fill(dbSelect, list.map((name) => h('option', { value: name, selected: name === selected }, name)));
      dbSelect.value = selected;
      dbPicker.hidden = list.length < 2;
    },
    setObjects(list) { objects = list; render(); },
    setActive(key) { activeKey = key; if (objects.length) render(); },
  };
}
