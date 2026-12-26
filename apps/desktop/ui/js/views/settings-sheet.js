// Réglages : état courant, chargement au lancement, bouton de la barre de titre et feuille « Réglages ».
// Chaque changement est appliqué tout de suite puis enregistré.

import { h, button, openSheet, toast } from '../ui.js';
import { icon } from '../icons.js';
import { api, errorMessage } from '../api.js';
import {
  DEFAULT_SETTINGS, PAGE_SIZE_RANGE, FONT_SIZE_RANGE, normalizeSettings, applySettings,
} from '../settings-model.js';

let current = { ...DEFAULT_SETTINGS };

/** Réglages en vigueur (jamais null). */
export const getSettings = () => current;

/** Lit settings.json, applique les réglages ; en cas d'échec, garde les valeurs par défaut. */
export async function loadSettings() {
  try {
    current = normalizeSettings(await api.getSettings());
  } catch {
    current = { ...DEFAULT_SETTINGS };
  }
  applySettings(document, current);
  return current;
}

let saving = Promise.resolve();

/** Applique puis enregistre ; les enregistrements sont sérialisés pour garder le dernier. */
function change(patch) {
  current = normalizeSettings({ ...current, ...patch });
  applySettings(document, current);
  const wanted = current;
  saving = saving.then(async () => {
    try {
      await api.saveSettings(wanted);
    } catch (err) {
      toast(`Réglages non enregistrés : ${errorMessage(err)}`, 'red');
    }
  });
  return current;
}

const THEMES = [['system', 'Système'], ['light', 'Clair'], ['dark', 'Sombre']];

/** Bouton « Réglages » de la barre de titre. */
export function settingsButton() {
  return h('button', {
    type: 'button', class: 'icon-btn', title: 'Réglages', 'aria-label': 'Réglages', onClick: openSettingsSheet,
  }, icon('sliders-horizontal', 15));
}

export function openSettingsSheet() {
  return openSheet((close) => {
    const themeBtns = THEMES.map(([value, label]) => {
      const b = h('button', { type: 'button', class: 'seg-btn', role: 'radio', 'aria-checked': 'false' }, label);
      b.addEventListener('click', () => { change({ theme: value }); syncTheme(); });
      b.dataset.value = value;
      return b;
    });
    const syncTheme = () => themeBtns.forEach((b) => b.setAttribute('aria-checked', String(b.dataset.value === current.theme)));
    syncTheme();

    const numberField = (id, label, range, key, hint) => {
      const input = h('input', {
        class: 'field-input field-input--num', id, type: 'number', inputmode: 'numeric',
        min: String(range.min), max: String(range.max), step: String(range.step),
      });
      input.value = String(current[key]);
      input.addEventListener('change', () => {
        const next = change({ [key]: input.value });
        input.value = String(next[key]); // valeur bornée
      });
      return h('div', { class: 'field' },
        h('label', { class: 'field-label', for: id }, label), input, h('span', { class: 'field-hint' }, hint));
    };

    return h('div', { class: 'sheet-body' },
      h('h2', { class: 'sheet-title' }, 'Réglages'),
      h('div', { class: 'field' },
        h('span', { class: 'field-label', id: 's-theme-label' }, 'Thème'),
        h('div', { class: 'segmented', role: 'radiogroup', 'aria-labelledby': 's-theme-label' }, themeBtns)),
      numberField('s-page-size', 'Lignes par page', PAGE_SIZE_RANGE, 'page_size',
        `De ${PAGE_SIZE_RANGE.min} à ${PAGE_SIZE_RANGE.max} ; vaut pour les onglets ouverts ensuite.`),
      numberField('s-font-size', 'Taille de police de l\'éditeur (px)', FONT_SIZE_RANGE, 'editor_font_size',
        `De ${FONT_SIZE_RANGE.min} à ${FONT_SIZE_RANGE.max} px.`),
      h('div', { class: 'sheet-actions' },
        button('Fermer', { variant: 'primary', onClick: () => close(true), attrs: { autofocus: true } })));
  }, { label: 'Réglages' });
}
