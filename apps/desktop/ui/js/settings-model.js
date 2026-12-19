// Réglages : valeurs par défaut, bornes et application au document. Aucun accès au DOM à l'import.

export const DEFAULT_SETTINGS = { theme: 'system', page_size: 300, editor_font_size: 13 };
export const PAGE_SIZE_RANGE = { min: 100, max: 1000, step: 100 };
export const FONT_SIZE_RANGE = { min: 10, max: 24, step: 1 };
const THEMES = ['system', 'light', 'dark'];

function bounded(value, { min, max }, fallback) {
  if (value === null || value === '' || typeof value === 'boolean') return fallback;
  const n = typeof value === 'number' || typeof value === 'string' ? Number(value) : NaN;
  if (!Number.isFinite(n)) return fallback;
  return Math.min(max, Math.max(min, Math.round(n)));
}

/** Objet complet et borné ; champs inconnus ignorés, valeur invalide → défaut du champ. */
export function normalizeSettings(raw) {
  const r = raw && typeof raw === 'object' ? raw : {};
  return {
    theme: THEMES.includes(r.theme) ? r.theme : DEFAULT_SETTINGS.theme,
    page_size: bounded(r.page_size, PAGE_SIZE_RANGE, DEFAULT_SETTINGS.page_size),
    editor_font_size: bounded(r.editor_font_size, FONT_SIZE_RANGE, DEFAULT_SETTINGS.editor_font_size),
  };
}

/** Valeur de data-theme : 'light' | 'dark', ou null pour « Système » (la media query de tokens.css décide). */
export function themeAttribute(theme) {
  return theme === 'light' || theme === 'dark' ? theme : null;
}

/** Applique thème et taille de police ; le thème de la fenêtre native suit si l'API Tauri existe. */
export function applySettings(doc, settings) {
  const s = normalizeSettings(settings);
  const root = doc.documentElement;
  const attr = themeAttribute(s.theme);
  if (attr) root.dataset.theme = attr;
  else delete root.dataset.theme;
  root.style.setProperty('--editor-font-size', `${s.editor_font_size}px`);
  try {
    // null = la fenêtre suit le thème macOS.
    const result = globalThis.__TAURI__?.window?.getCurrentWindow?.().setTheme(attr);
    result?.catch?.(() => {});
  } catch { /* hors Tauri (tests, navigateur) */ }
}
