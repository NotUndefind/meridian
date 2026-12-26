import { test } from 'node:test';
import assert from 'node:assert/strict';
import { DEFAULT_SETTINGS, normalizeSettings, themeAttribute, applySettings } from '../js/settings-model.js';

test('normalizeSettings remplit et borne', () => {
  assert.deepEqual(normalizeSettings({ page_size: 5000, extra: 1 }), { theme: 'system', page_size: 1000, editor_font_size: 13 });
  assert.deepEqual(normalizeSettings(null), DEFAULT_SETTINGS);
  assert.deepEqual(normalizeSettings('x'), DEFAULT_SETTINGS);
  assert.equal(normalizeSettings({ theme: 'sepia' }).theme, 'system');
  assert.equal(normalizeSettings({ theme: 'dark' }).theme, 'dark');
  assert.equal(normalizeSettings({ page_size: '450' }).page_size, 450);
  assert.equal(normalizeSettings({ page_size: 450.6 }).page_size, 451);
  assert.equal(normalizeSettings({ page_size: 3 }).page_size, 100);
  assert.equal(normalizeSettings({ page_size: 'abc' }).page_size, 300);
  assert.equal(normalizeSettings({ editor_font_size: 99 }).editor_font_size, 24);
  assert.equal(normalizeSettings({ editor_font_size: NaN }).editor_font_size, 13);
});

test('themeAttribute', () => {
  assert.equal(themeAttribute('system'), null);
  assert.equal(themeAttribute('light'), 'light');
  assert.equal(themeAttribute('dark'), 'dark');
  assert.equal(themeAttribute('autre'), null);
});

function fakeDoc() {
  const props = {};
  return { props, documentElement: { dataset: {}, style: { setProperty: (k, v) => { props[k] = v; } } } };
}

test('applySettings pose puis retire data-theme', () => {
  const doc = fakeDoc();
  applySettings(doc, { theme: 'dark', page_size: 300, editor_font_size: 15 });
  assert.equal(doc.documentElement.dataset.theme, 'dark');
  assert.equal(doc.props['--editor-font-size'], '15px');
  applySettings(doc, { theme: 'system', page_size: 300, editor_font_size: 15 });
  assert.equal('theme' in doc.documentElement.dataset, false);
});

test('applySettings ne plante pas sans fenêtre Tauri', () => {
  assert.doesNotThrow(() => applySettings(fakeDoc(), { theme: 'light', page_size: 300, editor_font_size: 13 }));
});
