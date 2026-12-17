// Petit menu contextuel : items [{ label, onSelect, danger }], placé près de (x, y) ou d'un ancrage.
// Se ferme au clic extérieur, sur Échap, au défilement ou au redimensionnement.

import { h } from '../ui.js';

let current = null;

export function closeMenu() {
  if (!current) return;
  const { el, off } = current;
  current = null;
  off();
  el.remove();
}

export function openMenu(items, { x, y, label = 'Actions' }) {
  closeMenu();
  const buttons = items.map(({ label: text, onSelect, danger }) => h('button', {
    type: 'button', class: `menu-item${danger ? ' menu-item--danger' : ''}`, role: 'menuitem',
    onClick: () => { closeMenu(); onSelect(); },
  }, text));
  const el = h('div', { class: 'menu', role: 'menu', 'aria-label': label }, buttons);
  document.body.append(el);

  // Garde le menu dans la fenêtre.
  const { width, height } = el.getBoundingClientRect();
  el.style.left = `${Math.max(8, Math.min(x, innerWidth - width - 8))}px`;
  el.style.top = `${Math.max(8, Math.min(y, innerHeight - height - 8))}px`;

  const onDown = (e) => { if (!el.contains(e.target)) closeMenu(); };
  const onKey = (e) => {
    if (e.key === 'Escape') { e.preventDefault(); closeMenu(); return; }
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
    e.preventDefault();
    const i = buttons.indexOf(document.activeElement);
    const step = e.key === 'ArrowDown' ? 1 : -1;
    buttons[(i + step + buttons.length) % buttons.length].focus();
  };
  document.addEventListener('pointerdown', onDown, true);
  document.addEventListener('keydown', onKey, true);
  addEventListener('resize', closeMenu);
  addEventListener('blur', closeMenu);
  document.addEventListener('scroll', closeMenu, true);
  const off = () => {
    document.removeEventListener('pointerdown', onDown, true);
    document.removeEventListener('keydown', onKey, true);
    removeEventListener('resize', closeMenu);
    removeEventListener('blur', closeMenu);
    document.removeEventListener('scroll', closeMenu, true);
  };
  current = { el, off };
  buttons[0]?.focus();
}
