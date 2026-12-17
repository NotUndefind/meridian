// Feuille « Nouvelle connexion » : nom, moteur (SQLite seul pour l'instant), fichier, groupe, couleur.

import { api, errorMessage } from '../api.js';
import { h, button, openSheet, toast } from '../ui.js';
import { createGroupOnce } from '../connections-model.js';

/** Couleurs vives de tokens.css (enregistrées par nom, rendues via var(--nom) pour suivre le thème). */
export const COLORS = [
  ['red', 'Rouge'], ['orange', 'Orange'], ['ochre', 'Ocre'], ['green', 'Vert'], ['teal', 'Bleu canard'], ['violet', 'Violet'],
];
const COLOR_NAMES = new Set(COLORS.map(([name]) => name));

/** Valeur CSS de la pastille d'une connexion, ou null si aucune couleur (connue). */
export const colorValue = (name) => (COLOR_NAMES.has(name) ? `var(--${name})` : null);

const ENGINES = [['sqlite', 'SQLite', true], ['postgres', 'PostgreSQL', false], ['mysql', 'MySQL', false]];
const NEW_GROUP = '__new__';
const fileName = (path) => path.split(/[\\/]/).pop().replace(/\.(db3?|sqlite3?)$/i, '');

/** Ouvre la feuille → connexion enregistrée, ou null si annulée. */
export function openConnectionSheet({ groups }) {
  return openSheet((close) => {
    let file = null;
    let color = null;
    // Si l'enregistrement de la connexion échoue, un nouvel essai réutilise le groupe déjà créé.
    const newGroupId = createGroupOnce(api.saveGroup);

    const nameInput = h('input', { class: 'field-input', id: 'c-name', type: 'text', placeholder: 'Ma base', autocomplete: 'off', spellcheck: false, autofocus: true });

    const engines = h('div', { class: 'segmented', role: 'radiogroup', 'aria-label': 'Moteur' },
      ENGINES.map(([value, label, enabled]) => h('button', {
        type: 'button', class: 'seg-btn', role: 'radio', 'aria-checked': String(value === 'sqlite'), disabled: !enabled,
        title: enabled ? null : 'Bientôt disponible',
      }, label, !enabled && h('span', { class: 'pill' }, 'bientôt'))));

    const fileInput = h('input', { class: 'field-input', id: 'c-file', type: 'text', readOnly: true, placeholder: 'Aucun fichier choisi', tabIndex: -1 });
    const chooseFile = async () => {
      try {
        const path = await api.pickSqliteFile();
        if (!path) return;
        file = path;
        fileInput.value = path;
        fileInput.title = path;
        if (!nameInput.value.trim()) nameInput.value = fileName(path);
      } catch (err) {
        toast(errorMessage(err), 'red');
      }
    };

    const groupSelect = h('select', { class: 'select', id: 'c-group' },
      h('option', { value: '' }, 'Aucun'),
      groups.map((g) => h('option', { value: g.id }, g.name)),
      h('option', { value: NEW_GROUP }, 'Nouveau groupe…'));
    const groupName = h('input', { class: 'field-input', type: 'text', placeholder: 'Nom du nouveau groupe', 'aria-label': 'Nom du nouveau groupe', autocomplete: 'off', spellcheck: false, hidden: true });
    groupSelect.addEventListener('change', () => {
      groupName.hidden = groupSelect.value !== NEW_GROUP;
      if (!groupName.hidden) groupName.focus();
    });

    const swatches = h('div', { class: 'swatches', role: 'radiogroup', 'aria-label': 'Couleur' });
    const swatch = (value, label) => {
      const b = h('button', {
        type: 'button', class: `swatch${value ? '' : ' swatch--none'}`, role: 'radio', 'aria-label': label, title: label,
        'aria-checked': String(value === color), style: value ? `--dot: var(--${value})` : null,
      });
      b.addEventListener('click', () => {
        color = value;
        for (const s of swatches.children) s.setAttribute('aria-checked', String(s === b));
      });
      return b;
    };
    swatches.append(swatch(null, 'Aucune couleur'), ...COLORS.map(([value, label]) => swatch(value, label)));

    const submitBtn = h('button', { type: 'submit', class: 'btn btn--primary' }, 'Enregistrer');
    const submit = async () => {
      const name = nameInput.value.trim();
      if (!name) { toast('Donne un nom à la connexion.', 'orange'); nameInput.focus(); return; }
      if (!file) { toast('Choisis un fichier SQLite.', 'orange'); return; }
      const newGroup = groupSelect.value === NEW_GROUP ? groupName.value.trim() : null;
      if (groupSelect.value === NEW_GROUP && !newGroup) { toast('Donne un nom au groupe.', 'orange'); groupName.focus(); return; }
      submitBtn.disabled = true;
      try {
        const groupId = newGroup ? await newGroupId(newGroup) : groupSelect.value || null;
        const saved = await api.saveConnection({
          id: '', name, engine: 'sqlite', host: null, port: null, user: null, database: null,
          file, group_id: groupId, color, ssl: false,
        });
        close(saved);
      } catch (err) {
        toast(errorMessage(err), 'red');
        submitBtn.disabled = false;
      }
    };

    return h('form', { class: 'sheet-body', onSubmit: (e) => { e.preventDefault(); submit(); } },
      h('h2', { class: 'sheet-title' }, 'Nouvelle connexion'),
      h('div', { class: 'field' }, h('label', { class: 'field-label', for: 'c-name' }, 'Nom'), nameInput),
      h('div', { class: 'field' }, h('span', { class: 'field-label' }, 'Moteur'), h('div', null, engines)),
      h('div', { class: 'field' }, h('label', { class: 'field-label', for: 'c-file' }, 'Fichier'),
        h('div', { class: 'field-row' }, fileInput, button('Choisir…', { onClick: chooseFile }))),
      h('div', { class: 'field' }, h('label', { class: 'field-label', for: 'c-group' }, 'Groupe'),
        h('span', { class: 'select-wrap' }, groupSelect), groupName),
      h('div', { class: 'field' }, h('span', { class: 'field-label' }, 'Couleur'), swatches),
      h('div', { class: 'sheet-actions' }, button('Annuler', { onClick: () => close(null) }), submitBtn));
  }, { label: 'Nouvelle connexion' });
}
