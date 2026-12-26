// Écran d'accueil : logo, connexions enregistrées rangées par groupe, « Nouvelle connexion » / « Importer une URL »,
// menu par connexion (modifier, copier l'URL, supprimer).

import { h, fill, button } from '../ui.js';
import { groupConnections } from '../connections-model.js';
import { colorValue } from './connection-sheet.js';
import { openMenu } from './menu.js';
import { subtitle } from '../connections-model.js';
import { settingsButton } from './settings-sheet.js';

/**
 * Monte l'accueil dans `root`. Callbacks : onOpen(connection), onNew(), onImport(), onEdit(c), onCopyUrl(c, withPassword), onDelete(c).
 * Renvoie { render(connections, groups), setBusy(id | null) }.
 */
export function mountHome(root, { onOpen, onNew, onImport, onEdit, onCopyUrl, onDelete }) {
  const list = h('div', { class: 'conn-sections' });
  fill(root,
    h('header', { class: 'topbar', 'data-tauri-drag-region': true },
      h('div', { class: 'topbar-spacer', 'data-tauri-drag-region': true }),
      settingsButton()),
    h('main', { class: 'home' },
      h('div', { class: 'home-inner' },
        h('div', { class: 'home-hero' },
          h('span', { class: 'brand-mark', 'aria-hidden': 'true' }),
          h('h1', { class: 'home-title' }, 'Meridian'),
          h('p', { class: 'home-sub' }, 'Double-clique sur une connexion pour l\'ouvrir.'),
          h('div', { class: 'home-actions' },
            button('Nouvelle connexion', { variant: 'primary', onClick: onNew }),
            button('Importer une URL', { onClick: onImport }))),
        list)));

  const item = (c) => {
    const dot = colorValue(c.color);
    const detail = subtitle(c);
    const items = () => [
      { label: 'Modifier', onSelect: () => onEdit(c) },
      { label: 'Copier l\'URL', onSelect: () => onCopyUrl(c, false) },
      { label: 'Copier l\'URL avec le mot de passe', onSelect: () => onCopyUrl(c, true) },
      { label: 'Supprimer', onSelect: () => onDelete(c), danger: true },
    ];
    const more = h('button', { type: 'button', class: 'conn-more', 'aria-label': `Actions pour ${c.name}`, 'aria-haspopup': 'menu', title: 'Actions' }, '…');
    more.addEventListener('click', (e) => {
      e.stopPropagation();
      const r = more.getBoundingClientRect();
      openMenu(items(), { x: r.right - 200, y: r.bottom + 4, label: c.name });
    });
    more.addEventListener('dblclick', (e) => e.stopPropagation());
    const li = h('li', { class: 'conn-item', tabIndex: 0, dataset: { id: c.id }, title: detail || c.name },
      h('span', { class: 'dot', style: dot ? `--dot: ${dot}` : null, 'aria-hidden': 'true' }),
      h('span', { class: 'conn-name' }, c.name),
      detail && (c.engine === 'sqlite'
        // Le conteneur en rtl tronque le début du chemin ; le <bdi dir="ltr"> garde le texte dans l'ordre
        // (sans lui, le « / » du début passe à la fin : « private/tmp/big.db/ »).
        ? h('span', { class: 'conn-detail conn-detail--path' }, h('bdi', { dir: 'ltr' }, detail))
        : h('span', { class: 'conn-detail' }, detail)),
      more);
    li.addEventListener('dblclick', () => onOpen(c));
    li.addEventListener('keydown', (e) => { if (e.key === 'Enter' && e.target === li) onOpen(c); });
    li.addEventListener('contextmenu', (e) => { e.preventDefault(); openMenu(items(), { x: e.clientX, y: e.clientY, label: c.name }); });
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
          h('p', { class: 'empty-sub' }, 'Ajoute une première connexion (PostgreSQL, MySQL ou un fichier SQLite) pour commencer.')));
        return;
      }
      fill(list, groupConnections(connections, groups).map(section));
    },
    setBusy(id) {
      for (const li of list.querySelectorAll('.conn-item')) li.classList.toggle('is-busy', li.dataset.id === id);
    },
  };
}
