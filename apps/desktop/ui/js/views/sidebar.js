// Sidebar : connexion courante, recherche, tables et vues de la base.

import { h, fill } from '../ui.js';
import { icon } from '../icons.js';
import { foldText } from '../format.js';

const KIND_ICON = { table: 'table', view: 'eye' };
const SECTIONS = [{ kind: 'table', label: 'Tables' }, { kind: 'view', label: 'Vues' }];

/**
 * objects : [{ schema, name, kind, key }]. Callbacks : onOpen(object), onDisconnect().
 * Renvoie { el, setObjects(objects), setActive(key | null) }.
 */
export function createSidebar({ connection, onOpen, onDisconnect }) {
  let objects = [];
  let activeKey = null;
  let query = '';

  const input = h('input', {
    type: 'search', class: 'search-input', placeholder: 'Rechercher', 'aria-label': 'Rechercher une table',
    spellcheck: 'false', autocomplete: 'off',
    onInput: (e) => { query = foldText(e.target.value.trim()); render(); },
  });
  const nav = h('nav', { class: 'nav', 'aria-label': 'Objets de la base' }, h('p', { class: 'nav-hint' }, 'Chargement…'));

  const el = h('aside', { class: 'sidebar' },
    h('div', { class: 'titlebar titlebar--sidebar', 'data-tauri-drag-region': true }),
    h('div', { class: 'ws-conn' },
      h('span', { class: 'nav-icon' }, icon('database')),
      h('span', { class: 'ws-conn-name', title: connection.file || connection.name }, connection.name),
      h('button', { type: 'button', class: 'icon-btn', title: 'Se déconnecter', 'aria-label': 'Se déconnecter', onClick: onDisconnect },
        icon('log-out', 15))),
    h('label', { class: 'search' }, h('span', { class: 'search-icon' }, icon('search', 14)), input),
    nav);

  const item = (o) => h('a', {
    href: '#', class: `nav-item${o.key === activeKey ? ' is-active' : ''}`, title: o.name,
    'aria-current': o.key === activeKey ? 'page' : null,
    onClick: (e) => { e.preventDefault(); onOpen(o); },
  }, h('span', { class: 'nav-icon' }, icon(KIND_ICON[o.kind] || 'table', 15)), h('span', { class: 'nav-label' }, o.name));

  function render() {
    const visible = query ? objects.filter((o) => foldText(o.name).includes(query)) : objects;
    const sections = SECTIONS.map(({ kind, label }) => {
      const list = visible.filter((o) => o.kind === kind);
      return list.length && [h('h2', { class: 'nav-heading' }, label), list.map(item)];
    }).filter(Boolean);
    if (sections.length) fill(nav, sections);
    else fill(nav, h('p', { class: 'nav-hint' }, query ? 'Aucun résultat.' : 'Aucune table.'));
  }

  return {
    el,
    setObjects(list) { objects = list; render(); },
    setActive(key) { activeKey = key; if (objects.length) render(); },
  };
}
