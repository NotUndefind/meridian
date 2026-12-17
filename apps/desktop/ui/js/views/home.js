// Écran d'accueil : logo, connexions enregistrées rangées par groupe, « Nouvelle connexion ».

import { h, fill, button } from '../ui.js';
import { groupConnections } from '../connections-model.js';
import { colorValue } from './connection-sheet.js';

/**
 * Monte l'accueil dans `root`. Callbacks : onOpen(connection), onNew().
 * Renvoie { render(connections, groups), setBusy(id | null) }.
 */
export function mountHome(root, { onOpen, onNew }) {
  const list = h('div', { class: 'conn-sections' });
  fill(root,
    h('header', { class: 'topbar', 'data-tauri-drag-region': true },
      h('div', { class: 'topbar-spacer', 'data-tauri-drag-region': true })),
    h('main', { class: 'home' },
      h('div', { class: 'home-inner' },
        h('div', { class: 'home-hero' },
          h('span', { class: 'brand-mark', 'aria-hidden': 'true' }),
          h('h1', { class: 'home-title' }, 'Meridian'),
          h('p', { class: 'home-sub' }, 'Double-clique sur une connexion pour l\'ouvrir.'),
          h('div', { class: 'home-actions' }, button('Nouvelle connexion', { variant: 'primary', onClick: onNew }))),
        list)));

  const item = (c) => {
    const dot = colorValue(c.color);
    const li = h('li', { class: 'conn-item', tabIndex: 0, dataset: { id: c.id }, title: c.file || c.name },
      h('span', { class: 'dot', style: dot ? `--dot: ${dot}` : null, 'aria-hidden': 'true' }),
      h('span', { class: 'conn-name' }, c.name),
      c.file && h('span', { class: 'conn-detail' }, c.file));
    li.addEventListener('dblclick', () => onOpen(c));
    li.addEventListener('keydown', (e) => { if (e.key === 'Enter') onOpen(c); });
    return li;
  };

  const section = ({ group, connections }) => h('section', { class: 'conn-section' },
    h('h2', { class: 'conn-heading' }, group ? group.name : 'Sans groupe',
      h('span', { class: 'conn-count' }, `· ${connections.length}`)),
    h('ul', { class: 'conn-list' },
      connections.length ? connections.map(item) : h('li', { class: 'conn-empty' }, 'Aucune connexion dans ce groupe.')));

  return {
    render(connections, groups) {
      if (!connections.length && !groups.length) {
        fill(list, h('div', { class: 'empty' },
          h('p', { class: 'empty-title' }, 'Aucune connexion'),
          h('p', { class: 'empty-sub' }, 'Ajoute une première connexion vers un fichier SQLite pour commencer.')));
        return;
      }
      fill(list, groupConnections(connections, groups).map(section));
    },
    setBusy(id) {
      for (const li of list.querySelectorAll('.conn-item')) li.classList.toggle('is-busy', li.dataset.id === id);
    },
  };
}
