import { test } from 'node:test';
import assert from 'node:assert/strict';
import * as cm from '../vendor/codemirror/codemirror.js';
import { sqlDialect } from '../js/sql-editor.js';

test('le module embarqué exporte ce dont l’éditeur a besoin', () => {
  for (const name of ['EditorState', 'EditorView', 'keymap', 'history', 'sql', 'PostgreSQL', 'MySQL', 'SQLite', 'classHighlighter', 'Prec']) {
    assert.ok(cm[name], name);
  }
});

test('un état SQL se crée et garde le texte', () => {
  const s = cm.EditorState.create({ doc: 'SELECT 1;', extensions: [cm.sql({ dialect: cm.PostgreSQL })] });
  assert.equal(s.doc.toString(), 'SELECT 1;');
});

test('sqlDialect choisit le dialecte selon le moteur', () => {
  assert.equal(sqlDialect('postgres'), cm.PostgreSQL);
  assert.equal(sqlDialect('mysql'), cm.MySQL);
  assert.equal(sqlDialect('sqlite'), cm.SQLite);
});

test('le thème de l’éditeur remplace les couleurs claires de CodeMirror par les jetons de l’app', async () => {
  const { editorThemeSpec } = await import('../js/sql-editor.js');
  for (const sel of ['.cm-gutters', '.cm-activeLine', '.cm-activeLineGutter', '.cm-selectionBackground']) {
    const rule = editorThemeSpec[sel] ?? editorThemeSpec[`&.cm-focused ${sel}`];
    assert.ok(rule, sel);
    assert.match(JSON.stringify(rule), /var\(--/, `${sel} doit utiliser une variable CSS`);
  }
  // Le thème s'instancie avec CodeMirror.
  assert.ok(cm.EditorView.theme(editorThemeSpec));
});
