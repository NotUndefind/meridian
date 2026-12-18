// Barre d'onglets : un onglet par table ou requête ouverte, croix pour fermer, « + » pour une nouvelle requête.

import { h, fill } from '../ui.js';
import { icon } from '../icons.js';

const KIND_ICON = { table: 'table', view: 'eye', query: 'terminal' };

/** Renvoie { el, render(tabsModel) }. Callbacks : onActivate(key), onClose(key), onNewQuery(). */
export function createTabBar({ onActivate, onClose, onNewQuery }) {
  const list = h('div', { class: 'tabs', role: 'tablist' });
  const add = h('button', {
    type: 'button', class: 'tab-new', title: 'Nouvelle requête (⌘T)', 'aria-label': 'Nouvelle requête',
    onClick: () => onNewQuery(),
  }, icon('plus', 14));
  const el = h('header', { class: 'tabbar', 'data-tauri-drag-region': true }, list, add);

  const tab = (t, active) => h('div', {
    class: `tab${active ? ' is-active' : ''}`, role: 'tab', 'aria-selected': active ? 'true' : 'false', tabIndex: 0, title: t.title,
    onClick: () => onActivate(t.key),
    onKeydown: (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); onActivate(t.key); } },
    onAuxclick: (e) => { if (e.button === 1) onClose(t.key); },
  },
  h('span', { class: 'tab-icon' }, icon(KIND_ICON[t.kind] || 'table', 13)),
  h('span', { class: 'tab-title' }, t.title),
  h('button', {
    type: 'button', class: 'tab-close', title: 'Fermer l\'onglet (⌘W)', 'aria-label': `Fermer ${t.title}`,
    onClick: (e) => { e.stopPropagation(); onClose(t.key); },
  }, icon('x', 12)));

  return {
    el,
    render(tabs) {
      const activeKey = tabs.active?.key;
      fill(list, tabs.list.map((t) => tab(t, t.key === activeKey)));
    },
  };
}
