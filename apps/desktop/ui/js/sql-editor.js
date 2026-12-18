// Éditeur SQL basé sur CodeMirror 6 embarqué. Aucun accès au DOM à l'import.
import {
  EditorState, EditorView, Prec, keymap, lineNumbers, highlightActiveLine, drawSelection, placeholder,
  history, defaultKeymap, historyKeymap, indentWithTab, syntaxHighlighting, bracketMatching, indentOnInput,
  classHighlighter, sql, PostgreSQL, MySQL, SQLite,
} from '../vendor/codemirror/codemirror.js';

/** Dialecte CodeMirror selon le moteur ('postgres' | 'mysql' | 'sqlite'). */
export function sqlDialect(engine) {
  if (engine === 'postgres') return PostgreSQL;
  if (engine === 'mysql') return MySQL;
  return SQLite;
}

/** Renvoie { el, text(), selection(), focus(), destroy() }.
 *  selection() → { from, to } en unités UTF-16 (from === to : simple curseur).
 *  Raccourcis prioritaires : Mod-Enter → onRun(), Shift-Mod-Enter → onRunAll(). */
export function createSqlEditor({ engine, onRun, onRunAll }) {
  const el = document.createElement('div');
  el.className = 'sql-editor';
  const view = new EditorView({
    parent: el,
    state: EditorState.create({
      doc: '',
      extensions: [
        lineNumbers(),
        highlightActiveLine(),
        drawSelection(),
        history(),
        bracketMatching(),
        indentOnInput(),
        syntaxHighlighting(classHighlighter),
        sql({ dialect: sqlDialect(engine), upperCaseKeywords: false }),
        placeholder('Écris ta requête… ⌘↵ exécute'),
        Prec.highest(keymap.of([
          { key: 'Mod-Enter', run: () => { onRun?.(); return true; } },
          { key: 'Shift-Mod-Enter', run: () => { onRunAll?.(); return true; } },
        ])),
        keymap.of([...defaultKeymap, ...historyKeymap, indentWithTab]),
      ],
    }),
  });
  return {
    el,
    text: () => view.state.doc.toString(),
    selection() {
      const { from, to } = view.state.selection.main;
      return { from, to };
    },
    focus: () => view.focus(),
    destroy: () => view.destroy(),
  };
}
